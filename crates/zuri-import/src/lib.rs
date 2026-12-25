//! Authoring-time tools: everything that turns other formats into Zuri source, and the
//! full build step. None of this ships in a runtime; it is used by the CLI and the editor.

mod boolean;
mod dotlottie;
pub mod font;
mod lottie;
mod mesh;
mod riv;
mod riv_keys;
mod shader;
mod svg;
mod zip;

pub use mesh::{fbx, gltf, obj};
pub use shader::{compositor_shaders, model_shaders, translate_shader, Compositor, Shader};

use serde_json::json;
use std::path::Path;
use zuri_core::format::Value;
use zuri_core::schema::{p, t};
use zuri_core::{Error, Result};

/// Import a file into a complete JSON source document (`{"zuri":1,"children":[...]}`).
///
/// - `.svg` becomes an Artboard of Shapes, in Nodes where the SVG has groups that say something.
/// - `.obj`, `.gltf`, `.glb`, `.fbx` become a MeshAsset plus an Artboard that shows it in a
///   Model with a looping turntable animation.
/// - `.json` is a Lottie animation: an Artboard of its layers and an Animation of its keys.
/// - `.lottie` is a dotLottie archive: the animation it starts with, as a Lottie animation.
/// - `.riv` is a Rive file: each of its artboards as it stands, its animations and its
///   state machines.
pub fn import_file(path: &Path) -> Result<String> {
    import_with_notes(path).map(|(source, _)| source)
}

/// How a file is imported. The default is Zuri's way; each option asks for the source's own.
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// A `.riv`'s blend states blend as Rive's do (a State's `stack`): each animation in
    /// turn over what is there, so the result hangs on their order and settles over frames.
    pub rive_blend: bool,
}

/// `import_file`, and what of the file was not imported (a Lottie or a Rive file's: the
/// other importers' limits are those in `docs/user/importing.md`).
pub fn import_with_notes(path: &Path) -> Result<(String, Vec<String>)> {
    import_with(path, Options::default())
}

/// What `read` comes to, or an error where it panics: a broken file may trip up one of the
/// libraries that read these formats, and that is the file's fault and not the end of the host.
fn guarded<T>(read: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).unwrap_or_else(|_| Err(Error("the file is broken: it could not be read to its end".into())))
}

/// `import_with_notes`, with `options`.
pub fn import_with(path: &Path, options: Options) -> Result<(String, Vec<String>)> {
    guarded(|| import(path, options))
}

