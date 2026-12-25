//! Lottie (the JSON that Bodymovin and others write) to Zuri source: the layers of the
//! composition as Nodes and Shapes, and one Animation with a Track for every property
//! the file keys. What Zuri has nothing for is left out and named in the notes.
//!
//! Read against the Lottie specification (lottie.github.io/lottie-spec, 2026-11-18) and,
//! for what it leaves unsaid (the first layer is the one on top; a parent hands on its
//! transform and not its opacity), lottiefiles.github.io/lottie-docs.

use crate::boolean;
use serde_json::{json, Map, Value as J};
use std::collections::BTreeSet;
use zuri_core::geom::{pt, El, Mat, P};
use zuri_core::{Error, Result};

type Obj = Map<String, J>;

/// One keyframe: when, the value there, and how the way to the next one goes (the two
/// handles of its curve: out x, out y, in x, in y, each a number for every dimension).
#[derive(Clone)]
struct Kf {
    t: f64,
    s: Vec<f64>,
    hold: bool,
    ease: Option<[Vec<f64>; 4]>,
}

pub(crate) fn nums(v: &J) -> Vec<f64> {
    match v {
        J::Array(a) => a.iter().filter_map(J::as_f64).collect(),
        _ => v.as_f64().into_iter().collect(),
    }
}

/// To three decimals, which is finer than a pixel shows and keeps the source readable.
pub(crate) fn num(v: f64) -> J {
    // (Nothing added to nothing below nothing is nothing: no "-0.0".)
    json!((v * 1000.0).round() / 1000.0 + 0.0)
}

/// How many parents of a layer are taken: a document is read no more than 128 objects and lists
/// deep, and each is one of both.
const DEEPEST: usize = 50;

/// `more` among what `o` holds, after it (a slot's Binds that `set` gave it).
fn hold(o: &mut Obj, more: Vec<J>) {
    match o.get_mut("children").and_then(J::as_array_mut) {
        Some(children) => children.extend(more),
        None => drop(o.insert("children".into(), J::Array(more))),
    }
}

fn obj(ty: &str) -> Obj {
    Obj::from_iter([("type".to_string(), json!(ty))])
}

/// The keyframes of a property as they are written, whatever their values are. A value
/// that is not keyed has none.
fn frames(prop: &J) -> &[J] {
    prop["k"].as_array().filter(|a| a.first().is_some_and(J::is_object)).map_or(&[], Vec::as_slice)
}

/// The value keyframe `n` gives. Files from before 2018 give the last key none: it is
/// where the one before ends, or (null here) where that one is when it holds.
fn value(frames: &[J], n: usize) -> &J {
    match (&frames[n]["s"], n.checked_sub(1).map(|before| &frames[before]["e"])) {
        (J::Null, Some(end)) => end,
        (s, _) => s,
    }
}

/// The keyframes of a property of numbers; one, at no time, for a value that is not keyed.
fn keys(prop: &J) -> Vec<Kf> {
    keys_as(prop, &nums)
}

/// The keyframes of a property, each value as `read` makes numbers of it.
fn keys_as(prop: &J, read: &dyn Fn(&J) -> Vec<f64>) -> Vec<Kf> {
    let frames = frames(prop);
    if frames.is_empty() {
        return vec![Kf { t: 0.0, s: read(&prop["k"]), hold: false, ease: None }];
    }
    // (The values one after another: a key of none is where the one before it is.)
    let mut last = Vec::new();
    let mut key = |(n, f): (usize, &J)| {
        if n == 0 || !f["s"].is_null() || !frames[n - 1]["e"].is_null() {
            last = read(value(frames, n));
        }
        let ease = (f["o"].is_object() && f["i"].is_object()).then(|| [&f["o"]["x"], &f["o"]["y"], &f["i"]["x"], &f["i"]["y"]].map(nums));
        Kf { t: f["t"].as_f64().unwrap_or(0.0), s: last.clone(), hold: f["h"].as_f64() == Some(1.0), ease }
    };
    frames.iter().enumerate().map(&mut key).collect()
}

/// The curve from a key to the next, for one dimension of its value: out x, out y, in
/// x, in y. (In time a handle stays between its two keys; in value it may go past them.)
fn curve(k: &Kf, dim: usize) -> [f64; 4] {
    let Some(e) = &k.ease else { return [0.0, 0.0, 1.0, 1.0] };
    let handle = |n: usize, rest: f64| e[n].get(dim).or(e[n].first()).copied().unwrap_or(rest);
    [handle(0, 0.0).clamp(0.0, 1.0), handle(1, 0.0), handle(2, 1.0).clamp(0.0, 1.0), handle(3, 1.0)]
}

/// What the keys are at frame `p`, as a key there whose curve is the part of the way
/// from `p` to `q` (both between the same two keys, `p` first).
fn at(keys: &[Kf], p: f64, q: f64) -> Kf {
    let n = keys.iter().rposition(|k| k.t <= p).unwrap_or(0);
    let (a, b) = (&keys[n], keys.get(n + 1));
    let Some(b) = b.filter(|b| !a.hold && a.t <= p && b.t > a.t) else {
        // Before the first key, after the last, or at one that holds: it stands.
        return Kf { t: p, s: a.s.clone(), hold: a.hold && b.is_some(), ease: None };
    };
    if p == a.t && q == b.t {
        return a.clone();
    }
    let part = |f: f64| ((f - a.t) / (b.t - a.t)).clamp(0.0, 1.0);
    // For each curve of the key: its four points, in time and in value, from `p` to `q`.
    let cut = |dim: usize| {
        let c = curve(a, dim);
        let (xs, ys) = ([0.0, c[0], c[2], 1.0], [0.0, c[1], c[3], 1.0]);
        // (A point of the curve by three steps between its points: with the steps at two
        // places, the points of the part between those places.)
        let blossom = |v: [f64; 4], r: f64, s: f64, t: f64| {
            let mix = |a: f64, b: f64, by: f64| a + (b - a) * by;
            let (a0, a1, a2) = (mix(v[0], v[1], r), mix(v[1], v[2], r), mix(v[2], v[3], r));
            mix(mix(a0, a1, s), mix(a1, a2, s), t)
        };
        // Where along the curve the time is `u`: time only goes forward along it.
        let along = |u: f64| {
            let half = |(lo, hi): (f64, f64), _| {
                let mid = (lo + hi) / 2.0;
                if blossom(xs, mid, mid, mid) < u {
                    (mid, hi)
                } else {
                    (lo, mid)
                }
            };
            (0..40).fold((0.0, 1.0), half).0
        };
        let (r, s) = (along(part(p)), along(part(q)));
        [xs, ys].map(|v| [blossom(v, r, r, r), blossom(v, r, r, s), blossom(v, r, s, s), blossom(v, s, s, s)])
    };
    let cuts: Vec<[[f64; 4]; 2]> = (0..a.ease.as_ref().map_or(1, |e| e.iter().map(Vec::len).max().unwrap_or(1)).max(1)).map(cut).collect();
    let of = |dim: usize| &cuts[dim.min(cuts.len() - 1)];
    let s = a.s.iter().enumerate().map(|(dim, v)| v + (b.s.get(dim).unwrap_or(v) - v) * of(dim)[1][0]).collect();
    // Each handle as a part of the way from the first point to the last (the half way point, where there is no way).
    let handle = |which: usize, axis: usize| {
        cuts.iter()
            .map(|c| if c[axis][3] == c[axis][0] { [0.0, 1.0 / 3.0, 2.0 / 3.0][which] } else { (c[axis][which] - c[axis][0]) / (c[axis][3] - c[axis][0]) })
            .collect::<Vec<f64>>()
    };
    Kf { t: p, s, hold: false, ease: Some([handle(1, 0), handle(1, 1), handle(2, 0), handle(2, 1)]) }
}

/// The keys as they are through a time remap. Each of its `knots` says what frame
/// within shows at a frame of the composition around: between two knots the frames
/// within go by evenly, forwards or backwards, and before the first and after the
/// last they stand.
/// `room`: how many more numbers the file's remaps may write beyond those they were
/// given, a key being `weight` numbers; what is written is taken off it, and a
/// stretch that would write more than is left is passed over (with none left there
/// is no key more than was given: remaps in remaps would double them otherwise).
fn remap(keys: &[Kf], knots: &[(f64, f64)], (room, weight): (&mut usize, usize)) -> Vec<Kf> {
    let stand = |t: f64, f: f64| Kf { t, hold: true, ease: None, ..at(keys, f, f) };
    // (Before any stretch, and where there is none: it stands at the first knot.)
    let mut out: Vec<Kf> = knots.first().map(|(t, f)| stand(*t, *f)).into_iter().collect();
    let push = |out: &mut Vec<Kf>, key: Kf| {
        // (A key that stands where the one before it stands says nothing; nor does one between two
        // of its value.)
        if key.hold && out.last().is_some_and(|last| last.hold && last.s == key.s) {
            return;
        }
        if out.len() >= 2 && out[out.len() - 1].s == key.s && out[out.len() - 2].s == key.s {
            out.pop();
        }
        // (Where one stretch ends the next begins: its key is the one that says how to go on.)
        out.pop_if(|last| last.t >= key.t);
        out.push(key);
    };
    // A frame that is a key's but for a hair is the key's: the key keeps its own curve.
    let snap = |f: f64| keys.get(keys.partition_point(|k| k.t < f - 1e-6)).map(|k| k.t).filter(|t| (t - f).abs() < 1e-6).unwrap_or(f);
    let grown = |keys_now: usize| keys_now.saturating_sub(keys.len()) * weight;
    let (mut before, mut spent) = (knots.first().copied().unwrap_or_default(), false);
    for &(tb, fb) in knots.iter().skip(1) {
        let ((ta, fa), fb) = ((before.0, snap(before.1)), snap(fb));
        // The keys the stretch goes over, found by halving: a remap that goes back and
        // forth looks at its own each time, not at all of them.
        let (lo, hi) = (fa.min(fb), fa.max(fb));
        let from = keys.partition_point(|k| k.t <= lo);
        let within = &keys[from..keys.partition_point(|k| k.t < hi).max(from)];
        // (A knot before the last one that was taken is passed over. So is a stretch
        // that there is no room for, and then there is room for no more.)
        if tb < ta || grown(out.len() + within.len() + 2) > *room {
            spent |= tb >= ta;
            continue;
        }
        before = (tb, fb);
        // Two knots at one time are a jump: two keys there, what it came to and what it
        // is from there on.
        if tb == ta {
            if fa != fb {
                out.push(stand(tb, fb));
            }
            continue;
        }
        if fa != fb {
            let mut marks: Vec<f64> = [lo].into_iter().chain(within.iter().map(|k| k.t)).chain([hi]).collect();
            marks.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
            if fb < fa {
                marks.reverse();
            }
            for step in marks.windows(2) {
                let (p, q) = (step[0], step[1]);
                let mut key = at(keys, p.min(q), p.max(q));
                key.t = ta + (p - fa) / (fb - fa) * (tb - ta);
                if q < p {
                    // Backwards: where it comes from is what is at `p`. Then the same curve
                    // from its other end; or, through a key that holds, that key at once
                    // (two keys at one time: what was come to, and the jump).
                    let from = Kf { s: at(keys, p, p).s, ..key.clone() };
                    if key.hold {
                        push(&mut out, from);
                        out.push(key);
                        continue;
                    }
                    key = Kf { ease: from.ease.map(|[ox, oy, ix, iy]| [ix, iy, ox, oy].map(|h| h.into_iter().map(|v| 1.0 - v).collect())), ..from };
                }
                push(&mut out, key);
            }
        } else {
            push(&mut out, stand(ta, fa));
        }
        push(&mut out, stand(tb, fb));
    }
    *room = if spent { 0 } else { room.saturating_sub(grown(out.len())) };
    out
}

/// The keys of a composition on the artboard's timeline. `room`: see `remap`.
fn retime(mut keys: Vec<Kf>, time: &Time, room: (&mut usize, usize)) -> Vec<Kf> {
    for pace in time {
        match pace {
            Pace::Line { at, pace } => keys.iter_mut().for_each(|k| k.t = at + pace * k.t),
            Pace::Knots(knots) => keys = remap(&keys, knots, (&mut *room.0, room.1)),
        }
    }
    keys
}

/// A Lottie color (0 to 1 a channel) with an opacity of 0 to 1 as its alpha.
pub(crate) fn hex(c: &[f64], opacity: f64) -> J {
    // (Files from before 2017 give 0 to 255.)
    let unit = if c.iter().take(3).any(|v| *v > 1.0) { 1.0 } else { 255.0 };
    let ch = |i: usize| ((c.get(i).copied().unwrap_or(0.0) * unit).clamp(0.0, 255.0) + 0.5) as u32;
    let a = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    json!(zuri_core::json::format_color(a << 24 | ch(0) << 16 | ch(1) << 8 | ch(2)))
}

/// A Lottie bezier as numbers: for each of its points the point, the handle that
/// comes into it and the one that goes out of it, both from the point.
fn flat(b: &J) -> Vec<f64> {
    let b = if b.is_array() { &b[0] } else { b };
    let at = |key: &str, n: usize, d: usize| b[key][n][d].as_f64().unwrap_or(0.0);
    (0..b["v"].as_array().map_or(0, Vec::len)).flat_map(|n| ["v", "i", "o"].into_iter().flat_map(move |key| [at(key, n, 0), at(key, n, 1)])).collect()
}

/// SVG path data for the numbers of a bezier. `flip`: gone round the other way.
fn path(b: &[f64], closed: bool, flip: bool) -> String {
    let mut points: Vec<[f64; 6]> = b.as_chunks::<6>().0.to_vec();
    if flip {
        points.reverse();
        points.iter_mut().for_each(|p| *p = [p[0], p[1], p[4], p[5], p[2], p[3]]);
    }
    let closed = closed && points.len() > 1;
    // (To three decimals, and a whole number without a point.)
    let n = |v: f64| ((v * 1000.0).round() / 1000.0 + 0.0).to_string();
    let mut d = String::new();
    for k in 0..points.len() + closed as usize {
        let to = points[k % points.len()];
        if k == 0 {
            d += &format!("M{} {}", n(to[0]), n(to[1]));
        } else {
            let from = points[k - 1];
            d += &format!(" C{} {} {} {} {} {}", n(from[0] + from[4]), n(from[1] + from[5]), n(to[0] + to[2]), n(to[1] + to[3]), n(to[0]), n(to[1]));
        }
    }
    d + if closed { " Z" } else { "" }
}

/// The corners of a Lottie star (with an `inner` radius) or polygon as a Lottie path, as
/// lottie-web's PolystarShape places them: round `centre`, from the top, a whole number of
/// `points` (no fewer than 3 nor more than 1000, as a Star is), turned `rotation` degrees,
/// and the other way round where `back` (direction 3).
fn polystar(points: f64, outer: f64, inner: Option<f64>, rotation: f64, centre: [f64; 2], back: bool) -> J {
    let count = points.floor().clamp(3.0, 1e3) as usize * if inner.is_some() { 2 } else { 1 };
    let step = std::f64::consts::TAU / count as f64 * if back { -1.0 } else { 1.0 };
    let start = rotation.to_radians() - std::f64::consts::FRAC_PI_2;
    let corner = |n: usize| {
        let (r, angle) = (if n % 2 == 1 { inner.unwrap_or(outer) } else { outer }, start + step * n as f64);
        [centre[0] + r * angle.cos(), centre[1] + r * angle.sin()]
    };
    json!({ "c": true, "v": (0..count).map(corner).collect::<Vec<_>>(), "i": vec![[0.0; 2]; count], "o": vec![[0.0; 2]; count] })
}

/// The numbers of a bezier with its corners rounded by `radius`, as lottie-web does it
/// (its RoundCornersModifier, read 2026-11-29): where `corners` says a point is one
/// (both its handles lie on it), two points take its place, each `radius` from it
/// along the side to its neighbour and no further than the middle of that side, with a
/// handle back toward the corner, 0.5519 of the way. (The ends of an open path are no
/// corners.)
fn rounded(b: &[f64], radius: f64, corners: &[bool]) -> Vec<f64> {
    let points = b.as_chunks::<6>().0;
    let (len, mut out) = (points.len(), Vec::new());
    for (n, p) in points.iter().enumerate() {
        if corners.get(n) != Some(&true) {
            out.extend(p);
            continue;
        }
        // Toward the point before, and then toward the one after.
        for (side, first) in [(points[(n + len - 1) % len], true), (points[(n + 1) % len], false)] {
            let (dx, dy) = (side[0] - p[0], side[1] - p[1]);
            let apart = dx.hypot(dy);
            let part = if apart > 0.0 { (apart / 2.0).min(radius) / apart } else { 0.0 };
            let (x, y) = (p[0] + dx * part, p[1] + dy * part);
            let back = [(p[0] - x) * 0.5519, (p[1] - y) * 0.5519];
            out.extend(if first { [x, y, 0.0, 0.0, back[0], back[1]] } else { [x, y, back[0], back[1], 0.0, 0.0] });
        }
    }
    out
}

/// The keys of a number with a key more wherever, between two of them, the number
/// comes to one of `stops`: the curve from the one to the other is cut there.
// ponytail: where the number goes past a stop and comes back between two keys (a
// curve that swings past its ends), one of the crossings gets the key.
fn stopped(keys: &[Kf], stops: &[f64]) -> Vec<Kf> {
    let value = |k: &Kf| k.s.first().copied().unwrap_or(0.0);
    let mut out = Vec::new();
    for pair in keys.windows(2) {
        let a = value(&pair[0]);
        // (Two keys at one frame, a jump, have nothing between them.)
        if pair[1].t <= pair[0].t {
            out.push(pair[0].clone());
            continue;
        }
        // The frame at which it is at `stop`: on the side of the first key before it.
        // (One it does not come to between the two is found at an end of the way, where a key is.)
        let frame = |stop: &f64| {
            let half = |(lo, hi): (f64, f64), _| {
                let mid = (lo + hi) / 2.0;
                if (value(&at(keys, mid, mid)) < *stop) == (a < *stop) {
                    (mid, hi)
                } else {
                    (lo, mid)
                }
            };
            (0..40).fold((pair[0].t, pair[1].t), half).1
        };
        let mut cuts: Vec<f64> = stops.iter().map(frame).chain([pair[0].t, pair[1].t]).collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        out.extend(cuts.windows(2).map(|cut| at(keys, cut[0], cut[1])));
    }
    out.extend(keys.last().cloned());
    out
}

/// A Lottie property with each of its numbers changed, at every key: `to(number, which
/// of the value's numbers it is)`. One that is not there is `rest`.
fn mapped(prop: &J, rest: J, to: &dyn Fn(f64, usize) -> f64) -> J {
    let each = |v: &J| nums(v).into_iter().enumerate().map(|(dim, n)| to(n, dim)).collect::<J>();
    let mut out = if !prop.is_object() { json!({ "a": 0, "k": rest }) } else { prop.clone() };
    if frames(prop).is_empty() {
        out["k"] = each(&out["k"]);
    } else {
        for key in out["k"].as_array_mut().into_iter().flatten() {
            for field in ["s", "e"] {
                if !key[field].is_null() {
                    key[field] = each(&key[field]);
                }
            }
        }
    }
    out
}

/// What changes a Lottie shape from after it in its list: the first trim and the first
/// rounding of corners there, or else those that change the group it is in.
#[derive(Clone, Copy, Default)]
struct Mods<'a> {
    trim: Option<&'a J>,
    round: Option<&'a J>,
    offset: Option<&'a J>,
}

/// How the frames of a composition are those of the one around it: a precomposition
/// starts at a frame of that one and can go at a pace of its own, or says for some
/// frames of that one which of its own show (a time remap: its knots).
#[derive(Clone)]
enum Pace {
    Line { at: f64, pace: f64 },
    Knots(Vec<(f64, f64)>),
}

/// From a composition's frames to the artboard's timeline: its own Pace, then that of
/// the composition around it, and so on outwards.
type Time = [Pace];

/// What a layer is cut to: Shapes by name, each with whether its rule is even-odd.
type Cuts = Vec<(String, bool)>;
/// A matte's outline; how bright it is all over where it is one still color (what a matte by
/// brightness shows its layer by); and how opaque it is, its layer's opacity times its Fill's
/// (0 to 1); when it is there: from frame 0 on, whether it is, each time that changes; and its
/// layer's opacity where that is keyed (and nothing else of its opacity is): the third is then
/// the rest of it; and how bright it is at each key of its color times its opacity, where it is one
/// Fill whose color alone is keyed (Zuri's Keys).
type Matte = (Cuts, Option<f64>, f64, Vec<(f64, bool)>, Option<J>, Option<Vec<J>>, bool, String);

/// A Clip to a cut; `invert`: to all but it.
fn clip((source, evenodd): &(String, bool), invert: bool) -> J {
    let mut clip = obj("Clip");
    clip.insert("source".into(), json!(source));
    if *evenodd {
        clip.insert("fillRule".into(), json!("evenodd"));
    }
    if invert {
        clip.insert("invert".into(), json!(true));
    }
    J::Object(clip)
}

/// Each Shape among `nodes` that has a Fill or a Stroke, with the opacity of the Nodes about
/// it as written (times `opacity`); the names of those Nodes go to `names`.
fn painted<'a>(nodes: &'a [J], opacity: f64, names: &mut Vec<String>, out: &mut Vec<(&'a J, f64)>) {
    for node in nodes {
        if node["type"] == "Shape" && draws(std::slice::from_ref(node)) > 0 {
            out.push((node, opacity));
        } else if let Some(children) = node["children"].as_array() {
            let before = out.len();
            painted(children, opacity * node["opacity"].as_f64().unwrap_or(1.0), names, out);
            if out.len() > before {
                names.extend(node["name"].as_str().map(String::from));
            }
        }
    }
}

