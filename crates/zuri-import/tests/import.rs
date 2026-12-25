//! Importers and the full build step, run on real files: Blender-exported FBX / GLB / OBJ
//! in examples/assets and an inline SVG. Each test goes all the way to pixels.

use std::path::PathBuf;
use zuri_core::model::Mesh;
use zuri_core::{raster, File, Fit, Instance, Raster};

fn assets() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets")
}

fn render(source: &str, w: u32, h: u32, seconds: f32) -> Vec<u8> {
    let bytes = zuri_import::build(source, &assets()).unwrap();
    let file = File::load(&bytes).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(seconds);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    raster::unpremultiply(&mut px);
    px
}

fn pixel(px: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    px[((y * w + x) * 4) as usize..][..4].try_into().unwrap()
}

/// What `zuri import` makes of a file of these bytes, called `name`.
fn import_bytes(name: &str, bytes: &[u8]) -> Result<(String, Vec<String>), String> {
    import_bytes_with(name, bytes, zuri_import::Options::default())
}

/// A folder for each test's thread: tests run side by side, several with the same name.
fn scratch() -> std::path::PathBuf {
    let thread = format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_alphanumeric(), "");
    let dir = std::env::temp_dir().join("zuri-import-test").join(format!("{}-{thread}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn import_bytes_with(name: &str, bytes: &[u8], options: zuri_import::Options) -> Result<(String, Vec<String>), String> {
    let path = scratch().join(name);
    std::fs::write(&path, bytes).unwrap();
    zuri_import::import_with(&path, options).map_err(|e| e.to_string())
}

#[test]
fn fbx_glb_and_obj_agree() {
    let read = |name: &str| std::fs::read(assets().join(name)).unwrap();
    let meshes: Vec<Mesh> = vec![
        zuri_import::fbx(&read("rings.fbx"), None).unwrap().mesh,
        zuri_import::gltf(&read("rings.glb"), None).unwrap().mesh,
        zuri_import::obj(&String::from_utf8(read("rings.obj")).unwrap(), Some(&assets())).unwrap().mesh,
    ];
    for m in &meshes {
        assert_eq!(m.idx.len() / 3, 1646, "same scene, same triangle count");
        assert!(m.pos.len() < 1200, "vertices are welded, got {}", m.pos.len());
        let radius = m.pos.iter().map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()).fold(0.0, f32::max);
        assert!((radius - 1.0).abs() < 1e-4, "normalized to the unit sphere");
        assert_eq!(Mesh::parse(&m.to_bytes()).unwrap(), *m);
        // Three materials survive: orange torus, blue sphere, green cone.
        let mut colors: Vec<[u8; 4]> = m.col.clone();
        colors.sort_unstable();
        colors.dedup();
        assert_eq!(colors.len(), 3, "{colors:?}");
    }
    // All three land Blender's +Z (the cone) on +Y, at the same height.
    let top = |m: &Mesh| m.pos.iter().map(|v| v[1]).fold(f32::MIN, f32::max);
    assert!((top(&meshes[0]) - top(&meshes[1])).abs() < 1e-3 && (top(&meshes[1]) - top(&meshes[2])).abs() < 1e-3);
}

/// A glTF of a square facing the camera, painted with a 2 x 2 texture by its coordinates (its
/// image a data URI, not decoded here: the host decodes it), as `zuri import` brings it: the mesh
/// with its coordinates (version 2), the image an ImageAsset, the Model's `texture` that; drawn
/// with the image's pixels given as a host gives them, each of its pixels in its own quarter.
#[test]
fn a_gltf_texture_comes_in_and_paints_the_model() {
    let mut buffer = Vec::new();
    for v in [-1f32, -1., 0., 1., -1., 0., 1., 1., 0., -1., 1., 0., 0., 1., 1., 1., 1., 0., 0., 0.] {
        buffer.extend(v.to_le_bytes());
    }
    for i in [0u16, 1, 2, 0, 2, 3] {
        buffer.extend(i.to_le_bytes());
    }
    let image = b"\x89PNG, not decoded here";
    let data = |mime: &str, bytes: &[u8]| format!("data:{mime};base64,{}", zuri_core::json::base64_encode(bytes));
    let gltf = serde_json::json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "indices": 2, "material": 0 }] }],
        "materials": [{ "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } } }],
        "textures": [{ "source": 0 }], "images": [{ "uri": data("image/png", image) }],
        "buffers": [{ "byteLength": buffer.len(), "uri": data("application/octet-stream", &buffer) }],
        "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 48 }, { "buffer": 0, "byteOffset": 48, "byteLength": 32 }, { "buffer": 0, "byteOffset": 80, "byteLength": 12 }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [-1, -1, 0], "max": [1, 1, 0] },
            { "bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC2" },
            { "bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR" }] })
    .to_string();
    let model = zuri_import::gltf(gltf.as_bytes(), None).unwrap();
    assert_eq!((model.texture.as_deref(), model.mesh.uv.len(), model.mesh.to_bytes()[4]), (Some(&image[..]), model.mesh.pos.len(), 2));

    let (source, _) = import_bytes("square.gltf", gltf.as_bytes()).unwrap();
    assert!(source.contains("\"texture\": \"square texture\""), "{source}");
    // (Face on, as the test draws it; the import turns it a little.)
    let file = File::load(&zuri_import::build(&source.replace("\"rotationX\": 15", "\"rotationX\": 0"), &assets()).unwrap()).unwrap();
    let ids = file.roots_of(zuri_core::schema::t::IMAGE_ASSET);
    file.set_image(ids[0], 2, 2, &[255, 0, 0, 255, 0, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 255]).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let (w, h) = (256u32, 256u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    let covered: Vec<(u32, u32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|(x, y)| pixel(&px, w, *x, *y)[3] == 255).collect();
    let (x0, x1) = (covered.iter().map(|p| p.0).min().unwrap(), covered.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (covered.iter().map(|p| p.1).min().unwrap(), covered.iter().map(|p| p.1).max().unwrap());
    let quarter = |fx: u32, fy: u32| pixel(&px, w, x0 + (x1 - x0) * fx / 4, y0 + (y1 - y0) * fy / 4).map(|c| c > 100);
    assert_eq!(
        [quarter(1, 1), quarter(3, 1), quarter(1, 3), quarter(3, 3)],
        [[true, false, false, true], [false, false, true, true], [false, true, false, true], [true; 4]]
    );
    // On the GPU, a request painted with it; with a picture past the GPU's textures (600 a side
    // here), on the CPU, textured.
    inst.set_models_drawn(600);
    let mut record = || {
        let mut stream = raster::Stream::default();
        inst.render_with(&mut raster::Recorder::new(&mut Raster::default(), &mut stream, w, h), view);
        inst.model_requests().iter().map(|r| r.texture).collect::<Vec<_>>()
    };
    assert_eq!(record(), [ids[0]]);
    file.set_image(ids[0], 601, 1, &[255; 601 * 4]).unwrap();
    assert!(record().is_empty());
}

/// An OBJ's texture comes in from its `.mtl`: the `map_Kd` of the material its faces use (not
/// of one listed before it that none uses), the file's name after its options (a space in it,
/// `./` before it), its coordinates turned to count down from the top (OBJ's count up). A model
/// of two materials, one textured, comes in without it, and says so. With `@path`, the mesh
/// keeps its coordinates only for a Model with a `texture`.
#[test]
fn an_obj_texture_comes_in_from_the_material_its_faces_use() {
    let dir = std::env::temp_dir().join("zuri-import-test");
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("square.mtl"),
        "newmtl proxy\nmap_Kd checker.png\nnewmtl painted\nKd 1 1 1\nmap_Kd -s 1 1 1 -bm 0.5 ./maps/my wood.png\nnewmtl plain\nKd 1 0 0\n",
    )
    .unwrap();
    std::fs::write(dir.join("checker.png"), b"checker").unwrap();
    std::fs::write(dir.join("maps/my wood.png"), b"wood").unwrap();
    let obj = "mtllib square.mtl\nv -1 -1 0\nv 1 -1 0\nv 1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nusemtl painted\nf 1/1 2/2 3/3\n";
    let model = zuri_import::obj(obj, Some(&dir)).unwrap();
    assert_eq!((model.texture.as_deref(), model.notes.len()), (Some(&b"wood"[..]), 0));
    let mut uv = model.mesh.uv.clone();
    uv.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(uv, [[0.0, 1.0], [1.0, 0.0], [1.0, 1.0]]);

    let mixed = zuri_import::obj(&format!("{obj}usemtl plain\nf 3/3 2/2 1/1\n"), Some(&dir)).unwrap();
    assert_eq!((mixed.texture, mixed.notes.len()), (None, 1), "{:?}", mixed.notes);

    // (With `@path`: kept for a textured Model, left out for one without.)
    std::fs::write(dir.join("square.obj"), obj).unwrap();
    let version = |texture: &str| {
        let source = format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "MeshAsset", "name": "m", "bytes": "@square.obj" }}, {{ "type": "ImageAsset", "name": "wood", "bytes": "@maps/my wood.png" }},
            {{ "type": "Artboard", "name": "a", "width": 10, "height": 10, "children": [ {{ "type": "Model", "name": "model", "asset": "m"{texture} }} ] }} ] }}"#
        );
        let objects = zuri_import::compile(&source, &dir).unwrap();
        objects.iter().find(|o| o.type_key == zuri_core::schema::t::MESH_ASSET).and_then(|o| o.bytes(zuri_core::schema::p::BYTES)).unwrap()[4]
    };
    assert_eq!((version(r#", "texture": "wood""#), version("")), (2, 1));
}

/// A skinned glTF: a bar up y, its lower half on a joint at the origin, its upper half on one 2
/// up (the first's child), and an animation ("bend") that turns the upper joint a quarter about
/// z in a second. It comes in with its skeleton and the clip; `zuri import` plays it with a Zuri
/// Animation of the Model's `take` and `takeTime` (no turntable); drawn, it moves.
#[test]
fn a_skinned_gltf_comes_in_with_its_animation() {
    let mut buffer = Vec::new();
    let floats = |buffer: &mut Vec<u8>, v: &[f32]| v.iter().for_each(|f| buffer.extend(f.to_le_bytes()));
    floats(&mut buffer, &[-0.2, 0., 0., 0.2, 1., 0., -0.2, 2., 0., 0.2, 3., 0.]); // 0: positions, 48
    for j in [0u16, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0] {
        buffer.extend(j.to_le_bytes()); // 48: joints, 32
    }
    floats(&mut buffer, &[1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.]); // 80: weights, 64
    for i in [0u16, 1, 2, 1, 3, 2] {
        buffer.extend(i.to_le_bytes()); // 144: indices, 12
    }
    let (identity, below) =
        ([1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.], [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., -2., 0., 1.]);
    buffer.extend([0; 4]); // (to 160)
    floats(&mut buffer, &identity); // 160: inverse bind matrices, 128
    floats(&mut buffer, &below);
    floats(&mut buffer, &[0., 1.]); // 288: times, 8
    let quarter = std::f32::consts::FRAC_1_SQRT_2;
    floats(&mut buffer, &[0., 0., 0., 1., 0., 0., quarter, quarter]); // 296: rotations, 32
    let view = |at: usize, length: usize| serde_json::json!({ "buffer": 0, "byteOffset": at, "byteLength": length });
    let gltf = serde_json::json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0, 2] }],
        "nodes": [{ "name": "root", "children": [1] }, { "name": "upper", "translation": [0, 2, 0] }, { "mesh": 0, "skin": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2 }, "indices": 3 }] }],
        "skins": [{ "joints": [0, 1], "inverseBindMatrices": 4 }],
        "animations": [
            { "name": "bend", "samplers": [{ "input": 5, "output": 6 }], "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }] },
            { "name": "bend", "samplers": [{ "input": 5, "output": 6, "interpolation": "STEP" }], "channels": [{ "sampler": 0, "target": { "node": 1, "path": "rotation" } }] }],
        "buffers": [{ "byteLength": buffer.len(), "uri": format!("data:application/octet-stream;base64,{}", zuri_core::json::base64_encode(&buffer)) }],
        "bufferViews": [view(0, 48), view(48, 32), view(80, 64), view(144, 12), view(160, 128), view(288, 8), view(296, 32)],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3", "min": [-0.2, 0, 0], "max": [0.2, 3, 0] },
            { "bufferView": 1, "componentType": 5123, "count": 4, "type": "VEC4" },
            { "bufferView": 2, "componentType": 5126, "count": 4, "type": "VEC4" },
            { "bufferView": 3, "componentType": 5123, "count": 6, "type": "SCALAR" },
            { "bufferView": 4, "componentType": 5126, "count": 2, "type": "MAT4" },
            { "bufferView": 5, "componentType": 5126, "count": 2, "type": "SCALAR", "min": [0], "max": [1] },
            { "bufferView": 6, "componentType": 5126, "count": 2, "type": "VEC4" }] })
    .to_string();
    let model = zuri_import::gltf(gltf.as_bytes(), None).unwrap();
    let sk = model.mesh.skeleton.as_ref().unwrap();
    assert_eq!((sk.joints.len(), sk.clips.len(), sk.clips[0].name.as_str(), sk.clips[0].duration, sk.clips[1].channels[0].steps), (2, 2, "bend", 1.0, true));
    // At rest as bound; at the clip's end the upper half moved, the lower half not.
    let (rest, bent) = (zuri_core::model::posed(&model.mesh, 0, 0.0).unwrap(), zuri_core::model::posed(&model.mesh, 0, 1.0).unwrap());
    let moved = |i: usize| rest.pos[i].iter().zip(bent.pos[i]).any(|(a, b)| (a - b).abs() > 0.1);
    let tip = model.mesh.pos.iter().enumerate().max_by(|a, b| a.1[1].total_cmp(&b.1[1])).unwrap().0;
    let foot = model.mesh.pos.iter().enumerate().min_by(|a, b| a.1[1].total_cmp(&b.1[1])).unwrap().0;
    assert!(rest.pos.iter().zip(&model.mesh.pos).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)));
    assert_eq!((moved(tip), moved(foot)), (true, false));

    let (source, _) = import_bytes("bar.gltf", gltf.as_bytes()).unwrap();
    // (Two of one name: the second "bend 2", as an artboard's Animations' names must be apart.)
    assert!(source.contains("\"takeTime\"") && source.contains("\"bend\"") && source.contains("\"bend 2\"") && !source.contains("turntable"), "{source}");
    let (start, end) = (render(&source, 128, 128, 0.0), render(&source, 128, 128, 0.99));
    let changed = start.chunks(4).zip(end.chunks(4)).filter(|(a, b)| a[3].abs_diff(b[3]) > 128).count();
    assert!(changed > 50, "drawn, it moves: {changed} pixels");

    // A skin with a number that is not finite (its inverse bind matrix): at rest, and said.
    let nan = zuri_core::json::base64_encode(&{
        let mut b = buffer.clone();
        b[160..164].copy_from_slice(&f32::NAN.to_le_bytes());
        b
    });
    let broken = zuri_import::gltf(gltf.replace(&zuri_core::json::base64_encode(&buffer), &nan).as_bytes(), None).unwrap();
    assert_eq!((broken.mesh.skeleton.is_none(), broken.notes.len()), (true, 1), "{:?}", broken.notes);
}

/// One rigged scene from Blender (`scripts/make-rig-fixture.py`), as FBX and as GLB: both come in
/// with a skeleton and a clip of about a second, posed at rest where they were bound (as a build
/// without skins, the lite, shows them), and drawn the same at each time; between the clip's start
/// and its end the bar bends.
#[test]
fn an_fbx_rig_moves_as_its_glb() {
    let read = |name: &str| std::fs::read(assets().join(name)).unwrap();
    for model in [zuri_import::fbx(&read("rig.fbx"), None).unwrap(), zuri_import::gltf(&read("rig.glb"), None).unwrap()] {
        let sk = model.mesh.skeleton.as_ref().unwrap();
        assert!(sk.clips.len() == 1 && (sk.clips[0].duration - 1.0).abs() < 0.05, "{:?}", sk.clips.iter().map(|c| (&c.name, c.duration)).collect::<Vec<_>>());
        let rest = zuri_core::model::posed(&model.mesh, 0, 0.0).unwrap();
        assert!(rest.pos.iter().zip(&model.mesh.pos).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)), "at rest where bound");
    }
    // (Silhouettes: their colors are each format's default, with no material in the scene.)
    let shape = |file: &str, t: f32| -> Vec<bool> {
        render(&zuri_import::import_file(&assets().join(file)).unwrap(), 128, 128, t).chunks(4).map(|p| p[3] > 128).collect()
    };
    let apart = |a: &[bool], b: &[bool]| a.iter().zip(b).filter(|(x, y)| x != y).count();
    // (Blender's glTF has its frame 1 at 1/24 s, its FBX at 0: the GLB a frame later.)
    for t in [0.0, 0.5, 0.95] {
        let (fbx, glb) = (shape("rig.fbx", t), shape("rig.glb", t + 1.0 / 24.0));
        assert!(apart(&fbx, &glb) < 40, "at {t}: {} pixels apart", apart(&fbx, &glb));
    }
    assert!(apart(&shape("rig.fbx", 0.0), &shape("rig.fbx", 0.95)) > 400, "it bends");
}

/// A shape key from Blender (`scripts/make-morph-fixture.py`) as a glTF morph target: the bar comes
/// in with one morph and no joints, its clip a channel of the morph's weight; at the clip's end
/// its top has moved up (1 of its 2, framed) and its foot not; drawn, it grows.
#[test]
fn a_gltf_morph_target_moves_its_vertices() {
    let model = zuri_import::gltf(&std::fs::read(assets().join("morph.glb")).unwrap(), None).unwrap();
    let sk = model.mesh.skeleton.as_ref().unwrap();
    // (Named as its shape key, from the mesh's `targetNames`, as the FBX's blend shape is.)
    assert_eq!((sk.joints.len(), sk.morphs.len(), sk.morphs[0].name.as_str(), sk.clips.len(), sk.clips[0].channels[0].what), (0, 1, "tall", 1, 3));
    let (rest, end) = (zuri_core::model::posed(&model.mesh, 0, 0.0).unwrap(), zuri_core::model::posed(&model.mesh, 0, 2.0).unwrap());
    let height = |m: &zuri_core::model::Mesh| m.pos.iter().map(|v| v[1]).fold(f32::MIN, f32::max) - m.pos.iter().map(|v| v[1]).fold(f32::MAX, f32::min);
    assert!((height(&end) / height(&rest) - 1.5).abs() < 1e-3, "2 high to 3: {} to {}", height(&rest), height(&end));
    let foot = |m: &zuri_core::model::Mesh| m.pos.iter().map(|v| v[1]).fold(f32::MAX, f32::min);
    assert!((foot(&end) - foot(&rest)).abs() < 1e-4);
    let shape =
        |t: f32| -> Vec<bool> { render(&zuri_import::import_file(&assets().join("morph.glb")).unwrap(), 128, 128, t).chunks(4).map(|p| p[3] > 128).collect() };
    let (start, grown) = (shape(0.0), shape(0.99));
    assert!(grown.iter().filter(|c| **c).count() > start.iter().filter(|c| **c).count() + 100, "drawn, it grows");
}

/// A morph target's normal moves on a node scaled 100 (a centimetre file): the node's scale is
/// taken out of them as out of the normals, so at full weight the normal is the base's and its
/// move mixed evenly, not mostly the move.
#[test]
fn a_morphs_normals_are_not_scaled_by_its_node() {
    let mut buffer = Vec::new();
    for v in [0f32, 0., 0., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 1., 0., 0., 1., 0., 1., 0., 0., 1., 0., 0., 1., 0.] {
        buffer.extend(v.to_le_bytes()); // positions, normals, the target's normal moves: 36 each
    }
    let view = |at: usize| serde_json::json!({ "buffer": 0, "byteOffset": at, "byteLength": 36 });
    let accessor = |v: usize| serde_json::json!({ "bufferView": v, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 1] });
    let gltf = serde_json::json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": [{ "mesh": 0, "scale": [100, 100, 100] }],
        "meshes": [{ "weights": [1], "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1 }, "targets": [{ "NORMAL": 2 }] }] }],
        "buffers": [{ "byteLength": 108, "uri": format!("data:application/octet-stream;base64,{}", zuri_core::json::base64_encode(&buffer)) }],
        "bufferViews": [view(0), view(36), view(72)], "accessors": [accessor(0), accessor(1), accessor(2)] })
    .to_string();
    let model = zuri_import::gltf(gltf.as_bytes(), None).unwrap();
    let normal = zuri_core::model::posed(&model.mesh, 0, 0.0).unwrap().nrm[0];
    let half = std::f32::consts::FRAC_1_SQRT_2;
    assert!(normal.iter().zip([0.0, half, half]).all(|(a, b)| (a - b).abs() < 1e-3), "{normal:?}");
}

/// The same shape key as an FBX blend shape (`scripts/make-morph-fixture.py` writes both): one morph
/// named as the key, its weight's keys (FBX's DeformPercent, 0 to 100) as a weight channel; at
/// the end 2 high to 3 as the GLB; drawn the same as the GLB at each time.
#[test]
fn an_fbx_blend_shape_moves_as_its_glb() {
    let model = zuri_import::fbx(&std::fs::read(assets().join("morph.fbx")).unwrap(), None).unwrap();
    let sk = model.mesh.skeleton.as_ref().unwrap();
    assert_eq!((sk.joints.len(), sk.morphs.len(), sk.morphs[0].name.as_str(), sk.clips.len(), sk.clips[0].channels[0].what), (0, 1, "tall", 1, 3));
    let height = |m: &zuri_core::model::Mesh| m.pos.iter().map(|v| v[1]).fold(f32::MIN, f32::max) - m.pos.iter().map(|v| v[1]).fold(f32::MAX, f32::min);
    let (rest, end) = (zuri_core::model::posed(&model.mesh, 0, 0.0).unwrap(), zuri_core::model::posed(&model.mesh, 0, 2.0).unwrap());
    assert!((height(&end) / height(&rest) - 1.5).abs() < 1e-3, "2 high to 3: {} to {}", height(&rest), height(&end));
    let shape = |file: &str, t: f32| -> Vec<bool> {
        render(&zuri_import::import_file(&assets().join(file)).unwrap(), 128, 128, t).chunks(4).map(|p| p[3] > 128).collect()
    };
    // (Blender's glTF has its frame 1 at 1/24 s, its FBX at 0: the GLB a frame later.)
    for t in [0.0, 0.5, 0.95] {
        let (fbx, glb) = (shape("morph.fbx", t), shape("morph.glb", t + 1.0 / 24.0));
        let apart = fbx.iter().zip(&glb).filter(|(a, b)| a != b).count();
        assert!(apart < 40, "at {t}: {apart} pixels apart");
    }
}

/// A Model drawn on the GPU (`set_models_drawn`): recorded, the frame has it as an image of no
/// pixels of twice its box, keyed as its request; the request's corners (three texels each) are
/// its 1,646 triangles, each corner's clip x and y within the box and z within depth's range,
/// w its depth; and the box is where the CPU draws the model.
#[test]
fn a_model_drawn_on_the_gpu_is_a_request_where_the_cpu_draws_it() {
    let source = zuri_import::import_file(&assets().join("rings.glb")).unwrap();
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let (w, h) = (256u32, 256u32);
    let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    let drawn: Vec<(u32, u32)> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|(x, y)| px[((y * w + x) * 4 + 3) as usize] > 0).collect();
    let across = drawn.iter().map(|p| p.0).max().unwrap() - drawn.iter().map(|p| p.0).min().unwrap() + 1;
    let down = drawn.iter().map(|p| p.1).max().unwrap() - drawn.iter().map(|p| p.1).min().unwrap() + 1;

    inst.set_models_drawn(4096);
    let (mut raster, mut stream) = (Raster::default(), raster::Stream::default());
    inst.render_with(&mut raster::Recorder::new(&mut raster, &mut stream, w, h), view);
    let requests = inst.model_requests();
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    let image = stream.images.iter().find(|i| i.3.map(|s| s.0) == Some(request.key)).expect("an image keyed as the request");
    assert!(image.0.is_empty() && (image.1, image.2) == (request.width, request.height));
    assert_eq!(request.corners.len(), 1646 * 3 * 12);
    for c in request.corners.chunks(12) {
        let (x, y, z, d) = (c[0] / c[3], c[1] / c[3], c[2] / c[3], c[3]);
        assert!(x.abs() <= 1.0 + 1e-4 && y.abs() <= 1.0 + 1e-4 && (0.0..1.0).contains(&z) && d > 0.0, "{c:?}");
    }
    // (The box holds what the CPU draws, a pixel to spare at most a side.)
    let (bw, bh) = (request.width / 2, request.height / 2);
    assert!(bw >= across && bw <= across + 2 && bh >= down && bh <= down + 2, "box {bw} x {bh}, drawn {across} x {down}");

    // A render (a thumbnail, say) leaves the record's requests, the corners a host holds, as they were.
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    assert_eq!(inst.model_requests().len(), 1);
    // Past what the host's GPU holds (4096 a side here, twice the box), the CPU draws it.
    let big = 2500u32;
    let view = inst.fit(Fit::Contain, 0.5, 0.5, big as f32, big as f32);
    let mut stream = raster::Stream::default();
    inst.render_with(&mut raster::Recorder::new(&mut raster, &mut stream, big, big), view);
    assert!(inst.model_requests().is_empty() && stream.images.iter().any(|i| !i.0.is_empty() && i.3.is_none()), "on the CPU, its pixels in the stream");
}

#[test]
fn imported_models_render_the_same_picture() {
    let frames: Vec<Vec<u8>> =
        ["rings.fbx", "rings.glb", "rings.obj"].iter().map(|f| render(&zuri_import::import_file(&assets().join(f)).unwrap(), 256, 256, 0.5)).collect();
    let covered = frames[0].chunks(4).filter(|p| p[3] > 0).count();
    assert!(covered > 256 * 256 / 5, "the model fills a good part of the viewport, got {covered} px");
    // (glTF's colors are linear, and so lighter than the same numbers in the other two: there,
    // what is covered.)
    for (other, from) in [(&frames[1], 3), (&frames[2], 0)] {
        let off = frames[0].iter().zip(other).enumerate().filter(|(at, (a, b))| at % 4 >= from && a.abs_diff(**b) > 24).count();
        assert!(off * 100 < frames[0].len(), "{off} channel values differ between importers");
    }
    let light = |frame: &[u8]| frame.chunks(4).map(|p| u64::from(p[1])).sum::<u64>();
    assert!(light(&frames[1]) > light(&frames[0]));
    // The turntable animation actually turns the model.
    let later = render(&zuri_import::import_file(&assets().join("rings.glb")).unwrap(), 256, 256, 1.5);
    assert!(frames[1] != later);
}

#[test]
fn svg_shapes_fills_strokes_and_gradients() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100" viewBox="0 0 200 100">
      <defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs>
      <rect x="10" y="10" width="80" height="80" fill="#00cc66"/>
      <g transform="translate(100 0)" opacity="0.5"><circle id="dot" cx="50" cy="50" r="30" fill="#000000"/></g>
      <rect x="110" y="80" width="80" height="12" fill="url(#g)" stroke="#ffffff" stroke-width="2"/>
    </svg>"##;
    let dir = std::env::temp_dir().join("zuri-import-test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("art.svg"), svg).unwrap();
    let source = zuri_import::import_file(&dir.join("art.svg")).unwrap();
    assert!(source.contains("\"name\": \"dot\""), "ids become names");
    // (A browser mixes an SVG's stops as they are: toward a transparent white, white.)
    assert!(source.contains("\"straight\": true"), "{source}");
    let px = render(&source, 200, 100, 0.0);
    assert_eq!(pixel(&px, 200, 50, 50), [0x00, 0xcc, 0x66, 0xff]);
    assert_eq!(pixel(&px, 200, 150, 50), [0, 0, 0, 128], "group transform and opacity are applied");
    assert_eq!(pixel(&px, 200, 5, 5)[3], 0);
    let (left, right) = (pixel(&px, 200, 116, 86), pixel(&px, 200, 184, 86));
    assert!(left[0] > 200 && left[2] < 60 && right[2] > 200 && right[0] < 60, "gradient runs red to blue: {left:?} {right:?}");
    assert_eq!(pixel(&px, 200, 150, 80)[..3], [255, 255, 255], "stroke is centred on the rectangle edge");
}

/// An SVG as its imported source, and the Node in it called `name` (its properties).
fn imported(svg: &str, name: &str) -> (String, serde_json::Value) {
    let dir = std::env::temp_dir().join("zuri-import-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("groups.svg");
    std::fs::write(&path, format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">{svg}</svg>"##)).unwrap();
    let source = zuri_import::import_file(&path).unwrap();
    fn find(node: &serde_json::Value, name: &str) -> Option<serde_json::Value> {
        if node["name"] == name {
            return Some(node.clone());
        }
        node["children"].as_array()?.iter().find_map(|child| find(child, name))
    }
    let mut node = find(&serde_json::from_str(&source).unwrap(), name).unwrap_or_else(|| panic!("no {name} in {source}"));
    node.as_object_mut().unwrap().remove("children");
    (source, node)
}

#[test]
fn svg_groups_keep_their_transforms_to_animate() {
    let covered = |source: &str, x: u32, y: u32| pixel(&render(source, 200, 200, 0.0), 200, x, y)[3];
    // A bar turned 30 degrees about its middle: a Node there, with that rotation, and the
    // bar about it. Turned back in the source (as a key would), the bar lies level.
    let (source, spin) = imported(r##"<g id="spin" transform="rotate(30 100 100)"><rect x="60" y="80" width="80" height="40" fill="#ee3333"/></g>"##, "spin");
    assert_eq!(spin, serde_json::json!({ "type": "Node", "name": "spin", "x": 100.0, "y": 100.0, "rotation": 30.0 }));
    assert_eq!([covered(&source, 120, 125), covered(&source, 120, 85)], [255, 0], "turned");
    let level = source.replace(r#""rotation": 30.0"#, r#""rotation": 0"#);
    assert_eq!([covered(&level, 120, 125), covered(&level, 120, 85)], [0, 255], "level");

    // A mirror is a scale below nothing, with no turn; the triangle is on the other side.
    let (source, mirror) =
        imported(r##"<g id="mirror" transform="translate(200 0) scale(-1 1)"><path d="M20 20 L120 40 L40 160 Z" fill="#cc8800"/></g>"##, "mirror");
    assert_eq!(mirror, serde_json::json!({ "type": "Node", "name": "mirror", "x": 130.0, "y": 90.0, "scaleX": -1.0 }));
    assert_eq!([covered(&source, 140, 73), covered(&source, 60, 73)], [255, 0]);

    // A hand of a clock turns about the clock's middle, not its own: the Node is at the
    // point the transform leaves where it is.
    let hand = r##"<g id="hand" transform="rotate(30 100 100)"><rect x="98" y="30" width="4" height="70" fill="#000000"/></g>"##;
    assert_eq!(imported(hand, "hand").1, serde_json::json!({ "type": "Node", "name": "hand", "x": 100.0, "y": 100.0, "rotation": 30.0 }));
    // So it is inside a clock that is a Node itself (at the middle of its face, which is
    // where the hand turns: the hand is at nothing from it). A matrix written to four
    // decimals is still a turn and a scale, and a scale beyond what a number holds is refused.
    let clock = format!(r##"<g id="clock" transform="translate(10 10)"><circle cx="100" cy="100" r="80" fill="#ffffff"/>{hand}</g>"##);
    assert_eq!(imported(&clock, "hand").1, serde_json::json!({ "type": "Node", "name": "hand", "rotation": 30.0 }));
    for (matrix, scale) in [("0.8660 0.5 -0.3536 0.6124", 0.70715), ("0.0866 0.05 -0.0354 0.0612", 0.0707)] {
        // (Its name has "null" in it, which is a name like another.)
        let written = imported(&format!(r##"<g id="Null 1" transform="matrix({matrix} 0 0)"><rect width="50" height="50"/></g>"##), "Null 1").1;
        assert_eq!((written["rotation"].as_f64().map(f64::round), &written["scaleY"]), (Some(30.0), &serde_json::json!(scale)), "{matrix}");
    }
    // A lean is a lean however small the drawing: it is not said as a turn.
    let small =
        imported(r##"<g id="small" transform="scale(0.001) skewX(10)"><rect width="900" height="900"/><rect width="500" height="500"/></g>"##, "small").1;
    assert_eq!(small, serde_json::json!({ "type": "Node", "name": "small" }));
    let huge = r##"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><g id="a" transform="scale(1e20)"><g id="b" transform="scale(1e20)"><rect width="1" height="1"/><rect width="2" height="1"/></g></g></svg>"##;
    let path = std::env::temp_dir().join("zuri-import-test").join("huge.svg");
    std::fs::write(&path, huge).unwrap();
    assert!(zuri_import::import_file(&path).unwrap_err().0.contains("too large"));

    // A group in a group, each with its own; the square is where the two put it (its
    // middle at 40 + 60 cos 20 - 30 sin 20 across and 30 + 60 sin 20 + 30 cos 20 down).
    let nested = r##"<g transform="translate(40 30)"><g id="in" transform="rotate(20) scale(1.5 0.75)"><rect x="10" y="10" width="60" height="60" fill="#33aa33"/></g></g>"##;
    let (source, inner) = imported(nested, "in");
    assert_eq!([&inner["rotation"], &inner["scaleX"], &inner["scaleY"]], [20.0, 1.5, 0.75].map(|v| serde_json::json!(v)).each_ref());
    assert_eq!([covered(&source, 86, 79), covered(&source, 40, 30), covered(&source, 130, 60)], [255, 0, 0]);

    // An element with a transform of its own is one Shape that says it, by its own name;
    // so is what a `use` places. A group that says nothing leaves no Node.
    let elements = r##"<defs><rect id="tile" width="40" height="40" fill="#aa5500"/></defs><use href="#tile" transform="translate(120 120) rotate(45)"/>
      <g><rect id="bar" transform="rotate(30 60 60)" opacity="0.5" x="20" y="50" width="80" height="20" fill="#ee3333"/></g>"##;
    let (source, bar) = imported(elements, "bar");
    assert_eq!(bar, serde_json::json!({ "type": "Shape", "name": "bar", "x": 60.0, "y": 60.0, "rotation": 30.0, "opacity": 0.5 }));
    assert_eq!((source.contains("\"Node\""), source.contains("\"rotation\": 45.0"), covered(&source, 120, 140)), (false, true, 255), "{source}");
    // (The tile's turn leaves a point still that is far from it: it is at its own middle.)
    assert!(source.contains("\"y\": 148.284"), "{source}");
    // A Node is at the middle of all it holds, as the groups inside it place that.
    let (_, pair) = imported(
        r##"<g id="pair" transform="translate(10 10)"><g transform="translate(100 0)"><rect width="20" height="20"/></g><rect width="20" height="20"/></g>"##,
        "pair",
    );
    assert_eq!(pair, serde_json::json!({ "type": "Node", "name": "pair", "x": 70.0, "y": 20.0 }));

    // Under a large scale the points and the widths are written finer: a hairline in a
    // drawing one unit across is still there.
    let hairline = r##"<g id="big" transform="scale(2000)"><path d="M0.01012 0.01049 L0.08038 0.01021 L0.04049 0.08049 Z" fill="none" stroke="#000000" stroke-width="0.0004"/></g>"##;
    let (source, _) = imported(hairline, "big");
    assert!(source.contains("\"thickness\": 0.0004"), "{source}");

    // A Node cannot lean: the lean goes into the points, the Node keeps its name and its
    // opacity, and the picture is the same (the circle's middle is 150 * tan 25 further on).
    // A group inside it has the lean put into its own matrix, which then cannot be said
    // either: its bar is where the lean of what is turned puts it (its middle at 98, 80).
    let leaning = r##"<g id="lean" transform="skewX(25)" opacity="0.5"><circle cx="60" cy="150" r="25" fill="#009999"/>
      <g transform="translate(10 20) rotate(10)"><rect x="20" y="20" width="80" height="60" fill="#990099"/></g></g>"##;
    let (source, lean) = imported(leaning, "lean");
    assert_eq!(lean, serde_json::json!({ "type": "Node", "name": "lean", "opacity": 0.5 }));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!([pixel(&px, 200, 130, 150), pixel(&px, 200, 130, 80)], [[0, 0x99, 0x99, 128], [0x99, 0, 0x99, 128]]);

    // A stroke under an uneven scale is stretched with its shape, as SVG has it: a ring
    // of 6 is 12 wide at its sides and 3 at its top.
    let (source, _) =
        imported(r##"<g id="wide" transform="translate(100 100) scale(2 0.5)"><circle r="30" fill="none" stroke="#0066cc" stroke-width="6"/></g>"##, "wide");
    assert_eq!([covered(&source, 35, 100), covered(&source, 45, 100), covered(&source, 100, 85), covered(&source, 100, 88)], [255, 255, 255, 0]);
}

/// The parts of a Lottie file, for the tests of its importer.
mod lot {
    pub use serde_json::{json, Value};
    pub const RED: [f64; 3] = [1.0, 0.0, 0.0];
    pub const GREEN: [f64; 3] = [0.0, 1.0, 0.0];
    pub const BLUE: [f64; 3] = [0.0, 0.0, 1.0];
    /// A property that is not keyed.
    pub fn v(k: impl Into<Value>) -> Value {
        json!({ "a": 0, "k": k.into() })
    }
    /// A property keyed from one value to another, evenly unless `ease` gives the curve's two handles.
    pub fn keyed(from: (f64, Value), to: (f64, Value), ease: Option<[f64; 4]>) -> Value {
        let [ox, oy, ix, iy] = ease.unwrap_or([0.0, 0.0, 1.0, 1.0]);
        json!({ "a": 1, "k": [{ "t": from.0, "s": from.1, "o": { "x": [ox], "y": [oy] }, "i": { "x": [ix], "y": [iy] } }, { "t": to.0, "s": to.1 }] })
    }
    /// A transform that only places.
    pub fn ks(p: [f64; 2]) -> Value {
        json!({ "p": v(p), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(100) })
    }
    pub fn fill(c: [f64; 3]) -> Value {
        json!({ "ty": "fl", "c": v(c), "o": v(100) })
    }
    pub fn rect(at: [f64; 2], size: f64) -> Value {
        json!({ "ty": "rc", "p": v(at), "s": v([size, size]), "r": v(0) })
    }
    /// A shape layer that is there from frame 0 to frame 60.
    pub fn layer(p: [f64; 2], shapes: Value) -> Value {
        json!({ "ty": 4, "ip": 0, "op": 60, "st": 0, "ks": ks(p), "shapes": shapes })
    }
    /// A layer that is a square of 20.
    pub fn square(p: [f64; 2], c: [f64; 3]) -> Value {
        layer(p, json!([rect([0.0, 0.0], 20.0), fill(c)]))
    }
    pub fn with(mut layer: Value, key: &str, value: Value) -> Value {
        layer[key] = value;
        layer
    }
    /// A path with corners at `points`.
    pub fn corners(points: &[[f64; 2]]) -> Value {
        let none = vec![[0, 0]; points.len()];
        json!({ "c": true, "v": points, "i": none, "o": none })
    }
    /// A composition 200 by 200, 60 frames at 30 a second, written to a file and imported: the source, and what was not imported.
    pub fn imported(name: &str, assets: Value, layers: Value) -> (String, Vec<String>) {
        let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "assets": assets, "layers": layers });
        let dir = std::env::temp_dir().join("zuri-import-test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), lottie.to_string()).unwrap();
        zuri_import::import_with_notes(&dir.join(name)).unwrap()
    }
}

#[test]
fn a_lottie_animation_comes_in_with_its_layers_and_keys() {
    use lot::*;
    // 200 by 200, 60 frames at 30 a second. Each layer is a square of 20 somewhere of its own.
    let (red, green, blue) = (RED, GREEN, BLUE);
    let line = json!({ "c": false, "v": [[20, 60], [180, 60]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]] });
    let diamond = |half: f64| json!([corners(&[[100.0 - half, 20.0], [100.0, 20.0 - half], [100.0 + half, 20.0], [100.0, 20.0 + half]])]);
    let mut faded = layer([150.0, 140.0], json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(15), "ir": v(6), "r": v(0) }, fill(green)]));
    faded["ks"]["o"] = v(25);
    let mut turned = ks([100.0, 100.0]);
    (turned["r"], turned["o"]) = (v(90), v(0));
    let mut anchored = square([80.0, 190.0], [0.0, 1.0, 1.0]);
    anchored["ks"]["a"] = v([-20, 0]);
    // In the precomposition: a yellow square that eases from 30 to 170 along the bottom in
    // 20 frames, waits there for 5 and is at the top. The layer that shows it starts it at frame 30.
    let mut eased = square([0.0, 0.0], [1.0, 1.0, 0.0]);
    eased["ks"]["p"] = json!({ "a": 1, "k": [
        { "t": 0, "s": [30, 170], "o": { "x": [0.333], "y": [0] }, "i": { "x": [0.667], "y": [1] } },
        { "t": 20, "s": [170, 170], "h": 1 }, { "t": 25, "s": [170, 10] } ] });
    let assets = json!([{ "id": "comp", "layers": [eased] }, { "id": "picture", "w": 10, "h": 6, "p": "data:image/png;base64,AAAA" }]);
    let layers = json!([
        // The first layer is on top: a red square over a blue one of 40.
        square([180.0, 100.0], red),
        // (Its white stroke comes before its fill: it is drawn over it.)
        layer([180.0, 100.0], json!([rect([0.0, 0.0], 40.0), { "ty": "st", "c": v([1, 1, 1]), "o": v(100), "w": v(6) }, fill(blue)])),
        // A star of five, 15 out and 6 in: a tip is up. Its layer is faded to a quarter.
        faded,
        // A null turned a quarter and faded to nothing, and a green square 50 along it: turned with it, and not faded.
        { "ty": 3, "ind": 7, "ip": 0, "op": 60, "ks": turned },
        with(square([50.0, 0.0], green), "parent", json!(7)),
        // One that comes in at frame 30.
        with(square([30.0, 30.0], blue), "ip", json!(30)),
        { "ty": 0, "refId": "comp", "ip": 0, "op": 60, "st": 30, "w": 200, "h": 200, "ks": ks([0.0, 0.0]) },
        // A white line across, trimmed to its first half.
        // (The trim comes after the group that has the line and its stroke: it cuts what is before it.)
        layer([0.0, 0.0], json!([{ "ty": "gr", "it": [{ "ty": "sh", "ks": v(line) }, { "ty": "st", "c": v([1, 1, 1]), "o": v(100), "w": v(6) },
            with(ks([0.0, 0.0]), "ty", json!("tr"))] }, { "ty": "tm", "s": v(0), "e": v(50), "o": v(0) }])),
        // A fill outside the group that the group of its square is in.
        layer([0.0, 0.0], json!([{ "ty": "gr", "it": [{ "ty": "gr", "it": [rect([160.0, 20.0], 20.0), with(ks([0.0, 0.0]), "ty", json!("tr"))] },
            with(ks([0.0, 0.0]), "ty", json!("tr"))] }, fill([1.0, 0.0, 1.0])])),
        // A matte that is a stroke and nothing filled, and what it would cut: the matte is not drawn, the other is (whole).
        // And one that the animation is over before it comes in.
        with(layer([130.0, 100.0], json!([rect([0.0, 0.0], 20.0), { "ty": "st", "c": v(red), "o": v(100), "w": v(4) }])), "td", json!(1)),
        with(square([130.0, 75.0], green), "tt", json!(1)),
        with(with(square([130.0, 100.0], red), "ip", json!(70)), "nm", json!("never")),
        anchored,
        // A diamond that grows from 2 to 15 either way.
        layer([0.0, 0.0], json!([{ "ty": "sh", "ks": { "a": 1, "k": [
            { "t": 0, "s": diamond(2.0), "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } }, { "t": 60, "s": diamond(15.0) } ] } }, fill(red)])),
        // Red, then blue from the middle on (two stops at one place: a hard edge), over a square of 40;
        // clear a tenth of the way along, where only the opacity has a stop, and fading out over the last fifth.
        layer([40.0, 120.0], json!([rect([0.0, 0.0], 40.0),
            { "ty": "gf", "t": 1, "s": v([-20, 0]), "e": v([20, 0]), "g": { "p": 4, "k": v([0.0, 1.0, 0.0, 0.0, 0.5, 1.0, 0.0, 0.0, 0.5, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.1, 0.0, 0.2, 1.0, 0.8, 1.0, 1.0, 0.0]) }, "o": v(100) }])),
        // A group that does nothing to what is in it: a small red square over a blue one of 30 in a group of its own.
        layer([60.0, 20.0], json!([{ "ty": "gr", "it": [rect([0.0, 0.0], 10.0), fill(red),
            { "ty": "gr", "it": [rect([0.0, 0.0], 30.0), fill(blue), with(ks([0.0, 0.0]), "ty", json!("tr"))] }, with(ks([0.0, 0.0]), "ty", json!("tr"))] }])),
        // Pictures: one in the file itself, shown twice, one in a file beside it, and one that is in neither.
        { "ty": 2, "refId": "picture", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) },
        { "ty": 2, "refId": "picture", "ip": 0, "op": 60, "ks": ks([50.0, 0.0]) },
        { "ty": 2, "refId": "nowhere", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) },
        { "ty": 0, "refId": "gone", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) },
        // A solid of 10 at the top left whose color is no color: black.
        { "ty": 1, "sw": 10, "sh": 10, "sc": "red", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) } ]);
    let (source, notes) = imported("parts.json", assets, layers);
    assert_eq!(
        notes,
        [
            "a precomposition that the file does not have, or one more than 16 deep",
            "a solid's color that is not written #rrggbb (it is black)",
            "an image that the file does not have"
        ]
    );
    let dir = std::env::temp_dir().join("zuri-import-test");
    // A picture is an asset of the document once, with its bytes, and an Image in its box wherever a layer shows it.
    let doc: Value = serde_json::from_str(&source).unwrap();
    assert_eq!(doc["children"][0], json!({ "type": "ImageAsset", "name": "picture", "width": 10.0, "height": 6.0, "bytes": "AAAA" }));
    assert_eq!((doc["children"].as_array().unwrap().len(), source.matches(r#""type": "Image""#).count()), (2, 2));
    assert!(source.contains(r#""asset": "picture""#) && source.contains(r#""x": 5.0"#) && source.contains(r#""y": 3.0"#), "{source}");
    // The diamond is closed, at its start and in its two keys; the line is not. A layer that never shows is not there.
    assert_eq!((source.matches(" Z\"").count(), source.contains("never")), (3, false));

    let at = |frame: f32| render(&source, 200, 200, frame / 30.0);
    let (start, later, end) = (at(15.0), at(35.0), at(54.0));
    let is = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y).map(|c| (c > 127) as u8);
    let (none, yellow) = ([0, 0, 0, 0], [1, 1, 0, 1]);
    assert_eq!([is(&start, 180, 100), is(&start, 195, 100)], [[1, 0, 0, 1], [0, 0, 1, 1]], "the first layer is on top");
    assert_eq!(is(&start, 162, 115), [1, 1, 1, 1], "a stroke that comes before a fill is over it");
    assert_eq!([is(&start, 150, 128), is(&start, 150, 152)], [[0, 1, 0, 0], none], "a star has a tip up, and its layer is faded");
    assert_eq!([is(&start, 100, 150), is(&start, 150, 100)], [[0, 1, 0, 1], none], "a parent's turn is the child's, its fading is not");
    assert_eq!([is(&start, 30, 30), is(&later, 30, 30)], [none, [0, 0, 1, 1]], "a layer is there from its in point");
    // The precomposition: before it starts, what is in it has not come in; then eased (a
    // straight run would have the square about 65 at this frame, and it is about 48); then held.
    assert_eq!([is(&start, 30, 170), is(&later, 42, 170), is(&later, 70, 170)], [none, yellow, none]);
    assert_eq!([is(&end, 170, 170), is(&end, 170, 42)], [yellow, none], "a held key waits");
    assert_eq!([is(&start, 60, 60), is(&start, 140, 60)], [[1, 1, 1, 1], none], "the stroke is trimmed to half");
    assert_eq!(is(&start, 160, 20), [1, 0, 1, 1], "a fill paints the shapes of the groups before it");
    assert_eq!([is(&start, 130, 100), is(&start, 130, 75)], [none, none], "a matte is not drawn; one of a stroke alone cuts by its stroke");
    assert_eq!(is(&start, 5, 5), [0, 0, 0, 1], "a solid whose color cannot be read is black");
    assert_eq!([is(&start, 105, 190), is(&start, 85, 190)], [[0, 1, 1, 1], none], "the anchor is what is at the position");
    assert_eq!([is(&start, 110, 20), is(&end, 110, 20)], [none, [1, 0, 0, 1]], "a keyed path morphs");
    assert_eq!([is(&start, 37, 120), is(&start, 43, 120)], [[1, 0, 0, 1], [0, 0, 1, 1]], "the gradient is red, then blue, with a hard edge");
    assert_eq!(
        [is(&start, 21, 120), is(&start, 24, 120), is(&start, 30, 120)],
        [[1, 0, 0, 1], [1, 0, 0, 0], [1, 0, 0, 1]],
        "an opacity stop between the colors"
    );
    assert_eq!(is(&start, 58, 120), [0, 0, 1, 0], "a color stop has the opacity that is at its place");
    assert_eq!([is(&start, 60, 20), is(&start, 72, 20)], [[1, 0, 0, 1], [0, 0, 1, 1]], "a group without a transform keeps the order of what is in it");

    // What is written for the rest: a stroke's ends, corners, dashes and trim (all paths
    // at once unless the file says one after another), a fill's rule, a color of 0 to
    // 255 from an old file, and an opacity that is keyed as the alpha of the color. An
    // old file says that a path is closed beside the path, not in it.
    let corner = json!({ "v": [[0, 0], [10, 0], [10, 10]], "i": [[0, 0], [0, 0], [0, 0]], "o": [[0, 0], [0, 0], [0, 0]] });
    let styles = json!({ "fr": 30, "ip": 10, "op": 40, "w": 100, "h": 100, "layers": [layer([0.0, 0.0], json!([{ "ty": "sh", "closed": true, "ks": v(corner) },
        { "ty": "tm", "s": v(25), "e": v(75), "o": v(90), "m": 2 },
        { "ty": "st", "c": v([255, 128, 0]), "o": v(50), "lc": 2, "lj": 3,
          "w": { "a": 1, "k": [{ "t": 10, "s": [3], "e": [5], "h": 1 }, { "t": 20, "s": [5], "h": 1 }, { "t": 30 }, { "t": 40, "s": [7], "e": [9] }, { "t": 50 }] },
          "d": [{ "n": "d", "v": v(4) }, { "n": "g", "v": v(2) }, { "n": "o", "v": v(1) }] },
        { "ty": "fl", "r": 2, "c": v([0, 0, 1]), "o": { "a": 1, "k": [{ "t": 10, "s": [100], "h": 1 }, { "t": 25, "s": [0] }] } } ])),
        layer([0.0, 0.0], json!([{ "ty": "tm", "s": v(25), "e": v(75), "o": v(0) }, rect([50.0, 50.0], 20.0), { "ty": "st", "c": v([1, 1, 1]), "o": v(100), "w": v(2) },
            { "ty": "gf", "t": 2, "s": v([0, 0]), "e": v([3, 4]), "g": { "p": 2, "k": v([0, 1, 1, 1, 1, 0, 0, 0]) }, "o": v(100) }]))] });
    std::fs::write(dir.join("styles.json"), styles.to_string()).unwrap();
    let (source, notes) = zuri_import::import_with_notes(&dir.join("styles.json")).unwrap();
    assert_eq!(notes, ["a trim on a fill (strokes are trimmed)"]);
    let source: Value = serde_json::from_str(&source).unwrap();
    // (The second layer of the file is under the first: it is written first. Its trim comes before its shape, and cuts nothing.)
    let under = &source["children"][0]["children"][0]["children"];
    assert_eq!(under[2], json!({ "type": "Stroke", "color": "#ffffff", "thickness": 2.0 }));
    // (A round gradient is as wide as from its start to its end.)
    assert_eq!(
        under[1],
        json!({ "type": "Fill", "children": [{ "type": "RadialGradient", "radius": 5.0, "straight": true, "children": [
            { "type": "GradientStop", "position": 0.0, "color": "#ffffff" }, { "type": "GradientStop", "position": 1.0, "color": "#000000" }] }] })
    );
    let shape = &source["children"][0]["children"][1]["children"];
    assert_eq!(shape[0], json!({ "type": "Path", "d": "M0 0 C0 0 10 0 10 0 C10 0 10 10 10 10 C10 10 0 0 0 0 Z" }));
    assert_eq!(shape[1], json!({ "type": "Fill", "name": "fill 1", "color": "#0000ff", "fillRule": "evenodd" }));
    assert_eq!(
        shape[2],
        json!({ "type": "Stroke", "name": "stroke 2", "color": "#ff800080", "thickness": 3.0, "cap": "round", "join": "bevel", "dash": 4.0, "gap": 2.0, "dashOffset": 1.0,
            "trimStart": 0.25, "trimEnd": 0.75, "trimOffset": 0.25 })
    );
    // (The animation starts at the file's frame 10: that is its frame 0.)
    let tracks = &source["children"][0]["children"][2]["children"];
    assert_eq!(
        tracks[0],
        json!({ "type": "Track", "target": "fill 1", "property": "color",
            "children": [{ "type": "Key", "frame": 0.0, "colorValue": "#0000ff", "interp": "hold" }, { "type": "Key", "frame": 15.0, "colorValue": "#0000ff00" }] })
    );
    // A key of an old file that has no value is where the one before ends, or where that one is when it holds.
    let widths: Vec<f64> = tracks[1]["children"].as_array().unwrap().iter().map(|key| key["value"].as_f64().unwrap()).collect();
    assert_eq!((tracks[1]["target"].as_str(), widths), (Some("stroke 2"), vec![3.0, 5.0, 5.0, 7.0, 9.0]));
    assert_eq!(source["children"][0]["children"][2]["duration"], 30.0);

    // A precomposition that holds itself four times over is cut short, and said to be.
    let ring = json!({ "fr": 30, "ip": 0, "op": 30, "w": 10, "h": 10, "assets": [{ "id": "c", "layers": vec![json!({ "ty": 0, "refId": "c", "ip": 0, "op": 30 }); 4] }],
        "layers": [{ "ty": 0, "refId": "c", "ip": 0, "op": 30 }] });
    std::fs::write(dir.join("ring.json"), ring.to_string()).unwrap();
    let notes = zuri_import::import_with_notes(&dir.join("ring.json")).unwrap().1;
    assert!(notes.iter().any(|note| note.starts_with("layers beyond")), "{notes:?}");

    std::fs::write(dir.join("other.json"), r#"{ "zuri": 1, "children": [] }"#).unwrap();
    assert!(zuri_import::import_file(&dir.join("other.json")).unwrap_err().0.contains("not a Lottie animation"));
}

#[test]
fn a_lottie_layer_keeps_its_blend_mode() {
    use lot::*;
    // A red square that multiplies (`bm` 1) over a blue one 10 to its left: black where they
    // overlap, each as it is elsewhere.
    let layers = json!([with(square([100.0, 100.0], RED), "bm", json!(1)), square([90.0, 100.0], BLUE)]);
    let (source, notes) = imported("blend.json", json!([]), layers);
    let px = render(&source, 200, 200, 0.0);
    let at = |x, y| pixel(&px, 200, x, y);
    assert_eq!((at(95, 100), at(105, 100), at(85, 100), notes.len()), ([0, 0, 0, 255], [255, 0, 0, 255], [0, 0, 255, 255], 0), "{notes:?} {source}");
    // (Of a layer that draws two things, each blends on its own: said. Of a hidden one, nothing.)
    let two = layer([100.0, 100.0], json!([rect([0.0, 0.0], 20.0), fill(RED), rect([30.0, 0.0], 20.0), fill(BLUE)]));
    let hidden = with(with(square([100.0, 100.0], RED), "bm", json!(3)), "hd", json!(true));
    let (_, notes) = imported("blend.json", json!([]), json!([with(two, "bm", json!(2)), hidden]));
    assert_eq!(notes, ["blend modes of layers that draw more than one thing, a picture, or what blends in a way of its own (each shape blends on its own, as itself; a picture as it is)"]);
    // (A precomposition that screens one shape that multiplies: it multiplies, said.)
    let inner = json!([{ "id": "inner", "layers": [with(square([100.0, 100.0], RED), "bm", json!(1))] }]);
    let precomp = json!([{ "ty": 0, "refId": "inner", "ip": 0, "op": 60, "w": 200, "h": 200, "ks": ks([0.0, 0.0]), "bm": 2 }]);
    let (source, notes) = imported("blend.json", inner, precomp);
    assert_eq!((notes, source.contains("multiply")), (vec!["blend modes of layers that draw more than one thing, a picture, or what blends in a way of its own (each shape blends on its own, as itself; a picture as it is)".to_string()], true), "{source}");
    // (Add, 16, Zuri has not: as normal, said. A mode written 1.0 is 1.)
    let layers = json!([with(square([100.0, 100.0], RED), "bm", json!(16)), with(square([20.0, 20.0], RED), "bm", json!(1.0))]);
    let (source, notes) = imported("blend.json", json!([]), layers);
    assert_eq!((notes, source.matches("multiply").count()), (vec!["blend modes of layers that Zuri has not (add, hard mix): as normal".to_string()], 1));
}

#[test]
fn a_lottie_merge_paths_make_one_outline() {
    use lot::*;
    // Two squares of 20, the second 10 to the right of the first (at 100 and 110), merged by
    // `mode` and filled red: the first's left half (95), where they overlap (105), the second's
    // right half (115).
    let merged = |mode: u64, before: Value| {
        let shapes = json!([rect([0.0, 0.0], 20.0), before, rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": mode }, fill(RED)]);
        let (source, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], shapes)]));
        let px = render(&source, 200, 200, 0.0);
        let red = |x| pixel(&px, 200, x, 100) == [255, 0, 0, 255];
        ([red(95), red(105), red(115)], notes, source)
    };
    let none = json!({ "ty": "tr" });
    // (Subtract is the first less the rest, as Skottie's; with two, as lottie-android's too.)
    for (mode, drawn) in [(1, [true; 3]), (2, [true; 3]), (3, [true, false, false]), (4, [false, true, false]), (5, [true, false, true])] {
        let (drawn_here, notes, source) = merged(mode, none.clone());
        assert_eq!((drawn_here, notes.len()), (drawn, 0), "mode {mode}: {notes:?} {source}");
    }
    // (A fill before them paints nothing, as Skottie's.)
    let (drawn, _, source) = merged(3, fill(BLUE));
    assert!(drawn[0] && !source.contains("#0000ff"), "{source}");
    // Of a shape that is keyed (the first, from 0 to 5 across in a second): the outline at each
    // frame. The first less the second is 90 to 100 at the start, 95 to 100 at the end.
    let moving = json!([{ "ty": "rc", "p": keyed((0.0, json!([0, 0])), (30.0, json!([5, 0])), None), "s": v([20, 20]), "r": v(0) },
        rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3 }, fill(RED)]);
    let (source, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], moving)]));
    zuri_import::build(&source, &assets()).unwrap();
    let red = |source: &str, seconds: f32, x: u32| pixel(&render(source, 200, 200, seconds), 200, x, 100) == [255, 0, 0, 255];
    let at = |s: f32| [red(&source, s, 93), red(&source, s, 97), red(&source, s, 102)];
    assert_eq!((at(0.0), at(1.0), notes.len()), ([true, true, false], [false, true, false], 0), "{source}");
    // (So of a shape whose place is a slot's that is keyed.)
    let slotted = json!([{ "ty": "rc", "p": { "sid": "place", "a": 0, "k": [0, 0] }, "s": v([20, 20]), "r": v(0) }, rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3 }, fill(RED)]);
    let file = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [layer([100.0, 100.0], slotted)],
        "slots": { "place": { "p": keyed((0.0, json!([0, 0])), (30.0, json!([5, 0])), None) } } });
    let (source, _) = import_bytes("slotted.json", file.to_string().as_bytes()).unwrap();
    assert_eq!([red(&source, 0.0, 93), red(&source, 1.0, 93)], [true, false], "{source}");
    // (So of a path keyed: the same square, as points.)
    let square = |x: f64| json!([corners(&[[x - 10.0, -10.0], [x + 10.0, -10.0], [x + 10.0, 10.0], [x - 10.0, 10.0]])]);
    let path = json!([{ "ty": "sh", "ks": keyed((0.0, square(0.0)), (30.0, square(5.0)), None) }, rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3 }, fill(RED)]);
    let (source, _) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], path)]));
    assert_eq!([red(&source, 0.0, 93), red(&source, 1.0, 93), red(&source, 1.0, 97)], [true, false, true], "{source}");
    let said = "merge paths of shapes that are trimmed, rounded or offset from outside, or of groups before them (the shapes are painted as they are)";
    // (Where a trim after them cuts the shapes: the shapes as they are, said.)
    let trimmed =
        json!([rect([0.0, 0.0], 20.0), rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3 }, { "ty": "tm", "s": v(0), "e": v(50), "o": v(0) }, fill(RED)]);
    let (_, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], trimmed)]));
    assert!(notes.iter().any(|n| n == said), "{notes:?}");
    // (A keyed fill before them goes with its keys; a mode written 3.0 is 3.)
    let blink = json!({ "ty": "fl", "c": keyed((0.0, json!([0, 0, 1])), (30.0, json!([0, 1, 0])), None), "o": v(100) });
    let shapes = json!([rect([0.0, 0.0], 20.0), blink, rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3.0 }, fill(RED)]);
    let (source, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], shapes)]));
    zuri_import::build(&source, &assets()).unwrap();
    let px = render(&source, 200, 200, 0.0);
    assert_eq!((pixel(&px, 200, 95, 100), pixel(&px, 200, 105, 100), notes.len()), ([255, 0, 0, 255], [0; 4], 0), "{notes:?} {source}");
    // (Merge paths after merge paths take what those made as their first: (A less B) and C.)
    let three = json!([rect([0.0, 0.0], 20.0), rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 3 }, rect([40.0, 0.0], 10.0), { "ty": "mm", "mm": 2 }, fill(RED)]);
    let (source, _) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], three)]));
    let px = render(&source, 200, 200, 0.0);
    let red = |x| pixel(&px, 200, x, 100) == [255, 0, 0, 255];
    assert_eq!([red(95), red(105), red(140)], [true, false, true], "{source}");
    // (A group before them, whose transform does nothing: drawn as it is, said.)
    let grouped = json!([{ "ty": "gr", "it": [rect([40.0, 0.0], 10.0), fill(RED), with(ks([0.0, 0.0]), "ty", json!("tr"))] }, rect([0.0, 0.0], 20.0), { "ty": "mm", "mm": 2 }, fill(RED)]);
    let (source, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], grouped)]));
    assert_eq!((pixel(&render(&source, 200, 200, 0.0), 200, 140, 100), notes), ([255, 0, 0, 255], vec![said.to_string()]), "{source}");
    // (A mode Lottie has not: the shapes as they are, said.)
    let odd = json!([rect([0.0, 0.0], 20.0), rect([10.0, 0.0], 20.0), { "ty": "mm", "mm": 7 }, fill(RED)]);
    let (_, notes) = imported("merge.json", json!([]), json!([layer([100.0, 100.0], odd)]));
    assert_eq!(notes, ["merge paths of a mode Lottie has not (the shapes are painted as they are)"]);
}

#[test]
fn a_lottie_offset_grows_its_shapes() {
    use lot::*;
    // A square of 20 at 100, offset by `op`: what is red at 112 (in one grown by 5), at 97 and
    // 107 (in one shrunk by 5), and at the grown one's corner (114, 114).
    let offset = |square: Value, op: Value| {
        let (source, notes) = imported("offset.json", json!([]), json!([layer([100.0, 100.0], json!([square, op, fill(RED)]))]));
        let px = render(&source, 200, 200, 0.0);
        let red = |x, y| pixel(&px, 200, x, y) == [255, 0, 0, 255];
        ([red(112, 100), red(97, 100), red(107, 100), red(114, 114)], notes)
    };
    let op = |a: f64, lj: u64| json!({ "ty": "op", "a": v(a), "lj": lj, "ml": v(4) });
    let square = rect([0.0, 0.0], 20.0);
    // Grown by 5, mitred (its tip within 4 of the corner? 5 at a right angle is not: bevelled,
    // as lottie-web's); a limit of 10 keeps the mitre.
    assert_eq!(offset(square.clone(), op(5.0, 1)), ([true, true, true, false], vec![]));
    assert_eq!(offset(square.clone(), with(op(5.0, 1), "ml", v(10))).0, [true, true, true, true]);
    // Round and bevelled corners cut the corner.
    assert_eq!(offset(square.clone(), op(5.0, 2)).0, [true, true, true, false]);
    // Shrunk by 5: 95 to 105.
    assert_eq!(offset(square.clone(), op(-5.0, 1)).0, [false, true, false, false]);
    // Which way is by the way its points go: a rectangle drawn the other way (`d` 3), or a path
    // drawn anticlockwise on screen, shrinks where it would grow.
    assert_eq!(offset(with(square.clone(), "d", json!(3)), op(5.0, 1)).0, [false, true, false, false]);
    let anticlockwise = json!({ "ty": "sh", "ks": v(corners(&[[-10.0, -10.0], [-10.0, 10.0], [10.0, 10.0], [10.0, -10.0]])) });
    assert_eq!(offset(anticlockwise, op(5.0, 1)).0, [false, true, false, false]);
    // Keyed, at each frame: its amount from 0 to 5 over a second (as it is at the start, grown
    // at the end); a square that moves from 0 to 10 across, grown by 5 (its right side 115, then 125).
    let at = |shapes: Value, seconds: f32, x: u32| {
        let (source, notes) = imported("offset.json", json!([]), json!([layer([100.0, 100.0], shapes)]));
        (pixel(&render(&source, 200, 200, seconds), 200, x, 100) == [255, 0, 0, 255], notes.len())
    };
    let growing = json!([square.clone(), with(op(5.0, 1), "a", keyed((0.0, json!([0])), (30.0, json!([5])), None)), fill(RED)]);
    assert_eq!([at(growing.clone(), 0.0, 112), at(growing, 1.0, 112)], [(false, 0), (true, 0)]);
    let moving = json!([{ "ty": "rc", "p": keyed((0.0, json!([0, 0])), (30.0, json!([10, 0])), None), "s": v([20, 20]), "r": v(0) }, op(5.0, 1), fill(RED)]);
    assert_eq!([at(moving.clone(), 0.0, 120), at(moving, 1.0, 120)], [(false, 0), (true, 0)]);
    // (An open path: as it is, said.)
    let line = json!([{ "ty": "sh", "ks": v(json!({ "c": false, "v": [[-10, 0], [10, 0]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]] })) }, op(5.0, 1), { "ty": "st", "c": v(RED), "o": v(100), "w": v(2) }]);
    let (_, notes) = imported("offset.json", json!([]), json!([layer([100.0, 100.0], line)]));
    let said = "offset paths of open shapes, of shapes bound to a slot, or of keyed shapes rounded from outside (they are as they are)";
    assert_eq!(notes, [said]);
    // (So too a keyed shape rounded from outside, whose frames would not be.)
    let rounded = json!([{ "ty": "rc", "p": keyed((0.0, json!([0, 0])), (30.0, json!([10, 0])), None), "s": v([20, 20]), "r": v(0) }, { "ty": "rd", "r": v(4) }, op(5.0, 1), fill(RED)]);
    let (_, notes) = imported("offset.json", json!([]), json!([layer([100.0, 100.0], rounded)]));
    assert!(notes.contains(&said.to_string()), "{notes:?}");
    // (And one bound to a slot.)
    let bound = json!([{ "ty": "rc", "p": v([0, 0]), "s": { "sid": "size", "a": 0, "k": [20, 20] }, "r": v(0) }, op(5.0, 1), fill(RED)]);
    let file = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [layer([100.0, 100.0], bound)], "slots": { "size": { "p": { "a": 0, "k": [20, 20] } } } });
    let (_, notes) = import_bytes("bound.json", file.to_string().as_bytes()).unwrap();
    assert!(notes.contains(&said.to_string()), "{notes:?}");
}

#[test]
fn a_lottie_path_has_its_corners_rounded() {
    use lot::*;
    // A square of 40 about the middle of its layer (at 100, 100), as a path that `r` rounds the corners of.
    let (square, large) =
        (corners(&[[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]]), corners(&[[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]]));
    let round = |ks: Value, r: Value| {
        imported("round.json", json!([]), json!([layer([100.0, 100.0], json!([{ "ty": "sh", "ks": ks }, { "ty": "rd", "r": r }, fill(RED)]))]))
    };
    let red = |source: &str, seconds: f32, x: usize, y: usize| render(source, 200, 200, seconds)[(y * 200 + x) * 4..][..4] == [255, 0, 0, 255];

    // Each corner becomes two points, 8 along each side, with a handle back toward the
    // corner (0.5519 of the way: 4.415); the sides between are straight still.
    let (source, notes) = round(v(square.clone()), v(8));
    assert!(notes.is_empty(), "{notes:?}");
    assert!(source.contains(r#""d": "M-20 -12 C-20 -16.415 -16.415 -20 -12 -20 C-12 -20 12 -20 12 -20 C16.415 -20 20 -16.415 20 -12 "#), "{source}");
    // Drawn: nothing in the very corner, and red a little way in, where a corner of 8 has come to.
    assert!(!red(&source, 0.0, 81, 81) && red(&source, 0.0, 84, 84) && red(&source, 0.0, 100, 81));
    assert!(red(&round(v(square.clone()), v(0)).0, 0.0, 81, 81));
    // A radius of more than half a side is half the side: the square of 40 is a circle of 20.
    let (all, _) = round(v(square.clone()), v(100));
    assert!(all.contains(r#""d": "M-20 0 C-20 -11.038 -11.038 -20 0 -20 C0 -20 0 -20 0 -20 "#), "{all}");
    assert!(!red(&all, 0.0, 84, 84) && red(&all, 0.0, 100, 81));

    // An open path keeps its ends, and a point with a handle is no corner: only the corner between is rounded.
    let open = json!({ "c": false, "v": [[0, 0], [40, 0], [40, 40], [0, 40]], "i": [[0, 0], [0, 0], [0, -5], [0, 0]], "o": [[0, 0], [0, 0], [0, 0], [0, 0]] });
    let (source, notes) = round(v(open), v(8));
    assert!(
        source.contains(r#""d": "M0 0 C0 0 32 0 32 0 C36.415 0 40 3.585 40 8 C40 8 40 35 40 40 C40 40 0 40 0 40""#) && notes.is_empty(),
        "{source} {notes:?}"
    );

    // A radius that is keyed keys the path: square at frame 0, round at 30, with the radius's easing.
    let (source, notes) = round(v(square.clone()), keyed((0.0, json!([0])), (30.0, json!([8])), Some([0.3, 0.0, 0.7, 1.0])));
    assert!(notes.is_empty() && source.contains(r#""property": "d""#) && source.contains(r#""easeX1": 0.3"#), "{source} {notes:?}");
    assert!(source.contains(r#""textValue": "M-20 -20 C-20 -20 -20 -20 -20 -20 "#) && source.contains(r#""textValue": "M-20 -12 C-20 -16.415 "#), "{source}");
    assert!(red(&source, 0.0, 81, 81) && !red(&source, 1.0, 81, 81) && red(&source, 1.0, 84, 84));
    // Where the radius comes to half a side on its way, the corners stop: the path has
    // a key there (from 0 to 100 in 30 frames, at 20, frame 6: the circle), and is the
    // circle from then on. With an easing that starts slowly, that is later.
    let frames_of = |source: &str| {
        let doc: Value = serde_json::from_str(source).unwrap();
        let mut found = Vec::new();
        let mut walk = vec![&doc];
        while let Some(node) = walk.pop() {
            walk.extend(node["children"].as_array().into_iter().flatten());
            if node["type"] == "Key" {
                found.push((node["frame"].as_f64().unwrap(), node["textValue"].as_str().unwrap_or("").to_string()));
            }
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found
    };
    let circle = "M-20 0 C-20 -11.038 -11.038 -20 0 -20 ";
    let (source, notes) = round(v(square.clone()), keyed((0.0, json!([0])), (30.0, json!([100])), None));
    let keys = frames_of(&source);
    assert_eq!((keys.iter().map(|k| k.0).collect::<Vec<_>>(), notes.len()), (vec![0.0, 6.0, 30.0], 0), "{source}");
    assert!(keys[1].1.starts_with(circle) && keys[2].1.starts_with(circle) && !keys[0].1.starts_with(circle), "{keys:?}");
    assert!(red(&source, 0.1, 84, 84) && !red(&source, 0.2, 84, 84) && !red(&source, 0.6, 84, 84));
    let slow = frames_of(&round(v(square.clone()), keyed((0.0, json!([0])), (30.0, json!([100])), Some([0.6, 0.0, 0.8, 0.4]))).0);
    assert!(slow.len() == 3 && slow[1].0 > 8.0 && slow[1].0 < 29.0 && slow[1].1.starts_with(circle), "{slow:?}");
    // (Two keys at one frame are a jump, and both stay: round by 8 up to frame 10, by 2 from it.)
    let key = |t: f64, r: f64| json!({ "t": t, "s": [r], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } });
    let jump = frames_of(&round(v(square.clone()), json!({ "a": 1, "k": [key(0.0, 0.0), key(10.0, 8.0), key(10.0, 2.0), key(20.0, 4.0)] })).0);
    assert_eq!(jump.iter().map(|k| k.0).collect::<Vec<_>>(), [0.0, 10.0, 10.0, 20.0]);
    assert!(jump[1..3].iter().any(|k| k.1.starts_with("M-20 -12 ")) && jump[1..3].iter().any(|k| k.1.starts_with("M-20 -18 ")), "{jump:?}");
    // (A path with sides of many lengths gets a key for the 32 shortest, and it is said.)
    let ragged: Vec<[f64; 2]> = (0..40).map(|n| [(n * n) as f64, 0.0]).collect();
    let (source, notes) = round(v(corners(&ragged)), keyed((0.0, json!([0])), (30.0, json!([2000])), None));
    assert_eq!((frames_of(&source).len(), notes.len()), (34, 1), "{notes:?}");
    // What rounds nothing changes nothing: a radius of 0, and a path with no corner.
    let plain = r#""d": "M-20 -20 C-20 -20 20 -20 20 -20 C20 -20 20 20 20 20 C20 20 -20 20 -20 20 C-20 20 -20 -20 -20 -20 Z""#;
    assert!(round(v(square.clone()), v(0)).0.contains(plain));
    let mut curved = square.clone();
    curved["i"] = json!([[0, 5], [-5, 0], [0, -5], [5, 0]]);
    let (source, notes) = round(v(curved), keyed((0.0, json!([0])), (30.0, json!([8])), None));
    assert!(!source.contains(r#""property": "d""#) && notes.is_empty(), "{source}");
    // A path that is keyed is rounded at each of its keys.
    let grows = keyed((0.0, json!([square.clone()])), (30.0, json!([large.clone()])), None);
    let (source, notes) = round(grows.clone(), v(8));
    assert!(notes.is_empty() && source.contains(r#""textValue": "M-20 -12 C"#) && source.contains(r#""textValue": "M-40 -32 C"#), "{source} {notes:?}");
    assert!(!red(&source, 1.0, 61, 61) && red(&source, 1.0, 64, 64));

    // What is said and not done: both keyed (as round as at the first key); a point that
    // is a corner at some keys only (left as it is); a star.
    let (source, notes) = round(grows, keyed((0.0, json!([8])), (30.0, json!([2])), None));
    assert!(source.contains(r#""textValue": "M-40 -32 C"#), "{source}");
    assert_eq!(notes, ["keys on the rounding of the corners of a path that is keyed itself (it is as round as at the first)"]);
    let mut bent = square.clone();
    bent["o"][0] = json!([5, 0]);
    let (source, notes) = round(keyed((0.0, json!([square.clone()])), (30.0, json!([bent])), None), v(8));
    assert!(source.contains(r#""d": "M-20 -20 C-20 -20 12 -20 12 -20 "#), "{source}");
    assert_eq!(notes, ["rounded corners on a point of a path that is a corner at some keys only (it is not rounded)"]);
    // A star (or a polygon) that stands still is a Path of its points, rounded: its tip
    // (15 up) no longer pointed, its middle filled; keyed, it is a Star still, and it is said.
    let star = |points: Value| json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": points, "or": v(15), "ir": v(6), "r": v(0) }, { "ty": "rd", "r": v(3) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], star(v(5)))]));
    assert!(notes.is_empty() && !source.contains(r#""Star""#) && source.contains(r#""type": "Path""#), "{source} {notes:?}");
    assert!(red(&source, 0.0, 100, 100) && !red(&source, 0.0, 100, 86), "{source}");
    // (Its tip at the top, (0, -15), between inner points 6 out at -126 and -54 degrees: 3
    // toward the first of those, worked out by hand, is (-0.985, -12.166).)
    assert!(source.contains(r#""d": "M-0.985 -12.166 "#), "{source}");
    let polygon = json!([{ "ty": "sr", "sy": 2, "p": v([0, 0]), "pt": v(4), "or": v(20), "r": v(45) }, { "ty": "rd", "r": v(4) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], polygon)]));
    // (Four points turned 45: a square of sides 28.3, its corners at (+-14.1, +-14.1), rounded.)
    assert!(notes.is_empty() && red(&source, 0.0, 100, 100) && red(&source, 0.0, 87, 100) && !red(&source, 0.0, 86, 86), "{source}");
    // (A triangle turned 90, clockwise as Lottie turns: its first point on the right, (20, 0),
    // 4 toward its last, at 240 degrees: (16.536, -2).)
    let triangle = json!([{ "ty": "sr", "sy": 2, "p": v([0, 0]), "pt": v(3), "or": v(20), "r": v(90) }, { "ty": "rd", "r": v(4) }, fill(RED)]);
    let (source, _) = imported("round.json", json!([]), json!([layer([100.0, 100.0], triangle)]));
    assert!(source.contains(r#""d": "M16.536 -2 "#), "{source}");
    // A rounding that is keyed keys its path, as a path's does.
    let rounding = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(15), "ir": v(6), "r": v(0) },
        { "ty": "rd", "r": keyed((0.0, json!([0])), (30.0, json!([3])), None) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], rounding)]));
    assert!(notes.is_empty() && source.contains(r#""property": "d""#), "{source} {notes:?}");
    // One with no place is at its layer's middle; one placed by x and y apart is a Star, and
    // said; one of a billion points has a thousand (as a Star does).
    let unplaced = json!([{ "ty": "sr", "sy": 2, "pt": v(4), "or": v(20), "r": v(45) }, { "ty": "rd", "r": v(4) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], unplaced)]));
    assert!(notes.is_empty() && red(&source, 0.0, 100, 100), "{source} {notes:?}");
    let split =
        json!([{ "ty": "sr", "sy": 2, "p": { "s": true, "x": v(0), "y": v(0) }, "pt": v(4), "or": v(20), "r": v(45) }, { "ty": "rd", "r": v(4) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], split)]));
    assert!(source.contains(r#""Polygon""#) && notes.contains(&"rounded corners on stars and polygons".to_string()), "{source} {notes:?}");
    let many = json!([{ "ty": "sr", "sy": 2, "p": v([0, 0]), "pt": v(1e9), "or": v(20), "r": v(0) }, { "ty": "rd", "r": v(1) }, fill(RED)]);
    let (source, _) = imported("round.json", json!([]), json!([layer([100.0, 100.0], many)]));
    assert!(source.matches(" C").count() <= 2000, "{} curves", source.matches(" C").count());
    let keyed_star = star(keyed((0.0, json!([5])), (30.0, json!([6])), None));
    assert!(imported("round.json", json!([]), json!([layer([100.0, 100.0], keyed_star)])).1.contains(&"rounded corners on stars and polygons".to_string()));
    // Its radius keyed (15 to 30 in frames 0 to 30): a keyed Path, rounded, its tip at 30 up
    // reached by the end; turned as it grows (0 to 36 degrees), each frame, its top point gone
    // to the right by then. Unsaid.
    let growing = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": keyed((0.0, json!([15])), (30.0, json!([30])), None), "ir": v(6), "r": v(0) },
        { "ty": "rd", "r": v(3) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], growing)]));
    assert!(notes.is_empty() && !source.contains(r#""Star""#) && source.contains(r#""property": "d""#), "{notes:?}");
    assert!(!red(&source, 0.0, 100, 80) && red(&source, 1.0, 100, 80), "it grows");
    let turning = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(30), "ir": v(12), "r": keyed((0.0, json!([0])), (30.0, json!([36])), None) },
        { "ty": "rd", "r": v(2) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], turning)]));
    assert!(notes.is_empty() && red(&source, 0.0, 100, 75) && !red(&source, 1.0, 100, 75), "{notes:?}");
    // (Turned, not moved straight from key to key: half way, 18 degrees, its tip 54 out on its
    // way round, which a straight way between the keys would fall short of, by 3.)
    let wide = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(60), "ir": v(24), "r": keyed((0.0, json!([0])), (30.0, json!([36])), None) },
        { "ty": "rd", "r": v(2) }, fill(RED)]);
    let (source, _) = imported("round.json", json!([]), json!([layer([100.0, 100.0], wide)]));
    assert!(red(&source, 0.5, 117, 49), "on its way round");
    // (Its last key's frame a key of its own, between frames too; a curved way of its place said;
    // a place eased apart in x and y taken frame by frame; one placed by x and y apart a Star,
    // said; stretched ten times in a precomposition, ten keys a frame of its own.)
    let late = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(30), "ir": v(12),
        "r": { "a": 1, "k": [{ "t": 0.5, "s": [0], "i": { "x": [1], "y": [1] }, "o": { "x": [0], "y": [0] } }, { "t": 30.2, "s": [36] }] } }, { "ty": "rd", "r": v(2) }, fill(RED)]);
    let (source, _) = imported("round.json", json!([]), json!([layer([100.0, 100.0], late)]));
    assert!(source.contains(r#""frame": 30.2"#), "its last key");
    let curved = json!([{ "ty": "sr", "sy": 1, "pt": v(5), "or": v(30), "ir": v(12), "r": v(0),
        "p": { "a": 1, "k": [{ "t": 0, "s": [0, 0], "to": [10, 0, 0], "ti": [0, 10, 0], "i": { "x": [1], "y": [1] }, "o": { "x": [0], "y": [0] } }, { "t": 30, "s": [20, 20] }] } },
        { "ty": "rd", "r": v(2) }, fill(RED)]);
    assert!(imported("round.json", json!([]), json!([layer([100.0, 100.0], curved)]))
        .1
        .contains(&"curved motion paths (the way from key to key is straight)".to_string()));
    let apart = json!([{ "ty": "sr", "sy": 1, "pt": v(5), "or": v(30), "ir": v(12), "r": v(0),
        "p": { "a": 1, "k": [{ "t": 0, "s": [0, 0], "i": { "x": [1, 0.2], "y": [1, 0.2] }, "o": { "x": [0, 0.8], "y": [0, 0.8] } }, { "t": 30, "s": [20, 20] }] } },
        { "ty": "rd", "r": v(2) }, fill(RED)]);
    assert!(imported("round.json", json!([]), json!([layer([100.0, 100.0], apart)])).0.matches(r#""textValue""#).count() > 2, "frame by frame");
    let rounded = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "slots": { "soft": { "p": { "a": 0, "k": 50 } } },
        "layers": [layer([100.0, 100.0], json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(30), "ir": v(12), "r": v(0), "os": { "sid": "soft" } }, { "ty": "rd", "r": v(2) }, fill(RED)]))] });
    let (source, notes) = import_bytes("soft.json", rounded.to_string().as_bytes()).unwrap();
    assert!(source.contains(r#""Star""#) && notes.contains(&"rounded corners on stars and polygons".to_string()), "roundness of a slot: {notes:?}");
    let split = json!([{ "ty": "sr", "sy": 1, "p": { "s": 1, "x": v(0), "y": v(0) }, "pt": v(5), "or": v(30), "ir": v(12), "r": v(0) }, { "ty": "rd", "r": v(2) }, fill(RED)]);
    let (source, notes) = imported("round.json", json!([]), json!([layer([100.0, 100.0], split)]));
    assert!(source.contains(r#""Star""#) && notes.contains(&"rounded corners on stars and polygons".to_string()), "{notes:?}");
    let wide_inside = json!([{ "id": "inner", "layers": [layer([100.0, 100.0], json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(30), "ir": v(12),
        "r": keyed((0.0, json!([0])), (6.0, json!([36])), None) }, { "ty": "rd", "r": v(2) }, fill(RED)]))] }]);
    let stretched = json!({ "ty": 0, "refId": "inner", "w": 200, "h": 200, "ip": 0, "op": 60, "st": 0, "sr": 10, "ks": ks([0.0, 0.0]) });
    let (source, _) = imported("round.json", wide_inside, json!([stretched]));
    assert!(source.matches(r#""textValue""#).count() >= 55, "{} keys", source.matches(r#""textValue""#).count());
}

#[test]
fn a_lottie_repeater_draws_its_shapes_several_times() {
    use lot::*;
    // A layer at (100, 100) with `shapes`; the repeater `rp` is among them. Drawn at
    // `seconds`: the colour at each of `at`, as [r, g, b, a].
    let drawn = |shapes: Value, seconds: f32, at: &[(usize, usize)]| {
        let (source, notes) = imported("repeat.json", json!([]), json!([layer([100.0, 100.0], shapes)]));
        let px = render(&source, 200, 200, seconds);
        (at.iter().map(|(x, y)| <[u8; 4]>::try_from(&px[(y * 200 + x) * 4..][..4]).unwrap()).collect::<Vec<_>>(), notes)
    };
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);
    let rp = |copies: f64, tr: Value| json!({ "ty": "rp", "c": v(copies), "o": v(0), "m": 1, "tr": tr });
    let tr = |p: [f64; 2], more: Value| {
        let mut tr = json!({ "p": v(p), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "so": v(100), "eo": v(100) });
        for (key, value) in more.as_object().unwrap() {
            tr[key] = value.clone();
        }
        tr
    };
    let small = |at: [f64; 2]| rect(at, 10.0);

    // Three copies, each 30 further to the right: there, not between them, and no fourth.
    // Whether the fill is before the repeater (in each copy) or after it (it paints the copies).
    let along = [(100, 100), (115, 100), (130, 100), (160, 100), (190, 100)];
    for shapes in
        [json!([small([0.0, 0.0]), fill(RED), rp(3.0, tr([30.0, 0.0], json!({})))]), json!([small([0.0, 0.0]), rp(3.0, tr([30.0, 0.0], json!({}))), fill(RED)])]
    {
        assert_eq!(drawn(shapes, 0.0, &along), (vec![red, none, red, red, none], vec![]));
    }
    // (A position written as two properties, and an offset before the first copy:
    // from 2 back, sized to twice at each step, the first is a quarter of the size.)
    let split = tr([0.0, 0.0], json!({ "p": { "s": true, "x": v(30), "y": v(0) } }));
    assert_eq!(drawn(json!([small([0.0, 0.0]), fill(RED), rp(3.0, split)]), 0.0, &along).0, [red, none, red, red, none]);
    let mut back = rp(2.0, tr([30.0, 0.0], json!({ "s": v([200, 200]) })));
    back["o"] = v(-2);
    let shapes = json!([rect([0.0, 0.0], 16.0), fill(RED), back]);
    assert_eq!(drawn(shapes, 0.0, &[(40, 100), (43, 100), (70, 100), (73, 100), (75, 100), (100, 100)]).0, [red, none, red, red, none, none]);
    // What is after the repeater in the list is drawn once; a part of a copy is one more; none is none, and the shape is not drawn by itself.
    let after = json!([small([0.0, 0.0]), rp(2.0, tr([30.0, 0.0], json!({}))), small([0.0, 30.0]), fill(RED)]);
    assert_eq!(drawn(after, 0.0, &[(100, 100), (130, 100), (100, 130), (130, 130)]).0, [red, red, red, none]);
    assert_eq!(drawn(json!([small([0.0, 0.0]), fill(RED), rp(1.2, tr([30.0, 0.0], json!({})))]), 0.0, &along[..4]).0, [red, none, red, none]);
    assert_eq!(drawn(json!([small([0.0, 0.0]), fill(RED), rp(0.0, tr([30.0, 0.0], json!({})))]), 0.0, &along[..1]), (vec![none], vec![]));

    // Each copy is turned once more (a quarter: from the right of the layer's middle to
    // under it), about the anchor (half round about (20, 0), from 30 to 10), and sized
    // once more (to a half about the anchor: 10 wide, then 5, then 2.5).
    let turned = json!([small([20.0, 0.0]), fill(RED), rp(2.0, tr([0.0, 0.0], json!({ "r": v(90) })))]);
    assert_eq!(drawn(turned, 0.0, &[(120, 100), (100, 120), (80, 100), (100, 80)]).0, [red, red, none, none]);
    let about = json!([small([30.0, 0.0]), fill(RED), rp(2.0, tr([0.0, 0.0], json!({ "r": v(180), "a": v([20, 0]) })))]);
    assert_eq!(drawn(about, 0.0, &[(130, 100), (110, 100), (70, 100)]).0, [red, red, none]);
    let sized = json!([small([0.0, 0.0]), fill(RED), rp(3.0, tr([30.0, 0.0], json!({ "s": v([50, 50]) })))]);
    assert_eq!(drawn(sized, 0.0, &[(104, 100), (130, 100), (134, 100), (160, 100), (163, 100)]).0, [red, red, none, red, none]);
    // The offset is where the copies start: at 1, the first is where the second was;
    // at half, half a step along and three quarters the size (half way from 1 to a half).
    let from = |offset: f64| {
        let mut rp = rp(2.0, tr([30.0, 0.0], json!({ "s": v([50, 50]) })));
        rp["o"] = v(offset);
        json!([rect([0.0, 0.0], 20.0), fill(RED), rp])
    };
    assert_eq!(drawn(from(1.0), 0.0, &[(100, 100), (130, 100), (136, 100), (160, 100)]).0, [none, red, none, red]);
    assert_eq!(drawn(from(0.5), 0.0, &[(100, 100), (115, 100), (121, 100), (124, 100)]).0, [none, red, red, none]);

    // The copies fade from the start opacity to the end opacity. With composite 1 the
    // first copy is the top one and has the start opacity; otherwise the last copy is,
    // and has it. (Which is on top shows where a copy's fill covers the next one's
    // white stroke: copies 10 apart, 20 wide.)
    let fading = |m: u32| {
        let mut rp = rp(3.0, tr([30.0, 0.0], json!({ "so": v(100), "eo": v(0) })));
        rp["m"] = json!(m);
        drawn(json!([small([0.0, 0.0]), fill(RED), rp]), 0.0, &[(100, 100), (130, 100), (160, 100)]).0.iter().map(|c| c[3]).collect::<Vec<_>>()
    };
    let (down, up) = (fading(1), fading(2));
    assert!(down[0] == 255 && (120..136).contains(&down[1]) && down[2] == 0 && up[0] == 0 && (120..136).contains(&up[1]) && up[2] == 255, "{down:?} {up:?}");
    let stacked = |m: u32| {
        let mut rp = rp(2.0, tr([10.0, 0.0], json!({})));
        rp["m"] = json!(m);
        let shapes = json!([rect([0.0, 0.0], 20.0), { "ty": "st", "c": v([1, 1, 1]), "o": v(100), "w": v(4) }, fill(RED), rp]);
        drawn(shapes, 0.0, &[(100, 100)]).0[0]
    };
    assert_eq!((stacked(1), stacked(2)), (red, [255, 255, 255, 255]));
    // (A composite written as 1.0 is 1.)
    let mut whole = rp(2.0, tr([30.0, 0.0], json!({ "so": v(100), "eo": v(0) })));
    whole["m"] = json!(1.0);
    assert_eq!(drawn(json!([small([0.0, 0.0]), fill(RED), whole]), 0.0, &[(100, 100), (130, 100)]), (vec![red, none], vec![]));
    // The transform of the group that the repeater is in stays the group's, wherever in
    // the list it is written: the copies are 30 apart from where the group is put.
    let group = json!([{ "ty": "gr", "it": [small([0.0, 0.0]), fill(RED), { "ty": "tr", "p": v([10, 10]), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(100) },
        rp(3.0, tr([30.0, 0.0], json!({})))] }]);
    assert_eq!(drawn(group, 0.0, &[(100, 100), (110, 110), (140, 110), (170, 110), (125, 110)]), (vec![none, red, red, red, none], vec![]));

    // Keys on its transform are each copy's keys, as many times over as the copy's number.
    let moving = json!([small([0.0, 0.0]), fill(RED), rp(3.0, tr([0.0, 0.0], json!({ "p": keyed((0.0, json!([0, 0])), (30.0, json!([30, 0])), None) })))]);
    assert_eq!(drawn(moving.clone(), 0.0, &[(100, 100), (130, 100), (160, 100)]).0, [red, none, none]);
    assert_eq!(drawn(moving.clone(), 0.5, &[(100, 100), (115, 100), (130, 100), (160, 100)]).0, [red, red, red, none]);
    assert_eq!(drawn(moving, 1.0, &[(100, 100), (115, 100), (130, 100), (160, 100)]), (vec![red, none, red, red], vec![]));
    // A repeater after a repeater repeats its copies: two by two.
    let grid = json!([small([0.0, 0.0]), fill(RED), rp(2.0, tr([30.0, 0.0], json!({}))), rp(2.0, tr([0.0, 30.0], json!({})))]);
    assert_eq!(drawn(grid, 0.0, &[(100, 100), (130, 100), (100, 130), (130, 130), (160, 130), (130, 160)]), (vec![red, red, red, red, none, none], vec![]));

    // What is said: keys on how many copies there are (as at the first key); more copies
    // than a file means; copies sized unevenly and turned.
    let mut counted = rp(2.0, tr([30.0, 0.0], json!({})));
    counted["c"] = keyed((0.0, json!([2])), (30.0, json!([5])), None);
    let (seen, notes) = drawn(json!([small([0.0, 0.0]), fill(RED), counted]), 1.0, &[(130, 100), (160, 100)]);
    assert_eq!((seen, notes), (vec![red, none], vec!["keys on how many copies a repeater makes (as many as at the first key)".to_string()]));
    let beyond = "a repeater's copies beyond 1000 (or beyond 20000 copies, or 16 MB of shapes written again, in all)";
    // (A thousand, a twentieth apart: the last ends 54.95 on, just short of the pixel at 155.)
    let (seen, notes) = drawn(json!([small([0.0, 0.0]), fill(RED), rp(1e9, tr([0.05, 0.0], json!({})))]), 0.0, &[(100, 100), (153, 100), (155, 100)]);
    assert_eq!((seen, notes), (vec![red, red, none], vec![beyond.to_string()]));
    // A fade on copies that a fill after the repeater paints (lottie-web leaves those
    // unfaded: the fade is the group's, and that fill is not in it); keys on the scale of more than two copies.
    let lent = "a group's opacity (a repeater's fade too) on shapes that a fill or stroke after the group paints, and its scale on such a stroke's width (lottie-web leaves those as they are)";
    let outside = |tr: Value, style: Value| drawn(json!([small([0.0, 0.0]), rp(2.0, tr), style]), 0.0, &[]).1;
    let pen = json!({ "ty": "st", "c": v([1, 1, 1]), "o": v(100), "w": v(2) });
    assert_eq!(outside(tr([30.0, 0.0], json!({ "eo": v(0) })), fill(RED)), [lent]);
    assert_eq!(outside(tr([30.0, 0.0], json!({ "s": v([50, 50]) })), pen), [lent]);
    assert!(outside(tr([30.0, 0.0], json!({ "s": v([50, 50]) })), fill(RED)).is_empty());
    // Keys on the scale of more than two copies: each copy's size is the scale's power at
    // each frame (half way from 100 to 10, 55: the third copy, at 160, 55 squared, 3 wide
    // and not the 5 that going evenly between its keys' sizes would make). Unsaid.
    let scale = keyed((0.0, json!([100, 100])), (30.0, json!([10, 10])), None);
    let shrinking = json!([small([0.0, 0.0]), fill(RED), rp(3.0, tr([30.0, 0.0], json!({ "s": scale.clone() })))]);
    assert_eq!(drawn(shrinking, 0.5, &[(160, 100), (162, 100)]), (vec![red, none], vec![]));
    // (With an offset the first copy's size is a power too: the second, offset by one, as
    // the third.)
    let mut offset = rp(2.0, tr([30.0, 0.0], json!({ "s": scale })));
    offset["o"] = v(1);
    assert_eq!(drawn(json!([small([0.0, 0.0]), fill(RED), offset]), 0.5, &[(160, 100), (162, 100)]), (vec![red, none], vec![]));
    // An offset that is keyed moves the copies (0 to 1: by the end they start a step on);
    // opacities that are keyed fade them (the last, at the end opacity, gone by the end).
    let mut sliding = rp(2.0, tr([30.0, 0.0], json!({})));
    sliding["o"] = keyed((0.0, json!([0])), (30.0, json!([1])), None);
    let sliding = json!([small([0.0, 0.0]), fill(RED), sliding]);
    assert_eq!(drawn(sliding.clone(), 0.0, &[(100, 100), (160, 100)]), (vec![red, none], vec![]));
    assert_eq!(drawn(sliding, 1.0, &[(100, 100), (160, 100)]), (vec![none, red], vec![]));
    let fading = json!([small([0.0, 0.0]), fill(RED), rp(2.0, tr([30.0, 0.0], json!({ "eo": keyed((0.0, json!([100])), (30.0, json!([0])), None) })))]);
    assert_eq!(drawn(fading.clone(), 0.0, &[(100, 100), (130, 100)]), (vec![red, red], vec![]));
    assert_eq!(drawn(fading, 1.0, &[(100, 100), (130, 100)]), (vec![red, none], vec![]));
    // (An offset keyed in a slot is keyed all the same; a curved way of the place of copies
    // taken at each frame is straight, and said.)
    let mut slid = rp(2.0, tr([30.0, 0.0], json!({})));
    slid["o"] = json!({ "sid": "slide" });
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [layer([100.0, 100.0], json!([small([0.0, 0.0]), fill(RED), slid]))],
        "slots": { "slide": { "p": keyed((0.0, json!([0])), (30.0, json!([1])), None) } } });
    let source = import_bytes("slid.json", lottie.to_string().as_bytes()).unwrap().0;
    let red_at = |seconds: f32| {
        let px = render(&source, 200, 200, seconds);
        [100, 160].map(|x| px[(100 * 200 + x) * 4])
    };
    assert_eq!((red_at(0.0), red_at(1.0)), ([255, 0], [0, 255]), "slid by its slot");
    let curved = json!({ "a": 1, "k": [{ "t": 0, "s": [30, 0], "to": [10, 0, 0], "ti": [0, 10, 0], "i": { "x": [1], "y": [1] }, "o": { "x": [0], "y": [0] } }, { "t": 30, "s": [30, 30] }] });
    let bent = rp(2.0, tr([30.0, 0.0], json!({ "p": curved, "eo": keyed((0.0, json!([100])), (30.0, json!([0])), None) })));
    assert!(drawn(json!([small([0.0, 0.0]), fill(RED), bent]), 0.0, &[]).1.contains(&"curved motion paths (the way from key to key is straight)".to_string()));
    // (And repeaters in repeaters do not make more than 20000 copies between them; the
    // layers after them are there all the same.)
    let many = json!([small([0.0, 0.0]), fill(RED), rp(1000.0, tr([0.05, 0.0], json!({}))), rp(1000.0, tr([0.0, 0.05], json!({})))]);
    let (source, notes) =
        imported("repeat.json", json!([]), json!([layer([100.0, 100.0], many), layer([0.0, 0.0], json!([rect([0.0, 0.0], 77.0), fill(BLUE)]))]));
    let made = source.matches(r#""type": "Rectangle""#).count();
    assert!(made > 15_000 && made <= 20_001 && notes == [beyond] && source.contains(r#""width": 77.0"#), "{made} {notes:?}");
    // (Nor more than 16 MB of shapes: of a long path, as many copies as that is, and not a thousand.)
    let long: Vec<[f64; 2]> = (0..1000).map(|n| [n as f64, (n % 7) as f64]).collect();
    let heavy = json!([{ "ty": "sh", "ks": v(corners(&long)) }, fill(RED), rp(1000.0, tr([0.0, 0.1], json!({})))]);
    let weight = serde_json::to_vec(&heavy.as_array().unwrap()[..2]).unwrap().len();
    let (source, notes) = imported("repeat.json", json!([]), json!([layer([100.0, 100.0], heavy)]));
    assert!((16 << 20) / weight < 1000, "{weight}");
    assert_eq!((source.matches(r#""type": "Path""#).count(), notes), ((16 << 20) / weight, vec![beyond.to_string()]));
    // (And forty repeaters one after another are sixteen in each other, which is said, and no more.)
    let mut row = vec![small([0.0, 0.0]), fill(RED)];
    row.extend((0..40).map(|_| rp(1.0, tr([30.0, 0.0], json!({})))));
    let (seen, notes) = drawn(json!(row), 0.0, &[(100, 100), (130, 100)]);
    assert_eq!((seen, notes), (vec![red, none], vec!["repeaters more than 16 deep (one after another in a list is one in another)".to_string()]));
    let skewed = json!([small([0.0, 0.0]), fill(RED), rp(2.0, tr([30.0, 0.0], json!({ "s": v([50, 100]), "r": v(30) })))]);
    assert_eq!(drawn(skewed, 0.0, &[]).1, ["a repeater that sizes its copies unevenly and turns them (each is turned after it is sized)"]);
}

/// A value of a `.riv` property, as a test writes it.
#[derive(Clone)]
enum Rv {
    U(u64),
    S(&'static str),
    F(f32),
    C(u32),
    B(bool),
    /// Bytes: a file within the file.
    D(Vec<u8>),
}

/// Every object of the kind `kind` in the document `source`, the first first.
fn all(source: &str, kind: &str) -> Vec<serde_json::Value> {
    let mut found = Vec::new();
    of_kind(&serde_json::from_str(source).unwrap(), kind, &mut found);
    found
}

fn of_kind(under: &serde_json::Value, kind: &str, found: &mut Vec<serde_json::Value>) {
    if under["type"] == kind {
        found.push(under.clone());
    }
    for child in under["children"].as_array().into_iter().flatten() {
        of_kind(child, kind, found);
    }
}

fn varuint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// The bytes of a `.riv` of format 7: `listed` are the properties it says the kind of
/// itself (key, kind), then each object as its type and its properties.
fn riv_bytes(major: u64, listed: &[(u64, u8)], objects: &[(u64, Vec<(u64, Rv)>)]) -> Vec<u8> {
    let mut out = b"RIVE".to_vec();
    for v in [major, 0, 2026] {
        varuint(&mut out, v);
    }
    listed.iter().for_each(|(key, _)| varuint(&mut out, *key));
    out.push(0);
    for four in listed.chunks(4) {
        let word = four.iter().enumerate().fold(0u32, |word, (n, (_, kind))| word | u32::from(*kind) << (2 * n));
        out.extend(word.to_le_bytes());
    }
    for (ty, props) in objects {
        varuint(&mut out, *ty);
        for (key, value) in props {
            varuint(&mut out, *key);
            match value {
                Rv::U(v) => varuint(&mut out, *v),
                Rv::S(text) => {
                    varuint(&mut out, text.len() as u64);
                    out.extend(text.bytes());
                }
                Rv::D(bytes) => {
                    varuint(&mut out, bytes.len() as u64);
                    out.extend(bytes);
                }
                Rv::F(v) => out.extend(v.to_le_bytes()),
                Rv::C(v) => out.extend(v.to_le_bytes()),
                Rv::B(v) => out.push(*v as u8),
            }
        }
        out.push(0);
    }
    out
}

#[test]
fn a_rive_file_comes_in_with_its_shapes() {
    use Rv::*;
    // The numbers of the format (crates/zuri-import/src/riv_keys.rs): types, then properties.
    const ARTBOARD: u64 = 1;
    const NODE: u64 = 2;
    const SHAPE: u64 = 3;
    const ELLIPSE: u64 = 4;
    const STRAIGHT: u64 = 5;
    const DETACHED: u64 = 6;
    const RECTANGLE: u64 = 7;
    const POINTS_PATH: u64 = 16;
    const RADIAL: u64 = 17;
    const SOLID: u64 = 18;
    const STOP: u64 = 19;
    const FILL: u64 = 20;
    const LINEAR: u64 = 22;
    const STROKE: u64 = 24;
    const ANIMATION: u64 = 31;
    let (name, parent, width, height) = (4, 5, 7, 8);
    let (x, y, rotation, scale_x, opacity) = (13, 14, 15, 16, 18);
    let (path_w, path_h, origin_x) = (20, 21, 123);
    let (vx, vy, radius, closed) = (24, 25, 26, 32);
    let import = |bytes: &[u8]| import_bytes("scene.riv", bytes);
    let artboard = |called: &'static str| (ARTBOARD, vec![(name, S(called)), (width, F(200.0)), (height, F(100.0))]);
    // A Shape at (`at`, 50) in the artboard, with a rectangle of 40 by 20 in a colour: four
    // objects, so four places in the artboard's list.
    let boxed = |first: u64, at: f32, color: u32| {
        vec![
            (SHAPE, vec![(parent, U(0)), (x, F(at)), (y, F(50.0))]),
            (RECTANGLE, vec![(parent, U(first)), (path_w, F(40.0)), (path_h, F(20.0))]),
            (FILL, vec![(parent, U(first))]),
            (SOLID, vec![(parent, U(first + 2)), (37, C(color))]),
        ]
    };
    let scene = |objects: Vec<(u64, Vec<(u64, Rv)>)>| {
        let (source, notes) = import(&riv_bytes(7, &[], &objects)).unwrap();
        (render(&source, 200, 100, 0.0), source, notes)
    };
    let at = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y);
    let (red, blue, none) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]);

    // An artboard with a red box at 60 and a blue one at 80, which the file has second:
    // the first of a file is on top. An artboard cuts off what is out of it unless it says
    // not to (Rive's Artboard turns its clip on).
    let mut two = vec![(23, vec![]), artboard("Main")];
    two.extend(boxed(1, 60.0, 0xffff_0000));
    two.extend(boxed(5, 80.0, 0xff00_00ff));
    two.push((ANIMATION, vec![(55, S("idle"))]));
    let (px, source, notes) = scene(two);
    assert_eq!([at(&px, 45, 50), at(&px, 70, 50), at(&px, 95, 50), at(&px, 110, 50), at(&px, 60, 30)], [red, red, blue, none, none]);
    assert!(source.contains(r#""name": "Main""#) && source.contains(r#""clip": true"#), "{source}");
    // (A fill by Rive's clockwise rule (40: 2) is Zuri's: what is wound the other way is a
    // hole, or nothing, as Rive's own renderer draws it. Nothing is said.)
    let mut clockwise = vec![(23, vec![]), artboard("Main")];
    clockwise.extend(boxed(1, 60.0, 0xffff_0000));
    clockwise[4].1.push((40, U(2)));
    let (_, ruled, said) = scene(clockwise);
    assert!(said.is_empty() && ruled.contains(r#""fillRule": "clockwise""#), "{said:?}");
    // (A path of points wound the other way (down, right, then up) fills by it where Rive's
    // editor marked it so (128: 2) or as a hole (770), not both: Rive draws it backwards, as
    // its `path_composer.cpp` does. Measured against Rive's player: none, red, red, none.
    // `paint` is more of the Shape's.)
    let square = |more: Vec<(u64, Rv)>, rule: u64| {
        let mut objects =
            vec![(23, vec![]), artboard("Main"), (SHAPE, vec![(parent, U(0))]), (POINTS_PATH, [vec![(parent, U(1)), (closed, B(true))], more].concat())];
        objects.extend(
            [(50.0, 25.0), (50.0, 75.0), (150.0, 75.0), (150.0, 25.0)].map(|(at_x, at_y)| (STRAIGHT, vec![(parent, U(2)), (vx, F(at_x)), (vy, F(at_y))])),
        );
        objects.extend([(FILL, vec![(parent, U(1)), (40, U(rule))]), (SOLID, vec![(parent, U(7)), (37, C(0xffff_0000))])]);
        objects
    };
    let wound = |more: Vec<(u64, Rv)>, paint: Vec<(u64, Vec<(u64, Rv)>)>| {
        let (px, _, said) = scene([square(more, 2), paint].concat());
        (at(&px, 100, 50), said)
    };
    let filled = [vec![], vec![(770, B(true))], vec![(128, U(2))], vec![(128, U(2)), (770, B(true))]].map(|more| wound(more, vec![]));
    assert_eq!(filled.clone().map(|(px, _)| px), [none, red, red, none]);
    assert!(filled.iter().all(|(_, said)| said.is_empty()), "{filled:?}");
    // (By another rule, the way round matters to nothing: as drawn. And drawn backwards, a
    // curve keeps its handles: the third corner (DETACHED) bends the bottom down, 40 below.)
    assert_eq!(scene(square(vec![(128, U(2))], 0)).1, scene(square(vec![], 0)).1);
    let mut bent = square(vec![(128, U(2))], 2);
    bent[6] = (DETACHED, vec![(parent, U(2)), (vx, F(150.0)), (vy, F(75.0)), (84, F(std::f32::consts::FRAC_PI_2)), (85, F(40.0))]);
    let (px, _, _) = scene(bent);
    assert_eq!([at(&px, 130, 82), at(&px, 100, 50)], [red, red]);
    // (A path mirrored in its Shape (scaleX -1, placed at 200 so it is where it was) goes
    // the other way round on the screen: marked, it is drawn as it is, and fills, as Rive's
    // does. A clockwise fill that is hidden (41) turns nothing about: the other fill has the
    // path as drawn. Another fill that shows, or a clip to the Shape, has it backwards: said.)
    let mirrored = square(vec![(128, U(2)), (16, F(-1.0)), (13, F(200.0))], 2);
    assert_eq!(at(&scene(mirrored).0, 100, 50), red);
    let mut hidden = square(vec![(128, U(2))], 2);
    hidden[8].1.push((41, B(false)));
    hidden.extend([(FILL, vec![(parent, U(1))]), (SOLID, vec![(parent, U(9)), (37, C(0xff00_00ff))])]);
    let (_, kept, said) = scene(hidden.clone());
    let mut plain = hidden;
    plain[3].1.retain(|prop| prop.0 != 128);
    assert_eq!((kept, said), (scene(plain).1, vec![]));
    let shared = "paths a clockwise fill draws backwards, in a Shape of several paths that a nonzero fill or a clip has as well, or that a clockwise clip has (they have it backwards too)";
    let nonzero = vec![(FILL, vec![(parent, U(1))]), (SOLID, vec![(parent, U(9))])];
    let second = vec![
        (POINTS_PATH, vec![(parent, U(1)), (closed, B(true))]),
        (STRAIGHT, vec![(parent, U(11)), (vx, F(10.0)), (vy, F(10.0))]),
        (STRAIGHT, vec![(parent, U(11)), (vx, F(20.0)), (vy, F(10.0))]),
        (STRAIGHT, vec![(parent, U(11)), (vx, F(10.0)), (vy, F(20.0))]),
    ];
    // (One path, by any rule but a clockwise clip's, goes round either way alike.)
    assert!(wound(vec![(128, U(2))], nonzero.clone()).1.is_empty());
    assert!(wound(vec![(128, U(2))], vec![(42, vec![(parent, U(0)), (92, U(1))])]).1.is_empty());
    assert_eq!(wound(vec![(128, U(2))], [nonzero, second].concat()).1, [shared]);
    assert_eq!(wound(vec![(128, U(2))], vec![(42, vec![(parent, U(0)), (92, U(1)), (93, U(2))])]).1, [shared]);
    // (Its trimmed stroke runs from the other end in Zuri, Rive's the way it was drawn: said.
    // A hole that is no path of points Rive draws backwards too, and Zuri's cannot be: said.)
    let trimmed = vec![(STROKE, vec![(parent, U(1))]), (SOLID, vec![(parent, U(9))]), (47, vec![(parent, U(9)), (114, F(0.5))])];
    let ends = "paths a clockwise fill draws backwards, beside a trimmed or dashed stroke or another trimmed fill (it runs from the other end)";
    assert_eq!(wound(vec![(128, U(2))], trimmed).1, [ends]);
    // (So does another fill that is trimmed; and what a constraint follows along it (165),
    // Rive's as drawn: said.)
    let trimmed_fill = vec![(FILL, vec![(parent, U(1))]), (SOLID, vec![(parent, U(9))]), (47, vec![(parent, U(9)), (115, F(0.5))])];
    assert_eq!(wound(vec![(128, U(2))], trimmed_fill).1, [ends]);
    let following = vec![(NODE, vec![(parent, U(0))]), (165, vec![(parent, U(9)), (173, U(1))])];
    assert!(wound(vec![(128, U(2))], following)
        .1
        .contains(&"paths a clockwise fill draws backwards, that a constraint follows (it goes the other way)".to_string()));
    // (A clockwise clip to a group that holds the Shape and another has it too.)
    let grouped = vec![
        (23, vec![]),
        artboard("Main"),
        (NODE, vec![(parent, U(0))]),
        (SHAPE, vec![(parent, U(1))]),
        (POINTS_PATH, vec![(parent, U(2)), (closed, B(true)), (128, U(2))]),
        (STRAIGHT, vec![(parent, U(3)), (vx, F(50.0)), (vy, F(25.0))]),
        (STRAIGHT, vec![(parent, U(3)), (vx, F(50.0)), (vy, F(75.0))]),
        (STRAIGHT, vec![(parent, U(3)), (vx, F(150.0)), (vy, F(75.0))]),
        (FILL, vec![(parent, U(2)), (40, U(2))]),
        (SOLID, vec![(parent, U(7))]),
        (SHAPE, vec![(parent, U(1))]),
        (RECTANGLE, vec![(parent, U(9)), (path_w, F(20.0)), (path_h, F(20.0))]),
        (42, vec![(parent, U(0)), (92, U(1)), (93, U(2))]),
    ];
    assert!(scene(grouped).2.iter().any(|note| note.starts_with("paths a clockwise fill draws backwards, in a Shape")));
    // (A clockwise fill hidden at rest that an animation shows turns it about too.)
    let mut shown = square(vec![(128, U(2))], 2);
    shown[8].1.push((41, B(false)));
    shown.extend([(ANIMATION, vec![]), (25, vec![(51, U(7))]), (26, vec![(53, U(41))]), (84, vec![(67, U(0)), (181, B(true))])]);
    assert!(scene(shown).1.contains("M150 25 L150 75"));
    let mut holed = vec![(23, vec![]), artboard("Main")];
    holed.extend(boxed(1, 60.0, 0xffff_0000));
    holed[3].1.push((770, B(true)));
    holed[4].1.push((40, U(2)));
    assert_eq!(scene(holed).2, ["holes that are no path of points in a clockwise fill (they fill)"]);
    // (One that says not to (196) does not.)
    let mut open = artboard("Main");
    open.1.push((196, B(false)));
    assert!(scene(vec![(23, vec![]), open]).1.contains(r#""clip": false"#));
    assert!(notes.is_empty() && source.contains(r#""name": "idle""#), "{notes:?} {source}");

    // An object of a kind that is not known keeps its place in the list, so that the ids
    // after it still say what they said; a property the file says the kind of is read
    // past. (Type 9 is what every Shape of an older file has, and is not spoken of.)
    let mut odd = vec![artboard("Main"), (9, vec![(parent, U(0))]), (9999, vec![(parent, U(0)), (60000, F(1.5)), (60001, S("skipped"))])];
    odd.extend(boxed(3, 60.0, 0xffff_0000));
    let (source, notes) = import(&riv_bytes(7, &[(60000, 2), (60001, 1)], &odd)).unwrap();
    assert_eq!(at(&render(&source, 200, 100, 0.0), 60, 50), red);
    assert_eq!(notes, ["objects of a kind this importer has no name for (9999)"]);
    let unsaid = import(&riv_bytes(7, &[], &[artboard("Main"), (9999, vec![(60000, F(1.5))])])).unwrap_err();
    assert!(unsaid.contains("property (60000)"), "{unsaid}");

    // A group that is turned a quarter (in radians), twice as wide and half faded, with
    // an ellipse in it that is placed by its left edge (`originX` 0): 40 by 20 from the
    // group's own place becomes 20 across and 80 down from (100, 10).
    let grouped = vec![
        artboard("Main"),
        (NODE, vec![(parent, U(0)), (x, F(100.0)), (y, F(10.0)), (rotation, F(std::f32::consts::FRAC_PI_2)), (scale_x, F(2.0)), (opacity, F(0.5))]),
        (SHAPE, vec![(parent, U(1))]),
        (ELLIPSE, vec![(parent, U(2)), (path_w, F(40.0)), (path_h, F(20.0)), (origin_x, F(0.0))]),
        (FILL, vec![(parent, U(2))]),
        (SOLID, vec![(parent, U(4)), (37, C(0xffff_0000))]),
    ];
    let (px, source, _) = scene(grouped);
    assert!(source.contains(r#""rotation": 90.0"#) && source.contains(r#""scaleX": 2.0"#) && source.contains(r#""opacity": 0.5"#), "{source}");
    let faint = |c: [u8; 4]| c[0] == 255 && (120..136).contains(&c[3]);
    assert!(faint(at(&px, 100, 50)) && faint(at(&px, 100, 85)) && at(&px, 100, 95) == none && at(&px, 115, 50) == none, "{:?}", at(&px, 100, 50));

    // (A path that is turned as well: its middle is that far off the way it is turned. A
    // rectangle of 40 by 20 from its left edge, turned a quarter at (100, 50), goes down from there.)
    let turned = vec![
        artboard("Main"),
        (SHAPE, vec![(parent, U(0)), (x, F(100.0)), (y, F(50.0))]),
        (RECTANGLE, vec![(parent, U(1)), (path_w, F(40.0)), (path_h, F(20.0)), (origin_x, F(0.0)), (rotation, F(std::f32::consts::FRAC_PI_2))]),
        (FILL, vec![(parent, U(1))]),
        (SOLID, vec![(parent, U(3)), (37, C(0xffff_0000))]),
    ];
    let px = scene(turned).0;
    assert_eq!([at(&px, 100, 55), at(&px, 100, 85), at(&px, 125, 50), at(&px, 100, 45)], [red, red, none, none]);

    // A path of points: straight ones and one with handles (given by a turn and a
    // distance each way), closed; and a corner rounded by 10, which a right angle makes
    // a quarter of a circle of (each handle 5.523 on from where the corner is entered or left).
    let pathed = |vertices: Vec<(u64, Vec<(u64, Rv)>)>, shut: bool| {
        let mut objects = vec![artboard("Main"), (SHAPE, vec![(parent, U(0))]), (POINTS_PATH, vec![(parent, U(1)), (closed, B(shut))])];
        objects.extend(vertices);
        scene(objects).1
    };
    let straight = |px: f32, py: f32, r: f32| (STRAIGHT, vec![(parent, U(2)), (vx, F(px)), (vy, F(py)), (radius, F(r))]);
    let curved = (DETACHED, vec![(parent, U(2)), (vx, F(50.0)), (vy, F(50.0)), (84, F(std::f32::consts::PI)), (85, F(10.0)), (86, F(0.0)), (87, F(20.0))]);
    let d = pathed(vec![straight(0.0, 0.0, 0.0), curved, straight(100.0, 0.0, 0.0)], true);
    assert!(d.contains(r#""d": "M0 0 C0 0 40 50 50 50 C70 50 100 0 100 0 Z""#), "{d}");
    let d = pathed(vec![straight(0.0, 0.0, 0.0), straight(50.0, 0.0, 10.0), straight(50.0, 50.0, 0.0)], false);
    assert!(d.contains(r#""d": "M0 0 L40 0 C45.523 0 50 4.477 50 10 L50 50""#), "{d}");
    // (A radius of more than half a side is half the side.)
    let d = pathed(vec![straight(0.0, 0.0, 0.0), straight(10.0, 0.0, 50.0), straight(10.0, 40.0, 0.0)], false);
    assert!(d.contains(r#""d": "M0 0 L5 0 C7.761 0 10 2.239 10 5 L10 40""#), "{d}");

    // Paints: an even-odd Fill, one that is hidden (left out), a Stroke with its width, cap
    // and join, and gradients: a line of two stops at half its strength, and a round one
    // as wide as from its start to its end.
    let painted = vec![
        artboard("Main"),
        (SHAPE, vec![(parent, U(0))]),
        (RECTANGLE, vec![(parent, U(1)), (path_w, F(40.0)), (path_h, F(20.0)), (31, F(4.0))]),
        (FILL, vec![(parent, U(1)), (40, U(1))]),
        (LINEAR, vec![(parent, U(3)), (42, F(-20.0)), (34, F(20.0)), (46, F(0.5))]),
        (STOP, vec![(parent, U(4)), (38, C(0xffff_0000))]),
        (STOP, vec![(parent, U(4)), (38, C(0xff00_00ff)), (39, F(1.0))]),
        (FILL, vec![(parent, U(1)), (41, B(false))]),
        (STROKE, vec![(parent, U(1)), (47, F(3.0)), (48, U(1)), (49, U(2))]),
        (RADIAL, vec![(parent, U(8)), (34, F(3.0)), (35, F(4.0))]),
    ];
    let source = scene(painted).1;
    for wanted in [
        r#""fillRule": "evenodd""#,
        r#""radius": 4.0"#,
        r#""type": "LinearGradient""#,
        r#""x0": -20.0"#,
        r#""x1": 20.0"#,
        r##""color": "#ff000080""##,
        r##""color": "#0000ff80""##,
        r#""position": 1.0"#,
        r#""thickness": 3.0"#,
        r#""cap": "round""#,
        r#""join": "bevel""#,
        r#""type": "RadialGradient""#,
        r#""radius": 5.0"#,
    ] {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    assert_eq!(source.matches(r#""type": "Fill""#).count(), 1);
    // (Both gradients mix their stops as Rive's does, as they are.)
    assert_eq!(source.matches(r#""straight": true"#).count(), 2, "{source}");
    // (A colour the file leaves out is Rive's grey.)
    let grey = scene(vec![artboard("Main"), (FILL, vec![(parent, U(0))]), (SOLID, vec![(parent, U(1))])]).1;
    assert!(grey.contains(r##""color": "#747474""##), "{grey}");

    // A star of four points and a polygon with as many as Rive gives one unsaid (their
    // first point is at the top in both, and a star's inner radius is a part of the outer
    // in both), with a rounding that is said to be left; a triangle is its three corners.
    let (_, source, notes) = scene(vec![
        artboard("Main"),
        (SHAPE, vec![(parent, U(0))]),
        (52, vec![(parent, U(1)), (path_w, F(40.0)), (path_h, F(20.0)), (125, U(4)), (127, F(0.25))]),
        (51, vec![(parent, U(1)), (path_w, F(40.0)), (path_h, F(20.0)), (126, F(2.0))]),
        (8, vec![(parent, U(1)), (path_w, F(40.0)), (path_h, F(20.0))]),
    ]);
    for wanted in
        [r#""type": "Star""#, r#""points": 4"#, r#""innerRadius": 0.25"#, r#""type": "Polygon""#, r#""points": 5"#, r#""d": "M0 -10 L20 10 L-20 10 Z""#]
    {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    assert_eq!(notes, ["rounded corners on polygons and stars"]);

    // A Shape's blend mode by Zuri's name (24 is multiply, 14 the first Zuri has); additive
    // (12), which Zuri has not, is said.
    for (mode, wanted, said) in [(24, Some("multiply"), 0), (14, Some("screen"), 0), (28, Some("luminosity"), 0), (12, None, 1), (29, None, 1)] {
        let (_, source, notes) = scene(vec![artboard("Main"), (SHAPE, vec![(parent, U(0)), (23, U(mode))])]);
        let got = source.split_once(r#""blendMode": ""#).map(|(_, rest)| rest.split('"').next().unwrap());
        assert_eq!((got, notes.len()), (wanted, said), "{mode}: {notes:?}");
    }

    // A Shape that is hidden (the first bit of its flags) is not drawn, nor is a path
    // that is: Rive draws neither.
    let pair = |second: u32| {
        let mut objects = vec![artboard("Main")];
        objects.extend(boxed(1, 60.0, 0xffff_0000));
        objects.extend(boxed(5, second as f32, 0xff00_00ff));
        objects
    };
    let mut hidden = pair(140);
    hidden[1].1.push((129, U(1)));
    hidden[6].1.push((128, U(1)));
    let (px, _, notes) = scene(hidden);
    assert_eq!((at(&px, 60, 50), at(&px, 140, 50), notes.len()), (none, none, 0));

    // A Shape in a Shape is under it, as it is after it in the file: Zuri would draw what
    // a Shape holds over it, so the two become a group. A hidden Shape still shows what
    // it holds.
    let mut nested = pair(0);
    nested[5].1 = vec![(parent, U(1)), (x, F(30.0))];
    let (px, _, notes) = scene(nested.clone());
    assert_eq!((at(&px, 75, 50), at(&px, 100, 50), notes.len()), (red, blue, 0));
    nested[1].1.push((129, U(1)));
    assert_eq!(at(&scene(nested).0, 75, 50), blue);
    // Shapes that are stacked across their groups (the red one is first in the file, so
    // on top, and the blue one is in a group that is before it) are said to be.
    let mut across = vec![artboard("Main"), (NODE, vec![(parent, U(0))])];
    across.extend(boxed(2, 60.0, 0xffff_0000));
    across.extend(boxed(6, 60.0, 0xff00_00ff));
    across[6].1[0] = (parent, U(1));
    let notes = scene(across).2;
    assert!(notes.len() == 1 && notes[0].starts_with("a stacking of shapes"), "{notes:?}");
    // A path in a group in a Shape is the Shape's, as Rive's (`..._grouped_paths`): nothing said.
    let grouped = vec![artboard("Main"), (SHAPE, vec![(parent, U(0))]), (NODE, vec![(parent, U(1))]), (RECTANGLE, vec![(parent, U(2)), (path_w, F(40.0))])];
    assert!(scene(grouped).2.is_empty());
    // What a paint holds that has no name is said by its number.
    let odd = vec![artboard("Main"), (FILL, vec![(parent, U(0))]), (9999, vec![(parent, U(1))])];
    assert_eq!(scene(odd).2, ["objects of a kind this importer has no name for (9999)"]);

    // An artboard's own paint is placed from its origin, as what is in it is: a gradient
    // from 100 left of the middle to 100 right of it goes from edge to edge.
    let mut middle = vec![(ARTBOARD, vec![(width, F(200.0)), (height, F(100.0)), (11, F(0.5)), (12, F(0.5))])];
    middle.extend([(FILL, vec![(parent, U(0))]), (LINEAR, vec![(parent, U(1)), (42, F(-100.0)), (34, F(100.0))])]);
    middle.extend([(STOP, vec![(parent, U(2)), (38, C(0xffff_0000))]), (STOP, vec![(parent, U(2)), (38, C(0xff00_00ff)), (39, F(1.0))])]);
    middle.extend(boxed(5, 0.0, 0xff00_ff00));
    let (px, source, _) = scene(middle);
    assert!(source.contains(r#""x0": 0.0"#) && source.contains(r#""x1": 200.0"#) && source.contains(r#""y0": 50.0"#), "{source}");
    assert!(at(&px, 2, 20)[0] > 240 && at(&px, 197, 20)[2] > 240, "{:?} {:?}", at(&px, 2, 20), at(&px, 197, 20));
    assert_eq!(at(&px, 100, 95), [0, 255, 0, 255]);

    // A file may have an object before what holds it, and a Shape that does not say
    // what holds it is the artboard's own.
    let late = vec![
        artboard("Main"),
        (RECTANGLE, vec![(parent, U(2)), (path_w, F(40.0)), (path_h, F(20.0))]),
        (SHAPE, vec![(x, F(60.0)), (y, F(50.0))]),
        (FILL, vec![(parent, U(2))]),
        (SOLID, vec![(parent, U(3)), (37, C(0xffff_0000))]),
    ];
    let (px, _, notes) = scene(late);
    assert_eq!((at(&px, 60, 50), notes.len()), (red, 0));
    // What says it is in an object the artboard has not is said to be in none; a number
    // too large to be one of a design is as if it were not given.
    let astray = vec![artboard("Main"), (NODE, vec![(parent, U(99))]), (NODE, vec![(parent, U(0)), (rotation, F(f32::MAX)), (x, F(f32::INFINITY))])];
    assert_eq!(scene(astray).2, ["objects that nothing of their artboard holds"]);

    // A bone is a group: a root bone where it says, a bone at the end of the one it is
    // on. A box on a bone that is on a root bone 40 long at 60 is at 100.
    let mut boned = vec![artboard("Main"), (41, vec![(parent, U(0)), (x, F(60.0)), (y, F(50.0)), (89, F(40.0))]), (40, vec![(parent, U(1))])];
    boned.extend(boxed(3, 0.0, 0xffff_0000));
    boned[3].1 = vec![(parent, U(2))];
    let (px, _, notes) = scene(boned);
    assert_eq!((at(&px, 100, 50), at(&px, 60, 50), notes.len()), (red, none, 0));
    // A Solo shows the one of its groups that it names (296: here the blue box, which
    // has the sixth place), and none of the others.
    let mut solo = vec![artboard("Main"), (147, vec![(parent, U(0)), (296, U(6))])];
    solo.extend(boxed(2, 60.0, 0xffff_0000));
    solo.extend(boxed(6, 140.0, 0xff00_00ff));
    (solo[2].1[0], solo[6].1[0]) = ((parent, U(1)), (parent, U(1)));
    let (px, _, notes) = scene(solo);
    assert_eq!((at(&px, 60, 50), at(&px, 140, 50), notes.len()), (none, blue, 0));

    // Groups as deep as a document can be read back come in (46 of them here, with the
    // Shape and its paint in the last), and deeper ones are refused: nothing overflows.
    let deep = |groups: u64| {
        let mut objects = vec![artboard("Main")];
        objects.extend((0..groups).map(|within| (NODE, vec![(parent, U(within))])));
        objects.extend(boxed(groups + 1, 60.0, 0xffff_0000));
        objects[groups as usize + 1].1[0] = (parent, U(groups));
        riv_bytes(7, &[], &objects)
    };
    assert_eq!(at(&render(&import(&deep(46)).unwrap().0, 200, 100, 0.0), 60, 50), red);
    assert!(import(&deep(47)).unwrap_err().contains("deep"));
    assert!(import(&deep(100_000)).unwrap_err().contains("deep"));

    // Two artboards of one name are told apart; what is not an artboard's is left out.
    let twice = scene(vec![artboard("Main"), artboard("Main")]).1;
    assert!(twice.contains(r#""name": "Main""#) && twice.contains(r#""name": "Main 2""#), "{twice}");

    // What is no Rive file, of another version, with no artboard, or cut short, is refused
    // and said: no bytes of it panic.
    assert!(import(b"RIVX\x07\x00\x00\x00").unwrap_err().contains("not a Rive file"));
    assert!(import(&riv_bytes(6, &[], &[artboard("Main")])).unwrap_err().contains("version 6"));
    assert!(import(&riv_bytes(7, &[], &[(23, vec![])])).unwrap_err().contains("no artboard"));
    let mut whole = vec![artboard("Main")];
    whole.extend(boxed(1, 60.0, 0xffff_0000));
    let whole = riv_bytes(7, &[(60000, 2)], &whole);
    for cut in 0..whole.len() {
        let _ = import(&whole[..cut]);
        let mut changed = whole.clone();
        changed[cut] ^= 0xff;
        let _ = import(&changed);
    }
    assert!(import(&whole[..whole.len() - 3]).unwrap_err().contains("cut short"));
}

#[test]
fn a_rive_file_comes_in_with_its_animations() {
    use Rv::*;
    let (parent, name, x, y) = (5, 4, 13, 14);
    // An artboard of 200 by 100 with two boxes of one name: a red one at (20, 50), which
    // has the places 1 to 4, and a green one under it; a curve that is nearly there at
    // once (place 9); then what `after` adds.
    let scene = |after: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))])];
        for (first, down, color) in [(1, 50.0, 0xffff_0000u32), (5, 80.0, 0xff00_ff00)] {
            objects.extend([
                (3, vec![(parent, U(0)), (name, S("box")), (x, F(20.0)), (y, F(down))]),
                (7, vec![(parent, U(first)), (20, F(20.0)), (21, F(20.0))]),
                (20, vec![(parent, U(first))]),
                (18, vec![(parent, U(first + 2)), (37, C(color))]),
            ]);
        }
        objects.push((28, vec![(63, F(0.0)), (64, F(1.0)), (65, F(0.0)), (66, F(0.9))]));
        objects.extend(after);
        import_bytes("moves.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    // An animation of ten frames a second and a second long; an object and a property
    // of it that is keyed; a key of a number.
    let animation = |more: Vec<(u64, Rv)>| (31, [vec![(55, S("move")), (56, U(10)), (57, U(10))], more].concat());
    let keyed = |object: u64, property: u64| [(25, vec![(51, U(object))]), (26, vec![(53, U(property))])];
    let key = |frame: u64, value: f32, more: Vec<(u64, Rv)>| (30, [vec![(67, U(frame)), (70, F(value))], more].concat());
    let at = |source: &str, seconds: f32, x: u32, y: u32| pixel(&render(source, 200, 100, seconds), 200, x, y);
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);
    // The red box keyed from 20 to 180 over the second, its first key going as `first` says.
    let moved = |before: Vec<(u64, Vec<(u64, Rv)>)>, about: Vec<(u64, Rv)>, first: Vec<(u64, Rv)>| {
        let mut objects = before;
        objects.push(animation(about));
        objects.extend(keyed(1, 13));
        objects.extend([key(0, 20.0, first), key(10, 180.0, vec![])]);
        scene(objects)
    };

    // Straight (1): half way at half the time. The box is found by a name no other has:
    // the green one keeps the one the file gives both.
    // (A work area that is not on is none.)
    let (source, notes) = moved(vec![], vec![(60, U(5)), (61, U(10))], vec![(68, U(1))]);
    assert_eq!((at(&source, 0.5, 100, 50), at(&source, 0.5, 20, 50), notes.len()), (red, none, 0), "{source}");
    assert!(source.contains(r#""target": "box 2""#) && source.matches(r#""name": "box""#).count() == 1, "{source}");
    // A key that does not say how it goes holds until the next.
    let (source, _) = moved(vec![], vec![], vec![]);
    assert_eq!((at(&source, 0.5, 20, 50), at(&source, 0.5, 100, 50)), (red, none), "{source}");
    // Along its curve (2, and the curve by its place): this one is all but there by half the time.
    let (source, _) = moved(vec![], vec![], vec![(68, U(2)), (69, U(9))]);
    assert_eq!((at(&source, 0.5, 175, 50), at(&source, 0.5, 100, 50)), (red, none), "{source}");
    assert!(source.contains(r#""easeY1": 1.0"#) && source.contains(r#""easeX2": 0.0"#) && source.contains(r#""easeY2": 0.9"#), "{source}");
    // A curve of another kind goes straight, and that is said.
    let (source, notes) = moved(vec![(972, vec![])], vec![], vec![(68, U(2)), (69, U(10))]);
    assert_eq!(at(&source, 0.5, 100, 50), red);
    assert_eq!(notes, ["eases that are a ScriptedInterpolator (they go straight)"]);
    // A curve of values (138: its handles' heights are values, here 100 and 100 between 20
    // and 180) is a cubic ease of the way, its heights as parts of it: half and half.
    let value = |y1: f32, y2: f32| moved(vec![(138, vec![(63, F(0.2)), (64, F(y1)), (65, F(0.8)), (66, F(y2))])], vec![], vec![(68, U(2)), (69, U(10))]);
    let (source, notes) = value(100.0, 100.0);
    assert!(
        notes.is_empty() && source.contains(r#""easeY1": 0.5"#) && source.contains(r#""easeY2": 0.5"#) && source.contains(r#""easeX1": 0.2"#),
        "{notes:?} {source}"
    );
    assert_eq!((at(&source, 0.5, 95, 50), at(&source, 0.5, 125, 50)), (red, none));
    // (Between two keys of one value it bulges away and back, which no ease says: keys between,
    // where going straight would not put it, as Rive's curve has it: to 80 half way, from 20
    // with heights of 80. Flat (heights at its value), it goes straight. Nothing is said.)
    let mut level = vec![(138, vec![(64, F(100.0)), (66, F(100.0))]), animation(vec![])];
    level.extend(keyed(1, 13));
    level.extend([key(0, 20.0, vec![(68, U(2)), (69, U(10))]), key(10, 20.0, vec![])]);
    let (source, notes) = scene(level.clone());
    let track = all(&source, "Track").remove(0);
    let values: Vec<f64> = track["children"].as_array().unwrap().iter().map(|key| key["value"].as_f64().unwrap()).collect();
    let most = values.iter().copied().fold(0.0, f64::max);
    assert!(notes.is_empty() && values.len() > 3 && (most - 80.0).abs() < 2.0, "{notes:?} {values:?}");
    // (Keys out of the order of their frames are not looked between: straight, said.)
    let mut back = level.clone();
    back.truncate(back.len() - 2);
    back.extend([key(10, 20.0, vec![(68, U(2)), (69, U(10))]), key(0, 20.0, vec![])]);
    assert_eq!(scene(back).1, ["eases that are a CubicValueInterpolator (they go straight)"]);
    level[0] = (138, vec![(64, F(20.0)), (66, F(20.0))]);
    let (source, notes) = scene(level);
    assert_eq!((all(&source, "Key").len(), notes.len()), (2, 0), "{source}");
    // (Between two that differ less than they are written to, three places down, its heights
    // are of no way between them: straight, and said; flat, nothing is lost.)
    let mut drift = vec![(138, vec![(64, F(100.0)), (66, F(100.0))]), animation(vec![])];
    drift.extend(keyed(1, 13));
    drift.extend([key(0, 20.0, vec![(68, U(2)), (69, U(10))]), key(10, 20.000_02, vec![])]);
    assert_eq!(scene(drift.clone()).1, ["eases that are a CubicValueInterpolator (they go straight)"]);
    drift[0] = (138, vec![(64, F(20.0)), (66, F(20.0))]);
    assert!(scene(drift).1.is_empty());
    // (But a turn that moves less than that in radians is written in degrees, where it
    // moves: its curve stays.)
    let mut turning = vec![(138, vec![(64, F(1.0002)), (66, F(1.0002))]), animation(vec![])];
    turning.extend(keyed(1, 15));
    turning.extend([key(0, 1.0001, vec![(68, U(2)), (69, U(10))]), key(10, 1.0003, vec![])]);
    let (source, notes) = scene(turning);
    assert!(notes.is_empty() && source.contains(r#""easeY1": 0.4"#) && source.contains(r#""easeY2": 0.4"#), "{notes:?} {source}");
    // (A color's key along an elastic swing: Zuri's color does not go past its key, said.)
    let mut swinging = vec![(174, vec![(405, U(1))]), animation(vec![])];
    swinging.extend(keyed(4, 37));
    swinging.extend([(37, vec![(67, U(0)), (68, U(2)), (69, U(10)), (88, C(0xffff_0000))]), (37, vec![(67, U(10)), (88, C(0xff00_00ff))])]);
    assert_eq!(scene(swinging).1, ["elastic eases of a color (Zuri's color does not swing past its key)"]);
    // (A color's key along one goes straight in Rive, as here, and nothing is said.)
    let mut tint = vec![(138, vec![(64, F(100.0))]), animation(vec![])];
    tint.extend(keyed(4, 37));
    tint.extend([(37, vec![(67, U(0)), (68, U(2)), (69, U(10)), (88, C(0xffff_0000))]), (37, vec![(67, U(10)), (88, C(0xff00_00ff))])]);
    assert!(scene(tint).1.is_empty());
    // An elastic one (405: 0 in, 1 out, 2 both; 406 how far it swings past; 407 how long a
    // swing takes) is Zuri's elastic, the same curve. Both ways, Zuri counts the period over
    // half the way; an amplitude under 1 is as Rive's.
    use serde_json::json;
    let elastic =
        |easing: u64, amplitude: f32| moved(vec![(174, vec![(405, U(easing)), (406, F(amplitude)), (407, F(0.3))])], vec![], vec![(68, U(2)), (69, U(10))]);
    let fields = |source: &str| {
        let document: serde_json::Value = serde_json::from_str(source).unwrap();
        let key = &document["children"][0]["children"].as_array().unwrap().iter().find(|o| o["type"] == "Animation").unwrap()["children"][0]["children"][0];
        (key["interp"].clone(), key["amplitude"].clone(), key["period"].clone())
    };
    let (source, notes) = elastic(1, 1.5);
    assert_eq!((fields(&source), notes.len()), ((json!("elastic"), json!(1.5), json!(0.3)), 0));
    assert_eq!(fields(&elastic(0, 1.5).0), (json!("elasticIn"), json!(1.5), json!(0.3)));
    let (source, notes) = elastic(2, 0.5);
    assert_eq!((fields(&source), notes.len()), ((json!("elasticInOut"), json!(0.5), json!(0.15)), 0));
    // (An easing Rive does not know goes straight in Rive: so here, and said. A key that
    // holds is no swing, whatever curve it names.)
    assert_eq!(elastic(3, 1.5).1, ["eases that are a ElasticInterpolator (they go straight)"]);
    let (_, notes) = moved(vec![(174, vec![(405, U(1))])], vec![], vec![(68, U(0)), (69, U(10))]);
    assert!(notes.is_empty(), "{notes:?}");
    // An animation with a work area is that stretch of itself: from frame 5 here, where
    // the box is half way, and five frames long.
    let (source, _) = moved(vec![], vec![(60, U(5)), (61, U(10)), (62, B(true))], vec![(68, U(1))]);
    assert_eq!(at(&source, 0.0, 100, 50), red);
    assert!(source.contains(r#""duration": 5.0"#) && source.contains(r#""frame": -5.0"#), "{source}");

    // A color is keyed on its paint, which is named for it: half way from red to blue.
    // (Both boxes keyed: each has a name of its own.)
    let mut tinted = vec![animation(vec![])];
    tinted.extend(keyed(4, 37));
    tinted.extend([(37, vec![(67, U(0)), (68, U(1)), (88, C(0xffff_0000))]), (37, vec![(67, U(10)), (88, C(0xff00_00ff))])]);
    for object in [1, 5] {
        tinted.extend(keyed(object, 16));
        tinted.push(key(0, 1.0, vec![]));
    }
    let (source, notes) = scene(tinted);
    assert!(source.contains(r#""target": "box 2""#) && source.contains(r#""target": "box 3""#), "{source}");
    let half = at(&source, 0.5, 20, 50);
    assert!(half[0].abs_diff(128) < 3 && half[1] == 0 && half[2].abs_diff(128) < 3 && notes.is_empty(), "{half:?} {notes:?}");
    assert!(source.contains(r#""target": "Fill""#) && source.contains(r#""property": "color""#), "{source}");

    // A hidden Shape is in the document as its outline, with no paint: a key of its
    // paint is of nothing, which Rive draws nothing of either (unsaid), and the document
    // is still one that builds; but said where its being hidden is keyed (129). (Places
    // 10 to 13: the Shape, its box, its paint, the paint's color.)
    let mut unseen =
        vec![(3, vec![(parent, U(0)), (129, U(1))]), (7, vec![(parent, U(10)), (20, F(9.0))]), (20, vec![(parent, U(10))]), (18, vec![(parent, U(12))])];
    unseen.push(animation(vec![]));
    unseen.extend(keyed(13, 37));
    unseen.push((37, vec![(67, U(0))]));
    unseen.extend(keyed(11, 20));
    unseen.push(key(0, 5.0, vec![]));
    let (source, notes) = scene(unseen.clone());
    assert_eq!((at(&source, 0.5, 20, 50), notes.len()), (red, 0));
    assert!(source.contains(r#""property": "width""#), "{source}");
    unseen.extend(keyed(10, 129));
    unseen.push(key(0, 0.0, vec![]));
    assert!(scene(unseen).1.contains(&"keys of SolidColor colorValue".to_string()));
    // Ten thousand animations of one name are each given their own, and soon.
    let (source, _) = scene(vec![animation(vec![]); 10_000]);
    assert!(source.contains(r#""name": "move 10000""#));

    // How an animation loops and how fast, a whole frame at a time; a turn in degrees; a second animation of one
    // name. And what is not keyed is said: a property Zuri has not, an object the file
    // has not, a key that is no number, the color of a paint that is hidden (place 10,
    // its color 11), and where a path is that is not placed by its middle (place 12):
    // one that is has its width keyed.
    let mut rest = vec![(20, vec![(parent, U(1)), (41, B(false))]), (18, vec![(parent, U(10))]), (7, vec![(parent, U(1)), (123, F(0.0))])];
    rest.push(animation(vec![(59, U(2)), (58, F(2.0)), (376, B(true))]));
    rest.extend(keyed(1, 15));
    rest.push(key(10, std::f32::consts::FRAC_PI_2, vec![]));
    for (object, property) in [(2, 123), (99, 13), (12, 13), (2, 20)] {
        rest.extend(keyed(object, property));
        rest.push(key(0, 0.0, vec![]));
    }
    rest.extend(keyed(11, 37));
    rest.push((37, vec![(67, U(0))]));
    rest.extend(keyed(4, 37));
    rest.push(key(0, 0.0, vec![]));
    rest.extend(keyed(1, 13));
    rest.push((84, vec![(67, U(0))]));
    // (A property with no keys at all; then a second animation called "move", and one
    // that is called what the second is given.)
    rest.extend(keyed(5, 14));
    rest.extend([animation(vec![]), (31, vec![(55, S("move 2"))])]);
    let (source, notes) = scene(rest);
    let wanted = [
        r#""loop": "pingpong""#,
        r#""speed": 2.0"#,
        r#""quantize": true"#,
        r#""property": "rotation""#,
        r#""value": 90.0"#,
        r#""name": "move 2""#,
        r#""name": "move 2 2""#,
    ];
    for wanted in wanted.into_iter().chain([r#""property": "width""#]) {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    let said = [
        "keys of Rectangle originX",
        "keys of Rectangle x",
        "keys of Shape x",
        "keys of Shape y",
        "keys of SolidColor colorValue (2)",
        "keys of an object of no known kind x",
    ];
    assert_eq!(notes, said);
    // (A key of a kind that is not imported gives its object no name: the red box's paint has none.)
    assert!(source.matches(r#""type": "Track""#).count() == 2 && !source.contains(r#""name": "Fill"#), "{source}");

    // A box placed by its left edge (123: `originX` 0; and what `own` gives it), 40 wide
    // at x 100, sized along x (16) from 1 to 2: its left edge stays, its right goes from 140
    // to 180 (Zuri's box is placed by its middle, which is keyed with it). Its width keyed
    // too: that is said.
    let edge = |own: Vec<(u64, Rv)>, more: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![
            (1, vec![(7, F(200.0)), (8, F(100.0))]),
            (3, vec![(parent, U(0)), (x, F(100.0)), (y, F(50.0))]),
            (7, [vec![(parent, U(1)), (20, F(40.0)), (21, F(20.0)), (123, F(0.0))], own].concat()),
            (20, vec![(parent, U(1))]),
            (18, vec![(parent, U(3)), (37, C(0xffff_0000))]),
            animation(vec![]),
        ];
        objects.extend(keyed(2, 16));
        objects.extend([key(0, 1.0, vec![(68, U(1))]), key(10, 2.0, vec![])]);
        objects.extend(more);
        import_bytes("edge.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let (source, notes) = edge(vec![], vec![]);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(
        [0.0, 1.0].map(|seconds| [at(&source, seconds, 102, 50), at(&source, seconds, 150, 50), at(&source, seconds, 170, 50)]),
        [[red, none, none], [red, red, red]]
    );
    let mut wide = keyed(2, 20).to_vec();
    wide.push(key(0, 40.0, vec![]));
    assert!(edge(vec![], wide).1.iter().any(|note| note.starts_with("keys of Rectangle")), "both size it along x");
    // (Placed by its top left corner, its height keyed as well, 20 to 40: each keys its own
    // axis of the middle, one Track each, none holding the other's still; by the end it is
    // from 50 down to 90. Its origin keyed: its middle would go otherwise, said.)
    let mut tall = keyed(2, 21).to_vec();
    tall.extend([key(0, 20.0, vec![(68, U(1))]), key(10, 40.0, vec![])]);
    let (source, notes) = edge(vec![(124, F(0.0))], tall);
    assert!(notes.is_empty() && source.matches(r#""property": "y""#).count() == 1 && source.matches(r#""property": "x""#).count() == 1, "{notes:?}");
    assert_eq!([at(&source, 1.0, 170, 85), at(&source, 0.0, 170, 85), at(&source, 0.0, 102, 52)], [red, none, red]);
    let mut moved_origin = keyed(2, 123).to_vec();
    moved_origin.extend([key(0, 0.0, vec![]), key(10, 1.0, vec![])]);
    assert!(edge(vec![], moved_origin).1.iter().any(|note| note == "keys of Rectangle scaleX"), "its origin keyed");
    // (Its width keyed where its size along x is 0 at rest: the two move it as their
    // product, never in a line, said.)
    let mut wide = keyed(2, 20).to_vec();
    wide.extend([key(0, 0.0, vec![]), key(10, 40.0, vec![])]);
    assert!(edge(vec![(16, F(0.0))], wide).1.iter().any(|note| note.starts_with("keys of Rectangle")), "a product");
    // (A height keyed with no keys, by its top, where its size along x moves the middle the
    // other way: said, no Tracks.)
    let (source, notes) = edge(vec![(124, F(0.0))], keyed(2, 21).to_vec());
    assert!(notes.contains(&"keys of Rectangle height".to_string()) && !source.contains(r#""property": "height""#), "{notes:?}");

    // The gradient of an artboard that is placed from its middle: its start keyed from
    // 100 left of the middle to the middle is from the left edge to 100, where all to
    // the left is the first stop's red; a stop's color and place are keyed on the stop.
    let mut gradient = vec![
        (1, vec![(7, F(200.0)), (8, F(100.0)), (11, F(0.5)), (12, F(0.5))]),
        (20, vec![(parent, U(0))]),
        (22, vec![(parent, U(1)), (42, F(-100.0)), (34, F(100.0)), (46, F(0.5))]),
        (19, vec![(parent, U(2)), (38, C(0xffff_0000))]),
        (19, vec![(parent, U(2)), (38, C(0xff00_00ff)), (39, F(1.0))]),
        animation(vec![]),
    ];
    gradient.extend(keyed(2, 42));
    gradient.extend([key(0, -100.0, vec![(68, U(1))]), key(10, 0.0, vec![])]);
    gradient.extend(keyed(4, 39));
    gradient.push(key(0, 1.0, vec![]));
    gradient.extend(keyed(4, 38));
    gradient.push((37, vec![(67, U(0)), (88, C(0xff00_00ff))]));
    let (source, notes) = import_bytes("gradient.riv", &riv_bytes(7, &[], &gradient)).unwrap();
    for wanted in [
        r#""target": "LinearGradient""#,
        r#""property": "x0""#,
        r#""value": 100.0"#,
        r#""target": "GradientStop""#,
        r#""property": "position""#,
        r##""value": "#0000ff80""##,
    ] {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    let (first, last) = (at(&source, 0.0, 50, 20), at(&source, 1.0, 50, 20));
    assert!(first[2] > 40 && last[2] == 0 && last[0] == 255 && notes.is_empty(), "{first:?} {last:?} {notes:?}");
    // Its opacity keyed (46: 0.5 to 1) is each stop's color keyed, its alpha so much: Zuri's
    // gradient has no opacity. Not where the animation keys a stop's color too: said.
    let mut faded = gradient[..6].to_vec();
    faded.extend(keyed(2, 46));
    faded.extend([key(0, 0.5, vec![(68, U(1))]), key(10, 1.0, vec![])]);
    let (source, notes) = import_bytes("faded.riv", &riv_bytes(7, &[], &faded)).unwrap();
    let stops: Vec<_> = all(&source, "Track")
        .iter()
        .map(|track| (track["property"].clone(), track["children"][0]["value"].clone(), track["children"][1]["value"].clone()))
        .collect();
    assert_eq!(
        (stops, notes.len()),
        (vec![(json!("color"), json!("#ff000080"), json!("#ff0000")), (json!("color"), json!("#0000ff80"), json!("#0000ff"))], 0),
        "{source}"
    );
    assert!((at(&source, 0.0, 10, 20)[3] < 140) && (at(&source, 1.0, 10, 20)[3] == 255), "faded in");
    // (A stop's color bound (447, of 38) where keys fade its gradient: the Bind, every frame,
    // would undo the keys: left out, and said.)
    let mut bound = faded.clone();
    bound.insert(4, (447, vec![(586, U(38)), (588, D(vec![0, 0]))]));
    let (source, notes) = import_bytes("bound.riv", &riv_bytes(7, &[], &bound)).unwrap();
    let said = "binds of a stop's color where keys fade its gradient (they would undo the keys)".to_string();
    assert!(all(&source, "Bind").is_empty() && notes.contains(&said), "{notes:?}");
    // (Along an elastic swing, said once for all the stops: a color does not swing past its key.)
    let mut swung = [&gradient[..5], &[(174, vec![(405, U(1))]), gradient[5].clone()]].concat();
    swung.extend(keyed(2, 46));
    swung.extend([key(0, 0.5, vec![(68, U(2)), (69, U(5))]), key(10, 1.0, vec![])]);
    let (_, notes) = import_bytes("swung.riv", &riv_bytes(7, &[], &swung)).unwrap();
    assert_eq!(notes, ["elastic eases of a color (Zuri's color does not swing past its key)"]);
    // (A stop's color keyed in another animation is said too.)
    let mut other = faded.clone();
    other.extend([animation(vec![]), keyed(4, 38)[0].clone(), keyed(4, 38)[1].clone(), (37, vec![(67, U(0)), (88, C(0xff00_00ff))])]);
    let (_, notes) = import_bytes("other.riv", &riv_bytes(7, &[], &other)).unwrap();
    assert_eq!(notes, ["keys of LinearGradient opacity"]);
    gradient.extend(keyed(2, 46));
    gradient.push(key(0, 0.5, vec![]));
    let (_, notes) = import_bytes("gradient.riv", &riv_bytes(7, &[], &gradient)).unwrap();
    assert_eq!(notes, ["keys of LinearGradient opacity"]);

    // The points of a path keyed: Zuri keys the path's outline. A red square from (20, 20)
    // to (60, 60), its corners at the places 3 to 6, and the two on the right (4 and 5)
    // keyed to 160, each going as `ways` says, in an animation for each of `longs`, that
    // many frames long.
    let cornered = |animations: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (16, vec![(parent, U(1)), (32, B(true))])];
        objects.extend([(20.0, 20.0), (60.0, 20.0), (60.0, 60.0), (20.0, 60.0)].map(|(px, py)| (5, vec![(parent, U(2)), (24, F(px)), (25, F(py))])));
        objects.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(7)), (37, C(0xffff_0000))])]);
        objects.push((28, vec![(63, F(0.0)), (64, F(1.0)), (65, F(0.0)), (66, F(0.9))]));
        objects.extend(animations);
        import_bytes("square.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let square = |ways: [Vec<(u64, Rv)>; 2], longs: &[u64]| {
        let mut animations = Vec::new();
        for &long in longs {
            animations.push((31, vec![(56, U(10)), (57, U(long))]));
            for (corner, way) in [4, 5].into_iter().zip(&ways) {
                animations.extend(keyed(corner, 24));
                animations.extend([key(0, 60.0, way.clone()), key(long, 160.0, vec![])]);
            }
        }
        cornered(animations)
    };
    let keys = |source: &str| source.matches(r#""type": "Key""#).count();
    // (A path that is hidden (pathFlags 128: 1) is not part of its Shape: keys of its points
    // and of its scale (16) are of nothing drawn, and nothing is said of them.)
    let (_, notes) = cornered(vec![]);
    assert!(notes.is_empty(), "{notes:?}");
    let mut hidden = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (16, vec![(parent, U(1)), (32, B(true)), (128, U(1))])];
    hidden.extend([(20.0, 20.0), (60.0, 20.0), (60.0, 60.0)].map(|(px, py)| (5, vec![(parent, U(2)), (24, F(px)), (25, F(py))])));
    hidden.push((31, vec![(56, U(10)), (57, U(10))]));
    hidden.extend(keyed(3, 24));
    hidden.push(key(0, 30.0, vec![]));
    hidden.extend(keyed(2, 16));
    hidden.push(key(0, 2.0, vec![]));
    let (source, notes) = import_bytes("hidden.riv", &riv_bytes(7, &[], &hidden)).unwrap();
    assert!(notes.is_empty() && !source.contains(r#""type": "Track""#), "{notes:?} {source}");
    // (Its flags keyed (KeyFrameId 50), it may be shown: they are said.)
    hidden.extend(keyed(2, 128));
    hidden.push((50, vec![(67, U(0)), (122, U(0))]));
    let (_, notes) = import_bytes("hidden.riv", &riv_bytes(7, &[], &hidden)).unwrap();
    assert!(notes.contains(&"keys of PointsPath scaleX".to_string()), "{notes:?}");
    // Both straight: the outline goes straight from the one to the other, and that is
    // two keys; half way, the square reaches to 110.
    let (source, notes) = square([vec![(68, U(1))], vec![(68, U(1))]], &[10]);
    assert!(source.contains(r#""value": "M20 20 L60 20 L60 60 L20 60 Z""#) && source.contains(r#""value": "M20 20 L160 20 L160 60 L20 60 Z""#), "{source}");
    assert_eq!((keys(&source), at(&source, 0.5, 105, 40), at(&source, 0.5, 115, 40), notes.len()), (2, red, none, 0), "{source}");
    // Both along one curve: two keys still, the first with the curve.
    let (source, _) = square([vec![(68, U(2)), (69, U(9))], vec![(68, U(2)), (69, U(9))]], &[10]);
    assert_eq!((keys(&source), source.matches(r#""interp": "cubic""#).count(), at(&source, 0.5, 150, 40)), (2, 1, red), "{source}");
    // Both along an elastic swing (10: out, 1.5 past, 0.3 long): Zuri's elastic dies away
    // otherwise, so the outline is keyed frame by frame, as Rive's swing has it: at 0.2
    // seconds 0.885 of the way, to 148.5 (straight, it would be at 80).
    let swung = |long: u64| {
        let mut animations = vec![(174, vec![(405, U(1)), (406, F(1.5)), (407, F(0.3))]), (31, vec![(56, U(10)), (57, U(long))])];
        for corner in [4, 5] {
            animations.extend(keyed(corner, 24));
            animations.extend([key(0, 60.0, vec![(68, U(2)), (69, U(10))]), key(long, 160.0, vec![])]);
        }
        cornered(animations)
    };
    // (A point keyed along a curve of values between two keys of one value goes away and back,
    // as Rive's: its heights 150 and 1 (y2's own) are 90 and -59 from 60; half way, 71.6. Nothing
    // is said.)
    let mut level = vec![(138, vec![(64, F(150.0))]), (31, vec![(56, U(10)), (57, U(10))])];
    level.extend(keyed(4, 24));
    level.extend([key(0, 60.0, vec![(68, U(2)), (69, U(10))]), key(10, 60.0, vec![])]);
    let (source, notes) = cornered(level);
    assert_eq!((at(&source, 0.5, 68, 22), at(&source, 0.0, 68, 22), notes.len()), (red, none, 0), "{notes:?} {source}");
    // (A key that holds holds, whatever curve it still names: one key, not a frame each.)
    let mut held = vec![(174, vec![(405, U(1))]), (31, vec![(56, U(10)), (57, U(10))])];
    for corner in [4, 5] {
        held.extend(keyed(corner, 24));
        held.extend([key(0, 60.0, vec![(68, U(0)), (69, U(10))]), key(10, 160.0, vec![])]);
    }
    let held = cornered(held).0;
    // (Half a frame before the next key it is where it was: held, not on its way.)
    assert!(keys(&held) <= 3 && at(&held, 0.95, 100, 40) == none, "{held}");
    let (source, _) = swung(10);
    assert!(keys(&source) > 2 && !source.contains(r#""interp": "elastic""#), "{source}");
    assert_eq!((at(&source, 0.2, 144, 40), at(&source, 0.2, 153, 40)), (red, none), "{source}");
    // One straight and one that holds: no one way of going is the outline's, so it is
    // keyed where it turns (the frame before the corner that held jumps).
    let (source, _) = square([vec![(68, U(1))], vec![]], &[10]);
    assert!(keys(&source) == 3 && source.contains(r#""frame": 9.0"#) && source.contains(r#""value": "M20 20 L150 20 L60 60 L20 60 Z""#), "{source}");
    assert_eq!((at(&source, 0.5, 80, 30), at(&source, 0.5, 100, 50)), (red, none));
    // One straight and one along a curve: an outline a frame, but for those that going
    // straight between their neighbors comes near enough to.
    let (source, _) = square([vec![(68, U(1))], vec![(68, U(2)), (69, U(9))]], &[100]);
    assert!((6..60).contains(&keys(&source)), "{} keys", keys(&source));
    assert_eq!((at(&source, 5.0, 140, 55), at(&source, 5.0, 150, 25)), (red, none));
    // One corner keyed along a curve from frame 0 to 5, the other from 5 on: over the
    // first stretch the outline goes along that curve (the other corner's later key has
    // no say in it), and that is one key.
    let mut apart = vec![(31, vec![(56, U(10)), (57, U(10))])];
    apart.extend(keyed(4, 24));
    apart.extend([key(0, 60.0, vec![(68, U(2)), (69, U(9))]), key(5, 160.0, vec![])]);
    apart.extend(keyed(5, 24));
    apart.extend([key(5, 60.0, vec![]), key(10, 160.0, vec![])]);
    let source = cornered(apart).0;
    assert_eq!((keys(&source), source.matches(r#""interp": "cubic""#).count(), source.matches(r#""interp": "hold""#).count()), (3, 1, 1), "{source}");
    // Keys a frame apart: nothing between them says how the outline goes, so it holds
    // or follows a curve only where every point keyed there does.
    assert!(!square([vec![], vec![(68, U(1))]], &[1]).0.contains("interp"));
    assert!(!square([vec![(68, U(1))], vec![]], &[1]).0.contains("interp"));
    assert!(square([vec![], vec![]], &[1]).0.contains(r#""interp": "hold""#));
    // A file may say it has any number of frames: keys further apart than any are (three
    // minutes) are not looked between.
    let (source, notes) = square([vec![(68, U(1))], vec![(68, U(1))]], &[3_000_000_000]);
    assert_eq!((keys(&source), notes), (0, vec!["paths with keys of their points more than 10000 frames apart (they stand still)".to_string()]));
    // And a file's outlines are 8 MB at most. A path of a hundred points, one of them
    // keyed to and fro at every frame, is an outline of 1 KB a frame: an animation of
    // 5000 frames is within that, a second one is not, and nor is anything after it,
    // short as it is (what was looked at is spent).
    let mut heavy = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (16, vec![(parent, U(1))])];
    heavy.extend((0..100).map(|n| (5, vec![(parent, U(2)), (24, F(n as f32 + 0.125)), (25, F(n as f32 * 0.5 + 0.125))])));
    for long in [5000, 5000, 2] {
        heavy.push((31, vec![(57, U(long))]));
        heavy.extend(keyed(3, 24));
        heavy.extend((0..=long).map(|frame| key(frame, (frame % 2) as f32 * 50.0, vec![(68, U(1))])));
    }
    let (source, notes) = import_bytes("heavy.riv", &riv_bytes(7, &[], &heavy)).unwrap();
    assert_eq!((keys(&source), notes), (5001, vec!["paths keyed past what a file may have of outlines (they stand still) (2)".to_string()]));
}

#[test]
fn a_rive_file_comes_in_with_its_state_machines() {
    use serde_json::json;
    use zuri_core::Pointer;
    use Rv::*;
    let (parent, name) = (5, 4);
    // An artboard of 200 by 100: a red pad at (50, 50) (places 1 to 4), a blue lamp at
    // (150, 50) (5 to 8), an event (9), a curve (10). Two animations of a second: the
    // lamp out, the lamp lit. Then what `more` adds; `first` is the machine the artboard
    // says plays.
    let boxed = |first: u64, called: &'static str, at: f32, color: u32| {
        [
            (3, vec![(parent, U(0)), (name, S(called)), (13, F(at)), (14, F(50.0))]),
            (7, vec![(parent, U(first)), (20, F(40.0)), (21, F(40.0))]),
            (20, vec![(parent, U(first))]),
            (18, vec![(parent, U(first + 2)), (37, C(color))]),
        ]
    };
    let lit = |called: &'static str, opacity: f32| {
        [(31, vec![(55, S(called)), (56, U(10)), (57, U(10))]), (25, vec![(51, U(5))]), (26, vec![(53, U(18))]), (30, vec![(70, F(opacity))])]
    };
    let made = |first: Option<u64>, more: Vec<(u64, Vec<(u64, Rv)>)>, options: zuri_import::Options| {
        let mut objects = vec![(1, [vec![(7, F(200.0)), (8, F(100.0))], first.map(|first| (236, U(first))).into_iter().collect()].concat())];
        objects.extend(boxed(1, "pad", 50.0, 0xffff_0000));
        objects.extend(boxed(5, "lamp", 150.0, 0xff00_00ff));
        objects.extend([(128, vec![(parent, U(0)), (name, S("ping"))]), (28, vec![])]);
        objects.extend(lit("out", 0.0));
        objects.extend(lit("lit", 1.0));
        objects.extend(more);
        import_bytes_with("machine.riv", &riv_bytes(7, &[], &objects), options).unwrap()
    };
    let scene = |first: Option<u64>, more: Vec<(u64, Vec<(u64, Rv)>)>| made(first, more, zuri_import::Options::default());
    // What the objects of a kind in a document are, in its order.

    // A switch: a bool (not on), a number and a trigger; a layer that starts with the
    // lamp out, goes to lit over half a second when On, and back at once when not,
    // saying "ping". A press on the pad turns On over, sets the number to 5 and says
    // "ping".
    let switch = vec![
        (53, vec![(138, S("Switch"))]),
        (59, vec![(138, S("On"))]),
        (56, vec![(138, S("level")), (140, F(2.0))]),
        (58, vec![(138, S("go"))]),
        (57, vec![(138, S("main"))]),
        (61, vec![(149, U(0))]),
        (65, vec![(151, U(1)), (158, U(500))]),
        (71, vec![(155, U(0))]),
        (61, vec![(149, U(1))]),
        // (A wait that is not on is none.)
        (65, vec![(151, U(0)), (160, U(700))]),
        (71, vec![(155, U(0)), (156, U(1))]),
        (169, vec![(392, U(9))]),
        (614, vec![]),
        (62, vec![]),
        (63, vec![]),
        (65, vec![(151, U(0))]),
        (64, vec![]),
        (114, vec![(224, U(1)), (225, U(2))]),
        (117, vec![(227, U(0)), (228, U(2))]),
        (118, vec![(227, U(1)), (229, F(5.0))]),
        (168, vec![(389, U(9))]),
    ];
    let (source, notes) = scene(None, switch);
    // (What a transition fires that is no event, a trigger of a view model, is said: the transition is kept.)
    assert_eq!(notes, ["StateMachineFireTrigger"]);
    assert!(!source.contains("exitTime"), "{source}");
    let bytes = zuri_import::build(&source, &assets()).unwrap();
    let file = File::load(&bytes).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    let lamp = |inst: &mut Instance| {
        let mut px = vec![0u8; 200 * 100 * 4];
        let view = inst.fit(Fit::Contain, 0.5, 0.5, 200.0, 100.0);
        inst.render(&mut Raster::default(), &mut px, 200, 100, view);
        raster::unpremultiply(&mut px);
        pixel(&px, 200, 150, 50)
    };
    inst.advance(0.1);
    assert_eq!((lamp(&mut inst)[3], inst.number("level"), inst.take_events().len()), (0, Some(2.0), 0), "{source}");
    inst.pointer(Pointer::Down, 50.0, 50.0);
    inst.pointer(Pointer::Up, 50.0, 50.0);
    inst.advance(0.25);
    assert!((90..170).contains(&lamp(&mut inst)[3]), "half lit: {:?}", lamp(&mut inst));
    assert_eq!((inst.number("level"), inst.number("On"), inst.take_events()), (Some(5.0), Some(1.0), vec!["ping".to_string()]));
    inst.advance(1.0);
    assert_eq!(lamp(&mut inst), [0, 0, 255, 255]);
    // (A press beside the pad is none of its.)
    inst.pointer(Pointer::Down, 100.0, 90.0);
    inst.pointer(Pointer::Up, 100.0, 90.0);
    inst.advance(0.1);
    assert_eq!((lamp(&mut inst)[3], inst.take_events().len()), (255, 0));
    inst.pointer(Pointer::Down, 50.0, 50.0);
    inst.pointer(Pointer::Up, 50.0, 50.0);
    inst.advance(0.1);
    assert_eq!((lamp(&mut inst)[3], inst.take_events()), (0, vec!["ping".to_string(), "ping".to_string()]));

    // What a transition does to an input (a listener's action, its flags saying whose:
    // 2 a transition's as it starts, 3 as it ends), and a state's (4), which is no state
    // of the layer: the entry goes to the lamp out (1), which goes to lit over half a
    // second, turning On, and setting the level to 7 as it ends (as it starts, said).
    let acts = vec![
        (53, vec![(138, S("Acts"))]),
        (59, vec![(138, S("On"))]),
        (56, vec![(138, S("level"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1))]),
        (117, vec![(980, U(4)), (227, U(0))]),
        // (The entry's own event, after its action: said, as a state's are.)
        (169, vec![(392, U(9))]),
        (61, vec![(149, U(0))]),
        (65, vec![(151, U(2)), (158, U(500))]),
        (117, vec![(980, U(2)), (227, U(0))]),
        (118, vec![(980, U(3)), (227, U(1)), (229, F(7.0))]),
        // (Its focus cleared, said; "ping" said as it ends: its `emit`, as it starts; and once
        // more by a fire event of its own as it ends (169, 393: 1): an Emit's, said as well.)
        (1037, vec![(980, U(2))]),
        (168, vec![(980, U(3)), (389, U(9))]),
        (169, vec![(392, U(9)), (393, U(1))]),
        (61, vec![(149, U(1))]),
        // (A way back with an action as it ends, an ease along what is no curve (the event)
        // and a condition not imported: left out, and its action and ease not said.)
        (65, vec![(151, U(1)), (158, U(500)), (349, U(2)), (350, U(9))]),
        (118, vec![(980, U(3)), (227, U(1)), (229, F(2.0))]),
        (169, vec![(392, U(99))]),
        (71, vec![(155, U(0)), (156, U(5))]),
    ];
    let (source, mut notes) = scene(None, acts);
    notes.sort();
    assert_eq!(
        notes,
        [
            "events a state fires as it is left by the any state's ways, or as it is come to by none",
            "transitions with a condition that is not imported",
            "what a state does as it is come to or left",
            "what a transition does as it ends, where it takes time (it is done as it starts) (3)",
            "what a transition does that is not to an input of its machine, nor a plain change of its view model"
        ]
    );
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.1);
    assert_eq!((inst.number("On"), inst.number("level"), inst.take_events()), (Some(1.0), Some(7.0), vec!["ping".to_string(); 2]), "{source}");
    inst.advance(1.0);
    assert_eq!(lamp(&mut inst), [0, 0, 255, 255], "{source}");

    // What a transition says, and what a state is. A machine called what a Shape is:
    // the Shape, which a listener moves, gets another name. The first state draws lots
    // (536) between its ways out: to the second (its name is the first's, so it has a
    // number) when the number is 3 or more and the trigger fired, after half the
    // animation, over half of it, the state held, along the curve, three times as
    // likely; one that is off (flag 1), one with a condition that is not imported, and
    // one to the blend after 500 thousandths of a second, switching at the end.
    let ways = vec![
        (53, vec![(138, S("pad"))]),
        (59, vec![(138, S("On"))]),
        (56, vec![(138, S("level"))]),
        (58, vec![(138, S("go"))]),
        (57, vec![]),
        (61, vec![(149, U(0)), (536, U(1))]),
        (65, vec![(151, U(1)), (152, U(30)), (158, U(50)), (160, U(50)), (349, U(2)), (350, U(10)), (537, U(3))]),
        (70, vec![(155, U(1)), (156, U(3)), (157, F(3.0))]),
        (68, vec![(155, U(2))]),
        (70, vec![(155, U(7)), (157, F(1.0))]),
        (65, vec![(151, U(1)), (152, U(1))]),
        (65, vec![(151, U(1))]),
        (482, vec![]),
        (65, vec![(151, U(2)), (152, U(4)), (160, U(500)), (349, U(0))]),
        (61, vec![(149, U(0))]),
        // A blend along the number, of the two animations at 0 and at 10.
        (76, vec![(167, U(1))]),
        (75, vec![(165, U(0))]),
        (75, vec![(165, U(1)), (166, F(10.0))]),
        // A direct blend: one at half its weight, one by the number.
        (73, vec![]),
        (77, vec![(165, U(1)), (297, F(50.0)), (298, U(1))]),
        (77, vec![(165, U(0)), (168, U(1))]),
        (63, vec![]),
        (65, vec![(151, U(0))]),
        // The pointer coming over the lamp fires the trigger and brings the pad to the
        // pointer, as far from it as it was; and a listener for an event, which Zuri has not.
        (114, vec![(224, U(5)), (225, U(0))]),
        (115, vec![(227, U(2))]),
        (126, vec![(240, U(1)), (541, B(true))]),
        (114, vec![(224, U(5)), (225, U(5))]),
    ];
    // (A transition along an elastic swing (11) goes straight, which is said: Zuri's
    // Transition has no swing.)
    let mut swinging: Vec<(u64, Vec<(u64, Rv)>)> = vec![(174, vec![(405, U(1))])];
    swinging.extend(ways.iter().cloned().map(|(ty, mut props)| {
        props.iter_mut().filter(|prop| prop.0 == 350).for_each(|prop| prop.1 = U(11));
        (ty, props)
    }));
    let (swung, said) = scene(None, swinging);
    assert!(!swung.contains(r#""interp": "elastic""#) && said.contains(&"eases that are a ElasticInterpolator (they go straight)".to_string()), "{said:?}");
    // Imported with Rive's blend (asked for): each blend state stacks as Rive's, over what
    // the frame before left, or over the design values where a 1D blend resets (Rive's flag
    // 2; Rive's direct state does not read it); none is said.
    let rive = zuri_import::Options { rive_blend: true };
    let stacks = |ways: Vec<(u64, Vec<(u64, Rv)>)>| {
        let (source, notes) = made(None, ways, rive);
        zuri_import::build(&source, &assets()).unwrap();
        assert!(!notes.iter().any(|note| note.starts_with("blend states")), "{notes:?}");
        all(&source, "State")
            .into_iter()
            .filter(|state| state["kind"] == "blend" || state["kind"] == "direct")
            .map(|state| state["stack"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(stacks(ways.clone()), [json!("frame"), json!("frame")]);
    let resets = ways.iter().cloned().map(|(ty, mut props)| {
        if matches!(ty, 76 | 73) {
            props.push((536, U(2)));
        }
        (ty, props)
    });
    assert_eq!(stacks(resets.collect()), [json!("design"), json!("frame")]);
    let (source, notes) = scene(None, ways);
    zuri_import::build(&source, &assets()).unwrap();
    // (Each blend state is said: Rive mixes each animation into what the frame before left.)
    let said = [
        "blend states (Rive mixes each animation into what the frame before left, so a blend settles elsewhere than Zuri's even mix: `zuri import --rive-blend` has Rive's, and the editor asks) (2)",
        "direct blends by an input: Rive's goes to 100, Zuri's to 1 (give it a hundredth)",
        "listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported",
        "transitions with a condition that is not imported",
    ];
    assert_eq!(notes, said);
    let transitions = all(&source, "Transition");
    let first = json!({ "type": "Transition", "to": "out 2", "blend": 0.5, "exitTime": 0.5, "pause": true, "chance": 3.0,
        "interp": "cubic", "easeX1": 0.42, "easeY1": 0.0, "easeX2": 0.58, "easeY2": 1.0,
        "children": [{ "type": "Condition", "input": "level", "op": "ge", "value": 3.0 }, { "type": "Condition", "input": "go" }] });
    let third = json!({ "type": "Transition", "to": "blend", "exitTime": 0.5, "interp": "hold", "chance": 1.0, "children": [] });
    assert_eq!(transitions, [first, third, json!({ "type": "Transition", "to": "out", "children": [] })], "{source}");
    let states: Vec<_> = all(&source, "State").into_iter().map(|state| (state["name"].clone(), state["kind"].clone(), state["input"].clone())).collect();
    let (none, text) = (serde_json::Value::Null, |text: &str| json!(text));
    let wanted = [
        ("out", &none, &none),
        ("out 2", &none, &none),
        ("blend", &text("blend"), &text("level")),
        ("blend 2", &text("direct"), &none),
        ("entry", &text("entry"), &none),
    ];
    assert_eq!(states, wanted.map(|(name, kind, input)| (json!(name), kind.clone(), input.clone())), "{source}");
    let blends = [
        json!({ "type": "BlendAnimation", "animation": "out", "value": 0.0 }),
        json!({ "type": "BlendAnimation", "animation": "lit", "value": 10.0 }),
        json!({ "type": "BlendAnimation", "animation": "lit", "value": 0.5 }),
        json!({ "type": "BlendAnimation", "animation": "out", "input": "level" }),
    ];
    assert_eq!(all(&source, "BlendAnimation"), blends);
    let listener =
        json!({ "type": "Listener", "target": "lamp", "event": "enter", "input": "go", "action": "fire", "alignTarget": "pad 2", "preserveOffset": true });
    assert_eq!(all(&source, "Listener"), [listener], "{source}");
    assert_eq!(all(&source, "StateMachine")[0]["name"], "pad");

    // What Rive does and a plain reading would not. An input with a "/" in its name
    // (Zuri parts paths there), one called what a Shape is (the Shape keeps its name:
    // they are not found among the same names), a number. A state that draws lots: a
    // way with no lot is never taken; one with a condition of another kind than its
    // input is none. A blend, after one of whose animations an event is fired (the
    // state's, as it is come to: the way into it fires it; its one animation that is there mixes as Zuri's does, unsaid; the other, of no animation, is said), left after a wait (Zuri waits on a state's own
    // animation: said). A listener of the newer kind, with an object for each thing
    // it listens for (a press, the pointer coming over, a press of the second button,
    // which Zuri has none for): it turns a trigger over (not done), brings a
    // rectangle to the pointer (not done), fires the trigger.
    let fixes = vec![
        (53, vec![(138, S("M"))]),
        (59, vec![(138, S("on/off"))]),
        (58, vec![(138, S("pad"))]),
        (56, vec![(138, S("level"))]),
        (57, vec![]),
        (61, vec![(149, U(0)), (536, U(1))]),
        (65, vec![(151, U(1)), (537, U(0))]),
        (65, vec![(151, U(1))]),
        (71, vec![(155, U(1))]),
        (65, vec![(151, U(1)), (537, U(2))]),
        (76, vec![(167, U(2))]),
        (75, vec![(165, U(0))]),
        (75, vec![(165, U(99))]),
        (169, vec![(392, U(9))]),
        (78, vec![(151, U(0)), (152, U(12)), (160, U(100))]),
        (63, vec![]),
        (654, vec![(224, U(1))]),
        (155, vec![(965, U(2))]),
        (658, vec![(965, U(0))]),
        (155, vec![(965, U(3)), (468, U(1))]),
        (665, vec![]),
        (117, vec![(227, U(1))]),
        (126, vec![(240, U(2))]),
        (115, vec![(227, U(1))]),
    ];
    let (source, notes) = scene(None, fixes);
    zuri_import::build(&source, &assets()).unwrap();
    let said = [
        "BlendAnimation1D",
        "ListenerAlignTarget",
        "ListenerBoolChange",
        "inputs with a / in their name (it is a -)",
        "keys on what cannot have focus (they hear nothing)",
        "listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported",
        "transitions with a condition that is not imported",
        "waits before a blend is left (it is left at once)",
    ];
    assert_eq!(notes, said);
    let names = |source: &str, kind: &str| all(source, kind).into_iter().map(|of| of["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&source, "Property"), ["on-off", "pad", "level"]);
    // (The blend's event, as it is come to, is the way into it's.)
    let ways = [
        json!({ "type": "Transition", "to": "blend", "chance": 2.0, "emit": "ping", "children": [] }),
        json!({ "type": "Transition", "to": "out", "children": [] }),
    ];
    assert_eq!(all(&source, "Transition"), ways, "{source}");
    // (A state's event as it is left (393: 1) and the next's as it is come to: the way between
    // fires both; one of no event fires nothing, unsaid.)
    let fired = vec![
        (53, vec![(138, S("E"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1))]),
        (169, vec![(392, U(9))]),
        (169, vec![(392, U(9))]),
        (61, vec![(149, U(0))]),
        (169, vec![(392, U(9)), (393, U(1))]),
        (169, vec![]),
        (65, vec![(151, U(2))]),
        (169, vec![]),
        (61, vec![(149, U(1))]),
        (169, vec![(392, U(9))]),
    ];
    let (fired_source, fired_notes) = scene(None, fired);
    // (And the entry's way, firing two of its own: the first its `emit`, the other an
    // Emit's, as the way between fires the state's and the next's.)
    let twice = |to: &str| json!({ "type": "Transition", "to": to, "emit": "ping", "children": [ { "type": "Emit", "emit": "ping" } ] });
    assert_eq!((all(&fired_source, "Transition"), fired_notes.len()), (vec![twice("out"), twice("lit")], 0), "{fired_notes:?}");
    // (A transition's two events by its actions (168, a transition's: 980 2), and a press's
    // two by a listener's: the first its `emit`, the other an Emit's.)
    let both = vec![
        (53, vec![(138, S("E"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1))]),
        (168, vec![(980, U(2)), (389, U(9))]),
        (168, vec![(980, U(2)), (389, U(9))]),
        (61, vec![(149, U(0))]),
        (114, vec![(224, U(1)), (225, U(2))]),
        (168, vec![(389, U(9))]),
        (168, vec![(389, U(9))]),
    ];
    let (both_source, both_notes) = scene(None, both);
    let again = json!([{ "type": "Emit", "emit": "ping" }]);
    let (way, press) = (all(&both_source, "Transition").remove(0), all(&both_source, "Listener").remove(0));
    assert_eq!((&way["emit"], &way["children"], &press["emit"], &press["children"]), (&json!("ping"), &again, &json!("ping"), &again), "{both_notes:?}");
    // (In Rive's order: the state's as it is come to (`ping`, its place 1), then the way's own
    // (`pong`, 2): the first its `emit`, the way's own an Emit's.)
    let ordered = vec![
        (1, vec![(7, F(10.0)), (8, F(10.0))]),
        (128, vec![(parent, U(0)), (name, S("ping"))]),
        (128, vec![(parent, U(0)), (name, S("pong"))]),
        (31, vec![(55, S("a")), (56, U(10)), (57, U(10))]),
        (53, vec![(138, S("M"))]),
        (56, vec![(138, S("n"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1))]),
        (169, vec![(392, U(2))]),
        (118, vec![(980, U(2)), (227, U(0)), (229, F(3.0))]),
        (61, vec![(149, U(0))]),
        (169, vec![(392, U(1))]),
    ];
    let (ordered_source, ordered_notes) = import_bytes("ordered.riv", &riv_bytes(7, &[], &ordered)).unwrap();
    let way = all(&ordered_source, "Transition").remove(0);
    let actions = json!([{ "type": "Emit", "emit": "pong" }, { "type": "Action", "input": "n", "action": "set", "value": 3.0 }]);
    assert_eq!((&way["emit"], &way["children"]), (&json!("ping"), &actions), "{ordered_notes:?} {ordered_source}");
    // (A way's own as Rive fires them: those as it starts (`ping`), then those as it ends
    // (`pong`, 393: 1), whatever the file's order; over half a second, `pong` is said as done
    // as it starts, and one as it ends that names no event (99) is passed over, not said so.
    // A way back to its own state is none: Rive's never takes one (`canChangeState`).)
    let looped = vec![
        (1, vec![(7, F(10.0)), (8, F(10.0))]),
        (128, vec![(parent, U(0)), (name, S("ping"))]),
        (128, vec![(parent, U(0)), (name, S("pong"))]),
        (31, vec![(55, S("a")), (56, U(10)), (57, U(10))]),
        (53, vec![(138, S("M"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1)), (158, U(500))]),
        (169, vec![(392, U(2)), (393, U(1))]),
        (169, vec![(392, U(1))]),
        (169, vec![(392, U(99)), (393, U(1))]),
        (61, vec![(149, U(0))]),
        (65, vec![(151, U(1))]),
        (169, vec![(392, U(1))]),
    ];
    let (looped_source, looped_notes) = import_bytes("looped.riv", &riv_bytes(7, &[], &looped)).unwrap();
    let ways = all(&looped_source, "Transition");
    assert_eq!((ways.len(), &ways[0]["emit"], &ways[0]["children"]), (1, &json!("ping"), &json!([{ "type": "Emit", "emit": "pong" }])), "{looped_source}");
    let at_end = "what a transition does as it ends, where it takes time (it is done as it starts)";
    assert!(looped_notes.contains(&"StateMachineFireEvent".to_string()) && looped_notes.contains(&at_end.to_string()), "{looped_notes:?}");
    // (A way's own two, `pong` then `ping`, and its change of `n`: its Emits before its
    // Actions, as Rive fires its events and then does what it does.)
    let mut own = ordered.clone();
    own.truncate(own.len() - 2);
    own.insert(own.len() - 1, (169, vec![(392, U(1))]));
    own.push((61, vec![(149, U(0))]));
    let (own_source, own_notes) = import_bytes("own.riv", &riv_bytes(7, &[], &own)).unwrap();
    let way = all(&own_source, "Transition").remove(0);
    let actions = json!([{ "type": "Emit", "emit": "ping" }, { "type": "Action", "input": "n", "action": "set", "value": 3.0 }]);
    assert_eq!((&way["emit"], &way["children"]), (&json!("pong"), &actions), "{own_notes:?} {own_source}");
    let heard = ["down", "enter"].map(|event| json!({ "type": "Listener", "target": "pad", "event": event, "input": "pad", "action": "fire" }));
    assert_eq!(all(&source, "Listener"), heard, "{source}");

    // Two machines in one artboard: the one it says plays is first, as Zuri plays the
    // first, and its inputs have their names; an input of the other that is called
    // the same is given a number, and that is said.
    let mini = |called: &'static str| {
        [(53, vec![(138, S(called))]), (59, vec![(138, S("On"))]), (57, vec![]), (63, vec![]), (114, vec![(224, U(1)), (225, U(2))]), (117, vec![(227, U(0))])]
    };
    let (source, notes) = scene(Some(1), [mini("A"), mini("B")].concat());
    zuri_import::build(&source, &assets()).unwrap();
    let inputs: Vec<_> = all(&source, "Listener").into_iter().map(|listener| listener["input"].clone()).collect();
    assert_eq!(
        (names(&source, "StateMachine"), names(&source, "Property"), names(&source, "State")),
        (vec!["B".into(), "A".into()], vec!["On".to_string(), "On 2".into()], vec!["entry".to_string(), "entry 2".into()])
    );
    assert_eq!(inputs, [json!("On"), json!("On 2")]);
    assert_eq!(notes, ["inputs of a name another state machine's input or a view-model property of the artboard has (they have a number after it)"]);

    // A layer with no state to start in is left out, and so is a listener on what is not
    // in the document (a Shape in a Solo that does not show it: places 11 and 12). Both
    // are said, and the document builds.
    let odd = vec![
        (147, vec![(parent, U(0))]),
        (3, vec![(parent, U(11)), (name, S("unseen"))]),
        (53, vec![]),
        (59, vec![(138, S("On"))]),
        (57, vec![]),
        (61, vec![(149, U(0))]),
        (114, vec![(224, U(12)), (225, U(2))]),
        (117, vec![(227, U(0))]),
    ];
    let (source, notes) = scene(None, odd);
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(
        notes,
        [
            "layers with no state to start in",
            "listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported"
        ]
    );
    assert_eq!((all(&source, "StateMachine").len(), all(&source, "Layer").len(), all(&source, "Listener").len()), (1, 0, 0));
    assert_eq!(all(&source, "StateMachine")[0]["name"], "State Machine");

    // An event keyed in an animation is a Cue of it, and is reported as it plays (here
    // an animation that is its frames 2 to 8: the event at 5 is at 3 of it, and the one
    // at 9 is not in it); an event that opens a link has it. What an event holds for a
    // host, and where its link is to open, are said to be left.
    let cued = vec![
        (131, vec![(parent, U(0)), (name, S("link")), (248, S("https://example.com")), (249, U(1))]),
        (127, vec![(parent, U(11))]),
        (31, vec![(56, U(10)), (57, U(10)), (60, U(2)), (61, U(8)), (62, B(true))]),
        (25, vec![(51, U(9))]),
        (26, vec![(53, U(395))]),
        (171, vec![(67, U(5))]),
        (171, vec![(67, U(9))]),
    ];
    let (source, notes) = scene(None, cued);
    assert_eq!(notes, ["CustomPropertyNumber", "where the link of an event opens (in a new tab)"]);
    assert_eq!(all(&source, "Cue"), [json!({ "type": "Cue", "frame": 3.0, "emit": "ping" })]);
    assert_eq!(all(&source, "Event"), [json!({ "type": "Event", "name": "ping" }), json!({ "type": "Event", "name": "link", "url": "https://example.com" })]);
    let bytes = zuri_import::build(&source, &assets()).unwrap();
    let file = File::load(&bytes).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.play_animation(2);
    inst.advance(0.2);
    assert!(inst.take_events().is_empty());
    inst.advance(0.2);
    assert_eq!(inst.take_events(), ["ping"]);
}

#[test]
fn a_rive_file_comes_in_with_its_clips_and_trims() {
    use Rv::*;
    let parent = 5;
    // An artboard of 200 by 100. A Shape in `within` with a rectangle of `w` by 40 at
    // (`x`, 50) in a color: four objects from the place `first`; `flags` are the Shape's.
    let boxed = |first: u64, within: u64, x: f32, w: f32, color: u32, flags: u64| {
        [
            (3, vec![(parent, U(within)), (13, F(x)), (14, F(50.0)), (129, U(flags))]),
            (7, vec![(parent, U(first)), (20, F(w)), (21, F(40.0))]),
            (20, vec![(parent, U(first))]),
            (18, vec![(parent, U(first + 2)), (37, C(color))]),
        ]
    };
    let scene = |objects: Vec<(u64, Vec<(u64, Rv)>)>| {
        let all = [vec![(1, vec![(7, F(200.0)), (8, F(100.0))])], objects].concat();
        let (source, notes) = import_bytes("clipped.riv", &riv_bytes(7, &[], &all)).unwrap();
        (render(&source, 200, 100, 0.0), source, notes)
    };
    let at = |px: &[u8], x: u32| pixel(px, 200, x, 50);
    let (red, green, none) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 0, 0]);
    let no_source = "clipping by what is not in the document (it is drawn whole)";

    // A group (place 1) that holds a red bar right across (2 to 5), clipped to a
    // hidden square at 50 (6 to 9): the bar shows where the square is, and the square,
    // which is hidden, not at all. `more` is what the clipping says of itself.
    let clipped = |more: Vec<(u64, Rv)>| {
        let mut objects = vec![(2, vec![(parent, U(0))])];
        objects.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
        objects.extend(boxed(6, 0, 50.0, 40.0, 0xff00_ff00, 1));
        objects.push((42, [vec![(parent, U(1)), (92, U(6))], more].concat()));
        objects
    };
    let (px, source, notes) = scene(clipped(vec![]));
    assert_eq!((at(&px, 50), at(&px, 25), at(&px, 150), notes.len()), (red, none, none, 0), "{source}");
    assert!(!source.contains("00ff00"), "a hidden Shape that is clipped to has its outline and no paint: {source}");
    // (One that is off clips nothing; the even-odd rule is said in Zuri's word.)
    assert_eq!(at(&scene(clipped(vec![(94, B(false))])).0, 150), red);
    // (One keyed on and off is a Clip whose `clip` is keyed, held: here off at rest, on
    // from frame 5 of 10, and off again from frame 8.)
    let keyed = [
        (31, vec![(55, S("clip")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(10))]),
        (26, vec![(53, U(94))]),
        (84, vec![(67, U(0)), (181, B(false))]),
        (84, vec![(67, U(5)), (181, B(true))]),
        (84, vec![(67, U(8)), (181, B(false))]),
    ];
    let (px, source, notes) = scene([clipped(vec![(94, B(false))]), keyed.to_vec()].concat());
    let rest = all(&source, "Clip").remove(0)["clip"].clone();
    let later = |seconds: f32| at(&render(&source, 200, 100, seconds), 150);
    assert_eq!((at(&px, 150), later(0.6), later(0.9), rest, notes.len()), (red, none, red, json!(false), 0), "{notes:?} {source}");
    // (Where its Clip is left out, as one to what is not in the document or of what is not,
    // so are its keys: said. Here the square is held by nothing, then the group.)
    for (place, gone) in [(5, "the square"), (0, "the group")] {
        let mut astray = clipped(vec![(94, B(false))]);
        astray[place].1[0] = (parent, U(99));
        let (_, source, notes) = scene([astray, keyed.to_vec()].concat());
        assert!(all(&source, "Clip").is_empty() && notes.contains(&"keys of ClippingShape isVisible".to_string()), "{gone}: {notes:?} {source}");
    }
    assert!(scene(clipped(vec![(93, U(1))])).1.contains(r#""fillRule": "evenodd""#));
    // (And by the clockwise rule (2), as a fill's.)
    let (_, source, notes) = scene(clipped(vec![(93, U(2))]));
    assert!(source.contains(r#""fillRule": "clockwise""#) && notes.is_empty(), "{notes:?}");
    // A square that is not hidden is drawn as well as clipped to: here under the bar.
    let mut seen = clipped(vec![]);
    seen[5].1.pop();
    seen.push((42, vec![(parent, U(6)), (92, U(6))]));
    let (px, _, notes) = scene(seen);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (red, none, 0));

    // Clipped to a group that holds one Shape: to that Shape. To a group that holds two,
    // or to a Shape that holds a Shape (which is a group in the document): to all of
    // them, each where it stands (two side by side: the second 50 further on). To one that
    // holds none: all clipped away, as Rive's (a Clip to a group with nothing in it).
    let grouped_objects = |held: &[u64]| {
        let mut objects = vec![(2, vec![(parent, U(0))])];
        objects.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
        objects.push((2, vec![(parent, U(0))]));
        for (n, within) in held.iter().enumerate() {
            objects.extend(boxed(7 + 4 * n as u64, *within, 50.0 * (n + 1) as f32, 40.0, 0xff00_ff00, 1));
        }
        // (The bar itself is what is clipped here, not its group.)
        objects.push((42, vec![(parent, U(2)), (92, U(6))]));
        objects
    };
    let grouped = |held: &[u64]| scene(grouped_objects(held));
    let (px, _, notes) = grouped(&[6]);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (red, none, 0));
    for held in [&[6, 6][..], &[6, 7]] {
        let (px, source, notes) = grouped(held);
        let side_by_side = if held == [6, 6] { red } else { none };
        assert_eq!((at(&px, 50), at(&px, 75), at(&px, 100), notes.len(), source.contains("Clip")), (red, none, side_by_side, 0, true), "{held:?}");
    }
    let (px, source, notes) = grouped(&[]);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len(), source.contains(r#""source": "nothing""#)), (none, none, 0, true), "{notes:?} {source}");
    // (So for a clip of the whole artboard.)
    let mut whole = grouped_objects(&[]);
    whole.last_mut().unwrap().1 = vec![(parent, U(0)), (92, U(6))];
    let (px, source, notes) = scene(whole);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len(), source.contains(r#""source": "nothing""#)), (none, none, 0, true), "{notes:?} {source}");
    // (Nor where the clip to nothing is not made: here what it is in is held by nothing.)
    let mut unmade = grouped_objects(&[]);
    unmade[0].1 = vec![(parent, U(99))];
    assert!(!scene(unmade).1.contains("nothing"));
    // (The group with nothing in it is of that artboard alone: a second has none.)
    let board = (1, vec![(7, F(200.0)), (8, F(100.0))]);
    let second = [vec![board.clone()], grouped_objects(&[]), vec![board]].concat();
    let (source, _) = import_bytes("two.riv", &riv_bytes(7, &[], &second)).unwrap();
    assert_eq!(source.matches(r#""name": "nothing""#).count(), 1, "{source}");
    // (To what is not in the file at all: Rive's leaves it out, and it is drawn whole: said.)
    let mut astray = clipped(vec![]);
    astray.last_mut().unwrap().1 = vec![(parent, U(1)), (92, U(99))];
    let (px, source, notes) = scene(astray);
    assert_eq!((at(&px, 150), notes, source.contains("Clip")), (red, vec![no_source.to_string()], false));
    // (A layout that holds several is no group in Zuri: a Clip to it would be to its box.)
    let mut laid = vec![(2, vec![(parent, U(0))])];
    laid.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
    laid.push((409, vec![(parent, U(0)), (7, F(200.0)), (8, F(100.0))]));
    laid.extend([boxed(7, 6, 50.0, 40.0, 0xff00_ff00, 1), boxed(11, 6, 100.0, 40.0, 0xff00_ff00, 1)].concat());
    laid.push((42, vec![(parent, U(2)), (92, U(6))]));
    let (px, source, notes) = scene(laid);
    let several = "clipping by what holds several Shapes and is no group (a layout: it is drawn whole)";
    assert_eq!((at(&px, 150), notes.contains(&several.to_string()), source.contains("Clip")), (red, true, false), "{notes:?}");
    // A Shape whose paths are all hidden is none (128: a path's flags): of two in the
    // group, the one that shows is clipped to. Nor is one in what a Solo does not show
    // (296: which of what it holds it shows): the bar is clipped to the square at 150.
    let mut objects = vec![(2, vec![(parent, U(0))])];
    objects.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
    objects.push((2, vec![(parent, U(0))]));
    objects.extend(boxed(7, 6, 50.0, 40.0, 0xff00_ff00, 1));
    objects.extend(boxed(11, 6, 150.0, 40.0, 0xff00_ff00, 1));
    objects[11].1.push((128, U(1)));
    objects.push((42, vec![(parent, U(1)), (92, U(6))]));
    let (px, _, notes) = scene(objects);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (red, none, 0));
    let mut objects = vec![(2, vec![(parent, U(0))])];
    objects.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
    objects.extend([(147, vec![(parent, U(0)), (296, U(12))]), (2, vec![(parent, U(6))])]);
    objects.extend(boxed(8, 7, 50.0, 40.0, 0xff00_ff00, 1));
    objects.push((2, vec![(parent, U(6))]));
    objects.extend(boxed(13, 12, 150.0, 40.0, 0xff00_ff00, 1));
    objects.push((42, vec![(parent, U(1)), (92, U(6))]));
    let (px, _, notes) = scene(objects.clone());
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (none, red, 0));
    // (To a Shape in what the Solo does not show: it has no Shape that shows, and all is
    // clipped away, as Rive's.)
    objects.last_mut().unwrap().1 = vec![(parent, U(1)), (92, U(8))];
    let (px, _, notes) = scene(objects);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (none, none, 0));
    // (A Shape that holds a group or a Shape is a group in the document: the Clip is to
    // that group, which holds the Shape.)
    for held in [2, 3] {
        let mut nested = vec![(2, vec![(parent, U(0))])];
        nested.extend(boxed(2, 1, 100.0, 200.0, 0xffff_0000, 0));
        nested.extend(boxed(6, 0, 50.0, 40.0, 0xff00_ff00, 0));
        nested.extend([(held, vec![(parent, U(6))]), (42, vec![(parent, U(2)), (92, U(6))])]);
        let (px, source, notes) = scene(nested);
        assert_eq!((at(&px, 50), at(&px, 150), notes.len(), source.contains("Clip")), (red, none, 0, true));
    }

    // All of an artboard clipped: what is in it is, and its own paint is not.
    let mut all = vec![(20, vec![(parent, U(0))]), (18, vec![(parent, U(1)), (37, C(0xff00_ff00))])];
    all.extend(boxed(3, 0, 100.0, 200.0, 0xffff_0000, 0));
    all.extend(boxed(7, 0, 50.0, 40.0, 0xff00_00ff, 1));
    all.push((42, vec![(parent, U(0)), (92, U(7))]));
    let (px, _, notes) = scene(all);
    assert_eq!((at(&px, 50), at(&px, 150), notes.len()), (red, green, 0));

    // A stroke along a line from 20 to 180, trimmed: the half of it from a quarter on
    // (Rive's trim is of nothing until it says where it ends: a trim that says nothing
    // draws nothing). A fill's trim is the fill's (2026-12-04), its end kept at the whole
    // here; keys of a trim are its paint's.
    let lined = |trim: Vec<(u64, Rv)>, keyed: bool| {
        let mut objects = vec![(3, vec![(parent, U(0))]), (16, vec![(parent, U(1))])];
        objects.extend([20.0, 180.0].map(|x| (5, vec![(parent, U(2)), (24, F(x)), (25, F(50.0))])));
        objects.extend([
            (24, vec![(parent, U(1)), (47, F(8.0))]),
            (18, vec![(parent, U(5)), (37, C(0xffff_0000))]),
            (47, [vec![(parent, U(5))], trim].concat()),
        ]);
        objects.extend([(20, vec![(parent, U(1))]), (47, vec![(parent, U(8)), (115, F(1.0))])]);
        objects.push((31, vec![]));
        for trim in [7, 9].into_iter().filter(|_| keyed) {
            objects.extend([(25, vec![(51, U(trim))]), (26, vec![(53, U(115))]), (30, vec![(70, F(0.75))])]);
        }
        if keyed {
            objects.extend([(25, vec![(51, U(7))]), (26, vec![(53, U(114))]), (30, vec![(70, F(0.25))])]);
        }
        scene(objects)
    };
    let (px, source, notes) = lined(vec![(114, F(0.25)), (115, F(0.75)), (116, F(0.5)), (117, U(2))], true);
    assert!(notes.is_empty(), "{notes:?}");
    let keys = [r#""target": "Stroke""#, r#""target": "Fill""#, r#""property": "trimEnd""#, r#""property": "trimStart""#];
    for wanted in [r#""trimStart": 0.25"#, r#""trimEnd": 0.75"#, r#""trimOffset": 0.5"#, r#""trimMode": "synced""#].into_iter().chain(keys) {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    // (Shifted by half the line, the half from a quarter on is the two ends of it.)
    assert_eq!((at(&px, 30), at(&px, 100), at(&px, 170)), (red, none, red));
    let (px, source, _) = lined(vec![(114, F(0.25)), (115, F(0.75))], true);
    assert_eq!((at(&px, 30), at(&px, 100), at(&px, 170)), (none, red, none));
    assert!(!source.contains("trimOffset") && !source.contains("trimMode"), "{source}");
    // A rectangle with round corners under a trimmed stroke is a path that begins where
    // Rive's does, before its first corner (Zuri's own begins after it, and a trim is
    // counted from there): a pill of 100 by 40 at (100, 50), the first quarter of its
    // outline, is its top left corner and half its top. Its size is then not keyed, and
    // that is said; without the trim it is a Rectangle.
    // (A fill trimmed (20) is begun as Rive's too.)
    let pill_of = |trimmed: bool, radius: f32, paint: (u64, Vec<(u64, Rv)>)| {
        let mut objects =
            vec![(3, vec![(parent, U(0)), (13, F(100.0)), (14, F(50.0))]), (7, vec![(parent, U(1)), (20, F(100.0)), (21, F(40.0)), (31, F(radius))])];
        objects.extend([paint, (18, vec![(parent, U(3)), (37, C(0xffff_0000))])]);
        objects.extend(trimmed.then(|| (47, vec![(parent, U(3)), (115, F(0.25))])));
        objects.extend([(31, vec![]), (25, vec![(51, U(2))]), (26, vec![(53, U(20))]), (30, vec![(70, F(100.0))])]);
        scene(objects)
    };
    let pill = |trimmed: bool, radius: f32| pill_of(trimmed, radius, (24, vec![(parent, U(1)), (47, F(6.0))]));
    let (px, source, notes) = pill(true, 20.0);
    // (All four corners are round: one radius is every corner's unless the file says not.)
    assert!(source.contains(r#""d": "M-50 0 C"#) && source.matches(" C").count() == 4 && !source.contains("Rectangle"), "{source}");
    assert_eq!((pixel(&px, 200, 85, 30), pixel(&px, 200, 120, 30), notes), (red, none, vec!["keys of Rectangle width".to_string()]));
    let (_, source, notes) = pill(false, 20.0);
    assert!(source.contains(r#""type": "Rectangle""#) && source.contains(r#""radius": 20.0"#) && notes.is_empty(), "{source}");
    // (With square corners it begins where Zuri's does, and is a Rectangle under a trim too.)
    assert!(pill(true, 0.0).1.contains(r#""type": "Rectangle""#));
    let (_, source, _) = pill_of(true, 20.0, (20, vec![(parent, U(1))]));
    assert!(source.contains(r#""d": "M-50 0 C"#) && !source.contains("Rectangle"), "{source}");

    let (px, source, _) = lined(vec![], false);
    assert!(at(&px, 100) == none && source.contains(r#""trimEnd": 0.0"#), "{source}");
    // A rectangle whose corners are not linked (164: 0): each its own (TR 8, BL 2, BR 4 as the
    // first, written all the same: it is no longer the first's, as Rive's is not); keys of one
    // (161, TR) that corner's. Linked, its others are the first's, as Rive's: keys of one of
    // them are said. Trimmed, it is a path begun as Rive's: keys of its corners are said.
    let corners = |linked: u64, trimmed: bool| {
        let rectangle = vec![(parent, U(1)), (20, F(100.0)), (21, F(40.0)), (31, F(4.0)), (161, F(8.0)), (163, F(4.0)), (162, F(2.0)), (164, U(linked))];
        let mut objects = vec![(3, vec![(parent, U(0))]), (7, rectangle), (20, vec![(parent, U(1))]), (18, vec![(parent, U(3)), (37, C(0xffff_0000))])];
        objects.extend(trimmed.then(|| (47, vec![(parent, U(3)), (115, F(0.5))])));
        objects.extend([(31, vec![(55, S("a")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))]), (26, vec![(53, U(161))]), (30, vec![(70, F(6.0))])]);
        scene(objects)
    };
    let (_, source, notes) = corners(0, false);
    use serde_json::json;
    let rectangle = self::all(&source, "Rectangle").remove(0);
    assert_eq!(
        (&rectangle["radius"], &rectangle["radiusTR"], &rectangle["radiusBR"], &rectangle["radiusBL"]),
        (&json!(4.0), &json!(8.0), &json!(4.0), &json!(2.0))
    );
    assert!(source.contains(r#""property": "radiusTR""#) && notes.is_empty(), "{notes:?} {source}");
    let (_, source, notes) = corners(1, false);
    assert!(!source.contains("radiusTR") && notes == ["keys of Rectangle cornerRadiusTR"], "{notes:?}");
    let (_, source, notes) = corners(0, true);
    assert!(!source.contains("radiusTR") && notes == ["keys of Rectangle cornerRadiusTR"], "{notes:?} {source}");
}

#[test]
fn a_rive_file_comes_in_with_its_joysticks() {
    use serde_json::json;
    use Rv::*;
    let parent = 5;
    // An artboard of 200 by 100 (its origin at its middle, 100 by 50 in); a group at (10, 20)
    // twice the size, and in it a joystick (148) at (5, 6), 40 by 30, its x turned over (312:
    // 1), posing `ax` and `ay` (301, 302), its handle at 0.25 across (299) and moved by the
    // group `handle` (313); `move` keys its handle down (300) to 0.5. Zuri's is in the group,
    // as Rive's: at (5, 6) there, 40 by 30.
    let objects = vec![
        (1, vec![(7, F(200.0)), (8, F(100.0)), (11, F(0.5)), (12, F(0.5))]),
        (2, vec![(parent, U(0)), (13, F(10.0)), (14, F(20.0)), (16, F(2.0)), (17, F(2.0))]),
        (2, vec![(parent, U(0)), (4, S("handle"))]),
        (
            148,
            vec![
                (parent, U(1)),
                (303, F(5.0)),
                (304, F(6.0)),
                (305, F(40.0)),
                (306, F(30.0)),
                (301, U(0)),
                (302, U(1)),
                (312, U(1)),
                (313, U(2)),
                (299, F(0.25)),
            ],
        ),
        (31, vec![(55, S("ax"))]),
        (31, vec![(55, S("ay"))]),
        (31, vec![(55, S("move"))]),
        (25, vec![(51, U(3))]),
        (26, vec![(53, U(300))]),
        (30, vec![(70, F(0.5))]),
    ];
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let mut stick = all(&source, "Joystick").remove(0);
    let name = stick.as_object_mut().unwrap().remove("name").expect(&source);
    assert_eq!(
        stick,
        json!({ "type": "Joystick", "x": 5.0, "y": 6.0, "width": 40.0, "height": 30.0, "handleX": 0.25,
            "xAnimation": "ax", "yAnimation": "ay", "invertX": true, "handleSource": "handle" }),
        "{notes:?}"
    );
    let track = all(&source, "Track").remove(0);
    assert_eq!((&track["target"], &track["property"]), (&name, &json!("handleY")));
    assert!(notes.is_empty(), "{notes:?}");
    let home = |source: &str| {
        let holds = |node: &serde_json::Value| node["children"].as_array().is_some_and(|c| c.iter().any(|c| c["type"] == "Joystick"));
        all(source, "Node").into_iter().find(holds).map(|node| (node["x"].clone(), node["scaleX"].clone()))
    };
    assert_eq!(home(&source), Some((json!(10.0), json!(2.0))), "{source}");
    // (In a group that is turned (15), flipped, or whose place is keyed (13), it goes with the
    // group, as Rive's: nothing said.)
    let mut turned = objects.clone();
    turned[1].1.push((15, F(0.5)));
    let mut flipped = objects.clone();
    flipped[1].1.iter_mut().filter(|prop| prop.0 == 16).for_each(|prop| prop.1 = F(-2.0));
    let mut moved = objects.clone();
    moved.extend([(25, vec![(51, U(1))]), (26, vec![(53, U(13))]), (30, vec![(70, F(3.0))])]);
    for case in [&turned, &flipped, &moved] {
        let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], case)).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        assert!(notes.is_empty() && home(&source).is_some(), "{notes:?} {source}");
    }
    // (In the artboard itself, it is the artboard's, from its origin: at (5 + 100, 6 + 50). In
    // a layout (409), which places what it holds, it is the artboard's too, where the layout
    // stands in the design: said, as the layout may move.)
    let mut bare = objects.clone();
    bare[3].1[0] = (parent, U(0));
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &bare)).unwrap();
    let stick = all(&source, "Joystick").remove(0);
    assert_eq!(((&stick["x"], &stick["y"]), home(&source), notes.len()), ((&json!(105.0), &json!(56.0)), None, 0), "{source}");
    let mut laid = objects.clone();
    laid[1] = (409, vec![(parent, U(0)), (13, F(10.0)), (14, F(20.0)), (7, F(100.0)), (8, F(50.0))]);
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &laid)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(notes.contains(&"joysticks in what moves (their box stands where it is in the design)".to_string()), "{notes:?}");
    // (Without a source its box does nothing, in Rive's as in Zuri's: nothing said.)
    let mut sourceless = moved.clone();
    sourceless[3].1.retain(|prop| prop.0 != 313);
    assert!(import_bytes("joystick.riv", &riv_bytes(7, &[], &sourceless)).unwrap().1.is_empty());
    // (One moved by what is not in the document (an event, 128) has no source: said.)
    let mut hidden = objects.clone();
    hidden[2] = (128, vec![(parent, U(0)), (4, S("handle"))]);
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &hidden)).unwrap();
    assert!(!source.contains("handleSource") && notes == ["joysticks moved by what is not in the document (their handle is as keyed)"], "{notes:?}");
    // (Nor one that moves the group it is in, which carries its box: `ay` keying the group's x.)
    let mut carried = objects.clone();
    carried.splice(6..6, [(25, vec![(51, U(1))]), (26, vec![(53, U(13))]), (30, vec![(70, F(3.0))])]);
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &carried)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(!source.contains("yAnimation") && notes == ["joysticks posing what moves a joystick's handle (the axis is left out)"], "{notes:?}");
    // (So for a root bone's place (90, 91) or a bone's length (89): here what moves the
    // handle is a root bone, whose x `ay` keys. In a layout (409) it stands in the artboard,
    // as the artboard's: `ay` keying the layout's x moves nothing of it, and is kept.)
    let mut rooted = objects.clone();
    rooted[2] = (41, vec![(parent, U(0)), (4, S("handle"))]);
    rooted.splice(6..6, [(25, vec![(51, U(2))]), (26, vec![(53, U(90))]), (30, vec![(70, F(3.0))])]);
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &rooted)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(!source.contains("yAnimation") && notes == ["joysticks posing what moves a joystick's handle (the axis is left out)"], "{notes:?}");
    let mut laid_keyed = objects.clone();
    laid_keyed[1] = (409, vec![(parent, U(0)), (13, F(10.0)), (14, F(20.0)), (7, F(100.0)), (8, F(50.0))]);
    laid_keyed.splice(6..6, [(25, vec![(51, U(1))]), (26, vec![(53, U(13))]), (30, vec![(70, F(3.0))])]);
    let (source, _) = import_bytes("joystick.riv", &riv_bytes(7, &[], &laid_keyed)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(source.contains("yAnimation"), "{source}");
    // (Posing `move`, which keys a joystick's handle, Zuri's may not: that axis is left out,
    // said; posing one of a work area (`ax`, 60 to 62: from 0 to 10) is said.)
    let mut looped = objects.clone();
    looped[3].1.iter_mut().filter(|prop| prop.0 == 302).for_each(|prop| prop.1 = U(2));
    looped[4].1.extend([(62, B(true)), (60, U(0)), (61, U(10))]);
    let (source, notes) = import_bytes("joystick.riv", &riv_bytes(7, &[], &looped)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(!source.contains("yAnimation"), "{source}");
    assert_eq!(
        notes,
        [
            "joysticks posing an animation of a work area (Rive's poses from its first frame)",
            "joysticks posing what moves a joystick's handle (the axis is left out)"
        ]
    );
}

#[test]
fn a_rive_file_comes_in_with_its_bones_and_skins() {
    use serde_json::json;
    use Rv::*;
    let parent = 5;
    // An artboard of 200 by 100. A root bone 40 long at (50, 50) and a bone 40 long on
    // it (places 1 and 2). A Shape (3) with a path (4) of four corners (5 to 8): a bar
    // from 50 to 130 about the bones, each corner with what holds it (9 to 12: a byte
    // for each of four shares, and a byte for each of the four bones they are of, 1 the
    // first). The path's Skin (13) and its tendons (14, 15), each a bone and where it
    // was when the path was bound; the paint (16, 17). Then `more`.
    let barred = |held: [(u64, u64); 4], bound: [(f32, f32); 2]| {
        let mut objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))])];
        objects.extend([(41, vec![(parent, U(0)), (13, F(50.0)), (14, F(50.0)), (89, F(40.0))]), (40, vec![(parent, U(1)), (89, F(40.0))])]);
        objects.extend([(3, vec![(parent, U(0))]), (16, vec![(parent, U(3)), (32, B(true))])]);
        objects.extend([(50.0, 45.0), (130.0, 45.0), (130.0, 55.0), (50.0, 55.0)].map(|(x, y)| (5, vec![(parent, U(4)), (24, F(x)), (25, F(y))])));
        objects.extend(held.iter().zip(5..).map(|((shares, bones), corner)| (45, vec![(parent, U(corner)), (102, U(*shares)), (103, U(*bones))])));
        objects.push((43, vec![(parent, U(4))]));
        objects.extend(bound.iter().zip(1..).map(|((x, y), bone)| (44, vec![(parent, U(13)), (95, U(bone)), (100, F(*x)), (101, F(*y))])));
        objects.extend([(20, vec![(parent, U(3))]), (18, vec![(parent, U(16)), (37, C(0xffff_0000))])]);
        objects
    };
    let import = |objects: &[(u64, Vec<(u64, Rv)>)]| import_bytes("boned.riv", &riv_bytes(7, &[], objects)).unwrap();
    let bar = |held: [(u64, u64); 4], bound: [(f32, f32); 2], more: Vec<(u64, Vec<(u64, Rv)>)>| import(&[barred(held, bound), more].concat());
    // (The far two corners are the second bone's, the near two the first's.)
    let (near, far) = ((255, 1), (255, 2));
    let as_bound = [(50.0, 50.0), (90.0, 50.0)];
    // An animation that turns the second bone a quarter, and says how long it is.
    let turned = || {
        vec![
            (31, vec![]),
            (25, vec![(51, U(2))]),
            (26, vec![(53, U(15))]),
            (30, vec![(70, F(std::f32::consts::FRAC_PI_2))]),
            (26, vec![(53, U(89))]),
            (30, vec![(70, F(40.0))]),
        ]
    };
    let at = |source: &str, x: u32, y: u32| pixel(&render(source, 200, 100, 0.5), 200, x, y);
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);

    // As it stands the bar is straight. The bones are Bones, found by names they are
    // given, and each has a Skin of the path with its share of every point.
    let (source, notes) = bar([near, far, far, near], as_bound, vec![]);
    assert!(notes.is_empty() && !source.contains("still"), "{notes:?} {source}");
    assert_eq!((at(&source, 120, 50), at(&source, 70, 70)), (red, none));
    for wanted in [
        r#""type": "Bone""#,
        r#""length": 40.0"#,
        r#""d": "M50 45 L130 45 L130 55 L50 55 Z""#,
        r#""target": "RootBone""#,
        r#""weights": "1.0 0.0 0.0 1.0""#,
        r#""target": "Bone""#,
        r#""weights": "0.0 1.0 1.0 0.0""#,
    ] {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    // With the second bone turned a quarter, the far end of the bar goes down with it:
    // from (130, 45) and (130, 55) round (90, 50) to (95, 90) and (85, 90).
    let (source, notes) = bar([near, far, far, near], as_bound, turned());
    assert!(notes.is_empty() && source.contains(r#""property": "length""#), "{notes:?} {source}");
    assert_eq!((at(&source, 120, 50), at(&source, 70, 70), at(&source, 90, 86)), (none, red, red));

    // (A path drawn backwards for a clockwise fill keeps each handle's shares of the bones:
    // the bar written the other way round (its first corner, then the near bottom, the far
    // bottom, the far top), marked so (128: 2), with its far bottom corner bent (DETACHED:
    // in from the left, 20 long, held by the second bone; out upwards, 5 long, by the
    // first), draws as the bar written clockwise with that corner bent the same way.)
    let bent = |backwards: bool| {
        let mut objects = barred([near, far, far, near], as_bound);
        objects[16].1.push((40, U(2)));
        let (inward, outward) = ((std::f32::consts::PI, 20.0, 2), (-std::f32::consts::FRAC_PI_2, 5.0, 1));
        let (inward, outward) = if backwards { (inward, outward) } else { (outward, inward) };
        objects[7] = (6, vec![(parent, U(4)), (24, F(130.0)), (25, F(55.0)), (84, F(inward.0)), (85, F(inward.1)), (86, F(outward.0)), (87, F(outward.1))]);
        objects[11] = (46, vec![(parent, U(7)), (102, U(255)), (103, U(2)), (110, U(255)), (111, U(inward.2)), (112, U(255)), (113, U(outward.2))]);
        if backwards {
            objects[4].1.push((128, U(2)));
            for (corner, y) in [(6, 55.0), (8, 45.0)] {
                objects[corner].1.retain(|prop| prop.0 != 25);
                objects[corner].1.push((25, F(y)));
            }
            for (weight, held) in [(10, near), (12, far)] {
                objects[weight].1 = vec![(parent, U(weight as u64 - 4)), (102, U(held.0)), (103, U(held.1))];
            }
            for corner in [6, 8] {
                objects[corner].1.retain(|prop| prop.0 != 24);
                objects[corner].1.push((24, F(if corner == 6 { 50.0 } else { 130.0 })));
            }
        }
        let (source, notes) = import(&[objects, turned()].concat());
        assert!(notes.is_empty(), "{notes:?}");
        let px = render(&source, 200, 100, 0.5);
        (0..20).flat_map(|x| (0..10).map(move |y| (x * 10, y * 10))).map(|(x, y)| pixel(&px, 200, x, y)).collect::<Vec<_>>()
    };
    assert_eq!(bent(true), bent(false));
    // A point held half by each bone; a point no bone holds (0 for its bone), which a
    // bone that stands still holds in the document: Zuri shares a point among its bones.
    let (source, notes) = bar([(255, 0), (128 | 127 << 8, 1 | 2 << 8), far, near], as_bound, turned());
    assert!(notes.is_empty(), "{notes:?}");
    for wanted in [
        r#""name": "still""#,
        r#""target": "still""#,
        r#""weights": "1.0 0.0 0.0 0.0""#,
        r#""weights": "0.0 0.502 0.0 1.0""#,
        r#""weights": "0.0 0.498 1.0 0.0""#,
    ] {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    // (The corner that is held still is where it was, with the bone turned.)
    assert_eq!(at(&source, 54, 48), red);

    // Bound when the second bone was ten higher than it stands in the design: Rive has
    // the far corners ten lower than the file has them, and so has Zuri, where the
    // second bone's Skin says how it was bound and the points are as the file has them
    // (a corner that is keyed is keyed so). As the bones move, they go from there, as in
    // Rive. (`lowered`: the far end of the bar is ten lower than its points say.)
    let lowered = |source: &str| (at(source, 120, 62), at(source, 120, 47));
    let mut keyed = vec![(31, vec![]), (25, vec![(51, U(6))]), (26, vec![(53, U(24))])];
    keyed.extend([(30, vec![(68, U(1)), (70, F(130.0))]), (30, vec![(67, U(60)), (70, F(140.0))])]);
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], keyed);
    assert!(notes.is_empty() && source.contains(r#""bind": "1 0 0 1 -90 -40""#) && source.contains(r#""bind": "1 0 0 1 -50 -50""#), "{notes:?} {source}");
    assert!(source.contains(r#""d": "M50 45 L130 45 L130 55 L50 55 Z""#) && source.contains(r#""value": "M50 45 L140 45 L130 55 L50 55 Z""#), "{source}");
    assert_eq!(lowered(&source), (red, none));
    // A bone that a constraint that is left out places (83, on the root bone, following
    // nothing) is taken to have stood where the document has it when the path was bound,
    // since where the constraint has it is not known: the bar is as its points say, and
    // that is said.
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], vec![(83, vec![(parent, U(1))])]);
    assert_eq!(lowered(&source), (none, red));
    let left = "constraints with no target (they hold what they are on within limits: that is not kept)";
    assert_eq!(notes, [left, "paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)"]);
    // One that comes in (following a Node, 18) places the bone in Zuri as in Rive, and the
    // path is bound as the file says: as with none.
    let followed = vec![(2, vec![(parent, U(0)), (4, S("anchor")), (13, F(50.0)), (14, F(50.0))]), (83, vec![(parent, U(1)), (173, U(18))])];
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], followed);
    assert!(notes.is_empty() && source.contains(r#""target": "anchor""#), "{notes:?} {source}");
    assert_eq!(lowered(&source), (red, none));
    // (One that is left out all the same, copying nothing: as bound, and said.)
    let nothing = vec![(2, vec![(parent, U(0)), (13, F(50.0))]), (87, vec![(parent, U(1)), (173, U(18)), (189, B(false)), (192, B(false))])];
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], nothing);
    assert_eq!(lowered(&source), (none, red));
    let copies = "constraints that copy nothing (they hold what they are on within limits: that is not kept)";
    assert_eq!(notes, [copies, "paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)"]);
    // (And one that follows what is not in the document: in a Solo, 18, that shows
    // another, 20.)
    let gone =
        vec![(147, vec![(parent, U(0)), (273, U(20))]), (2, vec![(parent, U(18))]), (2, vec![(parent, U(18))]), (83, vec![(parent, U(1)), (173, U(19))])];
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], gone);
    assert_eq!(lowered(&source), (none, red));
    let unseen = "constraints that follow what is not in the document";
    assert_eq!(notes, [unseen, "paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)"]);

    // (And one that follows what this importer passes over: a Node, 19, in a
    // ScriptedDrawable, 18.)
    let passed = vec![(603, vec![(parent, U(0))]), (2, vec![(parent, U(18))]), (83, vec![(parent, U(1)), (173, U(19))])];
    let (source, notes) = bar([near, far, far, near], [(50.0, 50.0), (90.0, 40.0)], passed);
    assert_eq!(lowered(&source), (none, red));
    assert_eq!(
        notes,
        [
            "ScriptedDrawable",
            unseen,
            "paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)"
        ]
    );

    // A tendon to what is no bone holds nothing; nor does one to a bone that is not in
    // the document (in a Solo that does not show it: places 18 to 20), which is said:
    // what it holds stands as bound, with the bone that stands still, and the document
    // builds.
    let lost = vec![
        (147, vec![(parent, U(0))]),
        (2, vec![(parent, U(18))]),
        (41, vec![(parent, U(19)), (13, F(7.0))]),
        (44, vec![(parent, U(13)), (95, U(20))]),
        (44, vec![(parent, U(13)), (95, U(3))]),
    ];
    let (source, notes) = bar([near, far, (255, 3), (255, 4)], as_bound, lost);
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(notes, ["skins to bones that are not in the document"]);
    assert!(source.contains(r#""weights": "0.0 0.0 1.0 1.0""#) && source.contains(r#""target": "still""#), "{source}");
    assert_eq!((at(&source, 120, 50), at(&source, 60, 50)), (red, red));
    // (So it is for one in what this importer passes over, a ScriptedDrawable (603): the
    // corner it holds stands as bound, with the path's Skin 10 to the right, as the rest.)
    let mut laid = barred([near, far, far, (255, 3)], as_bound);
    laid[13].1.push((108, F(10.0)));
    laid.extend([(603, vec![(parent, U(0))]), (41, vec![(parent, U(18)), (13, F(5.0))]), (44, vec![(parent, U(13)), (95, U(19))])]);
    let (source, notes) = import(&laid);
    assert_eq!(notes, ["ScriptedDrawable", "skins to bones that are not in the document"]);
    assert_eq!((at(&source, 63, 53), at(&source, 55, 53)), (red, none));

    // A bone that holds nothing of a path has no Skin of it.
    assert_eq!(bar([near; 4], as_bound, vec![]).0.matches(r#""type": "Skin""#).count(), 1);

    // Points with handles: each handle has its own share (a CubicWeight). A path of two
    // such points: the first, its handle out and the second's handle in are the first
    // bone's (which is whose a share is unless it says), the rest the second's. In the
    // path data that is the first point, its handle out, the second's handle in, the
    // second, its handle out, the first's handle in, and the first. (The Shape is 5
    // along, as it was when the path was bound: the Skin says so, and the points are
    // where the file has them.)
    let mut curved = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (41, vec![(parent, U(0)), (89, F(40.0))]), (40, vec![(parent, U(1))])];
    curved.extend([(3, vec![(parent, U(0)), (13, F(5.0))]), (16, vec![(parent, U(3)), (32, B(true))])]);
    curved.extend([0.0, 80.0].map(|x| (6, vec![(parent, U(4)), (24, F(x)), (85, F(10.0)), (87, F(10.0)), (84, F(std::f32::consts::PI))])));
    let weights = |second: bool| {
        let mut curved = curved.clone();
        curved.push((46, vec![(parent, U(5)), (111, U(2))]));
        curved.extend(second.then(|| (46, vec![(parent, U(6)), (103, U(2)), (113, U(2))])));
        let skin = 8 + u64::from(second);
        curved.extend([
            (43, vec![(parent, U(4)), (108, F(5.0))]),
            (44, vec![(parent, U(skin)), (95, U(1))]),
            (44, vec![(parent, U(skin)), (95, U(2)), (100, F(40.0))]),
        ]);
        import_bytes("curved.riv", &riv_bytes(7, &[], &curved)).unwrap()
    };
    let (source, notes) = weights(true);
    assert!(notes.is_empty() && !source.contains("still"), "{notes:?} {source}");
    assert!(source.contains(r#""d": "M0 0 C10 0 70 0 80 0 C90 0 -10 0 0 0 Z""#), "{source}");
    assert!(source.contains(r#""weights": "1.0 1.0 1.0 0.0 0.0 0.0 1.0""#) && source.contains(r#""weights": "0.0 0.0 0.0 1.0 1.0 1.0 0.0""#), "{source}");
    // (A point that says nothing of what holds it is held by no bone.)
    let source = weights(false).0;
    let shares = ["1.0 1.0 0.0 0.0 0.0 0.0 1.0", "0.0 0.0 0.0 0.0 0.0 1.0 0.0", "0.0 0.0 1.0 1.0 1.0 0.0 0.0"];
    assert!(shares.iter().all(|shares| source.contains(shares)) && source.contains(r#""target": "still""#), "{source}");

    // A root bone on a bone says where it is from that bone's near end, and Zuri's bone
    // in a bone counts from its far end: it is in a group, which is not moved along, so
    // its place and the keys of it are as the file has them.
    let nested = vec![(1, vec![]), (41, vec![(parent, U(0)), (89, F(40.0))]), (41, vec![(parent, U(1)), (4, S("tip")), (13, F(30.0))])];
    let (source, _) = import(&nested);
    let document: serde_json::Value = serde_json::from_str(&source).unwrap();
    let group = &document["children"][0]["children"][0]["children"][0];
    assert_eq!((&group["type"], &group["children"][0]["name"], &group["children"][0]["x"]), (&json!("Node"), &json!("tip"), &json!(30.0)), "{source}");

    // An IK constraint on a bone places the bones above it too, as many as it says (175):
    // left out (it follows nothing), the root bone, bound ten higher than the file has
    // it, is taken to stand as bound.
    let (source, notes) = bar([near, far, far, near], [(50.0, 40.0), (90.0, 50.0)], vec![(81, vec![(parent, U(2)), (175, U(1))])]);
    assert!(source.contains(r#""d": "M50 45 L130 45 L130 55 L50 55 Z""#), "{source}");
    assert_eq!(notes, [left, "paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)"]);

    // Shares of one point that come to more than all of it (two of one bone) are all of
    // it: the document builds.
    let (source, _) = bar([(0xffff, 0x0101), far, far, near], as_bound, vec![]);
    zuri_import::build(&source, &assets()).unwrap();
    assert!(source.contains(r#""weights": "1.0 0.0 0.0 1.0""#), "{source}");

    // A corner that is rounded, in a Shape twice the size: Rive rounds a bound path in
    // the artboard's measure, so a rounding of 4 is 2 in the path's own.
    let mut scaled = barred([near, far, far, near], as_bound);
    scaled[3].1.extend([(16, F(2.0)), (17, F(2.0))]);
    for (corner, (x, y)) in [(25.0, 22.5), (65.0, 22.5), (65.0, 27.5), (25.0, 27.5)].into_iter().enumerate() {
        scaled[5 + corner].1 = vec![(parent, U(4)), (24, F(x)), (25, F(y))];
    }
    scaled[6].1.push((26, F(4.0)));
    scaled[13].1.extend([(104, F(2.0)), (107, F(2.0))]);
    let (source, notes) = import(&scaled);
    assert!(notes.is_empty() && source.contains(r#""d": "M25 22.5 L63 22.5 C"#), "{notes:?} {source}");
    // Bound when the path was 10 further right than it stands (the Skin's own place,
    // 108), every point is 10 further right, the one no bone holds as well.
    let mut moved = barred([(255, 0), far, far, near], as_bound);
    moved[13].1.push((108, F(10.0)));
    let (source, _) = import(&moved);
    assert_eq!((at(&source, 63, 47), at(&source, 55, 47)), (red, none));
    // In an artboard whose origin is 20 in from its left (11: `originX` 0.1), a corner
    // that no bone holds is as far in as the rest of the bar.
    let mut shifted = barred([(255, 0), far, far, near], as_bound);
    shifted[0].1.push((11, F(0.1)));
    let (source, _) = import(&shifted);
    assert_eq!((at(&source, 73, 47), at(&source, 60, 47)), (red, none));
    // A path with two Skins is bound by the last, as in Rive: here one with no bones.
    let (source, _) = bar([near, far, far, near], as_bound, vec![(43, vec![(parent, U(4))])]);
    assert!(source.contains(r#""target": "still""#) && !source.contains(r#""target": "Bone""#), "{source}");
    // A key of a rounding on a bound path is left, and said: a corner that comes to be
    // round has more points than the Skins have shares for.
    let rounding = vec![(31, vec![]), (25, vec![(51, U(6))]), (26, vec![(53, U(26))]), (30, vec![(70, F(8.0))])];
    let (source, notes) = bar([near, far, far, near], as_bound, rounding);
    assert_eq!((notes, source.contains(r#""property": "d""#)), (vec!["keys of a corner's rounding on a path bound to bones".to_string()], false));

    // A path that is hidden is not bound: no bone that stands still is made for it.
    let mut hidden = barred([(255, 0), far, far, near], [(50.0, 40.0), (90.0, 50.0)]);
    hidden[4].1.push((128, U(1)));
    let (source, notes) = import(&hidden);
    assert!(notes.is_empty() && !source.contains("still") && !source.contains("Skin"), "{notes:?} {source}");
    // Numbers too large to count with: the path is not bound, its Skin is said to be
    // left, and no point of it is anything but a number.
    let mut huge = barred([near, far, far, near], as_bound);
    huge[1].1.push((16, F(1e14)));
    huge[2].1.push((16, F(1e14)));
    huge[13].1.push((104, F(1e14)));
    let (source, notes) = import(&huge);
    assert!(notes == ["Skin"] && !source.contains("NaN") && !source.contains("inf"), "{notes:?} {source}");
    // A path of `corners` corners held by 250 bones between them has 250 Skins of that
    // many shares: 2000 corners are within what a file may have of shares, 17000 are
    // not, and that path is not bound, which is said.
    let many = |corners: u64| {
        let mut many = vec![(1, vec![]), (3, vec![(parent, U(0))]), (16, vec![(parent, U(1))])];
        many.extend((0..250).map(|n| (41, vec![(parent, U(0)), (13, F(n as f32))])));
        many.extend((0..corners).map(|n| (5, vec![(parent, U(2)), (24, F(n as f32))])));
        many.extend((0..corners).map(|n| (45, vec![(parent, U(253 + n)), (103, U(n % 250 + 1))])));
        // (Bound when the path was 7 lower than it stands: 109, the Skin's own place.)
        many.push((43, vec![(parent, U(2)), (109, F(7.0))]));
        many.extend((0..250).map(|n| (44, vec![(parent, U(253 + 2 * corners)), (95, U(3 + n)), (100, F(n as f32)), (101, F(7.0))])));
        let (source, notes) = import(&many);
        (source.matches(r#""type": "Skin""#).count(), notes, source.contains(r#""d": "M0 7 L1 7"#), source.contains(r#""d": "M0 0 L1 0"#))
    };
    assert_eq!(many(2000), (250, vec![], false, true));
    // (Not bound, it stands where it was bound: 7 lower.)
    let past = "paths bound to bones past what a file may have of shares (they stand as they were bound)".to_string();
    assert_eq!(many(17_000), (0, vec![past], true, false));
}

#[test]
fn a_rive_file_comes_in_with_its_images() {
    use serde_json::{json, Value};
    use Rv::*;
    let parent = 5;
    // A file's assets, which an Image names by number: a picture of 40 by 20 with its
    // bytes after it (0); a font, with its bytes (1); a picture of the same name that is
    // not in the file (2); one whose size the file does not say (3); and one whose
    // bytes are none (4); one of which the file says how wide it is and not how tall (5).
    // Then an artboard with `drawn`. (The pictures that nothing drawn shows are said:
    // looked at once below, and left out of what `scene` gives.)
    let scene = |drawn: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![(23, vec![])];
        objects.extend([(105, vec![(203, S("pic")), (208, F(40.0)), (207, F(20.0))]), (106, vec![(212, S("abcd"))])]);
        objects.extend([(141, vec![(203, S("face"))]), (106, vec![(212, S("font"))])]);
        objects.extend([(105, vec![(203, S("pic"))]), (105, vec![(203, S("pic"))]), (106, vec![(212, S("efgh"))])]);
        objects.extend([(105, vec![]), (106, vec![(212, S(""))])]);
        objects.extend([(105, vec![(203, S("wide")), (208, F(40.0))]), (106, vec![(212, S("ijkl"))])]);
        objects.push((1, vec![(7, F(200.0)), (8, F(100.0))]));
        objects.extend(drawn);
        let (source, notes) = import_bytes("pictures.riv", &riv_bytes(7, &[], &objects)).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        let document: Value = serde_json::from_str(&source).unwrap();
        // (The pictures are before the artboards.)
        assert_eq!(document["children"].as_array().unwrap().last().unwrap()["type"], "Artboard");
        let (assets, artboard): (Vec<Value>, Vec<Value>) = document["children"].as_array().unwrap().iter().cloned().partition(|of| of["type"] != "Artboard");
        let notes: Vec<String> = notes.into_iter().filter(|note| !note.starts_with("pictures that nothing drawn shows")).collect();
        (assets, artboard[0]["children"].clone(), notes)
    };
    let image = |more: Vec<(u64, Rv)>| (100, [vec![(parent, U(0))], more].concat());

    // A picture is in the document once, with its bytes as the file has them and its
    // size, however many Images show it; the Image is where the file has it, by the
    // picture's middle.
    let (assets, drawn, notes) = scene(vec![image(vec![(206, U(0)), (13, F(50.0)), (14, F(60.0)), (23, U(24))]), image(vec![(206, U(0))])]);
    assert_eq!(assets, [json!({ "type": "ImageAsset", "name": "pic", "width": 40.0, "height": 20.0, "bytes": "YWJjZA==" })]);
    assert_eq!(drawn, json!([{ "type": "Image", "asset": "pic" }, { "type": "Image", "asset": "pic", "x": 50.0, "y": 60.0 }]));
    // (Zuri's Image has no blend mode: one that the file gives it is said to be left.)
    assert_eq!(notes, ["fonts that no text that is drawn is in", "the blend mode of an image"]);
    // Placed by its left edge (380: `originX`), the picture's middle is half its width
    // on: it is in a group that is where the Image is, and has the Image's name.
    let (_, drawn, _) = scene(vec![image(vec![(206, U(0)), (4, S("left")), (13, F(50.0)), (380, F(0.0)), (381, F(1.0))])]);
    assert_eq!(drawn, json!([{ "type": "Node", "name": "left", "x": 50.0, "children": [{ "type": "Image", "asset": "pic", "x": 20.0, "y": -10.0 }] }]));
    // A second picture of one name has a number after it. Where the file does not say
    // its size, an Image that is not placed by its middle is put by it, and that is said.
    let (assets, drawn, notes) = scene(vec![image(vec![(206, U(3)), (380, F(0.0))]), image(vec![(206, U(0))])]);
    assert_eq!(
        assets,
        [
            json!({ "type": "ImageAsset", "name": "pic", "bytes": "YWJjZA==" , "width": 40.0, "height": 20.0 }),
            json!({ "type": "ImageAsset", "name": "pic 2", "bytes": "ZWZnaA==" })
        ]
    );
    assert_eq!(drawn, json!([{ "type": "Image", "asset": "pic" }, { "type": "Image", "asset": "pic 2" }]));
    assert_eq!(notes, ["an image whose size the file does not say (it is put by its middle)", "fonts that no text that is drawn is in"]);

    // An Image of a picture that is not in the file, of what is no picture (a font, though
    // it has bytes), of none (which is not the first), of a number the file has no
    // asset for, or of a picture with no bytes, draws nothing, and that is said; one that
    // is hidden draws nothing either. Each is a group of what it holds, and no picture
    // is in the document for them.
    let none = vec![
        image(vec![(206, U(2))]),
        image(vec![(206, U(1))]),
        image(vec![]),
        image(vec![(206, U(9))]),
        image(vec![(206, U(4))]),
        image(vec![(206, U(0)), (129, U(1))]),
    ];
    let (assets, drawn, notes) = scene(none);
    assert_eq!(
        (assets.len(), drawn, notes),
        (
            0,
            Value::Array(vec![json!({ "type": "Node", "children": [] }); 6]),
            vec!["fonts that no text that is drawn is in".to_string(), "images whose picture is not in the file (5)".to_string()]
        )
    );

    // By its corner, where the file says how wide its picture is and not how tall: across
    // it is put right, down it is put by its middle, and that is said.
    let (_, drawn, notes) = scene(vec![image(vec![(206, U(5)), (380, F(0.0)), (381, F(0.0))])]);
    assert_eq!(drawn, json!([{ "type": "Node", "children": [{ "type": "Image", "asset": "wide", "x": 20.0 }] }]));
    assert_eq!(notes, ["an image whose size the file does not say (it is put by its middle)", "fonts that no text that is drawn is in"]);

    // A Solo shows one of the Images it holds (296: the second, which has the third
    // place), as it shows one of its groups.
    let chosen = vec![(147, vec![(parent, U(0)), (296, U(3))]), (100, vec![(parent, U(1)), (206, U(0))]), (100, vec![(parent, U(1)), (206, U(3))])];
    let (assets, drawn, _) = scene(chosen);
    assert_eq!((assets.len(), &drawn[0]["children"]), (1, &json!([{ "type": "Image", "asset": "pic" }])));

    // A picture with bytes that nothing drawn shows is said (here the first, whose one
    // Image is hidden: not the second, which is shown, nor the third, which is not in
    // the file); and so is an object of no known kind among the assets, which may be
    // one: the numbers after it would then be one out.
    let mut unseen =
        vec![(23, vec![]), (9999, vec![]), (105, vec![]), (106, vec![(212, S("abcd"))]), (105, vec![]), (106, vec![(212, S("efgh"))]), (105, vec![])];
    unseen.extend([(1, vec![]), (100, vec![(parent, U(0)), (206, U(0)), (129, U(1))]), (100, vec![(parent, U(0)), (206, U(1))])]);
    let notes = import_bytes("unseen.riv", &riv_bytes(7, &[], &unseen)).unwrap().1;
    let said =
        ["objects of no known kind among the file's assets (an Image after them may show another picture than its own)", "pictures that nothing drawn shows"];
    assert_eq!(notes, said);

    // What an Image holds is under it, as with a Shape: a group of that, then the picture.
    let held = vec![image(vec![(206, U(0)), (13, F(5.0))]), (2, vec![(parent, U(1)), (4, S("under"))])];
    let (_, drawn, _) = scene(held);
    assert_eq!(
        drawn,
        json!([{ "type": "Node", "x": 5.0, "children": [{ "type": "Node", "name": "under", "children": [] }, { "type": "Image", "asset": "pic" }] }])
    );

    // An Image is keyed as a group is, and a pointer can be listened for on it.
    let mut lively = vec![image(vec![(206, U(0)), (4, S("badge"))])];
    lively.extend([(31, vec![]), (25, vec![(51, U(1))]), (26, vec![(53, U(13))]), (30, vec![(70, F(9.0))]), (26, vec![(53, U(18))]), (30, vec![(70, F(0.5))])]);
    lively.extend([(53, vec![]), (59, vec![(138, S("on"))]), (57, vec![]), (63, vec![]), (114, vec![(224, U(1)), (225, U(2))]), (117, vec![(227, U(0))])]);
    let (_, drawn, notes) = scene(lively);
    let text = drawn.to_string();
    for wanted in [r#""target":"badge""#, r#""property":"x""#, r#""property":"opacity""#, r#""type":"Listener""#] {
        assert!(text.contains(wanted), "{wanted} in {text}");
    }
    assert_eq!(notes, ["fonts that no text that is drawn is in"]);
}

#[test]
fn a_rive_file_comes_in_with_its_nested_artboards() {
    use serde_json::{json, Value};
    use Rv::*;
    let parent = 5;
    type Objects = Vec<(u64, Vec<(u64, Rv)>)>;
    // An artboard called `name`, of 200 by 100, with what `drawn` puts in it; and a
    // small one, "Leaf", of 40 by 20 and all red, placed by `origin`, with an
    // animation "spin" and a state machine "go".
    let host = |name: &'static str, drawn: Objects| [vec![(1, vec![(4, S(name)), (7, F(200.0)), (8, F(100.0))])], drawn].concat();
    let leaf = |origin: f32| {
        let mut objects = vec![(1, vec![(4, S("Leaf")), (7, F(40.0)), (8, F(20.0)), (11, F(origin)), (12, F(origin))])];
        objects.extend([(20, vec![(parent, U(0))]), (18, vec![(parent, U(1)), (37, C(0xffff_0000))])]);
        objects.extend([(31, vec![(55, S("spin"))]), (53, vec![(138, S("go"))]), (57, vec![]), (63, vec![])]);
        objects
    };
    // A nested artboard of the artboard that is `of` among the file's, at (50, 30).
    let nest = |of: u64, more: Vec<(u64, Rv)>| (92, [vec![(parent, U(0)), (197, U(of)), (13, F(50.0)), (14, F(30.0))], more].concat());
    let import = |boards: Vec<Objects>| {
        let (source, notes) = import_bytes("nested.riv", &riv_bytes(7, &[], &boards.concat())).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        let document: Value = serde_json::from_str(&source).unwrap();
        (document["children"][0]["children"].clone(), notes, source)
    };
    let at = |source: &str, x: u32, y: u32| pixel(&render(source, 200, 100, 0.0), 200, x, y);
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);

    // The Leaf nested in the first artboard, playing its state machine (which is the
    // first of its artboard's): it is drawn from where the NestedArtboard is, and it
    // has a name, which a host finds it by.
    let (drawn, notes, source) = import(vec![host("Main", vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))])]), leaf(0.0)]);
    assert_eq!(drawn, json!([{ "type": "NestedArtboard", "name": "nested", "artboard": "Leaf", "play": "go", "x": 50.0, "y": 30.0 }]));
    assert_eq!((at(&source, 60, 40), at(&source, 45, 40), at(&source, 95, 40), notes.len()), (red, none, none, 0));
    // A Leaf that is placed by its middle is half its size back: in a group that is
    // where the NestedArtboard is. A host finds the nested artboard by its name, so
    // the group has another, which a key of its place finds it by. It plays an
    // animation that is said to be playing.
    let playing = (96, vec![(parent, U(1)), (198, U(0)), (201, B(true))]);
    let moved = [(31, vec![]), (25, vec![(51, U(1))]), (26, vec![(53, U(18))]), (30, vec![(70, F(1.0))])];
    let (drawn, notes, source) = import(vec![host("Main", [vec![nest(1, vec![(4, S("badge"))]), playing], moved.to_vec()].concat()), leaf(0.5)]);
    let inner = json!({ "type": "NestedArtboard", "name": "badge", "artboard": "Leaf", "play": "spin", "x": -20.0, "y": -10.0 });
    assert_eq!(drawn[0], json!({ "type": "Node", "name": "badge place", "x": 50.0, "y": 30.0, "children": [inner] }));
    assert!(source.contains(r#""target": "badge place""#), "{source}");
    assert_eq!((at(&source, 40, 25), at(&source, 75, 45), notes.len()), (red, none, 0));
    // More than one thing said to play. Two state machines: the first is played, the second
    // said.
    let machines = vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))]), (95, vec![(parent, U(1)), (198, U(0))])];
    let (drawn, notes, _) = import(vec![host("Main", machines), leaf(0.0)]);
    assert_eq!((&drawn[0]["play"], notes), (&json!("go"), vec!["nested artboards that play a state machine past the first thing they play".to_string()]));
    // Two animations are each a Play of the nested artboard, in order, at its own speed (back,
    // below 0), which the host's keys of it key; the nested artboard plays nothing of its own
    // (its `speed` would be both of theirs).
    let two = vec![
        nest(1, vec![]),
        (96, vec![(parent, U(1)), (198, U(0)), (201, B(true)), (199, F(2.0))]),
        (96, vec![(parent, U(1)), (198, U(0)), (201, B(true)), (199, F(-0.5))]),
    ];
    let keyed = [(31, vec![(55, S("run")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(3))]), (26, vec![(53, U(199))])];
    let keyed = [keyed.to_vec(), vec![(30, vec![(67, U(0)), (70, F(1.0))]), (30, vec![(67, U(10)), (70, F(-1.0))])]].concat();
    let (drawn, notes, source) = import(vec![host("Main", [two, keyed].concat()), leaf(0.0)]);
    let (first, play) = (&drawn[0]["children"][0], &drawn[0]["children"][1]);
    assert_eq!((&drawn[0]["play"], drawn[0].get("speed"), &first["play"], &first["speed"]), (&json!(""), None, &json!("spin"), &json!(2.0)), "{source}");
    assert_eq!((&play["type"], &play["play"], &play["speed"]), (&json!("Play"), &json!("spin"), &json!(-0.5)));
    let track = all(&source, "Track").remove(0);
    assert_eq!((&track["target"], &track["property"], notes.len()), (&play["name"], &json!("speed"), 0), "{notes:?} {source}");
    // (A Play is named among its own artboard's names, wherever that artboard is in the file:
    // here after the one it nests, beside a keyed group of the name a Play would take first.)
    let late = vec![
        nest(0, vec![]),
        (96, vec![(parent, U(1)), (198, U(0)), (201, B(true))]),
        (96, vec![(parent, U(1)), (198, U(0)), (201, B(true))]),
        (2, vec![(parent, U(0)), (4, S("NestedSimpleAnimation"))]),
        (31, vec![(55, S("run")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(4))]),
        (26, vec![(53, U(13))]),
        (30, vec![(67, U(0)), (70, F(5.0))]),
    ];
    let (_, notes, source) = import(vec![leaf(0.0), host("Main", late)]);
    let document: Value = serde_json::from_str(&source).unwrap();
    let main = document["children"].as_array().unwrap().iter().find(|a| a["name"] == "Main").unwrap();
    let mut names: Vec<String> =
        all(&main.to_string(), "Play").iter().chain(all(&main.to_string(), "Node").iter()).filter_map(|o| o["name"].as_str().map(String::from)).collect();
    let count = names.len();
    names.sort();
    names.dedup();
    assert_eq!((names.len(), notes.len()), (count, 0), "{names:?} {notes:?} {source}");
    // An animation and a state machine after it: the machine is played (it has no speed), the
    // animation a Play over it, where Rive's is under it: said.
    let both = vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0)), (201, B(true)), (199, F(2.0))]), (95, vec![(parent, U(1)), (198, U(0))])];
    let (drawn, notes, _) = import(vec![host("Main", both), leaf(0.0)]);
    let play = &drawn[0]["children"][0];
    assert_eq!((&drawn[0]["play"], drawn[0].get("speed"), &play["play"], &play["speed"]), (&json!("go"), None, &json!("spin"), &json!(2.0)));
    assert_eq!(notes, ["animations a nested artboard plays before its state machine (Zuri lays them over it)"]);
    // Its play keyed (201, KeyFrameBool 84: off, then on from frame 5) is the nested
    // artboard's speed keyed: 0, then its own (1.5), held. With its speed keyed as well
    // (KeyFrameDouble 30: 1 to 3), those keys say it, as one Track.
    let held = vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0)), (199, F(1.5))])];
    let played = [(31, vec![(55, S("run")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))]), (26, vec![(53, U(201))])];
    let on = [(84, vec![(67, U(0)), (181, B(false))]), (84, vec![(67, U(5)), (181, B(true))])];
    let (drawn, notes, source) = import(vec![host("Main", [held.clone(), played.to_vec(), on.to_vec()].concat()), leaf(0.0)]);
    let track = all(&source, "Track").remove(0);
    let keys: Vec<_> = track["children"].as_array().unwrap().iter().map(|key| (key["value"].clone(), key["interp"].clone())).collect();
    assert_eq!((&drawn[0]["speed"], &track["target"], &track["property"], notes.len()), (&json!(0.0), &json!("nested"), &json!("speed"), 0), "{notes:?}");
    assert_eq!(keys, [(json!(0.0), json!("hold")), (json!(1.5), json!("hold"))]);
    let paced = [(26, vec![(53, U(199))]), (30, vec![(67, U(0)), (70, F(1.0))]), (30, vec![(67, U(10)), (70, F(3.0))])];
    let (_, notes, source) = import(vec![host("Main", [held.clone(), played.to_vec(), on[1..].to_vec(), paced.to_vec()].concat()), leaf(0.0)]);
    let tracks = all(&source, "Track");
    assert_eq!((tracks.len(), &tracks[0]["children"][1]["value"], notes.len()), (1, &json!(3.0), 0), "{notes:?} {source}");
    // (Where its play is keyed off too, it goes at its speed, said; its speed keyed where
    // nothing keys it to play, Rive's stays still: said, and no Track.)
    let (_, notes, _) = import(vec![host("Main", [held.clone(), played.to_vec(), on.to_vec(), paced.to_vec()].concat()), leaf(0.0)]);
    assert_eq!(notes, ["keys that stop an animation a nested artboard plays, beside keys of its speed (it goes at its speed)"]);
    let (_, notes, source) = import(vec![host("Main", [held.clone(), played[..2].to_vec(), paced.to_vec()].concat()), leaf(0.0)]);
    assert!(all(&source, "Track").is_empty(), "{source}");
    assert_eq!(notes, ["keys of the speed of an animation that a nested artboard holds (it stays still)"]);
    // (Its speed keyed by what is no number is said, and its play's keys are kept.)
    let odd = [(26, vec![(53, U(199))]), (84, vec![(67, U(0)), (181, B(true))])];
    let (_, notes, source) = import(vec![host("Main", [held.clone(), played.to_vec(), on.to_vec(), odd.to_vec()].concat()), leaf(0.0)]);
    assert_eq!((all(&source, "Track").len(), notes), (1, vec!["keys of NestedSimpleAnimation speed".to_string()]), "{source}");
    // A nested artboard in a group of its place is keyed by its own name, not the group's.
    let wrapped = [nest(1, vec![(4, S("badge"))]), held[1].clone()];
    let (_, notes, source) = import(vec![host("Main", [wrapped.to_vec(), played.to_vec(), on.to_vec()].concat()), leaf(0.5)]);
    assert_eq!((&all(&source, "Track")[0]["target"], notes.len()), (&json!("badge"), 0), "{notes:?} {source}");
    // (Held, a speed below 0 is nothing: it stands still all the same, and nothing is said.)
    let back = vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0)), (199, F(-1.0))])];
    let (drawn, notes, _) = import(vec![host("Main", back), leaf(0.0)]);
    assert_eq!((&drawn[0]["speed"], notes.len()), (&json!(0.0), 0), "{notes:?}");
    // (Two that are not playing: the first is held, and that is said.)
    let two = vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0))]), (96, vec![(parent, U(1)), (198, U(0))])];
    let (drawn, notes, _) = import(vec![host("Main", two), leaf(0.0)]);
    assert_eq!(
        (&drawn[0]["play"], notes),
        (
            &json!("spin"),
            vec!["animations of a nested artboard that are not playing, more than one (Rive holds the first frame of each: the first is held)".to_string()]
        )
    );
    // An animation that is called what a state machine of its artboard is has a number
    // after it (Zuri looks among the state machines first): that is the one played.
    let mut twins = host("Twins", vec![]);
    twins.extend([(31, vec![(55, S("idle"))]), (53, vec![(138, S("idle"))]), (57, vec![]), (63, vec![])]);
    let (drawn, notes, source) = import(vec![host("Main", vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0)), (201, B(true))])]), twins]);
    assert!(drawn[0]["play"] == "idle 2" && source.contains(r#""name": "idle 2""#), "{source}");
    assert_eq!(notes, ["animations called what a state machine of their artboard is (they have a number after it)"]);
    // With nothing said to play, Rive's plays nothing, and so does Zuri's (`play` that
    // names none); an animation that is not playing, Rive's holds at its first frame, as
    // Zuri's plays it at a speed of 0. A value given to an input of no machine of the
    // Leaf's (its `go` has none) is said.
    let quiet = vec![
        nest(1, vec![]),
        (96, vec![(parent, U(1)), (198, U(0))]),
        nest(1, vec![]),
        (95, vec![(parent, U(3)), (198, U(0))]),
        (123, vec![(parent, U(4)), (238, B(true))]),
    ];
    let (drawn, notes, _) = import(vec![host("Main", quiet), leaf(0.0)]);
    assert_eq!((&drawn[0]["play"], &drawn[1]["play"], &drawn[1]["speed"]), (&json!("go"), &json!("spin"), &json!(0.0)));
    assert_eq!(
        notes,
        ["values given to the inputs of a nested artboard that are none of its machines', or of another kind (they are as that artboard has them)"]
    );
    // A value given to an input of the Leaf's machine (its bool `lit`, the first) starts
    // it, in the nested artboard: a Start.
    let mut lit = leaf(0.0);
    let at = lit.iter().position(|o| o.0 == 53).unwrap();
    lit.insert(at + 1, (59, vec![(138, S("lit"))]));
    let given = vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))]), (123, vec![(parent, U(2)), (238, B(true))])];
    let (drawn, notes, source) = import(vec![host("Main", given.clone()), lit.clone()]);
    assert_eq!((drawn[0]["children"].clone(), notes.len()), (json!([{ "type": "Start", "into": "lit", "value": true }]), 0), "{source}");
    // (Given nothing, it is given its kind's own, false: Rive's applies every nested input's
    // value as the nested machine starts.)
    let bare = vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))]), (123, vec![(parent, U(2))])];
    let (drawn, _, source) = import(vec![host("Main", bare), lit.clone()]);
    assert_eq!(drawn[0]["children"], json!([{ "type": "Start", "into": "lit", "value": false }]), "{source}");
    // Keyed (KeyFrameBool, 84: on from frame 5) in the host's animation, the input is fed by
    // a Property of the host's own, which the keys key, bound into it.
    let mut keyed = given.clone();
    keyed.extend([
        (31, vec![(55, S("light")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(3))]),
        (26, vec![(53, U(238))]),
        (84, vec![(67, U(0)), (181, B(false))]),
        (84, vec![(67, U(5)), (181, B(true))]),
    ]);
    let (drawn, notes, source) = import(vec![host("Main", keyed), lit.clone()]);
    let fed = all(&source, "Property").into_iter().find(|p| p["valueType"] == "bool").expect(&source);
    let track = all(&source, "Track").remove(0);
    assert_eq!(
        (&drawn[0]["children"][0]["source"], &drawn[0]["children"][0]["into"], &track["target"], &track["property"], notes.len()),
        (&fed["name"], &json!("lit"), &fed["name"], &json!("value"), 0),
        "{notes:?} {source}"
    );
    assert_eq!(track["children"][1]["interp"], "hold");
    // Changed by a listener of the host's (a press on its group `box` sets it, 400 naming the
    // nested input), it is fed by a Property of the host's too, which the listener sets, bound
    // into it both ways: what the Leaf does to it comes up, as Rive's shares it.
    let mut pressed = given.clone();
    // (One naming a nested input that is none, 99, is none of the host's own `on` either.)
    // (And a transition of its layer, as it starts, to its exit (62), sets it off.)
    pressed.extend([(2, vec![(parent, U(0)), (4, S("box"))]), (53, vec![(138, S("m"))]), (59, vec![(138, S("on"))]), (57, vec![]), (63, vec![])]);
    pressed.extend([(65, vec![(151, U(1))]), (117, vec![(980, U(2)), (227, U(0)), (400, U(3)), (228, U(0))]), (62, vec![])]);
    // (The listener's change names the nested input only, as Rive's needs: no `inputId`.)
    pressed.extend([(114, vec![(224, U(4)), (225, U(2))]), (117, vec![(400, U(3))]), (117, vec![(227, U(0)), (400, U(99))])]);

    let (_, notes, source) = import(vec![host("Main", pressed.clone()), lit.clone()]);
    let fed = all(&source, "Property").into_iter().find(|p| p["valueType"] == "bool").expect(&source);
    assert_eq!(
        all(&source, "NestedArtboard")[0]["children"],
        json!([{ "type": "Bind", "source": fed["name"], "into": "lit", "direction": "twoWay" }]),
        "{source}"
    );
    assert_eq!(
        all(&source, "Listener"),
        [json!({ "type": "Listener", "target": "box", "event": "down", "input": fed["name"], "action": "set", "value": 1 })],
        "{notes:?}"
    );
    assert!(
        all(&source, "Transition").iter().any(|t| t["children"] == json!([{ "type": "Action", "input": fed["name"], "action": "set", "value": 0 }])),
        "{source}"
    );
    // (Of a bool that is the Leaf's number, `level`: said.)
    let mut level = leaf(0.0);
    let at = level.iter().position(|o| o.0 == 53).unwrap();
    level.insert(at + 1, (56, vec![(138, S("level"))]));
    let (_, notes, _) = import(vec![host("Main", pressed.clone()), level]);
    let said = "what a listener does to a nested artboard's input that is none of its machines', or of another kind (it sets a Property of its own)";
    assert!(notes.contains(&said.to_string()), "{notes:?}");
    // (A change of another kind, a number's of the bool, shares nothing: a Start, as before.)
    let mut wrong = given.clone();
    wrong.extend([(2, vec![(parent, U(0)), (4, S("box"))]), (53, vec![(138, S("m"))]), (57, vec![]), (63, vec![])]);
    wrong.extend([(114, vec![(224, U(4)), (225, U(2))]), (118, vec![(227, U(0)), (400, U(3))])]);
    let (_, _, source) = import(vec![host("Main", wrong), lit.clone()]);
    assert_eq!(all(&source, "NestedArtboard")[0]["children"], json!([{ "type": "Start", "into": "lit", "value": true }]), "{source}");
    // A trigger of the Leaf's (`poke`, the first input, a StateMachineTrigger) keyed through its
    // NestedTrigger (122; KeyFrameCallback, 171, at frame 4, key 401) is fired by a Cue of
    // the host's own trigger, bound into it.
    let mut poked = leaf(0.0);
    let at = poked.iter().position(|o| o.0 == 53).unwrap();
    poked.insert(at + 1, (58, vec![(138, S("poke"))]));
    let mut fired = vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))]), (122, vec![(parent, U(2))])];
    fired.extend([(31, vec![(55, S("pulse")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(3))]), (26, vec![(53, U(401))]), (171, vec![(67, U(4))])]);
    let (drawn, notes, source) = import(vec![host("Main", fired), poked]);
    let trigger = all(&source, "Property").into_iter().find(|p| p["valueType"] == "trigger").expect(&source);
    assert!(source.contains(r#""type": "Cue""#) && source.contains(r#""frame": 4.0"#), "{source}");
    assert_eq!((&drawn[0]["children"][0]["source"], &drawn[0]["children"][0]["into"], notes.len()), (&trigger["name"], &json!("poke"), 0), "{notes:?}");
    // (A number given to that bool is of another kind: said, and no Start.)
    let wrong = vec![nest(1, vec![]), (95, vec![(parent, U(1)), (198, U(0))]), (124, vec![(parent, U(2)), (239, F(0.5))])];
    let (drawn, notes, _) = import(vec![host("Main", wrong), lit]);
    assert_eq!(
        (drawn[0].get("children"), notes),
        (
            None,
            vec!["values given to the inputs of a nested artboard that are none of its machines', or of another kind (they are as that artboard has them)"
                .to_string()]
        )
    );
    // (Held beside what plays, it is held all the same in Rive: said; a time that is
    // remapped (98) and nothing playing: Rive shows that frame, said.)
    let beside = vec![nest(1, vec![]), (96, vec![(parent, U(1)), (198, U(0))]), (95, vec![(parent, U(1)), (198, U(0))])];
    let (_, notes, _) = import(vec![host("Main", beside), leaf(0.0)]);
    assert!(
        notes.contains(&"animations of a nested artboard that are not playing, beside one that is (Rive holds the first frame of one under it)".to_string()),
        "{notes:?}"
    );
    let (drawn, notes, _) = import(vec![host("Main", vec![nest(1, vec![]), (98, vec![(parent, U(1)), (198, U(0))])]), leaf(0.0)]);
    let remapped = "animations of a nested artboard at a time that is remapped (Rive shows that frame: it stands as its artboard has it)";
    assert!(drawn[0]["play"] == "" && notes.contains(&remapped.to_string()), "{notes:?}");

    // Names: a "/" is a "-", a number is not a name, two of one name are told apart
    // (each by a number: neither is the one that name would find), and one that has
    // none is given one. A nested artboard is keyed as a group is; one
    // that is hidden is a group; a blend mode is said to be left.
    let mut named: Objects = ["a/b", "12", "twin", "twin"].into_iter().map(|name| nest(1, vec![(4, S(name))])).collect();
    named.extend([nest(1, vec![(129, U(1))]), nest(1, vec![(23, U(24))])]);
    named.extend([(31, vec![]), (25, vec![(51, U(1))]), (26, vec![(53, U(13))]), (30, vec![(70, F(9.0))])]);
    let (drawn, notes, source) = import(vec![host("Main", named), leaf(0.0)]);
    let names: Vec<&str> = drawn.as_array().unwrap().iter().filter(|of| of["type"] == "NestedArtboard").map(|of| of["name"].as_str().unwrap()).rev().collect();
    assert_eq!(names, ["a-b", "nested 12", "twin 2", "twin 3", "nested"]);
    assert!(drawn[1] == json!({ "type": "Node", "x": 50.0, "y": 30.0, "children": [] }) && source.contains(r#""target": "a-b""#), "{source}");
    assert_eq!(notes, ["the blend mode of a nested artboard"]);

    // An artboard that holds itself, through another or not, would never end: such a
    // nested artboard is left out (the one that closes the ring: Main holds Other, and
    // Other does not hold Main back; Main does not hold itself), and so is one of no
    // artboard of the file. Each is said, and the document builds. (One of none (92 with
    // no artboardId) draws nothing in Rive either: unsaid; one whose artboard is bound (197),
    // which a view model's artboard may fill, has its bind said.)
    let bound = (447, vec![(586, U(197)), (588, D(vec![0, 0]))]);
    let (drawn, notes, source) = import(vec![
        host("Main", vec![nest(1, vec![]), nest(0, vec![]), nest(7, vec![]), (92, vec![(parent, U(0))]), (92, vec![(parent, U(0))]), bound]),
        host("Other", vec![nest(0, vec![])]),
    ]);
    assert_eq!(
        drawn,
        Value::Array(vec![
            json!({ "type": "Node", "children": [] }),
            json!({ "type": "Node", "children": [] }),
            json!({ "type": "Node", "x": 50.0, "y": 30.0, "children": [] }),
            json!({ "type": "Node", "x": 50.0, "y": 30.0, "children": [] }),
            json!({ "type": "NestedArtboard", "name": "nested", "artboard": "Other", "play": "", "x": 50.0, "y": 30.0 })
        ])
    );
    let said = [
        "binds of NestedArtboard's artboardId",
        "nested artboards of an artboard that holds them (it would never end) (2)",
        "nested artboards of no artboard of the file",
    ];
    assert_eq!(notes, said);
    assert_eq!(source.matches(r#""type": "NestedArtboard""#).count(), 1, "Other does not hold Main: {source}");

    // What holds an artboard of a ring keeps it, and so does each artboard of the ring
    // but the one that closes it (Main holds A, A holds B, and B does not hold A).
    let (drawn, notes, source) = import(vec![host("Main", vec![nest(1, vec![])]), host("A", vec![nest(2, vec![])]), host("B", vec![nest(1, vec![])])]);
    assert_eq!((drawn[0]["artboard"].clone(), source.matches(r#""type": "NestedArtboard""#).count()), (json!("A"), 2));
    assert_eq!(notes, ["nested artboards of an artboard that holds them (it would never end)"]);
    // An artboard is looked at when all it holds are: Main holds P, and Q, which holds
    // the Leaf. Nothing is left out (what is said is of the Leaf, which has a state
    // machine and is not told to play it).
    let (drawn, notes, _) = import(vec![host("Main", vec![nest(1, vec![]), nest(2, vec![])]), host("P", vec![]), host("Q", vec![nest(3, vec![])]), leaf(0.0)]);
    assert_eq!(drawn.as_array().unwrap().len(), 2);
    assert!(notes.is_empty(), "{notes:?}");
    // An artboard with an animation and no state machine, or with neither, nested with
    // nothing said to play: it plays nothing, and nothing is said.
    let mut still = host("Still", vec![]);
    still.push((31, vec![]));
    let (_, notes, _) = import(vec![host("Main", vec![nest(1, vec![]), nest(2, vec![])]), still, host("Bare", vec![])]);
    assert!(notes.is_empty(), "{notes:?}");

    // Zuri makes no nested artboard below the eighth level: of ten artboards, each
    // holding the next, the first does not hold the second (which is eight deep), and
    // that is said.
    let chain: Vec<Objects> = (0..10).map(|n| host("Link", if n < 9 { vec![nest(n + 1, vec![])] } else { vec![] })).collect();
    let (drawn, notes, source) = import(chain);
    assert_eq!((drawn, source.matches(r#""type": "NestedArtboard""#).count()), (json!([{ "type": "Node", "x": 50.0, "y": 30.0, "children": [] }]), 8));
    assert_eq!(notes, ["nested artboards more than 8 deep (Zuri makes none below that)"]);
    // What a Solo does not show is not in the document, and nothing is said of it: of
    // two nested artboards in one, the one it shows (296: the third place) is there.
    let chosen = vec![(147, vec![(parent, U(0)), (296, U(3))]), (92, vec![(parent, U(1)), (197, U(7))]), (92, vec![(parent, U(1)), (197, U(1))])];
    let (drawn, notes, _) = import(vec![host("Main", chosen), host("Bare", vec![])]);
    assert_eq!(
        (drawn[0]["children"].clone(), notes.len()),
        (json!([{ "type": "NestedArtboard", "name": "nested", "artboard": "Bare", "play": "" }]), 0),
        "{notes:?}"
    );

    // One instance holds 4096 others at most, at every level together: of 1400 Twigs
    // that each hold two Leaves (three instances each), 1365 fit, and the rest are said.
    let many = (0..1400).map(|_| nest(1, vec![])).collect();
    let (drawn, notes, _) = import(vec![host("Main", many), host("Twig", vec![nest(2, vec![]), nest(2, vec![])]), leaf(0.0)]);
    assert_eq!(drawn.as_array().unwrap().iter().filter(|of| of["type"] == "NestedArtboard").count(), 1365);
    assert!(notes.contains(&"nested artboards past the 4096 that one instance may hold (35)".to_string()), "{notes:?}");
    // A listener for an event (225: 5) the Leaf reports (399: its Event, `done`, its place 3,
    // as Rive resolves it there) turns `lit` on; one for the host's own (its place 2, `mine`,
    // the artboard its target) too: Zuri's `event` Listeners, which hear them. (One for an
    // event of what is no nested artboard, a group, hears the host's own, as Rive's matches in
    // a nested artboard only; one of a nested artboard that is hidden, which is none in the
    // document, is said.)
    let mut leafy = leaf(0.0);
    leafy.insert(3, (128, vec![(parent, U(0)), (4, S("done"))]));
    let hidden = nest(1, vec![(129, U(1))]);
    // (The artboard can have the focus (653): see the focus coming to it, below.)
    let mut main = host(
        "Main",
        vec![nest(1, vec![]), (128, vec![(parent, U(0)), (4, S("mine"))]), (2, vec![(parent, U(0)), (4, S("box"))]), hidden, (653, vec![(parent, U(0))])],
    );
    // (A nested artboard of a layout (452, place 6), which is none in the document: its
    // event's place 2 is not the host's `mine`, said.)
    main.push((452, vec![(parent, U(0)), (197, U(1))]));
    main.extend([(53, vec![(138, S("m"))]), (59, vec![(138, S("lit"))]), (57, vec![]), (63, vec![])]);
    // (The hidden nested artboard's (4) of its place 2, which in the host is `mine`: none, said.)
    for (on, event) in [(1, 3), (0, 2), (3, 2), (4, 3), (2, 2), (4, 2), (6, 2)] {
        main.extend([(114, vec![(224, U(on)), (225, U(5)), (399, U(event))]), (117, vec![(227, U(0))])]);
    }
    // (And a press (2) on the artboard itself: Zuri's Listener of no target, the whole artboard;
    // with a change of no input, which changes nothing, unsaid.)
    main.extend([(114, vec![(224, U(0)), (225, U(2))]), (117, vec![(227, U(0))]), (117, vec![])]);
    // (And the focus coming to the artboard itself (13), which Zuri's Listener of no target has not: said, as that.)
    main.extend([(114, vec![(224, U(0)), (225, U(13))]), (117, vec![(227, U(0))])]);
    let (_, notes, source) = import(vec![main, leafy]);
    assert_eq!(
        all(&source, "Listener"),
        [
            json!({ "type": "Listener", "event": "event", "hears": "done", "target": "nested", "input": "lit", "action": "set", "value": 1 }),
            json!({ "type": "Listener", "event": "event", "hears": "mine", "input": "lit", "action": "set", "value": 1 }),
            json!({ "type": "Listener", "event": "event", "hears": "mine", "input": "lit", "action": "set", "value": 1 }),
            // (Its target the event itself, as Rive's editor sets it: the host's own.)
            json!({ "type": "Listener", "event": "event", "hears": "mine", "input": "lit", "action": "set", "value": 1 }),
            json!({ "type": "Listener", "event": "down", "input": "lit", "action": "set", "value": 1 })
        ]
    );
    let some = "listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported (3)";
    let focus = "focus and blur heard on the artboard itself (Zuri's artboard has no Focus)";
    assert!(notes.contains(&some.to_string()) && notes.contains(&focus.to_string()), "{notes:?}");
    assert!(!notes.iter().any(|n| n.starts_with("ListenerBoolChange")), "{notes:?}");
}

#[test]
fn a_rive_file_comes_in_with_its_text() {
    use serde_json::{json, Value};
    use Rv::*;
    let parent = 5;
    type Objects = Vec<(u64, Vec<(u64, Rv)>)>;
    // The font of this repository's examples, in the file as an asset; and what it
    // says of its lines: how far the baseline is below the top, how far a line goes on
    // below it, and how wide an "I" is, each as a part of the size.
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    let face = ttf_parser::Face::parse(&font, 0).unwrap();
    let em = f64::from(face.units_per_em());
    let (ascent, descent) = (f64::from(face.ascender()) / em, -f64::from(face.descender()) / em);
    let letter = f64::from(face.glyph_hor_advance(face.glyph_index('I').unwrap()).unwrap()) / em;
    // (It varies by weight: unless a style says, a run is as heavy as the font is unless told.)
    let heavy = f64::from(face.variation_axes().into_iter().find(|axis| axis.tag.0 == 0x7767_6874).unwrap().def_value);
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    // An artboard of 200 by 100 with a Text (place 1) at (20, 10) that says `more` of
    // itself, then `inside` it: styles, their paints, runs.
    // The file has the font `fonts` times, the second under another name.
    let scene = |fonts: usize, more: Vec<(u64, Rv)>, inside: Objects| {
        let mut objects = vec![(23, vec![])];
        objects.extend(["Outfit", "Other"][..fonts].iter().flat_map(|name| [(141, vec![(203, S(name))]), (106, vec![(212, D(font.clone()))])]));
        objects.push((1, vec![(7, F(200.0)), (8, F(100.0))]));
        // (What `more` says of the Text in place of its own.)
        let mut text = vec![(parent, U(0)), (13, F(20.0)), (14, F(10.0))];
        for (key, value) in more {
            text.retain(|prop| prop.0 != key);
            text.push((key, value));
        }
        objects.push((134, text));
        objects.extend(inside);
        let (source, notes) = import_bytes("words.riv", &riv_bytes(7, &[], &objects)).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        let document: Value = serde_json::from_str(&source).unwrap();
        // (A font that no text is in is not in the document: the artboard is its last.)
        (document["children"].as_array().unwrap().last().unwrap()["children"][0].clone(), notes, source)
    };
    // A style (place 2) of size 40 in the font, with a red fill (3, 4), and a run (5)
    // of three letters in it.
    let plain = |style: Vec<(u64, Rv)>| {
        let mut inside = vec![(137, [vec![(parent, U(1)), (274, F(40.0)), (279, U(0))], style].concat())];
        inside.extend([(20, vec![(parent, U(2))]), (18, vec![(parent, U(3)), (37, C(0xffff_0000))])]);
        inside.push((135, vec![(parent, U(1)), (4, S("label")), (272, U(2)), (268, S("III"))]));
        inside
    };
    let run = json!({ "type": "Run", "name": "label", "text": "III", "size": 40.0, "weight": heavy });
    let fill = json!({ "type": "Fill", "color": "#ff0000" });

    // A run's text keyed (KeyFrameString, 142: its `value`, 280) is keyed on the Run, by
    // the Key's `textValue`: from III to IV at half a second.
    let mut keyed_text = plain(vec![]);
    keyed_text.extend([
        (31, vec![(55, S("count")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(5))]),
        (26, vec![(53, U(268))]),
        (142, vec![(67, U(0)), (280, S("III"))]),
        (142, vec![(67, U(5)), (280, S("IV"))]),
    ]);
    let (_, notes, source) = scene(1, vec![], keyed_text);
    assert!(notes.is_empty() && source.contains(r#""property": "text""#) && source.contains(r#""textValue": "IV""#), "{notes:?} {source}");
    // The Text's width keyed (285), where it is as wide and as tall as it says (sizing 2) and
    // placed by its corner: its `width`. Placed by its middle (originX 0.5), a key of its width
    // would move it too: said.
    let widened = |more: Vec<(u64, Rv)>, key: u64| {
        let mut inside = plain(vec![]);
        inside.extend([
            (31, vec![(55, S("wide")), (56, U(10)), (57, U(10))]),
            (25, vec![(51, U(1))]),
            (26, vec![(53, U(key))]),
            (30, vec![(67, U(0)), (70, F(50.0))]),
            (30, vec![(67, U(10)), (70, F(150.0))]),
        ]);
        scene(1, [vec![(284, U(2)), (285, F(100.0)), (286, F(50.0))], more].concat(), inside)
    };
    let (_, notes, source) = widened(vec![], 285);
    assert!(source.contains(r#""property": "width""#) && !notes.iter().any(|n| n.starts_with("keys of Text")), "{notes:?} {source}");
    let (_, notes, source) = widened(vec![(366, F(0.5))], 285);
    assert!(!source.contains(r#""property": "width""#) && notes.iter().any(|n| n.starts_with("keys of Text width")), "{notes:?}");
    // (Keyed down to nothing: Zuri's box of no width is none, Rive's empty: said.)
    let mut nothing = plain(vec![]);
    nothing.extend([
        (31, vec![(55, S("shut")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(1))]),
        (26, vec![(53, U(285))]),
        (30, vec![(67, U(0)), (70, F(0.0))]),
        (30, vec![(67, U(10)), (70, F(100.0))]),
    ]);
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0))], nothing);
    assert!(!source.contains(r#""property": "width""#) && notes.iter().any(|n| n.starts_with("keys or binds of a Text's size")), "{notes:?}");
    // (Keyed along an ease that swings past its keys (28, place 6: y1 1.5), it may come to
    // nothing on the way: said.)
    let mut swung = plain(vec![]);
    swung.push((28, vec![(63, F(0.0)), (64, F(1.5)), (65, F(0.5)), (66, F(1.0))]));
    swung.extend([
        (31, vec![(55, S("wide")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(1))]),
        (26, vec![(53, U(285))]),
        (30, vec![(67, U(0)), (70, F(100.0)), (68, U(2)), (69, U(6))]),
        (30, vec![(67, U(10)), (70, F(2.0))]),
    ]);
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0))], swung.clone());
    assert!(!source.contains(r#""property": "width""#) && notes.iter().any(|n| n.starts_with("keys or binds of a Text's size")), "{notes:?} {source}");
    // (Falling only from 100 to 50 the same way, it swings no lower than 25: kept.)
    let mut mild = swung.clone();
    let last = mild.len() - 1;
    mild[last].1 = vec![(67, U(10)), (70, F(50.0))];
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0))], mild);
    assert!(source.contains(r#""property": "width""#), "{notes:?} {source}");
    // (Rising, from 2 to 100, it swings past 100, away from nothing: kept.)
    let mut rising = swung;
    let last = rising.len() - 1;
    rising[last - 1].1.retain(|prop| prop.0 != 70);
    rising[last - 1].1.push((70, F(2.0)));
    rising[last].1 = vec![(67, U(10)), (70, F(100.0))];
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0))], rising);
    assert!(source.contains(r#""property": "width""#), "{notes:?} {source}");
    // (Set from its middle (281: 2) with room after its letters (390), it is set in a group,
    // which has its name: said.)
    let mut spaced = plain(vec![(390, F(4.0))]);
    spaced.extend([
        (31, vec![(55, S("wide")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(1))]),
        (26, vec![(53, U(285))]),
        (30, vec![(67, U(0)), (70, F(50.0))]),
        (30, vec![(67, U(10)), (70, F(150.0))]),
    ]);
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0)), (281, U(2))], spaced);
    assert!(!source.contains(r#""property": "width""#) && notes.iter().any(|n| n.starts_with("keys or binds of a Text's size")), "{notes:?}");
    // (In a layout (409, place 6), it stands where it is, as Rive's: its width keys kept; and
    // left out where it holds a LayoutParticipant (1066), by which Rive's layout sets its box.)
    let mut laid = plain(vec![]);
    laid.push((409, vec![(parent, U(0)), (7, F(200.0)), (8, F(100.0))]));
    laid.extend([
        (31, vec![(55, S("wide")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(1))]),
        (26, vec![(53, U(285))]),
        (30, vec![(67, U(0)), (70, F(50.0))]),
        (30, vec![(67, U(10)), (70, F(150.0))]),
    ]);
    let (_, notes, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0)), (parent, U(6))], laid.clone());
    assert!(source.contains(r#""property": "width""#), "{notes:?} {source}");
    let mut held = laid.clone();
    held.push((1066, vec![(parent, U(1))]));
    let (_, said, source) = scene(1, vec![(284, U(2)), (285, F(100.0)), (286, F(50.0)), (parent, U(6))], held);
    assert!(!source.contains(r#""property": "width""#), "{said:?} {source}");
    // (A Text in a layout stands where it is, in Rive's as here, unless it holds a
    // LayoutParticipant (1066), by which Rive's layout sets its box: said.)
    let texts_in = "texts in a layout (Rive sets their box by it: they keep their own)".to_string();
    assert!(!notes.contains(&texts_in), "{notes:?}");
    let mut taking = laid;
    taking.push((1066, vec![(parent, U(1))]));
    let (_, notes, _) = scene(1, vec![(parent, U(6))], taking);
    assert!(notes.contains(&texts_in), "{notes:?}");
    // (So its height (286), placed by its top.)
    let (_, notes, source) = widened(vec![], 286);
    assert!(source.contains(r#""property": "height""#) && !notes.iter().any(|n| n.starts_with("keys of Text")), "{notes:?} {source}");

    // The font comes into the document with its bytes; the Text is where the file has
    // it, its lines as far apart as the font says, its one style's paint its own, and
    // its run a Run a host finds by name. It is drawn: red where the letters stand.
    let (text, notes, source) = scene(1, vec![], plain(vec![]));
    let pitch = round(ascent + descent);
    assert_eq!(text, json!({ "type": "Text", "asset": "Outfit", "size": 40.0, "lineHeight": pitch, "x": 20.0, "y": 10.0, "children": [fill, run] }));
    assert!(notes.is_empty() && source.contains(r#""type": "FontAsset""#), "{notes:?}");
    // Two runs in the one style: its paint is the Text's, once.
    let mut twice = plain(vec![]);
    twice.push((135, vec![(parent, U(1)), (272, U(2)), (268, S("!"))]));
    let again = json!({ "type": "Run", "text": "!", "size": 40.0, "weight": heavy });
    assert_eq!(scene(1, vec![], twice).0["children"], json!([fill, run, again]));
    let px = render(&source, 200, 100, 0.0);
    let row = |y: u32| (0..200).filter(|x| pixel(&px, 200, *x, y)[3] > 200).collect::<Vec<u32>>();
    let (middle, wide) = (row(10 + (ascent * 20.0) as u32), 20.0 + 3.0 * letter * 40.0);
    assert!(!middle.is_empty() && middle[0] >= 20 && f64::from(*middle.last().unwrap()) <= wide && row(5).is_empty(), "{middle:?} within 20..{wide}");
    assert_eq!(pixel(&px, 200, middle[0], 10 + (ascent * 20.0) as u32), [255, 0, 0, 255]);

    // Placed by its middle and set from its middle (366, 367: `originX`, `originY`;
    // 281: 2 is the middle): a box as wide as its line, not broken, in a group where
    // the Text is, half its width and half its height back.
    let (group, notes, _) = scene(1, vec![(366, F(0.5)), (367, F(0.5)), (281, U(2))], plain(vec![]));
    let (width, height) = (round(3.0 * letter * 40.0), pitch * 40.0);
    let inner = &group["children"][0];
    assert_eq!((&group["type"], &group["x"], &inner["align"], &inner["noWrap"]), (&json!("Node"), &json!(20.0), &json!("center"), &json!(true)));
    assert_eq!(
        (inner["width"].as_f64().map(round), inner["x"].as_f64().map(round), inner["y"].as_f64().map(round)),
        (Some(width), Some(round(-width / 2.0)), Some(round(-height / 2.0)))
    );
    assert!(notes.is_empty(), "{notes:?}");
    // (Set from its middle and placed by its corner, it has a box too: where its line is in
    // it counts on how wide it is, which is measured as Rive's, in one font at its own weight.)
    let (text, notes, _) = scene(1, vec![(281, U(2))], plain(vec![]));
    assert_eq!((text["width"].as_f64().map(round), &text["align"], notes.len()), (Some(width), &json!("center"), 0), "{notes:?}");
    // (So by its middle and set from its left. "AV" is as wide as its letters and the
    // font's kerning between them.)
    let worded = |words: &'static str| {
        let mut inside = plain(vec![]);
        inside[3].1.retain(|prop| prop.0 != 268);
        inside[3].1.push((268, S(words)));
        inside
    };
    let (group, notes, _) = scene(1, vec![(366, F(0.5))], worded("AV"));
    let glyph = |letter: char| face.glyph_index(letter).unwrap();
    let kern = f64::from(zuri_core::text::kerning(&face)(glyph('A'), glyph('V')));
    let av = ("AV".chars().map(|l| f64::from(face.glyph_hor_advance(glyph(l)).unwrap())).sum::<f64>() + kern) / em * 40.0;
    assert!(kern != 0.0 && notes.is_empty(), "{kern} {notes:?}");
    assert_eq!(group["children"][0]["width"].as_f64().map(round), Some(round(av)));
    // (Across two runs, "A" and "V", Rive shapes each alone: no kerning between them.)
    let mut apart = worded("A");
    apart.push((135, vec![(parent, U(1)), (272, U(2)), (268, S("V"))]));
    let (group, _, _) = scene(1, vec![(366, F(0.5))], apart);
    assert_eq!(group["children"][0]["width"].as_f64().map(round), Some(round(av - kern / em * 40.0)));
    // (In a second font (a style of the file's other, 279: 1, place 6), or with an axis of its
    // own (`slnt`), it is measured near: said.)
    let mut fonted = plain(vec![]);
    fonted.extend([(137, vec![(parent, U(1)), (274, F(40.0)), (279, U(1))]), (135, vec![(parent, U(1)), (272, U(6)), (268, S("I"))])]);
    let slanted: Objects = plain(vec![]).into_iter().chain([(144, vec![(parent, U(2)), (289, U(0x736c_6e74)), (288, F(-5.0))])]).collect();
    let said = |more: Vec<(u64, Rv)>, fonts: usize, inside: Objects| scene(fonts, more, inside).1;
    let near = "text placed by a point that depends on how its lines are set (in several fonts or another weight than its font's, with letters it has not, broken into lines, or with runs of several sizes, it is measured near)";
    assert_eq!((said(vec![(366, F(0.5))], 2, fonted), said(vec![(366, F(0.5))], 1, slanted)), (vec![near.to_string()], vec![near.to_string()]));
    // (Nor with a letter the font has not (`ȸ`), which Rive sets in another. Shaped as Rive's
    // HarfBuzz shapes it, a ligature and a mark are measured: "fi" is Outfit's fi (glyph 261),
    // "e" and its acute are as wide as the e.)
    assert!(face.glyph_index('\u{0238}').is_none() && face.glyph_index('\u{0301}').is_some() && face.tables().gsub.is_some());
    assert_eq!(said(vec![(366, F(0.5))], 1, worded("I\u{0238}")), [near]);
    let wide = |glyph: ttf_parser::GlyphId| round(f64::from(face.glyph_hor_advance(glyph).unwrap()) / em * 40.0);
    // (Of a mark, where the web's default player, which does not shape, would set it apart: said.)
    let shaper = "text placed by a point in letters other than Latin's or that a shaper sets (Greek, Cyrillic, Arabic, the Indic scripts, marks): where Rive has it in zuri-shaped.wasm and the engines' libraries, near in zuri.wasm";
    for (words, glyph, said) in [("fi", ttf_parser::GlyphId(261), vec![]), ("e\u{0301}", face.glyph_index('e').unwrap(), vec![shaper.to_string()])] {
        let (group, notes, _) = scene(1, vec![(366, F(0.5))], worded(words));
        assert_eq!((group["children"][0]["width"].as_f64().map(round), notes), (Some(wide(glyph)), said), "{words}");
    }
    // (With letter spacing (390), the room after each glyph: one after the fi, not two.)
    let mut spaced = plain(vec![(390, F(5.0))]);
    spaced[3].1.retain(|prop| prop.0 != 268);
    spaced[3].1.push((268, S("fi")));
    let (group, _, _) = scene(1, vec![(366, F(0.5))], spaced);
    assert_eq!(
        group["children"][0]["width"].as_f64().map(round),
        Some(round(f64::from(face.glyph_hor_advance(ttf_parser::GlyphId(261)).unwrap()) / em * 40.0 + 5.0))
    );
    assert!(face.glyph_index('\u{2013}').is_some() && said(vec![(366, F(0.5))], 1, worded("I\u{2013}I")).is_empty());
    // (A modifier letter, as Latin's apostrophe (`ʼ`), is set as a letter of Latin is.)
    assert!(face.glyph_index('\u{02bc}').is_some() && said(vec![(366, F(0.5))], 1, worded("I\u{02bc}I")).is_empty());
    // (A dingbat (`✓`) is set as a letter is; a variation's selector after it joins it: near.)
    assert!(face.glyph_index('\u{2713}').is_some() && said(vec![(366, F(0.5))], 1, worded("I\u{2713}I")).is_empty());
    assert_eq!(said(vec![(366, F(0.5))], 1, worded("I\u{2713}\u{fe0f}")), [near]);
    // (In a second font (its runs measured near), "AV" is not kerned by the first's table.)
    let mut second = plain(vec![]);
    second.extend([(137, vec![(parent, U(1)), (274, F(40.0)), (279, U(1))]), (135, vec![(parent, U(1)), (272, U(6)), (268, S("AV"))])]);
    let (group, _, _) = scene(2, vec![(366, F(0.5))], second);
    assert_eq!(group["children"][0]["width"].as_f64().map(round), Some(round(3.0 * letter * 40.0 + av - kern / em * 40.0)));
    // (At another weight than its font's (a style's axis, 144: `wght` 700), it is measured
    // near: said.)
    let heavier: Objects = plain(vec![]).into_iter().chain([(144, vec![(parent, U(2)), (289, U(0x7767_6874)), (288, F(700.0))])]).collect();
    assert_eq!(scene(1, vec![(366, F(0.5))], heavier).1, [near]);

    // Two lines, the second of two letters, with room after each letter (390): as wide
    // as the wider and as tall as both.
    let lines = vec![(137, vec![(parent, U(1)), (274, F(40.0)), (279, U(0)), (390, F(5.0))]), (135, vec![(parent, U(1)), (272, U(2)), (268, S("I\nII"))])];
    // The room after each paragraph (371) is between them. Rive leaves room after the
    // last letter of a line and Zuri does not: set from the middle, it is half of that
    // further on.
    let (group, notes, _) = scene(1, vec![(366, F(0.5)), (367, F(0.5)), (281, U(2)), (371, F(8.0))], lines);
    let inner = &group["children"][0];
    let wide = 2.0 * (letter * 40.0 + 5.0);
    assert_eq!(
        (inner["width"].as_f64().map(round), inner["x"].as_f64().map(round), inner["y"].as_f64().map(round), notes.len()),
        (Some(round(wide)), Some(round(-wide / 2.0 - 2.5)), Some(round(-(ascent + descent) * 40.0 - 4.0)), 0)
    );
    // (Placed by its first baseline in a box whose lines are in its middle: where that
    // is depends on how many lines it has: said.)
    let middle = vec![(284, U(2)), (285, F(100.0)), (286, F(50.0)), (685, U(2)), (377, U(1))];
    assert_eq!(scene(1, middle, plain(vec![])).1, [near]);

    // A box of its own (284: 2): as wide and as tall as the file says, with where its
    // lines are in it (685: 2 is the middle) and what becomes of what does not fit
    // (287: 3 is an ellipsis); placed by its far corner, it is its size back. By its
    // first baseline (377), it is that far up. A style that says how far apart its
    // lines are (370) says it in sizes; set from the end, its lines are the room after
    // their last letter (390) further on.
    let boxed = vec![(284, U(2)), (285, F(100.0)), (286, F(50.0)), (685, U(2)), (287, U(3)), (366, F(1.0)), (367, F(1.0)), (281, U(1))];
    let (group, notes, _) = scene(1, boxed, plain(vec![(370, F(60.0)), (390, F(3.0))]));
    let inner = group["children"][0].as_object().unwrap();
    let wanted =
        [("width", json!(100.0)), ("height", json!(50.0)), ("verticalAlign", json!("middle")), ("overflow", json!("ellipsis")), ("align", json!("right"))];
    assert!(wanted.iter().all(|(of, value)| &inner[*of] == value) && !inner.contains_key("noWrap"), "{inner:?}");
    assert_eq!((&inner["x"], &inner["y"], &inner["lineHeight"], notes.len()), (&json!(-103.0), &json!(-50.0), &json!(1.5), 0));
    let (group, _, _) = scene(1, vec![(377, U(1))], plain(vec![]));
    assert_eq!(group["children"][0]["y"].as_f64().map(round), Some(round(-ascent * 40.0)));
    // As wide as it says and as tall as its lines (284: 1), not to be broken (683).
    let (text, _, _) = scene(1, vec![(284, U(1)), (285, F(120.0)), (683, U(1))], plain(vec![]));
    assert_eq!((&text["width"], &text["noWrap"], text.get("height")), (&json!(120.0), &json!(true), None));
    // (Placed by its middle, how many lines it is broken into counts: said.)
    assert_eq!(scene(1, vec![(284, U(1)), (285, F(120.0)), (367, F(0.5))], plain(vec![])).1, [near]);

    // Two styles: each run has its style's size, weight (a font that varies by weight:
    // 'wght'), room between letters, font where it is not the Text's, and paints. A third run in the first style has
    // that style's paints again, with no names: a key of the paint is of the first.
    let mut styles = plain(vec![]);
    styles
        .extend([(137, vec![(parent, U(1)), (274, F(20.0)), (279, U(1)), (390, F(2.0))]), (144, vec![(parent, U(6)), (289, U(0x7767_6874)), (288, F(700.0))])]);
    styles.extend([(20, vec![(parent, U(6))]), (18, vec![(parent, U(8)), (37, C(0xff00_00ff))])]);
    styles.extend([(135, vec![(parent, U(1)), (272, U(6)), (268, S("small"))]), (135, vec![(parent, U(1)), (272, U(2)), (268, S("!"))])]);
    styles.extend([(31, vec![]), (25, vec![(51, U(4))]), (26, vec![(53, U(37))]), (37, vec![(88, C(0xff00_ff00))])]);
    // (Runs of two sizes, placed by the middle of their height, or by their first
    // baseline: how tall the lines are depends on which runs are on which: said.)
    assert_eq!(
        (scene(2, vec![(367, F(0.5))], styles.clone()).1, scene(2, vec![(377, U(1))], styles.clone()).1),
        (vec![near.to_string()], vec![near.to_string()])
    );
    // (A paint the file leaves something of says so once, however many Runs have it.)
    // (Dashes (506) of the first style's fill, which a fill has not: the last thing of the
    // artboard before what is keyed.)
    let mut trimmed = styles.clone();
    let keys_from = trimmed.iter().position(|object| object.0 == 31).unwrap();
    trimmed.insert(keys_from, (506, vec![(parent, U(3))]));
    assert_eq!(scene(2, vec![], trimmed).1, ["DashPath"]);
    let (text, notes, source) = scene(2, vec![], styles);
    let named = json!({ "type": "Fill", "name": "Fill", "color": "#ff0000" });
    let runs = json!([
        { "type": "Run", "name": "label", "text": "III", "size": 40.0, "weight": heavy, "children": [named] },
        { "type": "Run", "text": "small", "size": 20.0, "weight": 700.0, "letterSpacing": 2.0, "asset": "Other", "children": [{ "type": "Fill", "color": "#0000ff" }] },
        { "type": "Run", "text": "!", "size": 40.0, "weight": heavy, "children": [fill] }
    ]);
    assert_eq!(text["children"], runs);
    assert!(notes.is_empty() && source.contains(r#""target": "Fill""#) && source.matches(r#""type": "FontAsset""#).count() == 2, "{notes:?}");

    // A text in a font that is not in the file (its style names no asset the file has),
    // one that is hidden, one with no run: each is a group, and the first is said, as is
    // the font that no text is then in. Justified text is set from the left, a blend
    // mode is left, and what a font varies by that is not its weight: each said.
    let lost = scene(1, vec![], vec![(137, vec![(parent, U(1)), (279, U(7))]), (135, vec![(parent, U(1)), (272, U(2)), (268, S("x"))])]);
    assert_eq!(
        (lost.0, lost.1),
        (
            json!({ "type": "Node", "x": 20.0, "y": 10.0, "children": [] }),
            vec!["fonts that no text that is drawn is in".to_string(), "text in a font that is not in the file".to_string()]
        )
    );
    // (One style in the font and one in a font that is not: the font is not taken in.)
    let mut half = plain(vec![]);
    half.extend([(137, vec![(parent, U(1)), (279, U(7))]), (135, vec![(parent, U(1)), (272, U(6)), (268, S("x"))])]);
    let (_, notes, source) = scene(1, vec![], half);
    assert_eq!(
        (notes, source.contains("FontAsset")),
        (vec!["fonts that no text that is drawn is in".to_string(), "text in a font that is not in the file".to_string()], false)
    );
    // (A run whose style is not in the file, and what a style has that is not a paint
    // or a weight (164: an OpenType feature): each left, and said.)
    let mut more = plain(vec![]);
    more.extend([(135, vec![(parent, U(1)), (272, U(99)), (268, S("x"))]), (164, vec![(parent, U(2))])]);
    let (text, notes, _) = scene(1, vec![], more);
    assert_eq!((&text["type"], notes), (&json!("Text"), vec!["TextStyleFeature".to_string(), "runs of text whose style is not in the file".to_string()]));
    assert_eq!(scene(1, vec![(129, U(1))], plain(vec![])).1, ["fonts that no text that is drawn is in"]);
    // A TextModifierGroup (6) that moves (335: flags, 4 is a move) the letters of its
    // range (7) 30 down (323): a Modifier of the Text; its range's ends, falloff (where
    // it is in the text, here as parts of it: Zuri's as parts of the range), shift and
    // ease (8) as Zuri says them. The letters are drawn 30 lower.
    let group = |flags: u64, more: Vec<(u64, Rv)>| (159, [vec![(parent, U(1)), (335, U(flags))], more].concat());
    let mut moved = plain(vec![]);
    moved.push(group(4, vec![(323, F(30.0))]));
    moved.push((158, vec![(parent, U(6)), (327, F(0.2)), (336, F(0.8)), (317, F(0.5)), (318, F(0.6)), (319, F(0.1)), (334, F(0.9)), (316, U(2))]));
    moved.push((163, vec![(parent, U(7)), (337, F(0.1)), (338, F(0.2)), (339, F(0.3)), (340, F(0.4))]));
    let (text, notes, _) = scene(1, vec![], moved);
    let modifier = text["children"].as_array().unwrap().iter().find(|o| o["type"] == "Modifier").cloned().unwrap_or_default();
    let round = |v: &Value| v.as_f64().map(|v| (v * 1000.0).round() / 1000.0);
    assert_eq!(
        (round(&modifier["start"]), round(&modifier["end"]), round(&modifier["falloffFrom"]), round(&modifier["falloffTo"]), round(&modifier["shift"])),
        (Some(0.2), Some(0.8), Some(0.5), Some(0.667), Some(0.1))
    );
    assert_eq!(
        (&modifier["units"], &modifier["y"], round(&modifier["strength"]), &modifier["interp"], round(&modifier["easeY2"])),
        (&json!("words"), &json!(30.0), Some(0.9), &json!("cubic"), Some(0.4))
    );
    assert!(notes.is_empty(), "{notes:?}");
    // (And a range that ends at its unit's middle holds it, in Rive: one word, a range to
    // half of the words, and the word is moved.)
    let at = 10 + (ascent * 20.0) as u32;
    for range in [vec![], vec![(316, U(2)), (336, F(0.5))]] {
        let mut moved = plain(vec![]);
        moved.extend([group(4, vec![(323, F(30.0))]), (158, [vec![(parent, U(6))], range].concat())]);
        let px = render(&scene(1, vec![], moved).2, 200, 100, 0.0);
        let red = |y: u32| (0..200).any(|x| pixel(&px, 200, x, y)[3] > 200);
        assert_eq!((red(at), red(at + 30)), (false, true));
    }
    // (A range that ends at its unit's middle holds it, in Rive: one word, a range to half
    // of the words, and the word is moved.)
    let mut half = plain(vec![]);
    half.extend([group(4, vec![(323, F(30.0))]), (158, vec![(parent, U(6)), (316, U(2)), (336, F(0.5))])]);
    let (_, _, source) = scene(1, vec![], half);
    let px = render(&source, 200, 100, 0.0);
    let red = |y: u32| (0..200).any(|x| pixel(&px, 200, x, y)[3] > 200);
    assert_eq!((red(at), red(at + 30)), (false, true));
    // Turned (8) about each letter's middle on its baseline (Rive's): Zuri's point of a
    // letter's box that is, its baseline down its line. Of one run (378): that Run's.
    let mut turned = plain(vec![]);
    turned.extend([group(8, vec![(332, F(0.5))]), (158, vec![(parent, U(6)), (378, U(5))])]);
    let (text, notes, _) = scene(1, vec![], turned);
    let modifier = text["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["children"].as_array())
        .flatten()
        .find(|o| o["type"] == "Modifier")
        .cloned()
        .unwrap_or_default();
    assert_eq!((round(&modifier["rotation"]), round(&modifier["originY"]), notes.len()), (Some(28.648), Some(round(&json!(ascent / pitch)).unwrap()), 0));
    // A key of its move is a key of the Modifier; of its turn, which its flags do not
    // say it changes (332), none; of its range's end (7: 336), the end a hair on.
    let mut keyed = plain(vec![]);
    keyed.extend([group(4, vec![]), (158, vec![(parent, U(6))])]);
    keyed.extend([
        (31, vec![]),
        (25, vec![(51, U(6))]),
        (26, vec![(53, U(322))]),
        (30, vec![(70, F(15.0))]),
        (26, vec![(53, U(332))]),
        (30, vec![(70, F(1.0))]),
    ]);
    keyed.extend([(25, vec![(51, U(7))]), (26, vec![(53, U(336))]), (30, vec![(70, F(0.5))])]);
    let (_, notes, source) = scene(1, vec![], keyed);
    assert!(
        source.contains(r#""property": "x""#) && source.contains(r#""target": "TextModifierGroup""#) && !source.contains(r#""property": "rotation""#),
        "{source}"
    );
    assert!(source.contains(r#""property": "end""#) && source.contains(r#""value": 0.50001"#), "{notes:?} {source}");
    // (Its end along a curve of values (8), between two keys closer than three places: as
    // the end is written unrounded, so is the curve, and it stays.)
    let mut curved = plain(vec![]);
    curved.extend([group(4, vec![]), (158, vec![(parent, U(6))]), (138, vec![(64, F(0.1002)), (66, F(0.1002))])]);
    curved.extend([(31, vec![]), (25, vec![(51, U(7))]), (26, vec![(53, U(336))])]);
    curved.extend([(30, vec![(70, F(0.1001)), (68, U(2)), (69, U(8))]), (30, vec![(67, U(10)), (70, F(0.1004))])]);
    let (_, notes, source) = scene(1, vec![], curved);
    assert!(notes.is_empty() && source.contains(r#""easeY1": 0.3"#), "{notes:?} {source}");
    // (A range whose end is keyed and whose falloff is where it is in the text: said, for
    // Zuri's goes with the range.)
    let mut falling = plain(vec![]);
    falling.extend([group(4, vec![]), (158, vec![(parent, U(6)), (317, F(0.3))])]);
    falling.extend([(31, vec![]), (25, vec![(51, U(7))]), (26, vec![(53, U(336))]), (30, vec![(70, F(0.5))])]);
    assert_eq!(
        scene(1, vec![], falling).1,
        ["text modifier ranges whose ends are keyed and whose falloff is where it is in the text (it goes with the range)"]
    );
    // Said: a first range that takes away (162: nothing is changed), turning words, a fade of
    // all but the range, a variation; and a further range that counts other units.
    let said = |flags: u64, more: Vec<(u64, Rv)>, after: Objects| {
        let mut with = plain(vec![]);
        with.push(group(flags, more));
        with.extend(after);
        scene(1, vec![], with).1
    };
    let range = |more: Vec<(u64, Rv)>| (158, [vec![(parent, U(6))], more].concat());
    // (A further range is a Range of the Modifier, with Rive's mode (326: 4, max) and clamp (333).)
    let mut two = plain(vec![]);
    two.extend([group(4, vec![]), range(vec![(333, B(true))]), range(vec![(326, U(4)), (333, B(true)), (327, F(0.5))])]);
    let (_, notes, source) = scene(1, vec![], two);
    assert!(notes.is_empty() && source.contains(r#""type": "Range""#) && source.contains(r#""mode": "max""#), "{notes:?} {source}");
    // (Both clamp: the first range's is the Modifier's.)
    assert_eq!(source.matches(r#""clamp": true"#).count(), 2, "{source}");
    // (One that counts other units, words (316: 2): its own.)
    let mut worded = plain(vec![]);
    worded.extend([group(4, vec![]), range(vec![]), range(vec![(316, U(2))])]);
    let (_, notes, source) = scene(1, vec![], worded);
    assert!(notes.is_empty() && source.contains(r#""units": "words""#), "{notes:?} {source}");
    // (Of units Zuri does not know (7): said, and left out.)
    assert_eq!(said(4, vec![], vec![range(vec![]), range(vec![(316, U(7))])]), ["text modifier ranges of units Zuri does not know (they are left)"]);
    // (And characters (0) under a group of letters (1): said, not left to the Modifier's.)
    let mut lettered = plain(vec![]);
    lettered.extend([group(4, vec![]), range(vec![(316, U(1))]), range(vec![(316, U(0))])]);
    let (_, _, source) = scene(1, vec![], lettered);
    assert!(source.contains(r#""units": "characters""#), "{source}");
    // (A range that ends before it starts: left, for it changes nothing in Rive.)
    // (A range that ends before it starts changes nothing, in Rive and in Zuri: kept, for
    // its ends may be keyed. The letters stay where they are.)
    let mut reversed = plain(vec![]);
    reversed.extend([group(4, vec![(323, F(30.0))]), range(vec![(327, F(0.8)), (336, F(0.2))])]);
    let (_, notes, source) = scene(1, vec![], reversed);
    let px = render(&source, 200, 100, 0.0);
    let red = |y: u32| (0..200).any(|x| pixel(&px, 200, x, y)[3] > 200);
    assert_eq!((red(at), red(at + 30), notes.len(), source.contains("Modifier")), (true, false, 0, true));
    // (Turning letters of runs of other sizes: about the first's baseline, said.)
    let mut sizes = plain(vec![]);
    sizes.extend([(137, vec![(parent, U(1)), (274, F(20.0)), (279, U(0))]), (135, vec![(parent, U(1)), (272, U(6)), (268, S("x"))])]);
    sizes.extend([group(8, vec![]), range(vec![])]);
    let (_, notes, _) = scene(
        1,
        vec![],
        sizes
            .into_iter()
            .map(|(ty, mut props)| {
                // (The group and its range are 7 and 8 here.)
                for prop in props.iter_mut().filter(|prop| prop.0 == parent && ty == 158) {
                    prop.1 = U(8);
                }
                (ty, props)
            })
            .collect(),
    );
    assert!(notes.contains(&"text modifiers that turn or size letters of runs of other fonts or sizes (about the first's baseline)".to_string()), "{notes:?}");
    // (Of the first run alone (378: 5), it is the first's baseline: nothing said.)
    let mut first_only = plain(vec![]);
    first_only.extend([(137, vec![(parent, U(1)), (274, F(20.0)), (279, U(0))]), (135, vec![(parent, U(1)), (272, U(6)), (268, S("x"))])]);
    first_only.extend([group(8, vec![]), (158, vec![(parent, U(8)), (378, U(5))])]);
    assert_eq!(scene(1, vec![], first_only).1, Vec::<String>::new());
    // (A modifier of a run that is not brought in, with a key of its move: left, keys and
    // all, and the document builds.)
    let mut lost = plain(vec![]);
    lost.extend([group(4, vec![]), (135, vec![(parent, U(1)), (272, U(99)), (268, S("x"))]), range(vec![(378, U(7))])]);
    lost.extend([(31, vec![]), (25, vec![(51, U(6))]), (26, vec![(53, U(322))]), (30, vec![(70, F(15.0))])]);
    let (_, notes, source) = scene(1, vec![], lost);
    assert!(!source.contains(r#""property": "x""#) && notes.contains(&"text modifiers of a run that is not brought in".to_string()), "{notes:?}");
    // (A key of the second range (8) is a key of its Range, which has a name for it.)
    let mut second = plain(vec![]);
    second.extend([group(4, vec![]), range(vec![]), range(vec![])]);
    second.extend([(31, vec![]), (25, vec![(51, U(8))]), (26, vec![(53, U(336))]), (30, vec![(70, F(0.5))])]);
    let (_, notes, source) = scene(1, vec![], second);
    let doc: serde_json::Value = serde_json::from_str(&source).unwrap();
    let (mut ranges, mut tracks) = (Vec::new(), Vec::new());
    of_kind(&doc, "Range", &mut ranges);
    of_kind(&doc, "Track", &mut tracks);
    assert!(
        notes.is_empty()
            && tracks.iter().any(|t| t["property"] == "end" && ranges.first().is_some_and(|r| r.get("name").is_some() && r["name"] == t["target"])),
        "{notes:?} {source}"
    );
    assert_eq!(said(4, vec![], vec![range(vec![(326, U(1))])]), ["text modifiers whose first range takes away, multiplies or takes the least (they are left)"]);
    assert_eq!(
        said(8, vec![], vec![range(vec![(316, U(2))])]),
        ["text modifiers that turn or size words, lines, or about a point of their own (Rive turns each letter about its own middle)"]
    );
    assert_eq!(said(32, vec![(324, F(0.5))], vec![range(vec![])]), ["text modifiers that fade all but their range (Rive's shows the range alone)"]);
    assert_eq!(said(96, vec![(324, F(0.5))], vec![range(vec![])]), Vec::<String>::new());
    assert_eq!(said(4, vec![], vec![range(vec![]), (162, vec![(parent, U(6)), (320, U(0x7767_6874)), (321, F(700.0))])]), ["TextVariationModifier"]);
    // (A range of a run that is not brought in, its style not in the file (8, 9): left,
    // not laid over the whole Text.)
    let (text, notes, _) = {
        let mut with = plain(vec![]);
        with.extend([group(4, vec![(323, F(30.0))]), (135, vec![(parent, U(1)), (272, U(99)), (268, S("x"))]), range(vec![(378, U(7))])]);
        scene(1, vec![], with)
    };
    assert!(!text.to_string().contains("Modifier") && notes.contains(&"text modifiers of a run that is not brought in".to_string()), "{notes:?}");

    // A TransformConstraint (83) on a Node (6, 7) that puts it at a corner of the Text's
    // box (372: `originX`): the box is the Text's own, inside its group where it is in
    // one (placed by its middle), which has a name of its own; the Text itself where not.
    let mut pinned = plain(vec![]);
    pinned.extend([(2, vec![(parent, U(0))]), (83, vec![(parent, U(6)), (173, U(1)), (372, F(1.0))])]);
    let (_, _, source) = scene(1, vec![(366, F(0.5))], pinned.clone());
    let document: Value = serde_json::from_str(&source).unwrap();
    let drawn = document["children"].as_array().unwrap().last().unwrap()["children"].as_array().unwrap().clone();
    let pin = drawn.iter().find_map(|o| o["children"].as_array()?.first().cloned()).filter(|pin| pin["type"] == "Constraint").unwrap_or_default();
    let group = drawn.iter().find(|o| o["name"] == "Text").cloned().unwrap_or_default();
    assert_eq!(
        (pin, &group["name"], &group["children"][0]["name"]),
        (json!({ "type": "Constraint", "constrain": "transform", "target": "Text box", "originX": 1.0, "originY": 0.0 }), &json!("Text"), &json!("Text box"))
    );
    let (_, _, source) = scene(1, vec![], pinned);
    assert!(source.contains(r#""target": "Text""#) && !source.contains("Text box"), "{source}");
    assert_eq!(scene(1, vec![], vec![]).0["type"], "Node");
    // A font's other axes are the Run's `axes`: 'slnt' at -5; one whose tag is no four
    // letters (nor one of spaces, which the runtime would part) is said.
    let mut odd = plain(vec![]);
    odd.push((144, vec![(parent, U(2)), (289, U(0x736c_6e74)), (288, F(-5.0))]));
    odd.push((144, vec![(parent, U(2)), (289, U(0xffff_ffff)), (288, F(1.0))]));
    odd.push((144, vec![(parent, U(2)), (289, U(0x2020_2020)), (288, F(1.0))]));
    // (Justified (281: 3), as Rive's: `justify`.)
    let said = ["font axes that are no four letters (2)", "the blend mode of a text"];
    let (_, notes, source) = scene(1, vec![(281, U(3)), (23, U(24))], odd);
    assert_eq!(notes, said);
    assert!(source.contains(r#""axes": "slnt -5.0""#) && source.contains(r#""align": "justify""#), "{source}");
    // (One Zuri has not, past it: set from the left, said.)
    let (_, notes, source) = scene(1, vec![(281, U(4))], plain(vec![]));
    assert!(notes.contains(&"text alignments Zuri has not (set from the left)".to_string()) && !source.contains(r#""align""#), "{notes:?}");
}

#[test]
fn a_rive_file_comes_in_with_its_dashes() {
    use serde_json::{json, Value};
    use Rv::*;
    let parent = 5;
    type Objects = Vec<(u64, Vec<(u64, Rv)>)>;
    // An artboard of 200 by 100 with a Shape (1) and a straight path (2) from (20, 50) to
    // (180, 50) (3, 4), its red stroke 6 thick (5, 6) with a DashPath (7) that says
    // `dash` of itself and has a Dash (from 8) of each of `lengths`; then `more`.
    let line = |dash: Vec<(u64, Rv)>, lengths: &[(f32, bool)], more: Objects| {
        let mut objects: Objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (16, vec![(parent, U(1))])];
        objects.extend([(5, vec![(parent, U(2)), (24, F(20.0)), (25, F(50.0))]), (5, vec![(parent, U(2)), (24, F(180.0)), (25, F(50.0))])]);
        objects.extend([(24, vec![(parent, U(1)), (47, F(6.0))]), (18, vec![(parent, U(5)), (37, C(0xffff_0000))])]);
        objects.push((506, [vec![(parent, U(5))], dash].concat()));
        objects.extend(lengths.iter().map(|(length, share)| (507, vec![(parent, U(7)), (692, F(*length)), (693, B(*share))])));
        objects.extend(more);
        let (source, notes) = import_bytes("dashed.riv", &riv_bytes(7, &[], &objects)).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        (source, notes)
    };
    let stroke = |source: &str| {
        let document: Value = serde_json::from_str(source).unwrap();
        let shape = document["children"][0]["children"][0].clone();
        shape["children"].as_array().unwrap().iter().find(|o| o["type"] == "Stroke").cloned().unwrap_or_default()
    };
    // Which of the points 5 apart along the line are drawn, from its start.
    let drawn = |source: &str| {
        let px = render(source, 200, 100, 0.0);
        (0..32).map(|n| pixel(&px, 200, 22 + 5 * n, 50)[3] > 128).collect::<Vec<bool>>()
    };
    let every = |on: &[usize]| (0..32).map(|n| on.contains(&(n % 8))).collect::<Vec<bool>>();

    // Dashes of 20 and gaps of 20, as Rive draws them from the line's start: the stroke's
    // `dash` and `gap`.
    let (source, notes) = line(vec![], &[(20.0, false), (20.0, false)], vec![]);
    let dashed = stroke(&source);
    assert_eq!((&dashed["dash"], &dashed["gap"], notes.len()), (&json!(20.0), &json!(20.0), 0));
    assert_eq!(drawn(&source), every(&[0, 1, 2, 3]));
    // Moved on 10 (690): Rive's first dash begins 10 along, and so does Zuri's, its own
    // offset the other way round.
    let (source, notes) = line(vec![(690, F(10.0))], &[(20.0, false), (20.0, false)], vec![]);
    assert_eq!(stroke(&source)["dashOffset"], json!(-10.0));
    assert_eq!((drawn(&source), notes.len()), (every(&[2, 3, 4, 5]), 0));
    // (Dashes of 30 and gaps of 20 on the line of 160, no whole number of them, moved on 10:
    // from 10 round once, as Rive's, so the dash that goes past the end goes on at the start:
    // 0 to 40, 60 to 90, 110 to 140.)
    let (source, _) = line(vec![(690, F(10.0))], &[(30.0, false), (20.0, false)], vec![]);
    let wanted: Vec<bool> = (0..32).map(|n: u32| [(0, 40), (60, 90), (110, 140)].iter().any(|&(a, b)| (a..=b).contains(&(2 + 5 * n)))).collect();
    assert_eq!(drawn(&source), wanted);
    // One length is the dash and the gap alike.
    let (source, _) = line(vec![], &[(20.0, false)], vec![]);
    let once = stroke(&source);
    assert_eq!((&once["dash"], once.get("gap")), (&json!(20.0), None));
    // Keys of the offset (the other way round) and of the second length (the gap).
    let mut keyed = vec![(31, vec![]), (25, vec![(51, U(7))]), (26, vec![(53, U(690))]), (30, vec![(70, F(15.0))])];
    keyed.extend([(25, vec![(51, U(9))]), (26, vec![(53, U(692))]), (30, vec![(70, F(5.0))])]);
    let (source, notes) = line(vec![], &[(20.0, false), (20.0, false)], keyed);
    assert!(notes.is_empty(), "{notes:?}");
    for wanted in [r#""property": "dashOffset""#, r#""value": -15.0"#, r#""property": "gap""#, r#""value": 5.0"#] {
        assert!(source.contains(wanted), "{wanted} in {source}");
    }
    // A share of the path's length, more than two lengths, none of any length, a second
    // path in the Shape (10): each said.
    let notes = |dash: Vec<(u64, Rv)>, lengths: &[(f32, bool)], more: Objects| line(dash, lengths, more).1;
    // (No length at rest, keyed to some: said as such, and left out.)
    let growing = vec![(31, vec![]), (25, vec![(51, U(8))]), (26, vec![(53, U(692))]), (30, vec![(70, F(20.0))])];
    assert_eq!(
        notes(vec![], &[(0.0, false)], growing),
        ["keys of Dash length", "strokes dashed with no length at rest, whose lengths are keyed (they are left out)"]
    );
    assert_eq!(notes(vec![], &[(0.1, true)], vec![]), ["dashes that are a share of the path's length (the stroke is solid)"]);
    assert_eq!(notes(vec![], &[(20.0, false), (10.0, false), (5.0, false)], vec![]), ["dash patterns of more than a dash and a gap (the first two are kept)"]);
    // (A gap of no length: Rive's stroke is whole, and so is Zuri's.)
    let (source, said) = line(vec![], &[(20.0, false), (0.0, false)], vec![]);
    assert_eq!(
        (said, stroke(&source).get("dash").is_none()),
        (vec!["dashes or gaps of no length (Rive draws dots or none: the stroke is solid)".to_string()], true)
    );
    assert_eq!(drawn(&source), vec![true; 32]);
    // A DashPath with no length, or none at all: Rive draws nothing of the stroke, and
    // it is left out.
    for lengths in [&[(0.0, false), (0.0, false)][..], &[]] {
        let (source, said) = line(vec![], lengths, vec![]);
        assert_eq!(
            (said, stroke(&source), drawn(&source)),
            (vec!["strokes dashed with no length (Rive draws nothing of them)".to_string()], Value::Null, vec![false; 32])
        );
    }
    assert_eq!(notes(vec![(691, B(true)), (690, F(0.5))], &[(20.0, false)], vec![]), ["dash offsets that are a share of the path's length (left)"]);
    let second = vec![(4, vec![(parent, U(1)), (20, F(10.0)), (21, F(10.0))])];
    assert_eq!(notes(vec![], &[(20.0, false)], second), ["dashes over a Shape of several paths (each starts the pattern again)"]);
    // A Fill's DashPath (10 on a Fill, 9) is no dash of Zuri's, nor are keys of it.
    let mut filled = vec![(20, vec![(parent, U(1))]), (506, vec![(parent, U(9))]), (507, vec![(parent, U(10)), (692, F(20.0))])];
    filled.extend([(31, vec![]), (25, vec![(51, U(10))]), (26, vec![(53, U(690))]), (30, vec![(70, F(15.0))])]);
    filled.extend([(25, vec![(51, U(11))]), (26, vec![(53, U(692))]), (30, vec![(70, F(5.0))])]);
    let (source, notes) = line(vec![], &[(20.0, false)], filled);
    let keyed = source.contains("dashOffset") || source.contains(r#""property": "dash""#);
    assert!(!keyed && notes.contains(&"DashPath".to_string()), "{notes:?} {source}");
}

#[test]
fn a_rive_file_comes_in_with_its_constraints() {
    use serde_json::{json, Value};
    use Rv::*;
    let parent = 5;
    type Objects = Vec<(u64, Vec<(u64, Rv)>)>;
    // A red square 6 wide (a Shape on what is at `on`, its rectangle, its fill) from place `at`.
    let square = |on: u64, at: u64| {
        vec![
            (3, vec![(parent, U(on))]),
            (7, vec![(parent, U(at)), (20, F(6.0)), (21, F(6.0))]),
            (20, vec![(parent, U(at))]),
            (18, vec![(parent, U(at + 2)), (37, C(0xffff_0000))]),
        ]
    };
    // An artboard of 200 by 100: a Node "leader" at (150, 30) (place 1); a Node
    // "follower" at (30, 70) (2) with a square (3 to 6); a Shape "track" at (100, 50)
    // with a circle 40 wide (7, 8); then `more` (from place 9).
    let scene = |more: Objects| {
        let mut objects: Objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))])];
        objects.push((2, vec![(parent, U(0)), (4, S("leader")), (13, F(150.0)), (14, F(30.0))]));
        objects.push((2, vec![(parent, U(0)), (4, S("follower")), (13, F(30.0)), (14, F(70.0))]));
        objects.extend(square(2, 3));
        objects.extend([(3, vec![(parent, U(0)), (4, S("track")), (13, F(100.0)), (14, F(50.0))]), (4, vec![(parent, U(7)), (20, F(40.0)), (21, F(40.0))])]);
        objects.extend(more);
        let (source, notes) = import_bytes("held.riv", &riv_bytes(7, &[], &objects)).unwrap();
        zuri_import::build(&source, &assets()).unwrap();
        (source, notes)
    };
    // The Constraints of a document, in order.
    let constraints = |source: &str| {
        fn walk(o: &Value, out: &mut Vec<Value>) {
            if o["type"] == "Constraint" {
                out.push(o.clone());
            }
            o["children"].as_array().into_iter().flatten().for_each(|child| walk(child, out));
        }
        let mut out = Vec::new();
        walk(&serde_json::from_str(source).unwrap(), &mut out);
        out
    };
    // One constraint of type `ty` on the follower, with what it says of itself.
    let one = |ty: u64, says: Vec<(u64, Rv)>| {
        let (source, notes) = scene(vec![(ty, [vec![(parent, U(2))], says].concat())]);
        (constraints(&source).first().cloned().unwrap_or(Value::Null), notes)
    };
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);

    // A TranslationConstraint (87) that follows the leader (173): the follower's square
    // is drawn where the leader is, not where the follower is.
    let (source, notes) = scene(vec![(87, vec![(parent, U(2)), (173, U(1))])]);
    assert_eq!((constraints(&source), notes.len()), (vec![json!({ "type": "Constraint", "constrain": "translation", "target": "leader" })], 0));
    let px = render(&source, 200, 100, 0.0);
    assert_eq!((pixel(&px, 200, 150, 30), pixel(&px, 200, 30, 70)), (red, none));

    // What is copied of which axis (189, 192), at what rate (182), between what limits
    // (190 and 183, 191 and 184), with its own place on top (188), how much (172), read
    // and put where (179, 180), the limits measured where (195).
    let said = vec![(173, U(1)), (192, B(false)), (182, F(2.0)), (190, B(true)), (183, F(10.0)), (191, B(true)), (184, F(300.0)), (188, B(true))];
    let said = [said, vec![(172, F(0.5)), (179, U(1)), (195, U(1))]].concat();
    let wanted = json!({ "type": "Constraint", "constrain": "translation", "target": "leader", "axis": "x", "factor": 2.0, "min": 10.0, "max": 300.0,
        "offset": true, "strength": 0.5, "sourceSpace": "local", "minMaxSpace": "local" });
    assert_eq!(one(87, said), (wanted, vec![]));
    // Each axis at a rate of its own (y at 3, 185), or with limits of its own (a least y of
    // 0, 193): a Constraint of each axis, as they copy apart. The square is drawn at the
    // leader's x and three times its y (150, 90).
    let (source, notes) = scene(vec![(87, vec![(parent, U(2)), (173, U(1)), (185, F(3.0))])]);
    let x = json!({ "type": "Constraint", "constrain": "translation", "target": "leader", "axis": "x" });
    let y = json!({ "type": "Constraint", "constrain": "translation", "target": "leader", "axis": "y", "factor": 3.0 });
    assert_eq!((constraints(&source), notes.len()), (vec![x.clone(), y], 0), "{notes:?}");
    let px = render(&source, 200, 100, 0.0);
    assert_eq!((pixel(&px, 200, 150, 90), pixel(&px, 200, 150, 30)), (red, none));
    let (source, notes) = scene(vec![(87, vec![(parent, U(2)), (173, U(1)), (193, B(true))])]);
    let y = json!({ "type": "Constraint", "constrain": "translation", "target": "leader", "axis": "y", "min": 0.0 });
    assert_eq!((constraints(&source), notes.len()), (vec![x, y], 0), "{notes:?}");
    // (So on a layout (409, place 9), whose constraints are put by the layout.)
    let (source, _) = scene(vec![(409, vec![(parent, U(0)), (7, F(50.0)), (8, F(50.0))]), (87, vec![(parent, U(9)), (173, U(1)), (185, F(3.0))])]);
    let axes: Vec<_> = constraints(&source).iter().map(|c| (c["axis"].clone(), c["factor"].clone())).collect();
    assert_eq!(axes, [(json!("x"), Value::Null), (json!("y"), json!(3.0))], "{source}");
    // (One that a bind changes (its strength, 172) stays one, which the bind would change
    // alone: said.)
    let (_, notes) = scene(vec![(87, vec![(parent, U(2)), (173, U(1)), (185, F(3.0))]), (447, vec![(586, U(172)), (588, D(vec![0, 0]))])]);
    assert!(notes.contains(&"constraints that copy each axis at a rate of its own, keyed or bound (both are at the first's)".to_string()), "{notes:?}");
    // (Limits of the axis it does not copy; limits that cross; one axis put within the
    // parent: said. Copying nothing, or following nothing, it holds what it is on within
    // limits, which Zuri has no way to: left, and said.)
    for (says, why) in [
        // (Its second axis's own limits that cross, split.)
        (
            vec![(173, U(1)), (193, B(true)), (186, F(5.0)), (194, B(true)), (187, F(1.0))],
            "constraints whose limits cross (Rive keeps to the least, Zuri to the most)",
        ),
        (
            vec![(173, U(1)), (192, B(false)), (193, B(true))],
            "constraints with limits of their own on each axis, or on one they do not copy (the copied one's are kept)",
        ),
        (
            vec![(173, U(1)), (189, B(false)), (193, B(true)), (186, F(5.0)), (194, B(true)), (187, F(1.0))],
            "constraints whose limits cross (Rive keeps to the least, Zuri to the most)",
        ),
        (
            vec![(173, U(1)), (192, B(false)), (180, U(1))],
            "constraints that put one axis within the parent and leave the other (Rive puts that one at 0, Zuri leaves it)",
        ),
    ] {
        assert_eq!(one(87, says).1, [why]);
    }
    assert_eq!(
        one(87, vec![(173, U(1)), (189, B(false)), (192, B(false))]),
        (Value::Null, vec!["constraints that copy nothing (they hold what they are on within limits: that is not kept)".to_string()])
    );
    let nothing = "constraints that copy nothing (they hold what they are on within limits: that is not kept)".to_string();
    assert_eq!(one(89, vec![(173, U(1)), (189, B(false))]), (Value::Null, vec![nothing]));
    assert_eq!(one(81, vec![(173, U(1))]), (Value::Null, vec!["constraints that reach for a target from what is not a bone".to_string()]));
    // (One that follows a path of a Shape, the track's circle (8), is left, and said,
    // before anything is drawn: Zuri's follow what is placed in its own right.)
    let path = "constraints that follow a path of a Shape (Zuri's follow what is placed in its own right)".to_string();
    assert_eq!(one(87, vec![(173, U(8))]), (Value::Null, vec![path]));
    assert_eq!(one(87, vec![]), (Value::Null, vec!["constraints with no target (they hold what they are on within limits: that is not kept)".to_string()]));

    // A turn (89) has one axis, and its limits are in radians; a size (88) copied on one
    // axis; a TransformConstraint (83) of what has no box is put at its place.
    let (turn, notes) = one(
        89,
        vec![
            (173, U(1)),
            (182, F(0.5)),
            (190, B(true)),
            (183, F(-std::f32::consts::FRAC_PI_2)),
            (191, B(true)),
            (184, F(std::f32::consts::FRAC_PI_4)),
            (180, U(1)),
        ],
    );
    let round = |v: &Value| v.as_f64().map(|v| (v * 1000.0).round() / 1000.0);
    assert_eq!(
        (&turn["constrain"], &turn["factor"], round(&turn["min"]), round(&turn["max"]), turn.get("axis"), notes.len(), &turn["destSpace"]),
        (&json!("rotation"), &json!(0.5), Some(-90.0), Some(45.0), None, 0, &json!("local"))
    );
    assert_eq!(one(88, vec![(173, U(1)), (189, B(false))]).0, json!({ "type": "Constraint", "constrain": "scale", "target": "leader", "axis": "y" }));
    assert_eq!(one(83, vec![(173, U(1)), (372, F(1.0))]).0, json!({ "type": "Constraint", "constrain": "transform", "target": "leader" }));
    // A DistanceConstraint (82) keeps 100 unless it says (177), and how (178: 2 exactly).
    assert_eq!(
        one(82, vec![(173, U(1)), (178, U(2))]).0,
        json!({ "type": "Constraint", "constrain": "distance", "target": "leader", "distance": 100.0, "limit": "exact" })
    );
    // A FollowPathConstraint (165): how far along (363), whether it turns (364), with its
    // own place on top (365). Of what is not a Shape, or within a parent: said.
    let along = one(165, vec![(173, U(7)), (363, F(0.25)), (364, B(false)), (365, B(true))]);
    assert_eq!(
        along,
        (json!({ "type": "Constraint", "constrain": "followPath", "target": "track", "position": 0.25, "orient": false, "offset": true }), vec![])
    );
    assert_eq!(one(165, vec![(173, U(1))]), (Value::Null, vec!["constraints that follow the path of what is not a Shape".to_string()]));
    let within = one(165, vec![(173, U(7)), (179, U(1)), (180, U(1))]);
    let why = "constraints that follow a path within a parent (they are worked out on the artboard)".to_string();
    assert_eq!(within, (json!({ "type": "Constraint", "constrain": "followPath", "target": "track" }), vec![why]));

    // A Shape with a constraint of its own is a Shape still (what is clipped to it, or
    // goes along it, is to it). One that holds what is drawn is a group, and what goes
    // along it goes along the Shape inside, which has a name of its own: the square goes
    // round the circle (40 wide about (100, 50)), and is drawn nowhere else.
    let (source, notes) = scene(vec![(82, vec![(parent, U(7)), (173, U(1))]), (165, vec![(parent, U(2)), (173, U(7))])]);
    let document: Value = serde_json::from_str(&source).unwrap();
    let track = document["children"][0]["children"].as_array().unwrap().iter().find(|o| o["name"] == "track").cloned().unwrap_or_default();
    assert_eq!(
        (&track["type"], &track["children"].as_array().map(|c| c.last().cloned()), notes.len()),
        (&json!("Shape"), &Some(Some(constraints(&source)[0].clone())), 0)
    );
    assert_eq!(constraints(&source)[1]["target"], "track");
    let (source, notes) = scene(vec![(2, vec![(parent, U(7))]), (165, vec![(parent, U(2)), (173, U(7))])]);
    let px = render(&source, 200, 100, 0.0);
    let reds: Vec<(f64, f64)> = (0..100)
        .flat_map(|y| (0..200).map(move |x| (x, y)))
        .filter(|(x, y)| pixel(&px, 200, *x, *y) == red)
        .map(|(x, y)| (f64::from(x), f64::from(y)))
        .collect();
    let middle = reds.iter().fold((0.0, 0.0), |sum, at| (sum.0 + at.0 / reds.len() as f64, sum.1 + at.1 / reds.len() as f64));
    let off = ((middle.0 - 99.5).hypot(middle.1 - 49.5) - 20.0).abs();
    assert!(!reds.is_empty() && off < 1.5 && constraints(&source)[0]["target"] == "track outline" && notes.is_empty(), "{middle:?} {notes:?}");

    // Keys of a constraint (9): its strength (172), a turn's least (183, in radians, kept
    // to: 190) and a place's rate on the one axis it copies (185 of y alone); not of a
    // limit it does not keep to (184 without 191), nor of the axis it does not copy (182).
    let key = |property: u64, value: f32| [(25, vec![(51, U(9))]), (26, vec![(53, U(property))]), (30, vec![(70, F(value))])];
    let mut turns = vec![(89, vec![(parent, U(2)), (173, U(1)), (190, B(true))]), (31, vec![])];
    turns.extend(key(172, 0.5).into_iter().chain(key(183, std::f32::consts::FRAC_PI_2)).chain(key(184, 1.0)));
    let (source, _) = scene(turns);
    assert!(source.contains(r#""property": "strength""#) && source.contains(r#""property": "min""#) && source.contains(r#""value": 90.0"#), "{source}");
    assert!(!source.contains(r#""property": "max""#), "{source}");
    let mut places = vec![(87, vec![(parent, U(2)), (173, U(1)), (189, B(false))]), (31, vec![])];
    places.extend(key(185, 2.0).into_iter().chain(key(182, 3.0)));
    let (source, _) = scene(places);
    assert!(source.contains(r#""property": "factor""#) && source.contains(r#""value": 2.0"#) && !source.contains(r#""value": 3.0"#), "{source}");
    // (Of one that copies both axes, a key of a rate is none: Zuri's is of both, Rive's of
    // one. Nor is a key of the point of a box of what has none.)
    let mut both = vec![(87, vec![(parent, U(2)), (173, U(1))]), (31, vec![])];
    both.extend(key(182, 3.0));
    let (source, notes) = scene(both);
    assert!(!source.contains(r#""property": "factor""#) && notes.contains(&"keys of TranslationConstraint copyFactor".to_string()), "{notes:?}");
    let mut pinned = vec![(83, vec![(parent, U(2)), (173, U(1))]), (31, vec![])];
    pinned.extend(key(372, 1.0));
    assert!(!scene(pinned).0.contains(r#""property": "originX""#));
    // (A keyed one that follows what a Solo (10) does not show (12; it shows 11) is left,
    // keys and all: the document builds.)
    let mut hidden = vec![(87, vec![(parent, U(2)), (173, U(12))])];
    hidden.extend([(147, vec![(parent, U(0)), (273, U(11))]), (2, vec![(parent, U(10))]), (2, vec![(parent, U(10))]), (31, vec![])]);
    hidden.extend(key(172, 0.5));
    let (source, notes) = scene(hidden);
    assert!(!source.contains(r#""property": "strength""#) && notes.contains(&"constraints that follow what is not in the document".to_string()), "{notes:?}");
    // (Its strength keyed to nothing: the square is where the follower is, as it plays.)
    let mut faded = vec![(87, vec![(parent, U(2)), (173, U(1))]), (31, vec![])];
    faded.extend(key(172, 0.0));
    let px = render(&scene(faded).0, 200, 100, 0.0);
    assert_eq!((pixel(&px, 200, 30, 70), pixel(&px, 200, 150, 30)), (red, none));

    // Two on one thing work in the order of the file.
    let (source, _) = scene(vec![(87, vec![(parent, U(2)), (173, U(1))]), (82, vec![(parent, U(2)), (173, U(7))])]);
    assert_eq!(constraints(&source).iter().map(|c| c["constrain"].clone()).collect::<Vec<_>>(), [json!("translation"), json!("distance")]);
    // One that follows what is not in the document (in a Solo, 9, that shows another,
    // 10: the leader is moved into it) is left out, and said.
    let (source, notes) = scene(vec![
        (147, vec![(parent, U(0)), (273, U(10))]),
        (2, vec![(parent, U(9))]),
        (2, vec![(parent, U(9)), (4, S("gone"))]),
        (87, vec![(parent, U(2)), (173, U(11))]),
    ]);
    assert_eq!((constraints(&source).len(), notes), (0, vec!["constraints that follow what is not in the document".to_string()]));

    // An IKConstraint (81) on the second of two bones 50 long from (50, 50), one above it
    // (175), reaching for a Node at (110, 50): as Rive solves it, the joint between them
    // goes to (80, 90), or with `invertDirection` (174) to (80, 10), however the chain is
    // bent as it stands (15: the second bone's turn). A square on the second bone shows
    // where its start is.
    let reach = |bent: f32, invert: bool, above: u64| {
        let mut objects: Objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))])];
        objects.extend([(41, vec![(parent, U(0)), (13, F(50.0)), (14, F(50.0)), (89, F(50.0))]), (40, vec![(parent, U(1)), (89, F(50.0)), (15, F(bent))])]);
        objects.extend(square(2, 3));
        objects.push((2, vec![(parent, U(0)), (4, S("goal")), (13, F(110.0)), (14, F(50.0))]));
        objects.push((81, vec![(parent, U(2)), (173, U(7)), (175, U(above)), (174, B(invert))]));
        let (source, notes) = import_bytes("reach.riv", &riv_bytes(7, &[], &objects)).unwrap();
        let px = render(&source, 200, 100, 0.0);
        (pixel(&px, 200, 80, 90), pixel(&px, 200, 80, 10), constraints(&source)[0]["bones"].clone(), notes)
    };
    // (None above it: the bone it is on alone turns.)
    assert_eq!(reach(0.0, false, 0).2, json!(1));
    for bent in [0.0, -0.5, 0.5] {
        assert_eq!(reach(bent, false, 1), (red, none, json!(2), vec![]), "bent {bent}");
        assert_eq!(reach(bent, true, 1), (none, red, json!(2), vec![]), "bent {bent}, inverted");
    }
}

/// A ZIP of `files` (name, bytes, deflated or stored as it is): each with its local
/// header, then the directory, then the record that says where the directory is.
fn zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    let le = |v: usize, n: usize| (0..n as u32).map(move |b| v.checked_shr(8 * b).unwrap_or(0) as u8);
    for (name, bytes, deflate) in files {
        let packed = if *deflate { miniz_oxide::deflate::compress_to_vec(bytes, 6) } else { bytes.to_vec() };
        // (Version, flags, method, time, date, checksum, sizes, lengths of the name and
        // of the extra field: four bytes of one, as a real archive has here and there.)
        let fields: Vec<u8> =
            [(20, 2), (0, 2), (if *deflate { 8 } else { 0 }, 2), (0, 2), (0, 2), (0, 4), (packed.len(), 4), (bytes.len(), 4), (name.len(), 2), (4, 2)]
                .into_iter()
                .flat_map(|(v, n)| le(v, n))
                .collect();
        directory.extend(
            b"PK\x01\x02\x14\x00"
                .iter()
                .copied()
                .chain(fields.iter().copied())
                .chain(le(0, 10))
                .chain(le(out.len(), 4))
                .chain(name.bytes())
                .chain(le(0xcafe, 4)),
        );
        out.extend(b"PK\x03\x04".iter().copied().chain(fields).chain(name.bytes()).chain(le(0xcafe, 4)).chain(packed));
    }
    let (at, count) = (out.len(), files.len());
    out.extend(directory.iter().copied());
    out.extend(
        b"PK\x05\x06".iter().copied().chain(le(0, 4)).chain(le(count, 2)).chain(le(count, 2)).chain(le(out.len() - at, 4)).chain(le(at, 4)).chain(le(0, 2)),
    );
    out
}

#[test]
fn a_dot_lottie_archive_is_its_animations() {
    use lot::*;
    let import = |archive: &[u8]| import_bytes("packed.lottie", archive);
    // An animation that is a square of `size` and the picture `named` (four bytes of it).
    let animation = |size: f64, u: &str, p: &str| {
        let picture = json!({ "ty": 2, "refId": "pic", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) });
        let assets = json!([{ "id": "pic", "w": 4, "h": 4, "u": u, "p": p }]);
        json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "assets": assets, "layers": [layer([100.0, 100.0], json!([rect([0.0, 0.0], size), fill(RED)])), picture] })
            .to_string()
            .into_bytes()
    };
    let has = |source: &str, size: f64| source.contains(&format!(r#""width": {size:?}"#)) && source.contains(r#""bytes": "AQIDBA==""#);
    let png: &[u8] = &[1, 2, 3, 4];

    // As 1.0 has it: animations in `animations/`, pictures named from the root of the
    // archive. The one to start with is the one the manifest names, and failing that
    // (or where what it names is not listed) the first.
    let (small, large) = (animation(30.0, "", "images/b.png"), animation(50.0, "/images/", "b.png"));
    let v1 = |manifest: &str| {
        zip(&[
            ("manifest.json", manifest.as_bytes(), true),
            ("animations/small.json", &small, true),
            ("animations/large.json", &large, false),
            ("images/b.png", png, false),
        ])
    };
    let two = r#""animations": [{ "id": "small" }, { "id": "large" }]"#;
    let (source, notes) = import(&v1(&format!(r#"{{ "version": "1", {two}, "activeAnimationId": "large" }}"#))).unwrap();
    assert!(has(&source, 50.0) && source.contains(r#""name": "packed""#), "{source}");
    // Each other animation is an artboard after it, by its id; the picture both show, the
    // same bytes under the same name, is one.
    let artboards = |source: &str| {
        let doc: Value = serde_json::from_str(source).unwrap();
        doc["children"].as_array().unwrap().iter().filter(|c| c["type"] == "Artboard").map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(artboards(&source), ["packed", "small"]);
    assert!(has(&source, 30.0) && source.matches(r#""type": "ImageAsset""#).count() == 1 && notes.is_empty(), "{source} {notes:?}");
    zuri_import::build(&source, &assets()).unwrap();
    // Another picture under the same name is renamed by its animation, and what shows it says so;
    // an animation listed and not there is said.
    let other: &[u8] = &[5, 6, 7, 8];
    let small_c = animation(30.0, "", "images/c.png");
    let clash = zip(&[
        ("manifest.json", br#"{ "version": "1", "animations": [{ "id": "large" }, { "id": "small" }, { "id": "gone" }] }"#, false),
        ("animations/large.json", &large, false),
        ("animations/small.json", &small_c, false),
        ("images/b.png", png, false),
        ("images/c.png", other, false),
    ]);
    let (source, notes) = import(&clash).unwrap();
    assert!(source.contains(r#""name": "small-pic""#) && source.contains(r#""asset": "small-pic""#) && source.contains(r#""bytes": "BQYHCA==""#), "{source}");
    assert_eq!(notes, [r#"the animation "gone" of the archive (it is not there)"#]);
    zuri_import::build(&source, &assets()).unwrap();
    // Names already taken are not taken again: an animation whose id is the file's name, one
    // listed twice (one artboard), a picture whose new name another has (`-2`); and a picture
    // another animation has under another name is that one.
    let shows = |pictures: Value| {
        let layers: Vec<Value> =
            pictures.as_array().unwrap().iter().map(|p| json!({ "ty": 2, "refId": p["id"], "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) })).collect();
        json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "assets": pictures, "layers": layers }).to_string().into_bytes()
    };
    let picture = |id: &str, file: &str| json!({ "id": id, "w": 4, "h": 4, "u": "images/", "p": file });
    let first = shows(json!([picture("pic", "b.png"), picture("packed-pic", "c.png")]));
    let second = shows(json!([picture("pic", "d.png")]));
    let third = shows(json!([picture("pic", "c.png")]));
    let crowded = zip(&[
        ("manifest.json", br#"{ "version": "1", "animations": [{ "id": "main" }, { "id": "packed" }, { "id": "packed" }, { "id": "third" }] }"#, false),
        ("animations/main.json", &first, false),
        ("animations/packed.json", &second, false),
        ("animations/third.json", &third, false),
        ("images/b.png", png, false),
        ("images/c.png", other, false),
        ("images/d.png", &[9, 9, 9, 9], false),
    ]);
    let (source, notes) = import(&crowded).unwrap();
    assert_eq!(artboards(&source), ["packed", "packed-2", "third"], "{notes:?}");
    assert!(source.contains(r#""name": "packed-pic-2""#) && source.contains(r#""asset": "packed-pic-2""#), "{source}");
    assert_eq!(source.matches(r#""type": "ImageAsset""#).count(), 3, "{source}");
    let doc: Value = serde_json::from_str(&source).unwrap();
    let third_shows: Vec<_> = doc["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["name"] == "third")
        .flat_map(|c| {
            let mut found = Vec::new();
            of_kind(c, "Image", &mut found);
            found
        })
        .map(|image| image["asset"].clone())
        .collect();
    assert_eq!(third_shows, [json!("packed-pic")], "{source}");
    zuri_import::build(&source, &assets()).unwrap();
    for manifest in [format!(r#"{{ "version": "1", {two} }}"#), format!(r#"{{ "version": "1", {two}, "activeAnimationId": "gone" }}"#)] {
        assert!(has(&import(&v1(&manifest)).unwrap().0, 30.0), "{manifest}");
    }
    // (Themes in a folder of the older name are said to be left too.)
    let themed = zip(&[
        ("manifest.json", br#"{ "version": "1", "animations": [{ "id": "small" }] }"#, false),
        ("animations/small.json", &small, false),
        ("images/b.png", png, false),
        ("themes/dark.lss", b"", false),
    ]);
    assert_eq!(import(&themed).unwrap().1, ["themes of the archive that its manifest does not list"]);
    // As 2.0 has it: `a/` and `i/` (a picture by its file name alone), `initial.animation`,
    // and a theme its manifest does not list, which is said to be left (state machines and
    // themes: the next tests).
    let only = animation(40.0, "", "b.png");
    let v2 = zip(&[
        ("manifest.json", br#"{ "version": "2", "animations": [{ "id": "zero" }, { "id": "one" }], "initial": { "animation": "one" } }"#, false),
        ("a/zero.json", &small, true),
        ("a/one.json", &only, true),
        ("i/b.png", png, true),
        ("t/dark.json", b"{}", false),
    ]);
    let (source, notes) = import(&v2).unwrap();
    assert!(has(&source, 40.0), "{source}");
    assert_eq!(notes, ["themes of the archive that its manifest does not list"]);
    assert_eq!(artboards(&source), ["packed", "zero"]);

    // (A byte order mark at the start of the manifest or of the animation is passed over;
    // and so is the record's own mark in the comment at the end of the archive.)
    let marked = |bytes: &[u8]| [b"\xEF\xBB\xBF", bytes].concat();
    let bom =
        zip(&[("manifest.json", &marked(br#"{ "animations": [{ "id": "one" }] }"#), false), ("a/one.json", &marked(&only), true), ("i/b.png", png, false)]);
    assert!(has(&import(&bom).unwrap().0, 40.0));
    let mut commented = bom.clone();
    let comment = b"made with PK\x05\x06 tools, and a word or two more after them";
    let end = commented.len();
    commented[end - 2] = comment.len() as u8;
    commented.extend(comment);
    assert!(has(&import(&commented).unwrap().0, 40.0));
    // (And an archive with something after its end is read as other tools read it.)
    assert!(has(&import(&[&bom[..], b"\n"].concat()).unwrap().0, 40.0));
    assert!(has(&import(&[&commented[..], b"\n"].concat()).unwrap().0, 40.0), "with the mark in its comment too");
    // What is no archive, or not all there, is refused and said: no bytes of it panic.
    let refused = |archive: &[u8]| import(archive).unwrap_err();
    assert!(refused(b"{}").contains("not a ZIP archive"));
    assert!(refused(&zip(&[("a/one.json", &only, false)])).contains("no `manifest.json`"));
    assert!(refused(&zip(&[("manifest.json", br#"{ "animations": [] }"#, false)])).contains("lists no animation"));
    assert!(refused(&zip(&[("manifest.json", br#"{ "animations": [{ "id": "one" }] }"#, false)])).contains(r#"no animation "one""#));
    // (A picture that is not in the archive is no picture from the folder the archive is in: its layer is left out.)
    std::fs::write(std::env::temp_dir().join("zuri-import-test").join("b.png"), png).unwrap();
    let alone = zip(&[("manifest.json", br#"{ "animations": [{ "id": "one" }] }"#, false), ("a/one.json", &only, false)]);
    let (source, notes) = import(&alone).unwrap();
    assert!(!source.contains("ImageAsset") && notes.len() == 1, "{notes:?}");
    // (A file said to be smaller than it unpacks to is not unpacked; one packed some other way is not read.)
    let mut lied = v2.clone();
    let at = lied.windows(10).rposition(|w| w == b"a/one.json").unwrap();
    lied[at - 22..at - 18].copy_from_slice(&[8, 0, 0, 0]);
    assert!(refused(&lied).contains("cannot be unpacked"));
    let mut other = v2.clone();
    other[at - 36] = 12;
    assert!(refused(&other).contains("cannot be unpacked"));
    // (An archive gives 64 MB and no more: of two pictures of 40 MB of nothing, which pack
    // to a few kilobytes each, the second is not read, and its layer is left out.)
    let big = vec![0u8; 40 << 20];
    let both = {
        let picture = |id: &str| json!({ "ty": 2, "refId": id, "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) });
        let assets = json!([{ "id": "one", "w": 4, "h": 4, "u": "", "p": "one.png" }, { "id": "two", "w": 4, "h": 4, "u": "", "p": "two.png" }]);
        json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "assets": assets, "layers": [picture("one"), picture("two")] })
            .to_string()
            .into_bytes()
    };
    let bomb = zip(&[
        ("manifest.json", br#"{ "animations": [{ "id": "one" }] }"#, false),
        ("a/one.json", &both, false),
        ("i/one.png", &big, true),
        ("i/two.png", &big, true),
    ]);
    assert!(bomb.len() < 200_000, "{}", bomb.len());
    let (source, notes) = import(&bomb).unwrap();
    assert_eq!((source.matches(r#""type": "ImageAsset""#).count(), notes.len()), (1, 1), "{notes:?}");
    for cut in 0..v2.len() {
        let _ = import(&v2[..cut]);
        let mut changed = v2.clone();
        changed[cut] ^= 0xff;
        let _ = import(&changed);
    }
}

#[test]
fn a_dot_lottie_state_machine_plays_its_states() {
    use lot::*;
    use zuri_core::Pointer;
    // Two segments of a timeline of 60 frames (a square that goes from x 50 to 150 on it):
    // `idle` (0 to 20, looped) and `Go` (20 to 60, once); a click anywhere fires `tap`, which
    // goes to `go`; its end fires `done`, which goes back. A click on the square layer, by its
    // name: one elsewhere does nothing.
    let mut square = with(layer([50.0, 100.0], json!([rect([0.0, 0.0], 20.0), fill(RED)])), "nm", json!("square"));
    square["ks"]["p"] = keyed((0.0, json!([50, 100])), (60.0, json!([150, 100])), None);
    // (And a layer `deep` in a precomposition (in a box of its own: not as wide), out of the way
    // at (180, 10).)
    let deep = with(layer([180.0, 10.0], json!([rect([0.0, 0.0], 4.0), fill(BLUE)])), "nm", json!("deep"));
    let inner = json!({ "ty": 0, "refId": "inner", "w": 199, "h": 200, "ip": 0, "op": 60, "st": 0, "ks": ks([0.0, 0.0]) });
    // (A matte that is a copy of it, of its name, away at (180, 180) over a layer it cuts: the
    // square drawn is the one listened on.)
    let copy = with(with(layer([180.0, 180.0], json!([rect([0.0, 0.0], 10.0), fill(RED)])), "nm", json!("square")), "td", json!(1));
    let cut = with(layer([180.0, 180.0], json!([rect([0.0, 0.0], 10.0), fill(BLUE)])), "tt", json!(1));
    // (And a text matte first that cannot be made, no font: what comes after it is listened on all
    // the same.)
    let wordless = json!({ "ty": 5, "td": 1, "ip": 0, "op": 60, "ks": ks([0.0, 0.0]), "t": { "d": { "k": [{ "s": { "t": "x" }, "t": 0 }] } } });
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [wordless, copy, cut, square, inner],
        "assets": [{ "id": "inner", "layers": [deep] }], "markers": [{ "cm": "idle", "tm": 0, "dr": 20 }, { "cm": "Go", "tm": 20, "dr": 40 }] });
    let machine = json!({ "initial": "idle", "inputs": [{ "type": "Event", "name": "tap" }, { "type": "Event", "name": "done" }],
        "states": [
            { "name": "idle", "type": "PlaybackState", "animation": "main", "segment": "idle", "loop": true, "autoplay": true,
              "transitions": [{ "type": "Transition", "toState": "go", "guards": [{ "type": "Event", "inputName": "tap" }] }] },
            { "name": "go", "type": "PlaybackState", "animation": "main", "segment": "Go", "autoplay": true,
              "transitions": [{ "type": "Transition", "toState": "idle", "guards": [{ "type": "Event", "inputName": "done" }] }] }],
        "interactions": [{ "type": "Click", "layerName": "square", "actions": [{ "type": "Fire", "inputName": "tap" }] },
            { "type": "OnComplete", "stateName": "go", "actions": [{ "type": "Fire", "inputName": "done" }] }] });
    let manifest = br#"{ "version": "2", "animations": [{ "id": "main" }], "stateMachines": [{ "id": "machine" }] }"#;
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("a/main.json", lottie.to_string().as_bytes(), true),
        ("s/machine.json", machine.to_string().as_bytes(), false),
    ]);
    let (source, notes) = import_bytes("machine.lottie", &archive).unwrap();
    assert_eq!(notes, ["text layers set in a font by name alone (no shapes of its letters in the file, nor its font file beside it)"]);
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let state = |name: &str| file.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32;
    let x = |inst: &mut Instance| {
        let mut px = vec![0u8; 200 * 200 * 4];
        inst.render(&mut Raster::default(), &mut px, 200, 200, zuri_core::geom::Mat::IDENTITY);
        (0..200).find(|x| pixel(&px, 200, *x, 100)[3] > 127).unwrap()
    };
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    // It starts in `idle`, at the start of the timeline: the square's left edge at 40.
    assert_eq!((inst.states(), x(&mut inst)), (vec![state("idle")], 40));
    // A click: `go`, from frame 20 (its left edge a third of the way on, at 73).
    // (A click elsewhere is not on the square; a press alone is no click.)
    inst.pointer(Pointer::Down, 10.0, 10.0);
    inst.pointer(Pointer::Up, 10.0, 10.0);
    inst.advance(0.0);
    inst.pointer(Pointer::Down, 50.0, 100.0);
    inst.advance(0.0);
    assert_eq!(inst.states(), [state("idle")]);
    inst.pointer(Pointer::Up, 50.0, 100.0);
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!((inst.states(), x(&mut inst)), (vec![state("go")], 73));
    // At its end it goes back.
    for _ in 0..90 {
        inst.advance(1.0 / 60.0);
    }
    assert_eq!(inst.states(), [state("idle")]);

    // The rest of what a machine says, as written: a number compared with another input, a
    // boolean, a tween with its easing, a global state, the actions of a state's leaving and
    // coming (on each way out and in), an address opened; a pointer on one layer and the
    // frame set are said.
    let machine = json!({ "initial": "a", "inputs": [{ "type": "Numeric", "name": "n", "value": 2 }, { "type": "Numeric", "name": "m", "value": 3 },
            { "type": "Boolean", "name": "on", "value": true }],
        "states": [
            { "name": "a", "type": "PlaybackState", "animation": "main", "mode": "Bounce", "loop": true, "exitActions": [{ "type": "Increment", "inputName": "n" }],
              "transitions": [{ "type": "Tweened", "toState": "b", "duration": 0.5, "easing": [0.4, 0, 0.6, 1],
                "guards": [{ "type": "Numeric", "inputName": "n", "conditionType": "GreaterThanOrEqual", "compareTo": "$m" }] }] },
            { "name": "b", "type": "PlaybackState", "animation": "main", "speed": 2, "entryActions": [{ "type": "OpenUrl", "url": "https://example.org/", "target": "_self" }],
              "transitions": [] },
            { "name": "everywhere", "type": "GlobalState",
              "transitions": [{ "type": "Transition", "toState": "a", "guards": [{ "type": "Boolean", "inputName": "on", "conditionType": "Equal", "compareTo": false }] }] }],
        "interactions": [{ "type": "PointerDown", "layerName": "square", "actions": [{ "type": "SetBoolean", "inputName": "on", "value": false }] },
            { "type": "PointerUp", "actions": [{ "type": "SetFrame", "value": 3 }] },
            { "type": "PointerExit", "layerName": "nowhere", "actions": [] },
            { "type": "PointerEnter", "layerName": "deep", "actions": [] },
            { "type": "PointerEnter", "layerName": "square 2", "actions": [] },
            { "type": "PointerDown", "layerName": "late", "actions": [] },
            { "type": "Click", "layerName": "knob", "actions": [] },
            { "type": "PointerUp", "layerName": "Button", "actions": [] }] });
    // (Listened on as well: a layer `late` that comes at frame 30, which the pointer finds only
    // while it is there (`solo` keyed, not its opacity); a group `knob`; `square 2`, the name the
    // importer would give the square's Node of its own, is no layer's (it gives another).)
    let mut lottie = lottie.clone();
    let late = with(with(layer([150.0, 150.0], json!([rect([0.0, 0.0], 10.0), fill(RED)])), "nm", json!("late")), "ip", json!(30));
    let knob = layer([150.0, 30.0], json!([{ "ty": "gr", "nm": "knob", "it": [rect([0.0, 0.0], 10.0), fill(RED), with(ks([0.0, 0.0]), "ty", json!("tr"))] }]));
    // (A matte copy of it, blue, made first, is not the one listened on.)
    let knob_matte = with(
        layer([150.0, 30.0], json!([{ "ty": "gr", "nm": "knob", "it": [rect([0.0, 0.0], 10.0), fill(BLUE), with(ks([0.0, 0.0]), "ty", json!("tr"))] }])),
        "td",
        json!(1),
    );
    let knob_cut = with(layer([150.0, 30.0], json!([rect([0.0, 0.0], 4.0), fill(GREEN)])), "tt", json!(1));
    lottie["layers"].as_array_mut().unwrap().extend([late, knob_matte, knob_cut, knob]);
    // (A precomposition `btn` that is a matte and is drawn too: its group `Button` listened on is
    // the drawn one's, not the matte's.)
    let btn = |more: Value| {
        let mut b = json!({ "ty": 0, "refId": "btn", "w": 200, "h": 200, "ip": 0, "op": 60, "st": 0, "ks": ks([0.0, 0.0]) });
        b.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        b
    };
    let button =
        layer([20.0, 180.0], json!([{ "ty": "gr", "nm": "Button", "it": [rect([0.0, 0.0], 6.0), fill(RED), with(ks([0.0, 0.0]), "ty", json!("tr"))] }]));
    lottie["assets"].as_array_mut().unwrap().push(json!({ "id": "btn", "layers": [button] }));
    let btn_cut = with(layer([20.0, 180.0], json!([rect([0.0, 0.0], 4.0), fill(GREEN)])), "tt", json!(1));
    lottie["layers"].as_array_mut().unwrap().extend([btn(json!({ "td": 1 })), btn_cut, btn(json!({}))]);
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("a/main.json", lottie.to_string().as_bytes(), true),
        ("s/machine.json", machine.to_string().as_bytes(), false),
    ]);
    let (source, notes) = import_bytes("machine.lottie", &archive).unwrap();
    assert_eq!(
        notes,
        [
            "text layers set in a font by name alone (no shapes of its letters in the file, nor its font file beside it)",
            "a state machine's actions that set the frame or the progress",
            "a state's exit actions where a global state's way leaves it",
            "pointer interactions on a layer the animation does not have (they are on the whole animation)"
        ]
    );
    let doc: Value = serde_json::from_str(&source).unwrap();
    let artboard = &doc["children"].as_array().unwrap().iter().find(|c| c["type"] == "Artboard").unwrap()["children"];
    let named = |kind: &str, name: &str| artboard.as_array().unwrap().iter().find(|c| c["type"] == kind && c["name"] == name).cloned().unwrap();
    assert_eq!(named("Animation", "machine a")["loop"], "pingpong");
    assert_eq!(named("Event", "open https://example.org/")["urlTarget"], "self");
    let machine = named("StateMachine", "machine");
    let states = &machine["children"][0]["children"];
    let a_to_b = &states[1]["children"][0];
    assert_eq!((&a_to_b["blend"], &a_to_b["interp"], &a_to_b["easeX1"]), (&json!(0.5), &json!("cubic"), &json!(0.4)));
    assert_eq!(a_to_b["children"][0], json!({ "type": "Condition", "input": "n", "op": "ge", "with": "m" }));
    assert_eq!(a_to_b["children"][1], json!({ "type": "Action", "input": "n", "action": "add", "value": 1.0 }));
    assert_eq!(a_to_b["children"][2], json!({ "type": "Emit", "emit": "open https://example.org/" }));
    assert_eq!((&states[2]["speed"], &states[3]["kind"]), (&json!(2.0), &json!("any")));
    assert_eq!(states[3]["children"][0]["children"][0], json!({ "type": "Condition", "input": "on", "op": "eq", "value": 0 }));
    assert_eq!(machine["children"][1]["children"][0], json!({ "type": "Action", "input": "on", "action": "set", "value": 0 }));
    assert_eq!(
        (&machine["children"][1]["target"], &machine["children"][3]["target"], &machine["children"][4]["target"]),
        (&json!("square"), &Value::Null, &json!("deep")),
        "on the square; `nowhere` on the whole; `deep` in its precomposition"
    );
    let targets: Vec<&Value> = (5..8).map(|n| &machine["children"][n]["target"]).collect();
    assert_eq!(targets, [&Value::Null, &json!("late"), &json!("knob")], "no `square 2`; `late`; `knob`");
    let compact = doc.to_string();
    assert!(compact.contains(r#""property":"solo","target":"late""#), "`late` comes and goes by its `solo`");
    assert_eq!(machine["children"][8]["target"], "Button");
    let mattes: Vec<String> = artboard
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| {
            let mut all = vec![];
            let mut stack = vec![c];
            while let Some(n) = stack.pop() {
                if n["opacity"] == json!(0) {
                    all.push(n.to_string());
                }
                stack.extend(n["children"].as_array().into_iter().flatten());
            }
            all
        })
        .collect();
    assert!(!mattes.is_empty() && mattes.iter().all(|m| !m.contains(r#""name":"Button""#)), "the matte's `Button` is not named");
    let knob = compact.find(r#""name":"knob""#).map(|at| &compact[at.saturating_sub(400)..at]).unwrap_or("");
    assert!(knob.contains("#ff0000") && !knob.contains("#0000ff"), "the red knob drawn, not its blue matte: {knob}");
    zuri_import::build(&source, &assets()).unwrap();

    // What names what it does not have is left out, said, and what is left builds: a way to a
    // state of a kind not taken, a guard on an input not declared, the end of a state that
    // plays backwards; one machine not listed (`s/other.json`), and one whose initial state is of
    // a kind not taken. The machine read past a byte order mark; a still Lottie with no `fr`.
    let still = json!({ "v": "5.7.0", "ip": 0, "op": 30, "w": 200, "h": 200, "layers": [layer([100.0, 100.0], json!([rect([0.0, 0.0], 20.0), fill(RED)]))] });
    let odd = json!({ "initial": "a", "inputs": [{ "type": "Event", "name": "e" }],
        "states": [{ "name": "a", "type": "PlaybackState", "animation": "main", "mode": "Reverse",
            "transitions": [{ "type": "Transition", "toState": "later", "guards": [{ "type": "Event", "inputName": "e" }] },
                { "type": "Transition", "toState": "a", "guards": [{ "type": "Event", "inputName": "nobody" }] }] },
            { "name": "later", "type": "SyncState" }],
        "interactions": [{ "type": "OnComplete", "stateName": "a", "actions": [{ "type": "Fire", "inputName": "e" }] }] });
    let gone = json!({ "initial": "x", "states": [{ "name": "x", "type": "SyncState" }] });
    // (Two more of one state's name, `idle`, made their own: an input named with a `/`, its
    // Reset to its start; a string that begins with `#`, in a guard too; one set, and a guard
    // that compares with nothing, both left out, the way of the latter too; a global state as
    // the initial one: a machine left out.)
    let twin = |extra: Value| {
        json!({ "initial": "idle", "inputs": [{ "type": "Numeric", "name": "menu/n" }, { "type": "String", "name": "tag", "value": "#home" }],
            "states": [{ "name": "idle", "type": "PlaybackState", "animation": "main",
                "transitions": [{ "type": "Transition", "toState": "idle", "guards": [{ "type": "String", "inputName": "tag", "conditionType": "Equal", "compareTo": "#away" }] },
                    { "type": "Transition", "toState": "idle", "guards": [extra] }] }],
            "interactions": [{ "type": "Click", "actions": [{ "type": "Reset", "inputName": "menu/n" }, { "type": "SetString", "inputName": "tag", "value": "x" }] }] })
    };
    let one = twin(json!({ "type": "Numeric", "inputName": "menu/n", "conditionType": "Equal" }));
    let two = twin(json!({ "type": "Numeric", "inputName": "menu/n", "conditionType": "Equal", "compareTo": 1 }));
    let global = json!({ "initial": "g", "states": [{ "name": "g", "type": "GlobalState", "transitions": [] }] });
    let manifest = br#"{ "version": "2", "animations": [{ "id": "main" }], "stateMachines": [{ "id": "odd" }, { "id": "gone" }, { "id": "one" }, { "id": "two" }, { "id": "global" }] }"#;
    let marked = [b"\xEF\xBB\xBF".as_slice(), odd.to_string().as_bytes()].concat();
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("a/main.json", still.to_string().as_bytes(), false),
        ("s/odd.json", &marked, false),
        ("s/gone.json", gone.to_string().as_bytes(), false),
        ("s/other.json", b"{}", false),
        ("s/one.json", one.to_string().as_bytes(), false),
        ("s/two.json", two.to_string().as_bytes(), false),
        ("s/global.json", global.to_string().as_bytes(), false),
    ]);
    let (source, notes) = import_bytes("machine.lottie", &archive).unwrap();
    assert_eq!(
        notes,
        [
            "a state machine whose initial state it does not have (or one that plays nothing)",
            "a state machine's actions that set a string",
            "a state machine's guards and actions on inputs it does not have",
            "a state machine's guards that compare with nothing",
            "a state machine's inputs whose names have a `/` (it is a `-`)",
            "a state machine's states other than playback and global ones",
            "a state machine's ways to a state it does not have (or one that plays nothing)",
            "a state machine's ways with a guard it cannot take (left out)",
            "state machines of the archive that its manifest does not list",
            "the end, or the laps, of a state that bounces or plays backwards",
        ]
    );
    let compact = serde_json::from_str::<Value>(&source).unwrap().to_string();
    for (said, kept) in [
        (r##""name":"idle-2""##, true),
        (r##""name":"menu-n""##, true),
        (r##""textValue":"#home""##, true),
        (r##""textValue":"#away""##, true),
        (r##"{"action":"set","input":"menu-n","type":"Action","value":0.0}"##, true),
        (r##""input":"tag","type":"Action""##, false),
        (r##""name":"global","type":"StateMachine""##, false),
    ] {
        assert_eq!(compact.contains(said), kept, "{said}");
    }
    zuri_import::build(&source, &assets()).unwrap();
}

#[test]
fn a_dot_lottie_theme_changes_the_colors_of_its_slots() {
    use lot::*;
    use zuri_core::Pointer;
    // A square whose fill is the slot `paint` (red; its own value, green, is not what shows, as
    // lottie-web's SlotManager has it), at half opacity: a theme `blue` makes it blue, `green`
    // green; a click sets the theme to `blue`. And what is said: a gradient's rule, a theme the
    // machine names and the archive does not have, a theme not listed.
    // (A second square at (30, 30), of the slot `edge`, red too, which only `blue` changes: the
    // theme after it sets it back. An input of the machine named as a slot is its own, said; a
    // rule for another animation is said.)
    let paint = json!({ "ty": "fl", "c": { "a": 0, "k": GREEN, "sid": "paint" }, "o": v(50) });
    // (And a red square 10 wide placed by the slot `spot` and faded by `fade`: at (100, 150), half,
    // as the slots have it (its own place and opacity are not); `blue` puts it at (60, 150), whole.)
    let mut spotlight = layer([0.0, 0.0], json!([rect([0.0, 0.0], 10.0), fill(RED)]));
    spotlight["ks"]["p"] = json!({ "a": 0, "k": [0, 0], "sid": "spot" });
    spotlight["ks"]["o"] = json!({ "a": 0, "k": 100, "sid": "fade" });
    let edge = json!({ "ty": "fl", "c": { "a": 0, "k": GREEN, "sid": "edge" }, "o": v(100) });
    // (And a gradient at (170, 170) of the slot `shade`: red to red in its slot (green in its own
    // stops), blue to blue in `blue`; `green` gives it three stops, which is said, and it stays.)
    let shade = json!({ "ty": "gf", "o": v(100), "s": v([-10, 0]), "e": v([10, 0]), "t": 1,
        "g": { "p": 2, "k": { "a": 0, "k": [0, 0, 1, 0, 1, 0, 1, 0], "sid": "shade" } } });
    // (And one at (170, 30) whose slot `glow` is its stops' property alone, written from its
    // end: blue at 1 first, red at 0; its count its own. A fill of a slot the file does not have,
    // `ghost`, is its own green, said.)
    let glow = json!({ "ty": "gf", "o": v(100), "s": v([-10, 0]), "e": v([10, 0]), "t": 1,
        "g": { "p": 2, "k": { "a": 0, "k": [0, 0, 1, 0, 1, 0, 1, 0], "sid": "glow" } } });
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200,
        "slots": { "paint": { "p": { "a": 0, "k": [1, 0, 0] } }, "edge": { "p": { "a": 0, "k": [1, 0, 0] } },
            "shade": { "p": { "k": { "a": 0, "k": [0, 1, 0, 0, 1, 1, 0, 0] }, "p": 2 } },
            "glow": { "p": { "a": 0, "k": [1, 0, 0, 1, 0, 1, 0, 0] } }, "shade 0": { "p": { "a": 0, "k": [0, 1, 0] } },
            "rim": { "p": { "k": { "a": 0, "k": [0, 1, 0, 0, 1, 1, 0, 0] }, "p": 2 } }, "rim 0": { "p": { "a": 0, "k": [0, 0, 1] } },
            "spot": { "p": { "a": 0, "k": [100, 150] } }, "fade": { "p": { "a": 0, "k": 50 } } },
        "layers": [layer([10.0, 190.0], json!([rect([0.0, 0.0], 2.0), { "ty": "fl", "c": { "a": 0, "k": GREEN, "sid": "rim 0" }, "o": v(100) }])),
            layer([100.0, 100.0], json!([rect([0.0, 0.0], 40.0), paint])), layer([30.0, 30.0], json!([rect([0.0, 0.0], 20.0), edge])),
            layer([170.0, 170.0], json!([rect([0.0, 0.0], 20.0), shade])), layer([170.0, 30.0], json!([rect([0.0, 0.0], 20.0), glow])),
            layer([30.0, 170.0], json!([rect([0.0, 0.0], 20.0), { "ty": "fl", "c": { "a": 0, "k": GREEN, "sid": "ghost" }, "o": v(100) }])),
            layer([100.0, 190.0], json!([rect([0.0, 0.0], 4.0), { "ty": "fl", "c": { "a": 0, "k": GREEN, "sid": "shade 0" }, "o": v(100) }])),
            layer([190.0, 190.0], json!([rect([0.0, 0.0], 2.0), { "ty": "gf", "o": v(100), "s": v([-1, 0]), "e": v([1, 0]), "t": 1,
                "g": { "p": 2, "k": { "a": 0, "k": [0, 0, 1, 0, 1, 0, 1, 0], "sid": "rim" } } }])),
            spotlight] });
    let theme = |c: [f64; 3], edged: bool| {
        let mut rules = vec![
            json!({ "id": "paint", "type": "Color", "value": c }),
            json!({ "id": "other", "type": "Gradient", "value": [] }),
            json!({ "id": "paint", "type": "Color", "value": [1, 1, 1], "animations": ["elsewhere"] }),
        ];
        rules.extend(edged.then(|| json!({ "id": "edge", "type": "Color", "value": c })));
        if edged {
            rules.push(json!({ "id": "spot", "type": "Position", "value": [60, 150] }));
            rules.push(json!({ "id": "fade", "type": "Scalar", "value": 100 }));
        } else {
            // (A color for the number `fade` is no rule of it; a keyed number is said.)
            rules.push(json!({ "id": "fade", "type": "Color", "value": [1, 0, 0] }));
            rules.push(json!({ "id": "spot", "type": "Position", "keyframes": [{ "frame": 0, "value": [0, 0] }] }));
            rules.push(json!({ "id": "paint", "type": "Scalar", "value": 3 }));
        }
        let stop = |offset: f64| json!({ "offset": offset, "color": [c[0], c[1], c[2], 1] });
        rules.push(
            json!({ "id": "shade", "type": "Gradient", "value": if edged { vec![stop(0.0), stop(1.0)] } else { vec![stop(0.0), stop(0.5), stop(1.0)] } }),
        );
        rules.extend(edged.then(|| json!({ "id": "glow", "type": "Gradient", "value": [stop(0.0), stop(1.0)] })));
        // (A rule of the slot `shade 0`, whose Property's name `shade`'s first stop has: it
        // does not change that stop.)
        rules.push(json!({ "id": "shade 0", "type": "Color", "value": [0, 0, 1] }));
        json!({ "rules": rules })
    };
    let machine = json!({ "initial": "s", "inputs": [{ "type": "Boolean", "name": "paint", "value": true }],
        "states": [{ "name": "s", "type": "PlaybackState", "animation": "main", "loop": true, "transitions": [] }],
        "interactions": [{ "type": "Click", "actions": [{ "type": "SetTheme", "value": "blue" }, { "type": "SetTheme", "value": "none" }] }] });
    // (A second machine with an input `paint` too: the same `paint-2`; a third whose own input is
    // `paint-2`: its own, `paint-2-2`.)
    let second = json!({ "initial": "t", "inputs": [{ "type": "Boolean", "name": "paint" }],
        "states": [{ "name": "t", "type": "PlaybackState", "animation": "main", "transitions": [] }] });
    let third = json!({ "initial": "u", "inputs": [{ "type": "Boolean", "name": "paint-2" }],
        "states": [{ "name": "u", "type": "PlaybackState", "animation": "main", "transitions": [] }] });
    let manifest = br#"{ "version": "2", "animations": [{ "id": "main" }], "themes": [{ "id": "blue" }, { "id": "green" }],
        "stateMachines": [{ "id": "m" }, { "id": "n" }, { "id": "o" }] }"#;
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("a/main.json", lottie.to_string().as_bytes(), false),
        ("t/blue.json", theme([0.0, 0.0, 1.0], true).to_string().as_bytes(), false),
        ("t/green.json", theme([0.0, 1.0, 0.0], false).to_string().as_bytes(), false),
        ("t/unlisted.json", b"{}", false),
        ("s/m.json", machine.to_string().as_bytes(), false),
        ("s/n.json", second.to_string().as_bytes(), false),
        ("s/o.json", third.to_string().as_bytes(), false),
    ]);
    let (source, notes) = import_bytes("themed.lottie", &archive).unwrap();
    assert_eq!(
        notes,
        [
            "a property of a slot the file does not have (it is its own)",
            "slots whose Properties' names meet (one of them is not a Property)",
            "a state machine's actions that set a theme the archive does not have",
            "a state machine's inputs of a name the animation's view model has (made their own: `-2`)",
            "a theme's gradients of another number of stops than their slot's, keyed, or written as expressions",
            "a theme's numbers and places for slots that are not Properties (or of other numbers)",
            "a theme's rules for another animation of the archive",
            "a theme's rules other than colors, gradients, numbers and places, or keyed or written as expressions",
            "themes of the archive that its manifest does not list",
        ]
    );
    assert!(source.contains(r#""name": "paint-2""#) && !source.contains(r#""name": "paint-3""#), "the input made its own, once");
    assert!(source.contains(r#""name": "paint-2-2""#), "another's own `paint-2` its own");
    // (Slots whose Properties' names meet, either way round: `shade` before `shade 0`, `rim 0`
    // before `rim`: the second not bound.)
    assert!(!source.contains(r#""name": "rim 0 at""#), "`rim`'s stops not bound");
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    let seen = |inst: &mut Instance| {
        inst.advance(1.0 / 30.0);
        let mut px = vec![0u8; 200 * 200 * 4];
        inst.render(&mut Raster::default(), &mut px, 200, 200, zuri_core::geom::Mat::IDENTITY);
        raster::unpremultiply(&mut px);
        (pixel(&px, 200, 100, 100), pixel(&px, 200, 30, 30), pixel(&px, 200, 170, 170))
    };
    let (red, half) = ([255, 0, 0, 255], |c: [u8; 4]| [c[0], c[1], c[2], 128]);
    let (blue, green) = ([0, 0, 255, 255], [0, 255, 0, 255]);
    let ends = |inst: &mut Instance| {
        let mut px = vec![0u8; 200 * 200 * 4];
        inst.render(&mut Raster::default(), &mut px, 200, 200, zuri_core::geom::Mat::IDENTITY);
        raster::unpremultiply(&mut px);
        (pixel(&px, 200, 162, 30), pixel(&px, 200, 178, 30), pixel(&px, 200, 30, 170))
    };
    assert_eq!(seen(&mut inst), (half(red), red, red), "the slots' red, the paint at half");
    let spot = |inst: &mut Instance| {
        let mut px = vec![0u8; 200 * 200 * 4];
        inst.render(&mut Raster::default(), &mut px, 200, 200, zuri_core::geom::Mat::IDENTITY);
        (pixel(&px, 200, 100, 150)[3], pixel(&px, 200, 60, 150)[3])
    };
    assert_eq!(spot(&mut inst), (128, 0), "the slots' place and opacity");
    let (left, right, ghost) = ends(&mut inst);
    assert!(
        left[0] > 200 && left[2] < 55 && right[2] > 200 && right[0] < 55 && ghost == green,
        "`glow` red to blue, `ghost` its own: {left:?} {right:?} {ghost:?}"
    );
    assert!(inst.set_number("theme", 1.0));
    assert_eq!(seen(&mut inst), (half(blue), blue, blue), "the theme `blue`");
    assert_eq!(ends(&mut inst).0, blue, "`glow` blue in `blue`");
    assert_eq!(spot(&mut inst), (0, 255), "`spot` and `fade` in `blue`");
    assert!(inst.set_number("theme", 2.0));
    assert_eq!(seen(&mut inst), (half(green), red, red), "the theme `green`: `edge` and `shade` as they were");
    inst.pointer(Pointer::Down, 100.0, 100.0);
    inst.pointer(Pointer::Up, 100.0, 100.0);
    seen(&mut inst);
    assert_eq!(seen(&mut inst), (half(blue), blue, blue), "a click's `blue`");
    assert!(inst.set_number("theme", 0.0));
    assert_eq!(seen(&mut inst), (half(red), red, red), "back to the slots as they are");

    // (A rectangle whose own roundness is a slot's 0 under corners rounded from outside: the
    // corners', not bound back to nothing.)
    // (And a round gradient whose end is the slot `reach`, 30 from its start: its radius the
    // slot's, as every reading of a property of a slot is.)
    let rounded = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200,
        "slots": { "round": { "p": { "a": 0, "k": 0 } }, "reach": { "p": { "a": 0, "k": [30, 0] } }, "here": { "p": { "a": 0, "k": [0, 0] } },
            "big": { "p": keyed((0.0, json!([20])), (30.0, json!([40])), None) } },
        "assets": [{ "id": "inner", "layers": [layer([100.0, 100.0], json!([rect([0.0, 0.0], 10.0), fill(RED)]))] }],
        "layers": [layer([100.0, 100.0], json!([{ "ty": "rc", "p": v([0, 0]), "s": v([40, 40]), "r": { "a": 0, "k": 0, "sid": "round" } },
            { "ty": "rd", "r": v(10) }, fill(RED)])),
            layer([50.0, 50.0], json!([rect([0.0, 0.0], 20.0), { "ty": "gf", "o": v(100), "t": 2, "s": v([0, 0]), "e": { "a": 0, "k": [10, 0], "sid": "reach" },
                "g": { "p": 2, "k": v([0, 1, 0, 0, 1, 0, 0, 1]) } }])),
            { "ty": 0, "refId": "inner", "w": 200, "h": 200, "ip": 0, "op": 60, "st": 0,
                "ks": { "p": { "a": 0, "k": [0, 0], "sid": "here" }, "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(100) } },
            layer([150.0, 50.0], json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": { "a": 0, "k": 20, "sid": "big" }, "ir": v(8), "r": v(0) },
                { "ty": "rd", "r": v(2) }, fill(RED)]))] });
    let (source, _) = import_bytes("rounded.json", rounded.to_string().as_bytes()).unwrap();
    let compact = serde_json::from_str::<Value>(&source).unwrap().to_string();
    assert!(compact.contains(r#""radius":10.0"#) && !compact.contains(r#""property":"radius""#), "{compact}");
    assert!(compact.contains(r#""radius":30.0"#), "the gradient's reach the slot's");
    // (A precomposition placed by a slot keeps its box: a theme can move it. A star whose
    // radius is a slot that is keyed stays a Star (a theme could change it), its size keyed.)
    assert!(compact.contains(r#""type":"Clip""#), "its box");
    assert!(compact.contains(r#""type":"Star""#) && compact.contains(r#""property":"width""#), "keyed");

    // Themes and no state machine: the machine made for them plays the timeline too (a square
    // that moves from x 50 to 150).
    let mut moving = layer([50.0, 100.0], json!([rect([0.0, 0.0], 20.0), paint]));
    moving["ks"]["p"] = keyed((0.0, json!([50, 100])), (60.0, json!([150, 100])), None);
    let lottie =
        json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "slots": { "paint": { "p": { "a": 0, "k": [1, 0, 0] } } }, "layers": [moving] });
    let manifest = br#"{ "version": "2", "animations": [{ "id": "main" }], "themes": [{ "id": "blue" }] }"#;
    let archive = zip(&[
        ("manifest.json", manifest, false),
        ("a/main.json", lottie.to_string().as_bytes(), false),
        ("t/blue.json", json!({ "rules": [{ "id": "paint", "type": "Color", "value": [0, 0, 1] }] }).to_string().as_bytes(), false),
    ]);
    let file = File::load(&zuri_import::build(&import_bytes("themed.lottie", &archive).unwrap().0, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    let x = |inst: &mut Instance| {
        let mut px = vec![0u8; 200 * 200 * 4];
        inst.render(&mut Raster::default(), &mut px, 200, 200, zuri_core::geom::Mat::IDENTITY);
        (0..200).find(|x| pixel(&px, 200, *x, 100)[3] > 0).unwrap()
    };
    inst.advance(0.0);
    let before = x(&mut inst);
    inst.advance(1.0);
    assert!(inst.states().len() == 2 && x(&mut inst) > before + 30, "the timeline plays");
}

#[test]
fn a_lottie_text_layer_draws_the_shapes_of_its_letters() {
    use lot::*;
    // A font whose letters the file has, at a size of 100: an I, a bar 20 wide and 70 tall
    // over its baseline, 40 on; an O, a square 70 with a hole 30 (wound the other way), 80 on;
    // a space, 30 on. The text at 50: half of that.
    let glyph = |ch: &str, w: f64, paths: Vec<Value>| {
        let it: Vec<Value> = paths.into_iter().map(|p| json!({ "ty": "sh", "ks": { "a": 0, "k": p } })).collect();
        json!({ "ch": ch, "style": "Regular", "fFamily": "Fam", "w": w, "data": { "shapes": [{ "ty": "gr", "it": it }] } })
    };
    let chars = json!([
        glyph("I", 40.0, vec![corners(&[[5.0, -70.0], [25.0, -70.0], [25.0, 0.0], [5.0, 0.0]])]),
        glyph(
            "O",
            80.0,
            vec![corners(&[[5.0, -70.0], [75.0, -70.0], [75.0, 0.0], [5.0, 0.0]]), corners(&[[25.0, -50.0], [25.0, -20.0], [55.0, -20.0], [55.0, -50.0]])]
        ),
        glyph(" ", 30.0, vec![]),
    ]);
    let layer_of = |at: [f64; 2], doc: Value| {
        let mut d = json!({ "t": "IO I", "s": 50, "f": "F", "fc": [1, 0, 0], "j": 0, "tr": 0, "lh": 60 });
        d.as_object_mut().unwrap().extend(doc.as_object().unwrap().clone());
        json!({ "ty": 5, "ip": 0, "op": 60, "st": 0, "ks": ks(at), "t": { "d": { "k": [{ "s": d, "t": 0 }] } } })
    };
    let run = |layers: &[Value], chars: &Value| {
        let fonts = json!({ "list": [{ "fName": "F", "fFamily": "Fam", "fStyle": "Regular", "ascent": 70 }] });
        let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "chars": chars, "layers": layers });
        let (source, notes) = import_bytes("text.json", lottie.to_string().as_bytes()).unwrap();
        (render(&source, 200, 200, 0.0), notes)
    };
    let text = |at: [f64; 2], doc: Value, chars: &Value| run(&[layer_of(at, doc)], chars);
    // The text a matte of the layers under it.
    let text_over = |at: [f64; 2], doc: Value, under: &[Value]| run(&[&[with(layer_of(at, doc), "td", json!(1))][..], under].concat(), &chars);
    let red = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y) == [255, 0, 0, 255];
    let none = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y)[3] == 0;
    // From its baseline at (20, 100): the I, the O and its hole, the space, the second I.
    let (px, notes) = text([20.0, 100.0], json!({}), &chars);
    assert!(red(&px, 27, 80) && red(&px, 45, 80) && none(&px, 60, 82) && none(&px, 88, 80) && red(&px, 100, 80) && none(&px, 27, 104), "{notes:?}");
    assert!(notes.is_empty(), "{notes:?}");
    // Centred, and to the right, about where it starts: the line is 95 wide.
    let (px, _) = text([100.0, 100.0], json!({ "j": 2 }), &chars);
    assert!(red(&px, 60, 80) && none(&px, 110, 80) && red(&px, 135, 80));
    let (px, _) = text([100.0, 100.0], json!({ "j": 1 }), &chars);
    assert!(red(&px, 12, 80) && none(&px, 70, 80) && none(&px, 110, 80));
    // A second line, its height (and 1) lower.
    let (px, _) = text([20.0, 60.0], json!({ "t": "I\rI" }), &chars);
    assert!(red(&px, 27, 40) && red(&px, 27, 100) && none(&px, 45, 100));
    // In a box 50 wide at (20, 20): broken at its spaces, the first baseline its ascent (35) down.
    let (px, _) = text([20.0, 20.0], json!({ "t": "I I I", "sz": [50, 200], "ps": [0, 0] }), &chars);
    assert!(red(&px, 27, 40) && none(&px, 45, 40) && red(&px, 27, 100) && red(&px, 27, 160));
    // (A box with no place is broken all the same, and set from its start: the I, then the O
    // a line lower; nothing after the I.)
    for ps in [json!([]), Value::Null] {
        let (px, _) = text([20.0, 100.0], json!({ "sz": [50, 200], "ps": ps }), &chars);
        assert!(red(&px, 27, 80) && red(&px, 27, 140) && none(&px, 45, 80) && none(&px, 100, 80));
    }
    // Its stroke over its fill.
    let (px, _) = text([20.0, 100.0], json!({ "sc": [0, 0, 1], "sw": 4 }), &chars);
    assert!(pixel(&px, 200, 22, 80) == [0, 0, 255, 255] && red(&px, 27, 80));
    // A letter it has no shape of takes no room, said; and with no shapes of letters at all,
    // a font by name alone, the layer is left out, said.
    let (px, notes) = text([20.0, 100.0], json!({ "t": "XI" }), &chars);
    assert!(red(&px, 27, 80) && notes.len() == 1, "{notes:?}");
    let (px, notes) = text([20.0, 100.0], json!({}), &Value::Null);
    assert!(
        none(&px, 27, 80) && notes == ["text layers set in a font by name alone (no shapes of its letters in the file, nor its font file beside it)"],
        "{notes:?}"
    );
    // Animators: a typewriter (opacity 0 over a range whose start goes from 0 % to 100 % in
    // frames 0 to 30, by letters: at 0 all hidden, at 15 the first half shown (the I and the O
    // of "IO I"), at 30 all shown); one that moves every letter 20 up, blue. One of the hue,
    // saturation and brightness alone is said, and the text one Shape as it was.
    let animate = |animators: Value| {
        let mut l = layer_of([20.0, 100.0], json!({}));
        l["t"]["a"] = animators;
        let fonts = json!({ "list": [{ "fName": "F", "fFamily": "Fam", "fStyle": "Regular", "ascent": 70 }] });
        let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "chars": chars, "layers": [l] });
        import_bytes("text.json", lottie.to_string().as_bytes()).unwrap()
    };
    let typewriter_keys = || {
        json!([{ "s": { "t": 0, "s": keyed((0.0, json!([0])), (30.0, json!([100])), None), "e": v(100), "o": v(0), "r": 1, "b": 1, "sh": 1, "a": v(100) },
            "a": { "o": v(0) } }])
    };
    let typewriter = typewriter_keys();
    let (source, notes) = animate(typewriter);
    let seen = |source: &str, seconds: f32| {
        let px = render(source, 200, 200, seconds);
        [red(&px, 27, 80), red(&px, 45, 80), red(&px, 100, 80)]
    };
    assert_eq!((seen(&source, 0.0), seen(&source, 0.5), seen(&source, 1.0), notes.len()), ([false; 3], [true, true, false], [true; 3], 0), "{notes:?}");
    // (The same with the layer there for ten million frames: those the timeline shows are taken.)
    let mut long = layer_of([20.0, 100.0], json!({}));
    long["op"] = json!(1e7);
    long["t"]["a"] = typewriter_keys();
    let (source, notes) = {
        let fonts = json!({ "list": [{ "fName": "F", "fFamily": "Fam", "fStyle": "Regular", "ascent": 70 }] });
        let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "chars": chars, "layers": [long] });
        import_bytes("text.json", lottie.to_string().as_bytes()).unwrap()
    };
    assert_eq!((seen(&source, 0.5), notes.len()), ([true, true, false], 0), "{notes:?}");
    let moved = json!([{ "s": { "t": 0, "s": v(0), "e": v(100), "o": v(0), "r": 1, "b": 1, "sh": 1, "a": v(100) },
        "a": { "p": v([0, -20]), "fc": v([0, 0, 1]) } }]);
    let (source, _) = animate(moved);
    let px = render(&source, 200, 200, 0.0);
    assert!(pixel(&px, 200, 27, 60) == [0, 0, 255, 255] && none(&px, 27, 95), "20 up, blue");
    // (A range that ends half way through a letter takes half of it: the last I of four at
    // 87.5 %, half seen, the rest hidden.)
    let half = json!([{ "s": { "t": 0, "s": v(0), "e": v(87.5), "o": v(0), "r": 1, "b": 1, "sh": 1, "a": v(100) }, "a": { "o": v(0) } }]);
    let (source, notes) = animate(half);
    assert!(notes.is_empty(), "{notes:?}");
    let px = render(&source, 200, 200, 0.0);
    assert!(none(&px, 27, 80) && (120..=136).contains(&pixel(&px, 200, 100, 80)[3]), "{:?}", pixel(&px, 200, 100, 80));
    // (An animator of an expression selector is left out, said: the letters stay. One of a
    // fill's opacity alone (`fo`) is said (a blur of nothing, `bl` 0, is at rest). An old file's 0 to 255 colors mix as its own 0 to 1:
    // the last I half way to blue is purple; an opacity of 50 at half a share is lottie-web's
    // 0.625; an anchor point grouping off the baseline is said.)
    let (source, notes) = animate(json!([{ "s": { "t": 1, "xe": v(0) }, "a": { "p": v([0, -50]) } }]));
    assert!(red(&render(&source, 200, 200, 0.0), 27, 80) && notes == ["text animators by an expression selector"], "{notes:?}");
    let (_, notes) = animate(json!([{ "s": { "t": 0, "s": v(0), "e": v(100), "r": 1, "b": 1, "sh": 1, "a": v(100) }, "a": { "fo": v(0), "bl": v(0) } }]));
    assert_eq!(notes, ["text animators' anchor, skew, 3D turns, stroke, or the like"]);
    let partial = |props: Value| json!([{ "s": { "t": 0, "s": v(0), "e": v(87.5), "o": v(0), "r": 1, "b": 1, "sh": 1, "a": v(100) }, "a": props }]);
    let (source, _) = animate(partial(json!({ "fc": v([0, 0, 255]) })));
    let purple = pixel(&render(&source, 200, 200, 0.0), 200, 100, 80);
    assert!(purple[0].abs_diff(128) < 4 && purple[1] < 4 && purple[2].abs_diff(128) < 4, "{purple:?}");
    let (source, _) = animate(partial(json!({ "o": v(50) })));
    assert!(pixel(&render(&source, 200, 200, 0.0), 200, 100, 80)[3].abs_diff(159) <= 2, "lottie-web's 0.625");
    // (What an animator does not have it leaves: one that moves alone leaves a letter it takes
    // half of whole (the last I 10 up, opaque); a color, then one that moves, leaves the color.
    // A selector's value of no number is its rest; a text of nothing over a billion frames, and
    // an old file's color keyed from black to white over 300 frames: dark at the first.)
    let (source, _) = animate(partial(json!({ "p": v([0, -20]) })));
    assert_eq!(pixel(&render(&source, 200, 200, 0.0), 200, 100, 60)[3], 255, "opaque");
    let whole = |props: Value| json!({ "s": { "t": 0, "s": v(0), "e": v(100), "o": v(0), "r": 1, "b": 1, "sh": 1, "a": v(100) }, "a": props });
    let (source, _) = animate(json!([whole(json!({ "fc": v([0, 0, 1]) })), whole(json!({ "p": v([0, 0]), "r": v(0.001) }))]));
    assert_eq!(pixel(&render(&source, 200, 200, 0.0), 200, 27, 80), [0, 0, 255, 255], "blue stays");
    let (_, _) = animate(json!([{ "s": { "t": 0, "s": { "a": 0 }, "e": { "a": 0, "k": [] }, "r": 1, "b": 1, "sh": 1, "a": v(100) }, "a": { "o": v(0) } }]));
    let mut nothing = layer_of([20.0, 100.0], json!({ "t": "\r" }));
    nothing["op"] = json!(1e9);
    nothing["t"]["a"] = typewriter_keys();
    let started = std::time::Instant::now();
    run(&[nothing], &chars);
    assert!(started.elapsed().as_secs() < 10, "no frames sampled for no letters");
    let (source, _) = animate(json!([whole(json!({ "fc": keyed((0.0, json!([0, 0, 0])), (300.0, json!([255, 255, 255])), None) }))]));
    assert!(pixel(&render(&source, 200, 200, 1.0 / 30.0), 200, 27, 80)[0] < 20, "dark");
    let mut l = layer_of([20.0, 100.0], json!({}));
    l["t"]["a"] = partial(json!({ "o": v(0) }));
    l["t"]["m"] = json!({ "g": 1, "a": v([0, -50]) });
    assert_eq!(
        run(&[l], &chars).1,
        ["text animators grouped by words, lines or all, or turned about another point (by letters, about each one's middle on its baseline)"]
    );
    // Hue, saturation and brightness, as lottie-web's: red turned 120 degrees is green, at half
    // its brightness dark green.
    let (source, notes) = animate(json!([whole(json!({ "fh": v(120), "fb": v(-50) }))]));
    let green = pixel(&render(&source, 200, 200, 0.0), 200, 27, 80);
    assert!(green[0] < 4 && green[1].abs_diff(128) < 4 && green[2] < 4 && notes.is_empty(), "{green:?} {notes:?}");
    // (In a file of LottieFiles' Creator, whose 100 is none, a saturation and brightness of 100
    // leave black text black, unsaid; another is left out, said.)
    let creator = |fb: f64| {
        let mut l = layer_of([20.0, 100.0], json!({ "fc": [0, 0, 0] }));
        l["t"]["a"] = json!([whole(json!({ "fs": v(100), "fb": v(fb) }))]);
        let fonts = json!({ "list": [{ "fName": "F", "fFamily": "Fam", "fStyle": "Regular", "ascent": 70 }] });
        let lottie = json!({ "v": "5.7.0", "meta": { "g": "@lottiefiles/creator@1.94.0" }, "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "chars": chars, "layers": [l] });
        let (source, notes) = import_bytes("text.json", lottie.to_string().as_bytes()).unwrap();
        (pixel(&render(&source, 200, 200, 0.0), 200, 27, 80), notes)
    };
    assert_eq!(creator(100.0), ([0, 0, 0, 255], vec![]));
    assert_eq!(creator(50.0).1, ["text animators' saturation and brightness in a file of LottieFiles' Creator (left out: it writes 100 for none)"]);
    // Tracking: 20 more after each letter but the first of its line (the O 20 on, the last I 60).
    let (source, notes) = animate(json!([whole(json!({ "t": v(20) }))]));
    let px = render(&source, 200, 200, 0.0);
    assert!(red(&px, 27, 80) && none(&px, 100, 80) && red(&px, 160, 80) && notes.is_empty(), "{notes:?}");
    // Text on a path: down a mask's line from (100, 20), each letter turned to it, as lottie-web
    // lays it: the I's bar across at 25, the O with its hole about 60, the last I's bar at 100.
    let mut on = layer_of([0.0, 0.0], json!({}));
    on["masksProperties"] =
        json!([{ "mode": "n", "pt": v(json!({ "c": false, "v": [[100, 20], [100, 180]], "i": [[0, 0], [0, 0]], "o": [[0, 0], [0, 0]] })) }]);
    on["t"]["p"] = json!({ "m": 0, "f": v(0), "p": v(1) });
    let (px, notes) = run(std::slice::from_ref(&on), &chars);
    assert!(red(&px, 117, 25) && red(&px, 130, 45) && none(&px, 117, 60) && red(&px, 117, 100) && none(&px, 27, 80) && notes.is_empty(), "{notes:?}");
    // (A second line starts again, its height and 1 (61) across: its I's bar at x 39 to 74.)
    on["t"]["d"]["k"][0]["s"]["t"] = json!("I\rI");
    let (px, _) = run(std::slice::from_ref(&on), &chars);
    assert!(red(&px, 117, 25) && red(&px, 56, 25) && none(&px, 117, 60));
    // (Not turned with it, a line further on is lower, not across: the second I at y 56 to 91.)
    on["t"]["p"]["p"] = v(0);
    let (px, _) = run(std::slice::from_ref(&on), &chars);
    assert!(red(&px, 97, 20) && red(&px, 97, 70) && none(&px, 56, 25));
    // (A margin of no number is none; one of 1.234e23 round a closed path, which no turn skipped lands on, ends.)
    on["t"]["p"]["f"] = json!({ "a": 0 });
    assert!(red(&run(std::slice::from_ref(&on), &chars).0, 97, 20));
    on["t"]["p"]["f"] = v(1.234e23);
    on["masksProperties"][0]["pt"]["k"]["c"] = json!(true);
    run(std::slice::from_ref(&on), &chars);
    // (One of no mask is laid as it would be, said.)
    on["t"]["p"]["m"] = json!(3);
    on["ks"] = ks([20.0, 100.0]);
    let (px, notes) = run(&[on], &chars);
    assert!(red(&px, 27, 80) && notes == ["text on a path that has no length, or that is not a mask's"], "{notes:?}");
    // A font by name with its file beside (no `chars`): its letters' own outlines, each on by its
    // advance. "HI" in Outfit at 150 from (20, 180): the middles of the H's left stem and of the
    // I's (the H's stem as wide as the I, both by their bounding boxes).
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    std::fs::write(scratch().join("Outfit.ttf"), &font).unwrap();
    let face = ttf_parser::Face::parse(&font, 0).unwrap();
    let k = 150.0 / f64::from(face.units_per_em());
    let [h, i] = ['H', 'I'].map(|c| face.glyph_index(c).unwrap());
    let stem = face.glyph_bounding_box(i).unwrap();
    let middle = |from: f64| ((from + f64::from(stem.x_min + stem.x_max) / 2.0 * k) as u32, (180.0 - f64::from(stem.y_max) / 2.0 * k) as u32);
    let ((hx, y), (ix, _)) = (middle(20.0), middle(20.0 + f64::from(face.glyph_hor_advance(h).unwrap()) * k));
    let outfit = layer_of([20.0, 180.0], json!({ "t": "HI", "f": "Outfit", "s": 150 }));
    let fonts = json!({ "list": [{ "fName": "Outfit", "fFamily": "Outfit", "fStyle": "Regular", "ascent": 70 }] });
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "layers": [outfit] });
    let (source, notes) = import_bytes("outfit.json", lottie.to_string().as_bytes()).unwrap();
    let px = render(&source, 200, 200, 0.0);
    assert!(red(&px, hx, y) && red(&px, ix, y) && none(&px, ix - 8, y) && none(&px, hx, 184) && notes.is_empty(), "{notes:?}");
    // (Its curves as the font's own, at the weight its style says (Regular: 400, of Outfit's
    // axis): an O at 150, imported and as a Zuri Text in the same font, set over each other by
    // where they draw, differs at no more than the edges.)
    let drawn = |px: &[u8]| {
        let at: Vec<(u32, u32)> = (0..200 * 200).filter(|n| px[*n as usize * 4 + 3] > 127).map(|n| (n % 200, n / 200)).collect();
        (at.iter().map(|p| p.0).min().unwrap(), at.iter().map(|p| p.1).min().unwrap(), at)
    };
    let o = layer_of([20.0, 180.0], json!({ "t": "O", "f": "Outfit", "s": 150 }));
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "layers": [o] });
    let ours = render(&import_bytes("outfit.json", lottie.to_string().as_bytes()).unwrap().0, 200, 200, 0.0);
    // (And with its font there, a text of nothing as a matte is a mask of nothing, unsaid.)
    let blue = json!({ "ty": 1, "sw": 200, "sh": 200, "sc": "#0000ff", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]), "tt": 1 });
    let empty = with(layer_of([20.0, 180.0], json!({ "t": "", "f": "Outfit" })), "td", json!(1));
    let lottie = json!({ "v": "5.7.0", "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "fonts": fonts, "layers": [empty, blue] });
    let (source, notes) = import_bytes("outfit.json", lottie.to_string().as_bytes()).unwrap();
    assert!(none(&render(&source, 200, 200, 0.0), 100, 100) && notes.is_empty(), "{notes:?}");
    std::fs::remove_file(scratch().join("Outfit.ttf")).unwrap();
    let zuri = json!({ "zuri": 1, "children": [{ "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf" }, { "type": "Artboard", "name": "o", "width": 200, "height": 200,
        "children": [{ "type": "Text", "asset": "Outfit", "size": 150, "text": "O", "x": 20, "y": 20, "children": [{ "type": "Fill", "color": "#ff0000" }] }] }] });
    let theirs = render(&zuri.to_string(), 200, 200, 0.0);
    let ((ox, oy, ours), (tx, ty, theirs)) = (drawn(&ours), drawn(&theirs));
    let theirs: std::collections::HashSet<(u32, u32)> = theirs.into_iter().map(|(x, y)| (x - tx + ox, y - ty + oy)).collect();
    let apart = ours.iter().filter(|p| !theirs.contains(p)).count() + theirs.iter().filter(|p| !ours.contains(p)).count();
    assert!(apart * 100 <= ours.len(), "{apart} of {} pixels apart", ours.len());
    // Text is a matte: a blue solid shows in its letters (in the O, not in its hole) and not between them.
    let blue = json!({ "ty": 1, "sw": 200, "sh": 200, "sc": "#0000ff", "ip": 0, "op": 60, "ks": ks([0.0, 0.0]), "tt": 1 });
    let (px, notes) = text_over([20.0, 100.0], json!({}), std::slice::from_ref(&blue));
    let is_blue = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y) == [0, 0, 255, 255];
    assert!(is_blue(&px, 27, 80) && is_blue(&px, 45, 80) && none(&px, 60, 82) && none(&px, 88, 80) && is_blue(&px, 100, 80) && notes.is_empty(), "{notes:?}");
    // (A text that draws nothing is a mask of nothing, as lottie-web's: in it nothing shows,
    // outside it all.)
    let (px, notes) = text_over([20.0, 100.0], json!({ "t": " " }), std::slice::from_ref(&blue));
    assert!(none(&px, 27, 80) && none(&px, 150, 150) && notes.is_empty(), "{notes:?}");
    let (px, notes) = text_over([20.0, 100.0], json!({ "t": " " }), &[with(blue.clone(), "tt", json!(2))]);
    assert!(is_blue(&px, 27, 80) && is_blue(&px, 150, 150) && notes.is_empty(), "{notes:?}");
    // (One whose letters were all left out, here a keyed shape of the I, is no matte: what it
    // would cut is drawn whole, said.)
    let mut keyed = chars.clone();
    keyed[0]["data"]["shapes"][0]["it"][0]["ks"]["a"] = json!(1);
    let (px, notes) = run(&[with(layer_of([20.0, 100.0], json!({ "t": "I" })), "td", json!(1)), blue.clone()], &keyed);
    assert!(is_blue(&px, 27, 80) && is_blue(&px, 150, 150) && notes.iter().any(|n| n.starts_with("track mattes of layers that draw nothing")), "{notes:?}");
    // Said: a text of an expression; a letter drawn as a composition; more than 10000 letters.
    let mut expressed = layer_of([20.0, 100.0], json!({}));
    expressed["t"]["d"]["x"] = json!("time");
    assert_eq!(run(&[expressed], &chars).1, ["expressions (the keys under them are kept)"]);
    let mut composed = chars.clone();
    composed[0]["t"] = json!(1);
    assert_eq!(text([20.0, 100.0], json!({}), &composed).1, ["letters drawn as compositions (left out)"]);
    // (Of a letter it has no shape of, so that nothing is drawn.)
    assert!(text([20.0, 100.0], json!({ "t": "X".repeat(10_001) }), &chars).1.contains(&"a text's letters beyond 10000 (cut short)".to_string()));
}

#[test]
fn a_lottie_animation_keeps_its_masks_mattes_and_time() {
    use lot::*;
    let is = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y).map(|c| (c > 127) as u8);
    let (red, none) = ([1, 0, 0, 1], [0, 0, 0, 0]);
    // A square with corners at two of its own, gone round one way or the other.
    let boxed = |a: f64, b: f64, turned: bool| {
        let mut points = vec![[a, a], [b, a], [b, b], [a, b]];
        if turned {
            points.reverse();
        }
        corners(&points)
    };
    let mask = |mode: &str, path: Value| json!({ "mode": mode, "inv": false, "pt": v(path), "o": v(100), "x": v(0) });
    let solid =
        |color: &str, masks: Value| json!({ "ty": 1, "sw": 200, "sh": 200, "sc": color, "ip": 0, "op": 60, "ks": ks([0.0, 0.0]), "masksProperties": masks });
    // What a red solid cut by `masks` shows at (30, 30), (80, 80) and (120, 120), at a frame.
    let cut = |masks: Value, frame: f32| {
        let (source, notes) = imported("masks.json", json!([]), json!([solid("#ff0000", masks)]));
        let px = render(&source, 200, 200, frame / 30.0);
        ([is(&px, 30, 30), is(&px, 80, 80), is(&px, 120, 120)], notes)
    };
    let (small, large, middle) = (boxed(20.0, 100.0, false), boxed(60.0, 140.0, false), boxed(60.0, 100.0, false));
    assert_eq!(cut(json!([mask("a", small.clone())]), 0.0).0, [red, red, none], "it shows in its mask");
    // Two that add are both there, whichever way each goes round (the one way the second would cut a hole in the first).
    assert_eq!(cut(json!([mask("a", small.clone()), mask("a", boxed(60.0, 140.0, true))]), 0.0).0, [red, red, red]);
    assert_eq!(cut(json!([mask("a", boxed(20.0, 140.0, false)), mask("s", middle.clone())]), 0.0).0, [red, none, red], "one that subtracts cuts a hole");
    assert_eq!(cut(json!([mask("a", small.clone()), mask("f", large.clone())]), 0.0).0, [red, none, red], "a difference is where one is and not both");
    assert_eq!(cut(json!([mask("a", small.clone()), mask("i", large.clone())]), 0.0).0, [none, red, none], "one that intersects keeps what is in both");
    assert_eq!(cut(json!([with(mask("a", middle.clone()), "inv", json!(true))]), 0.0).0, [red, none, red], "an inverted one is all but itself");
    assert_eq!(cut(json!([mask("n", small.clone())]), 0.0).0, [red, red, red], "one that is off does nothing");
    assert_eq!(cut(json!([{ "mode": "a" }]), 0.0).0, [red, red, red], "nor does one with no path");
    // A mask that is keyed grows: from the corner to nearly all.
    let grows = json!([{ "mode": "a", "pt": keyed((0.0, json!([boxed(20.0, 40.0, false)])), (40.0, json!([boxed(20.0, 180.0, false)])), None), "o": v(100) }]);
    assert_eq!([cut(grows.clone(), 0.0).0, cut(grows.clone(), 40.0).0], [[red, none, none], [red, red, red]]);
    assert_eq!(cut(json!([with(mask("a", small.clone()), "o", v(50))]), 0.0).1, ["a mask's opacity, feather and expansion"]);
    // Masks whose order matters (one that adds after one that subtracts or intersects, or one
    // inverted that adds beside one that adds) are one outline made in their order, as After
    // Effects makes it; the first that subtracts or intersects does so from all of the layer.
    let inverted = |path: &Value| with(mask("a", path.clone()), "inv", json!(true));
    let exact = |masks: Value| {
        let (drawn, notes) = cut(masks, 0.0);
        assert!(notes.is_empty(), "{notes:?}");
        drawn
    };
    assert_eq!(exact(json!([mask("a", large.clone()), mask("s", middle.clone()), mask("a", small.clone())])), [red, red, red], "an add after a subtract");
    assert_eq!(exact(json!([mask("i", large.clone()), mask("a", small.clone())])), [red, red, red], "an add after an intersect");
    assert_eq!(exact(json!([mask("a", small.clone()), inverted(&middle)])), [red, red, red], "an inverted add beside an add");
    assert_eq!(exact(json!([mask("s", small.clone()), inverted(&middle)])), [red, none, red], "an inverted add after a subtract");
    assert_eq!(exact(json!([inverted(&small), inverted(&middle)])), [red, none, red], "an inverted add after an inverted add");
    // (Keyed, at each frame: all but the middle, and the growing one, which covers the middle
    // at the end.)
    let keyed_order = json!([mask("s", middle.clone()), grows[0].clone()]);
    assert_eq!([cut(keyed_order.clone(), 0.0), cut(keyed_order, 40.0)], [([red, none, red], vec![]), ([red, red, red], vec![])]);

    // A matte: a white solid with a mask, 50 along, is not drawn, and the red solid under it shows where it would be.
    let matted = |layers: Value| {
        let (source, notes) = imported("matte.json", json!([]), layers);
        let px = render(&source, 200, 200, 0.0);
        ([is(&px, 30, 60), is(&px, 100, 60), is(&px, 100, 150)], notes.len())
    };
    let whole = |tt: i32| with(solid("#ff0000", json!([])), "tt", json!(tt));
    let matte = |more: Value| {
        let mut matte = with(with(solid("#ffffff", json!([mask("a", small.clone())])), "td", json!(1)), "ks", ks([50.0, 0.0]));
        matte.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        matte
    };
    assert_eq!(matted(json!([matte(json!({})), whole(1)])), ([none, red, none], 0));
    // (Outside a matte with a mask of its own: all but what it draws, its mask too: a Clip by
    // what it draws, inverted.)
    assert_eq!(matted(json!([matte(json!({})), whole(2)])), ([red, none, red], 0), "outside a matte with a mask");
    // A matte that is hidden is a matte all the same; one that is not there at the time is
    // as lottie-web's mask of nothing: what shows in it shows nothing, what shows outside it
    // all. And a `tt` of 0 is no matte.
    assert_eq!(matted(json!([matte(json!({ "hd": true })), whole(1)])), ([none, red, none], 0));
    assert_eq!(matted(json!([matte(json!({ "ip": 70, "op": 90 })), whole(1)])), ([none, none, none], 0));
    assert_eq!(matted(json!([matte(json!({ "ip": 70, "op": 90 })), whole(2)])), ([red, red, red], 0));
    assert_eq!(matted(json!([whole(0)])), ([red, red, red], 0));
    // A matte that is one filled shape, under what it cuts, which names it: a green square of 20 at (100, 60).
    let under = || with(with(square([100.0, 60.0], GREEN), "td", json!(1)), "ind", json!(7));
    assert_eq!(matted(json!([with(whole(1), "tp", json!(7)), under()])), ([none, red, none], 0));
    // (One that comes in at frame 30, in and outside it: until then nothing, then all.)
    for (tt, before, after) in [(1, [none, none, none], [none, red, none]), (2, [red, red, red], [red, none, red])] {
        let (source, notes) = imported("matte.json", json!([]), json!([with(whole(tt), "tp", json!(7)), with(under(), "ip", json!(30))]));
        let at = |seconds: f32| {
            let px = render(&source, 200, 200, seconds);
            [is(&px, 30, 60), is(&px, 100, 60), is(&px, 100, 150)]
        };
        assert_eq!((at(0.5), at(1.5), notes.len()), (before, after, 0), "tt {tt}");
    }
    // One whose fill goes by the even-odd rule has its hole: a square of 120 with one of 40 in it, about (100, 100).
    let ring = layer([100.0, 100.0], json!([rect([0.0, 0.0], 120.0), rect([0.0, 0.0], 40.0), { "ty": "fl", "c": v(GREEN), "o": v(100), "r": 2 }]));
    let px = render(&imported("ring.json", json!([]), json!([with(ring.clone(), "td", json!(1)), whole(1)])).0, 200, 200, 0.0);
    assert_eq!([is(&px, 30, 100), is(&px, 60, 100), is(&px, 100, 100)], [none, red, none]);
    // A matte with a stroke about its fill cuts by the fill, and that is said.
    let edged =
        with(layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "st", "c": v(GREEN), "o": v(100), "w": v(10) }, fill(GREEN)])), "td", json!(1));
    assert_eq!(matted(json!([edged, whole(1)])), ([none, red, none], 1));

    // A layer can show where its matte is not: all but the green square; nothing, outside
    // a solid that fills the composition; and outside a ring, the hole in it too.
    assert_eq!(matted(json!([with(whole(2), "tp", json!(7)), under()])), ([red, none, red], 0));
    assert_eq!(matted(json!([with(solid("#ffffff", json!([])), "td", json!(1)), whole(2)])), ([none, none, none], 0));
    let (source, notes) = imported("ring.json", json!([]), json!([with(ring, "td", json!(1)), whole(2)]));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!(([is(&px, 30, 100), is(&px, 60, 100), is(&px, 100, 100)], notes.len()), ([red, none, red], 0));
    // (One matte for a layer that shows in it and one that shows outside it: red in the square, blue about it.)
    let about = with(with(with(solid("#0000ff", json!([])), "tt", json!(2)), "tp", json!(7)), "ind", json!(3));
    assert_eq!(matted(json!([with(whole(1), "tp", json!(7)), about.clone(), under()])), ([[0, 0, 1, 1], red, [0, 0, 1, 1]], 0));
    // (The next matte is a matte as it was: blue shows in its own square, lower down, and
    // not in the first one's, where the red above it has its hole. And a matte by
    // brightness: the red in the green square, as bright as green is, blue about it.)
    let lower = with(with(square([100.0, 150.0], GREEN), "td", json!(1)), "ind", json!(8));
    let inside = with(with(solid("#0000ff", json!([])), "tt", json!(1)), "tp", json!(8));
    assert_eq!(matted(json!([with(whole(2), "tp", json!(7)), under(), inside, lower])), ([red, none, red], 0));
    assert_eq!(matted(json!([with(whole(3), "tp", json!(7)), about.clone(), under()])), ([[0, 0, 1, 1], red, [0, 0, 1, 1]], 0));
    // A matte by brightness, of one still color: its layer shows inside it as much as the
    // color is bright (Rec. 709: green 0.7152), and nothing outside; by how dark it is, white
    // is all but the matte, black no matte at all, and a gray between is not taken (said),
    // nor is a matte of a gradient. (The red's alpha at (100, 60), in the square, and at
    // (30, 60), outside it.)
    let alpha = |matte: Value, tt: i32| {
        let (source, notes) = imported("luma.json", json!([]), json!([with(whole(tt), "tp", json!(7)), with(with(matte, "td", json!(1)), "ind", json!(7))]));
        let px = render(&source, 200, 200, 0.0);
        (pixel(&px, 200, 100, 60)[3], pixel(&px, 200, 30, 60)[3], notes.len())
    };
    let gray = |level: f64| square([100.0, 60.0], [level, level, level]);
    assert_eq!(alpha(square([100.0, 60.0], GREEN), 3), ((0.7152f64 * 255.0).round() as u8, 0, 0));
    assert_eq!(alpha(gray(1.0), 3), (255, 0, 0));
    assert_eq!(alpha(gray(0.0), 3), (0, 0, 0));
    assert_eq!(alpha(gray(1.0), 4), (0, 255, 0));
    assert_eq!(alpha(gray(0.0), 4), (255, 255, 0));
    // (Inverted, a gray between shows its layer as much as it is dark: half, by what it draws.)
    let (inside, outside, notes) = alpha(gray(0.5), 4);
    assert!((126..=129).contains(&inside) && (outside, notes) == (255, 0), "{inside} {outside} {notes}");
    // Of one color that is keyed (black to white in a second, its alpha still): what it cuts
    // shows as the color is bright at each frame, keys of its opacity.
    let blinking =
        layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "fl", "c": keyed((0.0, json!([0, 0, 0])), (30.0, json!([1, 1, 1])), None), "o": v(100) }]));
    let (source, notes) = imported("luma.json", json!([]), json!([with(whole(3), "tp", json!(7)), with(with(blinking, "td", json!(1)), "ind", json!(7))]));
    let shown = |seconds: f32| pixel(&render(&source, 200, 200, seconds), 200, 100, 60)[3];
    assert_eq!((shown(0.0), (126..=129).contains(&shown(0.5)), shown(1.0), notes.len()), (0, true, 255, 0), "{notes:?} {source}");
    let shaded = with(
        layer(
            [100.0, 60.0],
            json!([rect([0.0, 0.0], 20.0), { "ty": "gf", "o": v(100), "s": v([0, 0]), "e": v([10, 0]), "t": 1, "g": { "p": 2, "k": v([0, 0, 0, 0, 1, 1, 1, 1]) } }]),
        ),
        "ind",
        json!(9),
    );
    // (A picture's: by what it draws, its alpha: a Clip by drawing of its Node, whose Image a
    // host decodes.)
    let picture = json!([{ "id": "pic", "w": 20, "h": 20, "p": "data:image/png;base64,AAAA" }]);
    let image = json!({ "ty": 2, "refId": "pic", "ip": 0, "op": 60, "ks": ks([90.0, 50.0]), "td": 1, "ind": 7 });
    let (source, notes) = imported("luma.json", picture, json!([with(whole(1), "tp", json!(7)), image]));
    assert!(notes.is_empty() && source.contains(r#""by": "alpha""#), "{notes:?} {source}");
    // (A stroke alone, a ring about (100, 60), cuts by what it draws: on the ring at (90, 60)
    // the red shows. Never there, nothing shows; coming and going, it is drawn whole, said;
    // its opacity keyed, from nothing to whole in a second, keys what it cuts; at half over a
    // layer of two things, it cuts as if whole, said.)
    let ring = |more: Value| {
        let mut ring = with(
            with(layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "st", "c": v(GREEN), "o": v(100), "w": v(4) }])), "td", json!(1)),
            "ind",
            json!(7),
        );
        ring.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ring
    };
    let on_ring = |matte: Value, cut: Value, seconds: f32| {
        let (source, notes) = imported("ring.json", json!([]), json!([with(cut, "tp", json!(7)), matte]));
        (pixel(&render(&source, 200, 200, seconds), 200, 90, 60)[3], notes)
    };
    assert_eq!(on_ring(ring(json!({})), whole(1), 0.0), (255, vec![]));
    assert_eq!(on_ring(ring(json!({ "ip": 70, "op": 80 })), whole(1), 0.0).0, 0, "never there");
    // (Coming in at a third of a second: nothing of what it cuts before, the ring after;
    // inverted, all before, all but the ring after.)
    let late = ring(json!({ "ip": 10, "op": 60 }));
    assert_eq!([on_ring(late.clone(), whole(1), 0.0), on_ring(late.clone(), whole(1), 0.5)], [(0, vec![]), (255, vec![])], "coming in");
    assert_eq!([on_ring(late.clone(), whole(2), 0.0).0, on_ring(late, whole(2), 0.5).0], [255, 0], "coming in, inverted");
    // (At no opacity, coming in, over a layer of two things: nothing, then or after.)
    let unseen = ring(json!({ "ip": 10, "op": 60, "ks": { "p": v([100, 60]), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(0) } }));
    let pair = || with(layer([0.0, 0.0], json!([rect([90.0, 60.0], 10.0), fill(RED), rect([92.0, 60.0], 10.0), fill(RED)])), "tt", json!(1));
    assert_eq!([on_ring(unseen.clone(), pair(), 0.0).0, on_ring(unseen, pair(), 0.5).0], [0, 0], "at no opacity");
    let fading =
        ring(json!({ "ks": { "p": v([100, 60]), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": keyed((0.0, json!([0])), (30.0, json!([100])), None) } }));
    assert_eq!([on_ring(fading.clone(), whole(1), 0.0).0, on_ring(fading, whole(1), 1.0).0], [0, 255], "keyed opacity");
    let two = layer([0.0, 0.0], json!([rect([90.0, 60.0], 10.0), fill(RED), rect([92.0, 60.0], 10.0), fill(RED)]));
    let half = ring(json!({ "ks": { "p": v([100, 60]), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(50) } }));
    let (shown, notes) = on_ring(half, with(two, "tt", json!(1)), 0.0);
    assert!(shown == 255 && notes.iter().any(|n| n.starts_with("a matte's opacity")), "{shown} {notes:?}");
    // (A gradient's brightness coming in at a third of a second: nothing of what it cuts before.)
    let late_shade = with(
        with(
            with(
                layer(
                    [100.0, 60.0],
                    json!([rect([0.0, 0.0], 20.0), { "ty": "gf", "o": v(100), "s": v([-10, 0]), "e": v([10, 0]), "t": 1, "g": { "p": 2, "k": v([0, 1, 1, 1, 1, 1, 1, 1]) } }]),
                ),
                "td",
                json!(1),
            ),
            "ind",
            json!(7),
        ),
        "ip",
        json!(10),
    );
    let (source, notes) = imported("luma.json", json!([]), json!([with(whole(3), "tp", json!(7)), late_shade]));
    let shown = |seconds: f32| pixel(&render(&source, 200, 200, seconds), 200, 100, 60)[3];
    assert_eq!((shown(0.0), shown(0.5), notes.len()), (0, 255, 0), "{notes:?}");
    // (At half, over a layer of two things: as if whole, said.)
    let mut half_shade = json!({ "p": v([100, 60]), "a": v([0, 0]), "s": v([100, 100]), "r": v(0), "o": v(50) });
    let shade = with(
        with(
            layer(
                [100.0, 60.0],
                json!([rect([0.0, 0.0], 20.0), { "ty": "gf", "o": v(100), "s": v([-10, 0]), "e": v([10, 0]), "t": 1, "g": { "p": 2, "k": v([0, 1, 1, 1, 1, 1, 1, 1]) } }]),
            ),
            "td",
            json!(1),
        ),
        "ind",
        json!(7),
    );
    let shade = with(shade, "ks", half_shade.take());
    let two = with(layer([0.0, 0.0], json!([rect([95.0, 60.0], 10.0), fill(RED), rect([97.0, 60.0], 10.0), fill(RED)])), "tt", json!(3));
    let (_, notes) = imported("luma.json", json!([]), json!([with(two, "tp", json!(7)), shade]));
    assert!(notes.iter().any(|n| n.starts_with("a matte's opacity")), "{notes:?}");
    // (A matte of a gradient, by brightness: by what it draws, from black at 100 on.)
    let (at_black, outside, notes) = alpha(shaded, 3);
    assert_eq!((at_black < 30, outside, notes), (true, 0, 0), "a matte of a gradient, by brightness");
    // (Nor a gray one for a layer that draws two things: as its opacity, the brightness would
    // be each one's, the lower showing through the upper. It is drawn whole, and said.)
    let (source, notes) = imported(
        "luma.json",
        json!([]),
        json!([
            with(
                with(layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), fill(GREEN), rect([0.0, 0.0], 10.0), fill([0.0, 0.0, 1.0])])), "tt", json!(3)),
                "tp",
                json!(7)
            ),
            with(with(square([100.0, 60.0], GREEN), "td", json!(1)), "ind", json!(7))
        ]),
    );
    assert_eq!((pixel(&render(&source, 200, 200, 0.0), 200, 100, 60)[3], notes.len()), (255, 1));
    // A matte's own opacity (written either way), or its Fill's: half of it, half of its
    // layer shows inside it (by brightness, half of green's); outside a matte at half, no
    // one Clip is: it cuts as if whole, which is said; at none, there is no matte; keyed, it
    // cuts as if whole, which is said.
    let faded = |opacity: Value| {
        let mut matte = square([100.0, 60.0], GREEN);
        matte["ks"]["o"] = opacity;
        matte
    };
    assert_eq!(alpha(faded(v(50)), 1), (128, 0, 0));
    assert_eq!(alpha(faded(v(50)), 3), ((0.7152f64 * 0.5 * 255.0).round() as u8, 0, 0));
    assert_eq!(alpha(faded(json!({ "a": 0, "k": [50] })), 1), (128, 0, 0));
    assert_eq!(alpha(layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "fl", "c": v(GREEN), "o": v(50) }])), 1), (128, 0, 0));
    assert_eq!(alpha(faded(v(50)), 2), (0, 255, 1));
    assert_eq!(alpha(faded(v(0)), 2), (255, 255, 0));
    // (A matte at half over a layer that draws two things cuts as if whole, said: red in the
    // square, nothing outside it.)
    let two = with(
        with(layer([100.0, 60.0], json!([rect([0.0, 0.0], 200.0), fill([1.0, 0.0, 0.0]), rect([0.0, 0.0], 10.0), fill([0.0, 0.0, 1.0])])), "tt", json!(1)),
        "tp",
        json!(7),
    );
    let (source, notes) = imported("luma.json", json!([]), json!([two, with(with(faded(v(50)), "td", json!(1)), "ind", json!(7))]));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!((pixel(&px, 200, 95, 60)[3], pixel(&px, 200, 30, 60)[3], notes.len()), (255, 0, 1));
    // (A matte whose layer's opacity is keyed, 0 to 100 in frames 0 to 30: what it cuts fades in
    // with it, unsaid; outside it, it cuts as if whole, said.)
    let fading = faded(keyed((0.0, json!([0])), (30.0, json!([100])), None));
    assert_eq!(alpha(fading.clone(), 1), (0, 0, 0));
    let (source, _) = imported("luma.json", json!([]), json!([with(whole(1), "tp", json!(7)), with(with(fading.clone(), "td", json!(1)), "ind", json!(7))]));
    assert!(pixel(&render(&source, 200, 200, 0.5), 200, 100, 60)[3].abs_diff(128) <= 3, "half way in");
    assert_eq!(alpha(fading, 2), (0, 255, 1));
    // (A group's opacity about it counts as well, and a Fill's at half with its color keyed;
    // a Fill's opacity keyed, or a group's, cuts as if whole, said.)
    let grouped = |o: Value, paint: Value| {
        let tr = {
            let mut tr = ks([0.0, 0.0]);
            tr["ty"] = json!("tr");
            tr["o"] = o;
            tr
        };
        layer([100.0, 60.0], json!([{ "ty": "gr", "it": [rect([0.0, 0.0], 20.0), paint, tr] }]))
    };
    let blink = || keyed((0.0, json!([100])), (30.0, json!([0])), None);
    assert_eq!(alpha(grouped(v(50), fill(GREEN)), 1), (128, 0, 0));
    assert_eq!(alpha(grouped(v(100), json!({ "ty": "fl", "c": keyed((0.0, json!(GREEN)), (30.0, json!([0, 0, 1])), None), "o": v(50) })), 1), (128, 0, 0));
    assert_eq!(alpha(grouped(v(100), json!({ "ty": "fl", "c": v(GREEN), "o": blink() })), 1), (255, 0, 1));
    assert_eq!(alpha(grouped(blink(), fill(GREEN)), 1), (255, 0, 1));
    // A matte of several filled shapes cuts by all of them as one: squares at (100, 60) and
    // (30, 60). By brightness where they are as bright; and of several, one not opaque cuts as
    // if it were, and one with no fill is not taken, each said.
    let pair = |paint: Value| {
        let square = |at: [f64; 2], paint: Value| json!({ "ty": "gr", "it": [rect(at, 20.0), paint, with(ks([0.0, 0.0]), "ty", json!("tr"))] });
        layer([0.0, 0.0], json!([square([100.0, 60.0], fill(GREEN)), square([30.0, 60.0], paint)]))
    };
    let green = (0.7152f64 * 255.0).round() as u8;
    assert_eq!(alpha(pair(fill(GREEN)), 1), (255, 255, 0));
    assert_eq!(alpha(pair(fill(GREEN)), 2), (0, 0, 0));
    assert_eq!(alpha(pair(fill(GREEN)), 3), (green, green, 0));
    // (Not as bright, by what they draw: each as bright as it is.)
    assert_eq!(alpha(pair(fill([0.0, 0.0, 1.0])), 3), (green, (0.0722f64 * 255.0).round() as u8, 0));
    assert_eq!(alpha(pair(json!({ "ty": "fl", "c": v(GREEN), "o": v(50) })), 1), (255, 255, 1));
    let edged = with(with(pair(json!({ "ty": "st", "c": v(GREEN), "o": v(100), "w": v(4) })), "td", json!(1)), "ind", json!(7));
    let (source, notes) = imported("matte.json", json!([]), json!([with(whole(1), "tp", json!(7)), edged]));
    assert_eq!((pixel(&render(&source, 200, 200, 0.0), 200, 160, 150)[3], notes.len()), (0, 0), "one with a stroke cuts by what it draws");
    assert_eq!(alpha(pair(with(fill(GREEN), "r", json!(2))), 1), (255, 255, 1), "one of several even-odd cuts by the usual rule, said");
    // (Two even-odd squares that overlap, (95, 60) to (105, 60): the overlap is in the matte, as
    // each is filled by its own rule.)
    let odd = |at: [f64; 2]| json!({ "ty": "gr", "it": [rect(at, 20.0), with(fill(GREEN), "r", json!(2)), with(ks([0.0, 0.0]), "ty", json!("tr"))] });
    let overlap = with(with(layer([0.0, 0.0], json!([odd([95.0, 60.0]), odd([105.0, 60.0])])), "td", json!(1)), "ind", json!(7));
    let (source, notes) = imported("matte.json", json!([]), json!([with(whole(1), "tp", json!(7)), overlap]));
    assert_eq!((pixel(&render(&source, 200, 200, 0.0), 200, 100, 60)[3], notes.len()), (255, 1));
    // A precomposition is a matte by what its layers draw: a green square at (100, 60) in it;
    // in a box of its own (not as wide), the same, its box said; a layer in it that comes later
    // cuts always, said.
    let precomposed = |w: f64, inner: Value| {
        let matte = json!({ "ty": 0, "refId": "inner", "w": w, "h": 200, "ip": 0, "op": 60, "st": 0, "ks": ks([0.0, 0.0]), "td": 1, "ind": 7 });
        let (source, notes) = imported("precomposed.json", json!([{ "id": "inner", "layers": [inner] }]), json!([with(whole(1), "tp", json!(7)), matte]));
        let px = render(&source, 200, 200, 0.0);
        (pixel(&px, 200, 100, 60)[3], pixel(&px, 200, 30, 60)[3], notes)
    };
    assert_eq!(precomposed(200.0, square([100.0, 60.0], GREEN)), (255, 0, Vec::<String>::new()));
    assert_eq!(
        precomposed(199.0, square([100.0, 60.0], GREEN)),
        (255, 0, vec!["a precomposition matte's masks, mattes and box (it cuts by what its layers draw, whole)".to_string()])
    );
    let fading_fill =
        layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "fl", "c": v(GREEN), "o": keyed((0.0, json!([0])), (30.0, json!([100])), None) }]));
    assert_eq!(
        precomposed(200.0, fading_fill),
        (255, 0, vec!["a precomposition matte's layers that come and go or fade (they cut always, whole)".to_string()])
    );
    assert_eq!(
        precomposed(200.0, with(square([100.0, 60.0], GREEN), "ip", json!(30))),
        (255, 0, vec!["a precomposition matte's layers that come and go or fade (they cut always, whole)".to_string()])
    );
    // (A white solid is a matte by brightness too, whole.)
    assert_eq!(matted(json!([with(solid("#ffffff", json!([mask("a", small.clone())])), "td", json!(1)), whole(3)])).1, 0);
    // (Outside two bars that cross, filled the usual way, is outside both: not the middle
    // of the cross, not an arm of it, and the corner beyond them. And outside a matte
    // that is scaled to nothing is everywhere: an iris that opens from nothing.)
    let bar = |w: f64, h: f64| json!({ "ty": "rc", "p": v([0, 0]), "s": v([w, h]), "r": v(0) });
    let plus = with(layer([100.0, 100.0], json!([bar(120.0, 40.0), bar(40.0, 120.0), fill(GREEN)])), "td", json!(1));
    let (source, notes) = imported("matte.json", json!([]), json!([plus, whole(2)]));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!(([is(&px, 100, 100), is(&px, 150, 100), is(&px, 150, 150)], notes.len()), ([none, none, red], 0));
    let mut iris = under();
    iris["ks"]["s"] = keyed((0.0, json!([0, 0])), (30.0, json!([100, 100])), None);
    let (source, notes) = imported("matte.json", json!([]), json!([with(whole(2), "tp", json!(7)), iris]));
    let at = |seconds: f32| is(&render(&source, 200, 200, seconds), 100, 60);
    assert_eq!((at(0.0), at(1.0), notes.len()), (red, none, 0));
    // (A matte that moves is followed by what is outside it as well.)
    let mut moving = under();
    moving["ks"]["p"] = keyed((0.0, json!([100, 60])), (30.0, json!([100, 150])), None);
    let (source, notes) = imported("matte.json", json!([]), json!([with(whole(2), "tp", json!(7)), moving]));
    let at = |seconds: f32| {
        let px = render(&source, 200, 200, seconds);
        [is(&px, 100, 60), is(&px, 100, 150)]
    };
    assert_eq!((at(0.0), at(1.0), notes.len()), ([none, red], [red, none], 0));

    // A precomposition shows what is in its own box: 40 by 40, put at (100, 100), of a solid that is larger.
    let inner = json!([{ "id": "comp", "layers": [solid("#ff0000", json!([]))] }]);
    let pre = |more: Value| {
        let mut layer = json!({ "ty": 0, "refId": "comp", "ip": 0, "op": 60, "st": 0, "w": 200, "h": 200, "ks": ks([0.0, 0.0]) });
        layer.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        layer
    };
    let (source, _) = imported("box.json", inner.clone(), json!([pre(json!({ "w": 40, "h": 40, "ks": ks([100.0, 100.0]) }))]));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!([is(&px, 90, 90), is(&px, 120, 120), is(&px, 150, 150)], [none, red, none]);
    // (One that fills the composition and stays is cut by the artboard as it is.)
    assert!(!imported("whole.json", inner.clone(), json!([pre(json!({}))])).0.contains("Clip"));
    // (Turned, it is not as the artboard is: also where the turn is written as a turn about z.)
    let turned = json!({ "p": v([100, 100]), "a": v([100, 100]), "s": v([100, 100]), "rz": v(45), "o": v(100) });
    assert!(imported("turned.json", inner, json!([pre(json!({ "ks": turned }))])).0.contains("Clip"));

    // Time. In a precomposition a square goes from 40 to 160 in 20 frames; where its
    // middle is at a frame of the artboard (as lottie-web 5.12.2 has it, measured).
    let moving = |ease: Option<[f64; 4]>| {
        // (There from long before to long after, as in what was measured.)
        let mut square = with(with(square([0.0, 0.0], RED), "ip", json!(-100)), "op", json!(400));
        square["ks"]["p"] = keyed((0.0, json!([40, 100])), (20.0, json!([160, 100])), ease);
        json!([{ "id": "comp", "layers": [square] }])
    };
    let middles = |assets: Value, layer: Value, frames: &[f32]| -> Vec<i32> {
        let (source, _) = imported("time.json", assets, json!([layer]));
        let middle = |frame: &f32| {
            let px = render(&source, 200, 200, frame / 30.0);
            let xs: Vec<u32> = (0..200).filter(|x| is(&px, *x, 100) == red).collect();
            if xs.is_empty() {
                -1
            } else {
                (xs[0] + xs[xs.len() - 1]).div_ceil(2) as i32
            }
        };
        frames.iter().map(middle).collect()
    };
    let seconds = |from: (f64, f64), to: (f64, f64)| keyed((from.0, json!([from.1 / 30.0])), (to.0, json!([to.1 / 30.0])), Some([0.167, 0.167, 0.833, 0.833]));
    // It starts at frame 10 and a frame of it lasts two.
    assert_eq!(middles(moving(None), pre(json!({ "st": 10, "sr": 2 })), &[0.0, 10.0, 20.0, 30.0, 40.0, 50.0]), [40, 40, 70, 100, 130, 160]);
    // A time remap: frames 10 to 30 show its frames 0 to 20, whatever its start is said to be; before and after it stands.
    let forwards = pre(json!({ "st": 5, "tm": seconds((10.0, 0.0), (30.0, 20.0)) }));
    assert_eq!(middles(moving(None), forwards.clone(), &[0.0, 10.0, 15.0, 20.0, 30.0, 40.0]), [40, 40, 70, 100, 160, 160]);
    // An eased remap takes its time along the curve (a quarter of the way through it is
    // an eighth of the way along, not a quarter), and nothing is said to be left out.
    let slow = pre(json!({ "tm": keyed((10.0, json!([0.0])), (30.0, json!([20.0 / 30.0])), Some([0.42, 0.0, 0.58, 1.0])) }));
    let eased = middles(moving(None), slow.clone(), &[10.0, 12.5, 15.0, 16.0, 20.0, 25.0, 30.0]);
    for (seen, wanted) in eased.iter().zip([40, 44, 56, 63, 100, 145, 160]) {
        assert!((seen - wanted).abs() <= 1, "{eased:?}");
    }
    assert!(imported("time.json", moving(None), json!([slow])).1.is_empty());
    // (A remap key that holds shows its frame until the next key, and that one's from then.)
    let stepped = pre(json!({ "tm": { "a": 1, "k": [{ "t": 10, "s": [0.0], "h": 1 }, { "t": 30, "s": [20.0 / 30.0] }] } }));
    assert_eq!(middles(moving(None), stepped, &[10.0, 15.0, 25.0, 30.0, 40.0]), [40, 40, 40, 160, 160]);
    // (Two remap keys at one frame are a jump from what it had come to: all but half way at frame 29.5, and at the end from 30.)
    let even = |t: f64, frame: f64| json!({ "t": t, "s": [frame / 30.0], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } });
    let leaps = pre(json!({ "tm": { "a": 1, "k": [even(10.0, 0.0), even(30.0, 10.0), even(30.0, 20.0)] } }));
    assert_eq!(middles(moving(None), leaps, &[10.0, 20.0, 29.5, 30.0, 40.0]), [40, 70, 98, 160, 160]);
    // (A hard ease is followed too: its pieces are short where it bends. Within two of the curve's own numbers.)
    let hard = pre(json!({ "tm": keyed((10.0, json!([0.0])), (30.0, json!([20.0 / 30.0])), Some([0.9, 0.0, 0.1, 1.0])) }));
    let snapped = middles(moving(None), hard, &[14.0, 18.0, 19.0, 20.0, 21.0, 22.0, 26.0]);
    for (seen, wanted) in snapped.iter().zip([43, 57, 68, 100, 132, 143, 157]) {
        assert!((seen - wanted).abs() <= 2, "{snapped:?}");
    }
    // The keys of what is inside, as they come out: (frame, x) of the square's Track.
    let keys_of = |assets: Value, layer: Value| {
        let doc: Value = serde_json::from_str(&imported("keys.json", assets, json!([layer])).0).unwrap();
        let (mut found, mut walk) = (Vec::new(), vec![&doc]);
        while let Some(node) = walk.pop() {
            walk.extend(node["children"].as_array().into_iter().flatten());
            if node["type"] == "Track" && node["property"] == "x" {
                found = node["children"].as_array().unwrap().iter().map(|key| (key["frame"].as_f64().unwrap(), key["value"].as_f64().unwrap())).collect();
            }
        }
        found
    };
    // (What stands still through an eased remap has a key where it starts to and one where it has: not one a piece.)
    let waits = |keys: Value| {
        let mut square = with(with(square([0.0, 0.0], RED), "ip", json!(-100)), "op", json!(400));
        square["ks"]["p"] = json!({ "a": 1, "k": keys });
        json!([{ "id": "comp", "layers": [square] }])
    };
    let held = waits(json!([{ "t": 0, "s": [40, 100], "h": 1 }, { "t": 19, "s": [160, 100] }]));
    let slowly = pre(json!({ "tm": keyed((10.0, json!([0.0])), (30.0, json!([20.0 / 30.0])), Some([0.42, 0.0, 0.58, 1.0])) }));
    let kept = keys_of(held, slowly);
    assert!(kept.len() <= 4 && kept.first().is_some_and(|key| key.1 == 40.0) && kept.last().is_some_and(|key| key.1 == 160.0), "{kept:?}");
    // (A remap key that goes back in time is passed over: the time goes on from the one before it to the one after.)
    let muddled = pre(json!({ "tm": { "a": 1, "k": [even(0.0, 0.0), even(40.0, 10.0), even(10.0, 5.0), even(60.0, 20.0)] } }));
    let frames: Vec<f64> = keys_of(moving(None), muddled.clone()).iter().map(|key| key.0).collect();
    assert!(frames.len() > 1 && frames.windows(2).all(|pair| pair[0] <= pair[1]), "{frames:?}");
    assert_eq!(middles(moving(None), muddled.clone(), &[20.0, 40.0, 50.0, 59.0]), [70, 100, 130, 157]);
    assert!(imported("keys.json", moving(None), json!([muddled])).1.is_empty(), "and nothing is said to be left out");
    let spent = "keys made by time remaps beyond 100000 numbers in a file (what is keyed past them stands still)";
    // (A remap that goes back and forth over many keys makes no more than a file means, and says so.)
    let zigzag: Vec<Value> =
        (0..400).map(|n| json!({ "t": n, "s": [40 + (n % 2) * 100, 100], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } })).collect();
    let shuttle: Vec<Value> = (0..600).map(|n| even(n as f64, if n % 2 == 0 { 0.0 } else { 399.0 })).collect();
    // (The layers in it are there as they were: when a layer shows is not what gives out.)
    let mut late = waits(json!(zigzag));
    let second = with(with(square([20.0, 20.0], BLUE), "ip", json!(50)), "op", json!(400));
    late[0]["layers"].as_array_mut().unwrap().push(second);
    let (source, notes) = imported("keys.json", late, json!([pre(json!({ "tm": { "a": 1, "k": shuttle.clone() } }))]));
    assert_eq!(source.matches(r#""type": "Rectangle""#).count(), 2, "both squares");
    // (The second comes and goes with every turn of the remap, to the end of the 60 frames: a key a turn.)
    let doc: Value = serde_json::from_str(&source).unwrap();
    let (mut turns, mut walk) = (0, vec![&doc]);
    while let Some(node) = walk.pop() {
        walk.extend(node["children"].as_array().into_iter().flatten());
        if node["type"] == "Track" && node["property"] == "opacity" {
            turns = turns.max(node["children"].as_array().map_or(0, Vec::len));
        }
    }
    assert!(turns > 50, "{turns}");
    let made = source.matches(r#""type": "Key""#).count();
    assert!(made > 90_000 && made < 110_000 && notes == [spent], "{made} {notes:?}");
    // (It is what a remap adds that is counted: a plain one over many keys adds next to nothing.)
    let baked: Vec<Value> = (0..2100).map(|n| json!({ "t": n, "s": [40 + n % 100, 100], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } })).collect();
    let mut many = waits(json!(baked));
    let one = many[0]["layers"][0].clone();
    many[0]["layers"] = json!(vec![one; 25]);
    let plain = pre(json!({ "tm": { "a": 1, "k": [even(0.0, 0.0), even(2100.0, 2100.0)] } }));
    assert_eq!(imported("keys.json", many, json!([plain])).1, Vec::<String>::new());
    // (And a key of a long path counts for its length: a path of 2,000 points gone back and forth over has a few keys, not 600.)
    let long = |shift: f64| corners(&(0..2000).map(|n| [n as f64, shift + (n % 3) as f64]).collect::<Vec<_>>());
    let morph = layer([0.0, 0.0], json!([{ "ty": "sh", "ks": keyed((0.0, json!([long(0.0)])), (1.0, json!([long(5.0)])), None) }, fill(RED)]));
    let wave: Vec<Value> = (0..600).map(|n| even(n as f64, (n % 2) as f64)).collect();
    let comp = json!([{ "id": "comp", "layers": [with(with(morph, "ip", json!(-100)), "op", json!(900))] }]);
    let (source, notes) = imported("keys.json", comp, json!([pre(json!({ "tm": { "a": 1, "k": wave } }))]));
    assert!(source.matches(r#""type": "Key""#).count() < 40 && notes == [spent], "{notes:?}");
    // (Remaps in remaps multiply what they make at every level: both budgets hold through
    // them. `nested`: `inner` in `depth` precompositions, each remapped by `turns`.)
    let nested = |inner: Value, depth: usize, turns: &[Value]| {
        let mut assets = vec![json!({ "id": "c0", "layers": [inner] })];
        for n in 1..depth {
            let around = json!({ "ty": 0, "refId": format!("c{}", n - 1), "ip": 0, "op": 60, "st": 0, "w": 200, "h": 200, "ks": ks([0.0, 0.0]), "tm": { "a": 1, "k": turns } });
            assets.push(json!({ "id": format!("c{n}"), "layers": [around] }));
        }
        let outer = json!({ "ty": 0, "refId": format!("c{}", depth - 1), "ip": 0, "op": 60, "st": 0, "w": 200, "h": 200, "ks": ks([0.0, 0.0]), "tm": { "a": 1, "k": turns } });
        imported("keys.json", json!(assets), json!([outer]))
    };
    let back_and_forth: Vec<Value> = (0..60).map(|n| even(n as f64, if n % 2 == 0 { 0.0 } else { 59.0 })).collect();
    let (source, notes) = nested(with(with(square([0.0, 0.0], RED), "ip", json!(30)), "op", json!(400)), 4, &back_and_forth);
    let comes = "layers that come and go through time remaps more than 50000 times in a file (a layer past that stays as it is)";
    assert!(source.matches(r#""type": "Key""#).count() < 60_000 && notes == [comes], "{} {notes:?}", source.matches(r#""type": "Key""#).count());
    let there_and_back = [even(0.0, 0.0), even(30.0, 60.0), even(60.0, 0.0)];
    let morphing = with(
        with(
            layer([0.0, 0.0], json!([{ "ty": "sh", "ks": keyed((0.0, json!([long(0.0)])), (60.0, json!([long(5.0)])), None) }, fill(RED)])),
            "ip",
            json!(-100),
        ),
        "op",
        json!(900),
    );
    let (source, notes) = nested(morphing, 11, &there_and_back);
    assert!(source.matches(r#""type": "Key""#).count() < 40 && notes == [spent], "{} {notes:?}", source.matches(r#""type": "Key""#).count());
    // (A remap knot a hair short of a key of the precomposition is at that key, which keeps its own curve.)
    let curved = waits(json!([
        { "t": 0, "s": [40, 100], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } },
        { "t": 10, "s": [100, 100], "o": { "x": [0.9], "y": [0] }, "i": { "x": [0.1], "y": [1] } },
        { "t": 20, "s": [160, 100] }
    ]));
    let hair = pre(
        json!({ "tm": { "a": 1, "k": [even(0.0, 0.0), { "t": 10, "s": [0.3333333333], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } }, even(20.0, 20.0)] } }),
    );
    let source = imported("keys.json", curved, json!([hair])).0;
    assert!(source.contains(r#""easeX1": 0.9"#) && source.contains(r#""easeX2": 0.1"#), "{source}");
    // (What is there throughout is not keyed to be, and a move that is even stays even.)
    let source = imported("even.json", moving(None), json!([forwards])).0;
    assert!(!source.contains(r#""property": "opacity""#) && !source.contains("cubic"), "{source}");
    // (Nor is there a key more than it takes: where it sets off and where it comes to, across and down.)
    assert_eq!(source.matches(r#""type": "Key""#).count(), 4, "{source}");
    // A time remap that is not keyed shows one frame of it for good.
    assert_eq!(middles(moving(None), pre(json!({ "tm": v(10.0 / 30.0) })), &[0.0, 30.0]), [100, 100]);
    let backwards = pre(json!({ "tm": seconds((10.0, 20.0), (30.0, 0.0)) }));
    assert_eq!(middles(moving(None), backwards, &[0.0, 10.0, 15.0, 20.0, 30.0, 40.0]), [160, 160, 130, 100, 40, 40]);
    // One that shows the middle of an eased move shows that part of its curve: frames 0 to 10 are its frames 5 to 15.
    let ease = Some([0.6, 0.0, 0.4, 1.0]);
    let part = middles(moving(ease), pre(json!({ "tm": seconds((0.0, 5.0), (10.0, 15.0)) })), &[0.0, 2.0, 5.0, 8.0, 10.0, 20.0]);
    let whole = middles(moving(ease), pre(json!({})), &[5.0, 7.0, 10.0, 13.0, 15.0, 15.0]);
    // (An even move would be at 82 at its frame 7; this one is at 63.)
    assert!(part.iter().zip(&whole).all(|(a, b)| (a - b).abs() <= 1) && whole[1] < 70, "{part:?} {whole:?}");
    // And backwards, with a curve that is not the same from either end.
    let late = Some([0.9, 0.0, 0.8, 1.0]);
    let back = middles(moving(late), pre(json!({ "tm": seconds((0.0, 15.0), (10.0, 5.0)) })), &[0.0, 2.0, 5.0, 8.0, 10.0]);
    let whole = middles(moving(late), pre(json!({})), &[15.0, 13.0, 10.0, 7.0, 5.0]);
    assert!(back.iter().zip(&whole).all(|(a, b)| (a - b).abs() <= 1) && whole[0] - whole[2] > 20, "{back:?} {whole:?}");
    // Backwards through a key that holds: the move comes to where it began, and then the held place is there at once.
    let mut held = with(with(square([0.0, 0.0], RED), "ip", json!(-100)), "op", json!(400));
    held["ks"]["p"] = json!({ "a": 1, "k": [{ "t": 0, "s": [40, 100], "h": 1 }, { "t": 10, "s": [100, 100], "o": { "x": [0], "y": [0] }, "i": { "x": [1], "y": [1] } }, { "t": 20, "s": [160, 100] }] });
    let reversed = pre(json!({ "tm": seconds((0.0, 20.0), (20.0, 0.0)) }));
    assert_eq!(middles(json!([{ "id": "comp", "layers": [held] }]), reversed, &[0.0, 5.0, 9.0, 11.0, 15.0]), [160, 130, 106, 40, 40]);
    // What is in it is there for its own frames, as they fall on the artboard: 5 to 15 are 20 to 40.
    let short = json!([{ "id": "comp", "layers": [with(with(square([100.0, 100.0], RED), "ip", json!(5)), "op", json!(15))] }]);
    assert_eq!(middles(short, pre(json!({ "st": 10, "sr": 2 })), &[10.0, 20.0, 30.0, 40.0]), [-1, 100, 100, -1]);

    // Corners rounded from outside are the rectangle's radius. A picture file in the Lottie's folder, or under
    // it, is taken in. What the Lottie names is not trusted: a file that is no picture, one reached by going
    // up and one named from the root are not read though they are there, nor is one that is not there, and
    // the layers that would show them are left out.
    let rounded = layer([100.0, 100.0], json!([rect([0.0, 0.0], 40.0), { "ty": "rd", "r": v(8) }, fill(RED)]));
    let dir = std::env::temp_dir().join("zuri-import-test/images");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("b.png"), [1u8, 2, 3]).unwrap();
    std::fs::write(dir.join("b.txt"), [1u8, 2, 3]).unwrap();
    let picture = |id: &str| json!({ "ty": 2, "refId": id, "ip": 0, "op": 60, "ks": ks([0.0, 0.0]) });
    let named = |u: &str, p: &str| {
        let (source, notes) = imported("rest.json", json!([{ "id": "b", "w": 4, "h": 4, "u": u, "p": p }]), json!([rounded.clone(), picture("b")]));
        assert!(source.contains(r#""radius": 8.0"#), "{source}");
        (source.contains(r#""bytes": "AQID""#), source.contains("Image"), notes.len())
    };
    assert_eq!(named("images/", "b.png"), (true, true, 0));
    let rooted = dir.join("b.png").to_string_lossy().into_owned();
    for (u, p) in [("images/", "b.txt"), ("images/../images/", "b.png"), ("", rooted.as_str()), ("images/", "none.png"), ("https://example.invalid/", "b.png")]
    {
        assert_eq!(named(u, p), (false, false, 1), "{u}{p}");
    }
    // One of no said size is said to be.
    let (_, notes) = imported("rest.json", json!([{ "id": "b", "u": "images/", "p": "b.png" }]), json!([picture("b")]));
    assert_eq!(notes, ["an image whose size the file does not say (it is put by its middle, not by its corner)"]);
}

#[test]
fn shaders_translate_and_bad_ones_explain_themselves() {
    let shader = zuri_import::translate_shader("fn shade(uv: vec2f) -> vec4f { return vec4f(uv, sin(zuri.time) * zuri.params.x, 1.0); }").unwrap();
    assert!(shader.glsl.starts_with("#version 300 es"), "{}", shader.glsl);
    assert!(shader.glsl.contains("uniform") && shader.glsl.contains("void main()"));
    // (The engines' HLSL: no constant buffer of its own, the values a loose array.)
    assert!(shader.hlsl.contains("zuri_fragment") && shader.hlsl.contains("\nfloat4 zuri_values[2];\n") && !shader.hlsl.contains("cbuffer"), "{}", shader.hlsl);

    let err = zuri_import::translate_shader("fn shade(uv: vec2f) -> vec4f { return nope; }").unwrap_err().0;
    assert!(err.contains("nope"), "{err}");
    let err = zuri_import::translate_shader("fn other() {}").unwrap_err().0;
    assert!(err.contains("shade"), "a missing shade() is reported: {err}");
}

#[test]
fn build_embeds_translated_shaders_and_falls_back_on_cpu() {
    let source = std::fs::read_to_string(assets().join("../shader.json")).unwrap();
    let bytes = zuri_import::build(&source, &assets()).unwrap();
    let file = File::load(&bytes).unwrap();
    let asset = file.roots_of(zuri_core::schema::t::SHADER_ASSET)[0] as usize;
    assert!(file.objects[asset].str(zuri_core::schema::p::GLSL).unwrap().contains("#version 300 es"));
    assert!(!file.objects[asset].str(zuri_core::schema::p::HLSL).unwrap().is_empty());

    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    let mut px = vec![0u8; 400 * 240 * 4];
    let view = inst.fit(Fit::Contain, 0.5, 0.5, 400.0, 240.0);
    inst.render(&mut Raster::default(), &mut px, 400, 240, view);
    // No host texture yet: the Fill's own color shows.
    assert_eq!(pixel(&px, 400, 80, 120), [0x5b, 0x3d, 0xf5, 0xff]);
    let request = inst.shader_requests()[0];
    assert_eq!((request.width, request.height, request.params[0]), (320, 160, 1.0));
    assert!(inst.advance(1.0 / 60.0), "the looping pulse animation keeps this scene active");

    // A host supplies pixels (here: solid green) and the next frame uses them, in order
    // with the vector content around it.
    let green: Vec<u8> = [0, 255, 0, 255].repeat((request.width * request.height) as usize);
    assert!(inst.set_shader_texture(request.paint, request.width, request.height, &green));
    inst.render(&mut Raster::default(), &mut px, 400, 240, view);
    assert_eq!(pixel(&px, 400, 80, 120), [0, 255, 0, 255]);
    assert_eq!(pixel(&px, 400, 200, 120), [255, 255, 255, 255], "the white dot still draws on top");
    assert_eq!(pixel(&px, 400, 20, 20), [0x0e, 0x10, 0x16, 0xff], "and the shader is clipped to its shape");
}

#[test]
fn every_example_builds_runs_and_survives_a_dump_and_rebuild() {
    let examples = assets().join("..");
    let mut seen = 0;
    for entry in std::fs::read_dir(&examples).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        seen += 1;
        let bytes = zuri_import::build(&std::fs::read_to_string(&path).unwrap(), &examples).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // dump -> build reproduces the same bytes (assets are embedded after the first build).
        let text = zuri_core::json::decompile(&zuri_core::format::read(&bytes).unwrap()).unwrap();
        assert_eq!(bytes, zuri_import::build(&text, &examples).unwrap(), "{} is not stable through dump + build", path.display());
        let file = File::load(&bytes).unwrap();
        for i in 0..file.artboards.len() {
            let mut inst = Instance::new(&file, i).unwrap();
            inst.autoplay();
            inst.advance(0.1);
            let mut px = vec![0u8; 64 * 64 * 4];
            let view = inst.fit(Fit::Contain, 0.5, 0.5, 64.0, 64.0);
            inst.render(&mut Raster::default(), &mut px, 64, 64, view);
            assert!(px.chunks(4).any(|p| p[3] > 0), "{} drew nothing", path.display());
        }
    }
    assert!(seen >= 5, "expected the example scenes, found {seen}");
}

#[test]
fn a_subset_font_keeps_the_characters_of_runs_set_in_it() {
    // The Run names no font: it is set in its Text's, and its letters appear nowhere else.
    let scene = |glyphs: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [
              {{ "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf" {glyphs} }},
              {{ "type": "Artboard", "width": 200, "height": 80, "children": [
                {{ "type": "Text", "asset": "Outfit", "x": 10, "y": 10, "children": [
                  {{ "type": "Fill", "color": "#ffffff" }}, {{ "type": "Run", "text": "Wqk", "size": 40 }} ] }} ] }} ] }}"##
        )
    };
    let (whole, small) = (render(&scene(""), 200, 80, 0.0), render(&scene(r#", "glyphs": """#), 200, 80, 0.0));
    assert!(whole.chunks(4).filter(|p| p[3] > 0).count() > 500 && whole == small);
}

#[test]
fn a_font_listed_whole_is_not_made_bigger() {
    // Every character of the font kept: there is nothing to save, and writing the kerning
    // of all of its glyphs out pair by pair would be larger than how the font holds it.
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    let face = ttf_parser::Face::parse(&font, 0).unwrap();
    let mut all = String::new();
    for table in face.tables().cmap.unwrap().subtables {
        table.codepoints(|c| all.extend(char::from_u32(c).filter(|c| !c.is_control() && !matches!(c, '"' | '\\'))));
    }
    let scene = |glyphs: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf" {glyphs} }},
              {{ "type": "Artboard", "width": 300, "height": 80, "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "AVATAR Toy", "size": 40, "x": 10, "y": 10, "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }} ] }}"##
        )
    };
    let (whole, listed) = (scene(""), scene(&format!(r#", "glyphs": "{all}""#)));
    let size = |source: &str| zuri_import::build(source, &assets()).unwrap().len();
    assert!(all.chars().count() > 200 && size(&listed) <= size(&whole), "{} vs {}", size(&listed), size(&whole));
    assert!(render(&whole, 300, 80, 0.0) == render(&listed, 300, 80, 0.0));
    // A good part of the font kept (Latin and its accents): kerned as the whole font is.
    let latin: String = all.chars().filter(|c| (*c as u32) < 0x250).collect();
    let part = scene(&format!(r#", "glyphs": "{latin}""#));
    assert!(size(&part) < size(&whole) && render(&whole, 300, 80, 0.0) == render(&part, 300, 80, 0.0), "{} vs {}", size(&part), size(&whole));
}

#[test]
fn a_font_with_glyphs_is_subset_and_draws_the_same() {
    // The asset folder is the base: the scene refers to "Outfit.ttf" directly.
    let scene = |glyphs: &str, text: &str, weight: u32| {
        format!(
            r##"{{ "zuri": 1, "children": [
              {{ "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf" {glyphs} }},
              {{ "type": "Artboard", "width": 300, "height": 80, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 42.5 }} ] }},
                {{ "type": "Text", "asset": "Outfit", "text": "{text}", "size": 40, "weight": {weight}, "x": 10, "y": 10, "children": [
                  {{ "type": "Fill", "color": "#ffffff" }} ] }},
                {{ "type": "Text", "asset": "Outfit", "size": 20, "x": 200, "y": 10, "children": [
                  {{ "type": "Fill", "color": "#ffffff" }}, {{ "type": "Bind", "source": "n", "property": "text", "decimals": 1 }} ] }} ] }} ] }}"##
        )
    };
    let size = |source: &str| zuri_import::build(source, &assets()).unwrap().len();
    let ink = |px: &[u8]| px.chunks(4).filter(|p| p[3] > 0).count();
    let (whole, small) = (scene("", "Zuri fónts é", 400), scene(r#", "glyphs": """#, "Zuri fónts é", 400));
    // (Under 21 KB: its GSUB, about 4 KB, comes too, for the f it keeps can join with another.)
    assert!(size(&whole) > 100_000 && size(&small) < 21_000, "{} -> {}", size(&whole), size(&small));

    // The same pixels at the default weight and at another one (the font is variable), for
    // the text and for the bound number, whose digits are kept without being asked for.
    for weight in [400, 800] {
        let (a, b) = (render(&scene("", "Zuri fónts é", weight), 300, 80, 0.0), render(&scene(r#", "glyphs": """#, "Zuri fónts é", weight), 300, 80, 0.0));
        assert!(ink(&a) > 1500 && a == b, "weight {weight}: {} vs {} inked pixels", ink(&a), ink(&b));
    }
    // So are the comma a Bind sets a number's thousands off with, and what it fills a text with.
    let finished = |glyphs: &str| {
        let source = scene(glyphs, "", 400).replace(r#""decimals": 1"#, r#""mul": 1000, "commas": true, "pad": 8, "padWith": "W""#);
        render(&source, 300, 80, 0.0)
    };
    assert!(ink(&finished("")) > 300 && finished("") == finished(r#", "glyphs": """#));
    // And the ellipsis that a text which is cut short ends in.
    let cut = |glyphs: &str| {
        render(
            &scene(glyphs, "Zuri fónts é", 400).replace(r#""size": 40,"#, r#""size": 40, "width": 120, "noWrap": true, "overflow": "ellipsis","#),
            300,
            80,
            0.0,
        )
    };
    assert!(cut("") != render(&scene("", "Zuri fónts é", 400), 300, 80, 0.0) && cut("") == cut(r#", "glyphs": """#));
    // (Also when it is cut short only once something says so: here a Bind, from the first frame.)
    let later = |glyphs: &str| {
        let source = scene(glyphs, "Zuri fónts é", 400)
            .replace(r#""size": 40,"#, r#""size": 40, "width": 120, "noWrap": true,"#)
            .replacen(
                r##"{ "type": "Fill", "color": "#ffffff" } ] }"##,
                r##"{ "type": "Fill", "color": "#ffffff" }, { "type": "Bind", "source": "how", "property": "overflow" } ] }"##,
                1,
            )
            .replace(
                r#"{ "type": "ViewModel", "children": ["#,
                r#"{ "type": "ViewModel", "children": [ { "type": "Property", "name": "how", "valueType": "number", "value": 3 },"#,
            );
        render(&source, 300, 80, 0.0)
    };
    assert!(later("") == cut("") && later("") == later(r#", "glyphs": """#));
    // Text set at run time shows only what was kept: listing a character in `glyphs` keeps it.
    let shown = |glyphs: &str| {
        let source = scene(glyphs, "", 400).replace(
            r##"{ "type": "Fill", "color": "#ffffff" } ] }"##,
            r##"{ "type": "Fill", "color": "#ffffff" }, { "type": "Bind", "source": "s", "property": "text" } ] }"##,
        );
        let source = source.replace(r#""value": 42.5 }"#, r#""value": 42.5 }, { "type": "Property", "name": "s", "valueType": "string" }"#);
        let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
        let mut inst = Instance::new(&file, 0).unwrap();
        assert!(inst.set_string("s", "W"));
        inst.advance(0.0);
        let mut px = vec![0u8; 200 * 80 * 4]; // the left part: the bound number is further right
        inst.render(&mut Raster::default(), &mut px, 200, 80, inst.fit(Fit::None, 0.0, 0.0, 200.0, 80.0));
        ink(&px)
    };
    assert_eq!(shown(r#", "glyphs": """#), 0, "W was not kept");
    assert!(shown(r#", "glyphs": "W""#) > 300 && shown(r#", "glyphs": "W""#) == shown(""));

    // The built file does not ask to be subset again.
    let built = zuri_import::build(&small, &assets()).unwrap();
    let dumped = zuri_core::json::decompile(&zuri_core::format::read(&built).unwrap()).unwrap();
    assert!(!dumped.contains("glyphs") && zuri_import::build(&dumped, &assets()).unwrap() == built);
}

#[test]
fn a_rive_file_comes_in_with_its_view_model() {
    use serde_json::json;
    use Rv::{B, C, D, F, S, U};
    let parent = 5;
    // A font; an enum of two values; a view model of a number, a color, a string, a bool, a
    // trigger, the enum, and a view model (which Zuri has not); its first instance, whose values
    // are the Properties' (the trigger's is none), and a second, which is not looked at.
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    let model = vec![
        (23, vec![]),
        (141, vec![(203, S("Outfit"))]),
        (106, vec![(212, D(font))]),
        // The file's converters: a number to a string, rounded to 2 places, its zeros
        // trimmed and its thousands set off (0); times 2 (1); a group, plus 1, times 2,
        // then the string (2: its items come after the next converter, and are still
        // its); a bool turned over (3); degrees to radians (4); a formula, which Zuri has
        // not (5); times -1 (6); to a string as it is (7); plus 1 (8).
        (490, vec![(764, U(7)), (765, U(2))]),
        (500, vec![(682, U(2)), (681, F(2.0))]),
        (499, vec![]),
        (535, vec![]),
        (498, vec![(679, U(8))]),
        (498, vec![(679, U(1))]),
        (498, vec![(679, U(0))]),
        (514, vec![(682, U(2)), (681, F(0.017_453_3))]),
        (536, vec![]),
        (500, vec![(682, U(2)), (681, F(-1.0))]),
        (490, vec![]),
        (500, vec![(681, F(1.0))]),
        // A trim of both ends (9) and of the start (10); groups of the string and each
        // (11, 12); times 3, its value bound (13); times 3 (14); a group of times 2
        // thrice (15); a group of one that is not in the file and times 2 (16); a
        // string to 12 places (17).
        (532, vec![(746, U(3))]),
        (532, vec![]),
        (499, vec![]),
        (498, vec![(679, U(7))]),
        (498, vec![(679, U(9))]),
        (499, vec![]),
        (498, vec![(679, U(7))]),
        (498, vec![(679, U(10))]),
        (500, vec![(682, U(2)), (681, F(3.0))]),
        (447, vec![(586, U(681)), (588, D(vec![0, 0]))]),
        (500, vec![(682, U(2)), (681, F(3.0))]),
        (499, vec![]),
        (498, vec![(679, U(1))]),
        (498, vec![(679, U(1))]),
        (498, vec![(679, U(1))]),
        (499, vec![]),
        (498, vec![(679, U(99))]),
        (498, vec![(679, U(1))]),
        (490, vec![(764, U(1)), (765, U(12))]),
        // (And Rive's converter to a trigger (18), and its normalizer, times a half (19).)
        (504, vec![]),
        (515, vec![(682, U(2)), (681, F(0.5))]),
        (438, vec![(572, S("mode"))]),
        (445, vec![(578, S("idle"))]),
        (445, vec![(578, S("busy"))]),
        (438, vec![(572, S("none"))]),
        (435, vec![(557, S("vm"))]),
        (431, vec![(557, S("x"))]),
        (440, vec![(557, S("tint"))]),
        (443, vec![(557, S("label"))]),
        (448, vec![(557, S("on"))]),
        (502, vec![(557, S("go"))]),
        (439, vec![(557, S("mode")), (574, U(0))]),
        (436, vec![(557, S("rows"))]),
        (448, vec![(557, S("a/b"))]),
        (439, vec![(557, S("blank")), (574, U(1))]),
        (439, vec![(557, S("loose"))]),
        (437, vec![(566, U(0))]),
        (442, vec![(554, U(0)), (575, F(30.0))]),
        (426, vec![(554, U(1)), (555, C(0xff00_ff00))]),
        (433, vec![(554, U(2)), (561, S("hi"))]),
        (449, vec![(554, U(3)), (593, B(true))]),
        (432, vec![(554, U(5)), (560, U(7))]),
        (427, vec![]),
        (437, vec![(566, U(0))]),
        (442, vec![(554, U(0)), (575, F(99.0))]),
        (435, vec![(557, S("spare"))]),
    ];
    let bind = |key: u64, ids: &[u8], more: Vec<(u64, Rv)>| (447, [vec![(586, U(key)), (588, D(ids.to_vec()))], more].concat());
    // (And an enum of no values, one of no enum, a bool whose name has a "/", and in the instance an
    // item of a list, which is no value of a property, and the enum's value past its
    // last, which is its last.)
    // The artboard is of it. A Shape whose x is bound to the number (13: x) and its turn
    // too (15, in degrees), its fill's color to the color (37), a text's run to the string
    // (268); then what is said: the bool bound to a width (another kind), a bind through
    // a converter, one by names (of a path the file has no manifest of), one of a nested view model's (a path of three), a turn
    // bound back, and one of what nothing in the artboard holds; the number bound to a
    // place keyed by an animation; a color bound to a place and a number to a color; a
    // path from another view model (the spare one, which no artboard is of); and a state
    // machine's own (left to it). A color bound to a stop of a gradient that is half faded
    // (a stop of no color, which shows nothing) is the Bind's, its alpha halved (`mul`).
    let scene = |inside: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = model.clone();
        objects.push((1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]));
        objects.extend(inside);
        import_bytes("model.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let (source, notes) = scene(vec![
        (3, vec![(parent, U(0)), (13, F(70.0)), (14, F(50.0))]),
        bind(13, &[0, 0], vec![]),
        bind(15, &[0, 0], vec![]),
        bind(14, &[0, 1], vec![]),
        bind(14, &[1, 0], vec![]),
        bind(18, &[0, 6, 6, 0], vec![]),
        bind(18, &[0, 6, 6, 6, 0], vec![]),
        bind(18, &[0, 6, 6, 6, 6, 0], vec![]),
        // (Paths past what there is: through `x`, a number, to a place past 65,534, and five
        // levels down.)
        bind(18, &[0, 0, 0, 0], vec![]),
        bind(18, &[0, 6, 0x80, 0x80, 0x04], vec![]),
        bind(18, &[0, 6, 6, 6, 6, 6, 0], vec![]),
        (7, vec![(parent, U(1)), (20, F(40.0)), (21, F(40.0))]),
        bind(20, &[0, 3], vec![]),
        bind(21, &[0, 0], vec![(660, U(5))]),
        bind(21, &[0, 0], vec![(587, U(16))]),
        bind(21, &[0, 4, 0], vec![]),
        (20, vec![(parent, U(1))]),
        (18, vec![(parent, U(3)), (37, C(0xffff_0000))]),
        bind(37, &[0, 1], vec![]),
        bind(37, &[0, 0], vec![]),
        (2, vec![(parent, U(0))]),
        bind(15, &[0, 0], vec![(587, U(1))]),
        (3, vec![(parent, U(99))]),
        bind(13, &[0, 0], vec![]),
        (134, vec![(parent, U(0))]),
        (137, vec![(parent, U(7)), (274, F(20.0)), (279, U(0))]),
        (135, vec![(parent, U(7)), (272, U(8)), (268, S("III"))]),
        bind(268, &[0, 2], vec![]),
        (20, vec![(parent, U(1))]),
        (22, vec![(parent, U(10)), (46, F(0.5))]),
        (19, vec![(parent, U(11)), (38, C(0))]),
        bind(38, &[0, 1], vec![]),
        (31, vec![(55, S("move"))]),
        (25, vec![(51, U(1))]),
        (26, vec![(53, U(13))]),
        (30, vec![(70, F(70.0))]),
        (53, vec![(55, S("machine"))]),
        (473, vec![]),
        bind(636, &[0, 0], vec![]),
    ]);
    let properties = all(&source, "Property");
    assert_eq!(
        properties,
        [
            json!({ "type": "Property", "name": "x", "valueType": "number", "value": 30.0 }),
            json!({ "type": "Property", "name": "tint", "valueType": "color", "value": "#00ff00" }),
            json!({ "type": "Property", "name": "label", "valueType": "string", "value": "hi" }),
            json!({ "type": "Property", "name": "on", "valueType": "bool", "value": true }),
            json!({ "type": "Property", "name": "go", "valueType": "trigger" }),
            json!({ "type": "Property", "name": "mode", "valueType": "enum", "value": 1,
                "children": [{ "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }] }),
            // (`rows`, a view model (the same one), is its properties, each named after both, with
            // the values of the instance it holds: here none is said, so its view model's first.)
            json!({ "type": "Property", "name": "rows-x", "valueType": "number", "value": 30.0 }),
            json!({ "type": "Property", "name": "rows-tint", "valueType": "color", "value": "#00ff00" }),
            json!({ "type": "Property", "name": "rows-label", "valueType": "string", "value": "hi" }),
            json!({ "type": "Property", "name": "rows-on", "valueType": "bool", "value": true }),
            json!({ "type": "Property", "name": "rows-go", "valueType": "trigger" }),
            json!({ "type": "Property", "name": "rows-mode", "valueType": "enum", "value": 1,
                "children": [{ "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }] }),
            // (And `rows` of that, two levels down, with the values of the instance that holds:
            // its view model's first again; and three, and four. No deeper: a fifth `rows` is said.)
            json!({ "type": "Property", "name": "rows-rows-x", "valueType": "number", "value": 30.0 }),
            json!({ "type": "Property", "name": "rows-rows-tint", "valueType": "color", "value": "#00ff00" }),
            json!({ "type": "Property", "name": "rows-rows-label", "valueType": "string", "value": "hi" }),
            json!({ "type": "Property", "name": "rows-rows-on", "valueType": "bool", "value": true }),
            json!({ "type": "Property", "name": "rows-rows-go", "valueType": "trigger" }),
            json!({ "type": "Property", "name": "rows-rows-mode", "valueType": "enum", "value": 1,
                "children": [{ "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }] }),
            json!({ "type": "Property", "name": "rows-rows-rows-x", "valueType": "number", "value": 30.0 }),
            json!({ "type": "Property", "name": "rows-rows-rows-tint", "valueType": "color", "value": "#00ff00" }),
            json!({ "type": "Property", "name": "rows-rows-rows-label", "valueType": "string", "value": "hi" }),
            json!({ "type": "Property", "name": "rows-rows-rows-on", "valueType": "bool", "value": true }),
            json!({ "type": "Property", "name": "rows-rows-rows-go", "valueType": "trigger" }),
            json!({ "type": "Property", "name": "rows-rows-rows-mode", "valueType": "enum", "value": 1,
                "children": [{ "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }] }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-x", "valueType": "number", "value": 30.0 }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-tint", "valueType": "color", "value": "#00ff00" }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-label", "valueType": "string", "value": "hi" }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-on", "valueType": "bool", "value": true }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-go", "valueType": "trigger" }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-mode", "valueType": "enum", "value": 1,
                "children": [{ "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }] }),
            json!({ "type": "Property", "name": "rows-rows-rows-rows-a-b", "valueType": "bool", "value": false }),
            json!({ "type": "Property", "name": "rows-rows-rows-a-b", "valueType": "bool", "value": false }),
            json!({ "type": "Property", "name": "rows-rows-a-b", "valueType": "bool", "value": false }),
            json!({ "type": "Property", "name": "rows-a-b", "valueType": "bool", "value": false }),
            json!({ "type": "Property", "name": "a-b", "valueType": "bool", "value": false }),
        ],
        "{source}"
    );
    let binds = all(&source, "Bind");
    assert_eq!(
        binds,
        [
            json!({ "type": "Bind", "source": "label", "property": "text" }),
            json!({ "type": "Bind", "source": "tint", "property": "color" }),
            // (The stop of a gradient half faded: the color's alpha times a half.)
            json!({ "type": "Bind", "source": "tint", "property": "color", "mul": 0.5 }),
            // (Of a place an animation keys: written when `x` changes, as Rive's.)
            json!({ "type": "Bind", "source": "x", "property": "x", "whenChanged": true }),
            json!({ "type": "Bind", "source": "x", "property": "rotation", "mul": 180.0 / std::f64::consts::PI }),
            // (By a path of four, two levels down: `rows`' `rows`' `x`.)
            json!({ "type": "Bind", "source": "rows-rows-x", "property": "opacity" }),
            // (By a path of five, three levels down.)
            json!({ "type": "Bind", "source": "rows-rows-rows-x", "property": "opacity" }),
            // (By a path of six, four levels down.)
            json!({ "type": "Bind", "source": "rows-rows-rows-rows-x", "property": "opacity" }),
        ],
        "{source}"
    );
    assert_eq!(
        notes,
        [
            "binds back from what Zuri has turned (a turn in degrees, a dash's offset, a gradient's end, a range's end, a faded gradient's stop)",
            "binds by a name that is not one of the artboard's view model (no manifest gives it, or it is of a nested or a host's view model)",
            "binds of a view-model property that is a list, a view model, an artboard or a picture",
            "binds of a view-model property to what is of another kind (3)",
            // (And the three paths past what there is.)
            "binds of what is not a property of the artboard's own view model (a nested view model's) (4)",
            "binds of what is not in the document",
            "binds through a converter that Zuri has no Bind for (a formula, a range, an interpolator and the like)",
            "objects that nothing of their artboard holds",
            "view models that no artboard is of",
            // (Two of `rows` too, and two of each `rows` in that, three deep.)
            "view-model enums with no values (10)",
            "view-model properties that are view models, artboards, pictures and the like",
            // (And `rows`' `a/b`, and each deeper `rows`'.)
            "view-model properties with a / in their name (it is a -) (5)",
        ]
    );
    zuri_import::build(&source, &assets()).unwrap();
    // (A view model of a number and 16 view models, each itself: a million Properties five levels
    // down; brought in to 65,536 in all, and the rest said.)
    let selfish: Vec<_> = [(23, vec![]), (435, vec![(557, S("vm"))]), (431, vec![(557, S("x"))])]
        .into_iter()
        .chain((0..16).map(|n| (436, vec![(557, S(format!("p{n}").leak()))])))
        .chain([(1, vec![(7, F(10.0)), (8, F(10.0)), (583, U(0))])])
        .collect();
    let (grown, grown_notes) = import_bytes("selfish.riv", &riv_bytes(7, &[], &selfish)).unwrap();
    let count = all(&grown, "Property").len();
    assert!((1000..0x1_0000).contains(&count), "{count}");
    assert!(grown_notes.iter().any(|note| note.starts_with("view-model properties that are view models")), "{grown_notes:?}");
    // (A group's place bound back to the number, to it alone (1) and both ways (2), and
    // its size once (4: said). A nested artboard placed by its middle, whose place is
    // its group's, bound there. And another artboard of the view model: what is said of
    // the view model is said once.)
    let (back, notes) = scene(vec![
        (2, vec![(parent, U(0))]),
        bind(13, &[0, 0], vec![(587, U(1))]),
        bind(14, &[0, 0], vec![(587, U(2))]),
        bind(16, &[0, 0], vec![(587, U(4))]),
        (92, vec![(parent, U(0)), (197, U(1)), (13, F(50.0)), (14, F(30.0)), (4, S("badge"))]),
        bind(13, &[0, 0], vec![]),
        (1, vec![(4, S("Leaf")), (7, F(40.0)), (8, F(20.0)), (11, F(0.5)), (12, F(0.5))]),
        (1, vec![(4, S("Again")), (7, F(10.0)), (8, F(10.0)), (583, U(0))]),
    ]);
    assert_eq!(
        all(&back, "Bind"),
        [
            json!({ "type": "Bind", "source": "x", "property": "x" }),
            json!({ "type": "Bind", "source": "x", "property": "x", "direction": "toSource" }),
            json!({ "type": "Bind", "source": "x", "property": "y", "direction": "twoWay" }),
            json!({ "type": "Bind", "source": "x", "property": "scaleX" }),
        ]
    );
    assert!(back.contains(r#""name": "badge place""#) && all(&back, "NestedArtboard")[0].get("children").is_none(), "{back}");
    assert_eq!(
        notes,
        [
            "binds that write once (Zuri's writes every frame)",
            "fonts that no text that is drawn is in",
            "view models that no artboard is of",
            "view-model enums with no values (10)",
            "view-model properties that are view models, artboards, pictures and the like",
            "view-model properties with a / in their name (it is a -) (5)",
        ]
    );
    // Through converters: a run's text from the number by the group (plus 1, times 2,
    // then a string as the first says); another's from the string, made a string as it
    // is; a third's from the number so (to six places, as C++ writes a number); a
    // group's turn from the number in degrees (made radians, which Zuri turns back:
    // times one); the same turn bound back, and its place from the number turned over
    // as a bool: said. A run's text from the string trimmed at both ends; the same
    // trimmed at the start, the number to 12 places, the group's y through a converter
    // whose value is bound, and a fill's color made a string: said. Its scale across
    // through times 2 thrice, and up through a group whose first is not in the file.
    let (converted, notes) = scene(vec![
        (134, vec![(parent, U(0))]),
        (137, vec![(parent, U(1)), (274, F(20.0)), (279, U(0))]),
        (135, vec![(parent, U(1)), (272, U(2)), (268, S("III"))]),
        bind(268, &[0, 0], vec![(660, U(2))]),
        (135, vec![(parent, U(1)), (272, U(2)), (268, S("I"))]),
        bind(268, &[0, 2], vec![(660, U(7))]),
        (135, vec![(parent, U(1)), (272, U(2)), (268, S("I"))]),
        bind(268, &[0, 0], vec![(660, U(7))]),
        (135, vec![(parent, U(1)), (272, U(2)), (268, S("I"))]),
        bind(268, &[0, 2], vec![(660, U(11))]),
        (135, vec![(parent, U(1)), (272, U(2)), (268, S("I"))]),
        bind(268, &[0, 2], vec![(660, U(12))]),
        bind(268, &[0, 0], vec![(660, U(17))]),
        (2, vec![(parent, U(0))]),
        bind(15, &[0, 0], vec![(660, U(4))]),
        bind(13, &[0, 0], vec![(660, U(3))]),
        bind(14, &[0, 0], vec![(660, U(13))]),
        bind(16, &[0, 0], vec![(660, U(15))]),
        bind(17, &[0, 0], vec![(660, U(16))]),
        bind(15, &[0, 0], vec![(660, U(4)), (587, U(1))]),
        (3, vec![(parent, U(0))]),
        (20, vec![(parent, U(9))]),
        (18, vec![(parent, U(10))]),
        bind(37, &[0, 1], vec![(660, U(7))]),
    ]);
    let turn = 180.0 / std::f64::consts::PI * f64::from(0.017_453_3_f32);
    assert_eq!(
        all(&converted, "Bind"),
        [
            json!({ "type": "Bind", "source": "x", "property": "rotation", "mul": turn }),
            json!({ "type": "Bind", "source": "x", "property": "scaleX", "mul": 8.0 }),
            json!({ "type": "Bind", "source": "x", "property": "scaleY", "mul": 2.0 }),
            json!({ "type": "Bind", "source": "x", "property": "text", "mul": 2.0, "add": 2.0, "decimals": 2, "trimZeros": true, "commas": true }),
            json!({ "type": "Bind", "source": "label", "property": "text" }),
            json!({ "type": "Bind", "source": "x", "property": "text", "decimals": 6 }),
            json!({ "type": "Bind", "source": "label", "property": "text", "trim": true }),
        ]
    );
    assert!(notes.contains(&"binds back through a converter".to_string()), "{notes:?}");
    assert!(
        notes.contains(&"binds through a converter that Zuri has no Bind for (a formula, a range, an interpolator and the like) (3)".to_string()),
        "{notes:?}"
    );
    assert!(notes.contains(&"binds of a view-model property to what is of another kind (2)".to_string()), "{notes:?}");
    zuri_import::build(&converted, &assets()).unwrap();
    // (A file of two converters, a group of the other three times over, and times 2: 8.)
    let small = vec![
        (23, vec![]),
        (499, vec![]),
        (498, vec![(679, U(1))]),
        (498, vec![(679, U(1))]),
        (498, vec![(679, U(1))]),
        (500, vec![(682, U(2)), (681, F(2.0))]),
        (435, vec![]),
        (431, vec![(557, S("x"))]),
        (1, vec![(7, F(10.0)), (8, F(10.0)), (583, U(0))]),
        (2, vec![(parent, U(0))]),
        bind(16, &[0, 0], vec![(660, U(0))]),
    ];
    let (small, _) = import_bytes("small.riv", &riv_bytes(7, &[], &small)).unwrap();
    assert_eq!(all(&small, "Bind"), [json!({ "type": "Bind", "source": "x", "property": "scaleX", "mul": 8.0 })]);
    // A machine whose transition is taken where the number is over 5, the bool (found by
    // its name, through the file's manifest: path 7 is the name 1, "on"; after the paths a
    // section that is neither, a watermark) is not so, the trigger has fired (twice
    // over: as a value and as itself), the enum is its second, and the number is no more
    // than itself, the bool turned over is so, the number times 2 is over 10, the number
    // times -1 is under 3; one where the string is "#hi" (a `textValue`: a `value` that begins
    // with `#` is a color), one where the color is red, one
    // where the string is itself; and
    // others, on the number against the bool, on the bool being less than true, on a value against a
    // value, on the manifest's path read as a path of numbers, and on the number times 3
    // being 1: left out, and said. (The number times 3 over 1 is over a third, unrounded.)
    let names = [vec![0, 9, 2, 0, 2], b"zz".to_vec(), vec![1, 2], b"on".to_vec(), vec![1, 4, 1, 7, 1, 1], vec![2, 4, 1, 7, 1, 0]].concat();
    let side = |bindable: u64, key: u64, ids: &[u8], flags: u64| [(bindable, vec![]), bind(key, ids, vec![(587, U(flags))]), (479, vec![])];
    let mut machine = vec![
        (642, vec![]),
        (106, vec![(212, D(names.clone()))]),
        (1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]),
        (2, vec![(parent, U(0)), (4, S("pad"))]),
    ];
    machine.extend([(31, vec![(55, S("idle"))]), (53, vec![(138, S("machine"))]), (57, vec![]), (63, vec![]), (65, vec![(151, U(1))])]);
    machine.extend([(61, vec![(149, U(0))]), (65, vec![(151, U(5))]), (482, vec![(650, U(5))])]);
    machine.extend(side(473, 636, &[0, 0], 0));
    machine.extend([(484, vec![(652, F(5.0))]), (482, vec![(650, U(1))])]);
    machine.extend(side(472, 634, &[7], 16));
    machine.extend([(481, vec![(647, B(true))]), (482, vec![])]);
    machine.extend(side(503, 686, &[0, 4], 0));
    machine.extend([(505, vec![]), (482, vec![])]);
    machine.extend(side(503, 686, &[0, 4], 0));
    machine.extend([(593, vec![]), (482, vec![])]);
    machine.extend(side(474, 637, &[0, 5], 0));
    machine.extend([(485, vec![(653, U(1))]), (482, vec![(650, U(2))])]);
    machine.extend(side(473, 636, &[0, 0], 0));
    machine.extend(side(473, 636, &[0, 0], 0));
    let through =
        |bindable: u64, key: u64, property: u8, converter: u64| [(bindable, vec![]), bind(key, &[0, property], vec![(660, U(converter))]), (479, vec![])];
    machine.push((482, vec![]));
    machine.extend(through(472, 634, 3, 3));
    machine.extend([(481, vec![(647, B(true))]), (482, vec![(650, U(5))])]);
    machine.extend(through(473, 636, 0, 1));
    machine.extend([(484, vec![(652, F(10.0))]), (482, vec![(650, U(4))])]);
    machine.extend(through(473, 636, 0, 6));
    machine.extend([(484, vec![(652, F(3.0))]), (482, vec![(650, U(5))])]);
    machine.extend(through(473, 636, 0, 14));
    machine.extend([(484, vec![(652, F(1.0))]), (65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(side(471, 635, &[0, 2], 0));
    machine.push((486, vec![(654, S("#hi"))]));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(side(475, 638, &[0, 1], 0));
    machine.push((483, vec![(651, C(0xffff_0000))]));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(side(471, 635, &[0, 2], 0));
    machine.extend(side(471, 635, &[0, 2], 0));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(side(473, 636, &[0, 0], 0));
    machine.extend(side(472, 634, &[0, 3], 0));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![(650, U(4))])]);
    machine.extend(side(472, 634, &[0, 3], 0));
    machine.push((481, vec![(647, B(true))]));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![]), (473, vec![]), bind(636, &[0, 0], vec![]), (484, vec![]), (484, vec![])]);
    machine.extend([(65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(through(473, 636, 0, 14));
    machine.push((484, vec![(652, F(1.0))]));
    machine.extend([(65, vec![(151, U(5))]), (482, vec![])]);
    machine.extend(side(472, 634, &[7], 0));
    machine.push((481, vec![(647, B(true))]));
    // (And one that, as it starts (980: 2), sets the number to 4 and the bool on, each the
    // property it holds bound back; after a condition, on an input the machine has not.)
    machine.extend([(65, vec![(151, U(5))]), (68, vec![(155, U(0))])]);
    machine.extend([(473, vec![(636, F(4.0))]), bind(636, &[0, 0], vec![(587, U(1))]), (487, vec![(980, U(2))])]);
    machine.extend([(472, vec![(634, B(true))]), bind(634, &[0, 3], vec![(587, U(1))]), (487, vec![(980, U(2))])]);
    // (And states that blend by a number of the view model (Rive's BlendState1DViewModel): the
    // property just before each, bound to `x` (and back to the enum, which it does not read);
    // through a converter, said.)
    machine.extend([(473, vec![]), bind(636, &[0, 0], vec![]), bind(636, &[0, 5], vec![(587, U(1))]), (528, vec![]), (75, vec![(165, U(0))])]);
    machine.extend([(473, vec![]), bind(636, &[0, 0], vec![(660, U(8))]), (528, vec![]), (75, vec![(165, U(0))])]);
    // (And one whose property's only bind is back: it reads none, said.)
    machine.extend([(473, vec![]), bind(636, &[0, 0], vec![(587, U(1))]), (528, vec![]), (75, vec![(165, U(0))])]);
    // (And one that holds no property, its binds those of a transition's condition: said.)
    machine.extend([(61, vec![(149, U(0))]), (65, vec![(151, U(1))]), (482, vec![])]);
    machine.extend([bind(636, &[0, 0], vec![]), (528, vec![]), (75, vec![(165, U(0))])]);
    // (A way out of it that waits, which a blend cannot, and has a condition not imported:
    // left out, and its wait not said.)
    machine.extend([(65, vec![(151, U(1)), (152, U(4)), (160, U(500))]), (482, vec![])]);
    // A listener of the machine's, for a change of the enum (11, its path 0, 5): it turns
    // the bool on, adds 1 to the number (from itself through the converter that adds 1),
    // fires the trigger, and sets the string (which Zuri's Actions do not: said).
    machine.push((114, vec![(225, U(11)), (868, D(vec![0, 5]))]));
    machine.extend([(472, vec![(634, B(true))]), bind(634, &[0, 3], vec![(587, U(1))]), (487, vec![])]);
    machine.extend([(473, vec![]), bind(636, &[0, 0], vec![(587, U(1))]), bind(636, &[0, 0], vec![(660, U(8))]), (487, vec![])]);
    // (After the trigger's, a change with no property of its own, which is none.)
    machine.extend([(503, vec![]), bind(686, &[0, 4], vec![(587, U(1))]), (487, vec![]), (487, vec![])]);
    machine.extend([(471, vec![]), bind(635, &[0, 2], vec![(587, U(1))]), (487, vec![])]);
    // (And the pad brought to the pointer, which a change has none of: said.)
    machine.push((126, vec![(224, U(1))]));
    // (A listener of the newer kind, the enum's change an object of it: it would set the
    // bool to what it heard, and add to the number what the enum is plus 1, neither of
    // which Zuri's Actions do; it fires the trigger. And one for a change of the spare view
    // model's property, which is none of the artboard's: said, and left out.)
    machine.extend([(654, vec![]), (660, vec![(963, D(vec![0, 5]))])]);
    machine.extend([(472, vec![]), bind(634, &[0, 3], vec![(587, U(1))]), (487, vec![(453, U(1))])]);
    machine.extend([(473, vec![]), bind(636, &[0, 0], vec![(587, U(1))]), bind(636, &[0, 5], vec![(660, U(8))]), (487, vec![])]);
    machine.extend([(503, vec![]), bind(686, &[0, 4], vec![(587, U(1))]), (487, vec![])]);
    machine.extend([(114, vec![(225, U(11)), (868, D(vec![1, 0]))]), (503, vec![]), bind(686, &[0, 4], vec![(587, U(1))]), (487, vec![])]);
    // (And one for a click on what is no group, and the enum's change: the change is heard,
    // and it fires the trigger; its number back both ways would change nothing, and is said.)
    machine.extend([(654, vec![(224, U(99))]), (658, vec![(965, U(6))]), (660, vec![(963, D(vec![0, 5]))])]);
    machine.extend([(503, vec![]), bind(686, &[0, 4], vec![(587, U(1))]), (487, vec![]), (473, vec![]), bind(636, &[0, 0], vec![(587, U(2))]), (487, vec![])]);
    // (And one whose trigger goes back through the converter to a trigger, read on the way in
    // too: it fires all the same.)
    machine.extend([(654, vec![]), (660, vec![(963, D(vec![0, 5]))])]);
    machine.extend([(503, vec![]), bind(686, &[0, 4], vec![(587, U(1)), (660, U(18))]), bind(686, &[0, 4], vec![]), (487, vec![])]);
    // (And one that listens for nothing: said.)
    machine.push((654, vec![]));
    // (A transition that fires the trigger `go` (614), which the path before it names (643,
    // 920: the view model's fifth, by numbers): an Action that fires it.)
    let mut fires = model.clone();
    fires.extend([(1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]), (31, vec![(55, S("idle"))]), (53, vec![(138, S("m"))]), (57, vec![]), (63, vec![])]);
    fires.extend([(65, vec![(151, U(1))]), (643, vec![(920, D(vec![0, 4]))]), (614, vec![]), (61, vec![(149, U(0))])]);
    let (fired, said) = import_bytes("fires.riv", &riv_bytes(7, &[], &fires)).unwrap();
    let way = all(&fired, "Transition").remove(0);
    assert_eq!(way["children"], json!([{ "type": "Action", "input": "go", "action": "fire" }]), "{said:?}");
    assert!(!said.iter().any(|note| note.starts_with("StateMachineFireTrigger")), "{said:?}");
    // (One whose path names the number `x`, no trigger: left, and said.)
    let at = fires.iter().position(|o| o.0 == 643).unwrap();
    fires[at].1 = vec![(920, D(vec![0, 0]))];
    let (fired, said) = import_bytes("fires.riv", &riv_bytes(7, &[], &fires)).unwrap();
    assert!(all(&fired, "Transition")[0]["children"] == json!([]) && said.contains(&"StateMachineFireTrigger".to_string()), "{said:?}");
    let mut objects = model.clone();
    objects.extend(machine);
    let (machined, said) = import_bytes("machine.riv", &riv_bytes(7, &[], &objects)).unwrap();
    assert_eq!(
        all(&machined, "Listener"),
        [
            json!({ "type": "Listener", "event": "change", "with": "mode", "input": "on", "action": "set", "value": 1, "children": [
            { "type": "Action", "input": "x", "action": "add", "value": 1.0 },
            { "type": "Action", "input": "go", "action": "fire" }
        ] }),
            json!({ "type": "Listener", "event": "change", "with": "mode", "input": "go", "action": "fire" }),
            json!({ "type": "Listener", "event": "change", "with": "mode", "input": "go", "action": "fire" }),
            json!({ "type": "Listener", "event": "change", "with": "mode", "input": "go", "action": "fire" })
        ]
    );
    assert!(
        said.contains(
            &"listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported (3)"
                .to_string()
        ),
        "{said:?}"
    );
    assert!(said.contains(&"ListenerViewModelChange (5)".to_string()), "{said:?}");
    assert!(said.contains(&"what a listener for a change of the view model brings to the pointer (it has no pointer)".to_string()), "{said:?}");
    let blends: Vec<_> = all(&machined, "State").into_iter().filter(|state| state["kind"] == "blend").map(|state| state["input"].clone()).collect();
    assert_eq!(blends, [json!("x"), json!(null), json!(null), json!(null)]);
    assert!(said.contains(&"blend states by a view model's property that reads none of it".to_string()), "{said:?}");
    assert!(!said.iter().any(|note| note.starts_with("waits before a blend")), "{said:?}");
    assert!(said.contains(&"blend states by a view model's property that holds none".to_string()), "{said:?}");
    assert!(
        said.contains(&"blend states by a view model's property that is not a number read as it is (by a converter, or of another kind)".to_string()),
        "{said:?}"
    );
    let transitions = all(&machined, "Transition");
    assert_eq!(transitions.len(), 6, "{said:?} {transitions:?}");
    assert_eq!(
        transitions[5]["children"],
        json!([
            { "type": "Action", "input": "x", "action": "set", "value": 4.0 },
            { "type": "Action", "input": "on", "action": "set", "value": 1 }
        ])
    );
    assert_eq!(
        transitions[1]["children"],
        json!([
            { "type": "Condition", "input": "x", "op": "gt", "value": 5.0 },
            { "type": "Condition", "input": "on", "value": 0 },
            { "type": "Condition", "input": "go" },
            { "type": "Condition", "input": "go" },
            { "type": "Condition", "input": "mode", "op": "eq", "value": 1 },
            { "type": "Condition", "input": "x", "op": "le", "with": "x" },
            { "type": "Condition", "input": "on", "value": 0 },
            { "type": "Condition", "input": "x", "op": "gt", "value": 5.0 },
            { "type": "Condition", "input": "x", "op": "gt", "value": -3.0 },
            { "type": "Condition", "input": "x", "op": "gt", "value": 1.0 / 3.0 },
        ])
    );
    assert_eq!(transitions[2]["children"], json!([{ "type": "Condition", "input": "label", "op": "eq", "textValue": "#hi" }]));
    assert_eq!(transitions[3]["children"], json!([{ "type": "Condition", "input": "tint", "op": "eq", "value": "#ff0000" }]));
    assert_eq!(transitions[4]["children"], json!([{ "type": "Condition", "input": "label", "op": "eq", "with": "label" }]));
    assert!(said.contains(&"transitions with a condition that is not imported (7)".to_string()), "{said:?}");
    zuri_import::build(&machined, &assets()).unwrap();
    // Drawn: the box where the number puts it (30, not 70), in the color (green).
    let pixel_at = |source: &str, x: u32, y: u32| pixel(&render(source, 100, 100, 0.0), 100, x, y);
    assert_eq!((pixel_at(&source, 30, 50), pixel_at(&source, 70, 50)), ([0, 255, 0, 255], [0, 0, 0, 0]));
    // A round gradient's start bound would move its center and leave its radius (Rive's
    // is as wide as from its start to its end): said, not bound.
    let (source, notes) = scene(vec![(3, vec![(parent, U(0))]), (20, vec![(parent, U(1))]), (17, vec![(parent, U(2))]), bind(42, &[0, 0], vec![])]);
    assert!(notes.contains(&"binds of RadialGradient's startX".to_string()) && !source.contains("Bind"), "{notes:?}");
    // A Text's width (285) bound to the number, a box of its size (284: 2) placed by its corner:
    // the Text's Bind of `width`, which never writes nothing (`min`). Hidden (129: 1), it is set
    // in a group, which would have the bind: said, and the file is still one that builds.
    let text = |more: Vec<(u64, Rv)>| {
        vec![
            (134, [vec![(parent, U(0)), (284, U(2)), (285, F(100.0)), (286, F(50.0))], more].concat()),
            bind(285, &[0, 0], vec![]),
            (137, vec![(parent, U(1)), (274, F(40.0)), (279, U(0))]),
            (20, vec![(parent, U(2))]),
            (18, vec![(parent, U(3)), (37, C(0xffff_0000))]),
            (135, vec![(parent, U(1)), (272, U(2)), (268, S("III"))]),
        ]
    };
    let (source, notes) = scene(text(vec![]));
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(all(&source, "Bind"), [json!({ "type": "Bind", "source": "x", "property": "width", "min": 0.001 })], "{notes:?}");
    let (source, notes) = scene(text(vec![(129, U(1))]));
    zuri_import::build(&source, &assets()).unwrap();
    assert!(all(&source, "Bind").is_empty() && notes.iter().any(|n| n.starts_with("keys or binds of a Text's size")), "{notes:?}");
    // A joystick's handle (148, its `x`, 299) bound to the number: the Joystick's Bind of `handleX`.
    let (source, notes) = scene(vec![(148, vec![(parent, U(0))]), bind(299, &[0, 0], vec![])]);
    let stick = all(&source, "Joystick").remove(0);
    assert_eq!(stick["children"], json!([{ "type": "Bind", "source": "x", "property": "handleX" }]), "{notes:?}");
    // Rive's normalizer (19) is its operation on a bind that reads: x is half the number. On
    // one only back it is turned round (rive-runtime): said.
    let (source, notes) = scene(vec![(3, vec![(parent, U(0))]), bind(13, &[0, 0], vec![(660, U(19))]), bind(14, &[0, 0], vec![(660, U(19)), (587, U(1))])]);
    assert_eq!(all(&source, "Bind"), [json!({ "type": "Bind", "source": "x", "property": "x", "mul": 0.5 })]);
    assert!(notes.iter().any(|note| note.starts_with("binds through a converter that Zuri has no Bind for")), "{notes:?}");
    // A custom property (127, a number, of a group: place 2) bound only back to the number, as it
    // is, is that Property: an animation's keys of it (243) key `x`. So with a bool (129, 245) and
    // `on`, held. One bound from the number, one back through a converter (times 2), and one
    // back to the bool: said, and the keys of the first two too.
    let custom = |kind: u64, key: u64, ids: &[u8], more: Vec<(u64, Rv)>| [(kind, vec![(parent, U(1))]), bind(key, ids, more)];
    // (In a group of custom properties (548, place 2), which draws nothing, unsaid: the one
    // bound back is the Property; one that is not, said as it would be anywhere; and what is
    // no custom property (a Node), passed over and said.)
    let grouped = vec![
        (2, vec![(parent, U(0))]),
        (548, vec![(parent, U(1))]),
        (127, vec![(parent, U(2))]),
        bind(243, &[0, 0], vec![(587, U(1))]),
        (127, vec![(parent, U(2))]),
        (2, vec![(parent, U(2))]),
    ];
    let (source, notes) = scene(grouped);
    assert!(all(&source, "Property").iter().any(|property| property["name"] == "x") && notes.contains(&"CustomPropertyNumber".to_string()), "{notes:?}");
    assert!(notes.contains(&"Node".to_string()) && all(&source, "Node").len() == 1, "{notes:?}");
    assert!(!notes.iter().any(|note| note.starts_with("CustomPropertyGroup")), "{notes:?}");
    let mut objects = vec![(2, vec![(parent, U(0))])];
    // (Its own value, 3, Rive writes to the number as it starts: the Property starts with it.)
    objects.push((127, vec![(parent, U(1)), (243, F(3.0))]));
    objects.push(bind(243, &[0, 0], vec![(587, U(1))]));
    objects.extend(custom(129, 245, &[0, 3], vec![(587, U(1))]));
    // (Its own value false: `on`, true in the view model, starts false.)
    objects[3].1.push((245, B(false)));
    // (And the bool bound back once more, to itself, and once that writes once (5): said.)
    objects.extend([bind(245, &[0, 3], vec![(587, U(1))]), bind(245, &[0, 3], vec![(587, U(5))])]);
    objects.extend(custom(127, 243, &[0, 0], vec![]));
    objects.extend(custom(127, 243, &[0, 0], vec![(587, U(1)), (660, U(1))]));
    objects.extend(custom(127, 243, &[0, 3], vec![(587, U(1))]));
    objects.push((31, vec![(55, S("go")), (56, U(10)), (57, U(10))]));
    for (at, key) in [(2, 243), (4, 243), (5, 243)] {
        objects.extend([
            (25, vec![(51, U(at))]),
            (26, vec![(53, U(key))]),
            (30, vec![(67, U(0)), (68, U(1)), (70, F(5.0))]),
            (30, vec![(67, U(10)), (68, U(1)), (70, F(9.0))]),
        ]);
    }
    objects.extend([(25, vec![(51, U(3))]), (26, vec![(53, U(245))]), (84, vec![(67, U(4)), (181, B(true))])]);
    // (The bool keyed by numbers: said, as of a custom property.)
    objects.extend([(25, vec![(51, U(3))]), (26, vec![(53, U(245))]), (30, vec![(67, U(0)), (70, F(1.0))])]);
    // (A listener's change naming the custom number (place 2) as a nested input is none.)
    objects.extend([(53, vec![(138, S("m"))]), (57, vec![]), (63, vec![]), (114, vec![(224, U(1)), (225, U(2))]), (115, vec![(400, U(2))])]);
    let (source, notes) = scene(objects);
    assert!(all(&source, "Listener").iter().all(|l| l.get("input").is_none()), "{source}");
    assert_eq!(
        all(&source, "Track"),
        [
            json!({ "type": "Track", "target": "x", "property": "value", "children": [ { "type": "Key", "frame": 0.0, "value": 5.0 }, { "type": "Key", "frame": 10.0, "value": 9.0 } ] }),
            json!({ "type": "Track", "target": "on", "property": "value", "children": [ { "type": "Key", "frame": 4.0, "value": 1, "interp": "hold" } ] })
        ]
    );
    assert!(notes.contains(&"keys of CustomPropertyNumber propertyValue (2)".to_string()), "{notes:?}");
    assert!(notes.contains(&"binds of CustomPropertyNumber's propertyValue (3)".to_string()), "{notes:?}");
    assert!(notes.contains(&"keys of a custom property of another kind than its view model's".to_string()), "{notes:?}");
    assert!(
        notes.contains(&"custom properties bound back to two properties of the view model (the first is left as it is)".to_string())
            && notes.contains(&"binds of CustomPropertyBoolean's propertyValue".to_string()),
        "{notes:?}"
    );
    let x = all(&source, "Property").into_iter().find(|property| property["name"] == "x").expect(&source);
    let on = all(&source, "Property").into_iter().find(|property| property["name"] == "on").expect(&source);
    assert_eq!((&x["value"], &on["value"]), (&json!(3.0), &json!(false)), "{source}");
    // (So a color (592, its value 836) and a string (130, 246) bound back to `tint` and
    // `label`: their keys (KeyFrameColor 37, KeyFrameString 142) key those Properties. (A
    // bind takes no place: the string is the third.)
    let mut objects = vec![(2, vec![(parent, U(0))])];
    objects.extend(custom(592, 836, &[0, 1], vec![(587, U(1))]));
    objects.extend(custom(130, 246, &[0, 2], vec![(587, U(1))]));
    // (The color and the string with values of their own: `tint` and `label` start with them.)
    objects[1].1.push((836, C(0xff00_ebf5)));
    objects[3].1.push((246, S("#hey")));
    objects.push((31, vec![(55, S("go")), (56, U(10)), (57, U(10))]));
    objects.extend([
        (25, vec![(51, U(2))]),
        (26, vec![(53, U(836))]),
        (37, vec![(67, U(0)), (88, C(0xffff_0000))]),
        (37, vec![(67, U(10)), (88, C(0xff00_00ff))]),
    ]);
    objects.extend([(25, vec![(51, U(3))]), (26, vec![(53, U(246))]), (142, vec![(67, U(5)), (280, S("yo"))])]);
    let objects_tinted = objects.clone();
    let (source, notes) = scene(objects);
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(
        all(&source, "Track"),
        [
            json!({ "type": "Track", "target": "tint", "property": "value", "children": [
                { "type": "Key", "frame": 0.0, "value": "#ff0000", "interp": "hold" }, { "type": "Key", "frame": 10.0, "value": "#0000ff", "interp": "hold" } ] }),
            json!({ "type": "Track", "target": "label", "property": "value", "children": [ { "type": "Key", "frame": 5.0, "textValue": "yo", "interp": "hold" } ] })
        ]
    );
    assert!(!notes.iter().any(|note| note.contains("CustomProperty")), "{notes:?}");
    let label = all(&source, "Property").into_iter().find(|property| property["name"] == "label").expect(&source);
    let tint = all(&source, "Property").into_iter().find(|property| property["name"] == "tint").expect(&source);
    // (A string that begins with # is a `textValue`, and only that.)
    assert_eq!((&tint["value"], &label["textValue"], label.get("value")), (&json!("#00ebf5"), &json!("#hey"), None));
    // (In a blend of Rive's that resets (536: 2; asked for), that animation's color is laid
    // over what it is, not put back first: said.)
    let mut blended = model.clone();
    blended.push((1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]));
    blended.extend(objects_tinted.clone());
    blended.extend([
        (53, vec![(138, S("m"))]),
        (56, vec![(138, S("level"))]),
        (57, vec![]),
        (63, vec![]),
        (65, vec![(151, U(1))]),
        (76, vec![(167, U(0)), (536, U(2))]),
        (75, vec![(165, U(0))]),
    ]);
    let (_, notes) = import_bytes_with("blend.riv", &riv_bytes(7, &[], &blended), zuri_import::Options { rive_blend: true }).unwrap();
    let tinted = "blends stacked as Rive's, or direct, of animations that key a custom color (it is laid over what it is each frame, not faded from where it began nor put back first)";
    // (So for a direct blend of it (73, 77), Rive's blend asked for or not.)
    let mut direct = model.clone();
    direct.push((1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]));
    direct.extend(objects_tinted.clone());
    direct.extend([(53, vec![(138, S("m"))]), (57, vec![]), (63, vec![]), (65, vec![(151, U(1))]), (73, vec![]), (77, vec![(165, U(0)), (297, F(50.0))])]);
    let (_, direct_notes) = import_bytes("direct.riv", &riv_bytes(7, &[], &direct)).unwrap();
    assert!(direct_notes.contains(&tinted.to_string()), "{direct_notes:?}");
    assert!(notes.contains(&tinted.to_string()), "{notes:?}");
    // A host of the view model (583) holds three nested artboards: of `Kid`, which has no view
    // model of its own and binds a Node's opacity (18) to the number (`x`, 0) by its place, so
    // reads the host's; of `Own`, of the host's view model itself; and of `Kid` again, bound by a
    // path of its own (582) to `rows`, a view model of the host's. The first two share the host's
    // instance, as Rive hands it down: each Property bound into them both ways. The third shares
    // `rows`: bound from the host's properties of it.
    // (And of `Named`, of none, which reads `on` by its name (the manifest's path 7): it takes
    // the view model of what nests it, and is shared too.)
    let mut shared = model.clone();
    shared.extend([
        (642, vec![]),
        (106, vec![(212, D(names.clone()))]),
        (1, vec![(4, S("Host")), (7, F(100.0)), (8, F(100.0)), (583, U(0))]),
        (92, vec![(parent, U(0)), (4, S("kid")), (197, U(1))]),
        (92, vec![(parent, U(0)), (4, S("own")), (197, U(2))]),
        (92, vec![(parent, U(0)), (4, S("apart")), (197, U(1)), (582, D(vec![0, 6]))]),
        (92, vec![(parent, U(0)), (4, S("named")), (197, U(3))]),
        (1, vec![(4, S("Kid")), (7, F(10.0)), (8, F(10.0))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[0, 0], vec![]),
        (1, vec![(4, S("Own")), (7, F(10.0)), (8, F(10.0)), (583, U(0))]),
        (1, vec![(4, S("Named")), (7, F(10.0)), (8, F(10.0))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[7], vec![(587, U(16))]),
    ]);
    let (source, said) = import_bytes("shared.riv", &riv_bytes(7, &[], &shared)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let nests: Vec<(String, Vec<serde_json::Value>)> = all(&source, "NestedArtboard")
        .into_iter()
        .map(|nest| (nest["name"].as_str().unwrap().to_string(), nest["children"].as_array().cloned().unwrap_or_default()))
        .collect();
    let bound = |name: &str| nests.iter().find(|nest| nest.0 == name).map(|nest| nest.1.clone()).unwrap();
    let on = json!({ "type": "Bind", "source": "on", "into": "on", "direction": "twoWay" });
    assert!(bound("kid").contains(&on) && bound("own").contains(&on) && bound("named").contains(&on), "{nests:?}");
    // (What is of `rows`, in both, too.)
    assert!(bound("own").contains(&json!({ "type": "Bind", "source": "rows-x", "into": "rows-x", "direction": "twoWay" })), "{nests:?}");
    assert!(!said.iter().any(|note| note.starts_with("binds by a name that is not one of")), "{said:?}");
    // (Nested also in an artboard of the other view model, its hosts do not agree: it takes no
    // view model, and has a Property of its own for what it reads of a host's (`on`, Host's), bound
    // from Host, where it is, and not from Other, which has none: as in Rive, where each finds
    // it in what its host hands down.)
    // (A custom property with a value of its own in `Own`, bound back to `x`: Own starts as its
    // host has it, not with that value: said.)
    let mut owned = shared.clone();
    let at = owned.iter().position(|o| o.1.iter().any(|prop| prop.0 == 4 && matches!(&prop.1, S(name) if *name == "Own"))).unwrap() + 1;
    owned.splice(at..at, [(127, vec![(parent, U(0)), (243, F(3.0))]), bind(243, &[0, 0], vec![(587, U(1))])]);
    let (_, said) = import_bytes("owned.riv", &riv_bytes(7, &[], &owned)).unwrap();
    let copied = "custom properties with a value of their own in an artboard that a list copies or that shares its host's view model (each copy starts as its item or its host has it)";
    assert!(said.contains(&copied.to_string()), "{said:?}");
    let mut torn = shared.clone();
    torn.extend([(1, vec![(4, S("Other")), (7, F(10.0)), (8, F(10.0)), (583, U(1))]), (92, vec![(parent, U(0)), (4, S("there")), (197, U(3))])]);
    let (source, said) = import_bytes("torn.riv", &riv_bytes(7, &[], &torn)).unwrap();
    assert!(!said.iter().any(|note| note.starts_with("binds by a name that is not one of")), "{said:?}");
    let nested = |name: &str| all(&source, "NestedArtboard").into_iter().find(|nest| nest["name"] == name).unwrap();
    assert_eq!((nested("named")["children"].clone(), nested("there").get("children")), (json!([on]), None), "{source}");
    // (Through `Mid`, of none and reading nothing, nested in the host: `Deep` below it, reading
    // `on` by name, takes the host's model, and both are shared. Nested only by what is bound by
    // a path of its own, it takes none.)
    let mut deep = shared[..shared.len() - 3].to_vec();
    deep.extend([
        (1, vec![(4, S("Mid")), (7, F(10.0)), (8, F(10.0))]),
        (92, vec![(parent, U(0)), (4, S("deep")), (197, U(4))]),
        (1, vec![(4, S("Deep")), (7, F(10.0)), (8, F(10.0))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[7], vec![(587, U(16))]),
    ]);
    let at = model.len() + 6; // (`named`, after the manifest, the host and its three others)
    deep[at] = (92, vec![(parent, U(0)), (4, S("mid")), (197, U(3))]);
    let (source, said) = import_bytes("deep.riv", &riv_bytes(7, &[], &deep)).unwrap();
    let nest = |name: &str| all(&source, "NestedArtboard").into_iter().find(|nest| nest["name"] == name).unwrap();
    assert!(nest("mid")["children"].as_array().unwrap().contains(&on) && nest("deep")["children"].as_array().unwrap().contains(&on), "{said:?}");
    // (One with a view model of its own, even one not in the file (9), takes none from its host:
    // what it reads by name of the host's is a Property of its own, bound from it.)
    let mut stray = shared.clone();
    let at_named = stray.iter().rposition(|o| o.0 == 1).unwrap();
    stray[at_named] = (1, vec![(4, S("Named")), (7, F(10.0)), (8, F(10.0)), (583, U(9))]);
    let (source, said) = import_bytes("stray.riv", &riv_bytes(7, &[], &stray)).unwrap();
    let named = all(&source, "NestedArtboard").into_iter().find(|nest| nest["name"] == "named").unwrap();
    assert_eq!(named["children"], json!([on]), "{said:?}");
    // (Bound by a path to a number (0, 0), `Mid` has nothing handed down: `Deep`'s read is said.
    // By the path to `rows` (0, 6), a view model of the host's, `Mid` is of that view model, bound
    // both ways from the host's properties of `rows`, and `Deep` below it reads `on` there.)
    deep[at] = (92, vec![(parent, U(0)), (4, S("mid")), (197, U(3)), (582, D(vec![0, 0]))]);
    let (_, said) = import_bytes("deep.riv", &riv_bytes(7, &[], &deep)).unwrap();
    assert!(said.iter().any(|note| note.starts_with("binds by a name that is not one of")), "{said:?}");
    deep[at] = (92, vec![(parent, U(0)), (4, S("mid")), (197, U(3)), (582, D(vec![0, 6]))]);
    let (source, said) = import_bytes("deep.riv", &riv_bytes(7, &[], &deep)).unwrap();
    let rows_on = json!({ "type": "Bind", "source": "rows-on", "into": "on", "direction": "twoWay" });
    let nest = |name: &str| all(&source, "NestedArtboard").into_iter().find(|nest| nest["name"] == name).unwrap();
    assert!(nest("mid")["children"].as_array().unwrap().contains(&rows_on) && nest("deep")["children"].as_array().unwrap().contains(&on), "{said:?}");
    // (And `Mid`'s own `rows`, from the host's two levels down: `rows`' `rows`.)
    // (Its own `rows`' `rows` is three levels down in the host's, and its own three are four: bound
    // too. Its own four would be five: said, the third time.)
    assert!(said.contains(&"view-model properties that are view models, artboards, pictures and the like (3)".to_string()), "{said:?}");
    let deeper = json!({ "type": "Bind", "source": "rows-rows-on", "into": "rows-on", "direction": "twoWay" });
    let deepest = json!({ "type": "Bind", "source": "rows-rows-rows-on", "into": "rows-rows-on", "direction": "twoWay" });
    let fourth = json!({ "type": "Bind", "source": "rows-rows-rows-rows-on", "into": "rows-rows-rows-on", "direction": "twoWay" });
    let mid = nest("mid")["children"].as_array().unwrap().clone();
    assert!(mid.contains(&deeper) && mid.contains(&deepest) && mid.contains(&fourth), "{}", nest("mid"));
    assert!(bound("kid").iter().all(|bind| bind["direction"] == "twoWay") && bound("apart").contains(&rows_on), "{nests:?}");
    // (By a path of two names (the manifest's 8: `rows`, `x`), one of the host's view model reads
    // `x` of `rows`; and one of the other view model reads the host's `x` by its place (0, 0): a
    // Property of its own, bound from the host's.)
    let paths = [vec![0, 24, 6, 0, 2], b"zz".to_vec(), vec![1, 2], b"on".to_vec(), vec![2, 4], b"rows".to_vec(), vec![3, 1], b"x".to_vec()].concat();
    let paths = [paths, vec![4, 1], b"a".to_vec(), vec![5, 1], b"b".to_vec()].concat();
    // (And the manifest's 9: `rows`, `rows`, `x`, two levels down; and 10: `rows`, `a`, `b`, which
    // is not `rows`' `a/b`: a name's `/` is no step of a path.)
    let paths = [paths, vec![1, 18, 4, 7, 1, 1, 8, 2, 2, 3, 9, 3, 2, 2, 3, 10, 3, 2, 4, 5]].concat();
    let mut further = shared.clone();
    further[model.len() + 1] = (106, vec![(212, D(paths))]);
    // (In the host, after its others.)
    further.insert(model.len() + 7, (92, vec![(parent, U(0)), (4, S("deep2")), (197, U(4))]));
    further.insert(model.len() + 8, (92, vec![(parent, U(0)), (4, S("spare")), (197, U(5))]));
    further.extend([
        (1, vec![(4, S("Deep2")), (7, F(10.0)), (8, F(10.0)), (583, U(0))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[8], vec![(587, U(16))]),
        bind(13, &[9], vec![(587, U(16))]),
        bind(14, &[10], vec![(587, U(16))]),
        (1, vec![(4, S("Spare")), (7, F(10.0)), (8, F(10.0)), (583, U(1))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[0, 0], vec![]),
    ]);
    // (With the spare view model given `on` and `x` of its own: `Named` nested in Host and in Other
    // binds `on` from each, and `Spare`, of it, reads Host's `x` by place under a name of its own.)
    let mut both = model.clone();
    both.extend([(448, vec![(557, S("on"))]), (431, vec![(557, S("x"))]), (642, vec![]), (106, vec![(212, D(names.clone()))])]);
    both.extend([
        (1, vec![(4, S("Host")), (7, F(100.0)), (8, F(100.0)), (583, U(0))]),
        (92, vec![(parent, U(0)), (4, S("n1")), (197, U(2))]),
        (92, vec![(parent, U(0)), (4, S("sp")), (197, U(3))]),
        (1, vec![(4, S("Other")), (7, F(100.0)), (8, F(100.0)), (583, U(1))]),
        (92, vec![(parent, U(0)), (4, S("n2")), (197, U(2))]),
        (1, vec![(4, S("Named")), (7, F(10.0)), (8, F(10.0))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[7], vec![(587, U(16))]),
        (1, vec![(4, S("Spare")), (7, F(10.0)), (8, F(10.0)), (583, U(1))]),
        (2, vec![(parent, U(0))]),
        bind(18, &[0, 0], vec![]),
    ]);
    let (source, said) = import_bytes("both.riv", &riv_bytes(7, &[], &both)).unwrap();
    let nested = |name: &str| all(&source, "NestedArtboard").into_iter().find(|nest| nest["name"] == name).unwrap()["children"].clone();
    assert!(nested("n1").as_array().unwrap().contains(&on) && nested("n2").as_array().unwrap().contains(&on), "{said:?}");
    let host_x = nested("sp").as_array().unwrap().iter().find(|bind| bind["source"] == "x").cloned().unwrap_or_else(|| panic!("{said:?}"));
    assert!(host_x["into"] != "x" && host_x["into"].as_str().unwrap().starts_with('x'), "{host_x}");
    let (source, said) = import_bytes("further.riv", &riv_bytes(7, &[], &further)).unwrap();
    let binds = all(&source, "Bind");
    assert!(binds.iter().any(|bind| bind["source"] == "rows-x" && bind["property"] == "opacity"), "{said:?}");
    assert!(binds.iter().any(|bind| bind["source"] == "rows-rows-x" && bind["property"] == "x"), "{said:?}");
    assert!(!binds.iter().any(|bind| bind["property"] == "y") && said.iter().any(|note| note.starts_with("binds by a name that is not one of")), "{said:?}");
    assert!(binds.iter().any(|bind| bind["source"] == "x" && bind["into"] == "x"), "{said:?}");
    assert!(all(&source, "Bind").iter().any(|bind| bind["source"] == "x" && bind["property"] == "opacity"), "Kid reads its own copy of it: {said:?}");
}

#[test]
fn a_rive_file_comes_in_with_its_layouts() {
    use serde_json::json;
    use Rv::{B, C, F, S, U};
    let parent = 5;
    let points = |key: u64, units: u64, value: f32| [(key, F(value)), (units, U(1))];
    // (A fill of what is at `of`, itself at `at`, and its color.)
    let paint = |of: u64, at: u64, color: u32| [(20, vec![(parent, U(of))]), (18, vec![(parent, U(at)), (37, C(color))])];
    // An artboard of 200 by 100 that lays out a row, its children at the right, in the
    // middle down (alignment 5: B takes the room to spare all the same), 5 apart, 10 in from each side. In it: `A`, 40 by 20, red, its corners
    // rounded 4, clipping (2 to 5); `B`, filling the room along, 20 tall, blue, holding a
    // green dot 3 across and 4 down from its corner, 7 across of its own (6 to 13); `C`, 10 by 10 and white,
    // placed absolutely 5 across and 6 down, 20 across of its own, with a margin (14 to
    // 17); `D`, absolute, as wide as a share of the room (18, 19); and a yellow dot of the
    // artboard's own, at (150, 90) (20 to 23).
    let mut objects = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))])];
    let mut style = vec![(parent, U(0)), (632, U(5))];
    style.extend(points(498, 625, 5.0));
    for (key, units) in [(512, 617), (513, 618), (514, 619), (515, 620)] {
        style.extend(points(key, units, 10.0));
    }
    objects.push((420, style));
    objects.extend([(409, vec![(parent, U(0)), (4, S("A")), (7, F(40.0)), (8, F(20.0)), (196, B(true))]), (420, vec![(parent, U(2)), (640, F(4.0))])]);
    objects.extend(paint(2, 4, 0xffff_0000));
    objects.extend([(409, vec![(parent, U(0)), (4, S("B")), (7, F(1.0)), (8, F(20.0)), (13, F(7.0))]), (420, vec![(parent, U(6)), (655, U(1))])]);
    objects.extend(paint(6, 8, 0xff00_00ff));
    objects.extend([(3, vec![(parent, U(6)), (13, F(3.0)), (14, F(4.0))]), (7, vec![(parent, U(10)), (20, F(2.0)), (21, F(2.0))])]);
    objects.extend(paint(10, 12, 0xff00_ff00));
    let mut absolute = vec![(parent, U(14)), (597, U(2))];
    absolute.extend(points(516, 621, 5.0));
    absolute.extend(points(518, 623, 6.0));
    absolute.extend(points(508, 613, 3.0));
    objects.extend([(409, vec![(parent, U(0)), (4, S("C")), (7, F(10.0)), (8, F(10.0)), (13, F(20.0))]), (420, absolute)]);
    objects.extend(paint(14, 16, 0xffff_ffff));
    objects.extend([(409, vec![(parent, U(0)), (7, F(50.0)), (8, F(10.0))]), (420, vec![(parent, U(18)), (597, U(2)), (607, U(2))])]);
    objects.extend([(3, vec![(parent, U(0)), (13, F(150.0)), (14, F(90.0))]), (7, vec![(parent, U(20)), (20, F(2.0)), (21, F(2.0))])]);
    objects.extend(paint(20, 22, 0xffff_ff00));
    // (And B is clipped to its dot (24).)
    objects.push((42, vec![(parent, U(6)), (92, U(10))]));
    let read = |minor: u8| {
        let mut bytes = riv_bytes(7, &[], &objects);
        bytes[5] = minor;
        import_bytes("laid.riv", &bytes).unwrap()
    };
    let (source, notes) = read(0);
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(notes, ["lengths of layouts that are shares of the room (percent)"]);
    let b = &all(&source, "Layout")[4];
    assert!(b["children"].as_array().unwrap().iter().any(|o| o["type"] == "Clip"), "{b}");
    // (B fills the room along, and shrinks where its line is too long, as Rive's does.)
    assert_eq!((&b["grow"], &b["shrink"]), (&json!(1.0), &json!(1.0)), "{b}");
    let root = &all(&source, "Layout")[0];
    assert_eq!(
        (&root["width"], &root["height"], &root["justify"], &root["alignItems"], &root["gap"], &root["paddingLeft"], &root["paddingBottom"]),
        (&json!(200.0), &json!(100.0), &json!("end"), &json!("center"), &json!(5.0), &json!(10.0), &json!(10.0))
    );
    // Drawn as Rive draws them (the first on top), laid out in the order of the file.
    let kids: Vec<_> = root["children"].as_array().unwrap().iter().map(|o| (o["name"].as_str().unwrap_or(""), o.get("absolute").is_some())).collect();
    assert_eq!(kids, [("", true), ("", true), ("C", true), ("A", false), ("B", false)]);
    let a = &all(&source, "Layout")[3];
    assert_eq!((&a["radius"], a["children"].as_array().unwrap().last()), (&json!(4.0), Some(&json!({ "type": "Clip", "source": "A" }))));
    // A at (10, 40), B growing from 55 to 190 at the same height; B's dot from its corner;
    // C absolute at (5, 6) (its own place does not count in a file before 7.3); the dot.
    let at = |source: &str, x: u32, y: u32| pixel(&render(source, 200, 100, 0.0), 200, x, y);
    // (B's blue is clipped to its dot, which covers it.)
    let (red, green, white, yellow) = ([255, 0, 0, 255], [0, 255, 0, 255], [255, 255, 255, 255], [255, 255, 0, 255]);
    assert_eq!(
        [at(&source, 30, 50), at(&source, 100, 50), at(&source, 188, 50), at(&source, 58, 44), at(&source, 10, 11), at(&source, 150, 90)],
        [red, [0, 0, 0, 0], [0, 0, 0, 0], green, white, yellow]
    );
    assert_eq!((at(&source, 52, 50), at(&source, 30, 38)), ([0, 0, 0, 0], [0, 0, 0, 0]));
    // In a file of 7.3, a layout's own place counts: C is 20 further across, B 7.
    let (later, _) = read(3);
    assert_eq!((at(&later, 30, 11), at(&later, 10, 11), at(&later, 58, 44), at(&later, 65, 44)), (white, [0, 0, 0, 0], [0, 0, 0, 0], green));
    // An artboard of 100 by 100 laying out a column, its children at the top right (2): its
    // one, 20 tall, fills it across. (At the start along, which is Zuri's own: not said.)
    // Its style (3) is the artboard's to hold, and the layout's by its `styleId`: it fills
    // the room across, its corners rounded 3. Beside it a layout placed absolutely (6, 7),
    // which does not keep the other from stretching.
    let boxes = vec![
        (23, vec![]),
        (1, vec![(7, F(100.0)), (8, F(100.0))]),
        (420, vec![(parent, U(0)), (598, U(0)), (632, U(2))]),
        (409, vec![(parent, U(0)), (7, F(20.0)), (8, F(20.0)), (494, U(3))]),
        (420, vec![(parent, U(0)), (655, U(1)), (640, F(3.0))]),
        (20, vec![(parent, U(2))]),
        (18, vec![(parent, U(4)), (37, C(0xffff_0000))]),
        (409, vec![(parent, U(0)), (7, F(10.0)), (8, F(10.0))]),
        (420, vec![(parent, U(6)), (597, U(2)), (516, F(0.0)), (621, U(1)), (518, F(50.0)), (623, U(1))]),
    ];
    let (column, _) = import_bytes("column.riv", &riv_bytes(7, &[], &boxes)).unwrap();
    let root = &all(&column, "Layout")[0];
    assert_eq!((&root["flow"], &root["alignItems"], root.get("justify")), (&json!("column"), &json!("stretch"), None));
    assert_eq!(all(&column, "Layout")[2]["radius"], json!(3.0));
    assert_eq!((pixel(&render(&column, 100, 100, 0.0), 100, 90, 10), pixel(&render(&column, 100, 100, 0.0), 100, 10, 10)), (red, red));
    // Keyed: of the one placed absolutely (6, its style 7), its width (7) and opacity (18) are
    // its own, and its place by its left side (516) is its `x`; one placed against its right
    // (517) alone (8, 9) is placed by `x` taken away. The width of one that fills (2) is
    // said; a side in no unit (518 of 3), which Yoga leaves unset, is passed over.
    // (And one placed by its left side as a share of the room (10, 11): its keys are said; one
    // whose width is auto (12, 13: 607 is 3), which Yoga sizes to what it holds: its width is
    // not given, and its keys are said; one placed by its left side whose style the artboard
    // holds and it names by `styleId` (14, 15): keyed as its own. A key of how a layout is
    // placed (597) is said, unlike a key of a side in no unit.)
    let mut keyed = boxes.clone();
    keyed.extend([(409, vec![(parent, U(0)), (7, F(10.0)), (8, F(10.0))]), (420, vec![(parent, U(8)), (597, U(2)), (517, F(5.0)), (622, U(1))])]);
    keyed.extend([(409, vec![(parent, U(0)), (7, F(10.0)), (8, F(10.0))]), (420, vec![(parent, U(10)), (597, U(2)), (516, F(0.5)), (621, U(2))])]);
    keyed.extend([
        (409, vec![(parent, U(0)), (7, F(10.0)), (8, F(10.0))]),
        (420, vec![(parent, U(12)), (597, U(2)), (607, U(3)), (516, F(0.0)), (621, U(1)), (518, F(0.0)), (623, U(1))]),
    ]);
    keyed.extend([(409, vec![(parent, U(0)), (7, F(10.0)), (8, F(10.0)), (494, U(15))]), (420, vec![(parent, U(0)), (597, U(2)), (516, F(1.0)), (621, U(1))])]);
    keyed.push((31, vec![(55, S("go")), (56, U(10)), (57, U(10))]));
    let keys =
        [(6, 7, 30.0), (6, 18, 0.5), (7, 516, 20.0), (9, 517, 8.0), (2, 7, 40.0), (3, 518, 3.0), (11, 516, 0.2), (12, 7, 30.0), (15, 516, 7.0), (3, 597, 2.0)];
    for (object, property, value) in keys {
        keyed.extend([(25, vec![(51, U(object))]), (26, vec![(53, U(property))]), (30, vec![(70, F(value))])]);
    }
    let (source, notes) = import_bytes("keyed.riv", &riv_bytes(7, &[], &keyed)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let tracks: Vec<_> = all(&source, "Track").iter().map(|track| (track["property"].clone(), track["children"][0]["value"].clone())).collect();
    let x = |v: f64| (json!("x"), json!(v));
    assert_eq!(tracks, [(json!("width"), json!(30.0)), (json!("opacity"), json!(0.5)), x(20.0), x(-8.0), x(7.0)]);
    assert_eq!(
        notes,
        [
            "keys of LayoutComponent width (2)",
            "keys of LayoutComponentStyle positionLeft",
            "keys of LayoutComponentStyle positionTypeValue",
            "lengths of layouts that are shares of the room (percent)"
        ]
    );
    assert_eq!(all(&source, "Layout").iter().filter(|layout| layout["width"] == json!(10.0)).count(), 4, "the auto one has none: {source}");
    // (Its side's units keyed too (621), a key of its side is said.)
    let mut units = boxes.clone();
    units.push((31, vec![(55, S("go")), (56, U(10)), (57, U(10))]));
    for (object, property, value) in [(7, 516, 20.0), (7, 621, 2.0)] {
        units.extend([(25, vec![(51, U(object))]), (26, vec![(53, U(property))]), (30, vec![(70, F(value))])]);
    }
    let (source, notes) = import_bytes("units.riv", &riv_bytes(7, &[], &units)).unwrap();
    assert!(all(&source, "Track").is_empty() && notes.contains(&"keys of LayoutComponentStyle positionLeft".to_string()), "{notes:?}");
}

#[test]
fn a_rive_file_comes_in_with_its_solos_switched() {
    use serde_json::json;
    use Rv::{C, F, S, U};
    let parent = 5;
    // A Solo (1) of a red box at (25, 50) (2 to 5) and a blue one at (75, 50) (6 to 9),
    // showing the red; an animation of ten frames a second keys which it shows: the red
    // at 0, the blue at 5.
    let boxed = |of: u64, x: f32, color: u32| {
        [
            (3, vec![(parent, U(1)), (13, F(x)), (14, F(50.0))]),
            (7, vec![(parent, U(of)), (20, F(20.0)), (21, F(20.0))]),
            (20, vec![(parent, U(of))]),
            (18, vec![(parent, U(of + 2)), (37, C(color))]),
        ]
    };
    let mut objects = vec![(23, vec![]), (1, vec![(7, F(100.0)), (8, F(100.0))]), (147, vec![(parent, U(0)), (296, U(2))])];
    objects.extend(boxed(2, 25.0, 0xffff_0000));
    objects.extend(boxed(6, 75.0, 0xff00_00ff));
    objects.extend([(31, vec![(55, S("switch")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(1))]), (26, vec![(53, U(296))])]);
    objects.extend([(50, vec![(67, U(0)), (122, U(2))]), (50, vec![(67, U(5)), (122, U(6))])]);
    let (source, notes) = import_bytes("solo.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    // It holds both (the blue first, as Zuri draws the last on top), and shows the second,
    // the red; its keys say the red (2), then the blue (1).
    let solo = all(&source, "Node").into_iter().find(|o| o.get("solo").is_some()).unwrap();
    assert_eq!((&solo["solo"], solo["children"].as_array().map(Vec::len)), (&json!(2), Some(2)));
    let track = &all(&source, "Track")[0];
    assert_eq!(
        (&track["property"], track["children"].as_array().unwrap().iter().map(|key| key["value"].clone()).collect::<Vec<_>>()),
        (&json!("solo"), vec![json!(2), json!(1)])
    );
    let at = |seconds: f32, x: u32| pixel(&render(&source, 100, 100, seconds), 100, x, 50);
    assert_eq!((at(0.0, 25), at(0.0, 75), at(0.6, 25), at(0.6, 75)), ([255, 0, 0, 255], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 255, 255]));
    // (Between the keys it holds the first.)
    assert_eq!(at(0.3, 25), [255, 0, 0, 255]);
    // (A key of 296 on what is no Solo, the red box, switches nothing: said as a key.)
    objects.extend([(25, vec![(51, U(2))]), (26, vec![(53, U(296))]), (50, vec![(122, U(6))])]);
    let (source, notes) = import_bytes("solo.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    assert_eq!(notes, ["keys of Shape activeComponentId"]);
}

#[test]
fn a_rive_file_comes_in_with_its_component_lists() {
    use serde_json::json;
    use Rv::{C, D, F, S, U};
    let parent = 5;
    // A view model "Host" with a list "rows" (0), its instance's list of `listed` items, each
    // a view model and its instance: two of "Row" (1, 2), or others; "Row" of a number "w" and a color
    // "tint", an enum "size" of two values and a string "label", red, the first and "#1"
    // (a string, though it begins as a color does) in its first instance and blue and one
    // past the last in its second; "Row" hugs what it holds when `hugs`, and
    // "Host" then holds a Row of its own too; the list is bound through a converter when
    // `converted`, and a Shape's x to the list.
    let file = |listed: &[(u64, u64)], hugs: bool, converted: bool, more: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![(23, vec![]), (438, vec![(572, S("size"))]), (445, vec![(578, S("s"))]), (445, vec![(578, S("l"))])];
        objects.extend([(435, vec![(557, S("Host"))]), (434, vec![(557, S("rows"))])]);
        objects.extend([(437, vec![(566, U(0))]), (441, vec![(554, U(0))])]);
        objects.extend(listed.iter().map(|(model, n)| (427, vec![(549, U(*model)), (550, U(*n))])));
        objects.extend([
            (435, vec![(557, S("Row"))]),
            (431, vec![(557, S("w"))]),
            (440, vec![(557, S("tint"))]),
            (439, vec![(557, S("size")), (574, U(0))]),
            (443, vec![(557, S("label"))]),
        ]);
        for (w, tint, size) in [(1.0, 0xffff_0000, 0), (2.0, 0xff00_00ff, 7)] {
            objects.extend([(437, vec![(566, U(1))]), (442, vec![(554, U(0)), (575, F(w))]), (426, vec![(554, U(1)), (555, C(tint))])]);
            objects.push((432, vec![(554, U(2)), (560, U(size))]));
            if size == 0 {
                objects.push((433, vec![(554, U(3)), (561, S("#1"))]));
            }
        }
        // An artboard of 100 by 100 of "Host" that lays out a column, 5 apart: in it the
        // list, bound to "rows".
        objects.extend([
            (1, vec![(4, S("Host")), (7, F(100.0)), (8, F(100.0)), (583, U(0))]),
            (420, vec![(parent, U(0)), (598, U(0)), (499, F(5.0)), (626, U(1))]),
            (559, vec![(parent, U(0)), (4, S("rows"))]),
            (447, [vec![(586, U(800)), (588, D(vec![0, 0]))], converted.then_some((660, U(0))).into_iter().collect()].concat()),
        ]);
        if converted {
            objects.extend([(3, vec![(parent, U(0))]), (447, vec![(586, U(13)), (588, D(vec![0, 0]))])]);
        }
        if hugs {
            objects.push((92, vec![(parent, U(0)), (197, U(1))]));
        }
        // An artboard of 40 by 20 of "Row", all of it its tint.
        objects.extend([
            (1, vec![(4, S("Row")), (7, F(40.0)), (8, F(20.0)), (583, U(1))]),
            (3, vec![(parent, U(0)), (13, F(20.0)), (14, F(10.0))]),
            (7, vec![(parent, U(1)), (20, F(40.0)), (21, F(20.0))]),
            (20, vec![(parent, U(1))]),
            (18, vec![(parent, U(3)), (37, C(0xff00_0000))]),
            (447, vec![(586, U(37)), (588, D(vec![1, 1]))]),
        ]);
        objects.extend(more);
        if hugs {
            let row = objects.iter().rposition(|o| o.0 == 1).unwrap();
            objects[row].1.push((494, U(5)));
            objects.push((420, vec![(parent, U(0)), (655, U(2))]));
        }
        import_bytes("list.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let rows = [(1, 0), (1, 1)];
    // (A custom property of Row with a value of its own (3) bound back to `w`: each copy starts
    // with its item's: said.)
    let custom = vec![(127, vec![(5, U(0)), (243, F(3.0))]), (447, vec![(586, U(243)), (588, D(vec![1, 0])), (587, U(1))])];
    let (_, notes) = file(&rows, false, false, custom);
    let copied = "custom properties with a value of their own in an artboard that a list copies or that shares its host's view model (each copy starts as its item or its host has it)";
    assert!(notes.contains(&copied.to_string()), "{notes:?}");
    let (source, notes) = file(&rows, false, false, vec![]);
    zuri_import::build(&source, &assets()).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    // The list is two copies of "Row", each starting with its item's values, one under the
    // other, 5 apart.
    let list = &all(&source, "NestedArtboard")[0];
    assert_eq!((&list["artboard"], &list["count"], &list["flow"], &list["gap"]), (&json!("Row"), &json!(2), &json!("column"), &json!(5.0)));
    let start = |copy: u64, into: &str, value: serde_json::Value| json!({ "type": "Start", "copy": copy, "into": into, "value": value });
    assert_eq!(
        list["children"],
        json!([
            start(1, "w", json!(1.0)),
            start(1, "tint", json!("#ff0000")),
            start(1, "size", json!(0)),
            json!({ "type": "Start", "copy": 1, "into": "label", "textValue": "#1" }),
            start(2, "w", json!(2.0)),
            start(2, "tint", json!("#0000ff")),
            start(2, "size", json!(1)),
            start(2, "label", json!(""))
        ])
    );
    let at = |x: u32, y: u32| pixel(&render(&source, 100, 100, 0.0), 100, x, y);
    assert_eq!([at(10, 10), at(10, 22), at(10, 35), at(10, 50)], [[255, 0, 0, 255], [0, 0, 0, 0], [0, 0, 255, 255], [0, 0, 0, 0]]);
    // Items of two view models are said, and the list is left out.
    let (mixed, notes) = file(&[(1, 0), (1, 1), (0, 0)], false, false, vec![]);
    assert_eq!(notes, ["component lists of items of several view models, or of one no artboard is of"]);
    assert!(all(&mixed, "NestedArtboard").is_empty());
    // A list through a converter is said, and left out; copies of an artboard that hugs
    // what it holds, and a nested one, are as big as it is: said.
    assert_eq!(
        file(&rows, false, true, vec![]).1,
        [
            "ArtboardComponentList",
            "binds of a view-model property that is a list, a view model, an artboard or a picture",
            "component lists of a list that is not the artboard's own view model's, or through a converter"
        ]
    );
    assert_eq!(file(&rows, true, false, vec![]).1, ["nested artboards that hug what they hold (Zuri's are as big as their artboard) (2)"]);
    // A list of its own artboard would never end, nor would one past the 4096 nested
    // artboards an instance may hold: said, and left out.
    let endless = ["component lists of an artboard that holds them, itself or through others (it would never end)"];
    let (own, notes) = file(&[(0, 0)], false, false, vec![]);
    assert_eq!(notes, endless);
    assert!(all(&own, "NestedArtboard").is_empty());
    // So would one of an artboard that nests the list's own; a list in a row is a list
    // (Row's is bound to nothing: said).
    assert_eq!(file(&rows, false, false, vec![(92, vec![(parent, U(0)), (197, U(0))])]).1, endless);
    let (inner, notes) = file(&rows, false, false, vec![(559, vec![(parent, U(0))])]);
    assert_eq!((notes, all(&inner, "NestedArtboard").len()), (vec!["ArtboardComponentList".to_string()], 1));
    assert_eq!(file(&[(1, 0); 4097], false, false, vec![]).1, ["nested artboards past the 4096 that one instance may hold"]);
    // A nested artboard that is not made (Row's of itself, said) is no ring for the list.
    let (kept, notes) = file(&rows, false, false, vec![(92, vec![(parent, U(0)), (197, U(1))])]);
    assert_eq!((notes, all(&kept, "NestedArtboard").len()), (vec!["nested artboards of an artboard that holds them (it would never end)".to_string()], 1));
    // A Row that nests 8 deep (artboards 2 to 9, each nesting the next) is too deep in a list.
    let mut deep = vec![(92, vec![(parent, U(0)), (197, U(2))])];
    for board in 2..10 {
        deep.push((1, vec![(7, F(10.0)), (8, F(10.0))]));
        if board < 9 {
            deep.push((92, vec![(parent, U(0)), (197, U(board + 1))]));
        }
    }
    assert_eq!(file(&rows, false, false, deep).1, ["nested artboards more than 8 deep (Zuri makes none below that)"]);
}

#[test]
fn a_rive_file_says_its_scripts_are_left_out() {
    use Rv::{F, S};
    // Two scripts (Luau bytecode that Rive signs) beside an artboard: said, once each.
    let objects = [(23, vec![]), (529, vec![(4, S("grid"))]), (529, vec![(4, S("more"))]), (1, vec![(7, F(10.0)), (8, F(10.0))])];
    let (_, notes) = import_bytes("scripted.riv", &riv_bytes(7, &[], &objects)).unwrap();
    assert_eq!(notes, ["scripts (Luau bytecode that Rive signs: Zuri runs scripts written for it, as source) (2)"]);
}

#[test]
fn a_build_leaves_out_the_assets_nothing_refers_to() {
    // Two images and a font: only the image the Image names is kept, and what refers to
    // what still finds it, though what came before it was left out.
    let source = r#"{ "zuri": 1, "children": [
        { "type": "ImageAsset", "name": "spare", "bytes": "AAAA", "width": 1, "height": 1 },
        { "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf" },
        { "type": "ImageAsset", "name": "used", "bytes": "AAAA", "width": 1, "height": 1 },
        { "type": "Artboard", "width": 10, "height": 10, "children": [ { "type": "Image", "name": "pic", "asset": "used" } ] } ] }"#;
    let file = zuri_core::File::load(&zuri_import::build(source, &assets()).unwrap()).unwrap();
    let images = file.roots_of(zuri_core::schema::t::IMAGE_ASSET);
    assert_eq!(images.iter().map(|i| file.objects[*i as usize].str(zuri_core::schema::p::NAME)).collect::<Vec<_>>(), [Some("used")]);
    assert!(file.roots_of(zuri_core::schema::t::FONT_ASSET).is_empty());
    let pic = file.objects.iter().find(|o| o.str(zuri_core::schema::p::NAME) == Some("pic")).unwrap();
    assert_eq!(pic.uint(zuri_core::schema::p::ASSET), Some(images[0] as u64));
}

#[test]
fn a_rive_file_comes_in_with_its_focus() {
    use serde_json::json;
    use Rv::*;
    let (parent, name) = (5, 4);
    // An artboard (place 0) with `a` (1, which can have focus: 2), `group` (3, which cannot
    // itself and loops: 4) holding `b` (5, which Tab passes by: 6); then a machine whose
    // listeners hear the focus and move it.
    let listener = |target: u64, kind: u64| (114, vec![(224, U(target)), (225, U(kind))]);
    // (After an artboard of nothing, which a real file's backboard stands for: the artboard
    // is no object 0, and keys on it are of it all.)
    let objects = vec![
        (1, vec![(7, F(10.0)), (8, F(10.0))]),
        (1, vec![(7, F(100.0)), (8, F(100.0))]),
        (2, vec![(parent, U(0)), (name, S("a"))]),
        (653, vec![(parent, U(1))]),
        (2, vec![(parent, U(0)), (name, S("group"))]),
        (653, vec![(parent, U(3)), (953, B(false)), (956, U(1))]),
        (2, vec![(parent, U(3)), (name, S("b"))]),
        (653, vec![(parent, U(5)), (955, B(false))]),
        // A square `s` (7, its rectangle 8, fill 9, color 10) that can have focus (11): a Shape still.
        (3, vec![(parent, U(0)), (name, S("s")), (13, F(50.0)), (14, F(50.0))]),
        (7, vec![(parent, U(7)), (20, F(10.0)), (21, F(10.0))]),
        (20, vec![(parent, U(7))]),
        (18, vec![(parent, U(9)), (37, C(0xffff_0000))]),
        (653, vec![(parent, U(7))]),
        // The artboard's (12): its keys are heard.
        (653, vec![(parent, U(0))]),
        (53, vec![(138, S("m"))]),
        (57, vec![(138, S("main"))]),
        (62, vec![]),
        (63, vec![]),
        // From the entry, out once the focus is in the group (Rive's condition on the focus),
        // or once it is not in a, or not in s's rectangle (which the focus never is in, having
        // no FocusData: so it holds, and the transition has no condition). Not on a test Rive
        // does not make of the focus (2: said).
        (65, vec![(151, U(2))]),
        (1038, vec![(650, U(0))]),
        (667, vec![(977, U(3))]),
        (65, vec![(151, U(2))]),
        (1038, vec![(650, U(1))]),
        (667, vec![(977, U(1))]),
        (65, vec![(151, U(2))]),
        (1038, vec![(650, U(1))]),
        (667, vec![(977, U(8))]),
        (65, vec![(151, U(2))]),
        (1038, vec![(650, U(2))]),
        (667, vec![(977, U(3))]),
        (64, vec![]),
        // Focus into the group, which would move it on (Zuri's does not: left out, said), of Rive's
        // capture phase (not Zuri's for the focus: said).
        (114, vec![(224, U(3)), (225, U(13)), (535, U(1))]),
        (672, vec![(1011, U(0))]),
        // A press on a gives it focus (of Rive's capture phase, with stopPropagation: Zuri's
        // `capture` and `stopPropagation`); blur on a; a press on b goes right; a release on a, off.
        (114, vec![(224, U(1)), (225, U(2)), (535, U(1)), (1137, U(1))]),
        (652, vec![(952, U(1))]),
        listener(1, 14),
        listener(5, 2),
        (672, vec![(1011, U(5))]),
        listener(1, 3),
        (1037, vec![]),
        // Focus given to the group, which cannot have it, does nothing (as Rive's); a kind
        // of move this importer does not know is `next` (as Rive's).
        listener(3, 2),
        (652, vec![(952, U(3))]),
        listener(7, 2),
        (672, vec![(1011, U(9))]),
        // Keys: Enter down and up on a (it has focus to hear them), of Rive's capture phase:
        // Zuri's `capture`; on the artboard, x down (of the capture phase too: there heard as any
        // other, said), every key (it names none), and Shift and q, which Zuri's keys cannot say (said).
        (654, vec![(224, U(1)), (535, U(1))]),
        (665, vec![]),
        (664, vec![(971, U(257)), (972, U(5))]),
        (652, vec![(952, U(1))]),
        (654, vec![(224, U(0)), (535, U(1))]),
        (665, vec![]),
        (664, vec![(971, U(88)), (972, U(1))]),
        (654, vec![(224, U(0))]),
        (665, vec![]),
        (654, vec![(224, U(0))]),
        (665, vec![]),
        (664, vec![(971, U(81)), (972, U(1)), (973, U(1))]),
    ];
    let (source, notes) = import_bytes("focus.riv", &riv_bytes(7, &[], &objects)).unwrap();
    assert_eq!(
        notes,
        [
            "a listener for focus or blur that moves the focus itself",
            "key listeners of Rive's capture phase on the artboard (heard as any other)",
            "keys held with a modifier (Zuri's keys have none)",
            "pointer listeners of Rive's capture phase on the artboard or for the focus, or that stop what is no press of it (heard as any other)",
            "transitions with a condition that is not imported"
        ],
        "{source}"
    );
    let doc: serde_json::Value = serde_json::from_str(&source).unwrap();
    let mut focus = Vec::new();
    of_kind(&doc, "Focus", &mut focus);
    // (In the order Zuri draws, the last of Rive's first.)
    assert_eq!(
        focus,
        [
            json!({ "type": "Focus" }),
            json!({ "type": "Focus", "traverse": false }),
            json!({ "type": "Focus", "canFocus": false, "edge": "loop" }),
            json!({ "type": "Focus" })
        ]
    );
    let mut shapes = Vec::new();
    of_kind(&doc, "Shape", &mut shapes);
    assert!(shapes.iter().any(|shape| shape["name"] == "s" && shape["children"].as_array().unwrap().iter().any(|c| c["type"] == "Focus")), "{source}");
    let mut conditions = Vec::new();
    of_kind(&doc, "Condition", &mut conditions);
    assert_eq!(
        conditions,
        [json!({ "type": "Condition", "focused": "group", "op": "eq" }), json!({ "type": "Condition", "focused": "a", "op": "ne" })],
        "{source}"
    );
    let mut transitions = Vec::new();
    of_kind(&doc, "Transition", &mut transitions);
    assert_eq!(transitions.len(), 3, "{source}");
    let mut listeners = Vec::new();
    of_kind(&doc, "Listener", &mut listeners);
    let said: Vec<_> = listeners.iter().map(|l| (l["event"].clone(), l["target"].clone(), l["focus"].clone())).collect();
    assert_eq!(
        said,
        [
            (json!("focus"), json!("group"), json!(null)),
            (json!("down"), json!("a"), json!("target")),
            (json!("blur"), json!("a"), json!(null)),
            (json!("down"), json!("b"), json!("right")),
            (json!("up"), json!("a"), json!("clear")),
            (json!("down"), json!("group"), json!(null)),
            (json!("down"), json!("s"), json!("next")),
            (json!("keyDown"), json!("a"), json!("target")),
            (json!("keyUp"), json!("a"), json!("target")),
            (json!("keyDown"), json!(null), json!(null)),
            (json!("keyDown"), json!(null), json!(null)),
            (json!("keyUp"), json!(null), json!(null)),
        ]
    );
    assert!(listeners.iter().all(|l| l["event"] != "focus" || l.get("capture").is_none()), "{source}");
    let pressed = listeners.iter().find(|l| l["event"] == "down" && l["target"] == "a").unwrap();
    assert_eq!((&pressed["capture"], &pressed["stopPropagation"]), (&json!(true), &json!(true)), "{source}");
    let keys: Vec<_> =
        listeners.iter().filter(|l| l["event"].as_str().is_some_and(|e| e.starts_with("key"))).map(|l| (l["key"].clone(), l["capture"].clone())).collect();
    assert_eq!(
        keys,
        [(json!("Enter"), json!(true)), (json!("Enter"), json!(true)), (json!("x"), json!(null)), (json!(null), json!(null)), (json!(null), json!(null))]
    );
    // It builds and plays (here without the every-key listeners, to tell who hears Enter): Tab
    // stops at s and a (the group cannot have focus, b is passed by), in Zuri's order, which
    // draws the last of Rive's first: Rive's Tab goes a, then s.
    fn drop_where(under: &mut serde_json::Value, cut: &dyn Fn(&serde_json::Value) -> bool) {
        if let Some(children) = under.get_mut("children").and_then(serde_json::Value::as_array_mut) {
            children.retain(|c| !cut(c));
            children.iter_mut().for_each(|c| drop_where(c, cut));
        }
    }
    let mut doc = doc;
    drop_where(&mut doc, &|l| l["type"] == "Listener" && l["event"].as_str().is_some_and(|e| e.starts_with("key")) && l.get("key").is_none());
    let source = doc.to_string();
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 1).unwrap();
    inst.autoplay();
    assert!(inst.focus_next(false) && inst.focused() == Some("s") && inst.focus_next(false) && inst.focused() == Some("a"));
    // Enter is heard on a, and only where the focus is; x anywhere.
    assert!(inst.key("Enter", true) && inst.key("x", true));
    assert!(inst.focus(None) && !inst.key("Enter", true) && inst.key("x", true));
}

#[test]
fn a_rive_file_comes_in_with_its_feathers() {
    use Rv::*;
    let parent = 5;
    // A black box of 40 by 20 at (100, 50), its paint (place 3: a Fill, or `paint`) given
    // soft edges (Rive's Feather, place 5) as `soft` says. (A feathered fill is clockwise,
    // as Rive's editor makes it: Rive draws no other.)
    let objects = |paint: u64, soft: Vec<(u64, Rv)>| {
        vec![
            (23, vec![]),
            (1, vec![(7, F(200.0)), (8, F(100.0))]),
            (3, vec![(parent, U(0)), (4, S("box")), (13, F(100.0)), (14, F(50.0))]),
            (7, vec![(parent, U(1)), (20, F(40.0)), (21, F(20.0))]),
            (paint, vec![(parent, U(1)), (40, U(2)), (47, F(4.0))]),
            (18, vec![(parent, U(3)), (37, C(0xff00_0000))]),
            (533, [vec![(parent, U(3))], soft].concat()),
        ]
    };
    let scene = |objects: Vec<(u64, Vec<(u64, Rv)>)>| import_bytes("soft.riv", &riv_bytes(7, &[], &objects)).unwrap();
    let alpha = |source: &str, x: u32| pixel(&render(source, 200, 100, 0.0), 200, x, 50)[3];
    let fill = |source: &str| all(source, "Fill").remove(0);
    let offset = |source: &str| ["featherX", "featherY"].map(|key| fill(source)[key].as_f64());

    // Rive's strength (12 unless it says) is the feather: the edge, at 120, is half
    // covered, and the paint reaches past it.
    let (source, notes) = scene(objects(20, vec![]));
    assert_eq!((fill(&source)["feather"].as_f64(), fill(&source).get("featherX"), notes.len()), (Some(12.0), None, 0), "{source}");
    let edge = alpha(&source, 120);
    assert!((100..156).contains(&edge) && alpha(&source, 100) > 200 && alpha(&source, 126) > 0, "{edge}");
    // Its offset moves it; inward is a fill's.
    let (source, _) = scene(objects(20, vec![(749, F(20.0)), (750, F(5.0)), (751, F(-3.0)), (752, B(true))]));
    assert_eq!(
        (fill(&source)["feather"].as_f64(), offset(&source), fill(&source)["featherInner"].as_bool()),
        (Some(20.0), [Some(5.0), Some(-3.0)], Some(true))
    );
    let (source, _) = scene(objects(24, vec![(752, B(true))]));
    assert!(all(&source, "Stroke")[0].get("featherInner").is_none() && source.contains(r#""feather": 12.0"#), "{source}");
    // (Rive softens by a strength below nothing as by the same above it.)
    assert_eq!(fill(&scene(objects(20, vec![(749, F(-5.0))])).0)["feather"].as_f64(), Some(5.0));
    // Rive's offset is in the artboard's space (as Rive's runtime draws it), unless it says
    // the shape's (1): Zuri's `featherWorld`, the offset as the file has it. On a box turned a
    // quarter, 30 to the right stays to the right: the softened paint, moved by it, is at 120
    // to 140 across (the box, turned, spans 90 to 110), not 30 up.
    let turned_by = |turn: (u64, f32), soft: Vec<(u64, Rv)>| {
        let mut turned = objects(20, [vec![(750, F(30.0))], soft].concat());
        turned[2].1.push((turn.0, F(turn.1)));
        turned
    };
    let turned = |soft: Vec<(u64, Rv)>| turned_by((15, std::f32::consts::FRAC_PI_2), soft);
    let (source, _) = scene(turned(vec![]));
    assert_eq!((offset(&source), fill(&source)["featherWorld"].as_bool()), ([Some(30.0), None], Some(true)));
    assert!(alpha(&source, 130) > 200 && alpha(&source, 100) < 20, "{} {}", alpha(&source, 130), alpha(&source, 100));
    let (source, _) = scene(turned(vec![(748, U(1))]));
    assert_eq!((offset(&source), fill(&source).get("featherWorld")), ([Some(30.0), None], None));
    // A softened fill that is not clockwise Rive draws nothing of: none, and said.
    // (One of no softness Rive draws.)
    let unwound = |soft: Vec<(u64, Rv)>| {
        let mut unwound = objects(20, soft);
        unwound[4].1.remove(1);
        scene(unwound)
    };
    let (source, notes) = unwound(vec![]);
    assert_eq!((all(&source, "Fill").len(), notes), (0, vec!["fills softened that are not clockwise (Rive draws nothing of them)".to_string()]));
    let (source, notes) = unwound(vec![(749, F(0.0))]);
    assert_eq!((all(&source, "Fill").len(), notes.len()), (1, 0));
    // Each of the three keyed is the paint's: from no softness to 30 over a second.
    let keys_of = |object: u64, key: u64| {
        vec![
            (31, vec![(55, S("soften")), (56, U(10)), (57, U(10))]),
            (25, vec![(51, U(object))]),
            (26, vec![(53, U(key))]),
            (30, vec![(67, U(0)), (70, F(0.0)), (68, U(1))]),
            (30, vec![(67, U(10)), (70, F(30.0))]),
        ]
    };
    let keys = |key: u64| keys_of(5, key);
    for (key, to) in [(749, "feather"), (750, "featherX"), (751, "featherY")] {
        let (source, notes) = scene([objects(20, vec![]), keys(key)].concat());
        let track = all(&source, "Track").remove(0);
        assert_eq!((&track["target"], track["property"].as_str(), notes.len()), (&fill(&source)["name"], Some(to), 0), "{source}");
        // (An offset of none at rest that keys move is in the artboard's space all the same.)
        assert_eq!(fill(&source)["featherWorld"].as_bool(), (key != 749).then_some(true), "{source}");
    }
    // (So one a bind sets (447, of `offsetX`, 750); not one of the softness alone (749).)
    {
        let bound = |key: u64| scene([objects(20, vec![]), vec![(447, vec![(586, U(key)), (588, D(vec![0, 0]))])]].concat()).0;
        assert_eq!((fill(&bound(750))["featherWorld"].as_bool(), fill(&bound(749)).get("featherWorld")), (Some(true), None));
    }
    // (Keys of an offset in the artboard's space, of a box turned or turned by keys, are
    // Zuri's: the offset stays in the artboard's space as the box turns.)
    let (source, notes) = scene([turned(vec![]), keys(750)].concat());
    assert_eq!((all(&source, "Track").len(), notes.len()), (1, 0), "{notes:?}");
    let mut spun = objects(20, vec![(750, F(30.0))]);
    spun.extend(keys_of(1, 15));
    spun.extend(keys(751)[1..].to_vec());
    let (source, notes) = scene(spun);
    assert_eq!((all(&source, "Track").len(), notes.len(), fill(&source)["featherWorld"].as_bool()), (2, 0, Some(true)), "{notes:?}");
    // A fill not clockwise whose softness is keyed from nothing is left out too.
    let mut keyed_soft = objects(20, vec![(749, F(0.0))]);
    keyed_soft[4].1.remove(1);
    keyed_soft.extend(keys(749));
    assert_eq!(scene(keyed_soft).1[0], "fills softened that are not clockwise (Rive draws nothing of them)");
}

#[test]
fn a_clip_to_a_group_is_of_its_own_artboard() {
    use Rv::*;
    let parent = 5;
    // An artboard whose bar (10 to 13) is clipped to a group (1) of two squares; `group`
    // is that group's own.
    let board = |group: Vec<(u64, Rv)>| {
        let square = |shape: u64, within: u64, x: f32| {
            [
                (3, vec![(parent, U(within)), (13, F(x)), (14, F(50.0))]),
                (7, vec![(parent, U(shape)), (20, F(40.0)), (21, F(40.0))]),
                (20, vec![(parent, U(shape))]),
                (18, vec![(parent, U(shape + 2)), (37, C(0xff00_ff00))]),
            ]
        };
        let mut objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (2, group)];
        objects.extend([square(2, 1, 50.0), square(6, 1, 150.0), square(10, 0, 100.0)].concat());
        objects.push((42, vec![(parent, U(10)), (92, U(1))]));
        objects
    };
    // The second artboard's group is held by nothing (it is left out): its clip is left out
    // too, though the first artboard's group has the same name.
    let both = [board(vec![(parent, U(0))]), board(vec![(parent, U(99))])].concat();
    let (source, notes) = import_bytes("two.riv", &riv_bytes(7, &[], &both)).unwrap();
    assert_eq!(all(&source, "Clip").len(), 1, "{source}");
    assert!(notes.iter().any(|note| note.starts_with("clipping by what is not in the document")), "{notes:?}");
    zuri_import::build(&source, std::path::Path::new(".")).unwrap();
}

#[test]
fn a_rive_file_comes_in_with_its_draw_rules() {
    use Rv::*;
    let parent = 5;
    // Red `A` at 90 and blue `B` at 110, 60 across, overlapping from 80 to 120; `A` is first
    // in the file, so on top. `A` holds draw rules (9) whose targets (10, 11) are `B`, with a
    // placement each, and `on` is the one that is on; `more` follows.
    let scene_of = |placements: [u64; 2], drawables: [u64; 2], on: u64, more: Vec<(u64, Vec<(u64, Rv)>)>| {
        let boxed = |first: u64, x: f32, name: &'static str, color: u32| {
            [
                (3, vec![(parent, U(0)), (4, S(name)), (13, F(x)), (14, F(50.0))]),
                (7, vec![(parent, U(first)), (20, F(60.0)), (21, F(60.0))]),
                (20, vec![(parent, U(first)), (40, U(2))]),
                (18, vec![(parent, U(first + 2)), (37, C(color))]),
            ]
        };
        let mut objects = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))])];
        objects.extend([boxed(1, 90.0, "A", 0xffff_0000), boxed(5, 110.0, "B", 0xff00_00ff)].concat());
        objects.push((49, vec![(parent, U(1)), (121, U(on))]));
        objects.extend((0..2).map(|n| (48, vec![(parent, U(9)), (119, U(drawables[n])), (120, U(placements[n]))])));
        objects.extend(more);
        import_bytes("rules.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let scene = |placements: [u64; 2], on: u64, more: Vec<(u64, Vec<(u64, Rv)>)>| scene_of(placements, [5, 5], on, more);
    let top = |source: &str, seconds: f32| {
        let px = pixel(&render(source, 200, 100, seconds), 200, 100, 50);
        if px[0] > 200 {
            "A"
        } else {
            "B"
        }
    };
    // Before (0) is over the target, after (1) under it, as Rive's draws them; none on (an
    // id of nothing) is in place.
    let (source, notes) = scene([0, 1], 10, vec![]);
    assert_eq!((top(&source, 0.0), notes.len()), ("A", 0), "{source}");
    let targets = all(&source, "DrawTarget");
    assert_eq!((targets.len(), &targets[0]["target"], &targets[1]["place"]), (2, &serde_json::json!("B"), &serde_json::json!("under")));
    assert_eq!(top(&scene([0, 1], 11, vec![]).0, 0.0), "B");
    assert_eq!(top(&scene([1, 1], 99, vec![]).0, 0.0), "A");
    // Keyed (KeyFrameId, 50: the id of the target), it switches: under from half a second.
    let keyed = vec![
        (31, vec![(55, S("switch")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(9))]),
        (26, vec![(53, U(121))]),
        (50, vec![(67, U(0)), (122, U(10))]),
        (50, vec![(67, U(5)), (122, U(11))]),
    ];
    let (source, notes) = scene([0, 1], 10, keyed.clone());
    assert!(source.contains(r#""property": "drawAt""#) && notes.is_empty(), "{notes:?} {source}");
    // Of two DrawRules in one object Rive keeps the last (12, to `B`): keys of the first
    // are of nothing, and said.
    let second = vec![(49, vec![(parent, U(1)), (121, U(13))]), (48, vec![(parent, U(12)), (119, U(5))])];
    let (twice, twice_notes) = scene([0, 1], 10, [second, keyed.clone()].concat());
    assert_eq!((all(&twice, "DrawTarget").len(), twice.contains(r#""property": "drawAt""#)), (1, false), "{twice}");
    assert_eq!(twice_notes, ["keys of DrawRules drawTargetId"]);
    // An artboard's own rules are said, and it takes no name from what is in it.
    let board =
        vec![(23, vec![]), (1, vec![(4, S("Menu")), (7, F(200.0)), (8, F(100.0))]), (49, vec![(parent, U(0))]), (2, vec![(parent, U(0)), (4, S("Menu"))])];
    let (menu, menu_notes) = import_bytes("board.riv", &riv_bytes(7, &[], &board)).unwrap();
    assert!(all(&menu, "Node").iter().any(|node| node["name"] == "Menu"), "{menu}");
    assert_eq!(menu_notes, ["draw rules of an artboard (what it holds is drawn in its place)"]);
    // (Keys may put on the one under a Shape that holds others: said.)
    let notes = scene([0, 1], 10, [keyed.clone(), vec![(2, vec![(parent, U(5))])]].concat()).1;
    assert_eq!(notes, ["draw rules under a Shape that holds others (under what it holds too)"]);
    assert_eq!((top(&source, 0.0), top(&source, 0.6)), ("A", "B"));
    // A target that is no object keeps its place among them (`drawAt` counts it), with no
    // target: on, it draws in place.
    let (source, _) = scene_of([0, 0], [99, 5], 10, vec![]);
    let targets = all(&source, "DrawTarget");
    assert_eq!((targets[0].get("target"), &targets[1]["target"], top(&source, 0.0)), (None, &serde_json::json!("B"), "A"));
    assert_eq!(top(&scene_of([1, 1], [99, 5], 11, vec![]).0, 0.0), "B");
    // So does one that is an object left out of the document (a group held by nothing,
    // 12), which is said.
    let (source, notes) = scene_of([0, 0], [12, 5], 10, vec![(2, vec![(parent, U(99))])]);
    assert_eq!((all(&source, "DrawTarget")[0].get("target"), top(&source, 0.0)), (None, "A"));
    assert_eq!(notes, ["draw rules over or under what is not in the document (drawn in place)", "objects that nothing of their artboard holds"]);
    // Under a Shape that holds a group (13) is under all it holds too: said.
    let notes = scene([1, 1], 11, vec![(2, vec![(parent, U(5))])]).1;
    assert_eq!(notes, ["draw rules under a Shape that holds others (under what it holds too)"]);
    // (Not of one that is never on: none is, here, which is `drawAt` 0, left out.)
    let (source, notes) = scene([1, 1], 99, vec![(2, vec![(parent, U(5))])]);
    assert_eq!((notes.len(), source.contains("drawAt")), (0, false));

    // Draw rules of what a layout (1) holds, and of a RootBone in a bone (keyed: the Track
    // is of the RootBone, which has the DrawTargets).
    let boxed = |first: u64, within: u64, x: f32| {
        [
            (3, vec![(parent, U(within)), (13, F(x)), (14, F(50.0))]),
            (7, vec![(parent, U(first)), (20, F(60.0)), (21, F(60.0))]),
            (20, vec![(parent, U(first)), (40, U(2))]),
            (18, vec![(parent, U(first + 2)), (37, C(0xff00_0000))]),
        ]
    };
    let mut laid = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (409, vec![(parent, U(0)), (7, F(200.0)), (8, F(100.0))])];
    laid.extend([boxed(2, 1, 90.0), boxed(6, 0, 110.0)].concat());
    laid.extend([(49, vec![(parent, U(2)), (121, U(11))]), (48, vec![(parent, U(10)), (119, U(6))])]);
    let (source, notes) = import_bytes("laid.riv", &riv_bytes(7, &[], &laid)).unwrap();
    assert_eq!((all(&source, "DrawTarget").len(), source.contains(r#""drawAt": 1"#)), (1, true), "{notes:?} {source}");
    let mut boned = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (40, vec![(parent, U(0)), (89, F(40.0))])];
    boned.extend([(41, vec![(parent, U(1)), (4, S("root"))]), (49, vec![(parent, U(2))]), (48, vec![(parent, U(3)), (119, U(5))])]);
    boned.extend(boxed(5, 0, 110.0));
    boned.extend([
        (31, vec![(55, S("switch")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(3))]),
        (26, vec![(53, U(121))]),
        (50, vec![(67, U(0)), (122, U(4))]),
    ]);
    let (source, notes) = import_bytes("boned.riv", &riv_bytes(7, &[], &boned)).unwrap();
    let ruled = all(&source, "Bone")
        .into_iter()
        .find(|bone| bone.get("drawAt").is_some() || bone["children"].as_array().is_some_and(|c| c.iter().any(|c| c["type"] == "DrawTarget")));
    let track = all(&source, "Track").remove(0);
    assert_eq!((ruled.map(|bone| bone["name"].clone()), track["property"].as_str()), (Some(track["target"].clone()), Some("drawAt")), "{notes:?} {source}");
}

#[test]
fn a_rive_round_gradient_keyed_by_its_ends_is_keyed_by_its_radius() {
    use Rv::*;
    let parent = 5;
    // A box (1 to 3) filled with a round gradient (4) from (0, 0) to (10, 0), two stops; an
    // animation of ten frames keys `of` of the gradient from `from` to `to`, going `how`.
    let scene = |of: u64, from: f32, to: f32, how: u64| {
        let objects = vec![
            (1, vec![(7, F(200.0)), (8, F(100.0))]),
            (3, vec![(parent, U(0)), (13, F(100.0)), (14, F(50.0))]),
            (7, vec![(parent, U(1)), (20, F(40.0)), (21, F(40.0))]),
            (20, vec![(parent, U(1))]),
            (17, vec![(parent, U(3)), (42, F(0.0)), (33, F(0.0)), (34, F(10.0)), (35, F(0.0))]),
            (19, vec![(parent, U(4)), (38, C(0xffff_0000))]),
            (19, vec![(parent, U(4)), (38, C(0xff00_00ff)), (39, F(1.0))]),
            (31, vec![(55, S("grow")), (56, U(10)), (57, U(10))]),
            (25, vec![(51, U(4))]),
            (26, vec![(53, U(of))]),
            (30, vec![(67, U(0)), (70, F(from)), (68, U(how))]),
            (30, vec![(67, U(10)), (70, F(to))]),
        ];
        import_bytes("glow.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let radius = |source: &str| {
        let track = all(source, "Track").into_iter().find(|track| track["property"] == "radius").expect(source);
        track["children"].as_array().unwrap().iter().map(|key| (key["frame"].as_f64().unwrap(), key["value"].as_f64().unwrap())).collect::<Vec<_>>()
    };
    // Its end (34: endX) from 10 to 30, straight: as wide as that, a key at each end.
    let (source, notes) = scene(34, 10.0, 30.0, 1);
    assert_eq!((radius(&source), notes.len()), (vec![(0.0, 10.0), (10.0, 30.0)], 0), "{source}");
    // Its end across (35: endY) from 0 to 20: as wide as from (0, 0) to (10, y), which
    // does not go straight: a key at each frame, the last as far as (10, 20).
    let keys = radius(&scene(35, 0.0, 20.0, 1).0);
    assert_eq!((keys.len(), keys[10]), (11, (10.0, 22.361)));
    // Its start (42: startX) from 0 to 4: its center moves (`x0`), and it is as wide as
    // from there to its end, from 10 to 6.
    let (source, notes) = scene(42, 0.0, 4.0, 1);
    assert!(source.contains(r#""property": "x0""#) && notes.is_empty(), "{notes:?} {source}");
    assert_eq!(radius(&source), vec![(0.0, 10.0), (10.0, 6.0)]);
    // A key that holds (0) holds the radius too, to the frame before the next key.
    let source = scene(34, 10.0, 30.0, 0).0;
    let track = all(&source, "Track").into_iter().find(|track| track["property"] == "radius").unwrap();
    assert_eq!((radius(&source), &track["children"][1]["interp"]), (vec![(0.0, 10.0), (9.0, 10.0), (10.0, 30.0)], &serde_json::json!("hold")));
    // (A key of its end with no frames is none, and said: nothing is worked out of it.)
    let mut objects = vec![(1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (7, vec![(parent, U(1))]), (20, vec![(parent, U(1))])];
    objects.extend([(17, vec![(parent, U(3))]), (31, vec![(55, S("none"))]), (25, vec![(51, U(4))]), (26, vec![(53, U(34))])]);
    // (Its start keyed as well, so that it is in the document by its name.)
    objects.extend([(26, vec![(53, U(42))]), (30, vec![(67, U(0)), (70, F(0.0))]), (30, vec![(67, U(10)), (70, F(4.0))])]);
    let (_, notes) = import_bytes("empty.riv", &riv_bytes(7, &[], &objects)).unwrap();
    assert_eq!(notes, ["keys of RadialGradient endX"]);
}

#[test]
fn a_rive_layout_comes_in_with_its_margins_and_where_it_stands() {
    use Rv::*;
    let parent = 5;
    let points = |key: u64, units: u64, value: f32| [(key, F(value)), (units, U(1))];
    // A layout of 200 by 100 (1, its style 2) laying out a row from its top left; in it
    // `e` (3, style 4), 20 by 20, red, whose style says `style`.
    let scene = |style: Vec<(u64, Rv)>, more: Vec<(u64, Vec<(u64, Rv)>)>| {
        let mut objects = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))])];
        objects.extend([(409, vec![(parent, U(0)), (7, F(200.0)), (8, F(100.0))]), (420, vec![(parent, U(1))])]);
        objects.extend([(409, vec![(parent, U(1)), (4, S("e")), (7, F(20.0)), (8, F(20.0))]), (420, [vec![(parent, U(3))], style].concat())]);
        objects.extend([(20, vec![(parent, U(3))]), (18, vec![(parent, U(5)), (37, C(0xffff_0000))])]);
        objects.extend(more);
        import_bytes("stand.riv", &riv_bytes(7, &[], &objects)).unwrap()
    };
    let at = |source: &str, x: u32, y: u32| pixel(&render(source, 200, 100, 0.0), 200, x, y)[0];
    // Its left margin (10) is its own: it starts 10 in.
    let (source, notes) = scene(points(508, 613, 10.0).to_vec(), vec![]);
    assert_eq!((at(&source, 15, 10), at(&source, 5, 10), notes.len()), (255, 0, 0), "{notes:?} {source}");
    // Absolute (597: 2), 10 from its parent's right and 5 from its bottom: against them.
    let mut against = vec![(597, U(2))];
    against.extend(points(517, 622, 10.0));
    against.extend(points(519, 624, 5.0));
    let (source, notes) = scene(against, vec![]);
    assert_eq!((at(&source, 180, 85), at(&source, 195, 85), at(&source, 180, 70), notes.len()), (255, 0, 0, 0), "{notes:?} {source}");
    // Absolute with no left, top, right or bottom: where its parent places what it holds
    // (at the start each way, as the row places its children; were it from a corner of its
    // own it would be too, so: its `placeX` and `placeY` say it).
    let (source, _) = scene(vec![(597, U(2))], vec![]);
    assert!(source.contains(r#""placeX": "flow""#) && source.contains(r#""placeY": "flow""#) && at(&source, 5, 10) == 255, "{source}");
    // A left that is auto (units 3) is not said: against the right it is.
    let mut auto = vec![(597, U(2)), (621, U(3))];
    auto.extend(points(517, 622, 10.0));
    assert!(scene(auto, vec![]).0.contains(r#""placeX": "end""#));
    // Said: an auto margin (it is none); both sides of one with no width of its own (655:
    // 2, as large as what it holds: it keeps its own); one placed where the flow puts it
    // across, beside one that fills across (656: 1) a row in the middle down (632: 5),
    // which is then stretched (at its start).
    assert_eq!(scene(vec![(614, U(3))], vec![]).1, ["auto margins of layouts (they are none)"]);
    let mut both = vec![(597, U(2)), (655, U(2))];
    both.extend(points(516, 621, 10.0));
    both.extend(points(517, 622, 10.0));
    assert_eq!(scene(both, vec![]).1, ["layouts placed absolutely by both sides that have no size of their own (they keep theirs)"]);
    let mut centered = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))])];
    centered.extend([(409, vec![(parent, U(0)), (7, F(200.0)), (8, F(100.0))]), (420, vec![(parent, U(1)), (632, U(5))])]);
    centered.extend([(409, vec![(parent, U(1)), (7, F(20.0))]), (420, vec![(parent, U(3)), (656, U(1))])]);
    centered.extend([(409, vec![(parent, U(1)), (7, F(20.0)), (8, F(20.0))]), (420, vec![(parent, U(5)), (597, U(2))])]);
    let (_, notes) = import_bytes("centered.riv", &riv_bytes(7, &[], &centered)).unwrap();
    assert!(notes.contains(&"layouts placed absolutely where their parent puts them across, beside ones that fill it (at its start)".to_string()), "{notes:?}");
    // Its margin keyed (510: the top's) is its own `marginTop`.
    let keys = vec![
        (31, vec![(55, S("drop")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(4))]),
        (26, vec![(53, U(510))]),
        (30, vec![(67, U(0)), (70, F(0.0))]),
        (30, vec![(67, U(10)), (70, F(20.0))]),
    ];
    let (source, notes) = scene(points(510, 615, 0.0).to_vec(), keys);
    assert!(source.contains(r#""property": "marginTop""#) && notes.is_empty(), "{notes:?} {source}");
}

#[test]
fn a_rive_file_comes_in_with_its_grouped_paths() {
    use Rv::*;
    let parent = 5;
    // An artboard of 200 by 100; a Shape (1) that holds a group (2) at (50, 25) holding a square
    // of 20 (3, its corners 4 to 7), filled red (8, 9) by the Shape. `group` is the group's
    // own, `more` what follows.
    let scene = |group: Vec<(u64, Rv)>, more: Vec<(u64, Vec<(u64, Rv)>)>, seconds: f32| {
        let mut objects = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
        objects.push((2, [vec![(parent, U(1)), (13, F(50.0)), (14, F(25.0))], group].concat()));
        objects.push((16, vec![(parent, U(2)), (32, B(true))]));
        objects.extend([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].map(|(x, y)| (5, vec![(parent, U(3)), (24, F(x)), (25, F(y))])));
        objects.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(8)), (37, C(0xffff_0000))])]);
        objects.extend(more);
        let (source, notes) = import_bytes("grouped.riv", &riv_bytes(7, &[], &objects)).unwrap();
        (render(&source, 200, 100, seconds), source, notes)
    };
    let at = |px: &[u8], x: u32, y: u32| pixel(px, 200, x, y);
    let (red, none) = ([255, 0, 0, 255], [0, 0, 0, 0]);
    // Where the group puts it, as Rive's (its path is the Shape's): 50 to 70 across.
    let (px, source, notes) = scene(vec![], vec![], 0.0);
    assert_eq!((at(&px, 60, 35), at(&px, 10, 35), notes.len()), (red, none, 0), "{notes:?} {source}");
    // The group's x keyed from 50 to 150 over a second: the path's, half way at half a second.
    let keyed = vec![
        (31, vec![(55, S("go")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(2))]),
        (26, vec![(53, U(13))]),
        (30, vec![(67, U(0)), (68, U(1)), (70, F(50.0))]),
        (30, vec![(67, U(10)), (68, U(1)), (70, F(150.0))]),
    ];
    let (px, source, notes) = scene(vec![], keyed, 0.5);
    assert_eq!((at(&px, 110, 35), at(&px, 60, 35), notes.len()), (red, none, 0), "{notes:?} {source}");
    // (The path's own x keyed, 0 to 100: moved by where the group puts it, 50 on.)
    let own = vec![
        (31, vec![(55, S("go")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(3))]),
        (26, vec![(53, U(13))]),
        (30, vec![(67, U(0)), (68, U(1)), (70, F(0.0))]),
        (30, vec![(67, U(10)), (68, U(1)), (70, F(100.0))]),
    ];
    let (px, source, notes) = scene(vec![], own, 0.5);
    assert_eq!((at(&px, 110, 35), at(&px, 60, 35), notes.len()), (red, none, 0), "{notes:?} {source}");
    // Its turn keyed, a quarter over a second: the path's place and turn at each frame, half
    // way at half a second (neither where the design nor the end has it).
    let turn = |to: f32| {
        let key = |frame: u64, value: f32| (30, vec![(67, U(frame)), (68, U(1)), (70, F(value))]);
        vec![(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))]), (26, vec![(53, U(15))]), key(0, 0.0), key(10, to)]
    };
    let (px, source, notes) = scene(vec![], turn(std::f32::consts::FRAC_PI_2), 0.5);
    assert_eq!((at(&px, 48, 39), at(&px, 60, 30), at(&px, 35, 30), notes.len()), (red, none, none, 0), "{notes:?} {source}");
    // (A whole turn goes round, the short way from a frame to the next: past half of it, the
    // square is above where it starts.)
    // (Its middle at 0.45 of it, 162 degrees, is at (37, 19); at 0.55, 198, at (44, 12).)
    for (seconds, x, y) in [(0.45, 37, 19), (0.55, 43, 13)] {
        let (px, source, _) = scene(vec![], turn(std::f32::consts::TAU), seconds);
        assert_eq!(at(&px, x, y), red, "{seconds} {source}");
    }
    // (Held at nothing until a quarter turn at frame 10: unturned just before it, not half way.)
    let mut held = turn(std::f32::consts::FRAC_PI_2);
    held[3] = (30, vec![(67, U(0)), (68, U(0)), (70, F(0.0))]);
    let (px, source, _) = scene(vec![], held.clone(), 0.95);
    assert_eq!(at(&px, 60, 30), red, "{source}");
    // (Its x keyed straight beside it: nothing holds then, the x going on.)
    held.extend([(26, vec![(53, U(13))]), (30, vec![(67, U(0)), (68, U(1)), (70, F(50.0))]), (30, vec![(67, U(10)), (68, U(1)), (70, F(150.0))])]);
    let (_, source, _) = scene(vec![], held, 0.0);
    let xs = all(&source, "Track").into_iter().find(|t| t["property"] == "x").expect(&source);
    assert!(xs["children"].as_array().unwrap().iter().all(|k| k["interp"] != "hold"), "{xs}");
    // (Its place keyed beside: one Track of the path's x, of the frames.)
    let mut both = turn(std::f32::consts::FRAC_PI_2);
    both.extend([(26, vec![(53, U(13))]), (30, vec![(67, U(0)), (68, U(1)), (70, F(50.0))]), (30, vec![(67, U(10)), (68, U(1)), (70, F(150.0))])]);
    let (px, source, notes) = scene(vec![], both, 1.0);
    let xs = all(&source, "Track").into_iter().filter(|t| t["property"] == "x").count();
    assert_eq!((xs, at(&px, 140, 35), notes.len()), (1, red, 0), "{notes:?} {source}");
    // (Holding a Shape beside the path, the group keeps its own turn keyed, for that Shape.)
    let mut beside = vec![(3, vec![(parent, U(2))]), (7, vec![(parent, U(10)), (20, F(10.0)), (21, F(10.0))])];
    beside.extend(turn(std::f32::consts::FRAC_PI_2));
    let (_, source, notes) = scene(vec![], beside, 0.0);
    let turns: Vec<_> = all(&source, "Track").into_iter().filter(|t| t["property"] == "rotation").map(|t| t["target"].clone()).collect();
    assert_eq!((turns.len(), notes.len()), (2, 0), "{turns:?} {notes:?}");
    // (Sized from nothing in the design, it grows to where it stands at the end.)
    let grow = |key: u64| [(26, vec![(53, U(key))]), (30, vec![(67, U(0)), (68, U(1)), (70, F(0.0))]), (30, vec![(67, U(10)), (68, U(1)), (70, F(1.0))])];
    let mut grown = vec![(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))])];
    grown.extend(grow(16).into_iter().chain(grow(17)));
    let (px, source, notes) = scene(vec![(16, F(0.0)), (17, F(0.0))], grown, 1.0);
    assert_eq!((at(&px, 60, 35), notes.len()), (red, 0), "{notes:?} {source}");
    // (Its height keyed through nothing to -1, a mirror: no turn, which would spin it between
    // two frames.)
    let mut flipped = vec![(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))]), (26, vec![(53, U(17))])];
    flipped.extend([(30, vec![(67, U(0)), (68, U(1)), (70, F(1.0))]), (30, vec![(67, U(10)), (68, U(1)), (70, F(-1.0))])]);
    let (_, source, notes) = scene(vec![], flipped, 0.0);
    assert!(notes.is_empty() && !all(&source, "Track").iter().any(|t| t["property"] == "rotation"), "{notes:?} {source}");
    // (Where it cannot be keyed so, the path's own turn keyed too, the group's place keyed is
    // still the path's.)
    let mut own_turn = turn(std::f32::consts::FRAC_PI_2);
    own_turn.extend([(26, vec![(53, U(13))]), (30, vec![(67, U(0)), (70, F(50.0))]), (30, vec![(67, U(10)), (70, F(150.0))])]);
    own_turn.extend([(25, vec![(51, U(3))]), (26, vec![(53, U(15))]), (30, vec![(67, U(0)), (70, F(1.0))])]);
    let (_, source, notes) = scene(vec![], own_turn, 0.0);
    let slid = all(&source, "Track").iter().any(|t| t["property"] == "x" && t["target"] == "PointsPath");
    assert!(slid && notes.iter().any(|n| n.starts_with("paths in a group inside a Shape that moves")), "{notes:?} {source}");
    // (A group in a Shape that holds a Shape and no path places it as a group does: its turn
    // keyed is its own, nothing said.)
    let mut held = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))]), (2, vec![(parent, U(1))])];
    held.extend([(3, vec![(parent, U(2))]), (7, vec![(parent, U(3)), (20, F(10.0)), (21, F(10.0))]), (20, vec![(parent, U(3))]), (18, vec![(parent, U(5))])]);
    held.extend([(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(2))]), (26, vec![(53, U(15))]), (30, vec![(67, U(0)), (70, F(1.0))])]);
    let (source, notes) = import_bytes("held.riv", &riv_bytes(7, &[], &held)).unwrap();
    assert!(notes.is_empty() && all(&source, "Track").iter().any(|t| t["property"] == "rotation"), "{notes:?} {source}");
    // (Nor of one that has a constraint: it is the group's.)
    held.push((87, vec![(parent, U(2)), (172, F(1.0))]));
    let (_, notes) = import_bytes("held.riv", &riv_bytes(7, &[], &held)).unwrap();
    assert!(!notes.iter().any(|n| n.starts_with("paths in a group")), "{notes:?}");
    // (A Shape in the group keeps its own keys: it is placed by itself, no path of the outer one.)
    let inner = vec![
        (3, vec![(parent, U(2))]),
        (7, vec![(parent, U(10)), (20, F(10.0)), (21, F(10.0))]),
        (31, vec![(55, S("go")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(10))]),
        (26, vec![(53, U(13))]),
        (30, vec![(67, U(0)), (70, F(5.0))]),
    ];
    let (_, source, notes) = scene(vec![], inner, 0.0);
    let track = all(&source, "Track").into_iter().find(|t| t["property"] == "x").expect(&source);
    assert_eq!((&track["children"][0]["value"], notes.iter().any(|n| n.starts_with("keys of Shape"))), (&serde_json::json!(5.0), false), "{notes:?}");
    // (Its own turn keyed, under a group that only moves it, is kept.)
    let spun = vec![(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(3))]), (26, vec![(53, U(15))]), (30, vec![(67, U(0)), (70, F(1.0))])];
    let (_, source, _) = scene(vec![], spun, 0.0);
    assert!(all(&source, "Track").iter().any(|t| t["property"] == "rotation"), "{source}");
    // (A group turned a whole turn only moves it, to a float's rounding: its keys are kept.)
    let keyed_x = vec![
        (31, vec![(55, S("go")), (56, U(10)), (57, U(10))]),
        (25, vec![(51, U(2))]),
        (26, vec![(53, U(13))]),
        (30, vec![(67, U(0)), (68, U(1)), (70, F(50.0))]),
        (30, vec![(67, U(10)), (68, U(1)), (70, F(150.0))]),
    ];
    let (_, _, notes) = scene(vec![(15, F(std::f32::consts::TAU))], keyed_x.clone(), 0.0);
    assert!(notes.is_empty(), "{notes:?}");
    // (A group that is bound, or that has a constraint, moves none of its paths: said.)
    let moves = "paths in a group inside a Shape that moves (they stand where it is in the design)".to_string();
    let (_, _, notes) = scene(vec![], vec![(87, vec![(parent, U(2)), (172, F(1.0))])], 0.0);
    assert!(notes.contains(&moves), "{notes:?}");
    // (A hidden path in a keyed group is nothing to say: Rive draws nothing of it.)
    let mut hidden = keyed_x.clone();
    hidden.insert(0, (16, vec![(parent, U(2)), (32, B(true)), (128, U(1))]));
    let (_, _, notes) = scene(vec![], hidden, 0.0);
    assert!(!notes.contains(&moves), "{notes:?}");
    // (Marked counter-clockwise in a Shape filled clockwise, it is drawn backwards as a path
    // the Shape holds itself: wound the other way, down then right, it fills.)
    let mut wound = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
    wound.push((2, vec![(parent, U(1)), (13, F(50.0)), (14, F(25.0))]));
    wound.push((16, vec![(parent, U(2)), (32, B(true)), (128, U(2))]));
    wound.extend([(0.0, 0.0), (0.0, 20.0), (20.0, 20.0), (20.0, 0.0)].map(|(x, y)| (5, vec![(parent, U(3)), (24, F(x)), (25, F(y))])));
    wound.extend([(20, vec![(parent, U(1)), (40, U(2))]), (18, vec![(parent, U(8)), (37, C(0xffff_0000))])]);
    let (source, _) = import_bytes("wound.riv", &riv_bytes(7, &[], &wound)).unwrap();
    assert_eq!(at(&render(&source, 200, 100, 0.0), 60, 35), red, "{source}");
    // (In a group that mirrors it (scaleX -1, at 70), Rive's goes by the mirror too: drawn as
    // it is, and it fills.)
    let mut mirrored = wound.clone();
    mirrored[3].1 = vec![(parent, U(1)), (13, F(70.0)), (14, F(25.0)), (16, F(-1.0))];
    let (source, _) = import_bytes("mirrored.riv", &riv_bytes(7, &[], &mirrored)).unwrap();
    assert_eq!(at(&render(&source, 200, 100, 0.0), 60, 35), red, "{source}");
    // (Two groups of it keying x in one animation: said, neither kept for the other.)
    let mut nested = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
    nested.extend([(2, vec![(parent, U(1)), (13, F(50.0)), (14, F(25.0))]), (2, vec![(parent, U(2))]), (16, vec![(parent, U(3)), (32, B(true))])]);
    nested.extend([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].map(|(x, y)| (5, vec![(parent, U(4)), (24, F(x)), (25, F(y))])));
    nested.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(9)), (37, C(0xffff_0000))]), (31, vec![(55, S("go")), (56, U(10)), (57, U(10))])]);
    for group in [2, 3] {
        nested.extend([(25, vec![(51, U(group))]), (26, vec![(53, U(13))]), (30, vec![(67, U(0)), (70, F(1.0))])]);
    }
    let (source, notes) = import_bytes("nested.riv", &riv_bytes(7, &[], &nested)).unwrap();
    // (Each group's key, for the one path.)
    assert!(notes.iter().any(|note| note.starts_with(&moves)) && all(&source, "Track").is_empty(), "{notes:?}");
    // (A rectangle in it placed by its corner, its x keyed: not kept, as of one the Shape holds.)
    let mut cornered = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
    cornered.extend([(2, vec![(parent, U(1)), (13, F(50.0))]), (7, vec![(parent, U(2)), (20, F(20.0)), (21, F(20.0)), (123, F(0.0))])]);
    cornered.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(4))]), (31, vec![(55, S("go")), (56, U(10)), (57, U(10))])]);
    cornered.extend([(25, vec![(51, U(3))]), (26, vec![(53, U(13))]), (30, vec![(67, U(0)), (70, F(1.0))])]);
    let (source, notes) = import_bytes("cornered.riv", &riv_bytes(7, &[], &cornered)).unwrap();
    assert!(all(&source, "Track").is_empty() && notes.iter().any(|n| n.starts_with("keys of Rectangle x")), "{notes:?}");
    // (In the file's order: a group's rectangle, then an ellipse the Shape holds itself.)
    let mut ordered = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
    ordered.extend([
        (2, vec![(parent, U(1))]),
        (7, vec![(parent, U(2)), (20, F(20.0)), (21, F(20.0))]),
        (4, vec![(parent, U(1)), (20, F(10.0)), (21, F(10.0))]),
    ]);
    ordered.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(5))])]);
    let (source, _) = import_bytes("ordered.riv", &riv_bytes(7, &[], &ordered)).unwrap();
    let kinds: Vec<_> = all(&source, "Shape").remove(0)["children"].as_array().unwrap().iter().map(|c| c["type"].clone()).collect();
    assert_eq!(kinds[..2], [serde_json::json!("Rectangle"), serde_json::json!("Ellipse")], "{source}");
    // Turned a quarter, the group turns it: from 30 to 50 across.
    let (px, _, notes) = scene(vec![(15, F(std::f32::consts::FRAC_PI_2))], vec![], 0.0);
    assert_eq!((at(&px, 40, 35), at(&px, 60, 35), notes.len()), (red, none, 0), "{notes:?}");
    // Sized twice across, holding a group turned an eighth that holds the square: a skew,
    // left out and said.
    let mut skewed = vec![(23, vec![]), (1, vec![(7, F(200.0)), (8, F(100.0))]), (3, vec![(parent, U(0))])];
    skewed.push((2, vec![(parent, U(1)), (13, F(50.0)), (14, F(25.0)), (16, F(2.0))]));
    skewed.push((2, vec![(parent, U(2)), (15, F(std::f32::consts::FRAC_PI_4))]));
    skewed.push((16, vec![(parent, U(3)), (32, B(true))]));
    skewed.extend([(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)].map(|(x, y)| (5, vec![(parent, U(4)), (24, F(x)), (25, F(y))])));
    skewed.extend([(20, vec![(parent, U(1))]), (18, vec![(parent, U(9)), (37, C(0xffff_0000))])]);
    let (_, notes) = import_bytes("skewed.riv", &riv_bytes(7, &[], &skewed)).unwrap();
    assert_eq!(notes, ["paths in a group inside a Shape that turns and sizes them unevenly (left out)"]);
    // (The same where the inner group's turn is keyed there from none: said, as it comes to it.)
    skewed[4].1 = vec![(parent, U(2))];
    skewed.extend([(31, vec![(55, S("go")), (56, U(10)), (57, U(10))]), (25, vec![(51, U(3))]), (26, vec![(53, U(15))])]);
    skewed.extend([(30, vec![(67, U(0)), (68, U(1)), (70, F(0.0))]), (30, vec![(67, U(10)), (68, U(1)), (70, F(std::f32::consts::FRAC_PI_4))])]);
    let (source, notes) = import_bytes("skewed.riv", &riv_bytes(7, &[], &skewed)).unwrap();
    assert_eq!(notes, ["paths in a group inside a Shape that turns and sizes them unevenly (left out)"], "{source}");
}

#[test]
fn a_rive_file_comes_in_with_its_sounds() {
    use serde_json::json;
    use Rv::*;
    let parent = 5;
    // Two sounds (406), each with its bytes (106), the file's assets 0 and 1; an artboard
    // with an event that plays the first (407: its asset, 408) and one that plays none.
    let wave = b"RIFF\x24\x00\x00\x00WAVEfmt ".to_vec();
    let objects = vec![
        (23, vec![]),
        (406, vec![(203, S("beep"))]),
        (106, vec![(212, D(wave.clone()))]),
        (406, vec![(203, S("unheard"))]),
        (106, vec![(212, D(wave))]),
        (1, vec![(7, F(100.0)), (8, F(100.0))]),
        (407, vec![(parent, U(0)), (4, S("boom")), (408, U(0))]),
        (407, vec![(parent, U(0)), (4, S("quiet"))]),
    ];
    let (source, notes) = import_bytes("sounds.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    // The first comes into the document with its bytes, and the event names it: the host
    // plays it as the event is reported. The one of no sound plays none, unsaid; the second
    // sound, that no event plays, is said.
    let sounds: Vec<_> = all(&source, "AudioAsset").iter().map(|sound| sound["name"].clone()).collect();
    assert_eq!(sounds, [json!("beep")]);
    assert_eq!(all(&source, "Event"), [json!({ "type": "Event", "name": "boom", "asset": "beep" }), json!({ "type": "Event", "name": "quiet" })]);
    assert_eq!(notes, ["sounds that no event plays"]);
    // (A sound the file holds no bytes of (hosted elsewhere, asset 2): its event's is said.)
    let mut far = objects.clone();
    far.insert(5, (406, vec![(203, S("far"))]));
    far.push((407, vec![(parent, U(0)), (4, S("away")), (408, U(2))]));
    let (_, notes) = import_bytes("far.riv", &riv_bytes(7, &[], &far)).unwrap();
    assert!(notes.contains(&"sounds of events that are not in the file".to_string()), "{notes:?}");
    // (Nor one whose bytes are empty: its event's only, not as one no event plays.)
    let mut empty = objects.clone();
    empty[4] = (106, vec![(212, D(vec![]))]);
    empty.push((407, vec![(parent, U(0)), (4, S("hollow")), (408, U(1))]));
    let (_, notes) = import_bytes("empty.riv", &riv_bytes(7, &[], &empty)).unwrap();
    assert_eq!(notes, ["sounds of events that are not in the file"]);
}

#[test]
fn a_view_model_two_levels_down_keeps_its_properties_past_255() {
    use Rv::*;
    // `top` holds `mid` (a view model), which holds `big`, of 300 numbers; its 256th is a view
    // model (`deep`): all 300 come in, and `deep`, which a key three levels down cannot reach
    // (under 255), is said.
    let mut objects = vec![
        (435, vec![(557, S("top"))]),
        (436, vec![(557, S("mid")), (565, U(1))]),
        (435, vec![(557, S("m"))]),
        (436, vec![(557, S("big")), (565, U(2))]),
        (435, vec![(557, S("b"))]),
    ];
    for i in 0..300 {
        let name: &'static str = Box::leak(format!("p{i}").into_boxed_str());
        objects.push(if i == 255 { (436, vec![(557, S("deep")), (565, U(2))]) } else { (431, vec![(557, S(name))]) });
    }
    objects.push((1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]));
    let (source, notes) = import_bytes("big.riv", &riv_bytes(7, &[], &objects)).unwrap();
    let names: Vec<String> = all(&source, "Property").iter().map(|p| p["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"mid-big-p0".to_string()) && names.contains(&"mid-big-p299".to_string()), "{names:?}");
    assert_eq!(names.len(), 299, "{names:?}");
    assert!(notes.iter().any(|n| n.starts_with("view-model properties that are view models")), "{notes:?}");
}

#[test]
fn a_rive_text_input_comes_in_as_zuris() {
    use serde_json::json;
    use Rv::*;
    // A TextInput (569) in one line, obscured, of 8 at most, with its TextStyle (573: Outfit at
    // 20), its TextInputText's red fill (572), a TextInputCursor (571) with a blue one, and a
    // FocusData (653). Places: the artboard 0, the input 1, the style 2, the text 3 (its fill 4
    // and color 5), the cursor 6 (its fill 7 and color 8), the focus 9.
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    let objects = vec![
        (23, vec![]),
        (141, vec![(203, S("Outfit"))]),
        (106, vec![(212, D(font))]),
        (1, vec![(7, F(200.0)), (8, F(100.0))]),
        (569, vec![(5, U(0)), (13, F(20.0)), (14, F(10.0)), (817, S("hi")), (979, U(0)), (1095, U(1)), (489, U(8)), (490, U(3)), (1094, U(2))]),
        (573, vec![(5, U(1)), (274, F(20.0)), (279, U(0))]),
        (572, vec![(5, U(1))]),
        (20, vec![(5, U(3))]),
        (18, vec![(5, U(4)), (37, C(0xffff_0000))]),
        (571, vec![(5, U(1))]),
        (20, vec![(5, U(6))]),
        (18, vec![(5, U(7)), (37, C(0xff00_00ff))]),
        (653, vec![(5, U(1))]),
    ];
    let (source, notes) = import_bytes("input.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let input = all(&source, "TextInput").remove(0);
    let types: Vec<&str> = input["children"].as_array().unwrap().iter().map(|c| c["type"].as_str().unwrap()).collect();
    assert_eq!(
        (&input["asset"], &input["size"], &input["text"], &input["obscured"], &input["maxCharacters"], input.get("multiline")),
        (&json!("Outfit"), &json!(20.0), &json!("hi"), &json!(true), &json!(8), None)
    );
    // (Of 3 lines at most, in the middle of its box: Rive's 2; with no box, which only a scroll
    // viewport gives it, said.)
    assert_eq!((&input["maxLines"], &input["verticalAlign"]), (&json!(3), &json!("middle")));
    assert_eq!(
        (types, &input["children"][0]["color"], &input["children"][1]["children"][0]["color"]),
        (vec!["Fill", "Caret", "Focus"], &json!("#ff0000"), &json!("#0000ff"))
    );
    assert_eq!(notes, ["the vertical alignment of text inputs not in a scroll viewport of a fixed size"]);
    // In many lines, in a scroll viewport: `view` (1), 100 by 40, padded 5 each side by its style
    // (2), holding `list` (3) with its ScrollConstraint (4); the input (5) in `list` is set in
    // `view`'s box less its padding, 90 by 30, and so not said.
    let font = std::fs::read(assets().join("Outfit.ttf")).unwrap();
    let padded: Vec<(u64, Rv)> = [(512, 617), (513, 618), (514, 619), (515, 620)].into_iter().flat_map(|(key, units)| [(key, F(5.0)), (units, U(1))]).collect();
    let viewed = vec![
        (23, vec![]),
        (141, vec![(203, S("Outfit"))]),
        (106, vec![(212, D(font))]),
        (1, vec![(7, F(200.0)), (8, F(100.0))]),
        (409, vec![(5, U(0)), (4, S("view")), (7, F(100.0)), (8, F(40.0))]),
        (420, [vec![(5, U(1))], padded].concat()),
        (409, vec![(5, U(1)), (4, S("list")), (7, F(100.0)), (8, F(200.0))]),
        (521, vec![(5, U(3))]),
        (569, vec![(5, U(3)), (817, S("hi"))]),
        (573, vec![(5, U(5)), (274, F(20.0)), (279, U(0))]),
    ];
    let (source, notes) = import_bytes("viewed.riv", &riv_bytes(7, &[], &viewed)).unwrap();
    let input = all(&source, "TextInput").remove(0);
    assert_eq!((&input["width"], &input["height"], &input["multiline"]), (&json!(90.0), &json!(30.0), &json!(true)), "{source}");
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn a_font_a_text_input_uses_stays_whole() {
    // What will be typed is not known: `glyphs` does not cut the font of a TextInput.
    let source = |ty: &str| {
        format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@Outfit.ttf", "glyphs": "" }},
              {{ "type": "Artboard", "width": 10, "height": 10, "children": [ {{ "type": "{ty}", "asset": "Outfit", "text": "hi", "size": 10 }} ] }} ] }}"#
        )
    };
    let size = |ty: &str| zuri_import::build(&source(ty), &assets()).unwrap().len();
    assert!(size("TextInput") > 100_000 && size("Text") < 30_000, "{} {}", size("TextInput"), size("Text"));
}

#[test]
fn a_rive_gamepad_listener_comes_in_as_zuris() {
    use Rv::*;
    // A view model (435) with a number `x` (431); the artboard of it (583); `pad` (place 1), with a
    // FocusData (653). A listener (654) on `pad` hears the gamepad (973), its left stick across
    // (974: an axis, 0), and sets `x` (its property 473, bound back) to that axis (487: 10, 0).
    let objects = vec![
        (23, vec![]),
        (435, vec![(557, S("vm"))]),
        (431, vec![(557, S("x"))]),
        (1, vec![(7, F(100.0)), (8, F(100.0)), (583, U(0))]),
        (2, vec![(5, U(0)), (4, S("pad"))]),
        (653, vec![(5, U(1))]),
        (53, vec![(55, S("machine"))]),
        (57, vec![]),
        (63, vec![]),
        (654, vec![(224, U(1))]),
        (973, vec![(965, U(17))]),
        (974, vec![(1021, U(1))]),
        (473, vec![]),
        (447, vec![(586, U(636)), (588, D(vec![0, 0])), (587, U(1))]),
        (487, vec![(453, U(10)), (454, U(0))]),
    ];
    let (source, notes) = import_bytes("pad.riv", &riv_bytes(7, &[], &objects)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let heard: Vec<_> = all(&source, "Listener").into_iter().filter(|l| l["event"] == "gamepad").collect();
    assert_eq!(
        heard,
        [
            serde_json::json!({ "type": "Listener", "event": "gamepad", "target": "pad", "input": "x", "action": "set", "value": 0.0, "padValue": "axis", "padIndex": 0,
            "children": [ { "type": "GamepadInput", "gamepad": "axis", "slot": 0 } ] })
        ],
        "{source} {notes:?}"
    );
    // One that hears the pointer's enter too (114), and a second gamepad type: the button 3's
    // release (974: phase 2), and one of no phase (0, said). One gamepad Listener has both
    // types' inputs; the pointer's sets `x` to the act's own value (5), said.
    let mut more = objects.clone();
    more[9] = (114, vec![(224, U(1))]);
    more[12] = (473, vec![(243, F(5.0))]);
    more.splice(12..12, [(973, vec![(965, U(17))]), (974, vec![(1021, U(0)), (1019, U(3)), (1020, U(2))]), (974, vec![(1021, U(0)), (1020, U(0))])]);
    let (source, notes) = import_bytes("pad.riv", &riv_bytes(7, &[], &more)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let heard = all(&source, "Listener");
    assert_eq!(
        heard,
        [
            serde_json::json!({ "type": "Listener", "event": "enter", "target": "pad", "input": "x", "action": "set", "value": 5.0 }),
            serde_json::json!({ "type": "Listener", "event": "gamepad", "target": "pad", "input": "x", "action": "set", "value": 5.0, "padValue": "axis", "padIndex": 0,
                "children": [ { "type": "GamepadInput", "gamepad": "axis", "slot": 0 }, { "type": "GamepadInput", "gamepad": "button", "slot": 3, "phase": "up" } ] }),
        ],
        "{source} {notes:?}"
    );
    for said in
        ["a gamepad's value set by a listener that hears more than the gamepad (there, its own value)", "gamepad inputs of a kind or a phase Zuri has not"]
    {
        assert!(notes.iter().any(|n| n == said), "{said} {notes:?}");
    }
}

#[test]
fn a_rive_scroll_constraint_comes_in_as_a_layout_that_scrolls() {
    use serde_json::json;
    use Rv::*;
    // Elastic physics (525: friction 4, elastic 0.5); an artboard; `view`, 60 by 50 (place 1);
    // in it `list` (2), 60 by 200, its ScrollConstraint (521: snaps, by the physics, 30 down
    // already), and two items 100 tall.
    let objects = |physics: (u64, Vec<(u64, Rv)>), scroll: Vec<(u64, Rv)>| {
        vec![
            (23, vec![]),
            physics,
            (1, vec![(7, F(100.0)), (8, F(100.0))]),
            (409, vec![(5, U(0)), (4, S("view")), (7, F(60.0)), (8, F(50.0))]),
            (409, vec![(5, U(1)), (4, S("list")), (7, F(60.0)), (8, F(200.0))]),
            (521, [vec![(5, U(2))], scroll].concat()),
            (409, vec![(5, U(2)), (4, S("a")), (7, F(60.0)), (8, F(100.0))]),
            (409, vec![(5, U(2)), (4, S("b")), (7, F(60.0)), (8, F(100.0))]),
        ]
    };
    let elastic = (525, vec![(728, F(4.0)), (730, F(0.5))]);
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &objects(elastic, vec![(724, B(true)), (726, U(0)), (760, F(-30.0))]))).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    let got = |key: &str| list[key].clone();
    assert_eq!(
        ["scroll", "scrolled", "elastic", "snap", "grow", "width", "height"].map(got),
        [json!(true), json!(30.0), json!(0.5), json!(true), json!(1.0), json!(60.0), json!(null)],
        "{source} {notes:?}"
    );
    // (0.0768, to three places.)
    assert_eq!(got("momentum"), json!(0.077));
    assert!(notes.is_empty(), "{notes:?}");
    // (Across, it keeps its own width: it fills the viewport's height, the way it scrolls.)
    // It scrolls: the wheel takes it down to its end (150 of 200 do not fit), and no further.
    let file = File::load(&zuri_import::build(&source, &assets()).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    let mut px = vec![0u8; 100 * 100 * 4];
    let view = inst.fit(Fit::Contain, 0.5, 0.5, 100.0, 100.0);
    inst.render(&mut Raster::default(), &mut px, 100, 100, view);
    assert!(inst.wheel(30.0, 25.0, 0.0, 500.0) && !inst.wheel(30.0, 25.0, 0.0, 10.0) && inst.wheel(30.0, 25.0, 0.0, -10.0));
    // Clamped physics (524): it stops where it is let go and snaps not, as Rive's; across its
    // flow: said; going round, `loops`.
    let (source, notes) =
        import_bytes("scroll.riv", &riv_bytes(7, &[], &objects((524, vec![]), vec![(724, B(true)), (726, U(0)), (722, U(0)), (851, B(true))]))).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    assert_eq!(
        ["scroll", "elastic", "momentum", "snap", "loops"].map(|key| list[key].clone()),
        [json!(true), json!(null), json!(null), json!(null), json!(true)]
    );
    assert_eq!(notes, ["scroll constraints across their content's flow (Zuri's goes along it)"]);
    // Elastic physics of no friction, giving past 1: no momentum, Zuri's 1, said. One on the
    // artboard itself (which no layout holds): said once.
    let mut more = objects((525, vec![(728, F(0.0)), (730, F(1.5))]), vec![(726, U(0))]);
    more.push((521, vec![(5, U(0))]));
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    assert_eq!(["elastic", "momentum"].map(|key| list[key].clone()), [json!(1.0), json!(null)]);
    assert_eq!(
        notes,
        [
            "elastic scroll physics that give past 0 to 1 at their ends (Zuri's keeps to it)",
            "scroll constraints of an artboard (it does not scroll)",
            "scroll physics with no friction, or less (it stops where it is let go)"
        ]
    );
    // Twice as far as the pointer (its `dragMultiplier`, 1029), and neither the pointer
    // (`interactive`, 891) nor the wheel (`scrollFlags`' first bit, 466) moving it.
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &objects((524, vec![]), vec![(1029, F(2.0)), (891, B(false)), (466, U(0))]))).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    assert_eq!(["dragRate", "interactive", "wheel"].map(|key| list[key].clone()), [json!(2.0), json!(false), json!(false)]);
    assert!(notes.is_empty(), "{notes:?}");
    // A scroll bar: a track (6) beside the view, its thumb (7) with a ScrollBarConstraint (522)
    // that names the list's ScrollConstraint (3) and does not size itself.
    let mut more = objects((525, vec![]), vec![(726, U(0))]);
    more.extend([
        (409, vec![(5, U(0)), (4, S("track")), (7, F(10.0)), (8, F(50.0))]),
        (409, vec![(5, U(6)), (4, S("thumb")), (7, F(10.0)), (8, F(20.0))]),
        (522, vec![(5, U(7)), (725, U(3)), (734, B(false))]),
    ]);
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let thumb = all(&source, "Layout").into_iter().find(|l| l["name"] == "thumb").unwrap();
    assert_eq!([thumb["scrollBar"].clone(), thumb["ownLength"].clone()], [json!("list"), json!(true)], "{source}");
    assert!(notes.is_empty(), "{notes:?}");
    // The artboard as its track (the thumb in it); and, with the list hidden (a style of
    // display none, 420 with 596), a thumb of its own size, said.
    let mut more = objects((525, vec![]), vec![(726, U(0))]);
    more.extend([(409, vec![(5, U(0)), (4, S("thumb")), (7, F(10.0)), (8, F(20.0))]), (522, vec![(5, U(6)), (725, U(3))])]);
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    let thumb = all(&source, "Layout").into_iter().find(|l| l["name"] == "thumb").unwrap();
    assert_eq!((thumb["scrollBar"].clone(), notes), (json!("list"), Vec::<String>::new()));
    more.push((420, vec![(5, U(2)), (596, U(1))]));
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    let thumb = all(&source, "Layout").into_iter().find(|l| l["name"] == "thumb").unwrap();
    assert_eq!(thumb.get("scrollBar"), None);
    assert!(notes.contains(&"scroll bars of a layout that is not in the document (thumbs of their own size)".to_string()), "{notes:?}");
    // The view model's `x` (435, 431) bound to its `scrollIndex` (763) and `y` to its offset down
    // (760, the other way): Binds of the list's `scrollIndex` and `scrolled`.
    let bind = |key: u64, property: u8| (447, vec![(586, U(key)), (588, D(vec![0, property])), (587, U(0))]);
    let mut more = objects((525, vec![]), vec![(726, U(0))]);
    more.splice(1..1, [(435, vec![(557, S("vm"))]), (431, vec![(557, S("x"))]), (431, vec![(557, S("y"))])]);
    more[5].1.push((583, U(0)));
    more.splice(9..9, [bind(763, 0), bind(760, 1)]);
    let (source, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    zuri_import::build(&source, &assets()).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    let binds: Vec<_> = list["children"].as_array().unwrap().iter().filter(|c| c["type"] == "Bind").cloned().collect();
    assert_eq!(
        binds,
        [json!({ "type": "Bind", "source": "x", "property": "scrollIndex" }), json!({ "type": "Bind", "source": "y", "property": "scrolled", "mul": -1.0 })],
        "{source} {notes:?}"
    );
    // Going round (851), a bind of its percent down (762) is said: a carousel has no part of the way.
    let mut round = more.clone();
    round[8].1.push((851, B(true)));
    round.insert(9, bind(762, 1));
    let (_, notes) = import_bytes("scroll.riv", &riv_bytes(7, &[], &round)).unwrap();
    assert!(notes.contains(&"binds of ScrollConstraint's scrollPercentY".to_string()), "{notes:?}");
    // Both ways (722: 2): Zuri's goes down its column, and the binds are still of that.
    more[8].1.push((722, U(2)));
    let (source, _) = import_bytes("scroll.riv", &riv_bytes(7, &[], &more)).unwrap();
    let list = all(&source, "Layout").into_iter().find(|l| l["name"] == "list").unwrap();
    assert_eq!(list["children"].as_array().unwrap().iter().filter(|c| c["type"] == "Bind").count(), 2, "{source}");
}

/// A `.riv` of `objects`, imported and then built: its source and what was said to be left out.
/// (What imports must build: one odd object costs a note, not the whole file.)
fn riv_builds(objects: &[(u64, Vec<(u64, Rv)>)]) -> (String, Vec<String>) {
    let (source, notes) = import_bytes("odd.riv", &riv_bytes(7, &[], objects)).unwrap();
    if let Err(why) = zuri_import::build(&source, &assets()) {
        panic!("{why}\nnotes: {notes:?}\n{}", &source[..source.len().min(6000)]);
    }
    (source, notes)
}

fn riv_board() -> (u64, Vec<(u64, Rv)>) {
    (1, vec![(4, Rv::S("Main")), (7, Rv::F(200.0)), (8, Rv::F(100.0))])
}

/// Keys (30) of the property `key` of the place `of`, 9 at frame 0 and 5 at frame `last`.
fn riv_keyed(of: u64, key: u64, last: u64) -> [(u64, Vec<(u64, Rv)>); 4] {
    use Rv::*;
    [(25, vec![(51, U(of))]), (26, vec![(53, U(key))]), (30, vec![(68, U(1)), (70, F(9.0))]), (30, vec![(67, U(last)), (68, U(1)), (70, F(5.0))])]
}

#[test]
fn rive_groups_that_hold_one_another_end() {
    use Rv::*;
    let ring = || vec![(23, vec![]), riv_board(), (2, vec![(5, U(2))]), (2, vec![(5, U(1))])];
    let lost = "objects that nothing of their artboard holds".to_string();
    // One of them keyed, or followed by a joystick: each looked up through what holds it, for ever.
    let mut keyed = ring();
    keyed.push((31, vec![(57, U(60))]));
    keyed.extend(riv_keyed(1, 13, 60));
    let mut followed = ring();
    followed.push((148, vec![(5, U(0)), (313, U(1))]));
    for objects in [keyed, followed] {
        let (_, notes) = riv_builds(&objects);
        assert!(notes.iter().any(|note| note.starts_with(&lost)), "{notes:?}");
    }
}

#[test]
fn an_odd_rive_object_costs_a_note_and_not_the_file() {
    use Rv::*;
    let has = |notes: &[String], what: &str| assert!(notes.iter().any(|note| note.contains(what)), "{what}: {notes:?}");
    // A component list is found by its name, as a nested artboard is: no "/" in it, no number.
    for (name, given) in [("rows", "rows"), ("cards/list", "cards-list"), ("2024", "nested 2024")] {
        let (source, _) = riv_builds(&[
            (23, vec![]),
            (435, vec![(557, S("Host"))]),
            (434, vec![(557, S("rows"))]),
            (437, vec![(566, U(0))]),
            (441, vec![(554, U(0))]),
            (427, vec![(549, U(1)), (550, U(0))]),
            (435, vec![(557, S("Row"))]),
            (431, vec![(557, S("w"))]),
            (437, vec![(566, U(1))]),
            (1, vec![(4, S("Main")), (7, F(90.0)), (8, F(90.0)), (583, U(0))]),
            (559, vec![(4, S(name)), (5, U(0))]),
            (447, vec![(586, U(800)), (588, D(vec![0, 0]))]),
            (1, vec![(4, S("Row")), (7, F(9.0)), (8, F(9.0)), (583, U(1))]),
        ]);
        assert_eq!(all(&source, "NestedArtboard")[0]["name"], given);
    }
    // A path left out, for its groups skew it, and keys of its width.
    let mut skewed =
        vec![(23, vec![]), riv_board(), (3, vec![(5, U(0))]), (2, vec![(5, U(1)), (16, F(2.0))]), (2, vec![(5, U(2)), (15, F(std::f32::consts::FRAC_PI_4))])];
    skewed.extend([(7, vec![(5, U(3)), (20, F(9.0)), (21, F(9.0))]), (31, vec![(55, S("go")), (57, U(60))])]);
    skewed.extend(riv_keyed(4, 20, 60));
    has(&riv_builds(&skewed).1, "keys of Rectangle width");
    // A layout in a group, placed absolutely.
    has(
        &riv_builds(&[
            (23, vec![]),
            riv_board(),
            (2, vec![(5, U(0))]),
            (409, vec![(5, U(1)), (7, F(50.0)), (8, F(40.0)), (494, U(3))]),
            (420, vec![(5, U(2)), (597, U(2))]),
        ])
        .1,
        "layouts in a group",
    );
    // A joystick that follows a path; a draw rule over one.
    let path = || vec![(23, vec![]), riv_board(), (3, vec![(5, U(0))]), (7, vec![(5, U(1)), (20, F(9.0)), (21, F(9.0))])];
    let mut stick = path();
    stick.push((148, vec![(5, U(0)), (313, U(2))]));
    assert!(all(&riv_builds(&stick).0, "Joystick")[0].get("handleSource").is_none());
    let mut rule = path();
    rule.extend([(49, vec![(5, U(1)), (121, U(4))]), (48, vec![(5, U(3)), (119, U(2))])]);
    riv_builds(&rule);
    // The focus of a nested artboard; a constraint of the artboard itself.
    let card = || (1, vec![(4, S("Card")), (7, F(9.0)), (8, F(9.0))]);
    has(&riv_builds(&[(23, vec![]), riv_board(), (92, vec![(5, U(0)), (197, U(1))]), (653, vec![(5, U(1))]), card()]).1, "the focus of a nested artboard");
    has(&riv_builds(&[(23, vec![]), riv_board(), (2, vec![(5, U(0))]), (87, vec![(5, U(0)), (173, U(1))])]).1, "constraints of an artboard");
    // A nested artboard left out, for it holds itself, of its host's view model.
    has(
        &riv_builds(&[
            (23, vec![]),
            (435, vec![]),
            (431, vec![(557, S("w"))]),
            (1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))]),
            (92, vec![(5, U(0)), (197, U(0))]),
            (447, vec![(586, U(13)), (588, D(vec![0, 0]))]),
        ])
        .1,
        "it would never end",
    );
    // An input of a nested machine given twice: the last.
    let twice = [(23, vec![]), riv_board(), (92, vec![(5, U(0)), (197, U(1))]), (95, vec![(5, U(1))]), (123, vec![(5, U(2)), (237, U(0)), (238, B(true))])];
    let mut twice = twice.to_vec();
    twice.extend([(123, vec![(5, U(2)), (237, U(0)), (238, B(false))]), card(), (53, vec![(55, S("m"))]), (59, vec![(138, S("lit"))])]);
    let starts = all(&riv_builds(&twice).0, "Start");
    assert_eq!(starts.iter().map(|s| s["value"].clone()).collect::<Vec<_>>(), [serde_json::json!(false)]);
    // (A number given to it after is none that it takes: said, and it has the last of its kind.)
    twice.insert(6, (124, vec![(5, U(2)), (237, U(0)), (239, F(0.5))]));
    let (source, notes) = riv_builds(&twice);
    assert_eq!(all(&source, "Start").iter().map(|s| s["value"].clone()).collect::<Vec<_>>(), [serde_json::json!(false)]);
    has(&notes, "or of another kind");
    // A color where no paint is, bound; and a converter that multiplies past any number.
    let bound = |mut objects: Vec<(u64, Vec<(u64, Rv)>)>, key: u64| {
        objects.push((447, vec![(586, U(key)), (588, D(vec![0, 0]))]));
        objects
    };
    let model =
        |kind: u64| vec![(23, vec![]), (435, vec![]), (kind, vec![(557, S("w"))]), (1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))]), (3, vec![(5, U(0))])];
    let mut color = model(440);
    color.push((18, vec![(5, U(1))]));
    has(&riv_builds(&bound(color, 37)).1, "binds of SolidColor's colorValue");
    let mut times = vec![(23, vec![]), (435, vec![]), (431, vec![(557, S("w"))]), (500, vec![(682, U(2)), (681, F(1e5))]), (499, vec![])];
    times.extend((0..10).map(|_| (498, vec![(679, U(0))])));
    times.extend([(1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))]), (3, vec![(5, U(0))]), (447, vec![(586, U(13)), (588, D(vec![0, 0])), (660, U(1))])]);
    has(&riv_builds(&times).1, "binds through a converter");
}

#[test]
fn a_rive_bind_to_a_view_model_that_is_not_there_is_left_out() {
    use Rv::*;
    // (A number of 65,535, or of all ones, was the artboard's own view model's; the largest of all, a panic.)
    for (model, binds) in [(0, 1), (7, 0), (0xffff, 0), (0xffff_ffff, 0), (u64::MAX, 0)] {
        let mut path = Vec::new();
        varuint(&mut path, model);
        path.push(0);
        let (source, _) = riv_builds(&[
            (23, vec![]),
            (435, vec![]),
            (431, vec![(557, S("w"))]),
            (1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))]),
            (3, vec![(5, U(0))]),
            (447, vec![(586, U(13)), (588, D(path))]),
        ]);
        assert_eq!(all(&source, "Bind").len(), binds, "view model {model}");
    }
}

#[test]
fn rive_keys_and_actions_of_what_has_no_such_thing_are_none() {
    use Rv::*;
    // A joystick that poses an animation with a group's `x` (13) of itself, or with its own `y`
    // (300) of the group its handle follows: neither has that. (Taken for its handle's, and the
    // group's, the file did not build.)
    for (of, key) in [(3, 13), (3, 90), (2, 300), (2, 24)] {
        let mut stick = vec![(23, vec![]), riv_board(), (2, vec![(5, U(0))]), (2, vec![(5, U(0))]), (148, vec![(5, U(1)), (301, U(0)), (313, U(2))])];
        stick.push((31, vec![(57, U(60))]));
        stick.extend(riv_keyed(of, key, 60));
        riv_builds(&stick);
    }
    // Draw rules in a rectangle, which target is on keyed: a path is not drawn over or under.
    let mut ruled = vec![(23, vec![]), riv_board(), (3, vec![(5, U(0))]), (7, vec![(5, U(1)), (20, F(9.0)), (21, F(9.0))])];
    ruled.extend([
        (20, vec![(5, U(1))]),
        (18, vec![(5, U(3))]),
        (49, vec![(5, U(2))]),
        (31, vec![(57, U(60))]),
        (25, vec![(51, U(5))]),
        (26, vec![(53, U(121))]),
    ]);
    riv_builds(&ruled);
    // A group moved to the pointer by a listener for the focus (14), which has none.
    let mut focus = vec![(23, vec![]), riv_board(), (2, vec![(5, U(0)), (4, S("a"))]), (653, vec![(5, U(1))]), (2, vec![(5, U(0)), (4, S("b"))])];
    focus.extend([(53, vec![(55, S("m"))]), (114, vec![(224, U(1)), (225, U(14))]), (126, vec![(240, U(3))])]);
    riv_builds(&focus);
    // A nested bool given a value, and by another keyed: the keys' is its value.
    let card = (1, vec![(4, S("Card")), (7, F(20.0)), (8, F(20.0))]);
    let mut lit = vec![(23, vec![]), riv_board(), (92, vec![(5, U(0)), (197, U(1))]), (95, vec![(5, U(1))])];
    lit.extend([(123, vec![(5, U(2)), (237, U(0)), (238, B(true))]), (123, vec![(5, U(2)), (237, U(0)), (238, B(true))])]);
    lit.extend([(31, vec![(57, U(60))]), (25, vec![(51, U(3))]), (26, vec![(53, U(238))]), (84, vec![(67, U(0)), (181, B(true))])]);
    lit.extend([card, (53, vec![(55, S("m"))]), (59, vec![(138, S("lit"))])]);
    let (source, _) = riv_builds(&lit);
    assert_eq!((all(&source, "Start").len(), all(&source, "Bind").len()), (0, 1), "{source}");
}

/// A file of a few KB whose parts multiply: so much written, and the rest said (each was half a
/// gigabyte and more at three times the size).
fn riv_is_kept_small(objects: &[(u64, Vec<(u64, Rv)>)], said: &str) {
    let (source, notes) = import_bytes("many.riv", &riv_bytes(7, &[], objects)).unwrap();
    assert!(source.len() < 100 << 20, "{} bytes", source.len());
    assert!(notes.iter().any(|note| note.contains(said)), "{notes:?}");
}

#[test]
fn a_rive_states_events_on_each_way_out_are_so_many() {
    use Rv::*;
    let mut o = vec![(23, vec![]), riv_board(), (128, vec![(5, U(0))]), (53, vec![]), (57, vec![]), (63, vec![]), (62, vec![]), (61, vec![])];
    o.extend((0..700).map(|_| (169, vec![(392, U(1)), (393, U(1))])));
    o.extend((0..700).map(|_| (65, vec![(151, U(0))])));
    riv_is_kept_small(&o, "past what a file may have of");
}

#[test]
fn a_rive_lists_items_values_are_so_many() {
    use Rv::*;
    let mut o = vec![(23, vec![]), (435, vec![]), (434, vec![(557, S("rows"))]), (437, vec![(566, U(0))]), (441, vec![(554, U(0))])];
    o.extend((0..700).map(|_| (427, vec![(549, U(1)), (550, U(0))])));
    o.push((435, vec![]));
    o.extend((0..700).map(|_| (431, vec![])));
    o.push((437, vec![(566, U(1))]));
    o.extend([(1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))]), (559, vec![(5, U(0))]), (447, vec![(586, U(800)), (588, D(vec![0, 0]))])]);
    o.push((1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(1))]));
    riv_is_kept_small(&o, "past what a file may have of");
}

#[test]
fn a_rive_view_model_that_holds_itself_is_so_much() {
    use Rv::*;
    let mut o = vec![(23, vec![]), (435, vec![(557, S("Vm"))])];
    o.extend((0..9).map(|_| (436, vec![(557, S("a")), (565, U(0))])));
    o.extend((0..70).map(|_| (431, vec![(557, S("w"))])));
    o.extend((0..12).map(|_| (1, vec![(7, F(9.0)), (8, F(9.0)), (583, U(0))])));
    riv_is_kept_small(&o, "view-model properties that are view models");
}

#[test]
fn rive_groups_keyed_over_many_frames_are_looked_at_so_far() {
    use Rv::*;
    // 40 paths in 40 groups, each keyed five ways over 10,000 frames: 15 seconds of looking, of 6 KB.
    let mut objects = vec![(23, vec![]), riv_board(), (3, vec![(5, U(0))])];
    objects.extend((1..=40).map(|k| (2, vec![(5, U(k))])));
    objects.extend((0..40).map(|_| (7, vec![(5, U(41)), (20, F(5.0)), (21, F(5.0))])));
    objects.push((31, vec![(57, U(10_000))]));
    for group in 2..=41 {
        (13..=17).for_each(|key| objects.extend(riv_keyed(group, key, 10_000)));
    }
    let begun = std::time::Instant::now();
    let (_, notes) = import_bytes("swing.riv", &riv_bytes(7, &[], &objects)).unwrap();
    assert!(!notes.is_empty() && begun.elapsed().as_secs() < 60, "{:?}: {notes:?}", begun.elapsed());
}

#[test]
fn a_shader_too_deep_for_the_stack_is_refused() {
    let shade = |body: String| zuri_import::translate_shader(&format!("fn shade(uv: vec2f) -> vec4f {{ {body} }}"));
    // (Each operator is a call deeper: 20,000 of them ended the process.)
    for deep in [
        format!("return vec4f(0.0{});", " + 1.0".repeat(20_000)),
        format!("return vec4f({}1.0);", "-".repeat(20_000)),
        format!("return vec4f({}1.0{});", "(".repeat(20_000), ")".repeat(20_000)),
    ] {
        assert!(shade(deep).unwrap_err().0.contains("more than 1000 operators"));
    }
    // (So is each `else if`, and each declaration that names the next.)
    let elses = |n: usize| format!("if (uv.x > 2.0) {{ }}{} return vec4f(1.0);", " else if (uv.x > 1.0) { }".repeat(n));
    assert!(shade(elses(20_000)).unwrap_err().0.contains("longer than 256 KB"));
    assert!(shade(elses(1001)).unwrap_err().0.contains("more than 1000 `else`s"));
    shade(elses(1000)).unwrap();
    let aliases: String = (1..12_000).rev().map(|n| format!("alias T{n}=T{};", n - 1)).collect();
    let chain = |more: &str| zuri_import::translate_shader(&format!("{aliases}alias T0=f32;{more}fn shade(uv: vec2f) -> vec4f {{ return vec4f(1.0); }}"));
    chain("").unwrap();
    assert!(chain(&" ".repeat(60_000)).unwrap_err().0.contains("longer than 256 KB"));
    // (As many as may be are written, on a test's small stack; and what a comment draws is no operator.)
    shade(format!("/* {0} */ // {0}\n return vec4f(uv.x{1});", "-+".repeat(2000), " + uv.y".repeat(490))).unwrap();
}

#[test]
fn a_shader_with_a_long_table_builds_and_what_is_deep_in_a_list_is_refused() {
    let shade = |body: String| zuri_import::translate_shader(&format!("fn shade(uv: vec2f) -> vec4f {{ {body} }}"));
    // A table is wide, not deep: 1,024 colors, each four operators.
    let table = "vec3f(0.1, 0.5, 0.25), ".repeat(1024);
    shade(format!("let table = array<vec3f, 1024>({table}); return vec4f(table[3], 1.0);")).unwrap();
    // Deep as an argument, whichever of them, and through the commas of a type.
    let sum = " + 1.0".repeat(900);
    let deep = |inner: String| format!("max({inner}{sum}, 0.0)");
    let typed = format!("0.0{sum} + array<f32, 1>(1.0)[0]{sum}");
    for body in [deep(deep("0.0".into())), format!("max(0.0, {typed})"), typed] {
        assert!(shade(format!("return vec4f({body});")).unwrap_err().0.contains("more than 1000 operators"));
    }
}

#[test]
fn a_lottie_whose_layers_are_one_anothers_parents_ends() {
    use lot::*;
    // A chain of 20,000, a ring of 300, and a layer in itself.
    let moved = |n: usize, parent: usize| with(with(json!({ "ty": 3, "ip": 0, "op": 60, "ks": ks([1.0, 0.0]) }), "ind", json!(n)), "parent", json!(parent));
    let note = "parents of layers more than 50 up, or that go round in a ring (those past that move nothing)";
    let last = with(square([0.0, 100.0], RED), "parent", json!(1));
    let chain: Vec<Value> = (1..5000).map(|n| moved(n, n + 1)).chain([last.clone()]).collect();
    let ring: Vec<Value> = (1..=300).map(|n| moved(n, n % 300 + 1)).chain([last.clone()]).collect();
    let own = vec![moved(1, 1), last.clone()];
    for (layers, name, right) in [(chain, "chain", 50), (ring, "ring", 50), (own, "own", 1)] {
        let (source, notes) = imported(&format!("{name}-of-parents.json"), json!([]), json!(layers));
        assert_eq!(notes, [note], "{name}");
        let px = render(&source, 200, 200, 0.0);
        assert_eq!((pixel(&px, 200, right, 100)[3], pixel(&px, 200, right + 12, 100)[3]), (255, 0), "{name}");
    }
    // (One of three is whole, as it was.)
    let (source, notes) = imported(
        "three-parents.json",
        json!([]),
        json!([moved(1, 2), moved(2, 3), json!({ "ty": 3, "ind": 3, "ip": 0, "op": 60, "ks": ks([40.0, 0.0]) }), last]),
    );
    let px = render(&source, 200, 200, 0.0);
    assert_eq!((notes.len(), pixel(&px, 200, 34, 100)[3], pixel(&px, 200, 50, 100)[3], pixel(&px, 200, 20, 100)[3]), (0, 255, 255, 0));
}

#[test]
fn a_lottie_shape_drawn_backwards_is_a_hole() {
    use lot::*;
    // A nonzero fill of a square of 40 and in it another of 20, and beside them two ellipses: `d` 3
    // goes the other way round, which leaves a hole.
    let back = |shape: Value| with(shape, "d", json!(3));
    let round = |at: f64, size: f64| json!({ "ty": "el", "p": v([at, 100.0]), "s": v([size, size]) });
    let shapes = |back: &dyn Fn(Value) -> Value| {
        layer([0.0, 0.0], json!([rect([50.0, 100.0], 40.0), back(rect([50.0, 100.0], 20.0)), round(150.0, 40.0), back(round(150.0, 20.0)), fill(RED)]))
    };
    let at = |source: &str| {
        let px = render(source, 200, 200, 0.0);
        [50, 35, 150, 135, 141].map(|x| pixel(&px, 200, x, 100)[3])
    };
    let (source, notes) = imported("backwards.json", json!([]), json!([shapes(&back)]));
    assert_eq!((at(&source), notes.len()), ([0, 255, 0, 255, 0], 0));
    assert_eq!(at(&imported("forwards.json", json!([]), json!([shapes(&|s| s)])).0), [255; 5]);
    // (Its corners rounded, by itself or from outside; keyed, it goes the usual way, said.)
    let mut soft = back(rect([50.0, 100.0], 20.0));
    soft["r"] = v(10);
    let (source, _) = imported("backwards-round.json", json!([]), json!([layer([0.0, 0.0], json!([rect([50.0, 100.0], 40.0), soft, fill(RED)]))]));
    let px = render(&source, 200, 200, 0.0);
    assert_eq!((pixel(&px, 200, 50, 100)[3], pixel(&px, 200, 41, 91)[3]), (0, 255));
    let mut grows = back(rect([50.0, 100.0], 20.0));
    grows["s"] = keyed((0.0, json!([20, 20])), (60.0, json!([30, 30])), None);
    let (_, notes) = imported("backwards-keyed.json", json!([]), json!([layer([0.0, 0.0], json!([grows, fill(RED)]))]));
    assert!(notes[0].starts_with("rectangles and ellipses drawn backwards"), "{notes:?}");
}

#[test]
fn odd_lottie_files_are_no_panic_and_no_flood() {
    use lot::*;
    // A repeater whose transform's turn is a number and not a property.
    let repeater =
        json!({ "ty": "rp", "c": v(3), "o": v(0), "tr": { "r": 5, "p": v([10, 0]), "a": v([0, 0]), "s": v([100, 100]), "so": v(100), "eo": v(100) } });
    imported("bare-number.json", json!([]), json!([layer([0.0, 0.0], json!([rect([50.0, 50.0], 10.0), fill(RED), repeater]))]));
    // Numbers past what path booleans can count with: an error, or a file; no panic.
    let far = json!([rect([1e39, 0.0], 1e39), rect([0.0, 0.0], 10.0), { "ty": "mm", "mm": 2 }, fill(RED)]);
    let file = json!({ "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [layer([0.0, 0.0], far)] });
    let _ = import_bytes("far-merge.json", file.to_string().as_bytes());
    // 100,000 keys of no value: each is where the one before it is (each looked for it anew, all the way down).
    let mut keys = vec![json!({ "t": 0, "s": [10, 50] })];
    keys.extend((1..100_000).map(|t| json!({ "t": f64::from(t) / 2000.0 })));
    let mut layer_of = square([0.0, 0.0], RED);
    layer_of["ks"]["p"] = json!({ "a": 1, "k": keys });
    let (source, _) = imported("empty-keys.json", json!([]), json!([layer_of]));
    assert_eq!(pixel(&render(&source, 200, 200, 1.0), 200, 10, 50)[3], 255);
}

#[test]
fn a_lottie_of_many_fills_is_no_flood() {
    use lot::*;
    // 800 squares, each with a fill of its own: a fill paints all before it, which is a third of a
    // million squares.
    let many: Vec<Value> = (0..800).flat_map(|_| [rect([50.0, 50.0], 10.0), fill(RED)]).collect();
    let (source, notes) = imported("many-fills.json", json!([]), json!([layer([0.0, 0.0], json!(many))]));
    assert!(source.len() < 100 << 20 && notes[0].starts_with("shapes painted again"), "{} bytes {notes:?}", source.len());
}

#[test]
fn a_lottie_of_the_same_shapes_filled_again_is_no_flood_and_what_is_new_after_a_merge_is_drawn() {
    use lot::*;
    let count = |source: &str| source.matches("\"Rectangle\"").count() + source.matches("\"Path\"").count();
    let empty = || json!({ "ty": "gr", "it": [{ "ty": "tr" }] });
    let merge = || json!({ "ty": "mm", "mm": 2 });
    let squares = |n: usize| (0..n).map(|_| rect([50.0, 50.0], 10.0)).collect::<Vec<Value>>();
    // 1,000 squares, and 600 fills with an empty group between them: none has a new square.
    let again = |n: usize| (0..n).flat_map(|_| [fill(RED), empty()]).collect::<Vec<Value>>();
    let (source, notes) = imported("same-fills.json", json!([]), json!([layer([0.0, 0.0], json!([squares(1000), again(600)].concat()))]));
    assert!(count(&source) < 300_000 && notes.iter().any(|n| n.starts_with("shapes painted again")), "{} {notes:?}", count(&source));
    // (With all of that spent, a layer's five squares, filled and merged, and six new ones: the fill
    // after paints them all, as nothing has before.)
    let new = [squares(5), vec![fill(RED), merge()], vec![rect([150.0, 150.0], 20.0); 6], vec![fill(RED)]].concat();
    let layers = json!([layer([0.0, 0.0], json!([squares(1000), again(600)].concat())), layer([0.0, 0.0], json!(new))]);
    for layers in [layers.clone(), json!([layers[1], layers[0]])] {
        let (source, _) = imported("new-after-merge.json", json!([]), layers);
        assert_eq!(pixel(&render(&source, 200, 200, 0.0), 200, 150, 150)[3], 255);
    }
}

#[test]
fn a_dotlottie_machine_of_many_states_or_one_called_entry_builds() {
    use lot::*;
    let mut shape = square([0.0, 0.0], RED);
    shape["ks"]["p"] = json!({ "a": 1, "k": (0..1000).map(|t| json!({ "t": f64::from(t) / 20.0, "s": [t % 200, 50] })).collect::<Vec<_>>() });
    let lottie = json!({ "fr": 30, "ip": 0, "op": 60, "w": 200, "h": 200, "layers": [shape] }).to_string();
    let machine = |states: Vec<Value>, initial: &str| json!({ "initial": initial, "states": states, "inputs": [], "interactions": [] }).to_string();
    let state = |name: &str| json!({ "type": "PlaybackState", "name": name, "animation": "a", "autoplay": true });
    let archive = |machine: String| {
        let manifest = br#"{ "version": "2", "animations": [{ "id": "a" }], "stateMachines": [{ "id": "m" }] }"#;
        import_bytes(
            "machine.lottie",
            &zip(&[("manifest.json", manifest, false), ("a/a.json", lottie.as_bytes(), false), ("s/m.json", machine.as_bytes(), false)]),
        )
        .unwrap()
    };
    // (Zuri's own entry was called that too, and the file did not build.)
    let (source, _) = archive(machine(vec![state("entry"), state("next")], "entry"));
    zuri_import::build(&source, &assets()).unwrap();
    // 1,000 states of one timeline of 2,000 keys.
    let (source, notes) = archive(machine((0..1000).map(|n| state(&format!("s{n}"))).collect(), "s0"));
    assert!(source.len() < 100 << 20 && notes.iter().any(|n| n.starts_with("a state machine's states past")), "{} bytes {notes:?}", source.len());
}

#[test]
fn an_svg_opens_no_file_and_its_gradients_are_where_they_lie() {
    // The colors of a gradient from corner to corner of a wide box lie along its other
    // diagonal: the same color at the box's bottom left, its middle and its top right.
    let svg = |defs: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="50"><defs>{defs}</defs><rect width="200" height="50" fill="url(#g)"/></svg>"##
        )
    };
    let stops = r##"<stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/>"##;
    let (source, notes) = import_bytes("corner.svg", svg(&format!(r##"<linearGradient id="g" x2="1" y2="1">{stops}</linearGradient>"##)).as_bytes()).unwrap();
    let px = render(&source, 200, 50, 0.0);
    let reds = [(2, 48), (100, 25), (197, 1), (2, 1), (197, 48)].map(|(x, y)| i32::from(pixel(&px, 200, x, y)[0]));
    assert!(reds[..3].iter().all(|r| (r - 128).abs() < 6) && reds[3] < 8 && reds[4] > 247 && notes.is_empty(), "{reds:?} {notes:?}");
    // What Zuri has not is said: an oval, one that begins off its middle, one that repeats.
    for (gradient, said) in [
        (format!(r##"<radialGradient id="g">{stops}</radialGradient>"##), "ovals"),
        (format!(r##"<radialGradient id="g" gradientUnits="userSpaceOnUse" cx="50" cy="25" r="20" fx="40" fy="25">{stops}</radialGradient>"##), "begin away"),
        (format!(r##"<linearGradient id="g" x2="0.2" spreadMethod="reflect">{stops}</linearGradient>"##), "repeat"),
    ] {
        let (_, notes) = import_bytes("noted.svg", svg(&gradient).as_bytes()).unwrap();
        assert!(notes.len() == 1 && notes[0].contains(said), "{said}: {notes:?}");
    }
    // An arc past any picture is refused (it was cut into 10^10 curves), and a long fraction, or an
    // entity's path, is not.
    let path = |d: &str| {
        import_bytes(
            "arc.svg",
            format!(r##"<!DOCTYPE svg [<!ENTITY p "M0 0H5V5Z">]><svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><path d="{d}"/></svg>"##)
                .as_bytes(),
        )
    };
    for d in ["M0 0A1e60 1 0 1 1 10 10", "M0 0A1E+60 1 0 1 1 10 10", "M0 0A1000000000000000000000000000000000000000000000000000000000000 1 0 1 1 10 10"] {
        assert!(path(d).unwrap_err().contains("too large"), "{d}");
    }
    for d in ["M0 0.1234567890123456789A5 5 0 1 1 10 1e-20", "&p;", "M0,0h1e1v5z", "M0 0é"] {
        path(d).unwrap();
    }
    // A picture it names is not opened: a pipe, which waited for ever.
    #[cfg(unix)]
    {
        let pipe = scratch().join("pipe.png");
        let _ = std::fs::remove_file(&pipe);
        assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let text = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="{}" width="5" height="5"/><rect width="5" height="5"/></svg>"##,
            pipe.display()
        );
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(import_bytes("pipe.svg", text.as_bytes()).is_ok()));
        assert_eq!(wait.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
    }
}

/// A `.gltf` of `nodes` that show mesh 0, a triangle in the plane x + y = 1, its corners' normals
/// at a right angle to it; with `more` of its own at the top.
fn triangle(nodes: serde_json::Value, more: serde_json::Value) -> serde_json::Value {
    let n = std::f32::consts::FRAC_1_SQRT_2;
    let floats = [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, n, n, 0.0, n, n, 0.0, n, n, 0.0];
    let bytes: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
    let mut doc = serde_json::json!({ "asset": { "version": "2.0" }, "scene": 0, "scenes": [{ "nodes": [0] }], "nodes": nodes,
        "buffers": [{ "byteLength": 72, "uri": format!("data:application/octet-stream;base64,{}", zuri_core::json::base64_encode(&bytes)) }],
        "bufferViews": [{ "buffer": 0, "byteLength": 72 }],
        "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 1] },
            { "bufferView": 0, "byteOffset": 36, "componentType": 5126, "count": 3, "type": "VEC3" }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1 } }] }] });
    doc.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    doc
}

#[test]
fn a_gltf_is_no_larger_than_it_means_and_reads_nothing_but_its_own() {
    use serde_json::json;
    let read = |doc: &serde_json::Value, dir: Option<&std::path::Path>| zuri_import::gltf(doc.to_string().as_bytes(), dir).map(|m| m.mesh).map_err(|e| e.0);
    let one = json!([{ "mesh": 0 }]);
    // Nodes in themselves, or each twice in the one before (2^30 of the last).
    let twice: Vec<_> = (0..30).map(|n| json!({ "children": [n + 1, n + 1] })).chain([json!({ "mesh": 0 })]).collect();
    for nodes in [json!([{ "mesh": 0, "children": [0] }]), json!(twice)] {
        assert!(read(&triangle(nodes, json!({})), None).unwrap_err().contains("in two places"));
    }
    // 200 million vertices that have no bytes.
    let sparse = json!({ "count": 1, "indices": { "bufferView": 0, "componentType": 5125 }, "values": { "bufferView": 0 } });
    let empty = json!({ "accessors": [{ "componentType": 5126, "count": 200_000_000, "type": "VEC3", "min": [0, 0, 0], "max": [0, 0, 0], "sparse": sparse }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }] });
    let why = read(&triangle(one.clone(), empty), None).unwrap_err();
    assert!(why.contains("too large"), "{why}");
    // Its buffer beside it, its name escaped; not from the folder above, nor by a whole path.
    let dir = scratch().join("gltf");
    std::fs::create_dir_all(dir.join("model")).unwrap();
    let bytes = zuri_core::json::base64_decode(triangle(one.clone(), json!({}))["buffers"][0]["uri"].as_str().unwrap().split_once(',').unwrap().1).unwrap();
    std::fs::write(dir.join("model/my mesh.bin"), &bytes).unwrap();
    std::fs::write(dir.join("other.bin"), &bytes).unwrap();
    let named = |uri: &str| read(&triangle(one.clone(), json!({ "buffers": [{ "byteLength": 72, "uri": uri }] })), Some(&dir.join("model")));
    assert_eq!(named("my%20mesh.bin").unwrap().pos.len(), 3);
    for elsewhere in ["../other.bin", &dir.join("other.bin").to_string_lossy()] {
        assert!(named(elsewhere).unwrap_err().contains("cannot read"), "{elsewhere}");
    }
    // Vertices nearer one another than they are long: the reader panics, which is an error.
    let near = json!({ "bufferViews": [{ "buffer": 0, "byteLength": 72, "byteStride": 4 }] });
    let broken = import_bytes("near.gltf", triangle(one, near).to_string().as_bytes());
    assert!(broken.is_err(), "{broken:?}");
}

#[test]
fn a_mesh_sized_one_way_keeps_its_light_and_an_opaque_one_its_color() {
    use serde_json::json;
    // Twice as wide, the plane x + y = 1 is x / 2 + y = 1: its normal is (1, 2) and not (2, 1).
    let sized = |scale: [f32; 3], more: serde_json::Value| {
        zuri_import::gltf(triangle(json!([{ "mesh": 0, "scale": scale }]), more).to_string().as_bytes(), None).unwrap().mesh
    };
    let near = |n: [f32; 3], x: f32, y: f32| (n[0] - x).abs() < 1e-3 && (n[1] - y).abs() < 1e-3;
    let long = 5f32.sqrt();
    let n = sized([2.0, 1.0, 1.0], json!({})).nrm[0];
    assert!(near(n, 1.0 / long, 2.0 / long), "{n:?}");
    // (Mirrored, it goes with the surface.)
    let n = sized([-1.0, 1.0, 1.0], json!({})).nrm[0];
    assert!(near(n, -std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2), "{n:?}");
    // An alpha counts where the material blends, and not where it says nothing (it is opaque).
    let painted = |mode: serde_json::Value| {
        let mut material = json!({ "pbrMetallicRoughness": { "baseColorFactor": [1, 0, 0, 0.5] } });
        material.as_object_mut().unwrap().extend(mode.as_object().unwrap().clone());
        sized([1.0; 3], json!({ "materials": [material], "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0, "NORMAL": 1 }, "material": 0 }] }] })).col
            [0]
    };
    assert_eq!((painted(json!({}))[3], painted(json!({ "alphaMode": "BLEND" }))[3]), (255, 128));
    // A factor is linear (the format's words): half the light is sRGB's 188.
    let half = json!({ "pbrMetallicRoughness": { "baseColorFactor": [0.5, 0.0, 0.002, 1] } });
    assert_eq!(painted(half), [188, 0, 7, 255]);
}

#[test]
fn an_obj_material_may_have_spaces_in_its_name_and_a_line_go_on() {
    let dir = scratch().join("obj");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("my colors.mtl"), "newmtl light red\nKd 1 0 0\nnewmtl light blue\nKd 0 0 1\n").unwrap();
    std::fs::write(dir.join("more.mtl"), "newmtl green\nKd 0 1 0\n").unwrap();
    let mesh = |lib: &str, material: &str| {
        let text = format!("mtllib {lib}\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl {material}\nf 1 2 \\\n 3\n");
        zuri_import::obj(&text, Some(&dir)).unwrap().mesh
    };
    let (red, blue) = (mesh("my colors.mtl", "light red"), mesh("my colors.mtl", "light blue"));
    assert_eq!((red.idx.len(), red.col[0], blue.col[0]), (3, [255, 0, 0, 255], [0, 0, 255, 255]));
    // (A comment ends with its line, a path in it or not.)
    let mesh_of = |text: &str| zuri_import::obj(text, None).unwrap().mesh.idx.len();
    assert_eq!(mesh_of("# from C:\\models\\\nv 0 0 0\nv 1 0 0 # C:\\\r\nv 0 1 0\nf 1 2 \\\r\n3\n"), 3);
    // (Several files in one line, as the format has it.)
    std::fs::write(dir.join("red.mtl"), "newmtl red\nKd 1 0 0\n").unwrap();
    assert_eq!((mesh("red.mtl more.mtl", "green").col[0], mesh("red.mtl more.mtl", "red").col[0]), ([0, 255, 0, 255], [255, 0, 0, 255]));
}
