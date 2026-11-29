//! Rive's runtime format (`.riv`) to Zuri source: each artboard with its groups, shapes,
//! paths and paints, as they stand in the design, and its animations. What Zuri has
//! nothing for yet (and, for now, every state machine) is left out and named in the notes.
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
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
// (A property's value, as it is written: a bool is kept as 0 or 1.)
use zuri_core::{format::Value as Val, instance::cubic_ease, json::format_color, Error, Result};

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
    /// What holds each object.
    up: Vec<Option<usize>>,
    /// The names of what animations key: a Track finds its object by a name no other has.
    names: BTreeMap<usize, String>,
    /// The objects that are in the document.
    made: BTreeSet<usize>,
}

/// What is done to a key's value on the way: nothing, radians to degrees, a move by so
/// much, or a color with its alpha faded by so much. A key of a point of a path is no
/// key of the document's: the path's outline is, frame by frame.
enum Turn {
    Same,
    Degrees,
    Moved(f64),
    Color(f64),
    Outline,
}

/// How much the outlines keyed in one file may weigh: one that becomes a key weighs
/// its length (so 8 MB of them at most are written), one that is only looked at a 32nd
/// of that (so 256 MB at most are made). A path whose points are keyed is looked at a
/// frame at a time, and a file may say it has any number of frames.
// ponytail: an outline a frame is the heavy way, in the importing and in the file: keys
// of the points themselves, in the runtime, would need neither figure (the todo has it).
const OUTLINES: usize = 8 << 20;

const SPENT: &str = "paths keyed past what a file may have of outlines (they stand still)";

/// How many frames apart two keys of a path's points may be for the outlines between
/// to be looked at: three minutes at 60 frames a second.
const APART: u64 = 10_000;

/// An animation of an artboard: where its LinearAnimation is, and what it keys: the
/// object (if the file's id is one), the number of its property, and the keyframes.
struct Anim {
    at: usize,
    tracks: Vec<(Option<usize>, u64, Vec<usize>)>,
}

/// Whether the outlines between the first and the last of `run` (each a frame and its
/// numbers) are, to `near`, where going from the one to the other puts them, `ease`
/// saying how far along the way a part of the time is.
fn goes(run: &[(u64, Vec<f64>)], ease: &dyn Fn(f64) -> f64, near: f64) -> bool {
    let (from, to) = (&run[0], &run[run.len() - 1]);
    from.1.len() == to.1.len()
        && run[1..run.len() - 1].iter().all(|mid| {
            let way = ease((mid.0 - from.0) as f64 / (to.0 - from.0) as f64);
            mid.1.len() == from.1.len() && mid.1.iter().zip(&from.1).zip(&to.1).all(|((at, a), b)| (at - (a + (b - a) * way)).abs() <= near)
        })
}

/// Which of the outlines of `run` but the last are keys, where Zuri goes straight from a
/// key to the next: not those that going straight between the ones before and after
/// puts there.
fn thin(run: &[(u64, Vec<f64>)], near: f64) -> Vec<usize> {
    let mut kept = vec![0];
    for next in 2..run.len() {
        let from = kept[kept.len() - 1];
        // ponytail: a stretch is looked back over 64 frames at most, so that a long one is
        // not looked over again for every frame of it: a key every 64 frames at least.
        // Doubling the stretch while it holds and halving back would need no such number.
        if next - from > 64 || !goes(&run[from..=next], &|way| way, near) {
            kept.push(next - 1);
        }
    }
    kept
}

/// The names given so far, and for each name that was wanted the number to try next
/// (so that ten thousand of one name are not each tried from the first).
#[derive(Default)]
struct Names(BTreeSet<String>, BTreeMap<String, usize>);

impl Names {
    /// `wanted`, or that with the first number after it that makes a name not given
    /// yet, and one that is `free`.
    fn give(&mut self, wanted: &str, free: &dyn Fn(&str) -> bool) -> String {
        let next = self.1.entry(wanted.to_string()).or_insert(1);
        loop {
            let name = if *next == 1 { wanted.to_string() } else { format!("{wanted} {next}") };
            *next += 1;
            if free(&name) && self.0.insert(name.clone()) {
                return name;
            }
        }
    }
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

