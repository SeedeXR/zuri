//! 3D meshes inside a 2D scene: the packed mesh format and a small software rasterizer
//! (perspective projection, z-buffer, per-vertex lighting, 2x2 supersampling).
//!
//! Meshes are converted from OBJ / glTF / FBX at authoring time (`zuri import`); the runtime
//! only ever reads this one packed layout, so it stays small and has no 3D file parsers.
//!
//! ```text
//! "ZMSH"  u32 layout (1 to 4)  u32 vertex_count  u32 index_count
//! positions  f32 x 3 per vertex
//! normals    f32 x 3 per vertex
//! colors     u8  x 4 per vertex (RGBA, straight alpha)
//! uvs        f32 x 2 per vertex, layouts 2 and 4 (texture coordinates: 0..1 across, v down)
//! indices    u32 per index (triangles)
//! skeleton   layouts 3 and 4: u32 bytes, then the block `skin.rs` describes
//! ```
//!
//! Layout 1 is a mesh as it always was; 2 adds coordinates, 3 a skeleton, 4 both.

use crate::geom::{Mat, P};
use crate::Result;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub pos: Vec<[f32; 3]>,
    pub nrm: Vec<[f32; 3]>,
    pub col: Vec<[u8; 4]>,
    /// Texture coordinates, one a vertex, or none (version 1).
    pub uv: Vec<[f32; 2]>,
    pub idx: Vec<u32>,
    /// What moves its vertices, and the clips that move it (layouts 3 and 4).
    pub skeleton: Option<crate::skin::Skeleton>,
}

const MAX_VERTS: usize = 4_000_000;

