//! Shader translation. Authors write one WGSL function:
//!
//! ```wgsl
//! fn shade(uv: vec2f) -> vec4f {            // uv: 0..1 across the shape, y down
//!     return vec4f(uv, 0.5 + 0.5 * sin(zuri.time), 1.0);   // straight-alpha color
//! }
//! ```
//! with `zuri.time` (seconds), `zuri.resolution` (pixels) and `zuri.params` (the paint's
//! p0..p3) in scope. `zuri build` wraps it into a fragment shader, validates it with naga
//! and stores GLSL ES 3.00 (WebGL2) and HLSL (the engines': `HLSL_PRELUDE`) translations next
//! to the source.

use naga::back::{glsl, hlsl};
use naga::valid::{Capabilities, ValidationFlags, Validator};
use zuri_core::{Error, Result};

/// Uniform block every Zuri shader sees. std140: 32 bytes.
const PRELUDE: &str =
    "struct Zuri {\n    resolution: vec2f,\n    time: f32,\n    _pad: f32,\n    params: vec4f,\n}\n@group(0) @binding(0) var<uniform> zuri: Zuri;\n";
const ENTRY: &str =
    "\n@fragment\nfn zuri_fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {\n    return shade(position.xy / zuri.resolution);\n}\n";

/// The engines' (HLSL's) form of the same: Unity's Metal compiler refuses a struct in a constant
/// buffer, and glslang (Vulkan) a block named as its member, so the values are an array, a loose
/// global (`float4 zuri_values[2]`: resolution, time, 0; params), copied into `zuri` at the entry.
const HLSL_PRELUDE: &str = "struct Zuri {\n    resolution: vec2f,\n    time: f32,\n    _pad: f32,\n    params: vec4f,\n}\n@group(0) @binding(0) var<uniform> zuri_values: array<vec4f, 2>;\nvar<private> zuri: Zuri;\n";
const HLSL_ENTRY: &str = "\n@fragment\nfn zuri_fragment(@builtin(position) position: vec4f) -> @location(0) vec4f {\n    zuri = Zuri(zuri_values[0].xy, zuri_values[0].z, 0.0, zuri_values[1]);\n    return shade(position.xy / zuri.resolution);\n}\n";
const HLSL_BLOCK: &str = "cbuffer zuri_values : register(b0) { float4 zuri_values[2]; }";

#[derive(Debug, Clone)]
pub struct Shader {
    pub glsl: String,
    pub hlsl: String,
}

/// How many operators deep a statement of a shader may be. naga writes an expression by going
/// down it, a call for each operator (`a + b + c` is two deep), so a long enough one runs out
/// of stack, which ends the whole process.
const DEEPEST: usize = 1000;

/// Whether no statement of `wgsl` is more operators deep than `DEEPEST` (comments aside): as many
/// or more than it is, an argument of a list beginning where the list does.
fn shallow(wgsl: &str) -> bool {
    let (mut rest, mut count) = (wgsl, 0);
    // For each bracket that is open: the count where it opened, and the most in it so far.
    let mut open: Vec<(usize, usize)> = Vec::new();
    while let Some(c) = rest.chars().next() {
        let skip = match c {
            _ if rest.starts_with("//") => rest.find('\n').unwrap_or(rest.len()),
            _ if rest.starts_with("/*") => rest.find("*/").map_or(rest.len(), |end| end + 2),
            _ => c.len_utf8(),
        };
        match c {
            ';' | '{' | '}' => (count, open) = (0, Vec::new()),
            ',' => {
                if let Some((start, most)) = open.last_mut() {
                    (*most, count) = (count.max(*most), *start);
                }
            }
            ')' | ']' => count = open.pop().map_or(count, |(_, most)| most.max(count)),
            // (A point in a number.)
            '.' if rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {}
            '+' | '-' | '*' | '/' | '%' | '&' | '|' | '^' | '<' | '>' | '!' | '~' | '(' | '[' | '.' if skip == 1 => count += 1,
            _ => {}
        }
        match c {
            '(' | '[' => open.push((count, count)),
            // (The comma before it may have been a type's, `array<f32, 2>`, and what is before that goes on.)
            '>' => count = open.last().map_or(count, |(_, most)| count.max(most + 1)),
            _ => {}
        }
        if count > DEEPEST {
            return false;
        }
        rest = &rest[skip..];
    }
    true
}

/// How many bytes a shader may be: naga goes down a chain of declarations too, each of which names
/// the next (at this size none was too deep, of functions, constants, aliases or structs).
const LONGEST: usize = 256 << 10;

