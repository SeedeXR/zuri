//! One focused scene per feature, checked through the public API. If a feature is listed
//! as done in docs/parity.md, a test here (or in runtime.rs) drives it.

use std::sync::Arc;
use zuri_core::geom::{self, Mat};
use zuri_core::schema::p;
use zuri_core::{format, json, raster, File, Fit, Instance, Pointer, Raster};

fn load(children: &str) -> Arc<File> {
    let src = format!(r#"{{ "zuri": 1, "children": [ {children} ] }}"#);
    let objects = json::compile(&src, &|_| unreachable!()).unwrap_or_else(|e| panic!("{e}"));
    File::load(&format::write(&objects, 0).unwrap()).unwrap()
}

/// An instance of the first artboard, playing its first state machine or animation.
fn play(file: &Arc<File>) -> Instance {
    let mut inst = Instance::new(file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    inst
}

/// Render 1:1 (straight alpha) and return a pixel reader.
fn pixels(inst: &mut Instance) -> impl Fn(u32, u32) -> [u8; 4] {
    let (w, h) = (inst.width() as u32, inst.height() as u32);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let view = inst.fit(Fit::None, 0.5, 0.5, w as f32, h as f32);
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    raster::unpremultiply(&mut px);
    move |x, y| px[((y * w + x) * 4) as usize..][..4].try_into().unwrap()
}

#[test]
fn a_host_draws_through_a_renderer_of_its_own() {
    // A renderer that says each call and passes it on to the CPU one: it is given the clip, the
    // fill and the end of the clip, in order, and draws what `render` draws.
    struct Said<'a>(raster::Cpu<'a>, Vec<&'static str>);
    impl raster::Renderer for Said<'_> {
        fn scissor(&self) -> [i32; 4] {
            self.0.scissor()
        }
        fn set_scissor(&mut self, s: [i32; 4]) {
            self.1.push("scissor");
            self.0.set_scissor(s);
        }
        fn push_clip(&mut self, cs: &[geom::Contour], rule: u32, invert: bool) {
            self.1.push("clip");
            self.0.push_clip(cs, rule, invert);
        }
        #[cfg(feature = "masks")]
        fn push_mask(&mut self, cover: &[u8], invert: bool) {
            self.1.push("mask");
            self.0.push_mask(cover, invert);
        }
        fn pop_clip(&mut self) {
            self.1.push("unclip");
            self.0.pop_clip();
        }
        fn fill(&mut self, cs: &[geom::Contour], rule: u32, paint: &raster::Paint, opacity: f32, blend: u32, feather: f32, inner: Option<geom::P>) {
            self.1.push("fill");
            self.0.fill(cs, rule, paint, opacity, blend, feather, inner);
        }
    }
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Shape", "name": "mask", "x": 50, "y": 50, "children": [ { "type": "Ellipse", "width": 40, "height": 40 } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "source": "mask" },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let (mut raster, mut px) = (Raster::default(), vec![0u8; 100 * 100 * 4]);
    assert!(raster::Cpu::new(&mut Raster::default(), &mut px, 101, 100).is_none(), "too few pixels");
    let mut said = Said(raster::Cpu::new(&mut raster, &mut px, 100, 100).unwrap(), Vec::new());
    inst.render_with(&mut said, Mat::IDENTITY);
    // (Kept to the artboard's box, and given back the scissor after.)
    assert_eq!(said.1, ["scissor", "clip", "fill", "unclip", "scissor"]);
    let mut rendered = vec![0u8; 100 * 100 * 4];
    inst.render(&mut Raster::default(), &mut rendered, 100, 100, Mat::IDENTITY);
    assert!(px == rendered && px.iter().any(|b| *b != 0));
}

#[test]
fn a_frame_recorded_as_a_stream_replays_as_it_renders() {
    // Every example, at its size and at twice it: what a Recorder keeps of a frame (runs of
    // rows and their paints, the clips in their coverage), replayed, is the pixels `render` gives.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let read = |name: &str| std::fs::read(dir.join(name)).map_err(|e| zuri_core::Error(e.to_string()));
        let Ok(objects) = json::compile(&std::fs::read_to_string(&path).unwrap(), &read) else { continue };
        // (One whose assets need the importer, a model's mesh, is passed over.)
        let Ok(file) = File::load(&format::write(&objects, 0).unwrap()) else { continue };
        let mut inst = play(&file);
        inst.advance(0.5);
        for scale in [1.0, 2.0] {
            let (w, h) = ((inst.width() * scale) as u32, (inst.height() * scale) as u32);
            let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
            let mut rendered = vec![0u8; (w * h * 4) as usize];
            inst.render(&mut Raster::default(), &mut rendered, w, h, view);
            let (mut raster, mut stream) = (Raster::default(), raster::Stream::default());
            inst.render_with(&mut raster::Recorder::new(&mut raster, &mut stream, w, h), view);
            let mut replayed = vec![0u8; (w * h * 4) as usize];
            stream.replay(&mut raster, &mut replayed);
            assert!(replayed == rendered, "{} at {scale}", path.display());
        }
        seen += 1;
    }
    assert!(seen > 20, "{seen}");
}

fn object(file: &File, name: &str) -> u32 {
    file.objects.iter().position(|o| o.str(p::NAME) == Some(name)).unwrap_or_else(|| panic!("no object named {name}")) as u32
}

fn x_of(inst: &Instance, name: &str) -> f32 {
    inst.world_matrix(object(inst.file(), name)).unwrap().tx
}

const RED: [u8; 4] = [255, 0, 0, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

#[test]
fn a_clip_may_be_off_and_keyed_on() {
    // A square clipped to a circle in the middle by a Clip that is off at rest, and that
    // an animation keys on at frame 30 (of 60) and off again at frame 50.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Shape", "name": "mask", "x": 50, "y": 50, "children": [ { "type": "Ellipse", "width": 40, "height": 40 } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "name": "cut", "source": "mask", "clip": false },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] },
          { "type": "Animation", "fps": 60, "duration": 60, "children": [ { "type": "Track", "target": "cut", "property": "clip", "children": [
            { "type": "Key", "frame": 0, "value": 0, "interp": "hold" }, { "type": "Key", "frame": 30, "value": 1, "interp": "hold" },
            { "type": "Key", "frame": 50, "value": 0, "interp": "hold" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let corner = |inst: &mut Instance| {
        let px = pixels(inst);
        [px(5, 5), px(50, 50)]
    };
    assert_eq!(corner(&mut inst), [RED, RED], "off: drawn whole");
    inst.advance(0.6);
    assert_eq!(corner(&mut inst), [CLEAR, RED], "on: to the circle");
    inst.advance(0.3);
    assert_eq!(corner(&mut inst), [RED, RED], "off again");
}

#[test]
fn clip_restricts_a_subtree_to_another_shapes_outline() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Shape", "name": "mask", "x": 50, "y": 50, "children": [ { "type": "Ellipse", "width": 40, "height": 40 } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "source": "mask" },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##,
    );
    let at = pixels(&mut play(&file));
    assert_eq!(at(50, 50), RED);
    assert_eq!(at(50, 33), RED, "inside the circle's radius of 20");
    assert_eq!(at(50, 27), CLEAR, "outside it");
    assert_eq!(at(5, 5), CLEAR);

    // With the even-odd rule a path inside another cuts a hole: all but the middle shows.
    let ring = |rule: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Shape", "name": "mask", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 80, "height": 80 }}, {{ "type": "Ellipse", "width": 40, "height": 40 }} ] }},
              {{ "type": "Node", "children": [
                {{ "type": "Clip", "source": "mask" {rule} }},
                {{ "type": "Shape", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
        ));
        let at = pixels(&mut play(&file));
        [at(50, 50), at(50, 20), at(5, 5)]
    };
    assert_eq!([ring(""), ring(r#", "fillRule": "evenodd""#)], [[RED, RED, CLEAR], [CLEAR, RED, CLEAR]]);
    // Inverted, a Clip cuts to all but its outline: a hole in the shape of it. With the
    // even-odd rule, to all but the ring (the middle shows, and what is about the square).
    assert_eq!(ring(r#", "invert": true"#), [CLEAR, CLEAR, RED]);
    assert_eq!(ring(r#", "fillRule": "evenodd", "invert": true"#), [RED, CLEAR, RED]);
    // (One in another: what is in the outer one and not in the hole. And a source with
    // no outline at all cuts no hole.)
    let nested = |inner: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Shape", "name": "box", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 80, "height": 80 }} ] }},
              {{ "type": "Shape", "name": "hole", "x": 50, "y": 50, "children": [ {inner} ] }},
              {{ "type": "Node", "children": [ {{ "type": "Clip", "source": "box" }},
                {{ "type": "Node", "children": [ {{ "type": "Clip", "source": "hole", "invert": true }},
                  {{ "type": "Shape", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }} ] }}"##
        ));
        let at = pixels(&mut play(&file));
        [at(50, 50), at(50, 20), at(5, 5)]
    };
    assert_eq!([nested(r#"{ "type": "Ellipse", "width": 40, "height": 40 }"#), nested("")], [[CLEAR, RED, CLEAR], [RED, RED, CLEAR]]);

    // An Image clips with its box; what has no outline of its own is refused at compile time.
    let boxed = |source: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Image", "name": "frame", "x": 50, "y": 50, "width": 20, "height": 20 }},
              {{ "type": "Node", "name": "group", "children": [
                {{ "type": "Clip", "source": "{source}" }},
                {{ "type": "Shape", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }} ] }}"##
        )
    };
    let file = File::load(&format::write(&json::compile(&boxed("frame"), &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
    let at = pixels(&mut play(&file));
    assert_eq!((at(50, 50), at(58, 58), at(62, 50)), (RED, RED, CLEAR));

    // Two of a group that meet edge to edge, wound opposite ways (as character-selection's
    // left card and the corner its fist comes out at), clip as one: no seam where they meet.
    let halves = r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "halves", "children": [
            { "type": "Shape", "children": [ { "type": "Path", "d": "M20 20 L80 20 L80 80 Z" } ] },
            { "type": "Shape", "children": [ { "type": "Path", "d": "M20 20 L20 80 L80 80 Z" } ] } ] },
          { "type": "Node", "children": [ { "type": "Clip", "source": "halves" },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##;
    let at = pixels(&mut play(&load(halves)));
    assert_eq!([30, 41, 50, 67].map(|i| at(i, i)), [RED; 4]);
    // (Under `clockwise` the way round says what is inside: the one wound back is not.)
    let at = pixels(&mut play(&load(&halves.replace(r#""source": "halves""#, r#""source": "halves", "fillRule": "clockwise""#))));
    assert_eq!((at(60, 30), at(30, 60)), (RED, CLEAR));

    // A group clips to all the outlines drawn in it, each where it stands, as one (as
    // Rive's ClippingShape by what holds several Shapes): a dot at 35 (25 in the group,
    // which is at 10) and a square at 85, and not between them (an Image's box is no
    // Shape: not at 60); the pointer too.
    let holes = r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "holes", "x": 10, "children": [
            { "type": "Shape", "x": 25, "y": 50, "children": [ { "type": "Ellipse", "width": 20, "height": 20 } ] },
            { "type": "Image", "x": 50, "y": 50, "width": 10, "height": 10 },
            { "type": "Node", "children": [ { "type": "Shape", "x": 75, "y": 50, "children": [ { "type": "Rectangle", "width": 20, "height": 20 } ] } ] } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "source": "holes" },
            { "type": "Shape", "name": "hit", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] },
          { "type": "Event", "name": "tapped" },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry" } ] },
            { "type": "Listener", "target": "hit", "event": "down", "emit": "tapped" } ] } ] }"##;
    let mut inst = play(&load(holes));
    let at = pixels(&mut inst);
    assert_eq!((at(35, 50), at(85, 50), at(60, 50), at(35, 30)), (RED, RED, CLEAR, CLEAR));
    let mut tapped = |x: f32| {
        inst.pointer(zuri_core::Pointer::Down, x, 50.0);
        inst.pointer(zuri_core::Pointer::Up, x, 50.0);
        inst.take_events().len()
    };
    assert_eq!((tapped(60.0), tapped(85.0)), (0, 1));
    // A group with no Shape clips all away (as Rive's draws nothing of what is clipped).
    let empty = holes
        .replace(r#""source": "holes""#, r#""source": "bare""#)
        .replace(r#"{ "type": "Event", "name": "tapped" },"#, r#"{ "type": "Event", "name": "tapped" }, { "type": "Node", "name": "bare" },"#);
    assert_eq!(pixels(&mut play(&load(&empty)))(85, 50), CLEAR);
    // What has no outline and holds none is refused at compile time.
    let src = format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, holes.replace(r#""source": "holes""#, r#""source": "tapped""#));
    let err = json::compile(&src, &|_| unreachable!()).unwrap_err().0;
    assert!(err.contains("no drawable object is named \"tapped\""), "{err}");
}

#[test]
fn opacity_multiplies_down_the_tree_and_blend_modes_apply() {
    let file = load(
        r##"{ "type": "Artboard", "width": 40, "height": 20, "children": [
          { "type": "Fill", "color": "#ffffff" },
          { "type": "Node", "opacity": 0.5, "children": [
            { "type": "Shape", "x": 10, "y": 10, "opacity": 0.5, "children": [ { "type": "Rectangle", "width": 20, "height": 20 }, { "type": "Fill", "color": "#000000" } ] } ] },
          { "type": "Shape", "x": 30, "y": 10, "blendMode": "multiply", "children": [ { "type": "Rectangle", "width": 20, "height": 20 }, { "type": "Fill", "color": "#808080" } ] } ] }"##,
    );
    let at = pixels(&mut play(&file));
    // 0.5 * 0.5 = 25 % black over white.
    assert!(at(10, 10)[0].abs_diff(191) <= 1, "{:?}", at(10, 10));
    assert_eq!(at(30, 10), [128, 128, 128, 255], "white x mid grey");
}

#[test]
fn nested_artboards_are_live_instances() {
    let file = load(
        r##"{ "type": "Artboard", "name": "Parent", "width": 100, "height": 100, "children": [
          { "type": "NestedArtboard", "artboard": "Child", "x": 40, "y": 40, "scaleX": 2, "scaleY": 2 } ] },
        { "type": "Artboard", "name": "Child", "width": 20, "height": 20, "children": [
          { "type": "Fill", "color": "#00ff00" },
          { "type": "Shape", "name": "dot", "x": 5, "y": 10, "children": [ { "type": "Rectangle", "width": 4, "height": 4 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Animation", "name": "slide", "fps": 60, "duration": 60, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 5 }, { "type": "Key", "frame": 60, "value": 15 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    assert_eq!(at(45, 45), [0, 255, 0, 255], "child background, scaled 2x from (40, 40)");
    assert_eq!(at(50, 60), RED, "child dot at child (5, 10)");
    assert_eq!(at(85, 45), CLEAR, "the child clips to its own 20x20 bounds (40 px here)");
    // The child plays its own animation while the parent advances.
    assert!(inst.advance(1.0));
    let at = pixels(&mut inst);
    assert_eq!(at(70, 60), RED, "dot moved to child x = 15");
    assert_eq!(at(50, 60), [0, 255, 0, 255]);
}

#[test]
fn a_nested_artboard_goes_at_its_speed() {
    let scene = |speed: &str, keys: &str| {
        format!(
            r##"{{ "type": "Artboard", "name": "Parent", "width": 100, "height": 100, "children": [
              {{ "type": "NestedArtboard", "name": "nest", "artboard": "Child", "x": 40, "y": 40, "scaleX": 2, "scaleY": 2{speed} }}{keys} ] }},
            {{ "type": "Artboard", "name": "Child", "width": 20, "height": 20, "children": [
              {{ "type": "Shape", "name": "dot", "x": 5, "y": 10, "children": [ {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
              {{ "type": "Animation", "name": "slide", "fps": 60, "duration": 60, "loop": "loop", "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [ {{ "type": "Key", "frame": 0, "value": 5 }}, {{ "type": "Key", "frame": 60, "value": 15 }} ] }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "go" }} ] }},
                {{ "type": "State", "name": "go", "animation": "slide" }} ] }} ] }} ] }}"##
        )
    };
    // At 0 it holds where it is, and is no new picture: an animation or a state machine.
    for what in ["slide", "m"] {
        let mut inst = play(&load(&scene(&format!(r#", "speed": 0, "play": "{what}""#), "")));
        inst.advance(0.0);
        assert!(!inst.advance(0.5), "{what}: a nested artboard held still is no new picture");
        assert_eq!(pixels(&mut inst)(50, 60), RED, "{what}: the dot is at its first frame");
    }
    // Keyed: still for half a second, then twice as fast (each step at the speed it ends at).
    let keys = r#", { "type": "Animation", "name": "go", "fps": 60, "duration": 60, "children": [
      { "type": "Track", "target": "nest", "property": "speed", "children": [
        { "type": "Key", "frame": 0, "value": 0, "interp": "hold" }, { "type": "Key", "frame": 30, "value": 2, "interp": "hold" } ] } ] }"#;
    let mut inst = play(&load(&scene("", keys)));
    inst.advance(0.0);
    inst.advance(0.4);
    assert_eq!(pixels(&mut inst)(50, 60), RED, "still before the half second");
    inst.advance(0.4);
    let at = pixels(&mut inst);
    assert_eq!((at(50, 60), at(66, 60), at(70, 60)), (CLEAR, RED, CLEAR), "then 0.4 s at twice the speed: the dot at child x = 13");
    // A seek takes the speed keyed at the time it goes to, wherever it came from.
    assert!(inst.seek(0.2));
    inst.advance(0.0);
    assert_eq!(pixels(&mut inst)(50, 60), RED, "at 0.2 s it is still: the dot at its first frame");
    // A seek runs it at its speed too: at half, a second of the host's is half of its.
    let mut inst = play(&load(&scene(r#", "speed": 0.5"#, r#", { "type": "Animation", "name": "idle", "duration": 60 }"#)));
    assert!(inst.seek(1.0));
    inst.advance(0.0);
    let at = pixels(&mut inst);
    assert_eq!((at(50, 60), at(60, 60)), (CLEAR, RED), "the dot at child x = 10");
}

#[test]
fn a_nested_artboard_plays_more_than_one_thing() {
    // The child's `slide` moves `dot` across (child x 5 to 15 in a second, over and over); its
    // `rise` moves `lift` down once (child y 4 to 14 in a second). The nest plays `slide`, and a
    // Play of it `rise` as well, at the speed the host's keys give it. (Host = 40 + 2 x child.)
    let scene = |keys: &str| {
        format!(
            r##"{{ "type": "Artboard", "name": "Parent", "width": 100, "height": 100, "children": [
              {{ "type": "NestedArtboard", "name": "nest", "artboard": "Child", "x": 40, "y": 40, "scaleX": 2, "scaleY": 2, "play": "slide", "children": [
                {{ "type": "Play", "name": "rising", "play": "rise" }} ] }}{keys} ] }},
            {{ "type": "Artboard", "name": "Child", "width": 30, "height": 30, "children": [
              {{ "type": "Shape", "name": "dot", "x": 5, "y": 10, "children": [ {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
              {{ "type": "Shape", "name": "lift", "x": 15, "y": 4, "children": [ {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
              {{ "type": "Animation", "name": "slide", "fps": 60, "duration": 60, "loop": "loop", "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [ {{ "type": "Key", "frame": 0, "value": 5 }}, {{ "type": "Key", "frame": 60, "value": 15 }} ] }} ] }},
              {{ "type": "Animation", "name": "rise", "fps": 60, "duration": 60, "children": [
                {{ "type": "Track", "target": "lift", "property": "y", "children": [ {{ "type": "Key", "frame": 0, "value": 4 }}, {{ "type": "Key", "frame": 60, "value": 14 }} ] }} ] }} ] }}"##
        )
    };
    let speed = |keys: &str| {
        format!(
            r#", {{ "type": "Animation", "name": "go", "fps": 60, "duration": 120, "children": [ {{ "type": "Track", "target": "rising", "property": "speed", "children": [ {keys} ] }} ] }}"#
        )
    };
    // Both at once: at half a second the dot is at child x 10, the lift at child y 9.
    let mut inst = play(&load(&scene("")));
    inst.advance(0.5);
    let at = pixels(&mut inst);
    assert_eq!((at(60, 60), at(70, 58), at(70, 48)), (RED, RED, CLEAR), "half way, each on its own");
    // A one-shot stays at its end; the loop goes on.
    assert!(inst.advance(1.0));
    assert_eq!(pixels(&mut inst)(70, 68), RED, "the lift at its end, child y 14");
    // Its speed keyed by the host: held at 0, the lift stays where it starts while the dot slides.
    let mut inst = play(&load(&scene(&speed(r#"{ "type": "Key", "frame": 0, "value": 0, "interp": "hold" }"#))));
    inst.advance(0.5);
    let at = pixels(&mut inst);
    assert_eq!((at(60, 60), at(70, 48)), (RED, RED), "the dot slides, the lift holds");
    // (A seek takes that speed too.)
    assert!(inst.seek(0.5));
    inst.advance(0.0);
    assert_eq!(pixels(&mut inst)(70, 48), RED, "held at its start after a seek");
    // Turned back at half a second, it goes back from where it is (each step at the speed it
    // ends at): 0.49 s on, 0.26 s back, child y 6.3.
    let keys = r#"{ "type": "Key", "frame": 0, "value": 1, "interp": "hold" }, { "type": "Key", "frame": 30, "value": -1, "interp": "hold" }"#;
    let mut inst = play(&load(&scene(&speed(keys))));
    inst.advance(0.49);
    inst.advance(0.26);
    let at = pixels(&mut inst);
    assert_eq!((at(70, 53), at(70, 61)), (RED, CLEAR), "back from child y 8.9, not from its end");
    // (Past its end, a one-shot stays there: turned back after 1.49 s, 0.26 s back is child y 11.4.)
    let keys = r#"{ "type": "Key", "frame": 0, "value": 1, "interp": "hold" }, { "type": "Key", "frame": 90, "value": -1, "interp": "hold" }"#;
    let mut late = play(&load(&scene(&speed(keys))));
    late.advance(1.49);
    late.advance(0.26);
    let at = pixels(&mut late);
    assert_eq!((at(70, 60), at(70, 68)), (RED, CLEAR), "back from its end, child y 11.4");
    // (Playing nothing but its Play, it is a new picture until the one-shot ends.)
    let mut alone = play(&load(&scene("").replace(r#""play": "slide""#, r#""play": """#)));
    assert!(alone.advance(0.5), "the lift moves");
    alone.advance(1.0);
    assert!(!alone.advance(0.1), "the lift is at its end");
    // (Its Cues report their Events to the host, as a played one's do.)
    let cued =
        scene("").replace(r#"{ "type": "Animation", "name": "rise""#, r#"{ "type": "Event", "name": "halfway" }, { "type": "Animation", "name": "rise""#);
    let cued =
        cued.replace(r#"{ "type": "Track", "target": "lift""#, r#"{ "type": "Cue", "frame": 30, "emit": "halfway" }, { "type": "Track", "target": "lift""#);
    let mut cued = play(&load(&cued));
    cued.take_events();
    cued.advance(0.6);
    assert_eq!(cued.take_events(), ["halfway"]);
    // (One its Animation's own speed plays back starts at its end: half a second back from
    // child y 14 is 9.)
    let back = scene("").replace(r#""name": "rise", "fps": 60"#, r#""name": "rise", "speed": -1, "fps": 60"#);
    let mut back = play(&load(&back));
    back.advance(0.5);
    let at = pixels(&mut back);
    assert_eq!((at(70, 58), at(70, 68), at(70, 48)), (RED, CLEAR, CLEAR), "from its end back to child y 9");
    // A seek runs it to the same time (at the speed it has there): 0.4 s, child y 8.
    assert!(inst.seek(0.4));
    inst.advance(0.0);
    let at = pixels(&mut inst);
    assert_eq!((at(70, 56), at(70, 49)), (RED, CLEAR), "at 0.4 s again");
    // A Play of an Animation the artboard has not is a load error.
    let src = format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, scene("").replace(r#""play": "rise""#, r#""play": "nope""#));
    let objects = json::compile(&src, &|_| unreachable!()).unwrap();
    let err = File::load(&format::write(&objects, 0).unwrap()).err().unwrap().0;
    assert!(err.contains("artboard 'Child' has no Animation named 'nope'"), "{err}");
}

#[test]
#[cfg(feature = "masks")]
fn a_clip_by_what_its_source_draws() {
    // A red square of 100 clipped by `matte`, kept at opacity 0: a square of 100 painted with
    // `paint`, by `by`, inverted or not. (The red's alpha at x 5, 50 and 95, y 50.)
    let shown = |paint: &str, by: &str, invert: bool| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Shape", "name": "matte", "x": 50, "y": 50, "opacity": 0, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {paint} ] }},
              {{ "type": "Node", "children": [
                {{ "type": "Clip", "source": "matte", "by": "{by}", "invert": {invert} }},
                {{ "type": "Shape", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
        )));
        let at = pixels(&mut inst);
        [5, 50, 95].map(|x| at(x, 50)[3])
    };
    // By brightness: a gradient from black to white across, so the red shows from nothing to whole.
    let ramp = r##"{ "type": "Fill", "children": [ { "type": "LinearGradient", "x0": -50, "y0": 0, "x1": 50, "y1": 0, "children": [ { "type": "GradientStop", "position": 0, "color": "#000000" }, { "type": "GradientStop", "position": 1, "color": "#ffffff" } ] } ] }"##;
    let [left, middle, right] = shown(ramp, "brightness", false);
    assert!(left < 20 && (100..160).contains(&middle) && right > 235, "{left} {middle} {right}");
    // Inverted, the rest.
    let [left, _, right] = shown(ramp, "brightness", true);
    assert!(left > 235 && right < 20, "{left} {right}");
    // By alpha: a source half transparent shows it at half, whatever its color.
    let half = shown(r##"{ "type": "Fill", "color": "#00000080" }"##, "alpha", false);
    assert!(half.iter().all(|a| (125..=130).contains(a)), "{half:?}");
    // By its outline (as before): all of it, its alpha or not.
    assert_eq!(shown(r##"{ "type": "Fill", "color": "#00000080" }"##, "outline", false), [255; 3]);
    // A picture's: its left texels opaque, its right ones clear, so the red shows on the left
    // only; and the pointer touches it where it shows, not where the picture is clear.
    let file = load(
        r##"{ "type": "ImageAsset", "name": "half", "bytes": "AAAA", "width": 2, "height": 2 },
        { "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "picture", "opacity": 0, "children": [ { "type": "Image", "asset": "half", "x": 50, "y": 50, "width": 100, "height": 100 } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "source": "picture", "by": "alpha" },
            { "type": "Shape", "name": "hit", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] },
          { "type": "Event", "name": "tapped" },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry" } ] },
            { "type": "Listener", "target": "hit", "event": "down", "emit": "tapped" } ] } ] }"##,
    );
    file.set_image(object(&file, "half"), 2, 2, &[0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 0]).unwrap();
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    assert_eq!((at(20, 50), at(80, 50)), (RED, CLEAR));
    inst.pointer(zuri_core::Pointer::Down, 20.0, 50.0);
    inst.pointer(zuri_core::Pointer::Up, 20.0, 50.0);
    assert_eq!(inst.take_events().len(), 1, "the pointer touches the red where it shows");
    inst.pointer(zuri_core::Pointer::Down, 80.0, 50.0);
    inst.pointer(zuri_core::Pointer::Up, 80.0, 50.0);
    assert!(inst.take_events().is_empty(), "nor where its picture is clear");
    // (What was weighed there holds for that step alone: the picture opaque all over and a step
    // on, the editor's picking there finds the red by its outline.)
    assert_ne!(inst.hit_test(80.0, 50.0), Some(object(&file, "hit")));
    file.set_image(object(&file, "half"), 2, 2, &[0, 0, 0, 255].repeat(4)).unwrap();
    inst.advance(0.0);
    assert_eq!(inst.hit_test(80.0, 50.0), Some(object(&file, "hit")));
    // (A source that is a `solo` draws the one it shows: of a square on the left and one on the
    // right, the left.)
    let mut solo = play(&load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "pick", "opacity": 0, "solo": 1, "children": [
            { "type": "Shape", "x": 25, "y": 50, "children": [ { "type": "Rectangle", "width": 50, "height": 100 }, { "type": "Fill", "color": "#000000" } ] },
            { "type": "Shape", "x": 75, "y": 50, "children": [ { "type": "Rectangle", "width": 50, "height": 100 }, { "type": "Fill", "color": "#000000" } ] } ] },
          { "type": "Node", "children": [
            { "type": "Clip", "source": "pick", "by": "alpha" },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##,
    ));
    let at = pixels(&mut solo);
    assert_eq!((at(20, 50), at(80, 50)), (RED, CLEAR));
    // (A Clip by drawing whose source holds it clips nothing inside its own drawing: drawn, not
    // a stack without end.)
    let own = play(&load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "g", "children": [
            { "type": "Clip", "source": "g", "by": "alpha" },
            { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##,
    ));
    let mut own = own;
    assert_eq!(pixels(&mut own)(50, 50), RED);
}

#[test]
fn images_draw_host_decoded_pixels() {
    let file = load(
        r##"{ "type": "ImageAsset", "name": "quad", "bytes": "AAAA", "width": 2, "height": 2 },
        { "type": "Artboard", "width": 40, "height": 40, "children": [
          { "type": "Image", "asset": "quad", "x": 20, "y": 20, "width": 40, "height": 40, "opacity": 0.5 } ] }"##,
    );
    let asset = object(&file, "quad");
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(10, 10), CLEAR, "nothing to draw until the host supplies pixels");
    // 2x2: red, green / blue, white.
    file.set_image(asset, 2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]).unwrap();
    assert!(file.set_image(asset, 2, 2, &[0; 3]).is_err() && file.set_image(asset + 1, 1, 1, &[0; 4]).is_err());
    let at = pixels(&mut inst);
    assert_eq!(at(2, 2), [255, 0, 0, 128], "top-left texel, at the node's 50 % opacity");
    assert_eq!(at(37, 2), [0, 255, 0, 128]);
    assert_eq!(at(2, 37), [0, 0, 255, 128]);
    assert_eq!(at(37, 37), [255, 255, 255, 128]);

    // At its own size and on whole pixels, each pixel is the picture's own; half a pixel
    // along, the one between red and green is half of each.
    let own = |x: f32| {
        let file = load(&format!(
            r##"{{ "type": "ImageAsset", "name": "quad", "bytes": "AAAA", "width": 2, "height": 2 }},
            {{ "type": "Artboard", "width": 4, "height": 2, "children": [ {{ "type": "Image", "asset": "quad", "x": {x}, "y": 1, "width": 2, "height": 2 }} ] }}"##
        ));
        file.set_image(object(&file, "quad"), 2, 2, &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]).unwrap();
        pixels(&mut play(&file))
    };
    let at = own(1.0);
    assert_eq!([at(0, 0), at(1, 0), at(0, 1), at(1, 1)], [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]]);
    assert_eq!(own(1.5)(1, 0), [128, 128, 0, 255]);
}

#[test]
fn nine_sliced_images_keep_their_edges() {
    // A 4 x 4 picture: a one-pixel red frame around a blue middle, drawn 24 x 12. The host
    // decodes it `n` pixels a side.
    let scene = |slices: &str, n: usize| {
        let file = load(&format!(
            r##"{{ "type": "ImageAsset", "name": "panel", "bytes": "AAAA", "width": 4, "height": 4 }},
            {{ "type": "Artboard", "width": 24, "height": 12, "children": [
              {{ "type": "Image", "asset": "panel", "x": 12, "y": 6, "width": 24, "height": 12 {slices} }} ] }}"##
        ));
        let edge = |v: usize| v < n / 4 || v >= n - n / 4;
        let rgba: Vec<u8> = (0..n * n).flat_map(|i| if edge(i % n) || edge(i / n) { [255, 0, 0, 255] } else { [0, 0, 255, 255] }).collect();
        file.set_image(object(&file, "panel"), n as u32, n as u32, &rgba).unwrap();
        pixels(&mut play(&file))
    };
    let all = r#", "sliceLeft": 1, "sliceTop": 1, "sliceRight": 1, "sliceBottom": 1"#;
    let (plain, sliced) = (scene("", 4), scene(all, 4));
    // Stretched plainly the frame is 6 wide and 3 high; sliced it stays one pixel all round.
    for (x, y) in [(3, 6), (20, 6), (12, 2), (12, 9)] {
        assert!(plain(x, y)[0] > plain(x, y)[2], "plain {x},{y}: more frame than middle, {:?}", plain(x, y));
        assert_eq!(sliced(x, y), [0, 0, 255, 255], "sliced {x},{y}: the middle, with none of the frame's colour");
    }
    for (x, y) in [(0, 6), (23, 6), (12, 0), (12, 11), (0, 0), (23, 11)] {
        assert_eq!(sliced(x, y), RED, "the frame, at {x},{y}");
    }
    // Slices that do not fit (too long for the picture, a middle under a pixel wide, a box
    // too small) are shortened in proportion: nothing tears, nothing panics.
    for odd in [r#""sliceLeft": 20, "sliceRight": 20"#, r#""sliceLeft": 2.6, "sliceRight": 1"#, r#""sliceLeft": 1, "width": 1.5"#] {
        let at = scene(&format!(", {odd}"), 4);
        assert_eq!(at(12, 0)[..3], RED[..3], "{odd}: the frame's colour (the narrow box covers part of this pixel)");
    }
    // The host may decode the picture at another size (8 x 8 here): the slices are in the
    // asset's pixels, so the frame is still one unit wide.
    let at = scene(all, 8);
    assert_eq!((at(0, 6), at(1, 6), at(12, 0), at(12, 1), at(23, 11)), (RED, [0, 0, 255, 255], RED, [0, 0, 255, 255], RED));
}

#[test]
fn keys_interpolate_hold_morph_paths_and_blend_colors() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Shape", "name": "a", "children": [ { "type": "Path", "name": "outline", "d": "M0 0 L10 0 L10 10 Z" }, { "type": "Fill", "name": "ink", "color": "#000000" } ] },
          { "type": "Animation", "name": "all", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "a", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0, "interp": "hold" }, { "type": "Key", "frame": 5, "value": 50 }, { "type": "Key", "frame": 10, "value": 100 } ] },
            { "type": "Track", "target": "outline", "property": "d", "children": [
              { "type": "Key", "frame": 0, "value": "M0 0 L10 0 L10 10 Z" }, { "type": "Key", "frame": 10, "value": "M0 0 L30 0 L30 30 Z" } ] },
            { "type": "Track", "target": "ink", "property": "color", "children": [
              { "type": "Key", "frame": 0, "value": "#000000" }, { "type": "Key", "frame": 10, "value": "#ff0000" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let width = |inst: &Instance| {
        let b = inst.bounds(object(inst.file(), "a")).unwrap();
        b[2] - b[0]
    };
    inst.advance(0.4); // frame 4: x is held at 0, the path is 40 % morphed
    assert_eq!(x_of(&inst, "a"), 0.0);
    assert!((width(&inst) - 18.0).abs() < 1e-3, "{}", width(&inst));
    inst.advance(0.1); // frame 5: the hold ends
    assert_eq!(x_of(&inst, "a"), 50.0);
    inst.advance(0.25); // frame 7.5: linear between 50 and 100
    assert!((x_of(&inst, "a") - 75.0).abs() < 1e-3);
    assert!((width(&inst) - 25.0).abs() < 1e-3);
    let at = pixels(&mut inst);
    assert!(at(90, 5)[0].abs_diff(191) <= 1 && at(90, 5)[3] == 255, "color is 75 % of the way to red: {:?}", at(90, 5));
    assert!(!inst.advance(1.0) || !inst.advance(0.0), "a one-shot animation ends and settles");
    assert_eq!(x_of(&inst, "a"), 100.0);
}

/// Two poses (x = 0 and x = 100) and a view model, for the state-machine tests.
const POSES: &str = r##"
  { "type": "Shape", "name": "s", "children": [ { "type": "Rectangle", "width": 4, "height": 4 }, { "type": "Fill" } ] },
  { "type": "ViewModel", "children": [
    { "type": "Property", "name": "mix", "valueType": "number", "value": 0.25 },
    { "type": "Property", "name": "alarm", "valueType": "bool" },
    { "type": "Property", "name": "go", "valueType": "trigger" } ] },
  { "type": "Animation", "name": "left", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 0 } ] } ] },
  { "type": "Animation", "name": "right", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 100 } ] } ] },
  { "type": "Animation", "name": "travel", "fps": 10, "duration": 10, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 40 } ] } ] }"##;

#[test]
fn blend_states_mix_animations_along_an_input() {
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "mixer" }} ] }},
            {{ "type": "State", "name": "mixer", "kind": "blend", "input": "mix", "children": [
              {{ "type": "BlendAnimation", "animation": "left", "value": 0 }},
              {{ "type": "BlendAnimation", "animation": "right", "value": 1 }} ] }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    assert!((x_of(&inst, "s") - 25.0).abs() < 1e-3, "{}", x_of(&inst, "s"));
    for (mix, x) in [(0.0, 0.0), (0.8, 80.0), (1.0, 100.0), (7.0, 100.0), (-3.0, 0.0)] {
        inst.set_number("mix", mix);
        inst.advance(0.0);
        assert!((x_of(&inst, "s") - x).abs() < 1e-3, "mix {mix}: {}", x_of(&inst, "s"));
    }
}

#[test]
fn any_state_exit_time_and_triggers() {
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "Event", "name": "arrived" }},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "moving" }} ] }},
            {{ "type": "State", "name": "moving", "animation": "travel", "children": [
              {{ "type": "Transition", "to": "parked", "exitTime": 0.5, "emit": "arrived", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "parked", "animation": "right" }},
            {{ "type": "State", "name": "anywhere", "kind": "any", "children": [
              {{ "type": "Transition", "to": "panic", "children": [ {{ "type": "Condition", "input": "alarm", "op": "eq", "value": 1 }} ] }} ] }},
            {{ "type": "State", "name": "panic", "animation": "left", "children": [
              {{ "type": "Transition", "to": "moving", "children": [ {{ "type": "Condition", "input": "alarm", "op": "eq", "value": 0 }} ] }} ] }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    // A trigger fired before the exit time is not honoured (and does not linger).
    inst.advance(0.2);
    inst.fire("go");
    inst.advance(0.1);
    assert!((x_of(&inst, "s") - 12.0).abs() < 1e-3, "still travelling: {}", x_of(&inst, "s"));
    inst.advance(0.3); // 0.6 s: past half of the 1 s animation
    assert!(inst.take_events().is_empty());
    inst.fire("go");
    inst.advance(0.0);
    assert_eq!(x_of(&inst, "s"), 100.0);
    assert_eq!(inst.take_events(), ["arrived"]);

    // An `any` transition fires from whatever state is current, and does not re-enter its target.
    inst.set_bool("alarm", true);
    inst.advance(0.0);
    assert_eq!(x_of(&inst, "s"), 0.0);
    inst.advance(0.5);
    assert_eq!(x_of(&inst, "s"), 0.0, "stays in panic while the alarm is on");
    inst.set_bool("alarm", false);
    inst.advance(0.0);
    inst.advance(0.5);
    assert!((x_of(&inst, "s") - 20.0).abs() < 1e-3, "back to travelling from its start: {}", x_of(&inst, "s"));
}

#[test]
fn binds_scale_numbers_and_drive_any_property() {
    let file = load(
        r##"{ "type": "Artboard", "width": 200, "height": 20, "children": [
          { "type": "ViewModel", "children": [
            { "type": "Property", "name": "progress", "valueType": "number", "value": 0.5 },
            { "type": "Property", "name": "shape", "valueType": "string", "value": "M0 0 L8 0 L8 8 Z" } ] },
          { "type": "Shape", "name": "bar", "y": 10, "children": [
            { "type": "Bind", "source": "progress", "property": "x", "mul": 180, "add": 10 },
            { "type": "Path", "name": "glyph", "d": "M0 0 L1 0 L1 1 Z", "children": [ { "type": "Bind", "source": "shape", "property": "d" } ] },
            { "type": "Fill" } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(x_of(&inst, "bar"), 100.0, "0.5 * 180 + 10");
    let width = |inst: &Instance| {
        let b = inst.bounds(object(inst.file(), "bar")).unwrap();
        b[2] - b[0]
    };
    assert_eq!(width(&inst), 8.0, "the string property replaced the path data");
    assert!(inst.set_number("progress", 1.0) && inst.set_string("shape", "M0 0 L20 0 L20 20 Z"));
    assert!(inst.advance(0.0));
    assert_eq!((x_of(&inst, "bar"), width(&inst)), (190.0, 20.0));
    assert!(!inst.set_number("progress", f32::NAN), "non-finite input is refused");
}

#[test]
fn a_color_bind_scales_the_colors_alpha() {
    // A Fill bound to `tint` (opaque red) with `mul` 0.5 is half as opaque: a stop of a
    // faded gradient, as the importer writes it. Bound back (`toSource`), the color goes as it is.
    let file = load(
        r##"{ "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "tint", "valueType": "color", "value": "#ff0000" },
            { "type": "Property", "name": "back", "valueType": "color" } ] },
          { "type": "Shape", "x": 10, "y": 10, "children": [ { "type": "Rectangle", "width": 20, "height": 20 },
            { "type": "Fill", "color": "#00ff00", "children": [ { "type": "Bind", "source": "tint", "property": "color", "mul": 0.5 } ] },
            { "type": "Stroke", "color": "#0000ff", "thickness": 0, "children": [ { "type": "Bind", "source": "back", "property": "color", "direction": "toSource", "mul": 0.5 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let [r, g, _, a] = pixels(&mut inst)(10, 10);
    assert!(a == 128 && r > g, "{r} {g} {a}");
    assert_eq!(inst.color("back"), Some(0xff00_00ff));
}

#[test]
fn a_dash_pattern_starts_at_its_offset_and_goes_round_once() {
    // A line 10 long, dashes and gaps of 3, Rive's offset 4 (Zuri's -4): the pattern starts at
    // 4 (a dash 4 to 7), and before it, where going on from the end has it (a dash 0 to 3, as
    // 10 is no whole number of dashes and gaps). With no offset it starts at 0 (0 to 3, 6 to 9).
    use zuri_core::geom::{dash, pt, Contour};
    let line = [Contour { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0)], closed: false }];
    let spans = |offset: f32| {
        let mut spans: Vec<_> = dash(&line, 3.0, 3.0, offset, true).iter().map(|c| (c.pts[0].x.round(), c.pts.last().unwrap().x.round())).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans
    };
    assert_eq!(spans(-4.0), [(0.0, 3.0), (4.0, 7.0)]);
    assert_eq!(spans(0.0), [(0.0, 3.0), (6.0, 9.0)]);
    // Not round, as SVG's: 1 into the pattern from the start (0 to 2, 5 to 8).
    let svg: Vec<_> = dash(&line, 3.0, 3.0, 1.0, false).iter().map(|c| (c.pts[0].x.round(), c.pts.last().unwrap().x.round())).collect();
    assert_eq!(svg, [(0.0, 2.0), (5.0, 8.0)]);
    // Round, on a closed square of 10 (40 round), dashes of 12 and gaps of 4: the last, from 32
    // ((0, 8)), runs on across the start into the first, to 12 ((10, 2)): one dash.
    let square = [Contour { pts: vec![pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 10.0), pt(0.0, 10.0)], closed: true }];
    let dashes = dash(&square, 12.0, 4.0, 0.0, true);
    let joined = dashes.iter().find(|c| c.pts.len() > 3).expect("a dash across the start");
    let ends = |p: zuri_core::geom::P| (p.x.round(), p.y.round());
    assert_eq!((dashes.len(), ends(joined.pts[0]), ends(*joined.pts.last().unwrap())), (2, (0.0, 8.0), (10.0, 2.0)));
    // (So with an offset that wraps to the whole length, a hair from nothing.)
    assert_eq!(dash(&square, 12.0, 4.0, 1e-7, true).len(), 2);
}

#[test]
fn a_bind_when_changed_leaves_what_keys_it_in_between() {
    // `x` keyed from 0 to 100 over a second by "go", and bound to the Property `at` (10).
    // Written every frame, the Bind holds it at 10. `whenChanged`, it writes before the keys,
    // as Rive's binds update before its layers apply, and only when `at` changes: the keys win
    // while "go" plays; "still", which keys nothing of the dot, shows what it wrote last (20).
    let scene = |when: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 20, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "at", "valueType": "number", "value": 10 }} ] }},
              {{ "type": "Shape", "name": "dot", "children": [ {{ "type": "Bind", "source": "at", "property": "x" {when} }}, {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill" }} ] }},
              {{ "type": "Shape", "name": "other" }},
              {{ "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [ {{ "type": "Track", "target": "dot", "property": "x", "children": [
                {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 10, "value": 100 }} ] }} ] }},
              {{ "type": "Animation", "name": "still", "children": [ {{ "type": "Track", "target": "other", "property": "x", "children": [
                {{ "type": "Key", "frame": 0, "value": 5 }} ] }} ] }} ] }}"##
        ))
    };
    let run = |file: Arc<File>| {
        let mut inst = play(&file);
        let first = x_of(&inst, "dot");
        inst.advance(0.5);
        let later = x_of(&inst, "dot");
        assert!(inst.set_number("at", 20.0));
        inst.advance(0.0);
        let changed = x_of(&inst, "dot");
        assert!(inst.play_animation(1));
        inst.advance(0.0);
        (first, later, changed, x_of(&inst, "dot"))
    };
    assert_eq!(run(scene("")), (10.0, 10.0, 20.0, 20.0));
    assert_eq!(run(scene(r#", "whenChanged": true"#)), (0.0, 50.0, 50.0, 20.0));
    // `smooth`, it sets off from where the keys left it (50), not from what it wrote (10).
    let mut inst = play(&scene(r#", "whenChanged": true, "smooth": 1"#));
    inst.advance(0.5);
    assert!(inst.play_animation(1) && inst.set_number("at", 20.0));
    inst.advance(0.0);
    inst.advance(0.5);
    assert_eq!(x_of(&inst, "dot"), 35.0);
    // (Written every frame, after the keys, it sets off from where it was drawn: 10.)
    let mut inst = play(&scene(r#", "smooth": 1"#));
    inst.advance(0.5);
    assert!(inst.set_number("at", 20.0));
    inst.advance(0.0);
    inst.advance(0.5);
    assert_eq!(x_of(&inst, "dot"), 15.0);
}

#[test]
fn a_bind_when_changed_writes_what_a_listener_set_before_the_scene_settles() {
    // The Bind writes before the machine moves: what the transition at the end of "go" sets,
    // and what a Listener that hears it sets the frame after, are written at the advance
    // after each, which the one that set it asks for, though nothing is left to play.
    let file = load(
        r##"{ "type": "Artboard", "width": 200, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "at", "valueType": "number", "value": 10 },
            { "type": "Property", "name": "done", "valueType": "number" } ] },
          { "type": "Shape", "name": "dot", "children": [ { "type": "Bind", "source": "at", "property": "x", "whenChanged": true } ] },
          { "type": "Shape", "name": "other" },
          { "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [ { "type": "Track", "target": "other", "property": "x", "children": [
            { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 100 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "run" } ] },
            { "type": "State", "name": "run", "animation": "go", "children": [ { "type": "Transition", "to": "rest", "exitTime": 1, "children": [
              { "type": "Action", "input": "done", "action": "set", "value": 1 } ] } ] },
            { "type": "State", "name": "rest" } ] },
            { "type": "Listener", "event": "change", "with": "done", "children": [ { "type": "Action", "input": "at", "action": "set", "value": 20 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(x_of(&inst, "dot"), 10.0);
    inst.advance(1.5);
    let mut steps = 0;
    while inst.advance(0.0) && steps < 10 {
        steps += 1;
    }
    assert_eq!((inst.number("at"), x_of(&inst, "dot")), (Some(20.0), 20.0));
}

#[test]
fn a_straight_gradient_mixes_its_stops_as_they_are() {
    // From a transparent white to black: halfway a half-clear gray where the stops are mixed as
    // they are (Rive's, a browser's), a half-clear black where premultiplied.
    let middle = |straight: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {{ "type": "Shape", "x": 50, "y": 5, "children": [
              {{ "type": "Rectangle", "width": 100, "height": 10 }},
              {{ "type": "Fill", "children": [ {{ "type": "LinearGradient", "x0": -50, "x1": 50 {straight}, "children": [
                {{ "type": "GradientStop", "position": 0, "color": "#ffffff00" }}, {{ "type": "GradientStop", "position": 1, "color": "#000000" }} ] }} ] }} ] }} ] }}"##
        ));
        pixels(&mut play(&file))(50, 5)
    };
    let (mixed, premultiplied) = (middle(r#", "straight": true"#), middle(""));
    assert!(mixed[0].abs_diff(127) <= 3 && mixed[3].abs_diff(128) <= 3, "{mixed:?}");
    assert!(premultiplied[0] == 0 && premultiplied[3].abs_diff(128) <= 3, "{premultiplied:?}");
}

#[test]
fn a_bind_or_a_track_names_a_property_its_object_has() {
    // A Stroke has no `opacity` (a Shape has): binding it, or keying it, would do nothing.
    let scene = |stroke: &str, track: &str| {
        let src = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "on", "valueType": "number" }} ] }},
              {{ "type": "Shape", "name": "box", "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }},
                {{ "type": "Stroke", "name": "line", "children": [ {{ "type": "Bind", "source": "on", "property": "{stroke}" }} ] }} ] }},
              {{ "type": "Animation", "name": "a", "children": [ {{ "type": "Track", "target": "{track}", "property": "opacity", "children": [
                {{ "type": "Key", "frame": 0, "value": 1 }} ] }} ] }} ] }} ] }}"##
        );
        json::compile(&src, &|_| unreachable!())
    };
    scene("thickness", "box").unwrap();
    let bound = scene("opacity", "box").unwrap_err().0;
    assert!(bound.contains(r#"property: Stroke has no property "opacity" to bind. Its properties: name, color, thickness"#), "{bound}");
    let keyed = scene("thickness", "line").unwrap_err().0;
    assert!(keyed.contains(r#"target: Stroke "line" has no property "opacity" to animate. Its properties: name, color, thickness"#), "{keyed}");
    // Nor one that it has but that holds no value: the `target` of a Constraint names another object.
    let named = json::compile(
        r##"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "on", "valueType": "number" } ] },
          { "type": "Shape", "name": "box", "children": [ { "type": "Constraint", "children": [ { "type": "Bind", "source": "on", "property": "target" } ] } ] } ] } ] }"##,
        &|_| unreachable!(),
    )
    .unwrap_err()
    .0;
    assert!(named.contains(r#"property: Constraint cannot bind "target": it names another object"#), "{named}");
}

#[test]
fn geometry_kinds_and_stroke_options() {
    let file = load(
        r##"{ "type": "Artboard", "width": 200, "height": 60, "children": [
          { "type": "Shape", "name": "round", "x": 30, "y": 30, "children": [ { "type": "Rectangle", "width": 40, "height": 40, "radius": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Shape", "name": "tri", "x": 90, "y": 30, "children": [ { "type": "Polygon", "points": 3, "width": 40, "height": 40 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Shape", "name": "ring", "x": 150, "y": 30, "children": [
            { "type": "Ellipse", "width": 40, "height": 40 }, { "type": "Ellipse", "width": 20, "height": 20 },
            { "type": "Fill", "color": "#ff0000", "fillRule": "evenodd" } ] },
          { "type": "Shape", "name": "line", "x": 10, "y": 55, "children": [
            { "type": "Path", "d": "M0 0 L100 0" }, { "type": "Stroke", "color": "#ff0000", "thickness": 4, "trimStart": 0.25, "trimEnd": 0.75 } ] } ] }"##,
    );
    let at = pixels(&mut play(&file));
    assert_eq!((at(30, 30), at(12, 12)), (RED, CLEAR), "a radius of half the size makes a circle: the corner is empty");
    // Polygons are inscribed in the width x height ellipse: this one spans y = 10..40.
    assert_eq!((at(90, 35), at(73, 14), at(90, 45)), (RED, CLEAR, CLEAR), "a triangle points up: wide at the bottom, empty top-left");
    assert_eq!((at(150, 30), at(150, 14)), (CLEAR, RED), "even-odd leaves the inner ellipse hollow");
    assert_eq!((at(20, 55), at(60, 55), at(100, 55)), (CLEAR, RED, CLEAR), "the stroke is trimmed to its middle half");
}

#[test]
fn the_clockwise_rule_fills_only_what_is_wound_clockwise() {
    // A box wound clockwise (right, then down) and one wound the other way, overlapping:
    // nonzero fills both but where they cancel; the clockwise rule only the first. A
    // path's own way round, as Rive's renderer has it: mirrored, the same.
    let at = |rule: &str, mirror: f32| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Shape", "x": 50, "scaleX": {mirror}, "children": [
                {{ "type": "Path", "d": "M-50 0 L10 0 L10 40 L-50 40 Z" }}, {{ "type": "Path", "d": "M-10 0 L-10 40 L50 40 L50 0 Z" }},
                {{ "type": "Fill", "color": "#ff0000", "fillRule": "{rule}" }} ] }} ] }}"##
        ));
        let at = pixels(&mut play(&file));
        [at(20, 20), at(50, 20), at(80, 20)]
    };
    assert_eq!([at("nonzero", 1.0), at("clockwise", 1.0)], [[RED, CLEAR, RED], [RED, CLEAR, CLEAR]]);
    assert_eq!(at("clockwise", -1.0), [CLEAR, CLEAR, RED]);
    // (A Clip by the rule: to the first box only.)
    let clipped = |rule: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Shape", "name": "mask", "children": [
                {{ "type": "Path", "d": "M0 0 L60 0 L60 40 L0 40 Z" }}, {{ "type": "Path", "d": "M40 0 L40 40 L100 40 L100 0 Z" }} ] }},
              {{ "type": "Node", "children": [
                {{ "type": "Clip", "source": "mask", "fillRule": "{rule}" }},
                {{ "type": "Shape", "x": 50, "y": 20, "children": [ {{ "type": "Rectangle", "width": 100, "height": 40 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
        ));
        let at = pixels(&mut play(&file));
        [at(20, 20), at(50, 20), at(80, 20)]
    };
    assert_eq!([clipped("nonzero"), clipped("clockwise")], [[RED, CLEAR, RED], [RED, CLEAR, CLEAR]]);
}

#[test]
fn dashed_strokes_follow_the_path_and_shift_with_the_offset() {
    let scene = |offset: f32| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [
              {{ "type": "Shape", "y": 5, "children": [
                {{ "type": "Path", "d": "M0 0 L100 0" }},
                {{ "type": "Stroke", "color": "#ff0000", "thickness": 4, "dash": 10, "dashOffset": {offset} }} ] }} ] }}"##
        ))
    };
    let at = pixels(&mut play(&scene(0.0)));
    assert_eq!((at(5, 5), at(15, 5), at(25, 5), at(35, 5)), (RED, CLEAR, RED, CLEAR), "gap defaults to the dash length");
    let at = pixels(&mut play(&scene(10.0)));
    assert_eq!((at(5, 5), at(15, 5), at(25, 5)), (CLEAR, RED, CLEAR));
}

#[test]
fn nested_artboards_receive_pointer_input_and_their_events_bubble() {
    let file = load(
        r##"{ "type": "Artboard", "name": "Parent", "width": 100, "height": 100, "children": [
          { "type": "NestedArtboard", "artboard": "Child", "x": 50, "y": 50 } ] },
        { "type": "Artboard", "name": "Child", "width": 20, "height": 20, "children": [
          { "type": "Shape", "name": "hit", "x": 10, "y": 10, "children": [ { "type": "Rectangle", "width": 20, "height": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Event", "name": "tapped" },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry" } ] },
            { "type": "Listener", "target": "hit", "event": "click", "emit": "tapped" } ] } ] }"##,
    );
    let mut inst = play(&file);
    let _ = pixels(&mut inst); // a render gives the child its place on the surface
    for kind in [zuri_core::Pointer::Down, zuri_core::Pointer::Up] {
        inst.pointer(kind, 10.0, 10.0); // outside the child (it occupies 50..70)
    }
    assert!(inst.take_events().is_empty());
    for kind in [zuri_core::Pointer::Down, zuri_core::Pointer::Up] {
        inst.pointer(kind, 60.0, 60.0);
    }
    assert_eq!(inst.take_events(), ["tapped"]);
}

#[test]
fn shader_scenes_settle_unless_the_host_draws_shaders() {
    let file = load(
        r##"{ "type": "ShaderAsset", "name": "s", "wgsl": "fn shade(uv: vec2f) -> vec4f { return vec4f(uv, 0.0, 1.0); }" },
        { "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "Shape", "x": 10, "y": 10, "children": [
            { "type": "Rectangle", "width": 20, "height": 20 },
            { "type": "Fill", "color": "#ff0000", "children": [ { "type": "ShaderPaint", "asset": "s" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(10, 10), RED, "the fallback color shows");
    assert!(!inst.advance(0.1), "a host that never supplies shader pixels is not asked to redraw forever");
    let request = inst.shader_requests()[0];
    assert!(inst.set_shader_texture(request.paint, 1, 1, &[0, 0, 255, 255]));
    assert!(inst.advance(0.1) && inst.advance(0.1), "a host that draws shaders is driven every frame");
    assert_eq!(pixels(&mut inst)(10, 10), [0, 0, 255, 255]);
    // One the host draws itself, on the GPU: an image of that paint in a recorded frame, of
    // the size asked and no pixels; its own color on the CPU.
    assert!(inst.set_shader_drawn(request.paint, 8, 6) && !inst.set_shader_drawn(request.paint, 0, 6));
    inst.advance(0.1);
    let (mut raster, mut stream) = (Raster::default(), raster::Stream::default());
    inst.render_with(&mut raster::Recorder::new(&mut raster, &mut stream, 20, 20), Mat::IDENTITY);
    assert!(matches!(&stream.images[..], [(px, 8, 6, Some((paint, 0xffff0000)))] if px.is_empty() && *paint == request.paint));
    assert!(stream.fills.iter().any(|f| matches!(f.paint, raster::Painted::Image { image: 0, .. })));
    assert_eq!(pixels(&mut inst)(10, 10), RED);
    let mut replayed = vec![0u8; 20 * 20 * 4];
    stream.replay(&mut raster, &mut replayed);
    assert_eq!(replayed[(10 * 20 + 10) * 4..][..4], [255, 0, 0, 255], "replayed as rendered");
}

#[test]
fn a_press_never_sticks_and_accessors_are_type_checked() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "children": [
            { "type": "Property", "name": "pressed", "valueType": "bool" },
            { "type": "Property", "name": "tint", "valueType": "color", "value": "#112233" },
            { "type": "Property", "name": "label", "valueType": "string", "value": "hi" },
            { "type": "Property", "name": "go", "valueType": "trigger" } ] },
          { "type": "Shape", "name": "pad", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 40, "height": 40 }, { "type": "Fill" } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry" } ] },
            { "type": "Listener", "target": "pad", "event": "down", "input": "pressed", "action": "set", "value": 1 },
            { "type": "Listener", "event": "up", "input": "pressed", "action": "set", "value": 0 } ] } ] }"##,
    );
    let mut inst = play(&file);
    let _ = pixels(&mut inst);
    use zuri_core::Pointer::*;
    // Released outside the artboard entirely.
    inst.pointer(Down, 50.0, 50.0);
    assert_eq!(inst.number("pressed"), Some(1.0));
    inst.pointer(Up, -10.0, -10.0);
    assert_eq!(inst.number("pressed"), Some(0.0), "an untargeted up listener hears a release anywhere");
    // The pointer leaves the surface mid-press and no release ever arrives.
    inst.pointer(Down, 50.0, 50.0);
    inst.pointer(Exit, 0.0, 0.0);
    assert_eq!(inst.number("pressed"), Some(0.0), "leaving the surface ends the press");
    // Leaving without a press in progress does nothing.
    inst.set_bool("pressed", true);
    inst.pointer(Exit, 0.0, 0.0);
    assert_eq!(inst.number("pressed"), Some(1.0));

    // Each accessor only touches properties of its own type.
    assert!(!inst.set_number("tint", 1.0) && !inst.set_color("pressed", 0) && !inst.set_string("tint", "x") && !inst.fire("label"));
    assert!(inst.number("tint").is_none() && inst.color("label").is_none() && inst.string("pressed").is_none());
    assert!(inst.set_color("tint", 0xff445566) && inst.set_string("label", "yo") && inst.fire("go"));
    assert_eq!((inst.color("tint"), inst.string("label")), (Some(0xff445566), Some("yo")));
}

#[test]
fn hostile_scenes_fail_fast_and_missing_references_point_at_nothing() {
    // A number after Z is not a repeat of Z (this used to loop forever).
    assert!(zuri_core::geom::parse_svg_path("M0 0 L10 10 Z 5").is_err());

    // Eight self-nests per level would be 8^8 instances: refused, not attempted.
    let nests = [r#"{ "type": "NestedArtboard", "artboard": "Self" }"#; 8].join(",");
    let file = load(&format!(r#"{{ "type": "Artboard", "name": "Self", "width": 10, "height": 10, "children": [ {nests} ] }}"#));
    let err = Instance::new(&file, 0).err().expect("refused").to_string();
    assert!(err.contains("nested artboard instances"), "{err}");

    // An artboard that nests itself once is eight deep, and no path leads further than that:
    // what the file would say of a ninth is not said, as there is never one.
    let own = load(
        r#"{ "type": "Artboard", "name": "Self", "children": [ { "type": "ViewModel", "children": [ { "type": "Property", "name": "t", "valueType": "number" } ] },
          { "type": "NestedArtboard", "name": "me", "artboard": "Self" } ] }"#,
    );
    let inst = Instance::new(&own, 0).unwrap();
    let down = |levels: usize| format!("{}t", "me/".repeat(levels));
    assert_eq!([8, 9].map(|levels| (inst.property_type(&down(levels)), inst.number(&down(levels)))), [(Some(0), Some(0.0)), (None, None)]);
    assert_eq!([8, 9].map(|levels| inst.properties("me/".repeat(levels).trim_end_matches('/')).count()), [1, 0]);

    // A NestedArtboard without a target nests nothing (it used to pick object 0: its own artboard).
    let file = load(
        r##"{ "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "Shape", "x": 4, "y": 4, "children": [ { "type": "Rectangle", "width": 6, "height": 6 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "NestedArtboard", "x": 10, "y": 10 } ] }"##,
    );
    let at = pixels(&mut play(&file));
    assert_eq!((at(4, 4), at(14, 14)), (RED, CLEAR));
}

#[test]
fn a_segment_after_close_starts_at_the_subpath_start() {
    let file = load(
        r##"{ "type": "Artboard", "width": 20, "height": 30, "children": [
          { "type": "Shape", "children": [ { "type": "Path", "d": "M0 0 L10 0 L10 10 Z L8 28 L0 28 Z" }, { "type": "Fill", "color": "#ff0000" } ] } ] }"##,
    );
    assert_eq!(pixels(&mut play(&file))(1, 24), RED, "second triangle is (0,0) (8,28) (0,28)");
}

#[test]
fn cross_fades_are_linear_in_time_at_any_frame_rate() {
    // `idle` does not animate x, so the fade's start is whatever x was when it fired.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
            {{ "type": "State", "name": "idle", "children": [
              {{ "type": "Transition", "to": "parked", "blend": 1, "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "parked", "animation": "right" }} ] }} ] }} ] }}"##
    ));
    for steps in [1, 16] {
        let mut inst = play(&file);
        inst.fire("go");
        for _ in 0..steps {
            inst.advance(0.25 / steps as f32);
        }
        assert!((x_of(&inst, "s") - 25.0).abs() < 1e-3, "{steps} steps: {}", x_of(&inst, "s"));
        inst.advance(1.0);
        assert_eq!(x_of(&inst, "s"), 100.0);
    }
}

#[test]
fn a_cross_fade_that_interrupts_another_starts_from_the_picture_as_it_is() {
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "a" }} ] }},
            {{ "type": "State", "name": "a", "animation": "left", "children": [
              {{ "type": "Transition", "to": "b", "blend": 1, "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "b", "animation": "right", "children": [
              {{ "type": "Transition", "to": "a", "blend": 1, "children": [ {{ "type": "Condition", "input": "alarm", "value": 1 }} ] }} ] }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    inst.fire("go");
    inst.advance(0.5);
    assert!((x_of(&inst, "s") - 50.0).abs() < 1e-3, "{}", x_of(&inst, "s"));
    // Half-way to `b`, turn back: x must leave from 50, not jump to b's 100 first.
    inst.set_bool("alarm", true);
    inst.advance(0.01);
    assert!((x_of(&inst, "s") - 49.5).abs() < 1e-3, "{}", x_of(&inst, "s"));
    inst.advance(0.49);
    assert!((x_of(&inst, "s") - 25.0).abs() < 1e-2, "{}", x_of(&inst, "s"));
    inst.advance(1.0);
    assert_eq!(x_of(&inst, "s"), 0.0);

    // Two fades that fire in the same frame are one fade to the last target: `travel` (the
    // state on screen) keeps playing underneath, and `b` is never shown.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "a" }} ] }},
            {{ "type": "State", "name": "a", "animation": "travel", "children": [
              {{ "type": "Transition", "to": "b", "blend": 1, "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "b", "animation": "right", "children": [
              {{ "type": "Transition", "to": "c", "blend": 1, "children": [ {{ "type": "Condition", "input": "alarm", "value": 1 }} ] }} ] }},
            {{ "type": "State", "name": "c", "animation": "left" }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    inst.advance(0.25);
    assert!((x_of(&inst, "s") - 10.0).abs() < 1e-3);
    inst.set_bool("alarm", true);
    inst.fire("go");
    inst.advance(0.5);
    // travel is at 0.75 s (x = 30), half-way faded to left (x = 0).
    assert!((x_of(&inst, "s") - 15.0).abs() < 1e-3, "{}", x_of(&inst, "s"));
}

#[test]
fn looping_playback_keeps_its_place_after_months() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 10, "children": [
          { "type": "Shape", "name": "s", "children": [ { "type": "Rectangle", "width": 4, "height": 4 }, { "type": "Fill" } ] },
          { "type": "Animation", "name": "loop", "fps": 60, "duration": 60, "loop": "loop", "children": [
            { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 60, "value": 60 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.advance(16_000_000.0); // about six months, where an f32 clock cannot hold half a second
    inst.advance(0.5);
    assert!((x_of(&inst, "s") - 30.0).abs() < 1e-3, "{}", x_of(&inst, "s"));
}

#[test]
fn a_copy_that_is_out_of_sight_is_not_drawn() {
    // Whether a copy was drawn shows in what it asks of the host: a shader's texture. A
    // Child 20 square with a shader paint, nested in an artboard 100 square.
    let asked = |parent: &str, child: &str| {
        let file = load(&format!(
            r##"{{ "type": "ShaderAsset", "name": "s", "wgsl": "fn shade(uv: vec2f) -> vec4f {{ return vec4f(uv, 0.0, 1.0); }}" }},
            {{ "type": "Artboard", "name": "Parent", "width": 100, "height": 100, "children": [ {parent} ] }},
            {{ "type": "Artboard", "name": "Child", "width": 20, "height": 20, {child} "children": [
              {{ "type": "Shape", "x": 10, "y": 10, "children": [ {{ "type": "Rectangle", "width": 20, "height": 20 }}, {{ "type": "Fill", "children": [ {{ "type": "ShaderPaint", "asset": "s" }} ] }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        let _ = pixels(&mut inst);
        inst.shader_requests().len()
    };
    // On the artboard, drawn; off it, not. Nor is one under the box of a Layout that
    // scrolls (60 down in a box 40 tall), though it is on the artboard: the box hides it.
    let copy = |x: u32| format!(r#"{{ "type": "NestedArtboard", "artboard": "Child", "x": {x} }}"#);
    let boxed = format!(
        r#"{{ "type": "Layout", "width": 100, "height": 40, "scroll": true, "children": [ {{ "type": "Node", "y": 60, "children": [ {} ] }} ] }}"#,
        copy(0)
    );
    assert_eq!([asked(&copy(0), ""), asked(&copy(100), ""), asked(&boxed, "")], [1, 0, 0]);
    // One that is partly in sight is drawn, and so is one in the box of such a Layout.
    // Turned an eighth, a copy's box is its corner's: at 115 across it reaches back to
    // 101, off the artboard; at 110, onto it.
    let turned = |x: u32| format!(r#"{{ "type": "NestedArtboard", "artboard": "Child", "x": {x}, "rotation": 45 }}"#);
    let shown = format!(r#"{{ "type": "Layout", "width": 100, "height": 40, "scroll": true, "children": [ {} ] }}"#, copy(0));
    assert_eq!([asked(&copy(90), ""), asked(&shown, ""), asked(&turned(115), ""), asked(&turned(110), "")], [1, 1, 0, 1]);
    // A copy that does not keep to its box may show anywhere: it is drawn wherever it is.
    assert_eq!(asked(&copy(100), r#""clip": false,"#), 1);
}

#[test]
fn shader_paints_work_inside_nested_artboards_and_late_images_redraw() {
    let file = load(
        r##"{ "type": "ShaderAsset", "name": "s", "wgsl": "fn shade(uv: vec2f) -> vec4f { return vec4f(uv, 0.0, 1.0); }" },
        { "type": "ImageAsset", "name": "quad", "bytes": "AAAA", "width": 1, "height": 1 },
        { "type": "Artboard", "name": "Parent", "width": 40, "height": 20, "children": [
          { "type": "NestedArtboard", "artboard": "Child" }, { "type": "NestedArtboard", "artboard": "Child", "x": 20 } ] },
        { "type": "Artboard", "name": "Child", "width": 20, "height": 20, "children": [
          { "type": "Shape", "x": 5, "y": 5, "children": [
            { "type": "Rectangle", "width": 10, "height": 10 },
            { "type": "Fill", "color": "#ff0000", "children": [ { "type": "ShaderPaint", "asset": "s" } ] } ] },
          { "type": "Image", "asset": "quad", "x": 15, "y": 15, "width": 10, "height": 10 } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(5, 5), RED, "fallback color until the host draws the shader");
    let _ = pixels(&mut inst);
    let requests = inst.shader_requests().to_vec();
    assert_eq!(requests.len(), 1, "one request per paint, however often it is drawn or nested: {requests:?}");
    assert!(!inst.advance(0.1), "settled");
    assert!(inst.set_shader_texture(requests[0].paint, 1, 1, &[0, 0, 255, 255]));
    assert!(inst.advance(0.1) && inst.advance(0.1), "the root keeps redrawing for a nested shader");
    let at = pixels(&mut inst);
    assert_eq!((at(5, 5), at(25, 5)), ([0, 0, 255, 255], [0, 0, 255, 255]), "both instances show the shader");

    // A shader in a copy that is made later, two levels down, keeps the root redrawing too.
    let file = load(
        r##"{ "type": "ShaderAsset", "name": "s", "wgsl": "fn shade(uv: vec2f) -> vec4f { return vec4f(uv, 0.0, 1.0); }" },
        { "type": "Artboard", "name": "Parent", "width": 20, "height": 20, "children": [ { "type": "NestedArtboard", "name": "card", "artboard": "Card" } ] },
        { "type": "Artboard", "name": "Card", "width": 20, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "NestedArtboard", "artboard": "Child", "children": [ { "type": "Bind", "source": "n", "property": "count" } ] } ] },
        { "type": "Artboard", "name": "Child", "width": 20, "height": 20, "children": [
          { "type": "Shape", "x": 5, "y": 5, "children": [
            { "type": "Rectangle", "width": 10, "height": 10 },
            { "type": "Fill", "color": "#ff0000", "children": [ { "type": "ShaderPaint", "asset": "s" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!(inst.set_number("card/n", 1.0) && inst.advance(0.0));
    assert_eq!(pixels(&mut inst)(5, 5), RED);
    let requests = inst.shader_requests().to_vec();
    assert!(inst.set_shader_texture(requests[0].paint, 1, 1, &[0, 0, 255, 255]));
    assert!(inst.advance(0.1) && inst.advance(0.1) && inst.advance(0.1), "the root keeps redrawing for a shader in a copy made later");
    assert!(inst.set_number("card/n", 0.0) && inst.advance(0.1) && !inst.advance(0.1), "and settles once the copy is gone");

    // An image decoded after the scene settled still appears.
    let file = load(
        r##"{ "type": "ImageAsset", "name": "quad", "bytes": "AAAA", "width": 1, "height": 1 },
        { "type": "Artboard", "width": 10, "height": 10, "children": [ { "type": "Image", "asset": "quad", "x": 5, "y": 5, "width": 10, "height": 10 } ] }"##,
    );
    let mut inst = play(&file);
    assert!(!inst.advance(0.1), "settled");
    file.set_image(object(&file, "quad"), 1, 1, &[0, 255, 0, 255]).unwrap();
    assert!(inst.advance(0.1), "a late image asks for a redraw");
    assert_eq!(pixels(&mut inst)(5, 5), [0, 255, 0, 255]);
}

#[test]
fn seek_read_back_and_current_states() {
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
            {{ "type": "State", "name": "idle", "children": [ {{ "type": "Transition", "to": "parked", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "parked", "animation": "right" }} ] }} ] }} ] }}"##
    ));
    let s = object(&file, "s");
    let mut inst = play(&file);
    assert_eq!(inst.states(), [object(&file, "idle")]);
    assert!(!inst.seek(0.5), "a state machine has no single timeline to seek");
    inst.fire("go");
    inst.advance(0.0);
    assert_eq!(inst.states(), [object(&file, "parked")]);
    assert_eq!(inst.property(s, p::X), Some(100.0), "read back what the animation wrote");

    // `travel` is 10 frames at 10 fps, x 0 -> 40.
    let travel = inst.animation_names().iter().position(|n| *n == "travel").unwrap();
    assert!(inst.play_animation(travel) && inst.states().is_empty());
    assert!(inst.seek(0.5) && inst.advance(0.0));
    assert_eq!(inst.property(s, p::X), Some(20.0));
    assert!(inst.seek(f32::NAN) && inst.advance(0.0), "a bad time is the start, not a crash");
    assert_eq!((inst.property(s, p::X), inst.property(s, p::OPACITY)), (Some(0.0), Some(1.0)), "defaults read back too");
    assert_eq!((inst.property(s, p::COLOR), inst.property_color(s, p::X), inst.property(u32::MAX, p::X)), (None, None, None));
    assert_eq!(inst.property_color(s, p::COLOR), None, "a Shape has no color: its Fill does");
}

#[test]
fn seek_and_declared_events_reach_nested_artboards() {
    let file = load(
        r##"{ "type": "Artboard", "name": "Parent", "width": 100, "height": 20, "children": [
          { "type": "Event", "name": "outer" },
          { "type": "Shape", "name": "p", "children": [ { "type": "Rectangle", "width": 2, "height": 2 }, { "type": "Fill" } ] },
          { "type": "NestedArtboard", "artboard": "Child" },
          { "type": "Animation", "name": "main", "fps": 60, "duration": 120, "children": [
            { "type": "Track", "target": "p", "property": "y", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 120, "value": 12 } ] } ] } ] },
        { "type": "Artboard", "name": "Child", "width": 100, "height": 20, "children": [
          { "type": "Event", "name": "inner" }, { "type": "Event", "name": "outer" },
          { "type": "Shape", "x": 5, "y": 10, "name": "dot", "children": [ { "type": "Rectangle", "width": 4, "height": 4 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Animation", "name": "slide", "fps": 60, "duration": 60, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 5 }, { "type": "Key", "frame": 60, "value": 65 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(inst.event_names(), ["outer", "inner"], "own events, then nested ones, each once");
    // Seeking places the nested artboard at the same time, whatever was shown before.
    for seconds in [0.5, 0.25, 0.5] {
        assert!(inst.seek(seconds) && inst.advance(0.0));
        let x = 5 + (60.0 * seconds) as u32;
        let at = pixels(&mut inst);
        assert_eq!((at(x, 10), at(x + 8, 10)), (RED, CLEAR), "nested dot at x = {x} for t = {seconds}");
    }
}

const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn the_host_reaches_a_nested_view_model_by_path() {
    // `Main` nests `Card` as `card`, and `Card` nests `Badge` as `badge`. A Card has a
    // number, a color, a string, an enum and a trigger that reports `went`; a Badge a number.
    let file = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "level", "valueType": "number", "value": 1 } ] },
          { "type": "NestedArtboard", "name": "card", "artboard": "Card" },
          { "type": "NestedArtboard", "name": "other", "artboard": "Card" } ] },
        { "type": "Artboard", "name": "Card", "width": 50, "height": 50, "children": [
          { "type": "ViewModel", "name": "vm", "children": [
            { "type": "Property", "name": "level", "valueType": "number", "value": 2 },
            { "type": "Property", "name": "tint", "valueType": "color", "value": "#102030" },
            { "type": "Property", "name": "title", "valueType": "string", "value": "one" },
            { "type": "Property", "name": "size", "valueType": "enum", "children": [ { "type": "Option", "name": "small" }, { "type": "Option", "name": "large" } ] },
            { "type": "Property", "name": "go", "valueType": "trigger" } ] },
          { "type": "Event", "name": "went" },
          { "type": "NestedArtboard", "name": "badge", "artboard": "Badge" },
          { "type": "StateMachine", "name": "m", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "idle", "emit": "went", "children": [ { "type": "Condition", "input": "go" } ] } ] } ] } ] } ] },
        { "type": "Artboard", "name": "Badge", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "count", "valueType": "number", "value": 3 } ] } ] }"##,
    );
    let mut inst = play(&file);
    // Read: the artboard's own, one level down, two levels down.
    assert_eq!((inst.number("level"), inst.number("card/level"), inst.number("card/badge/count")), (Some(1.0), Some(2.0), Some(3.0)));
    assert_eq!((inst.color("card/tint"), inst.string("card/title"), inst.string("card/size")), (Some(0xff10_2030), Some("one"), Some("small")));
    // Written, each kind, into one copy of the Card and not the other.
    assert!(inst.set_number("card/level", 7.0) && inst.set_number("card/badge/count", 9.0) && inst.set_bool("card/level", true));
    assert!(inst.set_color("card/tint", 0xffff_0000) && inst.set_string("card/title", "two") && inst.set_string("card/size", "large"));
    assert_eq!((inst.number("card/level"), inst.number("card/badge/count"), inst.number("level")), (Some(1.0), Some(9.0), Some(1.0)));
    assert_eq!((inst.color("card/tint"), inst.string("card/title"), inst.string("card/size")), (Some(0xffff_0000), Some("two"), Some("large")));
    assert_eq!((inst.number("other/level"), inst.string("other/title")), (Some(2.0), Some("one")));
    // A trigger fired down there is heard there, and what it reports comes up.
    assert!(inst.fire("card/go"));
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["went"]);
    // What is not there says so: no such artboard, no such property, the wrong kind, a path too long.
    assert!(!inst.set_number("nobody/level", 1.0) && !inst.set_number("card/nothing", 1.0) && !inst.set_color("card/level", 0) && !inst.fire("card/level"));
    assert_eq!((inst.number("card/title"), inst.number("card/badge/count/more"), inst.string("card/")), (None, None, None));
    // What kind a name or a path refers to (number, color, string, enum, trigger are 0, 3, 4, 5, 2), or that it refers to nothing.
    let kinds = ["level", "card/level", "card/tint", "card/title", "card/size", "card/go", "card/badge/count", "card/nothing", "nobody/level"];
    assert_eq!(kinds.map(|name| inst.property_type(name)), [Some(0), Some(0), Some(3), Some(4), Some(5), Some(2), Some(0), None, None]);

    // A Property that the artboard around it binds `into` is written from there at every
    // advance: the host is refused it (what it set would not last), and sets the outer one.
    // One beside it that is not bound is the host's, and a bound trigger can still be fired.
    let fed = load(
        r##"{ "type": "Artboard", "name": "Main", "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "paint", "valueType": "color", "value": "#ff0000" }, { "type": "Property", "name": "poke", "valueType": "trigger" } ] },
          { "type": "NestedArtboard", "name": "plain", "artboard": "Card" },
          { "type": "NestedArtboard", "name": "card", "artboard": "Card", "children": [ { "type": "Bind", "source": "paint", "into": "tint" }, { "type": "Bind", "source": "poke", "into": "go" } ] } ] },
        { "type": "Artboard", "name": "Card", "children": [ { "type": "ViewModel", "children": [
          { "type": "Property", "name": "tint", "valueType": "color" }, { "type": "Property", "name": "free", "valueType": "color" }, { "type": "Property", "name": "go", "valueType": "trigger" } ] } ] }"##,
    );
    let mut inst = play(&fed);
    assert!(
        !inst.set_color("card/tint", 0xff00_ff00) && inst.set_color("card/free", 0xff00_ff00) && inst.fire("card/go") && inst.set_color("paint", 0xff00_00ff)
    );
    // (`plain` is the same Card nested with nothing bound into it: all of it is the host's.)
    assert!(inst.set_color("plain/tint", 0xff12_3456));
    inst.advance(0.0);
    assert_eq!((inst.color("card/tint"), inst.color("card/free"), inst.color("plain/tint")), (Some(0xff00_00ff), Some(0xff00_ff00), Some(0xff12_3456)));

    // An event comes with the path of the nested artboard that reported it. A Leaf reports
    // `began` as it starts: the one nested in Main without a name counts as Main's own (""),
    // the one nested without a name in `outer` as that Mid's, and the one named `inner` there
    // by its whole path. Each path is one the setters take. (Nothing inside what has no name
    // has a path either: the Mid that Main nests without one reports twice as Main.)
    let leaves = load(
        r##"{ "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "artboard": "Leaf" }, { "type": "NestedArtboard", "name": "outer", "artboard": "Mid" },
          { "type": "NestedArtboard", "artboard": "Mid" }, { "type": "NestedArtboard", "name": "", "artboard": "Leaf" } ] },
        { "type": "Artboard", "name": "Mid", "children": [ { "type": "NestedArtboard", "artboard": "Leaf" }, { "type": "NestedArtboard", "name": "inner", "artboard": "Leaf" } ] },
        { "type": "Artboard", "name": "Leaf", "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "seen", "valueType": "number" } ] }, { "type": "Event", "name": "began" },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "done", "emit": "began" } ] }, { "type": "State", "name": "done" } ] } ] } ] }"##,
    );
    let mut inst = play(&leaves);
    inst.advance(0.0);
    inst.advance(0.0);
    let from: Vec<String> = inst.take_sourced().into_iter().map(|report| report.1).collect();
    // (A name of nothing is no name: the last Leaf in Main reports as Main too, and no path leads to it.)
    assert_eq!(from, ["", "outer/0", "outer/0/inner/0", "", "", ""]);
    assert_eq!((inst.number("/0/seen"), inst.number("//seen"), inst.properties("/0").count()), (None, None, 0));
    assert!(inst.set_number(&format!("{}/seen", from[2]), 1.0) && inst.take_sourced().is_empty());
    // (The artboard's own path is "": that and `/` and a name is the name, so one way of
    // answering serves every report. Main has nothing to set, `outer` nothing called `seen`.)
    assert_eq!((inst.number("/outer/inner/seen"), inst.number("outer/0/inner/0/seen"), inst.set_number("/seen", 1.0)), (Some(1.0), Some(1.0), false));
    assert!(inst.set_number("/outer/inner/seen", 2.0) && inst.number("outer/inner/seen") == Some(2.0));

    // A path is cut at each `/` and begins with a NestedArtboard's name: the compiler
    // refuses a name with a `/` in it, and two NestedArtboards of one name.
    let refused =
        |children: &str| json::compile(&format!(r#"{{ "zuri": 1, "children": [ {children} ] }}"#), &|_| unreachable!()).expect_err("refused").to_string();
    let slash = refused(
        r#"{ "type": "Artboard", "children": [ { "type": "ViewModel", "children": [ { "type": "Property", "name": "audio/volume", "valueType": "number" } ] } ] }"#,
    );
    assert!(slash.contains(r#"has a "/" in it"#), "{slash}");
    let twice = refused(
        r#"{ "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "name": "card", "artboard": "Card" }, { "type": "NestedArtboard", "name": "card", "artboard": "Card" } ] },
           { "type": "Artboard", "name": "Card" }"#,
    );
    assert!(twice.contains(r#"another NestedArtboard is already named "card""#), "{twice}");
}

#[test]
fn a_nested_artboard_with_a_count_is_a_list() {
    // `Main` holds a hugging Layout at (10, 10) around `rows`: a `Row` (40 by 10, a bar
    // painted in its own `tint`, and an empty `Badge` nested in it) repeated `n` times
    // down a column with 4 between them.
    // A press on a Row toggles that Row's `on` and reports `picked`. `theme` goes into
    // every Row's `label`.
    let scene = |rows: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }},
                {{ "type": "Property", "name": "room", "valueType": "number", "value": 1000000 }},
                {{ "type": "Property", "name": "theme", "valueType": "string", "value": "dark" }} ] }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "children": [
                {{ "type": "NestedArtboard", "name": "rows", "artboard": "Row", {rows} "children": [
                  {{ "type": "Bind", "source": "n", "property": "count" }}, {{ "type": "Bind", "source": "theme", "into": "label" }},
                  {{ "type": "Bind", "source": "room", "property": "maxWidth" }},
                  {{ "type": "Bind", "into": "at", "index": true }} ] }} ] }} ] }},
            {{ "type": "Artboard", "name": "Row", "width": 40, "height": 10, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "tint", "valueType": "color", "value": "#ff0000" }},
                {{ "type": "Property", "name": "label", "valueType": "string", "value": "" }},
                {{ "type": "Property", "name": "at", "valueType": "number", "value": 7 }},
                {{ "type": "Property", "name": "on", "valueType": "bool" }} ] }},
              {{ "type": "Event", "name": "picked" }},
              {{ "type": "NestedArtboard", "name": "badge", "artboard": "Badge", "children": [ {{ "type": "Bind", "into": "dot", "index": true }} ] }},
              {{ "type": "Shape", "name": "bar", "x": 20, "y": 5, "children": [ {{ "type": "Rectangle", "width": 40, "height": 10 }},
                {{ "type": "Fill", "children": [ {{ "type": "Bind", "source": "tint", "property": "color" }} ] }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [
                {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "bar", "event": "down", "input": "on", "action": "toggle", "emit": "picked" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Badge", "width": 2, "height": 2, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "dot", "valueType": "number" }} ] }} ] }}"##
        ))
    };
    let column = r#""flow": "column", "gap": 4,"#;
    // The list is as long as the document says before anything has advanced, also
    // where it says so through a Bind (`n` is 3).
    let mut fresh = Instance::new(&scene(column), 0).unwrap();
    assert_eq!((fresh.property_type("rows/2/tint"), fresh.property_type("rows/3/tint"), fresh.number("rows/2/at")), (Some(3), None, Some(2.0)));
    // And as long as the host says as soon as it says so: it can write to the new copies at once.
    assert!(fresh.set_number("n", 5.0) && fresh.set_color("rows/4/tint", 0xff00_ff00) && !fresh.set_color("rows/5/tint", 0));
    assert!(fresh.set_number("n", 1.0));
    assert_eq!((fresh.color("rows/0/tint"), fresh.color("rows/1/tint")), (Some(0xffff_0000), None));
    let mut inst = play(&scene(column));
    inst.advance(0.0);
    // Three copies, one under the other: the Layout around them hugs 40 by 3 * 10 + 2 * 4.
    assert_eq!(boxes(&inst, &["list"]), [[10., 10., 50., 48.]]);
    // Each copy has a view model of its own, reached by its position; without one, the first.
    assert!(inst.set_color("rows/1/tint", 0xff00_ff00) && inst.set_color("rows/2/tint", 0xff00_00ff));
    assert_eq!((inst.color("rows/tint"), inst.color("rows/0/tint"), inst.color("rows/1/tint")), (Some(0xffff_0000), Some(0xffff_0000), Some(0xff00_ff00)));
    assert_eq!((inst.color("rows/3/tint"), inst.property_type("rows/3/tint"), inst.property_type("rows/2/tint")), (None, None, Some(3)));
    assert!(!inst.set_color("rows/3/tint", 0) && !inst.set_color("rows/99999999999999999999999/tint", 0));
    // What the artboard binds `into` the component goes into every copy.
    assert_eq!((inst.string("rows/0/label"), inst.string("rows/2/label")), (Some("dark"), Some("dark")));
    // And a Bind with `index` gives each copy its position: here into `at`, and the one
    // Badge in each Row its own, which is 0.
    assert_eq!(["rows/0/at", "rows/1/at", "rows/2/at", "rows/2/badge/dot"].map(|name| inst.number(name)), [Some(0.0), Some(1.0), Some(2.0), Some(0.0)]);
    // What is bound `into` a copy is written from the artboard around it at every frame, so
    // the host is refused there (what it wrote would not last): a copy's place, a value,
    // and so one level further down. What is not so bound is the host's to set.
    assert!(!inst.set_number("rows/1/at", 99.0) && !inst.set_string("rows/0/label", "light") && !inst.set_number("rows/2/badge/dot", 5.0));
    assert!(!inst.set_number("rows/at", 99.0) && inst.set_number("rows/1/on", 1.0) && inst.set_number("rows/1/on", 0.0));
    inst.advance(0.0);
    assert_eq!((inst.number("rows/1/at"), inst.string("rows/0/label")), (Some(1.0), Some("dark")));
    inst.advance(0.0);
    {
        let at = pixels(&mut inst);
        assert_eq!(
            [at(30, 15), at(30, 22), at(30, 29), at(30, 43), at(30, 52)],
            [RED, CLEAR, [0, 255, 0, 255], [0, 0, 255, 255], CLEAR],
            "a row, the gap, the next two, nothing"
        );
    }
    // A press lands in the copy that is there, and only that one hears it.
    inst.pointer(Pointer::Down, 30.0, 29.0);
    inst.pointer(Pointer::Up, 30.0, 29.0);
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["picked"]);
    assert_eq!(["rows/0/on", "rows/1/on", "rows/2/on"].map(|name| inst.number(name)), [Some(0.0), Some(1.0), Some(0.0)]);

    // With `wrapAfter` the copies make a grid: two to a line, a line under the last, the
    // `gap` between lines too. Five Rows (40 by 10, 4 apart) from (10, 10): three lines, and
    // the Layout around them hugs 84 by 38. In a column they go two down and then across.
    let grid = |flow: &str| {
        let mut inst = play(&scene(&format!(r#""flow": "{flow}", "gap": 4, "wrapAfter": 2,"#)));
        inst.set_number("n", 5.0);
        inst.advance(0.0);
        inst
    };
    let mut rows = grid("row");
    assert_eq!(boxes(&rows, &["list"]), [[10., 10., 94., 48.]]);
    assert!(rows.set_color("rows/3/tint", 0xff00_ff00) && rows.set_color("rows/4/tint", 0xff00_00ff));
    rows.advance(0.0);
    {
        let at = pixels(&mut rows);
        assert_eq!(
            [at(30, 15), at(74, 15), at(30, 29), at(74, 29), at(30, 43), at(74, 43)],
            [RED, RED, RED, [0, 255, 0, 255], [0, 0, 255, 255], CLEAR],
            "two, two, one"
        );
    }
    // A press lands in the copy that is drawn there: the fourth, second on the second line.
    rows.pointer(Pointer::Down, 74.0, 29.0);
    rows.pointer(Pointer::Up, 74.0, 29.0);
    rows.advance(0.0);
    assert_eq!(
        (rows.take_sourced().iter().map(|report| report.1.clone()).collect::<Vec<_>>(), rows.number("rows/3/on")),
        (vec!["rows/3".to_string()], Some(1.0))
    );
    // With `maxWidth` (bound here to `room`: the host says how wide there is) a line is as
    // many as fit, and one at the least: of Rows 40 wide and 4 apart, two in 100 (the third
    // would end at 128), three in 128, one in 30. In a column it is `maxHeight`: two
    // Rows of 10 in 30. With `wrapAfter` too, whichever is fewer.
    let fitted = |how: &str, room: f32| {
        let mut inst = play(&scene(&format!(r#""gap": 4, {how}"#)));
        inst.set_number("n", 5.0);
        inst.set_number("room", room);
        inst.advance(0.0);
        boxes(&inst, &["list"])[0]
    };
    assert_eq!([fitted("", 100.0), fitted("", 128.0), fitted("", 30.0)], [[10., 10., 94., 48.], [10., 10., 138., 34.], [10., 10., 50., 76.]]);
    assert_eq!(fitted(r#""maxHeight": 5,"#, 100.0), [10., 10., 94., 48.], "across, the height is not asked");
    assert_eq!(fitted(r#""flow": "column", "maxHeight": 30,"#, 50.0), [10., 10., 138., 34.], "down, the height and not the width");
    assert_eq!([fitted(r#""wrapAfter": 2,"#, 130.0), fitted(r#""wrapAfter": 4,"#, 100.0)], [[10., 10., 94., 48.]; 2]);
    // (A line that the width ended starts the count again: with three to a line and room
    // for two, the five are two, two and one, not two, one and two.)
    assert_eq!(fitted(r#""wrapAfter": 3,"#, 100.0), [10., 10., 94., 48.]);
    // (And one that ends at the width fits also where the sizes are no whole numbers: five
    // Rows with gaps of 0.3 come to 201.2, by sums that are a hair more. All on one line.)
    let exact = {
        let mut inst = play(&scene(r#""gap": 0.3,"#));
        inst.set_number("n", 5.0);
        inst.set_number("room", 201.2);
        inst.advance(0.0);
        boxes(&inst, &["list"])[0]
    };
    assert_eq!(exact[3], 20.0, "{exact:?}");
    // (And the grid follows the number as it changes.)
    let mut wide = play(&scene(r#""gap": 4,"#));
    wide.set_number("n", 5.0);
    let mut lines = |room: f32| {
        wide.set_number("room", room);
        wide.advance(0.0);
        boxes(&wide, &["list"])[0]
    };
    assert_eq!([lines(100.0), lines(240.0), lines(100.0)], [[10., 10., 94., 48.], [10., 10., 226., 20.], [10., 10., 94., 48.]]);
    let mut columns = grid("column");
    assert_eq!(boxes(&columns, &["list"]), [[10., 10., 138., 34.]]);
    assert!(columns.set_color("rows/1/tint", 0xff00_ff00) && columns.set_color("rows/2/tint", 0xff00_00ff));
    columns.advance(0.0);
    {
        let at = pixels(&mut columns);
        assert_eq!(
            [at(30, 15), at(30, 29), at(74, 15), at(74, 29), at(99, 15), at(99, 29)],
            [RED, [0, 255, 0, 255], [0, 0, 255, 255], RED, RED, CLEAR],
            "two down, two down, one"
        );
    }

    // The list grows and shrinks with `n`: the copies that stay keep what they hold, a
    // new one starts as the document has it (with what is bound into it), and one that
    // went and came back is new.
    let grown = |inst: &mut Instance, n: f32| {
        inst.set_number("n", n);
        inst.advance(0.0);
        boxes(inst, &["list"])[0]
    };
    assert_eq!(grown(&mut inst, 5.0), [10., 10., 50., 76.]);
    // A copy that has not been drawn yet is touched where it will be, and nowhere else:
    // the list starts at (10, 10), so nothing is at (5, 5), and the fifth Row is at 66 down.
    inst.pointer(Pointer::Down, 5.0, 5.0);
    inst.pointer(Pointer::Up, 5.0, 5.0);
    inst.advance(0.0);
    assert_eq!((inst.take_events().len(), inst.number("rows/3/on"), inst.number("rows/4/on")), (0, Some(0.0), Some(0.0)));
    inst.pointer(Pointer::Down, 30.0, 70.0);
    inst.pointer(Pointer::Up, 30.0, 70.0);
    inst.advance(0.0);
    assert_eq!((inst.take_events().len(), inst.number("rows/3/on"), inst.number("rows/4/on")), (1, Some(0.0), Some(1.0)));
    assert_eq!((inst.color("rows/1/tint"), inst.color("rows/4/tint"), inst.string("rows/4/label")), (Some(0xff00_ff00), Some(0xffff_0000), Some("dark")));
    assert_eq!((inst.number("rows/3/at"), inst.number("rows/4/at")), (Some(3.0), Some(4.0)));
    assert_eq!(grown(&mut inst, 2.0), [10., 10., 50., 34.]);
    assert_eq!((inst.color("rows/1/tint"), inst.color("rows/2/tint")), (Some(0xff00_ff00), None));
    assert_eq!(grown(&mut inst, 3.0), [10., 10., 50., 48.]);
    assert_eq!(inst.color("rows/2/tint"), Some(0xffff_0000));
    // A part of one is none, and so is less than none; with none there is nothing to reach.
    assert_eq!(grown(&mut inst, 2.9), [10., 10., 50., 34.]);
    inst.set_number("n", -3.0);
    inst.advance(0.0);
    assert_eq!((inst.color("rows/tint"), inst.color("rows/0/tint"), inst.take_events().len()), (None, None, 0));
    assert_eq!(pixels(&mut inst)(30, 15), CLEAR);
    // What an empty list could report is still declared.
    assert_eq!(inst.event_names(), ["picked"]);
    // More than an instance may hold stops at what it may hold: 4096 nested instances in
    // all, here 2048 Rows with a Badge in each, however often it is asked for.
    for n in [1e9, 2e9, 1e9] {
        inst.set_number("n", n);
        inst.advance(0.0);
        assert_eq!((inst.property_type("rows/2047/badge/dot"), inst.property_type("rows/2048/tint")), (Some(0), None));
    }
    // A list that is short of room does not keep the scene from settling.
    assert!(!inst.advance(0.0), "settled at the cap");

    // Along a row, and with no gap.
    let mut inst = play(&scene(""));
    assert_eq!(boxes(&inst, &["list"]), [[10., 10., 130., 20.]]);
    assert!(inst.set_color("rows/2/tint", 0xff00_00ff));
    inst.advance(0.0);
    let at = pixels(&mut inst);
    assert_eq!([at(30, 15), at(95, 15)], [RED, [0, 0, 255, 255]]);

    // Two lists, `A` and `B`, share what room an instance has (4096 nested instances),
    // and a machine that, when `kick` is fired, makes `A` one longer and fires `go`, which
    // goes into every copy of `A`.
    let two = |a: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "name": "Main", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "a", "valueType": "number" }}, {{ "type": "Property", "name": "b", "valueType": "number" }},
                {{ "type": "Property", "name": "kick", "valueType": "trigger" }}, {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }},
              {{ "type": "NestedArtboard", "name": "A", "artboard": "Item", {a} "children": [
                {{ "type": "Bind", "source": "a", "property": "count" }}, {{ "type": "Bind", "source": "go", "into": "go" }} ] }},
              {{ "type": "NestedArtboard", "name": "B", "artboard": "Item", "children": [ {{ "type": "Bind", "source": "b", "property": "count" }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "idle", "children": [ {{ "type": "Transition", "to": "idle", "children": [
                  {{ "type": "Condition", "input": "kick" }}, {{ "type": "Action", "input": "a", "action": "add", "value": 1 }},
                  {{ "type": "Action", "input": "go", "action": "fire" }} ] }} ] }} ] }} ] }} ] }},
            {{ "type": "Artboard", "name": "Item", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "t", "valueType": "number" }}, {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }},
              {{ "type": "Event", "name": "went" }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "idle", "children": [ {{ "type": "Transition", "to": "idle", "emit": "went", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }} ] }} ] }} ] }}"##
        ))
    };
    let both = |inst: &mut Instance, a: f32, b: f32| {
        inst.set_number("a", a);
        inst.set_number("b", b);
        inst.advance(0.0);
    };
    // (Whether there is a property to read and to write: in a list, the copy has to be there.)
    let there = |inst: &Instance, names: [&str; 3]| names.map(|name| inst.property_type(name).is_some());
    let mut inst = play(&two(""));
    // The first list takes what room there is; the second still follows its own count,
    // and what it gives up the first takes in the same advance.
    both(&mut inst, 0.0, 5.0);
    both(&mut inst, 5000.0, 5.0);
    assert_eq!(there(&inst, ["A/4090/t", "A/4091/t", "B/4/t"]), [true, false, true]);
    both(&mut inst, 5000.0, 0.0);
    assert_eq!(there(&inst, ["A/4095/t", "A/4096/t", "B/t"]), [true, false, false]);
    // What every copy of a list has is the file's to say, whatever copies there are: an empty
    // list's rows can be listed, with what kind each Property is (a number and a trigger).
    // There is still none to read or to write, and a copy that is not there lists nothing.
    assert_eq!((inst.properties("B").collect::<Vec<_>>(), inst.property_kinds("B").collect::<Vec<_>>()), (vec!["t", "go"], vec![0, 2]));
    assert!(
        inst.properties("B/0").next().is_none() && inst.property_kinds("B/0").next().is_none() && inst.number("B/t").is_none() && !inst.set_number("B/t", 1.0)
    );
    // And the other way: the second grows into what the first gave up.
    both(&mut inst, 4000.0, 4000.0);
    assert_eq!(there(&inst, ["A/3999/t", "B/95/t", "B/96/t"]), [true, true, false]);
    both(&mut inst, 10.0, 4000.0);
    assert_eq!(there(&inst, ["A/10/t", "B/3999/t", "B/4000/t"]), [false, true, false]);
    // A trigger that the artboard fires is heard once by every copy, also by the one
    // made in the frame it was fired in.
    let mut inst = play(&two(""));
    both(&mut inst, 3.0, 0.0);
    inst.fire("kick");
    for _ in 0..5 {
        inst.advance(0.0);
    }
    assert_eq!((inst.number("a"), inst.take_events().len()), (Some(4.0), 4));
    // (A trigger that is bound `into` the copies can still be fired in one of them by the host: a
    // trigger holds nothing that the artboard around it would write over.)
    assert!(inst.fire("A/1/go"));
    inst.advance(0.0);
    inst.advance(0.0);
    // And the host is told which copy reported it, as a path it can write to: that copy's own.
    let reports = inst.take_sourced();
    assert_eq!(reports.iter().map(|report| report.1.as_str()).collect::<Vec<_>>(), ["A/1"]);
    assert!(inst.set_number(&format!("{}/t", reports[0].1), 9.0) && inst.number("A/1/t") == Some(9.0) && inst.number("A/0/t") == Some(0.0));
    // (A copy's number is written out in full, however long the list.)
    both(&mut inst, 1235.0, 0.0);
    inst.take_sourced();
    for copy in ["A/10", "A/207", "A/1234"] {
        assert!(inst.fire(&format!("{copy}/go")));
    }
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!(inst.take_sourced().iter().map(|report| report.1.as_str()).collect::<Vec<_>>(), ["A/10", "A/207", "A/1234"]);
    // Room that a list further down gives up is taken at the next advance, with nothing set.
    let deep = load(
        r##"{ "type": "Artboard", "name": "Main", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "a", "valueType": "number" } ] },
          { "type": "NestedArtboard", "name": "A", "artboard": "Item", "children": [ { "type": "Bind", "source": "a", "property": "count" } ] },
          { "type": "NestedArtboard", "name": "card", "artboard": "Card" } ] },
        { "type": "Artboard", "name": "Card", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "NestedArtboard", "name": "inner", "artboard": "Item", "children": [ { "type": "Bind", "source": "n", "property": "count" } ] } ] },
        { "type": "Artboard", "name": "Item", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "t", "valueType": "number" } ] } ] }"##,
    );
    let mut inst = play(&deep);
    assert!(inst.set_number("card/n", 4000.0));
    inst.advance(0.0);
    assert!(inst.set_number("a", 4000.0));
    inst.advance(0.0);
    assert_eq!(there(&inst, ["card/inner/3999/t", "A/94/t", "A/95/t"]), [true, true, false]);
    assert!(inst.set_number("card/n", 0.0));
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!(there(&inst, ["card/inner/t", "A/3999/t", "A/4000/t"]), [false, true, false]);

    // A count that does not fit when the file is instantiated is refused; a Bind of the
    // count is what counts, whatever is written beside it (`a` is 0).
    let written = load(
        r#"{ "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "artboard": "Item", "count": 5000 } ] },
           { "type": "Artboard", "name": "Item" }"#,
    );
    let err = Instance::new(&written, 0).err().expect("refused").to_string();
    assert!(err.contains("nested artboard instances"), "{err}");
    assert_eq!(Instance::new(&two(r#""count": 5000,"#), 0).unwrap().property_type("A/t"), None);
    // Also when it is a list further down that does not fit.
    let below = load(
        r#"{ "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "artboard": "Card" } ] },
           { "type": "Artboard", "name": "Card", "children": [ { "type": "NestedArtboard", "artboard": "Item", "count": 5000 } ] },
           { "type": "Artboard", "name": "Item" }"#,
    );
    assert!(Instance::new(&below, 0).is_err());

    // What is bound `into` a component is there before the component's own lists are
    // made: `items` (3) goes into the Card's `n`, which is how long its list is,
    // whatever `n` is in the Card's own document.
    for own in [0, 5000] {
        let fed = load(&format!(
            r##"{{ "type": "Artboard", "name": "Main", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "items", "valueType": "number", "value": 3 }} ] }},
              {{ "type": "NestedArtboard", "name": "card", "artboard": "Card", "children": [ {{ "type": "Bind", "source": "items", "into": "n" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Card", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": {own} }} ] }},
              {{ "type": "NestedArtboard", "name": "rows", "artboard": "Item", "children": [ {{ "type": "Bind", "source": "n", "property": "count" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Item", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "t", "valueType": "number" }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&fed, 0).unwrap();
        assert_eq!(there(&inst, ["card/rows/2/t", "card/rows/3/t", "card/rows/t"]), [true, false, true], "{own}");
        // And follows it down there as soon as the host sets it up here.
        assert!(inst.set_number("items", 6.0));
        assert_eq!(there(&inst, ["card/rows/5/t", "card/rows/6/t", "card/rows/t"]), [true, false, true], "{own}");
    }
    // What comes in that way is new to the component: a Listener for a change of it
    // hears the first value, at the first advance.
    let hears = load(
        r##"{ "type": "Artboard", "name": "Main", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "level", "valueType": "number", "value": 70 } ] },
          { "type": "NestedArtboard", "name": "meter", "artboard": "Meter", "children": [ { "type": "Bind", "source": "level", "into": "value" } ] } ] },
        { "type": "Artboard", "name": "Meter", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "value", "valueType": "number" } ] },
          { "type": "Event", "name": "heard" },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "change", "with": "value", "emit": "heard" } ] } ] }"##,
    );
    let mut inst = play(&hears);
    assert_eq!((inst.number("meter/value"), inst.take_events()), (Some(70.0), vec!["heard".to_string()]));
    // An enum set by its Option's name, by path, makes the list it is bound to as long at once.
    let sized = load(
        r##"{ "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "name": "card", "artboard": "Card" } ] },
        { "type": "Artboard", "name": "Card", "children": [
          { "type": "ViewModel", "name": "vm", "children": [
            { "type": "Property", "name": "size", "valueType": "enum", "children": [ { "type": "Option", "name": "none" }, { "type": "Option", "name": "some" } ] } ] },
          { "type": "NestedArtboard", "name": "rows", "artboard": "Item", "children": [ { "type": "Bind", "source": "size", "property": "count", "mul": 3 } ] } ] },
        { "type": "Artboard", "name": "Item", "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "t", "valueType": "number" },
            { "type": "Property", "name": "kind", "valueType": "enum", "children": [ { "type": "Option", "name": "plain" }, { "type": "Option", "name": "bold" } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&sized, 0).unwrap();
    // (The list is empty at first: what its rows have is told all the same, an enum's Options
    // too; and there is none of it to read.)
    assert_eq!(
        (inst.property_kinds("card/rows").collect::<Vec<_>>(), inst.options("card/rows/kind").len(), inst.options("card/rows/0/kind").len()),
        (vec![0, 5], 2, 0)
    );
    assert!(inst.property_type("card/rows/t").is_none() && inst.set_string("card/size", "some"));
    assert_eq!(there(&inst, ["card/rows/2/t", "card/rows/3/t", "card/rows/t"]), [true, false, true]);
    // The host lists by path what there is to set: the properties of an artboard (this
    // one, a nested one, a copy of a list that is there) and the Options of an enum.
    let listed =
        ["", "card", "card/rows/2", "card/rows", "card/rows/3", "card/size", "nobody", "card/"].map(|artboard| inst.properties(artboard).collect::<Vec<_>>());
    assert_eq!(listed, [vec![], vec!["size"], vec!["t", "kind"], vec!["t", "kind"], vec![], vec![], vec![], vec![]]);
    let options = |name: &str| inst.options(name).iter().map(|o| o.to_string()).collect::<Vec<_>>();
    assert_eq!(["card/size", "card/rows/t", "size"].map(options), [vec!["none", "some"], vec![], vec![]]);

    // `index` writes a number, into a nested artboard, and has no source of its own.
    let indexed = |bind: &str| {
        let src = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "name": "Main", "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }},
                {{ "type": "Property", "name": "tap", "valueType": "trigger" }}, {{ "type": "Property", "name": "kick", "valueType": "trigger" }} ] }},
              {{ "type": "NestedArtboard", "name": "rows", "artboard": "Row", "children": [ {bind} ] }} ] }},
            {{ "type": "Artboard", "name": "Row", "children": [ {{ "type": "ViewModel", "children": [
              {{ "type": "Property", "name": "at", "valueType": "number" }}, {{ "type": "Property", "name": "label", "valueType": "string" }},
              {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }} ] }} ] }}"##
        );
        json::compile(&src, &|_| unreachable!()).and_then(File::from_objects).map(|_| ()).map_err(|e| e.0)
    };
    for (bind, why) in [
        (r#"{ "type": "Bind", "into": "label", "index": true }"#, "writes a position down into a number Property"),
        (r#"{ "type": "Bind", "into": "at", "index": true, "direction": "toSource" }"#, "with no 'direction'"),
        (r#"{ "type": "Bind", "source": "n", "into": "at", "index": true }"#, r#"no "source" or "property""#),
        (r#"{ "type": "Bind", "index": true }"#, r#"it has an "into""#),
        (r#"{ "type": "Bind", "into": "at", "index": true, "property": "count" }"#, r#"no "source" or "property""#),
        (r#"{ "type": "Bind", "into": "at", "index": true }, { "type": "Bind", "source": "n", "into": "at" }"#, "two Binds write into 'at'"),
        // What shapes a value on its way into a property has nothing to shape without one.
        (r#"{ "type": "Bind", "into": "at", "index": true, "add": 1 }"#, r#""add" is for a Bind that has a "property""#),
        (r#"{ "type": "Bind", "source": "n", "into": "at", "mul": 2 }"#, r#""mul" is for a Bind that has a "property""#),
    ] {
        let refused = indexed(bind).unwrap_err();
        assert!(refused.contains(why), "{bind}: {refused}");
    }
    // What is written out as it is when left out is not set; and a trigger is fired by
    // every trigger bound into it.
    for bind in [
        r#"{ "type": "Bind", "source": "n", "property": "count", "index": false }"#,
        r#"{ "type": "Bind", "source": "n", "into": "at", "mul": 1, "add": 0, "direction": "toTarget", "format": "" }"#,
        r#"{ "type": "Bind", "source": "tap", "into": "go" }, { "type": "Bind", "source": "kick", "into": "go" }"#,
    ] {
        assert_eq!(indexed(bind), Ok(()), "{bind}");
    }

    // A NestedArtboard whose name is a number could not be told from a copy's position.
    let refused = json::compile(
        r#"{ "zuri": 1, "children": [ { "type": "Artboard", "name": "Main", "children": [ { "type": "NestedArtboard", "name": "2", "artboard": "Row" } ] },
             { "type": "Artboard", "name": "Row" } ] }"#,
        &|_| unreachable!(),
    )
    .expect_err("refused")
    .to_string();
    assert!(refused.contains("is a number"), "{refused}");
}

#[test]
fn a_nested_artboard_starts_with_what_its_starts_say() {
    // `Main` lists `n` Rows; each Row has a tint, a label, a bool `on` and a mode. Every
    // copy starts `on`; the second starts green, and every copy blue (the second's own
    // wins, though it comes first); the first starts labelled "hi", the second "#1"; every
    // copy starts on the mode "busy", by name. `extra` is what the Starts are.
    let source = |extra: &str| {
        format!(
            r##"{{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 2 }},
                {{ "type": "Property", "name": "lit", "valueType": "bool" }} ] }},
              {{ "type": "NestedArtboard", "name": "rows", "artboard": "Row", "children": [
                {{ "type": "Bind", "source": "n", "property": "count" }} {extra} ] }} ] }},
            {{ "type": "Artboard", "name": "Row", "width": 40, "height": 10, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "tint", "valueType": "color", "value": "#ff0000" }},
                {{ "type": "Property", "name": "label", "valueType": "string", "value": "" }},
                {{ "type": "Property", "name": "on", "valueType": "bool" }},
                {{ "type": "Property", "name": "go", "valueType": "trigger" }},
                {{ "type": "Property", "name": "mode", "valueType": "enum", "value": 0, "children": [ {{ "type": "Option", "name": "idle" }}, {{ "type": "Option", "name": "busy" }} ] }} ] }} ] }}"##
        )
    };
    let starts = r##", { "type": "Start", "into": "on", "value": true }, { "type": "Start", "into": "tint", "value": "#00ff00", "copy": 2 },
        { "type": "Start", "into": "tint", "value": "#0000ff" }, { "type": "Start", "into": "label", "value": "hi", "copy": 1 },
        { "type": "Start", "into": "label", "textValue": "#1", "copy": 2 }, { "type": "Start", "into": "mode", "value": "busy" }"##;
    let mut inst = play(&load(&source(starts)));
    inst.advance(0.0);
    assert_eq!(
        (inst.color("rows/0/tint"), inst.color("rows/1/tint"), inst.string("rows/0/label"), inst.string("rows/1/label")),
        (Some(0xff00_00ff), Some(0xff00_ff00), Some("hi"), Some("#1"))
    );
    assert_eq!(["rows/0/on", "rows/1/on", "rows/0/mode", "rows/1/mode"].map(|name| inst.number(name)), [Some(1.0), Some(1.0), Some(1.0), Some(1.0)]);
    // Only a start: set otherwise, it stays (a Bind `into` would write it back each frame).
    assert!(inst.set_bool("rows/0/on", false));
    inst.advance(0.1);
    assert_eq!(inst.number("rows/0/on"), Some(0.0));
    // A copy made later starts as the Starts say too: the third, as the first two were.
    assert!(inst.set_number("n", 3.0));
    inst.advance(0.1);
    assert_eq!((inst.number("rows/2/on"), inst.color("rows/2/tint"), inst.string("rows/2/label")), (Some(1.0), Some(0xff00_00ff), Some("")));
    // Refused when the file is built: a Start of what the artboard has not, of a trigger, of
    // another kind (a bool's is 1 or 0), of an Option an enum has not, two of one Property
    // for one copy, or of what a Bind writes into.
    for (wrong, says) in [
        (r#", { "type": "Start", "into": "gone", "value": 1 }"#, "no view-model Property named 'gone'"),
        (r#", { "type": "Start", "into": "go", "value": 1 }"#, "a Start of 'go' needs a value of its kind"),
        (r##", { "type": "Start", "into": "on", "value": "#00ff00" }"##, "a Start of 'on' needs a value of its kind"),
        (r#", { "type": "Start", "into": "mode", "value": "asleep" }"#, "a Start of 'mode' needs a value of its kind"),
        (r#", { "type": "Start", "into": "on", "value": 0.5 }"#, "a Start of 'on' needs a value of its kind"),
        (
            r#", { "type": "Start", "into": "on", "value": 1, "copy": 2 }, { "type": "Start", "into": "on", "value": 0, "copy": 2 }"#,
            "two Starts of 'on' for the same copy",
        ),
        (
            r#", { "type": "Bind", "source": "lit", "into": "on" }, { "type": "Start", "into": "on", "value": true }"#,
            "a Start of 'on' is written over by a Bind",
        ),
    ] {
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, source(wrong)), &|_| unreachable!()).unwrap();
        let refused = File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0;
        assert!(refused.contains(says), "{refused}");
    }
}

#[test]
fn nested_artboards_take_data_and_play_what_they_are_told() {
    let scene = |play: &str, into: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [
            {{ "type": "Artboard", "name": "Parent", "width": 100, "height": 20, "children": [
              {{ "type": "ViewModel", "children": [
                {{ "type": "Property", "name": "level", "valueType": "number", "value": 10 }},
                {{ "type": "Property", "name": "tint", "valueType": "color", "value": "#ff0000" }},
                {{ "type": "Property", "name": "poke", "valueType": "trigger" }} ] }},
              {{ "type": "NestedArtboard", "artboard": "Child", {play} "children": [
                {{ "type": "Bind", "source": "level", "into": "{into}" }},
                {{ "type": "Bind", "source": "tint", "into": "paint" }},
                {{ "type": "Bind", "source": "poke", "into": "go" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Child", "width": 100, "height": 20, "children": [
              {{ "type": "ViewModel", "children": [
                {{ "type": "Property", "name": "x", "valueType": "number" }},
                {{ "type": "Property", "name": "paint", "valueType": "color" }},
                {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }},
              {{ "type": "Event", "name": "poked" }},
              {{ "type": "Shape", "name": "dot", "y": 10, "children": [
                {{ "type": "Rectangle", "width": 10, "height": 10 }},
                {{ "type": "Fill", "children": [ {{ "type": "Bind", "source": "paint", "property": "color" }} ] }},
                {{ "type": "Bind", "source": "x", "property": "x" }} ] }},
              {{ "type": "Animation", "name": "hide", "duration": 1, "children": [
                {{ "type": "Track", "target": "dot", "property": "opacity", "children": [ {{ "type": "Key", "value": 0 }} ] }} ] }},
              {{ "type": "StateMachine", "name": "decoy", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "gone" }} ] }},
                {{ "type": "State", "name": "gone", "animation": "hide" }} ] }} ] }},
              {{ "type": "StateMachine", "name": "logic", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry2", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
                {{ "type": "State", "name": "idle", "children": [
                  {{ "type": "Transition", "to": "idle2", "emit": "poked", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
                {{ "type": "State", "name": "idle2" }} ] }} ] }} ] }} ] }}"##
        )
    };
    // (`play` named, or none said: a missing name is the property left out.)
    let load = |play: &str, into: &str| {
        let said = if play == "-" { String::new() } else { format!(r#""play": "{play}","#) };
        File::load(&format::write(&json::compile(&scene(&said, into), &|_| unreachable!()).unwrap(), 0).unwrap())
    };

    // The child plays `logic`, not its first state machine (which hides the dot), and the
    // parent's view model drives the child's.
    let mut inst = play(&load("logic", "x").unwrap());
    let at = pixels(&mut inst);
    assert_eq!((at(10, 10), at(50, 10)), (RED, CLEAR));
    assert!(inst.set_number("level", 50.0) && inst.set_color("tint", 0xff0000ff));
    assert!(inst.advance(0.0), "new data in a nested artboard is a new picture");
    let at = pixels(&mut inst);
    assert_eq!((at(10, 10), at(50, 10)), (CLEAR, BLUE));
    assert!(!inst.advance(0.1), "and then it settles");
    // A trigger fired on the parent fires in the child in the same frame.
    assert!(inst.fire("poke"));
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["poked"]);

    // Left to itself the child plays its first state machine; an animation can be named
    // too; and `""` plays nothing: it stands as its artboard has it.
    for (play_what, dot) in [("-", CLEAR), ("hide", CLEAR), ("", RED)] {
        let mut inst = play(&load(play_what, "x").unwrap());
        inst.advance(0.1);
        assert_eq!(pixels(&mut inst)(10, 10), dot, "play = '{play_what}'");
    }
    // Mistakes are load errors that name the nested artboard.
    let err = |play: &str, into: &str| load(play, into).err().unwrap().0;
    assert!(err("nope", "x").contains("artboard 'Child' has no StateMachine or Animation named 'nope'"), "{}", err("nope", "x"));
    assert!(err("logic", "nope").contains("no view-model Property named 'nope'"), "{}", err("logic", "nope"));
    assert!(err("logic", "paint").contains("different types"), "{}", err("logic", "paint"));
    // Data for a nested artboard has to sit inside one.
    let stray = json::compile(
        r#"{ "children": [ { "type": "Artboard", "children": [
            { "type": "ViewModel", "children": [ { "type": "Property", "name": "v", "valueType": "number" } ] },
            { "type": "Shape", "children": [ { "type": "Bind", "source": "v", "into": "x" } ] } ] } ] }"#,
        &|_| unreachable!(),
    );
    let err = File::from_objects(stray.unwrap()).err().unwrap().0;
    assert!(err.contains("'into' is for a Bind inside a NestedArtboard"), "{err}");
}

#[test]
fn cues_report_events_as_playback_passes_them() {
    // Ten frames a second for one second. `steps` are advances in seconds; the result is
    // what each one reported.
    let run = |looping: &str, cues: &str, steps: &[f32]| -> Vec<Vec<String>> {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "Event", "name": "start" }}, {{ "type": "Event", "name": "late" }},
              {{ "type": "Animation", "name": "a", "fps": 10, "duration": 10, "loop": "{looping}", "children": [ {cues} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        steps.iter().map(|dt| (inst.advance(*dt), inst.take_events()).1).collect()
    };
    let both = r#"{ "type": "Cue", "frame": 0, "emit": "start" }, { "type": "Cue", "frame": 8, "emit": "late" }"#;
    let names = |got: Vec<Vec<String>>| got.iter().map(|e| e.join("+")).collect::<Vec<_>>();
    // Once per lap of a loop; a long step reports a cue once.
    assert_eq!(names(run("loop", both, &[0.3, 0.3, 0.3, 0.3, 5.0])), ["start", "", "late", "start", "start+late"]);
    // Once on the way out and once on the way back.
    assert_eq!(names(run("pingpong", both, &[0.9, 0.4, 0.8])), ["start+late", "late", "start"]);
    // A one-shot passes each frame once, the last frame included.
    let end = r#"{ "type": "Cue", "frame": 10, "emit": "late" }, { "type": "Cue", "frame": 11, "emit": "start" }"#;
    assert_eq!(names(run("oneshot", end, &[0.9, 0.3, 5.0])), ["", "late", ""]);

    // Inside a state machine, a state's animation reports from the moment it is entered.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "Event", "name": "start" }}, {{ "type": "Event", "name": "late" }},
          {{ "type": "Animation", "name": "a", "fps": 10, "duration": 10, "children": [ {both} ] }},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "run" }} ] }},
            {{ "type": "State", "name": "run", "animation": "a", "speed": 2 }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    assert_eq!(inst.take_events(), [] as [&str; 0]);
    inst.advance(0.3);
    assert_eq!(inst.take_events(), ["start"]);
    inst.advance(0.2); // speed 2: the playhead is on frame 10
    assert_eq!(inst.take_events(), ["late"]);

    // In a blend state only the animations that have weight report.
    let blend = |mix: f32| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mix", "valueType": "number", "value": {mix} }} ] }},
              {{ "type": "Event", "name": "start" }}, {{ "type": "Event", "name": "late" }},
              {{ "type": "Animation", "name": "a", "duration": 10, "children": [ {{ "type": "Cue", "emit": "start" }} ] }},
              {{ "type": "Animation", "name": "b", "duration": 10, "children": [ {{ "type": "Cue", "emit": "late" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "mixed" }} ] }},
                {{ "type": "State", "name": "mixed", "kind": "blend", "input": "mix", "children": [
                  {{ "type": "BlendAnimation", "animation": "a", "value": 0 }}, {{ "type": "BlendAnimation", "animation": "b", "value": 1 }} ] }} ] }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        inst.advance(0.1);
        inst.take_events().join("+")
    };
    assert_eq!((blend(0.0), blend(0.5), blend(1.0)), ("start".into(), "start+late".into(), "late".into()));

    // A seek is a jump: a nested artboard restarts and runs to the same time, silently.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "name": "Parent", "width": 10, "height": 10, "children": [
          {{ "type": "NestedArtboard", "artboard": "Child" }},
          {{ "type": "Animation", "name": "p", "duration": 600 }} ] }},
        {{ "type": "Artboard", "name": "Child", "width": 10, "height": 10, "children": [
          {{ "type": "Event", "name": "start" }}, {{ "type": "Event", "name": "late" }},
          {{ "type": "Animation", "name": "a", "fps": 10, "duration": 10, "children": [ {both} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    assert!(inst.seek(0.5));
    assert_eq!(inst.take_events(), [] as [&str; 0]);
    inst.advance(0.35);
    assert_eq!(inst.take_events(), ["late"]);
}

#[test]
fn order_rearranges_siblings_and_solo_shows_one_child() {
    let square = |name: &str, color: &str, extra: &str| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "x": 10, "y": 10, "children": [
              {{ "type": "Rectangle", "width": 20, "height": 20 }}, {{ "type": "Fill", "color": "{color}" }} {extra} ] }}"##
        )
    };
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 20, "height": 20, "children": [
          {{ "type": "ViewModel", "children": [
            {{ "type": "Property", "name": "front", "valueType": "number" }},
            {{ "type": "Property", "name": "pick", "valueType": "number" }},
            {{ "type": "Property", "name": "reds", "valueType": "number" }},
            {{ "type": "Property", "name": "blues", "valueType": "number" }} ] }},
          {{ "type": "StateMachine", "children": [
            {{ "type": "Listener", "target": "red", "event": "down", "input": "reds", "action": "add", "value": 1 }},
            {{ "type": "Listener", "target": "blue", "event": "down", "input": "blues", "action": "add", "value": 1 }} ] }},
          {{ "type": "Node", "name": "group", "children": [
            {{ "type": "Bind", "source": "pick", "property": "solo" }},
            {}, {} ] }} ] }}"##,
        square("red", "#ff0000", r#", { "type": "Bind", "source": "front", "property": "order" }"#),
        square("blue", "#0000ff", "")
    ));
    let mut inst = play(&file);
    let (red, blue) = (object(inst.file(), "red"), object(inst.file(), "blue"));
    let look = |inst: &mut Instance| (pixels(inst)(10, 10), inst.hit_test(10.0, 10.0));
    assert_eq!(look(&mut inst), (BLUE, Some(blue)), "document order: the later sibling is on top");
    inst.set_number("front", 1.0);
    assert!(inst.advance(0.0));
    assert_eq!(look(&mut inst), (RED, Some(red)), "a higher order draws later, and is what the pointer hits");
    inst.set_number("pick", 2.0);
    inst.advance(0.0);
    assert_eq!(look(&mut inst), (BLUE, Some(blue)), "solo 2: only the second child, whatever the order");
    assert_eq!(inst.bounds(object(inst.file(), "group")), Some([0.0, 0.0, 20.0, 20.0]));
    inst.set_number("pick", 1.0);
    inst.set_number("front", 0.0);
    inst.advance(0.0);
    assert_eq!(look(&mut inst), (RED, Some(red)), "solo 1: only the first");
    // What a solo hides cannot be touched either.
    inst.pointer(Pointer::Down, 10.0, 10.0);
    assert_eq!((inst.number("reds"), inst.number("blues")), (Some(1.0), Some(0.0)));
    inst.set_number("pick", 7.0);
    inst.advance(0.0);
    assert_eq!(look(&mut inst), (CLEAR, None), "solo past the last child: nothing");
    assert_eq!(inst.bounds(object(inst.file(), "group")), None, "and nothing to measure");
}

/// A one-layer state machine over POSES: `entry` goes straight to the first of `states`.
fn machine(first: &str, states: &str) -> Arc<File> {
    load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "{first}" }} ] }},
            {states} ] }} ] }} ] }}"##
    ))
}

#[test]
fn transitions_ease_hold_pause_act_and_compare_properties() {
    // `a` travels (x = 40 t); a fade to `b` (x = 100) starts at t = 0.25 and is looked at half-way.
    let half_way = |transition: &str| {
        let file = machine(
            "a",
            &format!(
                r##"{{ "type": "State", "name": "a", "animation": "travel", "children": [
                  {{ "type": "Transition", "to": "b", "blend": 1, {transition} "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
                {{ "type": "State", "name": "b", "animation": "right" }}"##
            ),
        );
        let mut inst = play(&file);
        inst.advance(0.25);
        inst.fire("go");
        inst.advance(0.5);
        let mid = x_of(&inst, "s");
        inst.advance(0.5);
        assert_eq!(x_of(&inst, "s"), 100.0, "{transition}");
        mid
    };
    let near = |got: f32, want: f32| assert!((got - want).abs() < 1e-2, "{got} vs {want}");
    near(half_way(""), 65.0); // travel has reached 30; half of the way to 100
    near(half_way(r#""pause": true,"#), 55.0); // travel stayed at 10
    near(half_way(r#""interp": "hold","#), 30.0); // still all travel
    near(half_way(r#""interp": "cubic", "easeX1": 0, "easeY1": 0, "easeX2": 1, "easeY2": 1,"#), 65.0); // a straight "curve"
    let eased = half_way(r#""interp": "cubic", "easeX1": 0.9, "easeY1": 0, "easeX2": 1, "easeY2": 1,"#);
    assert!(eased > 30.0 && eased < 45.0, "ease-in is still mostly the old state half-way: {eased}");

    // Actions run when a transition fires; a Condition can compare two Properties.
    let file = machine(
        "a",
        r##"{ "type": "State", "name": "a", "children": [
              { "type": "Transition", "to": "b", "children": [
                { "type": "Condition", "input": "mix", "op": "lt", "with": "alarm" },
                { "type": "Action", "input": "mix", "action": "add", "value": 2 },
                { "type": "Action", "input": "alarm", "action": "toggle" } ] } ] },
            { "type": "State", "name": "b", "animation": "right" }"##,
    );
    let mut inst = play(&file);
    inst.advance(0.1);
    assert_eq!((x_of(&inst, "s"), inst.number("mix")), (0.0, Some(0.25)), "0.25 < 0 is false");
    inst.set_bool("alarm", true);
    inst.advance(0.1);
    assert_eq!((x_of(&inst, "s"), inst.number("mix"), inst.number("alarm")), (100.0, Some(2.25), Some(0.0)));

    // A trigger fired by a Transition's Action fires for the whole next frame, so a layer
    // that runs before the one that fired it hears it too.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [
            {{ "type": "Layer", "children": [
              {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "wait" }} ] }},
              {{ "type": "State", "name": "wait", "children": [ {{ "type": "Transition", "to": "moved", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
              {{ "type": "State", "name": "moved", "animation": "right" }} ] }},
            {{ "type": "Layer", "children": [
              {{ "type": "State", "name": "entry2", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
              {{ "type": "State", "name": "idle", "children": [
                {{ "type": "Transition", "to": "done", "children": [
                  {{ "type": "Condition", "input": "alarm", "value": 1 }}, {{ "type": "Action", "input": "go", "action": "fire" }} ] }} ] }},
              {{ "type": "State", "name": "done" }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    inst.set_bool("alarm", true);
    inst.advance(0.1);
    assert_eq!(x_of(&inst, "s"), 0.0, "the first layer had already run");
    inst.advance(0.1);
    assert_eq!(x_of(&inst, "s"), 100.0);

    // Mistakes in Actions and `with` are load errors.
    let broken = |body: &str| {
        let state = format!(r#"{{ "type": "State", "name": "a", "children": [ {{ "type": "Transition", "to": "a", "children": [ {body} ] }} ] }}"#);
        let src = format!(
            r#"{{ "children": [ {{ "type": "Artboard", "children": [ {POSES}, {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {state} ] }} ] }} ] }} ] }}"#
        );
        File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap()).err().unwrap().0
    };
    assert!(broken(r#"{ "type": "Action", "action": "add" }"#).contains("an Action needs an 'input'"));
    assert!(broken(r#"{ "type": "Action", "input": "go", "action": "add" }"#).contains("'action' cannot be applied"));
    assert!(broken(r#"{ "type": "Action", "input": "mix", "action": "fire" }"#).contains("'action' cannot be applied"));
    assert!(broken(r#"{ "type": "Condition", "input": "mix", "with": "go" }"#).contains("'with' must be a number, bool or enum"));
}

#[test]
fn chance_picks_among_the_transitions_that_could_fire() {
    let back = r#""children": [ { "type": "Transition", "to": "a", "children": [ { "type": "Condition", "input": "go" } ] } ]"#;
    let file = machine(
        "a",
        &format!(
            r##"{{ "type": "State", "name": "a", "children": [
              {{ "type": "Transition", "to": "b", "chance": 1, "children": [ {{ "type": "Condition", "input": "go" }} ] }},
              {{ "type": "Transition", "to": "never", "chance": 5, "children": [ {{ "type": "Condition", "input": "alarm", "value": 1 }} ] }},
              {{ "type": "Transition", "to": "c", "chance": 3, "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
            {{ "type": "State", "name": "b", {back} }}, {{ "type": "State", "name": "c", {back} }}, {{ "type": "State", "name": "never" }}"##
        ),
    );
    let run = || {
        let mut inst = play(&file);
        let (b, c) = (object(inst.file(), "b"), object(inst.file(), "c"));
        let mut picks = Vec::new();
        for _ in 0..400 {
            inst.fire("go");
            inst.advance(0.0);
            picks.push(inst.states()[0]);
            inst.fire("go");
            inst.advance(0.0); // back to `a`
        }
        assert!(picks.iter().all(|s| *s == b || *s == c), "a transition whose conditions fail is not in the draw");
        (picks.iter().filter(|s| **s == b).count(), picks)
    };
    let (to_b, picks) = run();
    assert!((70..=130).contains(&to_b), "1 : 3 over 400 draws should be near 100, got {to_b}");
    assert_eq!(picks, run().1, "every instance draws the same sequence");
    // And so does a machine that is started again.
    let mut inst = play(&file);
    let first = |inst: &mut Instance| (inst.fire("go"), inst.advance(0.0), inst.states()[0]).2;
    let pick = first(&mut inst);
    inst.play_state_machine(0);
    inst.advance(0.0);
    assert_eq!(first(&mut inst), pick);
}

#[test]
fn direct_states_mix_animations_over_the_design_pose() {
    // `d` holds `right` (x = 100) at the weight `mix` (0.25) over the design pose (x = 0).
    let file = machine(
        "a",
        r##"{ "type": "State", "name": "a", "animation": "travel", "children": [
              { "type": "Transition", "to": "d", "blend": 1, "children": [ { "type": "Condition", "input": "go" } ] } ] },
            { "type": "State", "name": "d", "kind": "direct", "children": [
              { "type": "BlendAnimation", "animation": "right", "input": "mix" },
              { "type": "BlendAnimation", "animation": "left", "value": 0 },
              { "type": "Transition", "to": "a", "blend": 1, "children": [ { "type": "Condition", "input": "go" } ] } ] }"##,
    );
    let mut inst = play(&file);
    let near = |inst: &Instance, want: f32| assert!((x_of(inst, "s") - want).abs() < 0.05, "{} vs {want}", x_of(inst, "s"));
    inst.advance(0.5); // travel: x = 20
    inst.fire("go");
    inst.advance(0.5); // travel plays on underneath (x = 40), half-way to the direct pose (25)
    near(&inst, 32.5);
    inst.advance(0.49);
    inst.advance(0.02); // the fade ends without a jump
    near(&inst, 25.0);
    assert!(!inst.advance(0.1) && !inst.advance(0.1), "a settled direct state is idle");
    near(&inst, 25.0);
    inst.set_number("mix", 1.0);
    assert!(inst.advance(0.1));
    near(&inst, 100.0);
    inst.set_number("mix", 0.0);
    inst.advance(0.1);
    near(&inst, 0.0);
    // Fading out of it: the direct pose (x = 0) is what fades, once.
    inst.set_number("mix", 0.5);
    inst.advance(0.1);
    inst.fire("go");
    inst.advance(0.5); // from 50 toward travel, which restarted and is at x = 20
    near(&inst, 35.0);
}

#[test]
fn fit_modes_and_alignment_place_the_artboard() {
    let file = load(r##"{ "type": "Artboard", "width": 100, "height": 50 }"##);
    let inst = play(&file);
    let placed = |fit: Fit, ax: f32, ay: f32, w: f32, h: f32| {
        let m = inst.fit(fit, ax, ay, w, h);
        [m.a, m.d, m.tx, m.ty]
    };
    // Scale x, scale y, then where the artboard's top left corner lands.
    assert_eq!(placed(Fit::Contain, 0.5, 0.5, 400.0, 400.0), [4.0, 4.0, 0.0, 100.0]);
    assert_eq!(placed(Fit::Contain, 0.5, 1.0, 400.0, 400.0), [4.0, 4.0, 0.0, 200.0], "bottom");
    assert_eq!(placed(Fit::Cover, 0.0, 0.5, 400.0, 400.0), [8.0, 8.0, 0.0, 0.0], "left: the right half overflows");
    assert_eq!(placed(Fit::Cover, 1.0, 0.5, 400.0, 400.0), [8.0, 8.0, -400.0, 0.0]);
    assert_eq!(placed(Fit::FitWidth, 0.5, 0.0, 200.0, 400.0), [2.0, 2.0, 0.0, 0.0]);
    assert_eq!(placed(Fit::FitHeight, 0.5, 0.5, 200.0, 200.0), [4.0, 4.0, -100.0, 0.0]);
    assert_eq!(placed(Fit::ScaleDown, 0.5, 0.5, 400.0, 400.0), [1.0, 1.0, 150.0, 175.0], "room to spare: its own size");
    assert_eq!(placed(Fit::ScaleDown, 0.5, 0.5, 50.0, 50.0), [0.5, 0.5, 0.0, 12.5], "too big: contain");
}

#[test]
fn a_rectangles_corners_may_each_have_a_radius() {
    // A 100 by 100 square, square but for its bottom right corner (40): that corner's very
    // tip is clear, the others' filled. A second, every corner 40 but its top right, which
    // a key makes 0 after half a second: its top right tip filled then.
    let file = load(
        r##"{ "type": "Artboard", "width": 200, "height": 100, "children": [
          { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100, "radiusBR": 40 },
            { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Shape", "name": "s", "x": 150, "y": 50, "children": [ { "type": "Rectangle", "name": "r", "width": 100, "height": 100, "radius": 40 },
            { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "r", "property": "radiusTR", "children": [ { "type": "Key", "frame": 0, "value": 40, "interp": "hold" }, { "type": "Key", "frame": 5, "value": 0 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    assert_eq!((at(2, 2), at(97, 2), at(2, 97), at(97, 97)), (RED, RED, RED, CLEAR));
    assert_eq!((at(102, 2), at(197, 2), at(102, 97), at(197, 97)), (CLEAR, CLEAR, CLEAR, CLEAR));
    inst.advance(0.6);
    let at = pixels(&mut inst);
    assert_eq!((at(102, 2), at(197, 2), at(197, 97)), (CLEAR, RED, CLEAR));
    // A corner of no radius of its own is its first's where it is laid or mixed too: a direct
    // state keying it to 0 at half its weight makes it 20 (from 40, the design), still round
    // at its tip; and a fade into one that keys it to 0 starts from 40.
    let laid = r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "name": "q", "width": 100, "height": 100, "radius": 40 },
            { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Animation", "name": "sq", "duration": 60, "children": [
            { "type": "Track", "target": "q", "property": "radiusTR", "children": [ { "type": "Key", "frame": 0, "value": 0 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "d" } ] },
            { "type": "State", "name": "d", "kind": "direct", "children": [ { "type": "BlendAnimation", "animation": "sq", "value": 0.5 } ] } ] } ] } ] }"##;
    let mut inst = play(&load(laid));
    inst.advance(0.1);
    let at = pixels(&mut inst);
    assert_eq!((at(97, 2), at(80, 2)), (CLEAR, RED));
    let faded = laid
        .replace(r#"{ "type": "Transition", "to": "d" }"#, r#"{ "type": "Transition", "to": "calm" }"#)
        .replace(
            r#"{ "type": "State", "name": "d", "kind": "direct", "children": [ { "type": "BlendAnimation", "animation": "sq", "value": 0.5 } ] }"#,
            r#"{ "type": "State", "name": "calm", "children": [ { "type": "Transition", "to": "d", "blend": 1 } ] }, { "type": "State", "name": "d", "animation": "sq" }"#,
        );
    let mut inst = play(&load(&faded));
    inst.advance(0.5);
    let at = pixels(&mut inst);
    assert_eq!(at(97, 2), CLEAR, "half way from 40 to 0 is 20: round");
    // (A blend that keys it in its second animation alone mixes it over 40, the first's, as it
    // is laid; and a Bind back reads it as 40.)
    let blended = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "tr", "valueType": "number" },
            { "type": "Property", "name": "w", "valueType": "number", "value": 0.5 } ] },
          { "type": "Shape", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "name": "q", "width": 100, "height": 100, "radius": 40,
              "children": [ { "type": "Bind", "source": "tr", "property": "radiusTR", "direction": "toSource" } ] },
            { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "Animation", "name": "none", "duration": 60 },
          { "type": "Animation", "name": "sq", "duration": 60, "children": [
            { "type": "Track", "target": "q", "property": "radiusTR", "children": [ { "type": "Key", "frame": 0, "value": 0 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "b" } ] },
            { "type": "State", "name": "b", "kind": "blend", "input": "w", "children": [
              { "type": "BlendAnimation", "animation": "none", "value": 0 }, { "type": "BlendAnimation", "animation": "sq", "value": 1 } ] } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&blended, 0).unwrap();
    assert_eq!(inst.number("tr"), Some(0.0));
    inst.autoplay();
    inst.advance(0.0);
    let at = pixels(&mut inst);
    assert_eq!((at(97, 2), inst.number("tr")), (CLEAR, Some(20.0)), "over 40, at half: 20");
    let unkeyed = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "tr", "valueType": "number" } ] },
          { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 100, "radius": 40,
            "children": [ { "type": "Bind", "source": "tr", "property": "radiusTR", "direction": "toSource" } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&unkeyed, 0).unwrap();
    inst.advance(0.1);
    assert_eq!(inst.number("tr"), Some(40.0), "unset, it is the first's");
}

#[test]
fn a_trimmed_fill_fills_what_is_left_of_its_path() {
    // A square from its top left, round by the right: trimmed to its first half (its end
    // before its start, as Rive's may be) what is left, closed, is the upper right
    // triangle (Rive's). Two squares synced: each trimmed so. Untrimmed, the square whole.
    // Two squares one after another trimmed to a quarter of both: the first one's half.
    let file = load(
        r##"{ "type": "Artboard", "width": 300, "height": 200, "children": [
          { "type": "Shape", "y": 100, "children": [ { "type": "Path", "d": "M0 0 L100 0 L100 100 L0 100 Z M200 0 L300 0 L300 100 L200 100 Z" },
            { "type": "Fill", "color": "#ff0000", "trimEnd": 0.25 } ] },
          { "type": "Shape", "children": [ { "type": "Path", "d": "M0 0 L100 0 L100 100 L0 100 Z" },
            { "type": "Fill", "color": "#ff0000", "trimStart": 0.5, "trimEnd": 0 } ] },
          { "type": "Shape", "x": 100, "children": [ { "type": "Path", "d": "M0 0 L50 0 L50 50 L0 50 Z M50 50 L100 50 L100 100 L50 100 Z" },
            { "type": "Fill", "color": "#00ff00", "trimEnd": 0.5, "trimMode": "synced" } ] },
          { "type": "Shape", "x": 200, "children": [ { "type": "Path", "d": "M0 0 L100 0 L100 100 L0 100 Z" }, { "type": "Fill", "color": "#0000ff" } ] } ] }"##,
    );
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    assert_eq!((at(80, 20), at(20, 80)), (RED, CLEAR));
    assert_eq!((at(140, 10), at(110, 40), at(190, 60), at(160, 90)), ([0, 255, 0, 255], CLEAR, [0, 255, 0, 255], CLEAR));
    assert_eq!((at(220, 80), at(280, 20)), ([0, 0, 255, 255], [0, 0, 255, 255]));
    assert_eq!((at(80, 120), at(20, 180), at(280, 120)), (RED, CLEAR, CLEAR));
}

#[test]
fn synced_trim_feather_offset_and_inner_feather() {
    // Two horizontal lines in one shape, the stroke trimmed to its first half.
    let lines = |mode: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 40, "height": 20, "children": [
              {{ "type": "Shape", "children": [
                {{ "type": "Path", "d": "M0 5 L40 5 M0 15 L40 15" }},
                {{ "type": "Stroke", "color": "#ff0000", "thickness": 4, "trimEnd": 0.5, "trimMode": "{mode}" }} ] }} ] }}"##
        ));
        let at = pixels(&mut play(&file));
        [at(10, 5), at(30, 5), at(10, 15), at(30, 15)]
    };
    assert_eq!(lines("sequential"), [RED, RED, CLEAR, CLEAR], "half of the whole: all of the first line");
    assert_eq!(lines("synced"), [RED, CLEAR, RED, CLEAR], "half of each line");

    // A fill moved by its feather offset is a drop shadow; an inner feather stays inside.
    let square = |paint: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 40, "height": 40, "children": [
              {{ "type": "Shape", "x": 20, "y": 20, "scaleX": 2, "children": [
                {{ "type": "Rectangle", "width": 8, "height": 16 }}, {{ "type": "Fill", "color": "#ff0000", {paint} }} ] }} ] }}"##
        ));
        pixels(&mut play(&file))
    };
    let at = square(r#""featherX": 4"#); // the shape is twice as wide, and so is the offset
    assert_eq!((at(14, 20), at(22, 20), at(34, 20), at(37, 20)), (CLEAR, RED, RED, CLEAR));
    // The paint travels with it: a gradient that is blue on the shape's left edge is blue on the shadow's.
    let at = square(
        r##""featherX": 4, "children": [ { "type": "LinearGradient", "x0": -4, "x1": 4, "children": [
            { "type": "GradientStop", "position": 0, "color": "#0000ff" }, { "type": "GradientStop", "position": 1, "color": "#ff0000" } ] } ]"##,
    );
    assert!(at(21, 20)[2] > 230 && at(34, 20)[0] > 230, "{:?} {:?}", at(21, 20), at(34, 20));
    let at = square(r#""feather": 3, "featherInner": true"#);
    assert!(at(10, 20) == CLEAR && at(20, 20)[3] < 16, "nothing outside the outline, next to nothing in the middle: {:?}", at(20, 20));
    assert!(at(12, 20)[3] > 90 && at(27, 20)[3] > 90 && at(20, 12)[3] > 90, "strongest just inside each edge");
    let at = square(r#""feather": 3, "featherInner": true, "featherX": 2"#);
    assert!(at(12, 20)[3] > 200 && at(27, 20)[3] < 30, "leaning on the left edge: {:?} {:?}", at(12, 20), at(27, 20));
}

#[test]
fn constraints_are_worked_out_after_what_they_follow() {
    let scene = |children: &str| play(&load(&format!(r#"{{ "type": "Artboard", "width": 300, "height": 200, "children": [ {children} ] }}"#)));
    let at = |inst: &Instance, name: &str| {
        let m = inst.world_matrix(object(inst.file(), name)).unwrap();
        ((m.tx * 10.0).round() / 10.0, (m.ty * 10.0).round() / 10.0)
    };
    let turn = |inst: &Instance, name: &str| {
        let m = inst.world_matrix(object(inst.file(), name)).unwrap();
        (m.b.atan2(m.a).to_degrees() * 10.0).round() / 10.0
    };
    // A Node named `name` at `x` that follows `target`; `more` is the rest of its Constraint.
    let follower = |name: &str, x: f32, target: &str, more: &str| {
        format!(
            r#"{{ "type": "Node", "name": "{name}", "x": {x}, "children": [ {{ "type": "Constraint", "constrain": "translation", "target": "{target}" {more} }} ] }}"#
        )
    };

    // `a` follows `b`, which follows `c`, and the document has them the other way round:
    // `a` is where `c` is, not where `b` would be without its Constraint.
    let chain = scene(&format!(r#"{}, {}, {{ "type": "Node", "name": "c", "x": 100, "y": 40 }}"#, follower("a", 0.0, "b", ""), follower("b", 10.0, "c", "")));
    assert_eq!((at(&chain, "a"), at(&chain, "b")), ((100., 40.), (100., 40.)));
    // What is followed is in a group that a Constraint of its own moves, further on in
    // the document: it is read where the group has brought it.
    let grouped = scene(&format!(
        r#"{}, {{ "type": "Node", "name": "c", "x": 100 }},
          {{ "type": "Node", "name": "group", "children": [ {{ "type": "Constraint", "constrain": "translation", "target": "c" }}, {{ "type": "Node", "name": "kid", "x": 10 }} ] }}"#,
        follower("a", 0.0, "kid", "")
    ));
    assert_eq!((at(&grouped, "a"), at(&grouped, "kid")), ((110., 0.), (110., 0.)));
    // Read within its parent, such a one is where its own Constraint has put it there
    // (50 along), not where its own `x` says (10).
    let inside = scene(&format!(
        r#"{}, {{ "type": "Node", "name": "c", "x": 50 }}, {{ "type": "Node", "name": "group", "children": [ {} ] }}"#,
        follower("a", 0.0, "kid", r#", "sourceSpace": "local""#),
        follower("kid", 10.0, "c", "")
    ));
    assert_eq!(at(&inside, "a"), (50., 0.));

    // Two that follow each other: the ring is cut at the one that is asked for first,
    // here the one the document has first. That one is read as it is without its
    // Constraint (at 5), and then follows what followed it. Three in a ring, and one that follows itself, are
    // no more trouble.
    let ring = scene(&format!("{}, {}", follower("a", 5.0, "b", ""), follower("b", 20.0, "a", "")));
    assert_eq!((at(&ring, "a"), at(&ring, "b")), ((5., 0.), (5., 0.)));
    let three = scene(&format!("{}, {}, {}", follower("a", 5.0, "b", ""), follower("b", 20.0, "c", ""), follower("c", 40.0, "a", "")));
    assert_eq!((at(&three, "a"), at(&three, "b"), at(&three, "c")), ((5., 0.), (5., 0.), (5., 0.)));
    assert_eq!(at(&scene(&follower("a", 5.0, "a", "")), "a"), (5., 0.));
    // One that follows what is inside it goes to where that was, and takes it along:
    // what is inside is still where its parent has it.
    let own = scene(
        r#"{ "type": "Node", "name": "outer", "children": [ { "type": "Constraint", "constrain": "translation", "target": "inner" },
            { "type": "Node", "name": "inner", "x": 10, "children": [ { "type": "Constraint", "constrain": "translation", "target": "c" } ] } ] },
          { "type": "Node", "name": "c", "x": 100 }"#,
    );
    assert_eq!((at(&own, "outer"), at(&own, "inner")), ((10., 0.), (100., 0.)));
    let held = scene(
        r#"{ "type": "Node", "name": "outer", "children": [ { "type": "Constraint", "constrain": "translation", "target": "inner" },
            { "type": "Node", "name": "inner", "x": 10 } ] }"#,
    );
    assert_eq!((at(&held, "outer"), at(&held, "inner")), ((10., 0.), (20., 0.)));

    // A bone that an `ik` Constraint turns is read once the chain is solved: `aim`, which
    // the document has first, turns with `upper`. And so is what such a bone carries:
    // `near` is where `badge` ends up, 20 along `upper` as it is turned, not as it was.
    let arm = |first: &str| {
        scene(&format!(
            r#"{first},
              {{ "type": "Bone", "name": "upper", "x": 50, "y": 100, "length": 40, "children": [
                {{ "type": "Bone", "name": "lower", "length": 40, "children": [ {{ "type": "Constraint", "constrain": "ik", "target": "goal" }} ] }},
                {{ "type": "Node", "name": "badge", "x": 20 }} ] }},
              {{ "type": "Node", "name": "goal", "x": 90, "y": 60 }}"#
        ))
    };
    let aimed = arm(r#"{ "type": "Node", "name": "aim", "children": [ { "type": "Constraint", "constrain": "rotation", "target": "upper" } ] }"#);
    assert!(turn(&aimed, "upper").abs() > 5.0, "the chain is bent to its goal: {}", turn(&aimed, "upper"));
    assert_eq!(turn(&aimed, "aim"), turn(&aimed, "upper"));
    let carried = arm(&follower("near", 0.0, "badge", ""));
    let upper = carried.world_matrix(object(carried.file(), "upper")).unwrap();
    let along = (((upper.tx + upper.a * 20.0) * 10.0).round() / 10.0, ((upper.ty + upper.b * 20.0) * 10.0).round() / 10.0);
    assert_eq!((at(&carried, "badge"), at(&carried, "near")), (along, along));
    // (Only an `ik` Constraint makes a chain: a bone that follows what its parent bone
    // carries reads it where the parent's own Constraint has brought it.)
    let plain = scene(
        r#"{ "type": "Node", "name": "c", "x": 100 },
          { "type": "Bone", "name": "upper", "length": 40, "children": [ { "type": "Node", "name": "badge", "x": 30 },
            { "type": "Constraint", "constrain": "translation", "target": "c" },
            { "type": "Bone", "name": "lower", "length": 40, "children": [ { "type": "Constraint", "constrain": "translation", "target": "badge" } ] } ] }"#,
    );
    assert_eq!((at(&plain, "badge"), at(&plain, "lower")), ((130., 0.), (130., 0.)));
    // `by` along a bone, on the artboard.
    let far = |inst: &Instance, bone: &str, by: f32| {
        let m = inst.world_matrix(object(inst.file(), bone)).unwrap();
        (((m.tx + m.a * by) * 10.0).round() / 10.0, ((m.ty + m.b * by) * 10.0).round() / 10.0)
    };
    // An `ik` chain goes on top of the other Constraints of its bones, as Rive's: `upper` is
    // moved to `base` and copies `held`'s turn, and the chain still reaches `goal`.
    let atop = scene(
        r#"{ "type": "Node", "name": "held", "rotation": 90 },
          { "type": "Node", "name": "base", "x": 50, "y": 100 },
          { "type": "Bone", "name": "upper", "length": 40, "children": [
            { "type": "Constraint", "constrain": "translation", "target": "base" },
            { "type": "Constraint", "constrain": "rotation", "target": "held" },
            { "type": "Bone", "name": "lower", "length": 40, "children": [ { "type": "Constraint", "constrain": "ik", "target": "goal" } ] } ] },
          { "type": "Node", "name": "goal", "x": 90, "y": 60 }"#,
    );
    assert_eq!((at(&atop, "upper"), far(&atop, "lower", 40.0)), ((50.0, 100.0), (90.0, 60.0)));
    // A bone that is one chain's tip and further up in another: a Constraint after its own `ik`
    // wins its turn, as Rive's, and the other chain's goes on top. Here `upper` aims up at
    // `high`, then copies `held`'s 90; `lower`'s chain, of almost no strength, leaves it so.
    let over = scene(
        r#"{ "type": "Node", "name": "held", "rotation": 90 },
          { "type": "Node", "name": "high", "x": 50 },
          { "type": "Bone", "name": "upper", "x": 50, "y": 100, "length": 40, "children": [
            { "type": "Constraint", "constrain": "ik", "bones": 1, "target": "high" },
            { "type": "Constraint", "constrain": "rotation", "target": "held" },
            { "type": "Bone", "name": "lower", "length": 40, "children": [
              { "type": "Constraint", "constrain": "ik", "target": "goal", "strength": 0.001 } ] } ] },
          { "type": "Node", "name": "goal", "x": 150, "y": 100 }"#,
    );
    assert_eq!(turn(&over, "upper").round(), 90.0);
    // Two chains that turn one bone go in the order of the document, and the bone
    // carries both arms wherever it ends up: each starts at its far end, and the arm
    // the document has last is the one that reaches its hand.
    let arms = |first: &str, body: &str, on_left: &str, on_right: &str| {
        scene(&format!(
            r#"{first} {{ "type": "Bone", "name": "torso", "x": 100, "y": 100, "length": 40, "children": [ {body}
                {{ "type": "Bone", "name": "armL", "length": 30, "children": [ {{ "type": "Constraint", "constrain": "ik", "target": "handL" }} {on_left} ] }},
                {{ "type": "Bone", "name": "armR", "length": 30, "children": [ {{ "type": "Constraint", "constrain": "ik", "target": "handR" }} {on_right} ] }} ] }},
              {{ "type": "Node", "name": "handL", "x": 120, "y": 150 }}, {{ "type": "Node", "name": "handR", "x": 150, "y": 60 }}, {{ "type": "Node", "name": "mark", "x": 20, "y": 180 }}"#
        ))
    };
    // (Whatever else is about: something the torso carries, written first; something
    // that turns with the torso, before it in the document; a second Constraint of the
    // same kind on the later arm, which does nothing.)
    let idle = r#", { "type": "Constraint", "constrain": "ik", "target": "handR", "strength": 0 }"#;
    let turning = r#"{ "type": "Node", "name": "dial", "children": [ { "type": "Constraint", "constrain": "rotation", "target": "torso" } ] },"#;
    let body = r#"{ "type": "Node", "name": "body" },"#;
    for (first, body, on_right) in [("", "", ""), ("", body, ""), (turning, "", ""), ("", body, idle)] {
        let arms = arms(first, body, "", on_right);
        assert_eq!((at(&arms, "armL"), at(&arms, "armR")), (far(&arms, "torso", 40.0), far(&arms, "torso", 40.0)), "{first} {body}");
        assert_eq!(far(&arms, "armR", 30.0), (150., 60.), "{first} {body}");
    }
    // A bone with a chain of its own that aims at such an arm, or stands on it, waits
    // for both arms: the second moves the first once more.
    let points_at = |inst: &Instance, bone: &str, goal: &str| {
        let ((x, y), (gx, gy)) = (at(inst, bone), at(inst, goal));
        let reached = far(inst, bone, (gx - x).hypot(gy - y));
        (reached.0 - gx).abs() < 0.11 && (reached.1 - gy).abs() < 0.11
    };
    let aimed = arms(
        r#"{ "type": "Bone", "name": "probe", "x": 10, "y": 10, "length": 30, "children": [ { "type": "Constraint", "constrain": "ik", "bones": 1, "target": "armL" } ] },"#,
        "",
        "",
        "",
    );
    assert!(points_at(&aimed, "probe", "armL"), "{:?} {:?}", far(&aimed, "probe", 30.0), at(&aimed, "armL"));
    let spurred = arms(
        "",
        "",
        r#", { "type": "Bone", "name": "spur", "x": -10, "length": 30, "children": [ { "type": "Constraint", "constrain": "ik", "bones": 1, "target": "mark" } ] }"#,
        "",
    );
    assert!(points_at(&spurred, "spur", "mark"), "{:?}", far(&spurred, "spur", 30.0));
    // A bone that has a chain of its own to solve waits for the chain that moves where
    // it starts or what it aims at: `spur`, on `shoulder`, and `probe`, which the
    // document has first and which aims at `elbow`, each point at their goals once the
    // arm of three is bent to its own.
    let limbs = |first: &str| {
        scene(&format!(
            r#"{first} {{ "type": "Bone", "name": "shoulder", "x": 50, "y": 100, "length": 40, "children": [
                {{ "type": "Bone", "name": "spur", "x": -20, "length": 30, "children": [ {{ "type": "Constraint", "constrain": "ik", "bones": 1, "target": "mark" }} ] }},
                {{ "type": "Bone", "name": "elbow", "length": 40, "children": [
                  {{ "type": "Bone", "name": "wrist", "length": 20, "children": [ {{ "type": "Constraint", "constrain": "ik", "bones": 3, "target": "goal" }} ] }} ] }} ] }},
              {{ "type": "Node", "name": "goal", "x": 120, "y": 60 }}, {{ "type": "Node", "name": "mark", "x": 20, "y": 180 }}"#
        ))
    };
    let probe = r#"{ "type": "Bone", "name": "probe", "x": 10, "y": 10, "length": 30, "children": [ { "type": "Constraint", "constrain": "ik", "bones": 1, "target": "elbow" } ] },"#;
    let (alone, probed) = (limbs(""), limbs(probe));
    assert!(turn(&alone, "shoulder").abs() > 5.0 && far(&alone, "wrist", 20.0) == (120., 60.), "{}", turn(&alone, "shoulder"));
    assert!(points_at(&alone, "spur", "mark"), "{:?}", at(&alone, "spur"));
    assert!(points_at(&probed, "spur", "mark") && points_at(&probed, "probe", "elbow"), "{:?} {:?}", at(&probed, "spur"), at(&probed, "elbow"));
    // What a chain carries is carried also where it was placed before the chain was
    // solved: here the goal follows `badge` a little, so `badge` is placed first.
    let ringed = scene(
        r#"{ "type": "Bone", "name": "upper", "x": 50, "y": 100, "length": 40, "children": [
            { "type": "Bone", "name": "lower", "length": 40, "children": [ { "type": "Constraint", "constrain": "ik", "target": "goal" } ] },
            { "type": "Node", "name": "badge", "x": 20 } ] },
          { "type": "Node", "name": "goal", "x": 90, "y": 60, "children": [ { "type": "Constraint", "constrain": "translation", "target": "badge", "strength": 0.2 } ] }"#,
    );
    assert!(turn(&ringed, "upper").abs() > 5.0 && at(&ringed, "badge") == far(&ringed, "upper", 20.0), "{:?}", at(&ringed, "badge"));
    // What only follows is not moved again once a chain is solved for it: a hand
    // reaches its goal also where the goal is one of two that follow each other.
    let goals = scene(
        r#"{ "type": "Bone", "name": "upper", "x": 50, "y": 100, "length": 40, "children": [
            { "type": "Bone", "name": "lower", "length": 40, "children": [ { "type": "Constraint", "constrain": "ik", "target": "a" } ] } ] },
          { "type": "Node", "name": "a", "x": 90, "y": 60, "children": [ { "type": "Constraint", "constrain": "translation", "target": "b", "strength": 0.5 } ] },
          { "type": "Node", "name": "b", "x": 130, "y": 100, "children": [ { "type": "Constraint", "constrain": "translation", "target": "a", "strength": 0.5 } ] }"#,
    );
    assert_eq!((far(&goals, "lower", 40.0), at(&goals, "a")), ((100., 70.), (100., 70.)));
    // An outline that bones bend is read once they are posed: `rider`, at the end of
    // a rope that `arm` holds, is where the arm's goal is, also when something before
    // them all follows it (`first`), and when the rope itself is moved (`moved`: its
    // Path is placed again before it is read).
    let rope = |first: &str, moved: &str| {
        scene(&format!(
            r#"{first} {{ "type": "Node", "name": "anchor", "x": 100, "y": 30 }},
              {{ "type": "Bone", "name": "arm", "x": 50, "y": 100, "length": 80, "children": [ {{ "type": "Constraint", "constrain": "ik", "bones": 1, "target": "goal" }} ] }},
              {{ "type": "Shape", "name": "rope", "children": [ {moved} {{ "type": "Path", "d": "M 50 100 L 130 100", "children": [ {{ "type": "Skin", "target": "arm" }} ] }} ] }},
              {{ "type": "Node", "name": "rider", "children": [ {{ "type": "Constraint", "constrain": "followPath", "target": "rope", "position": 1 }} ] }},
              {{ "type": "Node", "name": "goal", "x": 50, "y": 20 }}"#
        ))
    };
    let f = format!("{},", follower("f", 0.0, "rider", ""));
    let moved = r#"{ "type": "Constraint", "constrain": "translation", "target": "anchor" },"#;
    for (first, moved) in [("", ""), (f.as_str(), ""), ("", moved), (f.as_str(), moved)] {
        assert_eq!(at(&rope(first, moved), "rider"), (50., 20.), "{first} {moved}");
    }
    assert_eq!(at(&rope(&f, moved), "f"), (50., 20.));
    // A ring is cut at the one that is asked for first: with `f` before them following
    // `b`, that is `b`, and `a` reads it as it is without its Constraint (at 20).
    let entered = scene(&format!("{}, {}, {}", follower("f", 0.0, "b", ""), follower("a", 5.0, "b", ""), follower("b", 20.0, "a", "")));
    assert_eq!((at(&entered, "f"), at(&entered, "a"), at(&entered, "b")), ((20., 0.), (20., 0.), (20., 0.)));
    // One of a ring that is read within its parent before it is placed is where its own
    // values put it there: `thumb`, 10 along in a `panel` that has gone 100 to the right.
    let local = scene(
        r#"{ "type": "Node", "name": "anchor", "x": 100 },
          { "type": "Node", "name": "panel", "children": [ { "type": "Constraint", "constrain": "translation", "target": "anchor" },
            { "type": "Node", "name": "thumb", "x": 10, "children": [ { "type": "Constraint", "constrain": "translation", "target": "knob", "strength": 0 } ] },
            { "type": "Node", "name": "knob", "children": [ { "type": "Constraint", "constrain": "translation", "target": "thumb", "sourceSpace": "local", "destSpace": "local" } ] } ] }"#,
    );
    assert_eq!((at(&local, "thumb"), at(&local, "knob")), ((110., 0.), (110., 0.)));
}

#[test]
fn a_constraint_reads_and_puts_in_a_space() {
    // `leader` is in `frame`, which is at (100, 50), turned a quarter and half as large again. Its
    // own place there is (10, 0), turned 20 and twice the size: on the artboard that is (100, 65),
    // turned 110, three times the size. `follower` is in `box`, at (200, 100) and as `boxed` says.
    let source = |boxed: &str, own: &str, constraint: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 400, "height": 300, "children": [
              {{ "type": "Node", "name": "frame", "x": 100, "y": 50, "rotation": 90, "scaleX": 1.5, "scaleY": 1.5, "children": [
                {{ "type": "Shape", "name": "leader", "x": 10, "rotation": 20, "scaleX": 2, "scaleY": 2, "children": [ {{ "type": "Rectangle", "width": 40, "height": 20 }} ] }} ] }},
              {{ "type": "Node", "name": "box", "x": 200, "y": 100, {boxed} "children": [
                {{ "type": "Node", "name": "follower", {own} "children": [ {{ "type": "Constraint", "target": "leader", {constraint} }} ] }} ] }} ] }}"##
        )
    };
    let scene = |boxed: &str, own: &str, constraint: &str| play(&load(&source(boxed, own, constraint)));
    let world = |inst: &Instance, name: &str| inst.world_matrix(object(inst.file(), name)).unwrap();
    let tenth = |v: f32| (v * 10.0).round() / 10.0;
    let place = |boxed: &str, own: &str, constraint: &str| {
        let m = world(&scene(boxed, own, &format!(r#""constrain": "translation", {constraint}"#)), "follower");
        (tenth(m.tx), tenth(m.ty))
    };
    let turn = |boxed: &str, constraint: &str| {
        let m = world(&scene(boxed, "", &format!(r#""constrain": "rotation", {constraint}"#)), "follower");
        tenth(m.b.atan2(m.a).to_degrees())
    };
    let size = |boxed: &str, constraint: &str| {
        let m = world(&scene(boxed, "", &format!(r#""constrain": "scale", {constraint}"#)), "follower");
        tenth(m.a.hypot(m.b))
    };
    let (twice, turned) = (r#""scaleX": 2, "scaleY": 2,"#, r#""rotation": 30,"#);
    let (inward, from_inside, limits_inside) = (r#""destSpace": "local""#, r#""sourceSpace": "local""#, r#""minMaxSpace": "local""#);

    // Where the target is read: on the artboard, or its own place in its parent. Where the copy
    // is put: on the artboard, or in the follower's parent (twice as large here: twice as far).
    assert_eq!((place("", "", r#""strength": 1"#), place("", "", from_inside)), ((100., 65.), (10., 0.)));
    assert_eq!((place(twice, "", inward), place(twice, "", &format!("{inward}, {from_inside}"))), ((400., 230.), (220., 100.)));
    assert_eq!((turn("", r#""strength": 1"#), turn("", from_inside)), (110., 20.));
    assert_eq!((turn(turned, inward), turn(turned, &format!("{inward}, {from_inside}"))), (140., 50.));
    assert_eq!((size("", r#""strength": 1"#), size("", from_inside), size(twice, inward)), (3., 2., 6.));
    // An `offset` put in the parent is along the parent's axes: 5 to the right of the copy in a
    // box turned a quarter is 5 down on the artboard. Put on the artboard it is 5 to the right.
    let quarter = r#""rotation": 90,"#;
    let beside = |more: &str| place(quarter, r#""x": 5,"#, &format!(r#""offset": true, {from_inside}{more}"#));
    assert_eq!((beside(r#", "destSpace": "local""#), beside("")), ((200., 115.), (15., 0.)));

    // Where the limits are measured, when that is not where the copy is put. In the box (twice
    // as large, at (200, 100)) the leader's place is (-50, -17.5): kept to 10 either way there
    // is (-10, -10), which is (180, 80) on the artboard. Measured on the artboard it is (10, 10).
    let kept = r#""min": -10, "max": 10"#;
    assert_eq!((place(twice, "", &format!("{kept}, {limits_inside}")), place(twice, "", kept)), ((180., 80.), (10., 10.)));
    // (Only the axis that is copied is kept in: the other is the follower's own, 7 down in the box.)
    assert_eq!(place(twice, r#""y": 7,"#, &format!(r#"{kept}, {limits_inside}, "axis": "x""#)), (180., 114.));
    // And the other way: put in the box at (100, 65), which is (400, 230) on the artboard, where it may be 300 at most.
    assert_eq!(place(twice, "", &format!(r#"{inward}, "max": 300"#)), (300., 230.));
    // A turn: 110 on the artboard is 80 in a box turned 30; no more than 45 there is 75 on the
    // artboard. Put in the box as 110, it is 140 on the artboard, where it may be 120 at most.
    assert_eq!((turn(turned, &format!(r#""max": 45, {limits_inside}"#)), turn(turned, &format!(r#"{inward}, "max": 120"#))), (75., 120.));
    // A size: 3 on the artboard is 1.5 in a box twice as large; no more than 1 there is 2 on the
    // artboard. Put in the box as 3, it is 6 on the artboard, where it may be 4 at most.
    assert_eq!((size(twice, &format!(r#""max": 1, {limits_inside}"#)), size(twice, &format!(r#"{inward}, "max": 4"#))), (2., 4.));

    // `transform` puts the follower at the leader's own place, or with `originX` / `originY` at
    // that point of its box (40 by 20 about its place): a corner, the middle of its right
    // edge. The turn and the size are the leader's either way.
    // (`path` is a leader whose box is not about its place, but from it to (40, 20): with neither
    // given the follower is at its place still, and with one given the other is the middle.)
    let (rect, path) = (r#"{ "type": "Rectangle", "width": 40, "height": 20 }"#, r#"{ "type": "Path", "d": "M0 0 L40 0 L40 20 L0 20 Z" }"#);
    let onto = |outline: &str, constraint: &str, point: (f32, f32)| {
        let inst = play(&load(&source("", "", &format!(r#""constrain": "transform", {constraint}"#)).replace(rect, outline)));
        let (m, want) = (world(&inst, "follower"), world(&inst, "leader").apply(zuri_core::geom::pt(point.0, point.1)));
        ((tenth(m.tx), tenth(m.ty), tenth(m.b.atan2(m.a).to_degrees()), tenth(m.a.hypot(m.b))), (tenth(want.x), tenth(want.y), 110., 3.))
    };
    for (outline, constraint, point) in [
        (rect, r#""originX": 0, "originY": 0"#, (-20., -10.)),
        (rect, r#""originX": 1"#, (20., 0.)),
        (rect, r#""originY": 1"#, (0., 10.)),
        (path, r#""strength": 1"#, (0., 0.)),
        (path, r#""originX": 1"#, (40., 10.)),
    ] {
        let (is, want) = onto(outline, constraint, point);
        assert_eq!(is, want, "{constraint}");
    }
    assert_eq!(onto(rect, r#""strength": 1"#, (0., 0.)).0, (100., 65., 110., 3.));

    // Which of the two it is, is what the document says: an animation of an origin that the
    // document does not give moves nothing, and one of an origin that it gives is followed.
    let keyed = |given: &str| {
        let animated = source("", "", &format!(r#""constrain": "transform", "name": "pin"{given}"#)).replace(rect, path).replacen(
            r#"{ "type": "Node", "name": "frame""#,
            r#"{ "type": "Animation", "name": "slide", "duration": 60, "children": [ { "type": "Track", "target": "pin", "property": "originX", "children": [ { "type": "Key", "frame": 0, "value": 1 } ] } ] }, { "type": "Node", "name": "frame""#,
            1,
        );
        let mut inst = play(&load(&animated));
        inst.advance(0.1);
        let (m, leader) = (world(&inst, "follower"), world(&inst, "leader"));
        let (corner, edge) = (leader.apply(zuri_core::geom::pt(0., 0.)), leader.apply(zuri_core::geom::pt(40., 10.)));
        ((tenth(m.tx), tenth(m.ty)), (tenth(corner.x), tenth(corner.y)), (tenth(edge.x), tenth(edge.y)))
    };
    let (not_given, given) = (keyed(""), keyed(r#", "originX": 0"#));
    assert!(not_given.0 == not_given.1 && given.0 == given.2 && given.1 != given.2, "{not_given:?} {given:?}");

    // Under a parent that is a mirror image a turn is the other way round: 110 on the artboard
    // is -110 in a box flipped across, where no less than -45 is 45 on the artboard.
    // (Read as the runtime reads a turn off a mirror image: `parts`.)
    let flipped = |constraint: &str| tenth(world(&scene(r#""scaleX": -1,"#, "", &format!(r#""constrain": "rotation", {constraint}"#)), "follower").parts().0);
    assert_eq!((flipped(r#""strength": 1"#), flipped(&format!(r#""min": -45, {limits_inside}"#))), (110., 45.));
    // Under one that is twice as wide and no taller, a follower turned a quarter in it has its
    // own width along the box's height: put there 3 wide, it is 3 wide on the artboard, which 4
    // at most leaves alone (and its height, 6 there, comes to 4).
    let wide = world(&scene(r#""scaleX": 2,"#, r#""rotation": 90,"#, &format!(r#""constrain": "scale", {inward}, "max": 4"#)), "follower");
    assert_eq!((tenth(wide.a.hypot(wide.b)), tenth(wide.c.hypot(wide.d))), (3., 4.));
    // With one axis copied, the limits are on that axis of the space they are measured in: in
    // a box turned a quarter, its x is down the artboard. Copied to x 100 the follower is at
    // (0, 100) in the box; no less than 20 along the box's x is (20, 100) there, (100, 120) on the artboard.
    assert_eq!(place(quarter, "", &format!(r#""axis": "x", "min": 20, "max": 30, {limits_inside}"#)), (100., 120.));

    // A target that comes later in the document is placed first all the same: in a parent that
    // a Constraint of its own has moved (100 to the right, here), it is read where it is in
    // that parent. (One that cannot be placed first, in a ring: `constraints_are_worked_out...`.)
    let later = play(&load(
        r#"{ "type": "Artboard", "width": 300, "height": 100, "children": [
          { "type": "Node", "name": "anchor", "x": 100 },
          { "type": "Node", "name": "panel", "children": [ { "type": "Constraint", "constrain": "translation", "target": "anchor" },
            { "type": "Node", "name": "thumb", "children": [ { "type": "Constraint", "constrain": "translation", "target": "knob", "sourceSpace": "local", "destSpace": "local" } ] },
            { "type": "Node", "name": "knob", "x": 10 } ] },
          { "type": "Node", "name": "after", "children": [ { "type": "Constraint", "constrain": "translation", "target": "panel", "sourceSpace": "local" } ] } ] }"#,
    ));
    assert_eq!((world(&later, "thumb").tx, world(&later, "knob").tx), (110., 110.));
    // (One that comes earlier is read where it is by now: `panel`'s own x is 0, and it is at 100.)
    assert_eq!(world(&later, "after").tx, 100.);
    // A Bone in a Bone starts at its parent's far end, also where a copy is put in its parent:
    // `lower`, put at the place `mark` has in its own parent (5 along), starts 5 past the end of `upper`.
    let boned = play(&load(
        r#"{ "type": "Artboard", "width": 300, "height": 100, "children": [
          { "type": "Node", "name": "mark", "x": 5 },
          { "type": "Bone", "name": "upper", "x": 10, "y": 50, "length": 30, "children": [
            { "type": "Bone", "name": "lower", "length": 20, "children": [
              { "type": "Constraint", "constrain": "translation", "target": "mark", "sourceSpace": "local", "destSpace": "local" } ] } ] } ] }"#,
    ));
    assert_eq!((world(&boned, "lower").tx, world(&boned, "lower").ty), (45., 50.));

    // A space is for a copy: a `distance` is kept on the artboard whatever is said of spaces.
    let apart = |more: &str| {
        let m = world(&scene(twice, "", &format!(r#""constrain": "distance", "distance": 10{more}"#)), "follower");
        (tenth(m.tx), tenth(m.ty))
    };
    assert_eq!(apart(r#", "destSpace": "local", "sourceSpace": "local", "minMaxSpace": "local""#), apart(""));
}

#[test]
fn constraints_copy_at_a_rate_and_keep_an_offset() {
    // `leader` is at (60, 20), turned 350 degrees (-10 the short way) and scaled 2 by 3.
    let follower = |own: &str, constraint: &str| {
        let inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 120, "height": 120, "children": [
              {{ "type": "Node", "name": "follower", {own} "children": [ {{ "type": "Constraint", "target": "leader", {constraint} }} ] }},
              {{ "type": "Node", "name": "leader", "x": 60, "y": 20, "rotation": 350, "scaleX": 2, "scaleY": 3 }} ] }}"##
        )));
        inst.world_matrix(object(inst.file(), "follower")).unwrap()
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let place = |own: &str, constraint: &str| {
        let m = follower(own, &format!(r#""constrain": "translation", {constraint}"#));
        (m.tx.round(), m.ty.round())
    };
    let turn = |own: &str, constraint: &str| {
        let m = follower(own, &format!(r#""constrain": "rotation", {constraint}"#));
        m.b.atan2(m.a).to_degrees().round()
    };
    let size = |own: &str, constraint: &str| {
        let m = follower(own, &format!(r#""constrain": "scale", {constraint}"#));
        ((m.a.hypot(m.b) * 100.0).round() / 100.0, (m.c.hypot(m.d) * 100.0).round() / 100.0)
    };
    let here = r#""x": 5, "y": 5,"#;

    // `factor`: what is copied, times it. Half the way, the other way, and still one axis at a time.
    assert_eq!(place(here, r#""factor": 0.5"#), (30., 10.));
    assert_eq!(place(here, r#""factor": -1"#), (-60., -20.));
    assert_eq!(place(here, r#""factor": 0.5, "axis": "x""#), (30., 5.));
    // A rotation is copied as the number the leader's `rotation` makes it, 350 and not the
    // -10 its matrix reads: half of it is 175 (not -5), so a follower at half the rate
    // does not snap back each time its leader passes 180.
    assert_eq!((turn("", r#""factor": 0.5"#), turn("", r#""factor": 2"#), turn("", r#""factor": -1"#)), (175., -20., 10.));
    assert_eq!(size("", r#""factor": 0.5"#), (1., 1.5));
    // `offset`: the follower's own value on top, so it sits that far from the leader (a scale is multiplied).
    assert_eq!(place(here, r#""offset": true"#), (65., 25.));
    assert_eq!(place(here, r#""offset": true, "factor": 0.5"#), (35., 15.));
    assert_eq!(turn(r#""rotation": 30,"#, r#""offset": true"#), 20.);
    assert_eq!(size(r#""scaleX": 3,"#, r#""offset": true"#), (6., 3.));
    // A follower that is flipped stays flipped the way it was: upside down times 2 by 3 is
    // 2 by -3, and flipped both ways is -2 by -3.
    let flipped = follower(r#""scaleY": -1,"#, r#""constrain": "scale", "offset": true"#);
    assert!(near(flipped.a, 2.0) && near(flipped.d, -3.0) && near(flipped.b, 0.0), "{flipped:?}");
    let turned = follower(r#""scaleX": -1, "scaleY": -1,"#, r#""constrain": "scale", "offset": true"#);
    assert!(near(turned.a, -2.0) && near(turned.d, -3.0), "{turned:?}");
    // The limits are on what comes out: twice the leader's x is 120, held at 100; half its
    // turn is 175, held at 100; and a size is limited whichever way it faces.
    assert_eq!(place(here, r#""factor": 2, "max": 100"#), (100., 40.));
    assert_eq!(turn("", r#""factor": 0.5, "max": 100"#), 100.);
    assert_eq!(size("", r#""factor": -1, "max": 1.5"#), (1.5, 1.5));
    // Without either, as before; half strength goes half way to what would be copied; and
    // a `transform` Constraint, which copies everything as it is, reads neither.
    assert_eq!(place(here, r#""strength": 1"#), (60., 20.));
    let half = follower(here, r#""constrain": "translation", "factor": 0.5, "strength": 0.5"#);
    assert!(near(half.tx, 17.5) && near(half.ty, 7.5), "{half:?}");
    let whole = follower(here, r#""constrain": "transform", "factor": 0.5, "offset": true"#);
    assert!(near(whole.tx, 60.0) && near(whole.ty, 20.0), "{whole:?}");
}

#[test]
fn constraints_make_an_object_follow_another() {
    // `leader` and `track` are fixed; `follower` carries one constraint and a red square.
    let scene = |follower: &str, constraint: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 120, "height": 120, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mix", "valueType": "number", "value": 1 }} ] }},
              {{ "type": "Node", "name": "follower", {follower} "children": [
                {{ "type": "Constraint", {constraint}, "children": [ {{ "type": "Bind", "source": "mix", "property": "strength" }} ] }},
                {{ "type": "Shape", "name": "mark", "children": [ {{ "type": "Rectangle", "width": 6, "height": 6 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }},
              {{ "type": "Node", "name": "leader", "x": 60, "y": 20, "rotation": 350, "scaleX": 2, "scaleY": 3 }},
              {{ "type": "Shape", "name": "track", "x": 10, "y": 10, "children": [ {{ "type": "Path", "d": "M0 0 L100 0 L100 100" }} ] }} ] }}"##
        ))
    };
    // Where the follower's child ends up, and the follower's rotation in degrees.
    let placed = |inst: &Instance| {
        let m = inst.world_matrix(object(inst.file(), "mark")).unwrap();
        ((m.tx * 10.0).round() / 10.0, (m.ty * 10.0).round() / 10.0, m.b.atan2(m.a).to_degrees().round())
    };
    let at = |follower: &str, constraint: &str| placed(&play(&scene(follower, constraint)));

    assert_eq!(at(r#""x": 5, "y": 5,"#, r#""constrain": "translation", "target": "leader""#), (60.0, 20.0, 0.0));
    assert_eq!(at(r#""rotation": 20,"#, r#""constrain": "rotation", "target": "leader""#), (0.0, 0.0, -10.0), "350 degrees, the short way");
    let m = play(&scene("", r#""constrain": "transform", "target": "leader""#));
    let w = m.world_matrix(object(m.file(), "follower")).unwrap();
    assert!((w.a.hypot(w.b) - 2.0).abs() < 1e-4 && (w.tx, w.ty) == (60.0, 20.0), "{w:?}");

    // A mirrored follower stays mirrored; a skewed one is not rebuilt, so a constraint
    // that is barely on barely changes it.
    let m = play(&scene(r#""rotation": 20, "scaleX": -1,"#, r#""constrain": "rotation", "target": "leader""#));
    let w = m.world_matrix(object(m.file(), "follower")).unwrap();
    assert!(w.a * w.d - w.b * w.c < 0.0 && ((-w.b).atan2(-w.a).to_degrees() + 10.0).abs() < 1e-3, "{w:?}");
    let skewed = |mix: f32| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "Node", "name": "leader", "rotation": 90 }},
              {{ "type": "Node", "scaleX": 2, "children": [ {{ "type": "Node", "name": "follower", "rotation": 30, "children": [
                {{ "type": "Constraint", "constrain": "rotation", "target": "leader", "strength": {mix} }} ] }} ] }} ] }}"##
        ));
        let inst = play(&file);
        let w = inst.world_matrix(object(inst.file(), "follower")).unwrap();
        [w.a, w.b, w.c, w.d]
    };
    let (off, barely) = (skewed(0.0), skewed(0.001));
    assert!(off.iter().zip(&barely).all(|(a, b)| (a - b).abs() < 0.01), "{off:?} {barely:?}");

    // Distance from the leader at (60, 20).
    assert_eq!(at(r#""x": 60, "y": 120,"#, r#""constrain": "distance", "target": "leader", "distance": 30"#), (60.0, 50.0, 0.0), "no further than 30");
    assert_eq!(at(r#""x": 60, "y": 30,"#, r#""constrain": "distance", "target": "leader", "distance": 30"#), (60.0, 30.0, 0.0), "already inside");
    assert_eq!(at(r#""x": 60, "y": 30,"#, r#""constrain": "distance", "target": "leader", "distance": 30, "limit": "further""#), (60.0, 50.0, 0.0));
    assert_eq!(at(r#""x": 60, "y": 120,"#, r#""constrain": "distance", "target": "leader", "distance": 30, "limit": "exact""#), (60.0, 50.0, 0.0));

    // One axis of a copy, and limits on what is copied. The leader is at (60, 20), turned 350:
    // a rotation is limited as the number the leader's own `rotation` makes it (350, not
    // the -10 its matrix reads), so a limit under it holds and one over it does nothing.
    let copy = |what: &str, more: &str| at(r#""x": 5, "y": 5, "rotation": 20,"#, &format!(r#""constrain": "{what}", "target": "leader", {more}"#));
    assert_eq!((copy("translation", r#""axis": "x""#), copy("translation", r#""axis": "y""#)), ((60.0, 5.0, 20.0), (5.0, 20.0, 20.0)));
    assert_eq!((copy("translation", r#""max": 40"#), copy("translation", r#""axis": "x", "min": 80"#)), ((40.0, 20.0, 20.0), (80.0, 5.0, 20.0)));
    assert_eq!(
        (copy("rotation", r#""max": 340"#), copy("rotation", r#""max": -30"#), copy("rotation", r#""min": -5"#)),
        ((5.0, 5.0, -20.0), (5.0, 5.0, -30.0), (5.0, 5.0, -10.0))
    );
    let wide = |more: &str| {
        let inst = play(&scene("", &format!(r#""constrain": "scale", "target": "leader", {more}"#)));
        let w = inst.world_matrix(object(inst.file(), "follower")).unwrap();
        ((w.a.hypot(w.b) * 10.0).round() / 10.0, (w.c.hypot(w.d) * 10.0).round() / 10.0)
    };
    // The leader is twice as wide and three times as tall.
    assert_eq!((wide(r#""axis": "both""#), wide(r#""axis": "y""#), wide(r#""axis": "x""#)), ((2.0, 3.0), (1.0, 3.0), (2.0, 1.0)));
    assert_eq!((wide(r#""max": 1.5"#), wide(r#""min": 2.5"#)), ((1.5, 1.5), (2.5, 3.0)));
    // Limits that cross: `max` wins, wherever the leader is. And a mirrored leader stays
    // mirrored under a limit, which is on its size.
    assert_eq!(copy("translation", r#""axis": "x", "min": 80, "max": 40"#), (40.0, 5.0, 20.0));
    let mirrored = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "leader", "scaleX": -2 },
          { "type": "Node", "name": "follower", "children": [ { "type": "Constraint", "constrain": "scale", "target": "leader", "max": 1.5 } ] } ] }"#,
    );
    let inst = play(&mirrored);
    assert_eq!(inst.world_matrix(object(inst.file(), "follower")).unwrap().a, -1.5);

    // Along the track's outline: right for 100, then down for 100, from (10, 10).
    let along = |position: f32, orient: bool| at("", &format!(r#""constrain": "followPath", "target": "track", "position": {position}, "orient": {orient}"#));
    assert_eq!(along(0.25, true), (60.0, 10.0, 0.0));
    assert_eq!(along(0.75, true), (110.0, 60.0, 90.0), "facing down the second leg");
    assert_eq!(along(0.75, false), (110.0, 60.0, 0.0));
    assert_eq!((along(1.0, false), along(1.25, false)), ((110.0, 110.0, 0.0), (60.0, 10.0, 0.0)), "1 is the end; past it wraps");
    // With `offset` the follower is as far from its place on the track as its own x / y say.
    let aside = r#""constrain": "followPath", "target": "track", "position": 0.25, "offset": true"#;
    assert_eq!(at(r#""x": 5, "y": 7,"#, aside), (65.0, 17.0, 0.0));

    // Strength blends, and what is inside the constrained object is drawn where it went.
    let mut inst = play(&scene(r#""x": 20, "y": 100,"#, r#""constrain": "translation", "target": "leader""#));
    assert_eq!(pixels(&mut inst)(60, 20), RED);
    inst.set_number("mix", 0.5);
    assert!(inst.advance(0.0));
    assert_eq!(placed(&inst), (40.0, 60.0, 0.0));
    assert_eq!((pixels(&mut inst)(40, 60), pixels(&mut inst)(60, 20)), (RED, CLEAR));
    inst.set_number("mix", 0.0);
    inst.advance(0.0);
    assert_eq!(placed(&inst), (20.0, 100.0, 0.0));
    assert!(!inst.advance(0.1), "a constrained scene still settles");
}

#[test]
fn enums_binds_that_write_back_formatted_text_and_change_listeners() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 20, "children": [
          { "type": "ViewModel", "children": [
            { "type": "Property", "name": "mode", "valueType": "enum", "value": 1, "children": [
              { "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" }, { "type": "Option", "name": "done" } ] },
            { "type": "Property", "name": "where", "valueType": "number" },
            { "type": "Property", "name": "shared", "valueType": "number", "value": 7 },
            { "type": "Property", "name": "seen", "valueType": "number" },
            { "type": "Property", "name": "modeName", "valueType": "string" } ] },
          { "type": "Text", "children": [
            { "type": "Bind", "source": "mode", "property": "text" },
            { "type": "Bind", "source": "modeName", "property": "text", "direction": "toSource" } ] },
          { "type": "Event", "name": "modeChanged" },
          { "type": "Node", "name": "mover", "children": [
            { "type": "Bind", "source": "where", "property": "x", "direction": "toSource" },
            { "type": "Bind", "source": "shared", "property": "y", "direction": "twoWay" } ] },
          { "type": "Animation", "name": "slide", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "mover", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 50 } ] },
            { "type": "Track", "target": "mover", "property": "y", "children": [ { "type": "Key", "frame": 5, "value": 7 }, { "type": "Key", "frame": 10, "value": 20, "interp": "hold" } ] } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [
              { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "go" } ] },
              { "type": "State", "name": "go", "animation": "slide" } ] },
            { "type": "Listener", "event": "change", "with": "mode", "emit": "modeChanged", "children": [
              { "type": "Action", "input": "seen", "action": "add", "value": 1 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    // An enum is a number with names: set and read either way; binds to text give the name.
    assert_eq!((inst.properties("").next(), inst.property_type("mode")), (Some("mode"), Some(5)));
    assert_eq!((inst.number("mode"), inst.string("mode")), (Some(1.0), Some("busy")));
    assert!(inst.set_string("mode", "done") && !inst.set_string("mode", "nope"));
    assert_eq!((inst.number("mode"), inst.string("mode")), (Some(2.0), Some("done")));
    assert!(inst.set_number("mode", 0.0) && !inst.set_number("mode", 3.0) && !inst.set_number("mode", 0.5));
    assert_eq!(inst.string("mode"), Some("idle"));
    inst.advance(0.0);
    assert_eq!(inst.string("modeName"), Some("idle"), "bound to a text, an enum is its Option's name");
    assert!(inst.set_string("mode", "busy"));

    // A `change` listener hears it on the next frame, once, and not when nothing changed.
    assert_eq!((inst.take_events().len(), inst.number("seen")), (1, Some(1.0)), "the set_number above, heard by the advance after it");
    inst.advance(0.0);
    assert_eq!((inst.take_events(), inst.number("seen")), (vec!["modeChanged".to_string()], Some(2.0)), "and the set_string after it");
    inst.advance(0.1);
    assert_eq!((inst.take_events().len(), inst.number("seen")), (0, Some(2.0)));

    // toSource: the animated x (50 per second) can be read from the view model.
    assert!((inst.number("where").unwrap() - 5.0).abs() < 1e-3, "{:?}", inst.number("where"));
    // twoWay: the Property set y at first (7); the host can still set it; and when the
    // animation moves y (a hold key to 20 at one second) the Property follows.
    assert_eq!(inst.property(object(inst.file(), "mover"), p::Y), Some(7.0));
    inst.set_number("shared", 9.0);
    inst.advance(0.1);
    assert_eq!(inst.property(object(inst.file(), "mover"), p::Y), Some(9.0), "the Property changed: it wins this frame");
    inst.advance(1.0);
    assert_eq!((inst.property(object(inst.file(), "mover"), p::Y), inst.number("shared")), (Some(20.0), Some(20.0)));
}

#[test]
fn view_model_mistakes_are_load_errors() {
    let err = |children: &str| {
        let src = format!(r#"{{ "children": [ {{ "type": "Artboard", "name": "A", "children": [ {children} ] }} ] }}"#);
        File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap_or_else(|e| panic!("{e}"))).err().map(|e| e.0).unwrap_or_default()
    };
    let vm = |props: &str| format!(r#"{{ "type": "ViewModel", "children": [ {props} ] }}"#);
    let mode = |value: &str| {
        format!(
            r#"{{ "type": "Property", "name": "mode", "valueType": "enum", "value": {value}, "children": [ {{ "type": "Option", "name": "idle" }}, {{ "type": "Option", "name": "busy" }} ] }}"#
        )
    };
    // An enum starts on one of its Options, given by position or by name.
    assert_eq!(err(&vm(&mode("1"))), "");
    assert_eq!(err(&vm(&mode(r#""busy""#))), "");
    for bad in ["2", "0.5", r#""nope""#] {
        assert!(err(&vm(&mode(bad))).contains("must be one of its Options"), "{bad}");
    }
    assert!(err(&vm(r#"{ "type": "Property", "name": "e", "valueType": "enum" }"#)).contains("must be one of its Options"));
    // Option names are their enum's own: they do not clash with objects, or with another enum's.
    let shape = r#"{ "type": "Shape", "name": "busy" }, { "type": "Animation", "children": [ { "type": "Track", "target": "busy", "property": "x" } ] }"#;
    assert_eq!(err(&format!("{}, {shape}", vm(&format!("{}, {}", mode("0"), mode("1").replace("mode", "other"))))), "");
    // A Bind that writes back needs a Property of the kind the object's property holds.
    let bind = |ty: &str, prop: &str| {
        err(&format!(
            r#"{}, {{ "type": "Text", "children": [ {{ "type": "Bind", "source": "v", "property": "{prop}", "direction": "toSource" }} ] }}"#,
            vm(&format!(r#"{{ "type": "Property", "name": "v", "valueType": "{ty}" }}"#))
        ))
    };
    assert_eq!((bind("number", "x"), bind("bool", "x"), bind("string", "text")), (String::new(), String::new(), String::new()));
    assert!(bind("number", "text").contains("needs a string Property"));
    assert!(bind("string", "x").contains("needs a number or bool Property"));
    assert!(bind("trigger", "x").contains("needs a number or bool Property"));
}

#[test]
fn binds_keep_a_number_in_range_and_make_it_whole() {
    // `level` in the view model drives `bar`'s x through a Bind with `convert`.
    let x = |convert: &str, level: f32| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 20, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "level", "valueType": "number" }} ] }},
              {{ "type": "Shape", "name": "bar", "children": [ {{ "type": "Bind", "source": "level", "property": "x", {convert} }} ] }} ] }}"##
        )));
        inst.set_number("level", level);
        inst.advance(0.0);
        x_of(&inst, "bar")
    };
    // A range: 0..60 becomes 10..130, kept within 20..100. With the limits crossed, `max` wins.
    let range = r#""mul": 2, "add": 10, "min": 20, "max": 100"#;
    assert_eq!([0.0, 30.0, 60.0].map(|level| x(range, level)), [20.0, 70.0, 100.0]);
    assert_eq!(x(r#""min": 50, "max": 20"#, 35.0), 20.0);
    // Whole numbers: the nearest (a half goes away from 0, as it does in a number written
    // as text), the next down, the next up, also under 0; and a large whole number, which
    // adding a half would nudge, stays what it is.
    let whole = |round: &str, level: f32| x(&format!(r#""round": "{round}""#), level);
    assert_eq!([3.4, 3.5, -3.5, -3.4, 8388609.0, 0.49999997].map(|level| whole("nearest", level)), [3.0, 4.0, -4.0, -3.0, 8388609.0, 0.0]);
    assert_eq!([3.9, -3.1].map(|level| whole("down", level)), [3.0, -4.0]);
    assert_eq!([3.1, -3.9].map(|level| whole("up", level)), [4.0, -3.0]);
    assert_eq!(whole("none", 3.4), 3.4);
    // A Bind that writes back shapes what it writes to the Property in the same way: `seen`
    // is the bar's x (which `level` gives it), halved, kept within 0..30 and made whole.
    let seen = |convert: &str, level: f32| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 20, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "level", "valueType": "number" }}, {{ "type": "Property", "name": "seen", "valueType": "number" }} ] }},
              {{ "type": "Shape", "name": "bar", "children": [ {{ "type": "Bind", "source": "level", "property": "x" }}, {{ "type": "Bind", "source": "seen", "property": "x", {convert} }} ] }} ] }}"##
        )));
        inst.set_number("level", level);
        inst.advance(0.0);
        inst.advance(0.0);
        inst.number("seen").unwrap()
    };
    let back = r#""direction": "toSource", "mul": 0.5, "add": 1, "min": 0, "max": 30, "round": "down""#;
    assert_eq!([41.0, 80.0, -20.0].map(|level| seen(back, level)), [21.0, 30.0, 0.0]);
    assert_eq!(seen(r#""direction": "toSource""#, 41.5), 41.5);
    // (Both ways, a number goes as it is: what one way did, the other would have to undo.)
    assert_eq!(seen(r#""direction": "twoWay", "mul": 0.5, "max": 30"#, 41.0), 41.0);
    // In that order: scaled, limited, then made whole (0.2 x 10 is 2, held at 2.5, which rounds to 3).
    assert_eq!(x(r#""mul": 10, "min": 2.5, "round": "nearest""#, 0.2), 3.0);
    // Without limits a number goes through, however large; a limit as far off as the
    // default (a billion) is none either, which is what an editor writes for "no limit".
    assert_eq!((x(r#""mul": 1"#, 3e12), x(r#""max": 1000000000"#, 3e12), x(r#""max": 500000000"#, 3e12)), (3e12, 3e12, 5e8));
    // A Bind that also writes back to the view model hands the value on as it is: 30.5 stays
    // 30.5 whatever limit and rounding it carries.
    let mut both = play(&load(
        r##"{ "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "level", "valueType": "number" } ] },
          { "type": "Shape", "name": "bar", "children": [ { "type": "Bind", "source": "level", "property": "x", "direction": "twoWay", "max": 5, "round": "up" } ] } ] }"##,
    ));
    both.set_number("level", 30.5);
    both.advance(0.0);
    assert_eq!(x_of(&both, "bar"), 30.5);

    // The same conversions on the way to a text, a whole-number property and a switch:
    // 7.6 held at 5 and written with a digit; 2.1 rounded up to show child 3 (cut off, it
    // would be 2); and a
    // Bool turned round by `"mul": -1, "add": 1`.
    let mut inst = play(&load(
        r##"{ "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [
            { "type": "Property", "name": "level", "valueType": "number", "value": 7.6 },
            { "type": "Property", "name": "which", "valueType": "number", "value": 2.1 },
            { "type": "Property", "name": "off", "valueType": "bool", "value": 1 },
            { "type": "Property", "name": "out", "valueType": "string" } ] },
          { "type": "Text", "children": [
            { "type": "Bind", "source": "level", "property": "text", "max": 5, "decimals": 1 },
            { "type": "Bind", "source": "out", "property": "text", "direction": "toSource" } ] },
          { "type": "Node", "name": "pick", "children": [ { "type": "Bind", "source": "which", "property": "solo", "round": "up" } ] },
          { "type": "Layout", "name": "row", "children": [ { "type": "Bind", "source": "off", "property": "wrap", "mul": -1, "add": 1 } ] } ] }"##,
    ));
    inst.advance(0.0);
    let read = |inst: &Instance, name: &str, key: u16| inst.property(object(inst.file(), name), key);
    assert_eq!((inst.string("out"), read(&inst, "pick", p::SOLO), read(&inst, "row", p::WRAP)), (Some("5.0"), Some(3.0), Some(0.0)));
    inst.set_bool("off", false);
    inst.advance(0.0);
    assert_eq!(read(&inst, "row", p::WRAP), Some(1.0));
}

#[test]
fn numbers_bound_to_text_are_formatted() {
    // Text needs a font to draw, but a bind writes the string either way: read it back
    // through a second, to-source bind into a string Property. `source` is the Property
    // that is bound (what it is, and its value), `how` the Bind's own properties.
    let bound = |source: String, how: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [
                {{ "type": "Property", "name": "n", {source} }},
                {{ "type": "Property", "name": "out", "valueType": "string" }} ] }},
              {{ "type": "Text", "name": "t", "children": [
                {{ "type": "Bind", "source": "n", "property": "text", {how} }},
                {{ "type": "Bind", "source": "out", "property": "text", "direction": "toSource" }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        inst.advance(0.0);
        inst.string("out").unwrap().to_string()
    };
    let scene = |how: &str, value: f32| bound(format!(r#""valueType": "number", "value": {value}"#), how);
    let named = |how: &str, value: &str| bound(format!(r#""valueType": "string", "value": "{value}""#), how);
    assert_eq!(scene(r#""decimals": 0"#, 41.5), "42");
    assert_eq!(scene(r#""decimals": 2"#, 1.23456), "1.23");
    assert_eq!(scene(r#""decimals": 3"#, -0.0421), "-0.042");
    assert_eq!(scene(r#""decimals": 1, "mul": 100, "format": "{}%""#, 0.256), "25.6%");
    assert_eq!(scene(r#""format": "Score: {} pts""#, 7.0), "Score: 7 pts");
    // Far beyond what a text needs: no panic, and the sign survives.
    assert!(scene(r#""decimals": 9"#, -1e30).starts_with("-9000000000."));
    assert_eq!(scene(r#""decimals": 1"#, 1e30), "900000000000000000.0");
    // How the text is finished: the zeros that end the decimals dropped (and the point
    // with the last of them); the thousands set off; filled to a least length, with
    // zeros in front unless told what with and where.
    assert_eq!(
        [scene(r#""decimals": 2, "trimZeros": true"#, 2.5), scene(r#""decimals": 2, "trimZeros": true"#, 3.0), scene(r#""trimZeros": true"#, 100.0)],
        ["2.5", "3", "100"]
    );
    assert_eq!(
        [scene(r#""commas": true"#, 1234567.0), scene(r#""commas": true, "decimals": 2"#, -1234.5), scene(r#""commas": true"#, -999.0)],
        ["1,234,567", "-1,234.50", "-999"]
    );
    assert_eq!([scene(r#""pad": 3"#, 7.0), scene(r#""pad": 3"#, 1234.0), scene(r#""pad": 4, "padWith": "é", "padEnd": true"#, 7.0)], ["007", "1234", "7ééé"]);
    assert_eq!(scene(r#""pad": 2, "format": "{}:00""#, 9.0), "09:00");
    // In front of a number the zeros go after its sign; after it, spaces do (zeros would
    // make another number of it). What fills is cut to what was short.
    assert_eq!([scene(r#""pad": 3"#, -7.0), scene(r#""pad": 4, "commas": true"#, -7.0), scene(r#""pad": 3, "padEnd": true"#, 7.0)], ["-07", "-007", "7  "]);
    assert_eq!(
        [scene(r#""pad": 4, "padWith": "ab""#, 7.0), scene(r#""pad": 3, "padWith": "éa""#, 7.0), scene(r#""pad": 3, "padWith": """#, 7.0)],
        ["aba7", "éa7", "007"]
    );
    // A string is trimmed at its ends, and filled with spaces; what is for a number leaves it alone.
    assert_eq!(
        [
            named(r#""trim": true"#, "  a b \\n"),
            named(r#""pad": 4"#, "ab"),
            named(r#""pad": 2"#, "é"),
            named(r#""trimZeros": true, "decimals": 1, "commas": true"#, "-1000.0")
        ],
        ["a b", "  ab", " é", "-1000.0"]
    );
    // (A text is not filled to more than 256.)
    assert_eq!(scene(r#""pad": 1000"#, 7.0).len(), 256);
    // Only on its way to the object: a Bind that goes both ways hands the text on as it is, and so keeps it.
    assert_eq!(named(r#""pad": 4, "direction": "twoWay""#, "ab"), "ab");
    // What shapes a text is refused on a Bind that writes no text, and `smooth` where it could do nothing.
    let refused = |parent: &str, bind: &str| {
        let scene = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [ {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "{parent}", "children": [ {{ "type": "Bind", "source": "n", {bind} }} ] }} ] }} ] }}"##
        );
        json::compile(&scene, &|_| unreachable!()).err().map(|e| e.0).unwrap_or_default()
    };
    assert!(refused("Shape", r#""property": "x", "commas": true"#).contains("\"commas\" is for a Bind onto a string property"));
    assert!(refused("Text", r#""property": "text", "smooth": 1"#).contains("\"smooth\" is for a Bind of a number or a color"));
    assert!(refused("Shape", r#""property": "x", "smooth": 1, "direction": "twoWay""#).contains("not to the object"));
    assert_eq!(refused("Shape", r#""property": "x", "smooth": 1"#), "");
}

#[test]
fn a_bind_that_is_smooth_takes_its_time() {
    // A bar whose width follows `level` in half a second, and a color that follows `tint`.
    // (With a Joystick in the scene, which has the Binds gone through a second time in a step.)
    let source = r##"{ "type": "Artboard", "width": 100, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "level", "valueType": "number", "value": 20 },
            { "type": "Property", "name": "tint", "valueType": "color", "value": "#000000" } ] },
          { "type": "Animation", "name": "still", "duration": 1, "children": [] }, { "type": "Joystick", "xAnimation": "still" },
          { "type": "Shape", "children": [
            { "type": "Rectangle", "name": "bar", "children": [ { "type": "Bind", "source": "level", "property": "width", "smooth": 0.5 } ] },
            { "type": "Fill", "name": "paint", "children": [ { "type": "Bind", "source": "tint", "property": "color", "smooth": 0.5 } ] } ] } ] }"##;
    let file = load(source);
    let mut inst = play(&file);
    let width = |inst: &Instance| inst.property(object(inst.file(), "bar"), p::WIDTH).unwrap();
    // At first it is simply there, and at rest.
    assert_eq!((width(&inst), inst.advance(0.1)), (20.0, false));
    // The Property jumps; the bar goes there evenly in its half second, and says that it is on its way.
    inst.set_number("level", 120.0);
    inst.set_color("tint", 0xff_ff_00_00);
    assert_eq!((inst.advance(0.1), width(&inst)), (true, 40.0));
    assert_eq!(inst.property_color(object(inst.file(), "paint"), p::COLOR).map(|c| (c >> 16) & 0xff), Some(51));
    // (A step of no time moves nothing, and still says that the bar is on its way.)
    assert_eq!((inst.advance(0.0), width(&inst)), (true, 40.0));
    // Changed on the way, it goes on from where it is.
    inst.set_number("level", 0.0);
    assert_eq!((inst.advance(0.25), width(&inst)), (true, 20.0));
    // (The step that brings it there moved it: the one after is the first at rest.)
    assert_eq!((inst.advance(0.25), width(&inst), inst.advance(0.1)), (true, 0.0, false));
    // A color that has little way to go and takes its time goes there evenly all the same: half of 10 levels in half the time.
    let slow = source.replace(r#""property": "color", "smooth": 0.5"#, r#""property": "color", "smooth": 2"#);
    assert_ne!(slow, source);
    let mut inst = play(&load(&slow));
    inst.set_color("tint", 0xff_0a_00_00);
    for _ in 0..60 {
        inst.advance(1.0 / 60.0);
    }
    assert_eq!(inst.property_color(object(inst.file(), "paint"), p::COLOR).map(|c| (c >> 16) & 0xff), Some(5));
}

#[test]
fn focus_goes_round_by_tab_and_by_listeners() {
    // a, then `group` (which cannot have focus itself, and loops) holding b and c, then d
    // (Tab passes it by), then e, a square that a press gives focus. Enter on b adds 1 and
    // moves the focus on, on c 10; x, heard anywhere, 100; focus coming into the group and
    // leaving it are counted.
    let scene = |edge: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 40, "height": 40, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }},
                {{ "type": "Property", "name": "into", "valueType": "number" }}, {{ "type": "Property", "name": "out", "valueType": "number" }} ] }},
              {{ "type": "Node", "name": "a", "children": [ {{ "type": "Focus" }} ] }},
              {{ "type": "Node", "name": "group", "children": [ {{ "type": "Focus", "canFocus": false, "edge": "{edge}" }},
                {{ "type": "Node", "name": "b", "children": [ {{ "type": "Focus" }} ] }}, {{ "type": "Node", "name": "c", "children": [ {{ "type": "Focus" }} ] }} ] }},
              {{ "type": "Node", "name": "d", "children": [ {{ "type": "Focus", "traverse": false }} ] }},
              {{ "type": "Shape", "name": "e", "x": 30, "y": 30, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }},
                {{ "type": "Fill", "color": "#ff0000" }}, {{ "type": "Focus" }} ] }},
              {{ "type": "Event", "name": "ring" }}, {{ "type": "Event", "name": "unring" }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Layer", "children": [
                  {{ "type": "State", "name": "off", "kind": "entry", "children": [ {{ "type": "Transition", "to": "on", "emit": "ring", "children": [
                    {{ "type": "Condition", "focused": "group" }} ] }} ] }},
                  {{ "type": "State", "name": "on", "children": [ {{ "type": "Transition", "to": "off", "emit": "unring", "children": [
                    {{ "type": "Condition", "focused": "group", "op": "ne" }} ] }} ] }} ] }},
                {{ "type": "Listener", "event": "keyDown", "key": "Enter", "target": "b", "input": "n", "action": "add", "value": 1, "focus": "next" }},
                {{ "type": "Listener", "event": "keyDown", "key": "Enter", "target": "c", "input": "n", "action": "add", "value": 10 }},
                {{ "type": "Listener", "event": "keyDown", "key": "x", "input": "n", "action": "add", "value": 100 }},
                {{ "type": "Listener", "event": "focus", "target": "group", "input": "into", "action": "add", "value": 1 }},
                {{ "type": "Listener", "event": "blur", "target": "group", "input": "out", "action": "add", "value": 1 }},
                {{ "type": "Listener", "event": "down", "target": "e", "focus": "target" }} ] }} ] }}"##
        ))
    };
    let mut inst = play(&scene("loop"));
    let tab = |inst: &mut Instance, back: bool| (inst.focus_next(back), inst.focused().map(str::to_string));
    assert_eq!(inst.focused(), None);
    assert_eq!(tab(&mut inst, false), (true, Some("a".into())));
    // Into the group, past the group itself: its focus Listener hears it once.
    assert_eq!(tab(&mut inst, false), (true, Some("b".into())));
    // A Transition's Condition on the focus being in the group: with b, the second layer
    // goes to `on`, and stays there with c (inside it too); out of it, back (below).
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["ring"]);
    assert_eq!(tab(&mut inst, false), (true, Some("c".into())));
    inst.advance(0.0);
    assert!(inst.take_events().is_empty());
    assert_eq!((inst.number("into"), inst.number("out")), (Some(1.0), Some(0.0)));
    // A loop: past c, b again, and the focus never left the group.
    assert_eq!(tab(&mut inst, false), (true, Some("b".into())));
    assert_eq!((inst.number("into"), inst.number("out")), (Some(1.0), Some(0.0)));
    // Enter on b: heard there, and it moves the focus to c, whose own Listener does not
    // hear that same key; the next Enter is c's. x is heard anywhere.
    assert!(inst.key("Enter", true) && inst.number("n") == Some(1.0) && inst.focused() == Some("c"));
    assert!(inst.advance(0.0), "a focus that moved, and a key heard, are changes");
    assert!(inst.key("Enter", true) && inst.key("x", true) && inst.number("n") == Some(111.0));
    // A press on e gives it focus; the group hears the focus leave.
    inst.render(&mut Raster::default(), &mut vec![0; 40 * 40 * 4], 40, 40, inst.fit(Fit::None, 0.5, 0.5, 40.0, 40.0));
    inst.pointer(Pointer::Down, 31.0, 31.0);
    assert_eq!((inst.focused(), inst.number("out")), (Some("e"), Some(1.0)));
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["unring"]);
    // Past the last of all, the focus leaves the scene (for the host to move on); back
    // from nothing, the last; d, which Tab passes by, is not one; the host names one.
    assert_eq!(tab(&mut inst, false), (false, None));
    assert_eq!(tab(&mut inst, true), (true, Some("e".into())));
    assert_eq!(tab(&mut inst, true), (true, Some("c".into())));
    assert!(inst.focus(Some("d")) && inst.focused() == Some("d"));
    assert!(!inst.focus(Some("group")) && !inst.focus(Some("nothing")) && inst.focused() == Some("d"));
    assert!(inst.focus(None) && inst.focused().is_none() && !inst.key("Enter", true));

    // `stop`: past c the focus stays (in the scene: true); `parent`: past c it goes on,
    // past d, to e.
    let mut stops = play(&scene("stop"));
    assert!(stops.focus(Some("c")) && stops.focus_next(false) && stops.focused() == Some("c"));
    let mut goes = play(&scene("parent"));
    assert!(goes.focus(Some("c")) && goes.focus_next(false) && goes.focused() == Some("e"));
    assert!(goes.focus(Some("b")) && goes.focus_next(true) && goes.focused() == Some("a"));

    // A scope that can have focus itself: Tab from it goes inside, and Shift-Tab from it
    // keeps to the loop as Tab does (from it, back to the last inside it).
    let looped = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "a", "children": [ { "type": "Focus" } ] },
          { "type": "Node", "name": "g", "children": [ { "type": "Focus", "edge": "loop" },
            { "type": "Node", "name": "b", "children": [ { "type": "Focus" } ] }, { "type": "Node", "name": "c", "children": [ { "type": "Focus" } ] } ] } ] }"#,
    );
    let mut ring = play(&looped);
    let order: Vec<_> = (0..5).map(|_| tab(&mut ring, false).1.unwrap()).collect();
    assert_eq!(order, ["a", "g", "b", "c", "g"]);
    assert_eq!(tab(&mut ring, true), (true, Some("c".into())));

    // An object that is no longer shown (a `solo` turned to another) hears no keys.
    let solo = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "which", "valueType": "number", "value": 1 },
            { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Node", "solo": 1, "children": [ { "type": "Bind", "source": "which", "property": "solo" },
            { "type": "Node", "name": "b", "children": [ { "type": "Focus" } ] }, { "type": "Node" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "b", "input": "n", "action": "add", "value": 1 } ] } ] }"#,
    );
    let mut picked = play(&solo);
    assert!(picked.focus(Some("b")) && picked.key("Enter", true));
    picked.set_number("which", 2.0);
    picked.advance(0.0);
    assert!(!picked.key("Enter", true) && picked.number("n") == Some(1.0));
    // (And it has lost the focus: nothing has it.)
    assert_eq!(picked.focused(), None);

    // What hears the focus, or is given it, needs a Focus; and what hears it move does not
    // move it.
    for (bad, said) in [
        (r#""event": "focus", "target": "n""#, "needs a Focus"),
        (r#""event": "blur""#, "needs a Focus"),
        (r#""event": "down", "target": "n", "focus": "target""#, "needs a Focus"),
        (r#""event": "focus", "target": "f", "focus": "next""#, "does not move the focus itself"),
        (r#""event": "down", "target": "scope", "focus": "target""#, "one that can have focus"),
    ] {
        let src = format!(
            r#"{{ "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Node", "name": "n" }}, {{ "type": "Node", "name": "f", "children": [ {{ "type": "Focus" }} ] }},
              {{ "type": "Node", "name": "scope", "children": [ {{ "type": "Focus", "canFocus": false }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Listener", {bad} }} ] }} ] }} ] }}"#
        );
        let err = File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap()).err().unwrap().0;
        assert!(err.contains(said), "{bad}: {err}");
    }
    // A Condition on the focus names an object with a Focus, and compares nothing else.
    for bad in [r#""focused": "n""#, r#""focused": "f", "value": 1"#] {
        let src = format!(
            r#"{{ "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Node", "name": "n" }}, {{ "type": "Node", "name": "f", "children": [ {{ "type": "Focus" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "a", "kind": "entry", "children": [
                {{ "type": "Transition", "to": "a", "children": [ {{ "type": "Condition", {bad} }} ] }} ] }} ] }} ] }} ] }} ] }}"#
        );
        let err = File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap()).err().unwrap().0;
        assert!(err.contains("a Condition on the focus names an object"), "{bad}: {err}");
    }
}

#[test]
fn a_key_goes_from_the_focus_outwards_and_capture_goes_first() {
    // b in `group`, b focused. Enter: b's Listener takes it, so neither `group`'s nor the
    // artboard's own (of no target) hears it, as Rive's bubbling stops there; `group`'s capture
    // Listener of any key only watches (+1000 for every key). k, which b has no Listener for,
    // goes on out to `group`.
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Node", "name": "group", "children": [ { "type": "Focus", "canFocus": false },
            { "type": "Node", "name": "b", "children": [ { "type": "Focus" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "b", "input": "n", "action": "add", "value": 1 },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "group", "input": "n", "action": "add", "value": 10 },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "input": "n", "action": "add", "value": 100 },
            { "type": "Listener", "event": "keyDown", "target": "group", "capture": true, "input": "n", "action": "add", "value": 1000 },
            { "type": "Listener", "event": "keyDown", "key": "k", "target": "group", "input": "n", "action": "add", "value": 10000 } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!(inst.focus(Some("b")));
    assert!(inst.key("Enter", true) && inst.number("n") == Some(1001.0));
    assert!(inst.key("k", true) && inst.number("n") == Some(12001.0));
    // With nothing focused, Enter is the artboard's own (and the capture Listener, around no focus, is not heard).
    assert!(inst.focus(None) && inst.key("Enter", true) && inst.number("n") == Some(12101.0));
    // `capture` is for a key or pointer Listener with a target; `stopPropagation` for one of `down`.
    for (bad, said) in [
        (r#""event": "keyDown", "capture": true"#, "'capture' is for a key or pointer Listener with a 'target'"),
        (r#""event": "focus", "target": "b", "capture": true"#, "'capture' is for a key or pointer Listener with a 'target'"),
        (r#""event": "up", "target": "b", "capture": true, "stopPropagation": true"#, "'stopPropagation' is for a `capture` Listener of `down`"),
        (r#""event": "down", "target": "b", "stopPropagation": true"#, "'stopPropagation' is for a `capture` Listener of `down`"),
    ] {
        let src = format!(
            r#"{{ "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Node", "name": "b", "children": [ {{ "type": "Focus" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Listener", {bad} }} ] }} ] }} ] }}"#
        );
        let err = File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap()).err().unwrap().0;
        assert!(err.contains(said), "{bad}: {err}");
    }
}

#[test]
fn a_capture_press_with_stop_propagation_is_its_own() {
    // `slot` holds `field` (green) and a nested artboard (red). `slot`'s capture Listener of
    // `down` (c) is heard first, outermost first: before field's own capture Listener (fc), which
    // comes first in the file. With `stopPropagation`, the press is its own till it is let go:
    // nothing inside `slot` hears it (field's enter 1, exit 10, down 100, up 1000; fc; the nested
    // artboard's down), nor is told it left; `slot`'s own `up` (s) does. Without, it only watches.
    let scene = |stop: &str| {
        let counted = |name: &str| format!(r#"{{ "type": "Property", "name": "{name}", "valueType": "number" }}"#);
        let props = ["c", "fc", "f", "s"].map(counted).join(", ");
        let add = |event: &str, target: &str, to: &str, by: u32| {
            format!(r#"{{ "type": "Listener", "event": "{event}", "target": "{target}", "input": "{to}", "action": "add", "value": {by} }}"#)
        };
        let field = [
            add("enter", "field", "f", 1),
            add("exit", "field", "f", 10),
            add("down", "field", "f", 100),
            add("up", "field", "f", 1000),
            add("up", "slot", "s", 1),
        ]
        .join(", ");
        load(&format!(
            r##"{{ "type": "Artboard", "name": "Host", "width": 60, "height": 40, "children": [
              {{ "type": "ViewModel", "children": [ {props} ] }},
              {{ "type": "Shape", "name": "slot", "x": 30, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#0000ff" }},
                {{ "type": "Shape", "name": "field", "x": -15, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }},
                {{ "type": "NestedArtboard", "name": "kid", "artboard": "Kid", "x": 10, "y": -5 }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "event": "down", "target": "field", "capture": true {stop}, "input": "fc", "action": "add", "value": 1 }},
                {{ "type": "Listener", "event": "down", "target": "slot", "capture": true {stop}, "input": "c", "action": "add", "value": 1 }},
                {field} ] }} ] }},
            {{ "type": "Artboard", "name": "Kid", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "Shape", "x": 5, "y": 5, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "event": "down", "input": "n", "action": "add", "value": 1 }} ] }} ] }}"##
        ))
    };
    let counts = |inst: &Instance| ["c", "fc", "f", "s", "kid/n"].map(|at| inst.number(at).unwrap() as u32);
    let play_out = |stop: &str| {
        let mut inst = play(&scene(stop));
        inst.render(&mut Raster::default(), &mut vec![0; 60 * 40 * 4], 60, 40, inst.fit(Fit::None, 0.5, 0.5, 60.0, 40.0));
        let at = pixels(&mut inst);
        let find = |color: [u8; 4]| {
            (0..60).flat_map(|x| (0..40).map(move |y| (x, y))).find(|(x, y)| at(*x, *y) == color).map(|(x, y)| (x as f32 + 0.5, y as f32 + 0.5)).unwrap()
        };
        let (field, kid, blue) = (find([0, 255, 0, 255]), find(RED), find([0, 0, 255, 255]));
        let mut seen = Vec::new();
        // Onto field, a press and a release there; a press on the nested artboard, the pointer gone
        // (a cancelled press); onto the slot beside field, and onto field again.
        inst.pointer(Pointer::Move, field.0, field.1);
        inst.pointer(Pointer::Down, field.0, field.1);
        inst.pointer(Pointer::Up, field.0, field.1);
        seen.push(counts(&inst));
        inst.pointer(Pointer::Down, kid.0, kid.1);
        inst.pointer(Pointer::Exit, kid.0, kid.1);
        inst.pointer(Pointer::Move, blue.0, blue.1);
        inst.pointer(Pointer::Move, field.0, field.1);
        seen.push(counts(&inst));
        seen
    };
    // Held: field's enter (1), then nothing of field's or fc's in the press (no exit either), slot's
    // own up (s); on the nested artboard, slot's again, the kid's not, and slot's up as the press
    // is gone; the hold gone with it, field hears the pointer leave it and come back (1 + 10 + 1).
    assert_eq!(play_out(r#", "stopPropagation": true"#), [[1, 0, 1, 1, 0], [2, 0, 12, 2, 0]]);
    // Watched: field's enter, down and up too, fc's; then slot's, the kid's, field's exit as the
    // pointer goes onto the kid, slot's up as the press is gone, and field's enter again.
    assert_eq!(play_out(""), [[1, 1, 1101, 1, 0], [2, 1, 1112, 2, 1]]);
}

#[test]
fn a_new_press_holds_nothing_of_one_whose_release_was_lost() {
    // slot (0..40 across) holds field; a press on field is slot's (`stopPropagation`). Its release
    // lost, a press outside slot (at 50) begins afresh: holding nothing, field hears the pointer
    // move onto it.
    let file = load(
        r##"{ "type": "Artboard", "width": 60, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Shape", "name": "slot", "x": 20, "y": 10, "children": [ { "type": "Rectangle", "width": 40, "height": 20 }, { "type": "Fill", "color": "#0000ff" },
            { "type": "Shape", "name": "field", "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#00ff00" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "down", "target": "slot", "capture": true, "stopPropagation": true },
            { "type": "Listener", "event": "move", "target": "field", "input": "n", "action": "add", "value": 1 } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.render(&mut Raster::default(), &mut vec![0; 60 * 20 * 4], 60, 20, inst.fit(Fit::None, 0.5, 0.5, 60.0, 20.0));
    inst.pointer(Pointer::Down, 20.0, 10.0);
    inst.pointer(Pointer::Move, 21.0, 10.0);
    assert_eq!(inst.number("n"), Some(0.0), "held");
    inst.pointer(Pointer::Down, 50.0, 10.0);
    inst.pointer(Pointer::Move, 20.0, 10.0);
    assert_eq!(inst.number("n"), Some(1.0), "a press that holds nothing");
}

#[test]
fn a_nested_list_that_took_a_press_before_its_hold_follows_it() {
    // slot holds the press (`stopPropagation`) over a nested artboard whose list took it first
    // (the drag pass comes before the Listeners): the list goes with the drag, as a press there does.
    let file = load(
        r##"{ "type": "Artboard", "name": "Host", "width": 40, "height": 40, "children": [
          { "type": "Shape", "name": "slot", "x": 20, "y": 20, "children": [ { "type": "Rectangle", "width": 40, "height": 40 }, { "type": "Fill", "color": "#0000ff" },
            { "type": "NestedArtboard", "name": "kid", "artboard": "Kid" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "down", "target": "slot", "capture": true, "stopPropagation": true } ] } ] },
        { "type": "Artboard", "name": "Kid", "width": 40, "height": 40, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Layout", "name": "list", "width": 40, "height": 40, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.render(&mut Raster::default(), &mut vec![0; 40 * 40 * 4], 40, 40, inst.fit(Fit::None, 0.5, 0.5, 40.0, 40.0));
    // (The nested artboard's corner is at slot's middle: its list shows from (20, 20). Pressed in
    // it, and dragged up 30.)
    inst.pointer(Pointer::Down, 25.5, 35.5);
    for step in 1..=6 {
        inst.pointer(Pointer::Move, 25.5, 35.5 - 5.0 * step as f32);
        inst.advance(0.016);
    }
    let moved = inst.number("kid/pos").unwrap();
    assert!(moved > 10.0, "{moved}");
}

#[test]
fn the_focus_goes_into_nested_artboards() {
    // a, then two copies of Item (p, then q, a red square a press gives focus), then z: Tab
    // goes through each copy as Rive's focus goes on into a nested artboard. In Item, Enter on
    // q adds 1 to its `n`, and the focus coming to p and leaving q are counted; the host hears
    // Enter while the focus is anywhere in `box`, a scope around them.
    let src = r##"{ "type": "Artboard", "name": "Host", "width": 40, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "count", "valueType": "number", "value": 2 },
            { "type": "Property", "name": "heard", "valueType": "number" } ] },
          { "type": "Node", "name": "a", "children": [ { "type": "Focus" } ] },
          { "type": "Node", "name": "box", "children": [ { "type": "Focus", "canFocus": false },
            { "type": "NestedArtboard", "name": "items", "artboard": "Item", "children": [ { "type": "Bind", "source": "count", "property": "count" } ] } ] },
          { "type": "Node", "name": "z", "children": [ { "type": "Focus" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "box", "input": "heard", "action": "add", "value": 1 },
            { "type": "Listener", "event": "keyDown", "key": "Escape", "target": "box", "input": "heard", "action": "add", "value": 10 },
            { "type": "Listener", "event": "keyDown", "key": "c", "target": "box", "capture": true, "input": "heard", "action": "add", "value": 1000 },
            { "type": "Listener", "event": "keyDown", "key": "m", "target": "box", "input": "heard", "action": "add", "value": 100 },
            { "type": "Listener", "event": "keyDown", "key": "n", "focus": "next" },
            { "type": "Listener", "event": "keyDown", "key": "ArrowRight", "focus": "right" } ] } ] },
        { "type": "Artboard", "name": "Item", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" },
            { "type": "Property", "name": "came", "valueType": "number" }, { "type": "Property", "name": "went", "valueType": "number" },
            { "type": "Property", "name": "pick", "valueType": "number", "value": 1 },
            { "type": "Property", "name": "any", "valueType": "number" } ] },
          { "type": "Node", "name": "p", "children": [ { "type": "Focus" } ] },
          { "type": "Node", "solo": 1, "children": [ { "type": "Bind", "source": "pick", "property": "solo" },
            { "type": "Shape", "name": "q", "x": 5, "y": 5, "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#ff0000" }, { "type": "Focus" } ] },
            { "type": "Node" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "q", "input": "n", "action": "add", "value": 1 },
            { "type": "Listener", "event": "focus", "target": "p", "input": "came", "action": "add", "value": 1 },
            { "type": "Listener", "event": "blur", "target": "q", "input": "went", "action": "add", "value": 1 },
            { "type": "Listener", "event": "down", "target": "q", "focus": "target" },
            { "type": "Listener", "event": "keyDown", "key": "Escape", "target": "q", "focus": "clear" },
            { "type": "Listener", "event": "keyDown", "key": "c", "target": "q", "input": "n", "action": "add", "value": 100 },
            { "type": "Listener", "event": "keyDown", "key": "m", "focus": "next" },
            { "type": "Listener", "event": "keyDown", "key": "Enter", "input": "any", "action": "add", "value": 1 } ] } ] }"##;
    let file = load(src);
    let mut inst = play(&file);
    let tab = |inst: &mut Instance, back: bool| (inst.focus_next(back), inst.focused().map(str::to_string));
    let order: Vec<_> = (0..6).map(|_| tab(&mut inst, false).1.unwrap_or_default()).collect();
    assert_eq!(order, ["a", "p", "q", "p", "q", "z"]);
    // Each copy heard the focus come to its p, and leave its q, once (the second as it went to z).
    assert_eq!(["items/0/came", "items/1/came", "items/0/went", "items/1/went"].map(|at| inst.number(at)), [Some(1.0); 4]);
    assert_eq!(tab(&mut inst, false), (false, None));
    // Back from nothing: z, then into the last copy from its last.
    assert_eq!(tab(&mut inst, true), (true, Some("z".into())));
    assert_eq!(tab(&mut inst, true), (true, Some("q".into())));
    // Enter there: heard by that copy's q (not the other's), which takes it, as Rive's: the
    // host's Listener on `box`, around it, does not hear it.
    assert!(inst.key("Enter", true));
    assert_eq!([inst.number("items/0/n"), inst.number("items/1/n"), inst.number("heard")], [Some(0.0), Some(1.0), Some(0.0)]);
    // (Nor does the other copy's Listener of no target: the key was taken.)
    assert_eq!((inst.number("items/0/any"), inst.number("items/1/any")), (Some(0.0), Some(0.0)));
    // On p, which has no Listener for Enter, it goes on out of the copy to `box` (each copy's
    // Listener of no target hears it on the way, the one the focus is in first).
    assert_eq!(tab(&mut inst, true), (true, Some("p".into())));
    assert!(inst.key("Enter", true) && inst.number("heard") == Some(1.0));
    assert_eq!((inst.number("items/0/any"), inst.number("items/1/any")), (Some(1.0), Some(1.0)));
    // The host's ArrowRight (`focus: right`) keeps to the copy: from p to its q.
    assert!(inst.key("ArrowRight", true) && inst.focused() == Some("q"));
    assert_eq!(tab(&mut inst, true), (true, Some("p".into())));
    // `box`'s capture Listener for c is heard first and takes it: q's never hears it.
    assert_eq!(tab(&mut inst, false), (true, Some("q".into())));
    assert!(inst.key("c", true));
    assert_eq!((inst.number("heard"), inst.number("items/1/n")), (Some(1001.0), Some(1.0)));
    // A press on the first copy's q gives it the focus; Tab goes on from there, out to z.
    inst.render(&mut Raster::default(), &mut vec![0; 40 * 20 * 4], 40, 20, inst.fit(Fit::None, 0.5, 0.5, 40.0, 20.0));
    let at = pixels(&mut inst);
    let (x, y) = (0..40).flat_map(|x| (0..20).map(move |y| (x, y))).find(|(x, y)| at(*x, *y) == RED).unwrap();
    inst.pointer(Pointer::Down, x as f32 + 0.5, y as f32 + 0.5);
    // (The second copy's q heard it go: one copy has it at a time.)
    assert_eq!((inst.focused(), inst.number("items/1/went")), (Some("q"), Some(4.0)));
    assert!(inst.key("Enter", true) && inst.number("items/0/n") == Some(1.0) && inst.number("items/1/n") == Some(1.0));
    let rest: Vec<_> = (0..3).map(|_| tab(&mut inst, false).1.unwrap_or_default()).collect();
    assert_eq!(rest, ["p", "q", "z"]);
    // The host moving the focus out of a copy (from z back into the second, then to a): what
    // had it there hears it go.
    assert_eq!(tab(&mut inst, true), (true, Some("q".into())));
    assert!(inst.focus(Some("a")) && inst.number("items/1/went") == Some(6.0), "{:?}", inst.number("items/1/went"));
    // A key there that takes the focus off everything (Escape on q): nothing has it, here
    // too, and Tab starts again from a.
    assert_eq!(tab(&mut inst, true), (false, None));
    assert_eq!(tab(&mut inst, true), (true, Some("z".into())));
    assert_eq!(tab(&mut inst, true), (true, Some("q".into())));
    assert!(inst.key("Escape", true));
    assert_eq!(inst.focused(), None);
    // (q took Escape: `box`, around it, did not hear it.)
    assert_eq!(inst.number("heard"), Some(1001.0));
    assert_eq!(tab(&mut inst, false), (true, Some("a".into())));
    // m, which each copy's Listener of no target hears and moves its focus on with: the focus
    // goes into a copy, and `box` does not hear it, for the focus was on a as it came.
    assert!(inst.key("m", true) && inst.focused() == Some("p") && inst.number("heard") == Some(1001.0));
    assert!(inst.focus(Some("a")));
    // A Listener of the host's that moves the focus on (`n`) goes into the copy as Tab does.
    assert!(inst.key("n", true) && inst.focused() == Some("p"));
    // A `solo` in the copy that hides its q while it has the focus: nothing has it, here too.
    assert_eq!(tab(&mut inst, false), (true, Some("q".into())));
    assert!(inst.set_number("items/0/pick", 2.0));
    inst.advance(0.0);
    assert_eq!(inst.focused(), None);
    assert_eq!(tab(&mut inst, false), (true, Some("a".into())));
    // The list made shorter past the copy the focus is in: nothing has it.
    assert_eq!(tab(&mut inst, true), (false, None));
    assert_eq!((tab(&mut inst, true), tab(&mut inst, true)), ((true, Some("z".into())), (true, Some("q".into()))));
    assert!(inst.set_number("count", 1.0));
    inst.advance(0.0);
    assert_eq!(inst.focused(), None);

    // A scope around the nested artboard whose `edge` is `stop`: past the last copy's q the
    // focus stays there.
    let mut stays = play(&load(&src.replace(r#""canFocus": false }"#, r#""canFocus": false, "edge": "stop" }"#)));
    let order: Vec<_> = (0..6).map(|_| tab(&mut stays, false).1.unwrap_or_default()).collect();
    assert_eq!(order, ["a", "p", "q", "p", "q", "q"]);
    // (And where the last copy has no stop left, a `solo` there hiding them, on the nearest
    // copy before it that has one.)
    let hidden = src
        .replace(r#""canFocus": false }"#, r#""canFocus": false, "edge": "stop" }"#)
        .replace(
            r#"{ "type": "Node", "name": "p", "children": [ { "type": "Focus" } ] },
          { "type": "Node", "solo": 1, "children": [ { "type": "Bind", "source": "pick", "property": "solo" },
            { "type": "Shape", "name": "q","#,
            r#"{ "type": "Node", "solo": 1, "children": [ { "type": "Bind", "source": "pick", "property": "solo" },
            { "type": "Node", "children": [ { "type": "Node", "name": "p", "children": [ { "type": "Focus" } ] },
            { "type": "Shape", "name": "q","#,
        )
        .replace(
            r##"{ "type": "Fill", "color": "#ff0000" }, { "type": "Focus" } ] },
            { "type": "Node" } ] },"##,
            r##"{ "type": "Fill", "color": "#ff0000" }, { "type": "Focus" } ] } ] },
            { "type": "Node" } ] },"##,
        );
    assert_ne!(hidden, src);
    let mut kept = play(&load(&hidden));
    assert!(kept.set_number("items/1/pick", 2.0));
    kept.advance(0.0);
    let order: Vec<_> = (0..4).map(|_| tab(&mut kept, false).1.unwrap_or_default()).collect();
    assert_eq!(order, ["a", "p", "q", "q"]);
}

#[test]
fn arrows_move_the_focus_to_the_nearest_object_that_way() {
    // Four squares in a grid, a b over c d, that can have focus; the right arrow, in the
    // file, moves it right.
    let square = |name: &str, x: u32, y: u32| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "x": {x}, "y": {y}, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#ff0000" }}, {{ "type": "Focus" }} ] }}"##
        )
    };
    let mut inst = play(&load(&format!(
        r#"{{ "type": "Artboard", "width": 60, "height": 60, "children": [ {}, {}, {}, {},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
            {{ "type": "Listener", "event": "keyDown", "key": "ArrowRight", "focus": "right" }} ] }} ] }}"#,
        square("a", 10, 10),
        square("b", 40, 10),
        square("c", 12, 40),
        square("d", 40, 40)
    )));
    // From nothing, the first; then round the grid; nothing that way, it stays.
    assert!(inst.focus_toward(1.0, 0.0) && inst.focused() == Some("a"));
    assert!(inst.key("ArrowRight", true) && inst.focused() == Some("b"));
    assert!(inst.focus_toward(0.0, 1.0) && inst.focused() == Some("d"));
    assert!(inst.focus_toward(-1.0, 0.0) && inst.focused() == Some("c"));
    assert!(inst.focus_toward(0.0, -1.0) && inst.focused() == Some("a"));
    assert!(!inst.focus_toward(-1.0, 0.0) && inst.focused() == Some("a"));
    // Across counts twice: from f, p is 20 on and straight ahead (20), q 10 on and 8 across
    // (26 counted twice, 18 once): p.
    let mut weighed = play(&load(&format!(
        r#"{{ "type": "Artboard", "width": 60, "height": 60, "children": [ {}, {}, {} ] }}"#,
        square("f", 10, 30),
        square("p", 40, 30),
        square("q", 30, 38)
    )));
    assert!(weighed.focus(Some("f")) && weighed.focus_toward(1.0, 0.0) && weighed.focused() == Some("p"));
    // What is not past the focus's edge that way is not that way: a taller one beside it, its
    // middle a little to the right, is not to the right of it.
    let mut menu = play(&load(&format!(
        r##"{{ "type": "Artboard", "width": 60, "height": 60, "children": [ {}, {{ "type": "Shape", "name": "wide", "x": 14, "y": 30,
          "children": [ {{ "type": "Rectangle", "width": 18, "height": 10 }}, {{ "type": "Fill", "color": "#ff0000" }}, {{ "type": "Focus" }} ] }} ] }}"##,
        square("m", 10, 10)
    )));
    assert!(menu.focus(Some("m")) && !menu.focus_toward(1.0, 0.0) && menu.focused() == Some("m"));
    // A scope that keeps Tab in (`stop`) keeps the arrows in too; and the scope that holds the
    // focus is not where an arrow goes.
    let mut trapped = play(&load(&format!(
        r#"{{ "type": "Artboard", "width": 60, "height": 60, "children": [
          {{ "type": "Node", "name": "dialog", "children": [ {{ "type": "Focus", "edge": "stop" }}, {}, {} ] }}, {} ] }}"#,
        square("ok", 10, 10),
        square("cancel", 40, 10),
        square("page", 10, 45)
    )));
    assert!(trapped.focus(Some("ok")) && !trapped.focus_toward(0.0, 1.0) && trapped.focused() == Some("ok"));
    assert!(trapped.focus_toward(1.0, 0.0) && trapped.focused() == Some("cancel"));
}

#[test]
fn key_listeners_react_to_the_keys_the_host_reports() {
    let keys = r##"{ "type": "ViewModel", "children": [
            { "type": "Property", "name": "presses", "valueType": "number" },
            { "type": "Property", "name": "held", "valueType": "bool" },
            { "type": "Property", "name": "any", "valueType": "number" } ] },
          { "type": "Event", "name": "submitted" },
          { "type": "StateMachine", "children": [
            { "type": "Listener", "event": "keyDown", "key": "Enter", "input": "presses", "action": "add", "value": 1, "emit": "submitted" },
            { "type": "Listener", "event": "keyUp", "key": " ", "input": "held", "action": "set", "value": 1 },
            { "type": "Listener", "event": "keyDown", "input": "any", "action": "add", "value": 1 } ] }"##;
    let file = load(&format!(
        r##"{{ "type": "Artboard", "name": "Parent", "width": 10, "height": 10, "children": [
          {{ "type": "Node", "name": "group", "solo": 1, "children": [ {{ "type": "NestedArtboard", "artboard": "Child" }}, {{ "type": "Node" }} ] }}, {keys} ] }},
        {{ "type": "Artboard", "name": "Child", "width": 10, "height": 10, "children": [ {keys} ] }}"##
    ));
    let mut inst = play(&file);
    inst.advance(0.0);
    assert!(!inst.advance(0.0), "settled");
    // The parent's Listener and the nested artboard's both hear Enter; both report the event.
    assert!(inst.key("Enter", true));
    assert_eq!((inst.number("presses"), inst.number("any"), inst.take_events()), (Some(1.0), Some(1.0), vec!["submitted".to_string(); 2]));
    assert!(inst.advance(0.0), "a key a Listener reacted to is a change");
    // Releasing Enter: nothing listens for that. A key nobody names still reaches the any-key Listener.
    assert!(!inst.key("Enter", false) && inst.key("x", true) && !inst.key("x", false));
    assert_eq!((inst.number("presses"), inst.number("any")), (Some(1.0), Some(2.0)));
    // A keyUp Listener hears the release, not the press (the any-key one hears the press).
    assert!(inst.key(" ", true) && inst.number("held") == Some(0.0));
    assert!(inst.key(" ", false) && inst.number("held") == Some(1.0));

    // A nested artboard that a solo hides does not hear keys.
    let hidden = load(&format!(
        r##"{{ "type": "Artboard", "name": "Parent", "width": 10, "height": 10, "children": [
          {{ "type": "Node", "solo": 2, "children": [ {{ "type": "NestedArtboard", "artboard": "Child" }}, {{ "type": "Node" }} ] }} ] }},
        {{ "type": "Artboard", "name": "Child", "width": 10, "height": 10, "children": [ {keys} ] }}"##
    ));
    let mut inst = play(&hidden);
    assert!(!inst.key("Enter", true) && inst.take_events().is_empty());
    // Mistakes are load errors; a key without a name is not a key.
    assert!(!inst.key("", true));
    // (A key Listener with a `target` hears keys while the focus is in it: one without a
    // Focus can never have it.)
    for (bad, said) in [
        (r#""event": "click", "key": "Enter""#, "is for a keyDown or keyUp Listener"),
        (r#""event": "keyDown", "key": """#, "is for a keyDown or keyUp Listener"),
        (r#""event": "keyDown", "target": "n""#, "needs a Focus"),
    ] {
        let src = format!(
            r#"{{ "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Node", "name": "n" }}, {{ "type": "StateMachine", "children": [ {{ "type": "Listener", {bad} }} ] }} ] }} ] }}"#
        );
        let err = File::from_objects(json::compile(&src, &|_| unreachable!()).unwrap()).err().unwrap().0;
        assert!(err.contains(said), "{bad}: {err}");
    }
    // Without a state machine playing there are no Listeners (the Child artboard, not started).
    let mut idle = Instance::new(&file, 1).unwrap();
    assert!(!idle.key("Enter", true));
}

#[test]
fn bones_chain_from_end_to_end_and_ik_reaches_for_a_target() {
    // An arm: `upper` (30 long) from (10, 50), `lower` (20 long) at its end, a `hand` Node
    // at the far end of `lower`, and a `sleeve` Shape riding on `upper`.
    let arm = |pose: &str, constraint: &str, target: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 120, "height": 120, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mix", "valueType": "number", "value": 1 }} ] }},
              {{ "type": "Node", "name": "goal", {target} }},
              {{ "type": "Bone", "name": "upper", "x": 10, "y": 50, "length": 30, {pose} "children": [
                {{ "type": "Shape", "name": "sleeve", "x": 15, "children": [ {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
                {{ "type": "Bone", "name": "lower", "length": 20, "rotation": 90, "children": [
                  {{ "type": "Node", "name": "hand", "x": 20 }} {constraint} ] }} ] }} ] }}"##
        ))
    };
    let at = |inst: &Instance, name: &str| {
        let m = inst.world_matrix(object(inst.file(), name)).unwrap();
        ((m.tx * 10.0).round() / 10.0, (m.ty * 10.0).round() / 10.0)
    };
    let ik = |bones: u32| {
        format!(
            r#", {{ "type": "Constraint", "constrain": "ik", "target": "goal", "bones": {bones}, "children": [ {{ "type": "Bind", "source": "mix", "property": "strength" }} ] }}"#
        )
    };

    // No constraint: the lower bone starts where the upper one ends, and points down.
    let inst = play(&arm("", "", r#""x": 0, "y": 0"#));
    assert_eq!((at(&inst, "lower"), at(&inst, "hand"), at(&inst, "sleeve")), ((40.0, 50.0), (40.0, 70.0), (25.0, 50.0)));
    let turned = play(&arm(r#""rotation": 90,"#, "", r#""x": 0, "y": 0"#));
    assert_eq!((at(&turned, "lower"), at(&turned, "hand")), ((10.0, 80.0), (-10.0, 80.0)), "the whole arm turns with the upper bone");

    // Two bones reach a target within their span (50): the hand lands on it, and what
    // rides on the upper bone went with it.
    let mut inst = play(&arm("", &ik(2), r#""x": 30, "y": 20"#));
    let (hand, sleeve) = (at(&inst, "hand"), at(&inst, "sleeve"));
    assert!((hand.0 - 30.0).abs() < 0.5 && (hand.1 - 20.0).abs() < 0.5, "{hand:?}");
    assert!(sleeve != (25.0, 50.0) && ((sleeve.0 - 10.0).hypot(sleeve.1 - 50.0) - 15.0).abs() < 0.1, "still 15 along the upper bone: {sleeve:?}");
    assert!(pixels(&mut inst)(sleeve.0 as u32, sleeve.1 as u32)[3] > 0, "and is drawn there");
    assert!(!inst.advance(0.1), "a solved pose settles");
    // With `invert` the elbow is on the other side of the line from the shoulder to the target, and the hand still there.
    let side = |inst: &Instance| {
        let (elbow, hand) = (at(inst, "lower"), at(inst, "hand"));
        ((elbow.0 - 10.0) * (hand.1 - 50.0) - (elbow.1 - 50.0) * (hand.0 - 10.0)).signum()
    };
    let other = play(&arm("", &ik(2).replacen(r#""bones": 2,"#, r#""bones": 2, "invert": true,"#, 1), r#""x": 30, "y": 20"#));
    assert!(
        side(&other) == -side(&inst) && (at(&other, "hand").0 - 30.0).abs() < 0.5 && (at(&other, "hand").1 - 20.0).abs() < 0.5,
        "{:?}",
        at(&other, "lower")
    );
    // Strength blends the pose in; at 0 the arm is as animated.
    inst.set_number("mix", 0.0);
    inst.advance(0.0);
    assert_eq!(at(&inst, "hand"), (40.0, 70.0));
    inst.set_number("mix", 0.5);
    inst.advance(0.0);
    let half = at(&inst, "hand");
    assert!(half != (40.0, 70.0) && (half.0 - 30.0).abs() + (half.1 - 20.0).abs() > 1.0, "part of the way: {half:?}");

    // Out of reach, the arm points straight at the target.
    let far = at(&play(&arm("", &ik(2), r#""x": 210, "y": 50"#)), "hand");
    assert!((far.0 - 60.0).abs() < 0.5 && (far.1 - 50.0).abs() < 0.5, "{far:?}");
    // One bone: only the lower bone turns (toward a target straight above its start).
    let inst = play(&arm("", &ik(1), r#""x": 40, "y": 0"#));
    assert_eq!((at(&inst, "lower"), at(&inst, "hand")), ((40.0, 50.0), (40.0, 30.0)));
    // Every target within reach is reached, whichever way the arm has to fold: on the
    // line of the upper bone, at the elbow's place, close to the shoulder. (An iterating
    // solver stalls on the first two.)
    for goal in [(45, 50), (40, 50), (20, 50), (10, 20), (30, 90), (55, 55), (-20, 30)] {
        let hand = at(&play(&arm("", &ik(2), &format!(r#""x": {}, "y": {}"#, goal.0, goal.1))), "hand");
        assert!((hand.0 - goal.0 as f32).abs() < 0.3 && (hand.1 - goal.1 as f32).abs() < 0.3, "{goal:?}: {hand:?}");
    }
    // A longer chain: four bones of 20, straight, reach anywhere within 80.
    let tail = |goal: (i32, i32)| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 200, "children": [
              {{ "type": "Node", "name": "goal", "x": {}, "y": {} }},
              {{ "type": "Bone", "x": 100, "y": 100, "length": 20, "children": [ {{ "type": "Bone", "length": 20, "children": [
                {{ "type": "Bone", "length": 20, "children": [ {{ "type": "Bone", "length": 20, "children": [
                  {{ "type": "Node", "name": "end", "x": 20 }},
                  {{ "type": "Constraint", "constrain": "ik", "target": "goal", "bones": 4 }} ] }} ] }} ] }} ] }} ] }}"##,
            goal.0, goal.1
        ));
        at(&play(&file), "end")
    };
    for goal in [(150, 100), (100, 30), (60, 140), (110, 105), (100, 100)] {
        let end = tail(goal);
        assert!((end.0 - goal.0 as f32).abs() < 0.3 && (end.1 - goal.1 as f32).abs() < 0.3, "{goal:?}: {end:?}");
    }
    // A bone without a length has nothing to point with: it is left alone, and the
    // chain above it still solves.
    let stub = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Node", "name": "goal", "x": 40, "y": 30 },
          { "type": "Bone", "name": "upper", "x": 10, "y": 50, "length": 30, "children": [
            { "type": "Bone", "name": "wrist", "rotation": 33, "children": [ { "type": "Constraint", "constrain": "ik", "target": "goal" } ] } ] } ] }"##,
    );
    let inst = play(&stub);
    let wrist = inst.world_matrix(object(inst.file(), "wrist")).unwrap();
    let upper = inst.world_matrix(object(inst.file(), "upper")).unwrap();
    assert!((upper.b.atan2(upper.a).to_degrees() + 33.69).abs() < 0.05, "the upper bone points at the target");
    assert!((wrist.b.atan2(wrist.a).to_degrees() - (33.0 - 33.69)).abs() < 0.05, "the wrist keeps its own rotation");
    // An `ik` Constraint anywhere but in a Bone is a mistake, said at load.
    let misplaced = json::compile(
        r#"{ "children": [ { "type": "Artboard", "children": [ { "type": "Node", "name": "n", "children": [ { "type": "Constraint", "constrain": "ik", "target": "n" } ] } ] } ] }"#,
        &|_| unreachable!(),
    );
    assert!(File::from_objects(misplaced.unwrap()).err().unwrap().0.contains("goes inside the Bone"));
    // In a mirrored arm the bones still turn the right way.
    let mirrored = at(&play(&arm(r#""scaleY": -1,"#, &ik(2), r#""x": 30, "y": 20"#)), "hand");
    assert!((mirrored.0 - 30.0).abs() < 0.5 && (mirrored.1 - 20.0).abs() < 0.5, "{mirrored:?}");
}

#[test]
fn skinned_paths_bend_with_their_bones() {
    // Two bones in a line from (10, 60), 50 long each, and a strip drawn along them. Its
    // ends are held by one bone each and the middle by both. `skins` is the Path's children.
    let strip = |d: &str, skins: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 120, "height": 120, "children": [
              {{ "type": "Bone", "name": "upper", "x": 10, "y": 60, "length": 50, "children": [ {{ "type": "Bone", "name": "lower", "length": 50 }} ] }},
              {{ "type": "Shape", "name": "strip", "x": 5, "children": [
                {{ "type": "Path", "name": "outline", "x": -5, "d": "{d}", "children": [ {skins} ] }},
                {{ "type": "Fill", "color": "#ff0000" }} ] }},
              {{ "type": "Animation", "name": "bend", "children": [
                {{ "type": "Track", "target": "lower", "property": "rotation", "children": [ {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 60, "value": 90 }} ] }} ] }} ] }}"##
        )
    };
    let skin = |bone: &str, weights: &str| format!(r#"{{ "type": "Skin", "target": "{bone}", "weights": "{weights}" }}"#);
    let d = "M10 55 L60 55 L110 55 L110 65 L60 65 L10 65 Z";
    let file = load(&strip(d, &format!("{}, {}", skin("upper", "1 0.5 0 0 0.5 1"), skin("lower", "0 0.5 1 1 0.5 0"))));
    let bounds = |inst: &Instance| inst.bounds(object(inst.file(), "strip")).unwrap().map(|v| (v * 10.0).round() / 10.0);

    // In the pose the document describes, the path is as it was drawn.
    let mut inst = play(&file);
    assert_eq!(bounds(&inst), [10.0, 55.0, 110.0, 65.0]);
    assert!(pixels(&mut inst)(100, 60)[3] > 0);
    // The lower bone turns down: its end of the strip goes with it, the far end stays, and
    // the middle, held by both, lands between where each bone would take it.
    inst.advance(1.0);
    assert_eq!(bounds(&inst), [10.0, 55.0, 65.0, 110.0]);
    let at = pixels(&mut inst);
    assert!(at(60, 100)[3] > 0 && at(30, 60)[3] > 0 && at(100, 60)[3] == 0, "drawn where the bones are now");
    // Half-way through the turn the strip is half-way too (it is not drawn from a stale outline).
    let mut half = play(&file);
    half.advance(0.5);
    let b = bounds(&half);
    assert!(b[2] > 70.0 && b[2] < 110.0 && b[3] > 70.0 && b[3] < 110.0, "{b:?}");

    // One weight per point, and a curve has three points.
    let compiled = |d: &str, skins: &str| json::compile(&format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, strip(d, skins)), &|_| unreachable!());
    let refused = |d: &str, skins: &str| File::from_objects(compiled(d, skins).unwrap()).err().map(|e| e.0).unwrap_or_default();
    assert!(refused(d, &skin("upper", "1 0")).contains("which has 6"));
    assert!(refused(d, &skin("upper", "1 1 1 1 1 x")).contains("one number from 0 to 1 per point"));
    // Without weights a bone holds every point alike: the whole strip turns with `lower`, about (60, 60).
    let mut rigid = play(&File::from_objects(compiled(d, r#"{ "type": "Skin", "target": "lower" }"#).unwrap()).unwrap());
    rigid.advance(1.0);
    assert_eq!(bounds(&rigid), [55.0, 10.0, 65.0, 110.0]);
    assert_eq!(refused("M0 0 C1 1 2 2 3 3 Z", &skin("upper", "1 1 1 1")), "");
    assert!(refused("M0 0 C1 1 2 2 3 3 Z", &skin("upper", "1 1")).contains("which has 4"));
    // Bound when the upper bone was 30 higher than the document has it (`bind`: from the
    // path's space then into the bone's, which was at (10, 30)), the strip is drawn 30
    // lower than its points say, at rest; and goes with the bone from there.
    let bound = r#"{ "type": "Skin", "target": "upper", "bind": "1 0 0 1 -10 -30" }"#;
    let inst = play(&File::from_objects(compiled(d, bound).unwrap()).unwrap());
    assert_eq!(bounds(&inst), [10.0, 85.0, 110.0, 95.0]);
    assert!(refused(d, r#"{ "type": "Skin", "target": "upper", "bind": "1 0 0 1" }"#).contains("`bind` takes six numbers"));
    // (`auto` weights are worked out in the document's pose: with a `bind`, they are written out.)
    let auto = json::compile(
        &format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, strip(d, r#"{ "type": "Skin", "target": "upper", "weights": "auto", "bind": "1 0 0 1 0 0" }"#)),
        &|_| unreachable!(),
    );
    assert!(auto.err().is_some_and(|e| e.0.contains("a Skin with `bind` takes its `weights` written out")));
    // Weights are from 0 to 1, and are checked before the Skin has a target.
    assert!(refused(d, &skin("upper", "1 1 1 1 1 -1")).contains("from 0 to 1"));
    assert!(refused(d, r#"{ "type": "Skin", "weights": "1 2 x" }"#).contains("from 0 to 1"));
    assert_eq!(refused(d, r#"{ "type": "Skin", "weights": "1 1 1 1 1 1" }"#), "", "not bound yet");

    // `"weights": "auto"` is worked out when the source is compiled: a point is held by
    // each bone the more the nearer the bone's line is. The strip's ends are 5 from their
    // own bone and about 50 from the other's nearest end (99 to 1), its middle 5 from both.
    let weights_of = |source: &str| {
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {source} ] }}"#), &|_| unreachable!()).unwrap();
        let skins = objects.iter().filter(|o| o.type_key == zuri_core::schema::t::SKIN);
        skins.map(|o| o.str(zuri_core::schema::p::WEIGHTS).unwrap_or("none").to_string()).collect::<Vec<_>>()
    };
    let autos = format!("{}, {}", skin("upper", "auto"), skin("lower", "auto"));
    assert_eq!(weights_of(&strip(d, &autos)), ["0.99 0.5 0.01 0.01 0.5 0.99", "0.01 0.5 0.99 0.99 0.5 0.01"]);
    // (Where the Path is, is where its points are: the same strip written 5 to the left in a Path 5 to the right.)
    let moved = strip("M5 55 L55 55 L105 55 L105 65 L55 65 L5 65 Z", &autos).replace(r#""name": "outline", "x": -5"#, r#""name": "outline", "x": 0"#);
    assert_eq!(weights_of(&moved), weights_of(&strip(d, &autos)));
    // And the strip bends as it does with weights written by hand, to within what 0.99 is short of 1.
    let mut bent = play(&load(&strip(d, &autos)));
    bent.advance(1.0);
    let b = bounds(&bent);
    assert!((b[0] - 10.0).abs() < 1.0 && (b[1] - 55.0).abs() < 1.0 && (b[2] - 65.0).abs() < 1.0 && (b[3] - 110.0).abs() < 1.0, "{b:?}");
    // One `auto` Skin alone holds every point wholly, and one with no bone yet has no
    // weights. Beside one written by hand, or one with none, `auto` is refused: its
    // numbers are shares, and the other's are no part of the sharing.
    assert_eq!(weights_of(&strip(d, &skin("lower", "auto"))), ["1 1 1 1 1 1"]);
    assert_eq!(weights_of(&strip(d, r#"{ "type": "Skin", "weights": "auto" }"#)), ["none"]);
    for other in [skin("upper", "1 0.5 0 0 0.5 1"), r#"{ "type": "Skin", "target": "upper" }"#.to_string()] {
        let mixed = format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, strip(d, &format!("{other}, {}", skin("lower", "auto"))));
        let why = json::compile(&mixed, &|_| unreachable!()).unwrap_err().0;
        assert!(why.contains(r#"Path "outline": its Skins are all"#), "{why}");
    }
    // The pose is the one the Path is bound in, before Constraints: with the lower bone
    // made to reach for a hand under the elbow, the weights are what they were.
    let reaching = strip(d, &autos)
        .replace(
            r#""name": "lower", "length": 50"#,
            r#""name": "lower", "length": 50, "children": [ { "type": "Constraint", "constrain": "ik", "target": "hand" } ]"#,
        )
        .replace(r#"{ "type": "Shape", "name": "strip""#, r#"{ "type": "Node", "name": "hand", "x": 60, "y": 110 }, { "type": "Shape", "name": "strip""#);
    assert!(reaching.contains("ik") && reaching.contains("hand"));
    assert_eq!(weights_of(&reaching), weights_of(&strip(d, &autos)));
    // (Only the artboards that have such a Skin are looked at: one beside them that could
    // not be made by itself, a list of 5000, does not stop the build.)
    let beside = format!(
        r#"{}, {{ "type": "Artboard", "name": "Many", "children": [ {{ "type": "NestedArtboard", "name": "rows", "artboard": "Dot", "count": 5000 }} ] }}, {{ "type": "Artboard", "name": "Dot" }}"#,
        strip(d, &autos)
    );
    assert_eq!(weights_of(&beside).len(), 2);
    // (A Path so far off that no bone is near is shared out evenly.)
    let far = strip(d, &autos).replace(r#""name": "outline", "x": -5"#, r#""name": "outline", "x": 1e20"#);
    assert_eq!(weights_of(&far), ["0.5 0.5 0.5 0.5 0.5 0.5"; 2]);
    // (A Path's points are shared out among its own Skins, not those of the Path beside it.)
    let second = format!(
        r##"{{ "type": "Path", "d": "M10 70 L110 70 L110 75 Z", "children": [ {} ] }}, {{ "type": "Fill", "color": "#ff0000" }}"##,
        skin("lower", "auto")
    );
    let two = strip(d, &autos).replace(r##"{ "type": "Fill", "color": "#ff0000" }"##, &second);
    assert_eq!(weights_of(&two), ["0.99 0.5 0.01 0.01 0.5 0.99", "0.01 0.5 0.99 0.99 0.5 0.01", "1 1 1"]);
    // (A curve has three points, and each gets its weight: its two handles and its end.)
    let curved = weights_of(&strip("M10 55 C30 55 40 55 60 55 L110 60 Z", &autos));
    assert_eq!(curved[0].split(' ').count(), 5, "{curved:?}");
    let both = format!("{}, {}", skin("upper", "1 0.5 0 0 0.5 1"), skin("lower", "0 0.5 1 1 0.5 0"));
    // The scene with one piece of its source swapped for another.
    let scene = |skins: &str, from: &str, to: &str| load(&strip(d, skins).replacen(from, to, 1));
    // A Constraint that follows the strip's outline reads it as the bones have it now,
    // whether or not a frame was drawn in between.
    let rider = r#"{ "type": "Node", "name": "rider", "children": [ { "type": "Constraint", "constrain": "followPath", "target": "strip", "position": 0.3 } ] }, { "type": "Animation""#;
    let followed = scene(&both, r#"{ "type": "Animation""#, rider);
    let (mut drawn, mut fresh) = (play(&followed), play(&followed));
    for _ in 0..4 {
        let _ = pixels(&mut drawn); // a frame is drawn
        drawn.advance(0.25);
    }
    fresh.advance(1.0);
    let rider_at = |inst: &Instance| inst.world_matrix(object(inst.file(), "rider")).map(|m| (m.tx.round(), m.ty.round()));
    assert_eq!(rider_at(&drawn), rider_at(&fresh));
    assert_ne!(rider_at(&fresh), rider_at(&play(&followed)), "it moved with the bend");
    // A point that a keyed `d` adds is held too, when the bone holds every point alike.
    let longer = r#"{ "type": "Track", "target": "outline", "property": "d", "children": [ { "type": "Key", "frame": 0, "textValue": "M10 55 L60 55 L110 55 L110 65 L60 65 L10 65 L10 60 Z" } ] }, { "type": "Track", "target": "lower""#;
    let mut keyed = play(&scene(r#"{ "type": "Skin", "target": "lower" }"#, r#"{ "type": "Track", "target": "lower""#, longer));
    keyed.advance(1.0);
    assert_eq!(bounds(&keyed), [55.0, 10.0, 65.0, 110.0]);
    // A bone with no size in the document's pose cannot hold anything: the strip stays as drawn.
    let flat = play(&scene(&both, r#""name": "upper","#, r#""name": "upper", "scaleX": 0,"#));
    assert_eq!(bounds(&flat), [10.0, 55.0, 110.0, 65.0]);

    // What holds a path is a Bone.
    assert!(compiled(d, &skin("strip", "1 1 1 1 1 1")).unwrap_err().0.contains("Bone"));
}

#[test]
fn elastic_keys_swing_past_the_next_key_and_land_on_it() {
    // `dot` goes from 0 to 100 in a second; `key` is what the first Key says about how.
    let at = |key: &str, seconds: f32| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 20, "children": [
              {{ "type": "Shape", "name": "dot" }},
              {{ "type": "Animation", "name": "move", "fps": 60, "duration": 60, "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [
                  {{ "type": "Key", "frame": 0, "value": 0, {key} }}, {{ "type": "Key", "frame": 60, "value": 100 }} ] }} ] }} ] }}"##
        )));
        inst.advance(seconds);
        (x_of(&inst, "dot") * 10.0).round() / 10.0
    };
    // As it comes, Rive's curve (`ElasticEase`): one swing takes half the way (`period`
    // 0.5), so a quarter of the way in it is furthest past the end, by 2^-2.5 of the
    // distance; then under it, and there at the end.
    let elastic = r#""interp": "elastic""#;
    assert_eq!((at(elastic, 0.25), at(elastic, 0.5), at(elastic, 1.0)), (117.7, 96.9, 100.0));
    // `amplitude` 2 and `period` 0.3, swinging on leaving: as Rive's easeIn.
    assert_eq!(at(r#""interp": "elasticIn", "amplitude": 2, "period": 0.3"#, 0.75), 35.4);
    // Both ways is half the distance each: the middle is the middle, and a swing still
    // takes `period` of half the way (Rive's period of 1 over all of it).
    let both = r#""interp": "elasticInOut""#;
    assert_eq!((at(both, 0.5), at(both, 0.25)), (50.0, -1.6));
    // A period of 0 is 0.5, as Rive's; an amplitude under 1 swings less after its first
    // quarter swing, as Rive's.
    assert_eq!(at(r#""interp": "elastic", "period": 0"#, 0.25), 117.7);
    assert_eq!((at(r#""interp": "elastic", "amplitude": 0.5"#, 0.1), at(elastic, 0.1)), (90.7, 84.5));
    // At a key's own time it has its own value, as Rive's, however far its swing reaches
    // (2^-10 of 1000 is most of the way).
    let mut swung = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 20, "children": [ { "type": "Shape", "name": "dot" },
          { "type": "Animation", "fps": 60, "duration": 60, "children": [ { "type": "Track", "target": "dot", "property": "x", "children": [
            { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 30, "value": 100, "interp": "elasticIn", "amplitude": 1000 },
            { "type": "Key", "frame": 60, "value": 0 } ] } ] } ] }"##,
    ));
    swung.advance(0.5);
    assert_eq!(x_of(&swung, "dot"), 100.0);

    // A Transition's cross-fade has nothing to swing past: the compiler says which it takes.
    let fade = r#"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [ { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
      { "type": "State", "name": "a", "children": [ { "type": "Transition", "to": "a", "interp": "elastic" } ] } ] } ] } ] } ] }"#;
    let error = json::compile(fade, &|_| unreachable!()).expect_err("refused").to_string();
    assert!(error.contains("expected one of: linear, hold, cubic, got"), "{error}");
}

#[test]
fn joysticks_scrub_an_animation_on_each_axis() {
    // `dot` goes from x 10 to 110 in `across` and from y 20 to 80 in `down` (60 frames
    // each). The joystick's handleX scrubs the first and its handleY the second; `h` in
    // the view model is bound to handleX, `seen` reads `dot`'s x back, and `sweep` keys
    // handleY from -1 to 1 in a second. `first` goes before the other animations.
    let scene = |stick: &str, first: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 120, "height": 100, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [
                {{ "type": "Property", "name": "h", "valueType": "number" }}, {{ "type": "Property", "name": "seen", "valueType": "number" }} ] }},
              {{ "type": "Shape", "name": "dot", "x": 1, "y": 2, "children": [
                {{ "type": "Ellipse", "width": 4, "height": 4 }}, {{ "type": "Bind", "source": "seen", "property": "x", "direction": "toSource" }} ] }},
              {first}
              {{ "type": "Animation", "name": "across", "fps": 60, "duration": 60, "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [ {{ "type": "Key", "frame": 0, "value": 10 }}, {{ "type": "Key", "frame": 60, "value": 110 }} ] }} ] }},
              {{ "type": "Animation", "name": "down", "duration": 60, "children": [
                {{ "type": "Track", "target": "dot", "property": "y", "children": [ {{ "type": "Key", "frame": 0, "value": 20 }}, {{ "type": "Key", "frame": 60, "value": 80 }} ] }} ] }},
              {{ "type": "Joystick", "name": "stick", {stick} "children": [ {{ "type": "Bind", "source": "h", "property": "handleX" }} ] }} ] }}"##
        ))
    };
    let sweep = r#"{ "type": "Animation", "name": "sweep", "fps": 60, "duration": 60, "children": [
      { "type": "Track", "target": "stick", "property": "handleY", "children": [ { "type": "Key", "frame": 0, "value": -1 }, { "type": "Key", "frame": 60, "value": 1 } ] } ] },"#;
    let at = |inst: &Instance| {
        let m = inst.world_matrix(object(inst.file(), "dot")).unwrap();
        (m.tx.round(), m.ty.round())
    };
    let both = r#""xAnimation": "across", "yAnimation": "down","#;

    // Steered through the view model. The animations a joystick scrubs are poses, so
    // nothing plays of itself: a handle at rest (0, 0) is the middle of both.
    let mut inst = play(&scene(both, ""));
    assert_eq!(at(&inst), (60., 50.));
    // 1 is the animation's end, -1 its start, and beyond is held there. A Property bound
    // to what the joystick poses has the posed value in the same frame.
    for (h, x) in [(1.0, 110.), (-1.0, 10.), (0.5, 85.), (7.0, 110.)] {
        inst.set_number("h", h);
        inst.advance(0.0);
        assert_eq!((at(&inst), inst.number("seen")), ((x, 50.), Some(x)), "h = {h}");
    }
    assert!(!inst.advance(0.1), "a joystick that is not moved leaves the scene settled");
    // Inverted, a handle runs its animation the other way: the one that is, not the other
    // (`sweep` takes handleY to 0.5 in three quarters of a second: `down` is at 65, or at 35).
    for (invert, to) in [(r#""invertX": true,"#, (10., 65.)), (r#""invertY": true,"#, (110., 35.)), (r#""invertX": true, "invertY": true,"#, (10., 35.))] {
        let mut turned = play(&scene(&format!("{both} {invert}"), sweep));
        turned.set_number("h", 1.0);
        turned.advance(0.75);
        assert_eq!(at(&turned), to, "{invert}");
    }
    // One of its animations played on purpose (a timeline being edited, say) is left to
    // play; the other axis goes on posing.
    // (The handle is at the animation's start, where the joystick would hold `dot` at 10.)
    inst.set_number("h", -1.0);
    inst.play_animation(0);
    inst.advance(0.5);
    assert_eq!(at(&inst), (60., 50.));
    inst.advance(0.5);
    assert_eq!(at(&inst), (110., 50.));

    // Keyed: the animation that plays moves the handle, and the joystick poses after it.
    let mut inst = play(&scene(both, sweep));
    assert_eq!(at(&inst), (60., 20.));
    inst.advance(0.5);
    assert_eq!(at(&inst), (60., 50.));
    inst.advance(0.5);
    assert_eq!(at(&inst), (60., 80.));

    // One axis is enough: the other leaves the scene alone (y stays where the document
    // put it; nothing is played here, or `down`, which no joystick scrubs now, would be).
    let mut inst = Instance::new(&scene(r#""xAnimation": "across","#, ""), 0).unwrap();
    inst.set_number("h", -1.0);
    inst.advance(0.0);
    assert_eq!(at(&inst), (10., 2.));

    // A handle that overflows (3e38 x 3e38) into an animation without length asks for a
    // frame that is not a number: the first key stands in.
    let mut inst = play(&load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "h", "valueType": "number", "value": 3e38 } ] },
          { "type": "Shape", "name": "dot" },
          { "type": "Animation", "name": "still", "duration": 0, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 3 }, { "type": "Key", "frame": 10, "value": 9 } ] } ] },
          { "type": "Joystick", "xAnimation": "still", "children": [ { "type": "Bind", "source": "h", "property": "handleX", "mul": 3e38 } ] } ] }"##,
    ));
    inst.advance(0.0);
    assert_eq!(at(&inst).0, 3.);

    // An animation that a joystick scrubs cannot move a joystick's handle: it would chase itself.
    let chasing = format!(
        r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [ {sweep}
          {{ "type": "Joystick", "name": "stick", "xAnimation": "sweep" }} ] }} ] }}"##
    );
    let objects = json::compile(&chasing, &|_| unreachable!()).unwrap();
    let error = File::load(&format::write(&objects, 0).unwrap()).err().expect("refused");
    assert!(error.to_string().contains("cannot move a Joystick's handle"), "{error}");

    // A handle that follows an object: where `knob` is in the stick's box is where the handle
    // is. The box is 80 by 40 about (100, 100), so 60 to 140 across and 80 to 120 down; `knob`
    // is at (55, 45) in a frame at (10, 0) twice the size: (120, 90) on the artboard, three
    // quarters of the way across (0.5) and a quarter of the way down (-0.5). `kx` is its x,
    // and `fx` the frame's (a Bind puts it at 10: the handle is where things are in the step
    // that moves them, not where they were when last drawn).
    let steered = |stick: &str| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 200, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "hx", "valueType": "number" }}, {{ "type": "Property", "name": "hy", "valueType": "number" }},
                {{ "type": "Property", "name": "kx", "valueType": "number", "value": 55 }}, {{ "type": "Property", "name": "fx", "valueType": "number", "value": 10 }} ] }},
              {{ "type": "Node", "name": "frame", "scaleX": 2, "scaleY": 2, "children": [ {{ "type": "Bind", "source": "fx", "property": "x" }},
                {{ "type": "Node", "name": "knob", "y": 45, "children": [ {{ "type": "Bind", "source": "kx", "property": "x" }} ] }} ] }},
              {{ "type": "Shape", "name": "dot", "children": [ {{ "type": "Ellipse", "width": 4, "height": 4 }} ] }},
              {{ "type": "Animation", "name": "across", "fps": 60, "duration": 60, "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [ {{ "type": "Key", "frame": 0, "value": 10 }}, {{ "type": "Key", "frame": 60, "value": 110 }} ] }} ] }},
              {{ "type": "Joystick", "name": "stick", "handleSource": "knob", "x": 100, "y": 100, {stick} "children": [
                {{ "type": "Bind", "source": "hx", "property": "handleX", "direction": "toSource" }}, {{ "type": "Bind", "source": "hy", "property": "handleY", "direction": "toSource" }} ] }} ] }}"##
        )));
        inst.advance(0.0);
        inst
    };
    let handle = |inst: &Instance| (inst.number("hx").unwrap(), inst.number("hy").unwrap());
    let boxed = r#""xAnimation": "across", "width": 80, "height": 40,"#;
    let mut inst = steered(boxed);
    // (And the animation is posed by it in the same advance: three quarters of the way from 10 to 110.)
    assert_eq!((handle(&inst), x_of(&inst, "dot")), ((0.5, -0.5), 85.0));
    // No further than the edges, wherever the object goes.
    for (kx, hx) in [(95.0, 1.0), (25.0, -1.0), (45.0, 0.0)] {
        inst.set_number("kx", kx);
        inst.advance(0.0);
        assert_eq!(handle(&inst), (hx, -0.5), "knob at {kx}");
    }
    // What the handle is bound to has it in that same advance, also where no animation is
    // scrubbed (a Joystick that only reports where its handle is).
    let mut plain = steered(r#""width": 80, "height": 40,"#);
    plain.set_number("fx", 30.0);
    plain.advance(0.0);
    assert_eq!(handle(&plain), (1.0, -0.5));
    // The box from its corner (`originX` / `originY` 0): 100 to 180 across and 100 to 140
    // down, so the knob is a quarter of the way across and above the top.
    assert_eq!(handle(&steered(r#""width": 80, "height": 40, "originX": 0, "originY": 0,"#)), (-0.5, -1.0));
    // An axis the box has no size along is left as it is: a slider has one.
    assert_eq!(handle(&steered(r#""width": 80,"#)), (0.5, 0.0));
    // (What the handle follows is where its parent puts it: a Bone at the far end of the one it is in.)
    let mut boned = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 200, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "hx", "valueType": "number" } ] },
          { "type": "Bone", "y": 90, "length": 30, "children": [ { "type": "Bone", "name": "tip", "x": 90 } ] },
          { "type": "Joystick", "handleSource": "tip", "x": 100, "y": 100, "width": 80, "children": [ { "type": "Bind", "source": "hx", "property": "handleX", "direction": "toSource" } ] } ] }"##,
    ));
    boned.advance(0.0);
    assert_eq!(boned.number("hx"), Some(0.5));
    // It is where the object is placed that counts, with all that is done to it: a row of a
    // Layout that scrolls (its middle at 10 down, then 5 further up), and a knob that a
    // Constraint of its own puts somewhere else than its `x` / `y` say. Both in the advance
    // that moves them. (The box is 100 tall from the top, and 80 by 40 about (100, 100).)
    let mut listed = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 200, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "hy", "valueType": "number" }, { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Layout", "width": 100, "height": 50, "flow": "column", "scroll": true, "children": [ { "type": "Bind", "source": "pos", "property": "scrolled" },
            { "type": "Shape", "name": "row", "children": [ { "type": "Rectangle", "width": 100, "height": 20 } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 80 } ] } ] },
          { "type": "Joystick", "handleSource": "row", "y": 50, "height": 100, "children": [ { "type": "Bind", "source": "hy", "property": "handleY", "direction": "toSource" } ] } ] }"##,
    ));
    listed.advance(0.0);
    assert_eq!(listed.number("hy"), Some(-0.8));
    listed.set_number("pos", 5.0);
    listed.advance(0.0);
    assert_eq!(listed.number("hy"), Some(-0.9));
    let mut held = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 200, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "hx", "valueType": "number" } ] },
          { "type": "Node", "name": "lead", "x": 120, "y": 90 },
          { "type": "Node", "name": "knob", "children": [ { "type": "Constraint", "constrain": "translation", "target": "lead" } ] },
          { "type": "Joystick", "handleSource": "knob", "x": 100, "y": 100, "width": 80, "children": [ { "type": "Bind", "source": "hx", "property": "handleX", "direction": "toSource" } ] } ] }"##,
    ));
    held.advance(0.0);
    assert_eq!(held.number("hx"), Some(0.5));
    // And what one Joystick's pose moves, another's handle follows in the same advance: `first`
    // (steered through `h`) puts `aim` from 60 to 140 across, which is the box of `second`.
    let mut chained = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 200, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "h", "valueType": "number" }, { "type": "Property", "name": "hx", "valueType": "number" } ] },
          { "type": "Node", "name": "aim" },
          { "type": "Animation", "name": "sweep", "duration": 60, "children": [
            { "type": "Track", "target": "aim", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 60 }, { "type": "Key", "frame": 60, "value": 140 } ] } ] },
          { "type": "Joystick", "name": "first", "xAnimation": "sweep", "children": [ { "type": "Bind", "source": "h", "property": "handleX" } ] },
          { "type": "Joystick", "name": "second", "handleSource": "aim", "x": 100, "width": 80, "children": [ { "type": "Bind", "source": "hx", "property": "handleX", "direction": "toSource" } ] } ] }"##,
    ));
    chained.set_number("h", 0.5);
    chained.advance(0.0);
    assert_eq!(chained.number("hx"), Some(0.5));

    // The animation it scrubs cannot move what the handle follows, or what that is in: the
    // handle would chase itself, as one that the animation keyed would.
    let chased = |target: &str, property: &str| {
        let scene = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [
              {{ "type": "Node", "name": "frame", "children": [ {{ "type": "Bone", "name": "arm", "length": 5, "children": [ {{ "type": "Bone", "name": "knob" }} ] }} ] }}, {{ "type": "Node", "name": "other" }},
              {{ "type": "Animation", "name": "across", "duration": 60, "children": [
                {{ "type": "Track", "target": "{target}", "property": "{property}", "children": [ {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 60, "value": 9 }} ] }} ] }},
              {{ "type": "Joystick", "handleSource": "knob", "xAnimation": "across", "width": 10 }} ] }} ] }}"##
        );
        json::compile(&scene, &|_| unreachable!()).and_then(File::from_objects).err().map(|e| e.0).unwrap_or_default()
    };
    let refused = |target: &str, property: &str| chased(target, property).contains("cannot move what its handle follows");
    assert!(refused("knob", "x") && refused("frame", "y") && refused("frame", "rotation") && refused("arm", "length") && refused("arm", "scaleX"));
    // (Nor what the Joystick is in, which carries its box; a Joystick with nothing to follow
    // has no box to carry.)
    let held = |source: &str| {
        let scene = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Node", "name": "knob" }},
              {{ "type": "Animation", "name": "across", "duration": 60, "children": [
                {{ "type": "Track", "target": "frame", "property": "x", "children": [ {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 60, "value": 9 }} ] }} ] }},
              {{ "type": "Node", "name": "frame", "children": [ {{ "type": "Joystick", {source} "xAnimation": "across", "width": 10 }} ] }} ] }} ] }}"##
        );
        json::compile(&scene, &|_| unreachable!()).and_then(File::from_objects).err().map(|e| e.0).unwrap_or_default()
    };
    assert!(held(r#""handleSource": "knob","#).contains("nor what the Joystick is in"), "{}", held(r#""handleSource": "knob","#));
    assert_eq!(held(""), "");
    // (Its own turn and size move it nowhere, nor does anything of an object it is not in.)
    assert_eq!([chased("other", "x"), chased("knob", "rotation"), chased("knob", "scaleY"), chased("knob", "length")], ["", "", "", ""]);
    // In a group, its box is in the group's space, and goes with it: here in `frame` (twice
    // the size, at `fx`), about (45, 45) there and 40 by 20, as `knob` is at (55, 45) in it:
    // three quarters of the way across and half way down, wherever the frame goes.
    let mut inst = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 200, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "hx", "valueType": "number" }, { "type": "Property", "name": "hy", "valueType": "number" },
            { "type": "Property", "name": "fx", "valueType": "number", "value": 10 } ] },
          { "type": "Node", "name": "frame", "scaleX": 2, "scaleY": 2, "rotation": 90, "children": [ { "type": "Bind", "source": "fx", "property": "x" },
            { "type": "Node", "name": "knob", "x": 55, "y": 45 },
            { "type": "Joystick", "handleSource": "knob", "x": 45, "y": 45, "width": 40, "height": 20, "children": [
              { "type": "Bind", "source": "hx", "property": "handleX", "direction": "toSource" }, { "type": "Bind", "source": "hy", "property": "handleY", "direction": "toSource" } ] } ] } ] }"##,
    ));
    inst.advance(0.0);
    for fx in [10.0, 60.0] {
        inst.set_number("fx", fx);
        inst.advance(0.0);
        let (hx, hy) = handle(&inst);
        assert!((hx - 0.5).abs() < 1e-5 && hy.abs() < 1e-5, "frame at {fx}: {hx}, {hy}");
    }
}

/// The bounds of the named objects, to the nearest unit.
fn boxes(inst: &Instance, names: &[&str]) -> Vec<[f32; 4]> {
    names.iter().map(|name| inst.bounds(object(inst.file(), name)).unwrap().map(f32::round)).collect()
}

#[test]
fn layouts_arrange_what_is_inside_them() {
    // A Layout at (10, 10) holding `a` (20 x 10), `mid` (a Layout of its own) and `b`
    // (30 x 40). `outer` and `mid` are the properties of the two Layouts.
    let scene = |outer: &str, mid: &str, a: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 240, "height": 120, "children": [
              {{ "type": "Layout", "name": "box", "x": 10, "y": 10, "gap": 10, "padding": 5, {outer} "children": [
                {{ "type": "Fill", "color": "#ff0000" }},
                {{ "type": "Shape", "name": "a", {a} "children": [ {{ "type": "Rectangle", "width": 20, "height": 10 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }},
                {{ "type": "Layout", "name": "mid", {mid} "children": [ {{ "type": "Fill", "color": "#0000ff" }} ] }},
                {{ "type": "Node", "name": "group", "children": [
                  {{ "type": "Shape", "name": "b", "x": 100, "children": [ {{ "type": "Rectangle", "width": 30, "height": 40 }} ] }} ] }} ] }},
              {{ "type": "Animation", "name": "widen", "children": [ {{ "type": "Track", "target": "box", "property": "gap", "children": [
                {{ "type": "Key", "frame": 0, "value": 10 }}, {{ "type": "Key", "frame": 60, "value": 30 }} ] }} ] }} ] }}"##
        ))
    };
    let at = |outer: &str, mid: &str, names: &[&str]| boxes(&play(&scene(outer, mid, "")), names);

    // A row: side by side, a gap apart, inside the padding. Without a size of its own
    // the Layout is as large as what it holds (the empty Layout takes no room, but its
    // gaps), and a group counts for what is in it, wherever that sits in the group.
    assert_eq!(at("", "", &["box", "a", "b"]), [[10., 10., 90., 60.], [15., 15., 35., 25.], [55., 15., 85., 55.]]);
    // A column: one under the other.
    assert_eq!(at(r#""flow": "column","#, "", &["box", "a", "b"]), [[10., 10., 50., 90.], [15., 15., 35., 25.], [15., 45., 45., 85.]]);
    // Across the flow: in the middle, at the end.
    assert_eq!(at(r#""alignItems": "center","#, "", &["a"]), [[15., 30., 35., 40.]]);
    assert_eq!(at(r#""alignItems": "end","#, "", &["a"]), [[15., 45., 35., 55.]]);

    // With a width of its own there is room to spare (220 - 10 - 70 = 140): `justify` says where it goes.
    let wide = |more: &str| at(&format!(r#""width": 220, {more}"#), "", &["a", "b"]);
    assert_eq!(wide(""), [[15., 15., 35., 25.], [55., 15., 85., 55.]]);
    assert_eq!(wide(r#""justify": "center","#), [[85., 15., 105., 25.], [125., 15., 155., 55.]]);
    assert_eq!(wide(r#""justify": "end","#), [[155., 15., 175., 25.], [195., 15., 225., 55.]]);
    assert_eq!(wide(r#""justify": "spaceBetween","#), [[15., 15., 35., 25.], [195., 15., 225., 55.]]);
    // A Layout that grows takes the room to spare; `stretch` makes it as tall as the row.
    let grown = at(r#""width": 220, "alignItems": "stretch","#, r#""grow": 1, "height": 6,"#, &["mid", "b"]);
    assert_eq!(grown, [[45., 15., 185., 55.], [195., 15., 225., 55.]]);
    assert_eq!(at(r#""width": 220,"#, r#""grow": 1, "height": 6,"#, &["mid"]), [[45., 15., 185., 21.]], "its own height without `stretch`");

    // An `absolute` child takes no room and is not placed: `a` stays where its own x / y
    // put it from the Layout's corner (its middle 3 across and 4 down), and the rest
    // close up, the Layout around them too: it ends at 60 across where it ended at 90.
    // (Its bounds take in `a`, which sticks out at the corner.)
    let pinned = play(&scene("", "", r#""absolute": true, "x": 3, "y": 4,"#));
    assert_eq!(boxes(&pinned, &["box", "a", "b"]), [[3., 9., 60., 60.], [3., 9., 23., 19.], [25., 15., 55., 55.]]);
    // Nor does it go with what scrolls: in a column scrolled by 10, `b` is 10 up and `a` is not.
    let pinned = play(&scene(r#""flow": "column", "height": 30, "scroll": true, "scrolled": 10,"#, "", r#""absolute": true, "x": 3, "y": 4,"#));
    assert_eq!(boxes(&pinned, &["a", "b"]), [[3., 9., 23., 19.], [15., 15., 45., 55.]]);

    // It is said to a Layout: on something in a Node in a Layout it is refused, and `false` is not.
    let apart = |absolute: bool| {
        let shape = format!(r#"{{ "type": "Node", "children": [ {{ "type": "Shape", "absolute": {absolute} }} ] }}"#);
        json::compile(
            &format!(r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [ {{ "type": "Layout", "children": [ {shape} ] }} ] }} ] }}"#),
            &|_| unreachable!(),
        )
    };
    assert!(apart(true).unwrap_err().0.contains("directly inside a Layout"));
    assert!(apart(false).is_ok());

    // A child's x / y move it from its place; the others stay.
    let nudged = play(&scene("", "", r#""x": 3, "y": -2,"#));
    assert_eq!(boxes(&nudged, &["a", "b"]), [[18., 13., 38., 23.], [55., 15., 85., 55.]]);

    // The Layout paints its box, the pointer finds it, and what is inside is on top.
    let mut inst = play(&scene("", "", ""));
    let px = pixels(&mut inst);
    assert_eq!((px(12, 12), px(25, 20), px(5, 5)), (RED, [0, 255, 0, 255], CLEAR));
    let named = |inst: &Instance, x: f32, y: f32| inst.hit_test(x, y).and_then(|obj| inst.file().objects[obj as usize].str(p::NAME).map(String::from));
    assert_eq!((named(&inst, 12.0, 12.0), named(&inst, 25.0, 20.0), named(&inst, 5.0, 5.0)), (Some("box".into()), Some("a".into()), None));

    // Its properties animate, and what it holds moves with them.
    inst.advance(1.0);
    assert_eq!(boxes(&inst, &["box", "b"]), [[10., 10., 130., 60.], [95., 15., 125., 55.]]);
    assert!(!inst.advance(0.1), "a laid-out scene settles");

    // A Layout inside that is scaled or turned takes the room it shows at, and what
    // comes after it starts where it ends. Scaled, it grows by what is left in the
    // parent's measure; turned, it keeps its size.
    assert_eq!(at("", r#""width": 20, "height": 6, "scaleX": 2,"#, &["mid", "b"]), [[45., 15., 85., 21.], [95., 15., 125., 55.]]);
    assert_eq!(at("", r#""width": 20, "height": 6, "rotation": 90,"#, &["mid", "b"]), [[45., 15., 51., 35.], [61., 15., 91., 55.]]);
    assert_eq!(at(r#""width": 220,"#, r#""grow": 1, "height": 6, "scaleX": 2,"#, &["mid", "b"]), [[45., 15., 185., 21.], [195., 15., 225., 55.]]);
    assert_eq!(at(r#""width": 220,"#, r#""grow": 1, "width": 20, "height": 6, "rotation": 90,"#, &["mid"]), [[45., 15., 51., 35.]]);
    // A size cannot be less than nothing, whatever padding is asked for.
    assert_eq!(at("", r#""padding": -10,"#, &["a", "b"]), [[15., 15., 35., 25.], [55., 15., 85., 55.]]);

    // A least and a most. The empty Layout is 20 by 6 at least, which pushes `b` along
    // and widens the box; one with a width of 50 is 20 at most; where they cross, the most wins.
    assert_eq!(at("", r#""minWidth": 20, "minHeight": 6,"#, &["box", "mid", "b"]), [[10., 10., 110., 60.], [45., 15., 65., 21.], [75., 15., 105., 55.]]);
    assert_eq!(at("", r#""width": 50, "height": 6, "maxWidth": 20,"#, &["mid"]), [[45., 15., 65., 21.]]);
    assert_eq!(at("", r#""height": 6, "minWidth": 80, "maxWidth": 40,"#, &["mid"]), [[45., 15., 85., 21.]]);
    // A most of 0 is 0, not "no limit": a Layout keyed down to it folds away.
    assert_eq!(at("", r#""width": 20, "height": 6, "maxHeight": 0,"#, &["mid"]), [[45., 15., 65., 15.]]);
    // What `grow` and `stretch` give is held to them too: 50 of the 140 to spare, 10 of the 40 across.
    assert_eq!(at(r#""width": 220,"#, r#""grow": 1, "height": 6, "maxWidth": 50,"#, &["mid", "b"]), [[45., 15., 95., 21.], [105., 15., 135., 55.]]);
    assert_eq!(at(r#""width": 220, "alignItems": "stretch","#, r#""grow": 1, "height": 6, "maxHeight": 10,"#, &["mid"]), [[45., 15., 185., 25.]]);
    // A Layout that fits its content is larger where its least says: 100 wide has 20 to
    // spare for `justify`, and 80 tall has 60 across for `alignItems`.
    assert_eq!(at(r#""minWidth": 100, "justify": "end","#, "", &["a"]), [[35., 15., 55., 25.]]);
    assert_eq!(at(r#""minHeight": 80, "alignItems": "end","#, "", &["a"]), [[15., 75., 35., 85.]]);
}

#[test]
fn layouts_wrap_onto_lines_and_pad_each_side() {
    // A Layout at (10, 10) with a gap of 10 and a padding of 5, holding four Shapes 30
    // wide: `a` (10 tall), `b` (20), `c` and `d` (10). `more` goes between `a` and `b`.
    let shape = |name: &str, height: u32| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "children": [ {{ "type": "Rectangle", "width": 30, "height": {height} }}, {{ "type": "Fill", "color": "#00ff00" }} ] }}"##
        )
    };
    let (a, rest) = (shape("a", 10), format!("{}, {}, {}", shape("b", 20), shape("c", 10), shape("d", 10)));
    let scene = |outer: &str, more: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 240, "height": 120, "children": [
              {{ "type": "Layout", "name": "box", "x": 10, "y": 10, "gap": 10, "padding": 5, {outer} "children": [ {a}, {more} {rest} ] }} ] }}"##
        ))
    };
    // The same Layout, wrapping, as the first child of a `card` at (10, 10) with a padding of 5; `after` (30 x 10) comes after it.
    let inside = |card: &str, outer: &str, names: &[&str]| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 240, "height": 120, "children": [
              {{ "type": "Layout", "name": "card", "x": 10, "y": 10, "padding": 5, {card} "children": [
                {{ "type": "Layout", "name": "box", "gap": 10, "padding": 5, "wrap": true, {outer} "children": [ {a}, {rest} ] }},
                {} ] }} ] }}"##,
            shape("after", 10)
        ));
        boxes(&play(&file), names)
    };
    let at = |outer: &str, names: &[&str]| boxes(&play(&scene(outer, "")), names);
    let all = ["box", "a", "b", "c", "d"];

    // One line, however little room there is: what does not fit sticks out (the bounds of the box include it).
    assert_eq!(
        at(r#""width": 100,"#, &all),
        [[10., 10., 165., 40.], [15., 15., 45., 25.], [55., 15., 85., 35.], [95., 15., 125., 25.], [135., 15., 165., 25.]]
    );
    // Wrapping, 90 of room: `a` and `b` fit, `c` starts a line under the taller of them, a gap below.
    let wrapped = [[10., 10., 110., 60.], [15., 15., 45., 25.], [55., 15., 85., 35.], [15., 45., 45., 55.], [55., 45., 85., 55.]];
    assert_eq!(at(r#""width": 100, "wrap": true,"#, &all), wrapped);
    // A child that just fits stays on the line (4 x 30 + 3 x 10 + 2 x 5 = 160), and one more unit of gap breaks it.
    assert_eq!(at(r#""width": 160, "wrap": true,"#, &["box", "d"]), [[10., 10., 170., 40.], [135., 15., 165., 25.]]);
    assert_eq!(at(r#""width": 160, "wrap": true, "gap": 11,"#, &["d"]), [[15., 46., 45., 56.]]);
    // Without a width of its own it is as wide as its children, on one line.
    assert_eq!(at(r#""wrap": true,"#, &["box", "d"]), [[10., 10., 170., 40.], [135., 15., 165., 25.]]);
    // With a most it is no wider than that, and its lines break there as at a width of its
    // own; so do those of one whose own width is over its most.
    assert_eq!(at(r#""maxWidth": 100, "wrap": true,"#, &all), wrapped);
    assert_eq!(at(r#""width": 200, "maxWidth": 100, "wrap": true,"#, &all), wrapped);
    // `justify` and `alignItems` work line by line: each line has 20 to spare, and the first is 20 tall.
    assert_eq!(at(r#""width": 100, "wrap": true, "justify": "end", "alignItems": "center","#, &["a", "c"]), [[35., 20., 65., 30.], [35., 45., 65., 55.]]);
    // A column wraps to the right: 50 of room holds `a` and `b` (10 + 10 + 20). Its most
    // is as tall as it gets, so that does the same.
    let columns = [[10., 10., 90., 70.], [15., 15., 45., 25.], [15., 35., 45., 55.], [55., 15., 85., 25.], [55., 35., 85., 45.]];
    assert_eq!(at(r#""flow": "column", "height": 60, "wrap": true,"#, &all), columns);
    assert_eq!(at(r#""flow": "column", "maxHeight": 60, "wrap": true,"#, &all), columns);
    // A Layout that grows takes what its own line has to spare (90 - 60 - 2 gaps), and `stretch` makes it as tall as that line.
    let mid = |outer: &str| boxes(&play(&scene(outer, r#"{ "type": "Layout", "name": "mid", "grow": 1, "height": 6 },"#)), &["mid", "b", "c"]);
    assert_eq!(mid(r#""width": 100, "wrap": true,"#), [[55., 15., 65., 21.], [75., 15., 105., 35.], [15., 45., 45., 55.]]);
    assert_eq!(mid(r#""width": 100, "wrap": true, "alignItems": "stretch","#)[0], [55., 15., 65., 35.]);

    // With one line or several, a line is as tall as its tallest child and the lines start at the top:
    // nothing jumps when `d` goes to a second line. `a` ends where `b` does, 20 under the padding.
    let low = |width: u32| at(&format!(r#""width": {width}, "height": 100, "wrap": true, "alignItems": "end","#), &["a"]);
    assert_eq!((low(160), low(159)), (vec![[15., 25., 45., 35.]], vec![[15., 25., 45., 35.]]));
    // With `alignContent` the lines (20 and 10 tall, a gap apart: 40 of the 90 across) go
    // to the middle of the room, 25 down, or against its end, 50 down.
    let lines = |content: &str| at(&format!(r#""width": 100, "height": 100, "wrap": true, "alignContent": "{content}","#), &["a", "c"]);
    assert_eq!(lines("center"), [[15., 40., 45., 50.], [15., 70., 45., 80.]]);
    assert_eq!(lines("end")[0], [15., 65., 45., 75.]);
    // (Lines that do not fit, 40 in 20, start at the start: none is pushed off before it.)
    let over = at(r#""width": 100, "height": 30, "wrap": true, "alignContent": "end","#, &["a"]);
    assert_eq!(over, [[15., 15., 45., 25.]]);
    // A line that holds something is full when the next child does not fit, also when what it holds takes
    // no room: 15 of room has the empty Layout, and `wide` goes on a line of its own, a gap (-10) from it.
    let pulled = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Layout", "x": 10, "y": 20, "width": 15, "wrap": true, "gap": -10, "children": [
            { "type": "Layout" },
            { "type": "Shape", "name": "wide", "children": [ { "type": "Rectangle", "width": 30, "height": 10 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] }"##,
    );
    assert_eq!(boxes(&play(&pulled), &["wide"]), [[10., 10., 40., 20.]]);

    // The lines break at the size a parent gives. A column 100 wide stretches the row to 90, which leaves
    // 80 of room: two lines. The column is as tall as the row then is, and `after` goes under it.
    assert_eq!(
        inside(r#""width": 100, "flow": "column", "alignItems": "stretch","#, "", &["card", "box", "a", "c", "d", "after"]),
        [[10., 10., 110., 80.], [15., 15., 105., 65.], [20., 20., 50., 30.], [20., 50., 50., 60.], [60., 50., 90., 60.], [15., 65., 45., 75.]]
    );
    // A row 200 wide lets it grow from 40 to 160 (190 less `after`), where all four fit on one line again.
    assert_eq!(
        inside(r#""width": 200,"#, r#""width": 40, "grow": 1,"#, &["card", "box", "d", "after"]),
        [[10., 10., 210., 50.], [15., 15., 175., 45.], [140., 20., 170., 30.], [175., 15., 205., 25.]]
    );

    // A side's padding is added to `padding` (5 here): 20 on the left and none at the bottom, none at the top and 30 on the right.
    assert_eq!(at(r#""paddingLeft": 15, "paddingBottom": -5,"#, &["box", "a"]), [[10., 10., 185., 35.], [30., 15., 60., 25.]]);
    assert_eq!(at(r#""paddingTop": -5, "paddingRight": 25,"#, &["box", "a"]), [[10., 10., 195., 35.], [15., 10., 45., 20.]]);
    // The room to spare is what the two sides leave: 200 - 20 - 5 - 150 along, 40 - 5 - 0 across.
    assert_eq!(
        at(r#""width": 200, "height": 40, "paddingLeft": 15, "paddingBottom": -5, "justify": "end", "alignItems": "end","#, &["a"]),
        [[55., 40., 85., 50.]]
    );

    // A Clip that names the Layout cuts what sticks out of its box: `c` ends at 110.
    let cut = |more: &str| {
        let mut inst = play(&scene(r#""width": 100,"#, more));
        let px = pixels(&mut inst);
        (px(100, 20), px(118, 20))
    };
    assert_eq!(cut(""), ([0, 255, 0, 255], [0, 255, 0, 255]));
    assert_eq!(cut(r#"{ "type": "Clip", "source": "box" },"#), ([0, 255, 0, 255], CLEAR));
}

#[test]
fn layouts_scroll_what_does_not_fit() {
    // A column at (10, 10), 60 by 50 with a padding of 5 and a gap of 5, holding four
    // rows 50 by 20: 95 of content in 40 of room, so 55 to scroll. `pos` in the view
    // model is bound both ways to how far it has gone; a press on `d`, and one anywhere
    // on the list, are reported.
    let scene = |list: &str| {
        let row = |name: &str| {
            format!(
                r##"{{ "type": "Shape", "name": "{name}", "children": [ {{ "type": "Rectangle", "width": 50, "height": 20 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }}"##
            )
        };
        load(&format!(
            r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }} ] }},
              {{ "type": "Event", "name": "touched" }}, {{ "type": "Event", "name": "inside" }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "padding": 5, "gap": 5, {list} "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }}, {}, {}, {}, {} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [
                {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "d", "event": "down", "emit": "touched" }},
                {{ "type": "Listener", "target": "list", "event": "down", "emit": "inside" }} ] }} ] }}"##,
            row("a"),
            row("b"),
            row("c"),
            row("d")
        ))
    };
    let column = r#""flow": "column", "height": 50, "scroll": true,"#;
    let scrolled = |by: f32| {
        let mut inst = play(&scene(column));
        inst.set_number("pos", by);
        inst.advance(0.0);
        boxes(&inst, &["a", "d"])
    };
    // Not scrolled, the rows start under the padding and run out of the box; scrolled,
    // they move back by that much, no further than what does not fit, and not the other way.
    assert_eq!(scrolled(0.0), [[15., 15., 65., 35.], [15., 90., 65., 110.]]);
    assert_eq!(scrolled(30.0), [[15., -15., 65., 5.], [15., 60., 65., 80.]]);
    assert_eq!(scrolled(999.0), [[15., -40., 65., -20.], [15., 35., 65., 55.]]);
    assert_eq!(scrolled(-10.0), scrolled(0.0));
    // The property itself is kept to that range, so a host that adds to it (a wheel) never
    // has to unwind it: what it reads back is where the content is.
    let mut inst = play(&scene(column));
    for (set, held) in [(999.0, 55.0), (-10.0, 0.0), (30.0, 30.0)] {
        inst.set_number("pos", set);
        inst.advance(0.0);
        inst.advance(0.0);
        assert_eq!(inst.number("pos"), Some(held), "set to {set}");
    }

    // What is outside the box is not drawn: `c` (65 to 85) is under it. Without `scroll` it is.
    let below = |list: &str| pixels(&mut play(&scene(list)))(30, 70);
    assert_eq!((below(column), below(r#""flow": "column", "height": 50,"#)), (CLEAR, [0, 255, 0, 255]));

    // A drag: the pointer takes hold inside the box and, 8 pixels on, the rows go with it
    // (20 up moves them 12), then as far as they go and no further; let go, the pointer
    // moves alone.
    let mut inst = play(&scene(column));
    drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
    let drag = |inst: &mut Instance, kind: Pointer, y: f32| {
        inst.pointer(kind, 30.0, y);
        inst.advance(0.0);
        (boxes(inst, &["a"])[0][1], inst.number("pos").unwrap())
    };
    assert_eq!(drag(&mut inst, Pointer::Down, 30.0), (15.0, 0.0));
    assert_eq!(drag(&mut inst, Pointer::Move, 10.0), (3.0, 12.0));
    assert_eq!(drag(&mut inst, Pointer::Move, -200.0), (-40.0, 55.0));
    assert_eq!(drag(&mut inst, Pointer::Up, -200.0), (-40.0, 55.0));
    assert_eq!(drag(&mut inst, Pointer::Move, 30.0), (-40.0, 55.0));
    // `d` is in the box now, at 35 to 55, and can be pressed; where it would be without
    // the scrolling (90 to 110, outside the box) nothing was there to press.
    inst.take_events();
    inst.pointer(Pointer::Down, 30.0, 45.0);
    assert_eq!(inst.take_events(), ["touched", "inside"]);
    let mut inst = play(&scene(column));
    drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
    inst.pointer(Pointer::Down, 30.0, 100.0);
    assert!(inst.take_events().is_empty(), "a row scrolled out of the box is not pressed, and nor is the list through it");

    // A Layout that fits its content has nowhere to go: a drag leaves it.
    let mut inst = play(&scene(r#""flow": "column", "scroll": true,"#));
    drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
    drag(&mut inst, Pointer::Down, 30.0);
    assert_eq!(drag(&mut inst, Pointer::Move, 10.0), (15.0, 0.0));
    // One that wraps scrolls its lines: a row 60 wide holds one of these per line, in 20 of
    // room across, and they go up.
    let mut inst = play(&scene(r#""height": 30, "wrap": true, "scroll": true,"#));
    inst.set_number("pos", 20.0);
    inst.advance(0.0);
    assert_eq!(boxes(&inst, &["a", "b"]), [[15., -5., 65., 15.], [15., 20., 65., 40.]]);
    // As far as they go: 95 of lines in 20 of room leaves 75.
    inst.set_number("pos", 999.0);
    inst.advance(0.0);
    assert_eq!(boxes(&inst, &["a", "d"]), [[15., -60., 65., -40.], [15., 15., 65., 35.]]);
}

#[test]
fn a_scroll_bound_out_of_range_settles() {
    // A list with 55 to scroll (four rows), or none (one), its `scrolled` or
    // `scrollProgress` bound (one way) to a value past either end: laid out, it is at that
    // end, a Bind that reads it back reads that (where it scrolls), and the scene settles (the Bind sets it at
    // every step, within how far it can go; where it cannot go anywhere, laying out puts it
    // back in the same step: no change).
    let cases = [("scrolled", 500.0, 55.0, 3), ("scrolled", -20.0, 0.0, 3), ("scrollProgress", 2.0, 55.0, 3), ("scrollProgress", -1.0, 0.0, 3)];
    for (property, value, at, more) in cases.into_iter().chain([("scrolled", 30.0, 0.0, 0), ("scrollProgress", 0.5, 0.0, 0)]) {
        let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
        let mut inst = play(&load(&format!(
            r#"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number", "value": {value} }},
                {{ "type": "Property", "name": "seen", "valueType": "number" }} ] }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "children": [
                {{ "type": "Bind", "source": "pos", "property": "{property}" }}, {{ "type": "Bind", "source": "seen", "property": "scrolled", "direction": "toSource" }},
                {}{} ] }} ] }}"#,
            row.replace(r#""type": "Shape","#, r#""type": "Shape", "name": "first","#),
            format!(", {row}").repeat(more)
        )));
        assert_eq!(boxes(&inst, &["first"])[0][1], 15.0 - at, "{property} {value}");
        assert!(!inst.advance(1.0 / 60.0) && !inst.advance(1.0 / 60.0), "{property} {value}: settled");
        // (Where it can go nowhere, a Bind that reads it back reads what was bound: before it
        // is first laid out, how far it can go is not known, and nothing holds it then.)
        if more > 0 {
            assert_eq!(inst.number("seen"), Some(at), "{property} {value}");
        }
    }
}

#[test]
fn a_layout_let_go_of_goes_on_and_snaps() {
    // The list of `layouts_scroll_what_does_not_fit`: 55 to scroll, its rows starting 25
    // apart. `pos` is how far it has gone and `part` what part of the way that is.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let source = |list: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "part", "valueType": "number" }} ] }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, {list} "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }},
                {{ "type": "Bind", "source": "part", "property": "scrollProgress", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }} ] }}"##
        )
    };
    // Pressed at 50 and taken up to `to` in two steps of a tenth of a second, then let go
    // of: 8 of the way are the threshold, and the speed is half the last step's and a
    // quarter of the one before.
    let flick_on = |inst: &mut Instance, to: [f32; 2]| {
        inst.pointer(Pointer::Down, 30.0, 50.0);
        inst.advance(0.0);
        for y in to {
            inst.pointer(Pointer::Move, 30.0, y);
            inst.advance(0.1);
        }
        inst.pointer(Pointer::Up, 30.0, to[1]);
    };
    let flick_in = |file: &Arc<File>, to: [f32; 2]| {
        let mut inst = play(file);
        drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
        flick_on(&mut inst, to);
        inst
    };
    let flick = |list: &str, to: [f32; 2]| flick_in(&load(&source(list)), to);
    let pos = |inst: &Instance| inst.number("pos").unwrap();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    // The rest of the way, in steps of a second: where it stops, and that the scene then settles.
    let rest = |inst: &mut Instance| {
        let steps = (0..40).take_while(|_| inst.advance(1.0)).count();
        (pos(inst), steps < 40)
    };

    // As it always was: let go of, it stays, and the scene settles.
    let mut inst = flick("", [40.0, 38.0]);
    assert!(pos(&inst) == 4.0 && !inst.advance(0.5) && pos(&inst) == 4.0 && inst.number("part") == Some(4.0 / 55.0));
    // With `momentum` it goes on: it was doing 10 and then 20 a second, 15 by the rule,
    // which in half a second is 7.5 more; half of that is covered in the first half second.
    let mut inst = flick(r#""momentum": 0.5,"#, [40.0, 38.0]);
    assert!(inst.advance(0.5) && near(pos(&inst), 7.75), "{}", pos(&inst));
    // (What part of the way that is, is known in the same step: a scroll bar is not a frame late.)
    assert_eq!(inst.number("part"), Some(pos(&inst) / 55.0));
    assert_eq!(rest(&mut inst), (11.5, true));
    // No further than it can go, the other way as well, and not at all where it was held still before it was let go.
    assert_eq!(rest(&mut flick(r#""momentum": 0.5,"#, [30.0, 10.0])), (55.0, true));
    let mut back = flick(r#""momentum": 0.5,"#, [30.0, 34.0]);
    assert!(pos(&back) == 8.0 && rest(&mut back) == (0.0, true));
    let mut held = flick(r#""momentum": 0.5,"#, [40.0, 38.0]);
    held.pointer(Pointer::Down, 30.0, 38.0);
    for _ in 0..12 {
        held.pointer(Pointer::Move, 30.0, 28.0);
        held.advance(0.1);
    }
    held.pointer(Pointer::Up, 30.0, 28.0);
    assert!(pos(&held) == 6.0 && (rest(&mut held).0 - 6.0).abs() < 0.01, "{}", pos(&held));

    // With `snap` it comes to rest where a row starts (0, 25, 50, and 55 for the last, which
    // is as far as it goes): the nearest to where it was let go, or with `momentum` to
    // where it would have stopped.
    let snap = r#""snap": true,"#;
    assert_eq!(rest(&mut flick(snap, [40.0, 30.0])), (0.0, true));
    let mut inst = flick(snap, [40.0, 28.0]);
    assert!(pos(&inst) == 14.0 && inst.advance(0.1) && near(pos(&inst), 19.5), "{}", pos(&inst));
    assert_eq!(rest(&mut inst), (25.0, true));
    assert_eq!(rest(&mut flick(r#""snap": true, "momentum": 0.5,"#, [40.0, 30.0])), (50.0, true));
    assert_eq!(rest(&mut flick(r#""snap": true, "momentum": 0.5,"#, [40.0, 20.0])), (55.0, true));

    // Where a row starts is what counts, not where its own origin is (the second has its
    // at its corner, the others in their middle); one that takes no room there is not stopped at;
    // and in a Layout that wraps the lines are what it stops at.
    let round = r##"{ "type": "Shape", "children": [ { "type": "Path", "d": "M0 0 L50 0 L50 20 L0 20 Z" }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let floats = row.replacen('{', r#"{ "absolute": true, "y": 14, "#, 1);
    let second = source(snap).replacen(&format!("{row}, {row}"), &format!("{row}, {round}"), 1);
    let first = source(snap).replacen(row, &format!("{floats}, {row}"), 1);
    let lines = source(snap).replace(r#""flow": "column","#, r#""wrap": true,"#);
    // (Nor is one with nothing in it, which a Layout does not place.)
    let empty = source(snap).replacen(row, &format!(r#"{{ "type": "Node" }}, {row}"#), 1);
    for source in [second, first, lines, empty] {
        assert_eq!(rest(&mut flick_in(&load(&source), [40.0, 28.0])), (25.0, true), "{source}");
    }

    // (What is not placed adds no stop at the end either: with a last row taller than the box, 60,
    // the list can go 95 and its last stop is where that row starts, 75.)
    let ends = source(r#""snap": true, "momentum": 0.5,"#).replacen(row, &format!("{floats}, {row}"), 1);
    let last = ends.rfind(row).unwrap();
    let ends = format!("{}{}{}", &ends[..last], row.replace(r#""height": 20"#, r#""height": 60"#), &ends[last + row.len()..]);
    assert_eq!(rest(&mut flick_in(&load(&ends), [30.0, 10.0])), (75.0, true));
    // (Nor does one that was placed and no longer is: a fifth row, after the tall one, taken out of the flow.)
    let leaves = row.replacen(r#"{ "type": "Rectangle""#, r#"{ "type": "Bind", "source": "lift", "property": "absolute" }, { "type": "Rectangle""#, 1);
    let was = ends.replacen(&format!("{floats}, "), "", 1);
    let was = format!("{}, {leaves} ] }} ] }}", was.trim_end().strip_suffix("] } ] }").unwrap()).replacen(
        r#"{ "type": "Property", "name": "pos""#,
        r#"{ "type": "Property", "name": "lift", "valueType": "number" }, { "type": "Property", "name": "pos""#,
        1,
    );
    let mut inst = play(&load(&was));
    drop(pixels(&mut inst));
    inst.advance(0.0);
    let far = |inst: &mut Instance| {
        for to in [999.0, 0.0] {
            inst.set_number("pos", to);
            inst.advance(0.0);
            inst.advance(0.0);
            if to > 0.0 {
                return pos(inst);
            }
        }
        0.0
    };
    assert_eq!(far(&mut inst), 120.0);
    inst.set_number("lift", 1.0);
    inst.advance(0.0);
    assert_eq!(far(&mut inst), 95.0);
    flick_on(&mut inst, [30.0, 10.0]);
    assert_eq!(rest(&mut inst), (75.0, true));
    // A Layout with nothing placed in it has no stop to go to: it stays where it is let go (here its padding is all there is to scroll, 10).
    let bare = load(
        r#"{ "type": "Artboard", "width": 80, "height": 120, "children": [
        { "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 30, "flow": "column", "scroll": true, "snap": true } ] }"#,
    );
    let mut inst = flick_in(&bare, [40.0, 36.0]);
    for _ in 0..5 {
        inst.advance(1.0);
    }
    assert_eq!(inst.property(object(inst.file(), "list"), p::SCROLLED), Some(6.0));

    // A press on it while it is still going stops it there, and so does the wheel.
    let mut inst = flick(r#""momentum": 0.5,"#, [40.0, 38.0]);
    inst.advance(0.5);
    inst.pointer(Pointer::Down, 30.0, 30.0);
    inst.advance(0.5);
    assert!(near(pos(&inst), 7.75), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 30.0);
    assert!(near(rest(&mut inst).0, 7.75));
    // (The speed it had is not the next press's: taken 12 further with no time gone by, it stays there.)
    for (kind, y) in [(Pointer::Down, 50.0), (Pointer::Move, 30.0), (Pointer::Up, 30.0)] {
        inst.pointer(kind, 30.0, y);
        inst.advance(0.0);
    }
    assert!(near(rest(&mut inst).0, 19.75), "{}", pos(&inst));
    // One that snaps and was stopped so goes to a row all the same when it is let go of.
    let mut inst = flick(r#""snap": true, "momentum": 0.5,"#, [40.0, 20.0]);
    inst.advance(0.1);
    inst.pointer(Pointer::Down, 30.0, 30.0);
    inst.advance(1.0);
    let stopped = pos(&inst);
    inst.pointer(Pointer::Up, 30.0, 30.0);
    assert!(stopped > 26.0 && stopped < 37.0 && rest(&mut inst) == (25.0, true), "{stopped}");
    let mut inst = flick(r#""momentum": 0.5,"#, [40.0, 38.0]);
    inst.advance(0.5);
    assert!(inst.wheel(30.0, 30.0, 0.0, 10.0) && near(rest(&mut inst).0, 17.75), "{}", pos(&inst));

    // A press on another list leaves it going.
    let other = source(r#""momentum": 0.5,"#).replace(r#""width": 80, "height": 120,"#, r#""width": 160, "height": 120,"#).replacen(
        r#"{ "type": "Layout", "name": "list","#,
        &format!(r#"{{ "type": "Layout", "x": 90, "y": 10, "height": 50, "flow": "column", "scroll": true, "children": [ {row}, {row}, {row} ] }}, {{ "type": "Layout", "name": "list","#),
        1,
    );
    let mut inst = flick_in(&load(&other), [40.0, 38.0]);
    inst.pointer(Pointer::Down, 110.0, 30.0);
    assert_eq!(rest(&mut inst), (11.5, true));

    // So does a press on a list inside it that scrolls the same way (the first row, here),
    // though that is the one the press holds.
    let inner = format!(r#"{{ "type": "Layout", "width": 50, "height": 20, "flow": "column", "scroll": true, "children": [ {row}, {row} ] }}"#);
    let mut inst = flick_in(&load(&source(r#""momentum": 0.5,"#).replacen(row, &inner, 1)), [40.0, 38.0]);
    inst.pointer(Pointer::Down, 30.0, 25.0);
    assert_eq!(rest(&mut inst), (4.0, true));
    // Set somewhere else while it is still going, it stays there: it does not go back to where it was going.
    let mut inst = flick(r#""momentum": 0.5,"#, [30.0, 10.0]);
    inst.advance(0.1);
    inst.set_number("pos", 2.0);
    assert_eq!(rest(&mut inst), (2.0, true));
    // And where its content gets shorter meanwhile, it goes no further than it can by then
    // (the first row's height is bound: at 5 there are 40 to scroll, and never more than all of the way).
    let bound = row.replacen(r#""height": 20 }"#, r#""height": 20, "children": [ { "type": "Bind", "source": "tall", "property": "height" } ] }"#, 1);
    let shorter = source(r#""momentum": 0.5,"#).replacen(row, &bound, 1).replacen(
        r#"{ "type": "Property", "name": "pos""#,
        r#"{ "type": "Property", "name": "tall", "valueType": "number", "value": 20 }, { "type": "Property", "name": "pos""#,
        1,
    );
    let mut inst = flick_in(&load(&shorter), [30.0, 10.0]);
    inst.advance(0.1);
    inst.set_number("tall", 5.0);
    let most = (0..40).map(|_| (inst.advance(0.1), inst.number("part").unwrap()).1).fold(0.0, f32::max);
    assert_eq!((pos(&inst), most, inst.advance(0.1)), (40.0, 1.0, false));
    // What it brings under a pointer that stays where it was let go is entered, and what
    // it takes away is left: let go at 30 the pointer is on the second row, which then goes
    // on up from under it.
    let heard = source(r#""momentum": 0.5,"#)
        .replacen(&format!("{row}, {row}"), &format!(r#"{row}, {}"#, row.replacen('{', r#"{ "name": "second", "#, 1)), 1)
        .replacen(
            r#"{ "type": "Layout", "name": "list""#,
            r#"{ "type": "Event", "name": "over" }, { "type": "Event", "name": "out" }, { "type": "Layout", "name": "list""#,
            1,
        );
    let machine = r#", { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
        { "type": "Listener", "target": "second", "event": "enter", "emit": "over" }, { "type": "Listener", "target": "second", "event": "exit", "emit": "out" },
        { "type": "Listener", "target": "second", "event": "move", "emit": "moved" } ] } ] }"#;
    let heard = format!("{}{machine}", heard.trim_end().strip_suffix("] }").unwrap()).replacen(
        r#"{ "type": "Event", "name": "over" }"#,
        r#"{ "type": "Event", "name": "over" }, { "type": "Event", "name": "moved" }"#,
        1,
    );
    // (In a nested artboard as well: the pointer is the instance's that the host holds.)
    let nested = load(&format!(
        r#"{{ "type": "Artboard", "width": 80, "height": 120, "children": [ {{ "type": "NestedArtboard", "artboard": "Inner" }} ] }}, {}"#,
        heard.replacen(r#"{ "type": "Artboard","#, r#"{ "type": "Artboard", "name": "Inner","#, 1)
    ));
    let mut inst = flick_in(&nested, [40.0, 30.0]);
    inst.take_events();
    for _ in 0..10 {
        inst.advance(1.0);
    }
    assert_eq!(inst.take_events().last().map(String::as_str), Some("out"));
    let heard = load(&heard);
    let mut inst = flick_in(&heard, [40.0, 30.0]);
    assert!(inst.take_events().iter().any(|event| event == "over"));
    // (Not at the first step alone: it is still under the pointer then, and to it the pointer moves.)
    inst.advance(0.05);
    assert_eq!(inst.take_events(), ["moved"]);
    assert_eq!((rest(&mut inst), inst.take_events().last().map(String::as_str)), ((39.5, true), Some("out")));
    // Once it has come to rest that is over: what is put under the pointer by something else is not entered
    // (as before), and a press that sets nothing going is followed by nothing.
    inst.set_number("pos", 12.0);
    inst.advance(0.1);
    inst.advance(0.1);
    assert!(inst.take_events().is_empty());
    let mut inst = play(&heard);
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 30.0, 50.0);
    inst.pointer(Pointer::Up, 30.0, 50.0);
    inst.take_events();
    inst.advance(0.1);
    assert!(inst.take_events().is_empty());

    // `scrollProgress` says what `scrolled` says, and either can be set.
    let mut inst = play(&load(&source("")));
    for (name, set, want) in
        [("pos", 27.5, (27.5, 0.5)), ("part", 1.0, (55.0, 1.0)), ("part", 0.2, (11.0, 0.2)), ("part", 7.0, (55.0, 1.0)), ("pos", 0.0, (0.0, 0.0))]
    {
        inst.set_number(name, set);
        inst.advance(0.0);
        inst.advance(0.0);
        assert_eq!((pos(&inst), inst.number("part").unwrap()), want, "{name} set to {set}");
    }
    // A Layout whose `scrollProgress` a Property says is not moved by hand, as with `scrolled`.
    // (`aside` moves a shape that has nothing to do with the list: for a layout in which nothing of the list was set.)
    let led = source("")
        .replacen(r#""scrollProgress", "direction": "twoWay""#, r#""scrollProgress""#, 1)
        .replacen(r#"{ "type": "Property", "name": "pos""#, r#"{ "type": "Property", "name": "aside", "valueType": "number" }, { "type": "Property", "name": "pos""#, 1)
        .replacen(
            r#"{ "type": "Layout", "name": "list""#,
            r#"{ "type": "Shape", "children": [ { "type": "Bind", "source": "aside", "property": "x" }, { "type": "Rectangle", "width": 2, "height": 2 } ] }, { "type": "Layout", "name": "list""#,
            1,
        );
    let led = load(&led);
    let mut inst = play(&led);
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 30.0, 50.0);
    inst.pointer(Pointer::Move, 30.0, 20.0);
    inst.advance(0.0);
    assert!(pos(&inst) == 0.0 && !inst.wheel(30.0, 30.0, 0.0, 10.0));
    // What it is told stays as it was said (written back as a part of 55 it would come
    // out a little different, and be set again at every step): the scene settles.
    inst.pointer(Pointer::Up, 30.0, 20.0);
    let said = (1..1000).map(|n| n as f32 / 1000.0).find(|part| part * 55.0 / 55.0 != *part).unwrap();
    inst.set_number("part", said);
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!((inst.advance(0.0), inst.property(object(inst.file(), "list"), p::SCROLL_PROGRESS)), (false, Some(said)));
    assert!(near(pos(&inst), said * 55.0));
    // (Where the list then has nothing to scroll, it is no part of the way: 0, also when how
    // far it has gone is put to 0 in the same step. Here both are bound both ways, and `tall`
    // is how tall the list is.)
    let grown = source("")
        .replacen(
            r#"{ "type": "Property", "name": "pos""#,
            r#"{ "type": "Property", "name": "tall", "valueType": "number", "value": 50 }, { "type": "Property", "name": "pos""#,
            1,
        )
        .replacen(
            r#"{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }"#,
            r#"{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }, { "type": "Bind", "source": "tall", "property": "height" }"#,
            1,
        );
    let mut fits = play(&load(&grown));
    fits.set_number("part", 0.4);
    fits.advance(0.0);
    fits.advance(0.0);
    assert_eq!((pos(&fits), fits.number("part")), (22.0, Some(0.4)));
    fits.set_number("tall", 300.0);
    fits.set_number("pos", 0.0);
    for _ in 0..4 {
        fits.advance(0.0);
    }
    assert_eq!((pos(&fits), fits.number("part")), (0.0, Some(0.0)));
    // And stays so through a later layout in which it was not said again.
    inst.set_number("aside", 5.0);
    inst.advance(0.0);
    assert_eq!((inst.property(object(inst.file(), "list"), p::SCROLL_PROGRESS), inst.advance(0.0)), (Some(said), false));

    // A Layout that takes its size in a second round (rows that wrap once the list has
    // stretched them: one line 20 tall at first, four after) can go as far as it then has to: 30.
    let wrapped = load(&format!(
        r#"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "Layout", "name": "list", "width": 60, "height": 50, "flow": "column", "alignItems": "stretch", "scroll": true, "scrolled": 20, "children": [
            {{ "type": "Layout", "wrap": true, "children": [ {row}, {row}, {row}, {row} ] }} ] }} ] }}"#
    ));
    let mut inst = play(&wrapped);
    inst.advance(0.0);
    assert_eq!(inst.property(object(inst.file(), "list"), p::SCROLLED), Some(20.0));

    // The wheel: a list that snaps stays where the wheel put it while the wheel may turn
    // again (there is more to come), then goes to the nearest child's start, and settles;
    // one that does not snap stays.
    let wheeled = |list: &str| {
        let mut inst = play(&load(&source(list)));
        drop(pixels(&mut inst));
        assert!(inst.wheel(30.0, 40.0, 0.0, 13.0));
        inst.advance(0.0);
        let waits = inst.advance(0.1);
        (pos(&inst), waits, rest(&mut inst))
    };
    assert_eq!(wheeled(r#""snap": true,"#), (13.0, true, (25.0, true)));
    assert_eq!(wheeled(""), (13.0, false, (13.0, true)));
    // Pressed before it snaps, it is the press's: it stays under it, and snaps when let go.
    let mut held = play(&load(&source(r#""snap": true,"#)));
    drop(pixels(&mut held));
    held.wheel(30.0, 40.0, 0.0, 13.0);
    held.pointer(Pointer::Down, 30.0, 40.0);
    held.advance(0.3);
    held.advance(0.3);
    assert_eq!(pos(&held), 13.0);
    held.pointer(Pointer::Up, 30.0, 40.0);
    assert_eq!(rest(&mut held), (25.0, true));
    // Snapping after the wheel, it is stopped by a press as one let go of is.
    let mut stopped = play(&load(&source(r#""snap": true,"#)));
    drop(pixels(&mut stopped));
    stopped.wheel(30.0, 40.0, 0.0, 13.0);
    stopped.advance(0.2);
    stopped.advance(0.01);
    let going = pos(&stopped);
    assert!(going > 13.0 && going < 25.0, "{going}");
    stopped.pointer(Pointer::Down, 30.0, 40.0);
    stopped.advance(0.5);
    assert_eq!(pos(&stopped), going);
}

#[test]
fn a_layout_that_loops_goes_round() {
    // A row 100 wide of four 40 wide, 10 apart (red, green, blue, white): a time round is 200,
    // and they start 0, 50, 100 and 150 along it.
    let cell = |color: &str| {
        format!(r##"{{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 40, "height": 20 }}, {{ "type": "Fill", "color": "{color}" }} ] }}"##)
    };
    let source = format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 20, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "idx", "valueType": "number" }} ] }},
          {{ "type": "Layout", "width": 100, "height": 20, "gap": 10, "scroll": true, "loops": true, "children": [
            {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }},
            {{ "type": "Bind", "source": "idx", "property": "scrollIndex", "direction": "twoWay" }}, {}, {}, {}, {} ] }} ] }}"##,
        cell("#ff0000"),
        cell("#00ff00"),
        cell("#0000ff"),
        cell("#ffffff")
    );
    let file = load(&source);
    // It snaps round too: the wheel to 170 comes to rest at 150; back to -60, at -50 (the last's
    // start, a time round before).
    let snaps = load(&source.replace(r#""loops": true,"#, r#""loops": true, "snap": true,"#));
    for (by, rest) in [(170.0, 150.0), (-60.0, -50.0)] {
        let mut inst = play(&snaps);
        drop(pixels(&mut inst));
        assert!(inst.wheel(50.0, 10.0, by, 0.0));
        for _ in 0..40 {
            inst.advance(0.1);
        }
        assert_eq!(inst.number("pos"), Some(rest));
    }
    let mut inst = play(&file);
    // What shows at 5, 30, 55 and 80 across.
    let mut seen = |pos: f32| {
        inst.set_number("pos", pos);
        inst.advance(0.0);
        inst.advance(0.0);
        let at = pixels(&mut inst);
        ([5, 30, 55, 80].map(|x| at(x, 10)), inst.number("pos").unwrap(), inst.number("idx").unwrap())
    };
    let (red, green, white) = ([255, 0, 0, 255], [0, 255, 0, 255], [255; 4]);
    assert_eq!(seen(0.0), ([red, red, green, green], 0.0, 0.0));
    // Past where it would stop (90): the last comes round before the first (at -25), then the first.
    assert_eq!(seen(175.0), ([white, red, red, green], 175.0, 3.5));
    // And back before the start: the last again (-20 to 20), before the first (30 to 70).
    let (shown, pos, _) = seen(-30.0);
    assert_eq!((shown, pos), ([white, red, red, green], -30.0));
    // Set: an index goes round too (4 is the first again, a time on).
    let mut set = |idx: f32| {
        inst.set_number("idx", idx);
        inst.advance(0.0);
        inst.advance(0.0);
        inst.number("pos").unwrap()
    };
    assert_eq!([set(3.5), set(4.0), set(5.0)], [175.0, 200.0, 250.0]);
    // Padded 20 (three of them: a time round of 150): the last comes round into the box's
    // left edge (at -35 to 5 across) while the first is still on its way out.
    let padded = source
        .replace(r#""gap": 10, "scroll": true,"#, r#""gap": 10, "paddingLeft": 20, "paddingRight": 20, "scroll": true,"#)
        .replace(&format!(", {}", cell("#ffffff")), "");
    let mut inst = play(&load(&padded));
    inst.set_number("pos", 5.0);
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!(pixels(&mut inst)(2, 10), [0, 0, 255, 255]);
}

#[test]
fn a_scroll_bar_thumb_dragged_scrolls_its_layout() {
    // The scroll bar of `a_scroll_bar_thumb_shows_how_far_and_how_much`: a thumb 40 long with 40 of
    // way along its track (from 10) for the list's 100: 2.5 a unit.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 80, "height": 50 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let file_source = format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }} ] }},
          {{ "type": "Layout", "name": "list", "width": 80, "height": 100, "flow": "column", "scroll": true, "children": [
            {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }},
          {{ "type": "Layout", "x": 90, "width": 10, "height": 100, "paddingTop": 10, "paddingBottom": 10, "children": [
            {{ "type": "Layout", "absolute": true, "width": 10, "height": 20, "scrollBar": "list", "children": [ {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
    );
    let mut inst = play(&load(&file_source));
    drop(pixels(&mut inst));
    let pos = |inst: &mut Instance| {
        inst.advance(0.0);
        inst.number("pos").unwrap()
    };
    // Held at 20 (on the thumb, 10 to 50): a pixel further is a tap's, nothing of its; taken to
    // 48, past the drag threshold (8, which the hold moves by), 20 of way: 50 of the list.
    inst.pointer(Pointer::Down, 95.0, 20.0);
    inst.pointer(Pointer::Move, 95.0, 21.0);
    assert_eq!(pos(&mut inst), 0.0);
    inst.pointer(Pointer::Move, 95.0, 48.0);
    assert_eq!(pos(&mut inst), 50.0);
    inst.pointer(Pointer::Up, 95.0, 48.0);
    // (Held again, at 50, and moved 3: still a tap's.)
    inst.pointer(Pointer::Down, 95.0, 50.0);
    inst.pointer(Pointer::Move, 95.0, 53.0);
    assert_eq!(pos(&mut inst), 50.0);
    inst.pointer(Pointer::Up, 95.0, 53.0);
    // Let go, it stays; a move after is nothing of its.
    inst.pointer(Pointer::Move, 95.0, 10.0);
    assert_eq!(pos(&mut inst), 50.0);
    drop(pixels(&mut inst));
    // A press on the track below it (at 85: the thumb is at 30 to 70) brings its middle there: the end.
    inst.pointer(Pointer::Down, 95.0, 85.0);
    assert_eq!(pos(&mut inst), 100.0);
    inst.pointer(Pointer::Up, 95.0, 85.0);
    // A list that snaps, let go of at 37.5 (15 of way), comes to rest at a row's start: 50.
    let source = file_source.replace(r#""scroll": true,"#, r#""scroll": true, "snap": true,"#);
    let mut inst = play(&load(&source));
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 95.0, 20.0);
    inst.pointer(Pointer::Move, 95.0, 43.0);
    assert_eq!(pos(&mut inst), 37.5);
    inst.pointer(Pointer::Up, 95.0, 43.0);
    for _ in 0..40 {
        inst.advance(0.1);
    }
    assert_eq!(inst.number("pos"), Some(50.0));
    // An `elastic` one dragged past its start and let go springs back; its thumb pressed and let
    // go on the way, it is held where it is and then goes on springing back, not there at once.
    // (And something that turns meanwhile: the scene is laid out again each frame.)
    let turning = r#"{ "type": "Node", "name": "dial" }, { "type": "Animation", "fps": 60, "duration": 60, "loop": "loop", "children": [
        { "type": "Track", "target": "dial", "property": "rotation", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 60, "value": 90 } ] } ] },
      { "type": "ViewModel""#;
    let elastic = file_source.replace(r#""scroll": true,"#, r#""scroll": true, "elastic": 1,"#).replacen(r#"{ "type": "ViewModel""#, turning, 1);
    let mut inst = play(&load(&elastic));
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 40.0, 20.0);
    inst.pointer(Pointer::Move, 40.0, 80.0);
    inst.pointer(Pointer::Up, 40.0, 80.0);
    inst.advance(0.02);
    inst.pointer(Pointer::Down, 95.0, 12.0);
    inst.advance(0.1);
    let held = pos(&mut inst);
    inst.pointer(Pointer::Up, 95.0, 12.0);
    let past = pos(&mut inst);
    assert!(held < -10.0 && past == held, "{held} {past}");
    for _ in 0..40 {
        inst.advance(0.1);
    }
    assert_eq!(inst.number("pos"), Some(0.0));
    // Taken so and moved 12 (4 past the drag threshold), it goes from its start, where the thumb
    // shows it: 10 along, not held at its start till the thumb has gone as far as it was past.
    let mut inst = play(&load(&elastic));
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 40.0, 20.0);
    inst.pointer(Pointer::Move, 40.0, 80.0);
    inst.pointer(Pointer::Up, 40.0, 80.0);
    inst.advance(0.02);
    inst.pointer(Pointer::Down, 95.0, 12.0);
    inst.pointer(Pointer::Move, 95.0, 24.0);
    assert_eq!(pos(&mut inst), 10.0);
    // One that is not `interactive`: its thumb is not taken either.
    let mut inst = play(&load(&file_source.replace(r#""scroll": true,"#, r#""scroll": true, "interactive": false,"#)));
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 95.0, 85.0);
    inst.pointer(Pointer::Up, 95.0, 85.0);
    assert_eq!(pos(&mut inst), 0.0);
    // One whose `scrolled` a Property sets (one way) is where that says: its thumb is not taken.
    let mut inst = play(&load(&file_source.replace(r#", "direction": "twoWay" }"#, " }")));
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 95.0, 20.0);
    inst.pointer(Pointer::Move, 95.0, 40.0);
    assert_eq!(pos(&mut inst), 0.0);
}

#[test]
fn a_layout_scrolls_at_its_drag_rate_and_only_as_it_is_let() {
    // A column 100 tall of four rows 50 tall (100 to scroll), its `scrolled` read by `pos`.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 80, "height": 50 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let list = |more: &str| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }} ] }},
              {{ "type": "Layout", "width": 80, "height": 100, "flow": "column", "scroll": true{more}, "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }} ] }}"##
        )));
        drop(pixels(&mut inst));
        inst
    };
    let pos = |inst: &mut Instance| {
        inst.advance(0.0);
        inst.number("pos").unwrap()
    };
    // Dragged up 28 (20 past the drag threshold), and the wheel turned 10: at twice its rate,
    // 40 and 20; at none, nothing.
    let drag = |inst: &mut Instance| {
        inst.pointer(Pointer::Down, 40.0, 60.0);
        inst.pointer(Pointer::Move, 40.0, 32.0);
        inst.pointer(Pointer::Up, 40.0, 32.0);
        pos(inst)
    };
    let wheel = |inst: &mut Instance| {
        inst.wheel(40.0, 50.0, 0.0, 10.0);
        pos(inst)
    };
    let mut twice = list(r#", "dragRate": 2"#);
    assert_eq!((drag(&mut twice), wheel(&mut twice)), (40.0, 60.0));
    let mut none = list(r#", "dragRate": 0"#);
    assert_eq!((drag(&mut none), wheel(&mut none)), (0.0, 0.0));
    // Less than 0, the other way: dragged down from its start, it goes in.
    let mut back = list(r#", "dragRate": -1"#);
    back.pointer(Pointer::Down, 40.0, 32.0);
    back.pointer(Pointer::Move, 40.0, 60.0);
    assert_eq!(pos(&mut back), 20.0);
    // Not `interactive`: neither moves it. Without `wheel`: the wheel does not, a drag does.
    let mut still = list(r#", "interactive": false"#);
    assert_eq!((drag(&mut still), wheel(&mut still)), (0.0, 0.0));
    let mut dragged = list(r#", "wheel": false"#);
    assert_eq!((wheel(&mut dragged), drag(&mut dragged)), (0.0, 20.0));
}

#[test]
fn a_scroll_index_says_which_child_is_at_the_start() {
    // The list of `a_layout_let_go_of_goes_on_and_snaps`: rows starting 0, 25, 50 and 75 along,
    // 55 to scroll. `pos` is where it is, `idx` its `scrollIndex`, both ways.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "idx", "valueType": "number" }} ] }},
          {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "children": [
            {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }},
            {{ "type": "Bind", "source": "idx", "property": "scrollIndex", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    let at = |inst: &mut Instance, name: &str, value: f32| {
        inst.set_number(name, value);
        inst.advance(0.0);
        inst.advance(0.0);
        (inst.number("pos").unwrap(), inst.number("idx").unwrap())
    };
    // Read: halfway from the second row to the third is 1.5; at its end, a fifth of the way from the third.
    assert_eq!(at(&mut inst, "pos", 37.5), (37.5, 1.5));
    let (pos, idx) = at(&mut inst, "pos", 55.0);
    assert!(pos == 55.0 && (idx - 2.2).abs() < 1e-5, "{idx}");
    // Set: to a child's start, and between; past the last, no further than it can go.
    assert_eq!(at(&mut inst, "idx", 1.0), (25.0, 1.0));
    assert_eq!(at(&mut inst, "idx", 0.5), (12.5, 0.5));
    let (pos, idx) = at(&mut inst, "idx", 3.0);
    assert!(pos == 55.0 && (idx - 2.2).abs() < 1e-5, "{pos} {idx}");
    // A row that wraps, two to a line, 30 to scroll: the second line starts with the third child (2), and
    // halfway down it is halfway from that to the fifth (3).
    let grid = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "idx", "valueType": "number" }} ] }},
          {{ "type": "Layout", "name": "list", "width": 60, "height": 40, "gap": 5, "wrap": true, "scroll": true, "children": [
            {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }},
            {{ "type": "Bind", "source": "idx", "property": "scrollIndex", "direction": "twoWay" }}, {cell}, {cell}, {cell}, {cell}, {cell}, {cell} ] }} ] }}"##,
        cell = row.replace(r#""width": 50"#, r#""width": 25"#)
    ));
    let mut inst = play(&grid);
    assert_eq!(at(&mut inst, "idx", 2.0), (25.0, 2.0));
    assert_eq!(at(&mut inst, "pos", 12.5), (12.5, 1.0));
    let source = |list: &str, first: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "idx", "valueType": "number" }} ] }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }}, {list}, {first}, {row}, {row}, {row} ] }} ] }}"##
        )
    };
    let two_way = r#"{ "type": "Bind", "source": "idx", "property": "scrollIndex", "direction": "twoWay" }"#;
    // A first row further in (all of it fitting a box 200 tall, in its middle): 0 at rest, not below.
    let middle = source(two_way, row).replace(
        r#""height": 50, "padding": 5, "gap": 5, "flow": "column","#,
        r#""height": 200, "padding": 5, "gap": 5, "flow": "column", "justify": "center","#,
    );
    assert!(middle.contains("center"));
    let mut inst = play(&load(&middle));
    inst.advance(0.0);
    assert_eq!(inst.number("idx"), Some(0.0));
    // One placed `absolute` first counts: the first row is the second child.
    let header = r#"{ "type": "Layout", "absolute": true, "width": 10, "height": 10 }"#;
    let mut inst = play(&load(&source(two_way, &format!("{header}, {row}"))));
    assert_eq!(at(&mut inst, "idx", 2.0), (25.0, 2.0));
    // Bound one way, it is where its Property says: a drag or the wheel does not take it; and
    // where it cannot go (3, past its end), it goes to its end and the scene settles.
    let mut inst = play(&load(&source(r#"{ "type": "Bind", "source": "idx", "property": "scrollIndex" }"#, row)));
    drop(pixels(&mut inst));
    assert!(!inst.wheel(30.0, 40.0, 0.0, 10.0));
    inst.set_number("idx", 3.0);
    let steps = (0..10).take_while(|_| inst.advance(0.1)).count();
    assert!(steps < 10 && inst.number("pos") == Some(55.0), "{steps} {:?}", inst.number("pos"));
}

#[test]
fn a_scroll_bar_thumb_shows_how_far_and_how_much() {
    // A list 100 tall of four rows 50 tall (100 to scroll), and beside it a track 100 tall with
    // 10 of padding at the top and bottom, its thumb red: 80 to go in, as long as the half that
    // shows (40), and placed as far along as the list has gone.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 80, "height": 50 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let source = |thumb: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }} ] }},
              {{ "type": "Layout", "name": "list", "width": 80, "height": 100, "flow": "column", "scroll": true, "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled" }}, {row}, {row}, {row}, {row} ] }},
              {{ "type": "Layout", "x": 90, "width": 10, "height": 100, "paddingTop": 10, "paddingBottom": 10, "children": [
                {{ "type": "Layout", "absolute": true, "width": 10, "height": 20, "scrollBar": "list", {thumb} "children": [ {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
        )
    };
    // Where the thumb is red, down the track (every 5 from 2).
    let red = |thumb: &str, pos: f32| {
        let mut inst = play(&load(&source(thumb)));
        inst.set_number("pos", pos);
        inst.advance(0.0);
        let at = pixels(&mut inst);
        (0..20).filter(|i| at(95, 2 + i * 5) == [255, 0, 0, 255]).map(|i| 2 + i * 5).collect::<Vec<u32>>()
    };
    // At the start, 10 to 50; halfway, 30 to 70; at the end, 50 to 90.
    assert_eq!(red("", 0.0), [12, 17, 22, 27, 32, 37, 42, 47]);
    assert_eq!(red("", 50.0), [32, 37, 42, 47, 52, 57, 62, 67]);
    assert_eq!(red("", 100.0), [52, 57, 62, 67, 72, 77, 82, 87]);
    // Of its own length (20): placed only, 70 at the end.
    assert_eq!(red(r#""ownLength": true,"#, 100.0), [72, 77, 82, 87]);
    // Its own `y` is not added to where it is put; its margin is, and shortens its way (36).
    assert_eq!(red(r#""y": 6,"#, 0.0), red("", 0.0));
    assert_eq!(red(r#""marginTop": 4,"#, 0.0), [17, 22, 27, 32, 37, 42, 47, 52]);
    assert_eq!(red(r#""marginTop": 4,"#, 100.0), [52, 57, 62, 67, 72, 77, 82, 87]);
    // Of its own length and longer than its track's room (90 of 80): it stays at the start.
    let long = |pos| red(r#""ownLength": true, "minHeight": 90,"#, pos);
    assert_eq!((long(0.0), long(100.0).first().copied()), (long(100.0), Some(12)));
}

#[test]
fn two_layouts_let_go_of_both_go_on() {
    // The list of `a_layout_let_go_of_goes_on_and_snaps` twice, one under the other (the second
    // 60 lower), each with `momentum`: flicked alone, the first rests at 11.5.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let list = |name: &str, y: f32| {
        format!(
            r##"{{ "type": "Layout", "name": "{name}", "x": 10, "y": {y}, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "momentum": 0.5, "children": [
              {{ "type": "Bind", "source": "{name}", "property": "scrolled", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }}"##
        )
    };
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 140, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "a", "valueType": "number" }}, {{ "type": "Property", "name": "b", "valueType": "number" }} ] }},
          {}, {} ] }}"##,
        list("a", 10.0),
        list("b", 70.0)
    ));
    let mut inst = play(&file);
    drop(pixels(&mut inst));
    let flick = |inst: &mut Instance, y: f32| {
        inst.pointer(Pointer::Down, 30.0, y);
        inst.advance(0.0);
        for to in [y - 10.0, y - 12.0] {
            inst.pointer(Pointer::Move, 30.0, to);
            inst.advance(0.1);
        }
        inst.pointer(Pointer::Up, 30.0, y - 12.0);
    };
    flick(&mut inst, 50.0);
    flick(&mut inst, 110.0);
    for _ in 0..40 {
        inst.advance(0.5);
    }
    let (a, b) = (inst.number("a").unwrap(), inst.number("b").unwrap());
    assert!((a - 11.5).abs() < 0.06 && (b - 11.5).abs() < 0.06, "{a} {b}");
}

#[test]
fn an_elastic_layout_goes_past_its_ends_and_springs_back() {
    // The list of `a_layout_let_go_of_goes_on_and_snaps` (55 to scroll), `elastic` at 0.5: what
    // is past an end shows as its square root.
    let row = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] }"##;
    let source = |list: &str| {
        format!(
            r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }}, {{ "type": "Property", "name": "part", "valueType": "number" }} ] }},
              {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "elastic": 0.5, {list} "children": [
                {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }},
                {{ "type": "Bind", "source": "part", "property": "scrollProgress", "direction": "twoWay" }}, {row}, {row}, {row}, {row} ] }} ] }}"##
        )
    };
    let start = |source: &str| {
        let mut inst = play(&load(source));
        drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
        inst
    };
    let drag = |inst: &mut Instance, to: [f32; 2]| {
        inst.pointer(Pointer::Down, 30.0, 50.0);
        inst.advance(0.0);
        for y in to {
            inst.pointer(Pointer::Move, 30.0, y);
            inst.advance(0.1);
        }
    };
    let pos = |inst: &Instance| inst.number("pos").unwrap();
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let rest = |inst: &mut Instance| {
        let steps = (0..40).take_while(|_| inst.advance(1.0)).count();
        (pos(inst), steps < 40)
    };

    // Pulled down 16 (8 of them the threshold): 8 past its start shows as the root of 8; what
    // part of the way it has gone stays at 0.
    let mut inst = start(&source(""));
    drag(&mut inst, [60.0, 66.0]);
    assert!(near(pos(&inst), -(8f32).sqrt()) && inst.number("part") == Some(0.0), "{}", pos(&inst));
    // Held, it stays there; let go, it springs back, quickly.
    inst.advance(0.5);
    assert!(near(pos(&inst), -(8f32).sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 66.0);
    inst.advance(0.05);
    let between = pos(&inst);
    assert!(between > -(8f32).sqrt() && between < -0.5, "{between}");
    // Pressed again on its way, it stops where it is; taken on, from there as the pointer would have it.
    inst.pointer(Pointer::Down, 30.0, 50.0);
    inst.advance(0.5);
    assert_eq!(pos(&inst), between);
    inst.pointer(Pointer::Move, 30.0, 64.0);
    inst.advance(0.0);
    assert!(near(pos(&inst), -(between * between + 6.0).sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 64.0);
    assert_eq!(rest(&mut inst), (0.0, true));

    // With `momentum`, flicked toward its end (130 a second, 32 along: 65 more in half a second,
    // 42 past the end): out to the root of that past it, then back.
    let mut inst = start(&source(r#""momentum": 0.5,"#));
    drag(&mut inst, [30.0, 10.0]);
    assert_eq!(pos(&inst), 32.0);
    inst.pointer(Pointer::Up, 30.0, 10.0);
    let most = (0..200).map(|_| (inst.advance(0.02), pos(&inst)).1).fold(0f32, f32::max);
    assert!(near(most, 55.0 + (42f32).sqrt()) && inst.number("part") == Some(1.0), "{most}");
    assert_eq!(rest(&mut inst), (55.0, true));
    // With `momentum`: caught on its way back and let go at once, it is not thrown (its speed is
    // from where it shows); turned back in from past its start (from the root of 8 to 2 in a
    // tenth of a second: 8.28 a second), it goes on into its content at its momentum's pace,
    // not at the spring's.
    let mut inst = start(&source(r#""momentum": 0.5,"#));
    drag(&mut inst, [60.0, 66.0]);
    inst.pointer(Pointer::Up, 30.0, 66.0);
    inst.advance(0.02);
    inst.pointer(Pointer::Down, 30.0, 50.0);
    inst.advance(1.0 / 60.0);
    inst.pointer(Pointer::Up, 30.0, 50.0);
    assert_eq!(rest(&mut inst), (0.0, true));
    let mut inst = start(&source(r#""momentum": 0.5,"#));
    drag(&mut inst, [60.0, 66.0]);
    inst.pointer(Pointer::Move, 30.0, 62.0);
    inst.advance(0.1);
    assert!(near(pos(&inst), -2.0), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 62.0);
    inst.advance(0.1);
    assert!(pos(&inst) < -1.0, "{}", pos(&inst));
    let (at, settled) = rest(&mut inst);
    assert!(settled && near(at, -2.0 + (8f32.sqrt() - 2.0) * 5.0), "{at}");
    // The wheel turned while it is held past its start: the pointer goes on from where the
    // wheel left it (10 in, 7.17 along), not from where it would have had it.
    let mut inst = start(&source(""));
    drag(&mut inst, [60.0, 66.0]);
    assert!(inst.wheel(30.0, 40.0, 0.0, 10.0));
    inst.advance(0.0);
    assert!(near(pos(&inst), 10.0 - 8f32.sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Move, 30.0, 67.0);
    inst.advance(0.0);
    assert!(near(pos(&inst), 9.0 - 8f32.sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 67.0);
    // The wheel turned outward while it is held past its start: it takes it no further out (nor in).
    let mut inst = start(&source(""));
    drag(&mut inst, [60.0, 66.0]);
    assert!(!inst.wheel(30.0, 40.0, 0.0, -10.0));
    inst.advance(0.0);
    assert!(near(pos(&inst), -(8f32).sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 66.0);
    // An elastic list that all fits (15 to 55 down), in a list that scrolls the same way: the press (at 50) is the outer one's.
    let nested = source("").replace(
        r#"{row}, {row}, {row}, {row} ] }"#.replace("{row}", row).as_str(),
        &format!(r#"{{ "type": "Layout", "width": 50, "height": 40, "flow": "column", "scroll": true, "elastic": 0.5, "children": [ {row} ] }}, {row}, {row}, {row} ] }}"#),
    );
    assert!(nested.contains(r#""elastic": 0.5, "children": [ {"#), "{nested}");
    let mut inst = start(&nested);
    drag(&mut inst, [40.0, 30.0]);
    assert_eq!(pos(&inst), 12.0);
    inst.pointer(Pointer::Up, 30.0, 30.0);
    // Where it all fits (a box 200 tall), it bounces too.
    let mut inst = start(&source("").replace(r#""height": 50,"#, r#""height": 200,"#));
    drag(&mut inst, [60.0, 66.0]);
    assert!(near(pos(&inst), -(8f32).sqrt()), "{}", pos(&inst));
    inst.pointer(Pointer::Up, 30.0, 66.0);
    assert_eq!(rest(&mut inst), (0.0, true));
    // Not elastic: it stops at the end, as it always did.
    let mut inst = start(&source(r#""momentum": 0.5,"#).replace(r#""elastic": 0.5, "#, ""));
    drag(&mut inst, [60.0, 66.0]);
    assert_eq!(pos(&inst), 0.0);
}

#[test]
fn a_listener_moves_an_object_to_the_pointer() {
    // `knob` is 10 by 10 at (20, 20) in `track`, which is at (10, 0) and twice the size: on the
    // artboard it is 20 by 20 about (50, 40). A `drag` Listener on it moves it with the
    // pointer (`how`: whether it keeps its distance from it) and counts each move; a `move`
    // Listener on the whole artboard keeps `cursor` at the pointer.
    let scene = |how: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 200, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "moves", "valueType": "number" }} ] }},
              {{ "type": "Node", "name": "track", "x": 10, "scaleX": 2, "scaleY": 2, "children": [
                {{ "type": "Shape", "name": "knob", "x": 20, "y": 20, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }},
              {{ "type": "Node", "name": "cursor" }},
              {{ "type": "Shape", "name": "pad", "x": 150, "y": 50, "children": [ {{ "type": "Rectangle", "width": 40, "height": 40 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }},
              {{ "type": "Node", "name": "dot", "x": 5, "y": 5 }},
              {{ "type": "Node", "name": "dropped", "x": 1, "y": 1 }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "pad", "event": "move", "alignTarget": "dot", "preserveOffset": true }},
                {{ "type": "Listener", "target": "pad", "event": "up", "alignTarget": "dropped" }},
                {{ "type": "Listener", "target": "knob", "event": "drag", "alignTarget": "knob", {how} "input": "moves", "action": "add", "value": 1 }},
                {{ "type": "Listener", "event": "move", "alignTarget": "cursor" }} ] }} ] }}"##
        ))
    };
    let at = |inst: &Instance, name: &str| inst.world_matrix(object(inst.file(), name)).map(|m| (m.tx, m.ty)).unwrap();
    let start = |how: &str| play(&scene(how));
    let step = |inst: &mut Instance, kind: Pointer, x: f32, y: f32| {
        inst.pointer(kind, x, y);
        inst.advance(0.0);
        (at(inst, "knob"), at(inst, "cursor"), inst.number("moves").unwrap())
    };

    // `dot` goes as the pointer goes while that is over `pad` (130 to 170 across, 30 to 70
    // down), from where the two are as the pointer comes onto it: not from where it was before.
    let mut inst = start("");
    step(&mut inst, Pointer::Move, 100.0, 100.0);
    step(&mut inst, Pointer::Move, 140.0, 40.0);
    assert_eq!(at(&inst, "dot"), (5.0, 5.0));
    step(&mut inst, Pointer::Move, 150.0, 60.0);
    assert_eq!(at(&inst, "dot"), (15.0, 25.0));
    // (A click on the way changes nothing of that: it goes on from where it is.)
    step(&mut inst, Pointer::Down, 150.0, 60.0);
    step(&mut inst, Pointer::Up, 150.0, 60.0);
    step(&mut inst, Pointer::Move, 155.0, 65.0);
    assert_eq!(at(&inst, "dot"), (20.0, 30.0));
    // (Off it and on again somewhere else, it does not jump there.)
    step(&mut inst, Pointer::Move, 100.0, 100.0);
    step(&mut inst, Pointer::Move, 165.0, 35.0);
    assert_eq!(at(&inst, "dot"), (20.0, 30.0));
    // A Listener that fires as the pointer leaves the surface has no pointer to go to: the
    // release on `pad` put `dropped` there, and a press that then leaves moves it nowhere.
    assert_eq!(at(&inst, "dropped"), (150.0, 60.0));
    step(&mut inst, Pointer::Down, 165.0, 35.0);
    step(&mut inst, Pointer::Exit, 0.0, 0.0);
    assert_eq!(at(&inst, "dropped"), (150.0, 60.0));

    // A pointer that only moves is no drag, on the knob or off it; the cursor is where it is.
    let mut inst = start("");
    assert_eq!(step(&mut inst, Pointer::Move, 120.0, 130.0), ((50.0, 40.0), (120.0, 130.0), 0.0));
    assert_eq!(step(&mut inst, Pointer::Move, 54.0, 44.0), ((50.0, 40.0), (54.0, 44.0), 0.0));
    // Pressed on the knob and moved, the knob is at the pointer (its `x` / `y` are set in
    // `track`: the pointer's place there), also once the pointer is far off it; each move counts.
    assert_eq!(step(&mut inst, Pointer::Down, 54.0, 44.0).0, (50.0, 40.0));
    assert_eq!(step(&mut inst, Pointer::Move, 84.0, 54.0), ((84.0, 54.0), (84.0, 54.0), 1.0));
    assert_eq!(inst.property(object(inst.file(), "knob"), p::X), Some(37.0));
    assert_eq!(step(&mut inst, Pointer::Move, 180.0, 190.0), ((180.0, 190.0), (180.0, 190.0), 2.0));
    // Let go, it stays; the pointer moves on alone.
    step(&mut inst, Pointer::Up, 180.0, 190.0);
    assert_eq!(step(&mut inst, Pointer::Move, 100.0, 100.0), ((180.0, 190.0), (100.0, 100.0), 2.0));
    // A press that began somewhere else is no drag of the knob, though it moves over it.
    step(&mut inst, Pointer::Up, 100.0, 100.0);
    step(&mut inst, Pointer::Down, 100.0, 100.0);
    assert_eq!(step(&mut inst, Pointer::Move, 180.0, 190.0).0, (180.0, 190.0));
    assert_eq!(step(&mut inst, Pointer::Move, 185.0, 195.0), ((180.0, 190.0), (185.0, 195.0), 2.0));
    // And one that leaves the surface is over: back again, the pointer does not have the knob.
    let mut inst = start("");
    step(&mut inst, Pointer::Down, 54.0, 44.0);
    step(&mut inst, Pointer::Exit, 54.0, 44.0);
    assert_eq!(step(&mut inst, Pointer::Move, 84.0, 54.0), ((50.0, 40.0), (84.0, 54.0), 0.0));

    // With `preserveOffset` the knob keeps the distance from the pointer that it had when it
    // was pressed (4 right of its middle and 4 down): it goes as far as the pointer goes.
    let mut inst = start(r#""preserveOffset": true,"#);
    step(&mut inst, Pointer::Down, 54.0, 44.0);
    assert_eq!(step(&mut inst, Pointer::Move, 84.0, 54.0).0, (80.0, 50.0));
    assert_eq!(step(&mut inst, Pointer::Move, 24.0, 144.0).0, (20.0, 140.0));
    // (From each press anew.)
    step(&mut inst, Pointer::Up, 24.0, 144.0);
    step(&mut inst, Pointer::Down, 12.0, 132.0);
    assert_eq!(step(&mut inst, Pointer::Move, 112.0, 32.0).0, (120.0, 40.0));

    // A press on what is dragged, in a Layout that scrolls, is the one's whose way the
    // pointer sets off (here a list with 55 to scroll down, whose first row is dragged):
    // across the list it is the drag's, and stays so however far down it then goes; down
    // the list it is the list's, as a press on any row is.
    let row = |name: &str| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "children": [ {{ "type": "Rectangle", "width": 50, "height": 20 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }}"##
        )
    };
    let list = format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "moves", "valueType": "number" }} ] }},
          {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, SNAP "children": [ {}, {}, {}, {} ] }},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
            {{ "type": "Listener", "target": "a", "event": "drag", "input": "moves", "action": "add", "value": 1 }} ] }} ] }}"##,
        row("a"),
        row("b"),
        row("c"),
        row("d")
    );
    let scrolled = |inst: &Instance| inst.property(object(inst.file(), "list"), p::SCROLLED).unwrap();
    let press = |inst: &mut Instance, path: &[(Pointer, f32, f32)]| {
        for &(kind, x, y) in path {
            inst.pointer(kind, x, y);
            inst.advance(0.0);
        }
        (scrolled(inst), inst.number("moves").unwrap())
    };
    let mut inst = play(&load(&list.replace("SNAP", "")));
    drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
                             // Off across, 20 with 9 of drift down: the drag's, and then 25 down without the list moving.
    let across = [(Pointer::Down, 40.0, 30.0), (Pointer::Move, 60.0, 21.0), (Pointer::Move, 60.0, 5.0), (Pointer::Up, 60.0, 5.0)];
    assert_eq!(press(&mut inst, &across), (0.0, 2.0));
    // Off down the list: the list's (25, less the 8 of the threshold), and no drag.
    let down = [(Pointer::Down, 40.0, 30.0), (Pointer::Move, 40.0, 15.0), (Pointer::Move, 40.0, 5.0), (Pointer::Up, 40.0, 5.0)];
    assert_eq!(press(&mut inst, &down), (17.0, 2.0));
    // (Which way is asked once the pointer has gone further than the threshold: 2 across and
    // 1 down decides nothing (it is a move of the drag, the one it gets), and the 25 down
    // that follow are the list's. And further down than across is the list's, though it is
    // across by more than the threshold too.)
    let undecided = [(Pointer::Down, 40.0, 30.0), (Pointer::Move, 42.0, 31.0), (Pointer::Move, 42.0, 5.0)];
    let mostly_down = [(Pointer::Down, 40.0, 30.0), (Pointer::Move, 50.0, 5.0), (Pointer::Move, 50.0, 5.0)];
    for (path, want) in [(undecided, (17.0, 1.0)), (mostly_down, (17.0, 0.0))] {
        let mut inst = play(&load(&list.replace("SNAP", "")));
        drop(pixels(&mut inst));
        assert_eq!(press(&mut inst, &path), want, "{path:?}");
    }
    // (Where another list has the press the other way, neither lets go for the drag: across
    // the one is along the other. A strip that scrolls sideways in a page that scrolls down,
    // with something to drag in the strip: off sideways the strip scrolls, and the page
    // still scrolls when the pointer then goes down.)
    let page = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "moves", "valueType": "number" } ] },
          { "type": "Layout", "name": "page", "width": 100, "height": 60, "flow": "column", "scroll": true, "children": [
            { "type": "Layout", "name": "strip", "width": 100, "height": 40, "scroll": true, "children": [
              { "type": "Shape", "name": "tile", "children": [ { "type": "Rectangle", "width": 200, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 100 }, { "type": "Fill", "color": "#0000ff" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "tile", "event": "drag", "input": "moves", "action": "add", "value": 1 } ] } ] }"##,
    );
    let mut inst = play(&page);
    drop(pixels(&mut inst));
    for (kind, x, y) in [(Pointer::Down, 60.0, 20.0), (Pointer::Move, 40.0, 21.0), (Pointer::Move, 40.0, 1.0), (Pointer::Up, 40.0, 1.0)] {
        inst.pointer(kind, x, y);
        inst.advance(0.0);
    }
    let gone = |name: &str| inst.property(object(inst.file(), name), p::SCROLLED).unwrap();
    assert_eq!((gone("strip"), gone("page")), (12.0, 11.0));
    // (A list that snaps and was stopped between two rows by such a press goes to a row when
    // the drag takes the press from it: let go of there, as it would be by a release.)
    let mut inst = play(&load(&list.replace("SNAP", r#""snap": true,"#)));
    drop(pixels(&mut inst));
    assert!(inst.wheel(40.0, 30.0, 0.0, 14.0));
    inst.advance(0.0);
    press(&mut inst, &[(Pointer::Down, 40.0, 15.0), (Pointer::Move, 60.0, 16.0)]);
    for _ in 0..20 {
        inst.advance(0.5);
    }
    assert_eq!((scrolled(&inst), inst.number("moves")), (25.0, Some(1.0)));

    // A drag in a nested artboard goes on where the pointer has left what shows it: the box
    // of a list, here (30 tall, with 50 to scroll; the Row, 40 tall, counts each move of a
    // drag that began on its knob, and each move of the pointer over it).
    let nested = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 100, "height": 120, "children": [
          { "type": "Layout", "name": "list", "width": 100, "height": 30, "flow": "column", "scroll": true, "children": [ { "type": "NestedArtboard", "name": "row", "artboard": "Row" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] },
        { "type": "Artboard", "name": "Row", "width": 100, "height": 40, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "moves", "valueType": "number" }, { "type": "Property", "name": "over", "valueType": "number" } ] },
          { "type": "Shape", "name": "knob", "x": 50, "y": 20, "children": [ { "type": "Rectangle", "width": 20, "height": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "knob", "event": "drag", "input": "moves", "action": "add", "value": 1 },
            { "type": "Listener", "event": "move", "input": "over", "action": "add", "value": 1 } ] } ] }"##,
    );
    let mut inst = play(&nested);
    drop(pixels(&mut inst));
    // (Off across, so the press is the drag's; then down past the list's box, first over the
    // foot of the Row that the list cuts off, then past the Row: the drag goes on, and
    // nothing else in the Row has the pointer where it is not to be seen.)
    for (kind, x, y) in [
        (Pointer::Down, 50.0, 20.0),
        (Pointer::Move, 70.0, 22.0),
        (Pointer::Move, 70.0, 35.0),
        (Pointer::Move, 70.0, 110.0),
        (Pointer::Up, 70.0, 110.0),
        (Pointer::Move, 50.0, 20.0),
    ] {
        inst.pointer(kind, x, y);
        inst.advance(0.0);
    }
    assert_eq!((inst.number("row/moves"), inst.number("row/over"), inst.property(object(inst.file(), "list"), p::SCROLLED)), (Some(3.0), Some(2.0), Some(0.0)));
    // And the other way about: what is dragged in the artboard lies over a list in a nested
    // one (`pos` there is how far that has gone), which lets go of the press as well.
    let over = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 100, "height": 120, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "moves", "valueType": "number" } ] },
          { "type": "NestedArtboard", "name": "panel", "artboard": "Panel" },
          { "type": "Shape", "name": "grab", "x": 50, "y": 20, "children": [ { "type": "Rectangle", "width": 20, "height": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "grab", "event": "drag", "input": "moves", "action": "add", "value": 1 } ] } ] },
        { "type": "Artboard", "name": "Panel", "width": 100, "height": 50, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Layout", "width": 100, "height": 50, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 90 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] }"##,
    );
    let mut inst = play(&over);
    drop(pixels(&mut inst)); // drawn once: the pointer is placed by the last view
    for (kind, x, y) in [(Pointer::Down, 50.0, 20.0), (Pointer::Move, 70.0, 22.0), (Pointer::Move, 70.0, 2.0), (Pointer::Up, 70.0, 2.0)] {
        inst.pointer(kind, x, y);
        inst.advance(0.0);
    }
    assert_eq!((inst.number("moves"), inst.number("panel/pos")), (Some(2.0), Some(0.0)));
    // (Off what is dragged, the press is the list's: 15 up, less the 8 of the threshold.)
    for (kind, y) in [(Pointer::Down, 45.0), (Pointer::Move, 30.0), (Pointer::Up, 30.0)] {
        inst.pointer(kind, 50.0, y);
        inst.advance(0.0);
    }
    assert_eq!((inst.number("moves"), inst.number("panel/pos")), (Some(2.0), Some(7.0)));

    // What cannot work is refused when the file is read: an object of another artboard to
    // move, a Listener that hears no pointer, a distance to keep with nothing to move.
    let refused = |listener: &str| {
        let source = format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [ {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "Node", "name": "here" }}, {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", {listener} }} ] }} ] }} ] }}"#
        );
        json::compile(&source, &|_| unreachable!()).and_then(|objects| File::from_objects(objects).map(|_| ())).err().map(|e| e.0).unwrap_or_default()
    };
    assert_eq!(refused(r#""event": "move", "alignTarget": "here""#), "");
    assert!(refused(r#""event": "keyDown", "alignTarget": "here""#).contains("'alignTarget' is for a Listener of a pointer event"));
    assert!(refused(r#""event": "change", "with": "n", "alignTarget": "here""#).contains("'alignTarget' is for a Listener of a pointer event"));
    assert!(refused(r#""event": "move", "preserveOffset": true"#).contains("'preserveOffset' is for a Listener with 'alignTarget'"));
    // (Said to be off, as an inspector's checkbox leaves it, it asks for nothing.)
    assert_eq!(refused(r#""event": "move", "preserveOffset": false"#), "");
    // (The compiler finds an object by its name in the artboard; a file made by hand can point anywhere.)
    let mut objects = json::compile(
        r#"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [ { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Node", "name": "here" }, { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "move", "alignTarget": "here" } ] } ] } ] }"#,
        &|_| unreachable!(),
    )
    .unwrap();
    let (listener, model) = (
        objects.iter().position(|o| o.type_key == zuri_core::schema::t::LISTENER).unwrap(),
        objects.iter().position(|o| o.type_key == zuri_core::schema::t::VIEW_MODEL).unwrap(),
    );
    let aligned = objects[listener].props.iter().position(|(key, _)| *key == p::ALIGN_TARGET).unwrap();
    objects[listener].props[aligned].1 = zuri_core::format::Value::Uint(model as u64);
    assert!(File::from_objects(objects).err().is_some_and(|e| e.0.contains("'alignTarget' must be an object of this artboard")));
}

#[test]
fn the_scene_has_one_pointer_and_one_button() {
    // A square at (20, 20) to (60, 60) that reports a click on it, the pointer coming
    // onto it and leaving it; the artboard reports every release.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Event", "name": "clicked" }, { "type": "Event", "name": "released" },
          { "type": "Event", "name": "entered" }, { "type": "Event", "name": "left" },
          { "type": "Shape", "name": "a", "x": 40, "y": 40, "children": [ { "type": "Rectangle", "width": 40, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "a", "event": "click", "emit": "clicked" },
            { "type": "Listener", "target": "a", "event": "enter", "emit": "entered" },
            { "type": "Listener", "target": "a", "event": "exit", "emit": "left" },
            { "type": "Listener", "event": "up", "emit": "released" } ] } ] }"##,
    );
    // What a host with several pointers sends: (pointer, button, kind, on the square or beside it).
    // Returns which of them were the scene's, and what the scene reported.
    use Pointer::{Down, Exit, Move, Up};
    let feed = |inst: &mut Instance, events: &[(u32, u32, Pointer, bool)]| {
        inst.take_events();
        let taken: Vec<bool> =
            events.iter().map(|(pointer, button, kind, on)| inst.pointer_of(*pointer, *button, *kind, if *on { 40.0 } else { 5.0 }, 40.0)).collect();
        inst.advance(0.0);
        (taken, inst.take_events())
    };
    let heard = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();

    // A second pointer that presses and lets go beside a press is not the scene's: the first one's click counts.
    let mut inst = play(&file);
    assert_eq!(
        feed(&mut inst, &[(1, 0, Down, true), (2, 0, Down, false), (2, 0, Up, false), (1, 0, Up, true)]),
        (vec![true, false, false, true], heard(&["entered", "clicked", "released"]))
    );
    // Nor is it when it stays on after the first has let go: it moves and lets go unheard.
    // Then it can press on its own.
    assert_eq!(
        feed(&mut inst, &[(1, 0, Down, true), (2, 0, Down, false), (1, 0, Up, true), (2, 0, Move, false), (2, 0, Up, false)]),
        (vec![true, false, true, false, false], heard(&["clicked", "released"]))
    );
    assert_eq!(feed(&mut inst, &[(2, 0, Down, true), (2, 0, Up, true)]), (vec![true, true], heard(&["clicked", "released"])));
    // One whose release beside a press the host never reported presses anew all the same.
    assert_eq!(
        feed(&mut inst, &[(1, 0, Down, true), (2, 0, Down, false), (1, 0, Up, true), (2, 0, Down, true), (2, 0, Up, true)]).0,
        [true, false, true, true, true]
    );
    // One that pressed and let go beside a press is the scene's again once the press is over: it leaves the square.
    assert_eq!(
        feed(&mut inst, &[(5, 0, Down, true), (1, 0, Down, false), (1, 0, Up, false), (5, 0, Up, true), (1, 0, Move, false)]),
        (vec![true, false, false, true, true], heard(&["clicked", "released", "left"]))
    );

    // Another button does not press, and its release is no release: not on its own, and
    // not in the middle of a press, which goes on until the primary button is let go.
    assert_eq!(feed(&mut inst, &[(1, 2, Down, true), (1, 2, Up, true)]), (vec![false, false], heard(&[])));
    assert_eq!(
        feed(&mut inst, &[(1, 0, Down, true), (1, 2, Down, true), (1, 2, Up, true), (1, 0, Up, true)]),
        (vec![true, false, false, true], heard(&["entered", "clicked", "released"]))
    );

    // The pointer that is pressing leaves: the press is over (the artboard hears its
    // release), and another pointer can press.
    assert_eq!(
        feed(&mut inst, &[(1, 0, Down, true), (1, 0, Exit, false), (2, 0, Down, true), (2, 0, Up, true)]),
        (vec![true, true, true, true], heard(&["left", "released", "entered", "clicked", "released"]))
    );
    // A host with one pointer has pointer 0, button 0.
    let mut inst = play(&file);
    inst.pointer(Down, 40.0, 40.0);
    assert_eq!(feed(&mut inst, &[(7, 0, Move, true), (0, 0, Up, true)]), (vec![false, true], heard(&["clicked", "released"])));
}

#[test]
fn what_a_clip_cuts_away_is_not_there_to_touch() {
    // A group with a square right across the artboard, clipped to a circle of 40 in the
    // middle (`how`: in what way), and a bar in a group in it; and beside the group a
    // square that is clipped so itself. A press on the group, on the bar, and on each
    // square is told.
    let heard = |how: &str, x: f32, y: f32| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Event", "name": "group" }}, {{ "type": "Event", "name": "bar" }}, {{ "type": "Event", "name": "square" }}, {{ "type": "Event", "name": "alone" }},
              {{ "type": "Shape", "name": "mask", "x": 50, "y": 50, "children": [ {{ "type": "Ellipse", "width": 40, "height": 40 }} ] }},
              {{ "type": "Node", "name": "group", "children": [
                {{ "type": "Clip", "source": "mask" {how} }},
                {{ "type": "Shape", "name": "square", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }},
                {{ "type": "Node", "children": [
                  {{ "type": "Shape", "name": "bar", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 10 }}, {{ "type": "Fill", "color": "#0000ff" }} ] }} ] }} ] }},
              {{ "type": "Shape", "name": "alone", "x": 50, "y": 50, "children": [
                {{ "type": "Clip", "source": "mask" {how} }}, {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [
                {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "alone", "event": "down", "emit": "alone" }},
                {{ "type": "Listener", "target": "group", "event": "down", "emit": "group" }},
                {{ "type": "Listener", "target": "bar", "event": "down", "emit": "bar" }},
                {{ "type": "Listener", "target": "square", "event": "down", "emit": "square" }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        inst.pointer(Pointer::Down, x, y);
        inst.pointer(Pointer::Up, x, y);
        inst.advance(0.0);
        (inst.take_events(), inst.hit_test(x, y).is_some())
    };
    let all = ["alone", "group", "bar", "square"].map(String::from).to_vec();
    // In the circle all of them hear it, and the editor picks something there. Beside the
    // circle, where the square and the bar are and are not drawn, none does, and
    // nothing is picked.
    assert_eq!(heard("", 50.0, 50.0), (all.clone(), true));
    assert_eq!(heard("", 90.0, 50.0), (vec![], false));
    // Inverted, it is the other way about: the hole in the middle is not there to touch.
    // (What is picked there is the circle itself, which is no part of the group.)
    let inverted = r#", "invert": true"#;
    assert_eq!(heard(inverted, 50.0, 50.0), (vec![], true));
    assert_eq!(heard(inverted, 90.0, 50.0), (all.clone(), true));
    // Off, it cuts nothing away.
    assert_eq!(heard(r#", "clip": false"#, 90.0, 50.0), (all, true));
}

#[test]
fn an_opaque_target_keeps_the_pointer_from_what_is_under_it() {
    // `back` is 60 square at (10, 10); `front`, drawn after it, is 40 square at (50, 50):
    // they overlap from 50 to 70. Each reports a press, and `back` the pointer leaving it.
    let rect = |name: &str, at: u32, size: u32, more: &str| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "x": {at}, "y": {at}, {more} "children": [ {{ "type": "Rectangle", "width": {size}, "height": {size} }}, {{ "type": "Fill", "color": "#ffffff" }} ] }}"##
        )
    };
    let heard = |back: &str, front: &str, presses: &[(f32, f32)]| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Event", "name": "back" }}, {{ "type": "Event", "name": "front" }}, {{ "type": "Event", "name": "left" }},
              {}, {},
              {{ "type": "StateMachine", "name": "m", "children": [
                {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "back", "event": "down", "emit": "back" }},
                {{ "type": "Listener", "target": "back", "event": "exit", "emit": "left" }},
                {{ "type": "Listener", "target": "front", "event": "down", "emit": "front" }} ] }} ] }}"##,
            rect("back", 40, 60, back),
            rect("front", 70, 40, front)
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        for (x, y) in presses {
            inst.pointer(Pointer::Down, *x, *y);
            inst.pointer(Pointer::Up, *x, *y);
        }
        inst.advance(0.0);
        inst.take_events()
    };
    let opaque = r#""opaque": true,"#;
    // A press where they overlap is for both. With `front` opaque it is for `front`
    // alone, and the pointer, which was on `back` beside it, has left `back` though it is
    // still over it. What is drawn under does not shield what is over it.
    assert_eq!(heard("", "", &[(60.0, 60.0)]), ["back", "front"]);
    assert_eq!(heard("", opaque, &[(20.0, 20.0), (60.0, 60.0)]), ["back", "left", "front"]);
    assert_eq!(heard(opaque, "", &[(60.0, 60.0)]), ["back", "front"]);

    // A group that is opaque shields what is under it and not what is in it; one in a
    // nested artboard shields what the artboard around has under it, and an opaque shape
    // over a nested artboard keeps the pointer from what is in that.
    let nests = |parent: &str, child: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [ {{ "type": "Event", "name": "under" }}, {parent},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "under", "event": "down", "emit": "under" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Card", "width": 40, "height": 40, "children": [ {{ "type": "Event", "name": "card" }},
              {{ "type": "Shape", "name": "face", "x": 20, "y": 20, {child} "children": [ {{ "type": "Rectangle", "width": 40, "height": 40 }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "face", "event": "down", "emit": "card" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Loose", "width": 40, "height": 40, "clip": false, "children": [ {{ "type": "Event", "name": "card" }},
              {{ "type": "Shape", "name": "face", "x": 20, "y": 20, {child} "children": [ {{ "type": "Rectangle", "width": 40, "height": 40 }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "face", "event": "down", "emit": "card" }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        inst.pointer(Pointer::Down, 60.0, 60.0);
        inst.advance(0.0);
        // (In whatever order the two artboards report.)
        let mut events = inst.take_events();
        events.sort();
        events
    };
    let (under, card) = (rect("under", 40, 60, ""), r#"{ "type": "NestedArtboard", "artboard": "Card", "x": 50, "y": 50 }"#);
    assert_eq!(nests(&format!("{under}, {card}"), ""), ["card", "under"]);
    assert_eq!(nests(&format!("{under}, {card}"), opaque), ["card"]);
    assert_eq!(nests(&format!("{card}, {under}"), opaque), ["card", "under"], "the card is under: it shields nothing");
    let lid = format!(r#"{{ "type": "Node", "opaque": true, "children": [ {} ] }}"#, rect("lid", 70, 40, ""));
    assert_eq!(nests(&format!("{card}, {under}, {lid}"), ""), Vec::<String>::new());
    assert_eq!(nests(&format!("{card}, {}", rect("under", 40, 60, opaque)), ""), ["under"], "it hears what it shields others from");
    // A nested artboard that is itself opaque shields by its box, and so does a group
    // that holds one. What is not drawn shields nothing: an opaque shape faded to nothing,
    // or one that its artboard cuts off (the card's face moved 30 out of its box, to where
    // the press is: on the parent's shape, beside what shows of the card).
    let boxed = r#"{ "type": "NestedArtboard", "artboard": "Card", "x": 50, "y": 50, "opaque": true }"#;
    assert_eq!(
        [nests(&format!("{under}, {boxed}"), ""), nests(&format!(r#"{under}, {{ "type": "Node", "opaque": true, "children": [ {card} ] }}"#), "")],
        [["card"], ["card"]]
    );
    assert_eq!(nests(&format!("{under}, {}", rect("ghost", 70, 40, r#""opaque": true, "opacity": 0,"#)), ""), ["under"]);
    let parked = r#"{ "type": "NestedArtboard", "artboard": "Card", "x": 0, "y": 40 }"#;
    // Nor is it there to be pressed; in a card that does not clip, it is both.
    assert_eq!(nests(&format!("{under}, {parked}"), r#""opaque": true, "x": 50,"#), ["under"]);
    assert_eq!(nests(&format!("{under}, {}", parked.replace("Card", "Loose")), r#""opaque": true, "x": 50,"#), ["card"]);
    // Nor does a card scaled to nothing shield: the pointer is nowhere in it.
    let flat = r#"{ "type": "NestedArtboard", "artboard": "Card", "x": 50, "y": 50, "scaleX": 0 }"#;
    assert_eq!(nests(&format!("{under}, {flat}"), r#""opaque": true, "x": 10, "y": 10,"#), ["under"]);

    // Nor is what an artboard around it cuts off: an Inner nested 20 along in a Card 40
    // wide is pressed where the Card shows it, and not where it sticks out of the Card.
    // (Nor does a Listener with no target, which hears all of its artboard, hear it
    // there.) And a Layout that sticks out of its artboard is not wheeled out there, nor
    // is one in the Inner wheeled or dragged where the Card cuts the Inner off.
    let scene = r##"{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [ { "type": "NestedArtboard", "artboard": "Card", "x": 10, "y": 10 },
          { "type": "Layout", "name": "list", "x": 60, "y": 60, "width": 100, "height": 30, "flow": "column", "scroll": true, "children": [
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 100, "height": 200 } ] } ] } ] },
        { "type": "Artboard", "name": "Card", "width": 40, "height": 40, "children": [ { "type": "NestedArtboard", "artboard": "Inner", "x": 20 } ] },
        { "type": "Artboard", "name": "Inner", "width": 40, "height": 40, "children": [ { "type": "Event", "name": "inner" },
          { "type": "Shape", "name": "face", "x": 20, "y": 20, "children": [ { "type": "Rectangle", "width": 40, "height": 40 } ] },
          { "type": "Layout", "width": 40, "height": 40, "flow": "column", "scroll": true, "children": [
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 200 } ] } ] },
          { "type": "StateMachine", "name": "m", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "face", "event": "down", "emit": "inner" }, { "type": "Listener", "event": "down", "emit": "inner" } ] } ] },
        { "type": "Artboard", "name": "Mid", "width": 80, "height": 40, "children": [ { "type": "NestedArtboard", "artboard": "Inner", "x": 20 } ] }"##;
    let pressed = |scene: &str| {
        let mut inst = play(&load(scene));
        drop(pixels(&mut inst));
        [45.0, 65.0].map(|x| {
            inst.pointer(Pointer::Down, x, 30.0);
            inst.pointer(Pointer::Up, x, 30.0);
            inst.advance(0.0);
            inst.take_events().len()
        })
    };
    assert_eq!(pressed(scene), [2, 0]);
    // The same with an artboard between them that does not cut the Inner off itself (a
    // Mid 80 wide), and a Card that does not clip cuts nothing off.
    let with = |old: &str, new: &str| {
        assert!(scene.contains(old), "the scene has no {old}");
        scene.replace(old, new)
    };
    assert_eq!(pressed(&with(r#""artboard": "Inner", "x": 20 } ] },"#, r#""artboard": "Mid" } ] },"#)), [2, 0]);
    assert_eq!(pressed(&with(r#""name": "Card","#, r#""name": "Card", "clip": false,"#)), [2, 2]);
    let mut inst = play(&load(scene));
    drop(pixels(&mut inst));
    assert_eq!([inst.wheel(80.0, 70.0, 0.0, 10.0), inst.wheel(120.0, 70.0, 0.0, 10.0)], [true, false]);
    assert_eq!([inst.wheel(65.0, 30.0, 0.0, 10.0), inst.wheel(45.0, 30.0, 0.0, 10.0)], [false, true]);
    let mut dragged = |x: f32| {
        // (A point on the red head of the list, which a scroll of 18 takes away.)
        let before = pixels(&mut inst)(40, 12);
        for (kind, y) in [(Pointer::Down, 40.0), (Pointer::Move, 15.0), (Pointer::Up, 15.0)] {
            inst.pointer(kind, x, y);
        }
        inst.advance(0.0);
        pixels(&mut inst)(40, 12) != before
    };
    assert_eq!([dragged(65.0), dragged(45.0)], [false, true]);

    // A press that began in a nested artboard and passes over something opaque is still
    // its press: the click is heard when it is let go back there, once.
    let pressed = {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [ {card}, {} ] }},
            {{ "type": "Artboard", "name": "Card", "width": 40, "height": 40, "children": [ {{ "type": "Event", "name": "clicked" }},
              {{ "type": "Shape", "name": "face", "x": 20, "y": 20, "children": [ {{ "type": "Rectangle", "width": 40, "height": 40 }} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "face", "event": "click", "emit": "clicked" }} ] }} ] }}"##,
            rect("tip", 80, 20, opaque)
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        for (kind, at) in [(Pointer::Down, 60.0), (Pointer::Move, 80.0), (Pointer::Move, 60.0), (Pointer::Up, 60.0)] {
            inst.pointer(kind, at, at);
        }
        inst.advance(0.0);
        inst.take_events()
    };
    assert_eq!(pressed, ["clicked"]);

    // It can be bound: a lid that is opaque while `on` is.
    let bound = load(&format!(
        r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [ {{ "type": "Event", "name": "back" }},
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "on", "valueType": "bool" }} ] }},
          {}, {{ "type": "Shape", "name": "lid", "x": 70, "y": 70, "children": [ {{ "type": "Rectangle", "width": 40, "height": 40 }}, {{ "type": "Bind", "source": "on", "property": "opaque" }} ] }},
          {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
            {{ "type": "Listener", "target": "back", "event": "down", "emit": "back" }} ] }} ] }}"##,
        rect("back", 40, 60, "")
    ));
    let mut inst = play(&bound);
    drop(pixels(&mut inst));
    let mut press = |on: bool| {
        inst.set_bool("on", on);
        inst.advance(0.0);
        inst.pointer(Pointer::Down, 60.0, 60.0);
        inst.pointer(Pointer::Up, 60.0, 60.0);
        inst.advance(0.0);
        inst.take_events().len()
    };
    assert_eq!([press(false), press(true), press(false)], [1, 0, 1]);

    // A Listener on a group hears a press on what is opaque in it (that is of the group),
    // and not one on what in it lies under that.
    let group = |x: f32| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [ {{ "type": "Event", "name": "group" }},
              {{ "type": "Node", "name": "g", "children": [ {}, {} ] }},
              {{ "type": "StateMachine", "name": "m", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "target": "g", "event": "down", "emit": "group" }} ] }} ] }}"##,
            rect("low", 40, 60, ""),
            rect("high", 70, 40, opaque)
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        inst.pointer(Pointer::Down, x, x);
        inst.advance(0.0);
        inst.take_events().len()
    };
    assert_eq!([group(20.0), group(60.0), group(80.0)], [1, 1, 1]);

    // Nor is a Layout under one scrolled, by a drag or by the wheel.
    let scrolled = |lid: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Layout", "name": "list", "width": 100, "height": 50, "flow": "column", "scroll": true, "children": [
                {{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 100, "height": 200 }} ] }} ] }} {lid} ] }}"##
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        let wheel = inst.wheel(25.0, 25.0, 0.0, 10.0);
        inst.pointer(Pointer::Down, 25.0, 40.0);
        inst.pointer(Pointer::Move, 25.0, 10.0);
        inst.advance(0.0);
        (wheel, inst.property(object(inst.file(), "list"), p::SCROLLED).unwrap())
    };
    assert_eq!([scrolled(""), scrolled(&format!(", {}", rect("lid", 25, 50, opaque)))], [(true, 32.0), (false, 0.0)]);
    // Nor by a press or the wheel on something opaque of its own, drawn over its box: a
    // header that keeps its place.
    let header = |more: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "Layout", "name": "list", "width": 100, "height": 50, "flow": "column", "scroll": true, "children": [
                {{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 100, "height": 200 }} ] }},
                {{ "type": "Shape", "absolute": true, "x": 50, "y": 10, {more} "children": [ {{ "type": "Rectangle", "width": 100, "height": 20 }} ] }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        [inst.wheel(50.0, 10.0, 0.0, 10.0), inst.wheel(50.0, 40.0, 0.0, 10.0)]
    };
    assert_eq!([header(""), header(opaque)], [[true, true], [false, true]]);
}

#[test]
fn the_wheel_brings_what_is_under_the_pointer_to_it() {
    // A list 50 tall of two rows 40 tall. Each says when the pointer comes onto it, and `a` when it leaves.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "Event", "name": "on a" }, { "type": "Event", "name": "off a" }, { "type": "Event", "name": "on b" },
          { "type": "Layout", "name": "list", "width": 100, "height": 50, "flow": "column", "scroll": true, "children": [
            { "type": "Shape", "name": "a", "children": [ { "type": "Rectangle", "width": 100, "height": 40 }, { "type": "Fill", "color": "#ffffff" } ] },
            { "type": "Shape", "name": "b", "children": [ { "type": "Rectangle", "width": 100, "height": 40 }, { "type": "Fill", "color": "#ffffff" } ] } ] },
          { "type": "StateMachine", "name": "m", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "a", "event": "enter", "emit": "on a" }, { "type": "Listener", "target": "a", "event": "exit", "emit": "off a" },
            { "type": "Listener", "target": "b", "event": "enter", "emit": "on b" } ] } ] }"##,
    );
    let heard = |inst: &mut Instance| (inst.advance(0.0), inst.take_events());
    let over_a = || {
        let mut inst = play(&file);
        drop(pixels(&mut inst));
        inst.pointer(Pointer::Move, 50.0, 30.0);
        assert_eq!(heard(&mut inst).1, ["on a"]);
        inst
    };
    // The wheel takes the list 20 up: `b` is under the pointer, which has not moved, once
    // the scene has advanced (which says that there is more to come: something moved).
    let mut inst = over_a();
    assert!(inst.wheel(50.0, 30.0, 0.0, 20.0));
    assert_eq!(heard(&mut inst), (true, vec!["off a".to_string(), "on b".to_string()]));
    assert_eq!(heard(&mut inst).1, Vec::<String>::new());
    // In the middle of a press it is the press that says where the pointer is.
    inst.pointer(Pointer::Down, 50.0, 30.0);
    assert!(inst.wheel(50.0, 30.0, 0.0, -20.0));
    assert_eq!(heard(&mut inst).1, Vec::<String>::new());
    // A pointer that has gone on by then is where it went: to the top of the list, on `a`
    // still; or off the surface, on nothing.
    let mut inst = over_a();
    assert!(inst.wheel(50.0, 30.0, 0.0, 20.0));
    inst.pointer(Pointer::Move, 50.0, 5.0);
    assert_eq!(heard(&mut inst).1, Vec::<String>::new());
    let mut inst = over_a();
    assert!(inst.wheel(50.0, 30.0, 0.0, 20.0));
    inst.pointer(Pointer::Exit, 50.0, 30.0);
    assert_eq!(heard(&mut inst).1, ["off a"]);
}

#[test]
fn a_layout_that_is_being_keyed_is_not_scrolled_by_hand() {
    // A list of one tall row, and an animation that keys where it is scrolled to. In the
    // state `free` nothing keys it; in `led`, which a trigger goes to, `lead` does; and
    // `mixed`, which another goes to in a second's cross-fade, blends `other` and `lead`.
    let source = r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "go", "valueType": "trigger" },
            { "type": "Property", "name": "on", "valueType": "trigger" }, { "type": "Property", "name": "mix", "valueType": "number" } ] },
          { "type": "Event", "name": "clicked" },
          { "type": "Layout", "name": "list", "width": 100, "height": 50, "flow": "column", "scroll": true, "momentum": 0.5, "children": [
            { "type": "Shape", "name": "row", "children": [ { "type": "Rectangle", "width": 100, "height": 200 }, { "type": "Fill", "color": "#ffffff" } ] } ] },
          { "type": "Animation", "name": "lead", "duration": 60, "children": [ { "type": "Track", "target": "list", "property": "scrolled", "children": [ { "type": "Key", "frame": 0, "value": 30 } ] } ] },
          { "type": "Animation", "name": "other", "duration": 60, "children": [ { "type": "Track", "target": "row", "property": "opacity", "children": [ { "type": "Key", "frame": 0, "value": 1 } ] } ] },
          { "type": "StateMachine", "name": "m", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "free", "children": [ { "type": "Transition", "to": "led", "children": [ { "type": "Condition", "input": "go" } ] } ] },
            { "type": "State", "name": "led", "animation": "lead", "children": [ { "type": "Transition", "to": "mixed", "blend": 1, "children": [ { "type": "Condition", "input": "on" } ] } ] },
            { "type": "State", "name": "mixed", "kind": "blend", "input": "mix", "children": [
              { "type": "BlendAnimation", "animation": "other", "value": 0 }, { "type": "BlendAnimation", "animation": "lead", "value": 1 } ] } ] },
            { "type": "Listener", "target": "row", "event": "click", "emit": "clicked" } ] } ] }"##;
    let file = load(source);
    let mut inst = play(&file);
    drop(pixels(&mut inst));
    let scrolled = |inst: &Instance| inst.property(object(inst.file(), "list"), p::SCROLLED).unwrap();
    // What a press that goes 20 up the list and is let go comes to: where the list is, and what was heard.
    // (`over`: how long the move takes.)
    let dragged = |inst: &mut Instance, over: f32| {
        for (kind, y) in [(Pointer::Down, 40.0), (Pointer::Move, 20.0), (Pointer::Up, 20.0)] {
            inst.pointer(kind, 50.0, y);
            inst.advance(if kind == Pointer::Move { over } else { 0.0 });
        }
        (scrolled(inst), inst.take_events().len())
    };
    assert_eq!((inst.wheel(50.0, 25.0, 0.0, 10.0), dragged(&mut inst, 0.0)), (true, (22.0, 0)), "by hand: the wheel's 10, and the drag's 12 beyond its 8");
    // Led, it is where its keys say: the wheel is the host's, and the press is a click on the row.
    inst.fire("go");
    inst.advance(0.1);
    assert_eq!((scrolled(&inst), inst.wheel(50.0, 25.0, 0.0, 10.0), dragged(&mut inst, 0.0)), (30.0, false, (30.0, 1)));
    // (So is one whose `scrollProgress` is keyed: a fifth of the 150 it can go is the same 30.
    // And one that was let go of and is still going when it begins to be led goes no further by itself.)
    let by_part = load(&source.replace(
        r#""property": "scrolled", "children": [ { "type": "Key", "frame": 0, "value": 30 }"#,
        r#""property": "scrollProgress", "children": [ { "type": "Key", "frame": 0, "value": 0.2 }"#,
    ));
    for file in [&file, &by_part] {
        let mut led = play(file);
        drop(pixels(&mut led));
        dragged(&mut led, 0.1);
        led.advance(0.1);
        let going = scrolled(&led);
        led.fire("go");
        led.advance(0.1);
        led.advance(0.1);
        assert!(going > 12.0 && going < 30.0, "{going}");
        assert_eq!((scrolled(&led), led.wheel(50.0, 25.0, 0.0, 10.0), dragged(&mut led, 0.0)), (30.0, false, (30.0, 1)));
    }
    // And while the state that leads it is still fading out. Then the blend: with `lead`
    // at no weight nothing keys the list, and with any it is led again.
    inst.fire("on");
    inst.advance(0.1);
    assert!(!inst.wheel(50.0, 25.0, 0.0, 10.0), "fading out of the state that keys it");
    inst.advance(2.0);
    assert!(inst.wheel(50.0, 25.0, 0.0, 10.0), "a blend whose keying animation has no weight");
    inst.set_number("mix", 0.5);
    assert!(!inst.wheel(50.0, 25.0, 0.0, 10.0));
    // The same of an animation that is played by itself: the one that keys the list, and the other.
    let alone = [0, 1].map(|animation| {
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.play_animation(animation);
        inst.advance(0.0);
        drop(pixels(&mut inst));
        inst.wheel(50.0, 25.0, 0.0, 10.0)
    });
    assert_eq!(alone, [false, true]);
}

#[test]
fn a_drag_that_scrolls_is_not_a_tap() {
    // A column at (10, 10), 60 by 50 with a padding of 5 and a gap of 5, holding `a` and
    // `b` (50 by 20 each) and a list of two Rows as tall: 95 of content in 40 of room.
    // A click on `a` is reported, and so are every release and the pointer coming onto
    // `a`; `held` is whether `a` is pressed; a click on a Row toggles that Row's `on`.
    let file = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [
            { "type": "Property", "name": "pos", "valueType": "number" }, { "type": "Property", "name": "held", "valueType": "bool" } ] },
          { "type": "Event", "name": "clicked" }, { "type": "Event", "name": "released" }, { "type": "Event", "name": "entered" },
          { "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "gap": 5, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" },
            { "type": "Shape", "name": "a", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] },
            { "type": "Shape", "name": "b", "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] },
            { "type": "NestedArtboard", "name": "rows", "artboard": "Row", "count": 2, "flow": "column", "gap": 5 } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "a", "event": "click", "emit": "clicked" },
            { "type": "Listener", "target": "a", "event": "enter", "emit": "entered" },
            { "type": "Listener", "target": "a", "event": "down", "input": "held", "action": "set", "value": 1 },
            { "type": "Listener", "target": "a", "event": "up", "input": "held", "action": "set", "value": 0 },
            { "type": "Listener", "event": "up", "emit": "released" } ] } ] },
        { "type": "Artboard", "name": "Row", "width": 50, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "on", "valueType": "bool" } ] },
          { "type": "Shape", "name": "bar", "x": 25, "y": 10, "children": [ { "type": "Rectangle", "width": 50, "height": 20 }, { "type": "Fill", "color": "#ff0000" } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "bar", "event": "click", "input": "on", "action": "toggle" } ] } ] }"##,
    );
    // A press at the first place that goes to each of the others and is let go at the
    // last, with a frame after each event as a host has (the content moves in a frame).
    // The places are in the artboard's units, and `zoom` surface pixels to one of those.
    fn drag(inst: &mut Instance, zoom: f32, path: &[(f32, f32)]) -> Vec<String> {
        inst.take_events();
        let kinds = [Pointer::Down].into_iter().chain(path[1..].iter().map(|_| Pointer::Move)).chain([Pointer::Up]);
        for (kind, (x, y)) in kinds.zip(path.iter().chain(path.last())) {
            inst.pointer(kind, x * zoom, y * zoom);
            inst.advance(0.0);
        }
        inst.take_events()
    }
    // The same down the list at 30 across, and how far the list has gone after.
    let press = |inst: &mut Instance, path: &[f32]| (drag(inst, 1.0, &path.iter().map(|y| (30.0, *y)).collect::<Vec<_>>()), inst.number("pos").unwrap());
    let heard = |names: &[&str]| names.iter().map(|name| name.to_string()).collect::<Vec<_>>();
    // A tap on `a` (15 to 35 down) clicks it. So does a press that slips less than 8
    // pixels of the surface, and the list stays where it is; and one that goes further
    // against the end of the list, which cannot go that way.
    let mut inst = play(&file);
    assert_eq!(press(&mut inst, &[25.0]), (heard(&["entered", "clicked", "released"]), 0.0));
    assert_eq!(press(&mut inst, &[25.0, 18.0]), (heard(&["clicked", "released"]), 0.0));
    assert_eq!(press(&mut inst, &[20.0, 32.0]), (heard(&["clicked", "released"]), 0.0));
    // Against the end the 8 pixels are not spent: a little way back is still no scroll.
    assert_eq!(press(&mut inst, &[20.0, 32.0, 25.0]), (heard(&["clicked", "released"]), 0.0));
    // One that goes further is a scroll: the list goes with it from those 8 pixels on
    // (12 gone, 4 scrolled), the press is let go of once (when it became a scroll) and
    // nothing is clicked; `a` hears that it is no longer held. Let go, the pointer is
    // on `a` again (at 11 to 31 now), which it enters.
    let mut inst = play(&file);
    assert_eq!(press(&mut inst, &[25.0, 23.0, 15.0, 13.0]), (heard(&["entered", "released", "entered"]), 4.0));
    assert_eq!(inst.number("held"), Some(0.0));
    // Once it goes with the pointer it stays with it, back to within the 8 pixels too:
    // from 20, 12 up scrolls 4 more, and 8 of those back down takes 8 off again.
    let mut back = play(&file);
    back.set_number("pos", 20.0);
    back.advance(0.0);
    assert_eq!(press(&mut back, &[40.0, 28.0, 36.0]).1, 16.0);
    // So it does when the pointer leaves the surface in the middle of a press on it.
    let mut left = play(&file);
    left.pointer(Pointer::Down, 30.0, 25.0);
    assert_eq!(left.number("held"), Some(1.0));
    left.pointer(Pointer::Exit, 0.0, 0.0);
    assert_eq!(left.number("held"), Some(0.0));
    // And that was the release: if the pointer comes back and is let go there, neither
    // `a` nor the artboard is told a second time.
    left.take_events();
    left.pointer(Pointer::Down, 30.0, 25.0);
    left.pointer(Pointer::Exit, 0.0, 0.0);
    assert_eq!(left.take_events(), ["entered", "released"]);
    left.pointer(Pointer::Move, 30.0, 25.0);
    left.pointer(Pointer::Up, 30.0, 25.0);
    assert_eq!(left.take_events(), ["entered"]);
    // And it leaves and enters it as before.
    inst.pointer(Pointer::Move, 30.0, 70.0);
    inst.pointer(Pointer::Move, 30.0, 20.0);
    assert_eq!(inst.take_events(), ["entered"]);
    // A press that begins before the last was let go (a release that never came) is a
    // new press: `a` is at 8 to 28 after a scroll of 7.
    let mut inst = play(&file);
    for (kind, y) in [(Pointer::Down, 25.0), (Pointer::Move, 10.0)] {
        inst.pointer(kind, 30.0, y);
        inst.advance(0.0);
    }
    assert_eq!(press(&mut inst, &[15.0]), (heard(&["entered", "clicked", "released"]), 7.0));
    // The same in what is nested: scrolled to the end, the Rows are at 10 to 30 and 35 to
    // 55. A tap toggles one; a drag that began on the other scrolls and leaves it.
    let mut inst = play(&file);
    inst.set_number("pos", 55.0);
    inst.advance(0.0);
    assert_eq!(press(&mut inst, &[20.0]).1, 55.0);
    assert_eq!(press(&mut inst, &[45.0, 55.0]).1, 53.0);
    assert_eq!((inst.number("rows/0/on"), inst.number("rows/1/on")), (Some(1.0), Some(0.0)));
    // The host says how many pixels: with 2, a press that goes 5 is a scroll of 3. What
    // is no number of pixels is not taken.
    let mut inst = play(&file);
    inst.set_drag_threshold(2.0);
    inst.set_drag_threshold(-1.0);
    inst.set_drag_threshold(f32::NAN);
    inst.set_drag_threshold(f32::INFINITY);
    assert_eq!(press(&mut inst, &[25.0, 20.0]), (heard(&["entered", "released", "entered"]), 3.0));
    inst.set_drag_threshold(0.0);
    assert_eq!(press(&mut inst, &[25.0, 24.0]).1, 4.0);
    // The 8 pixels are of the surface, however large the artboard is drawn. At a quarter
    // of its size a slip of 20 units is 5 pixels, a tap; at four times, 3 units are 12
    // pixels, a scroll (of the 4 pixels past the 8: one unit).
    for (zoom, slip, went) in [(0.25, 20.0, 0.0), (4.0, 3.0, 1.0)] {
        let mut inst = play(&file);
        let (w, h) = (80.0 * zoom, 120.0 * zoom);
        let view = inst.fit(Fit::Contain, 0.5, 0.5, w, h);
        inst.render(&mut Raster::default(), &mut vec![0; (w * h * 4.0) as usize], w as u32, h as u32, view);
        drag(&mut inst, zoom, &[(30.0, 45.0), (30.0, 45.0 - slip)]);
        assert_eq!(inst.number("pos"), Some(went), "{zoom}");
    }

    // A list of four Strips, each of which scrolls sideways (80 of content in 50) and
    // toggles its `on` at a click; the artboard reports a click anywhere on it.
    let strips = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Event", "name": "clicked" },
          { "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "padding": 5, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" },
            { "type": "NestedArtboard", "name": "rows", "artboard": "Strip", "count": 4, "flow": "column", "gap": 5 } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "click", "emit": "clicked" } ] } ] },
        { "type": "Artboard", "name": "Strip", "width": 50, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [
            { "type": "Property", "name": "sx", "valueType": "number" }, { "type": "Property", "name": "on", "valueType": "bool" } ] },
          { "type": "Layout", "name": "strip", "width": 50, "height": 20, "scroll": true, "children": [
            { "type": "Bind", "source": "sx", "property": "scrolled", "direction": "twoWay" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 20 }, { "type": "Fill", "color": "#00ff00" } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 40, "height": 20 }, { "type": "Fill", "color": "#0000ff" } ] } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "strip", "event": "click", "input": "on", "action": "toggle" } ] } ] }"##,
    );
    let state = |inst: &Instance| [inst.number("rows/0/sx").unwrap(), inst.number("rows/0/on").unwrap(), inst.number("pos").unwrap()];
    // A tap on the first Strip (15 to 35 down) is a click there and on the artboard.
    let mut inst = play(&strips);
    assert_eq!((drag(&mut inst, 1.0, &[(40.0, 25.0)]), state(&inst)), (heard(&["clicked"]), [0.0, 1.0, 0.0]));
    // A press that moves a Strip is a scroll for the artboard around it too: no click anywhere.
    let mut inst = play(&strips);
    assert_eq!((drag(&mut inst, 1.0, &[(40.0, 25.0), (20.0, 25.0)]), state(&inst)), (heard(&[]), [12.0, 0.0, 0.0]));
    // The host's number of pixels holds for what is nested too.
    let mut inst = play(&strips);
    inst.set_drag_threshold(2.0);
    assert_eq!((drag(&mut inst, 1.0, &[(40.0, 25.0), (35.0, 25.0)]), state(&inst)), (heard(&[]), [3.0, 0.0, 0.0]));
    // One that goes sideways and up moves the Strip and the list, each its own way.
    let mut inst = play(&strips);
    assert_eq!((drag(&mut inst, 1.0, &[(45.0, 28.0), (20.0, 17.0)]), state(&inst)), (heard(&[]), [17.0, 0.0, 3.0]));
    // A Strip that is held is followed wherever the pointer goes: out of the list's box
    // (which ends at 60 down) it goes on, by 10 more for 10 more to the left.
    let mut inst = play(&strips);
    drag(&mut inst, 1.0, &[(45.0, 25.0), (30.0, 25.0), (30.0, 100.0), (20.0, 100.0)]);
    assert_eq!(inst.number("rows/0/sx"), Some(17.0));
    // One that is scaled to nothing while it is pressed still hears that it was let go
    // (the pointer cannot be anywhere on it: for it, it has left).
    let shrunk = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "size", "valueType": "number", "value": 1 } ] },
          { "type": "NestedArtboard", "name": "key", "artboard": "Key", "x": 10, "y": 10, "children": [ { "type": "Bind", "source": "size", "property": "scaleX" } ] } ] },
        { "type": "Artboard", "name": "Key", "width": 50, "height": 20, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "held", "valueType": "bool" } ] },
          { "type": "Shape", "name": "face", "x": 25, "y": 10, "children": [ { "type": "Rectangle", "width": 50, "height": 20 } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "face", "event": "down", "input": "held", "action": "set", "value": 1 },
            { "type": "Listener", "target": "face", "event": "up", "input": "held", "action": "set", "value": 0 } ] } ] }"##,
    );
    let mut inst = play(&shrunk);
    inst.pointer(Pointer::Down, 30.0, 20.0);
    assert_eq!(inst.number("key/held"), Some(1.0));
    inst.set_number("size", 0.0);
    inst.advance(0.0);
    inst.pointer(Pointer::Up, 30.0, 20.0);
    assert_eq!(inst.number("key/held"), Some(0.0));

    // A key in a box that hides what is outside it, which reports each `up` on its face.
    // A press that leaves the box is let go for the key, once; and that it was does
    // not last into the next press, which begins outside and is let go on the key.
    let boxed = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "Layout", "name": "box", "x": 10, "y": 10, "width": 60, "height": 50, "scroll": true, "children": [
            { "type": "NestedArtboard", "name": "key", "artboard": "Key" } ] } ] },
        { "type": "Artboard", "name": "Key", "width": 50, "height": 20, "children": [
          { "type": "Event", "name": "lifted" },
          { "type": "Shape", "name": "face", "x": 25, "y": 10, "children": [ { "type": "Rectangle", "width": 50, "height": 20 } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "face", "event": "up", "emit": "lifted" } ] } ] }"##,
    );
    let mut inst = play(&boxed);
    assert_eq!(drag(&mut inst, 1.0, &[(30.0, 20.0), (30.0, 100.0)]), heard(&["lifted"]));
    assert_eq!(drag(&mut inst, 1.0, &[(30.0, 100.0), (30.0, 20.0)]), heard(&["lifted"]));

    // A list in a list that scrolls the same way: the one around it is at its start and
    // cannot follow a drag downwards; the one inside (at 20) does.
    let inner = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Layout", "name": "outer", "x": 10, "y": 10, "width": 60, "height": 50, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" },
            { "type": "NestedArtboard", "name": "panel", "artboard": "Panel" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] },
        { "type": "Artboard", "name": "Panel", "width": 60, "height": 40, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "ip", "valueType": "number", "value": 20 } ] },
          { "type": "Layout", "name": "inner", "width": 60, "height": 40, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "ip", "property": "scrolled", "direction": "twoWay" },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#ff0000" } ] },
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#0000ff" } ] } ] } ] }"##,
    );
    let mut inst = play(&inner);
    inst.advance(0.0);
    drag(&mut inst, 1.0, &[(30.0, 20.0), (30.0, 35.0)]);
    assert_eq!((inst.number("panel/ip"), inst.number("pos")), (Some(13.0), Some(0.0)));

    // A Layout whose `scrolled` a Property is bound to is where the Property says: a
    // press that goes along it is not a scroll, and clicks what it began on.
    let fixed = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Event", "name": "clicked" },
          { "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "flow": "column", "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled" },
            { "type": "Shape", "name": "tall", "children": [ { "type": "Rectangle", "width": 60, "height": 90 }, { "type": "Fill", "color": "#00ff00" } ] } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "tall", "event": "click", "emit": "clicked" } ] } ] }"##,
    );
    let mut inst = play(&fixed);
    assert_eq!(drag(&mut inst, 1.0, &[(30.0, 40.0), (30.0, 25.0)]), heard(&["clicked"]));
}

#[test]
fn scrolling_layouts_nest_and_hide_what_they_hold() {
    let block = |name: &str, width: u32| {
        format!(r##"{{ "type": "Shape", "name": "{name}", "children": [ {{ "type": "Rectangle", "width": {width}, "height": 20 }} ] }}"##)
    };
    // A row that scrolls sideways (90 of content in 50) as the first of four rows in a
    // column that scrolls up and down (95 in 40). A press on the row takes hold of both,
    // and each goes its own way with the pointer once it has gone 8 pixels that way, by
    // what it goes beyond those: 10 to the left and 5 up moves the row alone (by 2), 10
    // up the column too.
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "flow": "column", "padding": 5, "gap": 5, "scroll": true, "children": [
            {{ "type": "Layout", "name": "strip", "width": 50, "scroll": true, "children": [ {}, {}, {} ] }}, {}, {}, {} ] }} ] }}"##,
        block("s1", 30),
        block("s2", 30),
        block("s3", 30),
        block("b", 50),
        block("c", 50),
        block("d", 50)
    ));
    let mut inst = play(&file);
    drop(pixels(&mut inst));
    let gone = |inst: &Instance| ["strip", "list"].map(|name| inst.property(object(inst.file(), name), p::SCROLLED).unwrap());
    inst.pointer(Pointer::Down, 30.0, 25.0);
    inst.pointer(Pointer::Move, 20.0, 20.0);
    inst.advance(0.0);
    assert_eq!(gone(&inst), [2.0, 0.0]);
    inst.pointer(Pointer::Move, 20.0, 15.0);
    inst.advance(0.0);
    assert_eq!(gone(&inst), [2.0, 2.0]);
    // A press under the row (on `b`, which the column has taken 2 up) holds the column alone.
    inst.pointer(Pointer::Up, 20.0, 15.0);
    inst.pointer(Pointer::Down, 30.0, 40.0);
    inst.pointer(Pointer::Move, 0.0, 30.0);
    inst.advance(0.0);
    assert_eq!(gone(&inst), [2.0, 4.0]);
    inst.pointer(Pointer::Up, 0.0, 30.0);

    // The wheel, over the row: what of it is sideways goes to the row and what is up
    // and down to the column around it, each as far as it can go.
    let mut wheel = |x: f32, y: f32, dx: f32, dy: f32| {
        let moved = inst.wheel(x, y, dx, dy);
        inst.advance(0.0);
        (moved, gone(&inst))
    };
    assert_eq!(wheel(30.0, 25.0, 7.0, 0.0), (true, [9.0, 4.0]));
    assert_eq!(wheel(30.0, 25.0, 3.0, 10.0), (true, [12.0, 14.0]));
    // Under the row there is the column alone; at its end it stops, and a wheel that
    // moves nothing is the host's again (the page scrolls). Back the other way too.
    assert_eq!(wheel(30.0, 40.0, 50.0, 100.0), (true, [12.0, 55.0]));
    assert_eq!(wheel(30.0, 40.0, 0.0, 100.0), (false, [12.0, 55.0]));
    assert_eq!(wheel(30.0, 40.0, 0.0, -100.0), (true, [12.0, 0.0]));
    assert_eq!(wheel(30.0, 40.0, 0.0, -1.0), (false, [12.0, 0.0]));
    // Beside the list, and with a number that is none, nothing is scrolled.
    assert_eq!(wheel(5.0, 5.0, 0.0, 10.0), (false, [12.0, 0.0]));
    assert_eq!(wheel(30.0, 40.0, 0.0, f32::NAN), (false, [12.0, 0.0]));
    // In the middle of a press, the press goes on from where the wheel left the list:
    // 10 by the wheel, then the 12 that the pointer goes beyond its 8.
    inst.pointer(Pointer::Down, 30.0, 40.0);
    inst.wheel(30.0, 40.0, 0.0, 10.0);
    inst.pointer(Pointer::Move, 30.0, 20.0);
    inst.advance(0.0);
    assert_eq!(gone(&inst), [12.0, 22.0]);
    inst.pointer(Pointer::Up, 30.0, 20.0);

    // A column turned a quarter and drawn twice as large lies sideways on the surface:
    // the wheel across it does nothing, and 10 pixels along it are 5 of its own.
    let turned = load(&format!(
        r##"{{ "type": "Artboard", "width": 200, "height": 200, "children": [
          {{ "type": "Layout", "name": "list", "x": 100, "y": 100, "rotation": 90, "scaleX": 2, "scaleY": 2, "width": 20, "height": 40, "flow": "column", "scroll": true, "children": [ {}, {}, {} ] }} ] }}"##,
        block("a", 20),
        block("b", 20),
        block("c", 20)
    ));
    let mut inst = play(&turned);
    drop(pixels(&mut inst));
    let at = |inst: &Instance| inst.property(object(inst.file(), "list"), p::SCROLLED).unwrap();
    let rolled = [(0.0, 10.0), (10.0, 0.0), (-10.0, 0.0)].map(|(dx, dy)| (inst.wheel(90.0, 110.0, dx, dy), at(&inst)));
    assert_eq!(rolled, [(false, 0.0), (false, 0.0), (true, 5.0)]);

    // A list in a list that scrolls the same way (60 of content in 30, in 70 in 50): the
    // inner one has the wheel while it has further to go, all of it; then the outer one.
    let same = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "flow": "column", "scroll": true, "children": [
            {{ "type": "Layout", "name": "strip", "width": 50, "height": 30, "flow": "column", "scroll": true, "children": [ {}, {}, {} ] }}, {}, {} ] }} ] }}"##,
        block("s1", 50),
        block("s2", 50),
        block("s3", 50),
        block("b", 50),
        block("c", 50)
    ));
    let mut inst = play(&same);
    drop(pixels(&mut inst));
    let mut wheel = |dy: f32| {
        let moved = inst.wheel(30.0, 20.0, 0.0, dy);
        inst.advance(0.0);
        (moved, gone(&inst))
    };
    assert_eq!([wheel(10.0), wheel(100.0), wheel(10.0)], [(true, [10.0, 0.0]), (true, [30.0, 0.0]), (true, [30.0, 10.0])]);

    // A list in a nested artboard, which says how far it has gone in its own `pos`.
    let nested = load(&format!(
        r##"{{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [ {{ "type": "NestedArtboard", "name": "row", "artboard": "Row", "x": 10, "y": 10 }} ] }},
        {{ "type": "Artboard", "name": "Row", "width": 60, "height": 50, "children": [
          {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "pos", "valueType": "number" }} ] }},
          {{ "type": "Layout", "width": 60, "height": 50, "flow": "column", "scroll": true, "children": [
            {{ "type": "Bind", "source": "pos", "property": "scrolled", "direction": "twoWay" }}, {}, {}, {}, {} ] }} ] }}"##,
        block("a", 50),
        block("b", 50),
        block("c", 50),
        block("d", 50)
    ));
    let mut inst = play(&nested);
    drop(pixels(&mut inst));
    let rolled = [(30.0, 30.0), (75.0, 110.0)].map(|(x, y)| inst.wheel(x, y, 0.0, 10.0));
    inst.advance(0.0);
    assert_eq!((rolled, inst.number("row/pos")), ([true, false], Some(10.0)));
    // A host asks whether there is anything for the wheel at all: a Layout that scrolls,
    // at any level, or one whose `scroll` is bound or keyed. One that only arranges is none.
    let with = |layout: &str, more: &str| {
        load(&format!(
            r#"{{ "type": "Artboard", "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "on", "valueType": "bool" }} ] }},
              {{ "type": "Layout", "name": "l", "children": [ {layout} ] }} {more} ] }}"#
        ))
    };
    let keyed = r#", { "type": "Animation", "name": "a", "children": [ { "type": "Track", "target": "l", "property": "scroll", "children": [ { "type": "Key", "frame": 0, "value": 1 } ] } ] }"#;
    let files = [nested, same, with("", ""), with(r#"{ "type": "Bind", "source": "on", "property": "scroll" }"#, ""), with("", keyed)];
    assert_eq!(files.map(|file| play(&file).can_scroll()), [true, true, false, true, true]);

    // Rows that are components: one that is scrolled out of the box does not get the
    // press (it would report `pressed`); scrolled in, it does.
    let rows = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 80, "height": 120, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Layout", "name": "list", "x": 10, "y": 10, "width": 60, "height": 50, "flow": "column", "padding": 5, "gap": 5, "scroll": true, "children": [
            { "type": "Bind", "source": "pos", "property": "scrolled" },
            { "type": "NestedArtboard", "artboard": "Row" }, { "type": "NestedArtboard", "artboard": "Row" },
            { "type": "NestedArtboard", "artboard": "Row" }, { "type": "NestedArtboard", "artboard": "Row" } ] },
          { "type": "StateMachine", "name": "m", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] } ] } ] },
        { "type": "Artboard", "name": "Row", "width": 50, "height": 20, "children": [
          { "type": "Event", "name": "pressed" },
          { "type": "Shape", "name": "face", "x": 25, "y": 10, "children": [ { "type": "Rectangle", "width": 50, "height": 20 } ] },
          { "type": "StateMachine", "name": "m", "children": [
            { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "target": "face", "event": "down", "emit": "pressed" } ] } ] }"##,
    );
    let mut inst = play(&rows);
    drop(pixels(&mut inst));
    // The fourth row is laid out at 90 to 110, under the box (which ends at 60).
    inst.pointer(Pointer::Down, 30.0, 100.0);
    inst.advance(0.0);
    assert!(inst.take_events().is_empty());
    inst.pointer(Pointer::Up, 30.0, 100.0);
    inst.set_number("pos", 55.0);
    inst.advance(0.0);
    inst.pointer(Pointer::Down, 30.0, 45.0);
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["pressed"]);
}

#[test]
fn layouts_measure_what_is_drawn_and_what_changes_inside() {
    let named = |inst: &Instance, name: &str| inst.bounds(object(inst.file(), name)).unwrap().map(f32::round);
    // A group that shows one of its children at a time takes the room of that one.
    let solo = |n: u32| {
        play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 200, "height": 60, "children": [
              {{ "type": "Layout", "name": "box", "gap": 10, "children": [
                {{ "type": "Node", "solo": {n}, "children": [
                  {{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 16, "height": 16 }} ] }},
                  {{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 120, "height": 16 }} ] }} ] }},
                {{ "type": "Shape", "name": "after", "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }} ] }} ] }} ] }}"##
        )))
    };
    assert_eq!((named(&solo(1), "after")[0], named(&solo(2), "after")[0], named(&solo(0), "after")[0]), (26.0, 130.0, 130.0));

    // A nested artboard takes the room of its artboard.
    let file = load(
        r##"{ "type": "Artboard", "name": "Main", "width": 200, "height": 60, "children": [
            { "type": "Layout", "gap": 10, "children": [
              { "type": "NestedArtboard", "artboard": "Chip" },
              { "type": "Shape", "name": "after", "children": [ { "type": "Rectangle", "width": 10, "height": 10 } ] } ] } ] },
          { "type": "Artboard", "name": "Chip", "width": 20, "height": 20 }"##,
    );
    assert_eq!(named(&play(&file), "after")[0], 30.0);

    // A skinned Path fits its bone where the Layout puts the two of them.
    let skinned = play(&load(
        r##"{ "type": "Artboard", "width": 200, "height": 60, "children": [
          { "type": "Layout", "x": 10, "y": 10, "gap": 10, "padding": 5, "children": [
            { "type": "Shape", "children": [ { "type": "Rectangle", "width": 20, "height": 10 } ] },
            { "type": "Bone", "name": "arm", "length": 20 },
            { "type": "Shape", "name": "sleeve", "children": [
              { "type": "Path", "d": "M0 0 L30 0 L30 8 L0 8 Z", "children": [ { "type": "Skin", "target": "arm" } ] } ] } ] } ] }"##,
    ));
    assert_eq!(named(&skinned, "sleeve"), [45., 15., 75., 23.]);
}

#[test]
fn an_event_names_the_sound_the_host_plays() {
    // `tapped` has a sound at half volume; `quiet` has none. The Event is in a nested
    // artboard: what it reports, and the sound with it, reach the host through the parent.
    let src = r##"{ "zuri": 1, "children": [
      { "type": "AudioAsset", "name": "click", "bytes": "UklGRg==" },
      { "type": "ImageAsset", "name": "picture", "width": 1, "height": 1 },
      { "type": "Artboard", "name": "Main", "width": 100, "height": 100, "children": [
        { "type": "NestedArtboard", "artboard": "Pad" } ] },
      { "type": "Artboard", "name": "Pad", "width": 100, "height": 100, "children": [
        { "type": "Event", "name": "tapped", "asset": "click", "volume": 0.5 },
        { "type": "Event", "name": "quiet" },
        { "type": "Shape", "name": "pad", "x": 50, "y": 50, "children": [ { "type": "Rectangle", "width": 100, "height": 100 } ] },
        { "type": "StateMachine", "children": [
          { "type": "Listener", "target": "pad", "event": "down", "emit": "tapped" },
          { "type": "Listener", "target": "pad", "event": "up", "emit": "quiet" } ] } ] } ] }"##;
    let file = File::load(&format::write(&json::compile(src, &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
    let mut inst = play(&file);
    let view = inst.fit(Fit::None, 0.5, 0.5, 100.0, 100.0);
    inst.render(&mut Raster::default(), &mut [0; 100 * 100 * 4], 100, 100, view);
    inst.pointer(Pointer::Down, 50.0, 50.0);
    inst.pointer(Pointer::Up, 50.0, 50.0);
    inst.advance(0.0);
    let reports: Vec<u32> = inst.take_sourced().into_iter().map(|report| report.0).collect();
    let named: Vec<_> = reports.iter().map(|e| file.objects[*e as usize].str(p::NAME).unwrap()).collect();
    assert_eq!(named, ["tapped", "quiet"]);
    let click = object(&file, "click");
    assert_eq!((file.event_sound(reports[0]), file.event_sound(reports[1])), (Some((click, 0.5)), None));
    // How each plays it: at its own speed once, by default; over and over, faster (kept to 4),
    // or stopping it, as it says.
    assert_eq!(file.event_sound_how(reports[0]), (1.0, false, false));
    let how = |more: &str| {
        let src = src.replace(r#""volume": 0.5 }"#, &format!(r#""volume": 0.5, {more} }}"#));
        let file = File::load(&format::write(&json::compile(&src, &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
        file.event_sound_how(object(&file, "tapped"))
    };
    assert_eq!(how(r#""loop": "loop", "pitch": 9"#), (4.0, true, false));
    assert_eq!(how(r#""stops": true, "pitch": 0.5"#), (0.5, false, true));
    assert_eq!((file.objects[click as usize].bytes(p::BYTES), inst.take_sourced().len()), (Some(&b"RIFF"[..]), 0));
    // A volume that is not a number (a file made by hand) is the default, and one out of range is brought in.
    let with_volume = |volume: f32| {
        let mut objects = json::compile(src, &|_| unreachable!()).unwrap();
        let tapped = objects.iter().position(|o| o.str(p::NAME) == Some("tapped")).unwrap();
        for (key, value) in &mut objects[tapped].props {
            if *key == p::VOLUME {
                *value = format::Value::Float(volume);
            }
        }
        File::from_objects(objects).ok().and_then(|file| file.event_sound(tapped as u32)).map(|sound| sound.1)
    };
    assert_eq!((with_volume(f32::NAN), with_volume(7.0), with_volume(-1.0)), (Some(1.0), Some(1.0), Some(0.0)));
    // Not an Event, and not a sound: nothing to play.
    assert_eq!((file.event_sound(click), file.event_sound(u32::MAX)), (None, None));
    // An Event can ask for an address to be opened, and say where: the host is told with
    // the report. One whose address is empty asks for none.
    let linked = src
        .replace(r#""name": "quiet""#, r#""name": "quiet", "url": "https://example.org/a", "urlTarget": "top""#)
        .replace(r#""name": "tapped""#, r#""name": "tapped", "url": """#);
    let file = File::load(&format::write(&json::compile(&linked, &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
    assert_eq!(["quiet", "tapped", "click"].map(|name| file.event_url(object(&file, name))), [Some(("https://example.org/a", 3)), None, None]);
    // Nor does one that is not made as an address is (it could be more than an address to what opens it):
    // a quote and a space, a line's end, a letter that is not plain. And a target that is none is a new tab.
    let asks = |url: &str, target: u64| {
        let mut objects = json::compile(&linked, &|_| unreachable!()).unwrap();
        let quiet = objects.iter().position(|o| o.str(p::NAME) == Some("quiet")).unwrap();
        for (key, value) in &mut objects[quiet].props {
            match *key {
                p::URL => *value = format::Value::Bytes(url.as_bytes().to_vec()),
                p::URL_TARGET => *value = format::Value::Uint(target),
                _ => {}
            }
        }
        File::from_objects(objects).ok().and_then(|file| file.event_url(quiet as u32).map(|(url, target)| (url.to_string(), target)))
    };
    assert_eq!(asks("https://example.org/a?b=1&c=%20#d", 9), Some(("https://example.org/a?b=1&c=%20#d".into(), 0)));
    let odd = ["https://a.example/\" --switch \"", "https://a.example/\"x", "https://a.example/'x", "https://a.example/\n", "https://ä.example/"];
    assert_eq!(odd.map(|url| asks(url, 0)), [None, None, None, None, None]);
    let wrong = json::compile(&src.replace(r#""asset": "click""#, r#""asset": "picture""#), &|_| unreachable!()).unwrap_err().0;
    assert!(wrong.contains("AudioAsset"), "{wrong}");
}

#[cfg(scripts)]
#[test]
fn a_scripted_node_draws_what_its_script_draws() {
    // `art` draws a red square `size` (its input, 20) across from (10, 10), and a green line
    // across at y 40, stroked 4 wide; after its `advance` has had a second, the square is 10 on.
    let code = serde_json::to_string(
        r#"return function(context) return {
          advance = function(self, seconds) self.on = (self.on or 0) + seconds * 10 end,
          draw = function(self, renderer)
            local x, s = 10 + (self.on or 0), self.size
            local square = Path.new()
            square:moveTo(Vector.xy(x, 10)) square:lineTo(Vector.xy(x + s, 10)) square:quadTo(Vector.xy(x + s, 10 + s), Vector.xy(x + s, 10 + s))
            square:lineTo(Vector.xy(x, 10 + s)) square:close()
            renderer:drawPath(square, Paint.with({ color = 0xffff0000 }))
            local line = Path.new()
            line:moveTo(Vector.xy(0, 40)) line:lineTo(Vector.xy(50, 40))
            renderer:drawPath(line, Paint.with({ style = "stroke", color = 0xff00ff00, thickness = 4 }))
          end } end"#,
    )
    .unwrap();
    let file = load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "art", "code": {code} }},
        {{ "type": "Artboard", "width": 50, "height": 50, "children": [
          {{ "type": "ScriptedNode", "name": "drawn", "script": "art", "children": [ {{ "type": "ScriptInput", "name": "size", "value": 20 }} ] }} ] }}"#
    ));
    let mut inst = play(&file);
    let px = pixels(&mut inst);
    assert_eq!((px(20, 20), px(25, 40), px(5, 5), px(25, 45)), (RED, [0, 255, 0, 255], [0; 4], [0; 4]), "{:?}", inst.script_errors());
    // (Asked each frame: a second on, 10 to the right.)
    assert!(inst.advance(1.0));
    let px = pixels(&mut inst);
    assert_eq!((px(15, 20), px(35, 20)), ([0; 4], RED));
    // One the host keeps off draws nothing and lets the scene settle.
    assert!(file.set_scripts(zuri_core::file::SCRIPTS_OFF));
    let mut off = play(&file);
    off.advance(0.1);
    assert!(!off.advance(0.1));
    assert_eq!(pixels(&mut off)(20, 20), [0; 4]);
    // And so does one whose `self` cannot be made (in the sandbox too).
    let broken = serde_json::to_string("return function(context) error('not made') end").unwrap();
    let mut broken = play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "art", "code": {broken} }},
        {{ "type": "Artboard", "width": 50, "height": 50, "children": [ {{ "type": "ScriptedNode", "script": "art" }} ] }}"#
    )));
    broken.advance(0.1);
    assert!(!broken.advance(0.1), "{:?}", broken.script_errors());
}

#[cfg(scripts)]
#[test]
fn a_scripted_layout_takes_the_room_its_script_measures() {
    // `box` measures `w` (its input) by 20, and fills the size it is told in its `color`: in a
    // row, the first (30 wide) is red from 0 to 30, the second (20) green from 30 to 50.
    let code = serde_json::to_string(
        r#"return function(context) return {
          measure = function(self) return Vector.xy(self.w, 20) end,
          resize = function(self, size) self.size = size end,
          draw = function(self, renderer)
            if not self.size then return end
            local p, w, h = Path.new(), self.size.x, self.size.y
            p:moveTo(Vector.xy(0, 0)) p:lineTo(Vector.xy(w, 0)) p:lineTo(Vector.xy(w, h)) p:lineTo(Vector.xy(0, h)) p:close()
            renderer:drawPath(p, Paint.with({ color = self.color }))
          end } end"#,
    )
    .unwrap();
    let boxed = |w: u32, color: &str| {
        format!(
            r#"{{ "type": "ScriptedLayout", "script": "box", "children": [ {{ "type": "ScriptInput", "name": "w", "value": {w} }}, {{ "type": "ScriptInput", "name": "color", "value": {color} }} ] }}"#
        )
    };
    let doc = |code: &str| {
        format!(
            r#"{{ "type": "ScriptAsset", "name": "box", "code": {code} }},
            {{ "type": "Artboard", "width": 80, "height": 20, "children": [ {{ "type": "Layout", "flow": "row", "children": [ {}, {} ] }} ] }}"#,
            boxed(30, "4294901760"),
            boxed(20, "4278255360")
        )
    };
    let mut inst = play(&load(&doc(&code)));
    let px = pixels(&mut inst);
    assert_eq!((px(15, 10), px(40, 10), px(60, 10)), (RED, [0, 255, 0, 255], [0; 4]), "{:?}", inst.script_errors());
    // Its input given by a Property: measured again when that changes.
    let bound = doc(&code).replace(r#""name": "w", "value": 30"#, r#""name": "w", "source": "w""#).replace(
        r#""children": [ { "type": "Layout""#,
        r#""children": [ { "type": "ViewModel", "children": [ { "type": "Property", "name": "w", "valueType": "number", "value": 30 } ] }, { "type": "Layout""#,
    );
    let mut inst = play(&load(&bound));
    assert_eq!(pixels(&mut inst)(40, 10), [0, 255, 0, 255], "{:?}", inst.script_errors());
    assert!(inst.set_number("w", 50.0));
    inst.advance(0.1);
    let px = pixels(&mut inst);
    assert_eq!((px(40, 10), px(60, 10), inst.script_errors()), (RED, [0, 255, 0, 255], vec![]));
    // One that measures nothing (the wide one, here, first) takes no room, nor a gap, and
    // says nothing: the narrow one is from 0 to 20.
    let none = code.replace("return Vector.xy(self.w, 20) end", "if self.w < 25 then return Vector.xy(self.w, 20) end end");
    let mut inst = play(&load(&doc(&none).replace(r#""flow": "row""#, r#""flow": "row", "gap": 10"#)));
    let px = pixels(&mut inst);
    assert_eq!((px(10, 10), px(25, 10), inst.script_errors()), ([0, 255, 0, 255], [0; 4], vec![]));
}

#[cfg(scripts)]
#[test]
fn a_path_effect_paints_what_its_script_makes_of_the_outline() {
    // `shift` moves the outline `dx` (its input, 20) to the right each time it is asked: the
    // square (10 to 20) is painted 30 to 40, and stays there, its outline the same, a frame on.
    let code = serde_json::to_string(
        r#"return function(context) return {
          update = function(self, path)
            self.asked = (self.asked or 0) + 1
            local moved, c, i = Path.new(), path.cmds, 1
            while i <= #c do
              local verb = c[i]
              if verb == 4 then moved:close() i += 1
              else
                local at = Vector.xy(c[i + 1] + self.dx * self.asked, c[i + 2])
                if verb == 0 then moved:moveTo(at) else moved:lineTo(at) end
                i += 3
              end
            end
            return moved
          end } end"#,
    )
    .unwrap();
    let shape = |effects: &str| {
        format!(
            r##"{{ "type": "ScriptAsset", "name": "shift", "code": {code} }},
            {{ "type": "Artboard", "width": 50, "height": 30, "children": [ {{ "type": "Shape", "x": 15, "y": 15, "children": [
              {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#ff0000", "children": [ {effects} ] }} ] }} ] }}"##
        )
    };
    let effect = r#"{ "type": "ScriptedPathEffect", "script": "shift", "children": [ { "type": "ScriptInput", "name": "dx", "value": 20 } ] }"#;
    let mut inst = play(&load(&shape(effect)));
    let px = pixels(&mut inst);
    assert_eq!((px(15, 15), px(35, 15)), ([0; 4], RED), "{:?}", inst.script_errors());
    inst.advance(1.0);
    let px = pixels(&mut inst);
    assert_eq!((px(35, 15), px(45, 15)), (RED, [0; 4]), "{:?}", inst.script_errors());
    // Given by a Property: set again where it changes, and the effect asked again (once).
    let bound = shape(&effect.replace(r#""value": 20"#, r#""source": "dx""#)).replace(
        r#""children": [ { "type": "Shape""#,
        r#""children": [ { "type": "ViewModel", "children": [ { "type": "Property", "name": "dx", "valueType": "number", "value": 20 } ] }, { "type": "Shape""#,
    );
    let mut inst = play(&load(&bound));
    assert_eq!(pixels(&mut inst)(35, 15), RED, "{:?}", inst.script_errors());
    assert!(inst.set_number("dx", 5.0));
    inst.advance(0.1);
    let px = pixels(&mut inst);
    assert_eq!((px(25, 15), px(35, 15), inst.script_errors()), (RED, [0; 4], vec![]));
    // One that gives back nothing leaves the outline as it is; a paint has one.
    let nothing = serde_json::to_string("return function(context) return { update = function(self, path) end } end").unwrap();
    let mut inst = play(&load(&shape(effect).replace(&code, &nothing)));
    assert_eq!(pixels(&mut inst)(15, 15), RED);
    let two = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, shape(&format!("{effect}, {effect}"))), &|_| unreachable!()).unwrap();
    let refused = File::load(&format::write(&two, 0).unwrap()).err().expect("refused").to_string();
    assert!(refused.contains("a Fill or Stroke has one ScriptedPathEffect"), "{refused}");
}

#[cfg(scripts)]
#[test]
fn a_script_eases_a_key_and_a_fade() {
    // `power` eases as t to its input `p` (2): `dot`'s x from 0 to 100 over a second goes a
    // quarter of the way by half of it.
    let power = serde_json::to_string("return function(context) return { transform = function(self, t) return t ^ self.p end } end").unwrap();
    let asset = format!(r#"{{ "type": "ScriptAsset", "name": "power", "code": {power} }},"#);
    let input = r#"{ "type": "ScriptInput", "name": "p", "value": 2 }"#;
    let keyed = load(&format!(
        r#"{asset}
        {{ "type": "Artboard", "width": 100, "height": 10, "children": [ {{ "type": "Node", "name": "dot" }},
          {{ "type": "Animation", "fps": 60, "duration": 60, "children": [ {{ "type": "Track", "target": "dot", "property": "x", "children": [
            {{ "type": "Key", "frame": 0, "value": 0, "script": "power", "children": [ {input} ] }}, {{ "type": "Key", "frame": 60, "value": 100 }} ] }} ] }} ] }}"#
    ));
    let mut inst = play(&keyed);
    inst.advance(0.5);
    assert!((x_of(&inst, "dot") - 25.0).abs() < 1e-3, "{}", x_of(&inst, "dot"));
    // A key a file says is eased by a script (6) with none goes at a constant rate: it is no other
    // use's script (here `other`'s and `third`'s keys', which its ease would name).
    let plain = format!(
        r#"{{ "zuri": 1, "children": [ {asset}
          {{ "type": "Artboard", "width": 100, "height": 10, "children": [ {{ "type": "Node", "name": "dot" }},
            {{ "type": "Node", "name": "other" }}, {{ "type": "Node", "name": "third" }},
            {{ "type": "Animation", "fps": 60, "duration": 60, "children": [ {{ "type": "Track", "target": "dot", "property": "x", "children": [
              {{ "type": "Key", "frame": 0, "value": 0, "interp": "hold" }}, {{ "type": "Key", "frame": 60, "value": 100 }} ] }},
              {{ "type": "Track", "target": "other", "property": "x", "children": [
                {{ "type": "Key", "frame": 0, "value": 0, "script": "power", "children": [ {input} ] }}, {{ "type": "Key", "frame": 60, "value": 100 }} ] }},
              {{ "type": "Track", "target": "third", "property": "x", "children": [
                {{ "type": "Key", "frame": 0, "value": 0, "script": "power", "children": [ {input} ] }}, {{ "type": "Key", "frame": 60, "value": 100 }} ] }} ] }} ] }} ] }}"#
    );
    let mut objects = json::compile(&plain, &|_| unreachable!()).unwrap();
    for (key, value) in objects.iter_mut().flat_map(|o| &mut o.props) {
        if *key == p::INTERP {
            *value = zuri_core::format::Value::Uint(6);
        }
    }
    let mut inst = play(&File::load(&format::write(&objects, 0).unwrap()).unwrap());
    inst.advance(0.5);
    assert!((x_of(&inst, "dot") - 50.0).abs() < 1e-3, "{}", x_of(&inst, "dot"));
    // A Transition's fade, from `left` (0) to `right` (100) over a second, the same way.
    let faded = load(&format!(
        r#"{asset}
        {{ "type": "Artboard", "width": 100, "height": 10, "children": [ {{ "type": "Node", "name": "dot" }},
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }},
          {{ "type": "Animation", "name": "left", "fps": 60, "duration": 60, "children": [ {{ "type": "Track", "target": "dot", "property": "x", "children": [
            {{ "type": "Key", "frame": 0, "value": 0 }} ] }} ] }},
          {{ "type": "Animation", "name": "right", "fps": 60, "duration": 60, "children": [ {{ "type": "Track", "target": "dot", "property": "x", "children": [
            {{ "type": "Key", "frame": 0, "value": 100 }} ] }} ] }},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "a" }} ] }},
            {{ "type": "State", "name": "a", "animation": "left", "children": [ {{ "type": "Transition", "to": "b", "blend": 1, "script": "power", "children": [
              {{ "type": "Condition", "input": "go" }}, {input} ] }} ] }},
            {{ "type": "State", "name": "b", "animation": "right" }} ] }} ] }} ] }}"#
    ));
    let mut inst = play(&faded);
    inst.advance(0.1);
    inst.fire("go");
    inst.advance(0.0);
    inst.advance(0.5);
    assert!((x_of(&inst, "dot") - 25.0).abs() < 1.0, "{}", x_of(&inst, "dot"));
}

#[cfg(scripts)]
#[test]
fn an_action_runs_its_script() {
    // A press on `btn` runs the Action's script `bump`: through the context its `init` was
    // given (Rive's `context:viewModel()`), it adds its input `by` to `score`, writes `label`,
    // `on`, `mode` (an enum, by name) and `tint`, and fires `go`, which takes the machine on.
    let source = |body: &str| {
        let init = if body.contains("init =") { "" } else { "init = function(self, context) self.context = context end," };
        let code = serde_json::to_string(&format!("return function(context) return {{ {init} {body} }} end")).unwrap();
        format!(
            r##"{{ "type": "ScriptAsset", "name": "bump", "code": {code} }},
            {{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "score", "valueType": "number" }},
                {{ "type": "Property", "name": "label", "valueType": "string" }}, {{ "type": "Property", "name": "on", "valueType": "bool" }},
                {{ "type": "Property", "name": "mode", "valueType": "enum", "children": [ {{ "type": "Option", "name": "idle" }}, {{ "type": "Option", "name": "busy" }} ] }},
                {{ "type": "Property", "name": "tint", "valueType": "color" }}, {{ "type": "Property", "name": "go", "valueType": "trigger" }} ] }},
              {{ "type": "Shape", "name": "btn", "x": 50, "y": 50, "children": [ {{ "type": "Rectangle", "width": 100, "height": 100 }}, {{ "type": "Fill" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
                {{ "type": "State", "name": "idle", "children": [ {{ "type": "Transition", "to": "went", "children": [ {{ "type": "Condition", "input": "go" }} ] }} ] }},
                {{ "type": "State", "name": "went" }} ] }},
                {{ "type": "Listener", "event": "down", "target": "btn", "children": [
                  {{ "type": "Action", "script": "bump", "children": [ {{ "type": "ScriptInput", "name": "by", "value": 2 }} ] }} ] }} ] }} ] }}"##
        )
    };
    let press = |body: &str| {
        let mut inst = play(&load(&source(body)));
        inst.pointer(Pointer::Down, 50.0, 50.0);
        inst.pointer(Pointer::Up, 50.0, 50.0);
        inst.advance(0.1);
        inst
    };
    // (A script's context is its own, over the runtime's, which none can change.)
    let bump = r#"performAction = function(self)
        self.context.kept = 1
        assert(not pcall(function() self.context:viewModel().leak = 1 end) and not pcall(function() getmetatable(self.context).__index = {} end))
        local vm = self.context:viewModel()
        local score = vm:getNumber("score")
        score.value += self.by
        vm:getString("label").value = "hit " .. score.value
        vm:getBoolean("on").value = true
        vm:getEnum("mode").value = "busy"
        vm:getColor("tint").value = 0xff00ff00
        vm:getTrigger("go"):fire()
      end"#;
    let mut inst = press(bump);
    assert!(inst.script_errors().is_empty(), "{:?}", inst.script_errors());
    assert_eq!((inst.number("score"), inst.string("label"), inst.number("on")), (Some(2.0), Some("hit 2"), Some(1.0)));
    assert_eq!((inst.string("mode"), inst.color("tint")), (Some("busy"), Some(0xff00_ff00)));
    assert_eq!(inst.states(), [object(inst.file(), "went")]);
    // Pressed again: its `self` kept, the score where it is (and the step says it changed).
    inst.pointer(Pointer::Up, 50.0, 50.0);
    inst.advance(0.1);
    inst.advance(0.1);
    inst.pointer(Pointer::Down, 50.0, 50.0);
    assert!(inst.advance(0.1));
    assert_eq!(inst.number("score"), Some(4.0));
    // A handle its `init` made (within its first action) is there from the first.
    let mut kept = press(
        r#"init = function(self, context) self.score = context:viewModel():getNumber("score") end,
        performAction = function(self) self.score.value += 5 end"#,
    );
    assert_eq!(kept.number("score"), Some(5.0), "{:?}", kept.script_errors());
    // A Property of another kind, or none, is nil; what one cannot hold is said, and what was
    // written before an error stands.
    let mut inst = press(
        r#"performAction = function(self)
        local vm = self.context:viewModel()
        assert(vm:getString("score") == nil and vm:getNumber("nothing") == nil)
        vm:getNumber("score").value = 7
        vm:getEnum("mode").value = "gone"
        error("then")
      end"#,
    );
    assert_eq!((inst.number("score"), inst.string("mode")), (Some(7.0), Some("idle")));
    let said = inst.script_errors();
    assert!(
        said.iter().any(|e| e.contains("the Property 'mode' cannot hold")) && said.iter().any(|e| e.contains("performAction") && e.contains("then")),
        "{said:?}"
    );
}

#[cfg(scripts)]
#[test]
fn a_draw_asks_the_scripts_of_those_after_a_sure_transition() {
    // From `a`, `b` by chance with `go`, then a sure way to `never` with `go` (not in a draw),
    // then `c` by chance where a script says so: the first that holds starts a draw, so `c`'s
    // script is asked too, and both `b` and `c` are drawn.
    let yes = serde_json::to_string("return function(context) return { evaluate = function(self) return true end } end").unwrap();
    let back = r#""children": [ { "type": "Transition", "to": "a", "children": [ { "type": "Condition", "input": "go" } ] } ]"#;
    let file = load(&format!(
        r##"{{ "type": "ScriptAsset", "name": "yes", "code": {yes} }},
        {{ "type": "Artboard", "width": 100, "height": 10, "children": [ {POSES},
          {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
            {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "a" }} ] }},
            {{ "type": "State", "name": "a", "children": [
              {{ "type": "Transition", "to": "b", "chance": 1, "children": [ {{ "type": "Condition", "input": "go" }} ] }},
              {{ "type": "Transition", "to": "never", "children": [ {{ "type": "Condition", "input": "go" }} ] }},
              {{ "type": "Transition", "to": "c", "chance": 1, "children": [ {{ "type": "Condition", "input": "go" }}, {{ "type": "Condition", "script": "yes" }} ] }} ] }},
            {{ "type": "State", "name": "b", {back} }}, {{ "type": "State", "name": "c", {back} }}, {{ "type": "State", "name": "never" }} ] }} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    let (b, c) = (object(inst.file(), "b"), object(inst.file(), "c"));
    let mut picks = Vec::new();
    for _ in 0..100 {
        inst.fire("go");
        inst.advance(0.0);
        picks.push(inst.states()[0]);
        inst.fire("go");
        inst.advance(0.0);
    }
    assert!(picks.contains(&b) && picks.contains(&c) && picks.iter().all(|s| *s == b || *s == c), "{:?}", inst.script_errors());
}

#[cfg(scripts)]
#[test]
fn a_condition_holds_as_its_script_says() {
    // `idle` goes to `high` where the condition script `over` says so: its `evaluate()` reads
    // its inputs, `n` (the Property) and `limit` (5 of its own). Its `update` counts each time
    // `n` changes; `init` gives it `seen`.
    let source = |code: &str| {
        let code = serde_json::to_string(code).unwrap();
        format!(
            r#"{{ "type": "ScriptAsset", "name": "over", "code": {code} }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
                {{ "type": "State", "name": "idle", "children": [ {{ "type": "Transition", "to": "high", "children": [
                  {{ "type": "Condition", "script": "over", "children": [
                    {{ "type": "ScriptInput", "name": "n", "source": "n" }}, {{ "type": "ScriptInput", "name": "limit", "value": 5 }} ] }} ] }} ] }},
                {{ "type": "State", "name": "high" }} ] }} ] }} ] }}"#
        )
    };
    let at = |inst: &Instance, name: &str| inst.states() == [object(inst.file(), name)];
    let script = |body: &str| format!("return function(context) return {{ {body} }} end");
    let over = script("evaluate = function(self) return self.n > self.limit end");
    let mut inst = play(&load(&source(&over)));
    inst.advance(0.1);
    assert!(at(&inst, "idle"));
    // (Its inputs set again as `n` changes: past the limit, it holds.)
    assert!(inst.set_number("n", 7.0));
    inst.advance(0.1);
    assert!(at(&inst, "high"));
    // Only `true` holds: a number, nothing, an error do not; nor one whose `init` turned it off.
    for body in [
        "evaluate = function(self) return 1 end",
        "evaluate = function(self) end",
        "evaluate = function(self) error(\"no\") end",
        "init = function(self) return false end, evaluate = function(self) return true end",
    ] {
        let mut inst = play(&load(&source(&script(body))));
        assert!(inst.set_number("n", 7.0));
        inst.advance(0.1);
        assert!(at(&inst, "idle"), "{body}");
    }
    // Outside an action, the view model is none (it is an action's).
    let blind = script(
        "init = function(self, context) self.context = context end, evaluate = function(self) return self.context:viewModel():getNumber(\"n\") == nil end",
    );
    let mut inst = play(&load(&source(&blind)));
    inst.advance(0.1);
    assert!(at(&inst, "high"), "{:?}", inst.script_errors());
    // As Rive's, a script is asked only where the Conditions before it hold: behind `gate`, one
    // that holds on its first call alone is not spent while `gate` is shut.
    let machine = |scripts: &str, transitions: &str, limits: Option<(u32, u32)>| {
        let file = load(&format!(
            r#"{scripts}
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "gate", "valueType": "number" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "idle" }} ] }},
                {{ "type": "State", "name": "idle", "children": [ {transitions} ] }},
                {{ "type": "State", "name": "slow" }}, {{ "type": "State", "name": "high" }} ] }} ] }} ] }}"#
        ));
        if let Some((call, frame)) = limits {
            assert!(file.set_script_limits(call, frame, 64));
        }
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.autoplay();
        inst
    };
    let asset = |name: &str, body: &str| {
        let code = serde_json::to_string(&script(body)).unwrap();
        format!(r#"{{ "type": "ScriptAsset", "name": "{name}", "code": {code} }},"#)
    };
    let once = asset("once", "init = function(self) self.calls = 0 end, evaluate = function(self) self.calls += 1 return self.calls == 1 end");
    let gated = r#"{ "type": "Transition", "to": "high", "children": [ { "type": "Condition", "input": "gate", "op": "eq", "value": 1 },
        { "type": "Condition", "script": "once" } ] }"#;
    let mut inst = machine(&once, gated, None);
    for _ in 0..3 {
        inst.advance(0.1);
    }
    assert!(at(&inst, "idle") && inst.set_number("gate", 1.0));
    inst.advance(0.1);
    assert!(at(&inst, "high"));
    // A frame's time for scripts (1 ms) spent by `slow`, weighed first: `twice`, which holds on
    // its second call, says what it said last in the next frame, and is asked in the one after
    // (none is starved); with no such time, in the next.
    let both = [
        asset("slow", "evaluate = function(self) for _ = 1, 300000 do end return false end"),
        asset("twice", "init = function(self) self.calls = 0 end, evaluate = function(self) self.calls += 1 return self.calls >= 2 end"),
    ]
    .concat();
    let two = r#"{ "type": "Transition", "to": "slow", "children": [ { "type": "Condition", "script": "slow" } ] },
        { "type": "Transition", "to": "high", "children": [ { "type": "Condition", "script": "twice" } ] }"#;
    let frames = |limits| {
        let mut inst = machine(&both, two, limits);
        (1..=4).find(|_| {
            inst.advance(0.0);
            at(&inst, "high")
        })
    };
    assert_eq!((frames(Some((10_000, 1))), frames(None)), (Some(3), Some(2)));
    // Nor once a transition before it holds, which fires (as Rive's takes the first).
    let loud = asset("loud", "evaluate = function(self) print(\"asked\") return false end");
    let first = r#"{ "type": "Transition", "to": "high", "children": [ { "type": "Condition", "input": "gate", "op": "eq", "value": 0 } ] },
        { "type": "Transition", "to": "slow", "children": [ { "type": "Condition", "script": "loud" } ] }"#;
    let mut inst = machine(&loud, first, None);
    inst.advance(0.1);
    assert!(at(&inst, "high") && !inst.script_errors().iter().any(|e| e.contains("asked")), "{:?}", inst.script_errors());
    // A Condition's script compares nothing else; and a ScriptInput is for one with a script.
    let refused = |doc: &str| {
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {doc} ] }}"#), &|_| unreachable!()).unwrap();
        File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0
    };
    let with_input = source(&over).replace(r#""script": "over","#, r#""script": "over", "input": "n","#);
    assert!(refused(&with_input).contains("compares nothing else"), "{}", refused(&with_input));
    let unscripted = source(&over).replace(r#""script": "over","#, r#""input": "n","#);
    assert!(
        refused(&unscripted).contains("a ScriptInput is for a Bind, a Condition, an Action, a Key, a Transition or a ScriptedNode with a script"),
        "{}",
        refused(&unscripted)
    );
}

#[cfg(scripts)]
#[test]
fn a_bind_goes_through_its_script() {
    use std::time::{Duration, Instant};
    // A Property `n` bound to a text and to `dot`'s x through the converter `conv`, whose
    // Luau is `code`; `out` reads back what the text was given.
    let source = |code: &str, n: &str| {
        let code = serde_json::to_string(code).unwrap();
        format!(
            r#"{{ "type": "ScriptAsset", "name": "conv", "code": {code} }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", {n} }},
                {{ "type": "Property", "name": "out", "valueType": "string" }} ] }},
              {{ "type": "Text", "name": "t", "children": [
                {{ "type": "Bind", "source": "n", "property": "text", "script": "conv" }},
                {{ "type": "Bind", "source": "out", "property": "text", "direction": "toSource" }} ] }},
              {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "conv" }} ] }} ] }}"#
        )
    };
    let scene = |code: &str, n: &str| play(&load(&source(code, n)));
    let converter = |body: &str| format!("return function(context) return {{ {body} }} end");
    let three = r#""valueType": "number", "value": 3"#;
    // What it gives back is written: a string to the text, a number to x (and to the
    // text, as a number is).
    let lives = scene(&converter(r#"convert = function(self, n) return tostring(n) .. " lives" end"#), three);
    assert_eq!(lives.string("out"), Some("3 lives"));
    let doubled = scene(&converter("convert = function(self, n) return n * 2 end"), three);
    assert_eq!((doubled.string("out"), x_of(&doubled, "dot")), (Some("6"), 6.0));
    // A string, a bool and an enum's Option go in as Luau has them.
    let named = |n: &str, body: &str| scene(&converter(body), n).string("out").unwrap().to_string();
    assert_eq!(named(r#""valueType": "string", "value": "abc""#, "convert = function(self, s) return string.upper(s) end"), "ABC");
    assert_eq!(named(r#""valueType": "bool", "value": false"#, r#"convert = function(self, on) return if on then "on" else "off" end"#), "off");
    // A bool that comes back is 1 or 0.
    assert_eq!(named(three, "convert = function(self, n) return n > 2 end"), "1");
    let mode = r#""valueType": "enum", "value": 1, "children": [ { "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" } ]"#;
    assert_eq!(named(mode, r#"convert = function(self, s) return s .. "!" end"#), "busy!");
    // Each Bind has a `self` of its own, made once (`init` too), and `convert` is called
    // when the Property changes, not each frame.
    let counting =
        converter("init = function(self) self.calls = 0 end, convert = function(self, n) for _ = 1, 1000 do end self.calls += 1 return self.calls end");
    let mut counted = scene(&counting, three);
    counted.advance(0.1);
    counted.advance(0.1);
    assert_eq!((counted.string("out"), x_of(&counted, "dot")), (Some("1"), 1.0));
    // (Each call has its own time: one after the first call's time is up runs; the loop is
    // where Luau looks at the time.)
    std::thread::sleep(zuri_core::script::TIME_LIMIT + Duration::from_millis(20));
    assert!(counted.set_number("n", 4.0));
    counted.advance(0.1);
    assert_eq!(counted.string("out"), Some("2"));
    // What fails passes the value on, and is said: an error, an `init` that gives back
    // false, and a script with no `convert`.
    let mut failed = scene(&converter(r#"convert = function(self, n) error("boom") end"#), three);
    assert_eq!(failed.string("out"), Some("3"));
    let said = failed.script_errors();
    assert!(said.len() == 2 && said.iter().all(|e| e.starts_with("conv: convert: ") && e.contains("boom")), "{said:?}");
    assert!(failed.script_errors().is_empty());
    let mut refused = scene(&converter("init = function(self) return false end, convert = function(self, n) return 0 end"), three);
    assert_eq!((refused.string("out"), x_of(&refused, "dot")), (Some("3"), 3.0));
    assert!(refused.script_errors().iter().any(|e| e.contains("its init gave back false")));
    assert_eq!(scene(&converter(""), three).string("out"), Some("3"));
    // A script that never ends is stopped at its time limit, and one that fills its memory
    // at the limit of that; the value is passed on.
    let at = Instant::now();
    let mut endless = scene(&converter("convert = function(self, n) while true do end end"), three);
    assert!(at.elapsed() < Duration::from_secs(2), "{:?}", at.elapsed());
    assert_eq!(endless.string("out"), Some("3"));
    let said = endless.script_errors();
    assert!(said.len() == 2 && said.iter().all(|e| e.contains("time limit") && e.ends_with("(turned off)")), "{said:?}");
    // So is one that catches its time limit with `pcall` and goes on: Luau's interrupt comes
    // back while time is past, and the call fails all the same.
    let mut swallowing = scene(&converter("convert = function(self, n) pcall(function() while true do end end) return n end"), three);
    let said = swallowing.script_errors();
    assert!(said.len() == 2 && said.iter().all(|e| e.contains("time limit") && e.ends_with("(turned off)")), "{said:?}");
    let at = Instant::now();
    assert!(swallowing.set_number("n", 4.0));
    swallowing.advance(0.0);
    assert!(at.elapsed() < Duration::from_millis(100), "{:?}", at.elapsed());
    // Turned off, it costs no time again: the next change passes the value on at once.
    let at = Instant::now();
    assert!(endless.set_number("n", 4.0));
    endless.advance(0.0);
    assert!(at.elapsed() < Duration::from_millis(100) && endless.script_errors().is_empty(), "{:?}", at.elapsed());
    assert_eq!(endless.string("out"), Some("4"));
    let mut greedy = scene(&converter(r#"convert = function(self, n) local t = {} for i = 1, 1e9 do t[i] = buffer.create(1e6) end return 0 end"#), three);
    assert_eq!(greedy.string("out"), Some("3"));
    assert!(greedy.script_errors().iter().any(|e| e.contains("memory")), "{:?}", greedy.script_errors());
    // The sandbox: no files, no system, no coroutines, no debug library, no other code
    // (`loadstring`, `require`), no reaching for a caller's environment, and Luau's own
    // libraries cannot be changed.
    let reach = converter("convert = function(self, n) return tostring(io) .. tostring(os) .. tostring(coroutine) .. tostring(debug) end");
    assert_eq!(scene(&reach, three).string("out"), Some("nilnilnilnil"));
    let reach = converter("convert = function(self, n) return tostring(loadstring) .. tostring(require) .. tostring(getfenv) .. tostring(setfenv) end");
    assert_eq!(scene(&reach, three).string("out"), Some("nilnilnilnil"));
    let mut changed = scene(&converter(r#"convert = function(self, n) string.upper = nil return "changed" end"#), three);
    assert_eq!(changed.string("out"), Some("3"));
    assert!(changed.script_errors().iter().any(|e| e.contains("readonly")), "{:?}", changed.script_errors());
    // Each Bind's globals are its own: both count from 1.
    let counting = "count = 0 return function() return { convert = function(self, n) count += 1 return count end } end";
    let mut apart = scene(counting, three);
    assert!(apart.set_number("n", 4.0));
    apart.advance(0.1);
    assert_eq!((apart.string("out"), x_of(&apart, "dot")), (Some("2"), 2.0));
    // What a script prints is the host's to read, and it may ask how much memory is held
    // but not stop or drive the collector.
    let mut printing = scene(&converter(r#"convert = function(self, n) print("n is", n) return collectgarbage("count") > 0 end"#), three);
    assert_eq!(printing.script_errors(), ["print: n is\t3", "print: n is\t3"]);
    let mut stopping = scene(&converter(r#"convert = function(self, n) collectgarbage("stop") return n end"#), three);
    let said = stopping.script_errors();
    assert!(said.len() == 2 && said.iter().all(|e| e.contains(r#"collectgarbage: only "count""#)), "{said:?}");
    // A number that is not finite is nothing a property can hold.
    let mut infinite = scene(&converter("convert = function(self, n) return n / 0 end"), three);
    assert_eq!((x_of(&infinite, "dot"), infinite.script_errors().len()), (3.0, 2));
    // What comes back that the property cannot hold passes the value on, and is said.
    let mut stringy = scene(&converter(r#"convert = function(self, n) return "wide" end"#), three);
    assert_eq!((stringy.string("out"), x_of(&stringy, "dot")), (Some("wide"), 3.0));
    assert_eq!(stringy.script_errors(), ["conv: convert gave back a string for a x"]);
    // A color goes in as a number, 0xAARRGGBB, and a number that comes back is a color to
    // a color (wrapping round): red made blue, and none made white less nothing.
    let colored = |from: &str, code: &str| {
        let source = format!(
            r##"{{ "type": "ScriptAsset", "name": "blue", "code": "return function() return {{ convert = function(self, c) return {code} end }} end" }},
        {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "c", "valueType": "color", "value": "{from}" }},
            {{ "type": "Property", "name": "back", "valueType": "color" }} ] }},
          {{ "type": "Shape", "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "children": [
            {{ "type": "Bind", "source": "c", "property": "color", "script": "blue" }},
            {{ "type": "Bind", "source": "back", "property": "color", "direction": "toSource" }} ] }} ] }} ] }}"##
        );
        let mut inst = play(&load(&source));
        (inst.color("back"), inst.script_errors())
    };
    assert_eq!((colored("#ff0000", "c - 0xff0000 + 0xff").0, colored("#00000000", "c - 1").0), (Some(0xff00_00ff), Some(0xffff_ffff)));
    // (A bool is no color: the color goes on, and that is said.)
    assert_eq!(colored("#ff0000", "true"), (Some(0xffff_0000), vec!["blue: convert gave back a bool for a color".to_string()]));
    // Path data takes a string: a number for `d` is said.
    let path = r#"{ "type": "ScriptAsset", "name": "shape", "code": "return function() return { convert = function(self, n) return n end } end" },
        { "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "string", "value": "M0 0 L5 5" } ] },
          { "type": "Shape", "children": [ { "type": "Path", "d": "M0 0", "children": [ { "type": "Bind", "source": "n", "property": "d", "script": "shape" } ] } ] } ] }"#;
    assert_eq!(play(&load(path)).script_errors().len(), 0);
    let numbered = path.replace("return n end", "return 5 end");
    assert_eq!(play(&load(&numbered)).script_errors(), ["shape: convert gave back a number for a d"]);
    // What a nested artboard's scripts say comes to the host with its own.
    let nested = r#"{ "type": "ScriptAsset", "name": "boom", "code": "return function() return { convert = function(self, n) error('boom') end } end" },
        { "type": "Artboard", "width": 10, "height": 10, "children": [ { "type": "NestedArtboard", "artboard": "Row" } ] },
        { "type": "Artboard", "name": "Row", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Node", "children": [ { "type": "Bind", "source": "n", "property": "x", "script": "boom" } ] } ] }"#;
    let said = play(&load(nested)).script_errors();
    assert!(said.len() == 1 && said[0].contains("boom"), "{said:?}");
    // Refused when the file is loaded: a script that does not compile.
    let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, source("return function(", three)), &|_| unreachable!()).unwrap();
    let error = File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0;
    assert!(error.contains("ScriptAsset") && error.contains("conv"), "{error}");
    // Nor yet a script `into` a nested artboard, or on a list's `count`.
    for bind in [r#""into": "n""#, r#""property": "count""#] {
        let objects = json::compile(
            &format!(
                r#"{{ "zuri": 1, "children": [ {{ "type": "ScriptAsset", "name": "conv", "code": "return function() return {{}} end" }},
                {{ "type": "Artboard", "width": 10, "height": 10, "children": [
                  {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
                  {{ "type": "NestedArtboard", "artboard": "Row", "children": [ {{ "type": "Bind", "source": "n", {bind}, "script": "conv" }} ] }} ] }},
                {{ "type": "Artboard", "name": "Row", "width": 10, "height": 10, "children": [
                  {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }} ] }} ] }}"#
            ),
            &|_| unreachable!(),
        )
        .unwrap();
        let error = File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0;
        assert!(error.contains("not `into` a nested artboard, nor a list's `count`"), "{error}");
    }
}

#[cfg(scripts)]
#[test]
fn a_bind_goes_back_through_its_script() {
    // `dot`'s x is `a`; a second Bind writes x back into `b` (of the kind `kind`) through
    // the script `back`, whose `reverseConvert` is `body`.
    let shaped = |kind: &str, body: &str, how: &str| {
        let code = serde_json::to_string(&format!(
            "return function() return {{ reverseConvert = function(self, x) {body} end, convert = function(self, n) return 'a string for x' end }} end"
        ))
        .unwrap();
        let mut inst = play(&load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "back", "code": {code} }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "a", "valueType": "number", "value": 3 }},
                {{ "type": "Property", "name": "b", {kind} }} ] }},
              {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "a", "property": "x" }},
                {{ "type": "Bind", "source": "b", "property": "x", "direction": "toSource", "script": "back"{how} }} ] }} ] }}"#
        )));
        inst.advance(0.1);
        inst
    };
    // (A Bind that only writes back calls no `convert`: its string for x is never said.)
    let scene = |kind: &str, body: &str| shaped(kind, body, "");
    let number = r#""valueType": "number""#;
    // What comes back goes in: a number, a string for a string (though x is a number), an
    // enum's Option by name, a bool as 1 or 0, a number for a color.
    assert_eq!(scene(number, "return x * 10").number("b"), Some(30.0));
    assert_eq!(scene(r#""valueType": "string""#, r#"return "at " .. x"#).string("b"), Some("at 3"));
    let mode = r#""valueType": "enum", "children": [ { "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" } ]"#;
    assert_eq!(scene(mode, r#"return if x > 2 then "busy" else "idle""#).number("b"), Some(1.0));
    assert_eq!(scene(r#""valueType": "bool""#, "return x > 2").number("b"), Some(1.0));
    assert_eq!(scene(r#""valueType": "color""#, "return 0xff00ff00 + x").color("b"), Some(0xff00_ff03));
    // What it cannot hold, an Option the enum has not, or nothing: the Property stays as it
    // is (said where something came back).
    let mut wrong = scene(number, r#"return "three""#);
    assert_eq!((wrong.number("b"), wrong.script_errors()), (Some(0.0), vec!["back: reverseConvert gave back what the Property 'b' cannot hold".to_string()]));
    let mut numbered = scene(r#""valueType": "string""#, "return x");
    assert_eq!(numbered.script_errors().len(), 1);
    assert_eq!(numbered.string("b"), Some(""));
    let mut asleep = scene(mode, r#"return "asleep""#);
    assert_eq!((asleep.number("b"), asleep.script_errors().len()), (Some(0.0), 1));
    assert_eq!(scene(number, "return nil").number("b"), Some(0.0));
    // A number past an enum's Options, or one that is not finite, is nothing it can hold.
    let mut past = scene(mode, "return 3");
    assert_eq!((past.number("b"), past.script_errors().len()), (Some(0.0), 1));
    assert_eq!(scene(mode, "return 1").number("b"), Some(1.0));
    let mut endless = scene(number, "return x / 0");
    assert_eq!((endless.number("b"), endless.script_errors().len()), (Some(0.0), 1));
    // A number that comes back is shaped as the Bind shapes one on its way back.
    let mut cents = shaped(number, "return x * 100", r#", "mul": 0.01, "round": "nearest""#);
    assert_eq!((cents.number("b"), cents.script_errors()), (Some(3.0), Vec::<String>::new()));
    // Both ways: the Property goes out converted and comes back as it was.
    let code = serde_json::to_string(
        "return function() return { convert = function(self, n) return n * 2 end, reverseConvert = function(self, x) return x / 2 end } end",
    )
    .unwrap();
    let mut both = play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "twice", "code": {code} }},
        {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
          {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "direction": "twoWay", "script": "twice" }} ] }} ] }}"#
    )));
    both.advance(0.1);
    assert_eq!((x_of(&both, "dot"), both.number("n")), (6.0, Some(3.0)));
    assert!(both.set_number("n", 5.0));
    both.advance(0.1);
    both.advance(0.1);
    assert_eq!((x_of(&both, "dot"), both.number("n")), (10.0, Some(5.0)));
    // What the Property wrote out is not turned back into it, though the way back would
    // not give it again: 3 goes out as 4, and 3 stays.
    let code = serde_json::to_string(
        "return function() return { convert = function(self, n) return math.floor(n * 1.5) end, reverseConvert = function(self, x) return x / 1.5 end } end",
    )
    .unwrap();
    let mut lossy = play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "lossy", "code": {code} }},
        {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
          {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "direction": "twoWay", "script": "lossy" }} ] }} ] }}"#
    )));
    lossy.advance(0.1);
    lossy.advance(0.1);
    assert_eq!((x_of(&lossy, "dot"), lossy.number("n")), (4.0, Some(3.0)));
    // Both ways, a script that makes nothing of the Property (it has no `convert`) moves
    // nothing: a string is no x.
    let code = serde_json::to_string("return function() return { reverseConvert = function(self, x) return tostring(x) end } end").unwrap();
    let mut halfway = play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "half", "code": {code} }},
        {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "label", "valueType": "string", "value": "7" }} ] }},
          {{ "type": "Node", "name": "dot", "x": 5, "children": [ {{ "type": "Bind", "source": "label", "property": "x", "direction": "twoWay", "script": "half" }} ] }} ] }}"#
    )));
    assert!(halfway.set_string("label", "abc"));
    halfway.advance(0.1);
    halfway.advance(0.1);
    assert_eq!((x_of(&halfway, "dot"), halfway.string("label")), (5.0, Some("abc")));
}

#[cfg(scripts)]
#[test]
fn a_script_has_inputs() {
    // A Bind of `n` to x and to a text through `scale`, with inputs `inputs`; `out` reads
    // the text back.
    let source = |code: &str, inputs: &str| {
        let code = serde_json::to_string(code).unwrap();
        format!(
            r#"{{ "type": "ScriptAsset", "name": "scale", "code": {code} }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }},
                {{ "type": "Property", "name": "k", "valueType": "number", "value": 2 }},
                {{ "type": "Property", "name": "out", "valueType": "string" }} ] }},
              {{ "type": "Text", "children": [ {{ "type": "Bind", "source": "n", "property": "text", "script": "scale", "children": [ {inputs} ] }},
                {{ "type": "Bind", "source": "out", "property": "text", "direction": "toSource" }} ] }} ] }}"#
        )
    };
    // Inputs of their own: a number, a string (a `#` one too), a color as a number; set
    // before `init`, which sees them.
    let code = r#"return function() return {
        init = function(self) self.seen = self.factor end,
        convert = function(self, n) return tostring(n * self.seen) .. self.unit .. self.tag .. string.format("%x", self.tint) end } end"#;
    let inputs = r##"{ "type": "ScriptInput", "name": "factor", "value": 10 }, { "type": "ScriptInput", "name": "unit", "value": " px" },
        { "type": "ScriptInput", "name": "tag", "textValue": " #" }, { "type": "ScriptInput", "name": "tint", "value": "#ff0000" }"##;
    assert_eq!(play(&load(&source(code, inputs))).string("out"), Some("30 px #ffff0000"));
    // One a Property gives: when it changes, it is set again, `update` is called, and the
    // value converted afresh, though `n` has not changed.
    let code = r#"return function() return { updates = 0, update = function(self) self.updates += 1 end,
        convert = function(self, n) return tostring(n * self.k + self.updates / 10) end } end"#;
    let mut fed = play(&load(&source(code, r#"{ "type": "ScriptInput", "name": "k", "source": "k" }"#)));
    assert_eq!(fed.string("out"), Some("6"));
    fed.advance(0.1);
    assert!(fed.set_number("k", 5.0));
    fed.advance(0.1);
    assert_eq!(fed.string("out"), Some("15.1"));
    // Refused: an input of a Bind with no script, one with no name, two of one name, one
    // named as a method, one both of its own and a Property's, and a trigger's.
    let refused = |doc: &str| {
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {doc} ] }}"#), &|_| unreachable!()).unwrap();
        File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0
    };
    let unscripted = source("return function() return {} end", r#"{ "type": "ScriptInput", "name": "a", "value": 1 }"#).replace(r#", "script": "scale""#, "");
    assert!(refused(&unscripted).contains("a ScriptInput is for a Bind, a Condition, an Action, a Key, a Transition or a ScriptedNode with a script"));
    for doc in [
        source("return function() return {} end", r#"{ "type": "ScriptInput", "value": 1 }"#),
        source("return function() return {} end", r#"{ "type": "ScriptInput", "name": "a", "value": 1 }, { "type": "ScriptInput", "name": "a", "value": 2 }"#),
        source("return function() return {} end", r#"{ "type": "ScriptInput", "name": "convert", "value": 1 }"#),
    ] {
        assert!(refused(&doc).contains("a ScriptInput has a name of its own, not a method's"), "{doc}");
    }
    let trigger = source("return function() return {} end", r#"{ "type": "ScriptInput", "name": "go", "source": "go" }"#).replace(
        r#"{ "type": "Property", "name": "out", "valueType": "string" }"#,
        r#"{ "type": "Property", "name": "out", "valueType": "string" }, { "type": "Property", "name": "go", "valueType": "trigger" }"#,
    );
    let twice = source("return function() return {} end", r##"{ "type": "ScriptInput", "name": "k", "value": 2, "colorValue": "#ff0000" }"##);
    for doc in [source("return function() return {} end", r#"{ "type": "ScriptInput", "name": "k", "source": "k", "value": 10 }"#), trigger, twice] {
        assert!(refused(&doc).contains("a ScriptInput is one value of its own or a Property's"), "{doc}");
    }
    // An input's name is no other object's: a drawable object an animation names may have it too.
    let shared = source("return function() return { convert = function(self, n) return n end } end", r#"{ "type": "ScriptInput", "name": "dot", "value": 1 }"#).replace(
        r#"{ "type": "Text", "children""#,
        r#"{ "type": "Node", "name": "dot" }, { "type": "Animation", "name": "a", "duration": 1, "children": [ { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 1 } ] } ] }, { "type": "Text", "children""#,
    );
    assert_eq!(play(&load(&shared)).string("out"), Some("3"));
    // Both ways, an input's change does not turn back into the Property what it last wrote
    // out: 10 out (capped), k changes, still 10 out, and n stays 3.
    let code = serde_json::to_string("return function() return { convert = function(self, n) return math.min(n * self.k, 10) end, reverseConvert = function(self, x) return x / self.k end } end").unwrap();
    let mut capped = play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "cap", "code": {code} }},
        {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }},
            {{ "type": "Property", "name": "k", "valueType": "number", "value": 4 }} ] }},
          {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "direction": "twoWay", "script": "cap", "children": [
            {{ "type": "ScriptInput", "name": "k", "source": "k" }} ] }} ] }} ] }}"#
    )));
    capped.advance(0.1);
    assert!(capped.set_number("k", 5.0));
    capped.advance(0.1);
    capped.advance(0.1);
    assert_eq!((x_of(&capped, "dot"), capped.number("n")), (10.0, Some(3.0)));
}

#[test]
fn an_animation_with_a_negative_speed_plays_backwards_and_ends() {
    // A one-shot of a second moving `dot` from 0 to 10, at `speed` -1: it starts at its end,
    // goes back, and ends (the scene settles) at its start.
    let file = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "dot" },
          { "type": "Animation", "name": "back", "fps": 10, "duration": 10, "speed": -1, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] } ] }"#,
    );
    let mut inst = play(&file);
    assert_eq!(x_of(&inst, "dot"), 10.0);
    inst.advance(0.5);
    assert!((x_of(&inst, "dot") - 5.0).abs() < 1e-3, "{}", x_of(&inst, "dot"));
    inst.advance(0.6);
    assert_eq!(x_of(&inst, "dot"), 0.0);
    assert!(!inst.advance(0.1), "a one-shot played back to its start has ended");
    // A seek goes to that time of its timeline (3 of 10 frames at 0.3 s), and it plays on
    // backwards from there.
    let mut sought = play(&file);
    assert!(sought.seek(0.3));
    sought.advance(0.0);
    assert!((x_of(&sought, "dot") - 3.0).abs() < 1e-3, "{}", x_of(&sought, "dot"));
    sought.advance(0.1);
    assert!((x_of(&sought, "dot") - 2.0).abs() < 1e-3, "{}", x_of(&sought, "dot"));
    // A backwards loop is sought to that time of its timeline too.
    let looping_source = r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "dot" },
          { "type": "Animation", "name": "round", "fps": 10, "duration": 10, "speed": -1, "loop": "loop", "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] } ] }"#;
    let looping = load(looping_source);
    let mut round = play(&looping);
    assert!(round.seek(2.5));
    round.advance(0.0);
    assert!((x_of(&round, "dot") - 5.0).abs() < 1e-3, "{}", x_of(&round, "dot"));
    let pingpong = load(&looping_source.replace(r#""loop": "loop""#, r#""loop": "pingpong""#));
    let mut back_and_forth = play(&pingpong);
    assert!(back_and_forth.seek(0.3));
    back_and_forth.advance(0.0);
    assert!((x_of(&back_and_forth, "dot") - 3.0).abs() < 1e-3, "{}", x_of(&back_and_forth, "dot"));
    // Past its length, a seek is at its end (where a backwards one starts), and it plays on.
    let mut past = play(&file);
    assert!(past.seek(2.0));
    past.advance(0.1);
    assert!((x_of(&past, "dot") - 9.0).abs() < 1e-3, "{}", x_of(&past, "dot"));
    // A nested artboard is run for as long as the animation has played to come there: at
    // 0.3 s of the timeline, backwards, it has played 0.7 s.
    let nested = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "NestedArtboard", "name": "inner", "artboard": "Inner" },
          { "type": "Animation", "name": "back", "fps": 10, "duration": 10, "speed": -1 } ] },
        { "type": "Artboard", "name": "Inner", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "x", "valueType": "number" } ] },
          { "type": "Node", "name": "dot", "children": [ { "type": "Bind", "source": "x", "property": "x", "direction": "toSource" } ] },
          { "type": "Animation", "name": "on", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] } ] }"#,
    );
    let mut outer = play(&nested);
    assert!(outer.seek(0.3));
    outer.advance(0.0);
    assert!((outer.number("inner/x").unwrap_or(f32::NAN) - 7.0).abs() < 1e-3, "{:?}", outer.number("inner/x"));
    // A state's own negative speed does it too, and its exit time counts what it has
    // played: the whole of it, backwards, then on to `rest` (which puts `dot` at 99).
    let file = load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "dot" },
          { "type": "Animation", "name": "a", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] },
          { "type": "Animation", "name": "still", "fps": 10, "duration": 1, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 99 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "back" } ] },
            { "type": "State", "name": "back", "animation": "a", "speed": -1, "children": [ { "type": "Transition", "to": "rest", "exitTime": 1 } ] },
            { "type": "State", "name": "rest", "animation": "still" } ] } ] } ] }"#,
    );
    let mut machine = play(&file);
    assert_eq!(x_of(&machine, "dot"), 10.0);
    machine.advance(0.5);
    assert!((x_of(&machine, "dot") - 5.0).abs() < 1e-3, "{}", x_of(&machine, "dot"));
    machine.advance(0.6);
    machine.advance(0.1);
    assert_eq!(x_of(&machine, "dot"), 99.0);
}

#[test]
fn nesting_is_counted_through_nested_artboards() {
    // `boards` artboards, each a chain of `deep` groups holding the next one nested: past
    // 256 levels counted through them, a file is refused (the traversals that draw and lay
    // it out recurse that deep); within, it loads and plays.
    let source = |boards: usize, deep: usize| {
        let mut artboards = Vec::new();
        for i in 0..boards {
            let mut node =
                if i + 1 < boards { format!(r#"{{ "type": "NestedArtboard", "artboard": "A{}" }}"#, i + 1) } else { r#"{ "type": "Node" }"#.to_string() };
            for _ in 0..deep {
                node = format!(r#"{{ "type": "Node", "children": [ {node} ] }}"#);
            }
            artboards.push(format!(r#"{{ "type": "Artboard", "name": "A{i}", "width": 10, "height": 10, "children": [ {node} ] }}"#));
        }
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {} ] }}"#, artboards.join(", ")), &|_| unreachable!()).unwrap();
        File::load(&format::write(&objects, 0).unwrap())
    };
    let error = source(7, 40).map(|_| ()).unwrap_err().0;
    assert!(error.contains("'A0'") && error.contains("nested deeper than 256 levels, counting what its nested artboards hold"), "{error}");
    let mut inst = play(&source(7, 30).unwrap());
    assert_eq!(pixels(&mut inst)(5, 5), [0, 0, 0, 0]);
}

#[test]
fn a_source_nests_as_deep_as_a_file_may() {
    // (On a stack of 8 MB: unoptimized, the compiler takes about 8 KB a level, past a test's
    // 2 MB; optimized, it compiles this on the editor's wasm stack of 256 KB, measured
    // 2026-12-03 through `zuri-editor.wasm`.)
    std::thread::Builder::new().stack_size(8 << 20).spawn(nests_as_deep_as_a_file_may).unwrap().join().unwrap();
}

fn nests_as_deep_as_a_file_may() {
    // A chain of 256 groups in an artboard (the deepest at level 256, the most a file may have): its
    // source compiles, and the file decompiles to a source that compiles to the same.
    // (Its leaf's name has an escaped quote, then brackets enough to pass the limit if
    // they were counted.)
    let mut node = format!(r#"{{ "type": "Node", "name": "leaf \" {}" }}"#, "[".repeat(20));
    for _ in 0..255 {
        node = format!(r#"{{ "type": "Node", "children": [ {node} ] }}"#);
    }
    let src = format!(r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 10, "height": 10, "children": [ {node} ] }} ] }}"#);
    let objects = json::compile(&src, &|_| unreachable!()).unwrap();
    play(&File::load(&format::write(&objects, 0).unwrap()).unwrap());
    let again = json::compile(&json::decompile(&objects).unwrap(), &|_| unreachable!()).unwrap();
    assert_eq!(format::write(&again, 0).unwrap(), format::write(&objects, 0).unwrap());
    // What nests deeper than any file may is refused before it is parsed (a parser that
    // recursed for each bracket would run out of stack); brackets in strings do not count.
    let error = json::compile(&format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)), &|_| unreachable!()).unwrap_err().0;
    assert_eq!(error, "the source nests deeper than a file may (256 levels)");
    // The bound is twice a file's levels and 8 brackets: so many are read, one more is not.
    let nested = |n: usize| json::parse(&format!("{}{}", "[".repeat(n), "]".repeat(n)));
    assert!(nested(2 * 256 + 8).is_ok() && nested(2 * 256 + 9).is_err());
    // And a second value after the document is not taken for nothing.
    let error = json::compile(r#"{ "children": [] } {}"#, &|_| unreachable!()).unwrap_err().0;
    assert!(error.starts_with("invalid JSON"), "{error}");
}

#[test]
fn a_change_of_color_draws_and_a_move_after_it_moves() {
    // A square in a Layout, its color animated (drawn, not placed: transforms and layout
    // are not worked out again for it), and its x bound to `at`, set by the host after.
    let file = load(
        r##"{ "type": "Artboard", "width": 20, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "at", "valueType": "number", "value": 5 } ] },
          { "type": "Layout", "width": 20, "height": 10, "children": [
            { "type": "Shape", "name": "box", "absolute": true, "y": 5, "children": [ { "type": "Bind", "source": "at", "property": "x" },
              { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "name": "paint", "color": "#ff0000" } ] } ] },
          { "type": "Animation", "name": "fade", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "paint", "property": "color", "children": [
              { "type": "Key", "frame": 0, "value": "#ff0000" }, { "type": "Key", "frame": 10, "value": "#0000ff" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(5, 5), [255, 0, 0, 255]);
    inst.advance(2.0);
    assert_eq!((pixels(&mut inst)(5, 5), pixels(&mut inst)(15, 5)), ([0, 0, 255, 255], [0, 0, 0, 0]));
    assert!(inst.set_number("at", 15.0));
    inst.advance(0.0);
    assert_eq!((pixels(&mut inst)(5, 5), pixels(&mut inst)(15, 5)), ([0, 0, 0, 0], [0, 0, 255, 255]));
}

#[test]
fn a_layout_follows_the_copies_of_a_list_in_it() {
    // A Layout as large as what it holds (green), holding a list of 10-wide copies whose
    // `count` the host raises: the Layout grows with it.
    let file = load(
        r##"{ "type": "Artboard", "width": 40, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number", "value": 1 } ] },
          { "type": "Layout", "children": [ { "type": "Fill", "color": "#00ff00" },
            { "type": "NestedArtboard", "artboard": "Cell", "children": [ { "type": "Bind", "source": "n", "property": "count" } ] } ] } ] },
        { "type": "Artboard", "name": "Cell", "width": 10, "height": 10, "children": [] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(25, 5), [0, 0, 0, 0]);
    assert!(inst.set_number("n", 3.0));
    inst.advance(0.0);
    assert_eq!(pixels(&mut inst)(25, 5), [0, 255, 0, 255]);
}

#[test]
fn a_layout_follows_a_picture_that_comes_late() {
    // A green Layout, padded by 5, around an Image of no size of its own: as large as its
    // pixels, which the host gives after the first frame (10 by 10: the Layout 20 by 20).
    let file = load(
        r##"{ "type": "ImageAsset", "name": "pic", "bytes": "AAAA" },
        { "type": "Artboard", "width": 30, "height": 30, "children": [
          { "type": "Layout", "padding": 5, "children": [ { "type": "Fill", "color": "#00ff00" }, { "type": "Image", "asset": "pic" } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert_eq!(pixels(&mut inst)(17, 17), [0, 0, 0, 0]);
    file.set_image(object(&file, "pic"), 10, 10, &[255; 400]).unwrap();
    inst.advance(0.0);
    assert_eq!(pixels(&mut inst)(17, 17), [0, 255, 0, 255]);
}

#[test]
fn a_quantized_animation_goes_a_whole_frame_at_a_time() {
    // `dot` from 0 to 10.5 over 10.5 frames at 10 a second, played, or scrubbed by a
    // joystick's handleX bound to `h`.
    let scene = |quantize: bool, stick: bool| {
        let stick =
            if stick { r#"{ "type": "Joystick", "xAnimation": "go", "children": [ { "type": "Bind", "source": "h", "property": "handleX" } ] },"# } else { "" };
        play(&load(&format!(
            r#"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "name": "vm", "children": [ {{ "type": "Property", "name": "h", "valueType": "number" }} ] }},
              {{ "type": "Node", "name": "dot" }}, {stick}
              {{ "type": "Animation", "name": "go", "fps": 10, "duration": 10.5, "quantize": {quantize}, "children": [
                {{ "type": "Track", "target": "dot", "property": "x", "children": [
                  {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 10.5, "value": 10.5 }} ] }} ] }} ] }}"#
        )))
    };
    // Smoothly, at 0.55 s it is at 5.5; quantized, at 5 (the frame it is in), as Rive's.
    // Its end, 10.5, is reached.
    for (dt, smooth, whole) in [(0.55, 5.5, 5.0), (2.0, 10.5, 10.5)] {
        let x_at = |quantize| {
            let mut inst = scene(quantize, false);
            inst.advance(dt);
            x_of(&inst, "dot")
        };
        assert!((x_at(false) - smooth).abs() < 1e-3 && x_at(true) == whole, "{dt} s: {} {}", x_at(false), x_at(true));
    }
    // A joystick scrubs it whole too: handleX 0.1 is frame 5.775; -13/21 is frame 2,
    // which in f32 comes to 1.9999999.
    let mut inst = scene(true, true);
    for (h, whole) in [(0.1, 5.0), (-13.0 / 21.0, 2.0)] {
        inst.set_number("h", h);
        inst.advance(0.0);
        assert_eq!(x_of(&inst, "dot"), whole, "handleX {h}");
    }
    // A long one is still in the frame it is in: 149,999.92 is frame 149,999, not the next.
    let mut long = play(&load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [ { "type": "Node", "name": "dot" },
          { "type": "Animation", "name": "go", "fps": 1, "duration": 300000, "quantize": true, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [
              { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 300000, "value": 300000 } ] } ] } ] }"#,
    ));
    long.advance(149_999.92);
    assert_eq!(x_of(&long, "dot"), 149_999.0);
}

#[test]
fn a_property_keyed_and_bound_settles() {
    // `go` keys `dot`'s x, and a Bind sets it to `v` after: each frame it is set and set
    // back, which is no change, so once `go` has ended the scene is still.
    let mut inst = play(&load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "v", "valueType": "number", "value": 3 } ] },
          { "type": "Node", "name": "dot", "children": [ { "type": "Bind", "source": "v", "property": "x" } ] },
          { "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] } ] }"#,
    ));
    inst.advance(2.0);
    assert!(!inst.advance(0.1) && x_of(&inst, "dot") == 3.0);
    // A change of `v` is one.
    inst.set_number("v", 4.0);
    assert!(inst.advance(0.1) && x_of(&inst, "dot") == 4.0);
    assert!(!inst.advance(0.1));
    // So on a node of more than 32 properties, its `x` the last of them.
    let mut wide = play(&load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "v", "valueType": "number", "value": 3 } ] },
          { "type": "Layout", "name": "dot", "y": 0, "rotation": 0, "scaleX": 1, "scaleY": 1, "opacity": 1, "order": 0, "absolute": false,
            "opaque": false, "width": 1, "height": 1, "minWidth": 0, "maxWidth": 100, "minHeight": 0, "maxHeight": 100, "scroll": false,
            "scrolled": 0, "momentum": 0, "snap": false, "scrollProgress": 0, "flow": "row", "gap": 0, "padding": 0, "paddingLeft": 0,
            "paddingTop": 0, "paddingRight": 0, "paddingBottom": 0, "wrap": false, "justify": "start", "alignItems": "start",
            "alignContent": "start", "grow": 0, "radius": 0, "children": [ { "type": "Bind", "source": "v", "property": "x" } ] },
          { "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] } ] } ] }"#,
    ));
    wide.advance(2.0);
    assert!(!wide.advance(0.1) && x_of(&wide, "dot") == 3.0);
}

#[test]
fn a_property_the_player_and_a_joystick_both_write_settles() {
    // `end` (played) keys `dot`'s x to 5 and ends; the joystick poses `across` (x from 10
    // to 110) after it each frame, at its rest: 60. Set and set back: still.
    let mut inst = play(&load(
        r#"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "dot" },
          { "type": "Animation", "name": "end", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 5 } ] } ] },
          { "type": "Animation", "name": "across", "duration": 60, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 10 }, { "type": "Key", "frame": 60, "value": 110 } ] } ] },
          { "type": "Joystick", "xAnimation": "across" } ] }"#,
    ));
    inst.advance(2.0);
    assert!(!inst.advance(0.1) && x_of(&inst, "dot") == 60.0, "{}", x_of(&inst, "dot"));
}

#[test]
fn conditions_on_strings_and_colors_compare_them() {
    // From `a`: to `b` while `mode` is "go"; to `c` while `tint` is red; to `d` while
    // `mode` is `other` (each Condition alone on its Transition, the first that holds wins).
    // Which state the layer is in, for a `mode`, a `tint`, an `other` and the test of `mode`.
    let state = |mode: &str, tint: u32, other: &str, op: &str| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [
                {{ "type": "Property", "name": "mode", "valueType": "string", "value": "" }},
                {{ "type": "Property", "name": "other", "valueType": "string", "value": "x" }},
                {{ "type": "Property", "name": "tint", "valueType": "color", "value": "#000000" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "a" }} ] }},
                {{ "type": "State", "name": "a", "children": [
                  {{ "type": "Transition", "to": "b", "children": [ {{ "type": "Condition", "input": "mode", "op": "{op}", "value": "go" }} ] }},
                  {{ "type": "Transition", "to": "c", "children": [ {{ "type": "Condition", "input": "tint", "op": "{op}", "value": "#ff0000" }} ] }},
                  {{ "type": "Transition", "to": "d", "children": [ {{ "type": "Condition", "input": "mode", "op": "{op}", "with": "other" }} ] }} ] }},
                {{ "type": "State", "name": "b" }}, {{ "type": "State", "name": "c" }}, {{ "type": "State", "name": "d" }} ] }} ] }} ] }}"##
        ));
        // (Set before the first frame, in which the layer leaves `a` if it can.)
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.set_string("mode", mode);
        inst.set_string("other", other);
        inst.set_color("tint", tint);
        inst.autoplay();
        inst.advance(0.0);
        let at = inst.states()[0];
        ["a", "b", "c", "d"].into_iter().find(|s| object(&file, s) == at).unwrap()
    };
    assert_eq!(state("go", 0xff000000, "x", "eq"), "b");
    assert_eq!(state("stop", 0xffff0000, "x", "eq"), "c");
    assert_eq!(state("x", 0xff000000, "x", "eq"), "d");
    assert_eq!(state("stop", 0xff000000, "x", "eq"), "a");
    // `ne`: "stop" is not "go".
    assert_eq!(state("stop", 0xff000000, "x", "ne"), "b");
    assert_eq!(state("go", 0xff000000, "go", "ne"), "c", "black is not red");
    // A string or a color is not less or more than another.
    assert_eq!(state("stop", 0xff000000, "x", "le"), "a");
    // One is compared with one of its kind only, a Property or a value.
    let refused = |test: &str| {
        let src = format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mode", "valueType": "string" }},
                {{ "type": "Property", "name": "n", "valueType": "number" }}, {{ "type": "Property", "name": "tint", "valueType": "color" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "a", "children": [
                  {{ "type": "Transition", "to": "a", "children": [ {{ "type": "Condition", {test} }} ] }} ] }} ] }} ] }} ] }} ] }}"#
        );
        let objects = json::compile(&src, &|_| unreachable!()).unwrap();
        File::load(&format::write(&objects, 0).unwrap()).err().map(|e| e.to_string()).unwrap_or_default()
    };
    assert!(refused(r#""input": "n", "with": "mode""#).contains("or one of its input's kind"));
    for test in [r#""input": "n", "value": "5""#, r#""input": "tint", "value": "red""#, r##""input": "mode", "value": "#fff""##] {
        assert!(refused(test).contains("value must be of its input's kind"), "{test}");
    }
    assert_eq!(refused(r##""input": "mode", "textValue": "#fff""##), "");
    // As files made before 2026-12-02 have them (the editor made them so): with a number
    // `value`, with none, or with a number Property, one loads and compares the string's
    // number (0), as it did: "hello" is 0, so the layer goes to `b`. A string `with` makes
    // it a string's test, whatever its `value`.
    let goes = |test: &str| {
        let old = load(&format!(
            r#"{{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mode", "valueType": "string", "value": "hello" }},
                {{ "type": "Property", "name": "n", "valueType": "number" }}, {{ "type": "Property", "name": "other", "valueType": "string" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "a", "children": [
                  {{ "type": "Transition", "to": "b", "children": [ {{ "type": "Condition", "input": "mode", {test} }} ] }} ] }},
                {{ "type": "State", "name": "b" }} ] }} ] }} ] }}"#
        ));
        let mut inst = play(&old);
        inst.advance(0.0);
        inst.states()[0] == object(&old, "b")
    };
    for test in [r#""op": "eq", "value": 0"#, r#""op": "eq""#, r#""op": "eq", "with": "n""#, r#""op": "le", "value": 0"#] {
        assert!(goes(test), "{test}");
    }
    assert!(!goes(r#""op": "eq", "value": 0, "with": "other""#), "\"hello\" is not \"\"");
}

#[test]
fn a_blend_stacked_as_rives_hangs_on_what_is_there() {
    // `s` is designed at x 10; `left` keys x 0 and `right` x 100, at 0 and 1 of `mix` (0.5).
    // Where `s` is after `frames` frames, for a State of `kind` stacked `stack`.
    let at = |kind: &str, stack: &str, frames: usize| {
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 10, "children": [
              {{ "type": "Node", "name": "s", "x": 10 }},
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "mix", "valueType": "number", "value": 0.5 }} ] }},
              {{ "type": "Animation", "name": "left", "duration": 1, "children": [ {{ "type": "Track", "target": "s", "property": "x", "children": [ {{ "type": "Key", "value": 0 }} ] }} ] }},
              {{ "type": "Animation", "name": "right", "duration": 1, "children": [ {{ "type": "Track", "target": "s", "property": "x", "children": [ {{ "type": "Key", "value": 100 }} ] }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "mixer" }} ] }},
                {{ "type": "State", "name": "mixer", "kind": "{kind}", "input": "mix", {stack} "children": [
                  {{ "type": "BlendAnimation", "animation": "left", "value": 0 }},
                  {{ "type": "BlendAnimation", "animation": "right", "input": "mix", "value": 1 }} ] }} ] }} ] }} ] }}"##
        ));
        let mut inst = play(&file);
        for _ in 1..frames {
            inst.advance(0.0);
        }
        x_of(&inst, "s")
    };
    let near = |x: f32, want: f32| (x - want).abs() < 1e-3;
    // A blend: Zuri's mixes the two evenly; Rive's lays the lower at half over what is
    // there, then the higher at half over that: over the design values 52.5, over the frame
    // before 52.5, then 63.1, settling at two thirds of the way (66.7).
    assert!(near(at("blend", "", 1), 50.0) && near(at("blend", r#""stack": "none","#, 1), 50.0));
    assert!(near(at("blend", r#""stack": "design","#, 1), 52.5) && near(at("blend", r#""stack": "design","#, 9), 52.5));
    assert!(near(at("blend", r#""stack": "frame","#, 1), 52.5) && near(at("blend", r#""stack": "frame","#, 2), 63.125));
    assert!(near(at("blend", r#""stack": "frame","#, 60), 200.0 / 3.0), "{}", at("blend", r#""stack": "frame","#, 60));
    // A direct state (`left` at 0, `right` at `mix`): over the design values (Zuri's, and
    // Rive's with its Reset) 55; over the frame before it comes to 100 (no design under it).
    assert!(near(at("direct", "", 1), 55.0) && near(at("direct", r#""stack": "design","#, 9), 55.0));
    assert!(near(at("direct", r#""stack": "frame","#, 2), 77.5) && near(at("direct", r#""stack": "frame","#, 60), 100.0));
    // Over the frame before, a value nears where it goes only as far as floats allow, and
    // these (found by the code review) went back and forth between two of them for ever:
    // the scene settles all the same.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 10, "children": [
          { "type": "Node", "name": "s" },
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "mix", "valueType": "number", "value": 0.32124582 } ] },
          { "type": "Animation", "name": "left", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": -105.10199 } ] } ] },
          { "type": "Animation", "name": "right", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 75.845963 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "m" } ] },
            { "type": "State", "name": "m", "kind": "blend", "input": "mix", "stack": "frame", "children": [
              { "type": "BlendAnimation", "animation": "left", "value": 0 }, { "type": "BlendAnimation", "animation": "right", "value": 1 } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let busy = (0..100).filter(|_| inst.advance(1.0 / 60.0)).count();
    assert!(busy < 100 && !inst.advance(1.0 / 60.0) && (x_of(&inst, "s") + 30.764).abs() < 1e-3, "{busy} frames, x {}", x_of(&inst, "s"));
    // At a small weight a value goes slowly, and goes as far as f32 goes (at 1000 a float
    // step is 6e-5, and 0.001 of what is left rounds away below 0.1 short, in Rive's as in
    // Zuri's): a small step is no back and forth (a snap by the step alone froze it at 999.05).
    let slow = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "s" },
          { "type": "Animation", "name": "right", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 1000 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "d" } ] },
            { "type": "State", "name": "d", "kind": "direct", "stack": "frame", "children": [ { "type": "BlendAnimation", "animation": "right", "value": 0.001 } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&slow);
    for _ in 0..20000 {
        inst.advance(1.0 / 60.0);
    }
    assert!(x_of(&inst, "s") > 999.8, "{}", x_of(&inst, "s"));
    // Two animations that key the same property go all the way too (each is listed once).
    let twice = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "s" },
          { "type": "Animation", "name": "a", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 1000 } ] } ] },
          { "type": "Animation", "name": "b", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 1000 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "d" } ] },
            { "type": "State", "name": "d", "kind": "direct", "stack": "frame", "children": [
              { "type": "BlendAnimation", "animation": "a", "value": 0.0005 }, { "type": "BlendAnimation", "animation": "b", "value": 0.0005 } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&twice);
    for _ in 0..20000 {
        inst.advance(1.0 / 60.0);
    }
    assert!(x_of(&inst, "s") > 999.8, "{}", x_of(&inst, "s"));
    // A state left and come back to starts afresh: x goes to 100 again, not held where the
    // other state put it (the code review: what was kept from the first visit held it at 0).
    let back = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Node", "name": "s" },
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "go", "valueType": "trigger" } ] },
          { "type": "Animation", "name": "far", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 100 } ] } ] },
          { "type": "Animation", "name": "home", "duration": 1, "children": [ { "type": "Track", "target": "s", "property": "x", "children": [ { "type": "Key", "value": 0 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "d" } ] },
            { "type": "State", "name": "d", "kind": "direct", "stack": "frame", "children": [
              { "type": "BlendAnimation", "animation": "far", "value": 1 },
              { "type": "Transition", "to": "h", "children": [ { "type": "Condition", "input": "go" } ] } ] },
            { "type": "State", "name": "h", "animation": "home", "children": [
              { "type": "Transition", "to": "d", "children": [ { "type": "Condition", "input": "go" } ] } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&back);
    for _ in 0..3 {
        inst.advance(1.0 / 60.0);
    }
    assert_eq!(x_of(&inst, "s"), 100.0);
    inst.fire("go");
    inst.advance(1.0 / 60.0);
    assert_eq!(x_of(&inst, "s"), 0.0, "home");
    inst.fire("go");
    for _ in 0..3 {
        inst.advance(1.0 / 60.0);
    }
    assert_eq!(x_of(&inst, "s"), 100.0, "back again");
    // A color comes to rest of itself: its channels are whole numbers.
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "Shape", "name": "s", "children": [ { "type": "Rectangle", "width": 4, "height": 4 }, { "type": "Fill", "name": "paint", "color": "#000000" } ] },
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "mix", "valueType": "number", "value": 0.37 } ] },
          { "type": "Animation", "name": "left", "duration": 1, "children": [ { "type": "Track", "target": "paint", "property": "color", "children": [ { "type": "Key", "value": "#13579b" } ] } ] },
          { "type": "Animation", "name": "right", "duration": 1, "children": [ { "type": "Track", "target": "paint", "property": "color", "children": [ { "type": "Key", "value": "#fdb975" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "m" } ] },
            { "type": "State", "name": "m", "kind": "blend", "input": "mix", "stack": "frame", "children": [
              { "type": "BlendAnimation", "animation": "left", "value": 0 }, { "type": "BlendAnimation", "animation": "right", "value": 1 } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!((0..200).filter(|_| inst.advance(1.0 / 60.0)).count() < 200 && !inst.advance(1.0 / 60.0), "the color settles");
}

#[cfg(scripts)]
#[test]
fn a_host_says_which_scripts_run() {
    use ed25519_compact::{KeyPair, Seed};
    use zuri_core::file::{SCRIPTS_OFF, SCRIPTS_SIGNED, SCRIPTS_SOURCE};
    // A converter that doubles `n` (3) into `dot`'s x, signed (or not) with a key.
    let code = "return function(context) return { convert = function(self, n) return n * 2 end } end";
    let (ours, theirs) = (KeyPair::from_seed(Seed::new([7; 32])), KeyPair::from_seed(Seed::new([9; 32])));
    let scene = |signature: Option<Vec<u8>>, code: &str| {
        let signature = signature.map_or(String::new(), |s| format!(r#", "signature": "{}""#, json::base64_encode(&s)));
        load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "double", "code": {}{signature} }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
              {{ "type": "Node", "name": "dot", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "double" }} ] }} ] }}"#,
            serde_json::to_string(code).unwrap()
        ))
    };
    let sign = |key: &KeyPair, code: &str| Some(key.sk.sign(zuri_core::script::signed("double", code), None).to_vec());
    // Where it runs: x, and what was said.
    let run = |file: &Arc<File>, scripts: u32, trusted: &[&KeyPair]| {
        assert!(file.set_scripts(scripts));
        for key in trusted {
            file.trust_script_key(*key.pk);
        }
        let mut inst = play(file);
        (x_of(&inst, "dot"), inst.script_errors())
    };
    // From source (the default): it runs, signed or not.
    assert_eq!(run(&scene(None, code), SCRIPTS_SOURCE, &[]), (6.0, vec![]));
    // Off: none runs, the value goes on, and that is said once.
    let (x, said) = run(&scene(sign(&ours, code), code), SCRIPTS_OFF, &[&ours]);
    assert!(x == 3.0 && said == ["double: scripts are off (the host's choice)"], "{x} {said:?}");
    // Signed only: one signed by a key the host trusts runs; one not signed, one signed by
    // another key, and one whose code was changed after it was signed do not.
    assert_eq!(run(&scene(sign(&ours, code), code), SCRIPTS_SIGNED, &[&ours]), (6.0, vec![]));
    let refused = |file: &Arc<File>, why: &str| {
        let (x, said) = run(file, SCRIPTS_SIGNED, &[&ours]);
        assert!(x == 3.0 && said == [format!("double: {why}")], "{x} {said:?}");
    };
    refused(&scene(None, code), "not signed, and the host runs only signed scripts");
    refused(&scene(sign(&theirs, code), code), "not signed by a key the host trusts");
    let changed = code.replace("n * 2", "n * 3");
    refused(&scene(sign(&ours, code), &changed), "not signed by a key the host trusts");
    // A choice the runtime does not have is refused.
    assert!(!scene(None, code).set_scripts(3));
    // No other split of the same bytes into a name and a source is signed with it.
    assert_ne!(zuri_core::script::signed("x", "y\0z"), zuri_core::script::signed("x\0y", "z"));
}

#[cfg(scripts)]
#[test]
fn a_host_sets_how_long_and_how_much_scripts_may_take() {
    use std::time::{Duration, Instant};
    // `n` (3) into `a`'s and `b`'s x through `slow`, which loops `k` times, then doubles.
    let scene = |k: u32, memory: &str| {
        load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "slow", "code": "return function(context) return {{ convert = function(self, n) local t = 0 for i = 1, {k} do t += i end {memory} return n * 2 end }} end" }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
              {{ "type": "Node", "name": "a", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "slow" }} ] }},
              {{ "type": "Node", "name": "b", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "slow" }} ] }} ] }}"#
        ))
    };
    // The host's time limit for a call: 20 ms, not 200, then turned off.
    let file = scene(u32::MAX, "");
    assert!(file.set_script_limits(20, 0, 64));
    let at = Instant::now();
    let mut inst = play(&file);
    assert!(at.elapsed() < Duration::from_millis(500), "{:?}", at.elapsed());
    let said = inst.script_errors();
    assert!(!said.is_empty() && said.iter().all(|e| e.contains("time limit")), "{said:?}");
    // A frame's time for scripts (1 ms; a call may take 10 s, so a slow build is no matter: in
    // the sandbox, unoptimized, on CI's Mac, 2 s was too near, 2026-12-03):
    // the first call spends it, the second Bind waits for the next frame (as it was), and
    // the frame says there is more to come.
    let file = scene(300_000, "");
    assert!(file.set_script_limits(10_000, 1, 64));
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    assert!(inst.advance(0.0));
    assert_eq!((x_of(&inst, "a"), x_of(&inst, "b")), (6.0, 0.0), "one this frame");
    inst.advance(0.0);
    assert_eq!((x_of(&inst, "a"), x_of(&inst, "b")), (6.0, 6.0), "the other the next");
    // And none is starved: with `n` changed every frame, the first Bind would spend each
    // frame, yet the second, which waited, goes in the next one.
    for n in 4..8 {
        inst.set_number("n", n as f32);
        inst.advance(0.0);
        let (a, b) = (x_of(&inst, "a"), x_of(&inst, "b"));
        assert!(a == 2.0 * n as f32 && (b == 2.0 * n as f32 || b == 2.0 * (n - 1) as f32), "frame {n}: {a} {b}");
    }
    // The memory of all a file's instances: each holds 0.8 MB for each of its two Binds,
    // 1.6 MB in all, and its VM about half a megabyte of its own (Luau's libraries and the
    // runtime's), in a budget of 3 MB: the first instance's fit, the second's do not. (A call
    // may take 10 s in these, which are of memory: 200 ms was past on CI's Mac, 2026-12-09.)
    let file = scene(0, "self.kept = self.kept or string.rep('x', 800000)");
    assert!(file.set_script_limits(10_000, 0, 3));
    let (mut first, mut second) = (play(&file), play(&file));
    let said = first.script_errors();
    assert!(said.is_empty() && x_of(&first, "b") == 6.0, "{said:?}");
    let said = second.script_errors();
    assert!(said.iter().any(|e| e.contains("memory")), "{said:?}");
    // What a dropped instance held is the others' again.
    drop((first, second));
    let mut third = play(&file);
    let said = third.script_errors();
    assert!(said.is_empty() && x_of(&third, "b") == 6.0, "{said:?}");
    // What a script made and let go is not counted as held: two instances that each make
    // 1.5 MB of garbage (over a VM's own 0.45 MB or so) both run in 4 MB.
    let file = scene(0, "local t = string.rep('x', 1500000)");
    assert!(file.set_script_limits(10_000, 0, 4));
    let (mut first, mut second) = (play(&file), play(&file));
    let said: Vec<_> = first.script_errors().into_iter().chain(second.script_errors()).collect();
    assert!(said.is_empty() && x_of(&second, "b") == 6.0, "{said:?}");
    // A budget of 4 GB or more is no less than one under it (the sandbox's guest is 32-bit),
    // in a file with no other instance to take from it.
    let file = scene(0, "local t = string.rep('x', 1500000)");
    assert!(file.set_script_limits(10_000, 0, 4096));
    let mut roomy = play(&file);
    let said = roomy.script_errors();
    assert!(said.is_empty() && x_of(&roomy, "b") == 6.0, "{said:?}");
    // A call limit or a memory of 0 is none.
    assert!(!file.set_script_limits(0, 0, 64) && !file.set_script_limits(200, 0, 0));
}

/// How many turns of a loop take a script over a millisecond: far fewer in the sandbox, where the
/// 300,000 took a third of a second, and past a call's limit on a busy machine.
#[cfg(scripts)]
const OVER_A_MS: u32 = if cfg!(feature = "scripting-isolated") { 30_000 } else { 300_000 };

/// A list's copies, each with a script, share one VM: what each keeps is its own, it is let go
/// with them, and a frame's time for scripts is all of theirs.
#[cfg(scripts)]
#[test]
fn a_list_of_scripted_copies_shares_a_vm() {
    let scene = |body: &str| {
        load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "s", "code": "return function(context) return {{ convert = function(self, n) {body} return n * 2 end }} end" }},
            {{ "type": "Artboard", "name": "Row", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
              {{ "type": "Node", "name": "a", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "s" }} ] }} ] }},
            {{ "type": "Artboard", "name": "Main", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "rows", "valueType": "number", "value": 0 }} ] }},
              {{ "type": "NestedArtboard", "artboard": "Row", "children": [ {{ "type": "Bind", "source": "rows", "property": "count" }} ] }} ] }}"#
        ))
    };
    let rows = |inst: &mut Instance, n: f32| {
        inst.set_number("rows", n);
        inst.advance(0.0);
        inst.advance(0.0);
        inst.script_errors()
    };
    // Each keeps 10 KB and a global, and says that global and how much is held in all.
    let file = scene("hits = (hits or 0) + 1 self.kept = buffer.create(10000) print(hits, collectgarbage('count'))");
    let mut inst = Instance::new(&file, 1).unwrap();
    inst.autoplay();
    let held = |said: Vec<String>| -> f64 {
        let (hits, held) = said.last().and_then(|said| said.strip_prefix("print: ")?.split_once('\t')).unwrap_or_else(|| panic!("{said:?}"));
        assert_eq!(hits, "1", "a global is its own");
        held.parse().unwrap()
    };
    let one = held(rows(&mut inst, 1.0));
    rows(&mut inst, 200.0);
    let many = held(rows(&mut inst, 201.0));
    // (Not half a megabyte for each, and not a VM where there is only the last one's.)
    assert!((2_000.0..5_000.0).contains(&(many - one)), "{one} KB with one, {many} KB with 201");
    rows(&mut inst, 1.0);
    let few = held(rows(&mut inst, 2.0));
    assert!(few - one < 200.0, "{one} KB with one, {few} KB with two again");
    // Three that each take all of a frame's time: one a frame, not three.
    let file = scene(&format!("local t = 0 for i = 1, {OVER_A_MS} do t += i end print('ran')"));
    assert!(file.set_script_limits(10_000, 1, 64));
    let mut inst = Instance::new(&file, 1).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    inst.script_errors();
    inst.set_number("rows", 3.0);
    inst.advance(0.0);
    assert_eq!(inst.script_errors().len(), 1);
    inst.advance(0.0);
    assert_eq!(inst.script_errors().len(), 2, "the two that waited go the next frame");
    // What each may hold does not depend on what the others do: 12 MB as it is made, and then 12
    // more; nor on those that left, in another instance of the file neither (56 MB for them all).
    let file = scene("return n end, kept = buffer.create(12000000), other = function()");
    assert!(file.set_script_limits(10_000, 0, 56));
    let (mut inst, mut other) = (Instance::new(&file, 1).unwrap(), Instance::new(&file, 1).unwrap());
    inst.autoplay();
    other.autoplay();
    for n in [1.0, 2.0, 3.0, 4.0, 3.0] {
        assert_eq!(rows(&mut inst, n), Vec::<String>::new(), "{n} rows");
    }
    assert_eq!(rows(&mut other, 1.0), Vec::<String>::new());
    // (Of many, what the ones that left held goes once there is no room for it.)
    let file = scene("return n end, kept = buffer.create(3000000), other = function()");
    assert!(file.set_script_limits(10_000, 0, 56));
    let mut inst = Instance::new(&file, 1).unwrap();
    inst.autoplay();
    for n in [19.0, 17.0, 19.0] {
        assert_eq!(rows(&mut inst, n), Vec::<String>::new(), "{n} rows");
    }
    // Many that print do not keep a word of another's from being heard.
    let file = scene("print('row')");
    let mut inst = Instance::new(&file, 1).unwrap();
    inst.autoplay();
    assert_eq!(rows(&mut inst, 100.0).len(), 100);
    // (And what a host never reads does not gather for each copy there ever was.)
    for frame in 0..60 {
        inst.set_number("rows", if frame % 2 == 0 { 50.0 } else { 0.0 });
        inst.advance(0.0);
    }
    assert_eq!(inst.script_errors().len(), 1024);
}

#[test]
fn the_pointer_goes_by_the_order_draw_rules_draw_in() {
    // `a` (opaque, in a group) and `b` overlap from 40 to 60; `b`, later, is on top unless the
    // group's `drawAt` (1) draws `a` over it. A press there is `b`'s only where `b` is on top.
    let scene = |at: u32| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "Node", "name": "group", "drawAt": {at}, "children": [ {{ "type": "DrawTarget", "target": "b" }},
                {{ "type": "Shape", "name": "a", "opaque": true, "x": 30, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }},
              {{ "type": "Shape", "name": "b", "x": 70, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#0000ff" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "event": "down", "target": "b", "input": "n", "action": "add", "value": 1 }} ] }} ] }}"##
        ))
    };
    let presses = |at: u32| {
        let mut inst = play(&scene(at));
        drop(pixels(&mut inst));
        inst.pointer(Pointer::Move, 50.0, 20.0);
        inst.pointer(Pointer::Down, 50.0, 20.0);
        inst.advance(0.0);
        inst.number("n").unwrap()
    };
    assert_eq!([presses(0), presses(1)], [1.0, 0.0]);
}

#[test]
fn draw_targets_draw_a_group_over_or_under_another_object() {
    // `a` (red, in a group that fades and clips it) and `b` (blue) overlap from 40 to 60;
    // `b`, later in the document, is on top unless the group's `drawAt` says otherwise.
    let scene = |group: &str, more: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Shape", "name": "window", "x": 50, "y": 20, "children": [ {{ "type": "Rectangle", "width": 100, "height": 20 }} ] }},
              {{ "type": "Node", "name": "group" {group}, "children": [
                {{ "type": "Clip", "source": "window" }},
                {{ "type": "DrawTarget", "target": "b" }}, {{ "type": "DrawTarget", "target": "b", "place": "under" }},
                {{ "type": "Shape", "name": "a", "x": 30, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} {more} ] }},
              {{ "type": "Shape", "name": "b", "x": 70, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#0000ff" }} ] }} ] }}"##
        ))
    };
    let at = |file: &Arc<File>, x: u32, y: u32| pixels(&mut play(file))(x, y);
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    // In place, under `b`; over it by the first DrawTarget; under it again by the second.
    assert_eq!([0, 1, 2].map(|at_| at(&scene(&format!(r#", "drawAt": {at_}"#), ""), 50, 20)), [BLUE, RED, BLUE]);
    // Moved, `a` keeps its group's clip (to the window, 10 to 30 down) and fading.
    let over = scene(r#", "drawAt": 1"#, "");
    assert_eq!((at(&over, 50, 5), at(&over, 50, 20), at(&over, 20, 5)), (BLUE, RED, CLEAR), "cut by the window where it is drawn over b");
    let faded = at(&scene(r#", "drawAt": 1, "opacity": 0.5"#, ""), 50, 20);
    assert!(faded[0].abs_diff(128) <= 1 && faded[2].abs_diff(127) <= 1, "{faded:?}");
    // A smaller one in the group with DrawTargets of its own says for what is in it: here
    // in its place (0), so its green square stays under `b` while `a` goes over.
    let inner = r##", { "type": "Node", "children": [ { "type": "DrawTarget", "target": "a" },
      { "type": "Shape", "x": 65, "y": 20, "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#00ff00" } ] } ]  }"##;
    let shadowed = scene(r#", "drawAt": 1"#, inner);
    assert_eq!((at(&shadowed, 65, 20), at(&shadowed, 45, 20)), (BLUE, RED));
    // Later in the document (on top in its place), moved under `b`: under, and not also on
    // top. A rule whose target is in what it moves is not kept: `a` stays in its place.
    let later = |rule: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Shape", "name": "b", "x": 70, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#0000ff" }} ] }},
              {{ "type": "Node", "drawAt": 1, "children": [ {rule},
                {{ "type": "Shape", "name": "a", "x": 30, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }} ] }}"##
        ))
    };
    assert_eq!(at(&later(r#"{ "type": "DrawTarget", "target": "b", "place": "under" }"#), 50, 20), BLUE);
    assert_eq!(at(&later(r#"{ "type": "DrawTarget", "target": "a", "place": "under" }"#), 50, 20), RED);
    // What is drawn over a thing that is itself moved goes with it: `c` over `a`, which is
    // under `b`, is under `b` too (not where `a` would have been, over it).
    for place in ["over", "under"] {
        let chained = load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Shape", "name": "b", "x": 70, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#0000ff" }} ] }},
              {{ "type": "Node", "drawAt": 1, "children": [ {{ "type": "DrawTarget", "target": "b", "place": "under" }},
                {{ "type": "Shape", "name": "a", "x": 30, "y": 20, "children": [ {{ "type": "Rectangle", "width": 60, "height": 40 }}, {{ "type": "Fill", "color": "#ff0000" }} ] }} ] }},
              {{ "type": "Node", "drawAt": 1, "children": [ {{ "type": "DrawTarget", "target": "a", "place": "{place}" }},
                {{ "type": "Shape", "name": "c", "x": 55, "y": 20, "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }}, {{ "type": "Fill", "color": "#00ff00" }} ] }} ] }} ] }}"##
        ));
        assert_eq!((at(&chained, 55, 20), at(&chained, 30, 20)), (BLUE, RED), "{place}");
    }
    // Three shapes, 60 across, `p` at 30 (red), `q` at 70 (blue) and `s` at 50 (green, a
    // small one), each in a group of its own, `{x}` saying what each group is.
    let three = |p: &str, q: &str, s: &str| {
        let shape = |name: &str, x: u32, w: u32, color: &str| {
            format!(
                r##"{{ "type": "Shape", "name": "{name}", "x": {x}, "y": 20, "children": [ {{ "type": "Rectangle", "width": {w}, "height": 40 }}, {{ "type": "Fill", "color": "{color}" }} ] }}"##
            )
        };
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [ {{ "type": "Node", "name": "P" {p} {} ] }}, {{ "type": "Node", "name": "Q" {q} {} ] }}, {{ "type": "Node", "name": "S" {s} {} ] }} ] }}"##,
            shape("p", 30, 60, "#ff0000"),
            shape("q", 70, 60, "#0000ff"),
            shape("s", 50, 10, "#00ff00")
        ))
    };
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let none = r#", "children": ["#;
    assert_eq!((at(&three(none, none, none), 50, 20), at(&three(none, none, none), 42, 20)), (GREEN, BLUE));
    // What a `solo` does not show is not drawn, moved or not: `S` in a group that shows
    // `P` only (its first) is drawn nowhere, though its rule draws it over `q`.
    let solo = load(
        r##"{ "type": "Artboard", "width": 100, "height": 40, "children": [
          { "type": "Shape", "name": "q", "x": 70, "y": 20, "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#0000ff" } ] },
          { "type": "Node", "solo": 1, "children": [ { "type": "Node" },
            { "type": "Node", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "q" },
              { "type": "Shape", "x": 50, "y": 20, "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] } ] }"##,
    );
    assert_eq!(at(&solo, 50, 20), BLUE);
    // A target faded to nothing still has what is moved by it drawn there: `P` under `q`,
    // whose group is faded away, is drawn (where `q` would have been over it, `s` over).
    let faded = three(r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "q", "place": "under" },"#, r#", "opacity": 0, "children": ["#, none);
    assert_eq!((at(&faded, 42, 20), at(&faded, 50, 20)), (RED, GREEN));
    // Over a group that is moved is over all that is in it: `S` over `P`, which is moved
    // over `q` (so drawn after `S` in its place): `s` on top.
    let over_moved = three(
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "q" },"#,
        none,
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "P" },"#,
    );
    assert_eq!((at(&over_moved, 50, 20), at(&over_moved, 42, 20)), (GREEN, RED));
    // Two rules that move each other's targets are both drawn (each by the other's place).
    let both = three(
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "q" },"#,
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "p" },"#,
        none,
    );
    assert_eq!((at(&both, 20, 20), at(&both, 80, 20)), (RED, BLUE));
    // A rule whose target another moves follows it there: `P` over `S`, which is moved under
    // `q`, is under `q` too (by the document's order, `P` would be put by `S` before `S` goes).
    let follows = three(
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "S" },"#,
        none,
        r#", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "q", "place": "under" },"#,
    );
    assert_eq!((at(&follows, 50, 20), at(&follows, 20, 20)), (BLUE, RED));
    // What a rule moves under the Shape it is in is drawn before that Shape, which is then
    // drawn over it (with what it holds already under its clips).
    let inside = load(
        r##"{ "type": "Artboard", "width": 100, "height": 40, "children": [
          { "type": "Shape", "name": "s", "x": 50, "y": 20, "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#ff0000" },
            { "type": "Shape", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "s", "place": "under" },
              { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#00ff00" } ] } ] } ] }"##,
    );
    assert_eq!(at(&inside, 50, 20), RED);
    // A Layout that scrolls drawn after what is in it (moved under it) is not cut by its own
    // scroll clip: its stroke, half outside its box (at 20), shows there.
    let stroked = load(
        r##"{ "type": "Artboard", "width": 100, "height": 40, "children": [
          { "type": "Layout", "name": "list", "x": 20, "y": 5, "width": 50, "height": 30, "scroll": true, "children": [ { "type": "Stroke", "color": "#ff0000", "thickness": 10 },
            { "type": "Node", "drawAt": 1, "children": [ { "type": "DrawTarget", "target": "list", "place": "under" } ] } ] } ] }"##,
    );
    assert_eq!(at(&stroked, 17, 20), RED);
    // Keyed, it switches: in place at first, over `b` from half a second.
    let keyed = load(
        r##"{ "type": "Artboard", "width": 100, "height": 40, "children": [
          { "type": "Node", "name": "group", "children": [ { "type": "DrawTarget", "target": "b" },
            { "type": "Shape", "name": "a", "x": 30, "y": 20, "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#ff0000" } ] } ] },
          { "type": "Shape", "name": "b", "x": 70, "y": 20, "children": [ { "type": "Rectangle", "width": 60, "height": 40 }, { "type": "Fill", "color": "#0000ff" } ] },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [ { "type": "Track", "target": "group", "property": "drawAt", "children": [
            { "type": "Key", "frame": 0, "value": 0, "interp": "hold" }, { "type": "Key", "frame": 5, "value": 1 } ] } ] } ] }"##,
    );
    let mut inst = play(&keyed);
    assert_eq!(pixels(&mut inst)(50, 20), BLUE);
    inst.advance(0.6);
    assert_eq!(pixels(&mut inst)(50, 20), RED);
}

#[test]
fn layouts_keep_their_margins_and_absolute_ones_stand_where_they_say() {
    // A row 100 across and 40 down, things in the middle down: `a` (red, 20 by 20) with 10
    // of margin on its left, `b` (blue) with 5 all round; and `c` (green, 10 by 10), absolute,
    // standing as `place` says.
    let scene = |place: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 40, "children": [
              {{ "type": "Layout", "width": 100, "height": 40, "alignItems": "center", "justify": "center", "children": [
                {{ "type": "Layout", "width": 20, "height": 20, "marginLeft": 10, "children": [ {{ "type": "Fill", "color": "#ff0000" }} ] }},
                {{ "type": "Layout", "width": 20, "height": 20, "margin": 5, "children": [ {{ "type": "Fill", "color": "#0000ff" }} ] }},
                {{ "type": "Layout", "width": 10, "height": 10, "absolute": true {place}, "children": [ {{ "type": "Fill", "color": "#00ff00" }} ] }} ] }} ] }}"##
        ))
    };
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    // In the flow: 10 + 20 + 5 + 20 + 5 = 60 of room taken, 20 to spare each side: `a` from
    // 30 to 50, `b` from 55 to 75; and in the middle down, 10 to 30.
    let at = pixels(&mut play(&scene("")));
    assert_eq!((at(25, 20), at(35, 20), at(52, 20), at(60, 20), at(60, 8)), (CLEAR, RED, CLEAR, BLUE, CLEAR));
    // `c`, absolute: from the corner (0, 0), as it always has; against the end each way,
    // 5 in by its margin; where the flow puts it (in the middle: 45 to 55 across).
    assert_eq!(at(5, 5), GREEN);
    let at = pixels(&mut play(&scene(r#", "placeX": "end", "placeY": "end", "marginRight": 5"#)));
    assert_eq!((at(90, 35), at(97, 35), at(5, 5)), (GREEN, CLEAR, CLEAR));
    let at = pixels(&mut play(&scene(r#", "placeX": "flow", "placeY": "flow""#)));
    assert_eq!((at(50, 20), at(43, 20)), (GREEN, RED));
    // (`x` moves it from where it stands.)
    let at = pixels(&mut play(&scene(r#", "placeX": "end", "x": -20"#)));
    assert_eq!((at(75, 5), at(95, 5)), (GREEN, CLEAR));
    // One as large as what it holds holds the margins too: 20 and 5 each side is 30. One
    // stretched across is the room less its margins: 5 to 35 down. And by its flow, across a
    // row is by `justify` (here at the end) and down by `alignItems` (here at the start).
    let at = pixels(&mut play(&load(
        r##"{ "type": "Artboard", "width": 100, "height": 40, "children": [
          { "type": "Layout", "children": [ { "type": "Fill", "color": "#0000ff" },
            { "type": "Layout", "width": 20, "height": 20, "margin": 5 } ] },
          { "type": "Layout", "x": 50, "width": 50, "height": 40, "alignItems": "stretch", "justify": "end", "children": [
            { "type": "Layout", "width": 10, "marginTop": 5, "marginBottom": 5, "children": [ { "type": "Fill", "color": "#ff0000" } ] },
            { "type": "Layout", "width": 5, "height": 5, "absolute": true, "placeX": "flow", "placeY": "flow", "children": [ { "type": "Fill", "color": "#00ff00" } ] } ] } ] }"##,
    )));
    assert_eq!((at(28, 15), at(32, 15)), (BLUE, CLEAR));
    assert_eq!((at(95, 20), at(91, 2), at(91, 37)), (RED, CLEAR, CLEAR));
    assert_eq!((at(97, 2), at(52, 2)), (GREEN, CLEAR));
}

#[test]
fn a_layouts_keyed_width_lays_it_out_again() {
    // A row from the corner: `a` (red) keyed from 20 across to 50, then `b` (blue), 20, and
    // `c` (green), absolute, keyed from 0 to 5 across and faded to nothing at the end.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 20, "children": [
          { "type": "Layout", "width": 100, "height": 20, "children": [
            { "type": "Layout", "name": "a", "width": 20, "height": 20, "children": [ { "type": "Fill", "color": "#ff0000" } ] },
            { "type": "Layout", "width": 20, "height": 20, "children": [ { "type": "Fill", "color": "#0000ff" } ] },
            { "type": "Layout", "name": "c", "width": 10, "height": 10, "absolute": true, "children": [ { "type": "Fill", "color": "#00ff00" } ] } ] },
          { "type": "Animation", "name": "grow", "fps": 60, "duration": 60, "children": [
            { "type": "Track", "target": "a", "property": "width", "children": [ { "type": "Key", "frame": 0, "value": 20 }, { "type": "Key", "frame": 60, "value": 50 } ] },
            { "type": "Track", "target": "c", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 60, "value": 5 } ] },
            { "type": "Track", "target": "c", "property": "opacity", "children": [ { "type": "Key", "frame": 0, "value": 1 }, { "type": "Key", "frame": 60, "value": 0 } ] } ] } ] }"##,
    );
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    assert_eq!((at(2, 15), at(30, 10), at(2, 2)), (RED, BLUE, GREEN));
    inst.advance(1.0);
    let at = pixels(&mut inst);
    assert_eq!((at(45, 10), at(60, 10), at(75, 10), at(7, 2)), (RED, BLUE, CLEAR, RED), "a is 50 across, b after it, c gone");
}

#[test]
fn layouts_that_shrink_take_back_what_their_line_is_too_long_by() {
    // A row 300 across: `a` 200 and `b` 100, which shrink, and `c` 100, which does not. 100 too
    // long, `a` and `b` take it back by their sizes: two thirds and a third.
    let scene = |shrink: &str, how: &str| {
        load(&format!(
            r##"{{ "type": "Artboard", "width": 300, "height": 10, "children": [
              {{ "type": "Layout", "width": 300, "height": 10{how}, "children": [
                {{ "type": "Layout", "name": "a", "width": 200, "height": 10{shrink} }},
                {{ "type": "Layout", "name": "b", "width": 100, "height": 10{shrink} }},
                {{ "type": "Layout", "name": "c", "width": 100, "height": 10 }} ] }} ] }}"##
        ))
    };
    // (In the middle as at the start: it fits now, with nothing to spare.)
    for how in ["", r#", "justify": "center""#] {
        let mut inst = play(&scene(r#", "shrink": 1"#, how));
        inst.advance(0.0);
        let (a, b, c) = (x_of(&inst, "a"), x_of(&inst, "b"), x_of(&inst, "c"));
        assert!(a.abs() < 0.05 && (b - 133.33).abs() < 0.05 && (c - 200.0).abs() < 0.05, "{how}: {a} {b} {c}");
    }
    // Without it, or in a Layout that scrolls, the line runs on past its end.
    for (shrink, how) in [("", ""), (r#", "shrink": 1"#, r#", "scroll": true"#)] {
        let mut inst = play(&scene(shrink, how));
        inst.advance(0.0);
        assert_eq!((x_of(&inst, "b"), x_of(&inst, "c")), (200.0, 300.0), "{how}");
    }
    // As Rive's Yoga, in two passes: one that its share would take below its least (`a`, 180),
    // or its own padding (`b`, 80), is held there, and the other takes back the rest.
    let row = |how: &str, a: &str, b: &str| {
        let mut inst = play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 300, "height": 10, "children": [
              {{ "type": "Layout", "width": 300, "height": 10{how}, "children": [
                {{ "type": "Layout", "name": "a", "height": 10{a} }}, {{ "type": "Layout", "name": "b", "height": 10{b} }},
                {{ "type": "Layout", "name": "c", "width": 100, "height": 10 }} ] }} ] }}"##
        )));
        inst.advance(0.0);
        (x_of(&inst, "b"), x_of(&inst, "c"))
    };
    let (shrinks, wider) = (r#", "shrink": 1, "width": 100"#, r#", "shrink": 1, "width": 200"#);
    assert_eq!(row("", r#", "shrink": 1, "width": 200, "minWidth": 180"#, shrinks), (180.0, 200.0));
    assert_eq!(row("", wider, r#", "shrink": 1, "width": 100, "padding": 40"#), (120.0, 200.0));
    // And one that would grow past its most (`a`, 70) is held there, the other taking the rest
    // of the 100 to spare; held both, what is left is `justify`'s (here at the end).
    assert_eq!(row("", r#", "grow": 1, "width": 50, "maxWidth": 70"#, r#", "grow": 1, "width": 50"#), (70.0, 200.0));
    let held = r#", "grow": 1, "width": 50, "maxWidth": 60"#;
    assert_eq!(row(r#", "justify": "end""#, held, held), (140.0, 200.0));
}

#[test]
fn a_layout_snaps_to_its_childrens_own_boxes() {
    // A column that scrolls and snaps, of rows 20 down with 10 of margin above each: their
    // own boxes start at 10, 40, 70 of the way, their margins at 0, 30, 60. Taken 15 and let
    // go of, it comes to rest with a row's own box at its top (green there, not a margin).
    let row = r##"{ "type": "Layout", "width": 50, "height": 20, "marginTop": 10, "children": [ { "type": "Fill", "color": "#00ff00" } ] }"##;
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 80, "height": 120, "children": [
          {{ "type": "Layout", "width": 60, "height": 50, "flow": "column", "scroll": true, "snap": true, "children": [ {row}, {row}, {row}, {row} ] }} ] }}"##
    ));
    let mut inst = play(&file);
    drop(pixels(&mut inst));
    inst.pointer(Pointer::Down, 30.0, 40.0);
    inst.advance(0.0);
    for y in [32.0, 25.0] {
        inst.pointer(Pointer::Move, 30.0, y);
        inst.advance(0.1);
    }
    inst.pointer(Pointer::Up, 30.0, 25.0);
    for _ in 0..40 {
        if !inst.advance(1.0) {
            break;
        }
    }
    assert_eq!(pixels(&mut inst)(30, 1), [0, 255, 0, 255]);
}

#[test]
fn a_listener_hears_an_event_reported() {
    // `ping` is reported by a Cue of the nested artboard's animation, at its frame 5 (half
    // a second in), and by a Cue of the host's own at 1.5 s. The host hears the nested one
    // (`event`, its `target` the NestedArtboard): `got` goes up by 1, firing `seen`; and its
    // own (no target): `mine` goes to 1. One for an Event the nested artboard has and never
    // reports hears nothing, nor one of another copy of it that does not play (`frozen`).
    // (The events are taken from the tenth step on: before, what is not this step's is not
    // heard again.)
    let source = r##"{ "type": "Artboard", "name": "Host", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "got", "valueType": "number" },
            { "type": "Property", "name": "mine", "valueType": "number" }, { "type": "Property", "name": "never", "valueType": "number" },
            { "type": "Property", "name": "seen", "valueType": "trigger" }, { "type": "Property", "name": "each", "valueType": "number" } ] },
          { "type": "Event", "name": "ping" }, { "type": "Event", "name": "relay" },
          { "type": "NestedArtboard", "name": "kid", "artboard": "Kid" },
          { "type": "NestedArtboard", "name": "quiet", "artboard": "Quiet" },
          { "type": "NestedArtboard", "name": "frozen", "artboard": "Kid", "speed": 0 },
          { "type": "NestedArtboard", "name": "rows", "artboard": "Kid", "count": 3 },
          { "type": "Node", "name": "field", "children": [ { "type": "Focus" } ] },
          { "type": "Animation", "name": "own", "fps": 10, "duration": 20, "children": [ { "type": "Cue", "frame": 15, "emit": "ping" } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "on" } ] },
              { "type": "State", "name": "on", "animation": "own" } ] },
            { "type": "Listener", "event": "event", "target": "kid", "hears": "ping", "input": "got", "action": "add", "value": 1, "emit": "relay",
              "children": [ { "type": "Action", "input": "seen", "action": "fire" } ] },
            { "type": "Listener", "event": "event", "hears": "ping", "input": "mine", "action": "set", "value": 1 },
            { "type": "Listener", "event": "event", "target": "kid", "hears": "pong", "input": "never", "action": "set", "value": 1 },
            { "type": "Listener", "event": "event", "target": "frozen", "hears": "ping", "input": "never", "action": "set", "value": 1 },
            { "type": "Listener", "event": "event", "target": "rows", "hears": "ping", "input": "each", "action": "add", "value": 1, "focus": "next" } ] } ] },
        { "type": "Artboard", "name": "Kid", "width": 10, "height": 10, "children": [
          { "type": "Event", "name": "ping" }, { "type": "Event", "name": "pong" },
          { "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [ { "type": "Cue", "frame": 5, "emit": "ping" } ] } ] },
        { "type": "Artboard", "name": "Quiet", "width": 10, "height": 10, "children": [ { "type": "Animation", "name": "still", "duration": 10 } ] }"##;
    let file = load(source);
    let mut inst = play(&file);
    let (mut seen, mut relayed) = (Vec::new(), 0);
    for _ in 0..20 {
        inst.advance(0.1);
        seen.push((inst.number("got").unwrap(), inst.number("mine").unwrap(), inst.number("never").unwrap()));
        if seen.len() >= 10 {
            relayed += inst.take_events().iter().filter(|e| *e == "relay").count();
        }
    }
    // (It reports its own Event as it hears: once. One on a list hears each copy: three
    // times; and moves the focus on, as a Listener does.)
    assert_eq!((relayed, inst.number("each"), inst.focused()), (1, Some(3.0), Some("field")));
    // (Heard in the step it was reported in, as Rive's is.)
    assert_eq!((seen[3], seen[4], seen[13], seen[14]), ((0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0)), "{seen:?}");
    // (A pointer Listener may not target a NestedArtboard, nor an `event` one hear nothing, nor
    // an Event that what it targets has not (`quiet`'s), nor bring anything to the pointer.)
    let hears = "an `event` Listener needs 'hears'";
    for (from, to, why) in [
        (r#""event": "event", "target": "kid""#, r#""event": "down", "target": "kid""#, hears),
        (r#""hears": "pong", "#, "", hears),
        (r#""target": "kid", "hears": "pong""#, r#""target": "quiet", "hears": "ping""#, hears),
        (r#""hears": "pong", "#, r#""hears": "pong", "alignTarget": "field", "#, "'alignTarget' is for a Listener of a pointer event"),
    ] {
        let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {source} ] }}"#).replacen(from, to, 1), &|_| unreachable!()).unwrap();
        let error = File::load(&format::write(&objects, 0).unwrap()).err();
        assert!(error.as_ref().is_some_and(|e| e.0.contains(why)), "{from}: {error:?}");
    }
}

#[test]
fn a_keyed_number_property_mixes_as_it_fades_and_blends() {
    // `speed` keyed to 240 by `up`, faded into over a second when `go`: a straight line from
    // where it was as the fade began (Rive's, measured: futuristic's speedometer rises 9.6 a
    // second over its 25 s fade), not from what the frame before left. `shown` blends `none`
    // (0) and `full` (240) by `speed`: it follows it, as Rive's does. A bool keyed is whole
    // from half way.
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "speed", "valueType": "number", "value": 60 },
            { "type": "Property", "name": "shown", "valueType": "number" }, { "type": "Property", "name": "go", "valueType": "bool" },
            { "type": "Property", "name": "lit", "valueType": "bool" }, { "type": "Property", "name": "top", "valueType": "number", "value": 1 },
            { "type": "Property", "name": "spare", "valueType": "number" } ] },
          { "type": "Shape", "name": "dot" },
          { "type": "Animation", "name": "idle", "duration": 60 },
          { "type": "Animation", "name": "set", "duration": 60, "children": [
            { "type": "Track", "target": "top", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 7 } ] } ] },
          { "type": "Animation", "name": "unset", "duration": 60, "children": [
            { "type": "Track", "target": "spare", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 9 } ] } ] },
          { "type": "Animation", "name": "up", "duration": 60, "children": [
            { "type": "Track", "target": "speed", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 240 } ] },
            { "type": "Track", "target": "lit", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 1 } ] } ] },
          { "type": "Animation", "name": "none", "duration": 60, "children": [
            { "type": "Track", "target": "shown", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 0 } ] } ] },
          { "type": "Animation", "name": "full", "duration": 60, "children": [
            { "type": "Track", "target": "shown", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 240 } ] } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [
              { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "idle" } ] },
              { "type": "State", "name": "idle", "animation": "idle", "children": [
                { "type": "Transition", "to": "up", "blend": 1, "children": [ { "type": "Condition", "input": "go", "value": 1 } ] } ] },
              { "type": "State", "name": "up", "animation": "up" } ] },
            { "type": "Layer", "children": [
              { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "blend" } ] },
              { "type": "State", "name": "blend", "kind": "blend", "input": "speed", "children": [
                { "type": "BlendAnimation", "animation": "none", "value": 0 }, { "type": "BlendAnimation", "animation": "full", "value": 240 } ] } ] },
            { "type": "Layer", "children": [
              { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "calm" } ] },
              { "type": "State", "name": "calm", "animation": "idle", "children": [
                { "type": "Transition", "to": "d", "blend": 1, "children": [ { "type": "Condition", "input": "go", "value": 1 } ] } ] },
              { "type": "State", "name": "d", "kind": "direct", "children": [ { "type": "BlendAnimation", "animation": "set", "value": 0.5 }, { "type": "BlendAnimation", "animation": "unset", "value": 0 } ] } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.advance(0.1);
    assert_eq!((inst.number("speed"), inst.number("shown"), inst.number("top")), (Some(60.0), Some(60.0), Some(1.0)));
    inst.set_bool("go", true);
    let mut seen = Vec::new();
    for _ in 0..4 {
        inst.advance(0.25);
        let top = inst.number("top").unwrap();
        seen.push((inst.number("speed").unwrap().round(), inst.number("lit").unwrap(), inst.number("shown").unwrap().round(), (top * 100.0).round() / 100.0));
    }
    // (And `top`, keyed to 7 by a direct state at half its weight, faded into at once: from
    // where it was, 1, toward half way, 4; at the fade's end over what it left (3.25: 5.13),
    // then on toward 7 over the frames, as Rive's direct
    // state lays its animations over what is there. `spare`, keyed at no weight, is the
    // host's to set.)
    assert_eq!(seen, [(105.0, 0.0, 105.0, 1.75), (150.0, 1.0, 150.0, 2.5), (195.0, 1.0, 195.0, 3.25), (240.0, 1.0, 240.0, 5.13)]);
    inst.set_number("spare", 5.0);
    for _ in 0..30 {
        inst.advance(1.0 / 60.0);
    }
    assert!(inst.number("top").unwrap() > 6.99 && inst.number("spare") == Some(5.0), "{:?}", inst.number("top"));
    // A direct state in a nested artboard keys its number, bound back up (`toSource`):
    // the host has it, the change touched as it is laid. (And a key at full weight is
    // itself, not a float step off it: 93.85959 to 28.347477, which `from + (to - from)`
    // misses. Under Rive's Reset (`design`) at no weight it is put back to its design
    // value, which the host has too.)
    let source = r##"{ "type": "Artboard", "name": "Host", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "up", "valueType": "number" } ] },
          { "type": "NestedArtboard", "artboard": "Kid", "children": [ { "type": "Bind", "source": "up", "into": "level", "direction": "toSource" } ] } ] },
        { "type": "Artboard", "name": "Kid", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "level", "valueType": "number", "value": 93.85959 } ] },
          { "type": "Animation", "name": "set", "duration": 60, "children": [
            { "type": "Track", "target": "level", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 28.347477 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "d" } ] },
            { "type": "State", "name": "d", "kind": "direct", "stack": "STACK", "children": [ { "type": "BlendAnimation", "animation": "set", "value": WEIGHT } ] } ] } ] } ] }"##;
    let nested = |stack: &str, weight: &str, into: &str| load(&source.replace("STACK", stack).replace("WEIGHT", weight).replace("toSource", into));
    let mut inst = play(&nested("none", "1", "toSource"));
    inst.advance(0.1);
    inst.advance(0.1);
    assert_eq!(inst.number("up"), Some(28.347477));
    let mut inst = play(&nested("design", "0", "twoWay"));
    inst.advance(0.1);
    inst.set_number("up", 5.0);
    for _ in 0..3 {
        inst.advance(0.1);
    }
    assert_eq!(inst.number("up"), Some(93.85959));
    // (A plain state's key, the first frame it is laid: itself.)
    let plain = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "level", "valueType": "number", "value": 93.85959 } ] },
          { "type": "Animation", "name": "set", "duration": 60, "children": [
            { "type": "Track", "target": "level", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 28.347477 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "s" } ] },
            { "type": "State", "name": "s", "animation": "set" } ] } ] } ] }"##,
    );
    let inst = play(&plain);
    assert_eq!(inst.number("level"), Some(28.347477));
}

#[test]
fn an_animation_keys_a_view_model_property() {
    // `level` keyed from 0 to 100 over a second: a Bind gives it to `dot`'s x here (red, up
    // top), and to the nested artboard's `x` (its blue dot's, below); the host reads it.
    let file = load(
        r##"{ "type": "Artboard", "name": "Parent", "width": 120, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "level", "valueType": "number" } ] },
          { "type": "Shape", "name": "dot", "y": 5, "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#ff0000" },
            { "type": "Bind", "source": "level", "property": "x" } ] },
          { "type": "NestedArtboard", "artboard": "Child", "children": [ { "type": "Bind", "source": "level", "into": "x" } ] },
          { "type": "Animation", "name": "rise", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "level", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 100 } ] } ] } ] },
        { "type": "Artboard", "name": "Child", "width": 120, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "x", "valueType": "number" } ] },
          { "type": "Shape", "y": 15, "children": [ { "type": "Rectangle", "width": 10, "height": 10 }, { "type": "Fill", "color": "#0000ff" },
            { "type": "Bind", "source": "x", "property": "x" } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.advance(0.5);
    assert_eq!(inst.number("level"), Some(50.0));
    let at = pixels(&mut inst);
    assert_eq!((at(50, 5), at(50, 15), at(10, 5)), (RED, [0, 0, 255, 255], CLEAR));
    // And it settles once it is there.
    inst.advance(1.0);
    assert!(!inst.advance(0.1), "nothing changes after the animation's end");
    // A bool keyed straight from 0 to 1 is whole: 0, then 1 from half way.
    let lit = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "on", "valueType": "bool" } ] },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "on", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 1 } ] } ] } ] }"##,
    );
    let mut on = play(&lit);
    on.advance(0.3);
    let early = on.number("on");
    on.advance(0.4);
    assert_eq!((early, on.number("on")), (Some(0.0), Some(1.0)));
    // (Its `value` is the Property's where a Shape has its name too.)
    let shared = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "on", "valueType": "number" } ] },
          { "type": "Shape", "name": "on" },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "on", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": 7 } ] } ] } ] }"##,
    );
    assert_eq!(play(&shared).number("on"), Some(7.0));
    // (A Property is keyed by its `value` alone.)
    let colored = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [
      { "type": "ViewModel", "children": [ { "type": "Property", "name": "tint", "valueType": "color" } ] },
      { "type": "Animation", "children": [ { "type": "Track", "target": "tint", "property": "colorValue", "children": [ { "type": "Key", "colorValue": "#ff0000" } ] } ] } ] } ] }"##;
    let error = json::compile(colored, &|_| unreachable!()).expect_err("refused").to_string();
    assert!(error.contains("a Property is keyed by its `value`"), "{error}");
    // (A color's and a string's `value` is keyed: the color mixed as colors are, between keys
    // and in a fade from where it began; the string whole, from half way. A trigger's is not.)
    let keyed = load(
        r##"{ "type": "Artboard", "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "tint", "valueType": "color", "value": "#000000" },
            { "type": "Property", "name": "said", "valueType": "string", "value": "no" }, { "type": "Property", "name": "go", "valueType": "bool" } ] },
          { "type": "Animation", "name": "warm", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "tint", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": "#000000" }, { "type": "Key", "frame": 10, "value": "#ff0000" } ] },
            { "type": "Track", "target": "said", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": "no" }, { "type": "Key", "frame": 6, "value": "yes" } ] } ] },
          { "type": "Animation", "name": "cold", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "tint", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": "#0000ff" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "a", "animation": "warm", "children": [ { "type": "Transition", "to": "b", "blend": 1, "children": [ { "type": "Condition", "input": "go", "value": 1 } ] } ] },
            { "type": "State", "name": "b", "animation": "cold" } ] } ] } ] }"##,
    );
    let mut inst = play(&keyed);
    inst.advance(0.5);
    let red = |inst: &Instance| inst.color("tint").map(|tint| [(tint >> 16) & 0xff, tint & 0xff]);
    assert_eq!((red(&inst), inst.string("said")), (Some([128, 0]), Some("no")));
    inst.advance(0.2);
    assert_eq!((red(&inst), inst.string("said")), (Some([179, 0]), Some("yes")));
    // (Faded half way to `cold`, from where it began: `warm` at its end (255) and `cold`'s
    // blue, half of each.)
    inst.set_bool("go", true);
    inst.advance(0.5);
    assert_eq!(red(&inst), Some([128, 128]));
    // (Faded from a state that keys neither into one that keys both, in tenths of a second:
    // the color from where it began, half way at half way, not a little further each frame;
    // the string still its own before half way, the new one after.)
    let mut inst = play(&load(
        r##"{ "type": "Artboard", "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "tint", "valueType": "color", "value": "#000000" },
            { "type": "Property", "name": "said", "valueType": "string", "value": "no" }, { "type": "Property", "name": "go", "valueType": "bool" } ] },
          { "type": "Animation", "name": "cold", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "tint", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": "#0000ff" } ] },
            { "type": "Track", "target": "said", "property": "value", "children": [ { "type": "Key", "frame": 0, "value": "cold" } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "a", "children": [ { "type": "Transition", "to": "b", "blend": 1, "children": [ { "type": "Condition", "input": "go", "value": 1 } ] } ] },
            { "type": "State", "name": "b", "animation": "cold" } ] } ] } ] }"##,
    ));
    inst.set_bool("go", true);
    for _ in 0..3 {
        inst.advance(0.1);
    }
    assert_eq!(inst.string("said"), Some("no"));
    for _ in 0..2 {
        inst.advance(0.1);
    }
    assert_eq!((red(&inst), inst.string("said")), (Some([0, 128]), Some("cold")));
    // (Each key gives a value of the Property's kind: a color to a string, or a number to a
    // color, is refused; a string that begins with # is a `textValue`.)
    let typed = |kind: &str, key: &str| {
        let source = format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "it", "valueType": "{kind}" }} ] }},
          {{ "type": "Animation", "children": [ {{ "type": "Track", "target": "it", "property": "value", "children": [ {{ "type": "Key", {key} }} ] }} ] }} ] }} ] }}"##
        );
        json::compile(&source, &|_| unreachable!()).map(|_| ()).map_err(|e| e.to_string())
    };
    assert!(typed("string", r##""value": "#ff0000""##).is_err_and(|e| e.contains("gives a string")));
    assert!(typed("color", r#""value": 3"#).is_err_and(|e| e.contains("gives a color")));
    assert!(typed("number", r#""value": "hi""#).is_err_and(|e| e.contains("gives a number")));
    assert_eq!(
        [typed("string", r##""textValue": "#1""##), typed("color", r##""value": "#ff0000""##), typed("number", r#""frame": 0"#)],
        [Ok(()), Ok(()), Ok(())]
    );
    let trigger = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [
      { "type": "ViewModel", "children": [ { "type": "Property", "name": "fire", "valueType": "trigger" } ] },
      { "type": "Animation", "children": [ { "type": "Track", "target": "fire", "property": "value", "children": [ { "type": "Key", "value": 1 } ] } ] } ] } ] }"##;
    assert!(json::compile(trigger, &|_| unreachable!()).is_err());
}

#[test]
fn a_bind_into_a_nested_artboard_takes_back_what_it_writes() {
    // The nested `kid` keys its `on` to true and fires its `poke` at half a second; the host's
    // `lit` is bound into `on` both ways, its `poked` back from `poke`, its `level` down into
    // `level` only. `lamp` stands at `lit` times 10; `poked` takes the host's machine to `done`
    // (`dot` at 50).
    let file = load(
        r##"{ "type": "Artboard", "name": "Host", "width": 100, "height": 10, "children": [
          { "type": "ViewModel", "children": [
            { "type": "Property", "name": "lit", "valueType": "bool" },
            { "type": "Property", "name": "poked", "valueType": "trigger" },
            { "type": "Property", "name": "poked2", "valueType": "trigger" },
            { "type": "Property", "name": "level", "valueType": "number", "value": 5 },
            { "type": "Property", "name": "count", "valueType": "number" },
            { "type": "Property", "name": "where", "valueType": "number" } ] },
          { "type": "Shape", "name": "dot" },
          { "type": "Shape", "name": "dot2" },
          { "type": "Shape", "name": "lamp", "children": [ { "type": "Bind", "source": "lit", "property": "x", "mul": 10 } ] },
          { "type": "Shape", "name": "meter", "children": [ { "type": "Bind", "source": "count", "property": "x" } ] },
          { "type": "Shape", "name": "mark", "children": [ { "type": "Bind", "source": "where", "property": "x" } ] },
          { "type": "NestedArtboard", "name": "kid", "artboard": "Kid", "children": [
            { "type": "Bind", "source": "lit", "into": "on", "direction": "twoWay" },
            { "type": "Bind", "source": "poked", "into": "poke", "direction": "toSource" },
            { "type": "Bind", "source": "poked2", "into": "poke", "direction": "toSource" },
            { "type": "Bind", "source": "level", "into": "level" },
            { "type": "Bind", "source": "count", "into": "tally", "direction": "twoWay" },
            { "type": "Bind", "source": "where", "into": "pos", "direction": "toSource" } ] },
          { "type": "Animation", "name": "show", "fps": 10, "duration": 1, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 50 } ] } ] },
          { "type": "Animation", "name": "show2", "fps": 10, "duration": 1, "children": [
            { "type": "Track", "target": "dot2", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 50 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "idle" } ] },
            { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "done", "children": [ { "type": "Condition", "input": "poked" } ] } ] },
            { "type": "State", "name": "done", "animation": "show" } ] },
            { "type": "Layer", "children": [
            { "type": "State", "name": "entry2", "kind": "entry", "children": [ { "type": "Transition", "to": "idle2" } ] },
            { "type": "State", "name": "idle2", "children": [ { "type": "Transition", "to": "done2", "children": [ { "type": "Condition", "input": "poked2" } ] } ] },
            { "type": "State", "name": "done2", "animation": "show2" } ] } ] } ] },
        { "type": "Artboard", "name": "Kid", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [
            { "type": "Property", "name": "on", "valueType": "bool" },
            { "type": "Property", "name": "poke", "valueType": "trigger" },
            { "type": "Property", "name": "level", "valueType": "number" },
            { "type": "Property", "name": "tally", "valueType": "number" },
            { "type": "Property", "name": "pos", "valueType": "number" } ] },
          { "type": "Shape", "name": "k", "children": [ { "type": "Bind", "source": "pos", "property": "x", "direction": "toSource" } ] },
          { "type": "Animation", "name": "go", "fps": 10, "duration": 10, "children": [
            { "type": "Track", "target": "on", "property": "value", "children": [
              { "type": "Key", "frame": 0, "value": 0, "interp": "hold" }, { "type": "Key", "frame": 5, "value": 1, "interp": "hold" } ] },
            { "type": "Track", "target": "k", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 10, "value": 10 } ] },
            { "type": "Cue", "frame": 5, "input": "poke" } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [
              { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "going" } ] },
              { "type": "State", "name": "going", "animation": "go" } ] },
            { "type": "Layer", "children": [
              { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "counted", "children": [
                { "type": "Action", "input": "tally", "action": "set", "value": 4 } ] } ] },
              { "type": "State", "name": "counted" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.advance(0.0);
    assert_eq!((inst.number("kid/level"), inst.number("kid/on")), (Some(5.0), Some(0.0)), "down as ever");
    inst.advance(0.4);
    assert_eq!((x_of(&inst, "lamp"), x_of(&inst, "dot")), (0.0, 0.0), "not yet");
    for _ in 0..3 {
        inst.advance(0.1);
    }
    assert_eq!(
        (x_of(&inst, "lamp"), x_of(&inst, "dot"), x_of(&inst, "dot2")),
        (10.0, 50.0, 50.0),
        "what the kid wrote came up, its trigger fired here, in both"
    );
    // (So did what its Transition's Action set, and what its Bind took back from where `k` is.)
    assert_eq!(x_of(&inst, "meter"), 4.0);
    assert!((x_of(&inst, "mark") - 7.0).abs() < 1.1, "{}", x_of(&inst, "mark"));
    // (What only comes back does not go down: the host's `level`, down only, does.)
    assert!(inst.set_number("level", 7.0));
    inst.advance(0.1);
    assert_eq!(inst.number("kid/level"), Some(7.0));
    // Once the kid is still, what the host writes stays: the kid writes again only where its
    // values change. And it all settles.
    for _ in 0..10 {
        inst.advance(0.1);
    }
    assert!(inst.set_number("where", 3.0) && inst.set_number("count", 9.0));
    inst.advance(0.1);
    assert_eq!((inst.number("where"), inst.number("count"), inst.number("kid/tally")), (Some(3.0), Some(9.0), Some(9.0)));
    assert!(!inst.advance(0.1), "settled");
    // A trigger fired two levels down fires at the top: `G` binds `a` both ways into `H`'s `b`,
    // `H` its `b` into `K`'s `c`, which `K`'s Cue fires.
    let file = load(
        r##"{ "type": "Artboard", "name": "G", "width": 100, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "a", "valueType": "trigger" } ] },
          { "type": "Shape", "name": "far" },
          { "type": "NestedArtboard", "name": "h", "artboard": "H", "children": [ { "type": "Bind", "source": "a", "into": "b", "direction": "twoWay" } ] },
          { "type": "Animation", "name": "show", "fps": 10, "duration": 1, "children": [
            { "type": "Track", "target": "far", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 50 } ] } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
            { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "idle" } ] },
            { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "done", "children": [ { "type": "Condition", "input": "a" } ] } ] },
            { "type": "State", "name": "done", "animation": "show" } ] } ] } ] },
        { "type": "Artboard", "name": "H", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "b", "valueType": "trigger" } ] },
          { "type": "NestedArtboard", "name": "k", "artboard": "K", "children": [ { "type": "Bind", "source": "b", "into": "c", "direction": "twoWay" } ] } ] },
        { "type": "Artboard", "name": "K", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "c", "valueType": "trigger" } ] },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [ { "type": "Cue", "frame": 5, "input": "c" } ] } ] }"##,
    );
    let mut inst = play(&file);
    for _ in 0..10 {
        inst.advance(0.1);
    }
    assert_eq!(x_of(&inst, "far"), 50.0, "up two levels");
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "a", "valueType": "number" } ] },
          { "type": "NestedArtboard", "name": "n", "artboard": "B", "children": [
            { "type": "Bind", "source": "a", "into": "b", "direction": "toSource" },
            { "type": "Bind", "source": "a", "into": "b", "direction": "toSource" },
            { "type": "Start", "into": "b", "value": 2 },
            { "type": "Bind", "source": "a", "into": "d", "direction": "toSource" },
            { "type": "Bind", "source": "a", "into": "d" } ] } ] },
        { "type": "Artboard", "name": "B", "children": [ { "type": "ViewModel", "children": [
          { "type": "Property", "name": "b", "valueType": "number" }, { "type": "Property", "name": "d", "valueType": "number" } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!(inst.set_number("a", 3.0));
    inst.advance(0.1);
    assert_eq!(inst.number("n/b"), Some(2.0), "back only: nothing goes down (two of them, beside a Start, are no clash)");
    assert_eq!(inst.number("n/d"), Some(3.0), "one back beside one down: down as ever");
}

#[test]
fn a_cue_fires_a_trigger() {
    // `tick` plays in a layer of its own and fires `go` at half a second; the other layer
    // waits in `idle` and goes to `done` (which puts `dot` at 50) when `go` fires.
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "go", "valueType": "trigger" } ] },
          { "type": "Shape", "name": "dot" },
          { "type": "Animation", "name": "tick", "fps": 10, "duration": 10, "children": [ { "type": "Cue", "frame": 5, "input": "go" } ] },
          { "type": "Animation", "name": "show", "fps": 10, "duration": 1, "children": [
            { "type": "Track", "target": "dot", "property": "x", "children": [ { "type": "Key", "frame": 0, "value": 50 } ] } ] },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [
              { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "idle" } ] },
              { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "done", "children": [ { "type": "Condition", "input": "go" } ] } ] },
              { "type": "State", "name": "done", "animation": "show" } ] },
            { "type": "Layer", "children": [
              { "type": "State", "name": "entry", "kind": "entry", "children": [ { "type": "Transition", "to": "ticking" } ] },
              { "type": "State", "name": "ticking", "animation": "tick" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    inst.advance(0.4);
    assert_eq!(x_of(&inst, "dot"), 0.0, "not yet");
    for _ in 0..3 {
        inst.advance(0.1);
    }
    assert_eq!(x_of(&inst, "dot"), 50.0, "fired as playback passed it");
    // On a one-shot's last frame, it fires as a step lands there (the animation finishing),
    // once, and that step says there is more to come (the trigger's frame).
    let last = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "go", "valueType": "trigger" } ] },
          { "type": "Event", "name": "end" },
          { "type": "Animation", "fps": 10, "duration": 10, "children": [ { "type": "Cue", "frame": 10, "input": "go", "emit": "end" } ] } ] }"##,
    );
    let mut inst = play(&last);
    assert!(inst.advance(1.0), "the trigger's frame is still to come");
    assert_eq!(inst.take_events(), ["end"]);
    inst.advance(0.1);
    assert!(inst.take_events().is_empty(), "once");
    // A Cue fires a trigger: no other kind of Property.
    let number = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "children": [
      { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
      { "type": "Animation", "children": [ { "type": "Cue", "frame": 0, "input": "n" } ] } ] } ] }"##;
    let objects = json::compile(number, &|_| unreachable!()).unwrap();
    let error = File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).expect_err("refused").to_string();
    assert!(error.contains("a Cue's `input` is a trigger Property"), "{error}");
}

#[test]
fn a_transition_or_a_listener_reports_its_emits_events_too() {
    // Firing `go` takes the Transition, which reports `a`, then its Emits' `b` and `c`, and
    // changes `n`; that change is heard by a Listener that reports `d`, then its Emit's `e`.
    let source = r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "go", "valueType": "trigger" }, { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Event", "name": "a" }, { "type": "Event", "name": "b" }, { "type": "Event", "name": "c" }, { "type": "Event", "name": "d" }, { "type": "Event", "name": "e" },
          { "type": "StateMachine", "children": [
            { "type": "Layer", "children": [ { "type": "State", "kind": "entry", "children": [ { "type": "Transition", "to": "rest" } ] },
              { "type": "State", "name": "rest", "children": [ { "type": "Transition", "to": "done", "emit": "a", "children": [
                { "type": "Condition", "input": "go" }, { "type": "Emit", "emit": "b" }, { "type": "Emit", "emit": "c" }, { "type": "Action", "input": "n", "value": 1 } ] } ] },
              { "type": "State", "name": "done" } ] },
            { "type": "Listener", "event": "change", "with": "n", "emit": "d", "children": [ { "type": "Emit", "emit": "e" } ] } ] } ] }"##;
    let objects = json::compile(&format!(r#"{{ "zuri": 1, "children": [ {source} ] }}"#), &|_| unreachable!()).unwrap();
    let mut inst = Instance::new(&File::from_objects(objects.clone()).unwrap(), 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    inst.take_events();
    assert!(inst.fire("go"));
    inst.advance(0.0);
    inst.advance(0.0);
    assert_eq!(inst.take_events(), ["a", "b", "c", "d", "e"]);
    // (A runtime from before Emit, which knows no such object, skips it: with the Emits taken
    // out, as it sees the file, it loads and reports the rest.)
    let mut old = objects.clone();
    old.iter_mut().filter(|o| o.type_key == zuri_core::schema::t::EMIT_NODE).for_each(|o| o.type_key = 999);
    let mut old = Instance::new(&File::from_objects(old).unwrap(), 0).unwrap();
    old.autoplay();
    old.advance(0.0);
    old.take_events();
    assert!(old.fire("go"));
    old.advance(0.0);
    old.advance(0.0);
    assert_eq!(old.take_events(), ["a", "d"]);
    // (Nor is a stored action past `add` (4, as a file could hold) taken for an Event's.)
    let mut objects = objects;
    let action = objects.iter().position(|o| o.type_key == zuri_core::schema::t::ACTION_NODE && o.props.iter().any(|(key, _)| *key == p::INPUT)).unwrap();
    objects[action].props.push((p::ACTION, zuri_core::format::Value::Uint(4)));
    assert!(File::from_objects(objects).err().is_some_and(|e| e.0.contains("'action' cannot be applied")));
}

#[test]
fn gamepad_listeners_hear_buttons_axes_and_connections_from_the_focus() {
    // `pad` can have focus. South (0) pressed adds 1; the left stick across (axis 0) adds 10 each
    // change; a gamepad connected, 100. All are `pad`'s: heard while the focus is on it.
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
          { "type": "Node", "name": "pad", "children": [ { "type": "Focus" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "gamepad", "target": "pad", "input": "n", "action": "add", "value": 1, "children": [
              { "type": "GamepadInput", "gamepad": "button", "slot": 0 } ] },
            { "type": "Listener", "event": "gamepad", "target": "pad", "input": "n", "action": "add", "value": 10, "children": [
              { "type": "GamepadInput", "gamepad": "axis", "slot": 0 } ] },
            { "type": "Listener", "event": "gamepad", "target": "pad", "input": "n", "action": "add", "value": 100, "children": [
              { "type": "GamepadInput", "gamepad": "connected" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let n = |inst: &mut Instance| {
        inst.advance(0.0);
        inst.number("n").unwrap()
    };
    // With no focus, nothing hears it.
    inst.gamepad_connected(1, true, &[0.0; 17], &[0.0; 6]);
    assert!(!inst.gamepad_update(1, &[(false, 0, 1.0)]));
    assert_eq!(n(&mut inst), 0.0);
    assert!(inst.focus(Some("pad")));
    inst.gamepad_connected(2, true, &[0.0; 17], &[0.0; 6]);
    assert_eq!(n(&mut inst), 100.0);
    // A press, not its release (though true: its button is heard); an axis each change.
    assert!(inst.gamepad_update(2, &[(false, 0, 1.0)]) && inst.gamepad_update(2, &[(false, 0, 0.0)]));
    assert!(!inst.gamepad_update(2, &[(false, 3, 1.0)]), "a button none hears");
    assert_eq!(n(&mut inst), 101.0);
    assert!(inst.gamepad_update(2, &[(true, 0, 0.3), (true, 0, 0.4)]));
    assert_eq!(n(&mut inst), 121.0);
    // A gamepad that never came, or a button it has not: refused, and nothing is taken.
    assert!(!inst.gamepad_update(9, &[(false, 0, 1.0)]) && !inst.gamepad_update(2, &[(false, 0, 1.0), (false, 40, 1.0)]));
    assert_eq!(n(&mut inst), 121.0);
    // One that is not the standard gamepad has no standard south button.
    inst.gamepad_connected(3, false, &[0.0; 17], &[0.0; 6]);
    assert!(!inst.gamepad_update(3, &[(false, 0, 1.0)]));
    assert_eq!(n(&mut inst), 221.0, "only its connection");
}

#[test]
fn a_gamepad_listener_sets_a_property_from_the_gamepad() {
    // Heard on the left stick across (axis 0): `x` set to the right stick across (axis 2), `t` to
    // the left trigger's value (button 6), `on` (a bool) to it at half or more, and `mode` to 2
    // (its Action's own value, though the others read the gamepad).
    let file = load(
        r##"{ "type": "Artboard", "width": 10, "height": 10, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "x", "valueType": "number" },
            { "type": "Property", "name": "t", "valueType": "number" }, { "type": "Property", "name": "on", "valueType": "bool" },
            { "type": "Property", "name": "mode", "valueType": "number" } ] },
          { "type": "Node", "name": "pad", "children": [ { "type": "Focus" } ] },
          { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
            { "type": "Listener", "event": "gamepad", "target": "pad", "input": "x", "action": "set", "padValue": "axis", "padIndex": 2, "children": [
              { "type": "GamepadInput", "gamepad": "axis", "slot": 0 },
              { "type": "Action", "input": "t", "action": "set", "padValue": "button", "padIndex": 6 },
              { "type": "Action", "input": "on", "action": "set", "padValue": "button", "padIndex": 6 },
              { "type": "Action", "input": "mode", "action": "set", "value": 2 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!(inst.focus(Some("pad")));
    inst.gamepad_connected(1, true, &[0.0; 17], &[0.0; 6]);
    assert!(inst.gamepad_update(1, &[(true, 2, -0.75), (false, 6, 0.7), (true, 0, 0.1)]));
    inst.advance(0.0);
    let got = |inst: &Instance| [inst.number("x"), inst.number("t"), inst.number("mode")];
    assert_eq!((got(&inst), inst.number("on")), ([Some(-0.75), Some(0.7), Some(2.0)], Some(1.0)));
    // (A `padValue` is for a `gamepad` Listener's set or add.)
    let refused = |more: &str| {
        let src = format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 10, "height": 10, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "x", "valueType": "number" }} ] }},
              {{ "type": "StateMachine", "children": [ {{ "type": "Layer", "children": [ {{ "type": "State", "name": "idle" }} ] }},
                {{ "type": "Listener", "event": "keyDown", "input": "x", {more} }} ] }} ] }} ] }}"#
        );
        json::compile(&src, &|_| unreachable!()).and_then(|o| File::load(&format::write(&o, 0).unwrap())).is_err()
    };
    assert!(refused(r#""action": "set", "padValue": "axis""#) && refused(r#""action": "set", "padIndex": 1"#));
}

/// How many pixels of two pictures differ by more than 40 in alpha.
fn apart(a: &mut Instance, b: &mut Instance) -> usize {
    let (w, h) = (a.width() as u32, a.height() as u32);
    let (a, b) = (pixels(a), pixels(b));
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).filter(|&(x, y)| a(x, y)[3].abs_diff(b(x, y)[3]) > 40).count()
}

#[cfg(feature = "masks")]
#[test]
fn clips_by_drawing_inside_one_another_end() {
    // Group k is `fan` shapes, each clipped by what group k + 1 draws: without a limit 2^k
    // drawings (18 levels took a second, 40 would take days), or, one shape each, a stack as
    // deep as the file is long (3000 ended the process).
    let scene = |levels: usize, fan: usize| {
        let rect = r##"{ "type": "Rectangle", "width": 8, "height": 8 }, { "type": "Fill", "color": "#ffffff" }"##;
        let group = |k: usize| {
            let clip = if k + 1 < levels { format!(r#", {{ "type": "Clip", "source": "g{}", "by": "alpha" }}"#, k + 1) } else { String::new() };
            let shape = format!(r#"{{ "type": "Shape", "x": 4, "y": 4, "children": [ {rect} {clip} ] }}"#);
            format!(r#"{{ "type": "Node", "name": "g{k}", "opacity": {}, "children": [ {} ] }}"#, u32::from(k == 0), vec![shape; fan].join(","))
        };
        load(&format!(r#"{{ "type": "Artboard", "width": 8, "height": 8, "children": [ {} ] }}"#, (0..levels).map(group).collect::<Vec<_>>().join(",")))
    };
    for (levels, fan) in [(3, 2), (40, 2), (3000, 1)] {
        let mut inst = play(&scene(levels, fan));
        assert_eq!(pixels(&mut inst)(4, 4), [255; 4], "{levels} levels of {fan}");
        // (And where the pointer is, which is weighed by the same drawings.)
        inst.pointer(Pointer::Move, 4.0, 4.0);
    }
}

#[cfg(feature = "masks")]
#[test]
fn a_clip_far_off_leaves_nothing_to_draw() {
    // (Its right edge came to the left of the surface by more than an i32 holds: 5 GB were
    // asked for, and the renderer panicked.)
    let shape = |name: &str, x: &str| {
        format!(
            r##"{{ "type": "Shape", "name": "{name}", "x": {x}, "y": 4, "opacity": 0, "children": [
              {{ "type": "Rectangle", "width": 4, "height": 4 }}, {{ "type": "Fill", "color": "#ffffff" }} ] }}"##
        )
    };
    let file = load(&format!(
        r##"{{ "type": "Artboard", "width": 8, "height": 8, "children": [ {}, {}, {{ "type": "Node", "children": [
          {{ "type": "Clip", "source": "far" }}, {{ "type": "Node", "children": [ {{ "type": "Clip", "source": "near", "by": "alpha" }},
            {{ "type": "Shape", "x": 4, "y": 4, "children": [ {{ "type": "Rectangle", "width": 8, "height": 8 }}, {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }} ] }} ] }}"##,
        shape("far", "-1e30"),
        shape("near", "4")
    ));
    let mut inst = play(&file);
    // (Letterboxed: the scissor begins past the surface's left edge.)
    let (mut px, view) = (vec![0u8; 16 * 8 * 4], inst.fit(Fit::Contain, 0.5, 0.5, 16.0, 8.0));
    inst.render(&mut Raster::default(), &mut px, 16, 8, view);
    assert!(px.iter().all(|c| *c == 0));
}

#[test]
fn outlines_keep_their_shape_scaled_far_off_and_closed_by_a_hair() {
    let scene = |at: f32, inside: &str| {
        play(&load(&format!(
            r##"{{ "type": "Artboard", "width": 100, "height": 100, "children": [ {{ "type": "Shape", "x": {at}, "y": {at}, "children": [ {inside} ] }} ] }}"##
        )))
    };
    // A large ellipse scaled down is as round as a small one.
    let fill = r##", { "type": "Fill", "color": "#ffffff" }"##;
    let mut round = scene(50.0, &format!(r#"{{ "type": "Ellipse", "width": 80, "height": 80 }}{fill}"#));
    let mut scaled = scene(50.0, &format!(r#"{{ "type": "Ellipse", "width": 8000, "height": 8000, "scaleX": 0.01, "scaleY": 0.01 }}{fill}"#));
    assert_eq!(apart(&mut round, &mut scaled), 0);
    // A stroke of many short lines is the same wherever its path's own origin is.
    let ring = |off: f32| {
        let part = |i: u32| {
            let a = i as f32 / 1000.0 * std::f32::consts::TAU;
            let near = |v: f32| off + (v * 256.0).round() / 256.0;
            format!("{}{} {}", if i == 0 { "M" } else { "L" }, near(50.0 + 40.0 * a.cos()), near(50.0 + 40.0 * a.sin()))
        };
        let d: String = (0..1000).map(part).collect();
        scene(-off, &format!(r##"{{ "type": "Path", "d": "{d}Z" }}, {{ "type": "Stroke", "color": "#ffffff", "thickness": 2, "join": "round" }}"##))
    };
    assert_eq!(apart(&mut ring(0.0), &mut ring(4096.0)), 0);
    // A path whose last point is its first but for rounding has its closing corner.
    let square = |last: &str| {
        scene(
            0.0,
            &format!(
                r##"{{ "type": "Path", "d": "M20 20 L80 20 L80 80 L20 80 {last} Z" }}, {{ "type": "Stroke", "color": "#ffffff", "thickness": 20, "join": "miter" }}"##
            ),
        )
    };
    assert_eq!(apart(&mut square(""), &mut square("L20.00001 19.99999")), 0);
}

#[test]
fn a_corner_very_far_off_leaves_no_streak() {
    use geom::pt;
    let (mut r, mut px) = (Raster::default(), vec![0u8; 64 * 64 * 4]);
    let closed = |pts: Vec<geom::P>| geom::Contour { pts, closed: true };
    // (The square at the right makes the fill's box reach there.)
    let cs = [closed(vec![pt(-1e7, -1e7), pt(20.4, 20.4), pt(-1e7, 20.4)]), closed(vec![pt(60.0, 40.0), pt(64.0, 40.0), pt(64.0, 44.0), pt(60.0, 44.0)])];
    r.begin(64, 64);
    r.fill(&mut px, &cs, 0, &raster::Paint::Solid(0xffff_ffff), 1.0, 0, 0.0, None);
    let alpha = |x: usize, y: usize| px[(y * 64 + x) * 4 + 3];
    assert!((24..64).all(|x| (0..40).all(|y| alpha(x, y) == 0)), "row 20: {:?}", (24..64).map(|x| alpha(x, 20)).collect::<Vec<_>>());
    assert_eq!((alpha(2, 10), alpha(62, 42)), (255, 255));
}

#[test]
fn many_artboards_and_many_draw_rules_do_not_hang() {
    use zuri_core::format::{RawObject, Value};
    use zuri_core::schema::t;
    // 80 KB of empty artboards took a second to load, and four times that at twice as many.
    let begun = std::time::Instant::now();
    let many = vec![RawObject { type_key: t::ARTBOARD, props: vec![] }; 150_000];
    assert!(File::load(&format::write(&many, 0).unwrap()).is_ok());
    // Draw rules in a ring, each over the next one's: the cube of how many there are.
    let (up, n) = (|i| (format::PARENT, Value::Uint(i)), 2000);
    let mut ring = vec![RawObject { type_key: t::ARTBOARD, props: vec![(p::WIDTH, Value::Float(8.0)), (p::HEIGHT, Value::Float(8.0))] }];
    ring.extend((0..n).map(|_| RawObject { type_key: t::NODE, props: vec![up(0), (p::DRAW_AT, Value::Uint(1))] }));
    ring.extend((0..n).map(|i| RawObject { type_key: t::DRAW_TARGET, props: vec![up(1 + i), (p::TARGET, Value::Uint(1 + (i + 1) % n))] }));
    let mut inst = play(&File::from_objects(ring).unwrap());
    for _ in 0..5 {
        let _ = pixels(&mut inst);
    }
    assert!(begun.elapsed().as_secs() < 30, "{:?}", begun.elapsed());
}

#[test]
fn a_dump_compiles_to_what_it_was_made_of() {
    use zuri_core::format::{RawObject, Value};
    use zuri_core::schema::t;
    let name = |s: &str| (p::NAME, Value::Bytes(s.as_bytes().to_vec()));
    // Two assets of one name, the second used, and the name a dump would make for it taken.
    let asset = |s: &str| RawObject { type_key: t::IMAGE_ASSET, props: vec![name(s)] };
    let image = |ab, asset| RawObject { type_key: t::IMAGE, props: vec![(format::PARENT, Value::Uint(ab)), (p::ASSET, Value::Uint(asset))] };
    let objects = vec![asset("img"), asset("img"), asset("ImageAsset1"), RawObject { type_key: t::ARTBOARD, props: vec![] }, image(3, 1)];
    let again = json::compile(&json::decompile(&objects).unwrap(), &|_| unreachable!()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(again[4].uint(p::ASSET), Some(1));
    // What JSON cannot say is refused, not written as `NaN`.
    let nan = [RawObject { type_key: t::ARTBOARD, props: vec![(p::WIDTH, Value::Float(f32::NAN))] }];
    assert!(json::decompile(&nan).unwrap_err().to_string().contains("\"width\" is no finite number"));
    // One property given by two names.
    let twice = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "width": 8, "height": 8, "children": [ { "type": "ViewModel", "children": [
      { "type": "Property", "name": "c", "valueType": "color", "value": "#ff0000", "colorValue": "#00ff00" } ] } ] } ] }"##;
    assert!(json::compile(twice, &|_| unreachable!()).unwrap_err().to_string().contains("given twice"));
}

#[test]
fn listeners_that_report_what_they_hear_do_not_double_it() {
    let heard = |n: usize| {
        let l = r#"{ "type": "Listener", "event": "event", "hears": "E", "emit": "E" }"#;
        let file = load(&format!(
            r##"{{ "type": "Artboard", "width": 10, "height": 10, "children": [ {{ "type": "Event", "name": "E" }},
              {{ "type": "Animation", "name": "a", "duration": 60, "children": [ {{ "type": "Cue", "emit": "E" }} ] }},
              {{ "type": "StateMachine", "children": [ {}, {{ "type": "Layer", "children": [
                {{ "type": "State", "name": "entry", "kind": "entry", "children": [ {{ "type": "Transition", "to": "go" }} ] }},
                {{ "type": "State", "name": "go", "animation": "a" }} ] }} ] }} ] }}"##,
            vec![l; n].join(",")
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.autoplay();
        inst.advance(0.1);
        inst.take_events().len()
    };
    // (A few still hear one another, in the document's order; many reach the most of a step.)
    assert_eq!((heard(1), heard(3), heard(30)), (2, 8, 1024));
}

#[test]
fn a_pointer_that_is_nowhere_has_left() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 100, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "at", "valueType": "number" } ] },
          { "type": "Layout", "flow": "column", "width": 100, "height": 100, "scroll": true, "children": [
            { "type": "Bind", "source": "at", "property": "scrolled", "direction": "toSource" },
            { "type": "Layout", "width": 100, "height": 400, "children": [ { "type": "Fill", "color": "#ff0000" } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    let _ = pixels(&mut inst);
    inst.pointer(Pointer::Down, 50.0, 50.0);
    inst.pointer(Pointer::Move, f32::NAN, f32::INFINITY);
    inst.advance(0.016);
    assert_eq!((inst.number("at"), pixels(&mut inst)(50, 50)), (Some(0.0), [255, 0, 0, 255]));
    // (The press is over: the next is a new one, and scrolls.)
    inst.pointer(Pointer::Down, 50.0, 80.0);
    inst.pointer(Pointer::Move, 50.0, 60.0);
    inst.pointer(Pointer::Move, 50.0, 40.0);
    inst.advance(0.016);
    assert!(inst.number("at").is_some_and(|at| at > 0.0), "{:?}", inst.number("at"));
}

#[test]
fn a_constraint_keyed_to_ik_off_a_bone_does_nothing() {
    let src = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "width": 100, "height": 100, "children": [
      { "type": "Node", "name": "g", "children": [ { "type": "Constraint", "name": "c", "constrain": "translation", "target": "s" } ] },
      { "type": "Shape", "name": "s", "x": 5, "y": 10 },
      { "type": "Animation", "name": "a", "fps": 10, "duration": 10, "children": [
        { "type": "Track", "target": "c", "property": "constrain", "children": [ { "type": "Key", "frame": 0, "value": 6 } ] } ] } ] } ] }"##;
    let mut objects = json::compile(src, &|_| unreachable!()).unwrap();
    // (In the Artboard itself, where JSON does not let one be but a file may have it.)
    for (key, value) in &mut objects[2].props {
        if *key == format::PARENT {
            *value = format::Value::Uint(0);
        }
    }
    play(&File::from_objects(objects).unwrap()).advance(0.1);
}

#[test]
fn a_seek_restarts_what_is_nested_at_every_level() {
    let file = load(
        r##"{ "type": "Artboard", "width": 100, "height": 20, "children": [ { "type": "NestedArtboard", "name": "mid", "artboard": "Mid" },
          { "type": "Animation", "name": "t", "fps": 10, "duration": 100 } ] },
        { "type": "Artboard", "name": "Mid", "width": 100, "height": 20, "children": [ { "type": "NestedArtboard", "name": "leaf", "artboard": "Leaf" } ] },
        { "type": "Artboard", "name": "Leaf", "width": 100, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "x", "valueType": "number" }, { "type": "Property", "name": "kept", "valueType": "number" } ] },
          { "type": "Node", "name": "dot", "children": [ { "type": "Bind", "source": "x", "property": "x", "direction": "toSource" } ] },
          { "type": "Animation", "name": "slide", "fps": 10, "duration": 100, "children": [ { "type": "Track", "target": "dot", "property": "x", "children": [
            { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 100, "value": 100 } ] } ] } ] }"##,
    );
    let mut inst = play(&file);
    assert!(inst.set_number("mid/leaf/kept", 7.0));
    for _ in 0..3 {
        assert!(inst.seek(2.0));
        inst.advance(0.0);
        assert_eq!((inst.number("mid/leaf/x"), inst.number("mid/leaf/kept")), (Some(20.0), Some(7.0)));
    }
}

#[test]
fn a_count_is_never_smooth() {
    let bind = |smooth: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 100, "height": 100, "children": [
              {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
              {{ "type": "NestedArtboard", "name": "rows", "artboard": "Row", "children": [ {{ "type": "Bind", "source": "n", "property": "count"{smooth} }} ] }} ] }},
              {{ "type": "Artboard", "name": "Row", "width": 10, "height": 10, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "title", "valueType": "string", "value": "-" }} ] }} ] }} ] }}"##
        )
    };
    assert!(json::compile(&bind(r#", "smooth": 0.5"#), &|_| unreachable!()).unwrap_err().to_string().contains("but not a `count`"));
    // (A file that has it: the copies the host wrote to stay.)
    let mut objects = json::compile(&bind(""), &|_| unreachable!()).unwrap();
    let at = objects.iter().position(|o| o.uint(p::PROPERTY) == Some(u64::from(p::COUNT))).unwrap();
    objects[at].props.push((p::SMOOTH, format::Value::Float(0.5)));
    objects[at].props.sort_by_key(|(k, _)| *k);
    let mut inst = play(&File::from_objects(objects).unwrap());
    inst.set_number("n", 3.0);
    assert!(inst.set_string("rows/2/title", "third"));
    for _ in 0..3 {
        inst.advance(0.1);
        assert_eq!(inst.string("rows/2/title"), Some("third"));
    }
}

#[test]
fn a_bound_path_is_read_again_only_when_it_changes() {
    let file = load(
        r##"{ "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "ViewModel", "children": [ { "type": "Property", "name": "d", "valueType": "string", "value": "M0 0H10V10H0Z" } ] },
          { "type": "Shape", "children": [ { "type": "Path", "children": [ { "type": "Bind", "source": "d", "property": "d" } ] }, { "type": "Fill", "color": "#ff0000" } ] } ] }"##,
    );
    let mut inst = play(&file);
    let drawn = |inst: &mut Instance| [5, 15].map(|at| pixels(inst)(at, at)[3]);
    assert_eq!(drawn(&mut inst), [255, 0]);
    inst.set_string("d", "M10 10H20V20H10Z");
    inst.advance(0.1);
    assert_eq!(drawn(&mut inst), [0, 255]);
    inst.advance(0.1);
    assert!(!inst.advance(0.1), "nothing changed");
    // A long one costs an idle frame nothing: it was parsed at each. (Against the frame that does
    // parse it, so that a slow or a busy machine is no failure.)
    let long: String = (0..50_000).map(|i| format!("{}{} {}", if i == 0 { "M" } else { "L" }, i % 97, i % 89)).collect();
    inst.set_string("d", &long);
    let mut took = |frames: u32| {
        let begun = std::time::Instant::now();
        (0..frames).for_each(|_| {
            inst.advance(0.1);
        });
        begun.elapsed()
    };
    let (parsed, idle) = (took(1), took(40));
    assert!(idle < parsed * 10, "{idle:?} for 40 idle frames, {parsed:?} for the one that parses");
}

/// A TrueType font whose glyph for `a` is two of the next glyph, each two of the one after it,
/// and so on, `levels` deep.
#[cfg(feature = "text")]
fn doubling(levels: u16) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    let (mut glyf, mut loca) = (Vec::new(), vec![0u8, 0]);
    for g in 0..levels + 2 {
        if (1..=levels).contains(&g) {
            glyf.extend([0xff, 0xff, 0, 0, 0, 0, 0, 100, 0, 100]);
            for more in [0x20, 0] {
                glyf.extend([be(2 | more), be(g + 1), [0, 0]].concat());
            }
        } else if g > levels {
            glyf.extend([0, 1, 0, 0, 0, 0, 0, 100, 0, 100, 0, 2, 0, 0, 0x37, 0x37, 0x37, 0, 100, 100, 0, 0, 100]);
        }
        glyf.resize(glyf.len().next_multiple_of(2), 0);
        loca.extend(be((glyf.len() / 2) as u16));
    }
    font_of(levels + 2, [(b"glyf", glyf), (b"loca", loca)])
}

/// A font of `glyphs` glyphs, the first after the one for none being that for `a`, drawn by `more`.
#[cfg(feature = "text")]
fn font_of<const N: usize>(glyphs: u16, more: [(&'static [u8; 4], Vec<u8>); N]) -> Vec<u8> {
    let be = |v: u16| v.to_be_bytes();
    let sized = |len: usize, at: &[(usize, &[u8])]| {
        let mut table = vec![0u8; len];
        at.iter().for_each(|(at, bytes)| table[*at..at + bytes.len()].copy_from_slice(bytes));
        table
    };
    let mut cmap = vec![0u8, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 12, 0, 0, 1, 6, 0, 0];
    cmap.extend(sized(256, &[(b'a' as usize, &[1])]));
    let mut tables: Vec<(&[u8; 4], Vec<u8>)> = vec![
        (b"cmap", cmap),
        (b"head", sized(54, &[(0, &[0, 1, 0, 0]), (12, &0x5F0F_3CF5u32.to_be_bytes()), (18, &be(1000))])),
        (b"hhea", sized(36, &[(0, &[0, 1, 0, 0]), (4, &be(800)), (34, &be(1))])),
        (b"hmtx", sized(2 + 2 * glyphs as usize, &[(0, &[1, 0xf4])])),
        (b"maxp", sized(32, &[(0, &[0, 1, 0, 0]), (4, &be(glyphs))])),
    ];
    tables.extend(more);
    tables.sort_by_key(|table| *table.0);
    let (mut out, mut body) = (vec![0, 1, 0, 0, 0, tables.len() as u8, 0, 0, 0, 0, 0, 0], Vec::new());
    for (tag, data) in &tables {
        let at = (12 + 16 * tables.len() + body.len()) as u32;
        out.extend([tag.as_slice(), &[0; 4], &at.to_be_bytes(), &(data.len() as u32).to_be_bytes()].concat());
        body.extend(data);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    [out, body].concat()
}

/// Whether `text` in `font` draws anything.
#[cfg(feature = "text")]
fn draws(font: &[u8], text: &str) -> bool {
    let file = load(&format!(
        r##"{{ "type": "FontAsset", "name": "f", "bytes": "{}" }}, {{ "type": "Artboard", "width": 100, "height": 100, "children": [
          {{ "type": "Text", "asset": "f", "text": "{text}", "size": 100, "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }}"##,
        json::base64_encode(font)
    ));
    let mut inst = play(&file);
    let at = pixels(&mut inst);
    (0..10_000).any(|i| at(i % 100, i / 100)[3] > 0)
}

#[cfg(feature = "text")]
#[test]
fn a_font_whose_glyphs_double_does_not_hang() {
    // 32 of the last glyph are drawn; 2^30 (minutes: 26 levels took one) are not.
    assert_eq!((draws(&doubling(5), "a"), draws(&doubling(30), "a")), (true, false));
}

/// The CFF table of a font of 4 glyphs whose `a` calls a subroutine that calls the next one `calls` times, and so on, as
/// deep as they go, then draws a square: itself, or as two letters set as one (`seac`), the first of which does.
#[cfg(feature = "text")]
fn calling(calls: usize, two: bool) -> Vec<u8> {
    let index = |items: &[Vec<u8>]| {
        let mut out = (items.len() as u16).to_be_bytes().to_vec();
        if !items.is_empty() {
            let ends = items.iter().scan(1, |at, item| (*at += item.len() as u16, Some(*at)).1);
            out.push(2);
            std::iter::once(1).chain(ends).for_each(|at: u16| out.extend(at.to_be_bytes()));
        }
        [out, items.concat()].concat()
    };
    // (A subroutine's number is written less 107, and a number from -107 to 107 as itself and 139.)
    let call = |i: u8| [i + 32, 29];
    // (10 deep is as deep as they go, and a letter in a letter is one of them.)
    let deep = if two { 9 } else { 10 };
    let subrs: Vec<Vec<u8>> = (1..=deep).map(|next| [if next < deep { call(next).repeat(calls) } else { Vec::new() }, vec![11]].concat()).collect();
    // (A move by 100, 100 and a square of 100.)
    let square = [&call(0)[..], &[239, 239, 21, 239, 39, 39, 6, 14]].concat();
    let glyphs = index(&if two { [vec![14], vec![139, 139, 204, 205, 14], square, vec![14]] } else { [vec![14], square, vec![14], vec![14]] });
    // (Its glyphs' letters: some other, `A`, `B`.)
    let charset = [0, 0, 96, 0, 34, 0, 35];
    let top = |at: usize| index(&[[&[29, 0, 0, (at >> 8) as u8, at as u8, 15, 29, 0, 0][..], &((at + 7) as u16).to_be_bytes(), &[17]].concat()]);
    let (head, name, global) = ([1, 0, 4, 2], index(&[b"f".to_vec()]), [index(&[]), index(&subrs)].concat());
    let at = head.len() + name.len() + top(0).len() + global.len();
    [&head[..], &name, &top(at), &global, &charset, &glyphs].concat()
}

/// The CFF2 table of a font of 2 glyphs whose `a` is `code`, with variations of `regions` regions
/// and `subrs` to call, each as in `calling`.
#[cfg(feature = "text")]
fn cff2(code: &[u8], regions: u8, subrs: &[Vec<u8>]) -> Vec<u8> {
    let long = |v: usize| [29, 0, 0, (v >> 8) as u8, v as u8];
    let index = |items: &[Vec<u8>]| {
        let ends = items.iter().scan(1, |at, item| (*at += item.len() as u16, Some(*at)).1);
        let offsets: Vec<u8> = std::iter::once(1).chain(ends).flat_map(u16::to_be_bytes).collect();
        let head = (items.len() as u32).to_be_bytes().to_vec();
        if items.is_empty() {
            head
        } else {
            [head, vec![2], offsets, items.concat()].concat()
        }
    };
    let (glyphs, global) = (index(&[Vec::new(), code.to_vec()]), index(subrs));
    let data = [&[0, 0, 0, 0, 0, regions][..], &[0; 2].repeat(regions as usize)].concat();
    let store =
        [&[0, 1, 0, 0, 0, 12 + data.len() as u8, 0, 1, 0, 0, 0, 12][..], &data, &[0, 1, 0, regions], &[0, 0, 0x40, 0, 0x40, 0].repeat(regions as usize)]
            .concat();
    // (Its one font dictionary, which has to be: of a private one of no length.)
    let dicts = index(&[vec![139, 139, 18]]);
    let at = 24 + global.len();
    let [store_at, dicts_at] = [at + glyphs.len(), at + glyphs.len() + 2 + store.len()].map(long);
    [&[2, 0, 5, 0, 19][..], &long(at), &[17], &store_at, &[24], &dicts_at, &[12, 36], &global, &glyphs, &[0, store.len() as u8], &store, &dicts].concat()
}

/// A variable font that does not say how its widths vary (`HVAR`) has them from its outlines: as
/// wide, shaped too.
#[cfg(feature = "text")]
#[test]
fn a_font_is_as_wide_without_its_table_of_varied_widths() {
    use zuri_core::text::{layout, Frame, Span};
    let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
    let at = font.windows(4).position(|tag| tag == b"HVAR").unwrap();
    let mut without = font.clone();
    without[at..at + 4].copy_from_slice(b"HVAQ");
    let frame = Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 1.0, paragraph: 0.0, overflow: 0, nowrap: true };
    let wide = |font: &[u8], weight| {
        let said = layout(&[Span { font: font.into(), text: "Wide AV mill", size: 100.0, weight, axes: ["", ""], spacing: 0.0 }], frame, &[], None);
        said.1[2]
    };
    assert!((wide(&font, 900.0) - wide(&font, 400.0)).abs() > 10.0);
    assert!((wide(&font, 900.0) - wide(&without, 900.0)).abs() < 1.0, "{} {}", wide(&font, 900.0), wide(&without, 900.0));
}

/// Numbers of 16 bits as a font has them.
#[cfg(feature = "text")]
fn words(words: &[u16]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_be_bytes()).collect()
}

/// An `fvar` of one axis, weight: 100, unless said, to 900.
#[cfg(feature = "text")]
fn weighs() -> Vec<u8> {
    words(&[1, 0, 16, 2, 1, 20, 0, 8, 0x7767, 0x6874, 100, 0, 100, 0, 900, 0, 0, 256])
}

/// A glyph of many points whose many variations each move it: moved where they are a font's, and
/// left as it is drawn where they are more than any's (0.2 s of work in 53 KB).
#[cfg(feature = "text")]
#[test]
fn a_glyph_moves_so_much_and_no_more() {
    use zuri_core::font::{Font, GlyphId, PathElement, Tag};
    let moved = |points: u16, variations: u16| {
        // (Every point 0 on from the last; each variation moves the first by 50, 50.)
        let mut glyf = words(&[1, 0, 0, 100, 100, points - 1, 0]);
        (0..points).step_by(256).for_each(|n| glyf.extend([0x39, (points - n - 1).min(255) as u8]));
        glyf.resize(glyf.len().next_multiple_of(2), 0);
        let loca = words(&[0, 0, glyf.len() as u16 / 2]);
        let each = [
            &words(&[variations, 4 + variations * 6])[..],
            &words(&[7, 0xa000, 0x4000]).repeat(variations as usize),
            &[1, 0, 0, 0, 50, 0, 50].repeat(variations as usize),
        ]
        .concat();
        let gvar = [&words(&[1, 0, 1, 0, 0, 32, 2, 1, 0, 32, 0, 0, 0, 0, 0, each.len() as u16])[..], &each].concat();
        let font = font_of(2, [(b"glyf", glyf), (b"loca", loca), (b"gvar", gvar), (b"fvar", weighs())]);
        let font = Font::new(&font, [(Tag::new(b"wght"), 900.0)]).unwrap();
        match font.outline(GlyphId::new(1))[..] {
            [PathElement::MoveTo { x, y }, ..] => (x, y),
            _ => panic!("not drawn"),
        }
    };
    assert_eq!((moved(100, 1), moved(100, 100)), ((50.0, 50.0), (5000.0, 5000.0)));
    assert_eq!(moved(65_000, 4000), (0.0, 0.0));
}

/// A font's map of an old Mac's characters is not Unicode's: it gives no letter.
#[cfg(feature = "text")]
#[test]
fn a_map_of_other_characters_is_not_read() {
    use zuri_core::font::Font;
    let has = |platform: u8| {
        let mut font = font_of(2, []);
        let at = font.windows(12).position(|map| map == [0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, 12]).unwrap();
        font[at + 5] = platform;
        Font::new(&font, []).unwrap().glyph('a').is_some()
    };
    assert_eq!((has(0), has(1)), (true, false));
    // Nor is a glyph past the last as wide as the last.
    let font = font_of(2, []);
    let wide = |glyph| Font::new(&font, []).unwrap().advance(zuri_core::font::GlyphId::new(glyph));
    assert_eq!((wide(1), wide(2), wide(65535)), (500.0, 0.0, 0.0));
}

/// Apple's letter spacing by size (`trak`, where there is a STAT) is on no text, shaped or not.
#[cfg(feature = "text")]
#[test]
fn a_text_is_not_spaced_as_its_fonts_track_says() {
    use zuri_core::text::{layout, Frame, Span};
    // (One track, of one size: 100 units more a letter.)
    let trak = words(&[1, 0, 0, 12, 0, 0, 1, 1, 0, 28, 0, 0, 256, 32, 12, 0, 100]);
    let wide = |trak: Option<Vec<u8>>| {
        let glyf = words(&[1, 0, 0, 100, 100, 0, 0, 0x3700]);
        let loca = words(&[0, 0, glyf.len() as u16 / 2]);
        let font = font_of(2, [(b"glyf", glyf), (b"loca", loca), (b"STAT", words(&[1, 1, 8, 0, 0, 0, 0, 0, 0, 2])), (b"trak", trak.unwrap_or_default())]);
        let frame = Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 1.0, paragraph: 0.0, overflow: 0, nowrap: true };
        layout(&[Span { font: font[..].into(), text: "aaaa", size: 1000.0, weight: 400.0, axes: ["", ""], spacing: 0.0 }], frame, &[], None).1[2]
    };
    assert_eq!((wide(None), wide(Some(trak))), (2000.0, 2000.0));
}

#[cfg(feature = "text")]
#[test]
fn a_text_draws_so_much_and_no_more() {
    use zuri_core::text::{layout, Frame, Span};
    // A letter of 30,000 lines, within what one may take: 200 of them are not all drawn.
    let line = [140u8, 140, 5];
    let subrs = [line.repeat(3000)];
    let of = |calls| font_of(2, [(b"CFF2", cff2(&[&[139, 139, 21][..], &[32, 29].repeat(calls)].concat(), 0, &subrs))]);
    let font = of(10);
    let frame = Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 1.0, paragraph: 0.0, overflow: 0, nowrap: true };
    let drawn = |font: &[u8], letters: usize| {
        let text = "a".repeat(letters);
        layout(&[Span { font: font.into(), text: &text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 }], frame, &[], None).0[0].len()
    };
    let one = drawn(&font, 1);
    assert!(one > 30_000);
    // (And one of 60,000, whose program is past what a glyph's may be, not at all.)
    assert_eq!(drawn(&of(20), 1), 0);
    assert_eq!(drawn(&font, 10), 10 * one);
    assert!((4 << 20..(4 << 20) + one).contains(&drawn(&font, 200)));
}

#[cfg(feature = "text")]
#[test]
fn a_font_whose_subroutines_call_one_another_does_not_hang() {
    // 2^9 calls are made; 20^8 (a day) are not.
    for two in [false, true] {
        let drawn = |calls| draws(&font_of(4, [(b"CFF ", calling(calls, two))]), "a");
        assert_eq!((drawn(2), drawn(20)), (true, false), "{two}");
    }
    let tag = |tag: &[u8; 4]| [u16::from_be_bytes([tag[0], tag[1]]), u16::from_be_bytes([tag[2], tag[3]])];
    // Nor where it is what two letters are joined into (GSUB: `a` and `a` are an `a`), which is
    // measured first.
    let ([d, f], [l, i]) = (tag(b"DFLT"), tag(b"liga"));
    let script = [1, d, f, 8, 4, 0, 0, 0xffff, 1, 0];
    let lookup = [1, 4, 4, 0, 1, 8, 1, 18, 1, 8, 1, 4, 1, 2, 1, 1, 1, 1];
    let gsub = words(&[&[1, 0, 10, 30, 44][..], &script, &[1, l, i, 8, 0, 1, 0], &lookup].concat());
    let joined = |calls| draws(&font_of(4, [(b"CFF ", calling(calls, false)), (b"GSUB", gsub.clone())]), "aa");
    assert_eq!((joined(2), joined(20)), (true, false));
    // Nor where the font's colors (COLR) are made of it, which a shaper measures to place a mark.
    let colr = words(&[1, 0, 0, 0, 0, 0, 0, 0, 34, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 10, 0x0a00, 0x0006, 1, 0x0200, 0x0040, 0]);
    let cpal = words(&[0, 1, 1, 1, 0, 14, 0, 0, 0]);
    let colored = |calls| draws(&font_of(4, [(b"CFF ", calling(calls, false)), (b"COLR", colr.clone()), (b"CPAL", cpal.clone())]), "a\u{301}");
    assert_eq!((colored(2), colored(20)), (true, false));
    // Nor does one that blends nothing at all (CFF2) panic; and one that blends is drawn.
    let cff2 = |code: &[u8], regions: u8| draws(&font_of(2, [(b"CFF2", cff2(code, regions, &[]))]), "a");
    assert!(!cff2(&[16, 16], 0));
    // (A move by 100, 100 and a square of 100; and the same with the 100 across blended with a 0.)
    let square = [239, 239, 21, 239, 39, 39, 6];
    assert!(cff2(&[&[239, 139, 140, 16][..], &square[1..]].concat(), 1));
    // Nor where it varies (`fvar`: its weight, 100 to 900) and does not say how its widths do, for
    // which a shaper measures it.
    let subrs = |calls| (1..=10).map(|next| if next < 10 { [next + 32, 29].repeat(calls) } else { vec![139, 1] }).collect::<Vec<_>>();
    let code = [&[32, 29][..], &square].concat();
    let varies = |calls| draws(&font_of(2, [(b"CFF2", self::cff2(&code, 0, &subrs(calls))), (b"fvar", weighs())]), "a");
    assert_eq!((varies(2), varies(20)), (true, false));
}

/// What a glyph costs is counted where its bytes do not say it: its many switches between the ways
/// it varies (CFF2's `vsindex`), over many axes. And a font of more regions and axes than any does not vary.
#[cfg(feature = "text")]
#[test]
fn a_font_of_too_many_axes_does_not_hang() {
    use zuri_core::font::{Font, GlyphId, Tag};
    let drawn = |switches: usize| {
        let square = [239, 239, 21, 239, 39, 39, 6];
        let font = font_of(2, [(b"CFF2", cff2(&[&[139, 15].repeat(switches)[..], &square].concat(), 1, &[])), (b"fvar", weighs())]);
        !Font::new(&font, [(Tag::new(b"wght"), 900.0)]).unwrap().outline(GlyphId::new(1)).is_empty()
    };
    // (Of one axis: each of them 16 steps and its own 2.)
    assert_eq!((drawn(7_000), drawn(8_000)), (true, false));
    // Widths that vary by one region of 100 axes, said once and 1,000 times over.
    let varies = |times: u16| {
        let region = [1, 0, 12 + 8 + 2 * times, 1, 0, 12];
        let store =
            [&words(&region)[..], &words(&[0, 0, times]), &words(&[0]).repeat(times as usize), &words(&[0]), &words(&[100, 1]), &words(&[0; 300])].concat();
        let hvar = [&words(&[1, 0, 0, 20, 0, 0, 0, 0, 0, 0])[..], &store].concat();
        Font::new(&font_of(2, [(b"HVAR", hvar), (b"fvar", weighs())]), []).unwrap().varies
    };
    assert_eq!((varies(1), varies(1_000)), (true, false));
}

/// A shaper asks how large the letter under each mark is: read once, and within what a glyph may be
/// (10,000 of these took half a minute).
#[cfg(feature = "text")]
#[test]
fn marks_on_a_costly_letter_do_not_hang() {
    use zuri_core::text::{layout, Frame, Span};
    let font = font_of(4, [(b"CFF ", calling(20, false))]);
    let text = "a\u{301}".repeat(10_000);
    let frame = Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 1.0, paragraph: 0.0, overflow: 0, nowrap: true };
    let begun = std::time::Instant::now();
    layout(&[Span { font: font[..].into(), text: &text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 }], frame, &[], None);
    assert!(begun.elapsed().as_secs() < 10, "{:?}", begun.elapsed());
}

#[cfg(feature = "text")]
#[test]
fn long_text_is_set_in_a_time_that_grows_with_it() {
    use zuri_core::text::{layout, Span};
    let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
    let set = |text: &str, width: f32, overflow: u32, nowrap: bool| {
        let span = Span { font: font[..].into(), text, size: 16.0, weight: 400.0, axes: ["", ""], spacing: 0.0 };
        let frame = zuri_core::text::Frame { width, height: 0.0, align: 0, vertical: 0, line_height: 1.2, paragraph: 0.0, overflow, nowrap };
        layout(&[span], frame, &[], None).0[0].len()
    };
    // An ellipsis on one long line, and many words on one line: each measured the line anew
    // for every letter, or word (half a second for 32,000 letters; four times that for twice as many).
    // (Four times the text in about four times the time, not sixteen: the least of three goes, so
    // that a slow or a busy machine is no failure.)
    let took = |words: usize, width: f32, overflow: u32, nowrap: bool| {
        let long = "lorem ip ".repeat(words);
        let go = || {
            let begun = std::time::Instant::now();
            assert!(set(&long, width, overflow, nowrap) > 0);
            begun.elapsed()
        };
        (0..3).map(|_| go()).min().unwrap()
    };
    for (width, overflow, nowrap) in [(200.0, 3, true), (1e9, 0, false)] {
        let (short, long) = (took(700, width, overflow, nowrap), took(2_800, width, overflow, nowrap));
        assert!(long < short * 9, "{short:?}, and {long:?} for four times as much");
    }
    assert!(set(&"lorem ip ".repeat(700), 200.0, 3, true) < set("lorem ip lorem ip lorem ip lorem ip lorem", 0.0, 0, true));
}

/// An instance whose one Bind, of a number onto a Node's `x`, goes through a script's `convert`.
#[cfg(scripts)]
fn converting(body: &str) -> Instance {
    let code = serde_json::to_string(&format!("return function() return {{ convert = function(self, n) {body} end }} end")).unwrap();
    play(&load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "f", "code": {code} }}, {{ "type": "Artboard", "width": 10, "height": 10, "children": [
          {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }} ] }},
          {{ "type": "Node", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "script": "f" }} ] }} ] }}"#
    )))
}

#[cfg(scripts)]
#[test]
fn what_a_script_says_is_cut_short() {
    // (A print of one long text many times was copied out whole, past the script's memory
    // limit: gigabytes in one call.)
    let mut inst = converting("local s = string.rep('é', 1000000) print(1, nil, 'two', s, s, s) print(table.unpack(table.create(100, s))) error(s)");
    let said = inst.script_errors();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(said[0].starts_with("print: 1\tnil\ttwo\té") && said.iter().all(|s| s.len() < 4200), "{:?}", said.iter().map(String::len).collect::<Vec<_>>());
}

#[cfg(scripts)]
#[test]
fn a_script_searches_a_long_text_only_where_it_ends_soon() {
    // Each of these looked at every place of one text for the other in one call to C, which
    // the time limit does not see: seconds, and minutes for longer ones.
    for search in ["string.find(a .. a, a .. 'b', 1, true)", "(a .. a):find(a .. 'b', 1, true)", "string.split(a .. a, a .. 'b')"] {
        let mut inst = converting(&format!("local a = string.rep('a', 1000000) local at = {search} return n"));
        let said = inst.script_errors();
        assert!(said.len() == 1 && said[0].contains("too long to look for"), "{search}: {said:?}");
    }
    // (They are as they were otherwise, by a pattern too.)
    let mut inst =
        converting("local i, j, c = ('key=value'):find('(%w+)$', 2) print(i, j, c, ('a,b'):split(',')[2], ('a b'):split(' ')[1], ('x'):find('y')) return n");
    assert_eq!(inst.script_errors(), ["print: 5\t9\tvalue\tb\ta\tnil"]);
}

#[cfg(scripts)]
#[test]
fn what_a_script_draws_is_read_back_within_its_time() {
    let drawing = |draw: &str| {
        let code = serde_json::to_string(&format!("return function() return {{ draw = function(self, r) {draw} end }} end")).unwrap();
        play(&load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "f", "code": {code} }}, {{ "type": "Artboard", "width": 20, "height": 20, "children": [ {{ "type": "ScriptedNode", "script": "f" }} ] }}"#
        )))
    };
    // A long text where a number goes was parsed anew for each number of the path (18 minutes at the most).
    let mut inst = drawing("local p = Path.new() p.cmds = table.create(100000, string.rep('1', 4000000)) r:drawPath(p, Paint.new())");
    let said = inst.script_errors();
    assert!(said.len() == 1 && said[0].contains("a text where a number goes"), "{said:?}");
    // (A short text of a number is one, as Luau has it, and a paint's words are as they were.)
    let mut inst = drawing(
        "local p = Path.new() p:moveTo({ x = '0', y = 10 }) p:lineTo(Vector.xy(20, 10)) local long = string.rep('x', 4000000)
         for i = 1, 100 do r:drawPath(p, { style = long, cap = long, join = long, color = 0, thickness = 1 }) end
         r:drawPath(p, Paint.with({ style = 'stroke', color = 0xffff0000, thickness = '6' }))",
    );
    assert_eq!((inst.script_errors(), [8, 11, 15].map(|y| pixels(&mut inst)(10, y))), (vec![], [[255, 0, 0, 255], [255, 0, 0, 255], [0; 4]]));
}

#[cfg(scripts)]
#[test]
fn a_property_a_script_turned_back_is_heard_by_the_artboard_around() {
    let up = |script: &str| {
        let file = load(&format!(
            r#"{{ "type": "ScriptAsset", "name": "f", "code": "return function() return {{ reverseConvert = function(self, x) return x end }} end" }},
              {{ "type": "Artboard", "width": 10, "height": 10, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "up", "valueType": "number" }} ] }},
                {{ "type": "NestedArtboard", "name": "c", "artboard": "Child", "children": [ {{ "type": "Bind", "source": "up", "into": "n", "direction": "toSource" }} ] }} ] }},
              {{ "type": "Artboard", "name": "Child", "width": 10, "height": 10, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number" }} ] }},
                {{ "type": "Node", "name": "s", "children": [ {{ "type": "Bind", "source": "n", "property": "x", "direction": "toSource"{script} }} ] }},
                {{ "type": "Animation", "name": "a", "fps": 10, "duration": 10, "children": [ {{ "type": "Track", "target": "s", "property": "x", "children": [
                  {{ "type": "Key", "frame": 0, "value": 0 }}, {{ "type": "Key", "frame": 10, "value": 100 }} ] }} ] }} ] }}"#
        ));
        let mut inst = play(&file);
        (0..5).for_each(|_| {
            inst.advance(0.1);
        });
        inst.number("up")
    };
    assert_eq!((up(""), up(r#", "script": "f""#)), (Some(40.0), Some(40.0)));
}

#[cfg(scripts)]
#[test]
fn a_scripted_node_put_off_is_given_the_time_it_missed() {
    let code = &format!(
        "return function() local t = 0 return {{ advance = function(self, s) t += s for i = 1, {OVER_A_MS} do end end,
      draw = function(self, r) print(string.format('%s %.1f', self.who, t)) end }} end"
    );
    let node =
        |who: &str| format!(r#"{{ "type": "ScriptedNode", "script": "f", "children": [ {{ "type": "ScriptInput", "name": "who", "textValue": "{who}" }} ] }}"#);
    let file = load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "f", "code": {} }}, {{ "type": "Artboard", "width": 10, "height": 10, "children": [ {}, {} ] }}"#,
        serde_json::to_string(code).unwrap(),
        node("A"),
        node("B")
    ));
    // (A frame's time for scripts that the first node spends: the second goes every other frame.)
    file.set_script_limits(10_000, 1, 64);
    let mut inst = play(&file);
    inst.script_errors();
    let said: Vec<String> = (0..11)
        .flat_map(|_| {
            inst.advance(0.1);
            inst.script_errors()
        })
        .collect();
    let last = |who: &str| said.iter().rfind(|s| s.contains(who)).and_then(|s| s.rsplit(' ').next()?.parse::<f32>().ok()).unwrap_or(0.0);
    assert!((last("A") - 1.1).abs() < 0.01 && last("B") > 0.95, "{said:?}");
    // And a seek has a frame's time of its own, whatever was spent before: what is nested, all of
    // which counts together, is run by each.
    let nested = load(&format!(
        r#"{{ "type": "ScriptAsset", "name": "f", "code": {} }}, {{ "type": "Artboard", "name": "Row", "width": 10, "height": 10, "children": [ {} ] }},
        {{ "type": "Artboard", "name": "Main", "width": 10, "height": 10, "children": [ {{ "type": "NestedArtboard", "artboard": "Row" }},
          {{ "type": "Animation", "name": "still", "fps": 60, "duration": 60 }} ] }}"#,
        serde_json::to_string(code).unwrap(),
        node("A")
    ));
    nested.set_script_limits(10_000, 1, 64);
    let mut inst = Instance::new(&nested, 1).unwrap();
    assert!(inst.play_animation(0));
    inst.advance(0.1);
    inst.script_errors();
    for at in [0.1, 0.2, 0.3] {
        assert!(inst.seek(at));
        assert_eq!(inst.script_errors().len(), 1, "at {at}");
    }
}
