//! Text layout: glyph outlines from embedded TTF/OTF fonts, laid out as one text, with
//! one outline per stretch of it in one style.
//!
// ponytail: one glyph per character with horizontal advances, pair kerning and greedy
// word wrap. No ligatures, bidi or complex-script shaping. Upgrade path: shape runs with
// harfrust/rustybuzz and feed the positioned glyphs through the same outline builder.

use crate::geom::{pt, El, Mat, Path, P};
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::opentype_layout::Lookup;
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

/// The font's kerning: a function from two glyphs to how far the second moves when it
/// follows the first (negative: closer), in the font's units. Read from the pair
/// adjustments of the `kern` feature (GPOS) or, in a font without those, its `kern` table.
// ponytail: the `kern` feature of one script's default language (Latin, else the font's
// default script, else its first), and its values at the default weight (a variable
// font's kerning does not follow `weight`). In a legacy `kern` table, "minimum" and
// "override" subtables are read as plain kerning (ttf-parser does not tell them apart).
// Kerning by context and by anchors (marks, cursive scripts) is shaping: see above.
pub fn kerning<'a>(face: &Face<'a>) -> impl Fn(GlyphId, GlyphId) -> i32 + 'a {
    // A font cannot make a pair cost more than this many lookups (or `kern` subtables),
    // of four times as many subtables each: its tables may point at each other in circles.
    const MOST: usize = 64;
    let (kern, mut lookups) = (face.tables().kern, Vec::new());
    if let Some(gpos) = face.tables().gpos {
        let script = [b"latn", b"DFLT"].iter().find_map(|tag| gpos.scripts.find(Tag::from_bytes(tag))).or_else(|| gpos.scripts.get(0));
        let features = script.and_then(|script| script.default_language).into_iter().flat_map(|language| language.feature_indices);
        let kerns = features.filter_map(|i| gpos.features.get(i)).filter(|feature| feature.tag == Tag::from_bytes(b"kern"));
        let mut indices: Vec<u16> = kerns.flat_map(|feature| feature.lookup_indices).take(4 * MOST).collect();
        indices.sort_unstable();
        indices.dedup();
        lookups = indices.into_iter().take(MOST).filter_map(|i| gpos.lookups.get(i)).collect();
    }
    move |left, right| {
        if lookups.is_empty() {
            let plain = kern.into_iter().flat_map(|kern| kern.subtables).take(MOST).filter(|sub| sub.horizontal && !sub.variable && !sub.has_cross_stream);
            return plain.filter_map(|sub| sub.glyphs_kerning(left, right)).map(i32::from).sum();
        }
        // Every lookup has its say; within one, the first subtable that has the pair. A
        // subtable of classes has every pair whose left glyph it covers (as HarfBuzz
        // reads it: PairPosFormat2.hh, read 2026-11-15).
        let found = |sub: PositioningSubtable| match sub {
            PositioningSubtable::Pair(PairAdjustment::Format1 { coverage, sets }) => Some(sets.get(coverage.get(left)?)?.get(right)?.0.x_advance),
            PositioningSubtable::Pair(PairAdjustment::Format2 { coverage, classes, matrix }) => {
                coverage.get(left)?;
                Some(matrix.get((classes.0.get(left), classes.1.get(right)))?.0.x_advance)
            }
            _ => None,
        };
        // By number, so that a subtable that cannot be read does not hide the ones after it.
        let within =
            |lookup: &Lookup| (0..lookup.subtables.len().min(4 * MOST as u16)).filter_map(|i| lookup.subtables.get::<PositioningSubtable>(i)).find_map(found);
        lookups.iter().filter_map(within).map(i32::from).sum()
    }
}

struct Builder<'a> {
    out: &'a mut Path,
    /// From the glyph's units (y up) to where it stands in the text.
    to: Mat,
    cur: P,
}

impl Builder<'_> {
    fn map(&self, x: f32, y: f32) -> P {
        self.to.apply(pt(x, y))
    }
}

impl OutlineBuilder for Builder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.cur = self.map(x, y);
        self.out.push(El::M(self.cur));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.cur = self.map(x, y);
        self.out.push(El::L(self.cur));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (q, end) = (self.map(x1, y1), self.map(x, y));
        let third = |a: P, b: P| pt(a.x + (b.x - a.x) * 2.0 / 3.0, a.y + (b.y - a.y) * 2.0 / 3.0);
        self.out.push(El::C(third(self.cur, q), third(end, q), end));
        self.cur = end;
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.cur = self.map(x, y);
        self.out.push(El::C(self.map(x1, y1), self.map(x2, y2), self.cur));
    }
    fn close(&mut self) {
        self.out.push(El::Z);
    }
}

