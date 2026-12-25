//! Reference CPU renderer: exact-area anti-aliased coverage + compositing into
//! premultiplied RGBA8. Deterministic, dependency-free, runs anywhere (including wasm),
//! and is the image every other backend is compared against.
//!
//! Coverage uses a signed-area accumulation buffer (the technique of font-rs / stb_truetype):
//! each edge deposits its signed area per pixel, and a running sum along the row yields
//! exact fractional coverage with no supersampling.
//!
// ponytail: cost is O(pixels in the shape's bounding box) per paint. Fine for UI-sized
// content; for full-screen 4K the upgrade path is sparse strips with GPU compositing
// (see docs/dev/rendering.md), fed by the same contours.

use crate::geom::{bounds, within, Contour, Mat, P};

pub enum Paint<'a> {
    /// Straight (non-premultiplied) 0xAARRGGBB.
    Solid(u32),
    /// `inv` maps device pixels to the space `p0`/`p1` are in. Radial when `radius` is set
    /// (center `p0`). `stops` are (position, 0xAARRGGBB), sorted by position.
    Gradient { stops: &'a [(f32, u32)], inv: Mat, p0: P, p1: P, radius: Option<f32>, straight: bool },
    /// Premultiplied RGBA8 pixels; `inv` maps device pixels to image pixels. With `slice`
    /// the image is nine-sliced into a box, and `inv` maps device pixels into that box:
    /// per axis (x, then y), `(start, end, size)` are the lengths of the two ends that keep
    /// their size and of the box, all in image pixels. `shader`: a ShaderPaint the host draws
    /// on the GPU (`Instance::set_shader_drawn`), its file index and its own color: no pixels
    /// here, so the CPU paints that color, as before the host drew it.
    Image { px: &'a [u8], w: u32, h: u32, inv: Mat, slice: Option<[(f32, f32, f32); 2]>, shader: Option<(u32, u32)> },
}

/// What drawing needs of a target, and all it asks of one (`draw.rs`): a backend implements
/// it. `Cpu` is this crate's own, a `Raster` into premultiplied RGBA8 pixels.
pub trait Renderer {
    /// The pixel rectangle drawing is kept to, (x0, y0, x1, y1).
    fn scissor(&self) -> [i32; 4];
    /// Keep drawing to `s`, within the surface and the clip that is on.
    fn set_scissor(&mut self, s: [i32; 4]);
    /// Clip to the interior of `cs` (device pixels) by the fill rule `rule` (see
    /// `Raster::push_clip`), or with `invert` to all but it, within the clip that is on.
    fn push_clip(&mut self, cs: &[Contour], rule: u32, invert: bool);
    /// Clip to `cover` (a byte a pixel, 255 all, of the scissor's box, row by row), or with
    /// `invert` to the rest, within the clip that is on; `pop_clip` ends it.
    #[cfg(feature = "masks")]
    fn push_mask(&mut self, cover: &[u8], invert: bool);
    /// Back to the clip before the last `push_clip`.
    fn pop_clip(&mut self);
    /// Paint the interior of `cs` (see `Raster::fill`).
    #[allow(clippy::too_many_arguments)]
    fn fill(&mut self, cs: &[Contour], rule: u32, paint: &Paint, opacity: f32, blend: u32, feather: f32, inner: Option<P>);
    /// Whether it records a stream for a host's compositor (which can draw a 3D model on the GPU),
    /// rather than drawing pixels.
    fn records(&self) -> bool {
        false
    }
}

/// A `Raster` drawing into `px`, which it was begun for (`Cpu::new`).
pub struct Cpu<'a> {
    raster: &'a mut Raster,
    px: &'a mut [u8],
}

impl<'a> Cpu<'a> {
    /// `raster`, begun for `w` by `h` pixels, into `px`; none where `px` holds fewer.
    pub fn new(raster: &'a mut Raster, px: &'a mut [u8], w: u32, h: u32) -> Option<Self> {
        (px.len() >= (w as usize) * (h as usize) * 4).then(|| {
            raster.begin(w, h);
            Cpu { raster, px }
        })
    }
}

impl Renderer for Cpu<'_> {
    fn scissor(&self) -> [i32; 4] {
        self.raster.scissor()
    }
    fn set_scissor(&mut self, s: [i32; 4]) {
        self.raster.set_scissor(s);
    }
    fn push_clip(&mut self, cs: &[Contour], rule: u32, invert: bool) {
        self.raster.push_clip(cs, rule, invert);
    }
    #[cfg(feature = "masks")]
    fn push_mask(&mut self, cover: &[u8], invert: bool) {
        self.raster.push_mask(cover, invert);
    }
    fn pop_clip(&mut self) {
        self.raster.pop_clip();
    }
    fn fill(&mut self, cs: &[Contour], rule: u32, paint: &Paint, opacity: f32, blend: u32, feather: f32, inner: Option<P>) {
        self.raster.fill(self.px, cs, rule, paint, opacity, blend, feather, inner);
    }
}

/// What a frame draws, as rows of coverage and paints (`Recorder`): the input a compositor
/// takes. Drawn in order, each fill over what is there, it gives the pixels `render` gives
/// (`replay`).
#[derive(Default)]
pub struct Stream {
    /// The surface's size.
    pub w: u32,
    pub h: u32,
    pub fills: Vec<Fill>,
    pub runs: Vec<Run>,
    /// The coverage of runs of `Cover::Bytes`, a byte a pixel.
    pub alpha: Vec<u8>,
    /// The images painted with, each once: premultiplied RGBA8 pixels, width and height, and
    /// the ShaderPaint the host draws on the GPU, with its color (`Paint::Image`).
    pub images: Vec<StreamImage>,
}

/// An image of a `Stream`: its pixels, width, height, and the ShaderPaint the host draws on
/// the GPU with its color (`Paint::Image`).
pub type StreamImage = (Vec<u8>, u32, u32, Option<(u32, u32)>);

/// A fill of the stream: its runs, and what it paints them with (the clip that was on is in
/// their coverage). `from` is the first x of the box it was covered in, where a gradient's or
/// an image's place along a row is stepped from.
pub struct Fill {
    pub runs: std::ops::Range<usize>,
    pub paint: Painted,
    pub opacity: f32,
    pub blend: u32,
    pub from: i32,
}

/// Pixels `x0..x1` of row `y`, covered as `cover` says.
pub struct Run {
    pub y: i32,
    pub x0: i32,
    pub x1: i32,
    pub cover: Cover,
}

pub enum Cover {
    /// The same coverage all along (no edge crosses it).
    Same(u8),
    /// A byte a pixel, from this place in `Stream::alpha`.
    Bytes(usize),
}

/// A `Paint` of the stream's own: an image's pixels are in `Stream::images`.
pub enum Painted {
    Solid(u32),
    Gradient { stops: Vec<(f32, u32)>, inv: Mat, p0: P, p1: P, radius: Option<f32>, straight: bool },
    Image { image: usize, inv: Mat, slice: Option<[(f32, f32, f32); 2]> },
}

