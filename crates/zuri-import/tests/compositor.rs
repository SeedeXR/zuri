//! The compositor's shader is written once (`src/compositor.wgsl`) and each host's is what
//! naga makes of it: the web's (`packages/web/src/compositor-shaders.ts`) and Unity's
//! (`integrations/unity/Runtime/Resources/ZuriCompositor.shader`) are checked here to be that.
//! Run with `ZURI_BLESS=1` to write them again after a change to the WGSL.

/// `want` is the file at `path` (from the repository's root), or is written there with `ZURI_BLESS=1`.
fn generated(path: &str, want: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(path);
    if std::env::var("ZURI_BLESS").as_deref() == Ok("1") {
        std::fs::write(&path, want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    assert!(have == want, "{} is not what crates/zuri-import/src/compositor.wgsl translates to (ZURI_BLESS=1 writes it)", path.display());
}

/// A module's GLSL as the web takes it (`packages/web/src/*-shaders.ts`): its two stages, and the
/// names naga gives what the page binds: its textures in their order, its blocks.
fn web(shaders: &zuri_import::Compositor, source: &str) -> String {
    let named = |glsl: &str, word: &str| -> Vec<String> {
        glsl.lines()
            .filter(|l| l.starts_with("uniform ") && l.contains(word))
            .filter_map(|l| l.split([' ', ';']).rfind(|w| !w.is_empty() && *w != "{" && *w != "}").map(str::to_string))
            .collect()
    };
    let samplers = [named(&shaders.glsl_fragment, "sampler2D "), named(&shaders.glsl_vertex, "sampler2D ")].concat();
    let blocks: Vec<String> = [&shaders.glsl_vertex, &shaders.glsl_fragment]
        .iter()
        .flat_map(|g| g.lines().filter(|l| l.contains(") uniform ")).filter_map(|l| l.split(' ').nth(2).map(str::to_string)))
        .collect();
    format!(
        "// Generated from crates/zuri-import/src/{source} by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\n\nexport const SAMPLERS = {samplers:?};\n\nexport const BLOCKS = {blocks:?};\n\nexport const VERTEX = `{}`;\n\nexport const FRAGMENT = `{}`;\n",
        shaders.glsl_vertex, shaders.glsl_fragment
    )
}

#[test]
fn the_web_compositor_is_the_wgsl_translated() {
    let shaders = zuri_import::compositor_shaders().unwrap();
    let want = web(&shaders, "compositor.wgsl");
    // (Its five textures and two blocks, a stage's each, as the page binds them.)
    let count = |name: &str, of: &str| want.lines().find(|l| l.starts_with(name)).map_or(0, |l| l.matches(of).count());
    assert!(count("export const SAMPLERS", "binding") == 5 && count("export const BLOCKS", "_block_") == 2, "{want}");
    generated("packages/web/src/compositor-shaders.ts", &want);
}

/// The web's model shader (`packages/web/src/model-shaders.ts`) is `src/model.wgsl` translated:
/// its corners read in the vertex stage, its picture in the fragment's.
#[test]
fn the_web_model_shader_is_the_wgsl_translated() {
    let want = web(&zuri_import::model_shaders().unwrap(), "model.wgsl");
    generated("packages/web/src/model-shaders.ts", &want);
}

#[test]
fn unitys_compositor_is_the_wgsl_translated() {
    // (Its constant buffer named apart from the array in it: glslang, for Vulkan, refuses a
    // block and a member of one name.)
    let hlsl = zuri_import::compositor_shaders().unwrap().hlsl.replace("cbuffer paint :", "cbuffer ZuriPaint :");
    assert!(hlsl.contains("cbuffer ZuriPaint : register(b0) { float4 paint[9]; }"), "{hlsl}");
    // (Two passes: over, by the GPU's blending; a blend mode, by the shader from a copy of what
    // is under.)
    let pass = |name: &str, blend: &str| {
        format!("        Pass\n        {{\n            Name \"{name}\"\n            Blend {blend}\n            HLSLPROGRAM\n            #pragma vertex vs\n            #pragma fragment fs\n            ENDHLSL\n        }}\n")
    };
    let want = format!(
        "// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\nShader \"Hidden/Zuri/Compositor\"\n{{\n    SubShader\n    {{\n        Cull Off ZWrite Off ZTest Always\n        HLSLINCLUDE\n        #pragma target 4.5\n        // (Metal alone until the others are tried: elsewhere ZuriCompositor.Supported is false.)\n        #pragma only_renderers metal\n{hlsl}\n        ENDHLSL\n{}{}    }}\n}}\n",
        pass("Over", "One OneMinusSrcAlpha"),
        pass("Blended", "Off")
    );
    generated("integrations/unity/Runtime/Resources/ZuriCompositor.shader", &want);
}

/// Unreal's file of a shader: naga's HLSL with its registers taken off (Unreal binds what a shader
/// declares by name and gives the registers itself), its constant buffer `name` a loose array of
/// `size`, as Unreal's parameters are.
fn unreal(hlsl: &str, source: &str, name: &str, size: usize) -> String {
    let mut usf = String::new();
    for line in hlsl.lines() {
        let line = match line.find(" : register(") {
            Some(at) => format!("{}{}", &line[..at], &line[line[at..].find(')').unwrap() + at + 1..]),
            None => line.to_string(),
        };
        usf.push_str(&line.replace(&format!("cbuffer {name} {{ float4 {name}[{size}]; }}"), &format!("float4 {name}[{size}];")));
        usf.push('\n');
    }
    assert!(!usf.contains("register(") && usf.contains(&format!("\nfloat4 {name}[{size}];\n")), "{usf}");
    format!("// Generated from crates/zuri-import/src/{source} by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\n#include \"/Engine/Public/Platform.ush\"\n\n{usf}")
}

#[test]
fn unreals_compositor_is_the_wgsl_translated() {
    let usf = unreal(&zuri_import::compositor_shaders().unwrap().hlsl, "compositor.wgsl", "paint", 9);
    generated("integrations/unreal/Zuri/Shaders/Private/ZuriCompositor.usf", &usf);
}

/// Unreal's model shader (`Shaders/Private/ZuriModel.usf`) is `src/model.wgsl` translated. (Its
/// depth is the plugin's own target and state: not turned, as Unity's.)
#[test]
fn unreals_model_shader_is_the_wgsl_translated() {
    let usf = unreal(&zuri_import::model_shaders().unwrap().hlsl, "model.wgsl", "model", 1);
    generated("integrations/unreal/Zuri/Shaders/Private/ZuriModel.usf", &usf);
}

/// The 3D model's shader (`src/model.wgsl`) is valid and translates for every host: a vertex and
/// a fragment stage of GLSL ES 3.00, and HLSL with both. (Each host's file of it is generated
/// and checked where that host draws models on the GPU.)
#[test]
fn the_model_shader_translates_for_every_host() {
    let model = zuri_import::model_shaders().unwrap();
    assert!(model.glsl_vertex.contains("gl_VertexID") && model.glsl_fragment.contains("texelFetch"), "{}", model.glsl_vertex);
    assert!(model.hlsl.contains(" vs(") && model.hlsl.contains(" fs("), "{}", model.hlsl);
}

/// Unity's model shader (`Resources/ZuriModel.shader`) is `src/model.wgsl` translated: one pass,
/// depth tested (the nearer kept, the first of a tie, as the CPU and the web) and written, no blending; its values a loose `float4 model[1]` (Unity sets it
/// from a property block, and glslang refuses a block named as its member).
#[test]
fn unitys_model_shader_is_the_wgsl_translated() {
    let hlsl = zuri_import::model_shaders().unwrap().hlsl.replace("cbuffer model : register(b0) { float4 model[1]; }", "float4 model[1];");
    assert!(hlsl.contains("\nfloat4 model[1];\n") && !hlsl.contains("cbuffer"), "{hlsl}");
    let want = format!(
        "// Generated from crates/zuri-import/src/model.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\nShader \"Hidden/Zuri/Model\"\n{{\n    SubShader\n    {{\n        Cull Off ZWrite On ZTest Less Blend Off\n        Pass\n        {{\n            HLSLPROGRAM\n            #pragma vertex unity_vs\n            #pragma fragment fs\n            #pragma target 4.5\n            // (Metal alone until the others are tried, as the compositor's.)\n            #pragma only_renderers metal\n            #include \"HLSLSupport.cginc\"\n{hlsl}\n// (Unity turns the depth test and clear for a reversed depth, Metal's and D3D's, not a shader's\n// z: turned here, so the nearer corner is kept. `UNITY_REVERSED_Z` is HLSLSupport's.)\nVertexOutput_vs unity_vs(uint k : SV_VertexID)\n{{\n    VertexOutput_vs o = vs(k);\n#if UNITY_REVERSED_Z\n    o.position.z = o.position.w - o.position.z;\n#endif\n    return o;\n}}\n            ENDHLSL\n        }}\n    }}\n}}\n"
    );
    generated("integrations/unity/Runtime/Resources/ZuriModel.shader", &want);
}
