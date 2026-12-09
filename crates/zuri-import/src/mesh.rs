//! 3D importers: OBJ, glTF / GLB and FBX -> Zuri's packed `Mesh`.
//!
//! All three bake node transforms and material base colors into one triangle list with
//! per-vertex position, normal, color and texture coordinates (where the source has them for
//! every corner), and bring the texture its materials are painted with (its encoded image): one
//! texture a model, so one whose materials are painted with more than one, or some with none,
//! comes in without it, and says so. A glTF's first skin comes in as the mesh's skeleton, with
//! the file's animations of its joints as clips; FBX's skins and animations do not.

use std::collections::HashMap;
use std::path::Path;
use zuri_core::model::Mesh;
use zuri_core::{Error, Result};

const GREY: [u8; 4] = [200, 200, 200, 255];
const IDENTITY4: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

fn color(rgba: [f32; 4]) -> [u8; 4] {
    rgba.map(|c| (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// A mesh, the encoded image (PNG, JPEG, ...) of its texture where it has one, and what of the
/// source did not come in.
pub struct Model {
    pub mesh: Mesh,
    pub texture: Option<Vec<u8>>,
    pub notes: Vec<String>,
}

/// Weld identical vertices (exporters like FBX emit three per triangle), then normalize.
/// `painted`: the texture of each material a triangle is of, in order (a name, or none); the
/// model's texture is theirs where they are all one, `read` the bytes of it.
fn done(mesh: Mesh, painted: &[Option<String>], read: impl Fn(&str) -> Option<Vec<u8>>, what: &str) -> Result<Model> {
    if mesh.idx.is_empty() {
        return Err(Error(format!("{what}: no triangles found")));
    }
    let mut notes = Vec::new();
    let texture = match painted.first() {
        Some(Some(first)) if painted.iter().all(|p| p.as_deref() == Some(first.as_str())) => {
            let bytes = read(first);
            if bytes.is_none() {
                notes.push(format!("{what}: its texture \"{first}\" was not found beside it: it shows its colors"));
            }
            bytes
        }
        _ if painted.iter().any(Option::is_some) => {
            notes.push(format!("{what}: its materials are not all painted with one texture, so it comes in without one (its colors show); a Model's `texture` paints all of it with one"));
            None
        }
        _ => None,
    };
    let has_normals = mesh.nrm.len() == mesh.pos.len();
    let has_uv = mesh.uv.len() == mesh.pos.len();
    let skin = mesh.skeleton.as_ref().map(|sk| &sk.skin).filter(|skin| skin.len() == mesh.pos.len());
    // (A skeleton without each vertex's joints moves nothing: left out.)
    let mut out =
        Mesh { skeleton: mesh.skeleton.clone().filter(|_| skin.is_some()).map(|sk| zuri_core::skin::Skeleton { skin: Vec::new(), ..sk }), ..Mesh::default() };
    // Key: bit patterns of position, normal, texture coordinates and skin, plus color.
    type Vertex = ([u32; 3], [u32; 3], [u32; 2], [u16; 4], [u32; 4], [u8; 4]);
    let mut seen: HashMap<Vertex, u32> = HashMap::new();
    for i in &mesh.idx {
        let i = *i as usize;
        let (pos, nrm, col) = (mesh.pos[i], if has_normals { mesh.nrm[i] } else { [0.0; 3] }, mesh.col.get(i).copied().unwrap_or(GREY));
        let uv = if has_uv { mesh.uv[i] } else { [0.0; 2] };
        let bound = skin.map_or(([0; 4], [0.0; 4]), |skin| skin[i]);
        let next = out.pos.len() as u32;
        let key = (pos.map(f32::to_bits), nrm.map(f32::to_bits), uv.map(f32::to_bits), bound.0, bound.1.map(f32::to_bits), col);
        out.idx.push(*seen.entry(key).or_insert_with(|| {
            out.pos.push(pos);
            if has_normals {
                out.nrm.push(nrm);
            }
            out.col.push(col);
            if has_uv {
                out.uv.push(uv);
            }
            if let Some(sk) = out.skeleton.as_mut() {
                sk.skin.push(bound);
            }
            next
        }));
    }
    out.finish();
    Ok(Model { mesh: out, texture, notes })
}

/// The bytes of a file a model names (a texture), beside it: in its folder or under it. Its
/// path as Windows writes it too (`tex\\wood.png`).
fn beside(dir: Option<&Path>, named: &str) -> Option<Vec<u8>> {
    let named = named.replace('\\', "/");
    let within = Path::new(&named).components().all(|part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir));
    dir.filter(|_| within).and_then(|dir| std::fs::read(dir.join(&named)).ok())
}

/// A URI's `%xx` escapes as the bytes they stand for (glTF's image URIs are escaped).
fn unescape(uri: &str) -> String {
    let b = uri.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// An `.mtl` map's file name: what is left after its options (`-s 1 1 1`, `-bm 0.5`, ...).
fn map_file<'a>(mut words: impl Iterator<Item = &'a str>) -> String {
    let mut rest = Vec::new();
    while let Some(w) = words.next() {
        let skip = match w {
            "-s" | "-o" | "-t" => 3,
            "-mm" => 2,
            _ if w.starts_with('-') && rest.is_empty() => 1,
            _ => {
                rest.push(w);
                0
            }
        };
        for _ in 0..skip {
            words.next();
        }
    }
    rest.join(" ")
}

/// Wavefront OBJ, with `Kd` / `d` colors and `map_Kd` textures from the companion `.mtl` when
/// `dir` is given (a textured material without `Kd` is white, its texture as it is).
pub fn obj(text: &str, dir: Option<&Path>) -> Result<Model> {
    let (mut pos, mut nrm) = (Vec::<[f32; 3]>::new(), Vec::<[f32; 3]>::new());
    let mut uvs = Vec::<[f32; 2]>::new();
    // Each material's color, whether its `Kd` was given, and its texture's file.
    let mut materials: HashMap<String, ([u8; 4], bool, Option<String>)> = HashMap::new();
    let (mut current, mut current_map) = (GREY, None::<String>);
    let mut painted = Vec::new();
    let mut mesh = Mesh::default();
    let (mut normals_complete, mut uvs_complete) = (true, true);
    let vec3 = |it: &mut std::str::SplitWhitespace, line: usize| -> Result<[f32; 3]> {
        let mut v = [0.0; 3];
        for c in &mut v {
            *c = it
                .next()
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|f| f.is_finite())
                .ok_or_else(|| Error(format!("OBJ line {line}: expected three numbers")))?;
        }
        Ok(v)
    };
    for (n, line) in text.lines().enumerate() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("v") => pos.push(vec3(&mut it, n + 1)?),
            Some("vn") => nrm.push(vec3(&mut it, n + 1)?),
            // (OBJ's v is up: down from the top here, as the texture's rows.)
            Some("vt") => {
                let mut uv = it.map_while(|s| s.parse::<f32>().ok().filter(|f| f.is_finite()));
                uvs.push([uv.next().unwrap_or(0.0), 1.0 - uv.next().unwrap_or(0.0)]);
            }
            Some("mtllib") => {
                let Some(text) = it.next().and_then(|f| beside(dir, f)).map(|b| String::from_utf8_lossy(&b).into_owned()) else { continue };
                let mut name = String::new();
                for l in text.lines() {
                    let mut m = l.split_whitespace();
                    match m.next() {
                        Some("newmtl") => name = m.next().unwrap_or("").to_string(),
                        Some("Kd") => {
                            let c: Vec<f32> = m.filter_map(|s| s.parse().ok()).collect();
                            if c.len() == 3 {
                                let material = materials.entry(name.clone()).or_insert((GREY, false, None));
                                material.0[..3].copy_from_slice(&color([c[0], c[1], c[2], 1.0])[..3]);
                                material.1 = true;
                            }
                        }
                        Some("d") => {
                            if let Some(a) = m.next().and_then(|s| s.parse::<f32>().ok()) {
                                materials.entry(name.clone()).or_insert((GREY, false, None)).0[3] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                            }
                        }
                        Some("map_Kd") => materials.entry(name.clone()).or_insert((GREY, false, None)).2 = Some(map_file(m)).filter(|f| !f.is_empty()),
                        _ => {}
                    }
                }
            }
            Some("usemtl") => {
                let material = it.next().and_then(|m| materials.get(m));
                current_map = material.and_then(|m| m.2.clone());
                // (Textured, and no `Kd`: white, the texture as it is.)
                current = material.map_or(GREY, |(c, kd, map)| if map.is_some() && !kd { [255, 255, 255, c[3]] } else { *c });
            }
            Some("f") => {
                let mut corners = Vec::new();
                for corner in it {
                    let mut parts = corner.split('/');
                    // Indices are 1-based; negative ones count back from the end.
                    let resolve = |s: Option<&str>, len: usize| -> Option<usize> {
                        let i: i64 = s?.parse().ok()?;
                        let i = if i < 0 { len as i64 + i } else { i - 1 };
                        (i >= 0 && (i as usize) < len).then_some(i as usize)
                    };
                    let p = resolve(parts.next(), pos.len()).ok_or_else(|| Error(format!("OBJ line {}: bad vertex index in \"{corner}\"", n + 1)))?;
                    let vt = resolve(parts.next(), uvs.len());
                    let vn = resolve(parts.next(), nrm.len());
                    normals_complete &= vn.is_some();
                    uvs_complete &= vt.is_some();
                    // One vertex per corner; `done` welds the identical ones.
                    corners.push(mesh.pos.len() as u32);
                    mesh.pos.push(pos[p]);
                    mesh.nrm.push(vn.map_or([0.0; 3], |i| nrm[i]));
                    mesh.uv.push(vt.map_or([0.0; 2], |i| uvs[i]));
                    mesh.col.push(current);
                }
                for i in 1..corners.len().saturating_sub(1) {
                    mesh.idx.extend([corners[0], corners[i], corners[i + 1]]);
                    painted.push(current_map.clone());
                }
            }
            _ => {}
        }
    }
    if !normals_complete {
        mesh.nrm.clear(); // finish() derives smooth normals
    }
    if !uvs_complete {
        mesh.uv.clear();
    }
    done(mesh, &painted, |file| beside(dir, file), "OBJ")
}

