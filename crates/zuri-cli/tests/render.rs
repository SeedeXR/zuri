//! `zuri render --set`, through the built command.

use std::process::Command;

#[test]
fn set_writes_into_a_list_that_an_earlier_set_made_longer() {
    // examples/rows.json: a Row repeated `items` (3) times as `rows`. The list is as long
    // as `items` says as soon as it is set, so the next --set can write to a new copy.
    let scene = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/rows.json");
    let png = concat!(env!("CARGO_TARGET_TMPDIR"), "/rows.png");
    let run = |sets: &[&str]| {
        let sets = sets.iter().flat_map(|s| ["--set", s]);
        let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["render", scene, "-o", png]).args(sets).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    assert_eq!(run(&["rows/2/title=Third"]), (true, String::new()));
    assert_eq!(run(&["items=6", "rows/5/title=Sixth"]), (true, String::new()));
    let (ok, why) = run(&["items=6", "rows/6/title=Seventh"]);
    assert!(!ok && why.contains(r#"no view-model property "rows/6/title""#), "{why}");
}

#[test]
fn a_lottie_file_is_imported_beside_itself_and_what_is_left_out_is_said() {
    // A Lottie file is `.json`, as the source made of it is: without `-o` that goes to
    // `<name>.zuri.json`, and the file stays as it was.
    let dir = concat!(env!("CARGO_TARGET_TMPDIR"), "/lottie");
    std::fs::create_dir_all(dir).unwrap();
    let lottie = r#"{ "fr": 30, "ip": 0, "op": 30, "w": 10, "h": 10, "layers": [ { "ty": 5, "ip": 0, "op": 30 } ] }"#;
    std::fs::write(format!("{dir}/words.json"), lottie).unwrap();
    let _ = std::fs::remove_file(format!("{dir}/words.zuri.json"));
    let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["import", &format!("{dir}/words.json"), "--json"]).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((report["ok"].as_bool(), report["notes"][0].as_str()), (Some(true), Some("a text layer with no text")), "{report}");
    assert!(report["output"].as_str().unwrap().ends_with("words.zuri.json"), "{report}");
    assert_eq!(std::fs::read_to_string(format!("{dir}/words.json")).unwrap(), lottie);
    let built = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["build", report["output"].as_str().unwrap()]).output().unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    // The same in an archive (`words.lottie`: a ZIP of a manifest and the animation, stored
    // as they are) goes to `words.zuri.json` too, not over the `words.json` beside it.
    let (mut zip, mut directory) = (Vec::new(), Vec::new());
    let le = |v: usize, n: u32| (0..n).map(move |b| v.checked_shr(8 * b).unwrap_or(0) as u8);
    for (name, bytes) in [("manifest.json", r#"{ "animations": [{ "id": "words" }] }"#), ("animations/words.json", lottie)] {
        let fields: Vec<u8> = le(20, 2).chain(le(0, 12)).chain(le(bytes.len(), 4)).chain(le(bytes.len(), 4)).chain(le(name.len(), 2)).chain(le(0, 2)).collect();
        directory.extend(b"PK\x01\x02\x14\x00".iter().copied().chain(fields.iter().copied()).chain(le(0, 10)).chain(le(zip.len(), 4)).chain(name.bytes()));
        zip.extend(b"PK\x03\x04".iter().copied().chain(fields).chain(name.bytes()).chain(bytes.bytes()));
    }
    let at = zip.len();
    zip.extend(directory.iter().copied());
    zip.extend(b"PK\x05\x06".iter().copied().chain(le(0, 4)).chain(le(2, 2)).chain(le(2, 2)).chain(le(zip.len() - at, 4)).chain(le(at, 4)).chain(le(0, 2)));
    std::fs::write(format!("{dir}/words.lottie"), zip).unwrap();
    std::fs::remove_file(format!("{dir}/words.zuri.json")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["import", &format!("{dir}/words.lottie"), "--json"]).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((report["ok"].as_bool(), report["notes"][0].as_str()), (Some(true), Some("a text layer with no text")), "{report}");
    assert!(report["output"].as_str().unwrap().ends_with("words.zuri.json") && std::path::Path::new(report["output"].as_str().unwrap()).exists(), "{report}");
    assert_eq!(std::fs::read_to_string(format!("{dir}/words.json")).unwrap(), lottie);
    // `--rive-blend` takes no value: before the file, it leaves the file the file. (It
    // changes only a .riv; `import.rs` tests what it does there.)
    std::fs::remove_file(format!("{dir}/words.zuri.json")).unwrap();
    let flagged = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["import", "--rive-blend", &format!("{dir}/words.lottie"), "--json"]).output().unwrap();
    assert!(flagged.status.success() && std::path::Path::new(&format!("{dir}/words.zuri.json")).exists(), "{}", String::from_utf8_lossy(&flagged.stderr));
}

