//! A mesh's skeleton: joints that move its vertices (each by up to four, weighted), morphs (shapes
//! its vertices are moved toward, by their weights: glTF's morph targets, FBX's blend shapes),
//! and the animations (clips) of its file that move them. Imported from glTF or FBX (`zuri
//! import`); a Model plays a clip (a take) by its `take` and `takeTime`. A skeleton may have no
//! joints (a mesh with morphs alone); morphs are applied first, then the joints.
//!
//! Matrices are 4 x 4, column after column (glTF's order). The block, after a mesh's indices
//! (layout 3 or 4, `model.rs`), little-endian:
//!
//! ```text
//! u32 joints; each: u32 parent (u32::MAX: none), f32 x 16 base (where it hangs, with no
//!     parent joint), f32 x 10 rest (translation 3, rotation quaternion x y z w, scale 3),
//!     f32 x 16 inverse bind matrix
//! each vertex (where there are joints): u16 x 4 joints, f32 x 4 weights
//! u32 morphs; each: u32 name bytes, the name (UTF-8), f32 weight at rest, f32 x 3 each
//!     vertex's move, f32 x 3 each vertex's normal's
//! u32 clips; each: u32 name bytes, the name, f32 duration (seconds),
//!     u32 channels; each: u32 joint, u32 what (0 translation, 1 rotation, 2 scale, 3 the morphs'
//!     weights; +256: steps), u32 keys, f32 x keys times, f32 x keys x (3; 4 a rotation; a
//!     weight a morph) values
//! ```

use crate::Result;

pub type M4 = [f32; 16];