pub fn translate_shader(wgsl: &str) -> Result<Shader> {
    if wgsl.len() > LONGEST {
        return Err(Error(format!("shader is longer than {} KB", LONGEST >> 10)));
    }
    // (Each `else if` is in the one before it.)
    if wgsl.matches("else").count() > DEEPEST {
        return Err(Error(format!("shader has more than {DEEPEST} `else`s: a `switch` may do")));
    }
    if !shallow(wgsl) {
        return Err(Error(format!("shader has a statement of more than {DEEPEST} operators, one in another: put parts of it in a `let` of their own")));
    }
    // (With room for as deep as that may be, whatever thread asks: a debug build takes some 7 KB
    // a call.)
    std::thread::scope(|scope| {
        let deep = std::thread::Builder::new().stack_size(64 << 20).spawn_scoped(scope, || translated(wgsl));
        let failed = || Error("the shader could not be translated".into());
        deep.map_err(|_| failed())?.join().map_err(|_| failed())?
    })
}

fn translated(wgsl: &str) -> Result<Shader> {
    let full = format!("{PRELUDE}{wgsl}{ENTRY}");
    // Diagnostics quote the offending line, so the prelude's line offset does not confuse.
    let module = naga::front::wgsl::parse_str(&full).map_err(|e| Error(format!("shader does not parse:\n{}", e.emit_to_string(&full))))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| Error(format!("shader is not valid:\n{}", e.emit_to_string(&full))))?;

    let glsl_out = to_glsl(&module, &info, naga::ShaderStage::Fragment, "zuri_fragment").map_err(|e| Error(format!("shader {e}")))?;

    let full = format!("{HLSL_PRELUDE}{wgsl}{HLSL_ENTRY}");
    let module = naga::front::wgsl::parse_str(&full).map_err(|e| Error(format!("shader does not parse:\n{}", e.emit_to_string(&full))))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
        .validate(&module)
        .map_err(|e| Error(format!("shader is not valid:\n{}", e.emit_to_string(&full))))?;
    let mut hlsl_out = String::new();
    let pipeline = hlsl::PipelineOptions { entry_point: Some((naga::ShaderStage::Fragment, "zuri_fragment".into())) };
    hlsl::Writer::new(&mut hlsl_out, &hlsl::Options::default(), &pipeline)
        .write(&module, &info, None)
        .map_err(|e| Error(format!("shader cannot be translated to HLSL: {e}")))?;
    // (`import.rs: shaders_translate_and_bad_ones_explain_themselves` holds that naga writes it so.)
    Ok(Shader { glsl: glsl_out, hlsl: hlsl_out.replace(HLSL_BLOCK, "float4 zuri_values[2];") })
}

/// The compositor's shader (`compositor.wgsl`: draws a recorded frame, `raster::Stream`, on a
/// GPU) as each host takes it: GLSL ES 3.00 for WebGL2, a vertex and a fragment stage; HLSL
/// (shader model 5.1) with both, `vs` and `fs`.
pub struct Compositor {
    pub glsl_vertex: String,
    pub glsl_fragment: String,
    pub hlsl: String,
}

pub fn compositor_shaders() -> Result<Compositor> {
    shaders(include_str!("compositor.wgsl"), "the compositor")
}

/// The 3D model's shader (`model.wgsl`: draws a Model's triangles on the GPU, `model.rs`'s
/// corners), as each host takes it, as the compositor's.
pub fn model_shaders() -> Result<Compositor> {
    shaders(include_str!("model.wgsl"), "the model shader")
}

/// A module of a vertex stage `vs` and a fragment stage `fs`, for each host.
fn shaders(source: &str, what: &str) -> Result<Compositor> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| Error(e.emit_to_string(source)))?;
    let info = Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module).map_err(|e| Error(e.emit_to_string(source)))?;
    let glsl = |stage, entry| to_glsl(&module, &info, stage, entry).map_err(|e| Error(format!("{what} {e}")));
    let mut hlsl = String::new();
    hlsl::Writer::new(&mut hlsl, &hlsl::Options::default(), &hlsl::PipelineOptions { entry_point: None })
        .write(&module, &info, None)
        .map_err(|e| Error(format!("{what} cannot be translated to HLSL: {e}")))?;
    Ok(Compositor { glsl_vertex: glsl(naga::ShaderStage::Vertex, "vs")?, glsl_fragment: glsl(naga::ShaderStage::Fragment, "fs")?, hlsl })
}

/// GLSL ES 3.00 (WebGL2) of one stage of a module.
fn to_glsl(module: &naga::Module, info: &naga::valid::ModuleInfo, stage: naga::ShaderStage, entry: &str) -> std::result::Result<String, String> {
    let mut out = String::new();
    let options =
        glsl::Options { version: glsl::Version::Embedded { version: 300, is_webgl: true }, writer_flags: glsl::WriterFlags::empty(), ..Default::default() };
    let pipeline = glsl::PipelineOptions { shader_stage: stage, entry_point: entry.into(), multiview: None };
    glsl::Writer::new(&mut out, module, info, &options, &pipeline, naga::proc::BoundsCheckPolicies::default())
        .and_then(|mut w| w.write())
        .map_err(|e| format!("cannot be translated to GLSL: {e}"))?;
    Ok(out)
}
