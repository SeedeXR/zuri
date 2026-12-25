//! Scene traversal: turns an instance into raster calls.
//!
// Draws through a `Renderer` (the five calls it makes of one), monomorphized: the CPU
// `raster::Cpu` is the one there is.

use crate::file::{Artboard, Image};
use crate::geom::{self, bounds, pt, Cap, Contour, Join, Mat};
use crate::instance::{Instance, ModelRequest, ShaderRequest};
use crate::model;
use crate::raster::{Paint, Renderer};
use crate::schema::{self, p, t};
use std::sync::Arc;

/// Flattening tolerance in device pixels.
const TOLERANCE: f32 = 0.2;

enum Source {
    Solid(u32),
    Gradient { stops: Vec<(f32, u32)>, inv: Mat, p0: geom::P, p1: geom::P, radius: Option<f32>, straight: bool },
    Image { img: Arc<Image>, inv: Mat, shader: Option<(u32, u32)> },
}

impl Source {
    fn paint(&self) -> Paint<'_> {
        match self {
            Source::Solid(c) => Paint::Solid(*c),
            Source::Gradient { stops, inv, p0, p1, radius, straight } => {
                Paint::Gradient { stops, inv: *inv, p0: *p0, p1: *p1, radius: *radius, straight: *straight }
            }
            Source::Image { img, inv, shader } => Paint::Image { px: &img.px, w: img.w, h: img.h, inv: *inv, slice: None, shader: *shader },
        }
    }
}

/// Maps a `w` x `h` box centered on the origin onto an `iw` x `ih` pixel grid.
fn box_to_pixels(w: f32, h: f32, iw: f32, ih: f32) -> Mat {
    let (sx, sy) = (iw / w, ih / h);
    Mat { a: sx, b: 0.0, c: 0.0, d: sy, tx: w * 0.5 * sx, ty: h * 0.5 * sy }
}

/// How deep Clips by drawing go inside one another's sources, and how many are drawn inside
/// one's in all: each is a drawing of its own, and a small file could ask for them without end
/// (two in each source are twice as many a level). Those past it clip nothing.
#[cfg(feature = "masks")]
const MASK_LEVELS: u32 = 8;
#[cfg(feature = "masks")]
const MASKS: u32 = 256;

impl Instance {
    pub(crate) fn draw(&mut self, r: &mut impl Renderer, view: Mat, opacity: f32) {
        self.view = view;
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];