#[test]
fn a_command_does_what_it_was_asked_or_says_so() {
    let dir = concat!(env!("CARGO_TARGET_TMPDIR"), "/asked");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let zuri = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(args).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (svg, json, png) = (format!("{dir}/box.svg"), format!("{dir}/box.json"), format!("{dir}/box.png"));
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#).unwrap();
    // A source that is there already, edited since maybe, is not imported over; named, it is.
    assert!(zuri(&["import", &svg]).0);
    std::fs::write(&json, "edited").unwrap();
    let (ok, why) = zuri(&["import", &svg]);
    assert!(!ok && why.contains("is there already") && std::fs::read_to_string(&json).unwrap() == "edited", "{why}");
    assert!(zuri(&["import", &svg, "-o", &json]).0);
    // A picture is drawn anew each time.
    assert!(zuri(&["render", &json]).0 && zuri(&["render", &json, "--scale", "2"]).0);
    // An option it has not, and a second file, were passed over in silence.
    for (args, said) in [(vec!["render", &json, "--widht", "8"], "unknown option --widht"), (vec!["validate", &json, &png], "one file at a time")] {
        let (ok, why) = zuri(&args);
        assert!(!ok && why.contains(said), "{why}");
    }
    // Its output's reader gone (`| head`): no panic. (More than a pipe holds.)
    let many = r##"{ "type": "Shape", "children": [ { "type": "Rectangle", "width": 1, "height": 1 } ] },"##.repeat(5000);
    std::fs::write(
        &json,
        format!(r#"{{ "zuri": 1, "children": [ {{ "type": "Artboard", "width": 4, "height": 4, "children": [ {} ] }} ] }}"#, many.trim_end_matches(',')),
    )
    .unwrap();
    let mut dump = Command::new(env!("CARGO_BIN_EXE_zuri"))
        .args(["dump", &json])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(dump.stdout.take());
    let said = dump.wait_with_output().unwrap();
    assert!(said.stderr.is_empty(), "{}", String::from_utf8_lossy(&said.stderr));
}

#[test]
fn build_leaves_out_unused_assets_and_validate_and_dump_keep_them() {
    // A script nothing uses (that does not compile, then that does) and an image nothing
    // shows: `validate` and `build` check them all, `build` leaves them out, `dump` of the
    // source keeps them.
    let dir = concat!(env!("CARGO_TARGET_TMPDIR"), "/unused");
    std::fs::create_dir_all(dir).unwrap();
    let source = |code: &str| {
        format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "ScriptAsset", "name": "spare", "code": "{code}" }},
            {{ "type": "ImageAsset", "name": "pic", "bytes": "AAAA", "width": 1, "height": 1 }},
            {{ "type": "Artboard", "width": 10, "height": 10, "children": [] }} ] }}"#
        )
    };
    let zuri = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_zuri")).args(args).arg("--json").output().unwrap();
    let path = format!("{dir}/scene.json");
    std::fs::write(&path, source("return function(")).unwrap();
    for command in ["validate", "build"] {
        let out = zuri(&[command, &path]);
        assert!(!out.status.success() && String::from_utf8_lossy(&out.stdout).contains("ScriptAsset 'spare' (object 0)"), "{command}");
    }
    std::fs::write(&path, source("return function() return {} end")).unwrap();
    let built: serde_json::Value = serde_json::from_slice(&zuri(&["build", &path, "-o", &format!("{dir}/scene.zur")]).stdout).unwrap();
    assert_eq!(built["objects"], 1, "{built}");
    let dumped = zuri(&["dump", &path]);
    let dumped: serde_json::Value = serde_json::from_slice(&dumped.stdout).unwrap();
    let dumped = dumped.to_string();
    assert!(dumped.contains("spare") && dumped.contains("pic"), "{dumped}");
}