impl Mesh {
    pub fn parse(b: &[u8]) -> Result<Mesh> {
        let word = |i: usize| b.get(i * 4..i * 4 + 4).map(|s| u32::from_le_bytes(s.try_into().unwrap()));
        let version = word(1).unwrap_or(0);
        if b.get(..4) != Some(b"ZMSH") || !(1..=4).contains(&version) {
            bail!("mesh data is not a ZMSH block of layout 1 to 4");
        }
        let (vc, ic) = (word(2).unwrap_or(0) as usize, word(3).unwrap_or(0) as usize);
        let uvs = if version % 2 == 0 { vc * 8 } else { 0 };
        let end = 16 + vc * 28 + uvs + ic * 4;
        // (A skeleton's block after the indices, its length first.)
        let whole = if version >= 3 { word(end / 4).map_or(usize::MAX, |n| (end + 4).saturating_add(n as usize)) } else { end };
        if vc > MAX_VERTS || ic > MAX_VERTS * 3 || ic % 3 != 0 || b.len() != whole {
            bail!("mesh data is truncated or has inconsistent counts");
        }
        let f = |off: usize| f32::from_le_bytes(b[off..off + 4].try_into().unwrap());
        let vec3 = |base: usize, i: usize| [f(base + i * 12), f(base + i * 12 + 4), f(base + i * 12 + 8)];
        let (np, nc, nu) = (16 + vc * 12, 16 + vc * 24, 16 + vc * 28);
        let ni = nu + uvs;
        let mesh = Mesh {
            pos: (0..vc).map(|i| vec3(16, i)).collect(),
            nrm: (0..vc).map(|i| vec3(np, i)).collect(),
            col: (0..vc).map(|i| b[nc + i * 4..nc + i * 4 + 4].try_into().unwrap()).collect(),
            // (Read where a texture paints them: the lite wasm only steps over them.)
            #[cfg(feature = "model3d")]
            uv: (0..vc * ((version as usize + 1) % 2)).map(|i| [f(nu + i * 8), f(nu + i * 8 + 4)]).collect(),
            #[cfg(not(feature = "model3d"))]
            uv: Vec::new(),
            idx: (0..ic).map(|i| u32::from_le_bytes(b[ni + i * 4..ni + i * 4 + 4].try_into().unwrap())).collect(),
            // (Read where it poses the mesh: the lite wasm steps over it, the mesh at rest.)
            #[cfg(feature = "model3d")]
            skeleton: (version >= 3).then(|| crate::skin::Skeleton::decode(&b[end + 4..], vc)).transpose()?,
            #[cfg(not(feature = "model3d"))]
            skeleton: None,
        };
        if mesh.idx.iter().any(|i| *i as usize >= vc) {
            bail!("mesh index out of range");
        }
        if mesh.pos.iter().chain(&mesh.nrm).flatten().chain(mesh.uv.iter().flatten()).any(|v| !v.is_finite()) {
            bail!("mesh contains non-finite numbers");
        }
        Ok(mesh)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"ZMSH".to_vec();
        // (Layout 1 for a mesh of neither coordinates nor a skeleton: as it always was.)
        let version = 1 + u32::from(!self.uv.is_empty()) + 2 * u32::from(self.skeleton.is_some());
        for w in [version, self.pos.len() as u32, self.idx.len() as u32] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for v in self.pos.iter().chain(&self.nrm).flatten() {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for c in &self.col {
            out.extend_from_slice(c);
        }
        for v in self.uv.iter().flatten() {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for i in &self.idx {
            out.extend_from_slice(&i.to_le_bytes());
        }
        if let Some(sk) = &self.skeleton {
            sk.encode(&mut out);
        }
        out
    }

    /// Make the mesh ready to ship: fill in missing normals and colors, then center it and
    /// scale it to fit the unit sphere so every model frames the same way in a `Model` node.
    pub fn finish(&mut self) {
        let n = self.pos.len();
        if self.nrm.len() != n {
            self.nrm = vec![[0.0; 3]; n];
            for tri in self.idx.as_chunks::<3>().0 {
                let [a, b, c] = [self.pos[tri[0] as usize], self.pos[tri[1] as usize], self.pos[tri[2] as usize]];
                let (e1, e2) = (sub(b, a), sub(c, a));
                let face = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                for i in tri {
                    // Area-weighted: the cross product's length is twice the triangle's area.
                    for (n, f) in self.nrm[*i as usize].iter_mut().zip(face) {
                        *n += f;
                    }
                }
            }
        }
        for v in &mut self.nrm {
            let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            *v = if len > 1e-20 { [v[0] / len, v[1] / len, v[2] / len] } else { [0.0, 0.0, 1.0] };
        }
        self.col.resize(n, [200, 200, 200, 255]);
        if self.uv.len() != n {
            self.uv.clear();
        }
        // (Framed to hold it in every pose of its clips too, sampled, and at rest: so that none
        // leaves its viewport, nor passes the camera.)
        #[cfg(feature = "model3d")]
        let poses: Vec<[f32; 3]> = self
            .skeleton
            .iter()
            .flat_map(|sk| {
                (0..=sk.clips.len()).flat_map(move |c| (0..=8).map(move |k| (c, sk.clips.get(c).map_or(0.0, |clip| clip.duration * k as f32 / 8.0))))
            })
            .filter_map(|(c, t)| posed(self, c, t))
            .flat_map(|m| m.pos)
            .collect();
        #[cfg(not(feature = "model3d"))]
        let poses: Vec<[f32; 3]> = Vec::new();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for v in self.pos.iter().chain(&poses) {
            for k in 0..3 {
                lo[k] = lo[k].min(v[k]);
                hi[k] = hi[k].max(v[k]);
            }
        }
        let center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
        let radius = self.pos.iter().chain(&poses).map(|v| sub(*v, center).iter().map(|c| c * c).sum::<f32>()).fold(0.0, f32::max).sqrt();
        let s = if radius > 1e-20 { 1.0 / radius } else { 1.0 };
        for v in &mut self.pos {
            *v = sub(*v, center).map(|c| c * s);
        }
        // A skeleton moves the vertices where they are now: framed the same way (what hangs
        // the joints, after; what binds a vertex to them, before it, undone), the rest the same.
        if let Some(sk) = &mut self.skeleton {
            let frame = [s, 0.0, 0.0, 0.0, 0.0, s, 0.0, 0.0, 0.0, 0.0, s, 0.0, -center[0] * s, -center[1] * s, -center[2] * s, 1.0];
            let unframe = [1.0 / s, 0.0, 0.0, 0.0, 0.0, 1.0 / s, 0.0, 0.0, 0.0, 0.0, 1.0 / s, 0.0, center[0], center[1], center[2], 1.0];
            for j in &mut sk.joints {
                if j.parent == u32::MAX {
                    j.base = crate::skin::mul(&frame, &j.base);
                }
                j.inverse_bind = crate::skin::mul(&j.inverse_bind, &unframe);
            }
            // (A morph's moves, as the vertices: scaled, not moved.)
            for m in &mut sk.morphs {
                m.positions.iter_mut().for_each(|d| *d = d.map(|c| c * s));
            }
        }
    }
}

/// The texture's straight color (0..255) at `u, v` (0..1 across, v down; it repeats past them),
/// mixed from the four pixels nearest, as glTF's default sampler.
#[cfg(feature = "model3d")]
fn sample(t: &crate::file::Image, u: f32, v: f32) -> [f32; 4] {
    let (w, h) = (t.w as i64, t.h as i64);
    // (Wrapped first: a place far out is a whole number of textures away, and no overflow.)
    let (x, y) = (u.rem_euclid(1.0) * w as f32 - 0.5, v.rem_euclid(1.0) * h as f32 - 0.5);
    let (fx, fy) = (x - x.floor(), y - y.floor());
    let (x0, y0) = (x.floor() as i64, y.floor() as i64);
    let mut s = [0.0f32; 4];
    for (dx, dy, weight) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
        let at = (((y0 + dy).rem_euclid(h) * w + (x0 + dx).rem_euclid(w)) * 4) as usize;
        for (sum, v) in s.iter_mut().zip(&t.px[at..at + 4]) {
            *sum += *v as f32 * weight;
        }
    }
    // (Mixed premultiplied, as the pixels are: straight again to multiply by the light.)
    if s[3] > 0.0 {
        [s[0] * 255.0 / s[3], s[1] * 255.0 / s[3], s[2] * 255.0 / s[3], s[3]]
    } else {
        [0.0; 4]
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// The mesh as its skeleton has it `time` seconds into its clip `clip` (its morphs at their
/// weights at rest and its joints at rest where the clip is not one of its own): moved toward
/// its morphs, then by its joints. None for a mesh without a skeleton.
// ponytail: the mesh copied each frame it is drawn; its positions and normals alone into the
// rasterizer if skinned meshes show in a profile.
#[cfg(feature = "model3d")]
pub fn posed(mesh: &Mesh, clip: usize, time: f32) -> Option<Mesh> {
    let n = mesh.pos.len();
    let whole =
        |sk: &&crate::skin::Skeleton| (sk.joints.is_empty() || sk.skin.len() == n) && sk.morphs.iter().all(|m| m.positions.len() == n && m.normals.len() == n);
    let sk = mesh.skeleton.as_ref().filter(whole)?;
    let mut out = Mesh { skeleton: None, ..mesh.clone() };
    for (m, w) in sk.morphs.iter().zip(sk.weights(clip, time)).filter(|(_, w)| *w != 0.0) {
        for (p, d) in out.pos.iter_mut().zip(&m.positions) {
            *p = std::array::from_fn(|k| p[k] + d[k] * w);
        }
        for (q, d) in out.nrm.iter_mut().zip(&m.normals) {
            *q = std::array::from_fn(|k| q[k] + d[k] * w);
        }
    }
    if !sk.joints.is_empty() {
        let pose = sk.pose(clip, time);
        for (i, (joints, weights)) in sk.skin.iter().enumerate() {
            let m: crate::skin::M4 = std::array::from_fn(|e| joints.iter().zip(weights).map(|(j, w)| pose[*j as usize][e] * w).sum());
            let p = out.pos[i];
            out.pos[i] = std::array::from_fn(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
            // ponytail: normals by the joints' matrix itself, right for turns and even scales;
            // under a joint scaled unevenly they lean (its inverse transpose, if a file shows it).
            if let Some(q) = out.nrm.get_mut(i) {
                *q = std::array::from_fn(|r| m[r] * q[0] + m[4 + r] * q[1] + m[8 + r] * q[2]);
            }
        }
    }
    for (q, was) in out.nrm.iter_mut().zip(&mesh.nrm) {
        let len = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
        *q = if len > 1e-20 { q.map(|c| c / len) } else { *was };
    }
    Some(out)
}

/// A rendered model: premultiplied RGBA8, `w` x `h`, top-left at device pixel `x, y`.
pub struct Rendered {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// Render `mesh` into a `vw` x `vh` viewport centered on the node origin.
/// `rot` is pitch / yaw / roll in degrees, `m` maps node space to device pixels and
/// `scissor` bounds the output. `texture` (premultiplied, as a decoded image): what the mesh is
/// painted with by its texture coordinates, times its lit colors (with the `model3d`
/// feature; without, the colors alone).
#[allow(clippy::too_many_arguments)]
pub fn render(mesh: &Mesh, rot: [f32; 3], fov: f32, vw: f32, vh: f32, m: &Mat, scissor: [i32; 4], texture: Option<&crate::file::Image>) -> Option<Rendered> {
    const SS: i32 = 2;
    let Projected { x: x0, y: y0, w, h, verts, .. } = project(mesh, rot, fov, vw, vh, m, scissor)?;
    let (w, h) = (w as usize, h as usize);
    let (sw, sh) = (w * SS as usize, h * SS as usize);
    let mut color = vec![[0u8; 4]; sw * sh];
    let mut zbuf = vec![f32::MAX; sw * sh];
    // (A texture paints only a mesh with coordinates; a decoded image is whole, `File::set_image`.)
    #[cfg(feature = "model3d")]
    let texture = texture.filter(|t| mesh.uv.len() == mesh.pos.len() && t.w > 0 && t.h > 0);

    for tri in mesh.idx.as_chunks::<3>().0 {
        let [(a, ca), (b, cb), (c, cc)] = [verts[tri[0] as usize], verts[tri[1] as usize], verts[tri[2] as usize]];
        if a[2].is_nan() || b[2].is_nan() || c[2].is_nan() {
            continue;
        }
        // Supersampled buffer coordinates.
        let to = |v: [f32; 3]| ((v[0] - x0 as f32) * SS as f32, (v[1] - y0 as f32) * SS as f32);
        let ((ax, ay), (bx, by), (cx, cy)) = (to(a), to(b), to(c));
        let area = (bx - ax) * (cy - ay) - (by - ay) * (cx - ax);
        if area.abs() < 1e-6 {
            continue;
        }
        let px0 = (ax.min(bx).min(cx).floor().max(0.0)) as usize;
        let py0 = (ay.min(by).min(cy).floor().max(0.0)) as usize;
        let px1 = (ax.max(bx).max(cx).ceil().max(0.0) as usize).min(sw);
        let py1 = (ay.max(by).max(cy).ceil().max(0.0) as usize).min(sh);
        let inv = 1.0 / area;
        // The weights of the three corners at a sample.
        let weights = |x: usize, y: usize| {
            let (sxp, syp) = (x as f32 + 0.5, y as f32 + 0.5);
            let w0 = ((bx - sxp) * (cy - syp) - (by - syp) * (cx - sxp)) * inv;
            let w1 = ((cx - sxp) * (ay - syp) - (cy - syp) * (ax - sxp)) * inv;
            (w0, w1, 1.0 - w0 - w1)
        };
        // They are linear along a row, by this much a sample, which says where the row
        // can be inside the triangle: only those samples are looked at.
        let (d0, d1) = ((by - cy) * inv, (cy - ay) * inv);
        for y in py0..py1 {
            let (w0, w1, w2) = weights(px0, y);
            // In samples from the first, with a sample to spare at each end: the rounding
            // here is not that of the test below, which is what decides.
            let (mut from, mut to) = (0.0f32, f32::INFINITY);
            for (w, d) in [(w0, d0), (w1, d1), (w2, -d0 - d1)] {
                if d > 0.0 {
                    from = from.max((-w / d).floor() - 1.0);
                } else if d < 0.0 {
                    to = to.min((-w / d).floor() + 2.0);
                }
            }
            for x in px0.saturating_add(from as usize)..px1.min(px0.saturating_add(to as usize)) {
                let (w0, w1, w2) = weights(x, y);
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let i = y * sw + x;
                if z < zbuf[i] {
                    zbuf[i] = z;
                    let lit: [f32; 4] = std::array::from_fn(|k| w0 * ca[k] + w1 * cb[k] + w2 * cc[k]);
                    #[cfg(feature = "model3d")]
                    let lit = match texture {
                        Some(t) => {
                            // The texture's place, perspective-correct: each corner's weight over its depth.
                            let [ua, ub, uc] = [mesh.uv[tri[0] as usize], mesh.uv[tri[1] as usize], mesh.uv[tri[2] as usize]];
                            let (qa, qb, qc) = (w0 / a[2], w1 / b[2], w2 / c[2]);
                            let q = qa + qb + qc;
                            let s = sample(t, (qa * ua[0] + qb * ub[0] + qc * uc[0]) / q, (qa * ua[1] + qb * ub[1] + qc * uc[1]) / q);
                            std::array::from_fn(|k| lit[k] * s[k] / 255.0)
                        }
                        None => lit,
                    };
                    #[cfg(not(feature = "model3d"))]
                    let _ = texture;
                    color[i] = lit.map(|v| (v + 0.5) as u8);
                }
            }
        }
    }
    // Box-filter down to device resolution, premultiplying as we go.
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let s = color[(y * 2 + dy) * sw + x * 2 + dx];
                let a = s[3] as u32;
                sum = [sum[0] + s[0] as u32 * a, sum[1] + s[1] as u32 * a, sum[2] + s[2] as u32 * a, sum[3] + a];
            }
            let o = &mut px[(y * w + x) * 4..(y * w + x) * 4 + 4];
            o.copy_from_slice(&[(sum[0] / 1020) as u8, (sum[1] / 1020) as u8, (sum[2] / 1020) as u8, (sum[3] / 4) as u8]);
        }
    }
    Some(Rendered { x: x0, y: y0, w: w as u32, h: h as u32, px })
}

/// A model placed for the frame: its box in device pixels (whole pixels, within the scissor), the
/// camera's distance from its middle, and each vertex as the rasterizers take it: device x, y and
/// depth from the camera (none at or behind it), and its lit color (straight, 0 to 255).
pub struct Projected {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub dist: f32,
    pub verts: Vec<([f32; 3], [f32; 4])>,
}

/// `render`'s placing: `rot` pitch / yaw / roll in degrees, `m` node space to device pixels, within
/// `scissor`. None where nothing of it is in sight.
pub fn project(mesh: &Mesh, rot: [f32; 3], fov: f32, vw: f32, vh: f32, m: &Mat, scissor: [i32; 4]) -> Option<Projected> {
    let half_fov = (fov.clamp(1.0, 170.0) * 0.5).to_radians();
    let (sin, cos) = crate::geom::sin_cos(half_fov);
    let (focal, dist) = (cos / sin, 1.0 / sin);
    let half = vw.min(vh) * 0.5;
    if half <= 0.0 || !half.is_finite() || mesh.idx.is_empty() {
        return None;
    }
    let [(sx, cx), (sy, cy), (sz, cz)] = rot.map(|d| crate::geom::sin_cos(d.to_radians()));
    // Roll, then pitch, then yaw.
    let rotate = |v: [f32; 3]| {
        let (x, y) = (v[0] * cz - v[1] * sz, v[0] * sz + v[1] * cz);
        let (y, z) = (y * cx - v[2] * sx, y * sx + v[2] * cx);
        [x * cy + z * sy, y, -x * sy + z * cy]
    };
    const LIGHT: [f32; 3] = [-0.37, 0.56, 0.74];
    // Per vertex: device x, y, depth, lit premultiplied-ready color.
    let verts: Vec<([f32; 3], [f32; 4])> = mesh
        .pos
        .iter()
        .zip(&mesh.nrm)
        .zip(&mesh.col)
        .map(|((pos, nrm), col)| {
            let (v, n) = (rotate(*pos), rotate(*nrm));
            // (A vertex at or behind the camera: none, and its triangles are left out below.)
            let depth = if dist - v[2] > 1e-3 { dist - v[2] } else { f32::NAN };
            let dev = m.apply(P { x: focal * v[0] / depth * half, y: -focal * v[1] / depth * half });
            let light = 0.32 + 0.78 * (n[0] * LIGHT[0] + n[1] * LIGHT[1] + n[2] * LIGHT[2]).max(0.0);
            let ch = |c: u8| (c as f32 * light).min(255.0);
            ([dev.x, dev.y, depth], [ch(col[0]), ch(col[1]), ch(col[2]), col[3] as f32])
        })
        .collect();

    let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (v, _) in &verts {
        (bx0, by0, bx1, by1) = (bx0.min(v[0]), by0.min(v[1]), bx1.max(v[0]), by1.max(v[1]));
    }
    if !(bx0.is_finite() && by0.is_finite() && bx1.is_finite() && by1.is_finite()) {
        return None;
    }
    let (x0, y0) = ((bx0.floor() as i32).max(scissor[0]), (by0.floor() as i32).max(scissor[1]));
    let (x1, y1) = ((bx1.ceil() as i32).min(scissor[2]), (by1.ceil() as i32).min(scissor[3]));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    Some(Projected { x: x0, y: y0, w: (x1 - x0) as u32, h: (y1 - y0) as u32, dist, verts })
}

impl Projected {
    /// Its triangles for a GPU, each corner on its own, three RGBA texels a corner: its clip
    /// position (x and y across its box, 1 at the top; z its depth over the far bound; w its
    /// depth, so that what is between corners is mixed as the CPU mixes a texture's place), its
    /// lit color (straight, 0 to 1), its texture coordinates. Triangles with a corner at or
    /// behind the camera are left out, as the CPU leaves them out.
    pub fn corners(&self, mesh: &Mesh) -> Vec<f32> {
        // (The far bound past its deepest corner: a mesh not framed to the unit sphere too.)
        let far = self.verts.iter().map(|v| v.0[2]).filter(|d| d.is_finite()).fold(0.0, f32::max) * 1.001 + 1e-3;
        let (x0, y0, w, h) = (self.x as f32, self.y as f32, self.w as f32, self.h as f32);
        let mut out = Vec::with_capacity(mesh.idx.len() * 12);
        for tri in mesh.idx.as_chunks::<3>().0 {
            if tri.iter().any(|i| self.verts[*i as usize].0[2].is_nan()) {
                continue;
            }
            for i in tri {
                let ([x, y, d], c) = self.verts[*i as usize];
                let uv = mesh.uv.get(*i as usize).copied().unwrap_or([0.0; 2]);
                let (nx, ny) = ((x - x0) / w * 2.0 - 1.0, 1.0 - (y - y0) / h * 2.0);
                out.extend_from_slice(&[nx * d, ny * d, d / far * d, d, c[0] / 255.0, c[1] / 255.0, c[2] / 255.0, c[3] / 255.0, uv[0], uv[1], 0.0, 0.0]);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit tetrahedron-ish mesh, enough to exercise parse/serialize/render.
    pub fn tetra() -> Mesh {
        let mut m = Mesh {
            pos: vec![[0.0, 1.0, 0.0], [-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [0.0, -1.0, -1.0]],
            nrm: vec![],
            col: vec![[255, 80, 40, 255]; 4],
            uv: vec![],
            idx: vec![0, 1, 2, 0, 2, 3, 0, 3, 1, 1, 3, 2],
            skeleton: None,
        };
        m.finish();
        m
    }

    #[test]
    fn bytes_roundtrip_and_reject_corruption() {
        let m = tetra();
        let b = m.to_bytes();
        assert_eq!(Mesh::parse(&b).unwrap(), m);
        assert!(Mesh::parse(&b[..b.len() - 1]).is_err());
        assert!(Mesh::parse(b"nope").is_err());
        let mut bad = b.clone();
        let last = bad.len() - 4;
        bad[last..].copy_from_slice(&99u32.to_le_bytes());
        assert!(Mesh::parse(&bad).is_err());
    }

    #[test]
    fn texture_coordinates_make_a_version_2_block() {
        let mut m = tetra();
        assert_eq!(m.to_bytes()[4], 1, "none: version 1, as before");
        m.uv = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 0.25]];
        let b = m.to_bytes();
        // (A build without textures steps over them: the rest as it was.)
        #[cfg(not(feature = "model3d"))]
        m.uv.clear();
        assert_eq!((b[4], Mesh::parse(&b).unwrap()), (2, m));
        assert!(Mesh::parse(&b[..b.len() - 4]).is_err());
    }

    /// A square facing the viewer, painted with a 2 x 2 texture by its corners' coordinates
    /// (v down): each pixel of the texture in its own quarter, lit as its colors are.
    #[cfg(feature = "model3d")]
    #[test]
    fn a_texture_paints_the_mesh_by_its_coordinates() {
        let mut square = Mesh {
            pos: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
            nrm: vec![],
            col: vec![[255; 4]; 4],
            uv: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            idx: vec![0, 1, 2, 0, 2, 3],
            skeleton: None,
        };
        square.finish();
        // Red, blue on top; green, white below (premultiplied, as a decoded image).
        let texture = crate::file::Image { w: 2, h: 2, px: vec![255, 0, 0, 255, 0, 0, 255, 255, 0, 255, 0, 255, 255, 255, 255, 255] };
        let r = render(&square, [0.0; 3], 35.0, 200.0, 200.0, &Mat::trs(100.0, 100.0, 0.0, 1.0, 1.0), [0, 0, 200, 200], Some(&texture)).unwrap();
        let at = |x: i32, y: i32| -> [u8; 4] {
            let i = (((y - r.y) * r.w as i32 + (x - r.x)) * 4) as usize;
            r.px[i..i + 4].try_into().unwrap()
        };
        let (q, lit) = (r.w as i32 / 4, |c: [u8; 4]| c.map(|v| v > 100));
        assert_eq!(lit(at(r.x + q, r.y + q)), [true, false, false, true], "top left red");
        assert_eq!(lit(at(r.x + 3 * q, r.y + q)), [false, false, true, true], "top right blue");
        assert_eq!(lit(at(r.x + q, r.y + 3 * q)), [false, true, false, true], "bottom left green");
        assert_eq!(lit(at(r.x + 3 * q, r.y + 3 * q)), [true, true, true, true], "bottom right white");
        // (Coordinates far out are whole textures away: drawn, as by those near.)
        square.uv = vec![[1e30, -1e30]; 4];
        assert!(render(&square, [0.0; 3], 35.0, 200.0, 200.0, &Mat::trs(100.0, 100.0, 0.0, 1.0, 1.0), [0, 0, 200, 200], Some(&texture)).is_some());
    }

    /// A bar up the y axis, its lower half on joint 0 (at the origin), its upper half on joint 1
    /// (2 up, joint 0's child), and a clip that turns joint 1 a quarter about z in a second.
    #[cfg(feature = "model3d")]
    fn bar() -> Mesh {
        use crate::skin::{Channel, Clip, Joint, Skeleton, IDENTITY};
        let rest = |y: f32| [0.0, y, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let below = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -2.0, 0.0, 1.0];
        let quarter = std::f32::consts::FRAC_1_SQRT_2;
        Mesh {
            pos: vec![[0.0, 0.0, 0.0], [0.1, 1.0, 0.0], [0.0, 2.0, 0.0], [0.0, 3.0, 0.1]],
            nrm: vec![[0.0, 0.0, 1.0]; 4],
            col: vec![[255; 4]; 4],
            uv: vec![],
            idx: vec![0, 1, 2, 1, 2, 3],
            skeleton: Some(Skeleton {
                joints: vec![
                    Joint { parent: u32::MAX, base: IDENTITY, rest: rest(0.0), inverse_bind: IDENTITY },
                    Joint { parent: 0, base: IDENTITY, rest: rest(2.0), inverse_bind: below },
                ],
                skin: vec![
                    ([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                    ([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                    ([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                    ([1, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]),
                ],
                morphs: vec![],
                clips: vec![Clip {
                    name: "bend".into(),
                    duration: 1.0,
                    channels: vec![Channel {
                        joint: 1,
                        what: 1,
                        steps: false,
                        times: vec![0.0, 1.0],
                        values: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, quarter, quarter],
                    }],
                }],
            }),
        }
    }

    #[cfg(feature = "model3d")]
    #[test]
    fn a_skeleton_poses_its_vertices_by_its_clip() {
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        let mut m = bar();
        // At rest, as bound; at the clip's end the tip (0, 3, 0.1) turned a quarter about joint 1.
        assert!(close(posed(&m, 0, 0.0).unwrap().pos[3], [0.0, 3.0, 0.1]));
        assert!(close(posed(&m, 0, 1.0).unwrap().pos[3], [-1.0, 2.0, 0.1]));
        assert!(close(posed(&m, 0, 9.0).unwrap().pos[3], [-1.0, 2.0, 0.1]), "held at its end");
        assert!(close(posed(&m, 7, 1.0).unwrap().pos[3], [0.0, 3.0, 0.1]), "a clip it does not have: at rest");
        // Framed to the unit sphere (its poses too), the posed mesh is framed the same way: the
        // same pose, scaled, and inside it.
        let (bent, rest) = (posed(&m, 0, 1.0).unwrap().pos, m.pos.clone());
        m.finish();
        let length = |a: [f32; 3], b: [f32; 3]| sub(a, b).iter().map(|c| c * c).sum::<f32>().sqrt();
        let s = length(m.pos[0], m.pos[2]) / length(rest[0], rest[2]);
        let after = posed(&m, 0, 1.0).unwrap().pos;
        for i in 1..4 {
            assert!(close(sub(after[i], after[0]), sub(bent[i], bent[0]).map(|c| c * s)), "{after:?}");
        }
        assert!(after.iter().chain(&m.pos).all(|v| length(*v, [0.0; 3]) <= 1.0 + 1e-4), "{after:?}");
        // A clip that carries it far (5 along z) is framed to hold that too.
        let mut far = bar();
        let clip = &mut far.skeleton.as_mut().unwrap().clips[0];
        clip.channels.push(crate::skin::Channel { joint: 0, what: 0, steps: false, times: vec![0.0, 1.0], values: vec![0.0, 0.0, 0.0, 0.0, 0.0, 5.0] });
        far.finish();
        assert!(posed(&far, 0, 1.0).unwrap().pos.iter().all(|v| length(*v, [0.0; 3]) <= 1.0 + 1e-4));
        // Its bytes, layout 3, and back; one cut short or with a joint it does not have refused.
        let b = m.to_bytes();
        assert_eq!((b[4], Mesh::parse(&b).unwrap()), (3, m.clone()));
        assert!(Mesh::parse(&b[..b.len() - 4]).is_err());
        let mut bad = m.clone();
        bad.skeleton.as_mut().unwrap().skin[0].0[0] = 2;
        assert!(Mesh::parse(&bad.to_bytes()).is_err());
    }

    /// A triangle with a corner past the camera is left out, not drawn from where that corner
    /// would be on the far side of it (across the whole view).
    #[test]
    fn a_triangle_past_the_camera_is_left_out() {
        let m = Mesh {
            pos: vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.0, 0.5, 10.0]],
            nrm: vec![[0.0, 0.0, 1.0]; 3],
            col: vec![[255; 4]; 3],
            idx: vec![0, 1, 2],
            ..Mesh::default()
        };
        let r = render(&m, [0.0; 3], 35.0, 100.0, 100.0, &Mat::trs(50.0, 50.0, 0.0, 1.0, 1.0), [0, 0, 100, 100], None);
        assert!(r.is_none_or(|r| r.px.chunks(4).all(|p| p[3] == 0)));
    }

    /// A square whose top two corners a morph moves 1 up (and its normals a little), its weight
    /// 0.25 at rest and a clip that takes it to 1 in a second: no joints, morphs alone.
    #[cfg(feature = "model3d")]
    #[test]
    fn a_morph_moves_its_vertices_by_its_weight() {
        use crate::skin::{Channel, Clip, Morph, Skeleton};
        let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4);
        let up = vec![[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let mut m = Mesh {
            pos: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
            nrm: vec![[0.0, 0.0, 1.0]; 4],
            col: vec![[255; 4]; 4],
            idx: vec![0, 1, 2, 0, 2, 3],
            skeleton: Some(Skeleton {
                morphs: vec![Morph { name: "tall".into(), weight: 0.25, positions: up.clone(), normals: up }],
                clips: vec![Clip {
                    name: "grow".into(),
                    duration: 1.0,
                    channels: vec![Channel { joint: 0, what: 3, steps: false, times: vec![0.0, 1.0], values: vec![0.0, 1.0] }],
                }],
                ..Skeleton::default()
            }),
            ..Mesh::default()
        };
        assert!(close(posed(&m, 9, 0.0).unwrap().pos[2], [1.0, 1.25, 0.0]), "at rest, its weight at rest");
        assert!(close(posed(&m, 0, 0.0).unwrap().pos[2], [1.0, 1.0, 0.0]));
        let end = posed(&m, 0, 1.0).unwrap();
        assert!(close(end.pos[2], [1.0, 2.0, 0.0]) && close(end.pos[0], [-1.0, -1.0, 0.0]));
        assert!(close(end.nrm[2], [0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2]), "normals moved, of length 1");
        // Its bytes (layout 3, no joints) and back; framed, its moves scaled with it.
        let b = m.to_bytes();
        assert_eq!(Mesh::parse(&b).unwrap(), m);
        m.finish();
        let (a, z) = (posed(&m, 0, 0.0).unwrap(), posed(&m, 0, 1.0).unwrap());
        let s = (m.pos[1][0] - m.pos[0][0]) / 2.0;
        assert!(close(std::array::from_fn(|k| z.pos[2][k] - a.pos[2][k]), [0.0, s, 0.0]), "{s}");
        assert!(z.pos.iter().all(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() <= 1.0 + 1e-4), "inside its sphere at full weight");
    }

    /// A mesh not framed to the unit sphere (a hand-made file's), a corner 3 behind its middle:
    /// every corner within the GPU's depth (z over w below 1), as the CPU, which has no far
    /// bound, draws it all.
    #[test]
    fn a_meshs_corners_are_all_within_the_gpus_depth() {
        let m = Mesh {
            pos: vec![[-0.5, -0.5, 0.0], [0.5, -0.5, 0.0], [0.0, 0.5, -3.0]],
            nrm: vec![[0.0, 0.0, 1.0]; 3],
            col: vec![[255; 4]; 3],
            idx: vec![0, 1, 2],
            ..Mesh::default()
        };
        let at = project(&m, [0.0; 3], 35.0, 100.0, 100.0, &Mat::trs(50.0, 50.0, 0.0, 1.0, 1.0), [0, 0, 100, 100]).unwrap();
        let corners = at.corners(&m);
        assert_eq!(corners.len(), 36);
        assert!(corners.chunks(12).all(|c| (0.0..1.0).contains(&(c[2] / c[3]))), "{corners:?}");
    }

    #[test]
    fn finish_fits_unit_sphere() {
        let m = tetra();
        let r = m.pos.iter().map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()).fold(0.0, f32::max);
        assert!((r - 1.0).abs() < 1e-5);
        assert_eq!(m.nrm.len(), 4);
    }

    #[test]
    fn renders_inside_viewport_with_opaque_centre() {
        let m = tetra();
        let view = Mat::trs(50.0, 50.0, 0.0, 1.0, 1.0);
        let r = render(&m, [0.0, 30.0, 0.0], 35.0, 100.0, 100.0, &view, [0, 0, 100, 100], None).unwrap();
        assert!(r.x >= 0 && r.y >= 0 && r.x + r.w as i32 <= 100 && r.y + r.h as i32 <= 100);
        let at = |x: i32, y: i32| r.px[(((y - r.y) * r.w as i32 + (x - r.x)) * 4 + 3) as usize];
        assert_eq!(at(50, 55), 255);
        assert!(render(&m, [0.0; 3], 35.0, 100.0, 100.0, &view, [0, 0, 0, 0], None).is_none());
    }

    #[test]
    fn two_triangles_that_share_an_edge_leave_no_gap() {
        // A square facing the viewer, in two triangles: its sides lie along the rows and
        // the columns, and its diagonal is in both. Placed on whole pixels and a quarter
        // of one along (where the edges run through the samples), every pixel inside it
        // is covered.
        let mut square = Mesh {
            pos: vec![[-1.0, -1.0, 0.0], [1.0, -1.0, 0.0], [1.0, 1.0, 0.0], [-1.0, 1.0, 0.0]],
            nrm: vec![],
            col: vec![[255; 4]; 4],
            uv: vec![],
            idx: vec![0, 1, 2, 0, 2, 3],
            skeleton: None,
        };
        square.finish();
        for at in [200.0, 200.25] {
            let r = render(&square, [0.0; 3], 35.0, 400.0, 400.0, &Mat::trs(at, at, 0.0, 1.0, 1.0), [0, 0, 400, 400], None).unwrap();
            let open = (2..r.h as usize - 2)
                .flat_map(|y| (2..r.w as usize - 2).map(move |x| (x, y)))
                .filter(|(x, y)| r.px[(y * r.w as usize + x) * 4 + 3] != 255)
                .count();
            assert_eq!((open, r.w > 100), (0, true), "at {at}: {} x {}", r.w, r.h);
        }
    }
}
