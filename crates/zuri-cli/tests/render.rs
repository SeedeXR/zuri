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
    let out = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["import", &format!("{dir}/words.json"), "--json"]).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!((report["ok"].as_bool(), report["notes"][0].as_str()), (Some(true), Some("text layers")), "{report}");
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
    assert_eq!((report["ok"].as_bool(), report["notes"][0].as_str()), (Some(true), Some("text layers")), "{report}");
    assert!(report["output"].as_str().unwrap().ends_with("words.zuri.json") && std::path::Path::new(report["output"].as_str().unwrap()).exists(), "{report}");
    assert_eq!(std::fs::read_to_string(format!("{dir}/words.json")).unwrap(), lottie);
    // `--rive-blend` takes no value: before the file, it leaves the file the file. (It
    // changes only a .riv; `import.rs` tests what it does there.)
    std::fs::remove_file(format!("{dir}/words.zuri.json")).unwrap();
    let flagged = Command::new(env!("CARGO_BIN_EXE_zuri")).args(["import", "--rive-blend", &format!("{dir}/words.lottie"), "--json"]).output().unwrap();
    assert!(flagged.status.success() && std::path::Path::new(&format!("{dir}/words.zuri.json")).exists(), "{}", String::from_utf8_lossy(&flagged.stderr));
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
