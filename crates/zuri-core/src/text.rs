//! Text layout: glyph outlines from embedded TTF/OTF fonts, laid out as one text, with
//! one outline per stretch of it in one style.
//!
// ponytail: one glyph per character with horizontal advances, pair kerning, standard
// ligatures and greedy word wrap. No bidi or complex-script shaping. Upgrade path: shape
// runs with harfrust/rustybuzz and feed the positioned glyphs through the same outline builder.

use crate::geom::{pt, El, Mat, Path, P};
use ttf_parser::gpos::{PairAdjustment, PositioningSubtable};
use ttf_parser::gsub::{LigatureSubstitution, SubstitutionSubtable};
use ttf_parser::opentype_layout::{LayoutTable, Lookup};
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
    let kern = face.tables().kern;
    let lookups = face.tables().gpos.map_or(Vec::new(), |gpos| features(gpos, &[b"kern"]));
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

/// The font's standard ligatures (`liga`, `clig` and `rlig` of GSUB, which HarfBuzz, and so
/// Rive, sets by default): the ligature subtables of each of their lookups, in lookup order.
// ponytail: ligatures alone (no contextual alternates `calt`, nor other substitutions), of one
// script's default language as `kerning` has it; a variable font's at its default. Upgrade:
// `calt` and the text's own language when a file needs them, or shaping (see above).
pub fn ligatures<'a>(face: &Face<'a>) -> Vec<Vec<LigatureSubstitution<'a>>> {
    let Some(gsub) = face.tables().gsub else { return Vec::new() };
    let of = |lookup: Lookup<'a>| {
        (0..lookup.subtables.len().min(4 * MOST as u16))
            .filter_map(|i| match lookup.subtables.get::<SubstitutionSubtable>(i) {
                Some(SubstitutionSubtable::Ligature(ligature)) => Some(ligature),
                _ => None,
            })
            .collect()
    };
    features(gsub, &[b"liga", b"clig", b"rlig"]).into_iter().map(of).collect()
}

/// The most a text draws, in elements of its outlines (120 MB of them): some 100,000 letters. What
/// comes after is not drawn. A letter of a hostile font may be 100,000 elements by itself.
const ELEMENTS: usize = 1 << 22;

/// A font cannot make a pair, or a letter, cost more than this many lookups (or `kern`
/// subtables), of four times as many subtables each: its tables may point at each other in circles.
const MOST: usize = 64;

/// The lookups of the features `tags` of a GPOS or GSUB table, in lookup order: of one script's
/// default language (Latin, else the font's default script, else its first).
fn features<'a>(table: LayoutTable<'a>, tags: &[&[u8; 4]]) -> Vec<Lookup<'a>> {
    let script = [b"latn", b"DFLT"].iter().find_map(|tag| table.scripts.find(Tag::from_bytes(tag))).or_else(|| table.scripts.get(0));
    let features = script.and_then(|script| script.default_language).into_iter().flat_map(|language| language.feature_indices);
    let wanted = features.filter_map(|i| table.features.get(i)).filter(|feature| tags.iter().any(|tag| feature.tag == Tag::from_bytes(tag)));
    let mut indices: Vec<u16> = wanted.flat_map(|feature| feature.lookup_indices).take(4 * MOST).collect();
    indices.sort_unstable();
    indices.dedup();
    indices.into_iter().take(MOST).filter_map(|i| table.lookups.get(i)).collect()
}

/// The standard ligatures of the glyphs in `span` (one span's), each lookup over them in turn:
/// the first character's glyph becomes the ligature, with its advance; those it joins keep
/// their place in the text (to count, to break at) with no glyph and no width, and `heads` says
/// which ligature each is of (each else is its own).
// ponytail: what follows a ligature keeps its kerning against the last letter it joined;
// kern it against the ligature's glyph if a font shows that it matters. And a lookup's flags are
// not read: a mark between its letters keeps them apart (HarfBuzz passes it where the lookup
// ignores marks); read `lookup.flags` and GDEF's classes if accented ligatures come up.
#[cfg(not(feature = "shaping"))]
#[allow(clippy::too_many_arguments)]
fn join(
    glyphs: &mut [Glyph],
    heads: &mut [usize],
    span: std::ops::Range<usize>,
    lookups: &[Vec<LigatureSubstitution>],
    face: &Face,
    scale: f32,
    drawn: &mut dyn FnMut(GlyphId) -> bool,
) {
    for lookup in lookups {
        for g in span.clone() {
            let (Some(first), true) = (glyphs[g].2, heads[g] == g) else { continue };
            // (Most glyphs begin no ligature: nothing to gather for them.)
            if lookup.iter().all(|sub| sub.coverage.get(first).is_none()) {
                continue;
            }
            // (What follows it: what a ligature joined is passed; a new line, or what the font
            // has no glyph for (a joiner that is not, a letter of another script), never.)
            let mut next = Vec::new();
            for n in g + 1..span.end {
                if glyphs[n].1 == '\n' || (heads[n] == n && glyphs[n].2.is_none()) || next.len() == 64 {
                    break;
                }
                if heads[n] == n {
                    next.push(n);
                }
            }
            let found = lookup.iter().find_map(|sub| {
                let set = sub.ligature_sets.get(sub.coverage.get(first)?)?;
                // (Not one a subset font left out: it would draw nothing.)
                set.into_iter().find(|lig| {
                    lig.components.len() as usize <= next.len()
                        && lig.components.into_iter().zip(&next).all(|(c, n)| glyphs[*n].2 == Some(c))
                        && drawn(lig.glyph)
                })
            });
            let Some(lig) = found else { continue };
            glyphs[g].2 = Some(lig.glyph);
            glyphs[g].3 = face.glyph_hor_advance(lig.glyph).unwrap_or(0) as f32 * scale;
            let joined = &next[..lig.components.len() as usize];
            for n in span.clone() {
                // (A ligature joined into another: its parts are the new one's.)
                if joined.contains(&heads[n]) {
                    heads[n] = g;
                }
            }
            for n in joined {
                (glyphs[*n].2, glyphs[*n].3, glyphs[*n].4) = (None, 0.0, 0.0);
            }
        }
    }
}

