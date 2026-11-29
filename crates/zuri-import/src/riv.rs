//! Rive's runtime format (`.riv`) to Zuri source: each artboard with its groups, shapes,
//! paths and paints, as they stand in the design. What Zuri has nothing for yet (and,
//! for now, every animation and state machine) is left out and named in the notes.
//!
//! Read against Rive's description of the format (rive.app/docs/runtimes/advanced-topic/
//! format, 2026-11-29) and, for what a page cannot say (which number is which property,
//! what a property is when the file leaves it out, where a rectangle's corners are,
//! which way the layers stack), the source of rive-runtime at the commit `riv_keys.rs`
//! names: `runtime_header.hpp`, `core/binary_reader.cpp`, `file.cpp`, `artboard.cpp`,
//! `transform_component.cpp` and `shapes/*.cpp`.

use crate::riv_keys::{PROPS, TYPES};
use crate::{lottie::num, svg::put};
use serde_json::{json, Map, Value as J};
use std::collections::BTreeMap;
// (A property's value, as it is written: a bool is kept as 0 or 1.)
use zuri_core::{format::Value as Val, json::format_color, Error, Result};

/// How deep a file's groups may be for its document to be one that is read back: a
/// document's own depth is twice this and what an artboard and a paint add, under the
/// 128 that JSON is read to.
const DEEPEST: usize = 50;

/// Rive's blend modes from 14 on, by Zuri's names.
const BLENDS: &str = "screen overlay darken lighten colorDodge colorBurn hardLight softLight difference exclusion multiply hue saturation color luminosity";

/// An object of the file: its type key, and the properties it was written with.
struct Obj {
    ty: u16,
    props: Vec<(u16, Val)>,
}

fn class(ty: u16) -> Option<(&'static str, u8)> {
    TYPES.binary_search_by_key(&ty, |t| t.0).ok().map(|at| (TYPES[at].1, TYPES[at].2))
}
fn property(key: u16) -> Option<(&'static str, u8)> {
    PROPS.binary_search_by_key(&key, |p| p.0).ok().map(|at| (PROPS[at].1, PROPS[at].2))
}

impl Obj {
    fn name(&self) -> &'static str {
        class(self.ty).map_or("", |c| c.0)
    }
    fn get(&self, name: &str) -> Option<&Val> {
        self.props.iter().find(|(key, _)| property(*key).is_some_and(|p| p.0 == name)).map(|(_, v)| v)
    }
    /// A number, or `rest`: what the property is when the file leaves it out.
    fn f(&self, name: &str, rest: f32) -> f64 {
        match self.get(name) {
            // (Nothing a design holds is as large as would not go into a number of Zuri's
            // when two of them are multiplied.)
            Some(Val::Float(v)) if v.abs() < 1e15 => *v as f64,
            _ => rest as f64,
        }
    }
    fn u(&self, name: &str, rest: u64) -> u64 {
        match self.get(name) {
            Some(Val::Uint(v)) => *v,
            _ => rest,
        }
    }
    fn text(&self, name: &str) -> Option<String> {
        match self.get(name) {
            Some(Val::Bytes(v)) => Some(String::from_utf8_lossy(v).into_owned()),
            _ => None,
        }
    }
}