impl Stream {
    /// The stream as bytes, for a host in another language: 32-bit words, little-endian (`f`
    /// a float, the rest whole numbers), but the ramps' 16-bit values and the alpha bytes, in this order:
    /// - 7 words: width, height, fills, stops, runs, alpha bytes, images;
    /// - each fill, 28 words: kind (0 solid, 1 linear gradient, 2 radial, 3 image), its first
    ///   run, its run after the last, blend, opacity `f`, `from` (the box's first x, signed);
    ///   the color (0xAARRGGBB) and, as it is painted, premultiplied with the opacity in (its
    ///   bytes r, g, b, a: a solid one), the first of its stops and how many (a gradient), or
    ///   the image's place in the images (an image); `inv` (a, b, c, d, tx, ty:
    ///   device pixels to the paint's space) `f`; p0 and p1 (x, y) `f`, the radius `f`,
    ///   straight (1 or 0); the slices (x's start, end, size, then y's) `f`, and 1 where sliced;
    ///   a word to spare;
    /// - the stops, 2 words each: position `f`, color;
    /// - the ramps, a gradient's each, in the fills' order (the first gradient's first): 256 colors along it, as it is painted
    ///   (RGBA, premultiplied, its opacity in), each channel 16 bits, 8.8 fixed point (255 is
    ///   0xff00): the CPU's own. A pixel at (x, y) takes `(c + d) >> 8`, `d` being
    ///   `((x * 143 + y * 79) & 255)`, as the CPU dithers it (`Raster::compose`);
    /// - each run, 4 words: y, x0, x1, and its coverage: 0x8000_0000 with the value in the low
    ///   byte where it is one value, else where its bytes begin in the alpha bytes;
    /// - the alpha bytes, then nothing up to a multiple of 4;
    /// - each image, 3 words (width, height, and a ShaderPaint the host draws on the GPU, its
    ///   file index + 1, or 0), then its pixels (premultiplied RGBA8), none of such a paint
    ///   (`Instance::set_shader_drawn`).
    pub fn encode(&self, out: &mut Vec<u8>) {
        out.clear();
        let mut put = |w: u32| out.extend_from_slice(&w.to_le_bytes());
        let stops_in = |f: &Fill| if let Painted::Gradient { stops, .. } = &f.paint { stops.len() as u32 } else { 0 };
        let all: u32 = self.fills.iter().map(stops_in).sum();
        for n in [self.w, self.h, self.fills.len() as u32, all, self.runs.len() as u32, self.alpha.len() as u32, self.images.len() as u32] {
            put(n);
        }
        let mut stops = 0u32;
        for f in &self.fills {
            let mut words = [0u32; 28];
            words[1..6].copy_from_slice(&[f.runs.start as u32, f.runs.end as u32, f.blend, f.opacity.to_bits(), f.from as u32]);
            let (inv, ends) = match &f.paint {
                Painted::Solid(c) => {
                    (words[6], words[7]) = (*c, u32::from_le_bytes(premul(*c, f.opacity)));
                    (Mat::IDENTITY, None)
                }
                Painted::Gradient { stops: list, inv, p0, p1, radius, straight } => {
                    words[0] = if radius.is_some() { 2 } else { 1 };
                    (words[6], words[7]) = (stops, list.len() as u32);
                    stops += list.len() as u32;
                    words[18] = radius.unwrap_or(0.0).to_bits();
                    words[19] = u32::from(*straight);
                    (*inv, Some([*p0, *p1]))
                }
                Painted::Image { image, inv, slice } => {
                    (words[0], words[6]) = (3, *image as u32);
                    if let Some([x, y]) = slice {
                        let s = [x.0, x.1, x.2, y.0, y.1, y.2];
                        (0..6).for_each(|k| words[20 + k] = s[k].to_bits());
                        words[26] = 1;
                    }
                    (*inv, None)
                }
            };
            let m = [inv.a, inv.b, inv.c, inv.d, inv.tx, inv.ty];
            (0..6).for_each(|k| words[8 + k] = m[k].to_bits());
            if let Some([p0, p1]) = ends {
                (words[14], words[15], words[16], words[17]) = (p0.x.to_bits(), p0.y.to_bits(), p1.x.to_bits(), p1.y.to_bits());
            }
            words.iter().for_each(|w| put(*w));
        }
        for f in &self.fills {
            if let Painted::Gradient { stops, .. } = &f.paint {
                for (at, c) in stops {
                    put(at.to_bits());
                    put(*c);
                }
            }
        }
        let mut lut = Vec::new();
        for f in &self.fills {
            if let Painted::Gradient { stops, straight, .. } = &f.paint {
                build_lut(&mut lut, stops, f.opacity, *straight);
                out.extend(lut.iter().flatten().flat_map(|v| v.to_le_bytes()));
            }
        }
        let mut put = |w: u32| out.extend_from_slice(&w.to_le_bytes());
        for r in &self.runs {
            let cover = match r.cover {
                Cover::Same(m) => 0x8000_0000 | u32::from(m),
                Cover::Bytes(at) => at as u32,
            };
            [r.y as u32, r.x0 as u32, r.x1 as u32, cover].iter().for_each(|w| put(*w));
        }
        out.extend_from_slice(&self.alpha);
        out.resize(out.len().next_multiple_of(4), 0);
        for (px, w, h, shader) in &self.images {
            [*w, *h, shader.map_or(0, |(s, _)| s + 1)].iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
            out.extend_from_slice(px);
        }
    }

    /// Draw it into `px`, of its size, with `raster` (begun for it here): the pixels `render`
    /// gives.
    pub fn replay(&self, raster: &mut Raster, px: &mut [u8]) {
        if px.len() < (self.w as usize) * (self.h as usize) * 4 {
            return;
        }
        raster.begin(self.w, self.h);
        let mut same = Vec::new();
        for f in &self.fills {
            let paint = match &f.paint {
                Painted::Solid(c) => Paint::Solid(*c),
                Painted::Gradient { stops, inv, p0, p1, radius, straight } => {
                    Paint::Gradient { stops, inv: *inv, p0: *p0, p1: *p1, radius: *radius, straight: *straight }
                }
                Painted::Image { image, inv, slice } => {
                    let (px, w, h, shader) = &self.images[*image];
                    Paint::Image { px, w: *w, h: *h, inv: *inv, slice: *slice, shader: *shader }
                }
            };
            // (As `fill` paints it: a shader paint drawn on the GPU, its own color.)
            let paint = match paint {
                Paint::Image { px: [], shader: Some((_, color)), .. } => Paint::Solid(color),
                paint => paint,
            };
            let solid = raster.prepare(&paint, f.opacity);
            for run in &self.runs[f.runs.clone()] {
                let len = (run.x1 - run.x0) as usize;
                let alpha = match run.cover {
                    Cover::Same(m) => {
                        same.clear();
                        same.resize(len, m);
                        &same[..]
                    }
                    Cover::Bytes(at) => &self.alpha[at..at + len],
                };
                raster.compose(px, run.y, f.from, run.x0, alpha, None, None, &paint, solid, f.opacity, f.blend);
            }
        }
    }
}

/// A `Renderer` that keeps what is drawn as a `Stream`, in place of drawing it (a `Raster` of
/// the surface's size covers the fills and holds the clips).
pub struct Recorder<'a> {
    raster: &'a mut Raster,
    pub stream: &'a mut Stream,
    /// The images kept: where each one's pixels were, and its place in `Stream::images`.
    seen: Vec<(usize, usize)>,
}

impl<'a> Recorder<'a> {
    /// A stream of what is drawn on a surface `w` by `h`, emptied first.
    pub fn new(raster: &'a mut Raster, stream: &'a mut Stream, w: u32, h: u32) -> Self {
        raster.begin(w, h);
        stream.fills.clear();
        stream.runs.clear();
        stream.alpha.clear();
        stream.images.clear();
        (stream.w, stream.h) = (w, h);
        Recorder { raster, stream, seen: Vec::new() }
    }
}

impl Renderer for Recorder<'_> {
    fn records(&self) -> bool {
        true
    }
    fn scissor(&self) -> [i32; 4] {
        self.raster.scissor()
    }
    fn set_scissor(&mut self, s: [i32; 4]) {
        self.raster.set_scissor(s);
    }
    fn push_clip(&mut self, cs: &[Contour], rule: u32, invert: bool) {
        self.raster.push_clip(cs, rule, invert);
    }
    #[cfg(feature = "masks")]
    fn push_mask(&mut self, cover: &[u8], invert: bool) {
        self.raster.push_mask(cover, invert);
    }
    fn pop_clip(&mut self) {
        self.raster.pop_clip();
    }
    fn fill(&mut self, cs: &[Contour], rule: u32, paint: &Paint, opacity: f32, blend: u32, feather: f32, inner: Option<P>) {
        if opacity <= 0.0 {
            return;
        }
        let stream = &mut *self.stream;
        let start = stream.runs.len();
        let mut from = 0;
        self.raster.cover_rows(cs, rule, feather, inner, |r, y, x0, alpha, touched| {
            from = x0;
            let under = r.clips.last().map(|clip| clip.0.row(x0, y));
            for at in (0..alpha.len()).step_by(TILE) {
                let end = (at + TILE).min(alpha.len());
                let (x, to) = (x0 + at as i32, x0 + end as i32);
                let ours = stream.runs.len() > start;
                let last = stream.runs.last_mut().filter(|run| ours && run.y == y && run.x1 == x);
                // A tile no edge crossed, unclipped, is one value (none: nothing); the others a
                // byte a pixel, the clip's multiplied in.
                if under.is_none() && touched.is_some_and(|t| t[at / TILE] == 0) {
                    let m = alpha[at];
                    match last {
                        _ if m == 0 => {}
                        Some(run) if matches!(run.cover, Cover::Same(n) if n == m) => run.x1 = to,
                        _ => stream.runs.push(Run { y, x0: x, x1: to, cover: Cover::Same(m) }),
                    }
                    continue;
                }
                let bytes = stream.alpha.len();
                stream.alpha.extend((at..end).map(|i| under.map_or(alpha[i], |u| div255(alpha[i] as u32 * u[i] as u32) as u8)));
                match last {
                    Some(run) if matches!(run.cover, Cover::Bytes(b) if b + (run.x1 - run.x0) as usize == bytes) => run.x1 = to,
                    _ => stream.runs.push(Run { y, x0: x, x1: to, cover: Cover::Bytes(bytes) }),
                }
            }
        });
        if stream.runs.len() == start {
            return;
        }
        let paint = match paint {
            Paint::Solid(c) => Painted::Solid(*c),
            Paint::Gradient { stops, inv, p0, p1, radius, straight } => {
                Painted::Gradient { stops: stops.to_vec(), inv: *inv, p0: *p0, p1: *p1, radius: *radius, straight: *straight }
            }
            Paint::Image { px, w, h, inv, slice, shader } => {
                // (One seen before where it was: the same pixels, of the same size, or another
                // in its place, a model's drawn this frame and let go.)
                let at = px.as_ptr() as usize;
                let same = |seen: &(usize, usize)| matches!(&stream.images[seen.1], (kept, kw, kh, ks) if seen.0 == at && kept[..] == px[..] && (kw, kh, ks) == (w, h, shader));
                let image = match self.seen.iter().find(|seen| same(seen)) {
                    Some(seen) => seen.1,
                    None => {
                        stream.images.push((px.to_vec(), *w, *h, *shader));
                        self.seen.push((at, stream.images.len() - 1));
                        stream.images.len() - 1
                    }
                };
                Painted::Image { image, inv: *inv, slice: *slice }
            }
        };
        stream.fills.push(Fill { runs: start..stream.runs.len(), paint, opacity, blend, from });
    }
}