/// The characters of one span (`glyphs[span]`) shaped as HarfBuzz shapes them (rustybuzz, script
/// and direction guessed), each glyph on the character of its cluster: a character's first glyph
/// is its own (`nudge`: where it is from the character's place), the rest in `extra` (each with
/// where it is); a character with none (one a ligature joined) is a part of the one before it
/// that has one (`heads`). A new line, and a character the font has not, draw nothing.
// ponytail: a variable font's coordinates are those its Face has (rustybuzz reads its features
// at the default); clusters by character, which a Modifier counts as it does unshaped.
#[cfg(feature = "shaping")]
#[allow(clippy::too_many_arguments)]
fn shape(
    face: &Face,
    shaper: &rustybuzz::Face,
    scale: f32,
    glyphs: &mut [Glyph],
    span: std::ops::Range<usize>,
    rtl: bool,
    heads: &mut [usize],
    nudge: &mut [(f32, f32)],
    extra: &mut Extra,
) {
    let text: String = glyphs[span.clone()].iter().map(|g| g.1).collect();
    // (A cluster is where its character begins in the text, in bytes.)
    let mut at = vec![0; text.len() + 1];
    for (n, (byte, _)) in text.char_indices().enumerate() {
        at[byte] = n;
    }
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(&text);
    buffer.set_cluster_level(rustybuzz::BufferClusterLevel::MonotoneCharacters);
    buffer.guess_segment_properties();
    buffer.set_direction(if rtl { rustybuzz::Direction::RightToLeft } else { rustybuzz::Direction::LeftToRight });
    let shaped = rustybuzz::shape(shaper, &[], buffer);
    for g in span.clone() {
        (glyphs[g].2, glyphs[g].3) = (None, 0.0);
    }
    // Each character's pen, its advance as the font has it (a glyph the shaper gave none, a
    // mark, none), and whether a glyph of the shaper's is of it at all.
    let (mut pen, mut plain, mut had) = (vec![0.0f32; span.len()], vec![0.0f32; span.len()], vec![false; span.len()]);
    for (info, place) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        let n = at[info.cluster as usize];
        let g = span.start + n;
        had[n] = true;
        if info.glyph_id == 0 || glyphs[g].1 == '\n' {
            continue;
        }
        let wide = |face: &Face| i32::from(face.glyph_hor_advance(GlyphId(info.glyph_id as u16)).unwrap_or(0));
        // (As wide as the font is here, which the shaper may have at its default.)
        let across = place.x_advance + if place.x_advance != 0 { wide(face) - wide(shaper) } else { 0 };
        let (id, dx, dy) = (GlyphId(info.glyph_id as u16), pen[n] + place.x_offset as f32 * scale, place.y_offset as f32 * scale);
        match glyphs[g].2 {
            None => (glyphs[g].2, nudge[g]) = (Some(id), (dx, dy)),
            Some(_) => extra.push((g, id, dx, dy)),
        }
        pen[n] += across as f32 * scale;
        glyphs[g].3 += across as f32 * scale;
        if place.x_advance != 0 {
            plain[n] += wide(face) as f32 * scale;
        }
    }
    // (A mark the shaper gave no room takes no letter spacing before it: it stands where its anchor
    // puts it.)
    for glyph in &mut glyphs[span.clone()] {
        if glyph.2.is_some() && glyph.3 == 0.0 {
            glyph.4 = 0.0;
        }
    }
    let tucks: Vec<f32> = glyphs[span.clone()].iter().map(|g| g.4).collect();
    for g in span.clone() {
        let n = g - span.start;
        // What the shaper moved a character's advance by (its kerning) goes on the character after
        // it, where Zuri keeps what comes before one: a line that ends there ends where its last
        // letter does, not with its kerning against what wrapping dropped. (Right to left, the
        // shaper's glyphs are in the order they are seen: a character's advance reaches to the one
        // before it, so it is its own.)
        // ponytail: so a right-to-left line's first character loses its own (a line's first takes
        // none), and the line is that much wider on its right than the shaper's; carry it to the
        // line's end if a right-aligned Arabic line shows the half pixel.
        if rtl {
            glyphs[g].4 += glyphs[g].3 - plain[n];
        } else if g + 1 < span.end {
            glyphs[g + 1].4 += glyphs[g].3 - plain[n];
        }
        glyphs[g].3 = plain[n];
        // (One the shaper merged into the cluster before it, a ligature's part, is of that one;
        // and takes no room before it, as `join`'s: the letter spacing is the ligature's once,
        // and the kerning it was given goes on.)
        if !had[n] && glyphs[g].1 != '\n' {
            heads[g] = (span.start..g).rev().find(|before| glyphs[*before].2.is_some()).unwrap_or(g);
            if g + 1 < span.end {
                glyphs[g + 1].4 += glyphs[g].4 - tucks[n];
            }
            glyphs[g].4 = 0.0;
        }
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

/// The outline of `glyph`, placed by `to` (from the font's units, y up).
pub fn outline(face: &Face, glyph: GlyphId, to: Mat) -> Path {
    let mut out = Path::new();
    if ends(face, glyph) {
        face.outline_glyph(glyph, &mut Builder { out: &mut out, to, cur: P::default() });
    }
    out
}

/// The table `tag` of a font as its `Face` has it: of several, the last (`RawFace::table` finds one
/// of them, or none where they are not in order).
pub(crate) fn table<'a>(face: &Face<'a>, tag: &[u8; 4]) -> Option<&'a [u8]> {
    let raw = face.raw_face();
    let record = raw.table_records.into_iter().filter(|record| record.tag == Tag::from_bytes(tag)).last()?;
    raw.data.get(record.offset as usize..(record.offset as usize).checked_add(record.length as usize)?)
}

/// Whether ttf-parser is done with `glyph` soon, to ask before it goes through one: not where it
/// is made of too many others, or of a program that goes on and on.
fn ends(face: &Face, glyph: GlyphId) -> bool {
    few_parts(face, glyph).unwrap_or_else(|| crate::cff::ends(face, glyph))
}