/// The objects of a `.riv`, in the order they are written.
fn read(data: &[u8]) -> Result<Vec<Obj>> {
    let cut = || Error("this .riv is cut short, or is not what it says it is".into());
    let mut at = 0;
    let take = |at: &mut usize, n: usize| {
        let bytes = data.get(*at..at.checked_add(n)?)?;
        *at += n;
        Some(bytes)
    };
    // A number in sevens of bits, the least first; the top bit of a byte says there is more.
    let varuint = |at: &mut usize| {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = *data.get(*at)?;
            *at += 1;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    };
    if take(&mut at, 4) != Some(b"RIVE") {
        return Err(Error("this is not a Rive file (a .riv begins with RIVE)".into()));
    }
    let (major, _minor, _file) = (varuint(&mut at).ok_or_else(cut)?, varuint(&mut at).ok_or_else(cut)?, varuint(&mut at).ok_or_else(cut)?);
    if major != 7 {
        return Err(Error(format!("this .riv is of version {major} of the format: version 7 is the one that is read")));
    }
    // The properties the file uses that came after version 7.0, and for each how it is
    // written (two bits: 0 a varuint, 1 a string, 2 a float, 3 a color), four to a word.
    let mut listed = Vec::new();
    loop {
        match varuint(&mut at).ok_or_else(cut)? {
            0 => break,
            key => listed.push(key),
        }
    }
    let mut kinds = BTreeMap::new();
    for four in listed.chunks(4) {
        let word = take(&mut at, 4).ok_or_else(cut)?;
        for (n, key) in four.iter().enumerate() {
            kinds.insert(*key, (word[0] >> (2 * n)) & 3);
        }
    }
    let mut objects = Vec::new();
    while at < data.len() {
        let ty = varuint(&mut at).ok_or_else(cut)?;
        let mut props = Vec::new();
        loop {
            let key = varuint(&mut at).ok_or_else(cut)?;
            if key == 0 {
                break;
            }
            // How it is written: as this importer knows the property, or as the file says.
            let kind = u16::try_from(key).ok().and_then(property).map(|p| p.1).or(kinds.get(&key).copied());
            let Some(kind) = kind else {
                return Err(Error(format!("this .riv has a property ({key}) that neither it nor this importer says how to read")));
            };
            let value = match kind {
                0 => Val::Uint(varuint(&mut at).ok_or_else(cut)?),
                1 => {
                    let length = varuint(&mut at).and_then(|n| usize::try_from(n).ok()).ok_or_else(cut)?;
                    Val::Bytes(take(&mut at, length).ok_or_else(cut)?.to_vec())
                }
                2 => Val::Float(f32::from_le_bytes(take(&mut at, 4).ok_or_else(cut)?.try_into().unwrap_or_default())),
                3 => Val::Color(u32::from_le_bytes(take(&mut at, 4).ok_or_else(cut)?.try_into().unwrap_or_default())),
                _ => Val::Uint(u64::from(take(&mut at, 1).ok_or_else(cut)?[0] == 1)),
            };
            props.push((key.min(u64::from(u16::MAX)) as u16, value));
        }
        objects.push(Obj { ty: ty.min(u64::from(u16::MAX)) as u16, props });
    }
    Ok(objects)
}

/// `#rrggbbaa` of a Rive color (alpha first), with `opacity` on its alpha.
fn hex(argb: u32, opacity: f64) -> J {
    let alpha = (f64::from(argb >> 24) * opacity.clamp(0.0, 1.0)).round() as u32;
    json!(format_color(alpha << 24 | argb & 0xff_ffff))
}

struct Riv<'a> {
    objects: &'a [Obj],
    /// For each object, the objects inside it, in the order of the file.
    inside: Vec<Vec<usize>>,
    /// What is left out: a kind of thing, and how many of it.
    left: BTreeMap<String, usize>,
    /// The Shapes of the artboard in hand, from the one drawn first.
    stack: Vec<usize>,
}