#[derive(Default)]
pub struct Raster {
    w: usize,
    h: usize,
    scissor: [i32; 4],
    acc: Vec<f32>,
    /// Per row of the last coverage, a byte per `TILE` pixels: 1 where an edge crossed it
    /// (elsewhere the coverage is that of the tile's first pixel, all across).
    touched: Vec<u8>,
    mask: Vec<u8>,
    tmp: Vec<u8>,
    /// Each clip's mask (of its box), and the scissor as it was before the clip narrowed it.
    clips: Vec<(Mask, [i32; 4])>,
    spare: Vec<Vec<u8>>,
    /// Gradient ramp, premultiplied, 8.8 fixed point (see `build_lut`).
    lut: Vec<[u16; 4]>,
}

/// A clip's mask: a byte for each pixel of its box, from `x0, y0`, `w` wide.
struct Mask {
    px: Vec<u8>,
    x0: i32,
    y0: i32,
    w: usize,
}

impl Mask {
    /// The box the mask is of.
    fn box_(&self) -> [i32; 4] {
        let h = self.px.len().checked_div(self.w).unwrap_or(0);
        [self.x0, self.y0, self.x0 + self.w as i32, self.y0 + h as i32]
    }

    /// The mask from the pixel `x, y` (in the box) on, along its row.
    fn row(&self, x: i32, y: i32) -> &[u8] {
        &self.px[(y - self.y0) as usize * self.w + (x - self.x0) as usize..]
    }
}

/// A row of a clip's mask: `cover` (none past its end), or with `invert` the rest of it, within
/// the row of the clip that is on (`under`).
fn masked(out: &mut [u8], cover: &[u8], under: Option<&[u8]>, invert: bool) {
    for (x, o) in out.iter_mut().enumerate() {
        let c = cover.get(x).copied().unwrap_or(0) as u32;
        let c = if invert { 255 - c } else { c };
        *o = under.map_or(c, |u| div255(c * u[x] as u32)) as u8;
    }
}

/// How many rows a fill covers at a time (see `fill`).
const BAND: usize = 64;
/// The width of a row's tiles that coverage marks where an edge crosses (`Raster::touched`).
const TILE: usize = 16;

#[inline]
fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}

/// Straight ARGB -> premultiplied [r, g, b, a], with extra opacity applied.
fn premul(argb: u32, opacity: f32) -> [u8; 4] {
    let a = ((argb >> 24) as f32 * opacity.clamp(0.0, 1.0) + 0.5) as u32;
    let ch = |shift: u32| div255(((argb >> shift) & 0xff) * a) as u8;
    [ch(16), ch(8), ch(0), a as u8]
}

impl Raster {
    /// Start a frame on a `w` x `h` surface: full scissor, no clips.
    pub fn begin(&mut self, w: u32, h: u32) {
        self.w = w as usize;
        self.h = h as usize;
        self.scissor = [0, 0, w as i32, h as i32];
        self.spare.extend(self.clips.drain(..).map(|clip| clip.0.px));
    }

    pub fn scissor(&self) -> [i32; 4] {
        self.scissor
    }
    /// Restrict drawing to a pixel rectangle (intersected with the surface, and with the box
    /// of the clip that lasts: its mask holds no more).
    pub fn set_scissor(&mut self, s: [i32; 4]) {
        let b = self.clips.last().map_or([0, 0, self.w as i32, self.h as i32], |clip| clip.0.box_());
        self.scissor = [s[0].max(0).max(b[0]), s[1].max(0).max(b[1]), s[2].min(self.w as i32).min(b[2]), s[3].min(self.h as i32).min(b[3])];
    }

    /// Intersect the current clip with the interior of `cs`, by the fill rule `rule` (see
    /// `coverage`). With `invert`, with all but that interior.
    pub fn push_clip(&mut self, cs: &[Contour], rule: u32, invert: bool) {
        let mut m = self.spare.pop().unwrap_or_default();
        // The scissor is narrowed to the clip's box while it lasts.
        let o = self.scissor;
        if let Some(b) = bounds(cs).filter(|_| !invert) {
            let (x, y) = (o[0].max(b[0].floor() as i32), o[1].max(b[1].floor() as i32));
            // (Never turned about: from a clip far off, right less left would wrap round.)
            self.scissor = [x, y, o[2].min(b[2].ceil() as i32).max(x), o[3].min(b[3].ceil() as i32).max(y)];
        }
        let [x0, y0, x1, y1] = self.scissor;
        // The mask is of the clip's box (the scissor, narrowed): what is drawn under it, and
        // the mask of a clip within it, fall inside it.
        if x0 < x1 && y0 < y1 {
            let rw = (x1 - x0) as usize;
            m.resize(rw * (y1 - y0) as usize, 0);
            // (Covered a band of rows at a time, as a fill is: see `fill`.)
            for band in (y0..y1).step_by(BAND) {
                let end = (band + BAND as i32).min(y1);
                self.coverage(cs, x0 as f32, band as f32, rw, (end - band) as usize, rule);
                let prev = self.clips.last().map(|clip| &clip.0);
                for y in band..end {
                    let row = (y - y0) as usize * rw;
                    let cover = &self.mask[(y - band) as usize * rw..][..rw];
                    masked(&mut m[row..row + rw], cover, prev.map(|p| p.row(x0, y)), invert);
                }
            }
        }
        self.clips.push((Mask { px: m, x0, y0, w: (x1 - x0).max(0) as usize }, o));
    }

    /// Intersect the current clip with `cover` (a byte a pixel of the scissor's box), or with
    /// `invert` with the rest of it.
    #[cfg(feature = "masks")]
    pub fn push_mask(&mut self, cover: &[u8], invert: bool) {
        let mut m = self.spare.pop().unwrap_or_default();
        let (o, [x0, y0, x1, y1]) = (self.scissor, self.scissor);
        let rw = (x1 - x0).max(0) as usize;
        m.resize(rw * (y1 - y0).max(0) as usize, 0);
        let prev = self.clips.last().map(|clip| &clip.0);
        for y in y0..y1 {
            let row = (y - y0) as usize * rw;
            masked(&mut m[row..row + rw], cover.get(row..row + rw).unwrap_or(&[]), prev.map(|p| p.row(x0, y)), invert);
        }
        self.clips.push((Mask { px: m, x0, y0, w: rw }, o));
    }

    pub fn pop_clip(&mut self) {
        if let Some((m, outer)) = self.clips.pop() {
            self.spare.push(m.px);
            self.scissor = outer;
        }
    }

    /// Rasterize `cs` into `self.mask` (`rw` x `rh`, origin at device position `ox, oy`).
    /// How much of each pixel the contours `cs` cover, by the fill rule `rule`: 0 where they
    /// wind round it at all (nonzero), 1 where an odd number of them do (evenodd), 2 where
    /// they wind round it clockwise on screen more than the other way (clockwise: what is
    /// wound the other way is a hole, or nothing), 3 the same counter-clockwise (clockwise
    /// under a mirror: see `Instance::rule`).
    fn coverage(&mut self, cs: &[Contour], ox: f32, oy: f32, rw: usize, rh: usize, rule: u32) {
        let (stride, tiles) = (rw + 2, rw / TILE + 1);
        self.acc.clear();
        self.acc.resize(stride * rh, 0.0);
        self.touched.clear();
        self.touched.resize(tiles * rh, 0);
        for c in cs {
            let n = c.pts.len();
            for i in 0..n {
                let (a, b) = (c.pts[i], c.pts[(i + 1) % n]);
                edge(&mut self.acc, &mut self.touched, rw, rh, P { x: a.x - ox, y: a.y - oy }, P { x: b.x - ox, y: b.y - oy });
            }
        }
        self.mask.clear();
        self.mask.resize(rw * rh, 0);
        let cover = |sum: f32| {
            let cov = match rule {
                1 => {
                    let t = crate::geom::wrap(sum.abs(), 2.0);
                    if t > 1.0 {
                        2.0 - t
                    } else {
                        t
                    }
                }
                // (Wound clockwise on the screen, down being down, the sum is below 0.)
                2 => (-sum).clamp(0.0, 1.0),
                3 => sum.clamp(0.0, 1.0),
                _ => sum.abs().min(1.0),
            };
            (cov * 255.0 + 0.5) as u8
        };
        // A row's tiles an edge crossed are summed pixel by pixel; the rest are what the sum
        // is there (no edge adds to it), all across.
        for y in 0..rh {
            let mut sum = 0.0f32;
            let (row, out) = (&self.acc[y * stride..y * stride + rw], &mut self.mask[y * rw..(y + 1) * rw]);
            for (t, (cells, out)) in row.chunks(TILE).zip(out.chunks_mut(TILE)).enumerate() {
                if self.touched[y * tiles + t] == 0 {
                    out.fill(cover(sum));
                    continue;
                }
                for (a, m) in cells.iter().zip(out) {
                    sum += a;
                    *m = cover(sum);
                }
            }
        }
    }