/// `font` to shape with: its colors (COLR), which Zuri does not draw, as those of version 0. Of a
/// later one the shaper goes through the glyphs they are made of, `ends` or not, to place a mark.
pub fn colorless(font: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let mut font = std::borrow::Cow::Borrowed(font);
    let tables =
        ttf_parser::RawFace::parse(&font, 0).map(|face| face.table_records.into_iter().filter(|t| t.tag == ttf_parser::Tag::from_bytes(b"COLR")).collect());
    for table in tables.unwrap_or_else(|_| Vec::new()) {
        let at = table.offset as usize;
        if font.get(at..at.saturating_add(2)).is_some_and(|version| version != [0, 0]) {
            font.to_mut()[at..at + 2].fill(0);
        }
    }
    font
}

/// Whether a TrueType glyph is made of no more than 1000 others, counted through those they are
/// made of: ttf-parser follows them 32 deep, however many that comes to, and in a small font
/// each may name the next one twice. `None` in a font that has no such glyphs.
fn few_parts(face: &Face, glyph: GlyphId) -> Option<bool> {
    let tables = face.tables();
    let glyf = table(face, b"glyf")?;
    let loca = ttf_parser::loca::Table::parse(tables.maxp.number_of_glyphs, tables.head.index_to_location_format, table(face, b"loca")?)?;
    let (mut parts, mut todo) = (0, vec![(glyph, 0)]);
    while let Some((glyph, deep)) = todo.pop() {
        let Some(data) = loca.glyph_range(glyph).and_then(|range| glyf.get(range)) else { continue };
        let word = |at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        // (One made of others says -1 for its number of contours; each part says whether
        // another comes after it, and how long it is.)
        if deep == 32 || word(0).is_none_or(|contours| contours < 0x8000) {
            continue;
        }
        let mut at = 10;
        while let (Some(flags), Some(part)) = (word(at), word(at + 2)) {
            parts += 1;
            if parts > 1000 {
                return Some(false);
            }
            todo.push((GlyphId(part), deep + 1));
            if flags & 0x20 == 0 {
                break;
            }
            let scale = [(8, 2), (0x40, 4), (0x80, 8)].iter().find(|(bit, _)| flags & bit != 0).map_or(0, |(_, size)| *size);
            at += if flags & 1 != 0 { 8 } else { 6 } + scale;
        }
    }
    Some(true)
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

/// A range of a Modifier's text (its own, or a Range of it).
#[derive(Clone, Copy)]
pub struct Range {
    /// What it counts (as a Modifier's `units`): a Range's own, or its Modifier's.
    pub units: u32,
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
    /// How much of the change a glyph gets: its ranges, each into what those before it hold
    /// (from nothing), as Rive's `TextModifierRange::computeCoverage`. `at`: the glyph's unit of
    /// those a range counts, and how many there are (none: it is in none, as a space of letters).
    fn cover(&self, at: impl Fn(u32) -> (Option<usize>, usize)) -> f32 {
        self.ranges.iter().fold(0.0, |held, r| {
            let (u, count) = at(r.units);
            let c = u.map_or(0.0, |u| r.cover(u, count));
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
            set(&small, Frame { overflow: 0, paragraph: frame.paragraph * by, ..frame }, modifiers, along, None)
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
    set(spans, frame, modifiers, along, None)
}

/// Where a caret stands in a text that `places` sets: before each character, and after the last
/// (`stops`: across, and the line it is on); and where each line's top and bottom are.
#[derive(Debug, Default)]
pub struct Places {
    pub stops: Vec<(f32, usize)>,
    pub lines: Vec<(f32, f32)>,
    /// Where each line's last character ends.
    pub ends: Vec<f32>,
}

impl Places {
    /// The place in the text nearest a point: on the line it is on (or the nearest), the stop
    /// nearest across; on a line with none (a wrap's empty last), the nearest line's that has.
    pub fn at(&self, x: f32, y: f32) -> usize {
        let away = |(top, bottom): (f32, f32)| (top - y).max(y - bottom).max(0.0);
        let line = self.lines.iter().map(|&line| away(line)).enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).map_or(0, |(n, _)| n);
        let far = |(stop_x, on): (f32, usize)| (on.abs_diff(line), (stop_x - x).abs());
        // (Of two at one place, a dropped space's and the end, the later.)
        self.stops.iter().enumerate().rev().min_by(|a, b| far(*a.1).0.cmp(&far(*b.1).0).then(far(*a.1).1.total_cmp(&far(*b.1).1))).map_or(0, |(at, _)| at)
    }
}

/// `layout`'s `Places` for a caret: the spans set as `layout` sets them (no Modifiers, not along
/// a path, not made smaller to fit).
// ponytail: a stop is where its character's glyph starts, so right to left it is on the
// character's other side; take its end there when a right-to-left TextInput comes.
pub fn places(spans: &[Span], frame: Frame) -> Places {
    let mut places = Places::default();
    set(spans, frame, &[], None, Some(&mut places));
    places
}

/// What a box is taken to hold though the sum of its lines came out a hair over it (a
/// height written as 57.6 is not what three lines of 19.2 add up to).
const SLACK: f32 = 1e-3;

/// A character in a span: (span, character, glyph, advance, what comes before it on a
/// line: its kerning against the glyph before it, and that one's letter spacing).
type Glyph = (usize, char, Option<GlyphId>, f32, f32);

/// The glyphs a shaped character has past its first (a mark, a part): the character, the glyph,
/// and where it is from the character's place.
type Extra = Vec<(usize, GlyphId, f32, f32)>;

/// `layout` at the sizes given.
fn set(spans: &[Span], frame: Frame, modifiers: &[Modifier], along: Option<&dyn Fn(f32) -> Option<(P, f32)>>, places: Option<&mut Places>) -> Laid {
    let Frame { width, height, align, line_height, .. } = frame;
    let mut out = vec![Path::new(); spans.len()];
    // Per span: its font at its weight, the scale from font units to its size, its kerning.
    // (To shape with, each font once, however many spans are in it.)
    let mut fonts: Vec<(&[u8], std::borrow::Cow<[u8]>)> = Vec::new();
    for span in spans.iter().filter(|_| cfg!(feature = "shaping")) {
        if !fonts.iter().any(|font| std::ptr::eq(font.0, span.font)) {
            fonts.push((span.font, colorless(span.font)));
        }
    }
    let faces: Vec<Option<_>> = spans
        .iter()
        .map(|span| {
            let font = fonts.iter().find(|font| std::ptr::eq(font.0, span.font)).map_or(span.font, |font| &*font.1);
            let mut face = Face::parse(font, 0).ok()?;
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
            // (Shaped, the font's kerning is the shaper's.)
            #[cfg(not(feature = "shaping"))]
            let kern = kerning(&face);
            #[cfg(feature = "shaping")]
            let kern = |_: GlyphId, _: GlyphId| 0;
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
    // (`ends`, asked once for each glyph of a span's font, however often the text has it.)
    let mut known = std::collections::HashMap::new();
    let mut soon = |i: usize, face: &Face, glyph: GlyphId| *known.entry((i, glyph)).or_insert_with(|| ends(face, glyph));
    // Every character of the text.
    let mut glyphs: Vec<Glyph> = Vec::new();
    for (i, span) in spans.iter().enumerate() {
        for ch in span.text.chars() {
            let glyph = glyph_of(i, ch, glyphs.last());
            glyphs.push(glyph);
        }
    }
    // Standard ligatures, a span at a time (its glyphs are one stretch): `heads`, for each
    // glyph, the ligature it is of.
    // Shaped (with `shaping`), each span by the shaper: `nudge`, where a character's glyph is from
    // its place, and `extra`, the glyphs past a character's first (each with where it is).
    let mut heads: Vec<usize> = (0..glyphs.len()).collect();
    // Shaped, each character's level and its paragraph's (Unicode's bidirectional algorithm, a
    // paragraph's direction its first letter's): odd, right to left. Unshaped, all left to right.
    // And the ways the shaper takes the text: a stretch at a time of one direction and one script
    // (a space, a digit, a mark of the letters before it, or else after).
    #[cfg(feature = "shaping")]
    let (levels, ways) = {
        use unicode_script::{Script, UnicodeScript};
        let text: String = glyphs.iter().map(|g| g.1).collect();
        let bidi = unicode_bidi::BidiInfo::new(&text, None);
        let base = |byte: usize| bidi.paragraphs.iter().find(|p| p.range.contains(&byte)).map_or(0, |p| p.level.number());
        let levels: Vec<(u8, u8)> = text.char_indices().map(|(byte, _)| (bidi.levels[byte].number(), base(byte))).collect();
        let neutral = |s: &Script| matches!(s, Script::Common | Script::Inherited | Script::Unknown);
        let mut scripts: Vec<Script> = glyphs.iter().map(|g| g.1.script()).collect();
        let mut was = scripts.iter().copied().find(|s| !neutral(s)).unwrap_or(Script::Common);
        for script in &mut scripts {
            if neutral(script) {
                *script = was;
            } else {
                was = *script;
            }
        }
        let ways: Vec<(u8, Script)> = levels.iter().zip(scripts).map(|(l, s)| (l.0 % 2, s)).collect();
        (levels, ways)
    };
    #[cfg(not(feature = "shaping"))]
    let levels: Vec<(u8, u8)> = Vec::new();
    #[allow(unused_mut)]
    let (mut nudge, mut extra): (Vec<(f32, f32)>, Extra) = (vec![(0.0, 0.0); glyphs.len()], Vec::new());
    // (Shaped, spans in one font at one size, weight and axes are one: kerned and joined across
    // them, as Zuri kerns across Runs.)
    #[cfg(feature = "shaping")]
    // (Its weight and axes too in a font that varies: it is another font there.)
    let alike = |a: usize, b: usize| {
        let varies = faces[a].as_ref().is_some_and(|(face, ..)| face.is_variable());
        let (a, b) = (&spans[a], &spans[b]);
        std::ptr::eq(a.font, b.font) && a.size == b.size && (!varies || (a.weight == b.weight && a.axes == b.axes))
    };
    let mut i = 0;
    while i < spans.len() {
        #[allow(unused_mut)]
        let mut last = i;
        #[cfg(feature = "shaping")]
        while last + 1 < spans.len() && alike(i, last + 1) {
            last += 1;
        }
        let start = glyphs.iter().position(|g| (i..=last).contains(&g.0)).unwrap_or(glyphs.len());
        let end = start + glyphs[start..].iter().take_while(|g| (i..=last).contains(&g.0)).count();
        if let Some((face, scale, _)) = &faces[i] {
            #[cfg(feature = "shaping")]
            {
                // (Of a font that varies and does not say how its widths do (HVAR), the shaper goes
                // through the glyphs, `ends` or not: it has that one at its default, and `shape`
                // puts the widths right.)
                let says = face.tables().hvar.is_some() || face.tables().vvar.is_some();
                let plain = Face::parse(face.raw_face().data, 0).ok().filter(|_| !says);
                let shaper = rustybuzz::Face::from_face(plain.unwrap_or_else(|| face.clone()));
                let mut from = start;
                for run in ways[start..end].chunk_by(|a, b| a == b) {
                    shape(face, &shaper, *scale, &mut glyphs, from..from + run.len(), run[0].0 == 1, &mut heads, &mut nudge, &mut extra);
                    from += run.len();
                }
            }
            // (In the order of their characters, for the drawing to find each one's: stable,
            // a character's own in the shaper's order.)
            #[cfg(feature = "shaping")]
            extra.sort_by_key(|e| e.0);
            #[cfg(not(feature = "shaping"))]
            join(&mut glyphs, &mut heads, start..end, &ligatures(face), face, *scale, &mut |glyph| {
                soon(i, face, glyph) && face.glyph_bounding_box(glyph).is_some()
            });
        }
        i = last + 1;
    }
    let typed = glyphs.len();
    // (What each ligature joined, for the Modifiers: Rive's gives a glyph the mean of its
    // characters' coverage.)
    let mut parts = vec![Vec::new(); typed];
    for (n, head) in heads.iter().enumerate().filter(|(n, head)| n != *head) {
        parts[*head].push(n);
    }
    // The first glyph of a line is not kerned: what it followed is on the line above.
    let measure = |glyphs: &[Glyph], line: &[usize]| line.iter().enumerate().map(|(at, g)| glyphs[*g].3 + if at > 0 { glyphs[*g].4 } else { 0.0 }).sum::<f32>();

    // Lines, as the glyphs on them, and whether a newline ended them. A new line starts
    // at a newline, and (when wrapping) before a word that does not fit; the space
    // before that word is dropped.
    let wraps = width > 0.0 && !frame.nowrap;
    let (mut lines, mut word, mut gap): (Vec<(Vec<usize>, bool)>, _, _) = (vec![(Vec::new(), false)], Vec::new(), None);
    // (How wide the last line is so far, as `measure` adds it.)
    let mut full = 0.0f32;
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
        if lines.last().is_some_and(|(line, _)| !line.is_empty() && full + space + wide > width) {
            lines.push((Vec::new(), false));
            full = 0.0;
        }
        let line = &mut lines.last_mut().unwrap().0;
        let from = line.len();
        if !line.is_empty() {
            line.extend(gap);
        }
        line.append(&mut word);
        for at in from..line.len() {
            full += glyphs[line[at]].3 + if at > 0 { glyphs[line[at]].4 } else { 0.0 };
        }
        gap = (ch == Some(' ')).then_some(i);
        if ch == Some('\n') {
            lines.last_mut().unwrap().1 = true;
            lines.push((Vec::new(), false));
            full = 0.0;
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
        // How wide the line is up to each of its glyphs, as `measure` adds it.
        let mut wide = vec![0.0f32];
        for (at, g) in line.iter().enumerate() {
            wide.push(wide[at] + glyphs[*g].3 + if at > 0 { glyphs[*g].4 } else { 0.0 });
        }
        // (Dots left in `glyphs` from a try that did not fit are on no line.)
        for on in (0..=line.len()).rev() {
            // (Not between a ligature and what it joined: the dots kerned against the ligature
            // may fit where after its parts they do not, and what it joined would be nowhere. Nor
            // between a letter and a mark of it, which takes no room: the letter would lose it.)
            let part = |n: &usize| heads.get(*n).is_some_and(|head| head != n && line[..on].contains(head));
            let mark = |n: &usize| *n < typed && glyphs[*n].2.is_some() && glyphs[*n].3 == 0.0 && on > 0;
            if line.get(on).is_some_and(|n| part(n) || mark(n)) {
                continue;
            }
            line.truncate(on);
            // In the font of what it follows: its ellipsis, or three full stops where it has none.
            let i = line.last().map_or(first, |g| glyphs[*g].0);
            let dots = if faces[i].as_ref().is_some_and(|(face, _, _)| face.glyph_index('\u{2026}').is_some()) { "\u{2026}" } else { "..." };
            let mut wide = wide[on];
            for ch in dots.chars() {
                let dot = glyph_of(i, ch, line.last().map(|g| &glyphs[*g]));
                wide += dot.3 + dot.4;
                glyphs.push(dot);
                line.push(glyphs.len() - 1);
            }
            // (With nothing left before them, the dots stay whatever they take.)
            if on == 0 || width <= 0.0 || wide <= width + SLACK {
                break;
            }
        }
    }
    let lines_tall = rows_at[kept - 1].1;
    let top = if height > 0.0 { (height - lines_tall) * frame.vertical.min(2) as f32 * 0.5 } else { 0.0 };

    // Where each glyph starts on its line (glyph, x, line), and how far up each line's
    // baseline is from its top.
    let (mut reach, mut placed, mut ascents, mut starts) = ((f32::MAX, f32::MIN), Vec::new(), Vec::new(), Vec::new());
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
        starts.push(x);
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
        let takes = |g: usize| glyphs[g].3 + if glyphs[g].1 == ' ' { gap } else { 0.0 };
        for (at, &g) in line.iter().enumerate() {
            if at > 0 {
                x += glyphs[g].4;
            }
            placed.push((g, x, n));
            x += takes(g);
        }
        // Right to left: each stretch of the line at a level or above, from its highest down to 1,
        // turned about itself (Unicode's rule L2): where its letters stand mirrored, not the
        // letters, each about where it stood before any was. (The dots of an ellipsis are at
        // their paragraph's level: at its end, whichever way it goes.)
        // ponytail: not rule L1 (spaces that end a line at the paragraph's level); add it when a
        // right-to-left line in a left-to-right paragraph shows its end spaces on the wrong side.
        let first = placed.len() - line.len();
        let row = &mut placed[first..];
        let level: Vec<u8> = line
            .iter()
            .scan(0, |base, &g| {
                let (level, its) = levels.get(g).copied().unwrap_or((*base, *base));
                *base = its;
                Some(level)
            })
            .collect();
        let laid: Vec<f32> = row.iter().map(|e| e.1).collect();
        for k in (1..=level.iter().copied().max().unwrap_or(0)).rev() {
            let mut from = 0;
            for run in level.chunk_by(|a, b| (*a >= k) == (*b >= k)) {
                let to = from + run.len();
                if run[0] >= k {
                    let ends = laid[from] + laid[to - 1] + takes(row[to - 1].0);
                    for (g, x, _) in &mut row[from..to] {
                        *x = ends - *x - takes(*g);
                    }
                }
                from = to;
            }
        }
    }
    // For a caret: a character on a line stops where it starts; one that is not (a line break,
    // a space a wrap dropped) where the one before it ended, and after a line break the next
    // line starts.
    if let Some(out) = places {
        let (mut on, mut end, mut at) = (0, starts.first().copied().unwrap_or(0.0), vec![None; typed]);
        out.ends = starts.clone();
        for &(g, x, n) in placed.iter().filter(|p| p.0 < typed) {
            at[g] = Some((x, n));
            out.ends[n] = out.ends[n].max(x + glyphs[g].3);
        }
        for (g, glyph) in glyphs.iter().enumerate().take(typed) {
            match at[g] {
                Some((x, n)) => {
                    out.stops.push((x, n));
                    (on, end) = (n, x + glyph.3);
                }
                // (A line break ends the first line marked ended from here: past a wrap's empty
                // line, that one.)
                None => match (0..lines.len()).skip(on).find(|n| lines[*n].1).filter(|_| glyph.1 == '\n') {
                    Some(ended) => {
                        out.stops.push(if ended == on { (end, on) } else { (starts[ended], ended) });
                        on = (ended + 1).min(lines.len() - 1);
                        end = starts[on];
                    }
                    None => out.stops.push((end, on)),
                },
            }
        }
        out.stops.push((end, on));
        out.lines = rows_at.iter().take(lines.len()).map(|(a, b)| (a + top, b + top)).collect();
    }
    // Each glyph's unit of those `units` counts (in span `only`, or all; None for one it does not
    // count), and from where to where along its line each unit reaches.
    let units = |units: u32, only: Option<usize>| {
        // Counted through the text as it is written, not as it is broken: the space a
        // line ends at and a newline are characters too, and end a word.
        let (mut of, mut count, mut open) = (vec![None; glyphs.len()], 0, false);
        for (g, &(span, ch, ..)) in glyphs.iter().enumerate().take(typed) {
            let counted = only.is_none_or(|only| only == span) && (matches!(units, 0 | 3) || !ch.is_whitespace());
            if counted {
                // A word goes on while its letters do; anything else is a unit by itself.
                count += usize::from(!(open && units == 2));
                of[g] = Some(count - 1);
            }
            open = counted;
        }
        // The dots of an ellipsis are not of the text: they go with what they follow.
        // And a line is the Text's line, in a Run too.
        let mut before = None;
        for &(g, _, n) in &placed {
            before = if g < typed { of[g] } else { before };
            of[g] = before.map(|unit| if units == 3 { n } else { unit });
        }
        if units == 3 {
            count = lines.len();
        }
        let mut reach = vec![(f32::MAX, f32::MIN); count];
        for &(g, x, _) in &placed {
            if let Some(u) = of[g] {
                reach[u] = (reach[u].0.min(x), reach[u].1.max(x + glyphs[g].3));
            }
        }
        (of, reach)
    };
    // (For each Modifier: its own units' first, and those of its Ranges that count others.)
    let ranged: Vec<_> = modifiers
        .iter()
        .map(|m| {
            let mut maps: Vec<(u32, _)> = Vec::new();
            for kind in std::iter::once(m.units).chain(m.ranges.iter().map(|r| r.units)) {
                if maps.iter().all(|map| map.0 != kind) {
                    maps.push((kind, units(kind, m.span)));
                }
            }
            maps
        })
        .collect();

    // (What is left of `ELEMENTS`.)
    let mut room = ELEMENTS;
    let mut tints: Vec<(usize, f32, Path)> = Vec::new();
    for &(g, x, n) in &placed {
        let (i, _, glyph, advance, _) = glyphs[g];
        let (Some(glyph), Some((face, scale, _))) = (glyph, &faces[i]) else { continue };
        // On a line that is not straight the baseline of the first line is the line itself.
        let (down, tall) = (rows_at[n].0 + top, rows_at[n].1 - rows_at[n].0);
        let base = if along.is_some() { down } else { ascents[n] + down };
        // What the Modifiers do to it, each about its unit's own box, and how far they fade it.
        let (mut change, mut alpha) = (Mat::IDENTITY, 1.0f32);
        for (m, maps) in modifiers.iter().zip(&ranged) {
            let (of, reach) = &maps[0].1;
            let Some(u) = of[g] else { continue };
            // (A ligature's: the mean of what its letters get.)
            let members: Vec<usize> = std::iter::once(g).chain(parts.get(g).into_iter().flatten().copied()).collect();
            let at = |k: usize| move |units: u32| maps.iter().find(|map| map.0 == units).map_or((None, 0), |(_, (of, reach))| (of[k], reach.len()));
            let c = members.iter().map(|k| m.cover(at(*k))).sum::<f32>() / members.len() as f32;
            let about = pt(reach[u].0 + (reach[u].1 - reach[u].0) * m.origin[0], base - ascents[n] + tall * m.origin[1]);
            let [x, y, turn, across, up] = m.by;
            let there = Mat::trs(about.x + x * c, about.y + y * c, turn * c, 1.0 + (across - 1.0) * c, 1.0 + (up - 1.0) * c);
            change = there.mul(&Mat { tx: -about.x, ty: -about.y, ..Mat::IDENTITY }).mul(&change);
            // (What is no number fades to nothing.)
            let left = 1.0 + (m.opacity - 1.0) * c;
            alpha *= if left > 0.0 { left.min(1.0) } else { 0.0 };
        }
        // Its glyph, where the shaper put it, and those it has past that (marks, parts).
        let before = out[i].len();
        // (The dots of an ellipsis came after the shaping: unmoved.)
        let (dx, dy) = nudge.get(g).copied().unwrap_or_default();
        let own = std::iter::once((glyph, dx, dy));
        let more = &extra[extra.partition_point(|e| e.0 < g)..extra.partition_point(|e| e.0 <= g)];
        // (Off a path, the character is left whole: its marks with it.)
        if along.is_some_and(|along| along(x).is_none() || along(x + advance).is_none()) {
            continue;
        }
        for (glyph, dx, dy) in own.chain(more.iter().map(|e| (e.1, e.2, e.3))) {
            let x = x + dx;
            let flat = change.mul(&Mat::trs(x, base - dy, 0.0, *scale, -*scale));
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
            if room > 0 && soon(i, face, glyph) {
                let had = out[i].len();
                face.outline_glyph(glyph, &mut Builder { out: &mut out[i], to, cur: P::default() });
                room = room.saturating_sub(out[i].len() - had);
            }
        }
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

#[cfg(test)]
mod tests {
    #[test]
    fn places_stand_a_caret_before_each_character_and_after_the_last() {
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
        let set = |text: &str, width: f32| {
            let span = super::Span { font: &font, text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 };
            let frame = super::Frame { width, height: 0.0, align: 0, vertical: 0, line_height: 1.0, paragraph: 0.0, overflow: 0, nowrap: false };
            super::places(&[span], frame)
        };
        let wide = |text: &str| set(text, 0.0).stops.last().unwrap().0;
        // Two lines: a line break stops where its line ends, the next line starts again at 0.
        let p = set("ab\ncd", 0.0);
        let at = &p.stops;
        assert_eq!(at.len(), 6);
        assert_eq!((at[0], at[1].1, at[2], at[3], at[5].1), ((0.0, 0), 0, (wide("ab"), 0), (0.0, 1), 1));
        assert_eq!((at[5].0, p.lines.len()), (wide("cd"), 2));
        assert!(p.lines[1].0 >= p.lines[0].1 - 1e-3);
        // A press finds the nearest: the second line's start, the first line's end.
        assert_eq!((p.at(-5.0, p.lines[1].0 + 2.0), p.at(500.0, p.lines[0].0 + 2.0)), (3, 2));
        // Wrapped, the space the wrap dropped stops where its line ends; an empty last line after a break.
        let p = set("aa bb", wide("aa b") - 1.0);
        assert_eq!((p.stops[2], p.stops[3]), ((wide("aa"), 0), (0.0, 1)));
        let p = set("a\n", 0.0);
        assert_eq!((p.stops[2], p.lines.len()), ((0.0, 1), 2));
        // A break after a wrap's dropped space ends the wrap's empty line; a press on an empty
        // last line (a wrapped space's) finds the end before it.
        let p = set("aa \nb", wide("aa") + 1.0);
        assert_eq!((p.stops[3].1, p.stops[4].1, p.lines.len()), (1, 2, 3));
        let p = set("aa ", wide("aa") + 1.0);
        assert_eq!((p.lines.len(), p.at(500.0, p.lines[1].0 + 2.0)), (2, 3));
    }

    #[test]
    #[cfg(feature = "shaping")]
    fn shaping_composes_marks_and_joins_letters() {
        // Shaped as HarfBuzz shapes them: e and a combining acute are the é the font has (its
        // outline exactly, and its box).
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
        let laid = |text: &str| {
            let span = super::Span { font: &font, text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 };
            let frame = super::Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 0.0, paragraph: 0.0, overflow: 0, nowrap: true };
            super::layout(&[span], frame, &[], None)
        };
        let outline = |text: &str| laid(text).0.concat();
        assert_eq!(outline("e\u{301}"), outline("\u{e9}"));
        assert_eq!(laid("e\u{301}").1, laid("\u{e9}").1);
        // A run after an empty one of the same font is shaped too: as it is alone.
        let runs = |texts: [&str; 2], spacing: f32| {
            let span = |text| super::Span { font: &font, text, size: 20.0, weight: 400.0, axes: ["", ""], spacing };
            let frame = super::Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 0.0, paragraph: 0.0, overflow: 0, nowrap: true };
            super::layout(&texts.map(span), frame, &[], None)
        };
        assert_eq!(runs(["", "AV"], 0.0).1, laid("AV").1);
        // A ligature (Outfit's fi) is spaced as one letter: "fix" with spacing 4 is 4 wider, not 8.
        let wider = runs(["fix", ""], 4.0).1[2] - runs(["fix", ""], 0.0).1[2];
        assert!((wider - 4.0).abs() < 1e-3, "{wider}");
        // A mark that is no part of a composed letter (x and an acute: no font has an x acute)
        // stands where its anchor puts it, with letter spacing too, and takes no room.
        assert_eq!(runs(["x\u{301}", ""], 4.0).0, runs(["x\u{301}", ""], 0.0).0);
        assert_eq!(laid("x\u{301}").1, laid("x").1);
    }

    #[test]
    #[cfg(feature = "shaping")]
    fn shaping_sets_right_to_left() {
        // Arabic (a few letters of Noto Sans Arabic) right to left and joined, numbers and Latin
        // in it left to right: as Unicode's bidirectional algorithm orders them.
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/");
        let (arabic, latin) = (std::fs::read(format!("{dir}NotoSansArabic-subset.ttf")).unwrap(), std::fs::read(format!("{dir}Outfit.ttf")).unwrap());
        let frame = super::Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 0.0, paragraph: 0.0, overflow: 0, nowrap: true };
        // Each span's ink, from where to where across: and its middle.
        let set = |spans: &[(&[u8], &str)]| -> Vec<(f32, f32, f32)> {
            let spans: Vec<_> = spans.iter().map(|&(font, text)| super::Span { font, text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 }).collect();
            let xs = |path: &super::Path| {
                let x = path.iter().flat_map(|el| match el {
                    super::El::M(p) | super::El::L(p) => vec![p.x],
                    super::El::C(a, b, c) => vec![a.x, b.x, c.x],
                    super::El::Z => vec![],
                });
                let (from, to) = x.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
                (from, to, (from + to) / 2.0)
            };
            super::layout(&spans, frame, &[], None).0.iter().map(xs).collect()
        };
        let order = |spans: &[(&[u8], &str)]| {
            let middles: Vec<f32> = set(spans).iter().map(|s| s.2).collect();
            let mut order: Vec<usize> = (0..middles.len()).collect();
            order.sort_by(|a, b| middles[*a].total_cmp(&middles[*b]));
            order
        };
        // Arabic alone: its first letter on the right.
        assert_eq!(order(&[(&arabic, "\u{628}"), (&arabic, "\u{633}"), (&arabic, "\u{645}")]), [2, 1, 0]);
        // In a left-to-right paragraph, the Arabic between Latin words, its letters right to left.
        assert_eq!(order(&[(&latin, "ab "), (&arabic, "\u{628}"), (&arabic, "\u{633}"), (&latin, " cd")]), [0, 2, 1, 3]);
        // A number in Arabic reads left to right, and stands where the Arabic puts it (before).
        assert_eq!(order(&[(&arabic, "\u{628} "), (&arabic, "1"), (&arabic, "2")]), [1, 2, 0]);
        // Joined: a beh before another is its first form, narrower than one alone.
        let (alone, first) = (set(&[(&arabic, "\u{628}")])[0], set(&[(&arabic, "\u{628}"), (&arabic, "\u{628}")])[0]);
        assert!(first.1 - first.0 < alone.1 - alone.0 - 1.0, "{first:?} {alone:?}");
        // So too in two weights of a font that has one: the same font.
        let spans = [400.0, 700.0].map(|weight| super::Span { font: &arabic, text: "\u{628}", size: 20.0, weight, axes: ["", ""], spacing: 0.0 });
        assert_ne!(super::layout(&spans, frame, &[], None).1, super::layout(&spans[..1], frame, &[], None).1.map(|v| v * 2.0));
        // A mark (a fatha) stands over its letter.
        let marked = set(&[(&arabic, "\u{633}"), (&arabic, "\u{64e}")]);
        assert!(marked[0].0 < marked[1].2 && marked[1].2 < marked[0].1, "{marked:?}");
        // Kerned as the shaper kerns it: a reh before an alef is 25 units (of 1000) nearer it than
        // where it is not kerned (the alef in a copy of the font: not shaped together).
        let copy = arabic.clone();
        let gap = |second: &[u8]| {
            let at = set(&[(&arabic, "\u{631}"), (second, "\u{627}")]);
            at[0].0 - at[1].0
        };
        assert!((gap(&copy) - gap(&arabic) - 0.5).abs() < 1e-3, "{} {}", gap(&copy), gap(&arabic));
        // A number that ends a line of Arabic is turned with it about where the two stood: the
        // line still starts at 0.
        assert!(set(&[(&arabic, "\u{628} "), (&arabic, "1"), (&arabic, "2")]).iter().all(|at| at.0 >= 0.0));
        // Cut short, the dots go at the end of their paragraph (the right, left to right), not
        // with the Arabic they follow: the rightmost of what is drawn is a dot.
        let cut = |width: f32| {
            let spans = [(&latin, "ab "), (&arabic, "\u{633}\u{645}\u{633}\u{645}\u{633}\u{645}")].map(|(font, text)| super::Span {
                font,
                text,
                size: 20.0,
                weight: 400.0,
                axes: ["", ""],
                spacing: 0.0,
            });
            super::layout(&spans, super::Frame { width, overflow: 3, ..frame }, &[], None).0
        };
        let wide = set(&[(&latin, "ab "), (&arabic, "\u{633}\u{645}\u{633}\u{645}\u{633}\u{645}")])[1].1;
        let mut shapes: Vec<(f32, f32)> = Vec::new();
        for el in &cut(wide * 0.7)[1] {
            match el {
                super::El::M(p) => shapes.push((p.x, p.x)),
                super::El::L(p) | super::El::C(_, _, p) => {
                    let last = shapes.last_mut().unwrap();
                    *last = (last.0.min(p.x), last.1.max(p.x));
                }
                super::El::Z => {}
            }
        }
        let rightmost = shapes.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        assert!(rightmost.1 - rightmost.0 < 3.0, "{shapes:?}");
    }

    #[test]
    #[cfg(feature = "shaping")]
    fn shaping_reorders_a_syllable_in_its_own_script() {
        // Devanagari (a few letters of Noto Sans Devanagari): the vowel sign i stands before the ka
        // it follows, as the shaper puts it; and so in a run that starts in Latin.
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/NotoSansDevanagari-subset.ttf")).unwrap();
        let frame = super::Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 0.0, paragraph: 0.0, overflow: 0, nowrap: true };
        let laid = |text: &str| super::layout(&[super::Span { font: &font, text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 }], frame, &[], None);
        let face = super::Face::parse(&font, 0).unwrap();
        let sign = face.glyph_hor_advance(face.glyph_index('\u{93f}').unwrap()).unwrap() as f32 * 20.0 / face.units_per_em() as f32;
        // (The ka's outline, moved by `by`, is the last of what is drawn.)
        let ends_with_ka = |path: &super::Path, by: f32| {
            let ka = &laid("\u{915}").0[0];
            let moved = |el: &super::El| match *el {
                super::El::M(p) => super::El::M(super::pt(p.x + by, p.y)),
                super::El::L(p) => super::El::L(super::pt(p.x + by, p.y)),
                super::El::C(a, b, c) => super::El::C(super::pt(a.x + by, a.y), super::pt(b.x + by, b.y), super::pt(c.x + by, c.y)),
                super::El::Z => super::El::Z,
            };
            let near = |a: &super::El, b: &super::El| format!("{a:.2?}") == format!("{b:.2?}");
            path.len() >= ka.len() && path[path.len() - ka.len()..].iter().zip(ka.iter().map(moved)).all(|(a, b)| near(a, &b))
        };
        assert!(ends_with_ka(&laid("\u{915}\u{93f}").0[0], sign));
        let words = laid("ab ").1;
        assert!(ends_with_ka(&laid("ab \u{915}\u{93f}").0[0], words[2] - words[0] + sign));
    }

    #[test]
    #[cfg(not(feature = "shaping"))]
    fn standard_ligatures_join_letters_within_a_span() {
        // Outfit's `liga`: f before i is one glyph (261). Not across a space, a new line, or
        // from one span to another; and in "ffi", the first two.
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        let joined = |text: &[(usize, char)]| {
            let mut glyphs: Vec<super::Glyph> = text.iter().map(|&(span, ch)| (span, ch, face.glyph_index(ch), 1.0, 0.0)).collect();
            let mut heads: Vec<usize> = (0..glyphs.len()).collect();
            let end = glyphs.iter().take_while(|g| g.0 == 0).count();
            super::join(&mut glyphs, &mut heads, 0..end, &super::ligatures(&face), &face, 1.0, &mut |glyph| face.glyph_bounding_box(glyph).is_some());
            glyphs.iter().map(|g| g.2.map(|g| g.0)).collect::<Vec<_>>()
        };
        let [f, i, space] = ['f', 'i', ' '].map(|ch| face.glyph_index(ch).map(|g| g.0));
        assert_eq!(joined(&[(0, 'f'), (0, 'i')]), [Some(261), None]);
        assert_eq!(joined(&[(0, 'f'), (0, ' '), (0, 'i')]), [f, space, i]);
        assert_eq!(joined(&[(0, 'f'), (0, '\n'), (0, 'i')]), [f, face.glyph_index('\n').map(|g| g.0), i]);
        assert_eq!(joined(&[(0, 'f'), (1, 'i')]), [f, i]);
        assert_eq!(joined(&[(0, 'f'), (0, 'f'), (0, 'i')]), [Some(258), None, i]);
        // (Nor across what the font has no glyph for: a non-joiner says not to.)
        assert_eq!(joined(&[(0, 'f'), (0, '\u{200c}'), (0, 'i')]), [f, face.glyph_index('\u{200c}').map(|g| g.0), i]);
        assert_eq!(joined(&[(0, 'f'), (0, '\u{4e00}'), (0, 'i')]), [f, None, i]);
    }
}
