//! 3D importers: OBJ, glTF / GLB and FBX -> Zuri's packed `Mesh`.
//!
//! All three bake node transforms and material base colors into one triangle list with
//! per-vertex position, normal, color and texture coordinates (where the source has them for
//! every corner), and bring the texture its materials are painted with (its encoded image): one
//! texture a model, so one whose materials are painted with more than one, or some with none,
//! comes in without it, and says so. A glTF's or FBX's first skin comes in as the mesh's
//! skeleton, with the file's animations of its joints as clips; a glTF's first mesh's morph
//! targets, or an FBX's blend shapes, come in as its morphs, their weights' animations as clips.

use std::collections::HashMap;
use std::path::Path;
use zuri_core::model::Mesh;
use zuri_core::{Error, Result};

const GREY: [u8; 4] = [200, 200, 200, 255];
/// A morph's moves: each vertex's, and each vertex's normal's.
// ponytail: every vertex's moves for every morph, kept whole until welded (52 shapes on 120k
// corners is about 150 MB at import); kept sparse (the vertices a morph moves) if a face's file shows it.
type Moves = (Vec<[f32; 3]>, Vec<[f32; 3]>);

/// A normal's move as long as the normal it moves (`len`, its length in the scene): the node's
/// scale out, as `finish` takes it out of the normals; none for a normal of no length.
fn normal_move(d: [f32; 3], len: f32) -> [f32; 3] {
    if len > 1e-12 {
        d.map(|c| c / len)
    } else {
        [0.0; 3]
    }
}
const IDENTITY4: Mat4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// A color component as light is counted (glTF's factors and vertex colors), as sRGB writes it.
fn srgb(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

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
    let morphs = mesh.skeleton.as_ref().map_or(&[][..], |sk| &sk.morphs[..]);
    // (A skeleton without each vertex's joints moves nothing, and is left out, but for its morphs.)
    let kept = mesh.skeleton.clone().filter(|sk| skin.is_some() || sk.joints.is_empty() && !sk.morphs.is_empty());
    let mut out = Mesh {
        skeleton: kept.map(|sk| zuri_core::skin::Skeleton {
            skin: Vec::new(),
            morphs: sk.morphs.iter().map(|m| zuri_core::skin::Morph { positions: Vec::new(), normals: Vec::new(), ..m.clone() }).collect(),
            ..sk
        }),
        ..Mesh::default()
    };
    // Key: bit patterns of position, normal, texture coordinates, skin and morphs' moves, plus color.
    type Vertex = ([u32; 3], [u32; 3], [u32; 2], [u16; 4], [u32; 4], Vec<u32>, [u8; 4]);
    let mut seen: HashMap<Vertex, u32> = HashMap::new();
    for i in &mesh.idx {
        let i = *i as usize;
        let (pos, nrm, col) = (mesh.pos[i], if has_normals { mesh.nrm[i] } else { [0.0; 3] }, mesh.col.get(i).copied().unwrap_or(GREY));
        let uv = if has_uv { mesh.uv[i] } else { [0.0; 2] };
        let bound = skin.map_or(([0; 4], [0.0; 4]), |skin| skin[i]);
        let next = out.pos.len() as u32;
        let moved: Vec<u32> = morphs.iter().flat_map(|m| m.positions.get(i).into_iter().chain(m.normals.get(i)).flatten().map(|v| v.to_bits())).collect();
        let key = (pos.map(f32::to_bits), nrm.map(f32::to_bits), uv.map(f32::to_bits), bound.0, bound.1.map(f32::to_bits), moved, col);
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
                if skin.is_some() {
                    sk.skin.push(bound);
                }
                for (to, from) in sk.morphs.iter_mut().zip(morphs) {
                    to.positions.extend(from.positions.get(i));
                    to.normals.extend(from.normals.get(i));
                }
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
    // (A line that ends in a `\` goes on in the next, but not a comment, which may end in a path.)
    let whole = |line: &str| match line.strip_suffix('\\') {
        Some(part) if !line.contains('#') => format!("{part} "),
        _ => format!("{line}\n"),
    };
    let text: String = text.lines().map(whole).collect();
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
                // (One file whose name has spaces in it, or several.)
                let files: Vec<&str> = it.collect();
                let whole = beside(dir, &files.join(" ")).map(|b| vec![b]);
                let found = whole.unwrap_or_else(|| files.iter().filter_map(|f| beside(dir, f)).collect());
                let text = found.iter().map(|b| String::from_utf8_lossy(b)).collect::<Vec<_>>().join("\n");
                let mut name = String::new();
                for l in text.lines() {
                    let mut m = l.split_whitespace();
                    match m.next() {
                        // (A name may have spaces in it: to the end of the line.)
                        Some("newmtl") => name = m.collect::<Vec<_>>().join(" "),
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
                let named: Vec<&str> = it.collect();
                let material = materials.get(&named.join(" ")).or_else(|| materials.get(*named.first()?));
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

/// What `m` does to a surface's normals: they stay at a right angle to it where it is sized
/// more one way than another (the inverse turned over, but for its size, which is taken out of
/// a normal after; so it is there for one that is flat too).
fn for_normals(m: &Mat4) -> Mat4 {
    let [a, b, c] = [0, 1, 2].map(|k| [m[k][0], m[k][1], m[k][2]]);
    let cross = |a: [f32; 3], b: [f32; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let columns = [cross(b, c), cross(c, a), cross(a, b)];
    let turned: f32 = (0..3).map(|k| a[k] * columns[0][k]).sum();
    let sign = if turned < 0.0 { -1.0 } else { 1.0 };
    let [x, y, z] = columns.map(|v| [v[0] * sign, v[1] * sign, v[2] * sign, 0.0]);
    [x, y, z, [0.0, 0.0, 0.0, 1.0]]
}

/// How many values the vertices and triangles of a glTF may be read from, one read again for
/// each place it is in: a file of a few bytes can say it has any number (an accessor needs no
/// data behind it), or show one mesh over and over.
const VALUES: usize = 1 << 25;

fn too_large() -> Error {
    Error(format!("glTF: its meshes come to more than {VALUES} values: too large to import"))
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
                // (Beside it or under its folder, as its pictures: a file from anywhere else is
                // not a model's to name.)
                None => {
                    dir.ok_or_else(|| Error(format!("glTF: external buffer \"{uri}\" needs a file path to resolve against")))?;
                    beside(dir, &unescape(uri))
                        .ok_or_else(|| Error(format!("glTF: cannot read \"{uri}\" (looked for in the file's own folder, or under it)")))?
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
    // (Of the nodes in the scene: one outside it is never drawn.)
    let mut in_scene: Vec<gltf::Node> = Vec::new();
    let mut walk: Vec<gltf::Node> = scene.iter().flat_map(|s| s.nodes()).collect();
    let mut met = std::collections::HashSet::new();
    while let Some(n) = walk.pop() {
        // (The format's nodes are trees. One that is in two places, twenty times over, is a million.)
        if !met.insert(n.index()) {
            return Err(Error(format!("glTF: node {} is in two places, or in itself", n.index())));
        }
        walk.extend(n.children());
        in_scene.push(n);
    }
    // (An accessor of no data is all zeros: as many as it says.)
    let empty: usize = file.document.accessors().filter(|a| a.view().is_none()).map(|a| a.count()).fold(0, usize::saturating_add);
    let mut values = VALUES.checked_sub(empty).ok_or_else(too_large)?;
    let skin = in_scene.iter().find_map(|n| n.mesh().and(n.skin()));
    let mut bound: Vec<Option<([u16; 4], [f32; 4])>> = Vec::new();
    // The morph targets of its first mesh that has them (the node it is on, how many, their
    // weights at rest): each vertex's moves toward each, none for the rest's vertices.
    // (Their names, where the mesh's extras give them: Blender's `targetNames`, its shape keys'.)
    let morphed: Option<(usize, usize, Vec<f32>, Vec<String>)> = in_scene.iter().find_map(|n| {
        let m = n.mesh()?;
        let targets = m.primitives().map(|p| p.morph_targets().len()).max().filter(|t| *t > 0)?;
        let extras = m.extras().as_ref().and_then(|e| serde_json::from_str::<serde_json::Value>(e.get()).ok());
        let names = extras
            .and_then(|v| v["targetNames"].as_array().map(|a| a.iter().map(|n| n.as_str().unwrap_or_default().to_string()).collect()))
            .unwrap_or_default();
        Some((n.index(), targets, n.weights().or(m.weights()).unwrap_or_default().to_vec(), names))
    });
    let mut moves: Vec<Moves> = vec![(Vec::new(), Vec::new()); morphed.as_ref().map_or(0, |m| m.1)];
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
        let upright = for_normals(&world);
        for prim in m.primitives().filter(|p| p.mode() == gltf::mesh::Mode::Triangles) {
            let counts = prim.attributes().map(|a| a.1).chain(prim.indices()).map(|a| a.count());
            let moved = prim.morph_targets().flat_map(|t| [t.positions(), t.normals()]).flatten().map(|a| a.count());
            values = counts.chain(moved).try_fold(values, usize::checked_sub).ok_or_else(too_large)?;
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
            let targets: Vec<Moves> = if morphed.as_ref().is_some_and(|m| m.0 == node.index()) {
                reader.read_morph_targets().map(|(p, n, _)| (p.map(|p| p.collect()).unwrap_or_default(), n.map(|n| n.collect()).unwrap_or_default())).collect()
            } else {
                Vec::new()
            };
            let joints: Option<Vec<[u16; 4]>> = reader.read_joints(0).filter(|_| skinned).map(|j| j.into_u16().collect());
            let weights: Option<Vec<[f32; 4]>> = reader.read_weights(0).filter(|_| skinned).map(|w| w.into_f32().collect());
            for (i, p) in positions.iter().enumerate() {
                bound.push(joints.as_ref().zip(weights.as_ref()).and_then(|(j, w)| Some((*j.get(i)?, *w.get(i)?))));
                mesh.pos.push(point(&world, *p));
                mesh.nrm.push(direction(&upright, normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0])));
                let c = colors.as_ref().and_then(|c| c.get(i)).copied().unwrap_or([1.0; 4]);
                // (Linear, both; the alpha is as it is.)
                let mut paint: [f32; 4] = std::array::from_fn(|k| if k < 3 { srgb(c[k] * tint[k]) } else { c[k] * tint[k] });
                // (Of a material that is opaque, as one is unless it says, no alpha counts.)
                if prim.material().alpha_mode() == gltf::material::AlphaMode::Opaque {
                    paint[3] = 1.0;
                }
                mesh.col.push(color(paint));
                mesh.uv.push(uvs.as_ref().and_then(|u| u.get(i)).copied().unwrap_or([0.0; 2]));
                for (k, (to, toward)) in moves.iter_mut().enumerate() {
                    let target = targets.get(k);
                    to.push(direction(&world, target.and_then(|t| t.0.get(i)).copied().unwrap_or([0.0; 3])));
                    // (A normal's move as long as the normal it moves: the node's scale out, as
                    // `finish` takes it out of the normals.)
                    let len = direction(&upright, normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0])).iter().map(|c| c * c).sum::<f32>().sqrt();
                    toward.push(normal_move(direction(&upright, target.and_then(|t| t.1.get(i)).copied().unwrap_or([0.0; 3])), len));
                }
            }
            mesh.idx.extend(indices.iter().map(|i| base + i));
            painted.extend(std::iter::repeat_n(texture.map(|info| info.texture().index().to_string()), indices.len() / 3));
        }
    }
    if !uvs_complete {
        mesh.uv.clear();
    }
    let mut notes = Vec::new();
    let (mut sk, ours) = match skin.filter(|_| bound.iter().any(Option::is_some)).map(|skin| skeleton(&skin, &buffers, &bound, &worlds, &parents)) {
        Some(Ok(joined)) => joined,
        Some(Err(why)) => {
            notes.push(format!("glTF: {why}: it comes in at rest, without its skin"));
            Default::default()
        }
        None => Default::default(),
    };
    if let Some((_, _, rest, names)) = &morphed {
        sk.morphs = moves
            .into_iter()
            .enumerate()
            .map(|(k, (positions, normals))| zuri_core::skin::Morph {
                name: names.get(k).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| format!("morph {}", k + 1)),
                weight: rest.get(k).copied().unwrap_or(0.0),
                positions,
                normals,
            })
            .collect();
    }
    sk.clips = clips(&file.document, &buffers, &ours, morphed.as_ref().map(|m| (m.0, m.1)));
    if !sk.joints.is_empty() || !sk.morphs.is_empty() {
        match finite(sk) {
            Ok(sk) => mesh.skeleton = Some(sk),
            Err(why) => notes.push(format!("glTF: {why}: it comes in at rest, without its skin or morphs")),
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
    skin: &gltf::Skin,
    buffers: &[Vec<u8>],
    bound: &[Option<([u16; 4], [f32; 4])>],
    worlds: &HashMap<usize, Mat4>,
    parents: &HashMap<usize, usize>,
) -> std::result::Result<(zuri_core::skin::Skeleton, HashMap<usize, u32>), String> {
    use zuri_core::skin::{Joint, Skeleton, IDENTITY};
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
    bind(&mut sk, bound, |j| nodes.get(j as usize).and_then(|n| ours.get(&n.index())).copied().unwrap_or(0) as u16);
    Ok((sk, ours))
}

/// The file's animations of its joints (`ours`, by node) and of the morph targets' weights (of
/// `morphed`: its node, and how many), as clips (a cubic spline's keys by their values: what is
/// between them, straight).
fn clips(document: &gltf::Document, buffers: &[Vec<u8>], ours: &HashMap<usize, u32>, morphed: Option<(usize, usize)>) -> Vec<zuri_core::skin::Clip> {
    use zuri_core::skin::{Channel, Clip};
    let mut all = Vec::new();
    for (a, animation) in document.animations().enumerate() {
        let mut clip = Clip { name: animation.name().map_or_else(|| format!("clip {}", a + 1), String::from), duration: 0.0, channels: Vec::new() };
        for channel in animation.channels() {
            let node = channel.target().node().index();
            let reader = channel.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let (Some(times), Some(outputs)) = (reader.read_inputs(), reader.read_outputs()) else { continue };
            let times: Vec<f32> = times.collect();
            let (joint, what, values): (u32, u8, Vec<f32>) = match (outputs, ours.get(&node)) {
                (gltf::animation::util::ReadOutputs::Translations(t), Some(j)) => (*j, 0, t.flatten().collect()),
                (gltf::animation::util::ReadOutputs::Rotations(r), Some(j)) => (*j, 1, r.into_f32().flatten().collect()),
                (gltf::animation::util::ReadOutputs::Scales(s), Some(j)) => (*j, 2, s.flatten().collect()),
                (gltf::animation::util::ReadOutputs::MorphTargetWeights(w), _) if morphed.is_some_and(|m| m.0 == node) => (0, 3, w.into_f32().collect()),
                _ => continue,
            };
            let size = [3, 4, 3, morphed.map_or(0, |m| m.1)][what as usize];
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
            clip.channels.push(Channel { joint, what, steps: interpolation == gltf::animation::Interpolation::Step, times, values });
        }
        if !clip.channels.is_empty() {
            all.push(clip);
        }
    }
    all
}

/// Each vertex's joints (by `joint`, from its file's to the skeleton's), its weights adding up to
/// 1; one with none, or no weight, on one joint more that never moves.
fn bind(sk: &mut zuri_core::skin::Skeleton, bound: &[Option<([u16; 4], [f32; 4])>], joint: impl Fn(u16) -> u16) {
    let still = sk.joints.len() as u16;
    let mut any_still = false;
    sk.skin = bound
        .iter()
        .map(|b| match b {
            Some((joints, weights)) if weights.iter().sum::<f32>() > 0.0 => {
                let sum: f32 = weights.iter().sum();
                (joints.map(&joint), weights.map(|w| w / sum))
            }
            _ => {
                any_still = true;
                ([still, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])
            }
        })
        .collect();
    if any_still {
        let rest = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        sk.joints.push(zuri_core::skin::Joint { parent: u32::MAX, base: zuri_core::skin::IDENTITY, rest, inverse_bind: zuri_core::skin::IDENTITY });
    }
}

/// The skeleton, where every number in it is finite (one that is not, a file's load would refuse).
fn finite(sk: zuri_core::skin::Skeleton) -> std::result::Result<zuri_core::skin::Skeleton, String> {
    let joints = sk.joints.iter().flat_map(|j| j.base.iter().chain(&j.rest).chain(&j.inverse_bind));
    let clips = sk.clips.iter().flat_map(|c| c.channels.iter().flat_map(|ch| ch.times.iter().chain(&ch.values)));
    let morphs = sk.morphs.iter().flat_map(|m| std::iter::once(&m.weight).chain(m.positions.iter().chain(&m.normals).flatten()));
    if joints.chain(sk.skin.iter().flat_map(|s| &s.1)).chain(clips).chain(morphs).any(|v| !v.is_finite()) {
        return Err("its skin has a number that is not finite".into());
    }
    Ok(sk)
}

/// FBX (binary or ASCII, any version ufbx reads), and its base color (or diffuse) texture:
/// embedded in the file, or a file beside it (`dir`). A textured material is white, its texture
/// as it is (FBX's tools let a texture stand for the color). The first skinned mesh's skin, as
/// a glTF's: its bones (and the bones above them), each vertex's four weightiest, and the
/// file's animation stacks, baked by ufbx, as its clips.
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
    // (The skin of the first skinned mesh; each vertex's joints on it, as its clusters.)
    let skin: Option<&ufbx::SkinDeformer> = scene.nodes.iter().find_map(|n| n.mesh.as_deref().and_then(|m| m.skin_deformers.first().map(|d| &**d)));
    let mut bound: Vec<Option<([u16; 4], [f32; 4])>> = Vec::new();
    // (Where the skinned mesh's geometry is in the scene, as it was bound: its vertices are
    // there, so its skin takes them back to its geometry before binding them.)
    let mut skinned_at = None;
    // (The blend shapes of the first mesh with any: each channel's full shape, its offsets by
    // the mesh's vertex; each vertex's moves toward each, none for the rest's vertices.)
    let blend: Option<&ufbx::BlendDeformer> = scene.nodes.iter().find_map(|n| n.mesh.as_deref().and_then(|m| m.blend_deformers.first().map(|d| &**d)));
    type Offsets = HashMap<u32, (ufbx::Vec3, ufbx::Vec3)>;
    let shapes: Vec<(&ufbx::BlendChannel, Offsets)> = blend
        .iter()
        .flat_map(|b| b.channels.iter())
        .filter_map(|c| {
            // (Each offset at its own weight (a vertex group's, Blender's), and the shape whole at
            // the weight it is full at (FullWeights: a channel's own, 1 most often).)
            let shape = c.target_shape.as_deref()?;
            let full = c.keyframes.last().map_or(1.0, |k| k.target_weight).max(1e-6);
            let scaled = |v: ufbx::Vec3, w: f64| ufbx::Vec3 { x: v.x * w, y: v.y * w, z: v.z * w };
            let offsets = shape.offset_vertices.iter().zip(shape.position_offsets.iter()).enumerate().map(|(i, (v, p))| {
                let w = shape.offset_weights.get(i).copied().unwrap_or(1.0) / full;
                (*v, (scaled(*p, w), scaled(shape.normal_offsets.get(i).copied().unwrap_or_default(), w)))
            });
            Some((&**c, offsets.collect()))
        })
        .collect();
    let mut moves: Vec<Moves> = vec![(Vec::new(), Vec::new()); shapes.len()];
    for node in &scene.nodes {
        let Some(m) = &node.mesh else { continue };
        let blended = blend.is_some_and(|b| m.blend_deformers.first().is_some_and(|d| d.element.element_id == b.element.element_id));
        let deformer = skin.filter(|skin| m.skin_deformers.first().is_some_and(|d| d.element.element_id == skin.element.element_id));
        if deformer.is_some() && skinned_at.is_none() {
            skinned_at = Some(ufbx::matrix_invert(&node.geometry_to_world));
        }
        let world = &node.geometry_to_world;
        let upright = &ufbx::matrix_for_normals(world);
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
                let n = if m.vertex_normal.exists { ufbx::transform_direction(upright, m.vertex_normal[ix]) } else { ufbx::Vec3::default() };
                let c = if m.vertex_color.exists {
                    let c = m.vertex_color[ix];
                    [c.x as f32 * tint[0], c.y as f32 * tint[1], c.z as f32 * tint[2], c.w as f32]
                } else {
                    tint
                };
                // (A vertex of no weight, or of clusters past what a vertex names, is not on the skin.)
                bound.push(deformer.and_then(|d| {
                    let v = d.vertices.get(*m.vertex_indices.get(ix)? as usize)?;
                    let mut weights: Vec<&ufbx::SkinWeight> = d
                        .weights
                        .get(v.weight_begin as usize..(v.weight_begin + v.num_weights) as usize)?
                        .iter()
                        .filter(|w| w.cluster_index <= u16::MAX as u32)
                        .collect();
                    if weights.is_empty() {
                        return None;
                    }
                    weights.sort_by(|a, b| b.weight.total_cmp(&a.weight));
                    let (mut joints, mut each) = ([0u16; 4], [0.0f32; 4]);
                    for (k, w) in weights.iter().take(4).enumerate() {
                        (joints[k], each[k]) = (w.cluster_index as u16, w.weight as f32);
                    }
                    Some((joints, each))
                }));
                // (Its moves through the mesh's place; a normal's as long as its normal, as for a glTF.)
                let vertex = m.vertex_indices.get(ix).copied().unwrap_or(u32::MAX);
                let scale = (n.x * n.x + n.y * n.y + n.z * n.z).sqrt();
                for ((to, toward), (_, offsets)) in moves.iter_mut().zip(&shapes) {
                    let (dp, dn) = offsets.get(&vertex).copied().filter(|_| blended).unwrap_or_default();
                    let (dp, dn) = (ufbx::transform_direction(world, dp), ufbx::transform_direction(upright, dn));
                    to.push([dp.x as f32, dp.y as f32, dp.z as f32]);
                    toward.push(normal_move([dn.x, dn.y, dn.z].map(|c| c as f32), scale as f32));
                }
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
    let mut notes = Vec::new();
    let (mut sk, ours) = match (skin.filter(|_| bound.iter().any(Option::is_some)), skinned_at) {
        (Some(skin), Some(at)) => fbx_skeleton(&scene, skin, &bound, &at).unwrap_or_else(|why| {
            notes.push(format!("FBX: {why}: it comes in at rest, without its skin"));
            Default::default()
        }),
        _ => Default::default(),
    };
    sk.morphs = moves
        .into_iter()
        .zip(&shapes)
        .map(|((positions, normals), (channel, _))| zuri_core::skin::Morph {
            name: channel.element.name.to_string(),
            weight: channel.weight as f32,
            positions,
            normals,
        })
        .collect();
    // (Baked only where there is something to play: a skin or blend shapes.)
    if !ours.is_empty() || !shapes.is_empty() {
        let channels: Vec<&ufbx::BlendChannel> = shapes.iter().map(|(c, _)| *c).collect();
        sk.clips = fbx_clips(&scene, &ours, &channels, &mut notes);
    }
    if !sk.joints.is_empty() || !sk.morphs.is_empty() {
        match finite(sk) {
            Ok(sk) => mesh.skeleton = Some(sk),
            Err(why) => notes.push(format!("FBX: {why}: it comes in at rest, without its skin or blend shapes")),
        }
    }
    let mut model = done(mesh, &painted, |id| textures.get(id).cloned().flatten(), "FBX")?;
    model.notes.extend(notes);
    Ok(model)
}

/// ufbx's 3 x 4 matrix (column after column) as a 4 x 4.
fn of_ufbx(m: &ufbx::Matrix) -> zuri_core::skin::M4 {
    [m.m00, m.m10, m.m20, 0.0, m.m01, m.m11, m.m21, 0.0, m.m02, m.m12, m.m22, 0.0, m.m03, m.m13, m.m23, 1.0].map(|v| v as f32)
}

/// An FBX skin as Zuri's skeleton (`skeleton`'s, for a glTF, says how): its clusters' bones and
/// every node above them up to the scene's root (a helper's too, which moves them), parents first;
/// a cluster's geometry-to-bone its bone's inverse bind; each vertex's clusters (`bound`) as those
/// bones, each vertex where its mesh is in the scene (`to_geometry` takes it back); with its
/// joints by their nodes (for `fbx_clips`).
fn fbx_skeleton(
    scene: &ufbx::Scene,
    skin: &ufbx::SkinDeformer,
    bound: &[Option<([u16; 4], [f32; 4])>],
    to_geometry: &ufbx::Matrix,
) -> std::result::Result<(zuri_core::skin::Skeleton, HashMap<u32, u32>), String> {
    use zuri_core::skin::{Joint, Skeleton, IDENTITY};
    // (Each joint by its node's index, with the inverse bind of its cluster, if it has one.)
    let mut bones: HashMap<u32, Option<zuri_core::skin::M4>> = HashMap::new();
    for cluster in &skin.clusters {
        let Some(bone) = cluster.bone_node.as_deref() else { return Err("a cluster of its skin has no bone".into()) };
        bones.insert(bone.element.typed_id, Some(of_ufbx(&ufbx::matrix_mul(&cluster.geometry_to_bone, to_geometry))));
        for above in std::iter::successors(bone.parent.as_deref(), |n| n.parent.as_deref()).take_while(|n| !n.is_root) {
            bones.entry(above.element.typed_id).or_insert(None);
        }
    }
    if bones.len() >= 4096 {
        return Err("its skin has more than 4095 joints".into());
    }
    // (Zuri's joint takes all of its parent's scale: one that takes it otherwise would stretch.)
    if bones.keys().any(|i| scene.nodes[*i as usize].inherit_mode != ufbx::InheritMode::Normal) {
        return Err("a joint of its skin takes its parent's scale otherwise than Zuri does (Maya's segment scale compensate)".into());
    }
    let depth = |n: &ufbx::Node| std::iter::successors(n.parent.as_deref(), |p| p.parent.as_deref()).count();
    let mut order: Vec<u32> = bones.keys().copied().collect();
    order.sort_by_key(|i| (depth(&scene.nodes[*i as usize]), *i));
    let ours: HashMap<u32, u32> = order.iter().enumerate().map(|(o, i)| (*i, o as u32)).collect();
    let mut sk = Skeleton::default();
    for i in &order {
        let node = &scene.nodes[*i as usize];
        let parent: Option<&ufbx::Node> = node.parent.as_deref();
        let t = &node.local_transform;
        sk.joints.push(Joint {
            parent: parent.and_then(|p| ours.get(&p.element.typed_id)).copied().unwrap_or(u32::MAX),
            base: parent.filter(|p| !ours.contains_key(&p.element.typed_id)).map_or(IDENTITY, |p| of_ufbx(&p.node_to_world)),
            rest: [t.translation.x, t.translation.y, t.translation.z, t.rotation.x, t.rotation.y, t.rotation.z, t.rotation.w, t.scale.x, t.scale.y, t.scale.z]
                .map(|v| v as f32),
            inverse_bind: bones[i].unwrap_or(IDENTITY),
        });
    }
    let cluster_joint: Vec<u16> =
        skin.clusters.iter().map(|c| c.bone_node.as_deref().and_then(|n| ours.get(&n.element.typed_id)).copied().unwrap_or(0) as u16).collect();
    bind(&mut sk, bound, |c| cluster_joint.get(c as usize).copied().unwrap_or(0));
    Ok((sk, ours))
}

/// Each animation stack, baked, a clip: its joints' moves (`ours`, by node) and its blend
/// channels' weights (as ufbx evaluates them, at every key any channel's has), all in one
/// channel. One that will not bake is said in `notes`.
fn fbx_clips(scene: &ufbx::Scene, ours: &HashMap<u32, u32>, channels: &[&ufbx::BlendChannel], notes: &mut Vec<String>) -> Vec<zuri_core::skin::Clip> {
    use zuri_core::skin::{Channel, Clip};
    let mut clips = Vec::new();
    for stack in &scene.anim_stacks {
        let baked = match ufbx::bake_anim(scene, &stack.anim, ufbx::BakeOpts::default()) {
            Ok(baked) => baked,
            Err(e) => {
                notes.push(format!("FBX: its animation \"{}\" will not bake ({}): left out", stack.element.name, e.description));
                continue;
            }
        };
        let begin = baked.playback_time_begin;
        let mut clip = Clip { name: stack.element.name.to_string(), duration: baked.playback_duration as f32, channels: Vec::new() };
        for node in &baked.nodes {
            let Some(joint) = ours.get(&node.typed_id) else { continue };
            let vec3 = |k: &ufbx::BakedVec3| (k.time, vec![k.value.x, k.value.y, k.value.z]);
            // (Each channel: what it moves, and its keys' times and values.)
            type Keys = Vec<(f64, Vec<f64>)>;
            let keyed: [(u8, Keys); 3] = [
                (0, node.translation_keys.iter().map(vec3).collect()),
                (1, node.rotation_keys.iter().map(|k| (k.time, vec![k.value.x, k.value.y, k.value.z, k.value.w])).collect()),
                (2, node.scale_keys.iter().map(vec3).collect()),
            ];
            for (what, keys) in keyed.into_iter().filter(|(_, keys)| !keys.is_empty()) {
                let times = keys.iter().map(|(t, _)| (t - begin) as f32).collect();
                let values = keys.iter().flat_map(|(_, v)| v.iter().map(|x| *x as f32)).collect();
                clip.channels.push(Channel { joint: *joint, what, steps: false, times, values });
            }
        }
        let ids: Vec<u32> = channels.iter().map(|c| c.element.element_id).collect();
        let keys = baked.elements.iter().filter(|e| ids.contains(&e.element_id)).flat_map(|e| e.props.iter().filter(|p| p.name == "DeformPercent"));
        let mut times: Vec<f32> = keys.flat_map(|p| p.keys.iter().map(|k| (k.time - begin) as f32)).collect();
        times.sort_by(f32::total_cmp);
        times.dedup();
        if !times.is_empty() {
            let values =
                times.iter().flat_map(|t| channels.iter().map(move |c| ufbx::evaluate_blend_weight(&stack.anim, c, begin + *t as f64) as f32)).collect();
            clip.channels.push(Channel { joint: 0, what: 3, steps: false, times, values });
        }
        if !clip.channels.is_empty() {
            clips.push(clip);
        }
    }
    clips
}

#[cfg(test)]
mod tests {
    use super::bind;
    use zuri_core::skin::{Joint, Skeleton, IDENTITY};

    /// A vertex of no weight hangs on one joint more that never moves (as a file's own tools
    /// leave it still), and weights add up to 1.
    #[test]
    fn a_vertex_of_no_weight_hangs_still() {
        let rest = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let mut sk = Skeleton { joints: vec![Joint { parent: u32::MAX, base: IDENTITY, rest, inverse_bind: IDENTITY }], ..Skeleton::default() };
        bind(&mut sk, &[Some(([0; 4], [0.0; 4])), Some(([0; 4], [2.0, 0.0, 0.0, 0.0])), None], |j| j);
        assert_eq!(sk.skin, [([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]), ([0; 4], [1.0, 0.0, 0.0, 0.0]), ([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0])]);
        assert_eq!(sk.joints.len(), 2);
    }
}