    /// The name the file gives the object `i`, if it gives one.
    fn called(&self, i: usize) -> Option<String> {
        // (Some files have a name's length written into the name, as a character before it.)
        self.objects[i].text("name").map(|name| name.trim_start_matches(char::is_control).to_string()).filter(|name| !name.is_empty())
    }

    /// Names `o`, which is what the object `i` is in the document: by the name an
    /// animation finds it by, or (with `always`) by the file's.
    fn call(&mut self, o: &mut Map<String, J>, i: usize, always: bool) {
        self.made.insert(i);
        if let Some(name) = self.names.get(&i).cloned().or_else(|| self.called(i).filter(|_| always)) {
            o.insert("name".into(), json!(name));
        }
    }

    /// What in the document a key of `property` of the Rive object `i` is a key of: the
    /// object, its property, and what is done to a value. None where there is no such
    /// thing in the document to key.
    fn keyed(&self, i: usize, property: &'static str) -> Option<(usize, &'static str, Turn)> {
        let from = &self.objects[i];
        let above = |i: usize| self.up[i].map(|up| (up, &self.objects[up]));
        let sized = matches!(from.name(), "Rectangle" | "Ellipse" | "Polygon" | "Star");
        // (A path that is not placed by its middle is put where its middle comes to be, by
        // its size and its turn: a key of any of those would move it another way.)
        if sized && (from.f("originX", 0.5), from.f("originY", 0.5)) != (0.5, 0.5) {
            return None;
        }
        let group = matches!(from.name(), "Node" | "Shape" | "RootBone" | "Solo" | "Bone");
        let turned = group || sized || matches!(from.name(), "PointsPath" | "Triangle");
        // An artboard's own gradient is placed from the artboard's origin.
        let origin = || match above(i).and_then(|(paint, _)| above(paint)) {
            Some((_, board)) if board.name() == "Artboard" => {
                (board.f("originX", 0.0) * board.f("width", 0.0), board.f("originY", 0.0) * board.f("height", 0.0))
            }
            _ => (0.0, 0.0),
        };
        let (to, turn) = match (from.name(), property) {
            (_, "rotation") if turned => ("rotation", Turn::Degrees),
            // (A bone is where the bone it is on ends.)
            (name, "x" | "y") if turned && name != "Bone" => (property, Turn::Same),
            (_, "scaleX" | "scaleY") if turned => (property, Turn::Same),
            (_, "opacity") if group => (property, Turn::Same),
            (_, "width" | "height") if sized => (property, Turn::Same),
            ("Star", "innerRadius") | ("Stroke", "thickness") | ("GradientStop", "position") => (property, Turn::Same),
            ("Rectangle", "cornerRadiusTL") => ("radius", Turn::Same),
            ("LinearGradient", "startX") => ("x0", Turn::Moved(origin().0)),
            ("LinearGradient", "startY") => ("y0", Turn::Moved(origin().1)),
            ("LinearGradient", "endX") => ("x1", Turn::Moved(origin().0)),
            ("LinearGradient", "endY") => ("y1", Turn::Moved(origin().1)),
            // (A gradient's own opacity is in the alpha of its stops.)
            ("GradientStop", "colorValue") => ("color", Turn::Color(above(i)?.1.f("opacity", 1.0))),
            // A paint's color is the paint's own in Zuri.
            ("SolidColor", "colorValue") => return Some((above(i)?.0, "color", Turn::Color(1.0))),
            // A point of a path is not an object of Zuri's: the path's outline is keyed.
            (name, _) if name.ends_with("Vertex") => return above(i).filter(|path| path.1.name() == "PointsPath").map(|path| (path.0, "d", Turn::Outline)),
            _ => return None,
        };
        Some((i, to, turn))
    }

    /// Whether `frames` are keyframes (one at least) of the kind of value `turn` is of.
    fn kinds(&self, frames: &[usize], turn: &Turn) -> bool {
        let kind = if matches!(turn, Turn::Color(_)) { "KeyFrameColor" } else { "KeyFrameDouble" };
        !frames.is_empty() && frames.iter().all(|k| self.objects[*k].name() == kind)
    }

