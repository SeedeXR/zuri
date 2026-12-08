//! End-to-end behaviour of the runtime, driven through the public API with the example
//! scenes: playback, state machines, listeners, data binding, events, settling, goldens.

use std::path::PathBuf;
use std::sync::Arc;
use zuri_core::{format, json, raster, File, Fit, Instance, Pointer, Raster};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(example: &str) -> Arc<File> {
    compile(&std::fs::read_to_string(root().join("examples").join(example)).unwrap())
}

/// JSON source, with `@` paths read from `examples/`, as a loaded file.
fn compile(src: &str) -> Arc<File> {
    let dir = root().join("examples");
    let objects = json::compile(src, &|rel| std::fs::read(dir.join(rel)).map_err(|e| zuri_core::Error(e.to_string()))).unwrap();
    // Go through real bytes so the binary format is on the path of every test.
    File::load(&format::write(&objects, 0).unwrap()).unwrap()
}

fn frame(inst: &mut Instance, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
    inst.render(&mut Raster::default(), &mut px, w, h, view);
    raster::unpremultiply(&mut px);
    px
}

/// Compare against `tests/golden/<name>.png`. Run with `ZURI_BLESS=1` to (re)write goldens.
/// Tolerance absorbs last-bit differences in libm trig between platforms, nothing more.
fn golden(name: &str, w: u32, h: u32, px: &[u8]) {
    // (Shaped, a text may stand a fraction of a pixel elsewhere than Zuri's own kerning puts it:
    // its golden is `{name}_shaped.png` where there is one, blessed only where the two differ.)
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let shaped = dir.join(format!("{name}_shaped.png"));
    let path = if cfg!(feature = "shaping") && shaped.exists() { shaped.clone() } else { dir.join(format!("{name}.png")) };
    if cfg!(feature = "shaping") && std::env::var("ZURI_BLESS").as_deref() == Ok("1") {
        // (And one no longer needed, the two alike again, goes.)
        if differs(&dir.join(format!("{name}.png")), name, w, h, px) * 2000 >= px.len() {
            write_png(&shaped, w, h, px);
        } else {
            let _ = std::fs::remove_file(&shaped);
        }
        return;
    }
    if std::env::var("ZURI_BLESS").as_deref() == Ok("1") {
        write_png(&path, w, h, px);
        return;
    }
    let off = differs(&path, name, w, h, px);
    assert!(off * 2000 < px.len(), "{name}: {off} channel values differ from the golden by more than 3");
}

fn write_png(path: &std::path::Path, w: u32, h: u32, px: &[u8]) {
    let mut enc = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(path).unwrap()), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(px).unwrap();
}

/// How many channel values of `px` differ from the golden at `path` by more than 3.
fn differs(path: &std::path::Path, name: &str, w: u32, h: u32, px: &[u8]) -> usize {
    let mut reader =
        png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap_or_else(|_| panic!("missing golden {name}.png; run with ZURI_BLESS=1"))))
            .read_info()
            .unwrap();
    let mut want = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut want).unwrap();
    assert_eq!((info.width, info.height), (w, h), "{name}: size changed");
    px.iter().zip(&want).filter(|(a, b)| a.abs_diff(**b) > 3).count()
}

fn alpha_sum(px: &[u8]) -> u64 {
    px.chunks(4).map(|p| p[3] as u64).sum()
}

#[test]
fn animation_plays_loops_and_matches_golden() {
    let file = load("hello.json");
    let mut inst = Instance::new(&file, 0).unwrap();
    assert_eq!(inst.animation_names(), ["bounce"]);
    assert_eq!((inst.width(), inst.height()), (400.0, 300.0));
    assert!(inst.play_animation(0) && !inst.play_animation(9));

    assert!(inst.advance(0.0));
    golden("hello_t0", 400, 300, &frame(&mut inst, 400, 300));
    let ball = file.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("ball")).unwrap() as u32;
    let y = |inst: &Instance| inst.world_matrix(ball).unwrap().ty;
    assert_eq!(y(&inst), 90.0);
    // 64 steps of 1/64 s sum to exactly one second in binary floating point.
    for _ in 0..64 {
        assert!(inst.advance(1.0 / 64.0), "a looping animation never settles");
    }
    assert!((y(&inst) - 210.0).abs() < 0.01, "end of the pingpong leg, got {}", y(&inst));
    golden("hello_t1", 400, 300, &frame(&mut inst, 400, 300));
    for _ in 0..64 {
        inst.advance(1.0 / 64.0);
    }
    assert!((y(&inst) - 90.0).abs() < 0.01, "pingpong returns, got {}", y(&inst));
}

#[test]
fn rendering_is_deterministic_and_scale_independent() {
    let file = load("hello.json");
    let mut a = Instance::new(&file, 0).unwrap();
    let mut b = Instance::new(&file, 0).unwrap();
    for inst in [&mut a, &mut b] {
        inst.autoplay();
        inst.advance(0.4);
    }
    assert_eq!(frame(&mut a, 200, 150), frame(&mut b, 200, 150));
    // Twice the resolution covers ~4x the pixels: vector content, not a scaled bitmap.
    let (small, big) = (alpha_sum(&frame(&mut a, 200, 150)), alpha_sum(&frame(&mut a, 400, 300)));
    assert!((big as f64 / small as f64 - 4.0).abs() < 0.02, "{small} vs {big}");
}

#[test]
fn state_machine_listeners_binding_events_and_settling() {
    let file = load("button.json");
    let mut inst = Instance::new(&file, 0).unwrap();
    assert_eq!(inst.state_machine_names(), ["Button"]);
    inst.autoplay();
    let body = file.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("body")).unwrap() as u32;
    let scale = |inst: &Instance| inst.world_matrix(body).unwrap().a;
    let run = |inst: &mut Instance, secs: f32| {
        let mut active = false;
        for _ in 0..(secs * 60.0) as u32 {
            active = inst.advance(1.0 / 60.0);
        }
        active
    };

    assert!(inst.advance(0.0), "first frame always draws");
    frame(&mut inst, 320, 160); // establishes the view that pointer input is mapped through
    assert!(!run(&mut inst, 0.5), "idle button settles: nothing to redraw");
    assert_eq!(scale(&inst), 1.0);
    golden("button_idle", 320, 160, &frame(&mut inst, 320, 160));

    // Hover: listener sets the bool, the transition cross-fades over 0.15 s.
    inst.pointer(Pointer::Move, 160.0, 80.0);
    assert_eq!(inst.number("hover"), Some(1.0));
    inst.advance(0.075);
    assert!(scale(&inst) > 1.02 && scale(&inst) < 1.04, "half-way through the blend, got {}", scale(&inst));
    run(&mut inst, 0.5);
    assert!((scale(&inst) - 1.06).abs() < 1e-4);

    // Press + release inside = click: fires the trigger, bumps the counter, emits the event once.
    inst.pointer(Pointer::Down, 160.0, 80.0);
    run(&mut inst, 0.3);
    assert!((scale(&inst) - 0.95).abs() < 1e-4);
    inst.pointer(Pointer::Up, 160.0, 80.0);
    assert_eq!(inst.number("clicks"), Some(1.0));
    run(&mut inst, 1.0);
    assert_eq!(inst.take_events(), ["clicked"], "one click, one event");
    assert!(inst.take_events().is_empty());
    golden("button_checked", 320, 160, &frame(&mut inst, 320, 160));

    // Press inside, release outside = no click.
    inst.pointer(Pointer::Down, 160.0, 80.0);
    inst.pointer(Pointer::Move, 5.0, 5.0);
    inst.pointer(Pointer::Up, 5.0, 5.0);
    assert_eq!(inst.number("clicks"), Some(1.0));
    assert_eq!(inst.number("hover"), Some(0.0));
    run(&mut inst, 1.0);
    assert_eq!(scale(&inst), 1.0);

    // Data binding: the host recolors the button through the view model.
    let before = frame(&mut inst, 320, 160);
    assert!(inst.set_color("accent", 0xffff3366) && !inst.set_color("nope", 0));
    assert!(inst.advance(0.0), "a property change requests a redraw");
    let after = frame(&mut inst, 320, 160);
    let centre = (80 * 320 + 100) * 4;
    assert_eq!(&before[centre..centre + 3], [0x4f, 0x7c, 0xff]);
    assert_eq!(&after[centre..centre + 3], [0xff, 0x33, 0x66]);
    assert!(!run(&mut inst, 0.2), "and then it settles again");

    // Host-fired trigger behaves like a click on the check layer.
    assert!(inst.fire("pulse"));
    run(&mut inst, 0.1);
    assert_eq!(inst.take_events().len(), 0, "on -> off does not emit");
}

#[test]
fn text_lays_out_binds_and_animates_weight() {
    let file = load("text.json");
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    // Frame 0 of "rise": the title is transparent, only the body text shows.
    let start = frame(&mut inst, 400, 200);
    for _ in 0..64 {
        inst.advance(1.0 / 64.0);
    }
    let settled = frame(&mut inst, 400, 200);
    golden("text_settled", 400, 200, &settled);
    assert!(settled != start);
    assert!(!inst.advance(0.1), "a finished one-shot animation settles");
    let ink = |px: &[u8]| px.chunks(4).filter(|p| p[1] > 0x80).count(); // bright pixels = glyph ink

    // Data binding rewrites the text; more characters, more ink.
    assert!(inst.set_string("title", "Zuri Zuri"));
    assert!(inst.advance(0.0));
    let longer = frame(&mut inst, 400, 200);
    assert!(ink(&longer) > ink(&settled) + 500, "{} vs {}", ink(&longer), ink(&settled));
    assert_eq!(inst.string("title"), Some("Zuri Zuri"));
}