    /// Fill `cs` into the premultiplied RGBA8 surface `px` (`w * h * 4` bytes from `begin`).
    /// `feather` is a blur radius in pixels; `blend` indexes the schema's `blendMode` enum.
    /// With `inner`, the paint is kept inside `cs` and fades inward from its edge: what is
    /// left of `cs` after taking away its feathered self, moved by that many pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn fill(&mut self, px: &mut [u8], cs: &[Contour], rule: u32, paint: &Paint, opacity: f32, blend: u32, feather: f32, inner: Option<P>) {
        if opacity <= 0.0 || px.len() < self.w * self.h * 4 {
            return;
        }
        // (A shader paint the host draws on the GPU has no pixels here: its own color.)
        if let Paint::Image { px: [], shader: Some((_, color)), .. } = paint {
            return self.fill(px, cs, rule, &Paint::Solid(*color), opacity, blend, feather, inner);
        }
        let solid = self.prepare(paint, opacity);
        self.cover_rows(cs, rule, feather, inner, |r, y, x0, alpha, touched| {
            let under = r.clips.last().map(|clip| clip.0.row(x0, y));
            r.compose(px, y, x0, x0, alpha, touched, under, paint, solid, opacity, blend);
        });
    }

    /// Ready to paint with `paint` at `opacity`: a solid one's color, premultiplied (a
    /// gradient's ramp is made).
    fn prepare(&mut self, paint: &Paint, opacity: f32) -> Option<[u8; 4]> {
        match paint {
            Paint::Solid(c) => Some(premul(*c, opacity)),
            Paint::Gradient { stops, straight, .. } => {
                build_lut(&mut self.lut, stops, opacity, *straight);
                None
            }
            Paint::Image { .. } => None,
        }
    }

    /// How much of each pixel of its box, within the scissor, `cs` covers (feathered, or kept
    /// inside, as `fill` says), handed on a row at a time: `row(raster, y, the box's first x,
    /// the row's coverage from it, which of its tiles an edge crossed)` (none where the
    /// coverage was blurred: every pixel is its own).
    fn cover_rows(&mut self, cs: &[Contour], rule: u32, feather: f32, inner: Option<P>, mut row: impl FnMut(&Raster, i32, i32, &[u8], Option<&[u8]>)) {
        let Some(b) = bounds(cs) else { return };
        // Three box blurs of radius r approximate a gaussian of sigma = feather / 2.
        // ponytail: a feather is at most 256 pixels (Rive's has no limit): wider glows are
        // tighter than Rive's; blur at a lower resolution, if a file shows it.
        let sigma = feather.clamp(0.0, 256.0) * 0.5;
        let r = if sigma > 0.0 { (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) * 0.5).round() as i32 } else { 0 };
        let pad = 3 * r;
        // An outward feather reaches `pad` beyond the outline; an inner one stays inside it.
        let reach = if inner.is_some() { 0 } else { pad };
        let s = self.scissor;
        let x0 = (b[0].floor() as i32).saturating_sub(reach).max(s[0]);
        let y0 = (b[1].floor() as i32).saturating_sub(reach).max(s[1]);
        let x1 = (b[2].ceil() as i32).saturating_add(reach).min(s[2]);
        let y1 = (b[3].ceil() as i32).saturating_add(reach).min(s[3]);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // A band of rows at a time: what is held is the coverage of a band, not of the paint's
        // whole box (5 bytes a pixel: 20 MB for one 2000 by 2000). Rows are their own: each
        // sums only the edges that cross it (`seg`), so it is the same, up to the rounding of
        // where an edge enters a band (a level in 255, at most, on a seam).
        // ponytail: a feather's blur crosses rows, so a feathered (or inner) paint is one band,
        // its whole box; bands padded by its reach (3r rows) if large feathered paints show.
        let step = if r == 0 && inner.is_none() { BAND } else { (y1 - y0) as usize };
        for band in (y0..y1).step_by(step) {
            let end = (band + step as i32).min(y1);
            // With feather, coverage just outside the visible region still bleeds in.
            let (rx0, ry0) = (x0 - pad, band - pad);
            let (rw, rh) = ((x1 - x0 + 2 * pad) as usize, (end - band + 2 * pad) as usize);
            // Moving the origin back is moving the outline forward.
            let by = inner.unwrap_or(P { x: 0.0, y: 0.0 });
            self.coverage(cs, rx0 as f32 - by.x, ry0 as f32 - by.y, rw, rh, rule);
            if r > 0 {
                self.tmp.clear();
                self.tmp.resize(rw * rh, 0);
                let r = r as usize;
                for horizontal in [true, false] {
                    blur_pass(&self.mask, &mut self.tmp, rw, rh, r, horizontal);
                    blur_pass(&self.tmp, &mut self.mask, rw, rh, r, horizontal);
                    blur_pass(&self.mask, &mut self.tmp, rw, rh, r, horizontal);
                    std::mem::swap(&mut self.mask, &mut self.tmp);
                }
            }
            if inner.is_some() {
                std::mem::swap(&mut self.mask, &mut self.tmp);
                self.coverage(cs, rx0 as f32, ry0 as f32, rw, rh, rule);
                for (m, soft) in self.mask.iter_mut().zip(&self.tmp) {
                    *m = div255(*m as u32 * (255 - *soft as u32)) as u8;
                }
            }
            // (Where it is as it came, unblurred, a tile no edge crossed is one value all across.)
            let (sparse, tiles) = (r == 0 && inner.is_none(), rw / TILE + 1);
            for y in band..end {
                let alpha = &self.mask[(y - ry0) as usize * rw + (x0 - rx0) as usize..][..(x1 - x0) as usize];
                let touched = sparse.then(|| &self.touched[(y - ry0) as usize * tiles..][..tiles]);
                row(self, y, x0, alpha, touched);
            }
        }
    }

    /// Lay `paint` over the pixels of row `y` from `x` on, as much of each as `alpha` says (and
    /// `under`, a clip's, from `x`). Where it is is stepped from `from`, the first x of the box
    /// it was covered in, pixel by pixel: the same sums wherever a row is begun. `touched`:
    /// which of the tiles (from `x`) an edge crossed; each of the rest is one value all across,
    /// passed over where it is none, and an opaque color, over, unclipped, copied in where whole.
    /// (The GPU compositor's shader, `crates/zuri-import/src/compositor.wgsl`, shades as this does: a
    /// change to where a gradient or an image is along a row, or to the dither, is a change to both.)
    #[allow(clippy::too_many_arguments)]
    fn compose(
        &self,
        px: &mut [u8],
        y: i32,
        from: i32,
        x: i32,
        alpha: &[u8],
        touched: Option<&[u8]>,
        under: Option<&[u8]>,
        paint: &Paint,
        solid: Option<[u8; 4]>,
        opacity: f32,
        blend: u32,
    ) {
        let op = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let drow = y as usize * self.w + x as usize;
        // Device pixel centre of the first pixel of the box's row, mapped into paint space.
        let (fx, fy) = (from as f32 + 0.5, y as f32 + 0.5);
        let (mut lx, mut ly, dx, dy) = match paint {
            Paint::Gradient { inv, .. } | Paint::Image { inv, .. } => {
                let p = inv.apply(P { x: fx, y: fy });
                (p.x, p.y, inv.a, inv.b)
            }
            Paint::Solid(_) => (0.0, 0.0, 0.0, 0.0),
        };
        // (A solid paint has no place to step: dx and dy are 0.)
        if dx != 0.0 || dy != 0.0 {
            for _ in from..x {
                lx += dx;
                ly += dy;
            }
        }
        let whole = solid.filter(|c| c[3] == 255 && blend == 0 && under.is_none());
        for at in (0..alpha.len()).step_by(TILE) {
            let end = (at + TILE).min(alpha.len());
            if touched.is_some_and(|t| t[at / TILE] == 0) && (alpha[at] == 0 || alpha[at] == 255 && whole.is_some()) {
                if let (255, Some(c)) = (alpha[at], whole) {
                    px[(drow + at) * 4..(drow + end) * 4].as_chunks_mut::<4>().0.fill(c);
                }
                // (Stepped as the pixels it passes over would be: the same sums.)
                for _ in at..end {
                    lx += dx;
                    ly += dy;
                }
                continue;
            }
            for (i, m) in alpha.iter().enumerate().take(end).skip(at) {
                let mut m = *m as u32;
                if let Some(u) = under {
                    m = div255(m * u[i] as u32);
                }
                if m != 0 {
                    let src = match (solid, paint) {
                        (Some(c), _) => c,
                        (_, Paint::Gradient { p0, p1, radius, .. }) => {
                            let t = match radius {
                                Some(r) => ((lx - p0.x).powi(2) + (ly - p0.y).powi(2)).sqrt() / r.max(1e-6),
                                None => {
                                    let (gx, gy) = (p1.x - p0.x, p1.y - p0.y);
                                    ((lx - p0.x) * gx + (ly - p0.y) * gy) / (gx * gx + gy * gy).max(1e-12)
                                }
                            };
                            // Dither: the ramp keeps 8 fractional bits, and where a pixel sits
                            // decides which way it rounds; without it a slow ramp shows as
                            // bands. The threshold steps by an irrational-like amount along
                            // both axes (as interleaved gradient noise does), so every row and
                            // column of an axis-aligned gradient averages right; a Bayer matrix
                            // does not, and draws lines. Both steps are odd, so a row or a
                            // column meets all 256 thresholds. One threshold for all four
                            // channels keeps color <= alpha; a whole value never changes.
                            let d = ((x as u32 + i as u32) * 143 + y as u32 * 79) as u16 & 255;
                            self.lut[(t.clamp(0.0, 1.0) * 255.0 + 0.5) as usize].map(|c| ((c + d) >> 8) as u8)
                        }
                        (_, Paint::Image { px: img, w: iw, h: ih, slice, .. }) => {
                            // ponytail: two `stretch` calls per pixel. Work out a row's y once
                            // (when the box is not rotated) if large sliced panels show up in a profile.
                            let (sx, sy) = match slice {
                                Some([x, y]) => (stretch(lx, *x, *iw as f32), stretch(ly, *y, *ih as f32)),
                                None => (lx, ly),
                            };
                            let c = sample(img, *iw as usize, *ih as usize, sx, sy);
                            [div255(c[0] as u32 * op) as u8, div255(c[1] as u32 * op) as u8, div255(c[2] as u32 * op) as u8, div255(c[3] as u32 * op) as u8]
                        }
                        (None, Paint::Solid(_)) => unreachable!(),
                    };
                    let d = &mut px[(drow + i) * 4..(drow + i) * 4 + 4];
                    // (Covered wholly by what is opaque, over: it is what is there.)
                    if m == 255 && src[3] == 255 && blend == 0 {
                        d.copy_from_slice(&src);
                    } else {
                        let s = [div255(src[0] as u32 * m), div255(src[1] as u32 * m), div255(src[2] as u32 * m), div255(src[3] as u32 * m)];
                        if blend == 0 {
                            let inv = 255 - s[3];
                            for ch in 0..4 {
                                d[ch] = (s[ch] + div255(d[ch] as u32 * inv)) as u8;
                            }
                        } else {
                            blend_px(d, s, blend);
                        }
                    }
                }
                lx += dx;
                ly += dy;
            }
        }
    }
}