/// A stretch of text in one font, size and weight, with `spacing` more after each letter.
#[derive(Clone, Copy)]
pub struct Span<'a> {
    pub font: &'a [u8],
    pub text: &'a str,
    pub size: f32,
    pub weight: f32,
    /// Its font's other axes, each a four-letter tag and a number (`opsz 14 slnt -10`):
    /// its Text's, without a `wght` (a Run has its own weight), and then its own.
    pub axes: [&'a str; 2],
    pub spacing: f32,
}

/// The box a text is set in, and how. `width` > 0 is the box that `align` (0 left, 1
/// center, 2 right, 3 justified: each line that a paragraph goes on after, unless an
/// ellipsis ends it, as wide as the box by its spaces) works within, and where lines
/// wrap unless `nowrap`; with `width` 0
/// lines align on x = 0. `height` > 0 is the box that `vertical` (0 top, 1 middle, 2
/// bottom) works within, and that `overflow` keeps the text to: 0 not at all; 1 by
/// leaving out the lines that do not fit; 2 is the host's (it clips to the box); 3 as
/// 1, with an ellipsis where the text is cut short (a line too wide for the box too);
/// 4 by setting the text smaller, as much as it takes. A line is as tall as the largest
/// size on it (times `line_height`), and `paragraph` is put after each line that a
/// newline ends.
#[derive(Clone, Copy)]
pub struct Frame {
    pub width: f32,
    pub height: f32,
    pub align: u32,
    pub vertical: u32,
    pub line_height: f32,
    pub paragraph: f32,
    pub overflow: u32,
    pub nowrap: bool,
}

/// A change to some of a text's units (see `Modifier` in the schema): the ones in its range.
#[derive(Clone)]
pub struct Modifier {
    /// The span it keeps to; None for all of the text.
    pub span: Option<usize>,
    /// What it counts: 0 characters, 1 those that are not spaces, 2 words, 3 lines.
    pub units: u32,
    /// Its own range and its Ranges, in order: how much of the change a unit gets.
    pub ranges: Vec<Range>,
    /// The change at its whole: moved by x and y, turned (degrees), sized across and down.
    pub by: [f32; 5],
    /// The point of a unit's box it turns and is sized about, 0..1 across and down.
    pub origin: [f32; 2],
    pub opacity: f32,
}

/// A range of a Modifier's units (its own, or a Range of it).
#[derive(Clone, Copy)]
pub struct Range {
    /// `range` counts units; otherwise it is in parts of the text, 0..1.
    pub by_index: bool,
    /// Where the range starts and ends, and how far it is moved along.
    pub range: [f32; 3],
    /// Where in the range (0..1 of it) the change is whole from, and up to.
    pub falloff: [f32; 2],
    /// The curve it comes and goes along, as a CSS cubic-bezier; None for a straight line.
    pub ease: Option<[f32; 4]>,
    pub strength: f32,
    pub invert: bool,
    /// How it comes into what the ranges before it hold (`mode`: 0 add .. 5 difference), and
    /// whether that is kept within 0 and 1 after.
    pub mode: u32,
    pub clamp: bool,
}

impl Range {
    /// How much of the change unit `u` of `count` gets: 0 outside the range.
    fn cover(&self, u: usize, count: usize) -> f32 {
        let per = if self.by_index { 1.0 } else { count as f32 };
        let [start, end, shift] = self.range.map(|v| v * per);
        // A unit is where its middle is, and one with its middle at the end of the range is
        // out of it: a range that ends where another starts shares no unit with it. (A
        // range with no length holds nothing: `at` is no number. Nor does one that ends
        // before it starts: `at` is past 1 or before 0.)
        let at = if end < start { -1.0 } else { (u as f32 + 0.5 - start - shift) / (end - start) };
        let [from, to] = self.falloff;
        // It comes in up to `from` and goes from `to` on: the lesser of the two where they cross.
        let coming = if from > 0.0 { at / from } else { 1.0 };
        let going = if to < 1.0 { (1.0 - at) / (1.0 - to) } else { 1.0 };
        let c = if (0.0..1.0).contains(&at) { coming.min(going).min(1.0) } else { 0.0 };
        let c = self.ease.map_or(c, |curve| crate::instance::cubic_ease(curve, c));
        self.strength * if self.invert { 1.0 - c } else { c }
    }
}