type Mat4 = [[f32; 4]; 4];

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|c| std::array::from_fn(|r| (0..4).map(|k| a[k][r] * b[c][k]).sum()))
}
fn point(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r])
}
fn direction(m: &Mat4, d: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[0][r] * d[0] + m[1][r] * d[1] + m[2][r] * d[2])
}

/// glTF 2.0: `.glb`, or `.gltf` with embedded or external (`dir`-relative) buffers, and the
/// first base color texture (in a buffer, a data URI, or a file beside it).
pub fn gltf(bytes: &[u8], dir: Option<&Path>) -> Result<Model> {
    let file = gltf::Gltf::from_slice(bytes).map_err(|e| Error(format!("glTF: {e}")))?;
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    for buffer in file.document.buffers() {
        buffers.push(match buffer.source() {
            gltf::buffer::Source::Bin => file.blob.clone().ok_or_else(|| Error("glTF: the binary chunk is missing".into()))?,
            gltf::buffer::Source::Uri(uri) => match uri.split_once(";base64,") {
                Some((_, data)) => zuri_core::json::base64_decode(data).ok_or_else(|| Error("glTF: a buffer has invalid base64".into()))?,
                None => {
                    let path = dir.ok_or_else(|| Error(format!("glTF: external buffer \"{uri}\" needs a file path to resolve against")))?.join(uri);
                    std::fs::read(&path).map_err(|e| Error(format!("glTF: cannot read {}: {e}", path.display())))?
                }
            },
        });
    }
    let mut mesh = Mesh::default();
    // (Each triangle's texture, by its index in the file.)
    let mut painted = Vec::new();
    let mut uvs_complete = true;
    let scene = file.document.default_scene().or_else(|| file.document.scenes().next());
    // The skin its first skinned mesh has: its meshes' vertices on it (each vertex's joints in
    // the skin's own order), the rest's on none; every node's place at rest and its parent.
    let skin = file.document.nodes().find_map(|n| n.mesh().and(n.skin()));
    let mut bound: Vec<Option<([u16; 4], [f32; 4])>> = Vec::new();
    let mut worlds: HashMap<usize, Mat4> = HashMap::new();
    let mut parents: HashMap<usize, usize> = HashMap::new();
    let mut stack: Vec<(gltf::Node, Mat4)> = scene.iter().flat_map(|s| s.nodes()).map(|n| (n, IDENTITY4)).collect();
    while let Some((node, parent)) = stack.pop() {
        let world = mat_mul(&parent, &node.transform().matrix());
        worlds.insert(node.index(), world);
        parents.extend(node.children().map(|c| (c.index(), node.index())));
        stack.extend(node.children().map(|c| (c, world)));
        let Some(m) = node.mesh() else { continue };
        // (A skinned mesh is where its skin puts it: its node's own place is not used.)
        let skinned = skin.as_ref().is_some_and(|skin| node.skin().is_some_and(|s| s.index() == skin.index()));
        let world = if skinned { IDENTITY4 } else { world };
        for prim in m.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
            let reader = prim.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let Some(positions) = reader.read_positions() else { continue };
            let base = mesh.pos.len() as u32;
            let positions: Vec<[f32; 3]> = positions.collect();
            let tint = prim.material().pbr_metallic_roughness().base_color_factor();
            let colors: Option<Vec<[f32; 4]>> = reader.read_colors(0).map(|c| c.into_rgba_f32().collect());
            // (Its texture's coordinates, of the set it names; glTF's v is down already.)
            let texture = prim.material().pbr_metallic_roughness().base_color_texture();
            let uvs: Option<Vec<[f32; 2]>> = reader.read_tex_coords(texture.as_ref().map_or(0, |info| info.tex_coord())).map(|t| t.into_f32().collect());
            uvs_complete &= uvs.is_some();
            let indices: Vec<u32> = match reader.read_indices() {
                Some(i) => i.into_u32().collect(),
                None => (0..positions.len() as u32).collect(),
            };
            if indices.iter().any(|i| *i as usize >= positions.len()) {
                return Err(Error("glTF: an index points past the end of its vertex data".into()));
            }
            let normals: Vec<[f32; 3]> = match reader.read_normals() {
                Some(n) => n.collect(),
                None => {
                    // Derive smooth normals for just this primitive.
                    let mut part = Mesh { pos: positions.clone(), idx: indices.clone(), ..Default::default() };
                    part.finish();
                    part.nrm
                }
            };
            let joints: Option<Vec<[u16; 4]>> = reader.read_joints(0).filter(|_| skinned).map(|j| j.into_u16().collect());
            let weights: Option<Vec<[f32; 4]>> = reader.read_weights(0).filter(|_| skinned).map(|w| w.into_f32().collect());
            for (i, p) in positions.iter().enumerate() {
                bound.push(joints.as_ref().zip(weights.as_ref()).and_then(|(j, w)| Some((*j.get(i)?, *w.get(i)?))));
                mesh.pos.push(point(&world, *p));
                mesh.nrm.push(direction(&world, normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0])));
                let c = colors.as_ref().and_then(|c| c.get(i)).copied().unwrap_or([1.0; 4]);
                mesh.col.push(color(std::array::from_fn(|k| c[k] * tint[k])));
                mesh.uv.push(uvs.as_ref().and_then(|u| u.get(i)).copied().unwrap_or([0.0; 2]));
            }
            mesh.idx.extend(indices.iter().map(|i| base + i));
            painted.extend(std::iter::repeat_n(texture.map(|info| info.texture().index().to_string()), indices.len() / 3));
        }
    }
    if !uvs_complete {
        mesh.uv.clear();
    }
    let mut notes = Vec::new();
    if let Some(skin) = skin.filter(|_| bound.iter().any(Option::is_some)) {
        match skeleton(&file.document, &skin, &buffers, &bound, &worlds, &parents) {
            Ok(sk) => mesh.skeleton = Some(sk),
            Err(why) => notes.push(format!("glTF: {why}: it comes in at rest, without its skin")),
        }
    }
    let read = |index: &str| -> Option<Vec<u8>> {
        let texture = file.document.textures().nth(index.parse().ok()?)?;
        match texture.source().source() {
            gltf::image::Source::View { view, .. } => buffers.get(view.buffer().index())?.get(view.offset()..view.offset() + view.length()).map(<[u8]>::to_vec),
            gltf::image::Source::Uri { uri, .. } => match uri.split_once(";base64,") {
                Some((_, data)) => zuri_core::json::base64_decode(data),
                None => beside(dir, &unescape(uri)),
            },
        }
    };
    let mut model = done(mesh, &painted, read, "glTF")?;
    model.notes.extend(notes);
    Ok(model)
}