/// How heavy a font of the file is: its `fWeight`, or as its style says, as lottie-web's
/// getFontProperties (400 where it says nothing).
fn weight(font: &J) -> f32 {
    let named = font["fWeight"].as_f64().or_else(|| font["fWeight"].as_str()?.parse().ok());
    let said = font["fStyle"].as_str().unwrap_or("").split(' ').fold(400.0, |w, word| match word.to_ascii_lowercase().as_str() {
        "bold" => 700.0,
        "black" => 900.0,
        "medium" => 500.0,
        "regular" | "normal" => 400.0,
        "light" | "thin" => 200.0,
        _ => w,
    });
    named.unwrap_or(said) as f32
}

/// The letters of `text` that a font has, as Lottie's `chars` give them: by a size of 100, down
/// from the baseline, each its outlines (a curve of TrueType's as the cubic it is) and how far on
/// it goes, at `weight` where the font has that axis. None where it is no font.
fn letters_of(font: &[u8], weight: f32, text: &[String]) -> Option<Vec<J>> {
    let mut face = ttf_parser::Face::parse(font, 0).ok()?;
    face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), weight);
    let k = 100.0 / f32::from(face.units_per_em());
    let mut seen = BTreeSet::new();
    let letters = text.iter().filter(|c| seen.insert(c.as_str())).filter_map(|c| {
        let id = face.glyph_index(c.chars().next()?)?;
        // (Each outline its points, each with its handles in and out as Lottie writes them: from it.)
        let mut outlines: Vec<Vec<[P; 3]>> = Vec::new();
        for el in zuri_core::text::outline(&face, id, Mat::trs(0.0, 0.0, 0.0, k, -k)) {
            match (el, outlines.last_mut()) {
                (El::M(p), _) => outlines.push(vec![[p, P::default(), P::default()]]),
                (El::L(p), Some(c)) => c.push([p, P::default(), P::default()]),
                (El::C(a, b, p), Some(c)) => {
                    c.last_mut().into_iter().for_each(|last| last[2] = pt(a.x - last[0].x, a.y - last[0].y));
                    c.push([p, pt(b.x - p.x, b.y - p.y), P::default()]);
                }
                _ => {}
            }
        }
        let point = |p: &P| json!([num(f64::from(p.x)), num(f64::from(p.y))]);
        let it: Vec<J> = outlines
            .iter()
            .map(|c| {
                let part = |n: usize| c.iter().map(|v| point(&v[n])).collect::<Vec<J>>();
                json!({ "ty": "sh", "ks": { "a": 0, "k": { "c": true, "v": part(0), "i": part(1), "o": part(2) } } })
            })
            .collect();
        Some(json!({ "ch": c, "w": f32::from(face.glyph_hor_advance(id).unwrap_or(0)) * k, "data": { "shapes": [{ "ty": "gr", "it": it }] } }))
    });
    Some(letters.collect())
}

/// A text color as written (0 to 1, or 0 to 255 in old files), as red, green and blue from 0
/// to 1 (black where there is none).
fn text_color(c: &J) -> [f64; 3] {
    let c = nums(c);
    let unit = if c.iter().take(3).any(|v| *v > 1.0) { 255.0 } else { 1.0 };
    std::array::from_fn(|d| c.get(d).copied().unwrap_or(0.0) / unit)
}

/// Samples on a straight line between their neighbours left out (each value within a
/// thousandth of it), and the last one that is the same as the first after it.
fn straight(samples: &[Kf]) -> Vec<Kf> {
    let mut kept: Vec<Kf> = Vec::new();
    for (n, k) in samples.iter().enumerate() {
        let (Some(a), Some(b)) = (kept.last(), samples.get(n + 1)) else {
            kept.push(k.clone());
            continue;
        };
        let on = (b.t - a.t).abs() > 0.0 && k.s.iter().enumerate().all(|(d, v)| (a.s[d] + (b.s[d] - a.s[d]) * (k.t - a.t) / (b.t - a.t) - v).abs() < 1e-3);
        if !on {
            kept.push(k.clone());
        }
    }
    if kept.iter().all(|k| k.s == kept[0].s) {
        kept.truncate(1);
    }
    kept
}

/// A range selector's values at a frame: start, end, offset (in percent of the count, or as
/// places with `index`), amount (0 to 1), smoothness, ease high and low, and its shape.
struct Sel {
    s: f64,
    e: f64,
    o: f64,
    a: f64,
    sm: f64,
    xe: f64,
    ne: f64,
    index: bool,
    shape: i64,
}

/// How much of an animator the letter at `place` of `total` takes: lottie-web's
/// `TextSelectorProperty.getMult`.
fn share(sel: &Sel, place: f64, total: f64) -> f64 {
    let divisor = if sel.index { 1.0 } else { 100.0 / total.max(1.0) };
    let (o, mut s, mut e) = (sel.o / divisor, sel.s / divisor, sel.e / divisor);
    (s, e) = (s + o, e + o);
    if s > e {
        (s, e) = (e, s);
    }
    let (mut x1, mut y1, mut x2, mut y2) = (0.0, 0.0, 1.0, 1.0);
    if sel.ne > 0.0 {
        x1 = sel.ne / 100.0;
    } else {
        y1 = -sel.ne / 100.0;
    }
    if sel.xe > 0.0 {
        x2 = 1.0 - sel.xe / 100.0;
    } else {
        y2 = 1.0 + sel.xe / 100.0;
    }
    let ramp = |ind: f64| (0.5 / (e - s) + (ind - s) / (e - s)).clamp(0.0, 1.0);
    let mult = eased(
        x1,
        y1,
        x2,
        y2,
        match sel.shape {
            2 => {
                if e == s {
                    (place >= e) as u8 as f64
                } else {
                    ramp(place)
                }
            }
            3 => {
                if e == s {
                    (place < e) as u8 as f64
                } else {
                    1.0 - ramp(place)
                }
            }
            4 => {
                if e == s {
                    0.0
                } else {
                    let m = ramp(place);
                    if m < 0.5 {
                        m * 2.0
                    } else {
                        1.0 - 2.0 * (m - 0.5)
                    }
                }
            }
            5 => {
                if e == s {
                    0.0
                } else {
                    let (tot, ind) = (e - s, (place + 0.5 - s).clamp(0.0, e - s));
                    let (x, a) = (-tot / 2.0 + ind, tot / 2.0);
                    (1.0 - x * x / (a * a)).max(0.0).sqrt()
                }
            }
            6 => {
                if e == s {
                    0.0
                } else {
                    let ind = (place + 0.5 - s).clamp(0.0, e - s);
                    (1.0 + (std::f64::consts::PI + std::f64::consts::TAU * ind / (e - s)).cos()) / 2.0
                }
            }
            _ => {
                if place >= s.floor() {
                    if place - s < 0.0 {
                        (e.min(1.0) - (s - place)).clamp(0.0, 1.0)
                    } else {
                        (e - place).clamp(0.0, 1.0)
                    }
                } else {
                    0.0
                }
            }
        },
    );
    // (Smoothness narrows the range from the middle: lottie-web's.)
    let mult = if sel.sm == 100.0 {
        mult
    } else {
        let smooth = (sel.sm / 100.0).max(1e-8);
        let threshold = 0.5 - smooth / 2.0;
        if mult < threshold {
            0.0
        } else {
            ((mult - threshold) / smooth).min(1.0)
        }
    };
    mult * sel.a
}

/// A cubic ease from (0, 0) to (1, 1) by its two handles, at `x` (as a key's curve is).
fn eased(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let from = Kf { t: 0.0, s: vec![0.0], hold: false, ease: Some([vec![x1], vec![y1], vec![x2], vec![y2]]) };
    at(&[from, Kf { t: 1.0, s: vec![1.0], hold: false, ease: None }], x, x).s[0]
}

/// The animators that move a text's letters (by a range selector: lottie-web takes `t` 1 for an
/// expression's), when one of them changes a place, a size, a turn, an opacity or the fill's
/// color (`fill`). What else they do is said.
fn animated<'a>(animators: &[&'a J], fill: [f64; 3], notes: &mut BTreeSet<&'static str>) -> Vec<&'a J> {
    let at_rest = |prop: &J, rest: f64| prop.is_null() || frames(prop).is_empty() && nums(&prop["k"]).iter().all(|v| *v == rest);
    let mut kept = Vec::new();
    for a in animators.iter().copied() {
        if a["s"]["t"] == 1 {
            notes.insert("text animators by an expression selector");
            continue;
        }
        if a["s"]["rn"] == 1 {
            notes.insert("text animators that take their letters at random (they take them in order)");
        }
        let props = a["a"].as_object().into_iter().flatten();
        // (At rest: an opacity at 100, a stroke's color never, anything else at 0: a blur, a
        // skew, an offset.)
        let rest = |key: &str| match key {
            "fo" | "so" => Some(100.0),
            "sc" => None,
            _ => Some(0.0),
        };
        let taken = ["p", "s", "r", "o", "fc", "fh", "fs", "fb", "t"];
        if props.filter(|(k, _)| !taken.contains(&k.as_str())).any(|(k, v)| rest(k).is_none_or(|r| !at_rest(v, r))) {
            notes.insert("text animators' anchor, skew, 3D turns, stroke, or the like");
        }
        let p = &a["a"];
        let colored = !p["fc"].is_null() && (!frames(&p["fc"]).is_empty() || text_color(&p["fc"]["k"]) != fill)
            || ["fh", "fs", "fb"].iter().any(|k| !at_rest(&p[*k], 0.0));
        if !at_rest(&p["p"], 0.0) || !at_rest(&p["s"], 100.0) || !at_rest(&p["r"], 0.0) || !at_rest(&p["o"], 100.0) || !at_rest(&p["t"], 0.0) || colored {
            kept.push(a);
        }
    }
    kept
}

/// The paths (`sh`) among Lottie shape items, in their groups too.
fn paths<'a>(items: &'a J, out: &mut Vec<&'a J>) {
    for item in items.as_array().into_iter().flatten() {
        match item["ty"].as_str() {
            Some("sh") => out.push(item),
            Some("gr") => paths(&item["it"], out),
            _ => {}
        }
    }
}

/// The frames of a composition its timeline `time` shows of the artboard's first `end`: each of
/// its paces undone, from the outermost in (a time remap shows the frames its knots go between).
fn seen(time: &Time, end: f64) -> (f64, f64) {
    time.iter().rev().fold((0.0, end), |(lo, hi), pace| match pace {
        Pace::Line { at, pace } if *pace != 0.0 => {
            let (a, b) = ((lo - at) / pace, (hi - at) / pace);
            (a.min(b), a.max(b))
        }
        Pace::Line { .. } => (lo, hi),
        Pace::Knots(knots) if !knots.is_empty() => knots.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), k| (lo.min(k.1), hi.max(k.1))),
        Pace::Knots(_) => (lo, hi),
    })
}

/// What of `nodes` a matte cuts by: what is drawn, without Clips, the Shapes no paint draws
/// (what Clips clip by) and what stays at no opacity (a matte in it: not one `keyed` has keys of
/// its opacity, which comes in later).
fn outlines_only(nodes: &mut Vec<J>, keyed: &BTreeSet<String>) {
    let hidden = |n: &J| n["opacity"].as_f64() == Some(0.0) && !n["name"].as_str().is_some_and(|name| keyed.contains(name));
    nodes.retain(|n| n["type"] != "Clip" && !hidden(n) && !(n["type"] == "Shape" && draws(std::slice::from_ref(n)) == 0));
    for children in nodes.iter_mut().filter_map(|n| n.get_mut("children").and_then(J::as_array_mut)) {
        outlines_only(children, keyed);
    }
}

/// The outline of a still Rectangle, Ellipse, Polygon, Star or Path that the importer wrote,
/// where it stands, as polygons (its curves flattened to a twentieth of a unit). None where it is
/// keyed or bound (it has a name or binds) or is none of those.
fn outline_of(o: &J) -> Option<boolean::Polygons> {
    let f = |key: &str, rest: f32| o.get(key).and_then(J::as_f64).map_or(rest, |v| v as f32);
    let path = match o["type"].as_str() {
        _ if o.get("name").is_some() || o.get("children").is_some() => return None,
        Some("Rectangle") => zuri_core::geom::rect(f("width", 0.0), f("height", 0.0), [f("radius", 0.0); 4]),
        Some("Ellipse") => zuri_core::geom::ellipse(f("width", 0.0), f("height", 0.0)),
        Some(kind @ ("Polygon" | "Star")) => {
            zuri_core::geom::star(o["points"].as_u64().unwrap_or(5) as u32, f("width", 0.0), f("height", 0.0), f("innerRadius", 0.5), kind == "Star")
        }
        Some("Path") => zuri_core::geom::parse_svg_path(o["d"].as_str()?).ok()?,
        _ => return None,
    };
    let place = Mat::trs(f("x", 0.0), f("y", 0.0), f("rotation", 0.0), f("scaleX", 1.0), f("scaleY", 1.0));
    Some(boolean::polygons(&path, &place, 0.05))
}

/// Where to cut the curve `at` (of 0 to 1) between `from` and `to` into straight pieces, in order,
/// into `out`: halved while the curve at a quarter, half or three quarters of a piece is more than
/// half a percent from the piece's line (a curve that bends either way can meet it at the middle),
/// at most `depth` times over.
fn halved(at: &dyn Fn(f64) -> [f64; 2], from: f64, to: f64, depth: u32, out: &mut Vec<f64>) {
    let (a, b) = (at(from), at(to));
    let off = |part: f64| {
        let c = at(from + (to - from) * part);
        (0..2).map(|i| (a[i] + (b[i] - a[i]) * part - c[i]).abs()).fold(0.0, f64::max)
    };
    if depth == 0 || [0.25, 0.5, 0.75].iter().all(|part| off(*part) <= 5e-3) {
        return;
    }
    halved(at, from, (from + to) / 2.0, depth - 1, out);
    out.push((from + to) / 2.0);
    halved(at, (from + to) / 2.0, to, depth - 1, out);
}

/// How far along a line a text is moved back where it is to the right (1) or centred (2): all
/// of what is left of the room, or half.
fn justified(j: i64) -> f64 {
    match j {
        1 => 1.0,
        2 => 0.5,
        _ => 0.0,
    }
}

/// A piece of a path in samples: each point, and how far it is from the one before.
type Piece = Vec<([f64; 2], f64)>;

/// A text laid along a mask's path, as lottie-web's: the path in pieces of points, each with
/// how far it is from the one before; whether it is closed, and how long; the first margin's
/// keys; whether the letters are spread over it and turned with it; each letter's width (by its
/// place in the text), each line's, and the tracking.
struct Along {
    pieces: Vec<Piece>,
    samples: usize,
    closed: bool,
    total: f64,
    margin: Vec<Kf>,
    spread: bool,
    turned: bool,
    widths: Vec<f64>,
    lines: Vec<f64>,
    tracking: f64,
}

impl Along {
    /// Where each letter (`order`, by its place in the text, `line_of` its line) stands on the
    /// path, and its turn in degrees, as lottie-web's walk goes: from the first margin `from`,
    /// each line justified by `justify`, each letter moved along by `across` and those after it
    /// by `tracked`.
    fn walk(&self, order: &[usize], line_of: &[usize], justify: i64, from: f64, across: &[f64], tracked: &[f64]) -> Vec<([f64; 2], f64)> {
        let pieces = &self.pieces;
        let point = |(s, k): (usize, usize)| pieces[s][k];
        // (Before the start of a closed path: back from its end, as lottie-web's.)
        let (mut start, mut first) = (from, (0, 1));
        if from < 0.0 && self.closed {
            if self.total < -from {
                start = -(-from % self.total);
            }
            let (mut s, mut k) = (pieces.len() - 1, pieces[pieces.len() - 1].len() - 1);
            while start < 0.0 {
                start += pieces[s][k].1;
                if k == 0 {
                    s = s.checked_sub(1).unwrap_or(pieces.len() - 1);
                    k = pieces[s].len() - 1;
                } else {
                    k -= 1;
                }
            }
            first = (s, k.max(1));
        }
        let (mut length, mut at, mut gone, mut line) = (start, first, 0.0, None);
        let (mut prev, mut cur, mut ended) = (point((at.0, at.1 - 1)), point(at), false);
        let mut out = Vec::new();
        for (l, &i) in order.iter().enumerate() {
            if line != Some(line_of[i]) {
                if line.is_some() {
                    (length, at, gone, ended) = (start, first, 0.0, false);
                    (prev, cur) = (point((at.0, at.1 - 1)), point(at));
                }
                line = Some(line_of[i]);
                length += (self.total - self.lines[line_of[i]]) * justified(justify);
            }
            let w = self.widths[i];
            length += w / 2.0;
            if self.spread {
                let (head, tail) = (self.widths[0] / 2.0, self.widths[self.widths.len() - 1] / 2.0);
                let share = if self.widths.len() > 1 { i as f64 / (self.widths.len() - 1) as f64 } else { 0.0 };
                length = head + (self.total - from - head - tail) * share + from;
            }
            let to = length + across[l];
            // (Whole turns of a closed path skipped; a length that is no number stays put, and
            // the walk goes no more than twice round: where a length is so large that adding a
            // piece to it changes nothing, it stops.)
            if self.closed && to - gone > self.total {
                gone += ((to - gone) / self.total).floor() * self.total;
            }
            let mut steps = 2 * self.samples + 2;
            while to.is_finite() && !ended && gone + cur.1 < to && steps > 0 {
                steps -= 1;
                gone += cur.1;
                at.1 += 1;
                if at.1 >= pieces[at.0].len() {
                    at = (at.0 + 1, 0);
                    if at.0 >= pieces.len() {
                        if self.closed {
                            at.0 = 0;
                        } else {
                            gone -= cur.1;
                            ended = true;
                            continue;
                        }
                    }
                }
                (prev, cur) = (cur, point(at));
            }
            let part = if cur.1 > 0.0 && to.is_finite() { (to - gone) / cur.1 } else { 0.0 };
            let (a, b) = (prev.0, cur.0);
            let place = [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part];
            out.push((place, (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees()));
            if i + 1 < self.widths.len() {
                length += w / 2.0 + self.tracking;
            }
            length += tracked[l];
        }
        out
    }
}

/// A Lottie path `shape` (reversed, as lottie-web reverses one) in lottie-web's samples: each
/// piece 150 points (2 where it is straight), each with how far it is from the one before; and
/// whether it is closed.
fn samples(shape: &J, reversed: bool) -> (Vec<Piece>, bool) {
    let closed = shape["c"].as_bool().unwrap_or(false);
    let mut points: Vec<[f64; 6]> = flat(shape).as_chunks::<6>().0.to_vec();
    if reversed {
        // (A closed one keeps its first point first; each point's handles change places.)
        let from = usize::from(closed).min(points.len());
        points[from..].reverse();
        points.iter_mut().for_each(|p| *p = [p[0], p[1], p[4], p[5], p[2], p[3]]);
    }
    let n = points.len();
    let on_line = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        let det = a[0] * b[1] + a[1] * c[0] + b[0] * c[1] - c[0] * b[1] - c[1] * a[0] - b[0] * a[1];
        det.abs() < 0.001
    };
    let piece = |k: usize, j: usize| {
        let ([x1, y1, _, _, o1, o2], [x2, y2, i1, i2, _, _]) = (points[k], points[j]);
        let (p1, p2, c1, c2) = ([x1, y1], [x2, y2], [x1 + o1, y1 + o2], [x2 + i1, y2 + i2]);
        let count = if p1 != p2 && on_line(p1, p2, c1) && on_line(p1, p2, c2) { 2 } else { 150 };
        let mut last: Option<[f64; 2]> = None;
        (0..count)
            .map(|q| {
                let t = q as f64 / (count - 1) as f64;
                let u = 1.0 - t;
                let p: [f64; 2] = std::array::from_fn(|d| u * u * u * p1[d] + 3.0 * u * u * t * c1[d] + 3.0 * u * t * t * c2[d] + t * t * t * p2[d]);
                let far = last.map_or(0.0, |l: [f64; 2]| (p[0] - l[0]).hypot(p[1] - l[1]));
                last = Some(p);
                (p, far)
            })
            .collect::<Vec<_>>()
    };
    let mut pieces: Vec<_> = (1..n).map(|k| piece(k - 1, k)).collect();
    if closed && n > 0 {
        pieces.push(piece(n - 1, 0));
    }
    (pieces, closed)
}

/// A color (0 to 1 each) as hue, saturation and value, each 0 to 1: lottie-web's RGBtoHSV.
fn rgb_to_hsv(c: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|v| v * 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if max == min {
        0.0
    } else if max == r {
        (g - b + d * if g < b { 6.0 } else { 0.0 }) / (6.0 * d)
    } else if max == g {
        (b - r + d * 2.0) / (6.0 * d)
    } else {
        (r - g + d * 4.0) / (6.0 * d)
    };
    [h, if max == 0.0 { 0.0 } else { d / max }, max / 255.0]
}