#[test]
fn text_keeps_to_its_box() {
    // A text at (20, 20) on an artboard of 300 by 200, in size 20: `how` is the rest of the Text.
    let ink = |how: &str, text: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "{text}", "size": 20, "x": 20, "y": 20, {how} "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.advance(0.0);
        let px = frame(&mut inst, 300, 200);
        // Where there is ink, from the Text's corner: [left, top, right, bottom], and how much of it.
        let inked: Vec<(i32, i32)> =
            (0..200).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|(x, y)| px[((y * 300 + x) * 4 + 3) as usize] > 0x80).collect();
        let reach = |of: fn(&(i32, i32)) -> i32| (inked.iter().map(of).min().unwrap_or(0) - 20, inked.iter().map(of).max().unwrap_or(0) - 20);
        let ((left, right), (top, bottom)) = (reach(|at| at.0), reach(|at| at.1));
        ([left, top, right, bottom], inked.len())
    };
    let words = "one two three four five six seven eight";
    // In a box 100 wide the words take several lines, well below 50; 24 a line.
    let (whole, all) = ink(r#""width": 100,"#, words);
    assert!(whole[2] <= 100 && whole[3] > 90, "{whole:?}");
    // In a box 62 tall: `hidden` leaves out the lines that do not fit whole (two stay);
    // `clipped` cuts the third off at the box; `ellipsis` is `hidden` with the last
    // line ending in one; `fit` sets it all smaller until it is all in the box.
    let boxed = |overflow: &str| ink(&format!(r#""width": 100, "height": 62, "overflow": "{overflow}","#), words);
    let (visible, hidden, clipped, ellipsis, fit) = (boxed("visible"), boxed("hidden"), boxed("clipped"), boxed("ellipsis"), boxed("fit"));
    assert_eq!(visible, (whole, all));
    assert!(hidden.0[3] < 48 && hidden.1 < all / 2, "{hidden:?}");
    assert!((60..=62).contains(&clipped.0[3]) && clipped.1 > hidden.1 && clipped.1 < all, "{clipped:?} {hidden:?}");
    assert!(ellipsis.0[3] < 48 && ellipsis.0[2] <= 100 && ellipsis.1 != hidden.1, "{ellipsis:?} {hidden:?}");
    assert!(fit.0[3] <= 62 && fit.0[2] <= 100 && fit.1 > hidden.1 / 2 && fit.0[3] > 45, "{fit:?}");
    // A line that is not broken runs out of its box, unless it ends in an ellipsis there.
    let (long, short) = (ink(r#""width": 100, "noWrap": true,"#, words), ink(r#""width": 100, "noWrap": true, "overflow": "ellipsis","#, words));
    assert!(long.0[2] > 200 && long.0[3] < 24 && (80..=100).contains(&short.0[2]), "{long:?} {short:?}");
    // Where the lines are in a box taller than they are: 80 further down at its bottom, 40 in its middle.
    let down = |more: &str| ink(&format!(r#""height": 104, {more}"#), "one").0[1];
    assert_eq!([down(r#""verticalAlign": "middle","#) - down(""), down(r#""verticalAlign": "bottom","#) - down("")], [40, 80]);
    // More room after each letter (two gaps in three letters), and after a paragraph.
    let (tight, loose) = (ink("", "one").0, ink(r#""letterSpacing": 5,"#, "one").0);
    assert_eq!((loose[2] - tight[2], loose[0] - tight[0]), (10, 0));
    // (After a paragraph, and not after each of its lines.)
    let (near, far) = (ink(r#""width": 100,"#, "one two three four\\none").0, ink(r#""width": 100, "paragraphSpacing": 10,"#, "one two three four\\none").0);
    assert_eq!(far[3] - near[3], 10);
    // A box with no height leaves nothing out; one too short for a line keeps its first; and
    // a line that is not broken is set smaller until it is no wider than the box.
    assert_eq!(ink(r#""width": 100, "overflow": "hidden","#, words), (whole, all));
    assert!(ink(r#""width": 100, "height": 10, "overflow": "hidden","#, words).1 > 100);
    let narrow = ink(r#""width": 100, "height": 62, "noWrap": true, "overflow": "fit","#, words).0;
    assert!((90..=100).contains(&narrow[2]) && narrow[3] < 10, "{narrow:?}");
    // Its box is what a Layout gives it room for: with a height, that.
    let after = |how: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [ {{ "type": "Layout", "flow": "column", "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "one", "size": 20, {how} "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }},
                {{ "type": "Shape", "name": "after", "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }} ] }} ] }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.advance(0.0);
        let obj = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("after")).unwrap() as u32;
        inst.bounds(obj).unwrap()[1]
    };
    assert_eq!([after(""), after(r#""height": 80,"#)], [24.0, 80.0]);
    // What is cut off at the box takes no room beyond it: in a row, what comes after a text 30 wide is 30 along.
    let beside = |how: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [ {{ "type": "Layout", "flow": "row", "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "one two three", "size": 20, "width": 30, "height": 24, "noWrap": true, {how} "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }},
                {{ "type": "Shape", "name": "after", "children": [ {{ "type": "Rectangle", "width": 10, "height": 10 }} ] }} ] }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.advance(0.0);
        let obj = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("after")).unwrap() as u32;
        inst.bounds(obj).unwrap()[0]
    };
    assert!(beside("") > 100.0 && beside(r#""overflow": "clipped","#) == 30.0, "{} {}", beside(""), beside(r#""overflow": "clipped","#));
    // A box just as tall as its lines holds them all: three of 19.2 in one written as 57.6.
    let exact = |how: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "one\ntwo\nsix", "size": 16, {how} "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.advance(0.0);
        frame(&mut inst, 300, 200)
    };
    assert!(exact("") == exact(r#""height": 57.6, "overflow": "hidden","#) && exact("") == exact(r#""height": 57.6, "overflow": "fit","#));
    // With a height and no width, what is left out shows by an ellipsis all the same, and
    // what is cut off is cut off below only.
    let (tall, short, dotted, sliced) = (
        ink("", "one\\none"),
        ink(r#""height": 30, "overflow": "hidden","#, "one\\none"),
        ink(r#""height": 30, "overflow": "ellipsis","#, "one\\none"),
        ink(r#""height": 38, "overflow": "clipped","#, "one\\none"),
    );
    assert!(short.1 * 2 == tall.1 && dotted.1 > short.1 && dotted.0[2] > short.0[2] && dotted.0[3] == short.0[3], "{tall:?} {short:?} {dotted:?}");
    assert!((36..=38).contains(&sliced.0[3]) && sliced.0[2] == tall.0[2] && sliced.1 > short.1 && sliced.1 < tall.1, "{sliced:?}");
    // Every line too wide for the box ends in an ellipsis, not the last alone.
    let both = ink(r#""width": 100, "noWrap": true, "overflow": "ellipsis","#, "one two three four five\\nsix");
    assert!((80..=100).contains(&both.0[2]) && both.0[3] > 30, "{both:?}");
    // Justified, a line that its paragraph goes on after is as wide as the box, by its
    // spaces, as Rive's; the last is set from the left (one alone, and one an ellipsis ends, too).
    let (left, justified) = (ink(r#""width": 150,"#, words), ink(r#""width": 150, "align": "justify","#, words));
    assert!(
        left.0[2] < 140 && (147..=150).contains(&justified.0[2]) && left.1.abs_diff(justified.1) < 20 && left.0[3] == justified.0[3],
        "{left:?} {justified:?}"
    );
    assert_eq!(ink(r#""width": 150, "align": "justify","#, "one two"), ink(r#""width": 150,"#, "one two"));
    let cut = r#""width": 150, "height": 24, "overflow": "ellipsis","#;
    assert_eq!(ink(&format!(r#"{cut} "align": "justify","#), words), ink(cut, words));
    // (A line a newline ends is a paragraph's last; the last line kept where the rest is
    // left out is not, and stretches.)
    assert_eq!(ink(r#""width": 150, "align": "justify","#, "one two\\nthree four"), ink(r#""width": 150,"#, "one two\\nthree four"));
    // (A line that a wrap ends in a space (two after "three") stretches to its last letter;
    // with letters spaced 4 apart, as Rive's, that letter's spacing is left at its end.)
    let spaced = ink(r#""width": 150, "align": "justify","#, "one two three  four");
    // (And its box reaches no further than its last letter for that space: a node held to
    // the box's right edge stands at the box's 150.)
    let file = compile(
        r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
          { "type": "Artboard", "width": 300, "height": 200, "children": [
            { "type": "Text", "name": "t", "asset": "Outfit", "text": "one two three  four", "size": 20, "x": 20, "y": 20, "width": 150, "align": "justify", "children": [ { "type": "Fill", "color": "#ffffff" } ] },
            { "type": "Node", "name": "pin", "children": [ { "type": "Constraint", "constrain": "transform", "target": "t", "originX": 1, "originY": 0 } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let pin = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("pin")).unwrap() as u32;
    assert!((inst.world_matrix(pin).unwrap().tx - 170.0).abs() < 0.01, "{}", inst.world_matrix(pin).unwrap().tx);
    let apart = ink(r#""width": 150, "align": "justify", "letterSpacing": 4,"#, words);
    assert!((147..=150).contains(&spaced.0[2]) && (143..=146).contains(&apart.0[2]), "{spaced:?} {apart:?}");
    let kept = ink(r#""width": 150, "height": 24, "overflow": "hidden", "align": "justify","#, words);
    assert!((147..=150).contains(&kept.0[2]), "{kept:?}");
    // The room after the last letter of a line is not the line's: set to the right, it ends where it did.
    let right = |how: &str| ink(&format!(r#""width": 100, "align": "right", {how}"#), "one").0;
    assert_eq!((right(r#""letterSpacing": 5,"#)[2], right("")[0] - right(r#""letterSpacing": 5,"#)[0]), (right("")[2], 10));
    // A font's other axes (`axes`, four letters and a number each) are set after its
    // weight: `wght 900` makes a text of weight 100 as heavy as one of 900.
    let heavy = ink(r#""weight": 900,"#, "Zuri").1;
    assert_eq!(ink(r#""weight": 100, "axes": "wght 900","#, "Zuri").1, heavy);
    assert!(ink(r#""weight": 100,"#, "Zuri").1 < heavy);
    // A Run's axes are set over its Text's, but for the Text's `wght`: a Run of weight 100
    // in a Text whose axes say `wght 900` stays light.
    let source = |axes: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [
                {{ "type": "Text", "asset": "Outfit", "x": 20, "y": 20, "axes": "{axes}", "children": [
                  {{ "type": "Run", "text": "Zuri", "size": 20, "weight": 100 }}, {{ "type": "Fill", "color": "#ffffff" }} ] }} ] }} ] }}"##
        )
    };
    let mut inst = Instance::new(&compile(&source("wght 900")), 0).unwrap();
    inst.advance(0.0);
    let inked = frame(&mut inst, 300, 200).chunks(4).filter(|px| px[3] > 0x80).count();
    assert!(inked < heavy, "{inked} against {heavy}");
    // (A tag that is no four letters, or one with no number, is refused when the file loads.)
    for wrong in ["opsz slnt -10", "optical 14", "opsz 14 slnt", "opsz 14, slnt -10"] {
        let dir = root().join("examples");
        let objects = json::compile(&source(wrong), &|rel| std::fs::read(dir.join(rel)).map_err(|e| zuri_core::Error(e.to_string()))).unwrap();
        let refused = File::load(&format::write(&objects, 0).unwrap()).map(|_| ()).unwrap_err().0;
        assert!(refused.contains("`axes` takes"), "{refused}");
    }
}

#[test]
fn text_runs_are_one_text_in_several_styles() {
    // `plain` is one text; `rich` says the same in Runs (`runs`), painted by `paints`.
    let source = |rich: &str, paints: &str, runs: &str| {
        format!(
            r##"{{ "zuri": 1, "children": [
              {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 140, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "who", "valueType": "string", "value": "world" }} ] }},
                {{ "type": "Text", "name": "plain", "asset": "Outfit", "text": "Hello world", "size": 20, "x": 10, "y": 10, "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }},
                {{ "type": "Text", "name": "rich", "asset": "Outfit", "x": 10, "y": 50, {rich} "children": [ {{ "type": "Fill", "color": "#ffffff" }} {paints}, {runs} ] }} ] }} ] }}"##
        )
    };
    let scene = |rich: &str, runs: &str| compile(&source(rich, "", runs));
    // A Run in size 20; `more` is the rest of its JSON.
    let run = |text: &str, more: &str| format!(r##"{{ "type": "Run", "text": "{text}", "size": 20 {more} }}"##);
    let red = r##", "name": "accent", "children": [ { "type": "Fill", "color": "#ff0000" } ]"##;
    let play = |file: &Arc<File>| {
        let mut inst = Instance::new(file, 0).unwrap();
        inst.autoplay();
        inst.advance(0.0);
        inst
    };
    // The box of a Text or a Run, relative to where the Text is.
    let size = |inst: &Instance, name: &str| {
        let obj = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32;
        let (b, at) = (inst.bounds(obj).unwrap(), inst.world_matrix(obj).unwrap());
        [b[0] - at.tx, b[1] - at.ty, b[2] - at.tx, b[3] - at.ty].map(|v| (v * 100.0).round() / 100.0)
    };
    let pure = |px: &[u8], want: [u8; 3]| {
        (0..300usize).filter(|x| (50..90usize).any(|y| px[(y * 300 + x) * 4..][..4] == [want[0], want[1], want[2], 255])).collect::<Vec<_>>()
    };

    // Split into Runs (set in the Text's font, as they name none), the text is set
    // exactly as it was in one piece.
    let mut inst = play(&scene("", &format!("{}, {}", run("Hello ", ""), run("world", red))));
    assert_eq!(size(&inst, "rich"), size(&inst, "plain"));
    // A Run with a Fill of its own is painted by it; the others by the Text's.
    let px = frame(&mut inst, 300, 140);
    let (white, reds) = (pure(&px, [255, 255, 255]), pure(&px, [255, 0, 0]));
    assert!(white.len() > 20 && reds.len() > 20 && white.last() < reds.first(), "white then red: {white:?} {reds:?}");
    // A Run has a box of its own (the editor draws it around a selected Run).
    let (accent, whole) = (size(&inst, "accent"), size(&inst, "rich"));
    assert!(accent[0] > 40.0 && accent[2] == whole[2], "{accent:?} in {whole:?}");
    // Its paints go on top of the Text's: a wide outline on the rest of the text does
    // not run over it.
    let reds_under = |stroke: &str| {
        let file = compile(&source("", stroke, &format!("{}, {}", run("Hello", ""), run("world", red))));
        let px = frame(&mut play(&file), 300, 140);
        px.chunks(4).filter(|p| **p == [255, 0, 0, 255]).count()
    };
    let (outlined, bare) = (reds_under(r##", { "type": "Stroke", "color": "#ffffff", "thickness": 10 }"##), reds_under(""));
    assert!(bare > 50 && outlined == bare, "{outlined} vs {bare}");

    // Lines wrap between and inside Runs, and a line is as tall as its largest Run.
    let line = whole[3];
    let wrapped = size(&play(&scene(r#""width": 60,"#, &format!("{}, {}", run("Hello ", ""), run("world", red)))), "rich");
    assert!(wrapped[3] > line + 20.0 && wrapped[2] < 70.0, "{wrapped:?}");
    let big = r##"{ "type": "Run", "name": "big", "text": "world", "size": 40 }"##;
    let tall = size(&play(&scene("", &format!("{}, {big}", run("Hello ", "")))), "rich");
    assert!(tall[3] > line + 10.0 && tall[2] > whole[2] + 20.0, "{tall:?}");

    // A line cut short inside a Run ends in an ellipsis of that Run's size, whatever came after it.
    let cut = |runs: &str| frame(&mut play(&scene(r#""width": 100, "noWrap": true, "overflow": "ellipsis","#, runs)), 300, 140);
    let small = r##"{ "type": "Run", "text": " and more", "size": 8 }"##;
    assert!(cut(&run("Hello wide world", "")) == cut(&format!("{}, {small}", run("Hello wide world", ""))));

    // A Run's text can be bound and its size animated; the Text is laid out again around it.
    let bound = run("world", r#", "children": [ { "type": "Bind", "source": "who", "property": "text" } ]"#);
    let mut inst = play(&scene("", &format!("{}, {bound}", run("Hello ", ""))));
    let before = size(&inst, "rich");
    assert_eq!(before, size(&inst, "plain"));
    frame(&mut inst, 300, 140);
    inst.set_string("who", "everybody");
    inst.advance(0.0);
    assert!(size(&inst, "rich")[2] > before[2] + 20.0);
    let grow = r##"{ "type": "Animation", "name": "grow", "children": [ { "type": "Track", "target": "accent", "property": "size", "children": [
        { "type": "Key", "frame": 0, "value": 20 }, { "type": "Key", "frame": 60, "value": 40 } ] } ] }, { "type": "Text", "name": "rich""##;
    let animated = source("", "", &format!("{}, {}", run("Hello ", ""), run("world", red))).replacen(r#"{ "type": "Text", "name": "rich""#, grow, 1);
    let mut inst = play(&compile(&animated));
    assert_eq!(size(&inst, "rich"), before);
    frame(&mut inst, 300, 140);
    inst.advance(1.0);
    assert!(size(&inst, "rich")[2] > before[2] + 20.0, "the animated Run grew");

    // Lines of a text in one size are where they always were: line n at n * size *
    // lineHeight below the first, to the last bit (not n additions of size * lineHeight).
    let bottom = |lines: usize| {
        let text = vec!["H"; lines].join("\\n");
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 100, "height": 400, "children": [
                {{ "type": "Text", "name": "t", "asset": "Outfit", "text": "{text}", "size": 12, "lineHeight": 1.4 }} ] }} ] }}"##
        ));
        let inst = play(&file);
        inst.bounds(inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("t")).unwrap() as u32).unwrap()[3]
    };
    assert_eq!(bottom(12), bottom(1) + 11.0f32 * 12.0 * 1.4);
}

#[test]
fn letters_are_kerned_with_the_fonts_own_pairs() {
    // The box of a Text set in Outfit at size 50; `more` is the rest of its JSON.
    let bounds = |text: &str, more: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 400, "height": 200, "children": [
                {{ "type": "Text", "name": "t", "asset": "Outfit", "text": "{text}", "size": 50 {more} }} ] }} ] }}"##
        ));
        let inst = Instance::new(&file, 0).unwrap();
        inst.bounds(inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("t")).unwrap() as u32).unwrap()
    };
    let width = |text: &str, more: &str| bounds(text, more)[2] - bounds(text, more)[0];
    // The same six letters in two orders: only the pairs differ, and the first and last
    // letter are the same, so without kerning both are exactly as wide.
    let (apart, tucked) = (width("AAAVVV", ""), width("AVAVAV", ""));
    assert!(tucked < apart - 5.0, "A and V tuck under each other: {tucked} vs {apart}");
    // Kerning carries across Runs in the same font at the same size, and only those.
    let runs = |first: u32| format!(r#", "children": [ {{ "type": "Run", "text": "AVA", "size": {first} }}, {{ "type": "Run", "text": "VAV", "size": 50 }} ]"#);
    assert_eq!(width("", &runs(50)), tucked);
    // How far the small letters move the large ones: twice as far at twice their size,
    // which a kerning between the two sizes would add a constant to.
    let pen = |size: u32| bounds("", &runs(size))[2] - bounds("VAV", "")[2];
    assert!(pen(5) > 5.0 && (pen(10) - 2.0 * pen(5)).abs() < 0.01, "{} and {}", pen(5), pen(10));
    // A line ends where its last letter ends: the kerning against the space that wrapping
    // dropped does not count (Outfit kerns A against a space).
    let right = r#", "width": 120, "align": "right""#;
    assert_eq!(bounds("VA VA", right)[2], bounds("VA", right)[2]);
}

#[test]
fn text_follows_the_outline_of_a_shape() {
    // "AVATAR" at size 20, flat (`flat`) and set along `line`, a Shape at (30, 100); `more` is the Text's JSON.
    let scene = |d: &str, more: &str, extra: &str| {
        compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 300, "children": [
                {{ "type": "Shape", "name": "line", "x": 30, "y": 100, "children": [ {{ "type": "Path", "d": "{d}" }} ] }},
                {{ "type": "Text", "name": "flat", "asset": "Outfit", "text": "AVATAR", "size": 20, "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }},
                {{ "type": "Text", "name": "bent", "asset": "Outfit", "text": "AVATAR", "size": 20, "follow": "line" {more}, "children": [ {{ "type": "Fill", "color": "#ffffff" }} ] }}
                {extra} ] }} ] }}"##
        ))
    };
    let play = |file: &Arc<File>| {
        let mut inst = Instance::new(file, 0).unwrap();
        inst.autoplay();
        inst.advance(0.0);
        inst
    };
    let bounds = |inst: &Instance, name: &str| {
        let b = inst.bounds(inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32).unwrap();
        b.map(|v| (v * 10.0).round() / 10.0)
    };
    let size = |b: [f32; 4]| (b[2] - b[0], b[3] - b[1]);

    // Along a straight line to the right the text is as it is flat, with its baseline
    // on the line: where the line starts, and no letter below it (none has a descender).
    let inst = play(&scene("M0 0 L200 0", "", ""));
    let (flat, bent) = (bounds(&inst, "flat"), bounds(&inst, "bent"));
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 0.11 && (a.1 - b.1).abs() < 0.11;
    assert!(near(size(bent), size(flat)) && bent[3] == 100.0, "{bent:?} vs {flat:?}");
    assert!((bent[0] - 30.0 - flat[0]).abs() < 0.11, "{bent:?}");
    // Along a line going down, it reads downward: as tall as it was wide.
    let down = bounds(&play(&scene("M0 0 L0 200", "", "")), "bent");
    assert!((size(down).1 - size(flat).0).abs() < 0.11 && (size(down).0 - size(flat).1).abs() < 0.11 && down[1] >= 100.0, "{down:?}");

    // `position` is where the text starts; with `align` it is where the text is centered or ends.
    let at = |more: &str| bounds(&play(&scene("M0 0 L200 0", more, "")), "bent");
    assert!((at(r#", "position": 0.5"#)[0] - bent[0] - 100.0).abs() < 0.11);
    let centered = at(r#", "position": 0.5, "align": "center""#);
    assert!(((centered[0] + centered[2]) / 2.0 - 130.0).abs() < 1.0, "{centered:?}");
    assert!((at(r#", "position": 0.5, "align": "right""#)[2] - 130.0).abs() < 1.5);
    // A text on a line has no box: what it says of one is not looked at, and nothing of it is cut off.
    assert_eq!(at(r#", "width": 30, "height": 100, "verticalAlign": "bottom", "overflow": "ellipsis""#), bent);
    let drawn = |more: &str| frame(&mut play(&scene("M0 0 L200 0", more, "")), 300, 300);
    assert!(drawn("") == drawn(r#", "width": 30, "height": 10, "overflow": "clipped""#));
    // Letters that fall off the end of an open path are not drawn; round a closed one they go on.
    let short = bounds(&play(&scene("M0 0 L30 0", "", "")), "bent");
    assert!(size(short).0 < size(flat).0 * 0.6 && short[2] <= 60.0, "{short:?}");
    let square = "M0 0 L40 0 L40 40 L0 40 Z";
    let (once, again) = (bounds(&play(&scene(square, "", "")), "bent"), bounds(&play(&scene(square, r#", "position": 1.25"#, "")), "bent"));
    assert!(size(once).1 > 30.0, "it turned the corner: {once:?}");
    assert_eq!(bounds(&play(&scene(square, r#", "position": 0.25"#, "")), "bent"), again, "a closed outline wraps");

    // `position` wraps round a closed outline however far it has been animated.
    assert_eq!(size(bounds(&play(&scene(square, r#", "position": 1000000.25"#, "")), "bent")), size(again));

    // The text goes where the outline goes (nothing of the Text itself changes here).
    let moving = r##", { "type": "Animation", "name": "go", "children": [ { "type": "Track", "target": "line", "property": "y", "children": [
        { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 60, "value": 200 } ] } ] }"##;
    let mut inst = play(&scene("M0 0 L200 0", "", moving));
    let before = bounds(&inst, "bent");
    frame(&mut inst, 300, 300);
    inst.advance(1.0);
    assert_eq!((before[3], bounds(&inst, "bent")[3]), (0.0, 200.0));

    // Round a curve a letter turns smoothly, not in the steps of the flattened outline:
    // a little further along, it has turned a little.
    let ring = |position: f32| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 300, "children": [
                {{ "type": "Shape", "name": "ring", "x": 150, "y": 150, "children": [ {{ "type": "Ellipse", "width": 150, "height": 150 }} ] }},
                {{ "type": "Text", "name": "bent", "asset": "Outfit", "text": "I", "size": 20, "follow": "ring", "position": {position} }} ] }} ] }}"##
        ));
        bounds(&play(&file), "bent")
    };
    let widths: Vec<f32> = (0..30).map(|i| size(ring(0.03 + 0.002 * i as f32)).0).collect();
    let steps: Vec<f32> = widths.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
    assert!(steps.iter().all(|step| (0.05..0.25).contains(step)), "an I leans over steadily, without stalling or jumping: {steps:?}");

    // Mirrored, the text stays on its side of the line: above it, the right way up.
    let flipped = |shape: &str, text: &str| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 300, "children": [
                {{ "type": "Shape", "name": "line", "x": 150, "y": 100 {shape}, "children": [ {{ "type": "Path", "d": "M-100 0 L100 0" }} ] }},
                {{ "type": "Text", "name": "bent", "asset": "Outfit", "text": "AVATAR", "size": 20, "x": 150 {text}, "follow": "line" }} ] }} ] }}"##
        ));
        bounds(&play(&file), "bent")
    };
    let plain = flipped("", "");
    assert_eq!((plain[1], plain[3]), (86.1, 100.0));
    for (shape, text) in [(r#", "scaleX": -1"#, ""), ("", r#", "scaleX": -1"#), (r#", "scaleX": -1"#, r#", "scaleX": -1"#)] {
        let b = flipped(shape, text);
        assert!((b[1], b[3]) == (86.1, 100.0) && (size(b).0 - size(plain).0).abs() < 0.11, "{shape} {text}: {b:?}");
    }

    // An outline with no length has nothing to stand on: no text, not flat text elsewhere.
    let nothing = |d: &str, more: &str| {
        let inst = play(&scene(d, more, ""));
        inst.bounds(inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("bent")).unwrap() as u32)
    };
    assert_eq!(nothing("M0 0 L0 0", ""), None);
    assert_eq!(nothing("M0 0 L200 0", r#", "scaleX": 0"#), None, "a Text scaled to nothing");
}

#[test]
fn modifiers_change_some_of_the_letters_of_a_text() {
    // A text at (20, 60) in size 20 with room between its letters; `inside` is its
    // children after the Fill, `how` the rest of the Text, `extra` what else is on the artboard.
    let scene = |text: &str, how: &str, inside: &str, extra: &str| {
        compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [
                {{ "type": "Text", "name": "said", "asset": "Outfit", "text": "{text}", "size": 20, "letterSpacing": 4, "x": 20, "y": 60, {how}
                  "children": [ {{ "type": "Fill", "color": "#ffffff" }} {inside} ] }} {extra} ] }} ] }}"##
        ))
    };
    // The letters as they are drawn, from the left: each stretch of columns with ink in
    // it, as [its left, its top, its bottom, its strongest ink].
    let letters = |inst: &mut Instance| {
        let px = frame(inst, 300, 200);
        let ink = |x: usize, y: usize| px[(y * 300 + x) * 4 + 3] as i32;
        let (mut found, mut open): (Vec<[i32; 4]>, bool) = (Vec::new(), false);
        for x in 0..300 {
            let rows: Vec<usize> = (0..200).filter(|y| ink(x, *y) > 0x30).collect();
            let (Some(top), Some(bottom)) = (rows.first().map(|y| *y as i32), rows.last().map(|y| *y as i32)) else {
                open = false;
                continue;
            };
            let strongest = rows.iter().map(|y| ink(x, *y)).max().unwrap();
            match found.last_mut().filter(|_| open) {
                Some(last) => *last = [last[0], last[1].min(top), last[2].max(bottom), last[3].max(strongest)],
                None => found.push([x as i32, top, bottom, strongest]),
            }
            open = true;
        }
        found
    };
    let shown = |text: &str, how: &str, inside: &str| {
        let mut inst = Instance::new(&scene(text, how, inside, ""), 0).unwrap();
        inst.advance(0.0);
        letters(&mut inst)
    };
    let modifier = |more: &str| format!(r##", {{ "type": "Modifier", "name": "wave" {more} }}"##);
    // How far down each letter is from where it is without the Modifier.
    let plain = shown("HHHH", "", "");
    assert_eq!(plain.len(), 4, "{plain:?}");
    // A Range counts its own `units` where it says them (Rive's ranges each count their own):
    // the second word of two, not the second letter.
    let spaced = shown("HH HH", "", "");
    let gone = |units: &str| {
        let ranged = modifier(&format!(
            r#", "units": "letters", "end": 0, "opacity": 0, "children": [ {{ "type": "Range", {units} "byIndex": true, "start": 1, "end": 2 }} ]"#
        ));
        let seen: Vec<i32> = shown("HH HH", "", &ranged).iter().map(|l| l[0]).collect();
        (0..4).filter(|i| !seen.contains(&spaced[*i][0])).collect::<Vec<_>>()
    };
    assert_eq!((gone(r#""units": "words","#), gone("")), (vec![2, 3], vec![1]));
    // (As they are now: bound, letters (1), then words (2).)
    let bound = modifier(
        r#", "units": "letters", "end": 0, "opacity": 0, "children": [ { "type": "Range", "byIndex": true, "start": 1, "end": 2,
          "children": [ { "type": "Bind", "source": "u", "property": "units" } ] } ]"#,
    );
    let vm = r#", { "type": "ViewModel", "children": [ { "type": "Property", "name": "u", "valueType": "number", "value": 1 } ] }"#;
    let mut inst = Instance::new(&scene("HH HH", "", &bound, vm), 0).unwrap();
    inst.advance(0.0);
    let hidden = |inst: &mut Instance| {
        let seen: Vec<i32> = letters(inst).iter().map(|l| l[0]).collect();
        (0..4).filter(|i| !seen.contains(&spaced[*i][0])).collect::<Vec<_>>()
    };
    assert_eq!(hidden(&mut inst), [1]);
    assert!(inst.set_number("u", 2.0));
    inst.advance(0.0);
    assert_eq!(hidden(&mut inst), [2, 3]);
    // A ligature (fi is one glyph in Outfit) gets the mean of its letters' change, as Rive's glyph
    // the mean of its characters' coverage: the i faded out alone, the fi is half faded.
    let fi = |more: &str| shown("fi", "", &modifier(more)).iter().map(|l| l[3]).max().unwrap();
    let (whole, half) = (fi(r#", "end": 0"#), fi(r#", "units": "letters", "byIndex": true, "start": 1, "end": 2, "opacity": 0"#));
    assert!((whole / 2 - half).abs() <= 3, "{whole} {half}");
    // Several ranges (Rive's TextModifierRanges of one group): the Modifier's own on the first
    // two letters, a Range on the middle two, by its `mode`; which letters are left (faded out
    // where a letter gets the whole change, and past it).
    let left = |ranges: &str| {
        let ranged = modifier(&format!(r#", "units": "letters", "end": 0.5, "opacity": 0, "children": [ {ranges} ]"#));
        let seen: Vec<i32> = shown("HHHH", "", &ranged).iter().map(|l| l[0]).collect();
        (0..4).filter(|i| seen.contains(&plain[*i][0])).collect::<Vec<_>>()
    };
    let mode = |mode: &str| left(&format!(r#"{{ "type": "Range", "start": 0.25, "end": 0.75, "mode": "{mode}" }}"#));
    assert_eq!(
        [mode("add"), mode("max"), mode("min"), mode("multiply"), mode("difference"), mode("subtract")],
        [vec![3], vec![3], vec![0, 2, 3], vec![0, 2, 3], vec![1, 3], vec![1, 2, 3]]
    );
    // `clamp`: B, added to twice and kept at 1, then less B's 1, is 0 and shown (unclamped, 1).
    let clamped = |clamp: bool| {
        left(&format!(
            r#"{{ "type": "Range", "start": 0.25, "end": 0.75, "clamp": {clamp} }}, {{ "type": "Range", "start": 0.25, "end": 0.5, "mode": "subtract" }}"#
        ))
    };
    assert_eq!((clamped(true), clamped(false)), (vec![1, 3], vec![3]));
    // (And the Modifier's own range: twice as strong, kept at 1, then less 1 by a Range, shown.)
    let own = |clamp: bool| {
        let ranged = modifier(&format!(
            r#", "units": "letters", "end": 0.5, "opacity": 0, "strength": 2, "clamp": {clamp}, "children": [ {{ "type": "Range", "end": 0.5, "mode": "subtract" }} ]"#
        ));
        let seen: Vec<i32> = shown("HHHH", "", &ranged).iter().map(|l| l[0]).collect();
        (0..4).filter(|i| seen.contains(&plain[*i][0])).collect::<Vec<_>>()
    };
    assert_eq!((own(true), own(false)), (vec![0, 1, 2, 3], vec![2, 3]));
    // A Range's place bound to a Property: the change goes along the text as it changes (the
    // text is laid out again).
    let bound = modifier(
        r#", "units": "letters", "end": 0, "opacity": 0, "children": [ { "type": "Range", "name": "one", "byIndex": true, "end": 1,
          "children": [ { "type": "Bind", "source": "at", "property": "shift" } ] } ]"#,
    );
    let mut inst = Instance::new(
        &scene("HHHH", "", &bound, r#", { "type": "ViewModel", "children": [ { "type": "Property", "name": "at", "valueType": "number" } ] }"#),
        0,
    )
    .unwrap();
    inst.advance(0.0);
    let gone = |inst: &mut Instance| {
        let seen: Vec<i32> = letters(inst).iter().map(|l| l[0]).collect();
        (0..4).filter(|i| !seen.contains(&plain[*i][0])).collect::<Vec<_>>()
    };
    assert_eq!(gone(&mut inst), [0]);
    assert!(inst.set_number("at", 2.0));
    inst.advance(0.0);
    assert_eq!(gone(&mut inst), [2]);
    // A Range comes and goes along a line or a curve, as its Modifier does.
    let elastic = std::panic::catch_unwind(|| scene("HHHH", "", &modifier(r#", "children": [ { "type": "Range", "interp": "elastic" } ]"#), ""));
    assert!(elastic.is_err());
    let down = |text: &str, more: &str| {
        let (was, now) = (shown(text, "", ""), shown(text, "", &modifier(more)));
        assert_eq!(was.len(), now.len(), "{was:?} {now:?}");
        was.iter().zip(&now).map(|(was, now)| now[1] - was[1]).collect::<Vec<_>>()
    };

    // A Modifier that says nothing changes nothing; one that only moves, moves all of the text.
    assert_eq!(shown("HHHH", "", &modifier("")), plain);
    assert_eq!(down("HHHH", r#", "y": 40"#), [40, 40, 40, 40]);
    // Its range is in parts of the text, or counts units; `shift` moves it along.
    assert_eq!(down("HHHH", r#", "y": 40, "start": 0.5"#), [0, 0, 40, 40]);
    assert_eq!(down("HHHH", r#", "y": 40, "end": 0.5"#), [40, 40, 0, 0]);
    assert_eq!(down("HHHH", r#", "y": 40, "end": 0.5, "shift": 0.25"#), [0, 40, 40, 0]);
    assert_eq!(down("HHHH", r#", "y": 40, "byIndex": true, "start": 1, "end": 2"#), [0, 40, 0, 0]);
    assert_eq!(down("HHHH", r#", "y": 40, "byIndex": true, "start": 1, "end": 2, "shift": 2"#), [0, 0, 0, 40]);
    assert_eq!(down("HHHH", r#", "y": 40, "start": 0.5, "end": 0.5"#), [0, 0, 0, 0]);
    // What it counts: every character (the second is a space here), the letters alone,
    // words, or lines (two letters to a line in a box 60 wide).
    assert_eq!(down("H HH", r#", "y": 40, "byIndex": true, "start": 1, "end": 2"#), [0, 0, 0]);
    assert_eq!(down("H HH", r#", "y": 40, "byIndex": true, "start": 1, "end": 2, "units": "letters""#), [0, 40, 0]);
    assert_eq!(down("H HH H", r#", "y": 40, "byIndex": true, "start": 1, "end": 2, "units": "words""#), [0, 40, 40, 0]);
    // (Of three words the second has its middle half way: it is in a range that starts
    // there, and out of one that ends there.)
    assert_eq!(down("H HH H", r#", "y": 40, "start": 0.5, "units": "words""#), [0, 40, 40, 40]);
    assert_eq!(down("H HH H", r#", "y": 40, "end": 0.5, "units": "words""#), [40, 0, 0, 0]);
    let lines = shown("H H H H", r#""width": 60,"#, "");
    assert!(lines.len() == 2 && lines[0][2] - lines[0][1] > 30, "two lines, one over the other: {lines:?}");
    let second = shown("H H H H", r#""width": 60,"#, &modifier(r#", "x": 100, "byIndex": true, "start": 1, "end": 2, "units": "lines""#));
    assert!(second.len() == 4 && second[0][2] < lines[0][2] - 20 && second[2][0] - lines[0][0] == 100, "{second:?} {lines:?}");
    // (Units are counted through the text as it is written, so the fourth character is
    // the same letter where the lines break elsewhere: here the space before it is the
    // one its line ended at. Under the first letter is then nothing, and the third is 100 on.)
    let broken = shown("HH HH", r#""width": 60,"#, &modifier(r#", "x": 100, "byIndex": true, "start": 3, "end": 4"#));
    assert!(broken.len() == 3 && broken[0][2] < 85 && broken[1][2] > 95 && broken[2][0] - broken[0][0] == 100 && broken[2][1] > 85, "{broken:?}");
    // (In parts of the text, lines are counted as lines: of two, the second is the latter half.)
    let latter = shown("H H H H", r#""width": 60,"#, &modifier(r#", "x": 100, "start": 0.5, "units": "lines""#));
    assert_eq!(latter, second);
    // (The dots of an ellipsis are no unit of their own: they go with the letter they follow.)
    let cut = |more: &str| shown("HH HHHH", r#""width": 60, "height": 24, "overflow": "ellipsis","#, more);
    let (short, all, first) = (cut(""), cut(&modifier(r#", "y": 40"#)), cut(&modifier(r#", "y": 40, "byIndex": true, "end": 1"#)));
    assert!(short.len() > 2 && short.len() == all.len() && short.iter().zip(&all).all(|(was, now)| now[1] - was[1] == 40), "{short:?} {all:?}");
    assert_eq!((first[0][1] - short[0][1], &first[1..]), (40, &short[1..]));
    // (A word ends with its line: the last of one line and the first of the next are two.)
    let wrapped = shown("H H H H", r#""width": 60,"#, &modifier(r#", "x": 100, "byIndex": true, "start": 1, "end": 3, "units": "words""#));
    // (The second word, on the first line, and the third, under it, each 100 on.)
    assert!(
        wrapped.len() == 4 && wrapped[2][0] - lines[0][0] == 100 && wrapped[3][0] - lines[1][0] == 100 && wrapped[2][1] > wrapped[3][2],
        "{wrapped:?} {lines:?}"
    );

    // Where the range comes in and goes out, a letter gets a part of the change: by where
    // its middle is (an eighth, three, five and seven eighths of the way), along a
    // straight line or a curve. `strength` is how much of it all applies; `invert` turns
    // the range inside out.
    assert_eq!(down("HHHH", r#", "y": 40, "falloffFrom": 0.5"#), [10, 30, 40, 40]);
    assert_eq!(down("HHHH", r#", "y": 40, "falloffTo": 0.5"#), [40, 40, 30, 10]);
    assert_eq!(down("HHHH", r#", "y": 40, "falloffFrom": 0.5, "falloffTo": 0.5"#), [10, 30, 30, 10]);
    let eased = down("HHHH", r#", "y": 40, "falloffFrom": 0.5, "interp": "cubic""#);
    assert!((3..8).contains(&eased[0]) && (32..38).contains(&eased[1]) && eased[2..] == [40, 40], "{eased:?}");
    assert_eq!(down("HHHH", r#", "y": 40, "start": 0.5, "strength": 0.5"#), [0, 0, 20, 20]);
    assert_eq!(down("HHHH", r#", "y": 40, "start": 0.5, "invert": true"#), [40, 40, 0, 0]);
    assert_eq!(down("HHHH", r#", "y": 40, "start": 0.5, "invert": true, "strength": 0"#), [0, 0, 0, 0]);

    // A unit is turned and sized about a point of its own box: its middle, unless
    // `originX` / `originY` say otherwise. Turned half round, a letter is where it was
    // across (and not where it was down: its line is taller than it is); sized to
    // half from its left edge, it starts where it did, and from its right edge, half
    // its width on. A word is one unit: it draws in to its own middle.
    let turned = shown("HHHH", "", &modifier(r#", "rotation": 180, "byIndex": true, "start": 1, "end": 2"#));
    assert!(turned.len() == 4 && (turned[1][0] - plain[1][0]).abs() <= 1 && turned[1][1] != plain[1][1], "{turned:?} {plain:?}");
    assert_eq!([turned[0], turned[2], turned[3]], [plain[0], plain[2], plain[3]]);
    let half = |origin: f32| shown("H", "", &modifier(&format!(r#", "scaleX": 0.5, "originX": {origin}"#)))[0][0];
    let (alone, width) = (shown("H", "", "")[0][0], plain[1][0] - plain[0][0] - 4);
    assert!((half(0.0) - alone).abs() <= 1 && (half(1.0) - alone - width / 2).abs() <= 2 && width > 8, "{} {} {alone} {width}", half(0.0), half(1.0));
    // (Down, the box is the line's, 24 tall: from its top or from its bottom is 12 apart.)
    let top = |origin: f32| shown("H", "", &modifier(&format!(r#", "scaleY": 0.5, "originY": {origin}"#)))[0][1];
    assert_eq!(top(1.0) - top(0.0), 12);
    let words = shown("HH HH", "", "");
    let each = shown("HH HH", "", &modifier(r#", "scaleX": 0.5, "units": "words", "byIndex": true, "start": 1, "end": 2"#));
    let apart = |letters: &[[i32; 4]]| letters[3][0] - letters[2][0];
    assert!(each.len() == 4 && each[2][0] > words[2][0] + 2 && each[3][0] < words[3][0] && apart(&each) == apart(&words) / 2, "{each:?} {words:?}");
    assert_eq!(each[..2], words[..2]);

    // Faded: a letter in the range is as strong as `opacity` says, and one faded to
    // nothing is not there; the others are as they were.
    let faint = shown("HHHH", "", &modifier(r#", "opacity": 0.5, "start": 0.5"#));
    assert!(faint.len() == 4 && faint[0][3] == 255 && faint[1][3] == 255, "{faint:?}");
    assert!((120..136).contains(&faint[2][3]) && (120..136).contains(&faint[3][3]), "{faint:?}");
    assert_eq!(shown("HHHH", "", &modifier(r#", "opacity": 0, "start": 0.5"#)), plain[..2]);
    assert_eq!(shown("HHHH", "", &modifier(r#", "opacity": 0, "start": 0.5, "invert": true"#)), plain[2..]);
    // Two Modifiers apply one after the other.
    let both = format!("{}{}", modifier(r#", "y": 40, "start": 0.5"#), modifier(r#", "y": -10, "start": 0.25, "end": 0.75"#));
    let now = shown("HHHH", "", &both);
    assert_eq!(plain.iter().zip(&now).map(|(was, now)| now[1] - was[1]).collect::<Vec<_>>(), [0, -10, 30, 40]);
    // (In the order of the document: moved by 20 and then made twice as wide from its
    // left edge, a letter is 20 further on than made wide and then moved.)
    let (moves, widens) = (modifier(r#", "x": 20"#), modifier(r#", "scaleX": 2, "originX": 0"#));
    let left = |first: &str, then: &str| shown("H", "", &format!("{first}{then}"))[0][0];
    assert_eq!(left(&moves, &widens) - left(&widens, &moves), 20);

    // Where the falloff's two ends cross, a letter gets the lesser of the two (a peak
    // in the middle, and no jump): a sixth, a half, a half and a sixth of 40 here.
    let crossed = down("HHHH", r#", "y": 40, "falloffFrom": 0.75, "falloffTo": 0.25"#);
    assert!((6..=7).contains(&crossed[0]) && crossed[1..3] == [20, 20] && crossed[3] == crossed[0], "{crossed:?}");
    // It comes and goes along a line or a curve: nothing else is taken.
    let source = r##"{ "zuri": 1, "children": [ { "type": "Artboard", "width": 9, "height": 9, "children": [
      { "type": "Text", "children": [ { "type": "Modifier", "interp": "elastic" } ] } ] } ] }"##;
    let refused = json::compile(source, &|_| Err(zuri_core::Error(String::new()))).unwrap_err().to_string();
    assert!(refused.contains("linear, cubic"), "{refused}");

    // Faded letter by letter, a Text is still painted a paint at a time. `paints` are
    // the Text's, `spacing` its letter spacing, `fade` how opaque its last letter is
    // left (each one before it a little more: every letter is a stretch of its own).
    let painted = |paints: &str, spacing: i32, fade: f32| {
        let file = compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "ShaderAsset", "name": "s", "wgsl": "fn shade(uv: vec2f) -> vec4f {{ return vec4f(uv, 0.0, 1.0); }}" }},
              {{ "type": "Artboard", "width": 300, "height": 200, "children": [
                {{ "type": "Text", "asset": "Outfit", "text": "HHHH", "size": 20, "letterSpacing": {spacing}, "x": 20, "y": 60, "children": [
                  {paints}, {{ "type": "Modifier", "opacity": {fade}, "falloffFrom": 1 }} ] }} ] }} ] }}"##
        ));
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.advance(0.0);
        inst
    };
    // A wide red Stroke under a white Fill, the letters set close: the fill of each
    // letter covers the stroke of the next, as it does when nothing is faded. (Faded
    // by a tenth at the most, what was white is still nearly so, and nowhere red.)
    let outlined = r##"{ "type": "Stroke", "color": "#ff0000", "thickness": 10 }, { "type": "Fill", "color": "#ffffff" }"##;
    let (whole, faded) = (frame(&mut painted(outlined, -6, 1.0), 300, 200), frame(&mut painted(outlined, -6, 0.9), 300, 200));
    let white: Vec<usize> = (0..300 * 200).filter(|at| whole[at * 4..][..4] == [255; 4]).collect();
    assert!(
        white.len() > 100 && white.iter().all(|at| faded[at * 4 + 1] > 200),
        "{} of {}",
        white.iter().filter(|at| faded[*at * 4 + 1] <= 200).count(),
        white.len()
    );
    // A Stroke trimmed to its first half outlines the first two letters, faded or not:
    // the stretches are trimmed as the one path they are.
    let half = r##"{ "type": "Stroke", "color": "#ffffff", "thickness": 2, "trimEnd": 0.5 }"##;
    let lefts = |inst: &mut Instance| letters(inst).iter().map(|letter| letter[0]).collect::<Vec<_>>();
    let (whole, faded) = (lefts(&mut painted(half, 4, 1.0)), lefts(&mut painted(half, 4, 0.9)));
    assert!(whole.len() == 2 && faded == whole, "{whole:?} {faded:?}");
    // (Each stretch is stroked once, at its own strength: the second letter of four,
    // three eighths of the way to half as strong.)
    let second = letters(&mut painted(half, 4, 0.5))[1][3];
    assert!((200..215).contains(&second), "{second}");
    // And a shader paint asks the host for its picture once.
    let shaded = r##"{ "type": "Fill", "children": [ { "type": "ShaderPaint", "asset": "s" } ] }"##;
    let mut inst = painted(shaded, 4, 0.5);
    frame(&mut inst, 300, 200);
    assert_eq!(inst.shader_requests().len(), 1);

    // In a Run it is for that Run alone, and counts its letters; the Run's own paints paint what is faded.
    let runs = |more: &str| {
        format!(
            r##", {{ "type": "Run", "text": "HH", "size": 20, "letterSpacing": 4 }},
              {{ "type": "Run", "text": "HH", "size": 20, "letterSpacing": 4, "children": [ {{ "type": "Fill", "color": "#ff0000" }} {more} ] }}"##
        )
    };
    let (was, now) = (shown("", "", &runs("")), shown("", "", &runs(&modifier(r#", "y": 40, "byIndex": true, "end": 1"#))));
    assert_eq!(was.iter().zip(&now).map(|(was, now)| now[1] - was[1]).collect::<Vec<_>>(), [0, 0, 40, 0]);
    let mut inst = Instance::new(&scene("", "", &runs(&modifier(r#", "opacity": 0.5, "byIndex": true, "end": 1"#)), ""), 0).unwrap();
    inst.advance(0.0);
    let (px, third) = (frame(&mut inst, 300, 200), was[2]);
    let stem: Vec<&[u8]> = (third[1]..third[2]).map(|y| &px[(y * 300 + third[0] + 1) as usize * 4..][..4]).collect();
    let strongest = stem.iter().map(|at| at[3]).max().unwrap();
    assert!((120..136).contains(&strongest) && stem.iter().all(|at| at[0] > 200 && at[1] < 40), "half red: {stem:?}");

    // On a line that is not straight, a letter is moved from where it stands on the
    // line, the line's way: down a line that goes down, `y` is to the left.
    let bent = |d: &str, more: &str| {
        let line = format!(r##", {{ "type": "Shape", "name": "line", "x": 150, "y": 20, "children": [ {{ "type": "Path", "d": "{d}" }} ] }}"##);
        let mut inst = Instance::new(&scene("HHHH", r#""follow": "line","#, more, &line), 0).unwrap();
        inst.advance(0.0);
        let said = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("said")).unwrap() as u32;
        inst.bounds(said).unwrap().map(f32::round)
    };
    let (flat, moved) = (bent("M0 0 L200 0", ""), bent("M0 0 L200 0", &modifier(r#", "y": 40"#)));
    assert_eq!(moved, [flat[0], flat[1] + 40.0, flat[2], flat[3] + 40.0]);
    let (fell, moved) = (bent("M0 0 L0 200", ""), bent("M0 0 L0 200", &modifier(r#", "y": 40"#)));
    assert_eq!(moved, [fell[0] - 40.0, fell[1], fell[2] - 40.0, fell[3]]);

    // Keyed, it moves from frame to frame (what is moved is the Text's outline, and that
    // is made again), and a Bind can drive it: letters that come in as a number counts up.
    let keyed = r##", { "type": "ViewModel", "children": [ { "type": "Property", "name": "typed", "valueType": "number", "value": 0 } ] },
      { "type": "Animation", "name": "in", "fps": 60, "duration": 60, "children": [
        { "type": "Track", "target": "wave", "property": "y", "children": [ { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": 60, "value": 40 } ] } ] }"##;
    let mut inst = Instance::new(&scene("HHHH", "", &modifier(r#", "start": 0.5"#), keyed), 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    assert_eq!(letters(&mut inst), plain);
    inst.advance(0.5);
    let half = letters(&mut inst);
    assert_eq!(half.iter().zip(&plain).map(|(now, was)| now[1] - was[1]).collect::<Vec<_>>(), [0, 0, 20, 20]);
    // (In a Run too, and what is faded goes along.)
    let mut inst = Instance::new(&scene("", "", &runs(&modifier(r#", "opacity": 0.5, "byIndex": true, "end": 1"#)), keyed), 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    assert_eq!(letters(&mut inst).iter().zip(&was).map(|(now, was)| now[1] - was[1]).collect::<Vec<_>>(), [0, 0, 0, 0]);
    inst.advance(0.5);
    assert_eq!(letters(&mut inst).iter().zip(&was).map(|(now, was)| now[1] - was[1]).collect::<Vec<_>>(), [0, 0, 20, 0]);
    let typed =
        modifier(r#", "opacity": 0, "invert": true, "byIndex": true, "end": 0, "children": [ { "type": "Bind", "source": "typed", "property": "end" } ]"#);
    let mut inst = Instance::new(&scene("HHHH", "", &typed, keyed), 0).unwrap();
    inst.advance(0.0);
    assert_eq!(letters(&mut inst), [[0; 4]; 0]);
    assert!(inst.set_number("typed", 3.0));
    inst.advance(0.0);
    assert_eq!(letters(&mut inst), plain[..3]);
    // Faded or not, the letters are all there to be pressed and measured: the Text's outline is all of them.
    let said = inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("said")).unwrap() as u32;
    let all = Instance::new(&scene("HHHH", "", "", ""), 0).map(|mut plain| (plain.advance(0.0), plain.bounds(said)).1).unwrap();
    assert_eq!(inst.bounds(said), all);
}

#[test]
fn a_text_that_follows_itself_is_just_a_text() {
    // The compiler refuses this; a file made by hand can still say it.
    let src = r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
      { "type": "Artboard", "width": 100, "height": 40, "children": [
        { "type": "Shape", "name": "line", "children": [ { "type": "Path", "d": "M0 20 L100 20" } ] },
        { "type": "Text", "name": "t", "asset": "Outfit", "text": "AV", "size": 20, "follow": "line", "children": [ { "type": "Fill", "color": "#ffffff" } ] } ] } ] }"##;
    let dir = root().join("examples");
    let mut objects = json::compile(src, &|rel| std::fs::read(dir.join(rel)).map_err(|e| zuri_core::Error(e.to_string()))).unwrap();
    let text = objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("t")).unwrap();
    for (key, value) in &mut objects[text].props {
        if *key == zuri_core::schema::p::FOLLOW {
            *value = format::Value::Uint(text as u64);
        }
    }
    let file = File::load(&format::write(&objects, 0).unwrap()).unwrap();
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let px = frame(&mut inst, 100, 40);
    assert!(px.chunks(4).any(|p| p[3] > 0), "it is drawn, flat");
    let refused = json::compile(&src.replace(r#""follow": "line""#, r#""follow": "t""#), &|rel| {
        std::fs::read(dir.join(rel)).map_err(|e| zuri_core::Error(e.to_string()))
    });
    assert!(refused.unwrap_err().0.contains("Shape"));
}

#[test]
fn a_layout_sizes_itself_around_its_text() {
    let file = load("card.json");
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let bounds = |inst: &Instance, name: &str| {
        inst.bounds(inst.file().objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32).unwrap()
    };
    let (button, ghost, card) = (bounds(&inst, "button"), bounds(&inst, "ghost"), bounds(&inst, "card"));
    // The button is the line of its label and the padding round it (9 + 13 x 1.2 + 9
    // tall), at the end of its row (the spacer before it takes the room to spare), and
    // the card is as tall as what it holds.
    let label = bounds(&inst, "label");
    assert!((button[3] - button[1] - 33.6).abs() < 0.01 && label[0] > button[0] + 9.0 && label[2] < button[2] - 9.0, "{button:?} round {label:?}");
    assert!((button[2] - (card[2] - 18.0)).abs() < 0.01 && (ghost[2] - (button[0] - 8.0)).abs() < 0.01);
    assert!(card[3] > 150.0 && card[3] < 220.0 && (card[2] - card[0] - 312.0).abs() < 0.01, "{card:?}");
    golden("card", 360, 220, &frame(&mut inst, 360, 220));
    // A longer label: the button grows to the left, and pushes its neighbour along.
    inst.set_string("action", "Open the project");
    inst.advance(0.0);
    let (wider, moved) = (bounds(&inst, "button"), bounds(&inst, "ghost"));
    assert!(wider[2] == button[2] && wider[0] < button[0] - 40.0 && (moved[2] - (wider[0] - 8.0)).abs() < 0.01, "{wider:?} {moved:?}");
    // The room is for the line, not for the letters on it: a label with descenders, or
    // with nothing in it, leaves the button as tall, and an empty one still has its padding.
    for (text, width) in [("page", 30.0), ("", 18.0)] {
        inst.set_string("action", text);
        inst.advance(0.0);
        let b = bounds(&inst, "button");
        assert!((b[1], b[3]) == (button[1], button[3]) && b[2] - b[0] >= width, "{text:?}: {b:?}");
    }
}

#[test]
fn a_constraint_puts_a_thing_at_a_point_of_the_box_of_a_texts_lines() {
    // A pin at the far corner of a Text's box (`originX` 1, `originY` 1): where its line
    // ends, and a line's height below its top (20 x 1.2), not where its letters do. So in
    // the first frame, before anything is drawn, and in an artboard with no Layout.
    let file = compile(
        r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
            { "type": "Artboard", "width": 200, "height": 100, "children": [
              { "type": "Text", "name": "label", "asset": "Outfit", "text": "IIII", "size": 20, "x": 50, "y": 30, "children": [ { "type": "Fill", "color": "#ffffff" } ] },
              { "type": "Node", "name": "pin", "children": [ { "type": "Constraint", "constrain": "transform", "target": "label", "originX": 1, "originY": 1 } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    let at = |name: &str| file.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32;
    // (`bounds` is of the letters: the line goes on past the last one by its side bearing,
    // and below them by the descent and the room between lines.)
    let (pin, ink) = (inst.world_matrix(at("pin")).unwrap(), inst.bounds(at("label")).unwrap());
    assert!(pin.tx > ink[2] && pin.tx < ink[2] + 3.0 && (pin.ty - 54.0).abs() < 0.01 && ink[3] < 51.0, "{pin:?} by {ink:?}");
    // A Text set along a path has no box of lines: it is the box of its letters where
    // they are, bent round the arc.
    let bent = compile(
        r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
            { "type": "Artboard", "width": 300, "height": 300, "children": [
              { "type": "Shape", "name": "arc", "x": 30, "y": 150, "children": [ { "type": "Path", "d": "M0 0 Q120 -120 240 0" } ] },
              { "type": "Text", "name": "label", "asset": "Outfit", "text": "AVATAR", "size": 20, "follow": "arc", "children": [ { "type": "Fill", "color": "#ffffff" } ] },
              { "type": "Node", "name": "pin", "children": [ { "type": "Constraint", "constrain": "transform", "target": "label", "originX": 1, "originY": 1 } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&bent, 0).unwrap();
    inst.advance(0.0);
    let at = |name: &str| bent.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some(name)).unwrap() as u32;
    let (pin, ink) = (inst.world_matrix(at("pin")).unwrap(), inst.bounds(at("label")).unwrap());
    assert!((pin.tx - ink[2]).abs() < 0.5 && (pin.ty - ink[3]).abs() < 0.5, "{pin:?} by {ink:?}");
}

#[test]
fn a_constraint_in_a_file_made_by_hand_does_not_panic() {
    // The compiler puts a Constraint in something that has a place and points it at something
    // that has one. A file made some other way may hang it on the artboard itself, or point
    // it there: there is nothing around an artboard to be inside of, and nothing to crash on.
    use zuri_core::format::Value;
    use zuri_core::schema::{p, t};
    let objects = json::compile(
        r#"{ "zuri": 1, "children": [ { "type": "Artboard", "width": 20, "height": 20, "children": [
          { "type": "Node", "name": "leader", "x": 5 },
          { "type": "Node", "name": "follower", "children": [
            { "type": "Constraint", "constrain": "translation", "target": "leader", "sourceSpace": "local", "destSpace": "local", "minMaxSpace": "local" } ] } ] } ] }"#,
        &|_| unreachable!(),
    )
    .unwrap();
    let (artboard, constraint) =
        (objects.iter().position(|o| o.type_key == t::ARTBOARD).unwrap(), objects.iter().position(|o| o.type_key == t::CONSTRAINT).unwrap());
    for key in [zuri_core::format::PARENT, p::TARGET] {
        let mut odd = objects.clone();
        let at = odd[constraint].props.iter().position(|(k, _)| *k == key).unwrap();
        odd[constraint].props[at].1 = Value::Uint(artboard as u64);
        if let Ok(file) = File::load(&format::write(&odd, 0).unwrap()) {
            if let Ok(mut inst) = Instance::new(&file, 0) {
                inst.advance(0.05);
                frame(&mut inst, 20, 20);
            }
        }
    }
}

#[test]
fn hostile_files_error_instead_of_panicking() {
    let file = load("button.json");
    let good = format::write(&file.objects, 0).unwrap();
    // Corrupt every byte in turn: loading and running must never panic.
    for i in 0..good.len() {
        let mut bad = good.clone();
        bad[i] = bad[i].wrapping_add(0x55);
        if let Ok(f) = File::load(&bad) {
            for a in 0..f.artboards.len() {
                if let Ok(mut inst) = Instance::new(&f, a) {
                    inst.autoplay();
                    inst.advance(0.05);
                    inst.pointer(Pointer::Move, 10.0, 10.0);
                    frame(&mut inst, 32, 16);
                }
            }
        }
    }
}

#[test]
#[cfg(feature = "text")]
fn a_text_input_is_typed_into() {
    use zuri_core::edit::{META, SHIFT};
    // `field`: white text, a red Caret, a blue Selection; a press gives it the focus, and its
    // `text` goes both ways with `name`.
    let file = compile(
        r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
          { "type": "Artboard", "width": 200, "height": 60, "children": [
            { "type": "ViewModel", "children": [ { "type": "Property", "name": "name", "valueType": "string" } ] },
            { "type": "TextInput", "name": "field", "asset": "Outfit", "size": 20, "width": 150, "x": 10, "y": 10, "children": [
              { "type": "Fill", "color": "#ffffff" }, { "type": "Focus" },
              { "type": "Caret", "children": [ { "type": "Fill", "color": "#ff0000" } ] },
              { "type": "Selection", "children": [ { "type": "Fill", "color": "#0000ff" } ] },
              { "type": "Bind", "source": "name", "property": "text", "direction": "twoWay" } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    // (Pixels mostly of that color: a caret a unit wide covers its pixels in part.)
    let count = |px: &[u8], rgb: [u8; 3]| px.chunks(4).filter(|p| p[3] > 60 && (0..3).all(|c| (p[c] > 150) == (rgb[c] > 150))).count();
    // A press on it (before any frame is drawn): the focus, and what is typed is its text, and
    // the view model's.
    assert_eq!(inst.caret_place(), None, "no focus, no caret");
    inst.pointer(Pointer::Down, 15.0, 20.0);
    inst.pointer(Pointer::Up, 15.0, 20.0);
    assert_eq!(inst.focused(), Some("field"));
    assert!(inst.type_text("hello"));
    inst.advance(0.0);
    assert_eq!(inst.string("name"), Some("hello"));
    let px = frame(&mut inst, 200, 60);
    assert!(count(&px, [255, 0, 0]) > 0 && count(&px, [255, 255, 255]) > 0, "a caret and the letters");
    // Where its caret is on the surface (drawn at the artboard's size): after the letters, in the
    // field's line, as tall as it.
    let [x, y, h] = inst.caret_place().unwrap();
    assert!(x > 40.0 && x < 160.0 && (8.0..20.0).contains(&y) && (15.0..30.0).contains(&h), "{x} {y} {h}");
    // Shift and the arrows select (drawn behind the letters); a copy has what is selected.
    assert!(inst.key_with("ArrowLeft", true, SHIFT, META) && inst.key_with("ArrowLeft", true, SHIFT, META));
    assert_eq!(inst.selected_text(), "lo");
    assert!(count(&frame(&mut inst, 200, 60), [0, 0, 255]) > 0, "the selection");
    // Backspace takes it; Enter in one line is not the input's.
    assert!(inst.key_with("Backspace", true, 0, META) && !inst.key_with("Enter", true, 0, META));
    inst.advance(0.0);
    assert_eq!(inst.string("name"), Some("hel"));
    drop(frame(&mut inst, 200, 60));
    assert!(inst.caret_place().unwrap()[0] < x, "back with the letters");
    // Set from outside, it is typed into afresh, from its start.
    assert!(inst.set_string("name", "abc"));
    inst.advance(0.0);
    assert!(inst.type_text("!"));
    inst.advance(0.0);
    assert_eq!(inst.string("name"), Some("!abc"));
    // Set from outside, a press on it puts the caret in the new text, where the press is: at
    // its end.
    assert!(inst.set_string("name", "ab"));
    inst.advance(0.0);
    inst.pointer(Pointer::Down, 150.0, 20.0);
    inst.pointer(Pointer::Up, 150.0, 20.0);
    assert!(inst.type_text("c"));
    inst.advance(0.0);
    assert_eq!(inst.string("name"), Some("abc"));
    // All selected, then set shorter from outside: drawn from the new text (no place past it).
    assert!(inst.key_with("a", true, META, META) && inst.set_string("name", "x"));
    inst.advance(0.0);
    let _ = frame(&mut inst, 200, 60);
    // The caret blinks: off after half a second (a key it does not take, Shift, does not start
    // it again).
    inst.advance(0.3);
    assert!(!inst.key_with("Shift", true, SHIFT, META));
    inst.advance(0.3);
    assert_eq!(count(&frame(&mut inst, 200, 60), [255, 0, 0]), 0);
    // A press elsewhere takes the focus away: nothing is typed then.
    inst.pointer(Pointer::Down, 195.0, 55.0);
    inst.pointer(Pointer::Up, 195.0, 55.0);
    assert_eq!(inst.focused(), None);
    assert!(!inst.type_text("x"));
    // A press held and moved selects from where it began (Rive's drag); a move once it is let go
    // of does not.
    assert!(inst.set_string("name", "hello world"));
    inst.advance(0.0);
    // (Each press a frame after the one before: a scene whose clock stands still has no second.)
    let press = |inst: &mut Instance, x: f32| {
        inst.pointer(Pointer::Down, x, 20.0);
        inst.pointer(Pointer::Up, x, 20.0);
        inst.advance(0.02);
        inst.selected_text()
    };
    inst.pointer(Pointer::Down, 11.0, 20.0);
    inst.pointer(Pointer::Move, 150.0, 20.0);
    assert_eq!(inst.selected_text(), "hello world");
    inst.pointer(Pointer::Up, 150.0, 20.0);
    inst.pointer(Pointer::Move, 11.0, 20.0);
    assert_eq!(inst.selected_text(), "hello world");
    // Pressed again at once (past its end): its last word; a third time, its line; a fourth is a
    // press of its own (and a fifth its second). Half a second after, a press is a first again.
    inst.advance(1.0);
    let presses: Vec<String> = (0..5).map(|_| press(&mut inst, 150.0)).collect();
    assert_eq!(presses, ["", "world", "hello world", "", "world"]);
    inst.advance(0.6);
    assert_eq!(press(&mut inst, 150.0), "");
    // With no time gone by between (a scene whose clock stands still), or a press elsewhere
    // between, a press is a first.
    inst.advance(1.0);
    for _ in 0..2 {
        inst.pointer(Pointer::Down, 150.0, 20.0);
        inst.pointer(Pointer::Up, 150.0, 20.0);
    }
    assert_eq!(inst.selected_text(), "");
    inst.advance(1.0);
    press(&mut inst, 150.0);
    press(&mut inst, 195.0);
    assert_eq!(press(&mut inst, 150.0), "");
    // A press that only trembles (less than the drag threshold) keeps what it selected: here a
    // second press's word.
    // (Pressed just inside its end, and trembling 5 further in.)
    inst.advance(1.0);
    drop(frame(&mut inst, 200, 60));
    let end = inst.caret_place().unwrap()[0];
    press(&mut inst, end - 2.0);
    inst.pointer(Pointer::Down, end - 2.0, 20.0);
    inst.pointer(Pointer::Move, end - 7.0, 20.0);
    inst.pointer(Pointer::Up, end - 7.0, 20.0);
    assert_eq!(inst.selected_text(), "world");
    // The focus taken away while a press is held, and given back after it is let go of: the
    // pointer only passing over selects nothing.
    inst.advance(1.0);
    inst.pointer(Pointer::Down, 150.0, 20.0);
    assert!(inst.focus(None));
    inst.pointer(Pointer::Up, 150.0, 20.0);
    assert!(inst.focus(Some("field")));
    inst.pointer(Pointer::Move, 11.0, 20.0);
    assert_eq!(inst.selected_text(), "");
}

#[test]
#[cfg(feature = "text")]
fn a_text_input_keeps_to_its_lines_its_box_and_its_view() {
    use zuri_core::edit::META;
    let input = |more: &str| {
        compile(&format!(
            r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
              {{ "type": "Artboard", "width": 200, "height": 100, "children": [ {more} ] }} ] }}"##
        ))
    };
    // Of two lines at most, 60 wide: what would wrap to a third does not go in, nor a third line's
    // Enter (taken all the same); what is deleted is.
    let field = r##"{ "type": "TextInput", "name": "f", "asset": "Outfit", "size": 20, "width": 60, "multiline": true, "maxLines": 2, "children": [ { "type": "Focus" } ] }"##;
    let mut inst = Instance::new(&input(field), 0).unwrap();
    assert!(inst.focus(Some("f")) && inst.type_text("ab") && inst.key_with("Enter", true, 0, META) && inst.type_text("cd"));
    assert!(!inst.type_text(" efgh ijkl mnop") && inst.key_with("Enter", true, 0, META));
    assert!(inst.key_with("Backspace", true, 0, META) && inst.type_text("x"));
    assert!(inst.key_with("a", true, META, META));
    assert_eq!(inst.selected_text(), "ab\ncx");
    // 60 tall, its lines at its bottom: so is its caret.
    let low = field.replace(r#""maxLines": 2,"#, r#""height": 60, "verticalAlign": "bottom","#);
    let mut inst = Instance::new(&input(&low), 0).unwrap();
    assert!(inst.focus(Some("f")));
    inst.advance(0.0);
    let [_, top, height] = inst.caret_place().unwrap();
    assert!(top > 30.0 && top + height <= 61.0, "{top} {height}");
    // In a Layout 50 wide that scrolls across, one line longer than that: taking the focus, its
    // caret at the end is brought into view, and Home brings the start back.
    let long = r##"{ "type": "Layout", "width": 50, "height": 30, "scroll": true, "children": [
        { "type": "TextInput", "name": "f", "asset": "Outfit", "size": 20, "text": "a long line of text", "children": [ { "type": "Focus" } ] } ] }"##;
    let mut inst = Instance::new(&input(long), 0).unwrap();
    inst.advance(0.0);
    assert!(inst.focus(Some("f")));
    inst.advance(0.0);
    let x = inst.caret_place().unwrap()[0];
    assert!((40.0..=50.0).contains(&x), "{x}");
    assert!(inst.key_with("Home", true, 0, META));
    inst.advance(0.0);
    let x = inst.caret_place().unwrap()[0];
    assert!((0.0..1.0).contains(&x), "{x}");
    // As Rive's, also in one that is not `interactive` (that is the pointer's and the wheel's).
    let mut fixed = Instance::new(&input(&long.replace(r#""scroll": true"#, r#""scroll": true, "interactive": false"#)), 0).unwrap();
    fixed.advance(0.0);
    assert!(fixed.focus(Some("f")));
    fixed.advance(0.0);
    let x = fixed.caret_place().unwrap()[0];
    assert!((40.0..=50.0).contains(&x), "{x}");
    // A press on it dragged across selects; the Layout does not scroll with it.
    inst.pointer(Pointer::Down, 40.0, 15.0);
    inst.pointer(Pointer::Move, 2.0, 15.0);
    inst.pointer(Pointer::Up, 2.0, 15.0);
    inst.advance(0.0);
    assert!(inst.selected_text().len() > 2 && inst.caret_place().unwrap()[0] < 3.0, "{}", inst.selected_text());
    // In an `elastic` column springing back from past its start, a press on one of its
    // TextInputs: it comes to rest all the same (the press lets it go as a let go would).
    let rows = r##"{ "type": "TextInput", "asset": "Outfit", "size": 20, "text": "row", "children": [ { "type": "Focus" } ] }"##;
    let column = format!(
        r##"{{ "type": "Layout", "width": 100, "height": 60, "flow": "column", "scroll": true, "elastic": 1, "children": [ {rows}, {rows}, {rows}, {rows} ] }}"##
    );
    let mut list = Instance::new(&input(&column), 0).unwrap();
    list.autoplay();
    drop(frame(&mut list, 200, 100));
    list.pointer(Pointer::Down, 80.0, 10.0);
    list.pointer(Pointer::Move, 80.0, 50.0);
    list.pointer(Pointer::Up, 80.0, 50.0);
    list.advance(0.02);
    list.pointer(Pointer::Down, 10.0, 40.0);
    list.pointer(Pointer::Up, 10.0, 40.0);
    // (Springing back still, the pressed one's caret lower than where it comes to rest.)
    list.advance(0.02);
    drop(frame(&mut list, 200, 100));
    let springing = list.caret_place().unwrap()[1];
    for _ in 0..40 {
        list.advance(0.1);
    }
    drop(frame(&mut list, 200, 100));
    let rest = list.caret_place().unwrap()[1];
    assert!(springing > rest + 1.0, "{springing} {rest}");
    // Padded 10 at its end, the caret is kept clear of that.
    let padded = long.replace(r#""scroll": true,"#, r#""scroll": true, "paddingRight": 10,"#);
    let mut inst = Instance::new(&input(&padded), 0).unwrap();
    inst.advance(0.0);
    assert!(inst.focus(Some("f")));
    inst.advance(0.0);
    let x = inst.caret_place().unwrap()[0];
    assert!((30.0..=40.0).contains(&x), "{x}");
}

#[test]
#[cfg(feature = "text")]
fn a_press_on_another_text_input_is_a_first_press() {
    // Two side by side: a press on `b` just after one on `a`, 10 pixels on, places its caret: it
    // is no second press (which would select its word).
    let input = |name: &str, x: f32| {
        format!(
            r##"{{ "type": "TextInput", "name": "{name}", "asset": "Outfit", "text": "x", "size": 20, "width": 60, "x": {x}, "y": 5, "children": [ {{ "type": "Focus" }} ] }}"##
        )
    };
    let file = compile(&format!(
        r##"{{ "zuri": 1, "children": [ {{ "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" }},
          {{ "type": "Artboard", "width": 200, "height": 40, "children": [ {}, {} ] }} ] }}"##,
        input("a", 10.0),
        input("b", 75.0)
    ));
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.advance(0.0);
    for x in [68.0, 78.0] {
        inst.pointer(Pointer::Down, x, 15.0);
        inst.pointer(Pointer::Up, x, 15.0);
    }
    assert_eq!(inst.selected_text(), "");
    assert_eq!(inst.focused(), Some("b"));
}

#[test]
#[cfg(feature = "text")]
fn a_text_input_in_one_line_aligns_in_its_width_and_takes_its_own_keys() {
    use zuri_core::edit::{META, SHIFT};
    // `right`, in one line, set right in its 150 across; `held`, inside a capture Listener's
    // target that keeps the press (`stopPropagation`), is not focused by one.
    let file = compile(
        r##"{ "zuri": 1, "children": [ { "type": "FontAsset", "name": "Outfit", "bytes": "@assets/Outfit.ttf" },
          { "type": "Artboard", "width": 200, "height": 80, "children": [
            { "type": "TextInput", "name": "right", "asset": "Outfit", "text": "hi", "size": 20, "width": 150, "align": "right", "x": 10, "y": 5, "children": [
              { "type": "Fill", "color": "#ffffff" }, { "type": "Focus" } ] },
            { "type": "Node", "name": "box", "y": 40, "children": [
              { "type": "Shape", "children": [ { "type": "Rectangle", "width": 400, "height": 80 } ] },
              { "type": "TextInput", "name": "held", "asset": "Outfit", "text": "x", "size": 20, "width": 150, "x": 10, "y": 5, "children": [
                { "type": "Fill", "color": "#ffffff" }, { "type": "Focus" } ] } ] },
            { "type": "Shape", "name": "label", "x": 190, "y": 10, "children": [ { "type": "Rectangle", "width": 20, "height": 20 } ] },
            { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
              { "type": "Listener", "event": "down", "target": "box", "capture": true, "stopPropagation": true },
              { "type": "Listener", "event": "down", "target": "label", "focus": "next" } ] } ] } ] }"##,
    );
    let mut inst = Instance::new(&file, 0).unwrap();
    inst.autoplay();
    inst.advance(0.0);
    let px = frame(&mut inst, 200, 80);
    let lit = |x0: usize, x1: usize| (5..30).any(|y| (x0..x1).any(|x| px[(y * 200 + x) * 4 + 3] > 100));
    assert!(lit(120, 160) && !lit(0, 100), "the letters at the right of its width");
    // Its own keys: what it takes it says, and Tab is not one.
    assert!(inst.focus(Some("right")) && inst.edit_key("ArrowLeft", SHIFT, META) && !inst.edit_key("Tab", 0, META));
    assert_eq!(inst.selected_text(), "i");
    // A label whose press moves the focus on, onto `right`: the press leaves it there.
    assert!(inst.focus(None));
    inst.pointer(Pointer::Down, 190.0, 10.0);
    inst.pointer(Pointer::Up, 190.0, 10.0);
    assert_eq!(inst.focused(), Some("right"));
    // A press the capture Listener keeps does not reach `held`.
    inst.pointer(Pointer::Down, 20.0, 55.0);
    inst.pointer(Pointer::Up, 20.0, 55.0);
    assert_ne!(inst.focused(), Some("held"));
}