/// Column after column, as one array (`zuri_core::skin`'s order).
fn flat(m: &Mat4) -> zuri_core::skin::M4 {
    m.as_flattened().try_into().unwrap()
}

/// A glTF skin as Zuri's skeleton: its joints, parents first (one whose parent is no joint hangs
/// where that parent is at rest); each vertex's joints (`bound`, in the skin's order: none, one
/// joint more that never moves, for a mesh not on it) and weights; the file's animations of its
/// joints as clips (a cubic spline's keys by their values: what is between them, straight).
/// Why not, where it cannot be one: past the joints a skeleton holds, or a number not finite.
fn skeleton(
    document: &gltf::Document,
    skin: &gltf::Skin,
    buffers: &[Vec<u8>],
    bound: &[Option<([u16; 4], [f32; 4])>],
    worlds: &HashMap<usize, Mat4>,
    parents: &HashMap<usize, usize>,
) -> std::result::Result<zuri_core::skin::Skeleton, String> {
    use zuri_core::skin::{Channel, Clip, Joint, Skeleton, IDENTITY};
    let nodes: Vec<gltf::Node> = skin.joints().collect();
    if nodes.len() >= 4096 {
        return Err("its skin has more than 4095 joints".into());
    }
    let depth = |mut n: usize| {
        let mut d = 0;
        while let Some(p) = parents.get(&n) {
            (n, d) = (*p, d + 1);
        }
        d
    };
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_key(|i| depth(nodes[*i].index()));
    let ours: HashMap<usize, u32> = order.iter().enumerate().map(|(o, i)| (nodes[*i].index(), o as u32)).collect();
    let inverse: Vec<Mat4> = skin.reader(|b| buffers.get(b.index()).map(Vec::as_slice)).read_inverse_bind_matrices().map(|m| m.collect()).unwrap_or_default();
    let mut sk = Skeleton::default();
    for i in &order {
        let node = &nodes[*i];
        let parent = parents.get(&node.index());
        let (t, r, s) = node.transform().decomposed();
        sk.joints.push(Joint {
            parent: parent.and_then(|p| ours.get(p)).copied().unwrap_or(u32::MAX),
            base: parent.filter(|p| !ours.contains_key(p)).and_then(|p| worlds.get(p)).map_or(IDENTITY, flat),
            rest: [t[0], t[1], t[2], r[0], r[1], r[2], r[3], s[0], s[1], s[2]],
            inverse_bind: inverse.get(*i).map_or(IDENTITY, flat),
        });
    }
    let still = sk.joints.len() as u16;
    if bound.iter().any(Option::is_none) {
        sk.joints.push(Joint { parent: u32::MAX, base: IDENTITY, rest: [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], inverse_bind: IDENTITY });
    }
    // (Each vertex's joints as ours, its weights adding up to 1.)
    sk.skin = bound
        .iter()
        .map(|b| match b {
            Some((joints, weights)) => {
                let sum: f32 = weights.iter().sum();
                let joints = joints.map(|j| nodes.get(j as usize).and_then(|n| ours.get(&n.index())).copied().unwrap_or(0) as u16);
                if sum > 0.0 {
                    (joints, weights.map(|w| w / sum))
                } else {
                    (joints, [1.0, 0.0, 0.0, 0.0])
                }
            }
            None => ([still, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
        })
        .collect();
    for (a, animation) in document.animations().enumerate() {
        let mut clip = Clip { name: animation.name().map_or_else(|| format!("clip {}", a + 1), String::from), duration: 0.0, channels: Vec::new() };
        for channel in animation.channels() {
            let Some(joint) = ours.get(&channel.target().node().index()) else { continue };
            let reader = channel.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let (Some(times), Some(outputs)) = (reader.read_inputs(), reader.read_outputs()) else { continue };
            let times: Vec<f32> = times.collect();
            let (what, values): (u8, Vec<f32>) = match outputs {
                gltf::animation::util::ReadOutputs::Translations(t) => (0, t.flatten().collect()),
                gltf::animation::util::ReadOutputs::Rotations(r) => (1, r.into_f32().flatten().collect()),
                gltf::animation::util::ReadOutputs::Scales(s) => (2, s.flatten().collect()),
                gltf::animation::util::ReadOutputs::MorphTargetWeights(_) => continue,
            };
            let size = if what == 1 { 4 } else { 3 };
            let interpolation = channel.sampler().interpolation();
            // (A cubic spline's key is its in-tangent, value, out-tangent: the value.)
            let values: Vec<f32> = if interpolation == gltf::animation::Interpolation::CubicSpline {
                values.chunks(size * 3).flat_map(|key| key.get(size..size * 2).unwrap_or_default().to_vec()).collect()
            } else {
                values
            };
            if times.is_empty() || values.len() != times.len() * size || times.iter().chain(&values).any(|v| !v.is_finite()) {
                continue;
            }
            clip.duration = clip.duration.max(times.iter().copied().fold(0.0, f32::max));
            clip.channels.push(Channel { joint: *joint, what, steps: interpolation == gltf::animation::Interpolation::Step, times, values });
        }
        if !clip.channels.is_empty() {
            sk.clips.push(clip);
        }
    }
    let numbers = sk.joints.iter().flat_map(|j| j.base.iter().chain(&j.rest).chain(&j.inverse_bind)).chain(sk.skin.iter().flat_map(|s| &s.1));
    if numbers.clone().any(|v| !v.is_finite()) {
        return Err("its skin has a number that is not finite".into());
    }
    Ok(sk)
}

/// FBX (binary or ASCII, any version ufbx reads), and its base color (or diffuse) texture:
/// embedded in the file, or a file beside it (`dir`). A textured material is white, its texture
/// as it is (FBX's tools let a texture stand for the color).
pub fn fbx(bytes: &[u8], dir: Option<&Path>) -> Result<Model> {
    let opts = ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes::right_handed_y_up(),
        target_unit_meters: 1.0,
        generate_missing_normals: true,
        ..Default::default()
    };
    let scene = ufbx::load_memory(bytes, opts).map_err(|e| Error(format!("FBX: {}", e.description)))?;
    let mut mesh = Mesh::default();
    // (Each triangle's texture, by its element's id; the bytes of each, embedded or beside it.)
    let mut painted = Vec::new();
    let mut textures: HashMap<String, Option<Vec<u8>>> = HashMap::new();
    let mut uvs_complete = true;
    let mut tri = Vec::new();
    for node in &scene.nodes {
        let Some(m) = &node.mesh else { continue };
        let world = &node.geometry_to_world;
        for (f, face) in m.faces.iter().enumerate() {
            let material = m.face_material.get(f).and_then(|i| m.materials.get(*i as usize));
            let texture = material.and_then(|mat| mat.pbr.base_color.texture.as_ref().or(mat.fbx.diffuse_color.texture.as_ref()));
            let id = texture.map(|t| {
                let id = t.element.element_id.to_string();
                textures.entry(id.clone()).or_insert_with(|| if t.content.is_empty() { beside(dir, &t.relative_filename) } else { Some(t.content.to_vec()) });
                id
            });
            let tint = if texture.is_some() {
                [1.0; 4]
            } else {
                material.map_or([0.8, 0.8, 0.8, 1.0], |mat| {
                    let map = if mat.pbr.base_color.has_value { &mat.pbr.base_color } else { &mat.fbx.diffuse_color };
                    let v = map.value_vec4;
                    if map.has_value {
                        [v.x as f32, v.y as f32, v.z as f32, 1.0]
                    } else {
                        [0.8, 0.8, 0.8, 1.0]
                    }
                })
            };
            ufbx::triangulate_face_vec(&mut tri, m, *face);
            painted.extend(std::iter::repeat_n(id, tri.len() / 3));
            uvs_complete &= m.vertex_uv.exists;
            for ix in &tri {
                let ix = *ix as usize;
                let p = ufbx::transform_position(world, m.vertex_position[ix]);
                let n = if m.vertex_normal.exists { ufbx::transform_direction(world, m.vertex_normal[ix]) } else { ufbx::Vec3::default() };
                let c = if m.vertex_color.exists {
                    let c = m.vertex_color[ix];
                    [c.x as f32 * tint[0], c.y as f32 * tint[1], c.z as f32 * tint[2], c.w as f32]
                } else {
                    tint
                };
                mesh.idx.push(mesh.pos.len() as u32);
                mesh.pos.push([p.x as f32, p.y as f32, p.z as f32]);
                mesh.nrm.push([n.x as f32, n.y as f32, n.z as f32]);
                mesh.col.push(color(c));
                // (FBX's v is up: down from the top here, as the texture's rows.)
                let uv = if m.vertex_uv.exists { m.vertex_uv[ix] } else { ufbx::Vec2::default() };
                mesh.uv.push([uv.x as f32, 1.0 - uv.y as f32]);
            }
        }
    }
    if !uvs_complete {
        mesh.uv.clear();
    }
    done(mesh, &painted, |id| textures.get(id).cloned().flatten(), "FBX")
}