impl Modifier {
    /// How much of the change unit `u` of `count` gets: its ranges, each into what those before
    /// it hold (from nothing), as Rive's `TextModifierRange::computeCoverage`.
    fn cover(&self, u: usize, count: usize) -> f32 {
        self.ranges.iter().fold(0.0, |held, r| {
            let c = r.cover(u, count);
            let held = match r.mode {
                1 => held - c,
                2 => held * c,
                3 => held.min(c),
                4 => held.max(c),
                5 => (held - c).abs(),
                _ => held + c,
            };
            if r.clamp {
                held.clamp(0.0, 1.0)
            } else {
                held
            }
        })
    }
}

/// What `layout` returns: each span's outline; the box of the lines; and, where letters
/// are faded one by one, the same outlines again in stretches of one opacity (span,
/// opacity, outline).
pub type Laid = (Vec<Path>, [f32; 4], Vec<(usize, f32, Path)>);

/// Lay the spans out one after another, as one text with the top-left of its `frame` at
/// the origin, and return each span's outline.
///
/// With `along`, the text is set on a line that is not straight: `along(d)` is the point
/// `d` along it and the direction it runs in there, in degrees (None past its ends). A
/// glyph stands on the line from where it starts to where it ends (so it turns smoothly
/// as it moves), and is left out if either is past an end. Lines after the first run
/// beside the line, at the same places along it.
///
/// Also returned: the box of the lines, `[x0, y0, x1, y1]`, from where they start to
/// where they end and from the top of the first to the bottom of the last, or of the
/// frame where that has a height (what a Layout gives the text room for, whatever its
/// letters are).
///
/// `modifiers` change the letters where they stand, in order: the lines and their box
/// are those of the text without them.
pub fn layout(spans: &[Span], frame: Frame, modifiers: &[Modifier], along: Option<&dyn Fn(f32) -> Option<(P, f32)>>) -> Laid {
    // Set smaller until it fits: the largest of ten halvings of the way that does.
    if frame.overflow == 4 && frame.height > 0.0 {
        let at = |by: f32, frame: Frame| {
            let small: Vec<Span> = spans.iter().map(|span| Span { size: span.size * by, spacing: span.spacing * by, ..*span }).collect();
            set(&small, Frame { overflow: 0, paragraph: frame.paragraph * by, ..frame }, modifiers, along)
        };
        // (With no height to keep to and set from the left, its box is how wide and how tall its lines are.)
        let fits = |by: f32| {
            let [_, _, wide, tall] = at(by, Frame { height: 0.0, align: 0, ..frame }).1;
            tall <= frame.height + SLACK && (frame.width <= 0.0 || wide <= frame.width + SLACK)
        };
        let by = if fits(1.0) {
            1.0
        } else {
            (0..10).fold((0.0, 1.0), |(lo, hi), _| if fits((lo + hi) * 0.5) { ((lo + hi) * 0.5, hi) } else { (lo, (lo + hi) * 0.5) }).0
        };
        return at(by, frame);
    }
    set(spans, frame, modifiers, along)
}

/// What a box is taken to hold though the sum of its lines came out a hair over it (a
/// height written as 57.6 is not what three lines of 19.2 add up to).
const SLACK: f32 = 1e-3;

/// A character in a span: (span, character, glyph, advance, what comes before it on a
/// line: its kerning against the glyph before it, and that one's letter spacing).
type Glyph = (usize, char, Option<GlyphId>, f32, f32);

