//! Rive's runtime format (`.riv`) to Zuri source: each artboard with its groups, shapes,
//! paths and paints, as they stand in the design, its animations and its state machines.
//! What Zuri has nothing for yet is left out and named in the notes.
//!
//! Read against Rive's description of the format (rive.app/docs/runtimes/advanced-topic/
//! format, 2026-11-29) and, for what a page cannot say (which number is which property,
//! what a property is when the file leaves it out, where a rectangle's corners are,
//! which way the layers stack), the source of rive-runtime at the commit `riv_keys.rs`
//! names: `runtime_header.hpp`, `core/binary_reader.cpp`, `file.cpp`, `artboard.cpp`,
//! `transform_component.cpp` and `shapes/*.cpp`.

use crate::riv_keys::{ASSETS, PROPS, TYPES};
use crate::{lottie::num, svg::put};
use serde_json::{json, Map, Value as J};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
// (A property's value, as it is written: a bool is kept as 0 or 1.)
use read_fonts::TableProvider;
use zuri_core::font::{Font, GlyphId, Tag};
use zuri_core::geom::{pt, Mat};
use zuri_core::instance::{cubic_ease, elastic_ease, elastic_key, MAX_NESTED};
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

/// The number at `at` in `data`, in sevens of bits, the least first (the top bit of a
/// byte says there is more); `at` is moved past it.
fn varuint(data: &[u8], at: &mut usize) -> Option<u64> {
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
    let varuint = |at: &mut usize| varuint(data, at);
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

/// A view model's properties that are Properties of Zuri's, by their numbers in it: each
/// Property's name and kind.
type Properties = BTreeMap<u64, (String, &'static str)>;

/// What a chain of a file's converters does, where Zuri can say it: a number times `mul`
/// plus `add`, a bool turned over (`not`), and then, where it is made a string, written
/// as `text` says (a Bind's text properties).
#[derive(PartialEq)]
struct Converted {
    mul: f64,
    add: f64,
    not: bool,
    text: Option<Map<String, J>>,
}

/// Whether the object at `at` has binds of its own: a bind binds the object before it.
fn objects_bound(objects: &[Obj], at: usize) -> bool {
    objects.get(at + 1).is_some_and(|next| next.name().starts_with("DataBind"))
}

/// What no converter does.
const SAME: Converted = Converted { mul: 1.0, add: 0.0, not: false, text: None };

/// A file's manifest: names by number, and paths (of names) by number.
type Manifest = (BTreeMap<u64, String>, BTreeMap<u64, Vec<u64>>);

/// Each view model's instances, in order; each instance's values, by property; each list
/// value's items, each a view model and its instance's number.
type Vms = (BTreeMap<u64, Vec<usize>>, BTreeMap<usize, BTreeMap<u64, usize>>, BTreeMap<usize, Vec<(u64, u64)>>);
/// A component list's items: each a view model and its instance.
type Items = Vec<(u64, usize)>;

struct Riv<'a> {
    objects: &'a [Obj],
    /// Blend and direct states blend as Rive's (`stack`), as the person importing asked.
    rive_blend: bool,
    /// The animations, by their number among the artboard's, that key a custom color that is
    /// a Property: Zuri's blend that resets lays such a color over what it is.
    tinting: BTreeSet<usize>,
    /// The values the custom properties bound back give their Properties as they start (the
    /// key, `value` or `textValue`), and the artboards whose Properties so start.
    starts: Vec<(String, (&'static str, J))>,
    /// The paths in groups that a Shape holds: where those groups put them in it, and where
    /// each path stands in them (its own place).
    carried: BTreeMap<usize, (Mat, Mat)>,
    /// What the file binds: a group inside a Shape that is bound moves none of its paths.
    driven: BTreeSet<usize>,
    /// The Texts set in a group (placed by another point, or holding what is drawn).
    grouped_texts: BTreeSet<usize>,
    started: BTreeSet<usize>,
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
    /// For each ClippingShape that is on, the one Shape that what it names is or holds, or
    /// what it names where that holds several, or why there is none.
    sources: BTreeMap<usize, std::result::Result<usize, &'static str>>,
    /// The names of the Shapes that are in the document as a Shape (not as a group of
    /// what they hold and themselves), and of what clips by several: what a Clip can be to.
    whole: BTreeSet<String>,
    /// For each point of a path that is bound to bones (a vertex: itself, its handle in,
    /// its handle out): its four shares, each with which of the path's bones it is of
    /// (one past the last for the one that stands still).
    bent: BTreeMap<usize, [Bent; 3]>,
    /// For each such path: see `Tendons`.
    tendons: BTreeMap<usize, Tendons>,
    /// The bound paths whose Skins are not written after all: their points are put
    /// where they were bound.
    baked: BTreeSet<usize>,
    /// What is keyed: each object with the key of a property of it.
    moving: BTreeSet<(usize, u64)>,
    /// What a constraint places.
    placed: BTreeSet<usize>,
    /// How many shares may yet be written: see `SHARES`.
    shares: usize,
    /// How many objects may yet be written over again: see `COPIES`.
    copies: usize,
    /// The name of a bone that stands still, where the artboard in hand has points that
    /// no bone holds, or holds in part: Zuri's share of a point is among its bones.
    still: Option<String>,
    /// The file's assets, in its order: an Image names its picture by its number there.
    assets: Vec<usize>,
    /// The pictures and the fonts that are in the document, each by the name it has there.
    pictures: BTreeMap<usize, String>,
    named: Names,
    /// For each run of a text, its style.
    styled: BTreeMap<usize, usize>,
    /// For each text modifier range that is of one run of its text, that run.
    ranged: BTreeMap<usize, usize>,
    /// For each NestedArtboard that is in the document: what it says of itself there
    /// (its artboard, what it plays), and whether it is off its own place.
    nests: BTreeMap<usize, (Map<String, J>, bool)>,
    /// The nested artboards' inputs that are keyed, each with the host's Property that keys
    /// them (bound into them); and the custom properties that are the view model's (bound
    /// back to it as they are), each with that Property, which their keys key.
    fed: BTreeMap<usize, String>,
    /// Of those, the nested artboards' inputs that a Listener or a Transition changes: their
    /// Property is bound into them both ways, so what the nested artboard does to one comes up.
    shared: BTreeSet<usize>,
    /// The NestedSimpleAnimations that nested artboards play, each with what has its `speed`
    /// in Zuri (its nested artboard, or its Play: itself), its speed, and whether it is held
    /// (not playing, and keyed to play by no animation): that `speed` is its speed and its play.
    paced: BTreeMap<usize, (usize, f64, bool)>,
    /// What each nested artboard plays past the first: Zuri's Plays (the NestedSimpleAnimation,
    /// the Animation's name there, its speed).
    also: BTreeMap<usize, Vec<(usize, String, f64)>>,
    /// Of each artboard, the artboards its nested artboards that are made are of.
    nested: Vec<Vec<usize>>,
    /// For each of those, a name for the group it is in where it is in one (a host
    /// finds a nested artboard by its own name, and a Track the group by this one);
    /// and those that are in one.
    aside: BTreeMap<usize, String>,
    wrapped: BTreeSet<usize>,
    /// The artboard's view model, by its number, and its properties that are Properties
    /// (their names and kinds) by theirs; and their numbers by the names the file gives them.
    model: (Option<u64>, Properties, BTreeMap<String, u64>),
    manifest: Manifest,
    /// The Solos whose shown group is keyed, and of each the place of each group it shows
    /// by its number among what it holds, as Zuri's `solo` counts them (from 1).
    switched: BTreeSet<usize>,
    solos: BTreeMap<usize, BTreeMap<usize, u64>>,
    /// The name of each input of each machine of each artboard, by those numbers; and the
    /// artboard and machine being made.
    inputs: BTreeMap<(usize, usize, u64), (String, &'static str)>,
    making: (usize, usize),
    /// Each view model's instances (by number), each instance's values (by its property's
    /// number), each list's items (a view model and an instance of it, by numbers).
    vms: Vms,
    /// Of each component list its items (a view model, and the instance), from its bind;
    /// the lists made, to have Starts once their artboards' Properties have names (the
    /// artboard, the list, the artboard of its items, the items); and each artboard's
    /// name and view model; each artboard's Properties; an enum Property's Options, how
    /// many, by its view model and its number.
    lists: BTreeMap<usize, Items>,
    listed: Vec<(usize, usize, usize, Items)>,
    boarded: Vec<(String, Option<u64>, bool)>,
    properties: BTreeMap<usize, Properties>,
    /// The places of the artboard being made: an id is a place among them.
    places: Vec<usize>,
    /// Each artboard's places (its objects, by their ids within it).
    boards: Vec<Vec<usize>>,
    /// Whether a layout's own place, turn and scale count (files of 7.3 on: before, Rive
    /// wrote them and placed it where it is laid out alone, `layout_component.cpp`).
    composes: bool,
    /// The file's converters (a converter is a number among them), and what is in each
    /// group of them: the numbers of its items' converters, in turn.
    converters: (Vec<usize>, BTreeMap<usize, Vec<u64>>),
    /// What each constraint that has a target follows.
    aims: BTreeMap<usize, usize>,
    /// Each ScrollBarConstraint's content: the layout its ScrollConstraint scrolls.
    bars: BTreeMap<usize, usize>,
    /// For each Text that a Transform constraint puts something at a point of the box of,
    /// and each Shape that a FollowPath constraint goes along: a name for the Text or
    /// the Shape inside its group (whose box or outline that is), where it is in one;
    /// and those that are.
    boxes: BTreeMap<usize, String>,
    boxed: BTreeSet<usize>,
}

/// How much further on a text modifier range's end is written: Rive's range holds a unit
/// whose middle is at its end, and Zuri's does not.
const NUDGE: f64 = 1e-5;

/// How wide a shaper has a font's glyphs: as Zuri reads them, within its limits. (Their boxes, for a
/// mark's place, change no width.)
struct Wide<'a, 'b>(&'a Font<'b>);

impl harfrust::FontFuncs for Wide<'_, '_> {
    fn glyph_h_advance(&self, _: &harfrust::ShaperFont, glyph: GlyphId) -> i32 {
        self.0.advance(glyph) as i32
    }
    fn glyph_extents(&self, _: &harfrust::ShaperFont, _: GlyphId) -> Option<harfrust::GlyphExtents> {
        None
    }
}

/// The tag of a font's weight axis, 'wght', as four letters in a number.
const WGHT: u64 = 0x7767_6874;

/// What a keyframe of Rive's eases by: a cubic curve's two handles; an elastic swing
/// (in 0, out 1 or both 2, how far, how long a swing takes); or another kind, named.
enum Curve {
    Cubic([f64; 4]),
    /// A curve of values between two keys of one value: its handles' places along, and their
    /// heights from that value. It goes away and back (`bulge`).
    Bulge([f64; 4]),
    Elastic(usize, f64, f64),
    Other(&'static str),
}

/// How far from its value a curve of values between two keys of that value is, `way` of the
/// time along: Rive's cubic of its heights, with both ends at 0. (`cubic_ease` of heights a
/// third and two thirds is the curve's own parameter, at which the heights' cubic is that, less
/// its end's part.)
fn bulge([x1, d1, x2, d2]: [f64; 4], way: f64) -> f64 {
    let [x1, d1, x2, d2, way] = [x1, d1, x2, d2, way].map(|v| v as f32);
    let s = cubic_ease([x1, 1.0 / 3.0, x2, 2.0 / 3.0], way);
    f64::from(cubic_ease([x1, d1, x2, d2], way) - s * s * s)
}

#[test]
fn a_bulge_goes_away_and_back() {
    // Straight in time (handles a third and two thirds along), heights 3 and 3: at the middle
    // 3 * 3/8 + 3 * 3/8 = 2.25; at the ends nothing; even both ways.
    let b = |way| bulge([1.0 / 3.0, 3.0, 2.0 / 3.0, 3.0], way);
    assert!(b(0.0).abs() < 1e-4 && b(1.0).abs() < 1e-4 && (b(0.5) - 2.25).abs() < 1e-3 && (b(0.25) - b(0.75)).abs() < 1e-3, "{} {}", b(0.5), b(0.25));
}

#[test]
fn a_manifest_is_read_a_whole_section_at_a_time() {
    // Names: one, "a" as 4. Paths: 8 is [4], with a byte over (left out whole, as Rive's
    // is); a section of a kind not known, which would read as paths (skipped); paths: 9
    // is [4].
    let bytes = [vec![0, 4, 1, 4, 1, b'a'], vec![1, 5, 1, 8, 1, 4, 0], vec![5, 4, 1, 6, 1, 4], vec![1, 4, 1, 9, 1, 4]].concat();
    let (names, paths) = manifest(&bytes);
    assert_eq!((names.get(&4).map(String::as_str), paths.get(&9), paths.len()), (Some("a"), Some(&vec![4]), 1));
}

#[test]
fn rive_keys_are_named_as_the_web_names_them() {
    let names: Vec<_> = [32, 39, 49, 65, 90, 93, 257, 262, 265, 290, 313, 320, 335, 336, 343, 348, 161, 314, 999].into_iter().map(key_name).collect();
    let want = [" ", "'", "1", "a", "z", "]", "Enter", "ArrowRight", "ArrowUp", "F1", "F24", "0", "Enter", "=", "Meta", "ContextMenu"];
    assert_eq!(names, want.iter().map(|name| Some(name.to_string())).chain([None, None, None]).collect::<Vec<_>>());
}

#[test]
fn ids_are_read_in_sevens_of_bits() {
    assert_eq!(ids(&[0, 0x80, 0x01, 5]), [0, 128, 5]);
}

/// The two handles of a cubic ease, as Rive's are unless said.
fn handles(curve: &Obj) -> [f64; 4] {
    [("x1", 0.42), ("y1", 0.0), ("x2", 0.58), ("y2", 1.0)].map(|(of, rest)| curve.f(of, rest))
}

/// Whether a Rive object of the kind `name` is a path of a Shape.
fn is_path(name: &str) -> bool {
    matches!(name, "Rectangle" | "Ellipse" | "Polygon" | "Star" | "Triangle" | "PointsPath")
}

/// Why a constraint is left out that follows what has no place of its own in the
/// document (a path, a point), or is not in it (what a Solo does not show).
const UNSEEN: &str = "constraints that follow what is not in the document";

/// The kinds of a view model's properties that are Zuri's Properties: the property's
/// class, the class of its value in an instance, and the kind of Property.
const KINDS: [(&str, &str, &str); 6] = [
    ("ViewModelPropertyNumber", "ViewModelInstanceNumber", "number"),
    ("ViewModelPropertyBoolean", "ViewModelInstanceBoolean", "bool"),
    ("ViewModelPropertyString", "ViewModelInstanceString", "string"),
    ("ViewModelPropertyColor", "ViewModelInstanceColor", "color"),
    ("ViewModelPropertyTrigger", "ViewModelInstanceTrigger", "trigger"),
    ("ViewModelPropertyEnumCustom", "ViewModelInstanceEnum", "enum"),
];

/// What is said of a blend state of Rive's (see where blend states come in).
const BLENDED: &str = "blend states (Rive mixes each animation into what the frame before left, so a blend settles elsewhere than Zuri's even mix: `zuri import --rive-blend` has Rive's, and the editor asks)";
// (The editor asks only where a note begins "blend states": `apps/editor/src/io/files.ts`.)

/// Rive's constraints that come in, in the order of Zuri's `constrain`.
const CONSTRAINTS: [&str; 7] =
    ["TranslationConstraint", "RotationConstraint", "ScaleConstraint", "TransformConstraint", "DistanceConstraint", "FollowPathConstraint", "IKConstraint"];

/// Why a clipping is left out.
const NOT_ONE: &str = "clipping by what is not in the document (it is drawn whole)";
const SEVERAL: &str = "clipping by what holds several Shapes and is no group (a layout: it is drawn whole)";

/// Whether a Rive key of `key` places what it keys, or what is in it: its place, turn and
/// size, a bone's length, a root bone's place.
fn places_it(key: u64) -> bool {
    matches!(key, 13..=17 | 89..=91)
}

/// Whether `m` only moves what it places: no turn, size nor mirror (to a float's rounding).
fn only_moves(m: &Mat) -> bool {
    [m.a - 1.0, m.b, m.c, m.d - 1.0].iter().all(|v| v.abs() < 1e-5)
}

/// Where a group whose place, turn (in radians) and size `value` gives (by name, with its
/// rest) puts what it holds.
fn placed(value: impl Fn(&str, f32) -> f64) -> Mat {
    let f = |name, rest| value(name, rest) as f32;
    Mat::trs(f("x", 0.0), f("y", 0.0), value("rotation", 0.0).to_degrees() as f32, f("scaleX", 1.0), f("scaleY", 1.0))
}

/// Whether `m` turns and sizes what it places unevenly (a skew), which Zuri's place cannot say.
fn skewed(m: &Mat) -> bool {
    (m.a * m.c + m.b * m.d).abs() > 1e-4 * (m.a.hypot(m.b) * m.c.hypot(m.d)).max(1e-12)
}

/// Said of paths in a group inside a Shape that the groups turn and size unevenly.
const SKEWED: &str = "paths in a group inside a Shape that turns and sizes them unevenly (left out)";

/// Said of a state's events that its ways in and out cannot all fire.
const STATE_EVENTS: &str = "events a state fires as it is left by the any state's ways, or as it is come to by none";

/// Said of keys or binds of a Text's size that Zuri's Text cannot take as Rive's does.
const TEXT_SIZE: &str =
    "keys or binds of a Text's size where it is set in a group, set from its middle or end, or where it comes to nothing (Zuri's box is then none)";

/// Said of paths in a group inside a Shape that the group's keys would move as they cannot.
const GROUP_MOVES: &str = "paths in a group inside a Shape that moves (they stand where it is in the design)";

/// Said of a blend stacked as Rive's of an animation that keys a custom color.
const TINTED: &str = "blends stacked as Rive's, or direct, of animations that key a custom color (it is laid over what it is each frame, not faded from where it began nor put back first)";

/// Said of custom properties whose own values start their Properties where those are a
/// list's copies' or shared with a host: each copy starts as its item or its host has it.
const COPIED: &str = "custom properties with a value of their own in an artboard that a list copies or that shares its host's view model (each copy starts as its item or its host has it)";

/// The place of nothing: what a ClippingShape clips to where what it names holds no Shape
/// that shows. Rive's clips all of it away, and Zuri's Clip to a group with nothing in it.
const NOTHING: usize = usize::MAX;

/// A point of a path that is bound to bones: its four shares, each with the bone it is
/// of (one past the last for the bone that stands still).
type Bent = [(usize, f64); 4];

/// The bones a path is bound to; how it was bound to each (and to the bone that stands
/// still, last); how large a thing of the artboard's measure is in the path's; and what
/// puts a point where it was bound, in the path's own space (for a path that is not
/// bound after all).
type Tendons = (Vec<Option<usize>>, Vec<Mat>, f64, Mat);

/// A vertex of a Rive path: where it is, its handle in, its handle out (both the point
/// itself for a straight one) and its radius (not a number for one with handles).
type Vertex = ([f64; 2], [f64; 2], [f64; 2], f64);

/// Takes the name off `o` and off all it holds.
fn unnamed(o: &mut J) {
    if let Some(o) = o.as_object_mut() {
        o.remove("name");
        o.get_mut("children").and_then(J::as_array_mut).into_iter().flatten().for_each(unnamed);
    }
}

/// The object `o` is, or one it holds, that is named `name`.
fn named<'a>(o: &'a J, name: &str) -> Option<&'a J> {
    if o.get("name").and_then(J::as_str) == Some(name) {
        return Some(o);
    }
    o.get("children")?.as_array()?.iter().find_map(|child| named(child, name))
}

/// Takes out of `o`, and of what it holds, the Clips to what is not in the document as
/// a Shape (`whole` are the names of what is) and the Skins to what is not there as a
/// bone (`bones`), and counts each.
fn settle(o: &mut J, whole: &BTreeSet<String>, bones: &BTreeSet<String>, gone: &mut [usize; 2]) {
    let Some(children) = o.get_mut("children").and_then(J::as_array_mut) else { return };
    for (n, (kind, to, among)) in [("Clip", "source", whole), ("Skin", "target", bones)].into_iter().enumerate() {
        let before = children.len();
        children.retain(|child| child["type"] != kind || child[to].as_str().is_some_and(|name| among.contains(name)));
        gone[n] += before - children.len();
    }
    children.iter_mut().for_each(|child| settle(child, whole, bones, gone));
}

/// Where the middle of a path's box is, placed by the point of it at `originX` and `originY`
/// (its middle unless said) as it is turned and sized: Zuri's place of it. Each of its
/// numbers is `value(name, or)`.
fn middle(from: &Obj, value: &dyn Fn(&str, f32) -> f64) -> [f64; 2] {
    let off = (
        (0.5 - from.f("originX", 0.5)) * value("width", 0.0) * value("scaleX", 1.0),
        (0.5 - from.f("originY", 0.5)) * value("height", 0.0) * value("scaleY", 1.0),
    );
    let (sin, cos) = value("rotation", 0.0).sin_cos();
    [value("x", 0.0) + off.0 * cos - off.1 * sin, value("y", 0.0) + off.0 * sin + off.1 * cos]
}

/// What is done to a key's value on the way: nothing, radians to degrees, a move by so
/// much, or a color with its alpha faded by so much. A key of a point of a path is no
/// key of the document's: the path's outline is, frame by frame.
enum Turn {
    Same,
    /// The other way: a dash offset (Rive's moves the pattern on, Zuri's back).
    Negated,
    /// A hair further on, and not rounded: a text modifier range's end (see `NUDGE`).
    Nudged,
    Degrees,
    Moved(f64),
    /// Times the first and plus the second: the middle of a path placed by another point.
    Scaled(f64, f64),
    Color(f64),
    Outline,
    /// A string: a text's.
    Text,
}

impl Turn {
    /// The number `v` turned so.
    fn of(&self, v: f64) -> f64 {
        match self {
            Turn::Negated => -v,
            Turn::Nudged => v + NUDGE,
            Turn::Degrees => v.to_degrees(),
            Turn::Moved(by) => v + by,
            Turn::Scaled(times, plus) => v * times + plus,
            _ => v,
        }
    }
}

/// How much the outlines keyed in one file may weigh: one that becomes a key weighs
/// its length (so 8 MB of them at most are written), one that is only looked at a 32nd
/// of that (so 256 MB at most are made). A path whose points are keyed is looked at a
/// frame at a time, and a file may say it has any number of frames.
// ponytail: an outline a frame is the heavy way, in the importing and in the file: keys
// of the points themselves, in the runtime, would need neither figure (the todo has it).
const OUTLINES: usize = 8 << 20;

/// Rive's comparisons of a number, by Zuri's names.
const OPS: [&str; 6] = ["eq", "ne", "le", "ge", "lt", "gt"];

/// How many shares of points the Skins of one file may have. A Skin has one for every
/// point of its path, and a path a Skin for every bone that holds any of it, which may
/// be 255 bones: that many times the size of the file.
// ponytail: a path past this is not bound at all (it stands as in the design): a Skin
// that named the points it holds, in the file, would have no such number.
const SHARES: usize = 4 << 20;

/// How many objects may be written over again in one file, past those it has itself: the
/// events of a state for each way out of it, the values of a list's items, the paints of a
/// style for each run in it, the properties of a view model in others. Each is a product of
/// two numbers the file has, so a small one could come to gigabytes.
const COPIES: usize = 1 << 18;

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

impl<'a> Riv<'a> {
    fn leave(&mut self, what: &str) {
        *self.left.entry(what.to_string()).or_default() += 1;
    }

    /// Whether `n` more objects may be written over again (see `COPIES`); said where not.
    fn copy(&mut self, n: usize) -> bool {
        let left = self.copies.checked_sub(n);
        match left {
            Some(left) => self.copies = left,
            None => self.leave("what one thing in the file makes many times over, past what a file may have of it"),
        }
        left.is_some()
    }

    /// Whether the object `at` is of a kind with a place of its own, which a Joystick's handle
    /// follows and a DrawTarget is over or under (not a path, a paint or a joystick).
    fn placed_thing(&self, at: usize) -> bool {
        ["Node", "Shape", "Image", "Text", "NestedArtboard", "ArtboardComponentList", "Bone", "RootBone", "Solo", "LayoutComponent"]
            .contains(&self.objects[at].name())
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
        let path = self.rounded(i).is_some();
        let sized = matches!(from.name(), "Rectangle" | "Ellipse" | "Polygon" | "Star") && !path;
        // (A path that is not placed by its middle is put where its middle comes to be, by
        // its size and its turn: a key of any of those would move it another way; its size
        // alone is keyed with its middle, `middle_keys`.)
        if self.off_middle(i) {
            return None;
        }
        // (A path in groups that a Shape holds is placed by them: its place keyed is moved by
        // where they put it, where they only move it; under groups that turn or size it, its
        // place, turn and size keyed are none.)
        if let Some(m) = self.chain(i) {
            let moved = only_moves(&m);
            match property {
                "x" if moved => return Some((i, "x", Turn::Moved(f64::from(m.tx)))),
                "y" if moved => return Some((i, "y", Turn::Moved(f64::from(m.ty)))),
                "x" | "y" | "rotation" | "scaleX" | "scaleY" if !moved => return None,
                _ => {}
            }
        }
        let group = matches!(from.name(), "Node" | "Shape" | "Image" | "Text" | "NestedArtboard" | "RootBone" | "Solo" | "Bone");
        let turned = group || sized || path || matches!(from.name(), "PointsPath" | "Triangle");
        // A paint's trim is the paint's own in Zuri.
        let paint = || above(i).filter(|paint| matches!(paint.1.name(), "Stroke" | "Fill")).map(|paint| paint.0);
        let trim = |to: &'static str| paint().map(|paint| (paint, to, Turn::Same));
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
            ("RootBone" | "Bone", "length") => (property, Turn::Same),
            (_, "width" | "height") if sized => (property, Turn::Same),
            ("Star", "innerRadius") | ("Stroke", "thickness") | ("GradientStop", "position") => (property, Turn::Same),
            // (Not of one that is a path: a trimmed one, begun as Rive's.)
            ("Rectangle", "cornerRadiusTL") if !path => ("radius", Turn::Same),
            // (Linked, Rive's are all the first's: one of the others keyed changes nothing.)
            ("Rectangle", "cornerRadiusTR") if !path && from.u("linkCornerRadius", 1) == 0 => ("radiusTR", Turn::Same),
            ("Rectangle", "cornerRadiusBR") if !path && from.u("linkCornerRadius", 1) == 0 => ("radiusBR", Turn::Same),
            ("Rectangle", "cornerRadiusBL") if !path && from.u("linkCornerRadius", 1) == 0 => ("radiusBL", Turn::Same),
            ("LinearGradient" | "RadialGradient", "startX") => ("x0", Turn::Moved(origin().0)),
            ("LinearGradient" | "RadialGradient", "startY") => ("y0", Turn::Moved(origin().1)),
            ("LinearGradient", "endX") => ("x1", Turn::Moved(origin().0)),
            ("LinearGradient", "endY") => ("y1", Turn::Moved(origin().1)),
            // (A gradient's own opacity is in the alpha of its stops.)
            ("GradientStop", "colorValue") => ("color", Turn::Color(above(i)?.1.f("opacity", 1.0))),
            // (A joystick's handle, from -1 to 1, as Zuri's.)
            ("Joystick", "x") => ("handleX", Turn::Same),
            ("Joystick", "y") => ("handleY", Turn::Same),
            ("TrimPath", "start") => return trim("trimStart"),
            ("TrimPath", "end") => return trim("trimEnd"),
            ("TrimPath", "offset") => return trim("trimOffset"),
            // A stroke's dashes are the stroke's own too: the first is its dash, the second
            // its gap (none that is a share of the path's length is brought in).
            ("DashPath", "offset") => {
                let stroke = above(i).filter(|stroke| stroke.1.name() == "Stroke" && from.u("offsetIsPercentage", 0) == 0 && self.dashed(i))?.0;
                return Some((stroke, "dashOffset", Turn::Negated));
            }
            // A scroll constraint's are its content's, the Layout that scrolls, of the way it
            // scrolls (Rive's offset is how far the content has moved: back; its percent, from 0
            // to 1, is Zuri's progress).
            ("ScrollConstraint", "scrollOffsetX" | "scrollOffsetY" | "scrollPercentX" | "scrollPercentY" | "scrollIndex") => {
                let content = above(i).filter(|content| content.1.name() == "LayoutComponent")?.0;
                // (Zuri's goes along its content's flow, down where a row wraps, as `scrolling` says.)
                let style = self.style(content);
                let row = style.is_some_and(|style| style.u("flexDirectionValue", 2) >= 2);
                let axis = if row == style.is_some_and(|style| style.u("flexWrapValue", 0) != 0) { "Y" } else { "X" };
                return match property {
                    "scrollIndex" => Some((content, "scrollIndex", Turn::Same)),
                    // (One that goes round has no part of the way: its progress stays 0.)
                    _ if !property.ends_with(axis) || (property.starts_with("scrollPercent") && from.u("infinite", 0) != 0) => None,
                    _ if property.starts_with("scrollOffset") => Some((content, "scrolled", Turn::Negated)),
                    _ => Some((content, "scrollProgress", Turn::Same)),
                };
            }
            // A constraint is a Constraint: what it says is its own, of the axis it copies.
            (kind, _) if CONSTRAINTS.contains(&kind) => {
                // (The one axis a place or a size is copied on, or a turn's: Zuri's rate and
                // limits are of both axes alike, so of one that copies both, keys of either's
                // are none.)
                let turn = kind == "RotationConstraint";
                let (x, y) = (from.u("doesCopy", 1) != 0, !turn && from.u("doesCopyY", 1) != 0);
                let axis = match (x, y) {
                    (true, false) => "",
                    (false, true) => "Y",
                    _ => return self.keyed_whole(i, kind, property),
                };
                let limit = if turn { Turn::Degrees } else { Turn::Same };
                // (A limit that it does not keep to, keyed, is none.)
                let kept = |flag: &str| from.u(&format!("{flag}{axis}"), 0) != 0;
                return match property.strip_suffix(axis) {
                    Some("copyFactor") => Some((i, "factor", Turn::Same)),
                    Some("minValue") if kept("min") => Some((i, "min", limit)),
                    Some("maxValue") if kept("max") => Some((i, "max", limit)),
                    _ => self.keyed_whole(i, kind, property),
                };
            }
            // A text modifier group is a Modifier, and its first range is that Modifier's.
            // (Of what its flags say it changes.)
            ("TextModifierGroup", "rotation") if from.u("modifierFlags", 0) & 8 != 0 => ("rotation", Turn::Degrees),
            ("TextModifierGroup", "x" | "y") if from.u("modifierFlags", 0) & 4 != 0 => (property, Turn::Same),
            ("TextModifierGroup", "scaleX" | "scaleY") if from.u("modifierFlags", 0) & 16 != 0 => (property, Turn::Same),
            ("TextModifierGroup", "opacity") if from.u("modifierFlags", 0) & 96 == 96 => (property, Turn::Same),
            ("TextModifierRange", "modifyFrom" | "modifyTo" | "offset" | "strength") => {
                let (group, _) = above(i).filter(|group| group.1.name() == "TextModifierGroup")?;
                let (to, turn) = match property {
                    "modifyFrom" => ("start", Turn::Same),
                    // (As at rest, a hair further on.)
                    "modifyTo" => ("end", Turn::Nudged),
                    "offset" => ("shift", Turn::Same),
                    _ => ("strength", Turn::Same),
                };
                // (A further range is a Range of its own, where it comes in.)
                return Some(if self.ranges(group).next() == Some(i) { (group, to, turn) } else { (i, to, turn) });
            }
            ("Dash", "length") => {
                let (dashes, _) = above(i)?;
                let at = self.inside[dashes].iter().filter(|dash| self.objects[**dash].name() == "Dash").position(|dash| *dash == i)?;
                let stroke = above(dashes).filter(|stroke| stroke.1.name() == "Stroke" && self.dashed(dashes))?.0;
                return ["dash", "gap"].get(at).map(|to| (stroke, *to, Turn::Same));
            }
            // A paint's color is the paint's own in Zuri; and so are its soft edges.
            ("SolidColor", "colorValue") => return Some((paint()?, "color", Turn::Color(1.0))),
            // (A layout's margins in points are its own.)
            ("LayoutComponentStyle", "marginLeft" | "marginTop" | "marginRight" | "marginBottom") if from.u(&format!("{property}UnitsValue"), 0) == 1 => {
                return self.styled(i).map(|layout| (layout, property, Turn::Same));
            }
            ("LayoutComponent", "opacity") => (property, Turn::Same),
            // (A layout placed absolutely by a side, in points, is placed by its `x` or `y`:
            // from its start, or against its end where its start says nothing. See `layout`.)
            // (Not where the units of its sides are keyed too: 621 to 624.)
            ("LayoutComponentStyle", side) if side.starts_with("position") && from.u("positionTypeValue", 1) == 2 => {
                if (621..=624).any(|units| self.moving.contains(&(i, units))) {
                    return None;
                }
                let layout = self.styled(i)?;
                let of = &self.objects[layout];
                let (start, at) = match &side[8..] {
                    "Left" | "Right" => ("Left", "x"),
                    "Top" | "Bottom" => ("Top", "y"),
                    _ => return None,
                };
                let points = |side: &str| from.u(&format!("position{side}UnitsValue"), 0);
                let own = if self.composes { of.f(at, 0.0) } else { 0.0 };
                return match (&side[8..] == start, points(start)) {
                    (true, 1) => Some((layout, at, Turn::Moved(own))),
                    (false, 0 | 3) if points(&side[8..]) == 1 && own == 0.0 => Some((layout, at, Turn::Negated)),
                    _ => None,
                };
            }
            // (A layout's length that is fixed, in points, is its own.)
            ("LayoutComponent", "width" | "height") => {
                let scale = if property == "width" { "layoutWidthScaleType" } else { "layoutHeightScaleType" };
                let fixed = |style: &Obj| style.u(scale, 0) == 0 && style.u(&format!("{property}UnitsValue"), 1) == 1;
                return self.style(i).is_none_or(fixed).then_some((i, property, Turn::Same));
            }
            // (A run's text is its own.)
            ("TextValueRun", "text") => return Some((i, "text", Turn::Text)),
            // (A Text's box, where it is as wide (or tall) as it says and placed by its left
            // (or top) edge: then its size moves nothing else of it.)
            // (Placed by its corner, not its baseline, and not by a layout, which sets its box
            // where it holds a LayoutParticipant.)
            ("Text", "width" | "height") if !self.boxed_text(i) => return None,
            ("Text", "width") if from.u("sizingValue", 0) >= 1 => ("width", Turn::Same),
            ("Text", "height") if from.u("sizingValue", 0) >= 2 => ("height", Turn::Same),
            ("Feather", "strength") => return trim("feather"),
            ("Feather", "offsetX") => return trim("featherX"),
            ("Feather", "offsetY") => return trim("featherY"),
            // A point of a path is not an object of Zuri's: the path's outline is keyed.
            (name, _) if name.ends_with("Vertex") => return above(i).filter(|path| path.1.name() == "PointsPath").map(|path| (path.0, "d", Turn::Outline)),
            _ => return None,
        };
        Some((i, to, turn))
    }

    /// A key of what a constraint `i` (of the kind `kind`) says of itself as a whole: its
    /// strength, a distance, a place along a path, a point of a Text's box.
    fn keyed_whole(&self, i: usize, kind: &str, property: &str) -> Option<(usize, &'static str, Turn)> {
        let text = || self.aims.get(&i).is_some_and(|target| self.objects[*target].name() == "Text");
        let to = match (kind, property) {
            (_, "strength") => "strength",
            ("DistanceConstraint", "distance") => "distance",
            ("FollowPathConstraint", "distance") => "position",
            ("TransformConstraint", "originX") if text() => "originX",
            ("TransformConstraint", "originY") if text() => "originY",
            _ => return None,
        };
        Some((i, to, Turn::Same))
    }

    /// Whether `frames` are keyframes (one at least) of the kind of value `turn` is of.
    fn kinds(&self, frames: &[usize], turn: &Turn) -> bool {
        let kind = match turn {
            Turn::Color(_) => "KeyFrameColor",
            Turn::Text => "KeyFrameString",
            _ => "KeyFrameDouble",
        };
        !frames.is_empty() && frames.iter().all(|k| self.objects[*k].name() == kind)
    }

    /// The keyframe `k` as a Key, `start` frames earlier, of a value that is `turn`ed:
    /// None where it is no key of such a value. An id is a place among `places`.
    fn key(&mut self, k: usize, next: Option<usize>, turn: &Turn, start: f64, places: &[usize]) -> Option<J> {
        let from = &self.objects[k];
        let value = match (from.name(), turn, from.get("value")) {
            // (A nudge is not rounded away.)
            ("KeyFrameDouble", Turn::Nudged, _) => json!(turn.of(from.f("value", 0.0))),
            ("KeyFrameDouble", Turn::Same | Turn::Negated | Turn::Degrees | Turn::Moved(_) | Turn::Scaled(..), _) => num(turn.of(from.f("value", 0.0))),
            ("KeyFrameColor", Turn::Color(fade), color) => hex(if let Some(Val::Color(color)) = color { *color } else { 0 }, *fade),
            ("KeyFrameString", Turn::Text, _) => json!(from.text("value").unwrap_or_default()),
            _ => return None,
        };
        let mut o = Map::new();
        o.insert("type".into(), json!("Key"));
        o.insert("frame".into(), num(from.u("frame", 0) as f64 - start));
        // (A string is a Key's `textValue`: as its `value` one that begins with # is a color.)
        o.insert(if matches!(turn, Turn::Text) { "textValue" } else { "value" }.into(), value);
        if let Some(note) = self.eased(&mut o, k, next, places, 0, true) {
            self.leave(&note);
        }
        // A curve of values eases between the two values as they are written, turned and to
        // three places. (Between two of one value it goes away and back: `keys` puts keys
        // between, and here it is straight. Between two that differ less than they are written
        // to, its heights are of no way between them: straight, and said, unless it is flat.)
        let valued = place_of(from, "interpolatorId", places).filter(|curve| self.objects[*curve].name() == "CubicValueInterpolator");
        if let (Some(curve), Some(next), true) = (valued, next, o.get("interp") == Some(&json!("cubic"))) {
            // (A nudged value is written unrounded.)
            let written = |v: f64| if matches!(turn, Turn::Nudged) { turn.of(v) } else { (turn.of(v) * 1000.0).round() / 1000.0 };
            let (a, b, [_, y1, _, y2]) = (written(from.f("value", 0.0)), written(self.objects[next].f("value", 0.0)), handles(&self.objects[curve]));
            if a == b {
                ["interp", "easeX1", "easeY1", "easeX2", "easeY2"].iter().for_each(|of| drop(o.remove(*of)));
                // (One that is flat goes straight as Rive's does: nothing is lost.)
                if (turn.of(y1) - a).abs().max((turn.of(y2) - a).abs()) >= 1e-3 {
                    self.leave("eases that are a CubicValueInterpolator (they go straight)");
                }
            } else {
                o.insert("easeY1".into(), num((turn.of(y1) - a) / (b - a)));
                o.insert("easeY2".into(), num((turn.of(y2) - a) / (b - a)));
            }
        }
        Some(J::Object(o))
    }

    /// The keyframes `frames` as Keys (`key`), and where a curve of values goes away and back
    /// between two of one value, which no Key's ease says, the frames between that going
    /// straight does not put there (`thin`), as an outline's are.
    /// Each frame looked at weighs 1 of `room`, each key kept 32, as a round gradient's: past
    /// it, the rest go straight (said).
    fn keys(&mut self, frames: &[usize], turn: &Turn, start: f64, places: &[usize], room: &mut usize) -> Option<Vec<J>> {
        let frame = |k: usize| self.objects[k].u("frame", 0);
        let mut keys = Vec::new();
        for (n, &k) in frames.iter().enumerate() {
            let next = frames.get(n + 1).copied();
            // (Keys in the order of their frames, not too far apart, and room to look at them.)
            let bulged = next.filter(|_| self.objects[k].u("interpolationType", 0) != 0).and_then(|next| match self.curve(k, Some(next), places) {
                Some(Curve::Bulge(heights)) => {
                    let apart = frame(next).checked_sub(frame(k)).filter(|apart| (1..=APART).contains(apart) && (*apart as usize) < *room)?;
                    *room -= apart as usize + 1;
                    Some((next, heights))
                }
                _ => None,
            });
            // (Straight to the next, with keys between: it names no curve that way.)
            keys.push(self.key(k, if bulged.is_some() { None } else { next }, turn, start, places)?);
            let Some((next, heights)) = bulged else { continue };
            // (In the numbers written: turned, a nudge unrounded.)
            let (first, last, value) = (frame(k), frame(next), self.objects[k].f("value", 0.0));
            let seen: Vec<(u64, Vec<f64>)> =
                (first..=last).map(|at| (at, vec![turn.of(value + bulge(heights, (at - first) as f64 / (last - first) as f64))])).collect();
            let kept: Vec<usize> = thin(&seen, 1e-3).into_iter().skip(1).collect();
            if kept.len() * 32 > *room {
                self.leave("curves of values that go away and back past what a file may have of keys worked out (they go straight)");
                continue;
            }
            *room -= kept.len() * 32;
            let written = |v: f64| if matches!(turn, Turn::Nudged) { json!(v) } else { num(v) };
            keys.extend(kept.into_iter().map(|at| json!({ "type": "Key", "frame": num(seen[at].0 as f64 - start), "value": written(seen[at].1[0]) })));
        }
        Some(keys)
    }

    /// Gives the Key `o` the way the keyframe `k` goes to the next (or the Transition `o`
    /// the way `k` fades): not at all (0: what a key is unless it says, where a
    /// transition is `unsaid` 1), along its curve, or straight where it names none or
    /// one that is no curve of Zuri's (of a key, `swings`: an elastic one is), whose kind
    /// is then given back.
    fn eased(&self, o: &mut Map<String, J>, k: usize, next: Option<usize>, places: &[usize], unsaid: u64, swings: bool) -> Option<String> {
        match (self.objects[k].u("interpolationType", unsaid), self.curve(k, next, places)) {
            (0, _) => drop(o.insert("interp".into(), json!("hold"))),
            (_, Some(Curve::Cubic(ease))) => {
                o.insert("interp".into(), json!("cubic"));
                for (to, v) in ["easeX1", "easeY1", "easeX2", "easeY2"].into_iter().zip(ease) {
                    o.insert(to.into(), num(v));
                }
            }
            // Rive's elastic, as Zuri's (the same curve): in, out, or both; how far it swings
            // past and how long a swing takes (Zuri's both-ways swing counts its period over
            // half the way, Rive's over all of it).
            (_, Some(Curve::Elastic(way, amplitude, period))) if swings => {
                o.insert("interp".into(), json!(["elasticIn", "elastic", "elasticInOut"][way]));
                put(o, "amplitude", num(amplitude), 1.0);
                put(o, "period", num(if way == 2 { period / 2.0 } else { period }), 0.5);
                // (Zuri's color does not go past its key: a swing of one is lost.)
                if self.objects[k].name() == "KeyFrameColor" {
                    return Some("elastic eases of a color (Zuri's color does not swing past its key)".into());
                }
            }
            (_, Some(Curve::Elastic(..))) => return Some("eases that are a ElasticInterpolator (they go straight)".into()),
            (_, Some(Curve::Other(kind))) => return Some(format!("eases that are a {kind} (they go straight)")),
            // (A Key's ease cannot go away and back: straight, said where it is not flat.)
            (_, Some(Curve::Bulge(_))) => return Some("eases that are a CubicValueInterpolator (they go straight)".into()),
            _ => {}
        }
        None
    }

    /// How far from the keyframe `k` to the next a value is when `way` of the time
    /// between them has gone.
    fn along(&self, k: usize, next: Option<usize>, places: &[usize], way: f64) -> f64 {
        match (self.objects[k].u("interpolationType", 0), self.curve(k, next, places)) {
            (0, _) => 0.0,
            (_, Some(Curve::Cubic(ease))) => f64::from(cubic_ease(ease.map(|v| v as f32), way as f32)),
            // (Rive's in, out and both are Zuri's leaving, arriving and both; Zuri's both ways
            // counts its period over half the way.)
            (_, Some(Curve::Elastic(easing, amplitude, period))) => {
                let (way_of, half) = ([1, 0, 2][easing.min(2)], if easing == 2 { 0.5 } else { 1.0 });
                f64::from(elastic_ease(elastic_key(amplitude as f32, (period * half) as f32, way_of), way_of, way as f32))
            }
            _ => way,
        }
    }

    /// The curve the keyframe `k` names on its way to the keyframe `next` (an id is a
    /// place among `places`), as the two handles of a cubic ease, an elastic swing, or
    /// the name of what it is instead.
    fn curve(&self, k: usize, next: Option<usize>, places: &[usize]) -> Option<Curve> {
        let from = &self.objects[k];
        let curve = &self.objects[place_of(from, "interpolatorId", places)?];
        Some(match curve.name() {
            "CubicEaseInterpolator" => Curve::Cubic(handles(curve)),
            // (A period of nothing is Rive's half.)
            // (One of no easing Rive knows goes straight in Rive.)
            "ElasticInterpolator" if curve.u("easingValue", 1) <= 2 => {
                let period = curve.f("period", 1.0);
                Curve::Elastic(curve.u("easingValue", 1) as usize, curve.f("amplitude", 1.0), if period == 0.0 { 0.5 } else { period })
            }
            // A curve of values (its handles' heights are values) is a cubic ease of the way
            // between this key's value and the next's, as they are written (to three places),
            // its heights as parts of it; between two of one value it bulges away and back,
            // which no ease says. (Rive's curves a number alone: a color's key, or a
            // transition, goes straight, as here with none.)
            "CubicValueInterpolator" => {
                let next = next.filter(|_| from.name() == "KeyFrameDouble")?;
                let value = |at: usize| self.objects[at].f("value", 0.0);
                let ([x1, y1, x2, y2], from, to) = (handles(curve), value(k), value(next));
                if to != from {
                    Curve::Cubic([x1, (y1 - from) / (to - from), x2, (y2 - from) / (to - from)])
                } else if (y1 - from).abs().max((y2 - from).abs()) < 1e-3 {
                    // (Flat: any ease between two of one value stays put.)
                    Curve::Cubic([x1, 0.0, x2, 0.0])
                } else {
                    Curve::Bulge([x1, y1 - from, x2, y2 - from])
                }
            }
            kind => Curve::Other(kind),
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
        let (from, way) = (next - 1, (frame - at(next - 1)) / (at(next) - at(next - 1)));
        // (Between two of one value, a curve of values goes away and back: `bulge`.)
        if let (1.., Some(Curve::Bulge(heights))) = (self.objects[keys[from]].u("interpolationType", 0), self.curve(keys[from], Some(keys[next]), places)) {
            return value(from) + bulge(heights, way);
        }
        value(from) + (value(next) - value(from)) * self.along(keys[from], Some(keys[next]), places, way)
    }

    /// The name in the document of the group or Shape at `at`, if it is in the document:
    /// what a listener is on, and what it may bring to the pointer.
    /// The name of what has the keyboard's focus at `at`, as a Listener's target or a Condition's
    /// `focused` names it: a group (`group`), or a layout.
    fn focusable(&self, at: Option<usize>) -> Option<String> {
        let layout = at.filter(|at| self.made.contains(at) && self.objects[*at].name() == "LayoutComponent");
        self.group(at).or_else(|| layout.and_then(|at| self.names.get(&at).cloned()))
    }

    fn group(&self, at: Option<usize>) -> Option<String> {
        let at =
            at.filter(|at| self.made.contains(at) && matches!(self.objects[*at].name(), "Node" | "Shape" | "Image" | "Text" | "RootBone" | "Bone" | "Solo"))?;
        self.names.get(&at).cloned()
    }

    /// The state machine `part` as a StateMachine called `name`; its inputs are added to
    /// `properties`. `given` are the names of the artboard's Properties and States so far.
    fn machine(&mut self, part: &Part, name: &str, told: Told, given: &mut (Names, Names), properties: &mut Vec<J>) -> J {
        let (objects, (places, animations, events)) = (self.objects, told);
        let kind = |part: &Part| objects[part.at].name();
        let place = |of: &Obj, id: &str| place_of(of, id, places);
        // Zuri's inputs are Properties of the artboard's view model, by name: an input is
        // a number among its machine's.
        let mut inputs = Vec::new();
        for (n, input) in part.parts.iter().filter(|input| matches!(kind(input), "StateMachineNumber" | "StateMachineBool" | "StateMachineTrigger")).enumerate()
        {
            let from = &objects[input.at];
            // (A "/" in a Property's name is what parts a host's path to a nested artboard's.)
            let said = self.called(input.at).unwrap_or_else(|| "input".into());
            let wanted = said.replace('/', "-");
            if wanted != said {
                self.leave("inputs with a / in their name (it is a -)");
            }
            let called = given.0.give(&wanted, &|_| true);
            self.inputs.insert((self.making.0, self.making.1, n as u64), (called.clone(), from.name()));
            if called != wanted {
                self.leave("inputs of a name another state machine's input or a view-model property of the artboard has (they have a number after it)");
            }
            let mut o = json!({ "type": "Property", "name": called, "valueType": "trigger" });
            match from.name() {
                "StateMachineNumber" => (o["valueType"], o["value"]) = (json!("number"), num(from.f("value", 0.0))),
                "StateMachineBool" => (o["valueType"], o["value"]) = (json!("bool"), json!(from.u("value", 0) != 0)),
                _ => {}
            }
            properties.push(o);
            inputs.push((called, from.name()));
        }
        // The input an object names, and what kind it is: a condition or a change of
        // another kind than its input is none Rive would load.
        let input = |of: &Obj| of.get("inputId").and_then(|_| inputs.get(of.u("inputId", 0) as usize)).cloned();
        let animation = |of: &Obj| of.get("animationId").and_then(|_| animations.get(of.u("animationId", 0) as usize));
        // (Whether a blend of the state's animations keys a custom color: one stacked as Rive's,
        // a direct one among them, lays it over what it is each frame.)
        let tinting = self.tinting.clone();
        let tints = |state: &Part| {
            let ids = state.parts.iter().filter_map(|with| objects[with.at].get("animationId").map(|_| objects[with.at].u("animationId", 0) as usize));
            ids.into_iter().any(|id| tinting.contains(&id))
        };
        let mut children = Vec::new();
        for layer in part.parts.iter().filter(|layer| kind(layer) == "StateMachineLayer") {
            if !layer.parts.iter().any(|state| kind(state) == "EntryState") {
                self.leave("layers with no state to start in");
                continue;
            }
            // A transition names the state it goes to by its number in the layer. Zuri's
            // States have names, which Rive's have not: an animation's, or what it is.
            let wanted = |state: &Part| match kind(state) {
                "EntryState" => "entry",
                "AnyState" => "any",
                "ExitState" => "exit",
                "AnimationState" => animation(&objects[state.at]).map_or("state", |animation| &animation.0),
                _ => "blend",
            };
            let states: Vec<String> = layer.parts.iter().map(|state| given.1.give(wanted(state), &|_| true)).collect();
            let mut made = Vec::new();
            // (The events each state fires as it is come to, and as it is left (`occursValue` 1).)
            let mut fired: BTreeMap<String, [Vec<String>; 2]> = BTreeMap::new();
            for (state, called) in layer.parts.iter().zip(&states) {
                let from = &objects[state.at];
                let mut o = Map::from_iter([("type".to_string(), json!("State")), ("name".to_string(), json!(called))]);
                match from.name() {
                    "EntryState" | "AnyState" | "ExitState" => drop(o.insert("kind".into(), json!(wanted(state)))),
                    "AnimationState" => {
                        o.extend(animation(from).map(|animation| ("animation".to_string(), json!(animation.0))));
                        put(&mut o, "speed", num(from.f("speed", 1.0)), 1.0);
                    }
                    // Zuri's blend unless Rive's is asked for (`BLENDED`, importing.md): Rive's
                    // lays each animation over what the frame before left, or over the
                    // design values where a 1D blend resets (its flag 2).
                    "BlendState1DInput" | "BlendState1DViewModel" => {
                        o.insert("kind".into(), json!("blend"));
                        if self.rive_blend {
                            let reset = from.u("flags", 0) & 2 != 0;
                            o.insert("stack".into(), json!(if reset { "design" } else { "frame" }));
                            if tints(state) {
                                self.leave(TINTED);
                            }
                        } else if state
                            .parts
                            .iter()
                            .filter(|with| objects[with.at].name() == "BlendAnimation1D" && animation(&objects[with.at]).is_some())
                            .count()
                            > 1
                        {
                            // (One animation alone is wholly on, in Rive's as in Zuri's.)
                            self.leave(BLENDED);
                        }
                        let by = match from.name() {
                            "BlendState1DViewModel" => self.blended_by(state.at),
                            _ => input(from).filter(|input| input.1 == "StateMachineNumber").map(|input| input.0),
                        };
                        o.extend(by.map(|by| ("input".to_string(), json!(by))));
                    }
                    "BlendStateDirect" => {
                        o.insert("kind".into(), json!("direct"));
                        // (Rive's direct state lays its animations over what is there whatever its
                        // flags say: only a 1D blend resets, `BlendState1DInstance`.)
                        if self.rive_blend {
                            o.insert("stack".into(), json!("frame"));
                        } else {
                            self.leave(BLENDED);
                        }
                        if tints(state) {
                            self.leave(TINTED);
                        }
                    }
                    // (It keeps its number among the states, and does nothing.)
                    _ => self.pass(state.at),
                }
                // How long the state is: a transition may count in parts of it.
                let long = animation(from).map(|animation| animation.1);
                let mut inside = Vec::new();
                for of in &state.parts {
                    let with = &objects[of.at];
                    match (with.name(), animation(with)) {
                        ("BlendAnimation1D", Some(animation)) => {
                            inside.push(json!({ "type": "BlendAnimation", "animation": animation.0, "value": num(with.f("value", 0.0)) }))
                        }
                        // (Its weight is a number it has, out of 100, or an input.)
                        ("BlendAnimationDirect", Some(animation)) if with.u("blendSource", 0) == 1 => {
                            inside.push(json!({ "type": "BlendAnimation", "animation": animation.0, "value": num(with.f("mixValue", 100.0) / 100.0) }))
                        }
                        ("BlendAnimationDirect", Some(animation)) => {
                            // ponytail: the input is used as it is, a hundred times what Zuri takes it
                            // for: a Property of its own, bound to the input through a hundredth,
                            // would be the same without the host doing anything.
                            self.leave("direct blends by an input: Rive's goes to 100, Zuri's to 1 (give it a hundredth)");
                            let mut blend = json!({ "type": "BlendAnimation", "animation": animation.0 });
                            match input(with).filter(|input| input.1 == "StateMachineNumber") {
                                Some(input) => blend["input"] = json!(input.0),
                                None => blend["value"] = json!(0.0),
                            }
                            inside.push(blend);
                        }
                        ("StateTransition" | "BlendStateTransition", _) => inside.extend(self.transition(of, (from, long, called), &states, &input, told)),
                        ("StateMachineFireEvent", _) => match place(with, "eventId").and_then(|event| events.get(&event)) {
                            Some(event) => fired.entry(called.clone()).or_default()[usize::from(with.u("occursValue", 0) == 1)].push(event.clone()),
                            None if with.get("eventId").is_none() => {}
                            None => self.pass(of.at),
                        },
                        (does, _) if does.starts_with("Listener") || does.starts_with("FocusAction") => {
                            self.leave("what a state does as it is come to or left")
                        }
                        _ => self.pass(of.at),
                    }
                }
                o.insert("children".into(), J::Array(inside));
                made.push(J::Object(o));
            }
            // A state's events fire on the ways into it (as it is come to) and out of it (as it is
            // left): a Transition's `emit`, then its Emits', before the way's own. (A state's own as it is left by the
            // any state's ways, which leave every state, are said.)
            let any = made
                .iter()
                .any(|state| state["kind"] == "any" && state["children"].as_array().is_some_and(|ways| ways.iter().any(|way| way["type"] == "Transition")));
            if any && fired.values().any(|events| !events[1].is_empty()) {
                self.leave(STATE_EVENTS);
            }
            let mut reached = BTreeSet::new();
            for state in made.iter_mut() {
                let left = state["name"].as_str().and_then(|name| fired.get(name)).map_or(&[][..], |events| &events[1][..]);
                for way in state["children"].as_array_mut().into_iter().flatten().filter(|way| way["type"] == "Transition") {
                    reached.extend(way["to"].as_str().map(String::from));
                    let come = way["to"].as_str().and_then(|to| fired.get(to)).map_or(&[][..], |events| &events[0][..]);
                    // (In Rive's order (`state_machine_instance.cpp`: `changeState`, then the
                    // transition's): the state's as it is left, the next's as it is come to, then
                    // the way's own, which come after them as Emits.)
                    let mut all: Vec<J> = left.iter().chain(come).map(|event| json!(event)).collect();
                    if all.is_empty() || !self.copy(all.len()) {
                        continue;
                    }
                    all.extend(way.as_object_mut().and_then(|way| way.remove("emit")));
                    way["emit"] = all.remove(0);
                    if let Some(children) = way["children"].as_array_mut() {
                        children.splice(0..0, all.into_iter().map(|event| json!({ "type": "Emit", "emit": event })));
                    }
                }
            }
            // (One no way comes to, as the entry, fires its own as it is come to on none.)
            for (state, events) in &fired {
                if !events[0].is_empty() && !reached.contains(state) {
                    self.leave(STATE_EVENTS);
                }
            }
            let mut o = json!({ "type": "Layer", "children": made });
            if let Some(name) = self.called(layer.at) {
                o["name"] = json!(name);
            }
            children.push(o);
        }
        for listener in part.parts.iter().filter(|listener| kind(listener).starts_with("StateMachineListener")) {
            let from = &objects[listener.at];
            // What it listens for: an older file says in the listener, a newer one in
            // objects of the listener, one for each. Zuri has a Listener for each, and
            // none for a button that is not the first.
            let mut heard: Vec<u64> = listener
                .parts
                .iter()
                .map(|of| &objects[of.at])
                .filter(|of| of.name().starts_with("ListenerInputType"))
                // (Of the newer objects a pointer's, a view model's, a key's and a gamepad's are heard
                // here; an event's below; the rest are none Zuri has.)
                .map(|of| match of.name() {
                    "ListenerInputType" | "ListenerInputTypePointerButton" => of.u("listenerTypeValue", 0) + 100 * of.u("pointerButtonValue", 0),
                    "ListenerInputTypeViewModel" => 11,
                    "ListenerInputTypeKeyboard" => 15,
                    "ListenerInputTypeGamepad" => 17,
                    _ => u64::MAX,
                })
                .collect();
            if from.name() == "StateMachineListenerSingle" {
                heard.push(from.u("listenerTypeValue", 0));
            }
            // (What hears the focus, or is given it, has a FocusData: Rive's without one hears nothing.)
            let data = place(from, "targetId").and_then(|t| self.inside[t].iter().find(|c| objects[**c].name() == "FocusData")).map(|c| &objects[*c]);
            if heard.iter().any(|kind| matches!(kind, 13 | 14)) && data.is_none() {
                self.leave("a listener for focus or blur on what cannot have it (it hears nothing)");
                heard.retain(|kind| !matches!(kind, 13 | 14));
                if heard.is_empty() {
                    continue;
                }
            }
            let mut kinds: Vec<&str> = heard
                .iter()
                .filter_map(|kind| {
                    Some(
                        [(0, "enter"), (1, "exit"), (2, "down"), (3, "up"), (4, "move"), (6, "click"), (12, "drag"), (13, "focus"), (14, "blur")]
                            .into_iter()
                            .find(|event| event.0 == *kind)?
                            .1,
                    )
                })
                .collect();
            // (A change of a property of the artboard's view model (11), which the listener, or
            // an object of its for each, names by its path: Zuri's `change` of that Property.)
            let single = (from.name() == "StateMachineListenerSingle" && from.u("listenerTypeValue", 0) == 11).then_some(from);
            let watching = listener.parts.iter().map(|of| &objects[of.at]).filter(|of| of.name() == "ListenerInputTypeViewModel").chain(single);
            let changes: Vec<String> = watching.filter_map(|of| self.watched(of)).collect();
            // Keys (the keyboard inputs of its keyboard input types): Zuri's keyDown and keyUp, each
            // with the key's web name or none for any key. Rive's hear what has no modifier held
            // only where they say none (Zuri's hear no modifiers), and on a target only while the
            // focus is in it, as Zuri's on one with a Focus; on the artboard, every key.
            // ponytail: Rive routes no key where nothing has focus; an artboard's here hears all.
            let mut keyed: Vec<(&str, Option<String>)> = Vec::new();
            let keyboards: Vec<_> = listener.parts.iter().filter(|of| objects[of.at].name() == "ListenerInputTypeKeyboard").collect();
            for keyboard in &keyboards {
                let inputs: Vec<_> = keyboard.parts.iter().map(|of| &objects[of.at]).filter(|of| of.name() == "KeyboardInput").collect();
                // (One that names no key hears every one, down and up, as Rive's does.)
                if inputs.is_empty() {
                    keyed.extend([("keyDown", None), ("keyUp", None)]);
                }
                for input in inputs {
                    let (code, phase, modifiers) = (input.u("keyType", u64::from(u32::MAX)), input.u("keyPhase", 0), input.u("modifiers", 0));
                    let key = if code == u64::from(u32::MAX) { Some(None) } else { key_name(code).map(Some) };
                    let said = [
                        (modifiers != 0, "keys held with a modifier (Zuri's keys have none)"),
                        (phase & 2 != 0, "keys' repeats (Zuri's are heard once)"),
                        (key.is_none(), "keys Zuri has no name for"),
                    ];
                    said.into_iter().filter(|said| said.0).for_each(|said| self.leave(said.1));
                    let Some(key) = key.filter(|_| modifiers == 0) else { continue };
                    for (bit, event) in [(1, "keyDown"), (4, "keyUp")] {
                        if phase & bit != 0 {
                            keyed.push((event, key.clone()));
                        }
                    }
                }
            }
            // (Rive's hear keys only where their target, the artboard too, has a FocusData:
            // there while the focus is in it; Zuri's artboard has no Focus, and its hear all.)
            // ponytail: an artboard's here hears every key, Rive's only while something in it has focus.
            let at = place(from, "targetId");
            let keys_on = match (self.focusable(at), data) {
                (_, None) => None,
                (Some(name), Some(_)) => Some(name),
                (None, Some(_)) if at == Some(places[0]) => None,
                (None, Some(_)) => {
                    if !keyed.is_empty() {
                        self.leave("keys on what Zuri's Listeners cannot target (a nested artboard)");
                    }
                    keyed.clear();
                    None
                }
            };
            if data.is_none() && !keyed.is_empty() {
                self.leave("keys on what cannot have focus (they hear nothing)");
                keyed.clear();
            }
            // Gamepads (Rive's gamepad input types): Zuri's `gamepad` Listener, each with its
            // GamepadInputs (none: every gamepad event), on a target with a FocusData (Rive's
            // registers none on anything else, nor on the artboard).
            // (All a listener's gamepad types are one Listener: it hears what any of them does, once;
            // one with no inputs, every gamepad event. One whose inputs are all of what Zuri has not
            // hears none of them.)
            let gamepads: Vec<_> = listener.parts.iter().filter(|of| objects[of.at].name() == "ListenerInputTypeGamepad").collect();
            let mut padded: Vec<J> = Vec::new();
            let mut every = false;
            for gamepad in &gamepads {
                let inputs: Vec<&Obj> = gamepad.parts.iter().map(|of| &objects[of.at]).filter(|of| of.name() == "GamepadInput").collect();
                every |= inputs.is_empty();
                for input in inputs {
                    // (Rive's phase is a mask: 1 down, 2 up, 3 both; none hears nothing.)
                    let (kind, phase) = (["button", "axis", "connected", "disconnected"].get(input.u("kind", 0) as usize), input.u("buttonPhase", 1));
                    let Some(kind) = kind.filter(|kind| **kind != "button" || (1..=3).contains(&phase)) else {
                        self.leave("gamepad inputs of a kind or a phase Zuri has not");
                        continue;
                    };
                    let mut o = json!({ "type": "GamepadInput", "gamepad": kind });
                    if matches!(*kind, "button" | "axis") {
                        o["slot"] = json!(input.u("inputIndex", 0));
                    }
                    if *kind == "button" && phase > 1 {
                        o["phase"] = json!(["up", "both"][phase as usize - 2]);
                    }
                    if input.u("mapping", 0) == 1 {
                        o["raw"] = json!(true);
                    }
                    padded.push(o);
                }
            }
            let mut padded: Option<Vec<J>> = if every { Some(Vec::new()) } else { (!padded.is_empty()).then_some(padded) };
            let pads_on = self.focusable(at).filter(|_| data.is_some());
            if pads_on.is_none() && padded.is_some() {
                self.leave("gamepad listeners on what cannot have focus, or on the artboard (they hear nothing)");
                padded = None;
            }
            // An event reported (5): by the nested artboard it targets, its event as that
            // artboard names it (Rive's resolves it there); with the artboard as its target, or
            // none, one of this artboard's. Zuri's `event` Listener, which `hears` it.
            let single = (from.name() == "StateMachineListenerSingle" && from.u("listenerTypeValue", 0) == 5).then_some(from);
            let mut reported: Vec<(Option<String>, String)> = Vec::new();
            for of in listener.parts.iter().map(|of| &objects[of.at]).filter(|of| of.name() == "ListenerInputTypeEvent").chain(single) {
                let on = place(from, "targetId");
                // (One made a NestedArtboard: not hidden, of an artboard of the file, within the limits.)
                let nest = on.filter(|on| self.nests.contains_key(on));
                let name = match nest.and_then(|nest| self.boards.get(objects[nest].u("artboardId", 0) as usize)) {
                    Some(board) => place_of(of, "eventId", board).and_then(|event| self.events_of(board).remove(&event)),
                    // (Of a nested artboard that is not in the document (hidden, of no artboard), none.)
                    None if on.is_some_and(|on| objects[on].name().starts_with("NestedArtboard")) => None,
                    // (Of what is no nested artboard (the artboard, none, or the event itself, as
                    // Rive's editor sets it), this artboard's own: Rive's matches in a nested
                    // artboard only.)
                    None => place(of, "eventId").and_then(|event| events.get(&event).cloned()),
                };
                if let Some(name) = name {
                    reported.push((nest.and_then(|nest| self.names.get(&nest).cloned()), name));
                }
            }
            // (The pointer on the artboard itself: Zuri's Listener of no target, the whole artboard. Its
            // focus there is none Zuri's has: said.)
            let mut unfocused = 0;
            if at == Some(places[0]) && self.group(at).is_none() {
                unfocused = kinds.len();
                kinds.retain(|kind| !matches!(*kind, "focus" | "blur"));
                unfocused -= kinds.len();
            }
            if unfocused > 0 {
                self.leave("focus and blur heard on the artboard itself (Zuri's artboard has no Focus)");
            }
            let target = self.group(at).map(Some).or((at == Some(places[0])).then_some(None)).filter(|_| !kinds.is_empty());
            if (target.is_none() && !kinds.is_empty())
                || kinds.len() + unfocused + changes.len() + keyboards.len() + gamepads.len() + reported.len() < heard.len()
                || heard.is_empty()
            {
                self.leave(
                    "listeners for what is not a pointer on a group or a Shape, nor a change of the artboard's view model, nor a key, nor a gamepad, nor an event reported",
                );
            }
            if target.is_none() && changes.is_empty() && keyed.is_empty() && reported.is_empty() && padded.is_none() {
                continue;
            }
            let mut o = Map::from_iter([("type".to_string(), json!("Listener"))]);
            let mut more = Vec::new();
            let mut held: (Option<&Obj>, Vec<&Obj>) = (None, Vec::new());
            for action in &listener.parts {
                let does = &objects[action.at];
                // What it does to an input: the first is the Listener's own, the others Actions of it.
                let change = match does.name() {
                    // (What it listens for is said above.)
                    name if name.starts_with("ListenerInputType") => continue,
                    // (A property it holds, and its binds, for the change after them.)
                    name if name.starts_with("Bindable") => {
                        held = (Some(does), Vec::new());
                        continue;
                    }
                    "DataBindContext" => {
                        held.1.push(does);
                        continue;
                    }
                    "ListenerViewModelChange" => self.changed(&std::mem::take(&mut held), does, padded.is_some()),
                    // (A change of no input, nested or its own, changes nothing, in Rive's as in Zuri's:
                    // its `inputId` is none unless written.)
                    "ListenerBoolChange" | "ListenerNumberChange" | "ListenerTriggerChange"
                        if does.get("inputId").is_none() && does.get("nestedInputId").is_none() =>
                    {
                        continue
                    }
                    "ListenerBoolChange" | "ListenerNumberChange" | "ListenerTriggerChange" => changed(does, self.known(does, input(does), places)),
                    // (Past its first, each an Emit's, after it.)
                    "ListenerFireEvent" => match place(does, "eventId").and_then(|event| events.get(&event)) {
                        Some(event) if o.contains_key("emit") => {
                            more.push(json!({ "type": "Emit", "emit": event }));
                            continue;
                        }
                        Some(event) => vec![("emit", json!(event))],
                        None => vec![],
                    },
                    // What it does to the keyboard's focus: to the listener's own target (Zuri's
                    // `target`; another object is not said), off everything, or on as Tab and the
                    // arrows take it.
                    // (Rive's on what cannot have focus does nothing: nor does it here.)
                    "FocusActionTarget" if data.is_none_or(|data| data.u("canFocus", 1) == 0) && place(does, "targetId") == place(from, "targetId") => continue,
                    "FocusActionTarget" if !o.contains_key("focus") && place(does, "targetId") == place(from, "targetId") => {
                        vec![("focus", json!("target"))]
                    }
                    "FocusActionClear" if !o.contains_key("focus") => vec![("focus", json!("clear"))],
                    "FocusActionTraversal" if !o.contains_key("focus") => {
                        // (A kind Rive added since is `next` there, as one it does not know.)
                        let way = ["next", "previous", "up", "down", "left", "right"].get(does.u("traversalKind", 0) as usize).unwrap_or(&"next");
                        vec![("focus", json!(way))]
                    }
                    "ListenerAlignTarget" => match self.group(place(does, "targetId")).filter(|_| !o.contains_key("alignTarget")) {
                        Some(to) => vec![("alignTarget", json!(to)), ("preserveOffset", json!(does.u("preserveOffset", 0) != 0))],
                        None => vec![],
                    },
                    _ => vec![],
                };
                let second = o.contains_key("input") && change.first().is_some_and(|first| first.0 == "input");
                let change = change.into_iter().map(|(of, value)| (of.to_string(), value));
                match change.len() {
                    0 => self.pass(action.at),
                    _ if second => more.push(J::Object(std::iter::once(("type".to_string(), json!("Action"))).chain(change).collect())),
                    _ => o.extend(change),
                }
            }
            if !more.is_empty() {
                o.insert("children".into(), J::Array(more));
            }
            if !changes.is_empty() && o.contains_key("alignTarget") {
                self.leave("what a listener for a change of the view model brings to the pointer (it has no pointer)");
            }
            // (Rive's capture phase (`phaseValue` 1) on a target is Zuri's `capture`, a key's or a
            // pointer's; and a press of it that stops the pointer going on (`listenerFlags` 1),
            // `stopPropagation`. On the artboard, or stopping what is no press of the capture phase,
            // it is heard as any other, said.)
            let capture = from.u("phaseValue", 0) == 1;
            let stops = from.u("listenerFlags", 0) & 1 != 0;
            let has_target = target.as_ref().is_some_and(|target| target.is_some());
            let captured = capture && has_target;
            // (Of the pointer: not a focus or a blur, which Zuri's `capture` is not for.)
            let pointer = |event: &&str| !matches!(*event, "focus" | "blur");
            let on_artboard = matches!(target, Some(None));
            if (capture && on_artboard && kinds.iter().any(pointer))
                || (capture && kinds.iter().any(|event| !pointer(event)))
                || (stops && kinds.iter().any(|event| !(captured && *event == "down")))
            {
                self.leave(
                    "pointer listeners of Rive's capture phase on the artboard or for the focus, or that stop what is no press of it (heard as any other)",
                );
            }
            let pointed = target.into_iter().flat_map(|target| {
                kinds.iter().map(move |event| {
                    let mut said = vec![("event", json!(event))];
                    said.extend(target.clone().map(|target| ("target", json!(target))));
                    said.extend((captured && pointer(event)).then_some(("capture", json!(true))));
                    said.extend((captured && stops && *event == "down").then_some(("stopPropagation", json!(true))));
                    said
                })
            });
            let changed = changes.into_iter().map(|with| vec![("event", json!("change")), ("with", json!(with))]);
            if capture && keys_on.is_none() && !keyed.is_empty() {
                self.leave("key listeners of Rive's capture phase on the artboard (heard as any other)");
            }
            let keys = keyed.into_iter().map(|(event, key)| {
                let mut said = vec![("event", json!(event))];
                said.extend(key.map(|key| ("key", json!(key))));
                said.extend(keys_on.as_ref().map(|on| ("target", json!(on))));
                said.extend(keys_on.as_ref().filter(|_| capture).map(|_| ("capture", json!(true))));
                said
            });
            let events_heard = reported.into_iter().map(|(on, name)| {
                let mut said = vec![("event", json!("event")), ("hears", json!(name))];
                said.extend(on.map(|on| ("target", json!(on))));
                said
            });
            // (A gamepad's value is the gamepad Listener's alone: what else the listener hears sets
            // the act's own value, said.)
            let unpadded = |o: &mut serde_json::Map<String, J>| o.remove("padValue").is_some() | o.remove("padIndex").is_some();
            let mut plain = o.clone();
            let mut lost = unpadded(&mut plain);
            if let Some(J::Array(more)) = plain.get_mut("children") {
                for action in more.iter_mut().filter_map(J::as_object_mut) {
                    lost |= unpadded(action);
                }
            }
            let heard: Vec<_> = pointed.chain(changed).chain(keys).chain(events_heard).collect();
            if lost && !heard.is_empty() {
                self.leave("a gamepad's value set by a listener that hears more than the gamepad (there, its own value)");
            }
            for said in heard {
                let mut o = plain.clone();
                o.extend(said.into_iter().map(|(key, value)| (key.to_string(), value)));
                // (Bringing a group to the pointer is a pointer's: a change has none.)
                if matches!(o["event"].as_str(), Some("change" | "keyDown" | "keyUp" | "event" | "focus" | "blur")) {
                    o.remove("alignTarget");
                    o.remove("preserveOffset");
                }
                // (Nor a focus to its target where it has none: a change's, an artboard's keys, the
                // pointer on the whole artboard.)
                if o.get("target").is_none() && o.get("focus").is_some_and(|focus| focus == "target") {
                    o.remove("focus");
                    self.leave("focus given to the target of a listener with none (a change of the view model, the artboard's keys, the pointer on the whole artboard)");
                }
                // (Nor does Zuri's move the focus as it hears it move: Rive's does, a frame later.)
                if (o["event"] == "focus" || o["event"] == "blur") && o.remove("focus").is_some() {
                    self.leave("a listener for focus or blur that moves the focus itself");
                }
                children.push(J::Object(o));
            }
            // (A gamepad's: its GamepadInputs, then what the listener does past its first.)
            if let Some(inputs) = padded {
                let mut o = o.clone();
                o.remove("alignTarget");
                o.remove("preserveOffset");
                o.insert("event".into(), json!("gamepad"));
                o.insert("target".into(), json!(pads_on.clone()));
                let mut held = inputs;
                if let Some(J::Array(more)) = o.remove("children") {
                    held.extend(more);
                }
                if !held.is_empty() {
                    o.insert("children".into(), J::Array(held));
                }
                children.push(J::Object(o));
            }
        }
        json!({ "type": "StateMachine", "name": name, "children": children })
    }

    /// The transition `part` out of the state `from` (the object, how many seconds its
    /// animation is, if it has one, and its name), as a Transition: none where it is off, goes
    /// nowhere or back to its own state (Rive's never takes one to the state it is in:
    /// `canChangeState`; Zuri's would start it again), is never drawn, or has a condition that
    /// is not imported (it would hold always).
    fn transition(
        &mut self,
        part: &Part,
        from: (&Obj, Option<f64>, &str),
        states: &[String],
        input: &dyn Fn(&Obj) -> Option<(String, &'static str)>,
        told: Told,
    ) -> Option<J> {
        let (objects, (places, _, events)) = (self.objects, told);
        let (of, (state, long, own)) = (&objects[part.at], from);
        let flags = of.u("flags", 0);
        // (A state that draws which way to go, in proportion: a way with no lot is never drawn.)
        let lots = (state.u("flags", 0) & 1 != 0).then(|| of.u("randomWeight", 1));
        let to =
            of.get("stateToId").and_then(|_| states.get(of.u("stateToId", 0) as usize)).filter(|to| flags & 1 == 0 && lots != Some(0) && to.as_str() != own)?;
        let mut o = Map::from_iter([("type".to_string(), json!("Transition")), ("to".to_string(), json!(to))]);
        // (What it leaves out is said only where it is kept: notes, and objects passed over.)
        let (mut said, mut passed): (Vec<String>, Vec<usize>) = (Vec::new(), Vec::new());
        // The fade is in thousandths of a second, or (flag 2) hundredths of the state's
        // animation; the wait before it (if flag 4 has it on) likewise (flag 8), and
        // Zuri's is a part of the animation.
        put(&mut o, "blend", num(of.u("duration", 0) as f64 * if flags & 2 != 0 { long.unwrap_or(0.0) / 100.0 } else { 0.001 }), 0.0);
        match (of.u("exitTime", 0) as f64, long) {
            (wait, _) if flags & 4 == 0 || wait == 0.0 => {}
            (wait, Some(long)) => {
                let seconds = if long > 0.0 { wait / 1000.0 / long } else { 0.0 };
                put(&mut o, "exitTime", num(if flags & 8 != 0 { wait / 100.0 } else { seconds }), 0.0);
            }
            // (Rive waits on one of the animations of a blend; Zuri waits on a state's own.)
            _ => said.push("waits before a blend is left (it is left at once)".into()),
        }
        if flags & 16 != 0 {
            o.insert("pause".into(), json!(true));
        }
        said.extend(self.eased(&mut o, part.at, None, places, 1, false));
        o.extend(lots.map(|lots| ("chance".to_string(), num(lots as f64))));
        // (Its events, each with whether Rive fires it as it ends.)
        let (mut tests, mut held, mut fired) = (Vec::new(), (None, Vec::new()), Vec::new());
        for test in &part.parts {
            let with = &objects[test.at];
            let (op, known) = (with.u("opValue", 0) as usize, input(with));
            match (with.name(), known) {
                ("TransitionNumberCondition", Some((input, "StateMachineNumber"))) if op < 6 => {
                    tests.push(json!({ "type": "Condition", "input": input, "op": OPS[op], "value": num(with.f("value", 0.0)) }))
                }
                // (A bool is tested for being so, or for not being so.)
                ("TransitionBoolCondition", Some((input, "StateMachineBool"))) if op < 2 => {
                    tests.push(json!({ "type": "Condition", "input": input, "value": 1 - op }))
                }
                ("TransitionTriggerCondition", Some((input, "StateMachineTrigger"))) => tests.push(json!({ "type": "Condition", "input": input })),
                // The focus being in an object (Rive's TransitionFocusCondition): Zuri's `focused`,
                // of the object its component comparator names, which has a FocusData.
                // (On what has no FocusData the focus never is: `ne` holds, as a condition on an
                // input the machine has not, and `eq` never does.)
                ("TransitionFocusCondition", _) => {
                    let named = test.parts.iter().map(|part| &objects[part.at]).find(|of| of.name() == "TransitionPropertyComponentComparator");
                    let at = named.and_then(|of| place_of(of, "objectId", places));
                    let held = at.is_some_and(|at| self.inside[at].iter().any(|c| objects[*c].name() == "FocusData"));
                    match (held, self.focusable(at).filter(|_| op < 2)) {
                        (true, Some(name)) => tests.push(json!({ "type": "Condition", "focused": name, "op": OPS[op] })),
                        (false, _) if at.is_some() && op == 1 => {}
                        _ => {
                            self.leave("transitions with a condition that is not imported");
                            return None;
                        }
                    }
                }
                ("TransitionViewModelCondition", _) => match self.compared(test) {
                    Some(condition) => tests.push(condition),
                    None => {
                        self.leave("transitions with a condition that is not imported");
                        return None;
                    }
                },
                // (A condition on an input the machine has not holds, in Rive.)
                ("TransitionNumberCondition" | "TransitionBoolCondition" | "TransitionTriggerCondition", None) => {}
                // (What a transition fires is no condition of it. A trigger of the view model it fires:
                // an Action that fires it.)
                ("StateMachineFireTrigger", _) => match self.fired_trigger(test.at) {
                    Some(trigger) => {
                        if with.u("occursValue", 0) == 1 && o.contains_key("blend") {
                            said.push(AT_END.into());
                        }
                        tests.push(json!({ "type": "Action", "input": trigger, "action": "fire" }));
                    }
                    None => passed.push(test.at),
                },
                (fires, _) if fires.starts_with("StateMachineFire") => {
                    match place_of(with, "eventId", places).and_then(|event| events.get(&event)) {
                        Some(event) => fired.push((with.u("occursValue", 0) == 1, event.clone())),
                        // (One of no event fires nothing, in Rive's as in Zuri's.)
                        None if fires == "StateMachineFireEvent" && with.get("eventId").is_none() => {}
                        None => passed.push(test.at),
                    }
                }
                // What it does to an input (bit 0 of its flags: as it ends, else as it starts):
                // an Action, which Zuri's does as it starts. (They are the same where it takes no time.)
                // (A property it holds, and its binds, for the change of the view model after them.)
                (name, _) if name.starts_with("Bindable") => held = (Some(with), test.parts.iter().map(|bind| &objects[bind.at]).collect()),
                // (And an event it fires, as Rive's fires as it starts or as it ends.)
                ("ListenerFireEvent", _) => match place_of(with, "eventId", places).and_then(|event| events.get(&event)) {
                    Some(event) => fired.push((with.u("flags", 0) & 1 != 0, event.clone())),
                    None => passed.push(test.at),
                },
                (does, _) if does.starts_with("Listener") || does.starts_with("FocusAction") => {
                    let change = match does {
                        "ListenerViewModelChange" => self.changed(&std::mem::take(&mut held), with, false),
                        _ => changed(with, self.known(with, input(with), places)),
                    };
                    if change.is_empty() {
                        said.push("what a transition does that is not to an input of its machine, nor a plain change of its view model".into());
                        continue;
                    }
                    if with.u("flags", 0) & 1 != 0 && o.contains_key("blend") {
                        said.push(AT_END.into());
                    }
                    let change = change.into_iter().map(|(of, value)| (of.to_string(), value));
                    tests.push(J::Object(std::iter::once(("type".to_string(), json!("Action"))).chain(change).collect()));
                }
                _ => {
                    self.leave("transitions with a condition that is not imported");
                    return None;
                }
            }
        }
        // Its events, as Rive fires them: those as it starts, then those as it ends (which
        // Zuri's fires as it starts: the same where it takes no time, else said). The first
        // is its `emit`, the rest Emits after it.
        fired.sort_by_key(|event| event.0);
        if o.contains_key("blend") {
            said.extend(fired.iter().filter(|event| event.0).map(|_| AT_END.to_string()));
        }
        // (Before its Actions, as Rive fires its events and then does what it does.)
        let mut fired = fired.into_iter().map(|event| json!(event.1));
        o.extend(fired.next().map(|event| ("emit".to_string(), event)));
        tests.splice(0..0, fired.map(|event| json!({ "type": "Emit", "emit": event })));
        o.insert("children".into(), J::Array(tests));
        said.iter().for_each(|note| self.leave(note));
        passed.into_iter().for_each(|at| self.pass(at));
        Some(J::Object(o))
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
        // (Constraints work in the order of the file, after one another.)
        let (mut drawn, mut constraints, mut index) = (Vec::new(), Vec::new(), BTreeMap::new());
        for child in self.inside[i].clone().into_iter().rev() {
            match self.drawable(child, i) {
                // (And a Focus, which is no more drawn than a Constraint. One split by axis has
                // its second `then`: it goes after it, as they are put back in order below.)
                Some(mut o) if o["type"] == "Constraint" || o["type"] == "Focus" => {
                    constraints.extend(o.as_object_mut().and_then(|o| o.remove("then")));
                    constraints.push(o);
                }
                Some(mut o) => {
                    self.ruled(child, &mut o);
                    drawn.push(o);
                    index.insert(child, drawn.len() as u64);
                }
                None => {}
            }
        }
        // (Of a Solo whose shown group is keyed: each it holds by its number, as `solo` counts.)
        if self.switched.contains(&i) {
            self.solos.insert(i, index);
        }
        drawn.extend(constraints.into_iter().rev());
        drawn
    }

    /// The stops of the gradient `i`, where its opacity may be keyed as their colors' alpha:
    /// no animation keys their colors (38). None for what is no gradient, or where one does.
    fn faded(&self, i: usize) -> Option<Vec<usize>> {
        if !matches!(self.objects[i].name(), "LinearGradient" | "RadialGradient") {
            return None;
        }
        let stops: Vec<usize> = self.inside[i].iter().copied().filter(|at| self.objects[*at].name() == "GradientStop").collect();
        (!stops.iter().any(|stop| self.moving.contains(&(*stop, 38)))).then_some(stops)
    }

    /// The LayoutComponent whose style is the LayoutComponentStyle `style` (held, or named by
    /// its `styleId`), as `style` finds it.
    fn styled(&self, style: usize) -> Option<usize> {
        let of =
            |layout: &usize| self.objects[*layout].name() == "LayoutComponent" && self.style(*layout).is_some_and(|at| std::ptr::eq(at, &self.objects[style]));
        self.places.iter().copied().find(of)
    }

    /// Whether `i` is (in) a paint of a Shape that is hidden (the paints of which are not in
    /// the document) and whose being hidden is not keyed; or a path that is hidden (not part
    /// of its Shape) and whose flags are not keyed, or a point of one.
    // (Not a hidden Shape's paths: a hidden Shape still clips, and takes the pointer.)
    fn unseen(&self, i: usize) -> bool {
        let i = if self.objects[i].name().ends_with("Vertex") { self.up[i].unwrap_or(i) } else { i };
        if is_path(self.objects[i].name()) {
            return self.objects[i].u("pathFlags", 0) & 1 != 0 && !self.moving.contains(&(i, 128));
        }
        let mut up = std::iter::successors(Some(i), |at| self.up[*at]);
        up.by_ref().any(|at| matches!(self.objects[at].name(), "Fill" | "Stroke"))
            && up.next().is_some_and(|shape| {
                self.objects[shape].name() == "Shape" && self.objects[shape].u("drawableFlags", 0) & 1 != 0 && !self.moving.contains(&(shape, 129))
            })
    }

    /// Rive's draw rules of `i` (the last DrawRules it holds, as Rive keeps): in `o`, a
    /// DrawTarget for each of its targets (named once the artboard is drawn: `aim`), and
    /// `drawAt`, the one that is on.
    fn ruled(&mut self, i: usize, o: &mut J) {
        let Some(&rules) = self.inside[i].iter().rfind(|at| self.objects[**at].name() == "DrawRules") else { return };
        // (A RootBone in a bone is in a group of its own, which places it: the rules are its.)
        if o.get("name").is_none() && o["children"].as_array().is_some_and(|inside| inside.len() == 1) {
            return self.ruled(i, &mut o["children"][0]);
        }
        // ponytail: a Shape that holds drawn things is a group of those and then itself in
        // Zuri, and under the group is under them too (Rive's is between them and the Shape):
        // said; a name of its own for the Shape inside, if it matters.
        let drawn = |at: &usize| matches!(self.objects[*at].name(), "Node" | "Shape" | "Image" | "Text" | "NestedArtboard" | "Bone" | "RootBone" | "Solo");
        // (Said of one that is on, or that keys put on.)
        let on = self.draw_at(rules, self.objects[rules].u("drawTargetId", u64::MAX));
        let keyed = self.moving.contains(&(rules, 121));
        let mut targets = Vec::new();
        for at in self.inside[rules].clone() {
            if self.objects[at].name() != "DrawTarget" {
                continue;
            }
            let mut target = json!({ "type": "DrawTarget" });
            if let Some(&drawable) = self.aims.get(&at) {
                target["target"] = json!({ "place": drawable });
            }
            if self.objects[at].u("placementValue", 0) == 1 {
                target["place"] = json!("under");
                let used = keyed || on == targets.len() as u64 + 1;
                if used && self.aims.get(&at).is_some_and(|shape| self.objects[*shape].name() == "Shape" && self.inside[*shape].iter().any(drawn)) {
                    self.leave("draw rules under a Shape that holds others (under what it holds too)");
                }
            }
            targets.push(target);
        }
        let Some(o) = o.as_object_mut().filter(|_| !targets.is_empty()) else { return };
        if on > 0 {
            o.insert("drawAt".into(), json!(on));
        }
        if let Some(children) = o.entry("children").or_insert_with(|| json!([])).as_array_mut() {
            children.extend(targets);
        }
    }

    /// Zuri's `drawAt` of the DrawRules `rules` where the DrawTarget of the id `id` is on:
    /// its number among them, or 0 (none).
    fn draw_at(&self, rules: usize, id: u64) -> u64 {
        let on = self.places.get(id as usize);
        let mut targets = self.inside[rules].iter().filter(|at| self.objects[**at].name() == "DrawTarget");
        targets.position(|at| Some(at) == on).map_or(0, |at| at as u64 + 1)
    }

    /// Zuri's `solo` of the Solo `solo` (one whose shown group is keyed) where it shows what
    /// is at the place `place`: its number among what it holds, or one past the last.
    fn shown(&self, solo: usize, place: u64) -> u64 {
        let index = &self.solos[&solo];
        self.places.get(place as usize).and_then(|at| index.get(at)).copied().unwrap_or(index.len() as u64 + 1)
    }

    /// The constraint `i` as a Constraint of the document, its target its place (named
    /// once the artboard is drawn: `aim`). None where Zuri has no such constraint, which
    /// is said.
    fn constraint(&mut self, i: usize) -> Option<J> {
        let (from, ty) = (&self.objects[i], self.objects[i].name());
        let kind = CONSTRAINTS.iter().position(|of| *of == ty)?;
        if let Some(why) = self.dropped(i) {
            self.leave(why);
            return None;
        }
        let target = self.aims[&i];
        let names = ["translation", "rotation", "scale", "transform", "distance", "followPath", "ik"];
        let mut o = Map::from_iter([("type".to_string(), json!("Constraint")), ("constrain".to_string(), json!(names[kind]))]);
        self.call(&mut o, i, false);
        o.insert("target".into(), json!({ "place": target }));
        put(&mut o, "strength", num(from.f("strength", 1.0)), 1.0);
        let space = ["world", "local"];
        if kind <= 3 {
            Self::name_of(&mut o, "sourceSpace", from.u("sourceSpaceValue", 0), &space);
            Self::name_of(&mut o, "destSpace", from.u("destSpaceValue", 0), &space);
        }
        let flag = |on: &str, value: &str| (from.u(on, 0) != 0).then(|| from.f(value, 0.0));
        // (Of a place, a turn, a size, a path: with the thing's own on top.)
        if from.u("offset", 0) != 0 && [0, 1, 2, 5].contains(&kind) {
            o.insert("offset".into(), json!(true));
        }
        match kind {
            0..=2 => {
                // What is copied of each axis, at what rate, between what limits; a turn
                // has one of each, in radians.
                let x = (from.u("doesCopy", 1) != 0, from.f("copyFactor", 1.0), [flag("min", "minValue"), flag("max", "maxValue")]);
                let y = if kind == 1 {
                    x
                } else {
                    (from.u("doesCopyY", 1) != 0, from.f("copyFactorY", 1.0), [flag("minY", "minValueY"), flag("maxY", "maxValueY")])
                };
                // (One that copies nothing is `dropped`.)
                let (copied, axis) = match (x.0, y.0) {
                    (true, true) => (x, 0),
                    (true, false) => (x, 1),
                    _ => (y, 2),
                };
                // (Each axis at a rate or between limits of its own: a Constraint of each, as they
                // copy apart, the second `then`. Not one that keys or binds change, which would
                // change the first alone: said.)
                let apart = axis == 0 && (x.1 != y.1 || x.2 != y.2);
                let split = apart && self.moving.range((i, 0)..(i + 1, 0)).next().is_none() && !objects_bound(self.objects, i);
                Self::name_of(&mut o, "axis", if split { 1 } else { axis }, &["both", "x", "y"]);
                if apart && !split && x.1 != y.1 {
                    self.leave("constraints that copy each axis at a rate of its own, keyed or bound (both are at the first's)");
                }
                // (Zuri's limits are on what is copied, the same for both axes.)
                let other = if axis == 2 { x } else { y };
                if (apart && !split && x.2 != y.2) || (axis != 0 && other.2.iter().any(Option::is_some)) {
                    self.leave("constraints with limits of their own on each axis, or on one they do not copy (the copied one's are kept)");
                }
                if axis != 0 && from.u("destSpaceValue", 0) == 1 {
                    self.leave("constraints that put one axis within the parent and leave the other (Rive puts that one at 0, Zuri leaves it)");
                }
                let crossed = |limits: [Option<f64>; 2]| matches!(limits, [Some(min), Some(max)] if min > max);
                if crossed(copied.2) || (split && crossed(y.2)) {
                    self.leave("constraints whose limits cross (Rive keeps to the least, Zuri to the most)");
                }
                Self::name_of(&mut o, "minMaxSpace", from.u("minMaxSpaceValue", 0), &space);
                // What is copied of an axis, at what rate, between what limits.
                let degrees = if kind == 1 { 180.0 / std::f64::consts::PI } else { 1.0 };
                let rated = |o: &mut Map<String, J>, (_, factor, limits): (bool, f64, [Option<f64>; 2])| {
                    put(o, "factor", num(factor), 1.0);
                    o.extend(["min", "max"].into_iter().zip(limits).filter_map(|(key, limit)| Some((key.to_string(), num(limit? * degrees)))));
                };
                if split {
                    // (Of no name: one has a name only where keys or binds reach it.)
                    let mut then = o.clone();
                    then.insert("axis".into(), json!("y"));
                    rated(&mut then, y);
                    o.insert("then".into(), J::Object(then));
                }
                rated(&mut o, copied);
            }
            3 => {
                // Put by a point of a Text's box, always given (Rive's is its corner unless
                // said). Rive has a box of nothing else here: anything else is followed by
                // its place.
                if self.objects[target].name() == "Text" {
                    o.insert("originX".into(), num(from.f("originX", 0.0)));
                    o.insert("originY".into(), num(from.f("originY", 0.0)));
                }
            }
            4 => {
                o.insert("distance".into(), num(from.f("distance", 100.0)));
                Self::name_of(&mut o, "limit", from.u("modeValue", 0), &["closer", "further", "exact"]);
            }
            5 => {
                put(&mut o, "position", num(from.f("distance", 0.0)), 0.0);
                if from.u("orient", 1) == 0 {
                    o.insert("orient".into(), json!(false));
                }
                if from.u("sourceSpaceValue", 0) != 0 || from.u("destSpaceValue", 0) != 0 {
                    self.leave("constraints that follow a path within a parent (they are worked out on the artboard)");
                }
            }
            _ => {
                // The bone it is on and so many above it that are bones, as in Rive.
                let up = |at: &usize| self.up[*at].filter(|on| self.objects[*on].name().ends_with("Bone"));
                let chain: Vec<usize> = std::iter::successors(self.up[i], up).take(from.u("parentBoneCount", 0).min(2 * DEEPEST as u64) as usize + 1).collect();
                o.insert("bones".into(), json!(chain.len()));
                // Rive bends a chain one way (the other with `invertDirection`), as its first
                // bone's parent sees it; Zuri the way it bends as it stands, clockwise when
                // it is straight (the other with `invert`), reading that at each bone from
                // its start, the next one's start and the tip's far end. Which way the
                // document's chain bends there at its top says which Zuri's is.
                // ponytail: told at the top bone only, so a chain that bends both ways
                // further down may bend the other way there; an `invert` for each bone,
                // in the runtime, would be Rive's always.
                if let [.., second, top] = chain[..] {
                    let (a, b, tip) = (self.world(top), self.world(second), self.world(chain[0]));
                    let length = self.objects[chain[0]].f("length", 0.0) as f32;
                    let end = (tip.tx + tip.a * length, tip.ty + tip.b * length);
                    let cross = (b.tx - a.tx) * (end.1 - b.ty) - (b.ty - a.ty) * (end.0 - b.tx);
                    let mirrored = self.up[top].is_some_and(|parent| {
                        let m = self.world(parent);
                        m.a * m.d - m.b * m.c < 0.0
                    });
                    if (cross < 0.0) != ((from.u("invertDirection", 0) != 0) == mirrored) {
                        o.insert("invert".into(), json!(true));
                    }
                }
            }
        }
        Some(J::Object(o))
    }

    /// Why the constraint `i` is left out, where it is (before what it follows is known
    /// to be in the document: that is found by `aim`).
    fn dropped(&self, i: usize) -> Option<&'static str> {
        let (from, ty) = (&self.objects[i], self.objects[i].name());
        let Some(&target) = self.aims.get(&i) else {
            return Some("constraints with no target (they hold what they are on within limits: that is not kept)");
        };
        // (What a constraint can follow in the document: what is placed there in its own
        // right. A path of a Shape is placed, but within its Shape: Zuri's follow none.)
        if is_path(self.objects[target].name()) {
            return Some("constraints that follow a path of a Shape (Zuri's follow what is placed in its own right)");
        }
        if !self.made_at(target) {
            return Some(UNSEEN);
        }
        let copies = from.u("doesCopy", 1) != 0 || (ty != "RotationConstraint" && from.u("doesCopyY", 1) != 0);
        let tip = self.up[i].is_some_and(|tip| self.objects[tip].name().ends_with("Bone"));
        match ty {
            "TranslationConstraint" | "RotationConstraint" | "ScaleConstraint" if !copies => {
                Some("constraints that copy nothing (they hold what they are on within limits: that is not kept)")
            }
            "FollowPathConstraint" if self.objects[target].name() != "Shape" => Some("constraints that follow the path of what is not a Shape"),
            "IKConstraint" if !tip => Some("constraints that reach for a target from what is not a bone"),
            _ => None,
        }
    }

    /// Names the target of each Constraint in `o` and what it holds, now that it is
    /// known what is in the document and in which group: one whose target is not is
    /// left out (counted in `gone`). A Transform constraint is put at a point of a
    /// Text's own box, and a FollowPath one goes along a Shape's own outline: the Text
    /// or Shape inside its group, where it is in one.
    fn aim(&self, o: &mut J, gone: &mut [usize; 3]) {
        let Some(children) = o.get_mut("children").and_then(J::as_array_mut) else { return };
        children.retain_mut(|child| {
            // (A thumb's `scrollBar` names the Layout that scrolls, where that came in.)
            if let Some(place) = child.get("scrollBar").and_then(|bar| bar.get("place")).and_then(J::as_u64).map(|place| place as usize) {
                match self.target(place).filter(|_| self.made.contains(&place)) {
                    Some(name) => child["scrollBar"] = json!(name),
                    None => {
                        if let Some(o) = child.as_object_mut() {
                            o.remove("scrollBar");
                            o.remove("ownLength");
                        }
                        gone[2] += 1;
                    }
                }
            }
            let Some(place) = child.get("target").and_then(|target| target.get("place")).and_then(J::as_u64).map(|place| place as usize) else { return true };
            let own = matches!(child["constrain"].as_str(), Some("transform" | "followPath")) && self.boxed.contains(&place);
            let name = if own { self.boxes.get(&place) } else { self.target(place) };
            match name.filter(|_| self.made.contains(&place)) {
                Some(name) => {
                    child["target"] = json!(name);
                    true
                }
                // (A DrawTarget keeps its place among its parent's, which `drawAt` counts:
                // with no target it draws all in place.)
                None if child["type"] == "DrawTarget" => {
                    child.as_object_mut().map(|o| o.remove("target"));
                    gone[1] += 1;
                    true
                }
                None => {
                    gone[0] += 1;
                    false
                }
            }
        });
        children.iter_mut().for_each(|child| self.aim(child, gone));
    }

    /// The name in the document of the asset `asset`, if it is a `class` (a picture, a
    /// font) and the file has its bytes (they follow it). One with no name is `otherwise`.
    fn stored(&mut self, asset: usize, class: &str, otherwise: &str) -> Option<String> {
        if !self.held(asset, class) {
            return None;
        }
        let wanted = self.called(asset).unwrap_or_else(|| otherwise.into());
        Some(self.pictures.entry(asset).or_insert_with(|| self.named.give(&wanted, &|_| true)).clone())
    }

    /// Whether the asset `asset` is a `class` whose bytes the file has.
    fn held(&self, asset: usize, class: &str) -> bool {
        // ponytail: the bytes are looked for right after the asset, where every file seen
        // has them: Rive takes them from wherever they are before the next asset.
        let contents = self.objects.get(asset + 1).filter(|contents| contents.name() == "FileAssetContents" && self.objects[asset].name() == class);
        matches!(contents.and_then(|contents| contents.get("bytes")), Some(Val::Bytes(bytes)) if !bytes.is_empty())
    }

    /// The font of the FontAsset at `asset`, from its bytes (which follow it).
    fn face(&self, asset: usize) -> Option<Font<'a>> {
        match self.objects.get(asset + 1)?.get("bytes") {
            Some(Val::Bytes(bytes)) => Font::new(bytes, []),
            _ => None,
        }
    }

    /// A style's place on a font's axes (its TextStyleAxis children): its `weight`, and the
    /// rest as `axes`, each a tag of four letters in a number, into `o`. (One that is no four
    /// letters is said, unless `quiet`: said already.)
    fn axes(&mut self, style: usize, o: &mut Map<String, J>, quiet: bool) {
        let objects = self.objects;
        let mut axes = Vec::new();
        for axis in self.inside[style].iter().map(|axis| &objects[*axis]).filter(|axis| axis.name() == "TextStyleAxis").collect::<Vec<_>>() {
            let tag = axis.u("tag", 0);
            match (tag, u32::try_from(tag).ok().map(u32::to_be_bytes)) {
                (WGHT, _) => drop(o.insert("weight".into(), num(axis.f("axisValue", 400.0)))),
                (_, Some(tag)) if tag.iter().all(u8::is_ascii_graphic) => {
                    axes.push(format!("{} {}", String::from_utf8_lossy(&tag), num(axis.f("axisValue", 0.0))))
                }
                _ if quiet => {}
                _ => self.leave("font axes that are no four letters"),
            }
        }
        if !axes.is_empty() {
            o.insert("axes".into(), json!(axes.join(" ")));
        }
    }

    /// A TextInput (Rive's 569), as Zuri's: its TextStyle's font, size, weight and axes; its
    /// `text`, `multiline` (Rive's is unless it says not), `obscured`, `maxCharacters` and
    /// alignment; its TextInputText's paints as its own, its TextInputCursor a Caret and its
    /// TextInputSelection a Selection, each with its paints. None (said) where its font is not
    /// in the file.
    // ponytail: its width and height are its scroll viewport's, where that is of a fixed size;
    // elsewhere Rive's layout gives them, which is not worked out here (a multiline one breaks at
    // its line breaks alone, said). No TextInputSelectedText's own paints, nor
    // `selectAllOnFocus` (said where set).
    fn text_input(&mut self, i: usize) -> Option<Map<String, J>> {
        let (objects, from) = (self.objects, &self.objects[i]);
        let kids = self.inside[i].clone();
        let of = |name: &str| kids.iter().copied().find(|c| objects[*c].name() == name);
        let Some(style) = of("TextStyle").or_else(|| of("TextStylePaint")) else {
            self.leave("text inputs with no style (Rive's sets none)");
            return None;
        };
        let Some(asset) = place_of(&objects[style], "fontAssetId", &self.assets).filter(|asset| self.held(*asset, "FontAsset")) else {
            self.leave("text in a font that is not in the file");
            return None;
        };
        let font = self.stored(asset, "FontAsset", "font")?;
        let size = objects[style].f("fontSize", 12.0);
        let mut o = Map::from_iter([("asset".to_string(), json!(font)), ("size".to_string(), num(size))]);
        if let Some(text) = from.text("text").filter(|text| !text.is_empty()) {
            o.insert("text".into(), json!(text));
        }
        // (As far apart as the font says, unless the style says how far: Zuri's in sizes.)
        let face = self.face(asset);
        let natural = face.as_ref().map_or(1.2, |face| f64::from(face.ascender - face.descender) / f64::from(face.units_per_em));
        let apart = objects[style].f("lineHeight", -1.0);
        o.insert("lineHeight".into(), num(if apart >= 0.0 && size > 0.0 { apart / size } else { natural }));
        put(&mut o, "letterSpacing", num(objects[style].f("letterSpacing", 0.0)), 0.0);
        self.axes(style, &mut o, false);
        // In a scroll viewport (the content its parent, with a ScrollConstraint, in a Layout of a
        // fixed size), its lines are set in that Layout's box, less its padding, as Rive's.
        let content = place_of(from, "parentId", &self.places).filter(|c| self.inside[*c].iter().any(|k| objects[*k].name() == "ScrollConstraint"));
        let viewport = content.and_then(|c| place_of(&objects[c], "parentId", &self.places)).filter(|v| objects[*v].name() == "LayoutComponent");
        if let Some(v) = viewport {
            let style = self.style(v);
            for (side, scale, units, pads) in [
                ("width", "layoutWidthScaleType", "widthUnitsValue", ["paddingLeft", "paddingRight"]),
                ("height", "layoutHeightScaleType", "heightUnitsValue", ["paddingTop", "paddingBottom"]),
            ] {
                if style.is_none_or(|style| style.u(scale, 0) == 0 && style.u(units, 1) == 1) {
                    let pad = style.map_or(0.0, |style| self.points(style, pads[0]) + self.points(style, pads[1]));
                    put(&mut o, side, num((objects[v].f(side, 0.0) - pad).max(0.0)), 0.0);
                }
            }
        }
        if from.u("multiline", 1) != 0 {
            o.insert("multiline".into(), json!(true));
            if !o.contains_key("width") {
                self.leave("text inputs in many lines (their width, which Rive's layout gives, is not: they break at line breaks alone)");
            }
        }
        if from.u("obscured", 0) != 0 {
            o.insert("obscured".into(), json!(true));
        }
        for key in ["maxCharacters", "maxLines"] {
            if let Some(most) = Some(from.u(key, 0)).filter(|most| *most > 0) {
                o.insert(key.into(), json!(most));
            }
        }
        let align = from.u("alignValue", 0);
        Self::name_of(&mut o, "align", align, &["", "right", "center", "justify"]);
        Self::name_of(&mut o, "verticalAlign", from.u("verticalAlignValue", 0), &["top", "bottom", "middle"]);
        // (Which only a height, its scroll viewport's, has room for.)
        if o.contains_key("verticalAlign") && !o.contains_key("height") {
            self.leave("the vertical alignment of text inputs not in a scroll viewport of a fixed size");
        }
        if from.u("selectAllOnFocus", 0) != 0 {
            self.leave("text inputs that select all as they take the focus");
        }
        // Its parts: the text's paints its own, the caret's and the selection's in theirs.
        let mut children = Vec::new();
        let paints = |this: &mut Self, part: usize| -> Vec<J> {
            let held = this.inside[part].clone();
            held.into_iter().filter(|c| matches!(objects[*c].name(), "Fill" | "Stroke")).filter_map(|c| this.paint(c, (0.0, 0.0))).collect()
        };
        if let Some(text) = of("TextInputText") {
            children.extend(paints(self, text));
        }
        for (part, ty) in [("TextInputCursor", "Caret"), ("TextInputSelection", "Selection")] {
            if let Some(part) = of(part) {
                children.push(json!({ "type": ty, "children": paints(self, part) }));
            }
        }
        if of("TextInputSelectedText").is_some() {
            self.leave("the paints of a text input's selected letters (they are its others)");
        }
        o.insert("children".into(), J::Array(children));
        Some(o)
    }

    /// The Text `i` as a Text of the document, with its runs and their paints, and how
    /// far its box is from where the Text is. None where it has no run, or is in a font
    /// that is not in the file (which is said).
    fn text(&mut self, i: usize) -> Option<(Map<String, J>, (f64, f64))> {
        let (objects, from) = (self.objects, &self.objects[i]);
        let runs: Vec<(usize, usize)> = self.inside[i].iter().filter_map(|run| Some((*run, *self.styled.get(run)?))).collect();
        let lost = self.inside[i].iter().filter(|run| objects[**run].name() == "TextValueRun" && !self.styled.contains_key(run)).count();
        (0..lost).for_each(|_| self.leave("runs of text whose style is not in the file"));
        // Each style's font: an asset of the file, by its number among them. (All are
        // looked for before any is taken into the document.)
        let assets: Vec<Option<usize>> =
            runs.iter().map(|run| place_of(&objects[run.1], "fontAssetId", &self.assets).filter(|asset| self.held(*asset, "FontAsset"))).collect();
        if assets.contains(&None) {
            self.leave("text in a font that is not in the file");
            return None;
        }
        let mut fonts: BTreeMap<usize, (usize, String)> = BTreeMap::new();
        for (&(_, style), asset) in runs.iter().zip(assets.into_iter().flatten()) {
            fonts.insert(style, (asset, self.stored(asset, "FontAsset", "font")?));
        }
        let first = runs.first()?.1;
        // What the font says of its lines: how far a baseline is below the top of its
        // line and how far the line goes on below it, as parts of the size. Rive sets
        // lines that far apart unless a style says how far; Zuri by a number of sizes.
        // (A font's bytes follow it.)
        let face = self.face(fonts[&first].0);
        let em = face.as_ref().map_or(1.0, |face| f64::from(face.units_per_em));
        let (ascent, descent) = face.as_ref().map_or((1.0, 0.2), |face| (f64::from(face.ascender) / em, -f64::from(face.descender) / em));
        if face.is_none() {
            self.leave("text in a font whose measures could not be read (its lines are 1.2 sizes apart)");
        }
        let (size, apart) = (objects[first].f("fontSize", 12.0), objects[first].f("lineHeight", -1.0));
        let pitch = if apart >= 0.0 && size > 0.0 { apart / size } else { ascent + descent };
        // (Its runs all as large and as far apart: how tall its lines are is known.)
        let even = runs.iter().all(|run| (objects[run.1].f("fontSize", 12.0), objects[run.1].f("lineHeight", -1.0)) == (size, apart));
        let mut o = Map::from_iter([("asset".to_string(), json!(fonts[&first].1)), ("size".to_string(), num(size)), ("lineHeight".to_string(), num(pitch))]);
        put(&mut o, "paragraphSpacing", num(from.f("paragraphSpacing", 0.0)), 0.0);
        let align = from.u("alignValue", 0);
        Self::name_of(&mut o, "align", align, &["", "right", "center", "justify"]);
        if align > 3 {
            self.leave("text alignments Zuri has not (set from the left)");
        }
        // A Run for each run, in its style: size, weight, spacing, font, and the paints
        // of the style. Where every run is in one style, its paints are the Text's.
        let (one, mut made, mut children, mut set) = (runs.iter().all(|run| run.1 == first), BTreeMap::new(), Vec::new(), Vec::new());
        // (And the runs in another font than the first's, which the measure reads.)
        let (mut measurable, mut foreign) = (true, BTreeSet::new());
        let mut at = BTreeMap::new();
        for &(run, style) in &runs {
            let (of, again) = (&objects[style], made.contains_key(&style));
            if !again {
                // (Of a style, its paints are made once; what else it has is left, and said.)
                let inside = self.inside[style].clone();
                inside.iter().filter(|child| !matches!(objects[**child].name(), "Fill" | "Stroke" | "TextStyleAxis")).for_each(|child| self.pass(*child));
                let paints: Vec<J> = inside.into_iter().filter_map(|paint| self.paint(paint, (0.0, 0.0))).collect();
                made.insert(style, paints);
            }
            let mut paints =
                if one && again || again && !self.copy(made[&style].iter().map(crate::lottie::heft).sum()) { Vec::new() } else { made[&style].clone() };
            // ponytail: the paints of a style that several runs are in are written for each
            // run, and a Track finds one by its name: the first run's are named, and a key
            // of such a paint is of the first run's. A paint that Runs share would be one.
            if again {
                paints.iter_mut().for_each(unnamed);
            }
            let mut ro = Map::from_iter([("type".to_string(), json!("Run"))]);
            self.call(&mut ro, run, true);
            let text = objects[run].text("text").unwrap_or_default();
            ro.insert("text".into(), json!(text));
            ro.insert("size".into(), num(of.f("fontSize", 12.0)));
            put(&mut ro, "letterSpacing", num(of.f("letterSpacing", 0.0)), 0.0);
            // (A font that varies: how heavy it is here, and where it is on its other axes.)
            self.axes(style, &mut ro, again);
            // (A font that varies by weight, where the style says none, is as heavy as the
            // font is unless told: Zuri's Run is 400 unless told.)
            let heavy = self.face(fonts[&style].0).and_then(|face| {
                Some(face.tables.fvar().ok()?.axes().ok()?.iter().find(|axis| axis.axis_tag() == Tag::new(b"wght"))?.default_value().to_f32())
            });
            if !ro.contains_key("weight") {
                put(&mut ro, "weight", num(f64::from(heavy.unwrap_or(400.0))), 400.0);
            }
            if fonts[&style].1 != fonts[&first].1 {
                ro.insert("asset".into(), json!(fonts[&style].1));
            }
            if one {
                children.append(&mut paints);
            } else if !paints.is_empty() {
                ro.insert("children".into(), J::Array(paints));
            }
            // (For measuring: each letter with its size, the room after it and its run.)
            set.extend(text.chars().map(|letter| (letter, of.f("fontSize", 12.0), of.f("letterSpacing", 0.0), run)));
            // (In the first's font, at its own weight and axes: what is measured, below.)
            let weight = ro.get("weight").and_then(J::as_f64).unwrap_or(400.0);
            measurable &= !ro.contains_key("asset") && !ro.contains_key("axes") && heavy.is_none_or(|heavy| f64::from(heavy) == weight);
            if ro.contains_key("asset") {
                foreign.insert(run);
            }
            at.insert(run, children.len());
            children.push(J::Object(ro));
        }
        // Its modifiers: on the Text, or on the Run a range is of.
        // (Of letters in runs of one font, size and line pitch, the baseline is as far down
        // a line as the font says.)
        let like = |style: usize| {
            let of = &objects[style];
            fonts[&style].0 == fonts[&first].0 && (of.f("fontSize", 12.0), of.f("lineHeight", -1.0)) == (size, apart)
        };
        let alike = runs.iter().all(|run| like(run.1));
        for group in self.inside[i].clone().into_iter().filter(|group| objects[*group].name() == "TextModifierGroup") {
            // (A range of a run that is not brought in is left before anything is made of it.)
            if self.ranges(group).next().and_then(|range| self.ranged.get(&range)).is_some_and(|run| !at.contains_key(run)) {
                self.leave("text modifiers of a run that is not brought in");
                continue;
            }
            // (Of a range of one run, that run's letters alone are turned.)
            let of = self.ranges(group).next().and_then(|range| self.ranged.get(&range)).and_then(|run| runs.iter().find(|of| of.0 == *run));
            let Some((run, modifier)) = self.modifier(group, ascent / pitch, of.map_or(alike, |of| like(of.1))) else { continue };
            match run.and_then(|run| at.get(&run)).and_then(|at| children[*at].as_object_mut()) {
                Some(run) => {
                    if let Some(of) = run.entry("children").or_insert_with(|| json!([])).as_array_mut() {
                        of.push(modifier);
                    }
                }
                None => children.push(modifier),
            }
        }
        o.insert("children".into(), J::Array(children));
        // The box. Rive's Text is as wide as its lines (0), as wide as it says and as tall
        // as its lines (1), or as wide and as tall as it says (2); and it is placed by a
        // point of that box (`originX`, `originY`: its corner unless said), Zuri's by
        // its corner.
        let (sizing, origin) = (from.u("sizingValue", 0), (from.f("originX", 0.0), from.f("originY", 0.0)));
        let lines = set.split(|letter| letter.0 == '\n');
        // How wide its lines are, as Rive's: each run of a line shaped alone, as Rive's HarfBuzz
        // shapes it (its kerning, ligatures, marks, any script), and the room after each letter;
        // with no breaking of lines. Exact for lines in one font, at its own weight and axes, of
        // letters it has (a Text placed by its middle and set from its middle, or by its end and
        // from its end, is right whatever it comes to); any other is as near as that (a run in
        // another font by the first's advances).
        let font = face.as_ref().and_then(|face| {
            let bytes = face.tables.data().as_bytes();
            harfrust::Font::new(zuri_core::font::untracked(bytes).unwrap_or_else(|| bytes.to_vec()), 0)
        });
        let wides = face.as_ref().map(Wide);
        let shaper = font.as_ref().map(|font| harfrust::ShaperFont::new(font).with_font_funcs(wides.as_ref().map(|wide| wide as &dyn harfrust::FontFuncs)));
        let glyph = |letter: char| face.as_ref().and_then(|face| face.glyph(letter));
        let advance = |letter: &(char, f64, f64, usize)| {
            face.as_ref().and_then(|face| Some(face.advance(glyph(letter.0)?))).map_or(0.5, |wide| f64::from(wide) / em) * letter.1 + letter.2
        };
        // (A script at a time, as HarfBuzz is given it and the runtime gives it (a space, a digit
        // or a mark is of the letters before it, or else after); the room after each character
        // that takes some, as the runtime's: once for a ligature or a reordered syllable.)
        let run_wide = |run: &[(char, f64, f64, usize)]| match &shaper {
            Some(shaper) if !foreign.contains(&run[0].3) => {
                use unicode_script::{Script, UnicodeScript};
                let neutral = |script: &Script| matches!(script, Script::Common | Script::Inherited | Script::Unknown);
                let mut was = run.iter().map(|letter| letter.0.script()).find(|script| !neutral(script)).unwrap_or(Script::Common);
                let scripts: Vec<Script> = run
                    .iter()
                    .map(|letter| {
                        let script = letter.0.script();
                        if !neutral(&script) {
                            was = script;
                        }
                        was
                    })
                    .collect();
                let mut wide = 0.0;
                let mut from = 0;
                for same in scripts.chunk_by(|a, b| a == b) {
                    let mut buffer = harfrust::Buffer::new();
                    buffer.push_str(&run[from..from + same.len()].iter().map(|letter| letter.0).collect::<String>());
                    buffer.guess_segment_properties();
                    if harfrust::shape(shaper, &mut buffer, harfrust::ShapeOptions::new()).is_err() {
                        return run.iter().map(advance).sum();
                    }
                    let glyphs = buffer.glyph_infos().iter().zip(buffer.glyph_positions());
                    let roomy: BTreeSet<u32> = glyphs.clone().filter(|(_, at)| at.x_advance != 0).map(|(info, _)| info.cluster).collect();
                    wide += glyphs.map(|(_, at)| f64::from(at.x_advance)).sum::<f64>() / em * run[0].1 + roomy.len() as f64 * run[0].2;
                    from += same.len();
                }
                wide
            }
            _ => run.iter().map(advance).sum(),
        };
        let wide = lines.clone().map(|line| line.chunk_by(|a, b| a.3 == b.3).map(run_wide).sum::<f64>()).fold(0.0, f64::max);
        let lettered = set.iter().all(|letter| letter.0 == '\n' || glyph(letter.0).is_some());
        let measured = measurable && face.is_some() && lettered;
        let count = lines.count() as f64;
        let tall = count * pitch * size + from.f("paragraphSpacing", 0.0) * (count - 1.0);
        let (width, height) = match sizing {
            0 => (wide, tall),
            1 => (from.f("width", 0.0), tall),
            _ => (from.f("width", 0.0), from.f("height", 0.0)),
        };
        if sizing > 0 || origin.0 != 0.0 || align != 0 {
            o.insert("width".into(), num(width));
        }
        if (sizing == 0 || from.u("wrapValue", 0) == 1) && o.contains_key("width") {
            o.insert("noWrap".into(), json!(true));
        }
        // (Down, a Text whose lines are not broken is as tall as its lines are many, if
        // they are all as tall; and its first baseline is as far down as its first line's
        // ascent, if that is known and the lines are set from the top.)
        let across = sizing > 0 || measured || [(0.0, 0), (0.5, 2), (1.0, 1)].contains(&(origin.0, align % 3)); // (Justified, 3, is set from the left.)
        let down = match sizing {
            0 => origin.1 == 0.0 || even,
            1 => origin.1 == 0.0,
            _ => true,
        };
        let baseline = from.u("originValue", 0) == 1;
        let exact = across && down && (!baseline || (even && (sizing < 2 || from.u("verticalAlignValue", 0) == 0)));
        if !exact {
            self.leave("text placed by a point that depends on how its lines are set (in several fonts or another weight than its font's, with letters it has not, broken into lines, or with runs of several sizes, it is measured near)");
        }
        // (Measured shaped, it is where Rive has it in a runtime that shapes; not in the web's
        // players that do not, which set such letters one by one, and kern by Latin's tables.)
        // ponytail: told by their blocks; a Latin font's `calt` is not looked for: measure it unshaped
        // too (`zuri_core::text::layout`) and say it where the two differ, if one comes in wrong.
        let latin = ['\0'..='\u{02ff}', '\u{1e00}'..='\u{1eff}', '\u{2c60}'..='\u{2c7f}', '\u{a720}'..='\u{a7ff}', '\u{fb00}'..='\u{fb06}'];
        let plain = |letter: char| !crate::font::shaped(letter) && (!letter.is_alphabetic() || latin.iter().any(|block| block.contains(&letter)));
        let by_width = !(sizing > 0 || [(0.0, 0), (0.5, 2), (1.0, 1)].contains(&(origin.0, align % 3)));
        if exact && by_width && !set.iter().all(|letter| plain(letter.0)) {
            self.leave("text placed by a point in letters other than Latin's or that a shaper sets (Greek, Cyrillic, Arabic, the Indic scripts, marks): where Rive has it in zuri-shaped.wasm and the engines' libraries, near in zuri.wasm");
        }
        if sizing >= 2 {
            o.insert("height".into(), num(height));
            Self::name_of(&mut o, "verticalAlign", from.u("verticalAlignValue", 0), &["top", "bottom", "middle"]);
            Self::name_of(&mut o, "overflow", from.u("overflowValue", 0), &["visible", "hidden", "clipped", "ellipsis", "fit", "fit"]);
        }
        // (Placed by its first baseline, it is that far up.)
        let up = if baseline { ascent * size } else { 0.0 };
        // Rive leaves room after the last letter of a line, and Zuri does not: a line set
        // from the middle or the end is that room (half of it, from the middle) further on
        // in Rive. ponytail: the room after the text's last letter; lines that end in
        // letters with other room after them are as near as that.
        let trail = set.last().map_or(0.0, |letter| letter.2) * [0.0, 1.0, 0.5][(align as usize).min(3) % 3];
        Some((o, (-origin.0 * width - trail, -origin.1 * height - up)))
    }

    /// The text modifier group `group` as a Modifier, by its first range (the rest Ranges of
    /// it), and the run that range is of (where it is of one). `baseline`: how far down its
    /// line a letter's baseline is, as a part of the line. None where it changes nothing.
    fn modifier(&mut self, group: usize, baseline: f64, alike: bool) -> Option<(Option<usize>, J)> {
        let objects = self.objects;
        let g = &objects[group];
        // (What else it has, a variation of the font or a path to follow, is left, and said.)
        self.inside[group].clone().into_iter().filter(|other| objects[*other].name() != "TextModifierRange").for_each(|other| self.pass(other));
        let (range, more) = {
            let mut ranges = self.ranges(group);
            (ranges.next()?, ranges.collect::<Vec<_>>())
        };
        let r = &objects[range];
        // (Of nothing, a range that takes away, multiplies or takes the least leaves
        // nothing, or less than nothing.)
        if matches!(r.u("modeValue", 0), 1..=3) {
            self.leave("text modifiers whose first range takes away, multiplies or takes the least (they are left)");
            return None;
        }
        let mut m = Map::from_iter([("type".to_string(), json!("Modifier"))]);
        self.call(&mut m, group, false);
        Self::name_of(&mut m, "units", r.u("unitsValue", 0), &["characters", "letters", "words", "lines"]);
        self.range_of(range, &mut m);
        if r.u("clamp", 0) != 0 {
            m.insert("clamp".into(), json!(true));
        }
        // The rest, each a Range of it with its mode and clamp (Rive's own order and names), and
        // its units where they are not the first's; of the same run.
        let mut further = Vec::new();
        for at in more {
            let o = &objects[at];
            if self.ranged.get(&at) != self.ranged.get(&range) {
                self.leave("text modifier ranges of another run than their group's first (they are left)");
                continue;
            }
            let mut rm = Map::from_iter([("type".to_string(), json!("Range"))]);
            // (Counting other units than the first: its own, as Rive's; characters too, which a
            // Range not saying would take from its Modifier.)
            let counts = o.u("unitsValue", 0);
            let Some(units) = ["characters", "letters", "words", "lines"].get(counts as usize) else {
                self.leave("text modifier ranges of units Zuri does not know (they are left)");
                continue;
            };
            if counts != r.u("unitsValue", 0) {
                rm.insert("units".into(), json!(units));
            }
            self.call(&mut rm, at, false);
            self.range_of(at, &mut rm);
            Self::name_of(&mut rm, "mode", o.u("modeValue", 0), &["add", "subtract", "multiply", "min", "max", "difference"]);
            if o.u("clamp", 0) != 0 {
                rm.insert("clamp".into(), json!(true));
            }
            further.push(J::Object(rm));
        }
        if !further.is_empty() {
            m.insert("children".into(), J::Array(further));
        }
        // What it changes, as its flags say: where a letter is, its turn, its size, its
        // opacity.
        let flags = g.u("modifierFlags", 0);
        let (moved, turned, sized, faded) = (flags & 4 != 0, flags & 8 != 0, flags & 16 != 0, flags & 32 != 0);
        if moved {
            put(&mut m, "x", num(g.f("x", 0.0)), 0.0);
            put(&mut m, "y", num(g.f("y", 0.0)), 0.0);
        }
        if turned {
            put(&mut m, "rotation", num(g.f("rotation", 0.0).to_degrees()), 0.0);
        }
        if sized {
            put(&mut m, "scaleX", num(g.f("scaleX", 1.0)), 1.0);
            put(&mut m, "scaleY", num(g.f("scaleY", 1.0)), 1.0);
        }
        // Rive turns and sizes each letter about the middle of its advance on the baseline
        // (and so far off as its origin says, where it says one); Zuri about a point of the
        // unit's box: the same, for letters about that point.
        if turned || sized {
            let letters = r.u("unitsValue", 0) <= 1;
            let pinned = flags & 1 == 0 || (g.f("originX", 0.0) == 0.0 && g.f("originY", 0.0) == 0.0);
            m.insert("originY".into(), num(baseline));
            if !(letters && pinned) {
                self.leave("text modifiers that turn or size words, lines, or about a point of their own (Rive turns each letter about its own middle)");
            }
            if !alike {
                self.leave("text modifiers that turn or size letters of runs of other fonts or sizes (about the first's baseline)");
            }
        }
        // Rive's fades the range toward its opacity where it says so (`invertOpacity`), as
        // Zuri's does; otherwise it shows the range alone, faded.
        if faded {
            if flags & 64 != 0 {
                put(&mut m, "opacity", num(g.f("opacity", 1.0)), 1.0);
            } else {
                self.leave("text modifiers that fade all but their range (Rive's shows the range alone)");
            }
        }
        Some((self.ranged.get(&range).copied(), J::Object(m)))
    }

    /// The range `range` of a text modifier group, into `m`: its ends, offset, falloff, strength
    /// and curve (a Modifier's own, or a Range's).
    fn range_of(&mut self, range: usize, m: &mut Map<String, J>) {
        let objects = self.objects;
        let r = &objects[range];
        if r.u("typeValue", 0) == 1 {
            m.insert("byIndex".into(), json!(true));
        }
        // Rive's falloff is where it is in the text, as the range's ends are; Zuri's how far
        // into the range.
        let (from, to) = (r.f("modifyFrom", 0.0), r.f("modifyTo", 1.0));
        let into = |at: f64, rest: f64| if to > from { (at - from) / (to - from) } else { rest };
        // (Where the range's ends are keyed, Rive's falloff stays where it is in the text,
        // and Zuri's goes with the range.)
        let falls = (r.f("falloffFrom", 0.0), r.f("falloffTo", 1.0)) != (from, to);
        if falls && (self.moving.contains(&(range, 327)) || self.moving.contains(&(range, 336))) {
            self.leave("text modifier ranges whose ends are keyed and whose falloff is where it is in the text (it goes with the range)");
        }
        put(m, "start", num(from), 0.0);
        // (Rive's range holds a unit whose middle is at its end, and Zuri's does not: its end
        // is a hair further on.)
        put(m, "end", json!(to + NUDGE), 1.0 + NUDGE);
        put(m, "shift", num(r.f("offset", 0.0)), 0.0);
        put(m, "falloffFrom", num(into(r.f("falloffFrom", 0.0), 0.0)), 0.0);
        put(m, "falloffTo", num(into(r.f("falloffTo", 1.0), 1.0)), 1.0);
        put(m, "strength", num(r.f("strength", 1.0)), 1.0);
        if let Some(curve) = self.inside[range].iter().map(|curve| &objects[*curve]).find(|curve| curve.name() == "CubicInterpolatorComponent") {
            m.insert("interp".into(), json!("cubic"));
            for (to, v) in ["easeX1", "easeY1", "easeX2", "easeY2"].into_iter().zip(handles(curve)) {
                m.insert(to.into(), num(v));
            }
        }
    }

    /// The text modifier ranges of the group `group`, in order.
    fn ranges(&self, group: usize) -> impl Iterator<Item = usize> + '_ {
        self.inside[group].iter().copied().filter(|range| self.objects[*range].name() == "TextModifierRange")
    }

    /// Whether the object `at` comes into the document as a thing of its own: it is of a
    /// kind that is drawn, in what is drawn, all the way up to its artboard (nothing that
    /// this importer passes over, nor what a Solo does not show).
    fn made_at(&self, at: usize) -> bool {
        let drawn = |at: &usize| matches!(self.objects[*at].name(), "Node" | "Shape" | "Image" | "Text" | "NestedArtboard" | "Bone" | "RootBone" | "Solo");
        let up: Vec<usize> = std::iter::successors(Some(at), |at| self.up[*at]).take(2 * DEEPEST + 1).collect();
        let (last, below) = up.split_last().unwrap_or((&at, &[]));
        self.objects[*last].name() == "Artboard" && below.iter().all(drawn) && drawn(&at)
    }

    /// Whether the object `at` is in `root`, itself or through what holds it.
    fn reaches(&self, at: usize, root: usize) -> bool {
        std::iter::successors(Some(at), |at| self.up[*at]).take(2 * DEEPEST + 1).last() == Some(root)
    }

    /// The name that a Track finds the object `to` by.
    fn target(&self, to: usize) -> Option<&String> {
        if self.wrapped.contains(&to) { &self.aside } else { &self.names }.get(&to)
    }

    /// What the drawable `i` is in the document. `own` is what it draws itself (a Shape
    /// or an Image, by its type). What it holds that is drawn is under it in Rive (it
    /// is before it in the file), and Zuri would draw that over it: so where it holds
    /// any, or is `apart` from its own place, it is a group of those, then of itself.
    /// `seen`: whether it is one of the drawables whose order is looked at.
    fn hold(&mut self, i: usize, own: Option<(&str, Map<String, J>)>, apart: bool, seen: bool) -> J {
        let mut below = self.drawn(i);
        if seen {
            self.stack.push(i);
        }
        // (Its Constraints are its own, in a group or not.)
        let alone = own.as_ref().filter(|_| below.iter().all(|o| o["type"] == "Constraint" || o["type"] == "Focus") && !apart).map(|own| own.0);
        let mut placed = self.placed(alone.unwrap_or("Node"), i, true);
        match own {
            Some((ty, o)) if alone.is_some() => {
                if ty == "Shape" {
                    self.whole.extend(self.names.get(&i).cloned());
                }
                placed.extend(o);
                if !below.is_empty() {
                    placed.entry("children").or_insert_with(|| json!([])).as_array_mut().into_iter().for_each(|children| children.append(&mut below));
                }
            }
            own => {
                if let Some((ty, mut o)) = own {
                    o.insert("type".into(), json!(ty));
                    // (A host finds a nested artboard by its name: the group has another.)
                    if let (true, Some(aside)) = (ty == "NestedArtboard", self.aside.get(&i)) {
                        o.extend(placed.insert("name".into(), json!(aside)).map(|name| ("name".to_string(), name)));
                        self.wrapped.insert(i);
                    }
                    // (What a constraint puts something at a point of the box of, or along
                    // the outline of, is the Text or the Shape itself, inside its group.)
                    if let Some(boxed) = self.boxes.get(&i) {
                        o.insert("name".into(), json!(boxed));
                        self.boxed.insert(i);
                    }
                    below.push(J::Object(o));
                }
                placed.insert("children".into(), J::Array(below));
            }
        }
        let clips = self.clips(i);
        if !clips.is_empty() {
            placed.entry("children").or_insert_with(|| json!([])).as_array_mut().into_iter().for_each(|children| children.extend(clips.clone()));
        }
        J::Object(placed)
    }

    /// What `i` and all it holds are clipped to: a Clip for each ClippingShape it has
    /// that is on, to the Shape that one names.
    fn clips(&mut self, i: usize) -> Vec<J> {
        let mut clips = Vec::new();
        for clip in self.inside[i].clone() {
            let source = match self.sources.get(&clip).copied() {
                Some(Ok(shape)) => self.names.get(&shape).cloned().unwrap_or_default(),
                Some(Err(why)) => {
                    self.leave(why);
                    continue;
                }
                // (No ClippingShape, or one that is off.)
                None => continue,
            };
            let mut o = Map::from_iter([("type".to_string(), json!("Clip")), ("source".to_string(), json!(source))]);
            // (Keyed on and off: by its name; off at rest, `clip` says so.)
            self.call(&mut o, clip, false);
            if self.objects[clip].u("isVisible", 1) == 0 {
                o.insert("clip".into(), json!(false));
            }
            // (Its rule, as a fill's: see `paint`.)
            Self::name_of(&mut o, "fillRule", self.objects[clip].u("fillRule", 0), &["nonzero", "evenodd", "clockwise"]);
            clips.push(J::Object(o));
        }
        clips
    }

    /// The object `i`, which `under` holds, if it is drawn or holds what is.
    fn drawable(&mut self, i: usize, under: usize) -> Option<J> {
        let from = &self.objects[i];
        match from.name() {
            // (Of what a Solo holds, only the one it shows is in `inside`, but where its shown
            // group is keyed: then all of it, and Zuri's `solo` says which.)
            kind @ ("Node" | "RootBone" | "Bone" | "Solo") => {
                let bone = kind.ends_with("Bone");
                let mut o = self.placed(if bone { "Bone" } else { "Node" }, i, true);
                if bone {
                    put(&mut o, "length", num(from.f("length", 0.0)), 0.0);
                }
                let mut inside = self.drawn(i);
                if self.switched.contains(&i) {
                    o.insert("solo".into(), json!(self.shown(i, from.u("activeComponentId", 0))));
                }
                inside.extend(self.clips(i));
                o.insert("children".into(), J::Array(inside));
                // (A bone in a bone begins at that one's far end, in Zuri as in Rive. A
                // RootBone in a bone says where it is from that one's near end: it is put
                // in a group, which is not moved along.)
                let apart = kind == "RootBone" && self.objects[under].name().ends_with("Bone");
                Some(if apart { json!({ "type": "Node", "children": [o] }) } else { J::Object(o) })
            }
            "Shape" => {
                // What the Shape itself draws: one that is hidden draws nothing. It is there
                // all the same, its outline with no paint: as in Rive, what is clipped to it
                // is, and it takes the pointer.
                let (mut o, hidden) = (Map::new(), from.u("drawableFlags", 0) & 1 != 0);
                match from.u("blendModeValue", 3) {
                    3 => {}
                    mode => match mode.checked_sub(14).and_then(|n| BLENDS.split(' ').nth(n as usize)) {
                        Some(name) => drop(o.insert("blendMode".into(), json!(name))),
                        None => self.leave("a blend mode Zuri has no name for (additive)"),
                    },
                }
                let inside = self.inside[i].clone();
                // (And the paths of the groups it holds, in the file's order: Rive's are the Shape's too.)
                let mut children = Vec::new();
                for child in &inside {
                    match self.objects[*child].name() {
                        "Node" => children.extend(self.grouped(*child, Mat::IDENTITY)),
                        _ => children.extend(self.geometry(*child)),
                    }
                }
                children.extend(inside.iter().filter(|_| !hidden).filter_map(|child| self.paint(*child, (0.0, 0.0))));
                o.insert("children".into(), J::Array(children));
                Some(self.hold(i, Some(("Shape", o)), false, !hidden))
            }
            "Image" => {
                // An Image that is hidden, or whose picture is not in the file, draws
                // nothing: it is a group of what it holds.
                let hidden = from.u("drawableFlags", 0) & 1 != 0;
                let asset = place_of(from, "assetId", &self.assets);
                let Some((asset, name)) = asset.filter(|_| !hidden).and_then(|asset| Some((asset, self.stored(asset, "ImageAsset", "image")?))) else {
                    if !hidden {
                        self.leave("images whose picture is not in the file");
                    }
                    return Some(self.hold(i, None, false, false));
                };
                let mut o = Map::from_iter([("asset".to_string(), json!(name))]);
                // ponytail: Zuri's Image has no blend mode: `blendMode` on Image in the schema.
                if from.u("blendModeValue", 3) != 3 {
                    self.leave("the blend mode of an image");
                }
                // Rive puts a point of the picture (`originX`, `originY`: its middle unless
                // said) where the Image is, and Zuri its middle: the picture is that far
                // off, in a group that is where the Image is.
                let origin = (from.f("originX", 0.5), from.f("originY", 0.5));
                // ponytail: by the size the file says its picture has, which is what Rive's
                // editor writes: the picture's own header would say it for every file.
                let size = (self.objects[asset].f("width", 0.0), self.objects[asset].f("height", 0.0));
                let off = ((0.5 - origin.0) * size.0, (0.5 - origin.1) * size.1);
                if (origin.0 != 0.5 && size.0 == 0.0) || (origin.1 != 0.5 && size.1 == 0.0) {
                    self.leave("an image whose size the file does not say (it is put by its middle)");
                }
                put(&mut o, "x", num(off.0), 0.0);
                put(&mut o, "y", num(off.1), 0.0);
                Some(self.hold(i, Some(("Image", o)), off != (0.0, 0.0), true))
            }
            // (A Text that is hidden, or has none in the document, is a group of what it holds.)
            "Text" => {
                let text = if from.u("drawableFlags", 0) & 1 == 0 { self.text(i) } else { None };
                // ponytail: Zuri's Text has no blend mode: `blendMode` on Text in the schema.
                if text.is_some() && from.u("blendModeValue", 3) != 3 {
                    self.leave("the blend mode of a text");
                }
                let (apart, seen) = (text.as_ref().is_some_and(|text| text.1 != (0.0, 0.0)), text.is_some());
                let own = text.map(|(mut o, off)| {
                    put(&mut o, "x", num(off.0), 0.0);
                    put(&mut o, "y", num(off.1), 0.0);
                    ("Text", o)
                });
                let held = self.hold(i, own, apart, seen);
                // (Set in a group, it is the group that has its name: see the keys of its size.)
                if held["type"] != "Text" {
                    self.grouped_texts.insert(i);
                }
                Some(held)
            }
            // (A text's styles and runs are said by it.)
            "TextStylePaint" | "TextValueRun" | "TextModifierGroup" => None,
            // A TextInput: Zuri's, its parts its children (`text_input`); a hidden one, or one
            // whose font is not in the file, is a group of what it holds.
            "TextInput" => {
                let own = if from.u("drawableFlags", 0) & 1 == 0 { self.text_input(i) } else { None };
                let seen = own.is_some();
                if seen && from.u("blendModeValue", 3) != 3 {
                    self.leave("the blend mode of a text input");
                }
                Some(self.hold(i, own.map(|o| ("TextInput", o)), false, seen))
            }
            // (A TextInput's parts are said by it.)
            "TextStyle" | "TextInputText" | "TextInputCursor" | "TextInputSelection" | "TextInputSelectedText" if self.objects[under].name() == "TextInput" => {
                None
            }
            // (One that is not in the document, which is said where that is found, or
            // that is hidden, is a group of what it holds.)
            "NestedArtboard" => {
                let mut nest = self.nests.get(&i).cloned();
                // (What it plays past the first: its Plays.)
                for (play, name, pace) in self.also.get(&i).cloned().unwrap_or_default() {
                    let mut o = Map::from_iter([("type".to_string(), json!("Play")), ("play".to_string(), json!(name))]);
                    o.extend(self.names.get(&play).map(|name| ("name".to_string(), json!(name))));
                    put(&mut o, "speed", num(pace), 1.0);
                    if let Some(children) = nest.as_mut().and_then(|nest| nest.0.entry("children").or_insert_with(|| json!([])).as_array_mut()) {
                        children.push(J::Object(o));
                        self.made.insert(play);
                    }
                }
                // ponytail: Zuri's NestedArtboard has no blend mode: `blendMode` on it in the schema.
                if nest.is_some() && from.u("blendModeValue", 3) != 3 {
                    self.leave("the blend mode of a nested artboard");
                }
                let (apart, seen) = (nest.as_ref().is_some_and(|nest| nest.1), nest.is_some());
                let board = nest.as_ref().and_then(|nest| nest.0.get("artboard")).and_then(J::as_str);
                if self.boarded.iter().any(|of| Some(of.0.as_str()) == board && of.2) {
                    self.leave("nested artboards that hug what they hold (Zuri's are as big as their artboard)");
                }
                Some(self.hold(i, nest.map(|nest| ("NestedArtboard", nest.0)), apart, seen))
            }
            // (What a nested artboard plays is said by it.)
            "NestedStateMachine" | "NestedSimpleAnimation" => None,
            // What a Shape is made of is taken by it, where the Shape holds it itself.
            name if is_path(name) => {
                // (One in groups that a Shape holds is that Shape's: `grouped`.)
                if self.chain(i).is_none() && self.objects[under].name() != "Shape" {
                    self.leave("paths in a group inside a Shape");
                }
                None
            }
            // (An artboard's events are with its animations, whatever group they are in.)
            // (What a group is clipped to is with the group.)
            "Fill" | "Stroke" | "Event" | "OpenUrlEvent" | "AudioEvent" | "ClippingShape" | "Joystick" => None,
            // A component list: copies of the artboard of its items' view model, as many as
            // they are, each starting with its item's values (the Starts are made once that
            // artboard's Properties have names).
            "ArtboardComponentList" => {
                let Some(items) = self.lists.get(&i).cloned() else {
                    self.pass(i);
                    return None;
                };
                let board = match items.first() {
                    None => return None,
                    Some(&(model, _)) if items.iter().all(|item| item.0 == model) => self.boarded.iter().position(|board| board.1 == Some(model)),
                    _ => None,
                };
                let Some(board) = board else {
                    self.leave("component lists of items of several view models, or of one no artboard is of");
                    return None;
                };
                if self.boarded[board].2 {
                    self.leave("nested artboards that hug what they hold (Zuri's are as big as their artboard)");
                }
                let mut o = self.placed("NestedArtboard", i, true);
                o.extend([("artboard".to_string(), json!(self.boarded[board].0)), ("count".to_string(), json!(items.len()))]);
                self.listed.push((self.making.0, i, board, items));
                Some(J::Object(o))
            }
            // (A layout's style is said by the layout; one of an artboard that holds no
            // layouts lays out nothing.)
            "LayoutComponentStyle" => None,
            // A layout that a layout does not hold (Rive lays it out through the groups it
            // is in, as if they were not there: here it is where it is).
            "LayoutComponent" => {
                self.leave("layouts in a group (Rive lays them out as if the group were not there)");
                let mut o = self.layout(i)?.0;
                // (Zuri places so only what is directly inside a Layout.)
                o.as_object_mut()?.remove("absolute");
                Some(o)
            }
            ty if CONSTRAINTS.contains(&ty) && self.objects[under].name() == "Artboard" => {
                self.leave("constraints of an artboard (it stays where it is)");
                None
            }
            ty if CONSTRAINTS.contains(&ty) => self.constraint(i),
            // (Its layout's: `scrolling`.)
            "ScrollConstraint" | "ScrollBarConstraint" if self.objects[under].name() == "LayoutComponent" => None,
            // (The artboard is the content of none: Rive's scrolls it not.)
            "ScrollConstraint" if self.objects[under].name() == "Artboard" => {
                self.leave("scroll constraints of an artboard (it does not scroll)");
                None
            }
            // (Its parent can have the keyboard's focus: Zuri's Focus, which says the same.)
            // (The artboard's says where its keys are heard: Zuri's artboard has no Focus.)
            "FocusData" if self.objects[under].name() == "Artboard" => None,
            // (Draw rules are what holds them's: `ruled`. Zuri's artboard has no `drawAt`.)
            "DrawRules" if self.objects[under].name() == "Artboard" => {
                self.leave("draw rules of an artboard (what it holds is drawn in its place)");
                None
            }
            "DrawRules" => None,
            "FocusData" if matches!(self.objects[under].name(), "NestedArtboard" | "ArtboardComponentList") => {
                self.leave("the focus of a nested artboard (what is in it has its own)");
                None
            }
            "FocusData" => {
                let mut o = Map::from_iter([("type".to_string(), json!("Focus"))]);
                for (key, _) in [("canFocus", "canFocus"), ("traverse", "canTraverse")].into_iter().filter(|said| from.u(said.1, 1) == 0) {
                    o.insert(key.into(), json!(false));
                }
                if let Some(edge) = ["loop", "stop"].get((from.u("edgeBehaviorValue", 0) as usize).wrapping_sub(1)) {
                    o.insert("edge".into(), json!(edge));
                }
                Some(J::Object(o))
            }
            // (Type 9 was the PathComposer of older files: every Shape has one, and it draws nothing.)
            "" if from.ty == 9 => None,
            // (A custom property that is a Property of the view model is that, not passed over.)
            _ if self.fed.contains_key(&i) => None,
            // (A group of custom properties draws nothing: each is looked at as one in a group is.)
            // (And what else it holds, which is no custom property: passed over, and said.)
            "CustomPropertyGroup" => {
                for of in self.inside[i].clone() {
                    match self.objects[of].name().starts_with("CustomProperty") {
                        true => drop(self.drawable(of, i)),
                        false => self.pass(of),
                    }
                }
                None
            }
            _ => {
                self.pass(i);
                None
            }
        }
    }

    /// Rive's ScrollConstraint `at` on the layout `o` (a `row`, else a column), which is its
    /// content, scrolled within the layout around it, the viewport: Zuri's Layout that
    /// scrolls, filling the viewport's box the way it scrolls (`fill`; across, its own size),
    /// its items its own (Rive's snaps to them,
    /// as Zuri's to its children). With Rive's elastic physics: `elastic`, and `momentum` as
    /// far as Rive's goes (its speed at 60 events a second, slowed by its friction), and `snap`;
    /// with its clamped physics, or none, neither (it stops where it is let go, and snaps not).
    fn scrolling(&mut self, at: usize, row: bool, o: &mut Map<String, J>, fill: &mut [Option<f64>; 2]) {
        let from = &self.objects[at];
        o.insert("scroll".into(), json!(true));
        // (Zuri's goes along its flow, down where a row wraps; Rive's 0 across, 1 down, 2 both.)
        let down = row == o.get("wrap").is_some_and(|wrap| wrap == true);
        fill[usize::from(down)] = Some(1.0);
        o.remove(if down { "height" } else { "width" });
        match from.u("directionValue", 1) {
            2 => self.leave("scroll constraints both ways (Zuri's goes along its content's flow)"),
            way if (way == 1) != down => self.leave("scroll constraints across their content's flow (Zuri's goes along it)"),
            _ => {}
        }
        // (Rive's offset is how far the content has moved: back, negative.)
        put(o, "scrolled", num(-from.f(if down { "scrollOffsetY" } else { "scrollOffsetX" }, 0.0)), 0.0);
        // (`physicsId` counts the file's scroll physics.)
        let physics = self.objects.iter().filter(|p| p.name().ends_with("ScrollPhysics")).nth(from.u("physicsId", u64::MAX) as usize);
        if let Some(elastic) = physics.filter(|p| p.name() == "ElasticScrollPhysics") {
            // (Zuri's keeps to 0 to 1: at 0 it stops at its ends, past 1 it goes with the pointer.)
            let factor = elastic.f("elasticFactor", 0.66);
            if !(factor > 0.0 && factor <= 1.0) {
                self.leave("elastic scroll physics that give past 0 to 1 at their ends (Zuri's keeps to it)");
            }
            o.insert("elastic".into(), num(factor.clamp(0.0, 1.0)));
            // (Rive's speed: the pointer's, twice over the event's time, by 0.16 * 0.16 * 0.1 and
            // its multiplier; slowed by its friction a second, it goes that speed over the friction.
            // With none it never slows: said.)
            let (speed, friction) = (elastic.f("speedMultiplier", 1.0), elastic.f("friction", 8.0));
            match 2.0 * 60.0 * 0.16 * 0.16 * 0.1 * speed / friction {
                momentum if (momentum as f32).is_finite() && friction > 0.0 => put(o, "momentum", num(momentum), 0.0),
                _ => self.leave("scroll physics with no friction, or less (it stops where it is let go)"),
            }
            if from.u("snap", 0) != 0 {
                o.insert("snap".into(), json!(true));
            }
        }
        put(o, "dragRate", num(from.f("dragMultiplier", 1.0)), 1.0);
        // (Round, a carousel: not where it wraps, which Zuri's does not take round.)
        if from.u("infinite", 0) != 0 {
            if o.get("wrap").is_some_and(|wrap| wrap == true) {
                self.leave("scroll constraints that go round a grid (it stops at its ends)");
            } else {
                o.insert("loops".into(), json!(true));
            }
        }
        // (Rive's `scrollFlags`' first bit: the wheel's.)
        for (key, on) in [("interactive", from.u("interactive", 1)), ("wheel", from.u("scrollFlags", 1) & 1)] {
            if on == 0 {
                o.insert(key.into(), json!(false));
            }
        }
    }

    /// The style of the layout `i` (an artboard is one too): the LayoutComponentStyle its
    /// `styleId` names, or else one it holds.
    fn style(&self, i: usize) -> Option<&'a Obj> {
        let objects = self.objects;
        let named = place_of(&objects[i], "styleId", &self.places).map(|at| &objects[at]);
        named
            .filter(|o| o.name() == "LayoutComponentStyle")
            .or_else(|| self.inside[i].iter().map(|at| &objects[*at]).find(|o| o.name() == "LayoutComponentStyle"))
    }

    /// A length of a layout's `style` in points (units 1); none (units 0) is 0, and one that
    /// is a share of the room (percent, 2), which Zuri has not, is said.
    fn points(&mut self, style: &Obj, what: &str) -> f64 {
        match style.u(&format!("{what}UnitsValue"), 0) {
            1 => style.f(what, 0.0),
            2 => {
                self.leave("lengths of layouts that are shares of the room (percent)");
                0.0
            }
            // (Yoga's none (0) or auto (3).)
            _ => 0.0,
        }
    }

    /// What a layout's `style` says of how it lays out what it holds, as a Layout's `o`;
    /// whether that is along a row. (With no style, Yoga's own: a column.)
    fn container(&mut self, style: Option<&Obj>, o: &mut Map<String, J>) -> bool {
        let Some(style) = style else {
            o.insert("flow".into(), json!("column"));
            return false;
        };
        // (Rive's directions are Yoga's: a column 0, a row 2, each reversed one more.)
        let direction = style.u("flexDirectionValue", 2);
        if direction % 2 == 1 {
            self.leave("layouts in reverse (a row from its right, a column from its bottom)");
        }
        let row = direction >= 2;
        if !row {
            o.insert("flow".into(), json!("column"));
        }
        let wrap = style.u("flexWrapValue", 0);
        if wrap == 2 {
            self.leave("layouts that wrap in reverse");
        }
        if wrap != 0 {
            o.insert("wrap".into(), json!(true));
        }
        // Where the children go: one of nine points of the box (top left first, by rows)
        // or spread out along the flow (9 and on: across at the start, the middle, the
        // end). Across the box is along a row, down it along a column.
        let (ends, at) = (["start", "center", "end"], style.u("layoutAlignmentType", 0).min(11) as usize);
        let (along, across) = match at {
            9.. => ("spaceBetween", ends[at - 9]),
            _ if row => (ends[at % 3], ends[at / 3]),
            _ => (ends[at / 3], ends[at % 3]),
        };
        if along != "start" {
            o.insert("justify".into(), json!(along));
        }
        if across != "start" {
            o.insert("alignItems".into(), json!(across));
            // (Rive's lines go across as its children do: Yoga's alignContent is its alignItems.)
            if wrap != 0 {
                o.insert("alignContent".into(), json!(across));
            }
        }
        // (Its gap along the flow is Zuri's; the other is between the lines it wraps into.)
        let (gap, other) = if row { ("gapHorizontal", "gapVertical") } else { ("gapVertical", "gapHorizontal") };
        let (gap, other) = (self.points(style, gap), self.points(style, other));
        put(o, "gap", num(gap), 0.0);
        if wrap != 0 && other != gap {
            self.leave("layouts that wrap with another gap between their lines than along them");
        }
        for side in ["Left", "Top", "Right", "Bottom"] {
            let padding = self.points(style, &format!("padding{side}"));
            put(o, &format!("padding{side}"), num(padding), 0.0);
            if self.points(style, &format!("border{side}")) != 0.0 {
                self.leave("borders of layouts (room inside their edges)");
            }
        }
        if style.u("layoutTypeValue", 0) != 0 {
            self.leave("layouts that are grids or stacks");
        }
        if style.u("directionValue", 0) == 2 {
            self.leave("layouts from right to left");
        }
        row
    }

    /// The LayoutComponent `i` as a Layout, and of each of its sides (across, down) the
    /// share of the room it takes where it fills it: along its parent's flow that is its
    /// `grow`, and across it the parent's stretch. None where it is not shown.
    fn layout(&mut self, i: usize) -> Option<(J, [Option<f64>; 2])> {
        let (from, style) = (&self.objects[i], self.style(i));
        if style.is_some_and(|style| style.u("displayValue", 0) == 1) {
            return None;
        }
        let mut o = self.placed("Layout", i, true);
        if !self.composes {
            ["x", "y", "rotation", "scaleX", "scaleY"].iter().for_each(|key| drop(o.remove(*key)));
        }
        // (Rive turns and scales it about its corner, or the point its origin says.)
        if ["rotation", "scaleX", "scaleY"].iter().any(|key| o.contains_key(*key)) {
            self.leave("layouts that are turned or scaled");
        }
        let mut fill = [None, None];
        for (n, side, scale, units, share) in [
            (0, "width", "layoutWidthScaleType", "widthUnitsValue", "fractionalWidth"),
            (1, "height", "layoutHeightScaleType", "heightUnitsValue", "fractionalHeight"),
        ] {
            // (Fixed (0), filling the room (1), or as large as what it holds (2): Zuri's 0.)
            match style.map_or(0, |style| style.u(scale, 0)) {
                1 => fill[n] = Some(from.f(share, 1.0)),
                2 => {}
                _ if style.is_some_and(|style| style.u(units, 1) == 2) => self.leave("lengths of layouts that are shares of the room (percent)"),
                // (A length in no unit (0) or auto (3) Yoga leaves to what it holds.)
                _ if style.is_some_and(|style| matches!(style.u(units, 1), 0 | 3)) => {}
                _ => put(&mut o, side, num(from.f(side, 0.0)), 0.0),
            }
        }
        if let Some(style) = style {
            for side in ["minWidth", "maxWidth", "minHeight", "maxHeight", "marginLeft", "marginTop", "marginRight", "marginBottom"] {
                // (Yoga's auto margin (3) takes the room to spare: Zuri's none.)
                if side.starts_with("margin") && style.u(&format!("{side}UnitsValue"), 0) == 3 {
                    self.leave("auto margins of layouts (they are none)");
                }
                let length = self.points(style, side);
                put(&mut o, side, num(length), 0.0);
            }
            // Absolute (2): each way, from its parent's left (top) where it says one, else
            // against its right (bottom) where it says that, else where its parent places
            // what it lays out (as Yoga).
            if style.u("positionTypeValue", 1) == 2 {
                o.insert("absolute".into(), json!(true));
                let (x, y) = if self.composes { (from.f("x", 0.0), from.f("y", 0.0)) } else { (0.0, 0.0) };
                for (start, end, place, at, own, scale) in
                    [("Left", "Right", "placeX", "x", x, "layoutWidthScaleType"), ("Top", "Bottom", "placeY", "y", y, "layoutHeightScaleType")]
                {
                    // (In points or a share; none (0) and auto (3) are not said.)
                    let said = |side: &str| matches!(style.u(&format!("position{side}UnitsValue"), 0), 1 | 2);
                    // (Yoga stretches one of no size of its own between both: Zuri's keeps its size.)
                    if said(start) && said(end) && style.u(scale, 0) != 0 {
                        self.leave("layouts placed absolutely by both sides that have no size of their own (they keep theirs)");
                    }
                    let (by, how) = if said(start) {
                        (self.points(style, &format!("position{start}")), None)
                    } else if said(end) {
                        (-self.points(style, &format!("position{end}")), Some("end"))
                    } else {
                        (0.0, Some("flow"))
                    };
                    o.insert(at.into(), num(own + by));
                    if let Some(how) = how {
                        o.insert(place.into(), json!(how));
                    }
                }
            }
            let corners = ["cornerRadiusTL", "cornerRadiusTR", "cornerRadiusBR", "cornerRadiusBL"].map(|corner| style.f(corner, 0.0));
            if style.u("linkCornerRadius", 1) == 0 && corners.iter().any(|corner| *corner != corners[0]) {
                self.leave("layouts with corners of different radii (they are as the top left)");
            }
            put(&mut o, "radius", num(corners[0]), 0.0);
            if style.f("aspectRatio", 0.0) > 0.0 {
                self.leave("layouts that keep a ratio of their sides");
            }
            if style.u("animationStyleType", 0) != 0 && style.u("interpolationType", 0) != 0 && style.f("interpolationTime", 0.0) > 0.0 {
                self.leave("layouts that go to where they are laid out over time (they are there at once)");
            }
        }
        let row = self.container(style, &mut o);
        // (A scroll bar's thumb: Rive's ScrollBarConstraint names the ScrollConstraint, whose
        // parent, the content, is Zuri's Layout that scrolls. Its track is the layout around it.)
        if let Some(bar) = self.inside[i].iter().copied().find(|at| self.objects[*at].name() == "ScrollBarConstraint") {
            let bar = (self.bars.get(&bar).copied(), &self.objects[bar]);
            match bar.0 {
                Some(content) if self.up[i].is_some_and(|up| matches!(self.objects[up].name(), "LayoutComponent" | "Artboard")) => {
                    o.insert("scrollBar".into(), json!({ "place": content }));
                    if bar.1.u("autoSize", 1) == 0 {
                        o.insert("ownLength".into(), json!(true));
                    }
                }
                _ => self.leave("scroll bars of no scroll constraint, or with no track"),
            }
        }
        if let Some(scroll) = self.inside[i].iter().copied().find(|at| self.objects[*at].name() == "ScrollConstraint") {
            if self.up[i].is_some_and(|up| matches!(self.objects[up].name(), "LayoutComponent" | "Artboard")) {
                self.scrolling(scroll, row, &mut o, &mut fill);
            } else {
                self.leave("scroll constraints of a layout that no layout holds");
            }
        }
        // Its fills and strokes paint its box; what it holds is laid out in it; and where
        // it clips, it is clipped to its box.
        let mut children: Vec<J> = self.inside[i].clone().into_iter().filter_map(|child| self.paint(child, (0.0, 0.0))).collect();
        children.extend(self.flowed(i, row, &mut o));
        children.extend(self.clips(i));
        if let Some(name) = o.get("name").filter(|_| from.u("clip", 0) != 0).cloned() {
            // (Its box is a whole outline to clip to, as a Shape's is.)
            self.whole.extend(name.as_str().map(String::from));
            children.push(json!({ "type": "Clip", "source": name }));
        }
        o.insert("children".into(), J::Array(children));
        Some((J::Object(o), fill))
    }

    /// What the layout `i` (an artboard is one too) holds, as a Layout's children: the
    /// layouts laid out along a `row` or a column, each taking the room it fills (where
    /// all fill across, the Layout `o` stretches them); and the rest where it is
    /// (`absolute`), which Rive does not lay out.
    fn flowed(&mut self, i: usize, row: bool, o: &mut Map<String, J>) -> Vec<J> {
        let (mut made, mut constraints, mut across) = (Vec::new(), Vec::new(), (0, 0));
        for at in self.inside[i].clone().into_iter().rev() {
            let (made_child, fill) = match self.objects[at].name() {
                "LayoutComponent" => self.layout(at).map_or((None, None), |(o, fill)| (Some(o), Some(fill))),
                // (A component list's items are laid out as the layout lays out its children:
                // along its flow, its gap apart.)
                "ArtboardComponentList" => {
                    let mut list = self.drawable(at, i);
                    if let Some(list) = list.as_mut().and_then(J::as_object_mut) {
                        if !row {
                            list.insert("flow".into(), json!("column"));
                        }
                        list.extend(o.get("gap").map(|gap| ("gap".to_string(), gap.clone())));
                    }
                    (list, Some([None, None]))
                }
                _ => (self.drawable(at, i), None),
            };
            let Some(mut child) = made_child else { continue };
            self.ruled(at, &mut child);
            if child["type"] == "Constraint" || child["type"] == "Focus" {
                // (One split by axis: its second after it, as they are put back in order.)
                constraints.extend(child.as_object_mut().and_then(|o| o.remove("then")));
                constraints.push(child);
                continue;
            }
            match fill {
                // (One placed absolutely is out of the flow: it neither grows nor stretches.)
                Some(_) if child.get("absolute").is_some() => {}
                Some([wide, high]) => {
                    let (along, other) = if row { (wide, high) } else { (high, wide) };
                    // (One that fills shrinks by its share too: rive-runtime's `applyBaseStyle` sets
                    // a fill's flexShrink to its fractional size, a fixed or hugging one's to 0.)
                    if let Some(share) = along {
                        (child["grow"], child["shrink"]) = (num(share), num(share));
                    }
                    across = (across.0 + 1, across.1 + usize::from(other.is_some()));
                }
                None => {
                    child["absolute"] = json!(true);
                    // (Rive fits a picture in a layout to its box, and sets a text's box by it, where
                    // it holds a LayoutParticipant, `layout_participant.hpp`: without one it stands
                    // where it is, as here.)
                    let takes_part = self.inside[at].iter().any(|of| self.objects[*of].name() == "LayoutParticipant");
                    match self.objects[at].name() {
                        "Image" if takes_part => self.leave("pictures in a layout (Rive fits them to its box: they are their own size)"),
                        "Text" if takes_part => self.leave("texts in a layout (Rive sets their box by it: they keep their own)"),
                        _ => {}
                    }
                }
            }
            made.push(child);
        }
        // (What is not laid out is drawn as Rive draws it, the first on top. What is laid out
        // goes in the order of the file, the first at the start, which also draws it under
        // the others: Rive draws it over them.)
        // ponytail: laid-out children that overlap (a negative gap, a place of their own)
        // stack the other way; a Layout that flows in one order and draws in another would
        // be it.
        let slots: Vec<usize> = made.iter().enumerate().filter(|(_, child)| child.get("absolute").is_none()).map(|(at, _)| at).collect();
        let laid: Vec<J> = slots.iter().rev().map(|at| made[*at].take()).collect();
        for (at, child) in slots.into_iter().zip(laid) {
            made[at] = child;
        }
        match across {
            (all, filling) if filling > 0 && filling == all => {
                // (What is placed absolutely where the flow puts it, across, would take the
                // stretch for the start.)
                let cross = if row { "placeY" } else { "placeX" };
                if o.get("alignItems").is_some_and(|align| align != "start") && made.iter().any(|child| child[cross] == "flow") {
                    self.leave("layouts placed absolutely where their parent puts them across, beside ones that fill it (at its start)");
                }
                o.insert("alignItems".into(), json!("stretch"));
            }
            (_, filling) if filling > 0 => self.leave("layouts that fill the room across beside others that do not"),
            _ => {}
        }
        made.extend(constraints.into_iter().rev());
        made
    }

    /// A Rectangle, Ellipse, Polygon, Star or Path of a Rive path.
    fn geometry(&mut self, i: usize) -> Option<J> {
        let from = &self.objects[i];
        let ty = match from.name() {
            "Rectangle" if self.rounded(i).is_some() => "Path",
            ty @ ("Rectangle" | "Ellipse" | "Polygon" | "Star") => ty,
            "Triangle" | "PointsPath" => "Path",
            _ => return None,
        };
        // (A path that is hidden is not part of its Shape.)
        if from.u("pathFlags", 0) & 1 != 0 {
            return None;
        }
        // (Rive draws one that is a hole backwards for a clockwise fill: Zuri's own shapes go
        // one way only. A path of points drawn backwards is so for its stroke too in Zuri:
        // Rive's stroke goes the way it was drawn.)
        if from.name() != "PointsPath" && from.u("isHole", 0) != 0 && self.clockwise(i) {
            self.leave("holes that are no path of points in a clockwise fill (they fill)");
        }
        let marked = |paint: &usize| {
            let (of, trimmed) = (&self.objects[*paint], |kinds: &[&str]| self.inside[*paint].iter().any(|of| kinds.contains(&self.objects[*of].name())));
            (of.name() == "Stroke" && trimmed(&["TrimPath", "DashPath"])) || (of.name() == "Fill" && of.u("fillRule", 0) != 2 && trimmed(&["TrimPath"]))
        };
        // (Asked first: the rest looks at all the Shape has, for each of its paths.)
        let backwards = self.backwards(i);
        if backwards && self.shape_of(i).is_some_and(|shape| self.inside[shape].iter().any(marked)) {
            self.leave("paths a clockwise fill draws backwards, beside a trimmed or dashed stroke or another trimmed fill (it runs from the other end)");
        }
        // (And what a constraint follows along the Shape's outline: Rive's goes as drawn.)
        let followed =
            |shape: usize| self.aims.iter().any(|(constraint, target)| *target == shape && self.objects[*constraint].name() == "FollowPathConstraint");
        if backwards && self.shape_of(i).is_some_and(followed) {
            self.leave("paths a clockwise fill draws backwards, that a constraint follows (it goes the other way)");
        }
        // (Rive's other fills, and clips to the Shape, have it as drawn: Zuri's the one way.
        // That matters to the nonzero rule where the Shape has several paths, and to a clip
        // by the clockwise rule.)
        if backwards {
            let shape = self.shape_of(i).unwrap_or(i);
            // (Its paths, in the groups it holds too.)
            let several = self.shows_in(shape) > 1;
            let nonzero = |paint: &usize| self.objects[*paint].name() == "Fill" && self.objects[*paint].u("fillRule", 0) == 0 && self.showing(*paint);
            // (Of clips to it, or to what holds it.)
            let holding: Vec<usize> = std::iter::successors(Some(shape), |at| self.up[*at]).collect();
            let clips = self
                .sources
                .iter()
                .filter(|(_, source)| source.is_ok_and(|source| holding.contains(&source)))
                .map(|(clip, _)| self.objects[*clip].u("fillRule", 0))
                .collect::<Vec<_>>();
            let shared = clips.contains(&2) || several && (clips.contains(&0) || self.inside[shape].iter().any(nonzero));
            if shared {
                self.leave("paths a clockwise fill draws backwards, in a Shape of several paths that a nonzero fill or a clip has as well, or that a clockwise clip has (they have it backwards too)");
            }
        }
        // What a path holds that is not a point of it, nor the Skin that binds it to bones.
        for child in self.inside[i].clone() {
            let name = self.objects[child].name();
            if !name.ends_with("Vertex") && !(name == "Skin" && self.tendons.contains_key(&i)) {
                self.pass(child);
            }
        }
        let mut o = self.placed(ty, i, false);
        let (w, h) = (from.f("width", 0.0), from.f("height", 0.0));
        // A path with a size is placed by a point of its box (`originX`, `originY`: its
        // middle unless said), and Zuri's by its middle: the middle is that far off, as
        // the path is turned and sized.
        let at = middle(from, &|key, or| from.f(key, or));
        match from.name() {
            "Rectangle" if ty == "Path" => drop(o.insert("d".into(), json!(self.rounded(i).unwrap_or_default()))),
            "PointsPath" => {
                let (mut d, inwards, which) = self.outline(i, &|_, _| None);
                // A Skin for each bone that holds the path, with how much of each point of
                // the path data it holds; and one to the bone that stands still.
                if let Some((held, binds, ..)) = self.tendons.get(&i).cloned() {
                    let shares = |(vertex, part): &(usize, usize)| self.bent.get(vertex).map(|bend| bend[*part]).into_iter().flatten();
                    let used: BTreeSet<usize> = which.iter().flat_map(shares).filter(|share| share.1 > 0.0).map(|share| share.0).collect();
                    // (A point's shares of one bone are one share, and no more than all of it.)
                    let share =
                        |point: &(usize, usize), bone: usize| num(shares(point).filter(|share| share.0 == bone).map(|share| share.1).sum::<f64>().min(1.0));
                    let skin = |bone: &usize| {
                        let name = held.get(*bone).map_or(self.still.as_ref(), |to| self.names.get(to.as_ref()?))?;
                        let weights: Vec<String> = which.iter().map(|point| share(point, *bone).to_string()).collect();
                        let m = binds[*bone];
                        // (Exactly: a turn written to three places is a pixel off far from its bone.)
                        let bind = [m.a, m.b, m.c, m.d, m.tx, m.ty].map(|v| (v + 0.0).to_string()).join(" ");
                        Some(json!({ "type": "Skin", "target": name, "weights": weights.join(" "), "bind": bind }))
                    };
                    match self.shares.checked_sub(used.len() * which.len()) {
                        Some(left) => {
                            o.insert("children".into(), J::Array(used.iter().filter_map(skin).collect()));
                            self.shares = left;
                        }
                        // (Its points are then put where they were bound, now and in its keys.)
                        None => {
                            self.leave("paths bound to bones past what a file may have of shares (they stand as they were bound)");
                            self.baked.insert(i);
                            d = self.outline(i, &|_, _| None).0;
                        }
                    }
                }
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
                o.insert("x".into(), num(at[0]));
                o.insert("y".into(), num(at[1]));
                o.insert("width".into(), num(w));
                o.insert("height".into(), num(h));
                match kind {
                    // (Each corner its own where they are not linked, all written: Zuri's others than
                    // the first are its, where they have none, and would follow its keys.)
                    "Rectangle" => {
                        let corners = ["cornerRadiusTL", "cornerRadiusTR", "cornerRadiusBR", "cornerRadiusBL"].map(|corner| from.f(corner, 0.0));
                        put(&mut o, "radius", num(corners[0]), 0.0);
                        if from.u("linkCornerRadius", 1) == 0 {
                            for (corner, to) in corners[1..].iter().zip(["radiusTR", "radiusBR", "radiusBL"]) {
                                o.insert(to.into(), num(*corner));
                            }
                        }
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

    /// The outline of the Rectangle `i`, where it has round corners and a stroke of its
    /// Shape is trimmed: as Rive makes it, from before its first corner. (Zuri's own
    /// rounded rectangle begins after that corner, and a trim is counted from where an
    /// outline begins.) None for any other object.
    fn rounded(&self, i: usize) -> Option<String> {
        let from = &self.objects[i];
        let radii = ["cornerRadiusTL", "cornerRadiusTR", "cornerRadiusBR", "cornerRadiusBL"]
            .map(|corner| from.f(if from.u("linkCornerRadius", 1) != 0 { "cornerRadiusTL" } else { corner }, 0.0));
        let trims = |paint: &usize| self.inside[*paint].iter().any(|trim| self.objects[*trim].name() == "TrimPath");
        if from.name() != "Rectangle" || radii == [0.0; 4] || !self.inside[self.shape_of(i)?].iter().any(trims) {
            return None;
        }
        let (w, h) = (from.f("width", 0.0), from.f("height", 0.0));
        let (left, top) = (-from.f("originX", 0.5) * w, -from.f("originY", 0.5) * h);
        let corners = [[left, top], [left + w, top], [left + w, top + h], [left, top + h]];
        Some(Self::built(&[0, 1, 2, 3].map(|k| (corners[k], corners[k], corners[k], radii[k])), true).0)
    }

    /// The outline of a Rive path of points, as path data. A cubic vertex has a handle
    /// each way; a straight one may have its corner rounded. And whether a corner of
    /// it is rounded inwards.
    fn outline(&self, i: usize, over: &dyn Fn(usize, &str) -> Option<f64>) -> (String, bool, Vec<(usize, usize)>) {
        let (mut points, mut of): (Vec<Vertex>, Vec<usize>) = (Vec::new(), Vec::new());
        let mut inverted = false;
        // (Under a clockwise fill, Rive draws a path backwards where its editor marked it as
        // drawn the other way (`pathFlags` 2) or as a hole (`isHole`), not both: so the one
        // and not the other fills, as drawn the right way, and a hole cuts. `path_composer.cpp`.)
        let back = self.backwards(i);
        let order: Vec<usize> = if back { self.inside[i].iter().rev().copied().collect() } else { self.inside[i].clone() };
        for child in order {
            let v = &self.objects[child];
            // (A number of the vertex: what `over` makes it, an animation's at a frame, or the file's.)
            let f = |of: &str| over(child, of).unwrap_or_else(|| v.f(of, 0.0));
            let at = [f("x"), f("y")];
            let polar = |turn: f64, far: f64| [at[0] + turn.cos() * far, at[1] + turn.sin() * far];
            let (inward, outward, radius) = match v.name() {
                "StraightVertex" => (at, at, f("radius")),
                "CubicDetachedVertex" => (polar(f("inRotation"), f("inDistance")), polar(f("outRotation"), f("outDistance")), f64::NAN),
                "CubicMirroredVertex" => (polar(f("rotation"), -f("distance")), polar(f("rotation"), f("distance")), f64::NAN),
                "CubicAsymmetricVertex" => (polar(f("rotation"), -f("inDistance")), polar(f("rotation"), f("outDistance")), f64::NAN),
                _ => continue,
            };
            // (Rive rounds a path that is bound in the artboard's measure.)
            // ponytail: a path whose Skins are not written after all is rounded in the
            // measure it was bound in; in its own, it would be its own scale's.
            let radius = radius * self.tendons.get(&i).map_or(1.0, |bound| bound.2);
            let baked = self.tendons.get(&i).map(|bound| bound.3).filter(|_| self.baked.contains(&i));
            let put = |p: [f64; 2]| match baked {
                Some(m) => {
                    let q = m.apply(pt(p[0] as f32, p[1] as f32));
                    [f64::from(q.x), f64::from(q.y)]
                }
                None => p,
            };
            let (inward, outward) = if back { (outward, inward) } else { (inward, outward) };
            points.push((put(at), put(inward), put(outward), radius));
            of.push(child);
            inverted |= radius < 0.0;
        }
        let (d, which) = Self::built(&points, self.objects[i].u("isClosed", 0) != 0);
        // (Backwards, a point's handles swap: each keeps its own shares of the bones.)
        (d, inverted, which.into_iter().map(|(vertex, part)| (of[vertex], if back { [0, 2, 1][part] } else { part })).collect())
    }

    /// Whether the Text `i` is placed by its corner (not its baseline), and not by a layout (it
    /// takes part in one where it holds a LayoutParticipant, as in `flowed`): its box's size
    /// keyed moves nothing else of it (one set in a group is said by the keys).
    fn boxed_text(&self, i: usize) -> bool {
        let from = &self.objects[i];
        let laid = self.up[i].is_some_and(|up| self.objects[up].name() == "LayoutComponent")
            && self.inside[i].iter().any(|of| self.objects[*of].name() == "LayoutParticipant");
        (from.f("originX", 0.0), from.f("originY", 0.0)) == (0.0, 0.0) && from.u("originValue", 0) != 1 && !laid
    }

    /// The Shape that the path `i` is of: what holds it, or what holds the groups it is in.
    fn shape_of(&self, i: usize) -> Option<usize> {
        let mut up = std::iter::successors(self.up[i], |at| self.up[*at]).take(2 * DEEPEST + 1);
        up.find(|at| self.objects[*at].name() != "Node").filter(|at| self.objects[*at].name() == "Shape")
    }

    /// The groups between the object `i` and what holds them (its Shape, for a path), nearest first.
    fn groups(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.up[i], |at| self.up[*at]).take(2 * DEEPEST + 1).take_while(|at| self.objects[*at].name() == "Node")
    }

    /// Whether the path `i` has a box (a rectangle, ellipse, polygon or star that is no path of
    /// points) that it is placed by another point of than its middle: Zuri's is by its middle.
    fn off_middle(&self, i: usize) -> bool {
        let from = &self.objects[i];
        matches!(from.name(), "Rectangle" | "Ellipse" | "Polygon" | "Star")
            && self.rounded(i).is_none()
            && (from.f("originX", 0.5), from.f("originY", 0.5)) != (0.5, 0.5)
    }

    /// Where the middle of the path `i`, placed by another point of its box, goes as its
    /// `property` (its width, height or size along an axis) goes: Zuri's x and y, each times the
    /// value and plus so much. None where another keyed or bound moves the middle the same way
    /// (it would not go in a line), or its place or turn is keyed, or groups in its Shape place it.
    fn middle_keys(&self, i: usize, property: &str) -> Option<[Turn; 2]> {
        let from = &self.objects[i];
        let sizes = [("width", 20), ("height", 21), ("scaleX", 16), ("scaleY", 17)];
        // (Its place, turn or origin keyed, its middle goes otherwise.)
        let placed = [13, 14, 15, 123, 124].iter().any(|key| self.moving.contains(&(i, *key)));
        if !self.off_middle(i) || placed || self.driven.contains(&i) || self.chain(i).is_some() || !sizes.iter().any(|(name, _)| *name == property) {
            return None;
        }
        // (As `geometry` puts it, with `which` at `v`: in a line, so by 0 and 1.)
        let at = |which: &str, v: f64| middle(from, &|key, or| if key == which { v } else { from.f(key, or) });
        let line = |which: &str| {
            let (zero, one) = (at(which, 0.0), at(which, 1.0));
            [0, 1].map(|axis| (one[axis] - zero[axis], zero[axis]))
        };
        let mine = line(property);
        // (A width and a size along x, or a height and one along y, move it as their product:
        // both keyed, never in a line, whatever they are at rest.)
        let pair = |a: &str, b: &str| [a, b].iter().all(|of| ["width", "scaleX"].contains(of)) || [a, b].iter().all(|of| ["height", "scaleY"].contains(of));
        let shared = sizes.iter().filter(|(name, key)| *name != property && self.moving.contains(&(i, *key))).any(|(name, _)| {
            let theirs = line(name);
            pair(name, property) || (0..2).any(|axis| mine[axis].0.abs() > 1e-9 && theirs[axis].0.abs() > 1e-9)
        });
        (!shared).then(|| mine.map(|(times, plus)| Turn::Scaled(times, plus)))
    }

    /// Where the groups that the path `i` is in, inside its Shape, put it there: none where
    /// the Shape holds it itself (or none does).
    fn chain(&self, i: usize) -> Option<Mat> {
        // (A path's only: a group or a Shape in a Shape is placed by its own.)
        if !is_path(self.objects[i].name()) {
            return None;
        }
        self.shape_of(i)?;
        let groups: Vec<usize> = self.groups(i).collect();
        (!groups.is_empty()).then(|| groups.iter().rev().fold(Mat::IDENTITY, |m, group| m.mul(&placed(|name, rest| self.objects[*group].f(name, rest)))))
    }

    /// The paths of the group `node` that a Shape holds, and of the groups in it, each placed
    /// where those groups put it in the Shape (`above` is where the groups above it put
    /// it): Rive's path is its Shape's, wherever it is under it. One that the groups turn and
    /// size unevenly (a skew) is left out, said; a group that moves is said (its paths stand
    /// where it is in the design).
    fn grouped(&mut self, node: usize, above: Mat) -> Vec<J> {
        let m = above.mul(&placed(|name, rest| self.objects[node].f(name, rest)));
        let mut out = Vec::new();
        for child in self.inside[node].clone() {
            match self.objects[child].name() {
                "Node" => out.extend(self.grouped(child, m)),
                name if is_path(name) => {
                    let Some(mut o) = self.geometry(child) else { continue };
                    let own = |key: &str, or: f64| o.get(key).and_then(J::as_f64).unwrap_or(or) as f32;
                    let mine = Mat::trs(own("x", 0.0), own("y", 0.0), own("rotation", 0.0), own("scaleX", 1.0), own("scaleY", 1.0));
                    let at = m.mul(&mine);
                    if skewed(&at) {
                        self.leave(SKEWED);
                        // (Not in the document: keys of it are keys of nothing.)
                        self.made.remove(&child);
                        continue;
                    }
                    let (turn, sx, sy) = at.parts();
                    if let Some(o) = o.as_object_mut() {
                        for (key, value, or) in [("x", at.tx, 0.0), ("y", at.ty, 0.0), ("rotation", turn, 0.0), ("scaleX", sx, 1.0), ("scaleY", sy, 1.0)] {
                            o.remove(key);
                            put(o, key, num(f64::from(value)), or);
                        }
                    }
                    self.carried.insert(child, (m, mine));
                    out.push(o);
                }
                _ => {}
            }
        }
        // (Its place, turn or size keyed is keys of each path's: in the tracks. A bind of it or
        // a constraint on it, none: of one that carries a path, said. A Shape in it is placed
        // by it, as a group.)
        let constrained = self.inside[node].iter().any(|c| CONSTRAINTS.contains(&self.objects[*c].name()));
        if !out.is_empty() && (self.driven.contains(&node) || constrained) {
            self.leave(GROUP_MOVES);
        }
        out
    }

    /// Whether the group `node` inside a Shape holds, in it or in groups in it, what is made and
    /// placed by itself (a Shape, an Image): all but its paths, which are its Shape's.
    fn holds_own(&self, node: usize) -> bool {
        self.inside[node].iter().any(|at| match self.objects[*at].name() {
            "Node" => self.holds_own(*at),
            name => !is_path(name) && self.made.contains(at),
        })
    }

    /// Where the path `i` stands in its Shape at each frame from the first key to the last
    /// of the groups it is in there, in the animation of `tracks`, which turns or sizes one of
    /// them: Tracks of its place, turn and size (none of a path not made). Zuri goes straight
    /// from a key to the next, so a frame that going straight puts there is no key. Each frame
    /// looked at weighs 4 of `room` for each group and each property keyed, each key kept 32, as
    /// `keys`.
    fn swung(
        &self,
        i: usize,
        tracks: &[(Option<usize>, u64, Vec<usize>)],
        (start, end): (f64, f64),
        places: &[usize],
        room: &mut usize,
    ) -> std::result::Result<Vec<J>, &'static str> {
        let (Some(target), Some(&(m, own))) = (self.target(i).filter(|_| self.made.contains(&i)), self.carried.get(&i)) else { return Ok(Vec::new()) };
        let at = m.mul(&own);
        let groups: Vec<usize> = self.groups(i).collect();
        let keyed: Vec<(usize, u64, &[usize])> = tracks
            .iter()
            .filter_map(|t| Some((t.0.filter(|at| groups.contains(at))?, t.1, t.2.as_slice())))
            .filter(|t| matches!(t.1, 13..=17) && !t.2.is_empty())
            .collect();
        // (Not where the path's own place is keyed too, nor of keys of no number.)
        if (13..=17).any(|key| self.moving.contains(&(i, key))) || keyed.iter().any(|t| !self.kinds(t.2, &Turn::Same)) {
            return Err(GROUP_MOVES);
        }
        let frames: BTreeSet<u64> = keyed.iter().flat_map(|t| t.2).map(|k| (self.objects[*k].u("frame", 0) as f64).clamp(start, end) as u64).collect();
        let (Some(&first), Some(&last)) = (frames.first(), frames.last()) else { return Ok(Vec::new()) };
        if last - first > APART || (last - first) as usize >= *room {
            return Err(GROUP_MOVES);
        }
        // (Each looks at every group and every key of one.)
        *room = room.checked_sub(4 * ((last - first) as usize + 1) * (groups.len() + keyed.len())).ok_or(GROUP_MOVES)?;
        let of = |key: u64| u16::try_from(key).ok().and_then(property).map(|of| of.0);
        let mut by: BTreeMap<usize, BTreeMap<&str, &[usize]>> = groups.iter().map(|g| (*g, BTreeMap::new())).collect();
        for (group, key, keys) in &keyed {
            if let (Some(of), Some(group)) = (of(*key), by.get_mut(group)) {
                group.entry(of).or_insert(keys);
            }
        }
        let mut seen: Vec<(u64, Vec<f64>)> = Vec::new();
        for at in first..=last {
            let value = |g: usize, name: &str, rest: f32| by[&g].get(name).map_or(self.objects[g].f(name, rest), |keys| self.value_at(keys, at as f64, places));
            let now = groups.iter().rev().fold(Mat::IDENTITY, |m, g| m.mul(&placed(|name, rest| value(*g, name, rest)))).mul(&own);
            if skewed(&now) {
                return Err(SKEWED);
            }
            let (turn, sx, sy) = now.parts();
            let (mut turn, mut sx, mut sy) = (f64::from(turn), f64::from(sx), f64::from(sy));
            if let Some(before) = seen.last() {
                // (A half turn with both sizes mirrored is the same: the one nearer the frame
                // before, so that a size keyed through nothing does not spin. Then a turn goes
                // the short way from it: Rive's may go round.)
                if ((before.1[2] - turn).rem_euclid(360.0) - 180.0).abs() < 90.0 {
                    (turn, sx, sy) = (turn + 180.0, -sx, -sy);
                }
                turn += 360.0 * ((before.1[2] - turn) / 360.0).round();
            }
            seen.push((at, vec![now.tx.into(), now.ty.into(), turn, sx, sy]));
        }
        // (Where a key that holds gives way to the next: the frame before it holds, both kept, where
        // nothing else of the groups moves across that frame; else a frame's ramp, as before.)
        let held = |t: &(usize, u64, &[usize]), at: u64| {
            let from = t.2.partition_point(|k| self.objects[*k].u("frame", 0) < at).saturating_sub(1);
            t.2.get(from).is_some_and(|k| self.objects[*k].u("interpolationType", 0) == 0 && self.objects[*k].u("frame", 0) < at)
        };
        let still = |t: &(usize, u64, &[usize]), at: u64| self.value_at(t.2, (at - 1) as f64, places) == self.value_at(t.2, at as f64, places);
        let jumps: BTreeSet<u64> = keyed
            .iter()
            .flat_map(|t| t.2.windows(2).filter(|pair| self.objects[pair[0]].u("interpolationType", 0) == 0).map(|pair| self.objects[pair[1]].u("frame", 0)))
            .filter(|at| (first + 1..=last).contains(at) && keyed.iter().all(|t| held(t, *at) || still(t, *at)))
            .collect();
        let steps = jumps.iter().flat_map(|at| [(at - 1 - first) as usize, (at - first) as usize]);
        let kept: BTreeSet<usize> = thin(&seen, 1e-3).into_iter().chain([seen.len() - 1]).chain(steps).collect();
        *room = room.checked_sub(kept.len() * 32).ok_or(GROUP_MOVES)?;
        let (turn, sx, sy) = at.parts();
        let rest = [at.tx, at.ty, turn, sx, sy].map(f64::from);
        // (Only what moves from where the path stands.)
        let moved = |n: usize| seen.iter().any(|s| (s.1[n] - rest[n]).abs() > 1e-3);
        Ok(["x", "y", "rotation", "scaleX", "scaleY"]
            .into_iter()
            .enumerate()
            .filter(|(n, _)| moved(*n))
            .map(|(n, property)| {
                let keys: Vec<J> = kept
                    .iter()
                    .map(|k| {
                        let mut key = json!({ "type": "Key", "frame": num(seen[*k].0 as f64 - start), "value": num(seen[*k].1[n]) });
                        if jumps.contains(&(seen[*k].0 + 1)) {
                            key["interp"] = json!("hold");
                        }
                        key
                    })
                    .collect();
                json!({ "type": "Track", "target": target, "property": property, "children": keys })
            })
            .collect())
    }

    /// Whether Rive draws the path `i` backwards for a clockwise fill of its Shape: see `outline`.
    // ponytail: by the editor's mark, as Rive's own for a path on no bones; one on bones
    // Rive measures where it was bound, which the mark is the same as unless it was moved.
    fn backwards(&self, i: usize) -> bool {
        let from = &self.objects[i];
        // (Rive's way round is its mark's, turned over where the path is mirrored in its Shape:
        // by itself, or by the groups it is in there.)
        let groups = self.chain(i).is_some_and(|m| m.a * m.d - m.b * m.c < 0.0);
        let mirrored = (from.f("scaleX", 1.0) * from.f("scaleY", 1.0) < 0.0) != groups;
        from.name() == "PointsPath" && self.clockwise(i) && ((from.u("pathFlags", 0) & 2 != 0) != mirrored) != (from.u("isHole", 0) != 0)
    }

    /// How many paths that show the Shape `shape` has, in the groups it holds too.
    fn shows_in(&self, shape: usize) -> usize {
        let mut count = 0;
        let mut todo = vec![shape];
        while let Some(at) = todo.pop() {
            for child in &self.inside[at] {
                match self.objects[*child].name() {
                    "Node" => todo.push(*child),
                    _ if self.shows(*child) => count += 1,
                    _ => {}
                }
            }
        }
        count
    }

    /// Whether the Shape of the path `i` has a fill that shows by the clockwise rule.
    fn clockwise(&self, i: usize) -> bool {
        self.shape_of(i).is_some_and(|shape| {
            self.inside[shape].iter().any(|paint| self.objects[*paint].name() == "Fill" && self.objects[*paint].u("fillRule", 0) == 2 && self.showing(*paint))
        })
    }

    /// Whether the paint `paint` shows, at rest or by a key of its `isVisible` (41).
    fn showing(&self, paint: usize) -> bool {
        self.objects[paint].u("isVisible", 1) != 0 || self.moving.contains(&(paint, 41))
    }

    /// Where the object `i` stands in its artboard, in the design: its own place, turn
    /// and size, and those of all it is in.
    fn world(&self, i: usize) -> Mat {
        let mut world = Mat::IDENTITY;
        for at in std::iter::successors(Some(i), |at| self.up[*at]).take(2 * DEEPEST + 1).take_while(|at| self.objects[*at].name() != "Artboard") {
            let of = &self.objects[at];
            // (A bone begins at the far end of the bone it is on.)
            let x = if of.name() == "Bone" { self.up[at].map_or(0.0, |on| self.objects[on].f("length", 0.0)) } else { of.f("x", 0.0) };
            let (turn, size) = (of.f("rotation", 0.0).to_degrees(), (of.f("scaleX", 1.0), of.f("scaleY", 1.0)));
            world = Mat::trs(x as f32, of.f("y", 0.0) as f32, turn as f32, size.0 as f32, size.1 as f32).mul(&world);
        }
        world
    }

    /// Reads how the Skin `skin` binds the path `path` to bones (`bent`, `tendons`), an
    /// id being a place among `places`. Whether a point of it is held by no bone, in part.
    fn bind(&mut self, path: usize, skin: usize, places: &[usize]) -> bool {
        let objects = self.objects;
        let mat = |of: &Obj| {
            let [a, b, c, d, tx, ty] =
                [("xx", 1.0), ("xy", 0.0), ("yx", 0.0), ("yy", 1.0), ("tx", 0.0), ("ty", 0.0)].map(|(of_it, rest)| of.f(of_it, rest) as f32);
            Mat { a, b, c, d, tx, ty }
        };
        // As Rive bends a point: from the path's place when it was bound (the Skin's), out
        // of where each bone that holds it was then (its Tendon's) and on to where it is
        // now. Zuri's Skin keeps the first two as its `bind`, and the path its points as
        // the file has them.
        let space = mat(&objects[skin]);
        let tendons: Vec<&Obj> = self.inside[skin].iter().map(|tendon| &objects[*tendon]).filter(|tendon| tendon.name() == "Tendon").collect();
        // (A bone that is not in the document, in what a Solo does not show or what this
        // importer passes over, holds nothing:
        // what it holds stands as bound, with the one that stands still.)
        let held: Vec<Option<usize>> = tendons
            .iter()
            .map(|tendon| place_of(tendon, "boneId", places).filter(|bone| objects[*bone].name().ends_with("Bone") && self.made_at(*bone)))
            .collect();
        // ponytail: where a constraint that is left out places a bone, or what the bone is
        // in, is not known here: such a bone is taken to have stood, when the path was
        // bound, where the document has it, so the path is as bound until it moves.
        // Bringing in what such constraints do would put it where it stands. (One that
        // comes in places it in Zuri as in Rive.)
        let above = |bone: usize| std::iter::successors(Some(bone), |at| self.up[*at]).take(2 * DEEPEST + 1);
        let placed: Vec<bool> = held.iter().map(|bone| bone.is_some_and(|bone| above(bone).any(|at| self.placed.contains(&at)))).collect();
        // (Rive takes a bind it cannot turn back for none: so does this.)
        let mut binds: Vec<Mat> = tendons
            .iter()
            .zip(&held)
            .zip(&placed)
            .map(|((tendon, bone), placed)| if *placed { self.world(bone.unwrap_or(path)) } else { mat(tendon) }.invert().unwrap_or(Mat::IDENTITY).mul(&space))
            .collect();
        // (And the bone that stands still: Rive's own space.)
        binds.push(space);
        // (Bones a file has too large to count with, here or where they put the path: it
        // is not bound.)
        let finite = |m: &Mat| [m.a, m.b, m.c, m.d, m.tx, m.ty].iter().all(|of| of.is_finite());
        let mut put = held.iter().zip(&binds).filter_map(|(bone, bind)| Some(self.world((*bone)?).mul(bind)));
        let bake = self.world(path).invert().unwrap_or(Mat::IDENTITY).mul(&space);
        if !binds.iter().all(finite) || !put.all(|m| finite(&m)) || !finite(&bake) {
            return false;
        }
        let (mut still, mut bent) = (false, Vec::new());
        for vertex in self.inside[path].clone().into_iter().filter(|vertex| objects[*vertex].name().ends_with("Vertex")) {
            let weight = self.inside[vertex].iter().map(|weight| &objects[*weight]).find(|weight| matches!(weight.name(), "Weight" | "CubicWeight"));
            // A point's four shares, each a byte, and the four bones they are of, each a
            // byte: 0 is no bone, and 1 the first.
            let mut part = |values: &str, indices: &str| {
                let (values, indices) = weight.map_or((0xff, 0), |weight| (weight.u(values, 255), weight.u(indices, 1)));
                let mut shares = [(held.len(), 0.0); 4];
                for (slot, share) in shares.iter_mut().enumerate().map(|(slot, share)| (slot * 8, share)) {
                    let bone = (indices >> slot & 0xff) as usize;
                    *share = (
                        bone.checked_sub(1).filter(|to| held.get(*to).is_some_and(Option::is_some)).unwrap_or(held.len()),
                        (values >> slot & 0xff) as f64 / 255.0,
                    );
                }
                still |= shares.iter().any(|share| share.0 == held.len() && share.1 > 0.0);
                shares
            };
            let at = part("values", "indices");
            let cubic = weight.is_some_and(|weight| weight.name() == "CubicWeight");
            let [inward, outward] = if cubic { [part("inValues", "inIndices"), part("outValues", "outIndices")] } else { [at, at] };
            bent.push((vertex, [at, inward, outward]));
        }
        if placed.contains(&true) {
            self.leave("paths bound to bones that a constraint places (the bones are taken to have stood where the document has them when bound)");
        }
        let unseen = tendons
            .iter()
            .zip(&held)
            .filter(|(tendon, bone)| bone.is_none() && place_of(tendon, "boneId", places).is_some_and(|bone| objects[bone].name().ends_with("Bone")))
            .count();
        (0..unseen).for_each(|_| self.leave("skins to bones that are not in the document"));
        self.bent.extend(bent);
        // (Rive rounds a bound path's corners in the artboard's measure: in the path's own
        // as it was bound, a radius is as much smaller as that was larger.)
        let measure = f64::from(space.a * space.d - space.b * space.c).abs().sqrt();
        self.tendons.insert(path, (held, binds, if measure > 0.0 { 1.0 / measure } else { 1.0 }, bake));
        still
    }

    /// The path data of the vertices `points`, as `Path::buildPath` of rive-runtime makes it.
    /// And for each point of that data, which vertex it is of, and which of its three
    /// points: itself (0), its handle in (1), its handle out (2).
    fn built(points: &[Vertex], closed: bool) -> (String, Vec<(usize, usize)>) {
        let count = points.len();
        if count < 2 {
            return (String::new(), Vec::new());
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
        let mut which = vec![(0, 0)];
        if rounded(0) {
            let (enter, a, b, leave) = corner(0);
            (start, start_in, out) = (enter, enter, leave);
            d = format!("M{}{}", to(enter), cubic(a, b, leave));
            which.extend([(0, 0); 3]);
        } else {
            (start, start_in, out) = (points[0].0, points[0].1, points[0].2);
            d = format!("M{}", to(start));
        }
        let mut curved = points[0].3.is_nan();
        // (What `out` is a point of.)
        let mut last = (0, if curved { 2 } else { 0 });
        for (k, &(at, inward, outward, radius)) in points.iter().enumerate().skip(1) {
            if radius.is_nan() {
                d += &cubic(out, inward, at);
                which.extend([last, (k, 1), (k, 0)]);
                (out, curved, last) = (outward, true, (k, 2));
                continue;
            }
            let round = rounded(k).then(|| corner(k));
            let enter = round.map_or(at, |round| round.0);
            d += &if curved { cubic(out, enter, enter) } else { format!(" L{}", to(enter)) };
            which.extend(if curved { vec![last, (k, 0), (k, 0)] } else { vec![(k, 0)] });
            if let Some((_, a, b, leave)) = round {
                d += &cubic(a, b, leave);
                which.extend([(k, 0); 3]);
            }
            (out, curved, last) = (round.map_or(at, |round| round.3), false, (k, 0));
        }
        if closed {
            if curved || points[0].3.is_nan() {
                d += &cubic(out, start_in, start);
                which.extend([last, (0, usize::from(points[0].3.is_nan())), (0, 0)]);
            }
            d += " Z";
        }
        (d, which)
    }

    /// A Fill or Stroke of a Rive paint, with its color or gradient, which is placed
    /// `off` from where the file has it.
    fn paint(&mut self, i: usize, off: (f64, f64)) -> Option<J> {
        let from = &self.objects[i];
        let ty @ ("Fill" | "Stroke") = from.name() else { return None };
        if from.u("isVisible", 1) == 0 {
            return None;
        }
        // Rive draws nothing of a softened fill that is not clockwise (its editor makes
        // them clockwise), at rest or by keys.
        // ponytail: one whose softness is keyed to nothing, or from it, at times shows then
        // in Rive; left out whole, if a file has such.
        let softened = |feather: &usize| {
            self.objects[*feather].name() == "Feather" && (self.objects[*feather].f("strength", 12.0) != 0.0 || self.moving.contains(&(*feather, 749)))
        };
        if ty == "Fill" && from.u("fillRule", 0) != 2 && self.inside[i].iter().any(softened) {
            self.leave("fills softened that are not clockwise (Rive draws nothing of them)");
            return None;
        }
        // (Rive draws nothing of a stroke whose dashes have no length, or that has none.)
        let undashed = |dashes: &usize| self.objects[*dashes].name() == "DashPath" && !self.dash_lengths(*dashes).iter().any(|length| length.0 > 0.0);
        if let Some(&dashes) = self.inside[i].iter().find(|dashes| ty == "Stroke" && undashed(dashes)) {
            let keyed = self.inside[dashes].iter().any(|dash| self.moving.contains(&(*dash, 692)));
            self.leave(if keyed {
                "strokes dashed with no length at rest, whose lengths are keyed (they are left out)"
            } else {
                "strokes dashed with no length (Rive draws nothing of them)"
            });
            return None;
        }
        let mut o = Map::new();
        o.insert("type".into(), json!(ty));
        self.call(&mut o, i, false);
        if ty == "Fill" {
            // Rive's fill rules are Zuri's: nonzero (0), evenodd (1), clockwise (2, as Rive's
            // own renderer draws it: what is wound the other way is a hole, or nothing).
            Self::name_of(&mut o, "fillRule", from.u("fillRule", 0), &["nonzero", "evenodd", "clockwise"]);
        } else {
            o.insert("thickness".into(), num(from.f("thickness", 1.0)));
            Self::name_of(&mut o, "cap", from.u("cap", 0), &["butt", "round", "square"]);
            Self::name_of(&mut o, "join", from.u("join", 0), &["miter", "round", "bevel"]);
        }
        let mut gradients = Vec::new();
        for child in self.inside[i].clone() {
            let with = &self.objects[child];
            match with.name() {
                // (Rive's trim is of nothing until it says where it ends; Zuri's of all. A fill's
                // too: what is left of its paths is filled.)
                // ponytail: Zuri keeps a trim's start and end within 0 and 1, and Rive's may
                // go beyond: a start and an end brought back into them with the offset, if
                // a file has such.
                "TrimPath" => {
                    o.insert("trimStart".into(), num(with.f("start", 0.0)));
                    o.insert("trimEnd".into(), num(with.f("end", 0.0)));
                    put(&mut o, "trimOffset", num(with.f("offset", 0.0)), 0.0);
                    if with.u("modeValue", 0) == 2 {
                        o.insert("trimMode".into(), json!("synced"));
                    }
                }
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
                    // (Rive mixes its stops as they are: toward a transparent white, white.)
                    gradient.insert("straight".into(), json!(true));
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
                "DashPath" if ty == "Stroke" => self.dashes(child, &mut o),
                // Soft edges (Rive's Feather): the paint's `feather`, by its strength (Rive gives
                // that to its renderer as the feather), its offset (in the artboard's space,
                // `featherWorld`, unless its `spaceValue` says the shape's), and inward on a fill
                // (Rive's stroke always feathers outward).
                // (Rive softens by a strength below nothing as by the same above it.)
                // ponytail: keys below nothing are none in Zuri; made their size, if a file
                // has such.
                "Feather" => {
                    o.insert("feather".into(), num(with.f("strength", 12.0).abs()));
                    let (x, y) = (with.f("offsetX", 0.0), with.f("offsetY", 0.0));
                    // (Keyed, or bound: a bind of the offset after it, as a bind binds the object before it.)
                    let mut binds = self.objects[child + 1..].iter().take_while(|of| of.name().starts_with("DataBind"));
                    let keyed = self.moving.contains(&(child, 750))
                        || self.moving.contains(&(child, 751))
                        || binds.any(|of| matches!(of.u("propertyKey", 0), 750 | 751));
                    if with.u("spaceValue", 0) == 0 && ((x, y) != (0.0, 0.0) || keyed) {
                        o.insert("featherWorld".into(), json!(true));
                    }
                    put(&mut o, "featherX", num(x), 0.0);
                    put(&mut o, "featherY", num(y), 0.0);
                    if ty == "Fill" && with.u("inner", 0) != 0 {
                        o.insert("featherInner".into(), json!(true));
                    }
                }
                _ => self.pass(child),
            }
        }
        if !gradients.is_empty() {
            o.insert("children".into(), J::Array(gradients));
        }
        Some(J::Object(o))
    }

    /// Whether `i` is a path of a Shape that shows.
    fn shows(&self, i: usize) -> bool {
        is_path(self.objects[i].name()) && self.objects[i].u("pathFlags", 0) & 1 == 0
    }

    /// The lengths of the DashPath `i`, each with whether it is a share of the path's.
    fn dash_lengths(&self, i: usize) -> Vec<(f64, bool)> {
        let dashes = self.inside[i].iter().map(|dash| &self.objects[*dash]).filter(|dash| dash.name() == "Dash");
        dashes.map(|dash| (dash.f("length", 0.0), dash.u("lengthIsPercentage", 0) != 0)).collect()
    }

    /// Whether the DashPath `i` is a dash and a gap that Zuri draws as Rive does: lengths,
    /// not shares of the path's, the first two of them longer than nothing.
    fn dashed(&self, i: usize) -> bool {
        let lengths = self.dash_lengths(i);
        !lengths.is_empty() && lengths.iter().all(|length| !length.1) && lengths.iter().take(2).all(|length| length.0 > 0.0)
    }

    /// The DashPath `i` of a stroke as the stroke's `dash`, `gap` and `dashOffset` in `o`.
    fn dashes(&mut self, i: usize, o: &mut Map<String, J>) {
        let (from, lengths) = (&self.objects[i], self.dash_lengths(i));
        if lengths.iter().any(|length| length.1) {
            self.leave("dashes that are a share of the path's length (the stroke is solid)");
            return;
        }
        // (A dash of no length is a dot where the stroke's cap is round, and a gap of none
        // makes the stroke whole: Zuri's dash and gap are longer than nothing.)
        // ponytail: so is a gap that is keyed down to nothing (Zuri's is then as long as
        // its dash); a dash pattern whose gap may be nothing, in the runtime, would be Rive's.
        if !self.dashed(i) {
            self.leave("dashes or gaps of no length (Rive draws dots or none: the stroke is solid)");
            return;
        }
        // Rive's dashes go dash, gap, dash, gap, ... over the lengths in turn; Zuri has a
        // dash and a gap (as long as the dash where it has none).
        o.insert("dash".into(), num(lengths[0].0));
        // (Laid as Rive's: from the offset, round once, a dash across a closed path's start one.)
        o.insert("dashRound".into(), json!(true));
        if let Some(gap) = lengths.get(1) {
            o.insert("gap".into(), num(gap.0));
        }
        if lengths.len() > 2 {
            self.leave("dash patterns of more than a dash and a gap (the first two are kept)");
        }
        // (Rive's pattern runs on from one of a Shape's paths to the next; Zuri's starts again.)
        if self.up[i].and_then(|stroke| self.up[stroke]).is_some_and(|shape| self.inside[shape].iter().filter(|path| self.shows(**path)).count() > 1) {
            self.leave("dashes over a Shape of several paths (each starts the pattern again)");
        }
        // Rive's first dash begins where its offset is along the path, and Zuri's dash
        // pattern is moved back by its own: the one is the other turned round. Both lay the
        // pattern on round the path from there, once.
        let offset = from.f("offset", 0.0);
        if offset != 0.0 || self.moving.contains(&(i, 690)) {
            if from.u("offsetIsPercentage", 0) != 0 {
                self.leave("dash offsets that are a share of the path's length (left)");
            } else {
                put(o, "dashOffset", num(-offset), 0.0);
            }
        }
    }

    fn name_of(o: &mut Map<String, J>, property: &str, value: u64, names: &[&str]) {
        if let Some(name) = names.get(value as usize).filter(|_| value > 0) {
            o.insert(property.into(), json!(name));
        }
    }

    /// The number in the artboard's view model of the property that `bind` reads: by its
    /// name (16: the path is the manifest's, of names), or by its number; none where it
    /// is another view model's.
    fn read(&self, bind: &Obj) -> Option<u64> {
        let path = if let Some(Val::Bytes(bytes)) = bind.get("sourcePathIds") { ids(bytes) } else { Vec::new() };
        self.at_path(&path, bind.u("flags", 0) & 16 != 0)
    }

    /// The number in the artboard's view model of the property a path names: by names (the
    /// manifest's), or by numbers.
    fn at_path(&self, path: &[u64], named: bool) -> Option<u64> {
        match *path {
            // (By name: its own, a host's, or a path of two through a view model of its own.)
            // (Joined by a 0, which no name has: a name with a `/` in it is no path.)
            [id] if named => {
                let names = self.manifest.1.get(&id)?.iter().map(|name| self.manifest.0.get(name).map(String::as_str));
                self.model.2.get(&names.collect::<Option<Vec<_>>>()?.join("\0")).copied()
            }
            [of, at] if !named && Some(of) == self.model.0 => Some(at),
            [of, at] if !named && self.model.1.contains_key(&above(of, at)) => Some(above(of, at)),
            [of, n, k] if !named && Some(of) == self.model.0 && k < 0xffff => Some(flat(n, k)),
            // (One there is: of none, the reason is that it is not the artboard's own.)
            [of, n, k, ref deeper @ ..] if !named && Some(of) == self.model.0 && k < 0x7fff => {
                let key = below(&[&[n, k][..], deeper].concat())?;
                // (A list's or a view model's, which no Property is, too: said as what it is.)
                Some(key).filter(|key| self.model.1.contains_key(key) || self.model.2.values().any(|known| known == key))
            }
            _ => None,
        }
    }

    /// The trigger of the artboard's view model that the StateMachineFireTrigger at `at` fires:
    /// the one the DataBindPath before it names (relative: by names), as Rive's takes it.
    fn fired_trigger(&self, at: usize) -> Option<String> {
        let path = self.objects.get(at.checked_sub(1)?).filter(|path| path.name() == "DataBindPath")?;
        let Some(Val::Bytes(bytes)) = path.get("path") else { return None };
        let property = self.model.1.get(&self.at_path(&ids(bytes), path.u("isRelative", 0) != 0)?)?;
        (property.1 == "trigger").then(|| property.0.clone())
    }

    /// The items of the list of the artboard's view model that `bind` reads (as its first
    /// instance has them), each a view model and an instance of it; none where it reads
    /// none, or through a converter.
    fn items(&self, bind: &Obj) -> Option<Items> {
        let at = self.read(bind).filter(|_| bind.get("converterId").is_none())?;
        let list = *self.vms.1.get(self.vms.0.get(&self.model.0?)?.first()?)?.get(&at)?;
        let items = self.vms.2.get(&list).into_iter().flatten();
        Some(items.filter_map(|(model, n)| Some((*model, *self.vms.0.get(model)?.get(*n as usize)?))).collect())
    }

    /// The property of the artboard's view model that the bind `bind` reads, by its name,
    /// with its kind; or why it is none.
    fn source(&self, bind: &Obj) -> std::result::Result<(String, &'static str), &'static str> {
        match self.read(bind).map(|at| self.model.1.get(&at)) {
            Some(None) => Err("binds of a view-model property that is a list, a view model, an artboard or a picture"),
            None if bind.u("flags", 0) & 16 != 0 => {
                Err("binds by a name that is not one of the artboard's view model (no manifest gives it, or it is of a nested or a host's view model)")
            }
            None => Err("binds of what is not a property of the artboard's own view model (a nested view model's)"),
            Some(Some(source)) => Ok(source.clone()),
        }
    }

    /// The number of the view model that the blend state `at` goes by: Rive's reads the
    /// property just before it in the file, which its binds bind to that number. None, and
    /// said, for any other.
    fn blended_by(&mut self, at: usize) -> Option<String> {
        let binds: Vec<&Obj> = self.objects[..at].iter().rev().take_while(|o| o.name() == "DataBindContext").collect();
        if at.checked_sub(binds.len() + 1).is_none_or(|held| !self.objects[held].name().starts_with("Bindable")) {
            self.leave("blend states by a view model's property that holds none");
            return None;
        }
        // (The bind that reads it, not one back.)
        let read = binds.into_iter().find(|bind| bind.u("flags", 0) & 3 != 1);
        match read.map(|bind| (self.source(bind), self.converted(bind) == Some(SAME))) {
            Some((Ok((name, "number")), true)) => Some(name),
            Some((Err(note), _)) => {
                self.leave(note);
                None
            }
            // (Rive's then goes by the property's own value.)
            None => {
                self.leave("blend states by a view model's property that reads none of it");
                None
            }
            _ => {
                self.leave("blend states by a view model's property that is not a number read as it is (by a converter, or of another kind)");
                None
            }
        }
    }

    /// The input the change `does` names: of the machine (`input`), or, for a nested
    /// artboard's input, the Property of this artboard's that feeds it, as of its kind.
    fn known(&self, does: &Obj, input: Option<(String, &'static str)>, places: &[usize]) -> Option<(String, &'static str)> {
        let Some(at) = place_of(does, "nestedInputId", places) else { return input.filter(|_| does.get("nestedInputId").is_none()) };
        let kind = match self.objects[at].name() {
            "NestedBool" => "StateMachineBool",
            "NestedNumber" => "StateMachineNumber",
            "NestedTrigger" => "StateMachineTrigger",
            _ => return None,
        };
        Some((self.fed.get(&at)?.clone(), kind))
    }

    /// The events of the artboard whose places are `places`, each by a name of its own.
    fn events_of(&self, places: &[usize]) -> BTreeMap<usize, String> {
        let mut called = Names::default();
        places
            .iter()
            .filter(|at| matches!(self.objects[**at].name(), "Event" | "OpenUrlEvent" | "AudioEvent"))
            .map(|at| (*at, called.give(&self.called(*at).unwrap_or_else(|| "event".into()), &|_| true)))
            .collect()
    }

    /// What the converter of the bind `bind` does, where Zuri can say it (a bind of none
    /// does nothing); or none. A group does its converters' in turn.
    fn converted(&self, bind: &Obj) -> Option<Converted> {
        let mut done = SAME;
        let mut open = bind.get("converterId").map(|_| bind.u("converterId", 0)).into_iter().collect::<Vec<_>>();
        // (A group of itself, or of more than are in the file, goes on no longer than that.)
        let mut room = self.converters.1.values().map(Vec::len).sum::<usize>() + 2;
        while let Some(id) = open.pop() {
            // (One that is not in the file is none, and Rive goes on without it.)
            let Some(&at) = self.converters.0.get(id as usize) else { continue };
            let o = &self.objects[at];
            // (Nor one whose values are bound: they would change.)
            if objects_bound(self.objects, at) {
                return None;
            }
            match (o.name(), done.text.as_mut()) {
                ("DataConverterGroup", _) => {
                    let inside = self.converters.1.get(&at).map_or(&[][..], Vec::as_slice);
                    room = room.checked_sub(inside.len().max(1))?;
                    open.extend(inside.iter().rev());
                }
                // (Rive turns degrees to radians as an operation of its own.)
                // (So is its normalizer, on a bind that reads: one only back turns it round.)
                (name @ ("DataConverterOperationValue" | "DataConverterSystemDegsToRads" | "DataConverterSystemNormalizer"), None)
                    if name != "DataConverterSystemNormalizer" || bind.u("flags", 0) & 3 != 1 =>
                {
                    let by = o.f("operationValue", 1.0);
                    match o.u("operationType", 0) {
                        0 => done.add += by,
                        1 => done.add -= by,
                        2 => (done.mul, done.add) = (done.mul * by, done.add * by),
                        3 if by != 0.0 => (done.mul, done.add) = (done.mul / by, done.add / by),
                        _ => return None,
                    }
                }
                ("DataConverterBooleanNegate", None) => done.not = !done.not,
                // (A number as Rive writes one: to `decimals` places if it is rounded (1),
                // else as C++'s `to_string` does, to six; its zeros trimmed (2), its
                // thousands set off (4).)
                // (Zuri writes no more than 9 places.)
                ("DataConverterToString", None) if o.u("flags", 0) & 1 == 0 || o.u("decimals", 0) <= 9 => {
                    let flags = o.u("flags", 0);
                    let mut text = Map::new();
                    put(&mut text, "decimals", json!(if flags & 1 != 0 { o.u("decimals", 0) } else { 6 }), 0.0);
                    for (flag, said) in [(2, "trimZeros"), (4, "commas")] {
                        if flags & flag != 0 {
                            text.insert(said.into(), json!(true));
                        }
                    }
                    done.text = Some(text);
                }
                ("DataConverterStringRemoveZeros", Some(text)) => drop(text.insert("trimZeros".into(), json!(true))),
                // (Of both ends (3), as Zuri's does; of none (0), nothing; of one, none.)
                ("DataConverterStringTrim", Some(text)) => match o.u("trimType", 1) {
                    0 => {}
                    3 => drop(text.insert("trim".into(), json!(true))),
                    _ => return None,
                },
                _ => return None,
            }
        }
        // (Not one past what a number of Zuri's can be.)
        ((done.mul as f32).is_finite() && (done.add as f32).is_finite()).then_some(done)
    }

    /// The property of the artboard's view model whose change the listener (or its input
    /// type) `of` listens for: by its path, the view model's number and the property's.
    fn watched(&self, of: &Obj) -> Option<String> {
        let path = if let Some(Val::Bytes(bytes)) = of.get("viewModelPathIds") { ids(bytes) } else { Vec::new() };
        self.numbered(&path).map(|property| property.0.clone())
    }

    /// The property of the artboard's view model that a path of numbers names: the view
    /// model's, then the property's.
    fn numbered(&self, path: &[u64]) -> Option<&(String, &'static str)> {
        match path {
            [model, at] if Some(*model) == self.model.0 => self.model.1.get(at),
            _ => None,
        }
    }

    /// What a ListenerViewModelChange `does` changes: the property that the bind back of
    /// `held` (the property the listener holds, and that property's binds) names, set to
    /// the value it holds, or fired; or, where a bind from that same property adds to it on
    /// the way in, added to. None where it is another change.
    fn changed(&self, held: &(Option<&Obj>, Vec<&Obj>), does: &Obj, padded: bool) -> Vec<(&'static str, J)> {
        let (Some(bindable), binds) = held else { return Vec::new() };
        // (The bind back writes only (1): one both ways (2) writes back what it read, which
        // changes nothing, and is none.)
        let (back, into): (Vec<&&Obj>, Vec<&&Obj>) = binds.iter().partition(|bind| bind.u("flags", 0) & 3 == 1);
        let plain = |bind: &Obj| self.converted(bind) == Some(SAME);
        // (A value from what the listener heard, a pointer's or a key's, is none; a gamepad's (Rive's
        // 8 to 11), in a gamepad listener, is Zuri's `padValue`.)
        let pad = match does.u("inputValue", 0) {
            0 => None,
            value @ 8..=11 if padded => Some(["pressed", "button", "axis", "changed"][(value - 8) as usize]),
            _ => return Vec::new(),
        };
        let [back] = &back[..] else { return Vec::new() };
        // (A trigger through Rive's converter to a trigger, which fires as what it reads changes,
        // fires all the same.)
        let to_trigger = |bind: &Obj| {
            let converter = bind.get("converterId").and_then(|_| self.converters.0.get(bind.u("converterId", 0) as usize));
            converter.is_some_and(|at| self.objects[*at].name() == "DataConverterTrigger")
        };
        let Some((name, kind)) = self.source(back).ok().filter(|(_, kind)| plain(back) || (*kind == "trigger" && to_trigger(back))) else { return Vec::new() };
        if let Some(pad) = pad {
            if !matches!(kind, "number" | "bool") {
                return Vec::new();
            }
            // (With its own value: what else the listener hears sets that.)
            let own = if kind == "number" { num(bindable.f("propertyValue", 0.0)) } else { json!(bindable.u("propertyValue", 0)) };
            let mut said = vec![("input", json!(name)), ("action", json!("set")), ("value", own), ("padValue", json!(pad))];
            said.extend((pad != "changed").then(|| ("padIndex", json!(does.u("inputValueIndex", 0)))));
            return said;
        }
        let value = match (bindable.name(), kind) {
            ("BindablePropertyNumber", "number") => num(bindable.f("propertyValue", 0.0)),
            ("BindablePropertyEnum", "enum") | ("BindablePropertyBoolean", "bool") => json!(bindable.u("propertyValue", 0)),
            // (A trigger is fired, whatever reads it on the way in: nothing is added to it.)
            ("BindablePropertyTrigger", "trigger") => return vec![("input", json!(name)), ("action", json!("fire"))],
            _ => return Vec::new(),
        };
        // (From the same property, plus so much: Zuri's `add`.)
        let added: Option<Vec<f64>> = into
            .iter()
            .map(|bind| {
                let done = self.converted(bind)?;
                (self.source(bind).ok()?.0 == name && done.mul == 1.0 && !done.not && done.text.is_none()).then_some(done.add)
            })
            .collect();
        match (added.as_deref(), kind) {
            (Some([]), _) => vec![("input", json!(name)), ("action", json!("set")), ("value", value)],
            (Some([by, rest @ ..]), "number") if rest.iter().all(|other| other == by) => {
                vec![("input", json!(name)), ("action", json!("add")), ("value", num(*by))]
            }
            _ => Vec::new(),
        }
    }

    /// The Condition that the condition on a view model `test` is, where its first side
    /// is a property of the artboard's view model and its second a value, the property
    /// itself (a trigger that has fired) or another property of it, of the same kind.
    fn compared(&self, test: &Part) -> Option<J> {
        // (Each side is a comparator, after the bind of what it compares, if it compares a property.)
        let (mut bind, mut sides) = (None, Vec::new());
        for o in test.parts.iter().map(|part| &self.objects[part.at]) {
            match o.name() {
                "DataBindContext" => bind = Some(o),
                name if name.ends_with("Comparator") => sides.push((o, bind.take())),
                _ => {}
            }
        }
        let [(left, Some(bind)), (right, other)] = sides[..] else { return None };
        let (input, kind) = self.source(bind).ok().filter(|_| left.name() == "TransitionPropertyViewModelComparator")?;
        let op = self.objects[test.at].u("opValue", 0) as usize;
        let mut o = json!({ "type": "Condition", "input": input });
        // (What the bind's converter does: a number times and plus, a bool turned over.)
        let Converted { mul, add, not, text: None } = self.converted(bind)? else { return None };
        let plain = (mul, add, not) == (1.0, 0.0, false);
        match (right.name(), kind) {
            // (Times and plus is the property against the value taken back the other way:
            // the comparison turned round where the times is below 0.)
            // (Not to be the same, nor not: a value taken back is seldom just a value.)
            ("TransitionValueNumberComparator", "number") if op < 6 && mul != 0.0 && !not && (op > 1 || (mul, add) == (1.0, 0.0)) => {
                let turned = [0, 1, 3, 2, 5, 4];
                o["op"] = json!(OPS[if mul < 0.0 { turned[op] } else { op }]);
                // (Unrounded: a value taken back is no number of three places.)
                let value = (right.f("value", 0.0) - add) / mul;
                o["value"] = if (mul, add) == (1.0, 0.0) { num(value) } else { json!(value + 0.0) };
            }
            ("TransitionValueEnumComparator", "enum") if op < 6 && plain => {
                o["op"] = json!(OPS[op]);
                o["value"] = json!(right.u("value", 0));
            }
            // (A bool is tested for being so, or for not being so; turned over, the other.)
            ("TransitionValueBooleanComparator", "bool") if op < 2 && (mul, add) == (1.0, 0.0) => {
                o["value"] = json!(u64::from(((right.u("value", 0) != 0) == (op == 0)) != not));
            }
            ("TransitionSelfComparator" | "TransitionValueTriggerComparator", "trigger") if plain => {}
            // (A string or a color is the same or not; Rive's other tests of them are false.)
            ("TransitionValueStringComparator", "string") if op < 2 && plain => {
                o["op"] = json!(OPS[op]);
                // (One that begins with `#` is a `textValue`: a `value` that does is a color.)
                let text = right.text("value").unwrap_or_default();
                o[if text.starts_with('#') { "textValue" } else { "value" }] = json!(text);
            }
            ("TransitionValueColorComparator", "color") if op < 2 && plain => {
                o["op"] = json!(OPS[op]);
                o["value"] = hex(if let Some(Val::Color(color)) = right.get("value") { *color } else { 0xff1d_1d1d }, 1.0);
            }
            ("TransitionPropertyViewModelComparator", "number" | "enum" | "bool" | "string" | "color")
                if op < 6 && (matches!(kind, "number" | "enum") || op < 2) && plain =>
            {
                let other = other?;
                let (with, of) = self.source(other).ok()?;
                if of != kind || self.converted(other) != Some(SAME) {
                    return None;
                }
                o["op"] = json!(OPS[op]);
                o["with"] = json!(with);
            }
            _ => return None,
        }
        Some(o)
    }

    /// The Bind that the bind `o` is, of a property of the object `to` (the last before
    /// it that is no bind), and what in the document it is a Bind of: where it binds a
    /// property of the artboard's view model (`model`) as it is to one of Zuri's of that
    /// kind.
    fn bound(&mut self, to: usize, o: &Obj) -> Option<(usize, J)> {
        let class = self.objects[to].name();
        // (A state machine's are its own, and say what they leave out there: a condition's,
        // a blend's, a listener's.)
        if ["Bindable", "Transition", "StateTransition", "BlendState", "BlendAnimation", "Listener"].iter().any(|of| class.starts_with(of)) {
            return None;
        }
        if o.name() != "DataBindContext" {
            self.leave(o.name());
            return None;
        }
        // (A component list's items are those of the list it is bound to: `drawable`.)
        if class == "ArtboardComponentList" && o.u("propertyKey", 0) == 800 {
            match self.items(o) {
                Some(items) => drop(self.lists.insert(to, items)),
                None => self.leave("component lists of a list that is not the artboard's own view model's, or through a converter"),
            }
            return None;
        }
        let key = o.u("propertyKey", 0);
        let property = u16::try_from(key).ok().and_then(property).map_or("", |property| property.0);
        // A custom property bound only back, as it is, to a number, a bool, a color or a string
        // of the view model is that Property: what keys it keys the Property.
        // (Not one that writes once (4): Rive's leaves the value to what else changes it.)
        if property == "propertyValue" && o.u("flags", 0) & 7 == 1 && self.converted(o) == Some(SAME) {
            let kinds = |(_, of): &(String, &str)| {
                matches!(
                    (class, *of),
                    ("CustomPropertyNumber", "number")
                        | ("CustomPropertyBoolean", "bool")
                        | ("CustomPropertyColor", "color")
                        | ("CustomPropertyString", "string")
                )
            };
            if let Some((name, kind)) = self.source(o).ok().filter(kinds) {
                // (Rive's bind writes the custom property's value to the view model as it starts:
                // the Property starts with it.)
                let of = &self.objects[to];
                if let Some(start) = of.get("propertyValue").and_then(|_| valued(kind, Some(of), 0)) {
                    self.starts.push((name.clone(), start));
                }
                // (One Property a custom property keys: a second it is bound back to is left.)
                if self.fed.insert(to, name).is_some() {
                    self.leave("custom properties bound back to two properties of the view model (the first is left as it is)");
                }
                return None;
            }
        }
        // (A round gradient's start bound would move its center and leave its radius. A stop's
        // color bound where keys fade its gradient: the Bind's every frame would undo them.)
        let round = class == "RadialGradient" && property.starts_with("start");
        if class == "GradientStop" && self.up[to].is_some_and(|gradient| self.moving.contains(&(gradient, 46))) {
            self.leave("binds of a stop's color where keys fade its gradient (they would undo the keys)");
            return None;
        }
        let Some((target, zuri, turn)) = self.keyed(to, property).filter(|_| !round) else {
            self.leave(&format!("binds of {class}'s {property}"));
            return None;
        };
        // (A Text's size bound: never to nothing, below; one the drawing sets in a group is
        // said where the binds are put in.)
        let text_size = class == "Text" && matches!(zuri, "width" | "height");
        let (flags, source, converted) = (o.u("flags", 0), self.source(o), self.converted(o));
        let why = match &source {
            Err(why) => why,
            _ if converted.is_none() => "binds through a converter that Zuri has no Bind for (a formula, a range, an interpolator and the like)",
            _ if o.get("converterId").is_some() && flags & 3 != 0 => "binds back through a converter",
            Ok(_) => "",
        };
        let Converted { mul: by, add: plus, not, text } = converted.unwrap_or(SAME);
        let fits = |kind: &str| match kind {
            _ if not => false,
            // (A number made a string, onto a text.)
            "number" if text.is_some() => zuri == "text",
            "number" => !matches!(turn, Turn::Color(_) | Turn::Outline) && zuri != "text",
            "color" => matches!(turn, Turn::Color(_)) && (by, plus) == (1.0, 0.0) && text.is_none(),
            "string" => zuri == "text" && (by, plus) == (1.0, 0.0) && text.as_ref().is_none_or(|text| !text.contains_key("trimZeros")),
            _ => false,
        };
        let Some((name, kind)) = source.ok().filter(|(_, kind)| why.is_empty() && fits(kind)) else {
            self.leave(if why.is_empty() { "binds of a view-model property to what is of another kind" } else { why });
            return None;
        };
        let mut bind = Map::from_iter([("type".to_string(), json!("Bind")), ("source".to_string(), json!(name)), ("property".to_string(), json!(zuri))]);
        // (Never nothing: Zuri's Text of no width or height has no box, Rive's an empty one.)
        if text_size {
            bind.insert("min".into(), json!(0.001));
        }
        // (Zuri's turn is in degrees, its dash offset the other way, a gradient's ends from
        // the artboard's corner, a range's end a hair on, a faded gradient's stop's color
        // its alpha times the fade: a value is turned on its way in.)
        let (mul, add) = match turn {
            Turn::Degrees => (180.0 / std::f64::consts::PI, 0.0),
            Turn::Color(fade) => (fade.clamp(0.0, 1.0), 0.0),
            Turn::Negated => (-1.0, 0.0),
            Turn::Moved(by) => (1.0, by),
            Turn::Nudged => (1.0, NUDGE),
            _ => (1.0, 0.0),
        };
        // (After what the converter does: times, plus, and how a string is written. A
        // string's own is only trimmed: Rive's makes a string of it as it is.)
        let (mul, add) = (mul * by, mul * plus + add);
        match text {
            Some(text) if kind == "number" => bind.extend(text),
            Some(text) if text.contains_key("trim") => drop(bind.insert("trim".into(), json!(true))),
            _ => {}
        }
        let direction = match flags & 3 {
            0 => None,
            1 => Some("toSource"),
            _ => Some("twoWay"),
        };
        if (mul, add) != (1.0, 0.0) {
            if direction.is_some() {
                self.leave(
                    "binds back from what Zuri has turned (a turn in degrees, a dash's offset, a gradient's end, a range's end, a faded gradient's stop)",
                );
                return None;
            }
            put(&mut bind, "mul", json!(mul), 1.0);
            put(&mut bind, "add", json!(add), 0.0);
        }
        bind.extend(direction.map(|direction| ("direction".to_string(), json!(direction))));
        // (Nor one that writes once: Rive's leaves the value to what else changes it.)
        if flags & 4 != 0 {
            self.leave("binds that write once (Zuri's writes every frame)");
        }
        // (Of what an animation keys, as Rive's: written when the Property changes, the keys
        // holding in between.)
        if direction.is_none() && self.moving.contains(&(to, key)) {
            bind.insert("whenChanged".into(), json!(true));
        }
        Some((target, J::Object(bind)))
    }
}

/// The names and the paths of names in the bytes of a file's manifest: sections, each its
/// number (names 0, paths 1) and its length; names, each a number and a string; paths,
/// each a number and its names' numbers. (What cannot be read is none.)
fn manifest(bytes: &[u8]) -> Manifest {
    let (mut names, mut paths, mut at) = (BTreeMap::new(), BTreeMap::new(), 0);
    while let (Some(section), Some(length)) = (varuint(bytes, &mut at), varuint(bytes, &mut at)) {
        let Some(within) = bytes.get(at..at.saturating_add(length as usize)) else { break };
        at += within.len();
        // (A section is read whole, to its last byte, or not at all, as Rive's is.)
        let read = || -> Option<Manifest> {
            let (mut found, mut on) = ((BTreeMap::new(), BTreeMap::new()), 0);
            for _ in 0..varuint(within, &mut on)? {
                let (id, n) = (varuint(within, &mut on)?, varuint(within, &mut on)? as usize);
                if section == 0 {
                    found.0.insert(id, String::from_utf8_lossy(within.get(on..on.checked_add(n)?)?).into_owned());
                    on += n;
                } else {
                    found.1.insert(id, (0..n).map(|_| varuint(within, &mut on)).collect::<Option<Vec<_>>>()?);
                }
            }
            (on == within.len()).then_some(found)
        };
        if let Some((more, ways)) = read().filter(|_| section < 2) {
            names.extend(more);
            paths.extend(ways);
        }
    }
    (names, paths)
}

/// The numbers in `bytes`, one after another (see `varuint`).
fn ids(bytes: &[u8]) -> Vec<u64> {
    let mut at = 0;
    std::iter::from_fn(|| varuint(bytes, &mut at)).collect()
}

/// Puts each of `binds` (by the name of what it binds) into what has that name in `o`,
/// taking it out of `binds`.
fn attach(o: &mut J, binds: &mut BTreeMap<String, Vec<J>>) {
    if let Some(found) = o.get("name").and_then(J::as_str).and_then(|name| binds.remove(name)) {
        if let Some(children) = o.as_object_mut().and_then(|o| o.entry("children").or_insert_with(|| json!([])).as_array_mut()) {
            children.extend(found);
        }
    }
    for child in o.get_mut("children").and_then(J::as_array_mut).into_iter().flatten() {
        attach(child, binds);
    }
}

/// How many nested artboards the artboard `at` comes to, and how deep they go, where
/// `edges` are each artboard's nested ones (an artboard, and how many copies of it);
/// `done` holds what is worked out, `on` those being looked at. Why where it breaks a bound.
fn bounded(
    at: usize,
    edges: &[Vec<(usize, usize)>],
    done: &mut [Option<(usize, usize)>],
    on: &mut [bool],
) -> std::result::Result<(usize, usize), &'static str> {
    if let Some(found) = done[at] {
        return Ok(found);
    }
    if on[at] {
        return Err("component lists of an artboard that holds them, itself or through others (it would never end)");
    }
    on[at] = true;
    let (mut size, mut deep) = (0usize, 0);
    for &(of, copies) in &edges[at] {
        let (more, under) = bounded(of, edges, done, on)?;
        (size, deep) = (size.saturating_add(copies.saturating_mul(more + 1)), deep.max(under + 1));
    }
    on[at] = false;
    if size > MAX_NESTED as usize {
        return Err("nested artboards past the 4096 that one instance may hold");
    }
    if deep > 8 {
        return Err("nested artboards more than 8 deep (Zuri makes none below that)");
    }
    done[at] = Some((size, deep));
    Ok((size, deep))
}

/// Takes the NestedArtboard called `name` out of what `o` holds, however deep.
fn detach(o: &mut J, name: &str) {
    if let Some(children) = o.get_mut("children").and_then(J::as_array_mut) {
        children.retain(|child| child["type"] != "NestedArtboard" || child.get("name").and_then(J::as_str) != Some(name));
        children.iter_mut().for_each(|child| detach(child, name));
    }
}

/// What the numbers in a state machine mean: the artboard's places, its animations
/// (name, seconds) and its events by where they are.
type Told<'a> = (&'a [usize], &'a [(String, f64)], &'a BTreeMap<usize, String>);

/// The value of a view-model property of `kind` that an instance's `value` holds, or the
/// kind's own where it holds none (an enum's within its `options`), with the key it goes
/// by (a string that begins with `#` is a `textValue`: a `value` that does is a color);
/// none of a kind without one (a trigger).
fn valued(kind: &str, value: Option<&Obj>, options: usize) -> Option<(&'static str, J)> {
    let color = |value: &Obj| if let Some(Val::Color(color)) = value.get("propertyValue") { *color } else { 0xff00_0000 };
    let text = value.and_then(|value| value.text("propertyValue")).unwrap_or_default();
    if kind == "string" && text.starts_with('#') {
        return Some(("textValue", json!(text)));
    }
    Some((
        "value",
        match kind {
            "number" => num(value.map_or(0.0, |value| value.f("propertyValue", 0.0))),
            "bool" => json!(value.is_some_and(|value| value.u("propertyValue", 0) != 0)),
            "string" => json!(text),
            "color" => hex(value.map_or(0xff00_0000, color), 1.0),
            "enum" => json!(value.map_or(0, |value| value.u("propertyValue", 0)).min(options as u64 - 1)),
            _ => return None,
        },
    ))
}

/// The key of the property `k` of the view model that is its artboard's view model's property `n`
/// (above any property's own number).
fn flat(n: u64, k: u64) -> u64 {
    // (A number no property has is a key none has.)
    if n < 0xffff {
        (n + 1) << 32 | k
    } else {
        u64::MAX
    }
}

/// The key of the property `j` of the view model that is the property `k` of the one that is
/// the artboard's view model's property `n`: two levels down (in `flat`'s, above its own).
fn flat2(n: u64, k: u64, j: u64) -> u64 {
    flat(n, (k + 1) << 16 | j)
}

/// The key of the property `i` of the view model that is `flat2(n, k, j)`: three levels down (in
/// `flat`'s, with its top bit, which `flat2`'s `k` under 32,767 leaves clear; and not the next,
/// `flat4`'s, with `k` under 16,383).
// ponytail: on a path three levels down, `j` and `i` are under 255; a map of its own past that.
fn flat3(n: u64, k: u64, j: u64, i: u64) -> u64 {
    flat(n, 1 << 31 | (k + 1) << 16 | (j + 1) << 8 | i)
}

/// The key of the property `h` of the view model that is `flat3(n, k, j, i)`: four levels down
/// (in `flat`'s, with its two top bits).
// ponytail: on a path four levels down, `k` is under 255, `j` and `i` under 127 and `h` under 256;
// a map of its own past that.
fn flat4(n: u64, k: u64, j: u64, i: u64, h: u64) -> u64 {
    flat(n, 3 << 30 | (k + 1) << 22 | (j + 1) << 15 | (i + 1) << 8 | h)
}

/// The key of the property a path of numbers in the artboard's view model names, where a key has
/// room for it: its own (`n`), to four levels down (`flat4`).
fn below(path: &[u64]) -> Option<u64> {
    match *path {
        [n] => Some(n),
        // ponytail: keys of one level down are kept apart from a host's by the number of the
        // property, under 65,535; a map of its own for each if a view model ever has more.
        [n, k] if n < 0xffff => Some(flat(n, k)),
        [n, k, j] if k < 0x7fff && j < 0xffff => Some(flat2(n, k, j)),
        [n, k, j, i] if k < 0x3fff && j < 0xff && i < 0xff => Some(flat3(n, k, j, i)),
        [n, k, j, i, h] if k < 0xff && j < 0x7f && i < 0x7f && h < 0x100 => Some(flat4(n, k, j, i, h)),
        _ => None,
    }
}

/// How far down a key of the artboard's own view model is: 0 its own property, to 4 (`flat4`).
fn depth(key: u64) -> u64 {
    match key & 0xffff_ffff {
        _ if key >> 32 == 0 => 0,
        low if low < 0x1_0000 => 1,
        low if low < 1 << 31 => 2,
        low if low < 3 << 30 => 3,
        _ => 4,
    }
}

/// The key of the property `at` of a host's view model `model` (above `flat`'s).
fn above(model: u64, at: u64) -> u64 {
    // (As `flat`'s. A file may name any number, and one with no room would be another's key.)
    if model < 0xffff && at < 1 << 48 {
        (model + 1) << 48 | at
    } else {
        u64::MAX
    }
}

/// Said of what a transition does as it ends (Rive's), where it takes time: Zuri's Actions and
/// `emit` are done as it starts.
const AT_END: &str = "what a transition does as it ends, where it takes time (it is done as it starts)";

/// What the listener action `does` does to the input `known` it names, as a Listener's or an
/// Action's fields: none for what is no change of an input (of the machine, or the Property a
/// nested artboard's is fed by: `Riv::known`).
fn changed(does: &Obj, known: Option<(String, &'static str)>) -> Vec<(&'static str, J)> {
    match (does.name(), known) {
        ("ListenerBoolChange", Some((input, "StateMachineBool"))) if does.u("value", 1) == 2 => vec![("input", json!(input)), ("action", json!("toggle"))],
        ("ListenerBoolChange", Some((input, "StateMachineBool"))) => {
            vec![("input", json!(input)), ("action", json!("set")), ("value", json!(does.u("value", 1)))]
        }
        ("ListenerNumberChange", Some((input, "StateMachineNumber"))) => {
            vec![("input", json!(input)), ("action", json!("set")), ("value", num(does.f("value", 0.0)))]
        }
        ("ListenerTriggerChange", Some((input, "StateMachineTrigger"))) => vec![("input", json!(input)), ("action", json!("fire"))],
        _ => vec![],
    }
}

/// The object the id `id` of `of` names: a place among `places`.
fn place_of(of: &Obj, id: &str, places: &[usize]) -> Option<usize> {
    of.get(id).and_then(|_| places.get(of.u(id, 0) as usize)).copied()
}

/// An object of a state machine, and the objects that are its own: they follow it in
/// the file. A machine's are its inputs, layers and listeners; a layer's its states; a
/// state's its transitions and what it blends; a transition's its conditions; a
/// listener's what it does.
struct Part {
    at: usize,
    parts: Vec<Part>,
}

/// The state machines of the artboard whose places are `places` and whose objects go on
/// to `end`.
fn machines(objects: &[Obj], places: &[usize], end: usize) -> Vec<Part> {
    // What is open, each with how deep it is: an object is of the last one that is one
    // less deep than it.
    let (mut open, mut done): (Vec<(usize, Part)>, Vec<Part>) = (Vec::new(), Vec::new());
    let close = |open: &mut Vec<(usize, Part)>, done: &mut Vec<Part>, deep: usize| {
        while let Some((_, part)) = open.pop_if(|last| last.0 >= deep) {
            match open.last_mut() {
                Some(above) => above.1.parts.push(part),
                None => done.push(part),
            }
        }
    };
    for (at, o) in objects.iter().enumerate().take(end).skip(places[0]) {
        let name = o.name();
        let deep = match name {
            "StateMachine" => 0,
            // An event that is fired is the transition's it comes after, or the state's.
            // (What a state blends has none: after it, the state's.)
            _ if name.starts_with("StateMachineFire") => match open.last() {
                Some(last) if last.0 >= 4 || (last.0 == 3 && objects[last.1.at].name().ends_with("Transition")) => 4,
                _ => 3,
            },
            // (An input, a layer, a listener.)
            _ if name.starts_with("StateMachine") => 1,
            _ if name.ends_with("Transition") || name.starts_with("BlendAnimation") || matches!(name, "KeyboardInput" | "GamepadInput") => 3,
            // (A listener's action may be a transition's or a state's instead, as its flags'
            // bits 1 and 2 say: `ListenerAction::parentKind`, 1 and 2.)
            _ if (name.starts_with("Listener") || name.starts_with("FocusAction")) && (o.u("flags", 0) >> 1 & 3) == 1 => 4,
            _ if (name.starts_with("Listener") || name.starts_with("FocusAction")) && (o.u("flags", 0) >> 1 & 3) == 2 => 3,
            // (A transition's change of a view model: before it, the property it holds, and
            // after that the property's binds, a step deeper.)
            _ if name.starts_with("Bindable")
                && open.iter().any(|(deep, part)| *deep == 3 && objects[part.at].name().ends_with("Transition"))
                && objects[at + 1..end]
                    .iter()
                    .find(|o| !o.name().starts_with("DataBind"))
                    .is_some_and(|o| o.name() == "ListenerViewModelChange" && (o.u("flags", 0) >> 1 & 3) == 1) =>
            {
                4
            }
            // (Every kind of state, known here or not: a transition counts them.)
            // (A listener's actions: its changes, and what it does to the focus.)
            _ if name.ends_with("State") || name.starts_with("BlendState") || name.starts_with("Listener") || name.starts_with("FocusAction") => 2,
            _ if name.ends_with("Condition") => 4,
            // (What a condition on a view model compares: each side a comparator, after the
            // property it reads and the bind of that, where it reads one.)
            _ if (name.starts_with("Bindable") || name.starts_with("DataBind") || name.ends_with("Comparator"))
                && open.last().is_some_and(|last| last.0 >= 4) =>
            {
                5
            }
            // (What a listener changes a view model by: before the change, the property it
            // holds and that property's binds.)
            _ if (name.starts_with("Bindable") || name.starts_with("DataBind"))
                && open.iter().any(|(deep, part)| *deep == 1 && objects[part.at].name().starts_with("StateMachineListener")) =>
            {
                2
            }
            _ => continue,
        };
        close(&mut open, &mut done, deep);
        if deep == 0 || open.last().is_some_and(|last| last.0 + 1 == deep) {
            open.push((deep, Part { at, parts: Vec::new() }));
        }
    }
    close(&mut open, &mut done, 0);
    done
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
            "KeyedProperty" if open => {
                let key = o.u("propertyKey", 0);
                // (Four classes have an `x` and a `y`, each its own: a key of one's is none of another's.)
                let its = |at: &usize| match (key, objects[*at].name()) {
                    (13 | 14, name) => name != "Joystick",
                    (24 | 25, name) => name.ends_with("Vertex"),
                    (90 | 91, name) => name == "RootBone",
                    (299 | 300, name) => name == "Joystick",
                    _ => true,
                };
                anims.last_mut().into_iter().for_each(|anim| anim.tracks.push((on.filter(its), key, Vec::new())));
            }
            name if open && name.starts_with("KeyFrame") => {
                anims.last_mut().and_then(|anim| anim.tracks.last_mut()).into_iter().for_each(|track| track.2.push(i))
            }
            _ => {}
        }
    }
    anims
}

/// A Rive key code (GLFW's) by the name the web's `KeyboardEvent.key` gives it, which Zuri's
/// keys have: the character a key types without Shift, or the key's own name.
// ponytail: Rive matches the key, the web names what it types: with Caps Lock on, `a` is "A"
// there, and the keypad's digits are "End" and the rest with Num Lock off; a host that names
// keys by code, or a key Listener that takes either case, if that comes up.
fn key_name(code: u64) -> Option<String> {
    let named = |names: &[&str], from: u64| names.get((code - from) as usize).map(|name| name.to_string());
    match code {
        32 | 39 | 44..=57 | 59 | 61 | 91..=93 | 96 => Some(char::from(code as u8).to_string()),
        65..=90 => Some(char::from(code as u8 + 32).to_string()),
        256..=261 => named(&["Escape", "Enter", "Tab", "Backspace", "Insert", "Delete"], 256),
        262..=269 => named(&["ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp", "PageUp", "PageDown", "Home", "End"], 262),
        280..=284 => named(&["CapsLock", "ScrollLock", "NumLock", "PrintScreen", "Pause"], 280),
        290..=313 => Some(format!("F{}", code - 289)),
        320..=329 => Some(char::from((code - 320) as u8 + b'0').to_string()),
        330..=336 => named(&[".", "/", "*", "-", "+", "Enter", "="], 330),
        340..=348 => named(&["Shift", "Control", "Alt", "Meta", "Shift", "Control", "Alt", "Meta", "ContextMenu"], 340),
        _ => None,
    }
}

/// A Rive file as a Zuri document, and what of it was not imported; with `rive_blend`, its
/// blend states blend as Rive's do.
pub fn riv(data: &[u8], rive_blend: bool) -> Result<(J, Vec<String>)> {
    let objects = read(data)?;
    // An id is a place in the list of its artboard's objects: the artboard is 0, and
    // after it every Component, interpolator and user input takes the next place, in
    // the order of the file. So does an object of a kind that is not known, which holds
    // its place for the ids after it.
    // ponytail: once an artboard's animations begin, an unknown object is taken for one
    // of theirs (a key, a state), which has no place: rive-runtime asks the importers
    // that are open, and this is where they open.
    let (mut boards, mut animated, mut strangers): (Vec<Vec<usize>>, bool, usize) = (Vec::new(), false, 0);
    for (i, o) in objects.iter().enumerate() {
        let (name, takes) = class(o.ty).map_or(("", !animated), |c| (c.0, c.1 > 0));
        if name == "Artboard" {
            boards.push(vec![i]);
            animated = false;
            continue;
        }
        animated |= matches!(name, "LinearAnimation" | "StateMachine");
        // (Before the artboards are the file's assets, which an Image names by number.)
        strangers += usize::from(name.is_empty() && boards.is_empty());
        // (An input of a script has a place only where its owner has one: its parent is then not 0.)
        if let Some(places) = boards.last_mut().filter(|_| takes && !(name.starts_with("ScriptInput") && o.u("parentId", 0) == 0)) {
            places.push(i);
        }
    }
    if boards.is_empty() {
        return Err(Error("this .riv has no artboard".into()));
    }
    // The file's view models, each with its properties (a property is a number among its
    // view model's), and its enums, each with its values (an enum is a number among the
    // file's). And of each view model its first instance, of those before the artboards:
    // what Rive binds an artboard to when nothing else is said (`File::
    // createDefaultViewModelInstance`), each of its values by the property's number.
    let (mut models, mut enums): (Vec<Vec<usize>>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
    // (All of each view model's instances, in order, and each instance's values; a list's
    // value is followed by its items, each an instance of a view model, by its number.)
    let (mut instances, mut values, mut items): Vms = Default::default();
    let (mut instance, mut list) = (None, None);
    let before = boards[0][0];
    for (at, o) in objects.iter().enumerate() {
        match o.name() {
            "ViewModel" => models.push(Vec::new()),
            "DataEnumCustom" | "DataEnum" => enums.push(Vec::new()),
            "DataEnumValue" => enums.last_mut().into_iter().for_each(|values| values.push(at)),
            name if name.starts_with("ViewModelProperty") => models.last_mut().into_iter().for_each(|model| model.push(at)),
            "ViewModelInstance" if at < before => {
                instances.entry(o.u("viewModelId", 0)).or_default().push(at);
                instance = Some(at);
            }
            name if at < before && (KINDS.iter().any(|kind| kind.1 == name) || name == "ViewModelInstanceList" || name == "ViewModelInstanceViewModel") => {
                if let Some(instance) = instance {
                    values.entry(instance).or_default().insert(o.u("viewModelPropertyId", 0), at);
                }
                list = (name == "ViewModelInstanceList").then_some(at).or(list);
            }
            "ViewModelInstanceListItem" if at < before => {
                if let Some(list) = list {
                    items.entry(list).or_default().push((o.u("viewModelId", 0), o.u("viewModelInstanceId", 0)));
                }
            }
            _ => {}
        }
    }

    // What is inside what, asked once every place is known: a file may have what holds
    // an object after it. A Component that does not say is the artboard's own.
    let (mut inside, mut up) = (vec![Vec::new(); objects.len()], vec![None; objects.len()]);
    let mut switched = BTreeSet::new();
    let mut lost = 0;
    for (n, places) in boards.iter().enumerate() {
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
        let (mut reached, mut open) = (BTreeSet::new(), vec![(places[0], 0)]);
        while let Some((i, deep)) = open.pop() {
            if deep > DEEPEST {
                return Err(Error(format!("this .riv has groups more than {DEEPEST} deep")));
            }
            reached.insert(i);
            let (more, bone) =
                (if matches!(objects[i].name(), "Shape" | "Image" | "Text" | "NestedArtboard") { 2 } else { 1 }, objects[i].name().ends_with("Bone"));
            open.extend(inside[i].iter().map(|child| (*child, deep + more + usize::from(bone && objects[*child].name() == "RootBone"))));
        }
        lost += linked + 1 - reached.len();
        // (It is in nothing then: what holds itself has no end, going up.)
        for &i in places.iter().filter(|i| !reached.contains(i)) {
            up[i] = None;
        }
        // (A Solo whose shown group is keyed (296) shows each in turn: it holds all of them,
        // and Zuri's `solo` says which.)
        let end = boards.get(n + 1).map_or(objects.len(), |next| next[0]);
        switched.extend(
            animations(&objects, places, end)
                .iter()
                .flat_map(|anim| &anim.tracks)
                .filter(|track| track.1 == 296)
                .filter_map(|track| track.0)
                .filter(|at| objects[*at].name() == "Solo"),
        );
        for &i in places {
            // A Solo shows one of what it holds, and nothing where that is none of them.
            if objects[i].name() == "Solo" && !switched.contains(&i) {
                let shown = places.get(objects[i].u("activeComponentId", 0) as usize);
                for child in std::mem::take(&mut inside[i]) {
                    // (What clips it and what constrains it are not among what it chooses from.)
                    if Some(&child) == shown
                        || matches!(objects[child].name(), "ClippingShape" | "FocusData" | "DrawRules")
                        || objects[child].name().ends_with("Constraint")
                    {
                        inside[i].push(child);
                    } else {
                        up[child] = None;
                    }
                }
            }
        }
    }
    let mut r = Riv {
        objects: &objects,
        rive_blend,
        tinting: BTreeSet::new(),
        starts: Vec::new(),
        carried: BTreeMap::new(),
        driven: BTreeSet::new(),
        grouped_texts: BTreeSet::new(),
        started: BTreeSet::new(),
        inside,
        left: BTreeMap::new(),
        stack: Vec::new(),
        up,
        names: BTreeMap::new(),
        made: BTreeSet::new(),
        sources: BTreeMap::new(),
        whole: BTreeSet::new(),
        bent: BTreeMap::new(),
        tendons: BTreeMap::new(),
        baked: BTreeSet::new(),
        moving: BTreeSet::new(),
        placed: BTreeSet::new(),
        shares: SHARES,
        copies: COPIES,
        still: None,
        assets: (0..objects.len()).filter(|at| ASSETS.contains(&objects[*at].ty)).collect(),
        pictures: BTreeMap::new(),
        named: Names::default(),
        styled: BTreeMap::new(),
        ranged: BTreeMap::new(),
        nests: BTreeMap::new(),
        fed: BTreeMap::new(),
        shared: BTreeSet::new(),
        paced: BTreeMap::new(),
        also: BTreeMap::new(),
        nested: Vec::new(),
        aside: BTreeMap::new(),
        aims: BTreeMap::new(),
        bars: BTreeMap::new(),
        boxes: BTreeMap::new(),
        boxed: BTreeSet::new(),
        wrapped: BTreeSet::new(),
        model: (None, BTreeMap::new(), BTreeMap::new()),
        places: Vec::new(),
        boards: Vec::new(),
        vms: (instances, values, items),
        lists: BTreeMap::new(),
        listed: Vec::new(),
        boarded: Vec::new(),
        properties: BTreeMap::new(),
        inputs: BTreeMap::new(),
        making: (0, 0),
        switched,
        solos: BTreeMap::new(),
        composes: {
            let mut at = 4;
            (varuint(data, &mut at), varuint(data, &mut at)) >= (Some(7), Some(3))
        },
        manifest: objects
            .windows(2)
            .find(|pair| pair[0].name() == "ManifestAsset" && pair[1].name() == "FileAssetContents")
            .and_then(|pair| if let Some(Val::Bytes(bytes)) = pair[1].get("bytes") { Some(manifest(bytes)) } else { None })
            .unwrap_or_default(),
        converters: {
            let (mut list, mut items, mut group) = (Vec::new(), BTreeMap::<usize, Vec<u64>>::new(), None);
            for (at, o) in objects.iter().enumerate() {
                match o.name() {
                    "DataConverterGroupItem" => items.entry(group.unwrap_or(usize::MAX)).or_default().push(o.u("converterId", u64::MAX)),
                    name if name.starts_with("DataConverter") || name == "ScriptedDataConverter" => {
                        list.push(at);
                        group = (name == "DataConverterGroup").then_some(at).or(group);
                    }
                    _ => {}
                }
            }
            (list, items)
        },
    };
    let mut room = OUTLINES;
    if lost > 0 {
        r.left.insert("objects that nothing of their artboard holds".into(), lost);
    }
    // Each artboard by its name (Zuri's are told apart by name), with its animations
    // and its state machines, each by a name of its own among those of its artboard: a
    // nested artboard is of one by number, and plays one of these by number.
    let (mut names, clashes) = (Names::default(), Cell::new(0));
    let titled = |(n, places): (usize, &Vec<usize>)| {
        let end = boards.get(n + 1).map_or(objects.len(), |next| next[0]);
        let (anims, parts) = (animations(&objects, places, end), machines(&objects, places, end));
        let name = names.give(&r.called(places[0]).unwrap_or_else(|| "Artboard".into()), &|_| true);
        let (mut called, mut playing) = (Names::default(), Names::default());
        // (Zuri looks for what a nested artboard plays among the state machines first:
        // an animation is not called what one of those is.)
        let machines: Vec<String> = parts.iter().map(|part| called.give(&r.called(part.at).unwrap_or_else(|| "State Machine".into()), &|_| true)).collect();
        let taken = |name: &str| machines.iter().any(|machine| machine == name);
        let animation = |anim: &Anim| {
            let wanted = r.called(anim.at).unwrap_or_else(|| "Animation".into());
            clashes.set(clashes.get() + usize::from(taken(&wanted)));
            playing.give(&wanted, &|name| !taken(name))
        };
        let animated: Vec<String> = anims.iter().map(animation).collect();
        (name, anims, parts, machines, animated)
    };
    let titles: Vec<_> = boards.iter().enumerate().map(titled).collect();
    if clashes.get() > 0 {
        r.left.insert("animations called what a state machine of their artboard is (they have a number after it)".into(), clashes.get());
    }
    // The values given to the inputs of nested artboards, to be Starts once those inputs
    // have names: (the artboard, the nest in it, the artboard nested, its machine by
    // number, the input by number, the value).
    let mut given = Vec::new();
    // The nested artboards of each artboard, each with the artboard it is of. One that
    // is of an artboard that holds it, itself or through others, cannot be made; nor
    // can more than `MAX_NESTED` be in one, at every level together. So an artboard is
    // looked at after all it nests (`open`: those that are being, each with how many
    // of its nests are gone through), and how many it comes to is counted (`size`);
    // one that comes up while it is being looked at holds itself.
    let nest_of = |at: &usize| (*at, objects[*at].get("artboardId").map(|_| objects[*at].u("artboardId", 0) as usize).filter(|of| *of < boards.len()));
    // (One that is hidden, or in what a Solo does not show, is not in the document:
    // nothing is said of it.)
    let nested =
        |places: &[usize], at: &usize| objects[*at].name() == "NestedArtboard" && objects[*at].u("drawableFlags", 0) & 1 == 0 && r.reaches(*at, places[0]);
    let held: Vec<Vec<_>> = boards.iter().map(|places| places.iter().filter(|at| nested(places, at)).map(nest_of).collect()).collect();
    // (`tall`: how many deep its nested artboards go. Zuri makes none below the eighth.)
    let (mut size, mut on, mut tall): (Vec<Option<usize>>, Vec<bool>, Vec<usize>) =
        (vec![None; boards.len()], vec![false; boards.len()], vec![0; boards.len()]);
    for start in 0..boards.len() {
        let mut open = if on[start] { vec![] } else { vec![(start, 0)] };
        while let Some(top) = open.last_mut() {
            let board = top.0;
            on[board] = true;
            if let Some(&(_, of)) = held[board].get(top.1) {
                top.1 += 1;
                open.extend(of.filter(|of| !on[*of]).map(|of| (of, 0)));
                continue;
            }
            open.pop();
            let mut sum = 0;
            for &(nest, of) in &held[board] {
                // (One of none draws nothing, in Rive's as in Zuri's: unsaid. One that a view model's
                // artboard is bound to has that bind said.)
                let Some(of) = of else {
                    if objects[nest].get("artboardId").is_some() {
                        r.leave("nested artboards of no artboard of the file");
                    }
                    continue;
                };
                let Some(more) = size[of].map(|size| size + 1) else {
                    r.leave("nested artboards of an artboard that holds them (it would never end)");
                    continue;
                };
                if sum + more > MAX_NESTED as usize {
                    r.leave("nested artboards past the 4096 that one instance may hold");
                    continue;
                }
                if tall[of] >= 8 {
                    r.leave("nested artboards more than 8 deep (Zuri makes none below that)");
                    continue;
                }
                (sum, tall[board]) = (sum + more, tall[board].max(tall[of] + 1));
                let (inner, to) = (&objects[boards[of][0]], &titles[of]);
                let mut o = Map::from_iter([("artboard".to_string(), json!(to.0))]);
                // What it plays: a state machine or an animation of its artboard, by number. (An
                // animation that is playing, or that its host keys to play; else one that is
                // not, which Rive's holds at its first frame: Zuri's plays it at a speed of 0.)
                let keyed = |play: usize| titles[board].1.iter().flat_map(|anim| &anim.tracks).any(|track| track.0 == Some(play) && track.1 == 201);
                let still = |play: &usize| {
                    let from = &objects[*play];
                    from.name() == "NestedSimpleAnimation" && from.u("isPlaying", 0) == 0 && !keyed(*play) && from.f("mix", 1.0) != 0.0
                };
                let named = |play: &usize| {
                    let by = objects[*play].get("animationId").map(|_| objects[*play].u("animationId", 0) as usize)?;
                    match objects[*play].name() {
                        "NestedStateMachine" => Some((*play, to.3.get(by)?)),
                        "NestedSimpleAnimation" => Some((*play, to.4.get(by)?)),
                        _ => None,
                    }
                };
                let said = r.inside[nest].iter().filter_map(named).filter(|(play, _)| {
                    let from = &objects[*play];
                    from.name() == "NestedStateMachine" || from.u("isPlaying", 0) != 0 || keyed(*play)
                });
                // (The first that is said is its `play`, each animation after it a Play laid over it
                // in Rive's order; where the first is an animation too, each is a Play, at its own
                // speed: the nested artboard's `speed` would be all of theirs. A state machine past
                // the first is left.)
                let said: Vec<(usize, String)> = said.map(|(play, name)| (play, name.clone())).collect();
                // (Of animations and a state machine, the machine is its `play`, which has no speed:
                // Rive's lays an animation before it under it, Zuri's Plays over it, said.)
                let all = said.len() > 1 && objects[said[0].0].name() == "NestedSimpleAnimation";
                let machine = said.iter().position(|(play, _)| objects[*play].name() == "NestedStateMachine").filter(|_| all);
                let (plays, rest) = match (said.split_first(), machine) {
                    (Some((first, rest)), _) if !all => (Some(first.clone()), rest.to_vec()),
                    (_, Some(at)) => {
                        r.leave("animations a nested artboard plays before its state machine (Zuri lays them over it)");
                        (Some(said[at].clone()), [&said[..at], &said[at + 1..]].concat())
                    }
                    _ => (None, said.clone()),
                };
                let mut also = Vec::new();
                for (play, name) in rest {
                    if objects[play].name() != "NestedSimpleAnimation" {
                        r.leave("nested artboards that play a state machine past the first thing they play");
                        continue;
                    }
                    let (pace, playing) = (objects[play].f("speed", 1.0), objects[play].u("isPlaying", 0) != 0);
                    if objects[play].f("mix", 1.0) != 1.0 {
                        r.leave("the mix of an animation that a nested artboard plays");
                    }
                    r.paced.insert(play, (play, pace, !playing && !keyed(play)));
                    also.push((play, name, if playing { pace } else { 0.0 }));
                }
                r.also.insert(nest, also);
                let mut held = r.inside[nest].iter().copied().filter(still);
                let (held, more) = (held.next(), held.next().is_some());
                if !said.is_empty() && held.is_some() {
                    r.leave("animations of a nested artboard that are not playing, beside one that is (Rive holds the first frame of one under it)");
                } else if more {
                    r.leave("animations of a nested artboard that are not playing, more than one (Rive holds the first frame of each: the first is held)");
                }
                let plays = plays.or_else(|| held.as_ref().and_then(named).filter(|_| said.is_empty()).map(|(play, name)| (play, name.clone())));
                if let Some(&(play, _)) = plays.as_ref().filter(|(play, _)| objects[*play].name() == "NestedSimpleAnimation") {
                    let (pace, playing) = (objects[play].f("speed", 1.0), objects[play].u("isPlaying", 0) != 0);
                    // (`held`: not playing, and nothing keys it to play.)
                    if objects[play].f("mix", 1.0) != 1.0 {
                        r.leave("the mix of an animation that a nested artboard plays");
                    }
                    if pace < 0.0 && (playing || keyed(play)) {
                        r.leave("animations that a nested artboard plays backwards (they stand still)");
                    }
                    put(&mut o, "speed", num(if playing { pace } else { 0.0 }), 1.0);
                    r.paced.insert(play, (nest, pace, !playing && !keyed(play)));
                }
                // (Where nothing is said to play, Rive's plays nothing: `""` is Zuri's nothing.)
                o.insert("play".into(), json!(plays.as_ref().map_or("", |(_, name)| name.as_str())));
                let remapped = r.inside[nest].iter().any(|play| objects[*play].name() == "NestedRemapAnimation" && objects[*play].f("mix", 1.0) != 0.0);
                if plays.is_none() && said.is_empty() && remapped {
                    r.leave("animations of a nested artboard at a time that is remapped (Rive shows that frame: it stands as its artboard has it)");
                }
                // (An input of the nested artboard that is given a value here, by its number in
                // the machine that holds it: a Start, once that input has its name.)
                for play in r.inside[nest].clone().into_iter().filter(|play| objects[*play].name() == "NestedStateMachine") {
                    // (And one keyed, which has a value if not at rest: `fed`.)
                    for input in
                        r.inside[play].clone().into_iter().filter(|input| matches!(objects[*input].name(), "NestedNumber" | "NestedBool" | "NestedTrigger"))
                    {
                        let (of_input, value) = (&objects[input], objects[input].u("nestedValue", 0));
                        let value = if of_input.name() == "NestedBool" { json!(value != 0) } else { num(of_input.f("nestedValue", 0.0)) };
                        let said = of_input.get("nestedValue").is_some();
                        given.push((
                            board,
                            nest,
                            of,
                            objects[play].u("animationId", 0) as usize,
                            of_input.u("inputId", 0),
                            of_input.name(),
                            value,
                            input,
                            said,
                        ));
                    }
                }
                // Rive puts the nested artboard's origin where the NestedArtboard is, Zuri its
                // corner: it is that far off, in a group that is where the NestedArtboard is.
                let off = (-inner.f("originX", 0.0) * inner.f("width", 0.0), -inner.f("originY", 0.0) * inner.f("height", 0.0));
                put(&mut o, "x", num(off.0), 0.0);
                put(&mut o, "y", num(off.1), 0.0);
                r.nests.insert(nest, (o, off != (0.0, 0.0)));
            }
            size[board] = Some(sum);
        }
    }
    r.nested = held.iter().map(|nests| nests.iter().filter(|nest| r.nests.contains_key(&nest.0)).filter_map(|nest| nest.1).collect()).collect();
    // An artboard of no view model of its own reads its host's (Rive's data context): the one
    // all its binds that read by place read, where they read any (bound in both ways: `shared`).
    // (The binds of the artboard `n`: the objects after it, to the next.)
    let binds = |n: usize| {
        let end = boards.get(n + 1).map_or(objects.len(), |next| next[0]);
        objects[boards[n][0] + 1..end].iter().filter(|o| o.name().starts_with("DataBind"))
    };
    let mut model_of: Vec<Option<u64>> = (0..boards.len())
        .map(|n| {
            let from = &objects[boards[n][0]];
            let mut read = binds(n).filter(|o| o.u("flags", 0) & 16 == 0).filter_map(|o| {
                let Some(Val::Bytes(bytes)) = o.get("sourcePathIds") else { return None };
                ids(bytes).first().copied()
            });
            let model = match from.get("viewModelId") {
                Some(_) => from.u("viewModelId", 0),
                None => read.next().filter(|first| read.all(|of| of == *first))?,
            };
            ((model as usize) < models.len()).then_some(model)
        })
        .collect();
    // (Else, where it has no view model and reads none by place, the one the artboards that nest
    // it are of, where they agree, by what hands theirs down (made, not bound by a path of its
    // own): so through one that reads nothing itself to one that reads by name below it.)
    // ponytail: a round for each level of nesting, of which Zuri makes 8; till nothing changes
    // if that limit goes.
    let free: Vec<bool> =
        (0..boards.len()).map(|n| objects[boards[n][0]].get("viewModelId").is_none() && !binds(n).any(|o| o.u("flags", 0) & 16 == 0)).collect();
    // (What a made nest hands down: its host's view model; or, bound by a path to a property of
    // that which is a view model, that view model.)
    // (And the number of that property among the host's.)
    let nested_model = |host_model: Option<u64>, nest: usize| -> Option<(u64, u64)> {
        let Some(Val::Bytes(bytes)) = objects[nest].get("dataBindPathIds") else { return None };
        let [model, n] = ids(bytes)[..] else { return None };
        let at = *models.get(model as usize)?.get(n as usize).filter(|_| Some(model) == host_model)?;
        (objects[at].name() == "ViewModelPropertyViewModel").then(|| (objects[at].u("viewModelReferenceId", 0), n))
    };
    let handed = |host_model: Option<u64>, nest: usize| -> Option<Option<u64>> {
        match objects[nest].get("dataBindPathIds") {
            _ if !r.nests.contains_key(&nest) => None,
            None => Some(host_model),
            Some(_) => nested_model(host_model, nest).map(|(model, _)| Some(model)),
        }
    };
    // (And only where it, or what it nests, reads by name: one that reads nothing needs none.)
    let mut wants: Vec<bool> = (0..boards.len()).map(|n| binds(n).any(|o| o.u("flags", 0) & 16 != 0)).collect();
    for _ in 0..8 {
        for host in 0..boards.len() {
            wants[host] |= held[host].iter().any(|nest| nest.1.is_some_and(|of| wants[of]));
        }
    }
    for _ in 0..8 {
        for of in (0..boards.len()).filter(|of| wants[*of]) {
            let handing: Vec<Option<u64>> = held
                .iter()
                .enumerate()
                .flat_map(|(host, nests)| nests.iter().filter(move |nest| nest.1 == Some(of)).map(move |nest| (host, nest.0)))
                .filter_map(|(host, nest)| handed(model_of[host], nest))
                .collect();
            if let (true, None, Some(Some(first))) = (free[of], model_of[of], handing.first().copied()) {
                model_of[of] = handing.iter().all(|model| *model == Some(first)).then_some(first);
            }
        }
    }
    // Of each artboard, what it reads of its hosts' view models that its own has not, by name or
    // by place: the host's view model, the property's number, and its name.
    let named_in = |model: u64| models.get(model as usize).into_iter().flatten().enumerate().map(|(n, at)| (n as u64, r.called(*at).unwrap_or_default()));
    let outer: Vec<Vec<(u64, u64, String, bool)>> = (0..boards.len())
        .map(|of| {
            let hosts: BTreeSet<u64> = held
                .iter()
                .enumerate()
                .filter(|(_, nests)| nests.iter().any(|nest| nest.1 == Some(of) && r.nests.contains_key(&nest.0)))
                .filter_map(|(host, _)| model_of[host])
                .collect();
            // (What its own view model has, `known` keeps for it: only the first of each name.)
            binds(of)
                .filter_map(|o| {
                    let Some(Val::Bytes(bytes)) = o.get("sourcePathIds") else { return None };
                    match (&ids(bytes)[..], o.u("flags", 0) & 16 != 0) {
                        (&[id], true) => match r.manifest.1.get(&id).map(Vec::as_slice) {
                            Some([name]) => {
                                let name = r.manifest.0.get(name).cloned().unwrap_or_default();
                                hosts.iter().find_map(|host| named_in(*host).find(|(_, of)| *of == name).map(|(at, _)| (*host, at, name.clone(), true)))
                            }
                            _ => None,
                        },
                        (&[host, at], false) if hosts.contains(&host) => named_in(host).find(|(n, _)| *n == at).map(|(_, name)| (host, at, name, false)),
                        _ => None,
                    }
                })
                .collect()
        })
        .collect();
    let (mut children, mut used) = (Vec::new(), BTreeSet::new());
    r.boards = boards.clone();
    r.boarded = boards
        .iter()
        .zip(&titles)
        .map(|(places, title)| {
            let from = &objects[places[0]];
            let style = place_of(from, "styleId", places).map(|at| &objects[at]);
            let hugs = style.is_some_and(|style| style.u("layoutWidthScaleType", 0) == 2 || style.u("layoutHeightScaleType", 0) == 2);
            (title.0.clone(), from.get("viewModelId").map(|_| from.u("viewModelId", 0)), hugs)
        })
        .collect();
    for (board, (places, (name, anims, parts, machines, animated))) in boards.iter().zip(&titles).enumerate() {
        r.places = places.clone();
        r.making = (board, 0);
        let (i, from) = (places[0], &objects[places[0]]);
        // What an animation keys is found by its name, which no other object of the
        // artboard may have: the file's name where that is so, or that and a number.
        let mut heard: BTreeMap<String, usize> = BTreeMap::new();
        // (A state machine is found by its name too, among the same names; and a Layer and
        // the view model have names there.)
        let layers =
            parts.iter().flat_map(|part| &part.parts).filter(|layer| objects[layer.at].name() == "StateMachineLayer").filter_map(|layer| r.called(layer.at));
        for name in places.iter().filter_map(|at| r.called(*at)).chain(machines.iter().cloned()).chain(layers).chain(["inputs".to_string()]) {
            *heard.entry(name).or_default() += 1;
        }
        // The artboard's view model as Properties, before its inputs (which have names of
        // their own after them), each by its number among the view model's, with the
        // value its first instance gives it, or else the kind's own.
        let (mut properties, mut naming) = (Vec::new(), (Names::default(), Names::default()));
        let (mut kinds, mut known): (Properties, BTreeMap<String, u64>) = (BTreeMap::new(), BTreeMap::new());
        let model = model_of[board];
        // (What is said of a view model's properties is said once, for the first artboard of it.)
        let fresh = model.is_some_and(|model| used.insert(model));
        let say = |r: &mut Riv, why: &str| {
            if fresh {
                r.leave(why);
            }
        };
        // Each property it sees, under its key, with the instance value it starts with and the
        // name it wants: its view model's own (by number); those of a view model that is one of
        // them (`flat`, named after both, as Rive's path of the two); and, where it reads them
        // by name or place, its hosts' that its own has not (`outer`), as Rive's data context
        // finds them there.
        let first = |model: u64| r.vms.0.get(&model).and_then(|instances| instances.first().copied());
        let value = |instance: Option<usize>, n: u64| instance.and_then(|instance| r.vms.1.get(&instance)?.get(&n).copied());
        // (The instance of the view model `of` that the property `n` of `instance` holds, or its first.)
        let held = |instance: Option<usize>, n: u64, of: u64| {
            value(instance, n).and_then(|held| r.vms.0.get(&of)?.get(objects[held].u("propertyValue", 0) as usize).copied()).or_else(|| first(of))
        };
        let mut seen: Vec<(u64, usize, Option<usize>, String)> = Vec::new();
        let mut noted: Vec<&str> = Vec::new();
        // (The view-model properties whose properties are brought in: any other is said.)
        let mut opened = BTreeSet::new();
        // Its view model's own, by number; and of one that is a view model, its properties, to four
        // levels down (`below`), each named after all above it: depth first, as Rive lists them.
        // By the name the file gives it, a list's too (a component list finds it so).
        // ponytail: by its name, the first property of that name; Rive's is the first among its
        // instance's values, which is that where they are in the properties' order. Keyed by the
        // instance's order if two of one name ever differ.
        let top = model.map_or(&[][..], |model| &models[model as usize]);
        // ponytail: 65,536 properties in all, the rest said, so a view model that holds itself
        // many times does not grow without end; a property made only when read, past that.
        let mut spare = 0x1_0000usize.saturating_sub(top.len()).min(r.copies);
        let mut open =
            top.iter().enumerate().rev().map(|(n, &at)| (vec![n as u64], at, model.and_then(first), String::new(), String::new())).collect::<Vec<_>>();
        while let Some((path, at, instance, said, joined)) = open.pop() {
            let (Some(key), &last) = (below(&path), path.last().unwrap()) else { continue };
            let named = r.called(at).unwrap_or_else(|| "property".into());
            if path.len() > 1 && named.contains('/') {
                noted.push("view-model properties with a / in their name (it is a -)");
            }
            let (said, joined) = (format!("{said}{named}"), format!("{joined}{named}"));
            known.entry(joined.clone()).or_insert(key);
            seen.push((key, at, value(instance, last), said.clone()));
            // (A view model's: the values of the instance it holds, a level down; as many as a key
            // has room for, and the rest said.)
            let child = |m: usize| below(&[&path[..], &[m as u64]].concat());
            if objects[at].name() != "ViewModelPropertyViewModel" || child(0).is_none() {
                continue;
            }
            opened.insert(key);
            let of = objects[at].u("viewModelReferenceId", 0);
            let props = models.get(of as usize).map_or(&[][..], Vec::as_slice);
            let fits = (0..props.len()).take_while(|&m| m < spare && child(m).is_some()).count();
            spare -= fits;
            r.copies -= fits;
            if models.get(of as usize).is_none() || fits < props.len() {
                noted.push("view-model properties that are view models, artboards, pictures and the like");
            }
            let inner = held(instance, last, of);
            let deeper = props[..fits].iter().enumerate().rev();
            open.extend(deeper.map(|(m, &sub)| ([&path[..], &[m as u64]].concat(), sub, inner, format!("{said}/"), format!("{joined}\0"))));
        }
        // (One read by name, where its own has none of that name; one read by place, always, under
        // a name of its own.)
        for (host, at, wanted, by_name) in outer[board].iter() {
            if !(*by_name && known.contains_key(wanted)) && !seen.iter().any(|entry| entry.0 == above(*host, *at)) {
                known.entry(wanted.clone()).or_insert(above(*host, *at));
                seen.push((above(*host, *at), models[*host as usize][*at as usize], value(first(*host), *at), wanted.clone()));
            }
        }
        for why in noted {
            say(&mut r, why);
        }
        for (key, at, value, said) in seen {
            let Some(&(_, _, kind)) = KINDS.iter().find(|kind| kind.0 == objects[at].name()) else {
                // (A list is the items of the component lists bound to it, and what else
                // reads it is said where it is read; a view model is its properties, to four
                // levels down: one deeper, past the limits of a key, or a host's, is said.)
                let told = match objects[at].name() {
                    "ViewModelPropertyList" => key > u64::from(u32::MAX),
                    "ViewModelPropertyViewModel" => !opened.contains(&key),
                    _ => true,
                };
                if told {
                    say(&mut r, "view-model properties that are view models, artboards, pictures and the like");
                }
                continue;
            };
            let value = value.map(|value| &objects[value]);
            let options: Vec<String> = objects[at]
                .get("enumId")
                .and_then(|_| enums.get(objects[at].u("enumId", 0) as usize))
                .into_iter()
                .flatten()
                .map(|value| objects[*value].text("key").unwrap_or_default())
                .collect();
            if kind == "enum" && options.is_empty() {
                say(&mut r, "view-model enums with no values");
                continue;
            }
            let wanted = said.replace('/', "-");
            if wanted != said && key <= u64::from(u32::MAX) {
                say(&mut r, "view-model properties with a / in their name (it is a -)");
            }
            let name = naming.0.give(&wanted, &|_| true);
            let mut o = json!({ "type": "Property", "name": name, "valueType": kind });
            if let Some((key, value)) = valued(kind, value, options.len()) {
                o[key] = value;
            }
            if kind == "enum" {
                let mut called = Names::default();
                o["children"] = options.iter().map(|option| json!({ "type": "Option", "name": called.give(option, &|_| true) })).collect();
            }
            properties.push(o);
            kinds.insert(key, (name, kind));
        }
        r.properties.insert(board, kinds.clone());
        r.model = (model, kinds, known);
        // What something is clipped to is found by name too: the one Shape that a
        // ClippingShape names or that what it names holds, or what holds several (Zuri's
        // Clip clips to all that is drawn in it, as Rive's to all its Shapes). (How many
        // Shapes each object holds, itself with them, and one of them: nothing is deeper
        // than `DEEPEST`.)
        let mut holds: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
        // (A Shape with no path that shows is none, nor is one in what a Solo does not show.)
        for &shape in
            places.iter().filter(|at| objects[**at].name() == "Shape" && r.inside[**at].iter().any(|path| r.shows(*path)) && r.reaches(**at, places[0]))
        {
            for here in std::iter::successors(Some(shape), |at| r.up[*at]).take(2 * DEEPEST + 1) {
                let held = holds.entry(here).or_default();
                *held = (held.0 + 1, shape);
            }
        }
        // (One that is off at rest is none, but where it is keyed on: then Zuri's `clip`.)
        let keyed_on = |clip: usize| anims.iter().flat_map(|anim| &anim.tracks).any(|track| track.0 == Some(clip) && track.1 == 94);
        let rooted =
            |at: usize| std::iter::successors(Some(at), |at| place_of(&objects[*at], "parentId", places)).take(2 * DEEPEST + 1).any(|at| at == places[0]);
        for &clip in places.iter().filter(|at| objects[**at].name() == "ClippingShape" && (objects[**at].u("isVisible", 1) != 0 || keyed_on(**at))) {
            let source = match place_of(&objects[clip], "sourceId", places).map(|source| (source, holds.get(&source).copied())) {
                Some((_, Some((1, shape)))) => Ok(shape),
                // (What holds several is a group in Zuri, or a Shape that is: a layout clips
                // by its box.)
                Some((source, Some(_))) if ["Node", "Solo", "Bone", "RootBone", "Shape"].contains(&objects[source].name()) => Ok(source),
                Some((_, Some(_))) => Err(SEVERAL),
                // (What is in the artboard, by the file, and holds no Shape that shows, a Solo's not
                // shown among them, clips all away; what nothing holds is not there to clip to.)
                Some((source, None)) if rooted(source) => Ok(NOTHING),
                Some((_, None)) => Err(NOT_ONE),
                None => Err(NOT_ONE),
            };
            r.sources.insert(clip, source);
        }
        let clipped: Vec<usize> = places.iter().filter_map(|at| r.sources.get(at)?.ok()).filter(|source| *source != NOTHING).collect();
        // The paths that are bound to bones, and their bones, which a Skin finds by name.
        // (What a constraint places: what it is in, and for one that reaches up a chain of
        // bones, so many of those above.)
        for &constraint in places.iter().filter(|at| CONSTRAINTS.contains(&objects[**at].name())) {
            r.aims.extend(place_of(&objects[constraint], "targetId", places).map(|target| (constraint, target)));
        }
        // (What a draw rule draws over or under is found by name too, and so is what holds
        // the rule, which keys of it are on.)
        for &target in places.iter().filter(|at| objects[**at].name() == "DrawTarget") {
            let drawable = place_of(&objects[target], "drawableId", places).filter(|drawable| r.placed_thing(*drawable));
            r.aims.extend(drawable.map(|drawable| (target, drawable)));
        }

        // (What a constraint that comes in places is placed in the document as well.)
        let brought: BTreeSet<usize> = places.iter().copied().filter(|at| CONSTRAINTS.contains(&objects[*at].name()) && r.dropped(*at).is_none()).collect();
        for &constraint in places.iter().filter(|at| objects[**at].name().ends_with("Constraint") && !brought.contains(at)) {
            let reach = if objects[constraint].name() == "IKConstraint" { objects[constraint].u("parentBoneCount", 0) as usize } else { 0 };
            let above: Vec<usize> = std::iter::successors(r.up[constraint], |at| r.up[*at]).take(reach.min(2 * DEEPEST) + 1).collect();
            r.placed.extend(above);
        }
        // (A path is bound by the last Skin it has. One that is not in the document is not bound.)
        let shown = |path: &usize| {
            let from = &objects[*path];
            let in_shape = r.up[*path].is_some_and(|shape| objects[shape].name() == "Shape");
            from.name() == "PointsPath" && from.u("pathFlags", 0) & 1 == 0 && in_shape && r.reaches(*path, places[0])
        };
        let skins: BTreeMap<usize, usize> =
            places.iter().filter(|at| objects[**at].name() == "Skin").filter_map(|skin| Some((r.up[*skin].filter(shown)?, *skin))).collect();
        let mut still = false;
        for (path, skin) in skins {
            still |= r.bind(path, skin, places);
        }
        let jointed: Vec<usize> = places.iter().filter_map(|at| r.tendons.get(at)).flat_map(|bound| bound.0.iter().flatten().copied()).collect();
        r.moving.extend(anims.iter().flat_map(|anim| &anim.tracks).filter_map(|track| Some((track.0?, track.1))));
        // A nested artboard's input that is keyed, or that a listener or a transition changes,
        // is fed by a Property of this artboard's, which the keys key and the changes change,
        // bound into it (`given`, at the end; both ways for one that is changed).
        let end = objects[i + 1..].iter().position(|o| o.name() == "Artboard").map_or(objects.len(), |at| i + 1 + at);
        // (A change of its kind: a bool's of a NestedBool, and so on.)
        let kinds = [("ListenerBoolChange", "NestedBool"), ("ListenerNumberChange", "NestedNumber"), ("ListenerTriggerChange", "NestedTrigger")];
        let changed = objects[i..end]
            .iter()
            .filter_map(|o| Some((o.name(), place_of(o, "nestedInputId", places)?)))
            .filter(|(change, at)| kinds.contains(&(change, objects[*at].name())))
            .map(|(_, at)| at);
        r.shared.extend(changed);
        for (_, _, _, _, _, kind, value, input, _) in given.iter().filter(|given| given.0 == board) {
            if [238, 239, 401].iter().any(|key| r.moving.contains(&(*input, *key))) || r.shared.contains(input) {
                // (`nested` before it, so as to take no name an input of this artboard's wants.)
                let wanted = format!("nested {}", r.called(*input).unwrap_or_else(|| "input".into()).replace('/', "-"));
                let name = naming.0.give(&wanted, &|_| true);
                let kind = match *kind {
                    "NestedBool" => "bool",
                    "NestedTrigger" => "trigger",
                    _ => "number",
                };
                let mut property = json!({ "type": "Property", "name": name, "valueType": kind });
                if kind != "trigger" {
                    property["value"] = value.clone();
                }
                properties.push(property);
                r.fed.insert(*input, name);
            }
        }
        // What the file binds to the view model: a bind binds a property of the object before
        // it (the last that is no bind), and is found by its name.
        let (mut binds, mut last) = (Vec::new(), i);
        for (at, o) in objects.iter().enumerate().take(end).skip(i + 1) {
            if !o.name().starts_with("DataBind") {
                last = at;
                continue;
            }
            binds.extend(r.bound(last, o));
        }
        // (One key of the value: a string that begins with # is a `textValue`.)
        for (name, (key, value)) in std::mem::take(&mut r.starts) {
            for property in properties.iter_mut().filter(|property| property["name"] == name).filter_map(J::as_object_mut) {
                property.remove("value");
                property.remove("textValue");
                property.insert(key.into(), value.clone());
                r.started.insert(board);
            }
        }
        r.driven = binds.iter().map(|bind| bind.0).collect();
        // (Only what a Track will be of: keys of a kind that is not imported name nothing.)
        let keyed = anims.iter().flat_map(|anim| &anim.tracks).filter_map(|(object, key, frames)| {
            let of = u16::try_from(*key).ok().and_then(property).map(|of| of.0);
            // (A round gradient whose end is keyed is keyed by its `radius`.)
            if let (Some(gradient), Some("endX" | "endY"), true) =
                (object.filter(|at| objects[*at].name() == "RadialGradient"), of, r.kinds(frames, &Turn::Same))
            {
                return Some(gradient);
            }
            // (A path placed by another point, whose size is keyed: its middle is too.)
            if object.zip(of).is_some_and(|(at, of)| r.middle_keys(at, of).is_some() && r.kinds(frames, &Turn::Same)) {
                return *object;
            }
            let to = object.zip(of).and_then(|(object, of)| r.keyed(object, of));
            to.filter(|to| r.kinds(frames, &to.2)).map(|to| to.0)
        });
        // What a listener listens on, and what it moves to the pointer, are found by name as well.
        let listened = parts.iter().flat_map(|part| &part.parts).flat_map(|listener| std::iter::once(listener).chain(&listener.parts));
        let listened = listened.filter(|of| objects[of.at].name().contains("Listener")).filter_map(|of| place_of(&objects[of.at], "targetId", places));
        let bound = binds.iter().map(|bind| bind.0);
        // (A layout that clips is clipped to itself, by name.)
        let clipping = places.iter().copied().filter(|at| objects[*at].name() == "LayoutComponent" && objects[*at].u("clip", 0) != 0);
        let ruling = places.iter().filter(|at| objects[**at].name() == "DrawRules").filter_map(|rules| r.up[*rules]);
        // (The stops of a gradient whose opacity is keyed are found by name, for their colors.)
        let faded = anims.iter().flat_map(|anim| &anim.tracks).filter_map(|(object, key, _)| {
            object.filter(|_| u16::try_from(*key).ok().and_then(property).map(|of| of.0) == Some("opacity")).and_then(|at| r.faded(at))
        });
        // (What moves a joystick's handle is found by its name.)
        // (And what holds a joystick, which it goes into.)
        let steering = places
            .iter()
            .filter(|at| objects[**at].name() == "Joystick")
            .flat_map(|stick| [place_of(&objects[*stick], "handleSourceId", places), r.up[*stick].filter(|up| objects[*up].name() != "Artboard")])
            .flatten();
        // (And the paths of a group inside a Shape whose place, turn or size is keyed, which
        // those keys key.)
        let moved_paths: Vec<usize> = places
            .iter()
            .copied()
            .filter(|path| is_path(objects[*path].name()) && r.chain(*path).is_some())
            .filter(|path| r.groups(*path).any(|node| (13..=17).any(|key| r.moving.contains(&(node, key)))))
            .collect();
        // (A scroll bar's thumb names the layout that scrolls: its ScrollConstraint's parent.)
        let bars: BTreeMap<usize, usize> = places
            .iter()
            .filter(|at| objects[**at].name() == "ScrollBarConstraint")
            .filter_map(|bar| {
                let scroll = place_of(&objects[*bar], "scrollConstraintId", places).filter(|at| objects[*at].name() == "ScrollConstraint")?;
                Some((*bar, r.up[scroll]?))
            })
            .collect();
        // (A ClippingShape whose `isVisible` is keyed is found by its Clip's name.)
        let switched = places.iter().copied().filter(|at| r.sources.get(at).is_some_and(|source| source.is_ok()) && keyed_on(*at));
        let found: Vec<usize> = keyed
            .chain(switched)
            .chain(moved_paths)
            // (This artboard's nested artboards' Plays, which their keys key.)
            .chain(places.iter().filter_map(|at| r.also.get(at)).flatten().map(|play| play.0))
            .chain(steering)
            .chain(bars.values().copied())
            .chain(faded.flatten())
            .chain(ruling)
            .chain(listened)
            .chain(clipped)
            .chain(jointed.iter().copied())
            .chain(r.aims.values().copied())
            .chain(bound)
            .chain(clipping)
            // (A component list is found by its name, for its Starts.)
            .chain(r.lists.keys().copied().filter(|list| places.contains(list)))
            // (A Solo whose shown group is keyed is keyed by its name.)
            .chain(r.switched.iter().copied().filter(|solo| places.contains(solo)))
            .collect();
        r.bars = bars;
        // (A run of a text names its style by its place.)
        let style = |run: &usize| place_of(&objects[*run], "styleId", places).filter(|style| objects[*style].name() == "TextStylePaint");
        r.styled.extend(places.iter().filter(|at| objects[**at].name() == "TextValueRun").filter_map(|run| Some((*run, style(run)?))));
        // (And a text modifier's range the run it is of, where it is of one.)
        let run = |range: &usize| place_of(&objects[*range], "runId", places).filter(|run| objects[*run].name() == "TextValueRun");
        r.ranged.extend(places.iter().filter(|at| objects[**at].name() == "TextModifierRange").filter_map(|range| Some((*range, run(range)?))));
        let mut given = Names::default();
        // A nested artboard is found by a host by its name, which is its own among its
        // artboard's, has no "/" in it (a host's path is parted there) and is no number
        // (which in a path is a place in a list).
        for &nest in places.iter().filter(|at| r.nests.contains_key(at) || r.lists.contains_key(at)) {
            let own = r.called(nest);
            let wanted = own.clone().unwrap_or_else(|| "nested".into()).replace('/', "-");
            let wanted = if wanted.bytes().all(|byte| byte.is_ascii_digit()) { format!("nested {wanted}") } else { wanted };
            let name = given.give(&wanted, &|name| heard.get(name).copied().unwrap_or(0) <= usize::from(own.as_deref() == Some(name)));
            r.aside.insert(nest, given.give(&format!("{name} place"), &|name| !heard.contains_key(name)));
            r.names.insert(nest, name);
        }
        for to in found {
            if !r.names.contains_key(&to) {
                let (own, kind) = (r.called(to), objects[to].name());
                let name =
                    given.give(own.as_deref().unwrap_or(kind), &|name| heard.get(name).copied().unwrap_or(0) <= usize::from(own.as_deref() == Some(name)));
                r.names.insert(to, name);
            }
        }
        for (constraint, target) in &r.aims {
            let what = match (objects[*constraint].name(), objects[*target].name()) {
                ("TransformConstraint", "Text") => "box",
                ("FollowPathConstraint", "Shape") => "outline",
                _ => continue,
            };
            let name = format!("{} {what}", r.names.get(target).map_or("", String::as_str));
            r.boxes.entry(*target).or_insert_with(|| given.give(&name, &|name| !heard.contains_key(name)));
        }
        r.still = still.then(|| given.give("still", &|name| !heard.contains_key(name)));
        // (And the group with nothing in it, where a clip is to nothing.)
        r.names.remove(&NOTHING);
        if places.iter().any(|clip| r.sources.get(clip) == Some(&Ok(NOTHING))) {
            r.names.insert(NOTHING, given.give("nothing", &|name| !heard.contains_key(name)));
        }
        let events = r.events_of(places);
        let (w, h) = (from.f("width", 0.0), from.f("height", 0.0));
        // What is in an artboard, and its own paints, are placed from its origin, a point of its box.
        let origin = (from.f("originX", 0.0) * w, from.f("originY", 0.0) * h);
        let mut inside: Vec<J> = r.inside[i].clone().into_iter().filter_map(|child| r.paint(child, origin)).collect();
        // An artboard that holds layouts (or component lists) lays them out: Rive's artboard
        // is a layout too, of its own size and style. What it holds that is not a layout stays where it is.
        let mut drawn = if r.inside[i].iter().any(|at| matches!(objects[*at].name(), "LayoutComponent" | "ArtboardComponentList")) {
            let mut root = Map::from_iter([("type".to_string(), json!("Layout")), ("width".to_string(), num(w)), ("height".to_string(), num(h))]);
            let style = r.style(i);
            let row = r.container(style, &mut root);
            let children = r.flowed(i, row, &mut root);
            root.insert("children".into(), J::Array(children));
            if origin != (0.0, 0.0) {
                r.leave("layouts in an artboard placed by another point than its corner");
            }
            vec![J::Object(root)]
        } else {
            r.drawn(i)
        };
        // Rive draws the Shapes of an artboard in the order of the file, the first on top,
        // whichever groups they are in; Zuri draws a group at a time.
        if !std::mem::take(&mut r.stack).windows(2).all(|pair| pair[0] > pair[1]) {
            r.leave("a stacking of shapes that goes across their groups (they are stacked group by group)");
        }
        // (What all of an artboard is clipped to clips what is in it, not its own paints.)
        // (The bone that stands still, for the points that no bone holds: where Rive's
        // world is, from the artboard's origin.)
        drawn.extend(r.still.iter().map(|still| json!({ "type": "Bone", "name": still })));
        // (Where a clip to it was made, the artboard's own among them.)
        let clips = r.clips(i);
        if !places.iter().any(|clip| r.sources.get(clip) == Some(&Ok(NOTHING)) && r.made.contains(clip)) {
            r.names.remove(&NOTHING);
        }
        drawn.extend(r.names.get(&NOTHING).map(|nothing| json!({ "type": "Node", "name": nothing })));
        if origin != (0.0, 0.0) || !clips.is_empty() {
            drawn.extend(clips);
            drawn = vec![json!({ "type": "Node", "x": num(origin.0), "y": num(origin.1), "children": drawn })];
        }
        // A Clip was made before it was known whether its Shape is in the document, and
        // a Skin before its bone was.
        let bones: BTreeSet<String> =
            jointed.iter().filter(|bone| r.made.contains(bone)).filter_map(|bone| r.names.get(bone).cloned()).chain(r.still.clone()).collect();
        let (mut whole, mut gone, mut unaimed) = (std::mem::take(&mut r.whole), [0; 2], [0; 3]);
        // (What holds several Shapes is clipped to as it is in the document: of this
        // artboard's clips, whose names are this artboard's.)
        let sources = r.sources.iter().filter(|(clip, _)| places.contains(clip)).filter_map(|(_, source)| source.ok());
        whole.extend(sources.filter(|at| r.made.contains(at) || *at == NOTHING).filter_map(|at| r.names.get(&at).cloned()));
        for o in drawn.iter_mut() {
            r.aim(o, &mut unaimed);
            settle(o, &whole, &bones, &mut gone);
        }
        // (The ClippingShapes whose Clips `settle` keeps: made, and to what is in the document.)
        let to_whole = |source: &std::result::Result<usize, &str>| source.ok().and_then(|source| r.names.get(&source)).is_some_and(|name| whole.contains(name));
        let kept: BTreeSet<usize> = r.sources.iter().filter(|(clip, source)| r.made.contains(clip) && to_whole(source)).map(|(clip, _)| *clip).collect();
        // (`dropped` has left out, before drawing, what follows what is not made: what is
        // left out here follows what has no name, which nothing does that is made.)
        let unseen_bar = "scroll bars of a layout that is not in the document (thumbs of their own size)";
        for (unaimed, why) in unaimed.into_iter().zip([UNSEEN, "draw rules over or under what is not in the document (drawn in place)", unseen_bar]) {
            if unaimed > 0 {
                *r.left.entry(why.into()).or_default() += unaimed;
            }
        }
        for (gone, why) in gone.into_iter().zip([NOT_ONE, "skins to bones that are not in the document"]) {
            if gone > 0 {
                *r.left.entry(why.into()).or_default() += gone;
            }
        }
        inside.extend(drawn);
        // A Joystick, as Rive's: in what holds it, its box where its place there says (in
        // the artboard, where that is not a group, a Shape or a bone in the document: where
        // it stands in the design), the animations it poses by their names, its handle where
        // its `x` and `y` say, and what moves its handle by its name. (Before the binds are
        // put in: one of its handle is its.)
        let held: BTreeSet<usize> = binds.iter().map(|bind| bind.0).collect();
        for &stick in places.iter().filter(|at| objects[**at].name() == "Joystick") {
            let of = &objects[stick];
            // (Rive's `worldSpace` flag (4) is of its editor: its runtime's box is always in what holds it.)
            let home = r.up[stick].filter(|up| {
                let holder = r.target(*up).and_then(|name| inside.iter().find_map(|o| named(o, name)));
                objects[*up].name() != "Artboard"
                    && r.made.contains(up)
                    && holder.is_some_and(|holder| ["Node", "Shape", "Bone"].contains(&holder["type"].as_str().unwrap_or_default()))
            });
            let (world, shift) = match home {
                Some(_) => (Mat::IDENTITY, (0.0, 0.0)),
                None => (r.up[stick].map_or(Mat::IDENTITY, |up| r.world(up)), origin),
            };
            let at = world.apply(pt(of.f("posX", 0.0) as f32, of.f("posY", 0.0) as f32));
            let mut o = Map::from_iter([("type".to_string(), json!("Joystick"))]);
            r.call(&mut o, stick, false);
            put(&mut o, "x", num(f64::from(at.x) + shift.0), 0.0);
            put(&mut o, "y", num(f64::from(at.y) + shift.1), 0.0);
            o.insert("width".into(), num(of.f("width", 100.0) * f64::from(world.a.abs())));
            o.insert("height".into(), num(of.f("height", 100.0) * f64::from(world.d.abs())));
            put(&mut o, "originX", num(of.f("originX", 0.5)), 0.5);
            put(&mut o, "originY", num(of.f("originY", 0.5)), 0.5);
            put(&mut o, "handleX", num(of.f("x", 0.0)), 0.0);
            put(&mut o, "handleY", num(of.f("y", 0.0)), 0.0);
            // What moves its handle, where it is in the document. (Rive's box does nothing
            // without one: what it is in matters only with one.)
            let source = place_of(of, "handleSourceId", places);
            // (And what it is in, which carries its box.)
            let followed: Vec<usize> = source
                .into_iter()
                .flat_map(|source| {
                    std::iter::successors(Some(source), |at| r.up[*at]).chain(std::iter::successors(r.up[stick].filter(|_| home.is_some()), |at| r.up[*at]))
                })
                .collect();
            match source.filter(|source| r.made.contains(source) && r.placed_thing(*source)).and_then(|source| r.target(source)) {
                Some(name) => {
                    o.insert("handleSource".into(), json!(name));
                    // (In what holds it, its box goes with that, as Rive's: nothing to say.)
                    let above: Vec<usize> = std::iter::successors(r.up[stick].filter(|_| home.is_none()), |at| r.up[*at]).collect();
                    if world.b.abs() > 1e-6 || world.c.abs() > 1e-6 || world.a < 0.0 || world.d < 0.0 {
                        r.leave("joysticks in what is turned or flipped (their box is upright and unflipped)");
                    }
                    let moved = |at: &usize| {
                        r.moving.range((*at, 0)..(*at + 1, 0)).any(|(_, key)| places_it(*key))
                            || held.contains(at)
                            || objects[*at].name() == "LayoutComponent"
                            || r.inside[*at].iter().any(|c| objects[*c].name().ends_with("Constraint"))
                    };
                    if above.iter().any(moved) {
                        r.leave("joysticks in what moves (their box stands where it is in the design)");
                    }
                }
                None if source.is_some() => r.leave("joysticks moved by what is not in the document (their handle is as keyed)"),
                None => {}
            }
            for (id, to) in [("xId", "xAnimation"), ("yId", "yAnimation")] {
                let Some(index) = of.get(id).map(|_| of.u(id, 0) as usize) else { continue };
                let (Some(name), Some(anim)) = (animated.get(index), anims.get(index)) else { continue };
                // (Zuri's may not move a joystick's handle, nor what one follows: Rive's may.)
                let loops = anim.tracks.iter().any(|(object, key, _)| {
                    object.is_some_and(|at| (objects[at].name() == "Joystick" && matches!(key, 299 | 300)) || (places_it(*key) && followed.contains(&at)))
                });
                if loops {
                    r.leave("joysticks posing what moves a joystick's handle (the axis is left out)");
                    continue;
                }
                // (Rive's poses from its first frame, past a work area's start: Zuri's from the
                // start of the stretch it plays.)
                if objects[anim.at].u("enableWorkArea", 0) != 0 {
                    r.leave("joysticks posing an animation of a work area (Rive's poses from its first frame)");
                }
                o.insert(to.into(), json!(name));
            }
            let flags = of.u("joystickFlags", 0);
            for (bit, to) in [(1, "invertX"), (2, "invertY")] {
                if flags & bit != 0 {
                    o.insert(to.into(), json!(true));
                }
            }
            // (Into what holds it, as a bind goes into what it binds: by its name, below.)
            match home {
                Some(up) => binds.push((up, J::Object(o))),
                None => inside.push(J::Object(o)),
            }
        }
        // (A bind of a Text's size that the drawing set in a group, which has its name: said.)
        let mut placed_binds = Vec::new();
        for (to, bind) in binds {
            if r.grouped_texts.contains(&to) && matches!(bind["property"].as_str(), Some("width" | "height")) {
                r.leave(TEXT_SIZE);
            } else {
                placed_binds.push((to, bind));
            }
        }
        let mut binds = placed_binds.into_iter().fold(BTreeMap::<String, Vec<J>>::new(), |mut by, (to, bind)| {
            // (As a Track does: a nested artboard's place is its group's.)
            by.entry(r.target(to).cloned().unwrap_or_default()).or_default().push(bind);
            by
        });
        inside.iter_mut().for_each(|o| attach(o, &mut binds));
        // (One of what is not in the document is of nothing.)
        let unbound = binds.values().map(Vec::len).sum::<usize>();
        if unbound > 0 {
            *r.left.entry("binds of what is not in the document".into()).or_default() += unbound;
        }
        for (at, name) in &events {
            let mut o = json!({ "type": "Event", "name": name });
            match objects[*at].name() {
                "OpenUrlEvent" => {
                    o["url"] = json!(objects[*at].text("url").unwrap_or_default());
                    if objects[*at].u("targetValue", 0) != 0 {
                        r.leave("where the link of an event opens (in a new tab)");
                    }
                }
                // (Its sound, an asset of the file by its number among them: the host plays it as
                // the event is reported. One whose bytes the file has not is said.)
                "AudioEvent" => match place_of(&objects[*at], "assetId", &r.assets).and_then(|asset| r.stored(asset, "AudioAsset", "sound")) {
                    Some(sound) => o["asset"] = json!(sound),
                    // (One of no sound plays none, in Rive's as in Zuri's.)
                    None if objects[*at].get("assetId").is_none() => {}
                    None => r.leave("sounds of events that are not in the file"),
                },
                _ => {}
            }
            // (What an event holds for a host to read: Zuri's has a name.)
            for held in r.inside[*at].clone() {
                r.pass(held);
            }
            inside.push(o);
        }
        // (An animation is named by its number among the artboard's, and a transition may
        // count in parts of how long it is.)
        let mut played = Vec::new();
        for (anim, name) in anims.iter().zip(animated) {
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
            // The round gradients with keys of where they start or end, each with those keys:
            // Rive's is as wide as from its start to its end, Zuri's by its `radius`.
            let mut radials: BTreeMap<usize, Vec<_>> = BTreeMap::new();
            // The paths in groups inside a Shape that the animation turns or sizes, keyed frame by
            // frame: `swung`. (One that cannot be keyed so keeps the keys of its groups' place,
            // below.)
            let swinging: Vec<usize> = r
                .carried
                .keys()
                .copied()
                .filter(|path| r.groups(*path).any(|at| anim.tracks.iter().any(|t| t.0 == Some(at) && matches!(t.1, 15..=17))))
                .collect();
            let mut turned = BTreeSet::new();
            for path in swinging {
                match r.swung(path, &anim.tracks, (start, end), places, &mut room) {
                    Ok(swung) => {
                        tracks.extend(swung);
                        turned.insert(path);
                    }
                    Err(why) => r.leave(why),
                }
            }
            for (object, key, frames) in &anim.tracks {
                // An event keyed is a Cue of the animation, where the animation gets to it.
                if let Some(event) = object.and_then(|object| events.get(&object)).filter(|_| frames.iter().all(|k| objects[*k].name() == "KeyFrameCallback")) {
                    let at = frames.iter().map(|k| objects[*k].u("frame", 0) as f64).filter(|frame| (start..=end).contains(frame));
                    tracks.extend(at.map(|frame| json!({ "type": "Cue", "frame": num(frame - start), "emit": event })));
                    continue;
                }
                let of = u16::try_from(*key).ok().and_then(property).map(|property| property.0);
                // (A nested artboard's trigger keyed is fired by a Cue of its Property's at each
                // of the keys.)
                if let (Some(fed), 401) = (object.and_then(|at| r.fed.get(&at)).cloned(), *key) {
                    if frames.iter().all(|k| objects[*k].name() == "KeyFrameCallback") {
                        let at = frames.iter().map(|k| objects[*k].u("frame", 0) as f64).filter(|frame| (start..=end).contains(frame));
                        tracks.extend(at.map(|frame| json!({ "type": "Cue", "frame": num(frame - start), "input": fed })));
                        continue;
                    }
                }
                // (A nested artboard's input keyed is its Property's `value`: a bool's held. So
                // is a custom property that is a Property.)
                if let (Some(fed), Some("nestedValue" | "propertyValue")) = (object.and_then(|at| r.fed.get(&at)).cloned(), of) {
                    let kind = objects[object.unwrap_or_default()].name();
                    let held = matches!(kind, "NestedBool" | "CustomPropertyBoolean");
                    // (A color's keys are colors, a string's strings.)
                    let turn = match kind {
                        "CustomPropertyColor" => Turn::Color(1.0),
                        "CustomPropertyString" => Turn::Text,
                        _ => Turn::Same,
                    };
                    let keys: Option<Vec<J>> = frames
                        .iter()
                        .enumerate()
                        .map(|(n, k)| match objects[*k].name() {
                            "KeyFrameBool" if held => {
                                Some(json!({ "type": "Key", "frame": num(objects[*k].u("frame", 0) as f64 - start), "value": objects[*k].u("value", 0), "interp": "hold" }))
                            }
                            _ if !held => r.key(*k, frames.get(n + 1).copied(), &turn, start, places),
                            _ => None,
                        })
                        .collect();
                    match keys {
                        Some(keys) => tracks.push(json!({ "type": "Track", "target": fed, "property": "value", "children": keys })),
                        None if of == Some("nestedValue") => r.leave("keys of a nested artboard's input of another kind (they are as the input is)"),
                        None => r.leave("keys of a custom property of another kind than its view model's"),
                    }
                    continue;
                }
                // (The speed of an animation that a nested artboard plays, and whether it plays,
                // are the nested artboard's `speed`. Keys of its play are of the speed it has,
                // or where its speed is keyed too, those keys say it. Keys of its speed are
                // taken where it plays, or where any animation keys it to play: Rive's stays
                // playing once keyed so.)
                // ponytail: a key of its play is of the speed the file gives it, not one that
                // another animation keyed; keep the last keyed speed if a file mixes the two.
                if let (Some(&(nest, pace, held)), 199 | 201) = (object.and_then(|at| r.paced.get(&at)), *key) {
                    // (Only keys of its play in this animation are passed over for its speed's.)
                    let beside = |of: u64| anim.tracks.iter().find(|track| track.0 == *object && track.1 == of);
                    let stops = beside(201).is_some_and(|play| play.2.iter().any(|k| objects[*k].u("value", 0) == 0));
                    if *key == 199 && stops && r.kinds(frames, &Turn::Same) {
                        r.leave("keys that stop an animation a nested artboard plays, beside keys of its speed (it goes at its speed)");
                    }
                    let keys: Option<Vec<J>> = match *key {
                        // (Of its play, where its speed is keyed too: those keys say it.)
                        201 if beside(199).is_some_and(|speed| r.kinds(&speed.2, &Turn::Same)) => continue,
                        201 => frames
                            .iter()
                            .map(|k| match objects[*k].name() {
                                "KeyFrameBool" => Some(json!({
                                    "type": "Key",
                                    "frame": num(objects[*k].u("frame", 0) as f64 - start),
                                    "value": num(if objects[*k].u("value", 0) != 0 { pace } else { 0.0 }),
                                    "interp": "hold"
                                })),
                                _ => None,
                            })
                            .collect(),
                        _ if held => {
                            r.leave("keys of the speed of an animation that a nested artboard holds (it stays still)");
                            continue;
                        }
                        _ if r.kinds(frames, &Turn::Same) => {
                            // (A Play's goes back: a nested artboard's own speed does not.)
                            if Some(nest) != *object && frames.iter().any(|k| objects[*k].f("value", 0.0) < 0.0) {
                                r.leave("animations that a nested artboard plays backwards (they stand still)");
                            }
                            frames.iter().enumerate().map(|(n, k)| r.key(*k, frames.get(n + 1).copied(), &Turn::Same, start, places)).collect()
                        }
                        _ => None,
                    };
                    // (The NestedArtboard's own name: `target` is its wrapper's, where it has one.)
                    match (keys, r.names.get(&nest).filter(|_| r.made.contains(&nest)).cloned()) {
                        (Some(keys), Some(target)) => tracks.push(json!({ "type": "Track", "target": target, "property": "speed", "children": keys })),
                        _ => r.leave(&format!("keys of NestedSimpleAnimation {}", of.unwrap_or_default())),
                    }
                    continue;
                }
                // (A gradient's opacity keyed is the alpha of each of its stops' colors, keyed: Zuri's
                // gradient has none of its own. Not where any animation keys a stop's color too.)
                if let (Some(gradient), Some(stops), Some("opacity")) = (*object, object.and_then(|at| r.faded(at)), of) {
                    if r.made.contains(&gradient) && r.kinds(frames, &Turn::Same) {
                        let keys: Vec<J> =
                            frames.iter().enumerate().filter_map(|(n, k)| r.key(*k, frames.get(n + 1).copied(), &Turn::Same, start, places)).collect();
                        // (A color does not swing past its key.)
                        if keys.iter().any(|key| key["interp"].as_str().is_some_and(|interp| interp.starts_with("elastic"))) {
                            r.leave("elastic eases of a color (Zuri's color does not swing past its key)");
                        }
                        for stop in stops {
                            let Some(target) = r.target(stop).cloned() else { continue };
                            let color = if let Some(Val::Color(color)) = objects[stop].get("colorValue") { *color } else { 0xffff_ffff };
                            let mut keys = keys.clone();
                            for (key, k) in keys.iter_mut().zip(frames) {
                                key["value"] = hex(color, objects[*k].f("value", 0.0));
                            }
                            tracks.push(json!({ "type": "Track", "target": target, "property": "color", "children": keys }));
                        }
                        continue;
                    }
                }
                // (Which group a Solo shows, and which DrawTarget a DrawRules has on: by its
                // place; Zuri's `solo` and `drawAt` (of what holds the rules) by its number.
                // Whether a ClippingShape clips (94): its Clip's `clip`, a whole number, held.)
                let chosen = match (object, of) {
                    // (Of a Clip that is in the document: made, and to what is; see `settle`.)
                    (Some(clip), _) if *key == 94 => r.target(*clip).filter(|_| kept.contains(clip)).map(|target| (target, "clip")),
                    (Some(solo), Some("activeComponentId")) => r.solos.contains_key(solo).then(|| r.target(*solo)).flatten().map(|target| (target, "solo")),
                    // (Of an owner's last DrawRules only: Rive keeps no other.)
                    (Some(rules), Some("drawTargetId")) => r.up[*rules]
                        .filter(|owner| {
                            r.made.contains(owner)
                                && r.placed_thing(*owner)
                                && r.inside[*owner].iter().rfind(|at| objects[**at].name() == "DrawRules") == Some(rules)
                        })
                        .and_then(|owner| r.target(owner))
                        .map(|target| (target, "drawAt")),
                    _ => None,
                };
                if let (Some((target, property)), Some(at)) = (chosen, *object) {
                    let value = |id: u64| match property {
                        "solo" => r.shown(at, id),
                        "drawAt" => r.draw_at(at, id),
                        _ => id,
                    };
                    let keys: Vec<J> = frames
                        .iter()
                        .filter(|k| matches!(objects[**k].name(), "KeyFrameId" | "KeyFrameBool"))
                        .map(|k| json!({ "type": "Key", "frame": num(objects[*k].u("frame", 0) as f64 - start), "value": value(objects[*k].u("value", 0)) }))
                        .collect();
                    tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys }));
                    continue;
                }
                // (A key of the place of a group inside a Shape is a key of each of its paths' there,
                // moved by where they stand: where the groups only move them, and a path's own
                // place is not keyed. Of one the animation turns or sizes, frames: `swung`.)
                if let (Some(node), Some(&own @ 13..=17)) = (object.filter(|at| objects[*at].name() == "Node"), Some(key)) {
                    // (Of the groups between a path and its Shape only.)
                    let under = |path: &usize| r.groups(*path).any(|at| at == node);
                    let held: Vec<(usize, (Mat, Mat))> = r.carried.iter().filter(|(path, _)| under(path)).map(|(path, at)| (*path, *at)).collect();
                    if !held.is_empty() {
                        let axis = of.unwrap_or_default();
                        for (path, (m, mine)) in held.into_iter().filter(|(path, _)| own <= 14 && !turned.contains(path)) {
                            let at = m.mul(&mine);
                            // (Not where another group of it keys the same in this animation: both would.)
                            let shared =
                                r.groups(path).filter(|other| *other != node).any(|other| anim.tracks.iter().any(|t| t.0 == Some(other) && t.1 == own));
                            let mover = only_moves(&m) && !r.moving.contains(&(path, own)) && !shared;
                            let offset = f64::from(if axis == "x" { at.tx } else { at.ty }) - objects[node].f(axis, 0.0);
                            let target = r.target(path).cloned().filter(|_| mover && r.made.contains(&path));
                            match target.zip(r.keys(frames, &Turn::Moved(offset), start, places, &mut room)) {
                                Some((target, keys)) => tracks.push(json!({ "type": "Track", "target": target, "property": axis, "children": keys })),
                                None => r.leave(GROUP_MOVES),
                            }
                        }
                        // (A group that holds what is placed by itself as well keeps its own.)
                        if !r.holds_own(node) {
                            continue;
                        }
                    }
                }
                // (A key of the size of a path placed by another point of its box is a key of its
                // middle too.)
                // (Of numbers only, as the names are given: else it is said below.)
                let numbers = r.kinds(frames, &Turn::Same);
                if let Some((at, of, [x, y])) = object.zip(of).filter(|_| numbers).and_then(|(at, of)| Some((at, of, r.middle_keys(at, of)?))) {
                    if let Some(target) = r.target(at).cloned().filter(|_| r.made.contains(&at)) {
                        for (property, turn) in [(of, Turn::Same), ("x", x), ("y", y)] {
                            // (Not an axis it does not move: another size keyed may move it, and
                            // a still Track would hold it.)
                            if matches!(turn, Turn::Scaled(times, _) if times.abs() <= 1e-9) {
                                continue;
                            }
                            if let Some(keys) = r.keys(frames, &turn, start, places, &mut room) {
                                tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys }));
                            }
                        }
                        continue;
                    }
                }
                let to = object.zip(of).and_then(|(object, of)| r.keyed(object, of)).filter(|to| r.made.contains(&to.0) && r.kinds(frames, &to.2));
                if let (Some((path, _, Turn::Outline)), Some(point), Some(of)) = (&to, object, of) {
                    // (A corner that comes to be round has more points than it had, and a
                    // Skin's shares are by the points as they stand.)
                    if of == "radius" && r.tendons.contains_key(path) {
                        r.leave("keys of a corner's rounding on a path bound to bones");
                        continue;
                    }
                    // (An outline is looked at a frame at a time, as Rive's curves have it.)
                    let others: Vec<&str> = frames
                        .iter()
                        .enumerate()
                        .filter_map(|(n, k)| match r.curve(*k, frames.get(n + 1).copied(), places)? {
                            Curve::Other(kind) => Some(kind),
                            _ => None,
                        })
                        .collect();
                    for kind in others {
                        r.leave(&format!("eases that are a {kind} (they go straight)"));
                    }
                    outlines.entry(*path).or_default().push((*point, of, frames));
                    continue;
                }
                let numbers = r.kinds(frames, &Turn::Same);
                if let (Some(gradient), Some(of @ ("startX" | "startY" | "endX" | "endY")), true) =
                    (object.filter(|at| objects[*at].name() == "RadialGradient"), of, numbers)
                {
                    radials.entry(gradient).or_default().push((of, &frames[..]));
                    // (Its end is its radius only; its start is its center as well.)
                    if of.starts_with("end") {
                        continue;
                    }
                }
                let keys: Option<Vec<J>> = to.as_ref().and_then(|(_, _, turn)| r.keys(frames, turn, start, places, &mut room));
                match (to.and_then(|(to, property, _)| Some((r.target(to)?.clone(), property))), keys) {
                    // (A Text's size, where it is set in a group (which has its name), or where it
                    // comes to nothing (Zuri's box is then none, Rive's empty): said.)
                    (Some((_, "width" | "height")), Some(keys))
                        if object.is_some_and(|at| objects[at].name() == "Text")
                            && (object.is_some_and(|at| r.grouped_texts.contains(&at))
                                || keys.iter().any(|key| key["value"].as_f64().is_some_and(|v| v <= 0.0))
                                // (Or on its way there: an ease toward the next key that swings past
                                // it the way of nothing.)
                                // ponytail: the curve's handles bound it (its hull), so a swing that
                                // nears nothing without reaching it is said as well; solve the cubic if that bites.
                                || keys.windows(2).any(|pair| {
                                    let ys = ["easeY1", "easeY2"].map(|y| pair[0][y].as_f64());
                                    let swings = |(from, to): (f64, f64)| ys.iter().flatten().any(|y| from + (to - from) * y <= 0.0);
                                    pair[0]["interp"].as_str().is_some_and(|interp| interp.starts_with("elastic"))
                                        || pair[0]["value"].as_f64().zip(pair[1]["value"].as_f64()).is_some_and(swings)
                                })) =>
                    {
                        r.leave(TEXT_SIZE)
                    }
                    (Some((target, property)), Some(keys)) => tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys })),
                    // (Keys of a paint of a Shape that is hidden, and not keyed to show, are of
                    // what Rive draws nothing of either: no loss.)
                    _ if object.is_some_and(|object| r.unseen(object)) => {}
                    // (Of a layout's side that it is placed by in no unit, as Yoga has it: unset.)
                    _ if object.zip(of).is_some_and(|(at, of)| {
                        objects[at].name() == "LayoutComponentStyle"
                            && matches!(of, "positionLeft" | "positionRight" | "positionTop" | "positionBottom")
                            && objects[at].u(&format!("{of}UnitsValue"), 0) == 0
                            && !(621..=624).any(|units| r.moving.contains(&(at, units)))
                    }) => {}
                    _ => {
                        let what = object.map(|object| objects[object].name()).filter(|name| !name.is_empty()).unwrap_or("an object of no known kind");
                        r.leave(&format!("keys of {what} {}", of.map_or(key.to_string(), str::to_string)));
                    }
                }
            }
            // A round gradient whose start or end is keyed is as wide, at each frame from the
            // first of those keys to the last, as from where it starts then to where it ends
            // (a key at each frame where that does not go straight from the last to the next).
            for (gradient, keyed) in radials {
                let Some(target) = r.target(gradient).filter(|_| r.made.contains(&gradient)).cloned() else {
                    // (Keys of its start are said where they are.)
                    if !r.unseen(gradient) {
                        for (of, _) in keyed.iter().filter(|(of, _)| of.starts_with("end")) {
                            r.leave(&format!("keys of RadialGradient {of}"));
                        }
                    }
                    continue;
                };
                let at = |k: &usize| (objects[*k].u("frame", 0) as f64).clamp(start, end) as u64;
                let frames: Vec<u64> = keyed.iter().flat_map(|k| k.1.iter().map(at)).collect();
                let (first, last) = (frames.iter().copied().min().unwrap_or(0), frames.iter().copied().max().unwrap_or(0));
                if last - first > APART {
                    r.leave("round gradients with keys of where they start or end more than 10000 frames apart (they stand still)");
                    continue;
                }
                // (Each frame looked at weighs too: there may be many gradients.)
                let looked = (last - first) as usize + 1;
                if looked > room {
                    r.leave("round gradients keyed past what a file may have of keys worked out (they stand still)");
                    continue;
                }
                room -= looked;
                let value =
                    |of: &str, frame: u64| keyed.iter().find(|k| k.0 == of).map_or(objects[gradient].f(of, 0.0), |k| r.value_at(k.1, frame as f64, places));
                let wide = |frame: u64| (value("endX", frame) - value("startX", frame)).hypot(value("endY", frame) - value("startY", frame));
                // (Where a key of its start or end holds, so does the radius, to the next frame.)
                let held = |frame: u64| {
                    keyed.iter().any(|(_, frames)| {
                        let next = frames.partition_point(|k| objects[*k].u("frame", 0) <= frame);
                        next > 0 && next < frames.len() && objects[frames[next - 1]].u("interpolationType", 0) == 0
                    })
                };
                let seen: Vec<(u64, Vec<f64>)> = (first..=last).map(|frame| (frame, vec![wide(frame)])).collect();
                let kept = thin(&seen, 1e-3).into_iter().chain(std::iter::once(seen.len() - 1)).collect::<BTreeSet<_>>();
                // (Each key worked out weighs as one of an outline's numbers: see `OUTLINES`.)
                if kept.len() * 32 > room {
                    r.leave("round gradients keyed past what a file may have of keys worked out (they stand still)");
                    continue;
                }
                room -= kept.len() * 32;
                let keys: Vec<J> = kept
                    .into_iter()
                    .map(|k| {
                        let mut key = json!({ "type": "Key", "frame": num(seen[k].0 as f64 - start), "value": num(seen[k].1[0]) });
                        if held(seen[k].0) {
                            key["interp"] = json!("hold");
                        }
                        key
                    })
                    .collect();
                tracks.push(json!({ "type": "Track", "target": target, "property": "radius", "children": keys }));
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
                        let way = |k: usize| [0.25, 0.75].map(|part| r.along(k, None, places, part));
                        let lead = here.next().filter(|lead| here.all(|k| way(k) == way(*lead)));
                        let seen: Vec<(u64, Vec<f64>)> = run.iter().map(|(frame, numbers, _)| (*frame, numbers.clone())).collect();
                        // (A swing is kept frame by frame: Zuri's dies away otherwise.)
                        match lead.filter(|k| {
                            (r.objects[*k].u("interpolationType", 0) == 0 || !matches!(r.curve(*k, None, places), Some(Curve::Elastic(..))))
                                && goes(&seen, &|way| r.along(*k, None, places, way), near)
                        }) {
                            Some(k) => {
                                let mut o = key(pair[0], &run[0].2);
                                r.eased(&mut o, k, None, places, 0, false);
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
            let mut o = Map::new();
            o.insert("type".into(), json!("Animation"));
            if from.u("quantize", 0) != 0 {
                o.insert("quantize".into(), json!(true));
            }
            let fps = from.u("fps", 60).max(1) as f64;
            played.push((name.clone(), (end - start) / fps));
            o.insert("name".into(), json!(name));
            o.insert("fps".into(), num(fps));
            o.insert("duration".into(), num(end - start));
            Riv::name_of(&mut o, "loop", from.u("loopValue", 0), &["oneshot", "loop", "pingpong"]);
            put(&mut o, "speed", num(from.f("speed", 1.0)), 1.0);
            o.insert("children".into(), J::Array(tracks));
            inside.push(J::Object(o));
        }
        // What plays unless a host says: the machine the artboard names, where it names one;
        // Zuri's is the first. (It is first to name its inputs too: a host knows them by those.)
        let mut order: Vec<usize> = (0..parts.len()).collect();
        if let Some(first) = from.get("defaultStateMachineId").map(|_| from.u("defaultStateMachineId", 0) as usize).filter(|first| *first < order.len()) {
            order[..=first].rotate_right(1);
        }
        let tints = |anim: &Anim| {
            anim.tracks.iter().any(|(object, ..)| object.is_some_and(|at| objects[at].name() == "CustomPropertyColor" && r.fed.contains_key(&at)))
        };
        r.tinting = anims.iter().enumerate().filter(|(_, anim)| tints(anim)).map(|(n, _)| n).collect();
        let made: Vec<J> = order
            .into_iter()
            .map(|at| {
                r.making = (board, at);
                r.machine(&parts[at], &machines[at], (places, &played, &events), &mut naming, &mut properties)
            })
            .collect();
        if !properties.is_empty() {
            inside.push(json!({ "type": "ViewModel", "name": "inputs", "children": properties }));
        }
        inside.extend(made);
        // (An artboard clips unless it says not to: Rive's Artboard turns the clip of what it
        // is made from, a LayoutComponent's, on.)
        children.push(json!({ "type": "Artboard", "name": name, "width": num(w), "height": num(h), "clip": from.u("clip", 1) != 0, "children": inside }));
    }
    // What is not in an artboard at all, or in one and not in its tree: view models, assets.
    for _ in (0..models.len() as u64).filter(|model| !used.contains(model)) {
        r.leave("view models that no artboard is of");
    }
    // ponytail: a `.riv`'s scripts are Luau bytecode that Rive signs; Zuri runs its own, as
    // source, and Rive's only as an option a person accepts (memory/trust.md, to build).
    for _ in objects.iter().filter(|o| o.name() == "ScriptAsset") {
        r.leave("scripts (Luau bytecode that Rive signs: Zuri runs scripts written for it, as source)");
    }
    // What each item of a component list holds starts its copy: every property of its view
    // model that its artboard has as a Property, with the item's value, or the kind's own.
    // A list's copies are nested artboards, within their bounds: a list of an artboard that
    // holds it, itself or through others, would never end, and none may take an artboard
    // past the 4096 or 8 deep. Each list is taken in turn; one that breaks a bound is
    // taken out again.
    let mut edges: Vec<Vec<(usize, usize)>> = r.nested.iter().map(|of| of.iter().map(|of| (*of, 1)).collect()).collect();
    let mut kept = Vec::new();
    for entry in std::mem::take(&mut r.listed) {
        edges[entry.0].push((entry.2, entry.3.len()));
        let mut done = vec![None; edges.len()];
        match (0..edges.len()).try_for_each(|at| bounded(at, &edges, &mut done, &mut vec![false; edges.len()]).map(drop)) {
            Ok(()) => kept.push(entry),
            Err(why) => {
                edges[entry.0].pop();
                r.leave(why);
                if let (Some(artboard), Some(name)) = (children.get_mut(entry.0), r.names.get(&entry.1)) {
                    detach(artboard, name);
                }
            }
        }
    }
    let (mut copied, mut short) = (0, 0);
    for (board, list, of, items) in kept {
        let (Some(properties), Some(name)) = (r.properties.get(&of), r.names.get(&list)) else { continue };
        copied += usize::from(r.started.contains(&of));
        let mut starts = Vec::new();
        // (Each item's as many as the properties: as many items as there is room for.)
        let each = properties.range(..=u64::from(u32::MAX)).count();
        let fit = items.len().min(r.copies / each.max(1));
        r.copies -= fit * each;
        short += items.len() - fit;
        for (copy, (model, instance)) in items.iter().enumerate().take(fit) {
            // (Its view model's own properties: not those of one in it, nor a host's.)
            for (n, (into, kind)) in properties.iter().filter(|(n, _)| **n <= u64::from(u32::MAX)) {
                let value = r.vms.1.get(instance).and_then(|values| values.get(n)).map(|value| &objects[*value]);
                // (An enum's value is kept within its Options.)
                let property = &objects[models[*model as usize][*n as usize]];
                let options = property.get("enumId").and_then(|_| enums.get(property.u("enumId", 0) as usize)).map_or(1, Vec::len);
                let Some((key, value)) = valued(kind, value, options) else { continue };
                starts.push(json!({ "type": "Start", "into": into, key: value, "copy": copy + 1 }));
            }
        }
        let mut binds = BTreeMap::from([(name.clone(), starts)]);
        if let Some(artboard) = children.get_mut(board) {
            attach(artboard, &mut binds);
        }
    }
    // A nested artboard of its host's view model (its own, or the one it reads) shares the
    // host's instance of it, as Rive hands that down: each of its Properties is bound into it
    // both ways, from the host's of that place; one bound by a path to a view model of the
    // host's, its properties (`flat`); and what it reads of the host's own (`above`). (Not a
    // list's: each copy has its own; nor one left out, which is a group.)
    let mut deeper = 0;
    for (host, nests) in held.iter().enumerate() {
        for &(nest, of) in nests.iter().filter(|nest| r.nests.contains_key(&nest.0)) {
            let (Some(of), Some(mine), Some(name)) = (of, r.properties.get(&host), r.names.get(&nest)) else { continue };
            let Some(theirs) = r.properties.get(&of) else { continue };
            copied += usize::from(r.started.contains(&of));
            let pathed = objects[nest].get("dataBindPathIds").is_some();
            // (The number of the host's property it is bound to by a path, where that is its model.)
            let through = nested_model(model_of[host], nest).filter(|(model, _)| Some(*model) == model_of[of]).map(|(_, n)| n);
            // (A host's property it reads by name comes from this host's of that name, whatever
            // view model the key was made of: each copy finds it in its own host.)
            let from = |key: u64, into: &str| -> Option<u64> {
                match (key >> 48, through) {
                    (0, _) if !pathed && model_of[of] == model_of[host] => Some(key),
                    (0, Some(n)) if key <= u64::from(u32::MAX) => Some(flat(n, key)),
                    // (Its own one level down, the host's two; two, the host's three.)
                    (0, Some(n)) if depth(key) == 1 && key >> 32 <= 0x7fff && key & 0xffff < 0xffff => Some(flat2(n, (key >> 32) - 1, key & 0xffff)),
                    (0, Some(n)) if depth(key) == 2 && key >> 32 <= 0x3fff && (key >> 16 & 0xffff) <= 0xff && key & 0xffff < 0xff => {
                        Some(flat3(n, (key >> 32) - 1, (key >> 16 & 0xffff) - 1, key & 0xffff))
                    }
                    // (Its own three levels down, the host's four.)
                    (0, Some(n)) if depth(key) == 3 && key >> 32 <= 0xff && (key >> 16 & 0x7fff) <= 0x7f && (key >> 8 & 0xff) <= 0x7f => {
                        Some(flat4(n, (key >> 32) - 1, (key >> 16 & 0x7fff) - 1, (key >> 8 & 0xff) - 1, key & 0xff))
                    }
                    (0, ..) => None,
                    (model, ..) if Some(model - 1) == model_of[host] => Some(key & 0xffff_ffff),
                    _ => mine.iter().find(|(key, (name, _))| **key <= u64::from(u32::MAX) && name == into).map(|(key, _)| *key),
                }
            };
            let shared = theirs.iter().filter_map(|(key, (into, _))| {
                let source = &mine.get(&from(*key, into)?)?.0;
                Some(json!({ "type": "Bind", "source": source, "into": into, "direction": "twoWay" }))
            });
            let binds: Vec<J> = shared.collect();
            // (Its own four levels down are five in the host's: said.)
            // (And its own one, two or three down that no key of the host's can say.)
            deeper += usize::from(
                through.is_some()
                    && theirs.iter().any(|(key, (into, _))| key >> 48 == 0 && depth(*key) >= 1 && from(*key, into).and_then(|key| mine.get(&key)).is_none()),
            );
            if binds.is_empty() {
                continue;
            }
            let mut binds = BTreeMap::from([(name.clone(), binds)]);
            if let Some(artboard) = children.get_mut(host) {
                attach(artboard, &mut binds);
            }
        }
    }
    for _ in 0..deeper {
        r.leave("view-model properties that are view models, artboards, pictures and the like");
    }
    for _ in 0..copied {
        r.leave(COPIED);
    }
    if short > 0 {
        r.leave("the values of a component list's items, past what a file may have of them (they start as their artboard has them)");
    }
    // What a nested artboard's inputs are given starts them there.
    // (One given a value twice has the last, as Rive's is set in turn; one that is keyed too, its keys'.)
    // (A bool's value to a bool, a number's to a number: what is of another kind is none
    // that Rive gives.)
    let fits = |input: &&(String, &str), kind: &str| kind.strip_prefix("Nested") == input.1.strip_prefix("StateMachine");
    let fitting = || given.iter().filter(|g| r.inputs.get(&(g.2, g.3, g.4)).is_some_and(|input| fits(&input, g.5)));
    let fed: BTreeSet<_> = fitting().filter(|g| r.fed.contains_key(&g.7)).map(|g| (g.1, g.3, g.4)).collect();
    let last: BTreeMap<_, usize> = fitting().filter(|g| !r.fed.contains_key(&g.7) && (g.8 || g.5 != "NestedTrigger")).map(|g| ((g.1, g.3, g.4), g.7)).collect();
    for (board, nest, of, machine, input, kind, value, place, said) in given {
        // (One given nothing is given its kind's own, false or 0: Rive's applies every nested
        // input's value as the nested machine starts, `NestedStateMachine::initializeAnimation`.
        // A trigger's is to fire, and one that is given nothing fires nothing.)
        if !said && !r.fed.contains_key(&place) && kind == "NestedTrigger" {
            continue;
        }
        let takes = r.inputs.get(&(of, machine, input)).filter(|input| fits(input, kind));
        let one = (nest, machine, input);
        if takes.is_some() && !r.fed.contains_key(&place) && (fed.contains(&one) || last.get(&one).is_some_and(|last| *last != place)) {
            continue;
        }
        match (takes, r.names.get(&nest)) {
            (Some((into, _)), Some(name)) => {
                // (One that is keyed is bound to the Property its keys key.)
                let given = match r.fed.get(&place) {
                    Some(fed) if r.shared.contains(&place) => json!({ "type": "Bind", "source": fed, "into": into, "direction": "twoWay" }),
                    Some(fed) => json!({ "type": "Bind", "source": fed, "into": into }),
                    None => json!({ "type": "Start", "into": into, "value": value }),
                };
                let mut binds = BTreeMap::from([(name.clone(), vec![given])]);
                if let Some(artboard) = children.get_mut(board) {
                    attach(artboard, &mut binds);
                }
            }
            (None, _) if r.shared.contains(&place) => {
                r.leave("what a listener does to a nested artboard's input that is none of its machines', or of another kind (it sets a Property of its own)")
            }
            (None, _) if r.fed.contains_key(&place) => {
                r.leave("keys of a nested artboard's input that is none of its machines', or of another kind (they key a Property of their own)")
            }
            (None, _) => r.leave(
                "values given to the inputs of a nested artboard that are none of its machines', or of another kind (they are as that artboard has them)",
            ),
            (_, None) => r.leave("values given to the inputs of a nested artboard that is not in the document"),
        }
    }
    // The pictures that an Image shows and the fonts that a Text is in, before the
    // artboards: each with its bytes as the file has them (a host decodes a picture),
    // and a picture's size where the file says it.
    let stored = |(asset, name): (&usize, &String)| {
        let mut o = json!({ "type": objects[*asset].name(), "name": name });
        for side in ["width", "height"].into_iter().filter(|side| objects[*asset].name() == "ImageAsset" && objects[*asset].f(side, 0.0) > 0.0) {
            o[side] = num(objects[*asset].f(side, 0.0));
        }
        if let Some(Val::Bytes(bytes)) = objects[asset + 1].get("bytes") {
            o["bytes"] = json!(zuri_core::json::base64_encode(bytes));
        }
        o
    };
    children.splice(0..0, r.pictures.iter().map(stored));
    // (One with bytes that nothing drawn is of: of what is hidden, or of what is left out.
    // One with none, hosted elsewhere, that nothing is of has nothing to leave out.)
    for (class, why) in [
        ("ImageAsset", "pictures that nothing drawn shows"),
        ("FontAsset", "fonts that no text that is drawn is in"),
        ("AudioAsset", "sounds that no event plays"),
    ] {
        let unseen = r.assets.iter().filter(|asset| r.held(**asset, class) && !r.pictures.contains_key(*asset)).count();
        if unseen > 0 {
            r.left.insert(why.into(), unseen);
        }
    }
    if strangers > 0 {
        r.left.insert("objects of no known kind among the file's assets (an Image after them may show another picture than its own)".into(), strangers);
    }
    let notes = r.left.iter().map(|(what, count)| if *count > 1 { format!("{what} ({count})") } else { what.clone() }).collect();
    Ok((json!({ "zuri": 1, "children": children }), notes))
}