/// Hue, saturation and value as a color: lottie-web's HSVtoRGB.
fn hsv_to_rgb([h, s, v]: [f64; 3]) -> [f64; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    match (i as i64).rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// The properties of a Lottie shape `item`: its own, and its place's x and y where it is split.
fn shape_props(item: &J) -> impl Iterator<Item = &J> {
    item.as_object().into_iter().flat_map(|o| o.values()).chain(item["p"].as_object().into_iter().flat_map(|p| p.values()))
}

/// Those of `props` that are keyed, or a slot's that is: as `sampled_at` reads them.
fn keyed_props<'x>(root: &'x J, props: impl IntoIterator<Item = &'x J>) -> impl Iterator<Item = &'x J> {
    props.into_iter().filter(move |v| !frames(slotted(root, v)).is_empty())
}

/// How much `o` is to write: an object for each in it, and one more for each 64 bytes of text.
pub(crate) fn heft(o: &J) -> usize {
    match o {
        J::Object(o) => 1 + o.values().map(heft).sum::<usize>(),
        J::Array(all) => all.iter().map(heft).sum(),
        J::String(text) => text.len() / 64,
        _ => 0,
    }
}

/// How many numbers `outline` is written as.
fn numbers(outline: &boolean::Polygons) -> usize {
    outline.iter().map(|p| 2 * p.len()).sum()
}

/// What merge paths made: its outline at each frame it was taken at (one, at 0, where still).
type Merged = Vec<(f64, boolean::Polygons)>;

/// `mode` as the blend mode of each Shape of `nodes` and of all in them that has none of its own:
/// whether one had another of its own (a precomposition's layer's).
fn blend(nodes: &mut [J], mode: &str) -> bool {
    let mut other = false;
    for n in nodes {
        if let Some(o) = n.as_object_mut().filter(|o| o["type"] == "Shape") {
            other |= *o.entry("blendMode").or_insert(json!(mode)) != mode;
        }
        other |= n.get_mut("children").and_then(J::as_array_mut).is_some_and(|c| blend(c, mode));
    }
    other
}

/// The names of `nodes` and of all in them.
fn names_in(nodes: &[J], out: &mut BTreeSet<String>) {
    for n in nodes {
        out.extend(n["name"].as_str().map(String::from));
        names_in(n["children"].as_array().map_or(&[][..], Vec::as_slice), out);
    }
}

/// How many things nodes draw: each paint of each Shape, and each Image.
fn draws(nodes: &[J]) -> usize {
    nodes
        .iter()
        .map(|node| match node["type"].as_str() {
            Some("Image") => 1,
            Some("Shape") => node["children"].as_array().map_or(0, |c| c.iter().filter(|c| matches!(c["type"].as_str(), Some("Fill" | "Stroke"))).count()),
            _ => node["children"].as_array().map_or(0, |c| draws(c)),
        })
        .sum()
}

/// Whether a Lottie transform leaves what it holds where it is, at its size, for good.
fn still(root: &J, ks: &J) -> bool {
    // (Not one placed, sized or turned by a slot: a theme can change that.)
    if ["p", "a", "s", "r", "rz"].iter().any(|key| ks[*key]["sid"].as_str().is_some_and(|sid| root["slots"][sid]["p"].is_object())) {
        return false;
    }
    let get = |key: &str| slotted(root, &ks[key]);
    let fixed = |prop: &J, rest: f64| frames(prop).is_empty() && nums(&prop["k"]).iter().take(2).all(|v| *v == rest);
    let place = |prop: &J| nums(&prop["k"]).into_iter().take(2).collect::<Vec<_>>();
    let unmoved = frames(get("p")).is_empty() && frames(get("a")).is_empty() && ks["p"]["s"] != true && place(get("p")) == place(get("a"));
    unmoved && fixed(get("s"), 100.0) && fixed(if ks["r"].is_null() { get("rz") } else { get("r") }, 0.0)
}

/// A property of a slot, the slot's (a gradient's, its stops'), where the file has it; else
/// itself.
fn slotted<'x>(root: &'x J, prop: &'x J) -> &'x J {
    let Some(p) = prop["sid"].as_str().map(|sid| &root["slots"][sid]["p"]).filter(|p| p.is_object()) else { return prop };
    if p["k"].is_object() && !p["k"]["k"].is_null() {
        &p["k"]
    } else {
        p
    }
}

const MATTES: &str = "track mattes of layers that draw nothing of their own (a null, a sound) (what they cut is drawn whole)";

struct Lottie<'a> {
    /// The file: its fonts and the shapes of their letters, for text layers.
    root: &'a J,
    /// Reads a picture file that the Lottie names (by the path it names it by): one
    /// beside it, or in the archive it is in.
    read: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// What of the artboard's timeline is played: from 0 to this.
    end: f64,
    /// Frames a second: a time remap is in seconds.
    fps: f64,
    /// How many more layers are taken: precompositions in precompositions (or in
    /// themselves) can ask for more than any file means.
    room: u32,
    /// How many objects and keys may yet be written again for shapes that several runs of
    /// styles paint: each run has all the shapes before it.
    repainted: usize,
    /// What repeaters may still write again: so many copies, of so many bytes of
    /// shapes in all (a file can ask for more of either than any file means).
    again: (u32, usize),
    /// How many repeaters deep this is: one after another in a list is one in another.
    deep: u32,
    /// How many more numbers time remaps may write beyond what they are given: one that
    /// goes back and forth over a property with many keys writes as many keys as the
    /// two multiplied, and a key of a path is as long as the path. And how many more
    /// times they may make a layer come or go.
    remapped: (usize, usize),
    tracks: Vec<J>,
    /// The names of layers a state machine listens on, and those of them found.
    wanted: &'a BTreeSet<String>,
    found: BTreeSet<String>,
    /// Whether the layer being made is a matte.
    in_matte: bool,
    /// How many more numbers things keyed that Zuri keys otherwise (rounded stars, repeaters)
    /// may be sampled at, in the file.
    outlined: usize,
    /// How many more letters' frames text animators may be sampled at, in the file.
    sampled: usize,
    /// The slot each of those Properties is of, by its name.
    slot_from: Owners,
    /// The view model's Properties of the slots that colors are bound to, by name.
    slots: std::collections::BTreeMap<String, J>,
    /// The font files of the file's fonts, by the font: read once.
    font_files: std::collections::HashMap<String, Option<std::rc::Rc<[u8]>>>,
    /// The ImageAssets that image layers show.
    images: Vec<J>,
    notes: BTreeSet<&'static str>,
    named: u32,
}