impl Riv<'_> {
    fn leave(&mut self, what: &str) {
        *self.left.entry(what.to_string()).or_default() += 1;
    }

    /// Leaves the object `i` out, and says so by the name of its class.
    fn pass(&mut self, i: usize) {
        match self.objects[i].name() {
            "" => self.leave(&format!("objects of a kind this importer has no name for ({})", self.objects[i].ty)),
            name => self.leave(name),
        }
    }

    /// The name, place, turn, size and (with `fades`) opacity of a Rive node.
    fn placed(&self, ty: &str, i: usize, fades: bool) -> Map<String, J> {
        let (from, mut o) = (&self.objects[i], Map::new());
        o.insert("type".into(), json!(ty));
        // (Some files have a name's length written into the name, as a character before it.)
        if let Some(name) = from.text("name").map(|name| name.trim_start_matches(char::is_control).to_string()).filter(|name| !name.is_empty()) {
            o.insert("name".into(), json!(name));
        }
        put(&mut o, "x", num(from.f("x", 0.0)), 0.0);
        put(&mut o, "y", num(from.f("y", 0.0)), 0.0);
        // (Rive turns in radians.)
        put(&mut o, "rotation", num(from.f("rotation", 0.0).to_degrees()), 0.0);
        put(&mut o, "scaleX", num(from.f("scaleX", 1.0)), 1.0);
        put(&mut o, "scaleY", num(from.f("scaleY", 1.0)), 1.0);
        if fades {
            put(&mut o, "opacity", num(from.f("opacity", 1.0)), 1.0);
        }
        o
    }

    /// What `i` holds that is drawn, as Zuri draws it: Rive draws the first of a file
    /// on top, Zuri the last.
    fn drawn(&mut self, i: usize) -> Vec<J> {
        let inside = self.inside[i].clone();
        inside.into_iter().rev().filter_map(|child| self.drawable(child, i)).collect()
    }

    /// The object `i`, which `under` holds, if it is drawn or holds what is.
    fn drawable(&mut self, i: usize, under: usize) -> Option<J> {
        let from = &self.objects[i];
        match from.name() {
            // (A bone is a group where it stands, which is at the end of the bone it is on.
            // Of what a Solo holds, only the one it shows is in `inside`.)
            kind @ ("Node" | "RootBone" | "Bone" | "Solo") => {
                let mut o = self.placed("Node", i, true);
                if kind == "Bone" {
                    put(&mut o, "x", num(self.objects[under].f("length", 0.0)), 0.0);
                }
                o.insert("children".into(), J::Array(self.drawn(i)));
                Some(J::Object(o))
            }
            "Shape" => {
                // What the Shape itself draws: one that is hidden draws nothing.
                let (mut o, hidden) = (Map::new(), from.u("drawableFlags", 0) & 1 != 0);
                match from.u("blendModeValue", 3) {
                    3 => {}
                    mode => match mode.checked_sub(14).and_then(|n| BLENDS.split(' ').nth(n as usize)) {
                        Some(name) => drop(o.insert("blendMode".into(), json!(name))),
                        None => self.leave("a blend mode Zuri has no name for (additive)"),
                    },
                }
                let inside = self.inside[i].clone();
                let mut children: Vec<J> = inside.iter().filter_map(|child| self.geometry(*child)).collect();
                children.extend(inside.iter().filter_map(|child| self.paint(*child, (0.0, 0.0))));
                o.insert("children".into(), J::Array(children));
                // What a Shape holds that is drawn is under it (the Shape is before it in the
                // file), and Zuri would draw it over: such a Shape is a group of those, then
                // of itself.
                let mut below = self.drawn(i);
                if !hidden {
                    self.stack.push(i);
                }
                let alone = below.is_empty() && !hidden;
                let mut placed = self.placed(if alone { "Shape" } else { "Node" }, i, true);
                if alone {
                    placed.extend(o);
                } else {
                    if !hidden {
                        o.insert("type".into(), json!("Shape"));
                        below.push(J::Object(o));
                    }
                    placed.insert("children".into(), J::Array(below));
                }
                Some(J::Object(placed))
            }
            // What a Shape is made of is taken by it, where the Shape holds it itself.
            "Rectangle" | "Ellipse" | "Polygon" | "Star" | "Triangle" | "PointsPath" => {
                if self.objects[under].name() != "Shape" {
                    self.leave("paths in a group inside a Shape");
                }
                None
            }
            "Fill" | "Stroke" => None,
            // (Type 9 was the PathComposer of older files: every Shape has one, and it draws nothing.)
            "" if from.ty == 9 => None,
            _ => {
                self.pass(i);
                None
            }
        }
    }

    /// A Rectangle, Ellipse, Polygon, Star or Path of a Rive path.
    fn geometry(&mut self, i: usize) -> Option<J> {
        let from = &self.objects[i];
        let ty = match from.name() {
            ty @ ("Rectangle" | "Ellipse" | "Polygon" | "Star") => ty,
            "Triangle" | "PointsPath" => "Path",
            _ => return None,
        };
        // (A path that is hidden is not part of its Shape.)
        if from.u("pathFlags", 0) & 1 != 0 {
            return None;
        }
        // What a path holds that is not a point of it: a Skin, which bends it to bones.
        for child in self.inside[i].clone() {
            if !self.objects[child].name().ends_with("Vertex") {
                self.pass(child);
            }
        }
        let mut o = self.placed(ty, i, false);
        let (w, h) = (from.f("width", 0.0), from.f("height", 0.0));
        // A path with a size is placed by a point of its box (`originX`, `originY`: its
        // middle unless said), and Zuri's by its middle: the middle is that far off, as
        // the path is turned and sized.
        let off = ((0.5 - from.f("originX", 0.5)) * w * from.f("scaleX", 1.0), (0.5 - from.f("originY", 0.5)) * h * from.f("scaleY", 1.0));
        let (sin, cos) = from.f("rotation", 0.0).sin_cos();
        match from.name() {
            "PointsPath" => {
                o.insert("d".into(), json!(self.outline(i)));
            }
            "Triangle" => {
                // Its top in the middle, then the right and the left of its foot.
                let (left, top) = (-from.f("originX", 0.5) * w, -from.f("originY", 0.5) * h);
                let n = |v: f64| ((v * 1000.0).round() / 1000.0 + 0.0).to_string();
                o.insert("d".into(), json!(format!("M{} {} L{} {} L{} {} Z", n(left + w / 2.0), n(top), n(left + w), n(top + h), n(left), n(top + h))));
            }
            kind => {
                o.insert("x".into(), num(from.f("x", 0.0) + off.0 * cos - off.1 * sin));
                o.insert("y".into(), num(from.f("y", 0.0) + off.0 * sin + off.1 * cos));
                o.insert("width".into(), num(w));
                o.insert("height".into(), num(h));
                match kind {
                    "Rectangle" => {
                        let corners = ["cornerRadiusTL", "cornerRadiusTR", "cornerRadiusBR", "cornerRadiusBL"].map(|corner| from.f(corner, 0.0));
                        if from.u("linkCornerRadius", 1) == 0 && corners.iter().any(|c| *c != corners[0]) {
                            self.leave("a rectangle's corners of different radii (all are as its first)");
                        }
                        put(&mut o, "radius", num(corners[0]), 0.0);
                    }
                    "Polygon" | "Star" => {
                        o.insert("points".into(), json!(from.u("points", 5).clamp(3, 1000)));
                        if kind == "Star" {
                            o.insert("innerRadius".into(), num(from.f("innerRadius", 0.5)));
                        }
                        if from.f("cornerRadius", 0.0) != 0.0 {
                            self.leave("rounded corners on polygons and stars");
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(J::Object(o))
    }

    /// The outline of a Rive path of points, as path data: as `Path::buildPath` of
    /// rive-runtime makes it. A cubic vertex has a handle each way; a straight one may
    /// have its corner rounded.
    fn outline(&mut self, i: usize) -> String {
        // Each vertex: where it is, its handle in, its handle out (both the point itself
        // for a straight one) and its radius.
        type Vertex = ([f64; 2], [f64; 2], [f64; 2], f64);
        let mut points: Vec<Vertex> = Vec::new();
        let mut inverted = false;
        for &child in &self.inside[i] {
            let v = &self.objects[child];
            let at = [v.f("x", 0.0), v.f("y", 0.0)];
            let polar = |turn: f64, far: f64| [at[0] + turn.cos() * far, at[1] + turn.sin() * far];
            let (turn, far) = (v.f("rotation", 0.0), v.f("distance", 0.0));
            points.push(match v.name() {
                "StraightVertex" => (at, at, at, v.f("radius", 0.0)),
                "CubicDetachedVertex" => {
                    (at, polar(v.f("inRotation", 0.0), v.f("inDistance", 0.0)), polar(v.f("outRotation", 0.0), v.f("outDistance", 0.0)), f64::NAN)
                }
                "CubicMirroredVertex" => (at, polar(turn, -far), polar(turn, far), f64::NAN),
                "CubicAsymmetricVertex" => (at, polar(turn, -v.f("inDistance", 0.0)), polar(turn, v.f("outDistance", 0.0)), f64::NAN),
                _ => continue,
            });
            inverted |= points.last().is_some_and(|p| p.3 < 0.0);
        }
        if inverted {
            self.leave("corners rounded inwards (they are rounded outwards)");
        }
        let closed = self.objects[i].u("isClosed", 0) != 0;
        let count = points.len();
        if count < 2 {
            return String::new();
        }
        let n = |v: f64| ((v * 1000.0).round() / 1000.0 + 0.0).to_string();
        let to = |p: [f64; 2]| format!("{} {}", n(p[0]), n(p[1]));
        let cubic = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| format!(" C{} {} {}", to(a), to(b), to(c));
        // A straight vertex with a radius: where its corner is entered, its two handles,
        // and where it is left.
        let corner = |k: usize| {
            let (at, _, _, radius) = points[k];
            let toward = |other: usize, out: bool| {
                let (p, inward, outward, r) = points[other];
                let aim = if r.is_nan() {
                    if out {
                        outward
                    } else {
                        inward
                    }
                } else {
                    p
                };
                let (dx, dy) = (aim[0] - at[0], aim[1] - at[1]);
                let length = dx.hypot(dy);
                (if length > 0.0 { [dx / length, dy / length] } else { [0.0, 0.0] }, length)
            };
            let ((prev, prev_far), (next, next_far)) = (toward((k + count - 1) % count, true), toward((k + 1) % count, false));
            let r = (prev_far / 2.0).min(next_far / 2.0).min(radius.abs());
            // (How far a handle is from the corner for the arc to be round: `computeIdealControlPointDistance`.)
            let angle = (prev[0] * next[1] - prev[1] * next[0]).atan2(prev[0] * next[0] + prev[1] * next[1]).abs();
            let lean = if angle < std::f64::consts::FRAC_PI_2 { 1.0 + angle.cos() } else { 2.0 - angle.sin() };
            let ideal = if angle > 0.0 { r.min(4.0 / 3.0 * (angle / 4.0).tan() * r * lean) } else { r };
            let along = |way: [f64; 2], far: f64| [at[0] + way[0] * far, at[1] + way[1] * far];
            (along(prev, r), along(prev, r - ideal), along(next, r - ideal), along(next, r))
        };
        let rounded = |k: usize| points[k].3.is_finite() && points[k].3 != 0.0;
        // Where the path starts, the handle into that, and the handle out of what was drawn last.
        let (start, start_in, mut out, mut d);
        if rounded(0) {
            let (enter, a, b, leave) = corner(0);
            (start, start_in, out) = (enter, enter, leave);
            d = format!("M{}{}", to(enter), cubic(a, b, leave));
        } else {
            (start, start_in, out) = (points[0].0, points[0].1, points[0].2);
            d = format!("M{}", to(start));
        }
        let mut curved = points[0].3.is_nan();
        for (k, &(at, inward, outward, radius)) in points.iter().enumerate().skip(1) {
            if radius.is_nan() {
                d += &cubic(out, inward, at);
                (out, curved) = (outward, true);
            } else if rounded(k) {
                let (enter, a, b, leave) = corner(k);
                d += &if curved { cubic(out, enter, enter) } else { format!(" L{}", to(enter)) };
                d += &cubic(a, b, leave);
                (out, curved) = (leave, false);
            } else {
                d += &if curved { cubic(out, at, at) } else { format!(" L{}", to(at)) };
                (out, curved) = (at, false);
            }
        }
        if closed {
            if curved || points[0].3.is_nan() {
                d += &cubic(out, start_in, start);
            }
            d += " Z";
        }
        d
    }

    /// A Fill or Stroke of a Rive paint, with its color or gradient, which is placed
    /// `off` from where the file has it.
    fn paint(&mut self, i: usize, off: (f64, f64)) -> Option<J> {
        let from = &self.objects[i];
        let ty @ ("Fill" | "Stroke") = from.name() else { return None };
        if from.u("isVisible", 1) == 0 {
            return None;
        }
        let mut o = Map::new();
        o.insert("type".into(), json!(ty));
        if ty == "Fill" {
            match from.u("fillRule", 0) {
                0 => {}
                1 => drop(o.insert("fillRule".into(), json!("evenodd"))),
                _ => self.leave("the clockwise fill rule (the usual one is used)"),
            }
        } else {
            o.insert("thickness".into(), num(from.f("thickness", 1.0)));
            Self::name_of(&mut o, "cap", from.u("cap", 0), &["butt", "round", "square"]);
            Self::name_of(&mut o, "join", from.u("join", 0), &["miter", "round", "bevel"]);
        }
        let mut gradients = Vec::new();
        for child in self.inside[i].clone() {
            let with = &self.objects[child];
            match with.name() {
                "SolidColor" => {
                    // (A color the file does not give is Rive's grey.)
                    let color = if let Some(Val::Color(color)) = with.get("colorValue") { *color } else { 0xff74_7474 };
                    o.insert("color".into(), hex(color, 1.0));
                }
                kind @ ("LinearGradient" | "RadialGradient") => {
                    let fade = with.f("opacity", 1.0);
                    let mut gradient = Map::new();
                    gradient.insert("type".into(), json!(kind));
                    let (x0, y0) = (with.f("startX", 0.0) + off.0, with.f("startY", 0.0) + off.1);
                    let (x1, y1) = (with.f("endX", 0.0) + off.0, with.f("endY", 0.0) + off.1);
                    gradient.insert("x0".into(), num(x0));
                    gradient.insert("y0".into(), num(y0));
                    if kind == "LinearGradient" {
                        gradient.insert("x1".into(), num(x1));
                        gradient.insert("y1".into(), num(y1));
                    } else {
                        // (A round one is as wide as from its start to its end.)
                        gradient.insert("radius".into(), num((x1 - x0).hypot(y1 - y0)));
                    }
                    let stop = |s: &Obj| {
                        let color = if let Some(Val::Color(color)) = s.get("colorValue") { *color } else { 0xffff_ffff };
                        json!({ "type": "GradientStop", "position": num(s.f("position", 0.0)), "color": hex(color, fade) })
                    };
                    let stops: Vec<J> = self.inside[child].iter().map(|s| &self.objects[*s]).filter(|s| s.name() == "GradientStop").map(stop).collect();
                    gradient.insert("children".into(), J::Array(stops));
                    gradients.push(J::Object(gradient));
                }
                _ => self.pass(child),
            }
        }
        if !gradients.is_empty() {
            o.insert("children".into(), J::Array(gradients));
        }
        Some(J::Object(o))
    }

    fn name_of(o: &mut Map<String, J>, property: &str, value: u64, names: &[&str]) {
        if let Some(name) = names.get(value as usize).filter(|_| value > 0) {
            o.insert(property.into(), json!(name));
        }
    }
}

/// A Rive file as a Zuri document, and what of it was not imported.
pub fn riv(data: &[u8]) -> Result<(J, Vec<String>)> {
    let objects = read(data)?;
    // An id is a place in the list of its artboard's objects: the artboard is 0, and
    // after it every Component, interpolator and user input takes the next place, in
    // the order of the file. So does an object of a kind that is not known, which holds
    // its place for the ids after it.
    // ponytail: once an artboard's animations begin, an unknown object is taken for one
    // of theirs (a key, a state), which has no place: rive-runtime asks the importers
    // that are open, and this is where they open.
    let (mut boards, mut animated): (Vec<Vec<usize>>, bool) = (Vec::new(), false);
    for (i, o) in objects.iter().enumerate() {
        let (name, takes) = class(o.ty).map_or(("", !animated), |c| (c.0, c.1 > 0));
        if name == "Artboard" {
            boards.push(vec![i]);
            animated = false;
            continue;
        }
        animated |= matches!(name, "LinearAnimation" | "StateMachine");
        // (An input of a script has a place only where its owner has one: its parent is then not 0.)
        if let Some(places) = boards.last_mut().filter(|_| takes && !(name.starts_with("ScriptInput") && o.u("parentId", 0) == 0)) {
            places.push(i);
        }
    }
    if boards.is_empty() {
        return Err(Error("this .riv has no artboard".into()));
    }
    // What is inside what, asked once every place is known: a file may have what holds
    // an object after it. A Component that does not say is the artboard's own.
    let mut inside = vec![Vec::new(); objects.len()];
    let mut lost = 0;
    for places in &boards {
        let mut linked = 0;
        for &i in &places[1..] {
            let o = &objects[i];
            if o.get("parentId").is_none() && !class(o.ty).is_some_and(|c| c.1 == 2) {
                continue;
            }
            linked += 1;
            if let Some(&parent) = places.get(o.u("parentId", 0) as usize).filter(|parent| **parent != i) {
                inside[parent].push(i);
            }
        }
        // How deep the groups of the document would be: a Shape that holds what is drawn
        // becomes two. What is in no object of the artboard, or holds itself through
        // others, is not reached from it.
        let (mut reached, mut open) = (0, vec![(places[0], 0)]);
        while let Some((i, deep)) = open.pop() {
            if deep > DEEPEST {
                return Err(Error(format!("this .riv has groups more than {DEEPEST} deep")));
            }
            reached += 1;
            let more = if objects[i].name() == "Shape" { 2 } else { 1 };
            open.extend(inside[i].iter().map(|child| (*child, deep + more)));
        }
        lost += linked + 1 - reached;
        for &i in places {
            // A Solo shows one of what it holds, and nothing where that is none of them.
            if objects[i].name() == "Solo" {
                let shown = places.get(objects[i].u("activeComponentId", 0) as usize);
                inside[i].retain(|child| Some(child) == shown || !matches!(objects[*child].name(), "Node" | "Shape" | "Solo" | "RootBone"));
            }
        }
    }
    let mut r = Riv { objects: &objects, inside, left: BTreeMap::new(), stack: Vec::new() };
    if lost > 0 {
        r.left.insert("objects that nothing of their artboard holds".into(), lost);
    }
    let mut names: Vec<String> = Vec::new();
    let mut children = Vec::new();
    for i in boards.iter().map(|places| places[0]) {
        let from = &objects[i];
        // (Zuri's artboards are told apart by name.)
        let wanted = from.text("name").filter(|name| !name.is_empty()).unwrap_or_else(|| "Artboard".into());
        let name = (1..).map(|n| if n == 1 { wanted.clone() } else { format!("{wanted} {n}") }).find(|name| !names.contains(name)).unwrap_or_default();
        names.push(name.clone());
        let (w, h) = (from.f("width", 0.0), from.f("height", 0.0));
        // What is in an artboard, and its own paints, are placed from its origin, a point of its box.
        let origin = (from.f("originX", 0.0) * w, from.f("originY", 0.0) * h);
        let mut inside: Vec<J> = r.inside[i].clone().into_iter().filter_map(|child| r.paint(child, origin)).collect();
        let mut drawn = r.drawn(i);
        // Rive draws the Shapes of an artboard in the order of the file, the first on top,
        // whichever groups they are in; Zuri draws a group at a time.
        if !std::mem::take(&mut r.stack).windows(2).all(|pair| pair[0] > pair[1]) {
            r.leave("a stacking of shapes that goes across their groups (they are stacked group by group)");
        }
        if origin != (0.0, 0.0) {
            drawn = vec![json!({ "type": "Node", "x": num(origin.0), "y": num(origin.1), "children": drawn })];
        }
        inside.extend(drawn);
        children.push(json!({ "type": "Artboard", "name": name, "width": num(w), "height": num(h), "clip": from.u("clip", 0) != 0, "children": inside }));
    }
    // What is not in an artboard at all, or in one and not in its tree: animations, state
    // machines, view models, assets.
    for o in &objects {
        if matches!(o.name(), "LinearAnimation" | "StateMachine" | "ViewModel" | "ImageAsset" | "FontAsset" | "AudioAsset") {
            r.leave(o.name());
        }
    }
    let notes = r.left.iter().map(|(what, count)| if *count > 1 { format!("{what} ({count})") } else { what.clone() }).collect();
    Ok((json!({ "zuri": 1, "children": children }), notes))
}
