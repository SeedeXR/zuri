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

#[test]
fn fbx_glb_and_obj_agree() {
    let read = |name: &str| std::fs::read(assets().join(name)).unwrap();
    let meshes: Vec<Mesh> = vec![
        zuri_import::fbx(&read("rings.fbx")).unwrap(),
        zuri_import::gltf(&read("rings.glb"), None).unwrap(),
        zuri_import::obj(&String::from_utf8(read("rings.obj")).unwrap(), Some(&assets())).unwrap(),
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

#[test]
fn imported_models_render_the_same_picture() {
    let frames: Vec<Vec<u8>> =
        ["rings.fbx", "rings.glb", "rings.obj"].iter().map(|f| render(&zuri_import::import_file(&assets().join(f)).unwrap(), 256, 256, 0.5)).collect();
    let covered = frames[0].chunks(4).filter(|p| p[3] > 0).count();
    assert!(covered > 256 * 256 / 5, "the model fills a good part of the viewport, got {covered} px");
    for other in &frames[1..] {
        let off = frames[0].iter().zip(other).filter(|(a, b)| a.abs_diff(**b) > 24).count();
        assert!(off * 100 < frames[0].len(), "{off} channel values differ between importers");
    }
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
            "an image that the file does not have",
            "track mattes other than the alpha of a solid or of one filled shape (what they cut is drawn whole)"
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
    assert_eq!([is(&start, 130, 100), is(&start, 130, 75)], [none, [0, 1, 0, 1]], "a matte is not drawn");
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
        json!({ "type": "Fill", "children": [{ "type": "RadialGradient", "radius": 5.0, "children": [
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
    let star = json!([{ "ty": "sr", "sy": 1, "p": v([0, 0]), "pt": v(5), "or": v(15), "ir": v(6), "r": v(0) }, { "ty": "rd", "r": v(3) }, fill(RED)]);
    assert_eq!(imported("round.json", json!([]), json!([layer([100.0, 100.0], star)])).1, ["rounded corners on stars and polygons"]);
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
    assert_eq!([cut(grows.clone(), 0.0).0, cut(grows, 40.0).0], [[red, none, none], [red, red, red]]);
    assert_eq!(cut(json!([with(mask("a", small.clone()), "o", v(50))]), 0.0).1, ["a mask's opacity, feather and expansion"]);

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
    assert_eq!(
        matted(json!([matte(json!({})), whole(2)])),
        ([red, red, red], 1),
        "an inverted matte is not taken: all of what it cuts is drawn, and that is said"
    );
    // A matte that is hidden, or not there at the time, is a matte all the same; and a `tt` of 0 is no matte.
    assert_eq!(matted(json!([matte(json!({ "hd": true })), whole(1)])), ([none, red, none], 0));
    assert_eq!(matted(json!([matte(json!({ "ip": 70, "op": 90 })), whole(1)])), ([none, red, none], 0));
    assert_eq!(matted(json!([whole(0)])), ([red, red, red], 0));
    // A matte that is one filled shape, under what it cuts, which names it: a green square of 20 at (100, 60).
    let under = with(with(square([100.0, 60.0], GREEN), "td", json!(1)), "ind", json!(7));
    assert_eq!(matted(json!([with(whole(1), "tp", json!(7)), under])), ([none, red, none], 0));
    // One whose fill goes by the even-odd rule has its hole: a square of 120 with one of 40 in it, about (100, 100).
    let ring = layer([100.0, 100.0], json!([rect([0.0, 0.0], 120.0), rect([0.0, 0.0], 40.0), { "ty": "fl", "c": v(GREEN), "o": v(100), "r": 2 }]));
    let px = render(&imported("ring.json", json!([]), json!([with(ring, "td", json!(1)), whole(1)])).0, 200, 200, 0.0);
    assert_eq!([is(&px, 30, 100), is(&px, 60, 100), is(&px, 100, 100)], [none, red, none]);
    // A matte with a stroke about its fill cuts by the fill, and that is said.
    let edged =
        with(layer([100.0, 60.0], json!([rect([0.0, 0.0], 20.0), { "ty": "st", "c": v(GREEN), "o": v(100), "w": v(10) }, fill(GREEN)])), "td", json!(1));
    assert_eq!(matted(json!([edged, whole(1)])), ([none, red, none], 1));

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
    assert!(shader.hlsl.contains("zuri_fragment") && shader.hlsl.contains("cbuffer"), "{}", shader.hlsl);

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
    assert!(size(&whole) > 100_000 && size(&small) < 16_000, "{} -> {}", size(&whole), size(&small));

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