impl Lottie<'_> {
    /// The name of an object that a Track is to find: it gets one that nothing else has.
    fn name(&mut self, o: &mut Obj, hint: &str) -> String {
        if let Some(name) = o.get("name").and_then(J::as_str) {
            return name.to_string();
        }
        // (Not a name a state machine listens on: that is the layer's of the name.)
        let name = loop {
            self.named += 1;
            let name = format!("{hint} {}", self.named);
            if !self.wanted.contains(&name) {
                break name;
            }
        };
        o.insert("name".into(), json!(name));
        name
    }

    /// Names `o` and keys its `property` to each value from its frame on, held; it starts at the first.
    fn held(&mut self, o: &mut Obj, hint: &str, property: &str, values: Vec<(f64, J)>) {
        let target = self.name(o, hint);
        o.insert(property.into(), values[0].1.clone());
        let keys: Vec<J> = values.into_iter().map(|(frame, value)| json!({ "type": "Key", "frame": num(frame), "value": value, "interp": "hold" })).collect();
        self.tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys }));
    }

    fn keys(&mut self, prop: &J) -> Vec<Kf> {
        // (A property of a slot is the slot's, wherever it is read.)
        let prop = slotted(self.root, prop);
        if prop["x"].is_string() {
            self.notes.insert("expressions (the keys under them are kept)");
        }
        keys(prop)
    }

    /// A Track of `property` of the object called `target`, a Key for each keyframe:
    /// `value` gives the Key's field and what goes in it; `dim` is which of a keyframe's
    /// curves is its own.
    fn track(&mut self, target: &str, property: &str, keys: &[Kf], dim: usize, time: &Time, value: &dyn Fn(&Kf) -> (&'static str, J)) {
        // (A key of a path is as many numbers as the path; of anything else, one.)
        let weight = if property == "d" { keys[0].s.len().max(1) } else { 1 };
        let keys = retime(keys.to_vec(), time, (&mut self.remapped.0, weight));
        if self.remapped.0 == 0 {
            self.notes.insert("keys made by time remaps beyond 100000 numbers in a file (what is keyed past them stands still)");
        }
        let key = |(n, k): (usize, &Kf)| {
            let (field, v) = value(k);
            let mut key = obj("Key");
            key.insert("frame".into(), num(k.t));
            key.insert(field.into(), v);
            let (last, curve) = (n + 1 == keys.len(), curve(k, dim));
            if k.hold && !last {
                key.insert("interp".into(), json!("hold"));
            } else if curve != [0.0, 0.0, 1.0, 1.0] && !last {
                key.insert("interp".into(), json!("cubic"));
                for (name, v) in ["easeX1", "easeY1", "easeX2", "easeY2"].into_iter().zip(curve) {
                    key.insert(name.into(), num(v));
                }
            }
            J::Object(key)
        };
        let keys: Vec<J> = keys.iter().enumerate().map(key).collect();
        self.tracks.push(json!({ "type": "Track", "target": target, "property": property, "children": keys }));
    }

    /// Sets a number of `o` from one dimension of a Lottie property, `scale` times what
    /// the file says (left out where it is `rest`, the value Zuri gives it unasked), with
    /// a Track where the property is keyed.
    #[allow(clippy::too_many_arguments)]
    fn set(&mut self, o: &mut Obj, hint: &str, property: &str, prop: &J, dim: usize, rest: f64, time: &Time, scale: f64) {
        if prop.is_null() {
            return;
        }
        // (A property of a slot is the slot's, as lottie-web's SlotManager has it.)
        let root = self.root;
        let slot = self.slot(prop);
        let prop = slot.map_or(prop, |sid| &root["slots"][sid]["p"]);
        let keys = self.keys(prop);
        let value = |k: &Kf| num(scale * k.s.get(dim).copied().unwrap_or(0.0));
        if keys.len() > 1 {
            let target = self.name(o, hint);
            self.track(&target, property, &keys, dim, time, &|k| ("value", value(k)));
            o.insert(property.into(), value(&keys[0]));
        } else if keys[0].s.len() > dim && value(&keys[0]) != json!(rest) {
            o.insert(property.into(), value(&keys[0]));
        }
        // And bound to the view model's number of the slot's name (`<slot> <n>`, a dimension of
        // several), as the file writes it, so that a theme can change it.
        let (Some(sid), Some(v)) = (slot, keys[0].s.get(dim)) else { return };
        let base = sid.replace('/', "-");
        let name = if keys[0].s.len() > 1 { format!("{base} {dim}") } else { base.clone() };
        if keys.len() > 1 {
            self.notes.insert("a slot's value that is keyed (it is not a Property)");
        } else if self.slot_from.get(&name).is_some_and(|from| *from != base) {
            self.notes.insert("slots whose Properties' names meet (one of them is not a Property)");
        } else {
            self.slot_from.insert(name.clone(), base);
            self.slots.entry(name.clone()).or_insert_with(|| json!({ "type": "Property", "name": name, "valueType": "number", "value": num(*v) }));
            hold(o, vec![json!({ "type": "Bind", "source": name, "property": property, "mul": scale })]);
        }
    }

    /// A place, from a Lottie position: one property of two numbers, or one for each.
    fn place(&mut self, o: &mut Obj, hint: &str, p: &J, time: &Time, scale: f64) {
        if p["s"] == true || p["s"] == 1 {
            self.set(o, hint, "x", &p["x"], 0, 0.0, time, scale);
            self.set(o, hint, "y", &p["y"], 0, 0.0, time, scale);
        } else {
            self.set(o, hint, "x", p, 0, 0.0, time, scale);
            self.set(o, hint, "y", p, 1, 0.0, time, scale);
            if frames(slotted(self.root, p)).iter().any(|k| nums(&k["to"]).iter().chain(&nums(&k["ti"])).any(|v| *v != 0.0)) {
                self.notes.insert("curved motion paths (the way from key to key is straight)");
            }
        }
    }

    /// `inside` in a Node that is moved, turned, scaled and (with `fades`) faded as a
    /// Lottie transform says, the anchor taken off by a Node of its own. A transform that
    /// does nothing leaves `inside` as it is.
    fn transform(&mut self, ks: &J, hint: &str, fades: bool, time: &Time, mut inside: Vec<J>) -> Vec<J> {
        let (mut node, mut anchor) = (obj("Node"), obj("Node"));
        self.place(&mut node, hint, &ks["p"], time, 1.0);
        self.set(&mut node, hint, "rotation", if ks["r"].is_null() { &ks["rz"] } else { &ks["r"] }, 0, 0.0, time, 1.0);
        self.set(&mut node, hint, "scaleX", &ks["s"], 0, 1.0, time, 0.01);
        self.set(&mut node, hint, "scaleY", &ks["s"], 1, 1.0, time, 0.01);
        if fades {
            self.set(&mut node, hint, "opacity", &ks["o"], 0, 1.0, time, 0.01);
        }
        if self.keys(&ks["sk"]).iter().any(|k| k.s.first().is_some_and(|v| *v != 0.0)) {
            self.notes.insert("skew");
        }
        self.place(&mut anchor, hint, &ks["a"], time, -1.0);
        for mut wrap in [anchor, node] {
            if wrap.len() > 1 {
                hold(&mut wrap, inside);
                inside = vec![J::Object(wrap)];
            }
        }
        inside
    }

    /// The frames to take something keyed at, which Zuri cannot key as Lottie does: those its
    /// `keyed` properties' keys (their slots', where they have them) span and the timeline shows, a frame of the artboard's apart
    /// (finer where the timeline is slowed), the last key's always; within the file's budget of
    /// numbers sampled (`each` a frame), past which every so many frames, and `note` is said.
    fn sampled_at(&mut self, keyed: &[&J], time: &Time, each: f64, note: &'static str) -> Vec<f64> {
        let root = self.root;
        let span: Vec<f64> = keyed.iter().flat_map(|prop| frames(slotted(root, prop)).iter().filter_map(|f| f["t"].as_f64())).collect();
        let (seen_from, seen_to) = seen(time, self.end);
        if span.is_empty() {
            return vec![seen_from];
        }
        let from = span.iter().copied().fold(f64::INFINITY, f64::min).max(seen_from.floor());
        let to = span.iter().copied().fold(f64::NEG_INFINITY, f64::max).min(seen_to.ceil() + 1.0).max(from);
        let pace: f64 = time.iter().map(|p| if let Pace::Line { pace, .. } = p { pace.abs() } else { 1.0 }).product();
        let fine = 1.0 / pace.max(1e-3);
        let step = fine.max((to - from) / (self.outlined as f64 / each).max(2.0));
        if step > fine * 1.001 {
            self.notes.insert(note);
        }
        let mut at_frames: Vec<f64> = (0..).map(|n| from + n as f64 * step).take_while(|t| *t < to).collect();
        at_frames.push(to);
        self.outlined = self.outlined.saturating_sub((at_frames.len() as f64 * each) as usize);
        at_frames
    }

    /// What `outlines` (taken at several frames, each weighed `each` numbers by `sampled_at`) came
    /// to past what was weighed for them, taken off the file's budget of outlines.
    fn charge(&mut self, outlines: &Merged, each: usize) {
        if outlines.len() > 1 {
            let written: usize = outlines.iter().map(|(_, outline)| numbers(outline)).sum();
            self.outlined = self.outlined.saturating_sub(written.saturating_sub(outlines.len() * each));
        }
    }

    /// A Rectangle, Ellipse, Star, Polygon or Path for a Lottie shape.
    fn geometry(&mut self, item: &J, round: Option<&J>, time: &Time) -> J {
        let (ty, hint) = (item["ty"].as_str().unwrap_or(""), item["nm"].as_str().unwrap_or("path"));
        // A star or a polygon whose corners are rounded (without roundness of its own, its count
        // of points still, its place not split into x and y, none of it a slot's, which a theme
        // would change): a Path of its points, rounded as a path's corners are, also by a
        // rounding that is keyed. Its radii, turn or place keyed, a keyed Path: of its place
        // alone (which only moves it, its eases one for both axes), at those keys; else at each
        // frame of the timeline the keys span (as finely as the timeline shows them), within a
        // file's budget. (Else, a Star, and it is said below.)
        let still = |prop: &J| frames(prop).is_empty();
        let flat = [&item["os"], &item["is"]].iter().all(|prop| still(prop) && keys(prop)[0].s.first().is_none_or(|v| *v == 0.0));
        let split = item["p"]["s"] == true || item["p"]["s"] == 1;
        let slotted_any = ["pt", "or", "ir", "r", "p", "os", "is"].iter().any(|key| item[*key]["sid"].is_string());
        if ty == "sr" && round.is_some() && flat && still(&item["pt"]) && !split && !slotted_any {
            let points = self.keys(&item["pt"])[0].s.first().copied().unwrap_or(0.0);
            let moving: Vec<&str> = ["or", "ir", "r", "p"].into_iter().filter(|key| !still(&item[*key])).collect();
            if frames(&item["p"]).iter().any(|k| nums(&k["to"]).iter().chain(&nums(&k["ti"])).any(|v| *v != 0.0)) {
                self.notes.insert("curved motion paths (the way from key to key is straight)");
            }
            let shape = |l: &mut Self, t: f64| {
                let centre = [0, 1].map(|dim| at(&l.keys(&item["p"]), t, t).s.get(dim).copied().unwrap_or(0.0));
                l.star_at(item, points, centre, t)
            };
            let prop = if moving.is_empty() {
                json!({ "k": shape(self, 0.0) })
            } else if moving == ["p"]
                && frames(&item["p"]).iter().all(|f| ["i", "o"].iter().all(|e| nums(&f[*e]["x"]).len() <= 1 && nums(&f[*e]["y"]).len() <= 1))
            {
                let keyframes: Vec<J> = frames(&item["p"])
                    .iter()
                    .map(|f| json!({ "t": f["t"], "s": [shape(self, f["t"].as_f64().unwrap_or(0.0))], "i": f["i"], "o": f["o"], "h": f["h"] }))
                    .collect();
                json!({ "a": 1, "k": keyframes })
            } else {
                let keyed: Vec<&J> = moving.iter().map(|key| &item[*key]).collect();
                let at_frames = self.sampled_at(
                    &keyed,
                    time,
                    12.0 * points.clamp(3.0, 1e3),
                    "rounded stars keyed over more frames than a file may hold the outlines of (taken every so many frames)",
                );
                let keyframes: Vec<J> = at_frames.iter().map(|t| json!({ "t": t, "s": [shape(self, *t)] })).collect();
                json!({ "a": 1, "k": keyframes })
            };
            let mut o = obj("Path");
            self.bezier(&mut o, hint, &prop, true, false, round, time);
            return J::Object(o);
        }
        // (Drawn the other way round (`d` 3): Zuri's own go one way. That is a hole in a nonzero
        // fill, and the way a trim or a dash runs.)
        if matches!(ty, "rc" | "el") && item["d"].as_f64() == Some(3.0) {
            if ["s", "p", "r"].iter().all(|key| still(&item[*key]) && !item[*key]["sid"].is_string())
                && (!split || still(&item["p"]["x"]) && still(&item["p"]["y"]))
            {
                let (points, own) = self.backwards(item, split);
                let mut o = obj("Path");
                self.bezier(&mut o, hint, &json!({ "k": points }), true, false, own.as_ref().or(round.filter(|_| ty == "rc")), time);
                return J::Object(o);
            }
            self.notes.insert("rectangles and ellipses drawn backwards whose size or place is keyed (they go the usual way)");
        }
        let mut o = obj(match ty {
            "rc" => "Rectangle",
            "el" => "Ellipse",
            "sr" if item["sy"] == 2 => "Polygon",
            "sr" => "Star",
            _ => "Path",
        });
        // (A path has no place of its own: none is set.)
        self.place(&mut o, hint, &item["p"], time, 1.0);
        match ty {
            "rc" | "el" => {
                self.set(&mut o, hint, "width", &item["s"], 0, 0.0, time, 1.0);
                self.set(&mut o, hint, "height", &item["s"], 1, 0.0, time, 1.0);
                self.set(&mut o, hint, "radius", &item["r"], 0, 0.0, time, 1.0);
                // (Corners rounded from outside, where the rectangle rounds none itself.)
                if let Some(round) = round.filter(|_| ty == "rc" && !o.contains_key("radius")) {
                    // (Its own of a slot, at nothing, is not bound over the corners from outside.)
                    if let Some(children) = o.get_mut("children").and_then(J::as_array_mut) {
                        children.retain(|c| c["property"] != "radius");
                    }
                    self.set(&mut o, hint, "radius", &round["r"], 0, 0.0, time, 1.0);
                }
            }
            "sr" => {
                self.set(&mut o, hint, "width", &item["or"], 0, 0.0, time, 2.0);
                self.set(&mut o, hint, "height", &item["or"], 0, 0.0, time, 2.0);
                self.set(&mut o, hint, "rotation", &item["r"], 0, 0.0, time, 1.0);
                let first = |l: &mut Self, prop: &J| l.keys(prop)[0].s.first().copied().unwrap_or(0.0);
                let (points, outer, inner) = (first(self, &item["pt"]), first(self, &item["or"]), first(self, &item["ir"]));
                o.insert("points".into(), json!(points.floor().clamp(3.0, 1e3) as u32));
                let star = o["type"] == "Star";
                if star && outer > 0.0 {
                    o.insert("innerRadius".into(), num((inner / outer).clamp(0.0, 1.0)));
                }
                // (Zuri's inner radius is a part of the outer one: keyed, either moves it.)
                let keyed = [(&item["pt"], true), (&item["ir"], star), (&item["or"], star)]
                    .iter()
                    .any(|(prop, counts)| *counts && !frames(slotted(self.root, prop)).is_empty());
                let round = [&item["os"], &item["is"]].iter().any(|prop| keys(prop).iter().any(|k| k.s.first().is_some_and(|v| *v != 0.0)));
                if keyed || round {
                    self.notes
                        .insert("a star's roundness, and keys on how many points it has or on its radii (the inner one stays the same part of the outer)");
                }
            }
            _ => self.bezier(&mut o, hint, &item["ks"], item["closed"] == true, false, round, time),
        }
        if round.is_some() && ty == "sr" {
            self.notes.insert("rounded corners on stars and polygons");
        }
        J::Object(o)
    }

    /// The `d` of a Path from a Lottie bezier property. One that is keyed morphs: Zuri
    /// keys the path data itself. `upright`: it is to go round the way that counts as
    /// more than nothing (it is turned if it goes the other way at its first key).
    /// `round`: a Lottie rounding of corners, done to the path here. Where its radius
    /// is keyed and the path is not, the path is keyed at the radius's keys.
    #[allow(clippy::too_many_arguments)]
    fn bezier(&mut self, o: &mut Obj, hint: &str, prop: &J, closed: bool, upright: bool, round: Option<&J>, time: &Time) {
        let mut keys = keys_as(prop, &flat);
        let first = frames(prop).first().map_or(&prop["k"], |_| &value(frames(prop), 0)[0]);
        let closed = closed || first["c"] == true || first["c"] == 1;
        if let Some(round) = round {
            let radii = self.keys(&round["r"]);
            let radius = |k: &Kf| k.s.first().copied().unwrap_or(0.0);
            // A corner at every key (the keys of a path that morphs have to stay alike),
            // and not an end of an open path.
            let (points, handles) = (keys[0].s.len() / 6, |k: &Kf, n: usize| k.s.get(n * 6 + 2..n * 6 + 6).is_some_and(|handles| *handles == [0.0; 4]));
            let corner = |k: &Kf, n: usize| handles(k, n) && (closed || n > 0 && n + 1 < points);
            let corners: Vec<bool> = (0..points).map(|n| keys.iter().all(|k| corner(k, n))).collect();
            if corners.iter().enumerate().any(|(n, always)| !always && keys.iter().any(|k| corner(k, n))) {
                self.notes.insert("rounded corners on a point of a path that is a corner at some keys only (it is not rounded)");
            }
            // (Where nothing is rounded the path is left as it is written.)
            let any = corners.contains(&true) && radii.iter().any(|r| radius(r) != 0.0);
            if any && keys.len() == 1 {
                // The radius is keyed: so is the path, at its keys. Between two keys the
                // new points go evenly with the radius until the middle of a side stops
                // them: a key more where the radius comes to half of a side.
                let side = |n: usize, to: usize| (keys[0].s[to * 6] - keys[0].s[n * 6]).hypot(keys[0].s[to * 6 + 1] - keys[0].s[n * 6 + 1]) / 2.0;
                let mut halves: Vec<f64> =
                    (0..points).filter(|n| corners[*n]).flat_map(|n| [side(n, (n + points - 1) % points), side(n, (n + 1) % points)]).collect();
                // (Each key says the whole path again: no more of them than a file means.)
                halves.sort_by(f64::total_cmp);
                halves.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
                if halves.len() > 32 && radii.len() > 1 {
                    self.notes.insert("a keyed rounding on a path with sides of more than 32 lengths (it has a key where the 32 shortest stop their corners)");
                    halves.truncate(32);
                }
                keys = stopped(&radii, &halves).iter().map(|r| Kf { s: rounded(&keys[0].s, radius(r), &corners), ..r.clone() }).collect();
            } else if any {
                // ponytail: a path that is keyed is rounded at each of its keys by the
                // first radius, and morphs between them (lottie-web rounds the morphed
                // path at every frame). Keys at both properties' frames, each rounded by
                // the radius there, if a file needs a rounding keyed on a keyed path.
                if radii.len() > 1 {
                    self.notes.insert("keys on the rounding of the corners of a path that is keyed itself (it is as round as at the first)");
                }
                keys.iter_mut().for_each(|k| k.s = rounded(&k.s, radius(&radii[0]), &corners));
            }
        }
        let corners = keys[0].s.as_chunks::<6>().0;
        let area: f64 = (0..corners.len()).map(|n| (corners[n], corners[(n + 1) % corners.len()])).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
        let d = |k: &Kf| path(&k.s, closed, upright && area < 0.0);
        o.insert("d".into(), json!(d(&keys[0])));
        if keys.len() > 1 {
            let target = self.name(o, hint);
            self.track(&target, "d", &keys, 0, time, &|k| ("textValue", json!(d(k))));
        }
    }

    /// The color of a Fill or Stroke: the Lottie color, its opacity as the alpha.
    fn color(&mut self, o: &mut Obj, hint: &str, style: &J, time: &Time) {
        // A color of a slot (its `sid`) is the slot's, as lottie-web's SlotManager has it.
        let root = self.root;
        let slot = self.slot(&style["c"]);
        let (colors, fades) = (self.keys(slot.map_or(&style["c"], |sid| &root["slots"][sid]["p"])), self.keys(&style["o"]));
        let alpha = |k: &Kf| k.s.first().copied().unwrap_or(100.0) / 100.0;
        o.insert("color".into(), hex(&colors[0].s, alpha(&fades[0])));
        // And bound to the view model's Property of the slot's name, so that a theme can change
        // it (its paint's opacity kept by the Bind's `mul`).
        if let Some(sid) = slot {
            let name = sid.replace('/', "-");
            if self.slot_from.get(&name).is_some_and(|from| *from != name) {
                self.notes.insert("slots whose Properties' names meet (one of them is not a Property)");
            } else if colors.len() > 1 || fades.len() > 1 {
                self.notes.insert("a slot's color that is keyed, or whose paint's opacity is (it is not a Property)");
            } else {
                let bind = self.slot_color(name, &colors[0].s, alpha(&fades[0]));
                hold(o, vec![bind]);
            }
        }
        if colors.len() > 1 {
            if fades.len() > 1 {
                self.notes.insert("a paint's opacity keyed along with its color (the first opacity is kept)");
            }
            let target = self.name(o, hint);
            self.track(&target, "color", &colors, 0, time, &|k| ("colorValue", hex(&k.s, alpha(&fades[0]))));
        } else if fades.len() > 1 {
            let target = self.name(o, hint);
            self.track(&target, "color", &fades, 0, time, &|k| ("colorValue", hex(&colors[0].s, alpha(k))));
        }
    }

    /// The slot a property names (its `sid`), where the file has it: one it does not have is
    /// said, and the property is its own.
    fn slot<'p>(&mut self, prop: &'p J) -> Option<&'p str> {
        let sid = prop["sid"].as_str()?;
        if self.root["slots"][sid]["p"].is_object() {
            return Some(sid);
        }
        self.notes.insert("a property of a slot the file does not have (it is its own)");
        None
    }

    /// A color Property of a slot, `name`, starting at `c` (taken once), and a Bind of a color
    /// to it, at `opacity`.
    fn slot_color(&mut self, name: String, c: &[f64], opacity: f64) -> J {
        self.slot_from.entry(name.clone()).or_insert_with(|| name.clone());
        self.slots.entry(name.clone()).or_insert_with(|| json!({ "type": "Property", "name": name, "valueType": "color", "value": hex(c, 1.0) }));
        let mut bind = json!({ "type": "Bind", "source": name, "property": "color" });
        if opacity < 1.0 {
            bind["mul"] = num(opacity);
        }
        bind
    }

    /// The gradient of a Fill or Stroke: a stop wherever Lottie has one for a color or
    /// for an opacity, each with both.
    fn gradient(&mut self, o: &mut Obj, hint: &str, style: &J, time: &Time) {
        // A gradient of a slot (its stops' `sid`) is the slot's: its stops (`k`) and their count (`p`).
        // (A slot's `p` is the stops' property, or that property in `k` with its count in `p`.)
        let root = self.root;
        let slot = self.slot(&style["g"]["k"]);
        let p = slot.map(|sid| &root["slots"][sid]["p"]);
        let (prop, count) = match p {
            Some(p) if p["k"].is_object() => (&p["k"], p["p"].as_u64().or(style["g"]["p"].as_u64())),
            Some(p) => (p, style["g"]["p"].as_u64()),
            None => (&style["g"]["k"], style["g"]["p"].as_u64()),
        };
        let (stops, fades) = (self.keys(prop), self.keys(&style["o"]));
        let keyed = stops.len() > 1 || fades.len() > 1;
        if keyed {
            self.notes.insert("keys on a gradient's colors or opacity (the first are kept)");
        }
        let flat = &stops[0].s;
        let count = (count.unwrap_or(0) as usize).min(flat.len() / 4);
        // (Its color stops by their places, as they are drawn: written in another order too.)
        let mut colors: Vec<(f64, Vec<f64>)> = flat[..count * 4].as_chunks::<4>().0.iter().map(|c| (c[0], c[1..].to_vec())).collect();
        colors.sort_by(|a, b| a.0.total_cmp(&b.0));
        let alphas: Vec<(f64, Vec<f64>)> = flat[count * 4..].as_chunks::<2>().0.iter().map(|a| (a[0], vec![a[1]])).collect();
        // What a list of stops is at a place: the nearest one's beyond the ends, between two in proportion.
        let at = |stops: &[(f64, Vec<f64>)], t: f64, rest: f64| -> Vec<f64> {
            let after = stops.iter().position(|s| s.0 >= t).unwrap_or(stops.len());
            match (after.checked_sub(1).map(|n| &stops[n]), stops.get(after)) {
                (Some(a), Some(b)) if b.0 > a.0 => a.1.iter().zip(&b.1).map(|(x, y)| x + (y - x) * (t - a.0) / (b.0 - a.0)).collect(),
                (_, Some(s)) | (Some(s), None) => s.1.clone(),
                (None, None) => vec![rest],
            }
        };
        let opacity = fades[0].s.first().copied().unwrap_or(100.0) / 100.0;
        // Every color stop with its own color (two at one place are a hard edge), and a
        // stop more where only the opacity has one.
        let mut all: Vec<(f64, J)> = colors.iter().map(|(t, c)| (*t, hex(c, at(&alphas, *t, 1.0)[0] * opacity))).collect();
        all.extend(alphas.iter().filter(|a| colors.iter().all(|c| c.0 != a.0)).map(|a| (a.0, hex(&at(&colors, a.0, 0.0), a.1[0] * opacity))));
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut stops: Vec<J> = all.into_iter().map(|(t, color)| json!({ "type": "GradientStop", "position": num(t), "color": color })).collect();
        // And bound, each stop's color and place, to the view model's Properties of the slot's
        // name (`<slot> <n>`, `<slot> <n> at`), so that a theme can change them: where its stops
        // are its colors' alone (no opacity of their own) and none is keyed.
        if let Some(sid) = slot {
            let opaque = alphas.iter().all(|a| (a.1[0] - 1.0).abs() < 1e-6);
            // (Its stops' names, `<slot> <n>`, where another slot has one of them: not bound, said.)
            let name = sid.replace('/', "-");
            let theirs = |n: usize| [format!("{name} {n}"), format!("{name} {n} at")];
            if (0..stops.len()).flat_map(theirs).any(|n| self.slot_from.get(&n).is_some_and(|from| *from != name)) {
                self.notes.insert("slots whose Properties' names meet (one of them is not a Property)");
            } else if stops.len() != colors.len() || !opaque || keyed {
                self.notes.insert("a slot's gradient with opacities of its own, or keyed (it is not a Property)");
            } else {
                for (n, (stop, (at, c))) in stops.iter_mut().zip(&colors).enumerate() {
                    let place = format!("{name} {n} at");
                    self.slot_from.insert(format!("{name} {n}"), name.clone());
                    self.slot_from.insert(place.clone(), name.clone());
                    self.slots.entry(place.clone()).or_insert_with(|| json!({ "type": "Property", "name": place, "valueType": "number", "value": num(*at) }));
                    stop["children"] = json!([self.slot_color(format!("{name} {n}"), c, opacity), { "type": "Bind", "source": place, "property": "position" }]);
                }
            }
        }
        let radial = style["t"] == 2;
        let mut g = obj(if radial { "RadialGradient" } else { "LinearGradient" });
        // (lottie-web mixes the colors and the opacities each on its own, as they are: so do
        // these stops, at the places of both.)
        g.insert("straight".into(), json!(true));
        self.set(&mut g, hint, "x0", &style["s"], 0, 0.0, time, 1.0);
        self.set(&mut g, hint, "y0", &style["s"], 1, 0.0, time, 1.0);
        if radial {
            let (from, to) = (self.keys(&style["s"]), self.keys(&style["e"]));
            let d = |n: usize| to[0].s.get(n).copied().unwrap_or(0.0) - from[0].s.get(n).copied().unwrap_or(0.0);
            g.insert("radius".into(), num(d(0).hypot(d(1))));
            if self.keys(&style["h"]).iter().any(|k| k.s.first().is_some_and(|v| *v != 0.0)) {
                self.notes.insert("the highlight of a round gradient (it begins at its middle)");
            }
            if from.len() > 1 || to.len() > 1 {
                self.notes.insert("keys on a round gradient's size (the first is kept)");
            }
        } else {
            self.set(&mut g, hint, "x1", &style["e"], 0, 0.0, time, 1.0);
            self.set(&mut g, hint, "y1", &style["e"], 1, 0.0, time, 1.0);
        }
        hold(&mut g, stops);
        hold(o, vec![J::Object(g)]);
    }

    /// A Fill or a Stroke for a Lottie style. `trim`: the trim that cuts what it paints.
    fn paint(&mut self, style: &J, trim: Option<&J>, time: &Time) -> J {
        let ty = style["ty"].as_str().unwrap_or("");
        let stroke = matches!(ty, "st" | "gs");
        let hint = style["nm"].as_str().unwrap_or(if stroke { "stroke" } else { "fill" });
        let mut o = obj(if stroke { "Stroke" } else { "Fill" });
        if matches!(ty, "gf" | "gs") {
            self.gradient(&mut o, hint, style, time);
        } else {
            self.color(&mut o, hint, style, time);
        }
        if !stroke {
            if style["r"] == 2 {
                o.insert("fillRule".into(), json!("evenodd"));
            }
            if trim.is_some() {
                self.notes.insert("a trim on a fill (strokes are trimmed)");
            }
            return J::Object(o);
        }
        self.set(&mut o, hint, "thickness", &style["w"], 0, 1.0, time, 1.0);
        for (key, value, names) in [("cap", &style["lc"], ["round", "square"]), ("join", &style["lj"], ["round", "bevel"])] {
            if let Some(name) = value.as_u64().and_then(|v| names.get(v.wrapping_sub(2) as usize)) {
                o.insert(key.into(), json!(name));
            }
        }
        let dashes = style["d"].as_array().map_or(&[][..], Vec::as_slice);
        for (n, key) in [("d", "dash"), ("g", "gap"), ("o", "dashOffset")] {
            let mut of = dashes.iter().filter(|d| d["n"] == n);
            if let Some(d) = of.next() {
                self.set(&mut o, hint, key, &d["v"], 0, 0.0, time, 1.0);
            }
            if of.next().is_some() {
                self.notes.insert("dash patterns of more than one dash and gap (the first are kept)");
            }
        }
        if let Some(trim) = trim {
            self.set(&mut o, hint, "trimStart", &trim["s"], 0, 0.0, time, 0.01);
            self.set(&mut o, hint, "trimEnd", &trim["e"], 0, 1.0, time, 0.01);
            self.set(&mut o, hint, "trimOffset", &trim["o"], 0, 0.0, time, 1.0 / 360.0);
            // (Lottie trims each path by itself unless told to go through them one after another.)
            if trim["m"] != 2 {
                o.insert("trimMode".into(), json!("synced"));
            }
        }
        J::Object(o)
    }

    /// A Shape of some Lottie shapes and the styles that paint them, the first on top
    /// (Zuri paints the last one last). A trim is a Stroke's in Zuri, for all that the
    /// Stroke paints: where it cuts only some of that, all is cut.
    fn shape(&mut self, shapes: &[(&J, Mods)], styles: &[&J], time: &Time) -> J {
        let trim = shapes.iter().find_map(|s| s.1.trim);
        if shapes.iter().any(|s| s.1.trim.is_none()) && trim.is_some() {
            self.notes.insert("a trim on some of the shapes a stroke paints (all of them are trimmed)");
        }
        // (Offset paths after them: each its outline grown, still ones.)
        let mut children: Vec<J> = shapes
            .iter()
            .map(|(item, mods)| {
                let mark = self.tracks.len();
                let geometry = self.geometry(item, mods.round, time);
                let written = self.tracks.len();
                // (Grown, the keys of what it was go with it.)
                if let Some(grown) = mods.offset.and_then(|by| self.offset(&geometry, item, by, mods.round.is_some(), time)) {
                    self.tracks.drain(mark..written);
                    return grown;
                }
                geometry
            })
            .collect();
        children.extend(styles.iter().rev().map(|style| self.paint(style, trim, time)));
        json!({ "type": "Shape", "children": children })
    }

    /// The outline merge paths of `mode` (1 to 5) make of `first` (what merge paths before them
    /// made) and `shapes` (Skottie's: each in turn with the first), at each frame it is taken at
    /// (one, where nothing is keyed; else each frame the keys span, as a rounded star's): Some(None)
    /// for mode 1, which leaves them as they are; None where it is not made here (a shape trimmed,
    /// rounded or offset from outside, or of a kind not drawn).
    fn merge(&mut self, first: Option<&Merged>, shapes: &[(&J, Mods)], mode: u64, time: &Time) -> Option<Option<Merged>> {
        let op = match mode {
            1 => return Some(None),
            2 => boolean::Op::Union,
            3 => boolean::Op::Difference,
            4 => boolean::Op::Intersect,
            _ => boolean::Op::Xor,
        };
        // (Each shape's outline where it is still; where it is keyed, its keys, for the frames.)
        let mut still: Vec<Option<boolean::Polygons>> = Vec::new();
        let mut keyed: Vec<&J> = Vec::new();
        for (item, mods) in shapes {
            if mods.trim.is_some() || mods.round.is_some() || mods.offset.is_some() {
                return None;
            }
            // (Its geometry as one written here: one that is keyed, or bound, has a name. What
            // is said of it holds of the outline too.)
            let mark = self.tracks.len();
            let o = self.geometry(item, None, time);
            self.tracks.truncate(mark);
            match outline_of(&o) {
                Some(outline) => still.push(Some(outline)),
                None if o.get("children").is_none() => {
                    keyed.extend(keyed_props(self.root, shape_props(item)));
                    still.push(None);
                }
                None => return None,
            }
        }
        // (Where merge paths before them were keyed, at their frames too.)
        let mut at: Vec<f64> = first.filter(|first| first.len() > 1).into_iter().flatten().map(|f| f.0).collect();
        let mut weighed = 0;
        if !keyed.is_empty() {
            // (Each frame weighs what the outline at the first does, as numbers: what is written is
            // weighed again below.)
            let each = self.merged_at(first, shapes, &still, op, 0.0).as_ref().map_or(64, numbers);
            let note = "merge paths keyed over more frames than a file may hold the outlines of (taken every so many frames)";
            weighed = each.max(64);
            at.extend(self.sampled_at(&keyed, time, weighed as f64, note));
        } else if at.is_empty() {
            at.push(0.0);
        }
        at.sort_by(f64::total_cmp);
        at.dedup();
        let mut out = Vec::new();
        for t in at {
            out.push((t, self.merged_at(first, shapes, &still, op, t)?));
        }
        if weighed > 0 {
            self.charge(&out, weighed);
        }
        Some(Some(out))
    }

    /// The outline merge paths of `op` make at the frame `t` of `first` (held at its frame before)
    /// and `shapes`, each `still` where it is so.
    fn merged_at(
        &mut self,
        first: Option<&Merged>,
        shapes: &[(&J, Mods)],
        still: &[Option<boolean::Polygons>],
        op: boolean::Op,
        t: f64,
    ) -> Option<boolean::Polygons> {
        let mut outline = first.map(|first| first[first.partition_point(|f| f.0 <= t).max(1) - 1].1.clone());
        for ((item, _), still) in shapes.iter().zip(still) {
            let these = still.clone().or_else(|| self.outline_at(item, t))?;
            outline = Some(match outline {
                None => these,
                Some(before) => boolean::apply(&before, &these, op),
            });
        }
        outline
    }

    /// The outline of the Lottie shape `item` at its frame `t`, as polygons.
    fn outline_at(&mut self, item: &J, t: f64) -> Option<boolean::Polygons> {
        let split = item["p"]["s"] == true || item["p"]["s"] == 1;
        let now = |l: &mut Self, prop: &J, dim: usize| at(&l.keys(prop), t, t).s.get(dim).copied().unwrap_or(0.0);
        let (x, y) = if split { (now(self, &item["p"]["x"], 0), now(self, &item["p"]["y"], 0)) } else { (now(self, &item["p"], 0), now(self, &item["p"], 1)) };
        let bezier = |b: &[f64]| zuri_core::geom::parse_svg_path(&path(b, true, false)).ok();
        // (A rectangle or an ellipse about its place; a star's or a path's points where they are.)
        let (path, place) = match item["ty"].as_str()? {
            "rc" => (zuri_core::geom::rect(now(self, &item["s"], 0) as f32, now(self, &item["s"], 1) as f32, [now(self, &item["r"], 0) as f32; 4]), [x, y]),
            "el" => (zuri_core::geom::ellipse(now(self, &item["s"], 0) as f32, now(self, &item["s"], 1) as f32), [x, y]),
            "sr" => {
                let points = now(self, &item["pt"], 0);
                (bezier(&flat(&self.star_at(item, points, [x, y], t)))?, [0.0, 0.0])
            }
            _ => (bezier(&at(&keys_as(slotted(self.root, &item["ks"]), &flat), t, t).s)?, [0.0, 0.0]),
        };
        Some(boolean::polygons(&path, &Mat::trs(place[0] as f32, place[1] as f32, 0.0, 1.0, 1.0), 0.05))
    }

    /// The points of the Lottie star or polygon `item` of `points` points at its frame `t`, about
    /// `centre`.
    fn star_at(&mut self, item: &J, points: f64, centre: [f64; 2], t: f64) -> J {
        let mut now = |key: &str| at(&self.keys(&item[key]), t, t).s.first().copied().unwrap_or(0.0);
        let (outer, inner, turn) = (now("or"), now("ir"), now("r"));
        polystar(points, outer, (item["sy"] != 2).then_some(inner), turn, centre, item["d"] == 3)
    }

    /// The points of the still Lottie rectangle or ellipse `item`, drawn backwards as lottie-web
    /// does it (its RectShapeProperty and EllShapeProperty), and what rounds its corners itself.
    fn backwards(&mut self, item: &J, split: bool) -> (J, Option<J>) {
        let mut now = |prop: &J, dim: usize| self.keys(prop)[0].s.get(dim).copied().unwrap_or(0.0);
        let (x, y) = if split { (now(&item["p"]["x"], 0), now(&item["p"]["y"], 0)) } else { (now(&item["p"], 0), now(&item["p"], 1)) };
        let (w, h, r) = (now(&item["s"], 0) / 2.0, now(&item["s"], 1) / 2.0, now(&item["r"], 0));
        if item["ty"] == "rc" {
            let corners = json!([[x + w, y - h], [x - w, y - h], [x - w, y + h], [x + w, y + h]]);
            return (json!({ "c": true, "v": corners, "i": vec![[0.0; 2]; 4], "o": vec![[0.0; 2]; 4] }), (r != 0.0).then(|| json!({ "r": item["r"] })));
        }
        let (a, b) = (w * 0.5519, h * 0.5519);
        let points = json!([[x, y - h], [x - w, y], [x, y + h], [x + w, y]]);
        (json!({ "c": true, "v": points, "i": [[a, 0.0], [0.0, -b], [-a, 0.0], [0.0, b]], "o": [[-a, 0.0], [0.0, b], [a, 0.0], [0.0, -b]] }), None)
    }

    /// The Shape of `shapes` painted by `styles`, with what merge paths made as its first geometry,
    /// a Path: held at each frame it was taken at where it is keyed.
    fn with_merged(&mut self, shapes: &[(&J, Mods)], styles: &[&J], merged: &Option<Merged>, time: &Time) -> J {
        let mut shape = self.shape(shapes, styles, time);
        let Some(merged) = merged else { return shape };
        let path = self.held_path(merged, "merged", time);
        if let Some(children) = shape["children"].as_array_mut() {
            children.insert(0, path);
        }
        shape
    }

    /// A Path of `outlines`: held at each frame it was taken at, where there are more than one.
    fn held_path(&mut self, outlines: &Merged, hint: &str, time: &Time) -> J {
        let mut o = obj("Path");
        o.insert("d".into(), json!(boolean::path_data(&outlines[0].1)));
        if outlines.len() > 1 {
            let target = self.name(&mut o, hint);
            let ds: Vec<String> = outlines.iter().map(|(_, outline)| boolean::path_data(outline)).collect();
            let keys: Vec<Kf> = outlines.iter().enumerate().map(|(n, (t, _))| Kf { t: *t, s: vec![n as f64], hold: true, ease: None }).collect();
            self.track(&target, "d", &keys, 0, time, &|k| ("value", json!(ds[k.s[0] as usize])));
        }
        J::Object(o)
    }

    /// The `geometry` of the Lottie shape `item` grown by the offset paths `op` after it (shrunk
    /// below 0), as lottie-web's OffsetPathModifier: which way is by the way its points go
    /// (clockwise on screen grows), its corners joined by `lj` (1 mitred while the tip is within
    /// `ml` of the corner, 2 round, 3 bevelled). A Path, held at each frame the keys of either
    /// span where they are keyed; None where it is left as it is (an open one, said, or one bound).
    // ponytail: of a flattened outline, where lottie-web offsets the curves themselves; an open
    // path, which lottie-web makes the outline of both its sides, is left.
    fn offset(&mut self, geometry: &J, item: &J, op: &J, rounded: bool, time: &Time) -> Option<J> {
        let (amount, limit) = (self.keys(&op["a"]), self.keys(&op["ml"]));
        let open = geometry["d"].as_str().is_some_and(|d| !d.trim_end().ends_with(['Z', 'z']));
        // (Still, its outline; keyed, at each frame, as merge paths' are. Bound, or open: as it is.)
        let still = outline_of(geometry);
        let mut keyed: Vec<&J> = keyed_props(self.root, [&op["a"], &op["ml"]]).collect();
        // (Open, bound to a slot, or keyed and rounded from outside (which the frames would not
        // be): as it is, said where it would grow.)
        let bound = still.is_none() && geometry.get("children").is_some();
        if open || bound || (still.is_none() && rounded) {
            if amount.len() > 1 || amount[0].s.first().is_some_and(|a| *a != 0.0) {
                self.notes.insert("offset paths of open shapes, of shapes bound to a slot, or of keyed shapes rounded from outside (they are as they are)");
            }
            return None;
        }
        if still.is_none() {
            keyed.extend(keyed_props(self.root, shape_props(item)));
        }
        if keyed.is_empty() && amount[0].s.first().is_none_or(|a| *a == 0.0) {
            return None;
        }
        // (With nothing keyed, one frame.)
        let each = still.as_ref().map_or(0, numbers).max(64);
        let note = "offset paths keyed over more frames than a file may hold the outlines of (taken every so many frames)";
        let mut outlines = Vec::new();
        for t in self.sampled_at(&keyed, time, each as f64, note) {
            let mut outline = still.clone().or_else(|| self.outline_at(item, t))?;
            let (a, ml) = [&amount, &limit].map(|keys| at(keys, t, t).s.first().copied().unwrap_or(0.0)).into();
            if a == 0.0 {
                outlines.push((t, outline));
                continue;
            }
            // (Which way its points go: a rectangle's, ellipse's or star's by its `d`, 3 the other
            // way; a path's by its points, clockwise on screen where its area counts up.)
            let clockwise = if item["ty"] == "sh" { boolean::signed_area(&outline) > 0.0 } else { item["d"].as_f64() != Some(3.0) };
            // (lottie-web's mitre is kept while its tip is within `ml` of the corner: while the
            // turn is under 2 atan(ml / a), the corner's inside angle over pi less that.)
            let join = match op["lj"].as_f64() {
                Some(2.0) => boolean::LineJoin::Round(0.1),
                Some(3.0) => boolean::LineJoin::Bevel,
                _ => boolean::LineJoin::Miter(std::f64::consts::PI - 2.0 * (ml / a.abs()).atan()),
            };
            outline = boolean::offset(&outline, if clockwise { a } else { -a }, join);
            outlines.push((t, outline));
        }
        self.charge(&outlines, each);
        Some(self.held_path(&outlines, "offset", time))
    }

    /// The copies a Lottie repeater makes of `items`, the shapes before it in its list:
    /// each a group of them with a transform of its own, the first on top. As lottie-web
    /// does it (its RepeaterModifier and SVGShapeElement.searchShapes, read 2026-11-29):
    /// copy number `n` (from the repeater's `o`, the offset, on) is moved `n` times its
    /// position, turned `n` times its rotation and sized by its scale `n` times over,
    /// about its anchor; the copies fade from its start opacity to its end opacity down
    /// the list; and with composite 1 the first copy is the top one, otherwise the last.
    // ponytail: the number of copies is taken as it is at its first key (said in a note). Its
    // offset, anchor or opacities keyed, or its scale keyed and raised to powers, each copy's
    // transform is taken at each frame (`sampled_at`). Sized unevenly and turned at once, a
    // copy is turned after it is sized, where lottie-web sizes it after it is turned: two
    // groups a copy would be exact.
    fn repeated(&mut self, items: &[J], rp: &J, time: &Time) -> Vec<J> {
        let tr = &rp["tr"];
        let count = self.keys(&rp["c"]);
        if count.len() > 1 {
            self.notes.insert("keys on how many copies a repeater makes (as many as at the first key)");
        }
        let wanted = count[0].s.first().copied().unwrap_or(0.0).ceil().max(0.0);
        // (Each read as every property is, its slot's where it has one, so that an expression on
        // one is said.)
        let props = [&rp["o"], &tr["a"], &tr["so"], &tr["eo"], &tr["p"], &tr["p"]["x"], &tr["p"]["y"], &tr["r"], &tr["s"]];
        let [offset_keys, anchor_keys, so, eo, at_p, at_x, at_y, r, sc] = props.map(|prop| self.keys(prop));
        let now = |keys: &[Kf], t: f64, dim: usize, rest: f64| at(keys, t, t).s.get(dim).copied().unwrap_or(rest);
        let (offset, anchor) = (now(&offset_keys, 0.0, 0, 0.0), [0, 1].map(|dim| now(&anchor_keys, 0.0, dim, 0.0)));
        let fade = [now(&so, 0.0, 0, 100.0), now(&eo, 0.0, 0, 100.0)];
        // (Not the transform of the group they are all in: that stays the group's.)
        let shapes: Vec<J> = items.iter().filter(|item| item["ty"] != "tr").cloned().collect();
        let weight = serde_json::to_vec(&shapes).map_or(1, |text| text.len().max(1));
        let copies = wanted.min(1000.0).min(self.again.0 as f64).min((self.again.1 / weight) as f64) as u32;
        self.again = (self.again.0 - copies, self.again.1 - copies as usize * weight);
        if (copies as f64) < wanted {
            self.notes.insert("a repeater's copies beyond 1000 (or beyond 20000 copies, or 16 MB of shapes written again, in all)");
        }
        let split = tr["p"]["s"] == true || tr["p"]["s"] == 1;
        let keyed = [&offset_keys, &anchor_keys, &so, &eo].iter().any(|keys| keys.len() > 1) || ((copies > 2 || offset != 0.0) && sc.len() > 1);
        let at_frames = if keyed && copies > 0 {
            // (A curved way of its place is taken straight, as `at` goes.)
            if frames(&tr["p"]).iter().any(|k| nums(&k["to"]).iter().chain(&nums(&k["ti"])).any(|v| *v != 0.0)) {
                self.notes.insert("curved motion paths (the way from key to key is straight)");
            }
            self.sampled_at(&props, time, 9.0 * copies as f64, "repeaters keyed over more frames than a file may hold (taken every so many frames)")
        } else {
            vec![]
        };
        let uneven = keys(&tr["s"]).iter().any(|k| k.s.first() != k.s.get(1).or(k.s.first()));
        if uneven && keys(&tr["r"]).iter().any(|k| k.s.first().is_some_and(|r| *r != 0.0)) {
            self.notes.insert("a repeater that sizes its copies unevenly and turns them (each is turned after it is sized)");
        }
        // The size of the copy at the offset: a part of a step is a part of the way from 1.
        // (Before the first copy, a negative offset, it is one over that.)
        let start = |size: f64, offset: f64| (size.powf(offset.abs().trunc()) * (1.0 + (size - 1.0) * offset.abs().fract())).powf(offset.signum());
        let name = rp["nm"].as_str().unwrap_or("repeater");
        let copy = |i: u32| {
            let step = if rp["m"].as_f64() == Some(1.0) { i } else { copies - 1 - i } as f64;
            let n = offset + step;
            let part = if copies > 1 { i as f64 / (copies - 1) as f64 } else { 0.0 };
            let opacity = fade[0] + (fade[1] - fade[0]) * part;
            let place = |prop: &J, dim: usize| mapped(prop, json!(0), &|v, _| v * n + anchor[dim]);
            let p = if split {
                json!({ "s": true, "x": place(&tr["p"]["x"], 0), "y": place(&tr["p"]["y"], 1) })
            } else {
                mapped(&tr["p"], json!([0, 0]), &|v, dim| v * n + anchor[dim.min(1)])
            };
            let mut transform = json!({ "ty": "tr", "p": p, "a": { "a": 0, "k": anchor }, "o": { "a": 0, "k": opacity },
                "r": mapped(&tr["r"], json!(0), &|v, _| v * n),
                "s": mapped(&tr["s"], json!([100, 100]), &|v, _| 100.0 * start(v / 100.0, offset) * (v / 100.0).powf(step)) });
            if !at_frames.is_empty() {
                // (Taken at each frame: `value(t)` of each, keyed straight from frame to frame.)
                let keyed =
                    |value: &dyn Fn(f64) -> Vec<f64>| json!({ "a": 1, "k": at_frames.iter().map(|t| json!({ "t": t, "s": value(*t) })).collect::<Vec<_>>() });
                let n = |t: f64| now(&offset_keys, t, 0, 0.0) + step;
                let anchor = |t: f64, dim: usize| now(&anchor_keys, t, dim, 0.0);
                transform["a"] = keyed(&|t| vec![anchor(t, 0), anchor(t, 1)]);
                transform["o"] = keyed(&|t| vec![now(&so, t, 0, 100.0) + (now(&eo, t, 0, 100.0) - now(&so, t, 0, 100.0)) * part]);
                transform["r"] = keyed(&|t| vec![now(&r, t, 0, 0.0) * n(t)]);
                transform["s"] = keyed(&|t| (0..2).map(|dim| now(&sc, t, dim, 100.0) / 100.0).map(|v| 100.0 * start(v, n(t) - step) * v.powf(step)).collect());
                transform["p"] = if split {
                    json!({ "s": true, "x": keyed(&|t| vec![now(&at_x, t, 0, 0.0) * n(t) + anchor(t, 0)]), "y": keyed(&|t| vec![now(&at_y, t, 0, 0.0) * n(t) + anchor(t, 1)]) })
                } else {
                    keyed(&|t| (0..2).map(|dim| now(&at_p, t, dim, 0.0) * n(t) + anchor(t, dim)).collect())
                };
            }
            let mut it = shapes.clone();
            it.push(transform);
            json!({ "ty": "gr", "nm": format!("{name} {}", i + 1), "it": it })
        };
        (0..copies).map(copy).collect()
    }

    /// What a list of Lottie shapes draws, in Zuri's order (the last on top). A style
    /// paints the shapes before it in its list, those of the groups among them too:
    /// `outer` is the styles of the lists around that come after this one. A trim, or a
    /// rounding of corners, changes the shapes before it likewise: `from` is what
    /// changes this list from outside.
    // ponytail: a style of a list around paints a group's shapes from inside the group,
    // under all that the group draws itself: right where the groups do not overlap and
    // their shapes are not one figure with holes. Folding a group's shapes into the
    // Shape of the list around (its transform into their own) would be exact. And the
    // shapes that several styles paint are written (with their Tracks) once for each
    // run of styles: one Shape cannot paint a part of its geometry.
    fn scope(&mut self, items: &[J], outer: &[&J], from: Mods, time: &Time) -> Vec<J> {
        // What is before a repeater is drawn by its copies and not by itself. (The last
        // one of the list first, as lottie-web has it: an earlier one is then in each
        // of its copies. The first one first would draw the same.)
        let repeater = |item: &J| item["ty"] == "rp" && item["hd"] != true;
        if let Some(n) = items.iter().rposition(repeater) {
            // (No deeper than a file means: beyond that the list is as if it had none.)
            if self.deep == 16 {
                self.notes.insert("repeaters more than 16 deep (one after another in a list is one in another)");
                let plain: Vec<J> = items.iter().filter(|item| !repeater(item)).cloned().collect();
                return self.scope(&plain, outer, from, time);
            }
            let mut copies = self.repeated(&items[..n], &items[n], time);
            copies.extend_from_slice(&items[n + 1..]);
            self.deep += 1;
            let out = self.scope(&copies, outer, from, time);
            self.deep -= 1;
            return out;
        }
        let items: Vec<&J> = items.iter().filter(|item| item["hd"] != true).collect();
        let style = |item: &J| matches!(item["ty"].as_str(), Some("fl" | "st" | "gf" | "gs"));
        let after = |n: usize, ty: &str| items[n + 1..].iter().copied().find(|item| item["ty"] == ty);
        let mods = |n: usize| Mods { trim: after(n, "tm").or(from.trim), round: after(n, "rd").or(from.round), offset: after(n, "op").or(from.offset) };
        // As Lottie has them, the first on top.
        let mut out: Vec<J> = Vec::new();
        let mut shapes: Vec<(&J, Mods)> = Vec::new();
        // (What merge paths made of the shapes before them: the first of the Shapes after.)
        let mut merged: Option<Merged> = None;
        // (How many of the shapes, what was merged one of them, a run of styles has painted.)
        let mut painted = 0;
        // (Whether a group came before, which merge paths do not take here.)
        let mut grouped = false;
        let mut n = 0;
        while n < items.len() {
            let item = items[n];
            match item["ty"].as_str() {
                Some("rc" | "el" | "sr" | "sh") => shapes.push((item, mods(n))),
                Some("gr") => {
                    grouped = true;
                    let later: Vec<&J> = items[n + 1..].iter().copied().filter(|after| style(after)).chain(outer.iter().copied()).collect();
                    let it = item["it"].as_array().map_or(&[][..], Vec::as_slice);
                    let inside = self.scope(it, &later, mods(n), time);
                    let tr = it.iter().find(|i| i["ty"] == "tr").unwrap_or(&J::Null);
                    // (See the note above: what a style from outside paints is in the
                    // group's Node with the rest, where lottie-web gives it the group's
                    // place and no more: not its opacity, nor its size for the pen.)
                    let not = |l: &mut Self, prop: &J, rest: f64| l.keys(prop).iter().any(|k| k.s.iter().any(|v| *v != rest));
                    let pen = later.iter().any(|style| matches!(style["ty"].as_str(), Some("st" | "gs")));
                    if !later.is_empty() && !inside.is_empty() && (not(self, &tr["o"], 100.0) || pen && not(self, &tr["s"], 100.0)) {
                        self.notes.insert("a group's opacity (a repeater's fade too) on shapes that a fill or stroke after the group paints, and its scale on such a stroke's width (lottie-web leaves those as they are)");
                    }
                    let mut group = self.transform(tr, item["nm"].as_str().unwrap_or("group"), true, time, inside);
                    // (A group a state machine listens on, by its name, as a layer is.)
                    if let Some(name) = item["nm"].as_str().filter(|nm| !self.in_matte && self.wanted.contains(*nm) && self.found.insert(nm.to_string())) {
                        group = vec![json!({ "type": "Node", "name": name, "children": group })];
                    }
                    out.extend(group.into_iter().rev());
                }
                // Styles one after another paint the same shapes: one Shape.
                Some(_) if style(item) => {
                    let run = items[n..].iter().take_while(|next| style(next)).count();
                    if painted > 0 && self.repainted == 0 {
                        self.notes.insert("shapes painted again by more fills and strokes than a file may have of them (the styles past that paint nothing)");
                    } else if !shapes.is_empty() || merged.is_some() {
                        let all = shapes.len() + usize::from(merged.is_some());
                        let mark = self.tracks.len();
                        let shape = self.with_merged(&shapes, &items[n..n + run], &merged, time);
                        // (Those a run before painted are written again.)
                        if painted > 0 {
                            let heft = heft(&shape) + self.tracks[mark..].iter().map(heft).sum::<usize>();
                            self.repainted = self.repainted.saturating_sub((heft / all * painted).max(1));
                        }
                        painted = all;
                        out.push(shape);
                    }
                    n += run - 1;
                }
                // Merge paths: the shapes before them in the list are one outline, by its
                // mode, as Skottie (Skia's) has it: each of them in turn with the first (the
                // first less the rest, where it takes away), and what painted them before
                // paints nothing. Merge (1) is the outlines as they are, together.
                // (Of merge paths before them, that outline is the first. A mode written 3.0 is 3.)
                Some("mm") => match item["mm"].as_f64().unwrap_or(1.0) {
                    mode if mode.fract() != 0.0 || !(1.0..=5.0).contains(&mode) => {
                        self.notes.insert("merge paths of a mode Lottie has not (the shapes are painted as they are)");
                    }
                    mode => match self.merge(merged.as_ref(), &shapes, mode as u64, time) {
                        Some(outline) if !grouped => {
                            // (What painted them before goes, and the keys of it.)
                            let mut gone = BTreeSet::new();
                            names_in(&out, &mut gone);
                            self.tracks.retain(|t| t["target"].as_str().is_none_or(|name| !gone.contains(name)));
                            out.clear();
                            if outline.is_some() {
                                (merged, shapes, painted) = (outline, Vec::new(), 0);
                            }
                        }
                        _ => drop(self.notes.insert(
                            "merge paths of shapes that are trimmed, rounded or offset from outside, or of groups before them (the shapes are painted as they are)",
                        )),
                    },
                },
                Some("tm" | "tr" | "rd" | "op") | None => {}
                Some(_) => drop(self.notes.insert("shape modifiers other than trims, rounded corners, repeaters, merge paths and offsets (puckers and the like)")),
            }
            n += 1;
        }
        if (!shapes.is_empty() || merged.is_some()) && !outer.is_empty() {
            out.push(self.with_merged(&shapes, outer, &merged, time));
        }
        out.reverse();
        out
    }

    /// `content` cut by a layer's masks: in a Node with a Clip for each cut and the
    /// Shapes the Clips name. Also what it was cut to.
    // Where their order matters, they are one outline (`in_order`), keyed ones at each frame.
    // Otherwise those that add are one Shape (with those that take the difference, by the
    // even-odd rule: right while the added ones do not overlap each other); then each that
    // subtracts or intersects cuts that, as a Clip of its own (a keyed one morphs). A mask
    // that is inverted and adds is taken as one that subtracts, which it is when none adds.
    fn masks(&mut self, layer: &J, time: &Time, content: Vec<J>) -> (Vec<J>, Cuts) {
        let (mut adds, mut rest): (Vec<&J>, Vec<(&J, bool)>) = (Vec::new(), Vec::new());
        let (mut cut, mut inverted_add, mut late) = (false, false, false);
        let mut ordered: Vec<&J> = Vec::new();
        for mask in layer["masksProperties"].as_array().into_iter().flatten() {
            // (One with no path is no mask.)
            if keys_as(&mask["pt"], &flat)[0].s.is_empty() {
                continue;
            }
            let mode = (mask["mode"].as_str().unwrap_or("a"), mask["inv"] == true);
            inverted_add |= mode == ("a", true);
            // (Any that adds, inverted or not, after a cut is a union in Lottie.)
            late |= matches!(mode, ("a", _) | ("f", false)) && cut;
            cut |= matches!(mode, ("s" | "i", _) | ("a", true));
            match mode {
                ("n", _) => continue,
                ("a" | "f", false) => adds.push(mask),
                // (Cut out of what there is: a hole.)
                ("s", false) | ("a" | "i", true) => rest.push((mask, true)),
                ("i", false) | ("s", true) => rest.push((mask, false)),
                _ => {
                    self.notes.insert("masks that lighten, darken or take an inverted difference");
                    continue;
                }
            }
            ordered.push(mask);
            let mut off = |prop: &J, rest: f64| self.keys(prop).iter().any(|k| k.s.iter().any(|v| *v != rest));
            if off(&mask["o"], 100.0) || off(&mask["x"], 0.0) || off(&mask["f"], 0.0) {
                self.notes.insert("a mask's opacity, feather and expansion");
            }
        }
        let (mut cuts, mut shapes) = (Cuts::new(), Vec::new());
        if late || inverted_add && !adds.is_empty() {
            match self.in_order(&ordered, time) {
                Some(outlines) => {
                    let mut shape = obj("Shape");
                    cuts.push((self.name(&mut shape, "mask"), false));
                    shape.insert("children".into(), json!([self.held_path(&outlines, "mask", time)]));
                    let children: Vec<J> = [clip(&cuts[0], false), J::Object(shape)].into_iter().chain(content).collect();
                    return (vec![json!({ "type": "Node", "children": children })], cuts);
                }
                None => drop(self.notes.insert(
                    "masks that add after one that subtracts or intersects, or that add inverted beside one that adds, of no path (taken as if those that add came first)",
                )),
            }
        }
        let odd = adds.iter().any(|mask| mask["mode"] == "f");
        let added = (!adds.is_empty()).then_some((adds, odd, false));
        for (masks, evenodd, hole) in added.into_iter().chain(rest.into_iter().map(|(mask, hole)| (vec![mask], hole, hole))) {
            let mut paths: Vec<J> = Vec::new();
            for mask in masks {
                let mut path = obj("Path");
                self.bezier(&mut path, mask["nm"].as_str().unwrap_or("mask"), &mask["pt"], true, !evenodd, None, time);
                paths.push(J::Object(path));
            }
            // (A hole is all but the mask: what is in one path and not in the other.)
            paths.extend(hole.then(|| json!({ "type": "Path", "d": "M-100000 -100000 L100000 -100000 L100000 100000 L-100000 100000 Z" })));
            let mut shape = obj("Shape");
            cuts.push((self.name(&mut shape, "mask"), evenodd));
            shape.insert("children".into(), J::Array(paths));
            shapes.push(J::Object(shape));
        }
        if cuts.is_empty() {
            return (content, cuts);
        }
        let children: Vec<J> = cuts.iter().map(|cut| clip(cut, false)).chain(shapes).chain(content).collect();
        (vec![json!({ "type": "Node", "children": children })], cuts)
    }

    /// The outline of `masks`, made in their order as After Effects does: each (inverted, all but
    /// it) added to what the ones before it left, taken from it, intersected with it, or either but
    /// not both (difference); the first that takes away or intersects takes from all of the layer.
    /// Where one is keyed (its own keys or a slot's), at each frame the keys span, within the
    /// file's budget of outlines.
    fn in_order(&mut self, masks: &[&J], time: &Time) -> Option<Merged> {
        let keyed: Vec<&J> = keyed_props(self.root, masks.iter().map(|mask| &mask["pt"])).collect();
        let each = self.masks_at(masks, 0.0).as_ref().map_or(0, numbers).max(64);
        let note = "masks whose order matters keyed over more frames than a file may hold the outlines of (taken every so many frames)";
        let mut out = Vec::new();
        for t in self.sampled_at(&keyed, time, each as f64, note) {
            out.push((t, self.masks_at(masks, t)?));
        }
        self.charge(&out, each);
        Some(out)
    }

    /// The outline of `masks` at the frame `t`, made in their order: see `in_order`.
    fn masks_at(&mut self, masks: &[&J], t: f64) -> Option<boolean::Polygons> {
        let all = boolean::polygons(&zuri_core::geom::rect(200_000.0, 200_000.0, [0.0; 4]), &Mat::IDENTITY, 1.0);
        let mut outline = if matches!(masks.first()?["mode"].as_str(), Some("s" | "i")) { all.clone() } else { Vec::new() };
        for mask in masks {
            let points = at(&keys_as(slotted(self.root, &mask["pt"]), &flat), t, t).s;
            let mut these = boolean::polygons(&zuri_core::geom::parse_svg_path(&path(&points, true, false)).ok()?, &Mat::IDENTITY, 0.05);
            if mask["inv"] == true {
                these = boolean::apply(&all, &these, boolean::Op::Difference);
            }
            let op = match mask["mode"].as_str().unwrap_or("a") {
                "s" => boolean::Op::Difference,
                "i" => boolean::Op::Intersect,
                "f" => boolean::Op::Xor,
                _ => boolean::Op::Union,
            };
            outline = boolean::apply(&outline, &these, op);
        }
        Some(outline)
    }

    /// What a text layer draws: its first text, of the shapes of its letters that the file
    /// has (`chars`), placed as lottie-web places them (`TextProperty.completeTextData`,
    /// `TextAnimatorProperty.getMeasures`), in its fill and stroke as one Shape. None, said,
    /// where the file has no such shapes (a font by name alone).
    // ponytail: a glyph's own groups are taken as they stand (the exporter writes them
    // still and in place); a letter lottie-web would write as several (a sequence that
    // joins) is a letter for each `char`.
    fn text(&mut self, layer: &J, time: &Time) -> Option<Vec<J>> {
        let t = &layer["t"];
        let docs = frames(&t["d"]);
        let Some(doc) = docs.first().map(|d| &d["s"]).filter(|d| d["t"].is_string()) else {
            self.notes.insert("a text layer with no text");
            return None;
        };
        let root = self.root;
        // (A font it does not name is the first: as lottie-web's getFontByName.)
        let fonts = root["fonts"]["list"].as_array().map_or(&[][..], Vec::as_slice);
        let Some(font) = fonts.iter().find(|f| f["fName"] == doc["f"]).or(fonts.first()) else {
            self.notes.insert("text layers set in a font by name alone (no shapes of its letters in the file, nor its font file beside it)");
            return None;
        };
        let mut text: Vec<String> = doc["t"].as_str()?.chars().take(10_001).map(String::from).collect();
        if text.len() > 10_000 {
            text.pop();
            self.notes.insert("a text's letters beyond 10000 (cut short)");
        }
        // Its letters' shapes: those the file has of its font, or else those of a font file
        // beside it named as the font (what a browser draws a font by name in, measured letter
        // by letter as lottie-web's measureText is: no kerning).
        let ours = |g: &&J| g["style"] == font["fStyle"] && g["fFamily"] == font["fFamily"];
        let chars = root["chars"].as_array().map_or(&[][..], Vec::as_slice);
        let made = if chars.iter().any(|g| ours(&g)) {
            Some(Vec::new())
        } else {
            self.font_file(font).and_then(|bytes| letters_of(&bytes, weight(font), if self.again.0 == 0 { &[] } else { &text }))
        };
        let Some(made) = made else {
            self.notes.insert("text layers set in a font by name alone (no shapes of its letters in the file, nor its font file beside it)");
            return None;
        };
        for (gone, note) in [
            (t["d"]["x"].is_string(), "expressions (the keys under them are kept)"),
            (docs.len() > 1, "a text layer's text keyed (the first is kept)"),
            (doc["ca"].as_i64().is_some_and(|ca| ca != 0), "text set in capitals or small capitals (it is as written)"),
        ] {
            if gone {
                self.notes.insert(note);
            }
        }
        let size = doc["s"].as_f64().unwrap_or(0.0);
        let scale = size / 100.0;
        // (Its font's letters, each by the first the file has of it.)
        let mut glyphs = std::collections::HashMap::new();
        for g in chars.iter().filter(ours).chain(&made) {
            glyphs.entry(g["ch"].as_str().unwrap_or("")).or_insert(g);
        }
        let glyph = |c: &str| glyphs.get(c).copied();
        let newline = |c: &str| c == "\r" || c == "\u{3}";
        // (A letter it has no shape of takes no room and draws nothing, as lottie-web's.)
        let width = |c: &str| if newline(c) { 0.0 } else { glyph(c).and_then(|g| g["w"].as_f64()).unwrap_or(0.0) * scale };
        let tracking = doc["tr"].as_f64().unwrap_or(0.0) / 1000.0 * size;
        if text.iter().any(|c| !newline(c) && glyph(c).is_none()) {
            self.notes.insert("letters of a text that the file has no shapes of (left out, as lottie-web does)");
        }
        // (A letter drawn as a composition of its own, lottie-web's `t` of 1, has no shapes here.)
        if text.iter().filter_map(|c| glyph(c)).any(|g| g["t"] == 1) {
            self.notes.insert("letters drawn as compositions (left out)");
        }
        // In a box: lines broken at the last space before the letter that would cross its
        // edge, or before that letter where there is none. (Not before the first letter of a
        // line: lottie-web's would break there without end.)
        let boxed = nums(&doc["sz"]).first().copied();
        if let Some(across) = boxed {
            let (mut i, mut line, mut space) = (0, 0.0, None);
            while i < text.len() {
                if text[i] == " " {
                    space = Some(i);
                } else if newline(&text[i]) {
                    line = 0.0;
                }
                let w = width(&text[i]);
                if line > 0.0 && line + w > across && text[i] != " " {
                    match space.take() {
                        Some(at) => (text[at], i) = ("\r".into(), at),
                        None => text.insert(i, "\r".into()),
                    }
                    line = 0.0;
                } else {
                    line += w + tracking;
                }
                i += 1;
            }
        }
        // How wide each line is: its letters and the tracking between, not its spaces at the end.
        let mut lines = vec![-tracking];
        let mut spaces = 0.0;
        for c in &text {
            let line = lines.last_mut()?;
            if newline(c) {
                lines.push(-tracking);
                spaces = 0.0;
            } else if c == " " {
                spaces += width(c) + tracking;
            } else {
                *line += width(c) + tracking + spaces;
                spaces = 0.0;
            }
        }
        // Each letter from the baseline of its line, as lottie-web: a line further on is its
        // height lower (and the second 1 more); its justification by its width, within the box
        // or about the start; a box's top its ascent above the first baseline.
        let across = boxed.unwrap_or(0.0);
        let start = |line: f64| (across - line) * justified(doc["j"].as_i64().unwrap_or(0));
        let ascent = font["ascent"].as_f64().unwrap_or(0.0) * scale;
        // (Where the box is: as lottie-web, its ascent down from `ps`, and none without one.)
        let ps = nums(&doc["ps"]);
        let (dx, dy) = if ps.is_empty() { (0.0, 0.0) } else { (ps[0], ps.get(1).copied().unwrap_or(0.0) + ascent) };
        let height = doc["lh"].as_f64().filter(|lh| *lh != 0.0).unwrap_or(size * 1.2);
        // (With animators that move its letters, each letter is drawn about its middle on its
        // baseline, where its Node stands, as lottie-web turns and sizes it there.)
        // (LottieFiles' Creator writes a saturation and brightness of 100 for none, by its own
        // defaults, where lottie-web's 100 is all: in its files those are left, said where not 100.)
        let creator = self.root["meta"]["g"].as_str().is_some_and(|g| g.starts_with("@lottiefiles/creator"));
        let mut owned: Vec<J> = t["a"].as_array().cloned().unwrap_or_default();
        if creator {
            for p in owned.iter_mut().filter_map(|a| a["a"].as_object_mut()) {
                for k in ["fs", "fb"] {
                    if p.remove(k).is_some_and(|v| !frames(&v).is_empty() || nums(&v["k"]).iter().any(|n| *n != 100.0)) {
                        self.notes.insert("text animators' saturation and brightness in a file of LottieFiles' Creator (left out: it writes 100 for none)");
                    }
                }
            }
        }
        let all: Vec<&J> = owned.iter().collect();
        let animators = animated(&all, text_color(&doc["fc"]), &mut self.notes);
        // (Along a mask's path: each letter a Node of its own, where lottie-web lays it.)
        let along = t["p"]["m"].as_u64().and_then(|m| self.along(layer, &t["p"], m as usize)).map(|a| Along {
            widths: text.iter().map(|c| width(c)).collect(),
            lines: lines.clone(),
            tracking,
            ..a
        });
        if !t["p"]["m"].is_null() && along.is_none() && !self.notes.iter().any(|n| n.starts_with("text on a path of more")) {
            self.notes.insert("text on a path that has no length, or that is not a mask's");
        }
        let moving = !animators.is_empty() || along.is_some();
        if moving && (t["m"]["g"].as_i64().is_some_and(|g| g != 1) || nums(&t["m"]["a"]["k"]).iter().any(|v| *v != 0.0)) {
            self.notes
                .insert("text animators grouped by words, lines or all, or turned about another point (by letters, about each one's middle on its baseline)");
        }
        let (mut x, mut y, mut line) = (0.0, -doc["ls"].as_f64().unwrap_or(0.0), 0);
        let (mut items, mut dropped, mut letters) = (Vec::new(), false, Vec::new());
        for (i, c) in text.iter().enumerate() {
            if newline(c) {
                (x, y, line) = (0.0, y + height + if line == 0 { 1.0 } else { 0.0 }, line + 1);
                continue;
            }
            let origin = (dx + x + start(lines[line]), dy + y);
            // (On a path, only how far down its line is, and that across the path.)
            let middle = if along.is_some() { (0.0, y) } else { (origin.0 + width(c) / 2.0, origin.1) };
            let at = if moving { (-width(c) / 2.0, 0.0) } else { origin };
            if moving {
                letters.push((i, middle, items.len()));
            }
            x += width(c) + tracking;
            let mut shapes = Vec::new();
            paths(glyph(c).map_or(&J::Null, |g| &g["data"]["shapes"]), &mut shapes);
            // (Each letter is its shapes written again: within the budget repeaters have.)
            let weight = serde_json::to_vec(&shapes).map_or(1, |bytes| bytes.len().max(1));
            if self.again.0 == 0 || self.again.1 < weight {
                self.notes.insert("letters of texts beyond 20000, or 16 MB of their shapes, in all, with repeaters' copies (cut short)");
                dropped = true;
                break;
            }
            self.again = (self.again.0 - 1, self.again.1 - weight);
            for sh in shapes {
                if sh["ks"]["x"].is_string() {
                    self.notes.insert("expressions (the keys under them are kept)");
                }
                let Some(k) = sh["ks"]["k"].as_object().filter(|_| sh["ks"]["a"] != 1) else {
                    self.notes.insert("a letter's shape that is keyed (left out)");
                    dropped = true;
                    continue;
                };
                let moved = |key: &str, by: (f64, f64)| -> J {
                    let points = k.get(key).and_then(J::as_array).map_or(&[][..], Vec::as_slice);
                    points
                        .iter()
                        .map(|p| {
                            let p = nums(p);
                            json!([num(by.0 + p.first().unwrap_or(&0.0) * scale), num(by.1 + p.get(1).unwrap_or(&0.0) * scale)])
                        })
                        .collect()
                };
                let ks =
                    json!({ "i": moved("i", (0.0, 0.0)), "o": moved("o", (0.0, 0.0)), "v": moved("v", at), "c": k.get("c").cloned().unwrap_or(json!(true)) });
                items.push(json!({ "ty": "sh", "ks": { "a": 0, "k": ks } }));
            }
        }
        // Its stroke over its fill (as lottie-web's SVG), round at the joins.
        let color = |c: &J| c.is_array().then(|| json!({ "a": 0, "k": c }));
        let mut paints = Vec::new();
        if let Some(c) = color(&doc["sc"]).filter(|_| doc["sw"].as_f64().is_some_and(|w| w > 0.0)) {
            paints.push(json!({ "ty": "st", "c": c, "w": { "a": 0, "k": doc["sw"] }, "lj": 2 }));
        }
        if let Some(c) = color(&doc["fc"]) {
            paints.push(json!({ "ty": "fl", "c": c }));
        }
        if moving {
            let ends = letters.iter().map(|l| l.2).skip(1).chain([items.len()]);
            let letters: Vec<(usize, (f64, f64), Vec<J>)> =
                letters.iter().zip(ends).map(|(&(i, middle, from), to)| (i, middle, items[from..to].to_vec())).collect();
            let fill = text_color(&doc["fc"]);
            let justify = doc["j"].as_i64().unwrap_or(0);
            return Some(self.letters(layer, &animators, &text, letters, &paints, fill, justify, along.as_ref(), time))
                .filter(|drawn| !(dropped && drawn.is_empty()));
        }
        items.extend(paints);
        // (One that drew nothing because its letters were left out is no text: as a matte, not taken
        // for a mask of nothing.)
        Some(self.scope(&items, &[], Mods::default(), time)).filter(|drawn| !(dropped && drawn.is_empty()))
    }

    /// A text's letters as animators move them: each a Node at its middle on its baseline
    /// holding a Shape of its paths (`(index in the text, middle, paths)`) in `paints`, its
    /// place, size, turn, opacity and fill color (from `fill`) as the animators' shares of it
    /// make them at each frame of the layer (where anything of them is keyed: else once).
    #[allow(clippy::too_many_arguments)]
    fn letters(
        &mut self,
        layer: &J,
        animators: &[&J],
        text: &[String],
        letters: Vec<(usize, (f64, f64), Vec<J>)>,
        paints: &[J],
        fill: [f64; 3],
        justify: i64,
        along: Option<&Along>,
        time: &Time,
    ) -> Vec<J> {
        if letters.is_empty() {
            return Vec::new();
        }
        // Each letter's place in each animator's count, as lottie-web's `anIndexes` (counted
        // before the count goes on), and the count.
        let counts: Vec<(Vec<f64>, f64)> = animators
            .iter()
            .map(|a| {
                let based = a["s"]["b"].as_i64().unwrap_or(1);
                let (mut n, mut at) = (0.0, Vec::new());
                for (i, c) in text.iter().enumerate() {
                    at.push(n);
                    let (line, last) = (c == "\r" || c == "\u{3}", i + 1 == text.len());
                    let counts = match based {
                        2 => !line && c != " ",
                        3 => line || c == " " || last,
                        4 => line || last,
                        _ => !line,
                    };
                    n += if counts { 1.0 } else { 0.0 };
                }
                (at, n)
            })
            .collect();
        // Each animator's keys, read once: of its selector (start, end, offset, amount,
        // smoothness, ease high, ease low) and of what it changes (place, size, turn, opacity,
        // fill color).
        let names = [("s", 0.0), ("e", 100.0), ("o", 0.0), ("a", 100.0), ("sm", 100.0), ("xe", 0.0), ("ne", 0.0)];
        // (Each property its keys.)
        type Read = Vec<Vec<Kf>>;
        let read: Vec<(Read, Read)> = animators
            .iter()
            .map(|a| {
                let sel = names.iter().map(|(k, rest)| self.keyed_or(&a["s"][*k], &[*rest])).collect();
                let props = [
                    ("p", &[0.0, 0.0][..]),
                    ("s", &[100.0, 100.0]),
                    ("r", &[0.0]),
                    ("o", &[100.0]),
                    ("fc", &fill[..]),
                    ("fh", &[0.0]),
                    ("fs", &[0.0]),
                    ("fb", &[0.0]),
                    ("t", &[0.0]),
                ]
                .iter()
                .map(|(k, rest)| self.keyed_or(&a["a"][*k], rest))
                .collect();
                (sel, props)
            })
            .collect();
        let keyed = read.iter().any(|(sel, props)| sel.iter().chain(props).any(|k| k.len() > 1)) || along.is_some_and(|a| a.margin.len() > 1);
        // (Each animator's fill color 0 to 1, or 0 to 255 in old files: by all its keys at once.)
        let units: Vec<f64> =
            read.iter().map(|(_, props)| if props[4].iter().flat_map(|k| k.s.iter().take(3)).any(|v| *v > 1.0) { 255.0 } else { 1.0 }).collect();
        // (Each frame of the layer where anything is keyed; at most 1000000 letters' frames in a
        // file, past that every so many, said.)
        // (Of the layer's frames, those the artboard's timeline shows.)
        let (seen_from, seen_to) = seen(time, self.end);
        let from = layer["ip"].as_f64().unwrap_or(0.0).max(seen_from.floor());
        let to = layer["op"].as_f64().unwrap_or(0.0).min(seen_to.ceil() + 1.0).max(from);
        let span = (to - from).max(1.0).ceil();
        let want = if keyed { span * letters.len() as f64 } else { letters.len() as f64 };
        // (And at most 100000 frames a letter, as the samples of each are kept at once.)
        let (budget, alone) = ((want / self.sampled.max(1) as f64).ceil(), (span / 100_000.0).ceil());
        let step = if keyed { budget.max(alone).max(1.0) } else { span };
        if keyed && budget > 1.0 {
            self.notes.insert("text animators over more than 1000000 letters' frames in a file (taken every so many frames)");
        }
        if keyed && alone > 1.0 {
            self.notes.insert("text animators over more than 100000 frames of a layer (taken every so many frames)");
        }
        let frames_at: Vec<f64> = (0..).map(|n| from + n as f64 * step).take_while(|f| *f < to || *f == from).collect();
        self.sampled = self.sampled.saturating_sub(frames_at.len() * letters.len());
        // (Each letter's line, and the first letter of each: tracking moves a letter by its own
        // and those before it on its line but the first, as lottie-web's pen goes.)
        let mut line = 0;
        let line_of: Vec<usize> = text
            .iter()
            .map(|c| {
                let at = line;
                line += usize::from(c == "\r" || c == "\u{3}");
                at
            })
            .collect();
        let order: Vec<usize> = letters.iter().map(|l| l.0).collect();
        // (Each animator's selector at a frame: a value written as no number is its rest.)
        let select = |n: usize, f: f64| {
            let sel = |k: usize| self::at(&read[n].0[k], f, f).s.first().copied().unwrap_or(names[k].1);
            Sel {
                s: sel(0),
                e: sel(1),
                o: sel(2),
                a: sel(3) / 100.0,
                sm: sel(4),
                xe: sel(5),
                ne: sel(6),
                index: animators[n]["s"]["r"].as_i64() == Some(2),
                shape: animators[n]["s"]["sh"].as_i64().unwrap_or(1),
            }
        };
        // (On a path, where each letter stands on it at each frame, and its turn: the animators'
        // places across and their tracking go along it.)
        let placed: Vec<Vec<([f64; 2], f64)>> = along.map_or_else(Vec::new, |along| {
            frames_at
                .iter()
                .map(|&f| {
                    let by = |k: usize, prop: usize| -> f64 {
                        (0..animators.len())
                            .map(|n| {
                                let v = self::at(&read[n].1[prop], f, f).s.first().copied().unwrap_or(0.0);
                                v * share(&select(n, f), counts[n].0[k], counts[n].1)
                            })
                            .sum()
                    };
                    let across: Vec<f64> = order.iter().map(|k| by(*k, 0)).collect();
                    let tracked: Vec<f64> = order.iter().map(|k| if justify == 0 { 0.0 } else { by(*k, 8) }).collect();
                    along.walk(&order, &line_of, justify, self::at(&along.margin, f, f).s.first().copied().unwrap_or(0.0), &across, &tracked)
                })
                .collect()
        });
        // (Off a path, each letter's tracking at each frame: by the shares of it and those before
        // it on its line, but the first where the text is to the left. Centred or to the right,
        // the line is moved back by half or all of what its letters' tracking comes to, and
        // centred by the tracking of the first letter of each line so far, as lottie-web has it.)
        let tracking: Vec<Vec<f64>> = if along.is_some() || animators.iter().all(|a| a["a"]["t"].is_null()) {
            Vec::new()
        } else {
            let back = -justified(justify);
            frames_at
                .iter()
                .map(|&f| {
                    let mut out = vec![0.0; order.len()];
                    for n in (0..animators.len()).filter(|n| !animators[*n]["a"]["t"].is_null()) {
                        let (by, sel) = (self::at(&read[n].1[8], f, f).s.first().copied().unwrap_or(0.0), select(n, f));
                        let (mut from, mut lines) = (0, 0.0);
                        while from < order.len() {
                            let line = line_of[order[from]];
                            let to = from + order[from..].iter().take_while(|k| line_of[**k] == line).count();
                            lines += 1.0;
                            let of: Vec<f64> = order[from..to].iter().map(|k| by * share(&sel, counts[n].0[*k], counts[n].1)).collect();
                            let moved = of.iter().sum::<f64>() * back;
                            let moved = if moved == 0.0 { 0.0 } else { moved + if justify == 2 { lines * by * back } else { 0.0 } };
                            let mut run = 0.0;
                            for (q, v) in of.iter().enumerate() {
                                if justify != 0 || q > 0 {
                                    run += v;
                                }
                                out[from + q] += run + moved;
                            }
                            from = to;
                        }
                    }
                    out
                })
                .collect()
        };
        let mut out = Vec::new();
        for (l, (i, middle, paths)) in letters.into_iter().enumerate() {
            // Per frame: x, y, scale x, scale y, turn, opacity, and the fill's color.
            let mut channels: Vec<Vec<Kf>> = vec![Vec::new(); 7];
            for (q, &f) in frames_at.iter().enumerate() {
                let (mut v, mut c) = ([middle.0, middle.1, 1.0, 1.0, 0.0, 1.0], fill);
                for (n, ((a, (_, props)), (at, total))) in animators.iter().zip(&read).zip(&counts).enumerate() {
                    let unit = &units[n];
                    let now = |keys: &[Kf]| self::at(keys, f, f).s;
                    let selector = select(n, f);
                    let m = share(&selector, at[i], *total);
                    let (p, sc, r, o) = (now(&props[0]), now(&props[1]), now(&props[2]), now(&props[3]));
                    let d = |v: &[f64], n: usize, rest: f64| v.get(n).copied().unwrap_or(rest);
                    if along.is_none() {
                        v[0] += d(&p, 0, 0.0) * m;
                    }
                    v[1] += d(&p, 1, 0.0) * m;
                    v[2] *= 1.0 + (d(&sc, 0, 100.0) / 100.0 - 1.0) * m;
                    v[3] *= 1.0 + (d(&sc, 1, 100.0) / 100.0 - 1.0) * m;
                    v[4] += d(&r, 0, 0.0) * m;
                    // (Only what it has: lottie-web's opacity the share twice over.)
                    if !a["a"]["o"].is_null() {
                        v[5] += (d(&o, 0, 100.0) / 100.0 * m - v[5]) * m;
                    }
                    if !a["a"]["fc"].is_null() {
                        let to = now(&props[4]);
                        c = std::array::from_fn(|n| c[n] + (d(&to, n, c[n] * unit) / unit - c[n]) * m);
                    }
                    // (Then its hue (degrees), saturation and brightness (hundredths) added, as
                    // lottie-web's addHueToRGB and the rest: each by way of HSV, in that order.)
                    for (at, key, by) in [(0, "fh", 1.0 / 360.0), (1, "fs", 0.01), (2, "fb", 0.01)] {
                        if !a["a"][key].is_null() {
                            let mut hsv = rgb_to_hsv(c);
                            hsv[at] += d(&now(&props[at + 5]), 0, 0.0) * by * m;
                            // (A hue past a turn goes round once; the others stay within 0 and 1.)
                            hsv[at] = match at {
                                0 if hsv[0] > 1.0 => hsv[0] - 1.0,
                                0 if hsv[0] < 0.0 => hsv[0] + 1.0,
                                0 => hsv[0],
                                _ => hsv[at].clamp(0.0, 1.0),
                            };
                            c = hsv_to_rgb(hsv);
                        }
                    }
                }
                if let Some(row) = tracking.get(q) {
                    v[0] += row[l];
                }
                // (On a path: at its place on it, what is across its line turned with it where
                // its letters are, as lottie-web's.)
                if let Some(along) = along {
                    let ([x, y], turn) = placed[q][l];
                    if along.turned {
                        let (sin, cos) = turn.to_radians().sin_cos();
                        (v[0], v[1]) = (x - v[1] * sin, y + v[1] * cos);
                        v[4] += turn;
                    } else {
                        (v[0], v[1]) = (x, y + v[1]);
                    }
                }
                for (n, x) in v.into_iter().enumerate() {
                    channels[n].push(Kf { t: f, s: vec![x], hold: false, ease: None });
                }
                channels[6].push(Kf { t: f, s: c.to_vec(), hold: false, ease: None });
            }
            let mut node = obj("Node");
            for (n, (property, rest)) in
                [("x", f64::NAN), ("y", f64::NAN), ("scaleX", 1.0), ("scaleY", 1.0), ("rotation", 0.0), ("opacity", 1.0)].into_iter().enumerate()
            {
                let keys = straight(&channels[n]);
                if keys.len() > 1 {
                    let target = self.name(&mut node, "letter");
                    self.track(&target, property, &keys, 0, time, &|k| ("value", num(k.s[0])));
                }
                if keys[0].s[0] != rest {
                    node.insert(property.into(), num(keys[0].s[0]));
                }
            }
            let mut shapes = self.scope(&[paths, paints.to_vec()].concat(), &[], Mods::default(), time);
            let colors = straight(&channels[6]);
            if colors.len() > 1 || colors[0].s != fill {
                let first = shapes.first_mut().and_then(|s| s["children"].as_array_mut()).and_then(|c| c.iter_mut().find(|c| c["type"] == "Fill"));
                if let Some(paint) = first.and_then(J::as_object_mut) {
                    paint.insert("color".into(), hex(&colors[0].s, 1.0));
                    if colors.len() > 1 {
                        let target = self.name(paint, "letter");
                        self.track(&target, "color", &colors, 0, time, &|k| ("colorValue", hex(&k.s, 1.0)));
                    }
                }
            }
            node.insert("children".into(), J::Array(shapes));
            out.push(J::Object(node));
        }
        out
    }

    /// A text's path, the `m`th mask of `layer`, as `p` (a text's `p`) lays its letters on it
    /// (its letters' and lines' widths and tracking left for the caller): none where the mask
    /// has no length or more than 30000 samples, said. (Its first shape where it is keyed, said.)
    fn along(&mut self, layer: &J, p: &J, m: usize) -> Option<Along> {
        let pt = &layer["masksProperties"][m]["pt"];
        let shape = if pt["a"] == 1 {
            self.notes.insert("text on a keyed path (on its first shape)");
            &pt["k"][0]["s"][0]
        } else {
            &pt["k"]
        };
        let still = |l: &mut Self, key: &str| {
            let keys = l.keys(&p[key]);
            if keys.len() > 1 {
                l.notes.insert("a text's path reversed, its letters spread or turned by keys (as at the first)");
            }
            keys.first().and_then(|k| k.s.first()).is_some_and(|v| *v != 0.0)
        };
        let (reversed, spread, turned) = (still(self, "r"), still(self, "a"), still(self, "p"));
        let margin = self.keyed_or(&p["f"], &[0.0]);
        // (Each piece of a path 150 samples where it curves, and walked again at each frame.)
        // ponytail: 30000 samples, 200 curved pieces; a text's path is a few.
        let curved = shape["v"].as_array().map_or(0, Vec::len).saturating_mul(150);
        if curved > 30_000 {
            self.notes.insert("text on a path of more than 30000 samples (200 curves; laid as it would be)");
            return None;
        }
        let (pieces, closed) = samples(shape, reversed);
        let total: f64 = pieces.iter().flatten().map(|q| q.1).sum();
        let samples = pieces.iter().map(Vec::len).sum();
        (total > 0.0 && total.is_finite()).then_some(Along {
            pieces,
            samples,
            closed,
            total,
            margin,
            spread,
            turned,
            widths: Vec::new(),
            lines: Vec::new(),
            tracking: 0.0,
        })
    }

    /// The keys of `prop`, or one held at `rest` where it is none.
    fn keyed_or(&mut self, prop: &J, rest: &[f64]) -> Vec<Kf> {
        if prop.is_null() {
            vec![Kf { t: 0.0, s: rest.to_vec(), hold: true, ease: None }]
        } else {
            self.keys(prop)
        }
    }

    /// A font file for a font a text names: where its `fPath` names one, or by its name or its
    /// family, `.ttf` or `.otf`, beside the Lottie (or in its archive). Each read once.
    fn font_file(&mut self, font: &J) -> Option<std::rc::Rc<[u8]>> {
        let key = font.to_string();
        if let Some(read) = self.font_files.get(&key) {
            return read.clone();
        }
        let file = |path: &str| path.rsplit_once('.').is_some_and(|(_, e)| ["ttf", "otf"].contains(&e.to_ascii_lowercase().as_str()));
        let mut paths: Vec<String> = font["fPath"].as_str().filter(|p| file(p)).map(String::from).into_iter().collect();
        for name in [&font["fName"], &font["fFamily"]].into_iter().filter_map(J::as_str) {
            paths.extend(["ttf", "otf"].map(|ext| format!("{name}.{ext}")));
        }
        let read = paths.iter().find_map(|path| (self.read)(path)).map(std::rc::Rc::from);
        self.font_files.insert(key, read.clone());
        read
    }

    /// The layers of a composition `size` large, in Zuri's order (the last on top).
    fn layers(&mut self, layers: &[J], time: &Time, size: (f64, f64), depth: u32) -> Vec<J> {
        // The mattes first: what they cut asks for their outlines.
        let mut order: Vec<usize> = (0..layers.len()).collect();
        order.sort_by_key(|i| layers[*i]["td"] != 1);
        let mut made: Vec<(Vec<J>, Option<Matte>)> = vec![Default::default(); layers.len()];
        // (Each by its `ind`, which others name it by: the first of one.)
        let inds: std::collections::HashMap<i64, usize> = layers.iter().enumerate().rev().filter_map(|(i, l)| Some((l["ind"].as_i64()?, i))).collect();
        // (Whether they are in a matte is as it is here for each: one left early leaves it set.)
        let outer = self.in_matte;
        for i in order {
            self.in_matte = outer;
            made[i] = self.layer(layers, &inds, i, &made, time, size, depth).unwrap_or_default();
        }
        self.in_matte = outer;
        made.into_iter().rev().flat_map(|layer| layer.0).collect()
    }

    /// What layer `i` draws; and, of a layer that is a matte, what its alpha is the
    /// outline of. None for a layer that is left out. `made`: the layers done so far.
    // ponytail: a parent's Nodes and Tracks are written again for each of its children
    // (a rig of one keyed null and thirty layers has its keys thirty times), because the
    // children keep their own places in the order of the layers. Children that are next
    // to each other in that order could share one. A matte cuts as its outline while it is
    // there, whatever its opacity is where keyed (said; a still one is taken). Its paints,
    // and their Tracks, are written though they are never seen.
    #[allow(clippy::too_many_arguments)]
    fn layer(
        &mut self,
        layers: &[J],
        inds: &std::collections::HashMap<i64, usize>,
        i: usize,
        made: &[(Vec<J>, Option<Matte>)],
        time: &Time,
        size: (f64, f64),
        depth: u32,
    ) -> Option<(Vec<J>, Option<Matte>)> {
        let layer = &layers[i];
        let hint = layer["nm"].as_str().unwrap_or("layer");
        // When it shows, on the artboard's timeline: one that never does is left out.
        let far = 1e12;
        let show = |frame: f64, shown: bool| Kf { t: frame, s: vec![shown as u8 as f64], hold: true, ease: None };
        // (With a budget of its own: when a layer is there does not give out because the
        // keys of the file's properties have, nor the other way about.)
        let ends = vec![show(-far, false), show(layer["ip"].as_f64().unwrap_or(-far / 2.0), true), show(layer["op"].as_f64().unwrap_or(far), false)];
        let shows = retime(ends, time, (&mut self.remapped.1, 1));
        if self.remapped.1 == 0 {
            self.notes.insert("layers that come and go through time remaps more than 50000 times in a file (a layer past that stays as it is)");
        }
        let shown = |k: &Kf| k.s[0] > 0.0;
        let first = shows.iter().rfind(|k| k.t <= 0.0).or(shows.first()).is_some_and(shown);
        let mut turns: Vec<(f64, bool)> =
            [(0.0, first)].into_iter().chain(shows.iter().filter(|k| 0.0 < k.t && k.t < self.end).map(|k| (k.t, shown(k)))).collect();
        turns.dedup_by(|next, before| next.1 == before.1);
        // (A matte is its outline, hidden or not, whenever it is there: see the note above.)
        let (ty, matte, mark) = (layer["ty"].as_i64(), layer["td"] == 1, self.tracks.len());
        if !matte && (layer["hd"] == true || turns == [(0.0, false)]) {
            return None;
        }
        if self.room == 0 {
            self.notes.insert("layers beyond the first 20000 (precompositions in precompositions)");
            return None;
        }
        self.room -= 1;
        if matte && !matches!(ty, Some(0 | 1 | 2 | 4 | 5)) {
            self.notes.insert(MATTES);
            return None;
        }
        let root = self.root;
        let asset = root["assets"].as_array().into_iter().flatten().find(|a| a["id"] == layer["refId"] && a["id"].is_string());
        // (A matte's groups are not what a state machine listens on: its layer is drawn.)
        let outer = self.in_matte;
        self.in_matte = outer || matte;
        let content = match ty {
            Some(4) => self.scope(layer["shapes"].as_array().map_or(&[], Vec::as_slice), &[], Mods::default(), time),
            Some(1) => {
                let (w, h) = (layer["sw"].as_f64().unwrap_or(0.0), layer["sh"].as_f64().unwrap_or(0.0));
                let color = layer["sc"].as_str().and_then(zuri_core::json::parse_color).unwrap_or_else(|| {
                    self.notes.insert("a solid's color that is not written #rrggbb (it is black)");
                    0xff00_0000
                });
                vec![json!({ "type": "Shape", "x": w / 2.0, "y": h / 2.0, "children": [
                    { "type": "Rectangle", "width": w, "height": h }, { "type": "Fill", "color": zuri_core::json::format_color(color) } ] })]
            }
            Some(0) => {
                let Some(inner) = asset.and_then(|a| a["layers"].as_array()).filter(|_| depth < 16) else {
                    self.notes.insert("a precomposition that the file does not have, or one more than 16 deep");
                    return None;
                };
                // (With a time remap the start and the pace are not looked at, and its values
                // are seconds: as lottie-web has it, measured.)
                let pace = if layer["tm"].is_null() {
                    Pace::Line { at: layer["st"].as_f64().unwrap_or(0.0), pace: layer["sr"].as_f64().filter(|sr| *sr > 0.0).unwrap_or(1.0) }
                } else {
                    let keys = self.keys(&layer["tm"]);
                    let eased = |k: &Kf| !k.hold && [(0, 1), (2, 3)].iter().any(|(x, y)| (curve(k, 0)[*x] - curve(k, 0)[*y]).abs() > 0.01);
                    let frame = |k: &Kf| k.s.first().copied().unwrap_or(0.0) * self.fps;
                    let mut knots = Vec::new();
                    for (n, k) in keys.iter().enumerate() {
                        knots.push((k.t, frame(k)));
                        let Some(next) = keys.get(n + 1) else { continue };
                        // (A key that holds: the same frame until the next key.)
                        knots.extend(k.hold.then_some((next.t, frame(k))));
                        // The time goes evenly between knots, so an eased way to the next key is
                        // straight pieces along the curve, each halved until it is within half a
                        // percent of the way of the curve (short where it bends), sixteen at most:
                        // eleven for an ease in and out, as many as twelve even ones were, and
                        // within half a percent of the hardest curve, where those were 4.8 % off.
                        let [x1, y1, x2, y2] = curve(k, 0);
                        let along = |a: f64, b: f64, s: f64| 3.0 * (1.0 - s) * (1.0 - s) * s * a + 3.0 * (1.0 - s) * s * s * b + s * s * s;
                        let mut cuts = Vec::new();
                        if eased(k) {
                            halved(&|s| [along(x1, x2, s), along(y1, y2, s)], 0.0, 1.0, 4, &mut cuts);
                        }
                        for s in cuts {
                            knots.push((k.t + (next.t - k.t) * along(x1, x2, s), frame(k) + (frame(next) - frame(k)) * along(y1, y2, s)));
                        }
                    }
                    Pace::Knots(knots)
                };
                let inside: Vec<Pace> = [pace].into_iter().chain(time.iter().cloned()).collect();
                let (w, h) = (layer["w"].as_f64().unwrap_or(size.0), layer["h"].as_f64().unwrap_or(size.1));
                let inner = self.layers(inner, &inside, (w, h), depth + 1);
                // It shows what is in its own box. (One that fills the composition it is
                // in and stays there is cut by that one's box already.)
                if (w, h) == size && layer["parent"].is_null() && still(self.root, &layer["ks"]) {
                    inner
                } else {
                    let mut frame = json!({ "type": "Shape", "x": w / 2.0, "y": h / 2.0, "children": [{ "type": "Rectangle", "width": w, "height": h }] });
                    let name = self.name(frame.as_object_mut()?, "frame");
                    let children: Vec<J> = [clip(&(name, false), false), frame].into_iter().chain(inner).collect();
                    vec![json!({ "type": "Node", "children": children })]
                }
            }
            Some(2) => {
                let Some((asset, id, file)) = asset.and_then(|a| Some((a, a["id"].as_str()?, a["p"].as_str()?))) else {
                    self.notes.insert("an image that the file does not have");
                    return None;
                };
                let (w, h) = (asset["w"].as_f64().unwrap_or(0.0), asset["h"].as_f64().unwrap_or(0.0));
                if w <= 0.0 || h <= 0.0 {
                    self.notes.insert("an image whose size the file does not say (it is put by its middle, not by its corner)");
                }
                if !self.images.iter().any(|image| image["name"] == id) {
                    // In the file itself; or in a picture file that `read` finds (in its
                    // folder or under it, or in its archive). What the Lottie names is not
                    // to be trusted: a file of another kind is not read (nor, by `read`,
                    // one from anywhere else).
                    let beside = format!("{}{file}", asset["u"].as_str().unwrap_or(""));
                    let picture = beside.rsplit_once('.').is_some_and(|(_, e)| ["png", "jpg", "jpeg", "webp"].contains(&e.to_ascii_lowercase().as_str()));
                    let bytes = match file.split_once(";base64,") {
                        Some((head, data)) if head.starts_with("data:") => Some(data.to_string()),
                        _ => picture.then(|| (self.read)(&beside)).flatten().map(|bytes| zuri_core::json::base64_encode(&bytes)),
                    };
                    let Some(bytes) = bytes else {
                        self.notes.insert("a picture that is neither in the file nor a picture file beside it (its layer is left out)");
                        return None;
                    };
                    self.images.push(json!({ "type": "ImageAsset", "name": id, "width": w, "height": h, "bytes": bytes }));
                }
                vec![json!({ "type": "Image", "asset": id, "width": w, "height": h, "x": w / 2.0, "y": h / 2.0 })]
            }
            Some(5) => self.text(layer, time)?,
            // (A null layer draws nothing: it is there to be a parent.)
            ty => {
                self.notes.extend(match ty {
                    Some(3) => None,
                    _ => Some("layers that are neither shapes, solids, images, nulls nor precompositions"),
                });
                return None;
            }
        };
        self.in_matte = outer;
        if layer["ef"].as_array().is_some_and(|a| !a.is_empty()) {
            self.notes.insert("effects");
        }
        for (key, note) in [("ao", "auto-orient along a motion path"), ("ddd", "3D layers (turned about the z axis alone)")] {
            if layer[key].as_f64().is_some_and(|v| v != 0.0) {
                self.notes.insert(note);
            }
        }
        // A matte is not drawn: it is there as the outline of what it would draw, as one, which
        // has to be Shapes each with a Fill: a Node about them (inside its masks), at no opacity.
        let mut whole = None;
        let content = if matte {
            'matte: {
                // (A precomposition's: its painted Shapes alone, as a Clip of a group takes all the
                // Shapes in it: not its box's, its masks', its mattes'; the keys of what is left out
                // go too. Its layers that come and go cut always; its pictures cut nothing: said.)
                let mut content = content;
                if ty == Some(0) {
                    let keyed: BTreeSet<String> =
                        self.tracks[mark..].iter().filter(|t| t["property"] == "opacity").filter_map(|t| t["target"].as_str().map(String::from)).collect();
                    if format!("{content:?}").contains("\"Clip\"") {
                        self.notes.insert("a precomposition matte's masks, mattes and box (it cuts by what its layers draw, whole)");
                    }
                    outlines_only(&mut content, &keyed);
                    let mut kept = BTreeSet::new();
                    names_in(&content, &mut kept);
                    let tracks = self.tracks.split_off(mark);
                    self.tracks.extend(tracks.into_iter().filter(|t| t["target"].as_str().is_some_and(|n| kept.contains(n))));
                    if format!("{content:?}").contains("\"Image\"") {
                        self.notes.insert("a precomposition matte's pictures (they cut nothing)");
                    }
                }
                let (mut shapes, mut names) = (Vec::new(), Vec::new());
                painted(&content, 1.0, &mut names, &mut shapes);
                // (A picture, or shapes not all filled (a stroke alone): what it draws is what cuts,
                // its alpha or its brightness, a Clip by its drawing: see `drawn`.)
                let fade = slotted(self.root, &layer["ks"]["o"]);
                let own = nums(&fade["k"]).first().map_or(1.0, |o| o.clamp(0.0, 100.0) / 100.0);
                let filled = shapes.iter().all(|(shape, _)| shape["children"].as_array().is_some_and(|c| c.iter().any(|c| c["type"] == "Fill")));
                if format!("{content:?}").contains("\"Image\"") || !shapes.is_empty() && !filled {
                    // (Named, and kept from drawing, with its masks, below.)
                    whole = Some((String::new(), false, None, own, (!frames(fade).is_empty()).then(|| fade.clone()), None, true));
                    break 'matte vec![json!({ "type": "Node", "children": content })];
                }
                // (One that draws nothing, as a text of spaces, is lottie-web's mask of nothing: as
                // one that is never there.)
                if shapes.is_empty() {
                    self.tracks.truncate(mark);
                    return Some((Vec::new(), Some((Vec::new(), None, 0.0, vec![(0.0, false)], None, None, false, String::new()))));
                }
                let fills: Option<Vec<(&J, f64)>> =
                    shapes.iter().map(|&(shape, groups)| Some((shape["children"].as_array()?.iter().find(|c| c["type"] == "Fill")?, groups))).collect();
                let Some(fills) = fills.filter(|fills| !fills.is_empty()) else {
                    self.tracks.truncate(mark);
                    self.notes.insert(MATTES);
                    return None;
                };
                if shapes.iter().any(|(shape, _)| shape["children"].as_array().is_some_and(|c| c.iter().any(|c| c["type"] == "Stroke"))) {
                    self.notes.insert("a matte's stroke (it cuts by its fill alone)");
                }
                // (By the even-odd rule where it is one shape so filled: of several, the rule would
                // be of all their outlines as one, where each is filled by its own in Lottie.)
                let evenodd = fills.iter().map(|(fill, _)| fill["fillRule"] == "evenodd");
                if fills.len() > 1 && evenodd.clone().any(|odd| odd) {
                    self.notes.insert("a matte of several shapes, one filled by the even-odd rule (it cuts by the usual one)");
                }
                let evenodd = fills.len() == 1 && evenodd.into_iter().all(|odd| odd);
                // (How bright it is, where its colors are still and as bright: a Fill is named where its
                // color or opacity is keyed, and a gradient's has no color. Rec. 709's weights on the
                // color as written: SVG's luminanceToAlpha, by which lottie-web draws a matte by brightness.)
                let argb = |fill: &J| fill["color"].as_str().and_then(zuri_core::json::parse_color);
                let channel = |argb: u32, shift: u32| f64::from(argb >> shift & 255) / 255.0;
                let bright = |c: u32| 0.2126 * channel(c, 16) + 0.7152 * channel(c, 8) + 0.0722 * channel(c, 0);
                let luma = |fill: &J| argb(fill).filter(|_| fill.get("name").is_none()).map(bright);
                let lit = fills.iter().map(|(fill, _)| luma(fill)).reduce(|a, b| a.filter(|_| a == b)).flatten();
                // (How opaque: its layer's opacity times its groups' and its Fill's; where any of them
                // is keyed, or a Fill's alpha with its color, it is taken as whole, which is said; and of
                // several shapes, each as if whole where one is not, as where they overlap it adds up.)
                names.extend(fills.iter().filter_map(|(fill, _)| fill["name"].as_str().map(String::from)));
                let alpha = |c: &J| c.as_str().and_then(zuri_core::json::parse_color).map(|c| c >> 24);
                let fades = |track: &J| match (track["property"].as_str(), track["children"].as_array()) {
                    (Some("opacity"), _) => true,
                    (Some("color"), Some(keys)) => keys.iter().any(|k| alpha(&k["colorValue"]) != alpha(&keys[0]["colorValue"])),
                    _ => false,
                };
                let each: Vec<f64> = fills.iter().map(|(fill, groups)| groups * argb(fill).map_or(1.0, |c| channel(c, 24))).collect();
                // (Its layer's opacity keyed, and nothing else of it, is keys of what it cuts: where it
                // can be. Its groups' or its Fill's keyed, it is taken as whole, said.)
                // (In a precomposition, any of its layers' that comes and goes or fades.)
                let fading = |t: &J| fades(t) || t["property"] == "solo";
                let (opacity, keyed) = if self.tracks[mark..].iter().any(|t| (ty == Some(0) || names.iter().any(|n| t["target"] == *n)) && fading(t)) {
                    self.notes.insert(if ty == Some(0) {
                        "a precomposition matte's layers that come and go or fade (they cut always, whole)"
                    } else {
                        "a matte's keyed opacity (it cuts as if whole)"
                    });
                    (1.0, None)
                } else {
                    let rest = if each.len() > 1 && each.iter().any(|o| *o < 0.999) {
                        self.notes.insert("a matte of several shapes not all opaque (it cuts as if they were)");
                        1.0
                    } else {
                        each[0]
                    };
                    (own * rest, (!frames(fade).is_empty()).then(|| fade.clone()))
                };
                // (One Fill whose color alone is keyed, not its alpha nor anything else of its
                // opacity: how bright it is at each of its keys, which goes between them as the color
                // does, a sum of its channels.)
                let lit_keys = match &fills[..] {
                    [(fill, _)] if lit.is_none() && keyed.is_none() && opacity > 0.0 => fill["name"].as_str().and_then(|name| {
                        let mine: Vec<&J> = self.tracks[mark..].iter().filter(|t| t["target"] == name).collect();
                        let [track] = mine[..] else { return None };
                        let keys = track["children"].as_array().filter(|_| track["property"] == "color" && !fades(track))?;
                        keys.iter()
                            .map(|k| {
                                let c = k["colorValue"].as_str().and_then(zuri_core::json::parse_color)?;
                                let mut k = k.as_object()?.clone();
                                k.remove("colorValue");
                                k.insert("value".into(), num(opacity * bright(c)));
                                Some(J::Object(k))
                            })
                            .collect()
                    }),
                    _ => None,
                };
                let mut node = obj("Node");
                whole = Some((self.name(&mut node, "matte"), evenodd, lit, opacity, keyed, lit_keys, false));
                node.insert("children".into(), J::Array(content));
                vec![J::Object(node)]
            }
        } else {
            // Its blend mode is each of its Shapes': Lottie's blends the layer as one, so where it
            // draws more than one thing each blends with those under it as well (said), and a
            // picture has none.
            let mut content = content;
            // (Lottie's `bm` numbers are Zuri's blend modes, in the same order.)
            let blends = match zuri_core::schema::prop(zuri_core::schema::p::BLEND_MODE).map(|of| of.kind) {
                Some(zuri_core::schema::Kind::Enum(names)) => names,
                _ => &[],
            };
            let bm = layer["bm"].as_f64().unwrap_or(0.0);
            match blends.get(bm as usize).filter(|_| bm.fract() == 0.0 && bm > 0.0) {
                Some(mode) => {
                    let other = blend(&mut content, mode);
                    if other || draws(&content) > 1 || format!("{content:?}").contains("\"Image\"") {
                        self.notes.insert(
                                "blend modes of layers that draw more than one thing, a picture, or what blends in a way of its own (each shape blends on its own, as itself; a picture as it is)",
                            );
                    }
                }
                // (Add and Hard Mix, 16 and 17, Zuri has not.)
                None if bm != 0.0 => drop(self.notes.insert("blend modes of layers that Zuri has not (add, hard mix): as normal")),
                None => {}
            }
            content
        };
        let (mut content, mut cuts) = self.masks(layer, time, content);
        // (A matte is not drawn: all of it, its masks too, in one Node at no opacity, which a Clip
        // by what it draws draws, with its masks. One that only that cuts by is only that.)
        let mut drawing = String::new();
        if let (Some(whole), Some(o)) = (whole.as_mut(), content.first_mut().and_then(J::as_object_mut)) {
            o.insert("opacity".into(), json!(0));
            drawing = self.name(o, "matte");
            if whole.6 {
                (whole.0, cuts) = (drawing.clone(), Vec::new());
            }
        }
        let outline = whole.map(|(name, evenodd, lit, opacity, keyed, lit_keys, drawn)| {
            ([(name, evenodd)].into_iter().chain(cuts).collect(), lit, opacity, turns.clone(), keyed, lit_keys, drawn, drawing)
        });
        let mut nodes = self.transform(&layer["ks"], hint, true, time, content);
        // A parent hands on its transform and not its opacity. (Each once: a ring of parents
        // ends; and no more than a document may be deep.)
        let mut parent = layer["parent"].as_i64();
        let mut above_it = Vec::new();
        while let Some(above) = parent.and_then(|ind| inds.get(&ind)) {
            if above_it.len() == DEEPEST || above_it.contains(above) {
                self.notes.insert("parents of layers more than 50 up, or that go round in a ring (those past that move nothing)");
                break;
            }
            above_it.push(*above);
            let above = &layers[*above];
            nodes = self.transform(&above["ks"], above["nm"].as_str().unwrap_or("layer"), false, time, nodes);
            parent = above["parent"].as_i64();
        }
        // It shows where its matte does (`tt` 1), or where it does not (2): the matte is
        // the layer it names, or else the one before it. Outside a matte is all but its
        // outline; one with masks of its own is where several outlines all are, and what
        // is outside that is no one Clip. By the matte's brightness (3), or as much as it is
        // dark (4): a matte of one still color is as bright all over, so its layer shows
        // inside it at that brightness; outside it as much as it is dark, which is a Clip
        // where it is white (outside it, whole) or black (no matte at all), and none between.
        // (A brightness between as the layer's opacity is that of each thing it draws, not of
        // all of it as one: so only where it draws one thing with one paint.)
        let tt = layer["tt"].as_i64().unwrap_or(0);
        if tt != 0 && matte {
            self.notes.insert("mattes of a layer that is a matte itself (it is whole)");
        }
        let by = layer["tp"].as_i64().and_then(|ind| inds.get(&ind).copied()).or(i.checked_sub(1));
        let matted = by.and_then(|by| made[by].1.as_ref());
        // (How strong the matte is inside: its opacity, and its brightness where it goes by that.
        // One that is never there is as one of no strength: lottie-web's mask of nothing.)
        let there = matted.map_or(&[][..], |m| &m.3[..]);
        let strength = matted.and_then(|m| match tt {
            _ if there == [(0.0, false)] => Some(0.0),
            3.. => m.1.map(|lit| lit * m.2),
            _ => Some(m.2),
        });
        let none = strength.is_some_and(|s| s <= 0.001);
        if tt != 0 && !matte && !((tt == 2 || tt == 4) && none) {
            // (Inside it or outside it, and how much of the layer shows there; None: not taken.
            // Outside one is a Clip where it is whole, as there it shows nothing, and none at all
            // where it is nothing, above. A strength between that cannot be the layer's
            // opacity (over several things; or outside a matte, which is no one Clip) cuts as
            // if whole, which is said; by brightness outside, only a white one is taken.)
            let between = strength.is_some_and(|s| s < 0.999);
            let lit = matted.and_then(|m| m.1);
            // (By the brightness of a color that is keyed: keys of its opacity, below, where it draws
            // one thing and the matte does not come and go.)
            let lit_keys = matted.and_then(|m| m.5.as_ref()).filter(|_| tt == 3 && strength.is_none() && draws(&nodes) == 1 && there.len() <= 1);
            let how = match (tt, strength) {
                (3, None) if lit_keys.is_some() => Some((false, 1.0)),
                (1 | 3, Some(s)) if !between || s <= 0.001 || draws(&nodes) == 1 => Some((false, s)),
                (1 | 3, Some(_)) => Some((false, 1.0)),
                (2, Some(_)) => Some((true, 1.0)),
                (4, Some(_)) if lit.is_some_and(|l| l >= 0.999) => Some((true, 1.0)),
                _ => None,
            };
            if how.is_some_and(|(_, shows)| shows >= 0.999) && between && !(tt == 4 && strength.is_some_and(|s| s <= 0.001)) {
                self.notes.insert("a matte's opacity, or its brightness, over a layer that draws more than one thing or outside it (it cuts as if whole)");
            }
            // (One that no Clip by its outline makes, a picture, a stroke alone, a gradient's or a
            // gray's brightness, inverted with masks of its own: a Clip by what it draws, its
            // alpha or its brightness, and its masks' outlines. Its layer's opacity, which the
            // drawing of the matte does not take, is what it cuts'.)
            let outlined = how.zip(matted.map(|m| &m.0)).filter(|((invert, _), cuts)| !invert || cuts.len() == 1);
            let drawn = matted.filter(|m| (m.6 || outlined.is_none()) && !m.0.is_empty());
            if let Some(m) = drawn {
                let (by, invert, one) = (if tt >= 3 { "brightness" } else { "alpha" }, tt % 2 == 0, draws(&nodes) == 1);
                if invert && (m.2 < 0.999 || m.4.is_some()) {
                    self.notes.insert("inverted mattes drawn by their alpha or brightness, of an opacity of their own (taken as whole)");
                }
                nodes.insert(0, json!({ "type": "Clip", "source": m.7, "by": by, "invert": invert }));
                let mut cut = json!({ "type": "Node", "children": nodes });
                // (Its layer's opacity, which drawing it does not take: what it cuts', where that
                // draws one thing (Zuri's opacity is each thing's); keyed, its keys. One that is
                // never there shows nothing of it.)
                if !invert && none {
                    cut["opacity"] = num(0.0);
                } else if let Some(fade) = m.4.as_ref().filter(|_| !invert) {
                    if one && there.len() <= 1 {
                        self.set(cut.as_object_mut()?, hint, "opacity", fade, 0, 1.0, time, 0.01);
                    } else {
                        self.notes.insert("a matte's keyed opacity (it cuts as if whole)");
                    }
                } else if !invert && one && m.2 < 0.999 {
                    cut["opacity"] = num(m.2);
                } else if !invert && m.2 < 0.999 {
                    self.notes.insert("a matte's opacity, or its brightness, over a layer that draws more than one thing or outside it (it cuts as if whole)");
                }
                // (While it is not there its layer shows nothing (inside it), or all of it (outside
                // it: its Clip off), as one cut by its outline.)
                if there.len() > 1 {
                    let shows = if none {
                        0.0
                    } else if one {
                        m.2
                    } else {
                        1.0
                    };
                    let values = there.iter().map(|&(frame, is)| (frame, if invert { json!(is) } else { num(if is { shows } else { 0.0 }) })).collect();
                    let (o, name, property) = if invert { (&mut cut["children"][0], "matte", "clip") } else { (&mut cut, hint, "opacity") };
                    self.held(o.as_object_mut()?, name, property, values);
                }
                nodes = vec![cut];
            } else if let Some(((invert, shows), cuts)) = outlined {
                let one = draws(&nodes) == 1;
                let mut cut = json!({ "type": "Node", "children": cuts.iter().map(|cut| clip(cut, invert)).chain(nodes).collect::<Vec<J>>() });
                if shows < 1.0 {
                    cut["opacity"] = num(shows);
                }
                if let Some(keys) = lit_keys {
                    let o = cut.as_object_mut()?;
                    o.insert("opacity".into(), keys[0]["value"].clone());
                    let target = self.name(o, "matted");
                    self.tracks.push(json!({ "type": "Track", "target": target, "property": "opacity", "children": keys.clone() }));
                }
                // (The matte's layer's opacity keyed: what it cuts keyed by it, where it shows
                // inside it, draws one thing (as the layer's opacity is each thing's), and is
                // not keyed by when the matte is there.)
                if let Some(fade) = matted.and_then(|m| m.4.as_ref()) {
                    if !invert && one && there.len() <= 1 {
                        self.set(cut.as_object_mut()?, hint, "opacity", fade, 0, 1.0, time, 0.01 * shows);
                    } else {
                        self.notes.insert("a matte's keyed opacity (it cuts as if whole)");
                    }
                }
                // While the matte is not there its layer shows nothing (inside it), or all
                // of it (outside it: its one Clip off).
                if there.len() > 1 {
                    let values = there.iter().map(|&(frame, is)| (frame, if invert { json!(is) } else { num(if is { shows } else { 0.0 }) })).collect();
                    let (o, name, property) = if invert { (&mut cut["children"][0], "matte", "clip") } else { (&mut cut, hint, "opacity") };
                    self.held(o.as_object_mut()?, name, property, values);
                }
                nodes = vec![cut];
            } else {
                self.notes.insert(MATTES);
            }
        }
        // A layer a state machine listens on, by its name (the first drawn of the name, not a
        // matte), is a Node of that name, as a Listener finds its target by it.
        let listened = layer["nm"].as_str().filter(|nm| !matte && !self.in_matte && self.wanted.contains(*nm));
        let claimed = listened.filter(|nm| self.found.insert(nm.to_string()));
        if listened.is_some() && claimed.is_none() {
            self.notes.insert("layers of one name that a state machine listens on (the first is listened on)");
        }
        // One that comes in late or goes early is there for that long only: one listened on by
        // `solo` (between nothing and it), as the pointer goes by what is drawn and not by its
        // opacity; any other by its opacity.
        match (claimed, turns.len() > 1) {
            (Some(name), true) => {
                let mut o = obj("Node");
                o.insert("name".into(), json!(name));
                self.held(&mut o, hint, "solo", turns.into_iter().map(|(frame, shown)| (frame, json!(if shown { 2 } else { 1 }))).collect());
                o.insert("children".into(), json!([{ "type": "Node" }, { "type": "Node", "children": nodes }]));
                nodes = vec![J::Object(o)];
            }
            (Some(name), false) => nodes = vec![json!({ "type": "Node", "name": name, "children": nodes })],
            (None, true) => {
                let mut span = obj("Node");
                self.held(&mut span, hint, "opacity", turns.into_iter().map(|(frame, shown)| (frame, json!(shown as u8))).collect());
                span.insert("children".into(), J::Array(nodes));
                nodes = vec![J::Object(span)];
            }
            (None, false) => {}
        }
        Some((nodes, outline))
    }
}