fn import(path: &Path, options: Options) -> Result<(String, Vec<String>)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("imported").to_string();
    let bytes = std::fs::read(path).map_err(|e| Error(format!("cannot read {}: {e}", path.display())))?;
    let dir = path.parent();
    let mesh = match ext.as_str() {
        "svg" => {
            let (width, height, shapes, notes) = svg::svg(&bytes)?;
            let doc = json!({ "zuri": 1, "children": [{ "type": "Artboard", "name": name, "width": width, "height": height, "children": shapes }] });
            return Ok((serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n", notes));
        }
        "json" | "lottie" => {
            // A picture beside a Lottie file: in its folder or under it, and from nowhere else.
            let beside = |named: &str| {
                let within = Path::new(named).components().all(|part| matches!(part, std::path::Component::Normal(_)));
                dir.filter(|_| within).and_then(|dir| std::fs::read(dir.join(named)).ok())
            };
            let (doc, notes) = if ext == "lottie" {
                dot_lottie(&bytes, &name)?
            } else {
                lottie::lottie(&bytes, &name, &beside, &Default::default()).map(|(d, n, _)| (d, n))?
            };
            return Ok((serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n", notes));
        }
        "riv" => {
            let (doc, notes) = riv::riv(&bytes, options.rive_blend)?;
            return Ok((serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n", notes));
        }
        "obj" => mesh::obj(&String::from_utf8_lossy(&bytes), dir)?,
        "gltf" | "glb" => mesh::gltf(&bytes, dir)?,
        "fbx" => mesh::fbx(&bytes, dir)?,
        _ => return Err(Error(format!("cannot import \".{ext}\" files. Supported: svg, json (Lottie), lottie, riv, obj, gltf, glb, fbx"))),
    };
    let mesh::Model { mut mesh, texture, notes } = mesh;
    // (Its coordinates only with a texture to paint by: a mesh without is as it always was.)
    if texture.is_none() {
        mesh.uv.clear();
    }
    let mut doc = json!({ "zuri": 1, "children": [
        { "type": "MeshAsset", "name": name, "bytes": zuri_core::json::base64_encode(&mesh.to_bytes()) },
        { "type": "Artboard", "name": name, "width": 512, "height": 512, "children": [
            { "type": "Model", "name": "model", "asset": name, "x": 256, "y": 256, "width": 480, "height": 480, "rotationX": 15 },
            { "type": "Animation", "name": "turntable", "fps": 60, "duration": 240, "loop": "loop", "children": [
                { "type": "Track", "target": "model", "property": "rotationY", "children": [
                    { "type": "Key", "frame": 0, "value": 0 },
                    { "type": "Key", "frame": 240, "value": 360 } ] } ] } ] } ] });
    // (Its own animations, each a Zuri one that plays it: its `take`, its `takeTime` along it,
    // over and over; in place of the turntable. Their names apart, as an artboard's Animations'
    // must be: a second "Idle" is "Idle 2".)
    let mut names = std::collections::HashSet::new();
    let clips: Vec<serde_json::Value> = mesh
        .skeleton
        .iter()
        .flat_map(|sk| &sk.clips)
        .enumerate()
        .map(|(i, clip)| {
            let frames = (clip.duration * 60.0).ceil().max(1.0) as u64;
            let name = (1..).map(|n| if n == 1 { clip.name.clone() } else { format!("{} {n}", clip.name) }).find(|n| names.insert(n.clone())).unwrap();
            json!({ "type": "Animation", "name": name, "fps": 60, "duration": frames, "loop": "loop", "children": [
            { "type": "Track", "target": "model", "property": "take", "children": [ { "type": "Key", "frame": 0, "value": i } ] },
            { "type": "Track", "target": "model", "property": "takeTime", "children": [
                { "type": "Key", "frame": 0, "value": 0 }, { "type": "Key", "frame": frames, "value": frames as f64 / 60.0 } ] } ] })
        })
        .collect();
    if !clips.is_empty() {
        doc["children"][1]["children"].as_array_mut().unwrap().splice(1.., clips);
    }
    // (Its texture as an ImageAsset of its own, which the host decodes as any other.)
    if let Some(texture) = texture {
        let named = format!("{name} texture");
        doc["children"][1]["children"][0]["texture"] = json!(named);
        doc["children"].as_array_mut().unwrap().insert(1, json!({ "type": "ImageAsset", "name": named, "bytes": zuri_core::json::base64_encode(&texture) }));
    }
    Ok((serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n", notes))
}

/// A dotLottie archive (`.lottie`): an artboard for each of its animations, as
/// `lottie::lottie` makes them, the one it starts with first, with their pictures from the
/// archive. Read against the dotLottie
/// specifications 1.0 and 2.0 (dotlottie.io/spec, 2026-11-29): a ZIP with a
/// `manifest.json` that lists the animations by `id`, each a Lottie JSON in
/// `animations/` (1.0) or `a/` (2.0), and pictures in `images/` or `i/`. The one to
/// start with is `activeAnimationId` (1.0) or `initial.animation` (2.0), or the first.
fn dot_lottie(bytes: &[u8], name: &str) -> Result<(serde_json::Value, Vec<String>)> {
    let zip = zip::Zip::open(bytes)?;
    let manifest: serde_json::Value = zip
        .read("manifest.json")
        .and_then(|bytes| serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok())
        .ok_or_else(|| Error("this is not a dotLottie archive: it has no `manifest.json` that can be read".into()))?;
    let listed: Vec<&str> = manifest["animations"].as_array().into_iter().flatten().filter_map(|animation| animation["id"].as_str()).collect();
    let named = [&manifest["initial"]["animation"], &manifest["activeAnimationId"]].into_iter().find_map(|id| id.as_str());
    let id = named.filter(|id| listed.contains(id)).or(listed.first().copied()).ok_or_else(|| Error("this dotLottie's manifest lists no animation".into()))?;
    let read = |id: &str| ["a", "animations"].iter().find_map(|folder| zip.read(&format!("{folder}/{id}.json")));
    let animation = read(id)
        .ok_or_else(|| Error(format!("this dotLottie has no animation \"{id}\" (`a/{id}.json` or `animations/{id}.json`), or it cannot be unpacked")))?;
    // A picture is named from the root of the archive (`images/img.png`), or by its
    // file name (alone, or after a folder written some other way, `/images/`): it is
    // then in `i/` or in `images/`.
    // (Each unpacked once, however many animations show it: what is unpacked counts against
    // what an archive may hold.)
    let unpacked = std::cell::RefCell::new(std::collections::HashMap::new());
    let file = |named: &str| {
        let last = named.rsplit('/').next().unwrap_or(named);
        let read = || ["i/", "images/", "f/"].iter().fold(zip.read(named), |found, folder| found.or_else(|| zip.read(&format!("{folder}{last}"))));
        unpacked.borrow_mut().entry(named.to_string()).or_insert_with(read).clone()
    };
    // (The layers its state machines listen on, by name: each a Node of its name.)
    let json = |path: String| {
        zip.read(&path).and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok())
    };
    let machines: Vec<&str> = manifest["stateMachines"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str()).collect();
    let read_machines: Vec<_> = machines.iter().map(|m| (*m, json(format!("s/{m}.json")))).collect();
    let listened: std::collections::BTreeSet<String> = read_machines
        .iter()
        .filter_map(|(_, m)| m.as_ref())
        .flat_map(|m| m["interactions"].as_array().into_iter().flatten().filter_map(|i| i["layerName"].as_str().map(String::from)))
        .collect();
    let (mut doc, mut notes, owners) = lottie::lottie(&animation, name, &file, &listened)?;
    // Its state machines, into the artboard of the animation (as the importer read it).
    let lottie: serde_json::Value = serde_json::from_slice(animation.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&animation)).unwrap_or_default();
    let mut said = std::collections::BTreeSet::new();
    // (One the manifest does not list, or in the `states/` that writers before 2.0 are said to
    // use, is not read: said.)
    if zip
        .names()
        .any(|file| file.starts_with("states/") || file.strip_prefix("s/").and_then(|f| f.strip_suffix(".json")).is_some_and(|m| !machines.contains(&m)))
    {
        said.insert("state machines of the archive that its manifest does not list");
    }
    // Its themes (`t/`, those its manifest lists), as values of its slots a state machine sets.
    let listed_themes: Vec<&str> = manifest["themes"].as_array().into_iter().flatten().filter_map(|t| t["id"].as_str()).collect();
    if zip
        .names()
        .any(|file| file.starts_with("themes/") || file.strip_prefix("t/").and_then(|f| f.strip_suffix(".json")).is_some_and(|t| !listed_themes.contains(&t)))
    {
        said.insert("themes of the archive that its manifest does not list");
    }
    let mut themes = Vec::new();
    for t in listed_themes {
        match json(format!("t/{t}.json")) {
            Some(theme) => themes.push((t.to_string(), theme)),
            None => drop(said.insert("a theme the archive lists and does not have (or that is not JSON)")),
        }
    }
    let has_themes = !themes.is_empty();
    let theming = if themes.is_empty() { None } else { first_artboard(&mut doc).and_then(|a| dotlottie::themes(a, id, &themes, &owners, &mut said)) };
    let mut renamed = std::collections::HashMap::new();
    // (How many keys its states' own stretches of the timeline may have, in all.)
    let mut keys = 1 << 18;
    for (m, machine) in read_machines {
        match (machine, first_artboard(&mut doc)) {
            (Some(machine), Some(artboard)) => {
                dotlottie::state_machine(artboard, &lottie, id, m, &machine, theming.as_ref(), &mut renamed, &mut keys, &mut said)
            }
            _ => drop(said.insert("a state machine the archive lists and does not have (or that is not JSON)")),
        }
    }
    // (Themes and no state machine: one of their own.)
    if let (Some(theming), Some(children)) = (&theming, first_artboard(&mut doc).and_then(|a| a["children"].as_array_mut())) {
        if !children.iter().any(|c| c["type"] == "StateMachine") {
            // (With a Layer that plays the timeline, as a player of the archive does: the machine
            // is what a host plays first.)
            let mut named = std::collections::BTreeSet::from(["timeline".to_string(), "timeline entry".to_string()]);
            let theme = dotlottie::theme_layer(theming, &mut named);
            let timeline = children.iter().find(|c| c["type"] == "Animation" && c["name"] == name).map(|a| a["name"].clone());
            let play = serde_json::json!({ "type": "Layer", "name": "timeline", "children": [
                { "type": "State", "name": "timeline entry", "kind": "entry", "children": [{ "type": "Transition", "to": "timeline" }] },
                { "type": "State", "name": "timeline", "animation": timeline } ] });
            let layers = if timeline.is_some() { vec![play, theme] } else { vec![theme] };
            children.push(serde_json::json!({ "type": "StateMachine", "name": "themes", "children": layers }));
        }
    }
    notes.extend(said.into_iter().map(String::from));
    // Each other animation is an artboard after it, by its id (once, and another name where
    // that is taken). A picture of it that one before has is that one; another under a name
    // taken is `{id}-{name}`, and its Images say so.
    let mut seen = std::collections::HashSet::from([id]);
    for other in listed.iter().copied().filter(|other| seen.insert(*other)) {
        let made = read(other)
            .ok_or_else(|| "it is not there".to_string())
            .and_then(|bytes| lottie::lottie(&bytes, other, &file, &Default::default()).map(|(d, n, _)| (d, n)).map_err(|e| e.0));
        let (more, said) = match made {
            Ok(made) => made,
            Err(why) => {
                notes.push(format!("the animation \"{other}\" of the archive ({why})"));
                continue;
            }
        };
        let children = doc["children"].as_array_mut().expect("a Lottie document has children");
        let mut renamed = std::collections::HashMap::new();
        for mut child in more["children"].as_array().cloned().unwrap_or_default() {
            let kind = child["type"].clone();
            let taken = |children: &[serde_json::Value], name: &str| children.iter().any(|have| have["type"] == kind && have["name"] == name);
            let named = child["name"].as_str().unwrap_or("").to_string();
            if kind == "ImageAsset" {
                if let Some(same) = children.iter().find(|have| have["type"] == "ImageAsset" && have["bytes"] == child["bytes"]) {
                    renamed.insert(named, same["name"].as_str().unwrap_or("").to_string());
                    continue;
                }
                if taken(children, &named) {
                    let to = free(format!("{other}-{named}"), |name| taken(children, name));
                    child["name"] = serde_json::json!(to);
                    renamed.insert(named, to);
                }
            } else {
                rename_assets(&mut child, &renamed);
                child["name"] = serde_json::json!(free(named, |name| taken(children, name)));
            }
            children.push(child);
        }
        notes.extend(said.into_iter().filter(|note| !notes.contains(note)).collect::<Vec<_>>());
    }
    // (Its themes change the first artboard's slots: another animation's keep their own.)
    let slotted = |a: &serde_json::Value| a["children"].as_array().is_some_and(|c| c.iter().any(|c| c["type"] == "ViewModel" && c["name"] == "slots"));
    if has_themes && doc["children"].as_array().is_some_and(|c| c.iter().filter(|c| c["type"] == "Artboard").skip(1).any(slotted)) {
        notes.push("themes of the archive's other animations (their slots keep their colors)".into());
    }
    Ok((doc, notes))
}

/// The first Artboard of a document: that of the animation an archive starts with.
fn first_artboard(doc: &mut serde_json::Value) -> Option<&mut serde_json::Value> {
    doc["children"].as_array_mut()?.iter_mut().find(|c| c["type"] == "Artboard")
}

/// `name`, or where `taken` says it is, the first of `name-2`, `name-3` ... that is not.
fn free(name: String, taken: impl Fn(&str) -> bool) -> String {
    if !taken(&name) {
        return name;
    }
    (2..).map(|n| format!("{name}-{n}")).find(|name| !taken(name)).expect("one is free")
}

/// What under `o` shows a picture by a name `renamed` gives another, by that one.
fn rename_assets(o: &mut serde_json::Value, renamed: &std::collections::HashMap<String, String>) {
    for key in ["asset", "texture"] {
        if let Some(to) = o[key].as_str().and_then(|asset| renamed.get(asset)) {
            o[key] = serde_json::json!(to);
        }
    }
    for child in o.get_mut("children").and_then(serde_json::Value::as_array_mut).into_iter().flatten() {
        rename_assets(child, renamed);
    }
}

/// Compile JSON source into objects, doing everything a plain compile cannot:
/// - `"@path"` assets resolve relative to `base_dir`;
/// - a 3D file referenced that way (`.obj`, `.gltf`, `.glb`, `.fbx`) is converted to Zuri's
///   packed mesh on the spot, so the source keeps pointing at the original asset (with its
///   texture coordinates; its texture is an ImageAsset of the source's own, the Model's `texture`);
/// - every ShaderAsset's WGSL is validated and translated to GLSL and HLSL;
/// - a FontAsset with `glyphs` is cut down to the glyphs the document can show.
pub fn compile(json: &str, base_dir: &Path) -> Result<Vec<zuri_core::format::RawObject>> {
    guarded(|| compiled(json, base_dir))
}

fn compiled(json: &str, base_dir: &Path) -> Result<Vec<zuri_core::format::RawObject>> {
    let read = |rel: &str| -> Result<Vec<u8>> {
        let path = base_dir.join(rel);
        let bytes = std::fs::read(&path).map_err(|e| Error(format!("cannot read {}: {e}", path.display())))?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        Ok(match ext.as_str() {
            "obj" => mesh::obj(&String::from_utf8_lossy(&bytes), path.parent())?.mesh.to_bytes(),
            "gltf" | "glb" => mesh::gltf(&bytes, path.parent())?.mesh.to_bytes(),
            "fbx" => mesh::fbx(&bytes, path.parent())?.mesh.to_bytes(),
            _ => bytes,
        })
    };
    let mut objects = zuri_core::json::compile(json, &read)?;
    subset_fonts(&mut objects);
    // A mesh no Model paints with a texture leaves its coordinates out: as it always was, for
    // a player before them (version 1).
    let painted: Vec<u64> = objects.iter().filter(|o| o.type_key == t::MODEL && o.uint(p::TEXTURE).is_some()).filter_map(|o| o.uint(p::ASSET)).collect();
    for (i, o) in objects.iter_mut().enumerate() {
        let Some((_, Value::Bytes(bytes))) =
            o.props.iter_mut().find(|(k, _)| *k == p::BYTES).filter(|_| o.type_key == t::MESH_ASSET && !painted.contains(&(i as u64)))
        else {
            continue;
        };
        if let Some(mut mesh) = Some(&*bytes).filter(|b| matches!(b.get(4), Some(&2 | &4))).and_then(|b| zuri_core::model::Mesh::parse(b).ok()) {
            mesh.uv.clear();
            *bytes = mesh.to_bytes();
        }
    }
    for (i, o) in objects.iter_mut().enumerate() {
        if o.type_key != t::SHADER_ASSET {
            continue;
        }
        let Some(wgsl) = o.str(p::WGSL).map(String::from) else { continue };
        let name = o.str(p::NAME).unwrap_or("").to_string();
        let shader = translate_shader(&wgsl).map_err(|e| Error(format!("ShaderAsset '{name}' (object {i}): {e}")))?;
        o.props.retain(|(k, _)| *k != p::GLSL && *k != p::HLSL);
        o.props.push((p::GLSL, Value::Bytes(shader.glsl.into_bytes())));
        o.props.push((p::HLSL, Value::Bytes(shader.hlsl.into_bytes())));
        o.props.sort_by_key(|(k, _)| *k);
    }
    Ok(objects)
}

/// Leave out the assets nothing refers to (an image, a font, a sound... no object names):
/// they would only weigh on the file. What came after one moves back, the parents and
/// references to it too.
// ponytail: a reference is a Ref property or a parent; a script that `require`s another
// by name (to come: docs/dev/scripting.md) must count here when it does.
pub fn leave_out_unused_assets(objects: &mut Vec<zuri_core::format::RawObject>) {
    use zuri_core::schema::{self, Kind};
    let is_ref = |key: u16| key == zuri_core::format::PARENT || schema::prop(key).is_some_and(|d| d.kind == Kind::Ref);
    let mut used = vec![false; objects.len()];
    for o in objects.iter() {
        for (key, value) in &o.props {
            if let (true, Value::Uint(at)) = (is_ref(*key), value) {
                if let Some(used) = used.get_mut(*at as usize) {
                    *used = true;
                }
            }
        }
    }
    let kept: Vec<bool> = (0..objects.len()).map(|i| used[i] || schema::ref_class(objects[i].type_key) != 5).collect();
    // (Where each kept one comes to: how many kept come before it.)
    let to: Vec<u64> = kept.iter().scan(0u64, |n, keep| Some(std::mem::replace(n, *n + u64::from(*keep)))).collect();
    let mut at = 0;
    objects.retain(|_| {
        at += 1;
        kept[at - 1]
    });
    for o in objects.iter_mut() {
        for (key, value) in o.props.iter_mut() {
            if let (true, Value::Uint(r)) = (is_ref(*key), value) {
                if let Some(moved) = to.get(*r as usize) {
                    *r = *moved;
                }
            }
        }
    }
}

/// Cut every FontAsset that has `glyphs` down to the characters the document can show in
/// it: the texts set in that font, every string a bind could put into a text (string
/// values, Option names, formats, what a Bind pads with; digits, a number's signs, the
/// comma and the space when something is bound to a text), and the characters `glyphs`
/// lists.
fn subset_fonts(objects: &mut [zuri_core::format::RawObject]) {
    let mut bound: String = objects.iter().flat_map(|o| [o.str(p::TEXT_VALUE), o.str(p::FORMAT), o.str(p::PAD_WITH)]).flatten().collect();
    bound.extend(objects.iter().filter(|o| o.type_key == t::OPTION).filter_map(|o| o.str(p::NAME)));
    if objects.iter().any(|o| o.type_key == t::BIND && o.uint(p::PROPERTY) == Some(p::TEXT as u64)) {
        // (With what a Bind may set a number off with, and fill a text with.)
        bound.push_str("0123456789.-, ");
    }
    // A text that is cut short ends in an ellipsis, or in full stops.
    // (Or may come to be: `overflow` can be keyed and bound.)
    if objects.iter().any(|o| o.uint(p::OVERFLOW) == Some(3) || o.uint(p::PROPERTY) == Some(p::OVERFLOW as u64)) {
        bound.push_str("\u{2026}.");
    }
    for i in 0..objects.len() {
        let o = &objects[i];
        let (t::FONT_ASSET, Some(listed), Some(font)) = (o.type_key, o.str(p::GLYPHS), o.bytes(p::BYTES)) else { continue };
        // A Run that names no font is set in its Text's.
        let font_of = |o: &zuri_core::format::RawObject| o.uint(p::ASSET).or_else(|| objects.get(o.parent().filter(|_| o.type_key == t::RUN)?)?.uint(p::ASSET));
        let texts = objects.iter().filter(|text| font_of(text) == Some(i as u64)).filter_map(|text| text.str(p::TEXT));
        // (A TextInput's font is typed in: what will be is not known, so it stays whole.)
        let typed = objects.iter().any(|input| input.type_key == t::TEXT_INPUT && font_of(input) == Some(i as u64));
        let small = font::subset(font, &texts.chain([bound.as_str(), listed]).collect::<String>()).filter(|_| !typed);
        let size = font.len();
        let o = &mut objects[i];
        // The built file does not say `glyphs` any more: its font holds what it holds, and
        // subsetting it again after a dump and an edit would silently lose characters.
        o.props.retain(|(k, _)| *k != p::GLYPHS);
        // A font this cannot subset (see font.rs) stays whole, and so does one that would not
        // get smaller.
        if let (Some(small), Some((_, bytes))) = (small.filter(|small| small.len() < size), o.props.iter_mut().find(|(k, _)| *k == p::BYTES)) {
            *bytes = Value::Bytes(small);
        }
    }
}

/// Compile JSON source into validated `.zur` bytes (see [`compile`]).
pub fn build(json: &str, base_dir: &Path) -> Result<Vec<u8>> {
    let mut objects = compile(json, base_dir)?;
    // (Checked whole first: an asset left out is still one that must be right, and what is
    // said of an object is where the source has it.)
    zuri_core::File::from_objects(objects.clone())?;
    leave_out_unused_assets(&mut objects);
    zuri_core::format::write(&objects, 0)
}