        let saved = r.scissor();
        let mut clipped = false;
        if self.u(0, p::CLIP) != 0 {
            let (a, b) = (view.apply(pt(0.0, 0.0)), view.apply(pt(self.width(), self.height())));
            if view.b.abs() < 1e-6 && view.c.abs() < 1e-6 {
                // Axis-aligned: a pixel-snapped scissor is exact enough and much cheaper than a mask.
                let rect = [a.x.min(b.x).round() as i32, a.y.min(b.y).round() as i32, a.x.max(b.x).round() as i32, a.y.max(b.y).round() as i32];
                r.set_scissor([rect[0].max(saved[0]), rect[1].max(saved[1]), rect[2].min(saved[2]), rect[3].min(saved[3])]);
            } else {
                let mut cs = self.contours(0, TOLERANCE);
                geom::transform_contours(&mut cs, &view);
                r.push_clip(&cs, 0, false);
                clipped = true;
            }
        }
        // What has nowhere to show is not outlined and not drawn: a copy of a list that
        // is out of its box, or out of the Layout that scrolls it.
        let s = r.scissor();
        if s[0] < s[2] && s[1] < s[3] {
            for n in 0..self.geo.len() as u32 {
                let ty = self.def().nodes[n as usize].ty;
                if self.geo[n as usize].is_some() {
                    continue;
                }
                if ty == t::TEXT_NODE && cfg!(feature = "text") {
                    self.lay_text(n);
                } else if ty == t::TEXT_INPUT {
                    #[cfg(feature = "text")]
                    self.lay_input(n);
                } else if schema::is_geometry(ty) || matches!(ty, t::TEXT_NODE | t::RUN) {
                    self.geo[n as usize] = Some(self.geometry(n));
                }
            }
            self.draw_list(ab, r, &view, opacity);
        }
        if clipped {
            r.pop_clip();
        }
        r.set_scissor(saved);
    }

    /// What is painted, in its order (draw rules applied), and how opaque each is under
    /// `opacity`: every node, groups too, each before what it holds (unless a rule moves
    /// that), and with 0 where it is faded away or not what a `solo` shows. `veil` walks it
    /// backwards for what is over what: keep it whole.
    pub(crate) fn painted(&self, ab: &Artboard, opacity: f32) -> (Vec<u32>, Vec<f32>) {
        // (Loops rather than iterator chains here: each chain is code of its own in the wasm.)
        let (mut list, mut alpha, mut todo) = (Vec::new(), vec![0.0f32; ab.nodes.len()], vec![(0u32, opacity)]);
        while let Some((n, under)) = todo.pop() {
            let a = if schema::is_drawable(ab.nodes[n as usize].ty) { under * self.f(n, p::OPACITY).clamp(0.0, 1.0) } else { under };
            alpha[n as usize] = a;
            list.push(n);
            // (A `solo` shows one, or none past the last: the others are listed, faded away.)
            let (node, solo) = (&ab.nodes[n as usize], self.u(n, p::SOLO) as usize);
            let shown = if node.ty == t::NODE && solo > 0 { Some(node.draws.get(solo - 1).copied()) } else { None };
            for &c in self.children_drawn(ab, n, true).iter().rev() {
                todo.push((c, if shown.is_none_or(|shown| shown == Some(c)) { a } else { 0.0 }));
            }
        }
        // (The one that is on of each holder's: its `drawAt` counts them.)
        let (mut rules, mut nth) = (Vec::new(), 0);
        for (k, &(owner, target, over)) in ab.rules.iter().enumerate() {
            nth = if k > 0 && ab.rules[k - 1].0 == owner { nth + 1 } else { 1 };
            if self.u(owner, p::DRAW_AT) == nth && target != crate::file::NONE && ab.ruled[target as usize] != owner {
                rules.push((owner, target, over));
            }
        }
        // (Whose rule is still to come.)
        let mut waits = vec![false; ab.nodes.len()];
        for rule in &rules {
            waits[rule.0 as usize] = true;
        }
        while !rules.is_empty() {
            let mut next = 0;
            for (k, rule) in rules.iter().enumerate() {
                if waits.get(ab.ruled[rule.1 as usize] as usize) != Some(&true) {
                    next = k;
                    break;
                }
            }
            let (owner, target, over) = rules.remove(next);
            waits[owner as usize] = false;
            let (mut moved, mut rest) = (Vec::new(), Vec::new());
            for &n in &list {
                if ab.ruled[n as usize] == owner { &mut moved } else { &mut rest }.push(n);
            }
            let mut at = if over { rest.len() } else { 0 };
            for (k, &n) in rest.iter().enumerate() {
                if crate::instance::within_node(ab, n, target) {
                    at = if over { k + 1 } else { k };
                    if !over {
                        break;
                    }
                }
            }
            list = rest[..at].to_vec();
            list.extend_from_slice(&moved);
            list.extend_from_slice(&rest[at..]);
        }
        (list, alpha)
    }

    /// An artboard is drawn from a list, as Rive's is: all that is in it in drawing order
    /// (how opaque each is where it stands: 0 where it is faded away, or not what a `solo`
    /// shows), with what each draw rule that is on moves taken out and put back just over
    /// (or under) its target and all that is in that. A rule whose target another moves goes
    /// after that one, to follow its target there; one whose target is in what it moves is
    /// not kept. Each thing is drawn under the clips of all it is in, which are kept from
    /// one thing to the next as far as they share them (a list costs about 2 % over a walk
    /// of the tree, measured 2026-12-03, and one way of drawing is 400 bytes less wasm).
    // ponytail: rules over (or under) one target go in the document's order (Rive's sorts
    // them by what holds whose targets); follow Rive's if a file shows the difference.
    fn draw_list(&mut self, ab: &Artboard, r: &mut impl Renderer, view: &Mat, opacity: f32) {
        let (list, alpha) = self.painted(ab, opacity);
        // The clips that last, by what pushed them, each with how many: its Clips, and, after
        // it is painted, a Layout's scroll clip for what is in it.
        let (mut held, mut chain): (Vec<(u32, u32)>, Vec<u32>) = (Vec::new(), Vec::new());
        for n in list {
            if alpha[n as usize] <= 0.0 {
                continue;
            }
            chain.clear();
            let mut a = n;
            while a != crate::file::NONE {
                chain.insert(0, a);
                a = ab.nodes[a as usize].parent;
            }
            // (What is kept of the last's is of what this is in: its own, where it is drawn
            // after what is in it, as a rule may have it, is pushed again, its paint before
            // its scroll clip.)
            let mut keep = 0;
            while keep + 1 < chain.len() && keep < held.len() && held[keep].0 == chain[keep] {
                keep += 1;
            }
            while held.len() > keep {
                for _ in 0..held.pop().map_or(0, |h| h.1) {
                    r.pop_clip();
                }
            }
            for &a in &chain[keep..] {
                let (mut clips, m) = (self.clip_to(ab, a, view, r), view.mul(&self.world[a as usize]));
                if a == n {
                    clips += self.paint_self(ab, n, r, &m, alpha[n as usize]);
                }
                held.push((a, clips + self.scroll_clip(ab, a, &m, r)));
            }
        }
        for h in held {
            for _ in 0..h.1 {
                r.pop_clip();
            }
        }
    }

    /// Pushes the Clips of `n`, which clip it and all that is in it; how many.
    fn clip_to(&mut self, ab: &Artboard, n: u32, view: &Mat, r: &mut impl Renderer) -> u32 {
        let mut clips = 0;
        for &c in &ab.nodes[n as usize].children {
            // (One whose `clip` is off clips nothing.)
            if ab.nodes[c as usize].ty == t::CLIP_NODE && self.u(c, p::CLIP) != 0 {
                // (By what its source draws, its alpha or its brightness: drawn offscreen.)
                // (One met again inside its own drawing clips nothing there, nor one past the
                // most there may be inside another's.)
                #[cfg(feature = "masks")]
                if let Some(src) = self.node_ref(c, p::SOURCE).filter(|_| self.u(c, p::BY) != 0) {
                    let room = self.masks.0 == 0 || self.masks.0 < MASK_LEVELS && self.masks.1 < MASKS;
                    if room && !self.masking.contains(&src) {
                        let cover = self.drawn(ab, src, view, r.scissor(), self.u(c, p::BY) == 2);
                        r.push_mask(&cover, self.u(c, p::INVERT) != 0);
                        clips += 1;
                    }
                    continue;
                }
                if let Some(src) = self.node_ref(c, p::SOURCE) {
                    let mut cs = Vec::new();
                    let rule = self.rule(c, &view.mul(&self.world[src as usize]));
                    for o in self.outlined(src) {
                        let om = view.mul(&self.world[o as usize]);
                        let mut outline = self.contours(o, TOLERANCE / om.max_scale().max(1e-6));
                        geom::transform_contours(&mut outline, &om);
                        // Each Shape of a group wound the same way round (its holes still
                        // holes): two that meet edge to edge, wound opposite ways, would leave
                        // the edge half covered, a seam (character-selection's left card).
                        // Not under `clockwise`, where the way round says what is inside.
                        // ponytail: where two of a group overlap, wound opposite ways, Rive's
                        // nonzero leaves a hole there and this does not.
                        if rule < 2 && outline.iter().map(|c| geom::area(&c.pts)).sum::<f32>() < 0.0 {
                            outline.iter_mut().for_each(|c| c.pts.reverse());
                        }
                        cs.extend(outline);
                    }
                    // ponytail: the rule's way round is the source's, mirrored or not; each
                    // outline's own, if a group mirrors one of its Shapes and not the rest.
                    r.push_clip(&cs, rule, self.u(c, p::INVERT) != 0);
                    clips += 1;
                }
            }
        }

        clips
    }

    /// How much `src` and all in it draw at each pixel of the box `s` (device pixels, from
    /// `view`), a byte each, row by row: its alpha, or with `bright` its brightness (Rec. 709)
    /// times that. Drawn offscreen as itself, its own opacity taken as 1.
    // ponytail: in the order of the tree, with no draw rules; `painted`'s order if a mask's
    // source has them.
    #[cfg(feature = "masks")]
    pub(crate) fn drawn(&mut self, ab: &Artboard, src: u32, view: &Mat, s: [i32; 4], bright: bool) -> Vec<u8> {
        let (w, h) = ((s[2] - s[0]).max(0) as u32, (s[3] - s[1]).max(0) as u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut raster = crate::raster::Raster::default();
        if let Some(mut cpu) = crate::raster::Cpu::new(&mut raster, &mut px, w, h) {
            let moved = Mat { tx: view.tx - s[0] as f32, ty: view.ty - s[1] as f32, ..*view };
            // (A Clip by `src` met inside it clips nothing there: `masking`.)
            self.masking.push(src);
            self.masks = (self.masks.0 + 1, if self.masks.0 == 0 { 0 } else { self.masks.1 + 1 });
            self.draw_under(ab, src, &mut cpu, &moved, 1.0);
            self.masks.0 -= 1;
            self.masking.pop();
        }
        // (Premultiplied: the channels are already times the alpha.)
        let luma = |p: &[u8]| (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])).round() as u8;
        px.chunks(4).map(|p| if bright { luma(p) } else { p[3] }).collect()
    }

    /// Draws `n` and all in it, at `alpha`, each under its Clips.
    #[cfg(feature = "masks")]
    fn draw_under(&mut self, ab: &Artboard, n: u32, r: &mut impl Renderer, view: &Mat, alpha: f32) {
        let m = view.mul(&self.world[n as usize]);
        let mut clips = self.clip_to(ab, n, view, r);
        clips += self.paint_self(ab, n, r, &m, alpha);
        clips += self.scroll_clip(ab, n, &m, r);
        for &c in self.drawn_children(ab, n).iter() {
            let a = if schema::is_drawable(ab.nodes[c as usize].ty) { alpha * self.f(c, p::OPACITY).clamp(0.0, 1.0) } else { alpha };
            if a > 0.0 {
                self.draw_under(ab, c, r, view, a);
            }
        }
        for _ in 0..clips {
            r.pop_clip();
        }
    }

    /// A Layout that scrolls shows its children inside its box only: pushes that clip (1),
    /// or none (0).
    // ponytail: a mask for each (the clip narrows the scissor to the box, and a nested
    // artboard out of it is passed over, but a shape in it is outlined before its fill
    // gives up); a box that is upright with square corners needs no mask at all, as
    // the artboard has none.
    fn scroll_clip(&mut self, ab: &Artboard, n: u32, m: &Mat, r: &mut impl Renderer) -> u32 {
        if ab.nodes[n as usize].ty != t::LAYOUT || self.u(n, p::SCROLL) == 0 {
            return 0;
        }
        let mut cs = self.contours(n, TOLERANCE / m.max_scale().max(1e-6));
        geom::transform_contours(&mut cs, m);
        r.push_clip(&cs, 0, false);
        1
    }

    /// Paints `n` itself (not what is in it), placed by `m`; how many clips it leaves for
    /// what is in it to be drawn under.
    fn paint_self(&mut self, ab: &Artboard, n: u32, r: &mut impl Renderer, m: &Mat, opacity: f32) -> u32 {
        let (node, m, mut clips) = (&ab.nodes[n as usize], *m, 0);
        match node.ty {
            t::ARTBOARD | t::SHAPE | t::LAYOUT => self.paint_shape(ab, &[n], n, r, &m, opacity),
            // Without the text feature a Text has no outline: nothing to paint.
            t::TEXT_NODE if cfg!(feature = "text") => {
                // The Text's paints paint the Runs that have none of their own (all of the
                // text, without Runs); then each Run with paints is painted by those, on top.
                let styled = |run: &u32| ab.nodes[*run as usize].children.iter().any(|g| matches!(ab.nodes[*g as usize].ty, t::FILL | t::STROKE));
                let (mut own, mut plain) = (Vec::new(), Vec::new());
                for run in ab.runs(n) {
                    if styled(&run) { &mut own } else { &mut plain }.push(run);
                }
                if own.is_empty() && plain.is_empty() {
                    plain.push(n);
                }
                // `clipped`: what does not fit its box is cut off there (across too, where
                // it has a width). A text on a line that is not straight has no box.
                let ((w, h), far) = (self.box_size(n), 1e6);
                let flat = self.node_ref(n, p::FOLLOW).is_none_or(|shape| ab.nodes[shape as usize].ty != t::SHAPE);
                if self.u(n, p::OVERFLOW) == 2 && h > 0.0 && flat {
                    let (x0, x1) = if w > 0.0 { (0.0, w) } else { (-far, far) };
                    let frame = [pt(x0, 0.0), pt(x1, 0.0), pt(x1, h), pt(x0, h)].map(|corner| m.apply(corner));
                    r.push_clip(&[Contour { pts: frame.to_vec(), closed: true }], 0, false);
                    clips += 1;
                }
                // Letters that a Modifier fades one by one are painted in stretches of one opacity.
                let tints: Vec<_> = self.tints.iter().filter(|(of, ..)| *of == n || ab.nodes[*of as usize].parent == n).cloned().collect();
                if tints.is_empty() {
                    self.paint_shape(ab, &plain, n, r, &m, opacity);
                    for run in &own {
                        self.paint_shape(ab, &[*run], *run, r, &m, opacity);
                    }
                }
                // The same way round: the Text's paints for the stretches of the Runs that
                // have none of their own, then each other Run's for its own. A paint goes
                // over all of its stretches before the next, in the box of all the letters.
                let tol = TOLERANCE / m.max_scale().max(1e-6);
                for by in std::iter::once(n).chain(own.iter().copied()).filter(|_| !tints.is_empty()) {
                    let (mut local, mut pieces) = (Vec::new(), Vec::new());
                    for (_, alpha, outline) in tints.iter().filter(|(of, ..)| by == if own.contains(of) { *of } else { n }) {
                        let from = local.len();
                        geom::flatten(outline, &Mat::IDENTITY, tol, &mut local);
                        // (Not what is faded to nothing, nor a space.)
                        if *alpha > 0.0 && from < local.len() {
                            pieces.push((from, local.len(), opacity * alpha));
                        }
                    }
                    if let (Some(lb), false) = (bounds(&self.contours(by, tol)), local.is_empty()) {
                        self.paint(ab, local, &pieces, lb, by, r, &m);
                    }
                }
            }
            // Its Selection behind its text, its text, then its Caret while it shows.
            #[cfg(feature = "text")]
            t::TEXT_INPUT => {
                let of = |ty: u16| ab.nodes[n as usize].children.iter().copied().filter(move |c| ab.nodes[*c as usize].ty == ty);
                for c in of(t::SELECTION) {
                    self.paint_shape(ab, &[c], c, r, &m, opacity);
                }
                self.paint_shape(ab, &[n], n, r, &m, opacity);
                let shown = self.caret_shown(n);
                for c in of(t::CARET).filter(|_| shown) {
                    self.paint_shape(ab, &[c], c, r, &m, opacity);
                }
            }
            // What its script drew, each path with its paint, in its place.
            #[cfg(scripts)]
            t::SCRIPTED_NODE | t::SCRIPTED_LAYOUT => {
                let tol = TOLERANCE / m.max_scale().max(1e-6);
                for d in self.drawn.get(&n).into_iter().flatten() {
                    let mut cs = Vec::new();
                    geom::flatten(&drawn_path(&d.verbs), &Mat::IDENTITY, tol, &mut cs);
                    let mut outline = if d.stroke {
                        let (cap, join) = pen(u32::from(d.cap), u32::from(d.join));
                        let mut stroked = Vec::new();
                        geom::stroke(&cs, d.thickness.max(0.0), cap, join, tol, &mut stroked);
                        stroked
                    } else {
                        cs
                    };
                    geom::transform_contours(&mut outline, &m);
                    r.fill(&outline, 0, &Source::Solid(d.color).paint(), opacity, 0, 0.0, None);
                }
            }
            t::IMAGE => {
                let img = self.file.images.lock().unwrap_or_else(|e| e.into_inner()).get(&self.u(n, p::ASSET)).cloned();
                let (w, h) = self.box_size(n);
                if let (Some(img), Some(inv), true) = (img, m.invert(), w > 0.0 && h > 0.0) {
                    let mut cs = self.contours(n, TOLERANCE);
                    geom::transform_contours(&mut cs, &m);
                    // Nine-slice: the slices are in pixels of the picture as the document
                    // describes it (the asset's width x height), and one such pixel is one
                    // artboard unit. The paint works in pixels of the bitmap the host
                    // decoded, which may be a different size: scale the box into those.
                    let asset = self.file.objects.get(self.u(n, p::ASSET) as usize);
                    let per = |key: u16, decoded: u32| asset.and_then(|a| a.float(key)).filter(|v| *v > 0.0).map_or(1.0, |v| decoded as f32 / v);
                    let (fx, fy) = (per(p::WIDTH, img.w), per(p::HEIGHT, img.h));
                    let s = [p::SLICE_LEFT, p::SLICE_RIGHT, p::SLICE_TOP, p::SLICE_BOTTOM].map(|key| self.f(n, key).max(0.0));
                    let slice = s.iter().any(|v| *v > 0.0).then_some([(s[0] * fx, s[1] * fx, w * fx), (s[2] * fy, s[3] * fy, h * fy)]);
                    // Without slices the box is simply the whole image.
                    let (bw, bh) = if slice.is_some() { (w * fx, h * fy) } else { (img.w as f32, img.h as f32) };
                    let inv = box_to_pixels(w, h, bw, bh).mul(&inv);
                    r.fill(&cs, 0, &Paint::Image { px: &img.px, w: img.w, h: img.h, inv, slice, shader: None }, opacity, 0, 0.0, None);
                }
            }
            t::MODEL => {
                if let Some(mesh) = self.file.meshes.get(&self.u(n, p::ASSET)) {
                    let rot = [self.f(n, p::ROTATION_X), self.f(n, p::ROTATION_Y), self.f(n, p::ROTATION_Z)];
                    let (w, h) = self.box_size(n);
                    #[cfg(feature = "model3d")]
                    let texture = self.file.images.lock().unwrap_or_else(|e| e.into_inner()).get(&self.u(n, p::TEXTURE)).cloned();
                    // (Posed by its skeleton, at its clip's time.)
                    #[cfg(feature = "model3d")]
                    let posed = model::posed(mesh, self.u(n, p::TAKE) as usize, self.f(n, p::TAKE_TIME));
                    #[cfg(feature = "model3d")]
                    let mesh = posed.as_ref().unwrap_or(mesh);
                    #[cfg(not(feature = "model3d"))]
                    let texture: Option<std::sync::Arc<crate::file::Image>> = None;
                    // (On the GPU, where the host's compositor draws it: its box, an image of no
                    // pixels of twice its size that the host's texture fills, and its triangles;
                    // within the host's GPU's textures, `models_drawn`, its picture too, or on the CPU.)
                    let most = self.models_drawn;
                    let gpu = cfg!(feature = "model3d") && most > 0 && r.records() && texture.as_ref().is_none_or(|t| t.w <= most && t.h <= most);
                    let fits = |at: &model::Projected, corners: &Vec<f32>| at.w * 2 <= most && at.h * 2 <= most && corners.len() / 4 <= 1024 * most as usize;
                    let on_gpu = gpu.then(|| model::project(mesh, rot, self.f(n, p::FOV), w, h, &m, r.scissor())).flatten().map(|at| {
                        let corners = at.corners(mesh);
                        (at, corners)
                    });
                    if let Some((at, corners)) = on_gpu.filter(|(at, corners)| fits(at, corners)) {
                        let key = 0x8000_0000 | self.model_requests.len() as u32;
                        let (x0, y0, x1, y1) = (at.x as f32, at.y as f32, (at.x + at.w as i32) as f32, (at.y + at.h as i32) as f32);
                        let cs = [Contour { pts: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)], closed: true }];
                        let inv = Mat { a: 2.0, d: 2.0, tx: -2.0 * x0, ty: -2.0 * y0, ..Mat::IDENTITY };
                        let painted = texture.is_some() && mesh.uv.len() == mesh.pos.len();
                        let (tw, th) = (at.w * 2, at.h * 2);
                        self.model_requests.push(ModelRequest {
                            key,
                            width: tw,
                            height: th,
                            texture: if painted { self.u(n, p::TEXTURE) } else { crate::file::NONE },
                            corners,
                        });
                        r.fill(&cs, 0, &Paint::Image { px: &[], w: tw, h: th, inv, slice: None, shader: Some((key, 0)) }, opacity, 0, 0.0, None);
                    } else if let Some(out) = model::render(mesh, rot, self.f(n, p::FOV), w, h, &m, r.scissor(), texture.as_deref()) {
                        let (x0, y0, x1, y1) = (out.x as f32, out.y as f32, (out.x + out.w as i32) as f32, (out.y + out.h as i32) as f32);
                        let cs = [Contour { pts: vec![pt(x0, y0), pt(x1, y0), pt(x1, y1), pt(x0, y1)], closed: true }];
                        let inv = Mat { tx: -x0, ty: -y0, ..Mat::IDENTITY };
                        r.fill(&cs, 0, &Paint::Image { px: &out.px, w: out.w, h: out.h, inv, slice: None, shader: None }, opacity, 0, 0.0, None);
                    }
                }
            }
            t::NESTED_ARTBOARD => {
                let mut nested = std::mem::take(&mut self.nested);
                // ponytail: every copy still takes the pointer and is advanced, in sight or not.
                // One that is out of sight asks for no shader texture: its first frame back in
                // sight shows a shader paint's own color.
                for (_, copies) in nested.iter_mut().filter(|(node, _)| *node == n) {
                    let spots: Vec<Mat> = self.spots(n, copies).collect();
                    for (child, at) in copies.iter_mut().zip(spots) {
                        // Shader textures and requests live on the root instance (the one the host
                        // talks to): lend the textures down, collect the requests up.
                        // ponytail: instances of one component share a texture per ShaderPaint (the
                        // first one's size); key by instance path if they must differ.
                        // (Models on the GPU too: the root's requests lent down, so that each key is
                        // the frame's own.)
                        std::mem::swap(&mut child.textures, &mut self.textures);
                        std::mem::swap(&mut child.model_requests, &mut self.model_requests);
                        child.models_drawn = self.models_drawn;
                        #[cfg(feature = "masks")]
                        {
                            child.masks = self.masks;
                        }
                        child.draw(r, m.mul(&at), opacity);
                        #[cfg(feature = "masks")]
                        {
                            self.masks.1 = child.masks.1;
                            child.masks.0 = 0;
                        }
                        std::mem::swap(&mut child.textures, &mut self.textures);
                        std::mem::swap(&mut child.model_requests, &mut self.model_requests);
                        for req in child.requests.drain(..) {
                            if !self.requests.iter().any(|q| q.paint == req.paint) {
                                self.requests.push(req);
                            }
                        }
                    }
                }
                self.nested = nested;
            }
            _ => {}
        }

        clips
    }

    /// Paint the outlines of `outlines`, taken together, with the Fill and Stroke children of `n`, in order.
    fn paint_shape(&mut self, ab: &Artboard, outlines: &[u32], n: u32, r: &mut impl Renderer, m: &Mat, opacity: f32) {
        let tol = TOLERANCE / m.max_scale().max(1e-6);
        let mut local = Vec::new();
        for &o in outlines {
            local.extend(self.contours(o, tol));
        }
        // The box the paints work in is that of `n`: the whole Text for the Text's paints,
        // whichever of its Runs they end up painting.
        let lb = if outlines == [n] { bounds(&local) } else { bounds(&self.contours(n, tol)) };
        let (Some(lb), false) = (lb, local.is_empty()) else { return };
        let all = [(0, local.len(), opacity)];
        self.paint(ab, local, &all, lb, n, r, m);
    }

    /// Paint the outline `local` with the Fill and Stroke children of `n`, in order; `lb`
    /// is the box the paints work in. `pieces` says how strong: (from which of `local`'s
    /// paths, up to which, how opaque), in order: all of it as one, but for a Text whose
    /// letters are faded one by one. Each paint is laid over all of the pieces before the
    /// next, and a Stroke is trimmed along all of them as one.
    /// The fill rule of `c` (a Fill or a Clip) for paths placed by `m`, as the rasteriser
    /// takes it. Clockwise is a path's own way round, as Rive's renderer has it: under a
    /// mirror it is the other way on screen (3).
    fn rule(&self, c: u32, m: &Mat) -> u32 {
        match self.u(c, p::FILL_RULE) {
            2 if m.a * m.d - m.b * m.c < 0.0 => 3,
            rule => rule,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(&mut self, ab: &Artboard, local: Vec<Contour>, pieces: &[(usize, usize, f32)], lb: [f32; 4], n: u32, r: &mut impl Renderer, m: &Mat) {
        let (scale, blend) = (m.max_scale().max(1e-6), self.u(n, p::BLEND_MODE));
        let tol = TOLERANCE / scale;
        for &c in &ab.nodes[n as usize].children {
            let ty = ab.nodes[c as usize].ty;
            if ty != t::FILL && ty != t::STROKE {
                continue;
            }
            let feather = self.f(c, p::FEATHER).max(0.0) * scale;
            let inner = ty == t::FILL && self.u(c, p::FEATHER_INNER) != 0;
            // The feather's offset in pixels: it turns and scales with the shape (or, in the
            // artboard's space, with the artboard alone). An outward feather moves by it,
            // paint and all (a drop shadow). An inner one stays where the shape is, and the
            // offset moves what is taken away from it.
            let (fx, fy) = (self.f(c, p::FEATHER_X), self.f(c, p::FEATHER_Y));
            let o = if self.u(c, p::FEATHER_WORLD) != 0 { self.view } else { *m };
            let by = pt(o.a * fx + o.c * fy, o.b * fx + o.d * fy);
            let moves = !inner && (fx != 0.0 || fy != 0.0);
            let pm = if moves { Mat { tx: m.tx + by.x, ty: m.ty + by.y, ..*m } } else { *m };
            let Some(source) = self.source(ab, c, &pm, lb) else { continue };
            let (start, end, offset) = (self.f(c, p::TRIM_START), self.f(c, p::TRIM_END), self.f(c, p::TRIM_OFFSET));
            // What is left of each path and, for pieces, which path that was.
            let (cut, pieced) = (start != 0.0 || end != 1.0, cfg!(feature = "text") && pieces.len() > 1);
            let (mut trimmed, mut of) = (Vec::new(), Vec::new());
            // `synced` trims each path by itself; otherwise they are one long path.
            let each = if self.u(c, p::TRIM_MODE) == 1 { 1 } else { local.len().max(1) };
            for (at, cs) in local.chunks(each).enumerate().filter(|_| cut) {
                for (part, piece) in geom::trim(cs, start, end, offset) {
                    trimmed.push(piece);
                    if pieced {
                        of.push(at * each + part);
                    }
                }
            }
            // A script's path effect works on what is left of the outline (before a dash), where
            // it is painted as one.
            // ponytail: Text whose letters fade one by one paints without it; give each piece a
            // cache of its own if a file needs both.
            #[cfg(scripts)]
            let whole = matches!(pieces, [(0, to, _)] if *to == local.len());
            #[cfg(scripts)]
            let (cut, trimmed) = match whole.then(|| self.effect(ab, c, if cut { &trimmed } else { &local }, tol)).flatten() {
                Some(made) => (true, made),
                None => (cut, trimmed),
            };
            // ponytail: a trim that goes round past a closed path's start leaves it in two
            // pieces, which a Fill fills closed each by itself; Rive's joins them into one (as
            // its stroke does): join them in `geom::trim` if a file trims a fill so.
            for &(from, to, opacity) in pieces {
                let kept: Vec<Contour>;
                let path = if !cut {
                    local.get(from..to).unwrap_or_default()
                } else if pieced {
                    kept = trimmed.iter().zip(&of).filter(|(_, of)| (from..to).contains(*of)).map(|(piece, _)| piece.clone()).collect();
                    &kept[..]
                } else {
                    &trimmed[..]
                };
                // A Fill fills what is left (closed); a Stroke is dashed, then stroked.
                let (mut outline, rule, inner) = if ty == t::FILL {
                    (path.to_vec(), self.rule(c, m), inner.then_some(by))
                } else {
                    let dashed;
                    let (on, off) = (self.f(c, p::DASH), self.f(c, p::GAP));
                    let path = if on > 0.0 {
                        dashed = geom::dash(path, on, if off > 0.0 { off } else { on }, self.f(c, p::DASH_OFFSET), self.u(c, p::DASH_ROUND) != 0);
                        &dashed[..]
                    } else {
                        path
                    };
                    let (cap, join) = pen(self.u(c, p::CAP), self.u(c, p::JOIN));
                    let mut outline = Vec::new();
                    // Stroke in the shape's own space so non-uniform scale stretches the pen too.
                    geom::stroke(path, self.f(c, p::THICKNESS), cap, join, tol, &mut outline);
                    (outline, 0, None)
                };
                geom::transform_contours(&mut outline, &pm);
                r.fill(&outline, rule, &source.paint(), opacity, blend, feather, inner);
            }
        }
    }

    /// What paint `c`'s ScriptedPathEffect makes of `path`, the outline it paints
    /// (`Instance::effect_of`): none where it has none, or its script gives back nothing. An
    /// outline of more than `VERBS` numbers is painted as it is (in either build alike).
    #[cfg(scripts)]
    fn effect(&mut self, ab: &Artboard, c: u32, path: &[Contour], tol: f32) -> Option<Vec<Contour>> {
        let i = ab.effects.iter().find(|e| e.0 == c)?.1;
        let mut verbs = Vec::new();
        for cs in path {
            cs.pts.iter().enumerate().for_each(|(k, p)| verbs.extend([if k == 0 { 0.0 } else { 1.0 }, p.x, p.y]));
            if cs.closed {
                verbs.push(4.0);
            }
        }
        if verbs.len() > crate::script::VERBS {
            return None;
        }
        let mut cs = Vec::new();
        geom::flatten(&drawn_path(&self.effect_of(c, i, verbs)?), &Mat::IDENTITY, tol, &mut cs);
        Some(cs)
    }

    /// What a Fill / Stroke paints with. `lb` is the local bounding box of the outline.
    fn source(&mut self, ab: &Artboard, paint: u32, m: &Mat, lb: [f32; 4]) -> Option<Source> {
        let color = self.c(paint, p::COLOR);
        for &g in &ab.nodes[paint as usize].children {
            let ty = ab.nodes[g as usize].ty;
            match ty {
                t::LINEAR_GRADIENT | t::RADIAL_GRADIENT => {
                    let mut stops: Vec<(f32, u32)> = ab.nodes[g as usize]
                        .children
                        .iter()
                        .filter(|s| ab.nodes[**s as usize].ty == t::GRADIENT_STOP)
                        .map(|s| (self.f(*s, p::POSITION), self.c(*s, p::COLOR)))
                        .collect();
                    geom::sort_keyed(&mut stops);
                    let radius = (ty == t::RADIAL_GRADIENT).then(|| self.f(g, p::RADIUS));
                    return Some(Source::Gradient {
                        stops,
                        inv: m.invert()?,
                        p0: pt(self.f(g, p::X0), self.f(g, p::Y0)),
                        p1: pt(self.f(g, p::X1), self.f(g, p::Y1)),
                        radius,
                        straight: self.u(g, p::STRAIGHT) != 0,
                    });
                }
                t::SHADER_PAINT => {
                    let (bw, bh) = (lb[2] - lb[0], lb[3] - lb[1]);
                    if bw <= 0.0 || bh <= 0.0 {
                        return None;
                    }
                    let obj = ab.nodes[g as usize].obj;
                    let scale = m.max_scale();
                    self.requests.push(ShaderRequest {
                        paint: obj,
                        asset: self.u(g, p::ASSET),
                        width: ((bw * scale).ceil() as u32).clamp(1, 4096),
                        height: ((bh * scale).ceil() as u32).clamp(1, 4096),
                        params: [self.f(g, p::P0), self.f(g, p::P1), self.f(g, p::P2), self.f(g, p::P3)],
                        time: self.time as f32,
                    });
                    // Until the host supplies pixels, fall back to the paint's own color.
                    let Some(img) = self.textures.get(&obj).cloned() else { break };
                    let to_px =
                        Mat { a: img.w as f32 / bw, b: 0.0, c: 0.0, d: img.h as f32 / bh, tx: -lb[0] * img.w as f32 / bw, ty: -lb[1] * img.h as f32 / bh };
                    // (One the host draws on the GPU has no pixels: its place, and its color for the CPU.)
                    let shader = img.px.is_empty().then_some((obj, color));
                    return Some(Source::Image { inv: to_px.mul(&m.invert()?), img, shader });
                }
                _ => {}
            }
        }
        Some(Source::Solid(color))
    }
}

/// A stroke's cap and join, by their numbers (0 butt or miter, 1 round, 2 square or bevel).
fn pen(cap: u32, join: u32) -> (Cap, Join) {
    ([Cap::Butt, Cap::Round, Cap::Square][cap.min(2) as usize], [Join::Miter, Join::Round, Join::Bevel][join.min(2) as usize])
}

/// A script's path (`script::Drawn::verbs`) as Zuri's: a quad as the cubic it is; one that does
/// not begin with a move begins at its origin (as `flatten` takes it); what is cut short ends there.
#[cfg(scripts)]
fn drawn_path(verbs: &[f32]) -> geom::Path {
    use geom::El;
    let (mut path, mut at, mut start, mut i) = (Vec::new(), pt(0.0, 0.0), pt(0.0, 0.0), 0);
    let take = |i: &mut usize| -> Option<geom::P> {
        let p = pt(*verbs.get(*i)?, *verbs.get(*i + 1)?);
        *i += 2;
        Some(p)
    };
    while let Some(&verb) = verbs.get(i) {
        i += 1;
        let el = match verb as u8 {
            0 => take(&mut i).map(|p| {
                start = p;
                El::M(p)
            }),
            1 => take(&mut i).map(El::L),
            2 => take(&mut i).zip(take(&mut i)).map(|(c, p)| El::C(at.lerp(c, 2.0 / 3.0), p.lerp(c, 2.0 / 3.0), p)),
            3 => take(&mut i).zip(take(&mut i)).zip(take(&mut i)).map(|((a, b), p)| El::C(a, b, p)),
            4 => Some(El::Z),
            _ => None,
        };
        let Some(el) = el else { break };
        at = match el {
            El::M(p) | El::L(p) | El::C(_, _, p) => p,
            El::Z => start,
        };
        path.push(el);
    }
    path
}