/// `layout` at the sizes given.
fn set(spans: &[Span], frame: Frame, modifiers: &[Modifier], along: Option<&dyn Fn(f32) -> Option<(P, f32)>>) -> Laid {
    let Frame { width, height, align, line_height, .. } = frame;
    let mut out = vec![Path::new(); spans.len()];
    // Per span: its font at its weight, the scale from font units to its size, its kerning.
    let faces: Vec<Option<_>> = spans
        .iter()
        .map(|span| {
            let mut face = Face::parse(span.font, 0).ok()?;
            // Variable fonts interpolate their outlines to the requested weight; static fonts ignore this.
            face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), span.weight);
            for (n, axes) in span.axes.into_iter().enumerate() {
                let mut said = axes.split_whitespace();
                while let (Some(tag), Some(value)) = (said.next(), said.next()) {
                    if let (Ok(tag), Ok(value), false) = (<[u8; 4]>::try_from(tag.as_bytes()), value.parse::<f32>(), n == 0 && tag == "wght") {
                        face.set_variation(ttf_parser::Tag::from_bytes(&tag), value);
                    }
                }
            }
            let scale = span.size / face.units_per_em() as f32;
            let kern = kerning(&face);
            Some((face, scale, kern))
        })
        .collect();
    // Kerned against the glyph before it when that is in the same font at the same size
    // (also across spans).
    let glyph_of = |i: usize, ch: char, before: Option<&Glyph>| {
        let glyph = faces[i].as_ref().and_then(|(face, _, _)| face.glyph_index(ch));
        let advance = faces[i].as_ref().map_or(0.0, |(face, scale, _)| glyph.and_then(|g| face.glyph_hor_advance(g)).unwrap_or(0) as f32 * scale);
        let mut tuck = before.map_or(0.0, |before| spans[before.0].spacing);
        if let (Some(&(before, _, Some(left), ..)), Some(right), Some((_, scale, kern))) = (before, glyph, &faces[i]) {
            // (In a font that varies, not across a change of weight or axes: it is another font there.)
            let (a, b) = (&spans[before], &spans[i]);
            if std::ptr::eq(a.font, b.font)
                && a.size == b.size
                && (!faces[i].as_ref().is_some_and(|(face, ..)| face.is_variable()) || (a.weight == b.weight && a.axes == b.axes))
            {
                tuck += kern(left, right) as f32 * scale;
            }
        }
        (i, ch, glyph, advance, tuck)
    };
    // Every character of the text.
    let mut glyphs: Vec<Glyph> = Vec::new();
    for (i, span) in spans.iter().enumerate() {
        for ch in span.text.chars() {
            let glyph = glyph_of(i, ch, glyphs.last());
            glyphs.push(glyph);
        }
    }
    let typed = glyphs.len();
    // The first glyph of a line is not kerned: what it followed is on the line above.
    let measure = |glyphs: &[Glyph], line: &[usize]| line.iter().enumerate().map(|(at, g)| glyphs[*g].3 + if at > 0 { glyphs[*g].4 } else { 0.0 }).sum::<f32>();

    // Lines, as the glyphs on them, and whether a newline ended them. A new line starts
    // at a newline, and (when wrapping) before a word that does not fit; the space
    // before that word is dropped.
    let wraps = width > 0.0 && !frame.nowrap;
    let (mut lines, mut word, mut gap): (Vec<(Vec<usize>, bool)>, _, _) = (vec![(Vec::new(), false)], Vec::new(), None);
    for i in 0..=glyphs.len() {
        let ch = glyphs.get(i).map(|g| g.1);
        if !matches!(ch, None | Some('\n')) && (!wraps || ch != Some(' ')) {
            word.push(i);
            continue;
        }
        // A word ended (without wrapping, a paragraph is one word): it goes on this line if
        // it fits, with the space before it.
        let space = gap.map_or(0.0, |g: usize| glyphs[g].3 + glyphs[g].4);
        let wide = measure(&glyphs, &word) + word.first().map_or(0.0, |g| glyphs[*g].4);
        if lines.last().is_some_and(|(line, _)| !line.is_empty() && measure(&glyphs, line) + space + wide > width) {
            lines.push((Vec::new(), false));
        }
        let line = &mut lines.last_mut().unwrap().0;
        if !line.is_empty() {
            line.extend(gap);
        }
        line.append(&mut word);
        gap = (ch == Some(' ')).then_some(i);
        if ch == Some('\n') {
            lines.last_mut().unwrap().1 = true;
            lines.push((Vec::new(), false));
        }
    }

    // Where each line's top and bottom are. An empty line is as tall as the text before it. `rows`
    // is the sizes of the lines above, added up exactly (f64), so that line n of a text
    // in one size sits at n * size * line_height to the last bit, as it always has.
    let (mut rows, mut tall, mut more) = (0.0f64, 0, 0.0f32);
    let mut rows_at: Vec<(f32, f32)> = Vec::new();
    for (line, ended) in &lines {
        tall = line.iter().map(|g| glyphs[*g].0).max_by(|a, b| spans[*a].size.total_cmp(&spans[*b].size)).unwrap_or(tall);
        let top = rows as f32 * line_height + more;
        rows += spans.get(tall).map_or(0.0, |span| span.size as f64);
        rows_at.push((top, rows as f32 * line_height + more));
        more += if *ended { frame.paragraph } else { 0.0 };
    }
    // What does not fit the frame is left out (the first line always stays). With an
    // ellipsis, the last line that is left ends in one where lines were left out, and
    // so does any line too wide for the frame, cut short until it fits with it.
    let mut kept = lines.len();
    if height > 0.0 && matches!(frame.overflow, 1 | 3) {
        kept = (0..lines.len()).take_while(|n| *n == 0 || rows_at[*n].1 <= height + SLACK).count();
    }
    let cut = kept < lines.len();
    lines.truncate(kept);
    for (n, (line, _)) in lines.iter_mut().enumerate().filter(|_| frame.overflow == 3) {
        if !(cut && n + 1 == kept || width > 0.0 && measure(&glyphs, line) > width + SLACK) {
            continue;
        }
        let first = line.first().map_or(0, |g| glyphs[*g].0);
        // (Dots left in `glyphs` from a try that did not fit are on no line.)
        for on in (0..=line.len()).rev() {
            line.truncate(on);
            // In the font of what it follows: its ellipsis, or three full stops where it has none.
            let i = line.last().map_or(first, |g| glyphs[*g].0);
            let dots = if faces[i].as_ref().is_some_and(|(face, _, _)| face.glyph_index('\u{2026}').is_some()) { "\u{2026}" } else { "..." };
            for ch in dots.chars() {
                let dot = glyph_of(i, ch, line.last().map(|g| &glyphs[*g]));
                glyphs.push(dot);
                line.push(glyphs.len() - 1);
            }
            // (With nothing left before them, the dots stay whatever they take.)
            if on == 0 || width <= 0.0 || measure(&glyphs, line) <= width + SLACK {
                break;
            }
        }
    }
    let lines_tall = rows_at[kept - 1].1;
    let top = if height > 0.0 { (height - lines_tall) * frame.vertical.min(2) as f32 * 0.5 } else { 0.0 };

    // Where each glyph starts on its line (glyph, x, line), and how far up each line's
    // baseline is from its top.
    let (mut reach, mut placed, mut ascents) = ((f32::MAX, f32::MIN), Vec::new(), Vec::new());
    for (n, (line, ended)) in lines.iter().enumerate() {
        ascents.push(
            line.iter().map(|g| glyphs[*g].0).filter_map(|i| faces[i].as_ref()).map(|(face, scale, _)| face.ascender() as f32 * scale).fold(0.0, f32::max),
        );
        let mut wide = measure(&glyphs, line);
        let free = width.max(0.0) - wide;
        let mut x = match align {
            1 => free * 0.5,
            2 => free,
            _ => 0.0,
        };
        // (Justified, as Rive's: the room left shared among its spaces before its last letter
        // (one after it moves no letter), and none after that letter's own spacing, which
        // Rive's line keeps.)
        let stretch = align == 3 && wraps && !ended && (n + 1 < lines.len() || cut) && !line.iter().any(|g| *g >= typed);
        let last = line.iter().rposition(|g| glyphs[*g].1 != ' ').filter(|_| stretch).unwrap_or(0);
        let spaces = line[..last].iter().filter(|g| glyphs[**g].1 == ' ').count();
        let room = if spaces > 0 { width - measure(&glyphs, &line[..=last]) - spans[glyphs[line[last]].0].spacing } else { 0.0 };
        let gap = room.max(0.0) / spaces.max(1) as f32;
        // (Stretched, it reaches as far as its last letter: not its spaces after it.)
        if gap > 0.0 {
            wide = measure(&glyphs, &line[..=last]) + gap * spaces as f32;
        }
        reach = (reach.0.min(x), reach.1.max(x + wide));
        for (at, &g) in line.iter().enumerate() {
            if at > 0 {
                x += glyphs[g].4;
            }
            placed.push((g, x, n));
            x += glyphs[g].3 + if glyphs[g].1 == ' ' { gap } else { 0.0 };
        }
    }
    // Per Modifier: the unit each glyph is in (None for one it does not count), and from
    // where to where along its line each of its units reaches.
    let ranged: Vec<_> = modifiers
        .iter()
        .map(|m| {
            // Counted through the text as it is written, not as it is broken: the space a
            // line ends at and a newline are characters too, and end a word.
            let (mut of, mut count, mut open) = (vec![None; glyphs.len()], 0, false);
            for (g, &(span, ch, ..)) in glyphs.iter().enumerate().take(typed) {
                let counted = m.span.is_none_or(|only| only == span) && (matches!(m.units, 0 | 3) || !ch.is_whitespace());
                if counted {
                    // A word goes on while its letters do; anything else is a unit by itself.
                    count += usize::from(!(open && m.units == 2));
                    of[g] = Some(count - 1);
                }
                open = counted;
            }
            // The dots of an ellipsis are not of the text: they go with what they follow.
            // And a line is the Text's line, in a Run too.
            let mut before = None;
            for &(g, _, n) in &placed {
                before = if g < typed { of[g] } else { before };
                of[g] = before.map(|unit| if m.units == 3 { n } else { unit });
            }
            if m.units == 3 {
                count = lines.len();
            }
            let mut reach = vec![(f32::MAX, f32::MIN); count];
            for &(g, x, _) in &placed {
                if let Some(u) = of[g] {
                    reach[u] = (reach[u].0.min(x), reach[u].1.max(x + glyphs[g].3));
                }
            }
            (of, reach)
        })
        .collect();

    let mut tints: Vec<(usize, f32, Path)> = Vec::new();
    for &(g, x, n) in &placed {
        let (i, _, glyph, advance, _) = glyphs[g];
        let (Some(glyph), Some((face, scale, _))) = (glyph, &faces[i]) else { continue };
        // On a line that is not straight the baseline of the first line is the line itself.
        let (down, tall) = (rows_at[n].0 + top, rows_at[n].1 - rows_at[n].0);
        let base = if along.is_some() { down } else { ascents[n] + down };
        // What the Modifiers do to it, each about its unit's own box, and how far they fade it.
        let (mut change, mut alpha) = (Mat::IDENTITY, 1.0f32);
        for (m, (of, reach)) in modifiers.iter().zip(&ranged) {
            let Some(u) = of[g] else { continue };
            let c = m.cover(u, reach.len());
            let about = pt(reach[u].0 + (reach[u].1 - reach[u].0) * m.origin[0], base - ascents[n] + tall * m.origin[1]);
            let [x, y, turn, across, up] = m.by;
            let there = Mat::trs(about.x + x * c, about.y + y * c, turn * c, 1.0 + (across - 1.0) * c, 1.0 + (up - 1.0) * c);
            change = there.mul(&Mat { tx: -about.x, ty: -about.y, ..Mat::IDENTITY }).mul(&change);
            // (What is no number fades to nothing.)
            let left = 1.0 + (m.opacity - 1.0) * c;
            alpha *= if left > 0.0 { left.min(1.0) } else { 0.0 };
        }
        let flat = change.mul(&Mat::trs(x, base, 0.0, *scale, -*scale));
        let to = match along.map(|along| (along(x), along(x + advance))) {
            None => flat,
            // It stands on the line from where it starts to where it ends.
            Some((Some((a, facing)), Some((b, _)))) => {
                let degrees = if a == b { facing } else { (b.y - a.y).atan2(b.x - a.x).to_degrees() };
                // (From where the glyph starts, first: unchanged it is at 0 there, to the last bit.)
                Mat::trs(a.x, a.y, degrees, 1.0, 1.0).mul(&Mat { tx: -x, ..Mat::IDENTITY }.mul(&flat))
            }
            Some(_) => continue,
        };
        let before = out[i].len();
        face.outline_glyph(glyph, &mut Builder { out: &mut out[i], to, cur: P::default() });
        match tints.last_mut() {
            _ if modifiers.is_empty() => {}
            Some((span, same, stretch)) if *span == i && *same == alpha => stretch.extend_from_slice(&out[i][before..]),
            _ => tints.push((i, alpha, out[i][before..].to_vec())),
        }
    }
    if tints.iter().all(|(_, alpha, _)| *alpha == 1.0) {
        tints.clear();
    }
    // (What is cut off at the box takes no room beyond it.)
    if frame.overflow == 2 && width > 0.0 {
        reach = (reach.0.max(0.0), reach.1.min(width));
    }
    (out, [reach.0, 0.0, reach.1, if height > 0.0 { height } else { lines_tall }], tints)
}
