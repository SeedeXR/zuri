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

#[test]
fn the_web_compositor_is_the_wgsl_translated() {
    let shaders = zuri_import::compositor_shaders().unwrap();
    // (And the names naga gives what the page binds: its textures in their order, its blocks.)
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
    assert!(samplers.len() == 5 && blocks.len() == 2, "{samplers:?} {blocks:?}");
    let want = format!(
        "// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\n\nexport const SAMPLERS = {samplers:?};\n\nexport const BLOCKS = {blocks:?};\n\nexport const VERTEX = `{}`;\n\nexport const FRAGMENT = `{}`;\n",
        shaders.glsl_vertex, shaders.glsl_fragment
    );
    generated("packages/web/src/compositor-shaders.ts", &want);
}

#[test]
fn unitys_compositor_is_the_wgsl_translated() {
    let hlsl = zuri_import::compositor_shaders().unwrap().hlsl;
    // (Two passes: over, by the GPU's blending; a blend mode, by the shader from a copy of what
    // is under.)
    let pass = |name: &str, blend: &str| {
        format!("        Pass\n        {{\n            Name \"{name}\"\n            Blend {blend}\n            HLSLPROGRAM\n            #pragma vertex vs\n            #pragma fragment fs\n            ENDHLSL\n        }}\n")
    };
    let want = format!(
        "// Generated from crates/zuri-import/src/compositor.wgsl by naga: do not edit (`ZURI_BLESS=1 cargo test -p zuri-import --test compositor` writes it).\nShader \"Hidden/Zuri/Compositor\"\n{{\n    SubShader\n    {{\n        Cull Off ZWrite Off ZTest Always\n        HLSLINCLUDE\n        #pragma target 4.5\n        // (DXC: Unity's older compiler makes no Metal of a constant buffer that holds a struct. Metal\n        // alone until the others are tried: elsewhere ZuriCompositor.Supported is false.)\n        #pragma use_dxc\n        #pragma only_renderers metal\n{hlsl}\n        ENDHLSL\n{}{}    }}\n}}\n",
        pass("Over", "One OneMinusSrcAlpha"),
        pass("Blended", "Off")
    );
    generated("integrations/unity/Runtime/Resources/ZuriCompositor.shader", &want);
}