pub const IDENTITY: M4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Joint {
    /// Its parent joint (before it in the list), or `u32::MAX`.
    pub parent: u32,
    /// Where a joint with no parent joint hangs: what is above it in its file, at rest.
    pub base: M4,
    /// Translation, rotation (x y z w), scale, where no clip moves it.
    pub rest: [f32; 10],
    pub inverse_bind: M4,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Morph {
    pub name: String,
    /// How far toward it the mesh is where no clip says.
    pub weight: f32,
    /// Each vertex's move, and its normal's, all the way toward it.
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// The joint it moves (0 for the morphs' weights).
    pub joint: u32,
    /// 0 translation, 1 rotation, 2 scale, 3 the morphs' weights (one a morph a key).
    pub what: u8,
    /// Each key's value held to the next, not mixed toward it.
    pub steps: bool,
    pub times: Vec<f32>,
    pub values: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<Channel>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skeleton {
    pub joints: Vec<Joint>,
    /// Each vertex's four joints and their weights (none without joints).
    pub skin: Vec<([u16; 4], [f32; 4])>,
    pub morphs: Vec<Morph>,
    pub clips: Vec<Clip>,
}

const MAX_JOINTS: usize = 4096;

pub fn mul(a: &M4, b: &M4) -> M4 {
    std::array::from_fn(|i| (0..4).map(|k| a[k * 4 + i % 4] * b[i / 4 * 4 + k]).sum())
}

/// Translation, then rotation (a unit quaternion x y z w), then scale, as one matrix.
pub fn compose(t: &[f32; 10]) -> M4 {
    let ([x, y, z, w], [sx, sy, sz]) = ([t[3], t[4], t[5], t[6]], [t[7], t[8], t[9]]);
    [
        (1.0 - 2.0 * (y * y + z * z)) * sx,
        2.0 * (x * y + z * w) * sx,
        2.0 * (x * z - y * w) * sx,
        0.0,
        2.0 * (x * y - z * w) * sy,
        (1.0 - 2.0 * (x * x + z * z)) * sy,
        2.0 * (y * z + x * w) * sy,
        0.0,
        2.0 * (x * z + y * w) * sz,
        2.0 * (y * z - x * w) * sz,
        (1.0 - 2.0 * (x * x + y * y)) * sz,
        0.0,
        t[0],
        t[1],
        t[2],
        1.0,
    ]
}

impl Skeleton {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut block = Vec::new();
        let word = |out: &mut Vec<u8>, w: u32| out.extend_from_slice(&w.to_le_bytes());
        word(&mut block, self.joints.len() as u32);
        for j in &self.joints {
            word(&mut block, j.parent);
            for v in j.base.iter().chain(&j.rest).chain(&j.inverse_bind) {
                block.extend_from_slice(&v.to_le_bytes());
            }
        }
        for (joints, weights) in &self.skin {
            joints.iter().for_each(|j| block.extend_from_slice(&j.to_le_bytes()));
            weights.iter().for_each(|w| block.extend_from_slice(&w.to_le_bytes()));
        }
        word(&mut block, self.morphs.len() as u32);
        for m in &self.morphs {
            word(&mut block, m.name.len() as u32);
            block.extend_from_slice(m.name.as_bytes());
            for v in std::iter::once(&m.weight).chain(m.positions.iter().flatten()).chain(m.normals.iter().flatten()) {
                block.extend_from_slice(&v.to_le_bytes());
            }
        }
        word(&mut block, self.clips.len() as u32);
        for c in &self.clips {
            word(&mut block, c.name.len() as u32);
            block.extend_from_slice(c.name.as_bytes());
            block.extend_from_slice(&c.duration.to_le_bytes());
            word(&mut block, c.channels.len() as u32);
            for ch in &c.channels {
                word(&mut block, ch.joint);
                word(&mut block, ch.what as u32 | if ch.steps { 256 } else { 0 });
                word(&mut block, ch.times.len() as u32);
                for v in ch.times.iter().chain(&ch.values) {
                    block.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
        out.extend_from_slice(&(block.len() as u32).to_le_bytes());
        out.extend_from_slice(&block);
    }

    /// The block (without its length), for a mesh of `vertices`: every count and index checked.
    pub fn decode(b: &[u8], vertices: usize) -> Result<Skeleton> {
        let mut r = Reader { b, at: 0 };
        let mut sk = Skeleton::default();
        let joints = r.word()? as usize;
        if joints > MAX_JOINTS {
            bail!("mesh skeleton has too many joints");
        }
        for i in 0..joints {
            let parent = r.word()?;
            let v = r.floats(42)?;
            if parent != u32::MAX && parent as usize >= i {
                bail!("mesh skeleton: a joint's parent comes after it");
            }
            sk.joints.push(Joint { parent, base: v[..16].try_into().unwrap(), rest: v[16..26].try_into().unwrap(), inverse_bind: v[26..].try_into().unwrap() });
        }
        for _ in 0..vertices * usize::from(joints > 0) {
            let (a, c) = (r.word()?, r.word()?);
            let js = [a as u16, (a >> 16) as u16, c as u16, (c >> 16) as u16];
            if js.iter().any(|j| *j as usize >= joints) {
                bail!("mesh skeleton: a vertex names a joint it does not have");
            }
            sk.skin.push((js, r.floats(4)?.try_into().unwrap()));
        }
        for _ in 0..r.word()? {
            let len = r.word()? as usize;
            let name = String::from_utf8_lossy(r.bytes(len)?).into_owned();
            let weight = r.floats(1)?[0];
            let three = |v: Vec<f32>| v.as_chunks::<3>().0.to_vec();
            let positions = three(r.floats(vertices.saturating_mul(3))?);
            sk.morphs.push(Morph { name, weight, positions, normals: three(r.floats(vertices.saturating_mul(3))?) });
        }
        for _ in 0..r.word()? {
            let len = r.word()? as usize;
            let name = String::from_utf8_lossy(r.bytes(len)?).into_owned();
            let duration = r.floats(1)?[0];
            let mut clip = Clip { name, duration, channels: Vec::new() };
            for _ in 0..r.word()? {
                let (joint, what, keys) = (r.word()?, r.word()?, r.word()? as usize);
                let size = [3, 4, 3, sk.morphs.len()].get(what as usize & 255).copied().unwrap_or(0);
                let moved = if what & 255 == 3 { joint == 0 && size > 0 } else { (joint as usize) < joints };
                if !moved || size == 0 || what > 511 || keys == 0 || keys > b.len() / 4 {
                    bail!("mesh skeleton: a clip's channel is not one it can play");
                }
                let times = r.floats(keys)?;
                // (As many as there are bytes for, at the most: no product that wraps.)
                let values = r.floats(
                    keys.checked_mul(size)
                        .filter(|n| *n <= b.len() / 4)
                        .ok_or_else(|| crate::Error("mesh skeleton: a clip's channel is longer than its block".into()))?,
                )?;
                clip.channels.push(Channel { joint, what: (what & 255) as u8, steps: what & 256 != 0, times, values });
            }
            sk.clips.push(clip);
        }
        if r.at != b.len() {
            bail!("mesh skeleton has bytes past its end");
        }
        Ok(sk)
    }

    /// Each joint's matrix at `time` seconds into `clip` (its rest where no clip moves it): what
    /// takes a vertex from where it was bound to where the joints have it.
    pub fn pose(&self, clip: usize, time: f32) -> Vec<M4> {
        let mut trs: Vec<[f32; 10]> = self.joints.iter().map(|j| j.rest).collect();
        for (ch, t) in self.channels(clip, time).filter(|(ch, _)| ch.what < 3) {
            let at = [0, 3, 7][ch.what as usize];
            let size = if ch.what == 1 { 4 } else { 3 };
            sample(ch, t, &mut trs[ch.joint as usize][at..at + size]);
        }
        let mut world: Vec<M4> = Vec::with_capacity(trs.len());
        for (j, t) in self.joints.iter().zip(&trs) {
            let above = if j.parent == u32::MAX { j.base } else { world[j.parent as usize] };
            world.push(mul(&above, &compose(t)));
        }
        world.iter().zip(&self.joints).map(|(w, j)| mul(w, &j.inverse_bind)).collect()
    }

    /// Each morph's weight at `time` seconds into `clip` (its weight at rest where no clip says).
    pub fn weights(&self, clip: usize, time: f32) -> Vec<f32> {
        let mut weights: Vec<f32> = self.morphs.iter().map(|m| m.weight).collect();
        for (ch, t) in self.channels(clip, time).filter(|(ch, _)| ch.what == 3) {
            sample(ch, t, &mut weights);
        }
        weights
    }

    /// The channels of `clip`, each with the time in it (held at its ends).
    fn channels(&self, clip: usize, time: f32) -> impl Iterator<Item = (&Channel, f32)> {
        self.clips.get(clip).into_iter().flat_map(move |c| c.channels.iter().map(move |ch| (ch, time.clamp(0.0, c.duration.max(0.0)))))
    }
}

/// A channel's value at `t` into `dest` (its size): held before its first key and after its
/// last, mixed straight between (or held, with steps); a rotation the short way round,
/// normalized (near enough a slerp between keys as close as a clip's).
fn sample(ch: &Channel, t: f32, dest: &mut [f32]) {
    let size = dest.len();
    let value = |k: usize| &ch.values[k * size..k * size + size];
    let next = ch.times.partition_point(|k| *k <= t);
    // (Every channel has keys: `decode` takes none without.)
    match next {
        0 => dest.copy_from_slice(value(0)),
        _ if next >= ch.times.len() => dest.copy_from_slice(value(next - 1)),
        _ => {
            let (a, b) = (value(next - 1), value(next));
            let span = ch.times[next] - ch.times[next - 1];
            let f = if ch.steps || span <= 0.0 { 0.0 } else { (t - ch.times[next - 1]) / span };
            let rotation = ch.what == 1;
            let flip = if rotation && a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() < 0.0 { -1.0 } else { 1.0 };
            for (k, d) in dest.iter_mut().enumerate() {
                *d = a[k] + (b[k] * flip - a[k]) * f;
            }
            if rotation {
                let len = dest.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-20);
                dest.iter_mut().for_each(|v| *v /= len);
            }
        }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let got = self.b.get(self.at..self.at.saturating_add(n)).ok_or_else(|| crate::Error("mesh skeleton is truncated".into()))?;
        self.at += n;
        Ok(got)
    }

    fn word(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn floats(&mut self, n: usize) -> Result<Vec<f32>> {
        let v: Vec<f32> = self.bytes(n.saturating_mul(4))?.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        if v.iter().any(|f| !f.is_finite()) {
            bail!("mesh skeleton has a number that is not finite");
        }
        Ok(v)
    }
}