    /// The keyframe `k` as a Key, `start` frames earlier, of a value that is `turn`ed:
    /// None where it is no key of such a value. An id is a place among `places`.
    fn key(&mut self, k: usize, turn: &Turn, start: f64, places: &[usize]) -> Option<J> {
        let from = &self.objects[k];
        let value = match (from.name(), turn, from.get("value")) {
            ("KeyFrameDouble", Turn::Same, _) => num(from.f("value", 0.0)),
            ("KeyFrameDouble", Turn::Degrees, _) => num(from.f("value", 0.0).to_degrees()),
            ("KeyFrameDouble", Turn::Moved(by), _) => num(from.f("value", 0.0) + by),
            ("KeyFrameColor", Turn::Color(fade), color) => hex(if let Some(Val::Color(color)) = color { *color } else { 0 }, *fade),
            _ => return None,
        };
        let mut o = Map::new();
        o.insert("type".into(), json!("Key"));
        o.insert("frame".into(), num(from.u("frame", 0) as f64 - start));
        o.insert("value".into(), value);
        if let Some(kind) = self.eased(&mut o, k, places) {
            self.leave(&format!("eases that are a {kind} (they go straight)"));
        }
        Some(J::Object(o))
    }

    /// Gives the Key `o` the way the keyframe `k` goes to the next: not at all (0, and
    /// what a key is unless it says), along its curve, or straight where it names none
    /// or one that is no cubic curve, whose kind is then given back.
    fn eased(&self, o: &mut Map<String, J>, k: usize, places: &[usize]) -> Option<&'static str> {
        match (self.objects[k].u("interpolationType", 0), self.curve(k, places)) {
            (0, _) => drop(o.insert("interp".into(), json!("hold"))),
            (_, Some(Ok(ease))) => {
                o.insert("interp".into(), json!("cubic"));
                for (to, v) in ["easeX1", "easeY1", "easeX2", "easeY2"].into_iter().zip(ease) {
                    o.insert(to.into(), num(v));
                }
            }
            (_, Some(Err(kind))) => return Some(kind),
            _ => {}
        }
        None
    }

    /// How far from the keyframe `k` to the next a value is when `way` of the time
    /// between them has gone.
    fn along(&self, k: usize, places: &[usize], way: f64) -> f64 {
        match (self.objects[k].u("interpolationType", 0), self.curve(k, places)) {
            (0, _) => 0.0,
            (_, Some(Ok(ease))) => f64::from(cubic_ease(ease.map(|v| v as f32), way as f32)),
            _ => way,
        }
    }

    /// The curve the keyframe `k` names (an id is a place among `places`), as the two
    /// handles of a cubic ease, or the name of what it is instead.
    fn curve(&self, k: usize, places: &[usize]) -> Option<std::result::Result<[f64; 4], &'static str>> {
        let from = &self.objects[k];
        let curve = &self.objects[*from.get("interpolatorId").and_then(|_| places.get(from.u("interpolatorId", 0) as usize))?];
        Some(if curve.name() == "CubicEaseInterpolator" {
            Ok([("x1", 0.42), ("y1", 0.0), ("x2", 0.58), ("y2", 1.0)].map(|(of, rest)| curve.f(of, rest)))
        } else {
            Err(curve.name())
        })
    }

    /// What the keyframes `keys` (one at least) make a number at `frame`, as Rive's
    /// runtime does (`KeyedProperty::apply`): the first key's before it, the last's
    /// after it, and between two as the earlier one says it goes.
    fn value_at(&self, keys: &[usize], frame: f64, places: &[usize]) -> f64 {
        let (at, value) = (|k: usize| self.objects[keys[k]].u("frame", 0) as f64, |k: usize| self.objects[keys[k]].f("value", 0.0));
        // (Keys are in the order of their frames. Many of them are not gone through for each frame.)
        let next = keys.partition_point(|k| self.objects[*k].u("frame", 0) as f64 <= frame);
        if next == 0 || next == keys.len() {
            return value(next.saturating_sub(1));
        }
        let from = next - 1;
        value(from) + (value(next) - value(from)) * self.along(keys[from], places, (frame - at(from)) / (at(next) - at(from)))
    }

    /// The name, place, turn, size and (with `fades`) opacity of a Rive node.
    fn placed(&mut self, ty: &str, i: usize, fades: bool) -> Map<String, J> {
        let (from, mut o) = (&self.objects[i], Map::new());
        o.insert("type".into(), json!(ty));
        self.call(&mut o, i, true);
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
                // (Nothing of a hidden Shape's own is in the document, for a key to be of.)
                let inside = if hidden { Vec::new() } else { self.inside[i].clone() };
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
                let (d, inwards) = self.outline(i, &|_, _| None);
                if inwards {
                    self.leave("corners rounded inwards (they are rounded outwards)");
                }
                o.insert("d".into(), json!(d));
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
    fn outline(&self, i: usize, over: &dyn Fn(usize, &str) -> Option<f64>) -> (String, bool) {
        // Each vertex: where it is, its handle in, its handle out (both the point itself
        // for a straight one) and its radius.
        type Vertex = ([f64; 2], [f64; 2], [f64; 2], f64);
        let mut points: Vec<Vertex> = Vec::new();
        let mut inverted = false;
        for &child in &self.inside[i] {
            let v = &self.objects[child];
            // (A number of the vertex: what `over` makes it, an animation's at a frame, or the file's.)
            let f = |of: &str| over(child, of).unwrap_or_else(|| v.f(of, 0.0));
            let at = [f("x"), f("y")];
            let polar = |turn: f64, far: f64| [at[0] + turn.cos() * far, at[1] + turn.sin() * far];
            points.push(match v.name() {
                "StraightVertex" => (at, at, at, f("radius")),
                "CubicDetachedVertex" => (at, polar(f("inRotation"), f("inDistance")), polar(f("outRotation"), f("outDistance")), f64::NAN),
                "CubicMirroredVertex" => (at, polar(f("rotation"), -f("distance")), polar(f("rotation"), f("distance")), f64::NAN),
                "CubicAsymmetricVertex" => (at, polar(f("rotation"), -f("inDistance")), polar(f("rotation"), f("outDistance")), f64::NAN),
                _ => continue,
            });
            inverted |= points.last().is_some_and(|p| p.3 < 0.0);
        }
        let closed = self.objects[i].u("isClosed", 0) != 0;
        let count = points.len();
        if count < 2 {
            return (String::new(), inverted);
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
        (d, inverted)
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
        self.call(&mut o, i, false);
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
                    self.call(&mut gradient, child, false);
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
                    let mut stops = Vec::new();
                    for at in self.inside[child].clone() {
                        let from = &self.objects[at];
                        if from.name() == "GradientStop" {
                            let color = if let Some(Val::Color(color)) = from.get("colorValue") { *color } else { 0xffff_ffff };
                            let mut stop = Map::new();
                            stop.insert("type".into(), json!("GradientStop"));
                            self.call(&mut stop, at, false);
                            stop.insert("position".into(), num(from.f("position", 0.0)));
                            stop.insert("color".into(), hex(color, fade));
                            stops.push(J::Object(stop));
                        }
                    }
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

/// The animations of the artboard whose places are `places` and whose objects go on to
/// `end`: after a LinearAnimation come the objects it keys, each with the properties
/// keyed, each of those with its keyframes.
fn animations(objects: &[Obj], places: &[usize], end: usize) -> Vec<Anim> {
    let (mut anims, mut on, mut open): (Vec<Anim>, Option<usize>, bool) = (Vec::new(), None, false);
    for (i, o) in objects.iter().enumerate().take(end).skip(places[0]) {
        match o.name() {
            "LinearAnimation" => {
                anims.push(Anim { at: i, tracks: Vec::new() });
                open = true;
            }
            // (A state machine's objects are not an animation's.)
            "StateMachine" => open = false,
            "KeyedObject" => on = places.get(o.u("objectId", 0) as usize).copied(),
            "KeyedProperty" if open => anims.last_mut().into_iter().for_each(|anim| anim.tracks.push((on, o.u("propertyKey", 0), Vec::new()))),
            name if open && name.starts_with("KeyFrame") => {
                anims.last_mut().and_then(|anim| anim.tracks.last_mut()).into_iter().for_each(|track| track.2.push(i))
            }
            _ => {}
        }
    }
    anims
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
    let (mut inside, mut up) = (vec![Vec::new(); objects.len()], vec![None; objects.len()]);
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
                up[i] = Some(parent);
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
    let mut r = Riv { objects: &objects, inside, left: BTreeMap::new(), stack: Vec::new(), up, names: BTreeMap::new(), made: BTreeSet::new() };
    let mut room = OUTLINES;
    if lost > 0 {
        r.left.insert("objects that nothing of their artboard holds".into(), lost);
    }
    let mut names = Names::default();
    let mut children = Vec::new();
    for (n, places) in boards.iter().enumerate() {
        let (i, from) = (places[0], &objects[places[0]]);
        // (Zuri's artboards are told apart by name.)
        let name = names.give(&from.text("name").filter(|name| !name.is_empty()).unwrap_or_else(|| "Artboard".into()), &|_| true);
        // What an animation keys is found by its name, which no other object of the
        // artboard may have: the file's name where that is so, or that and a number.
        let anims = animations(&objects, places, boards.get(n + 1).map_or(objects.len(), |next| next[0]));
        let mut heard: BTreeMap<String, usize> = BTreeMap::new();
        for name in places.iter().filter_map(|at| r.called(*at)) {
            *heard.entry(name).or_default() += 1;
        }
        let mut given = Names::default();
        for (object, key, frames) in anims.iter().flat_map(|anim| &anim.tracks) {
            let to = object.zip(u16::try_from(*key).ok().and_then(property)).and_then(|(object, of)| r.keyed(object, of.0));
            // (Only what a Track will be of: keys of a kind that is not imported name nothing.)
            if let Some((to, ..)) = to.filter(|to| !r.names.contains_key(&to.0) && r.kinds(frames, &to.2)) {
                let (own, kind) = (r.called(to), objects[to].name());
                let name =
                    given.give(own.as_deref().unwrap_or(kind), &|name| heard.get(name).copied().unwrap_or(0) <= usize::from(own.as_deref() == Some(name)));
                r.names.insert(to, name);
            }
        }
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
        let mut called = Names::default();
        for anim in &anims {
            let from = &objects[anim.at];
            // An animation with a work area plays that stretch of itself, and nothing of the
            // rest: its keys are that much earlier, and it is that long.
            let whole = (0.0, from.u("duration", 60) as f64);
            let (start, end) = Some((from.u("workStart", 0) as f64, from.u("workEnd", 0) as f64))
                .filter(|(start, end)| from.u("enableWorkArea", 0) != 0 && end > start)
                .unwrap_or(whole);
            let mut tracks = Vec::new();
            // The paths that have points keyed, each with what is keyed of them: the point,
            // its property, the keyframes.
            let mut outlines: BTreeMap<usize, Vec<_>> = BTreeMap::new();
            for (object, key, frames) in &anim.tracks {
                let of = u16::try_from(*key).ok().and_then(property).map(|property| property.0);
                let to = object.zip(of).and_then(|(object, of)| r.keyed(object, of)).filter(|to| r.made.contains(&to.0) && r.kinds(frames, &to.2));
                if let (Some((path, _, Turn::Outline)), Some(point), Some(of)) = (&to, object, of) {
                    for kind in frames.iter().filter_map(|k| r.curve(*k, places)?.err()).collect::<Vec<_>>() {
                        r.leave(&format!("eases that are a {kind} (they go straight)"));
                    }
                    outlines.entry(*path).or_default().push((*point, of, frames));
                    continue;
                }
                let keys: Option<Vec<J>> = to.as_ref().and_then(|(_, _, turn)| frames.iter().map(|k| r.key(*k, turn, start, places)).collect());
                match (to.and_then(|(to, property, _)| Some((r.names.get(&to)?.clone(), property))), keys) {
                    (Some((target, property)), Some(keys)) => tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys })),
                    _ => {
                        let what = object.map(|object| objects[object].name()).filter(|name| !name.is_empty()).unwrap_or("an object of no known kind");
                        r.leave(&format!("keys of {what} {}", of.map_or(key.to_string(), str::to_string)));
                    }
                }
            }
            // A path with points keyed is its outline at each frame from the first of their
            // keys to the last: Zuri goes straight from one outline to the next.
            for (path, keyed) in outlines {
                let weight = Cell::new(0usize);
                let keys = 'keys: {
                    let at = |k: &usize| objects[*k].u("frame", 0) as f64;
                    let outline = |frame: u64| {
                        let over = |point: usize, of: &str| keyed.iter().find(|k| k.0 == point && k.1 == of).map(|k| r.value_at(k.2, frame as f64, places));
                        r.outline(path, &over).0
                    };
                    let key = |frame: u64, d: &str| {
                        weight.set(weight.get() + d.len() + 16);
                        Map::from_iter([("type".to_string(), json!("Key")), ("frame".to_string(), num(frame as f64 - start)), ("value".to_string(), json!(d))])
                    };
                    // From each frame that has a key of a point to the next such frame, the
                    // outline is tried as one key that goes as the keys of points there do
                    // (where the points are keyed together, which they mostly are); where they
                    // go different ways, or the outlines between are not where that puts
                    // them, those are keys themselves.
                    let stops: Vec<u64> = keyed.iter().flat_map(|k| k.2).map(|k| at(k).clamp(start, end) as u64).collect::<BTreeSet<_>>().into_iter().collect();
                    let (mut keys, near) = (Vec::new(), w.max(h) / 2000.0);
                    for pair in stops.windows(2) {
                        if pair[1] - pair[0] > APART {
                            break 'keys Err("paths with keys of their points more than 10000 frames apart (they stand still)");
                        }
                        let mut run = Vec::new();
                        for frame in pair[0]..=pair[1] {
                            let d = outline(frame);
                            weight.set(weight.get() + d.len() / 32 + 1);
                            if weight.get() > room {
                                break 'keys Err(SPENT);
                            }
                            run.push((frame, d.split(|c: char| c == ' ' || c.is_ascii_alphabetic()).filter_map(|n| n.parse().ok()).collect::<Vec<f64>>(), d));
                        }
                        let mut here = keyed
                            .iter()
                            .filter_map(|k| k.2.get(k.2.partition_point(|key| at(key) < pair[0] as f64)).copied().filter(|key| at(key) == pair[0] as f64));
                        let way = |k: usize| [0.25, 0.75].map(|part| r.along(k, places, part));
                        let lead = here.next().filter(|lead| here.all(|k| way(k) == way(*lead)));
                        let seen: Vec<(u64, Vec<f64>)> = run.iter().map(|(frame, numbers, _)| (*frame, numbers.clone())).collect();
                        match lead.filter(|k| goes(&seen, &|way| r.along(*k, places, way), near)) {
                            Some(k) => {
                                let mut o = key(pair[0], &run[0].2);
                                r.eased(&mut o, k, places);
                                keys.push(J::Object(o));
                            }
                            None => keys.extend(thin(&seen, near).into_iter().map(|at| J::Object(key(run[at].0, &run[at].2)))),
                        }
                    }
                    keys.extend(stops.last().map(|last| J::Object(key(*last, &outline(*last)))));
                    if weight.get() > room {
                        break 'keys Err(SPENT);
                    }
                    Ok(keys)
                };
                // (What was looked at is spent whether or not it came to keys.)
                room = room.saturating_sub(weight.get());
                match (keys, r.names.get(&path)) {
                    (Ok(keys), Some(target)) => tracks.push(json!({ "type": "Track", "target": target, "property": "d", "children": keys })),
                    (Err(why), _) => r.leave(why),
                    _ => {}
                }
            }
            if from.u("quantize", 0) != 0 {
                r.leave("animations that go a whole frame at a time (they go smoothly)");
            }
            let mut o = Map::new();
            o.insert("type".into(), json!("Animation"));
            let name = called.give(&from.text("name").filter(|name| !name.is_empty()).unwrap_or_else(|| "Animation".into()), &|_| true);
            o.insert("name".into(), json!(name));
            o.insert("fps".into(), num(from.u("fps", 60).max(1) as f64));
            o.insert("duration".into(), num(end - start));
            Riv::name_of(&mut o, "loop", from.u("loopValue", 0), &["oneshot", "loop", "pingpong"]);
            put(&mut o, "speed", num(from.f("speed", 1.0)), 1.0);
            o.insert("children".into(), J::Array(tracks));
            inside.push(J::Object(o));
        }
        children.push(json!({ "type": "Artboard", "name": name, "width": num(w), "height": num(h), "clip": from.u("clip", 0) != 0, "children": inside }));
    }
    // What is not in an artboard at all, or in one and not in its tree: state machines,
    // view models, assets.
    for o in &objects {
        if matches!(o.name(), "StateMachine" | "ViewModel" | "ImageAsset" | "FontAsset" | "AudioAsset") {
            r.leave(o.name());
        }
    }
    let notes = r.left.iter().map(|(what, count)| if *count > 1 { format!("{what} ({count})") } else { what.clone() }).collect();
    Ok((json!({ "zuri": 1, "children": children }), notes))
}