#[test]
fn a_key_signs_scripts_that_a_host_then_runs_alone() {
    // `keygen` makes a key; `sign` signs a source's scripts with it; a file that runs only
    // signed scripts, trusting that key's public half, runs them, and not after a change.
    let dir = concat!(env!("CARGO_TARGET_TMPDIR"), "/sign");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
    let zuri = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(args).arg("--json").output().unwrap();
        (out.status.success(), serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap_or_default(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let key = format!("{dir}/studio.key");
    let (made, report, _) = zuri(&["keygen", &key]);
    let public = report["public"].as_str().unwrap_or("").to_string();
    assert!(made && public.len() == 64, "{report}");
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&key).unwrap().permissions()) & 0o777, 0o600);
    assert!(!zuri(&["keygen", &key]).0, "a key is not written over");
    let source = format!("{dir}/scene.json");
    std::fs::write(
        &source,
        r#"{ "zuri": 1, "children": [
      { "type": "ScriptAsset", "name": "double", "code": "return function(context) return { convert = function(self, n) return n * 2 end } end" },
      { "type": "ScriptAsset", "code": "return function(context) return {} end" },
      { "type": "Artboard", "width": 10, "height": 10, "children": [
        { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number", "value": 3 } ] },
        { "type": "Node", "name": "dot", "children": [ { "type": "Bind", "source": "n", "property": "x", "script": "double" } ] } ] } ] }"#,
    )
    .unwrap();
    // A key file that is not 64 hex digits signs nothing; one saved with a byte-order mark
    // and a line end is that key.
    let digits = std::fs::read_to_string(&key).unwrap();
    for (name, text) in [("short", &digits[..63]), ("stray", &format!("{}zz", digits.trim()))] {
        let bad = format!("{dir}/{name}.key");
        std::fs::write(&bad, text).unwrap();
        assert!(!zuri(&["sign", &source, "--key", &bad]).0, "{name}");
    }
    let marked = format!("{dir}/marked.key");
    std::fs::write(&marked, format!("\u{feff}{}", digits)).unwrap();
    let (signed, report, said) = zuri(&["sign", &source, "--key", &marked]);
    assert!(signed && report["signed"] == 2 && report["public"] == public.as_str(), "{report} {said}");
    let x = |text: &str| {
        let objects = zuri_core::json::compile(text, &|_| unreachable!()).unwrap();
        let file = zuri_core::File::load(&zuri_core::format::write(&objects, 0).unwrap()).unwrap();
        assert!(file.set_scripts(zuri_core::file::SCRIPTS_SIGNED));
        let key: Vec<u8> = (0..64).step_by(2).map(|i| u8::from_str_radix(&public[i..i + 2], 16).unwrap()).collect();
        file.trust_script_key(key.try_into().unwrap());
        let mut inst = zuri_core::Instance::new(&file, 0).unwrap();
        inst.autoplay();
        inst.advance(0.0);
        let dot = file.objects.iter().position(|o| o.str(zuri_core::schema::p::NAME) == Some("dot")).unwrap() as u32;
        inst.world_matrix(dot).unwrap().tx
    };
    let text = std::fs::read_to_string(&source).unwrap();
    assert_eq!(x(&text), 6.0, "signed, it runs");
    assert_eq!(x(&text.replace("n * 2", "n * 3")), 3.0, "changed after, it does not");
}

#[test]
fn render_draws_a_picture_of_a_palette() {
    // A PNG of a palette with a tRNS (as character-selection's eyes are), and 2 bits a pixel:
    // drawn as its colors, the transparent one not at all.
    let dir = concat!(env!("CARGO_TARGET_TMPDIR"), "/palette");
    std::fs::create_dir_all(dir).unwrap();
    let mut picture = Vec::new();
    let mut encoder = png::Encoder::new(&mut picture, 4, 1);
    encoder.set_color(png::ColorType::Indexed);
    encoder.set_depth(png::BitDepth::Two);
    encoder.set_palette(vec![255, 0, 0, 0, 0, 255]);
    encoder.set_trns(vec![255, 0]);
    // red, nothing, red, nothing: two bits each
    encoder.write_header().unwrap().write_image_data(&[0b00_01_00_01]).unwrap();
    std::fs::write(format!("{dir}/eye.png"), picture).unwrap();
    let scene = format!("{dir}/scene.json");
    std::fs::write(
        &scene,
        r#"{ "zuri": 1, "children": [ { "type": "ImageAsset", "name": "eye", "bytes": "@eye.png", "width": 4, "height": 1 },
          { "type": "Artboard", "width": 4, "height": 1, "children": [ { "type": "Image", "asset": "eye", "x": 2, "y": 0.5 } ] } ] }"#,
    )
    .unwrap();
    let out = format!("{dir}/scene.png");
    let run = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["render", &scene, "-o", &out]).output().unwrap();
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&out).unwrap())).read_info().unwrap();
    let mut px = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut px).unwrap();
    assert_eq!(px[..16], [255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0]);
}