/// Deposit the signed area of edge `a -> b` into the accumulation buffer, clipped to
/// `0..=w` horizontally. Edges left of the buffer still contribute winding from x = 0.
fn edge(acc: &mut [f32], touched: &mut [u8], w: usize, h: usize, a: P, b: P) {
    // (One wholly above or below the rows, another band's, adds nothing: passed over first.)
    if a.y == b.y || a.y.max(b.y) <= 0.0 || a.y.min(b.y) >= h as f32 || !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) {
        return;
    }
    let wf = w as f32;
    let inside = |x: f32| (0.0..=wf).contains(&x);
    if inside(a.x) && inside(b.x) {
        return seg(acc, touched, w, h, a, b);
    }
    // Split where the edge crosses x = 0 and x = w; clamp each piece into range.
    let mut ts = [0.0f32, 1.0, 1.0, 1.0];
    let mut n = 1;
    for bound in [0.0, wf] {
        let t = (bound - a.x) / (b.x - a.x);
        if t > 0.0 && t < 1.0 {
            ts[n] = t;
            n += 1;
        }
    }
    if n == 3 && ts[1] > ts[2] {
        ts.swap(1, 2);
    }
    ts[n] = 1.0;
    for i in 0..n {
        // (Its end is `b` itself: from a corner very far off the sum would miss it, and the row
        // with it, a streak to the end of the fill.)
        let at = |t: f32| P { x: within(a.x + (b.x - a.x) * t, 0.0, wf), y: if t < 1.0 { a.y + (b.y - a.y) * t } else { b.y } };
        let (p, q) = (at(ts[i]), at(ts[i + 1]));
        // A piece wholly outside collapses to a vertical edge on the boundary.
        let mid = a.x + (b.x - a.x) * (ts[i] + ts[i + 1]) * 0.5;
        if mid < 0.0 {
            seg(acc, touched, w, h, P { x: 0.0, y: p.y }, P { x: 0.0, y: q.y });
        } else if mid > wf {
            seg(acc, touched, w, h, P { x: wf, y: p.y }, P { x: wf, y: q.y });
        } else {
            seg(acc, touched, w, h, p, q);
        }
    }
}

/// Signed-area accumulation of one edge whose x lies within `0..=w`. Rows are `w + 2` wide.
fn seg(acc: &mut [f32], touched: &mut [u8], w: usize, h: usize, p0: P, p1: P) {
    let (stride, tiles) = (w + 2, w / TILE + 1);
    let wf = w as f32;
    let (dir, p0, p1) = if p0.y < p1.y { (1.0, p0, p1) } else { (-1.0, p1, p0) };
    let dxdy = (p1.x - p0.x) / (p1.y - p0.y);
    let mut x = p0.x;
    if p0.y < 0.0 {
        x -= p0.y * dxdy;
    }
    let y_start = p0.y.max(0.0) as usize;
    let y_end = (p1.y.ceil().max(0.0) as usize).min(h);
    for y in y_start..y_end {
        let row = y * stride;
        let dy = ((y + 1) as f32).min(p1.y) - (y as f32).max(p0.y);
        let xnext = x + dxdy * dy;
        let d = dy * dir;
        let x0 = within(x.min(xnext), 0.0, wf);
        let x1 = within(x.max(xnext), x0, wf);
        let x0floor = x0.floor();
        let x0i = x0floor as usize;
        let x1ceil = x1.ceil();
        let x1i = x1ceil as usize;
        // (The tiles it adds to: up to the cell after its last, which a row's sum reads.)
        touched[y * tiles + x0i / TILE..=y * tiles + ((x1i.max(x0i + 1)) / TILE).min(tiles - 1)].fill(1);
        if x1i <= x0i + 1 {
            let xmf = 0.5 * (x0 + x1) - x0floor;
            acc[row + x0i] += d - d * xmf;
            acc[row + x0i + 1] += d * xmf;
        } else {
            let s = 1.0 / (x1 - x0);
            let x0f = x0 - x0floor;
            let a0 = 0.5 * s * (1.0 - x0f) * (1.0 - x0f);
            let x1f = x1 - x1ceil + 1.0;
            let am = 0.5 * s * x1f * x1f;
            acc[row + x0i] += d * a0;
            if x1i == x0i + 2 {
                acc[row + x0i + 1] += d * (1.0 - a0 - am);
            } else {
                let a1 = s * (1.5 - x0f);
                acc[row + x0i + 1] += d * (a1 - a0);
                for xi in x0i + 2..x1i - 1 {
                    acc[row + xi] += d * s;
                }
                let a2 = a1 + (x1i - x0i - 3) as f32 * s;
                acc[row + x1i - 1] += d * (1.0 - a2 - am);
            }
            acc[row + x1i] += d * am;
        }
        x = xnext;
    }
}