/// The slot each Property of a view model `slots` is of, by the Property's name.
pub type Owners = std::collections::HashMap<String, String>;

/// A Lottie animation as a Zuri document, and what of it was not imported.
/// `read`: the bytes of a picture file it names, by the path it names it by.
/// `wanted`: the names of layers (or groups) a state machine of its archive listens on, each a
/// Node of its name.
/// Also, the slot each Property of the view model `slots` is of, by the Property's name.
pub fn lottie(data: &[u8], name: &str, read: &dyn Fn(&str) -> Option<Vec<u8>>, wanted: &BTreeSet<String>) -> Result<(J, Vec<String>, Owners)> {
    // (Some tools begin a file with a byte order mark, which is no JSON.)
    let root: J = serde_json::from_slice(data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data)).map_err(|e| Error(format!("this is not JSON: {e}")))?;
    let (Some(layers), Some(w), Some(h)) = (root["layers"].as_array(), root["w"].as_f64(), root["h"].as_f64()) else {
        return Err(Error("this JSON is not a Lottie animation: it has no `layers`, `w` and `h`".into()));
    };
    let start = root["ip"].as_f64().unwrap_or(0.0);
    let end = (root["op"].as_f64().unwrap_or(start) - start).max(1.0);
    let fps = root["fr"].as_f64().filter(|fps| *fps > 0.0).unwrap_or(60.0);
    let mut l = Lottie {
        root: &root,
        read,
        end,
        fps,
        room: 20_000,
        repainted: 1 << 18,
        again: (20_000, 16 << 20),
        deep: 0,
        remapped: (100_000, 50_000),
        tracks: Vec::new(),
        wanted,
        found: BTreeSet::new(),
        slots: Default::default(),
        slot_from: Default::default(),
        sampled: 1_000_000,
        outlined: 5_000_000,
        in_matte: false,
        font_files: Default::default(),
        images: Vec::new(),
        notes: BTreeSet::new(),
        named: 0,
    };
    let mut children = l.layers(layers, &[Pace::Line { at: -start, pace: 1.0 }], (w, h), 0);
    if !l.slots.is_empty() {
        children.insert(0, json!({ "type": "ViewModel", "name": "slots", "children": l.slots.values().collect::<Vec<_>>() }));
    }
    if !l.tracks.is_empty() {
        children.push(json!({ "type": "Animation", "name": name, "fps": fps, "duration": num(end), "loop": "loop", "children": l.tracks }));
    }
    l.images.push(json!({ "type": "Artboard", "name": name, "width": w, "height": h, "children": children }));
    Ok((json!({ "zuri": 1, "children": l.images }), l.notes.into_iter().map(String::from).collect(), l.slot_from))
}