/// One box-blur pass of radius `r` along rows (`horizontal`) or columns.
fn blur_pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize, horizontal: bool) {
    let (lines, len, step, line_step) = if horizontal { (h, w, 1, w) } else { (w, h, w, 1) };
    let div = (2 * r + 1) as u32;
    for l in 0..lines {
        let base = l * line_step;
        let mut sum: u32 = (0..=r.min(len - 1)).map(|i| src[base + i * step] as u32).sum();
        for i in 0..len {
            dst[base + i * step] = ((sum + div / 2) / div) as u8;
            if i + r + 1 < len {
                sum += src[base + (i + r + 1) * step] as u32;
            }
            if i >= r {
                sum -= src[base + (i - r) * step] as u32;
            }
        }
    }
}

/// 256-entry premultiplied color ramp for a gradient, in 8.8 fixed point (255 = 0xff00):
/// the fraction is what `fill` dithers with.
fn build_lut(lut: &mut Vec<[u16; 4]>, stops: &[(f32, u32)], opacity: f32, straight: bool) {
    lut.clear();
    for i in 0..256 {
        let t = i as f32 / 255.0;
        let c = match stops {
            [] => [0; 4],
            [only] => premul(only.1, opacity).map(|v| (v as u16) << 8),
            _ => {
                let hi = stops.iter().position(|s| s.0 >= t).unwrap_or(stops.len() - 1).max(1);
                let (a, b) = (stops[hi - 1], stops[hi]);
                let f = if b.0 > a.0 { ((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 1.0 };
                // `straight`: the stops mixed as they are, then premultiplied (Rive's, as a
                // browser's canvas), in f32, so that the fraction `fill` dithers with is kept.
                // Interpolating premultiplied colors avoids dark fringes toward transparent stops.
                // (Its alpha between the two's, whole at each, as premultiplied; and two alike
                // are one flat color, which has nothing to dither.)
                let (pa, pb) = (premul(a.1, opacity).map(f32::from), premul(b.1, opacity).map(f32::from));
                let (pa, pb) = if straight && a.1 != b.1 {
                    let mix = |sh: u32| (a.1 >> sh & 255) as f32 * (1.0 - f) + (b.1 >> sh & 255) as f32 * f;
                    let alpha = pa[3] + (pb[3] - pa[3]) * f;
                    let m = [mix(16) * alpha / 255.0, mix(8) * alpha / 255.0, mix(0) * alpha / 255.0, alpha];
                    (m, m)
                } else {
                    (pa, pb)
                };
                std::array::from_fn(|ch| ((pa[ch] + (pb[ch] - pa[ch]) * f) * 256.0 + 0.5) as u16)
            }
        };
        lut.push(c);
    }
}

/// Nine-slice along one axis: where position `v` in a box `size` long falls in an image
/// `img` pixels long whose first `a` and last `b` pixels keep their size. Ends that are
/// longer than the image or the box are shortened in proportion, so nothing jumps as a
/// box shrinks. Each of the three parts samples within itself (to its outermost pixel
/// centres), so the stretched middle does not pick up the colour of the end beside it.
/// (The GPU compositor's shader, `crates/zuri-import/src/compositor.wgsl`, has its twin: a change to one is a change to both.)
fn stretch(v: f32, (a, b, size): (f32, f32, f32), img: f32) -> f32 {
    let fit = (img / (a + b).max(1e-6)).min(1.0);
    let (a, b) = (a * fit, b * fit);
    // How much of each end the box has room for, and the ends as drawn.
    let k = (size / (a + b).max(1e-6)).min(1.0);
    let (da, db) = (a * k, b * k);
    if v < da {
        (v / k).min(a - 0.5)
    } else if v > size - db {
        (img - (size - v) / k).max(img - b + 0.5)
    } else {
        // max then min, not clamp: a middle under one pixel wide has no room between them.
        (a + (v - da) * (img - a - b) / (size - da - db).max(1e-6)).max(a + 0.5).min(img - b - 0.5)
    }
}

/// Bilinear sample of a premultiplied RGBA8 image, clamped at the edges.
fn sample(px: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4] {
    if w == 0 || h == 0 || px.len() < w * h * 4 {
        return [0; 4];
    }
    let (x, y) = (within(x - 0.5, 0.0, (w - 1) as f32), within(y - 0.5, 0.0, (h - 1) as f32));
    let (xi, yi) = (x as usize, y as usize);
    let (xj, yj) = ((xi + 1).min(w - 1), (yi + 1).min(h - 1));
    let (fx, fy) = (x - xi as f32, y - yi as f32);
    // On a pixel of the image (a 3D model's picture, a bitmap at its own size): that pixel.
    if fx == 0.0 && fy == 0.0 {
        return std::array::from_fn(|ch| px[(yi * w + xi) * 4 + ch]);
    }
    let at = |x: usize, y: usize, ch: usize| px[(y * w + x) * 4 + ch] as f32;
    std::array::from_fn(|ch| {
        let top = at(xi, yi, ch) + (at(xj, yi, ch) - at(xi, yi, ch)) * fx;
        let bot = at(xi, yj, ch) + (at(xj, yj, ch) - at(xi, yj, ch)) * fx;
        (top + (bot - top) * fy + 0.5) as u8
    })
}

/// The W3C non-separable blend modes (hue, saturation, color, luminosity = 12..=15) of
/// straight colors `cs` over `cb`: they mix the hue, saturation and luminosity of the two.
fn blend_hsl(cs: [f32; 3], cb: [f32; 3], mode: u32) -> [f32; 3] {
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let sat = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let set_lum = |c: [f32; 3], l: f32| {
        let c = c.map(|v| v + l - lum(c));
        let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        // Pull out-of-range channels back toward the luminosity, keeping the hue.
        c.map(|v| if lo < 0.0 { l + (v - l) * l / (l - lo) } else { v }).map(|v| if hi > 1.0 { l + (v - l) * (1.0 - l) / (hi - l) } else { v })
    };
    let set_sat = |c: [f32; 3], s: f32| {
        let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        c.map(|v| if hi > lo { (v - lo) * s / (hi - lo) } else { 0.0 })
    };
    match mode {
        12 => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        13 => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        14 => set_lum(cs, lum(cb)),
        _ => set_lum(cb, lum(cs)),
    }
}

/// W3C blend modes on premultiplied pixels. `mode` > 0 indexes `blendMode`. (The GPU
/// compositor's shader, `crates/zuri-import/src/compositor.wgsl`, blends as this and
/// `blend_hsl` do: a change here is a change there.)
fn blend_px(d: &mut [u8], s: [u32; 4], mode: u32) {
    let (sa, da) = (s[3] as f32 / 255.0, d[3] as f32 / 255.0);
    let straight = |p: u8, a: f32| if a > 0.0 { (p as f32 / 255.0 / a).min(1.0) } else { 0.0 };
    let hsl = (12..=15).contains(&mode).then(|| blend_hsl([0, 1, 2].map(|ch| straight(s[ch] as u8, sa)), [0, 1, 2].map(|ch| straight(d[ch], da)), mode));
    for ch in 0..3 {
        let (cs_p, cb_p) = (s[ch] as f32 / 255.0, d[ch] as f32 / 255.0);
        let (cs, cb) = (straight(s[ch] as u8, sa), straight(d[ch], da));
        let hard_light = |cb: f32, cs: f32| if cs <= 0.5 { cb * 2.0 * cs } else { cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0) };
        let b = match mode {
            1 => cb * cs,
            2 => cb + cs - cb * cs,
            3 => hard_light(cs, cb),
            4 => cb.min(cs),
            5 => cb.max(cs),
            6 => {
                if cb == 0.0 {
                    0.0
                } else if cs >= 1.0 {
                    1.0
                } else {
                    (cb / (1.0 - cs)).min(1.0)
                }
            }
            7 => {
                if cb >= 1.0 {
                    1.0
                } else if cs <= 0.0 {
                    0.0
                } else {
                    1.0 - ((1.0 - cb) / cs).min(1.0)
                }
            }
            8 => hard_light(cb, cs),
            9 => {
                if cs <= 0.5 {
                    cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
                } else {
                    let g = if cb <= 0.25 { ((16.0 * cb - 12.0) * cb + 4.0) * cb } else { cb.sqrt() };
                    cb + (2.0 * cs - 1.0) * (g - cb)
                }
            }
            10 => (cb - cs).abs(),
            11 => cb + cs - 2.0 * cb * cs,
            _ => hsl.map_or(cs, |c| c[ch]),
        };
        let out = (1.0 - da) * cs_p + (1.0 - sa) * cb_p + sa * da * b;
        d[ch] = (out.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    }
    d[3] = ((sa + da - sa * da).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
}

/// Fill the whole surface with a straight 0xAARRGGBB color.
pub fn clear(px: &mut [u8], argb: u32) {
    px.as_chunks_mut::<4>().0.fill(premul(argb, 1.0));
}

/// Convert straight-alpha RGBA8 to premultiplied in place (what hosts hand in).
pub fn premultiply(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

/// Convert premultiplied RGBA8 to straight alpha in place (what Canvas `ImageData`,
/// PNG and most engine texture formats expect).
pub fn unpremultiply(px: &mut [u8]) {
    for p in px.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::pt;

    // A pixel covered wholly by an opaque color, over, is copied (`fill`): the same bytes as
    // the blend, which this keeps true.
    #[test]
    fn a_whole_opaque_pixel_is_what_the_blend_gives() {
        assert!((0..=255u32).all(|c| div255(c * 255) == c));
        let mut r = Raster::default();
        r.begin(4, 4);
        let mut px = [40u8, 80, 120, 255].repeat(16);
        r.fill(&mut px, &square(0.0, 0.0, 4.0, 4.0), 0, &Paint::Solid(0xff336699), 1.0, 0, 0.0, None);
        assert!(px.chunks(4).all(|p| p == [0x33, 0x66, 0x99, 255]));
        // (Another blend is blended, opaque or not.)
        let mut px = [40u8, 80, 120, 255].repeat(16);
        r.fill(&mut px, &square(0.0, 0.0, 4.0, 4.0), 0, &Paint::Solid(0xff336699), 1.0, 1, 0.0, None);
        let mut want = [40u8, 80, 120, 255];
        blend_px(&mut want, [0x33, 0x66, 0x99, 255], 1);
        assert!(want != [0x33, 0x66, 0x99, 255] && px.chunks(4).all(|p| p == want));
    }

    // Tiles no edge crosses are filled with what the sum is there: a box from 0.5 to 15 (its
    // right side on the last cell of a box 15 wide, and the cell after it past the tiles) is
    // half there in its first column, whole across the rest, and the same in a color that
    // is not opaque, blended pixel by pixel; and one 40 wide, past two tiles, whole between.
    #[test]
    fn tiles_no_edge_crosses_are_what_the_sum_is() {
        let mut r = Raster::default();
        r.begin(48, 2);
        for (right, color) in [(15.0, 0xffffffffu32), (15.0, 0x80ffffff), (40.0, 0xffffffff)] {
            let mut px = vec![0u8; 48 * 2 * 4];
            r.fill(&mut px, &square(0.5, 0.0, right, 2.0), 0, &Paint::Solid(color), 1.0, 0, 0.0, None);
            let a = |x: usize| px[x * 4 + 3];
            let full = (color >> 24) as u8;
            assert_eq!((a(0), a(1), a(right as usize - 1), a(right as usize)), (full.div_ceil(2), full, full, 0), "{right} {color:x}");
            assert!((1..right as usize).all(|x| a(x) == full && px[(48 + x) * 4 + 3] == full));
        }
    }

    // A clip's mask is of its box; one within another reads the outer's where they meet: a
    // fill over both is as much as both cover each pixel (here two triangles, cut across
    // each other), and the masks hold their boxes, not the surface.
    #[test]
    fn clips_hold_their_boxes_and_meet() {
        let (w, h) = (40usize, 30usize);
        let tri = |x0: f32, y0: f32, x1: f32, y1: f32| vec![Contour { pts: vec![pt(x0, y0), pt(x1, y0), pt(x0, y1)], closed: true }];
        let (outer, inner, box_) = (tri(0.0, 0.0, 40.0, 60.0), tri(10.0, 8.0, 35.0, 27.0), square(15.0, 8.0, 38.0, 25.0));
        // (What each covers alone: a fill of it.)
        let alone = |cs: &[Contour]| {
            let mut r = Raster::default();
            r.begin(w as u32, h as u32);
            let mut px = vec![0u8; w * h * 4];
            r.fill(&mut px, cs, 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
            px
        };
        let (a, b, inside) = (alone(&outer), alone(&inner), alone(&box_));
        let mut r = Raster::default();
        r.begin(w as u32, h as u32);
        let mut px = vec![0u8; w * h * 4];
        r.push_clip(&outer, 0, false);
        r.push_clip(&inner, 0, false);
        assert_eq!(r.clips.iter().map(|clip| clip.0.px.len()).collect::<Vec<_>>(), [40 * 30, 25 * 19]);
        r.fill(&mut px, &box_, 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        for i in (0..w * h).filter(|i| inside[i * 4 + 3] == 255) {
            let want = div255(a[i * 4 + 3] as u32 * b[i * 4 + 3] as u32) as u8;
            assert!(px[i * 4 + 3].abs_diff(want) <= 1, "pixel {i}: {} for {want}", px[i * 4 + 3]);
        }
    }

    // A scissor set while a clip lasts stays within the clip's box (its mask holds no more).
    #[test]
    fn a_scissor_stays_within_the_clip() {
        let mut r = Raster::default();
        r.begin(8, 8);
        let mut px = vec![0u8; 8 * 8 * 4];
        r.push_clip(&square(0.0, 0.0, 4.0, 8.0), 0, false);
        r.set_scissor([0, 0, 8, 8]);
        assert_eq!(r.scissor(), [0, 0, 4, 8]);
        r.fill(&mut px, &square(0.0, 0.0, 8.0, 8.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert!((0..64).all(|i| px[i * 4 + 3] == if i % 8 < 4 { 255 } else { 0 }));
    }

    // A fill is covered a band of rows at a time: at every pixel, across the bands' edges,
    // it covers as the whole box covered at once does.
    #[test]
    fn a_fill_in_bands_covers_as_one_box_does() {
        let (w, h) = (37usize, 3 * BAND + 11);
        let tri = vec![Contour { pts: vec![pt(1.3, 0.4), pt(35.7, h as f32 * 0.6), pt(4.2, h as f32 - 0.7)], closed: true }];
        let mut r = Raster::default();
        r.begin(w as u32, h as u32);
        let mut px = vec![0u8; w * h * 4];
        // (A clip over it all first: it is covered in bands too.)
        r.push_clip(&square(0.0, 0.0, w as f32, h as f32), 0, false);
        r.fill(&mut px, &tri, 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        let held = r.acc.capacity() * 4 + r.mask.capacity();
        assert!(held <= (w + 2) * BAND * 5, "{held} bytes held for {} pixels", w * h);
        r.pop_clip();
        r.coverage(&tri, 0.0, 0.0, w, h, 0);
        assert!((0..w * h).all(|i| px[i * 4 + 3].abs_diff(r.mask[i]) <= 1));
    }

    fn square(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Contour> {
        vec![Contour { pts: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)], closed: true }]
    }
    fn surface(w: u32, h: u32) -> (Raster, Vec<u8>) {
        let mut r = Raster::default();
        r.begin(w, h);
        (r, vec![0; (w * h * 4) as usize])
    }
    fn alpha(px: &[u8], w: u32, x: u32, y: u32) -> u8 {
        px[((y * w + x) * 4 + 3) as usize]
    }

    #[test]
    fn coverage_is_exact_area() {
        let (mut r, mut px) = surface(8, 8);
        // Covers pixel (2,2) fully, half of column 3, a quarter of row 4.
        r.fill(&mut px, &square(2.0, 2.0, 3.5, 4.25), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!(alpha(&px, 8, 2, 2), 255);
        assert_eq!(alpha(&px, 8, 3, 2), 128);
        assert_eq!(alpha(&px, 8, 2, 4), 64);
        assert_eq!(alpha(&px, 8, 3, 4), 32);
        assert_eq!(alpha(&px, 8, 4, 2), 0);
        assert_eq!(alpha(&px, 8, 1, 2), 0);
    }

    #[test]
    fn shapes_crossing_the_surface_edges_are_clipped_not_dropped() {
        let (mut r, mut px) = surface(4, 4);
        r.fill(&mut px, &square(-100.0, -100.0, 100.0, 100.0), 0, &Paint::Solid(0xff0000ff), 1.0, 0, 0.0, None);
        assert!(px.chunks(4).all(|p| p == [0, 0, 255, 255]));
        let (mut r, mut px) = surface(4, 4);
        r.fill(&mut px, &square(-10.0, 1.0, 2.0, 3.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!((alpha(&px, 4, 0, 1), alpha(&px, 4, 1, 2), alpha(&px, 4, 2, 1), alpha(&px, 4, 0, 0)), (255, 255, 0, 0));
        let (mut r, mut px) = surface(4, 4);
        r.fill(&mut px, &square(2.0, -50.0, 90.0, 50.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!((alpha(&px, 4, 1, 0), alpha(&px, 4, 2, 0), alpha(&px, 4, 3, 3)), (0, 255, 255));
    }

    #[test]
    fn fill_rules_differ_on_nested_same_direction_squares() {
        let mut cs = square(0.0, 0.0, 8.0, 8.0);
        cs.extend(square(2.0, 2.0, 6.0, 6.0));
        let (mut r, mut px) = surface(8, 8);
        r.fill(&mut px, &cs, 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!(alpha(&px, 8, 4, 4), 255);
        let (mut r, mut px) = surface(8, 8);
        r.fill(&mut px, &cs, 1, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!((alpha(&px, 8, 4, 4), alpha(&px, 8, 1, 1)), (0, 255));
    }

    #[test]
    fn source_over_and_opacity() {
        let (mut r, mut px) = surface(2, 1);
        clear(&mut px, 0xff000000);
        r.fill(&mut px, &square(0.0, 0.0, 1.0, 1.0), 0, &Paint::Solid(0xffffffff), 0.5, 0, 0.0, None);
        assert_eq!(&px[..4], [128, 128, 128, 255]);
        assert_eq!(&px[4..], [0, 0, 0, 255]);
    }

    #[test]
    fn gradient_clip_scissor_blend_feather() {
        let stops = [(0.0, 0xff000000), (1.0, 0xffffffff)];
        let grad = Paint::Gradient { stops: &stops, inv: Mat::IDENTITY, p0: pt(0.0, 0.0), p1: pt(16.0, 0.0), radius: None, straight: false };
        let (mut r, mut px) = surface(16, 4);
        r.fill(&mut px, &square(0.0, 0.0, 16.0, 4.0), 0, &grad, 1.0, 0, 0.0, None);
        assert!(px[0] < 16 && px[15 * 4] > 239 && (px[8 * 4] as i32 - 136).abs() < 6);

        let (mut r, mut px) = surface(8, 8);
        r.push_clip(&square(0.0, 0.0, 4.0, 8.0), 0, false);
        r.fill(&mut px, &square(0.0, 0.0, 8.0, 8.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!((alpha(&px, 8, 3, 3), alpha(&px, 8, 4, 3)), (255, 0));
        // A clip narrows what is drawn to its own box, for as long as it lasts.
        assert_eq!(r.scissor(), [0, 0, 4, 8]);
        r.pop_clip();
        assert_eq!(r.scissor(), [0, 0, 8, 8]);
        r.set_scissor([0, 0, 8, 2]);
        r.fill(&mut px, &square(0.0, 0.0, 8.0, 8.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 0.0, None);
        assert_eq!((alpha(&px, 8, 6, 1), alpha(&px, 8, 6, 2)), (255, 0));

        // multiply: white backdrop x mid grey = mid grey
        let (mut r, mut px) = surface(1, 1);
        clear(&mut px, 0xffffffff);
        r.fill(&mut px, &square(0.0, 0.0, 1.0, 1.0), 0, &Paint::Solid(0xff808080), 1.0, 1, 0.0, None);
        assert_eq!(&px[..], [128, 128, 128, 255]);

        // The non-separable modes, against values worked by hand from the W3C formulas.
        let over = |backdrop: u32, source: u32, mode: u32| {
            let (mut r, mut px) = surface(1, 1);
            clear(&mut px, backdrop);
            r.fill(&mut px, &square(0.0, 0.0, 1.0, 1.0), 0, &Paint::Solid(source), 1.0, mode, 0.0, None);
            px
        };
        assert_eq!(over(0xff336699, 0xffff0000, 12), [164, 62, 62, 255], "hue of red, saturation and luminosity of the backdrop");
        assert_eq!(over(0xff336699, 0xff808080, 13), [92, 92, 92, 255], "saturation of grey: none");
        assert_eq!(over(0xff808080, 0xffff0000, 14), [255, 74, 74, 255], "color of red at the backdrop's luminosity");
        assert_eq!(over(0xffff0000, 0xff808080, 15), [255, 74, 74, 255], "luminosity of mid grey on red");

        // An inner feather stays inside the outline: strongest at the edge, gone in the
        // middle; moved right, it leans on the left edge.
        let (mut r, mut px) = surface(32, 32);
        r.fill(&mut px, &square(8.0, 8.0, 24.0, 24.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 4.0, Some(pt(0.0, 0.0)));
        let (outside, edge, centre) = (alpha(&px, 32, 7, 16), alpha(&px, 32, 8, 16), alpha(&px, 32, 16, 16));
        assert!(outside == 0 && edge > 90 && centre < 4, "{outside} {edge} {centre}");
        let (mut r, mut px) = surface(32, 32);
        r.fill(&mut px, &square(8.0, 8.0, 24.0, 24.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 4.0, Some(pt(3.0, 0.0)));
        assert!(alpha(&px, 32, 8, 16) > 200 && alpha(&px, 32, 23, 16) < 40, "{} {}", alpha(&px, 32, 8, 16), alpha(&px, 32, 23, 16));

        // feather spreads coverage beyond the hard edge and softens the inside
        let (mut r, mut px) = surface(32, 32);
        r.fill(&mut px, &square(8.0, 8.0, 24.0, 24.0), 0, &Paint::Solid(0xffffffff), 1.0, 0, 6.0, None);
        let (outside, edge, centre) = (alpha(&px, 32, 5, 16), alpha(&px, 32, 8, 16), alpha(&px, 32, 16, 16));
        assert!(outside > 0 && outside < edge && edge < centre, "{outside} {edge} {centre}");
    }

    #[test]
    fn slow_gradients_are_dithered_not_banded() {
        // Four grey levels over 256 pixels: undithered, that is four flat 64-pixel bands.
        let stops = [(0.0, 0xff101010), (1.0, 0xff141414)];
        let mean = |px: &[u8], xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
            let n = (xs.len() * ys.len()) as f32;
            ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| px[(y * 256 + x) * 4] as f32).sum::<f32>() / n
        };
        for vertical in [false, true] {
            let p1 = if vertical { pt(0.0, 256.0) } else { pt(256.0, 0.0) };
            let grad = Paint::Gradient { stops: &stops, inv: Mat::IDENTITY, p0: pt(0.0, 0.0), p1, radius: None, straight: false };
            let (mut r, mut px) = surface(256, 256);
            r.fill(&mut px, &square(0.0, 0.0, 256.0, 256.0), 0, &grad, 1.0, 0, 0.0, None);
            assert!(px.chunks(4).all(|p| p[3] == 255 && p[0] == p[1] && p[1] == p[2]));
            for i in 0..256 {
                // Every line across the ramp averages to the ramp's value there: no line stands
                // out from its neighbours, which is what a band edge or a dither pattern would do.
                let got = if vertical { mean(&px, 0..256, i..i + 1) } else { mean(&px, i..i + 1, 0..256) };
                let ideal = 16.0 + 4.0 * (i as f32 + 0.5) / 256.0;
                assert!((got - ideal).abs() < 0.04, "vertical {vertical}, line {i}: {got} vs {ideal}");
            }
            // And along the ramp, small patches do too.
            for i in 0..16 {
                let got = if vertical { mean(&px, 100..108, i * 16..i * 16 + 16) } else { mean(&px, i * 16..i * 16 + 16, 100..108) };
                let ideal = 16.0 + 4.0 * (i as f32 * 16.0 + 8.0) / 256.0;
                assert!((got - ideal).abs() < 0.1, "vertical {vertical}, patch {i}: {got} vs {ideal}");
            }
        }
        // A flat color has nothing to dither: premultiplied, mixed as it is, and two opaque
        // stops at half the opacity.
        let grad = |stops, straight| Paint::Gradient { stops, inv: Mat::IDENTITY, p0: pt(0.0, 0.0), p1: pt(8.0, 0.0), radius: None, straight };
        let (half, whole) = ([(0.0, 0x80336699), (1.0, 0x80336699)], [(0.0, 0xff336699), (1.0, 0xff336699)]);
        for (paint, opacity) in [(grad(&half, false), 1.0), (grad(&half, true), 1.0), (grad(&whole, true), 0.5)] {
            let (mut r, mut px) = surface(8, 8);
            r.fill(&mut px, &square(0.0, 0.0, 8.0, 8.0), 0, &paint, opacity, 0, 0.0, None);
            assert!(px.chunks(4).all(|p| p == &px[..4]));
        }
    }

    #[test]
    fn a_straight_gradient_goes_toward_a_transparent_stops_color() {
        // From a transparent white to black: halfway, premultiplied, a half-clear black;
        // straight (Rive's), a half-clear gray, premultiplied as (64, 64, 64, 128).
        let (mut lut, stops) = (Vec::new(), [(0.0, 0x00ff_ffff), (1.0, 0xff00_0000)]);
        let half = |lut: &[[u16; 4]]| lut[128].map(|v| (v + 128) >> 8);
        build_lut(&mut lut, &stops, 1.0, false);
        assert_eq!(half(&lut), [0, 0, 0, 128]);
        build_lut(&mut lut, &stops, 1.0, true);
        assert_eq!(half(&lut), [64, 64, 64, 128]);
        // (Its fraction kept, for `fill` to dither with: 63.75.)
        assert_eq!(lut[128][0], 16320);
    }

    #[test]
    fn unpremultiply_restores_straight_color() {
        let mut px = [64, 0, 0, 128];
        unpremultiply(&mut px);
        assert_eq!(px, [128, 0, 0, 128]);
    }
}
