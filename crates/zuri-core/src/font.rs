//! A font as the runtime reads it (read-fonts): its characters' glyphs, how wide they are, their
//! outlines, kerning and ligatures, at a place along its axes.
//!
//! A font is a file someone made, perhaps to do harm: read-fonts gives up on a glyph of more than
//! 2,048 parts or 65,536 points, and this module on one whose program is longer than `PROGRAM` or
//! whose variations are more than `MOVES`, and on more than `MOST` lookups.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

pub use read_fonts::model::glyph::outline::PathElement;
use read_fonts::model::metrics::Metrics;
use read_fonts::model::Error;
use read_fonts::ps::cff::{blend::BlendState, index::Index, CffFontRef};
use read_fonts::ps::charstring::{self, CharstringContext, CharstringKind, NopFilterSink, TransformSink};
use read_fonts::tables::cmap::{CmapSubtable, EncodingRecord, PlatformId};
use read_fonts::tables::glyf::outline::{Outline, OutlineContext, OutlineTables, PathContourStart, ScaleF32};
use read_fonts::tables::glyf::{Glyph, PHANTOM_POINT_COUNT};
use read_fonts::tables::gpos::{PairPos, PositionSubtables};
use read_fonts::tables::gsub::{LigatureSubst, LigatureSubstFormat1, SubstitutionSubtables};
use read_fonts::tables::gvar::GlyphVariationData;
use read_fonts::tables::hmtx::GlyphMetricRecords;
use read_fonts::tables::hvar::Hvar;
use read_fonts::tables::kern::SubtableKind;
use read_fonts::tables::layout::{FeatureList, ScriptList};
use read_fonts::tables::loca::LocaGlyph;
use read_fonts::tables::variations::ItemVariationStore;
use read_fonts::types::{F2Dot14, Fixed, Point};
pub use read_fonts::types::{GlyphId, Tag};
use read_fonts::{FontRef, ReadError, TableProvider};

/// A font cannot make a pair, or a letter, cost more than this many lookups (or `kern`
/// subtables), of four times as many subtables each: its tables may point at each other in circles.
const MOST: usize = 64;

/// The longest program of one glyph of a CFF font, in bytes, its subroutines counted each time they
/// are called (they call one another 10 deep and any number of times, so 200 bytes can say hours):
/// a third of a millisecond. The longest of the 258,183 glyphs in 183 fonts of a Mac takes 5,269
/// steps, of 1 to 5 bytes each (2026-12-25). What takes longer than a byte's step counts for more:
/// `Program::take`.
const PROGRAM: usize = 1 << 17;

/// The most regions times axes one value of a font may vary by (a real one's: some thousands): a
/// font past that (one region 65,535 times over, of 5,000 axes: a second a letter) does not vary.
const REGIONS: usize = 1 << 16;

/// The most points a TrueType glyph's variations may move, one counted for each that has a say in
/// it (4,000 variations of 65,000 points, 53 KB, took 0.2 s). The most of 44,422 glyphs of a Mac's
/// fonts is 8,288 (2026-12-26).
const MOVES: usize = 1 << 18;

pub struct Font<'a> {
    pub tables: FontRef<'a>,
    /// Its character maps that are Unicode's.
    cmap: Vec<CmapSubtable<'a>>,
    /// How many glyphs it has.
    glyphs: u32,
    widths: Option<GlyphMetricRecords<'a>>,
    varied_widths: Option<Hvar<'a>>,
    outlines: Outlines<'a>,
    /// Where it is along its axes (none: as it is drawn).
    coords: Vec<F2Dot14>,
    pub units_per_em: f32,
    /// Whether it has axes.
    pub varies: bool,
    /// How far up a line of it goes, and (less than 0) down.
    pub ascender: f32,
    pub descender: f32,
    /// How wide each glyph asked for is, varied: read once.
    wide: RefCell<HashMap<GlyphId, f32>>,
    /// And the box of each a shaper asked for: from where, and to (an empty one's all 0).
    #[cfg(feature = "shaping")]
    boxes: RefCell<HashMap<GlyphId, [f32; 4]>>,
}

enum Outlines<'a> {
    TrueType(Box<OutlineTables<'a>>),
    PostScript(Box<CffFontRef<'a>>),
    None,
}

impl<'a> Font<'a> {
    /// The font in `data` (the first of a collection), at `axes`: each a tag and where along it,
    /// the last of a tag said twice. None where it is no font.
    pub fn new(data: &'a [u8], axes: impl IntoIterator<Item = (Tag, f32)>) -> Option<Self> {
        let tables = FontRef::from_index(data, 0).ok()?;
        let units = tables.head().ok()?.units_per_em();
        if !(16..=16384).contains(&units) {
            return None;
        }
        let outlines = if let Ok(glyf) = OutlineTables::new(&tables) {
            Outlines::TrueType(Box::new(glyf))
        } else {
            let data = |tag: &[u8; 4]| tables.table_data(Tag::new(tag)).map(|table| table.as_bytes());
            let cff2 = data(b"CFF2").and_then(|cff| CffFontRef::new_cff2(cff, Some(units.into())).ok());
            let cff = cff2.or_else(|| data(b"CFF ").and_then(|cff| CffFontRef::new_cff(cff, 0, Some(units.into())).ok()));
            cff.map_or(Outlines::None, |cff| Outlines::PostScript(Box::new(cff)))
        };
        let stores = [
            tables.hvar().ok().and_then(|hvar| hvar.item_variation_store().ok()),
            tables.mvar().ok().and_then(|mvar| mvar.item_variation_store()?.ok()),
            tables.gdef().ok().and_then(|gdef| gdef.item_var_store()?.ok()),
            if let Outlines::PostScript(cff) = &outlines { cff.var_store().cloned() } else { None },
        ];
        let mut coords = Vec::new();
        let fvar = tables.fvar().ok().filter(|_| stores.iter().flatten().all(|store| regions(store) <= REGIONS));
        if let Some(fvar) = &fvar {
            coords.resize(fvar.axis_count() as usize, F2Dot14::ZERO);
            fvar.user_to_normalized(tables.avar().ok().as_ref(), axes.into_iter().map(|(tag, v)| (tag, Fixed::from_f64(v.into()))), &mut coords);
        }
        // (As it is drawn, nothing to vary.)
        if coords.iter().all(|c| *c == F2Dot14::ZERO) {
            coords.clear();
        }
        let cmap = tables.cmap().map_or(Vec::new(), |cmap| {
            // (Not an old Mac's or a symbol font's, whose numbers are other characters.)
            let unicode = |record: &&EncodingRecord| match record.platform_id() {
                PlatformId::Unicode => true,
                PlatformId::Windows => matches!(record.encoding_id(), 1 | 10),
                _ => false,
            };
            cmap.encoding_records().iter().filter(unicode).filter_map(|record| record.subtable(cmap.offset_data()).ok()).collect()
        });
        let line = Metrics::from_sfnt(&tables, &coords).h_line();
        Some(Font {
            cmap,
            glyphs: tables.maxp().map_or(0, |maxp| maxp.num_glyphs().into()),
            widths: tables.h_glyph_metric_records().ok(),
            varied_widths: tables.hvar().ok(),
            outlines,
            coords,
            units_per_em: units.into(),
            varies: fvar.is_some(),
            ascender: line.map_or(0.0, |line| line.ascender.to_f32()),
            descender: line.map_or(0.0, |line| line.descender.to_f32()),
            tables,
            wide: RefCell::default(),
            #[cfg(feature = "shaping")]
            boxes: RefCell::default(),
        })
    }

    /// The glyph of a character it has.
    pub fn glyph(&self, ch: char) -> Option<GlyphId> {
        self.cmap.iter().find_map(|map| map.map_codepoint(ch)).filter(|glyph| glyph.to_u32() != 0)
    }

    /// How far on the text goes after `glyph`, in whole units of the font.
    pub fn advance(&self, glyph: GlyphId) -> f32 {
        // (One past its last is not the last: Apple's tables take a glyph away by calling it 65535.)
        let Some(wide) = self.widths.as_ref().filter(|_| glyph.to_u32() < self.glyphs).and_then(|widths| widths.advance(glyph)) else { return 0.0 };
        let wide = wide as f32;
        if self.coords.is_empty() {
            return wide;
        }
        if let Some(wide) = self.wide.borrow().get(&glyph) {
            return *wide;
        }
        let more = match (&self.varied_widths, &self.outlines) {
            (Some(varied), _) => varied.advance_delta(glyph, &self.coords).map_or(0.0, |more| more.to_f32()),
            // (Its outline's own end, moved with it.)
            (None, Outlines::TrueType(glyf)) => {
                let mut outline = Outline::<ScaleF32>::new();
                outline.load(&Moved::new(glyf, &self.coords), glyph, None).map_or(0.0, |outline| outline.adjusted_advance_width() - wide)
            }
            _ => 0.0,
        };
        let wide = (wide + more + 0.5).floor().max(0.0);
        self.wide.borrow_mut().insert(glyph, wide);
        wide
    }

    /// The outline of `glyph` in the font's units, y up. Empty where it has none, or one that goes
    /// on and on.
    pub fn outline(&self, glyph: GlyphId) -> Vec<PathElement> {
        let mut out = Vec::new();
        let whole = match &self.outlines {
            Outlines::TrueType(glyf) => {
                let mut outline = Outline::<ScaleF32>::new();
                outline.load(&Moved::new(glyf, &self.coords), glyph, None).is_ok() && outline.to_path(PathContourStart::default(), &mut out)
            }
            Outlines::PostScript(cff) => run(cff, glyph, &self.coords, &mut out).is_ok(),
            Outlines::None => false,
        };
        if !whole {
            out.clear();
        }
        out
    }

    /// The font's kerning: how far the second glyph of a pair moves when it follows the first
    /// (negative: closer), in the font's units. Read from the pair adjustments of the `kern`
    /// feature (GPOS) or, in a font without those, its `kern` table.
    // ponytail: the `kern` feature of one script's default language (Latin, else the font's
    // default script, else its first), and its values at the default weight (a variable font's
    // kerning does not follow `weight`). Kerning by context and by anchors (marks, cursive
    // scripts) is shaping: the `shaping` feature.
    pub fn kerning(&self) -> impl Fn(GlyphId, GlyphId) -> i32 + 'a {
        let kern = self.tables.kern().ok();
        let gpos = self.tables.gpos().ok();
        let lists = gpos.as_ref().and_then(|gpos| Some((gpos.script_list().ok()?, gpos.feature_list().ok()?, gpos.lookup_list().ok()?)));
        let lookups: Vec<Vec<PairPos>> = lists.map_or(Vec::new(), |(scripts, features, lookups)| {
            let of = |i: u16| match lookups.lookups().get(i as usize).ok()?.subtables().ok()? {
                // (By number, so that a subtable that cannot be read does not hide the ones after it.)
                PositionSubtables::Pair(pairs) => Some((0..pairs.len().min(4 * MOST)).filter_map(|n| pairs.get(n).ok()).collect()),
                _ => None,
            };
            lookups_of(&scripts, &features, &[b"kern"]).into_iter().filter_map(of).collect()
        });
        move |left, right| {
            if lookups.is_empty() {
                let plain = kern.iter().flat_map(|kern| kern.subtables()).take(MOST).filter_map(Result::ok);
                let plain = plain.filter(|sub| sub.is_horizontal() && !sub.is_variable() && !sub.is_cross_stream());
                let by = |kind| match kind {
                    SubtableKind::Format0(sub) => sub.kerning(left, right),
                    SubtableKind::Format2(sub) => sub.kerning(left, right),
                    SubtableKind::Format3(sub) => sub.kerning(left, right),
                    SubtableKind::Format1(_) => None,
                };
                return plain.filter_map(|sub| by(sub.kind().ok()?)).sum();
            }
            // Every lookup has its say; within one, the first subtable that has the pair. A
            // subtable of classes has every pair whose left glyph it covers (as HarfBuzz
            // reads it: PairPosFormat2.hh, read 2026-11-15).
            let found = |sub: &PairPos| match sub {
                PairPos::Format1(pairs) => {
                    let set = pairs.pair_sets().get(pairs.coverage().ok()?.get(left)? as usize).ok()?;
                    Some(set.find_pair_value_record(right.try_into().ok()?)?.value_record1().x_advance().unwrap_or(0))
                }
                PairPos::Format2(pairs) => {
                    pairs.coverage().ok()?.get(left)?;
                    let (one, two) = (pairs.class_def1().ok()?.get(left), pairs.class_def2().ok().map_or(0, |class| class.get(right)));
                    Some(pairs.value_record_refs(one as u16, two as u16)?[0].x_advance().unwrap_or(0))
                }
                _ => None,
            };
            lookups.iter().filter_map(|lookup| lookup.iter().find_map(found)).map(i32::from).sum()
        }
    }

    /// The font's standard ligatures (`liga`, `clig` and `rlig` of GSUB, which HarfBuzz, and so
    /// Rive, sets by default): the ligature subtables of each of their lookups, in lookup order.
    // ponytail: ligatures alone (no contextual alternates `calt`, nor other substitutions), of one
    // script's default language as `kerning` has it; a variable font's at its default. Upgrade:
    // `calt` and the text's own language when a file needs them, or the `shaping` feature.
    pub fn ligatures(&self) -> Vec<Vec<LigatureSubstFormat1<'a>>> {
        let read = || -> Result<_, ReadError> {
            let gsub = self.tables.gsub()?;
            Ok((gsub.script_list()?, gsub.feature_list()?, gsub.lookup_list()?))
        };
        let Ok((scripts, features, lookups)) = read() else { return Vec::new() };
        let of = |i: u16| match lookups.lookups().get(i as usize).ok()?.subtables().ok()? {
            SubstitutionSubtables::Ligature(subs) => {
                let subs = (0..subs.len().min(4 * MOST)).filter_map(|n| match subs.get(n) {
                    Ok(LigatureSubst::Format1(sub)) => Some(sub),
                    _ => None,
                });
                Some(subs.collect())
            }
            _ => None,
        };
        lookups_of(&scripts, &features, &[b"liga", b"clig", b"rlig"]).into_iter().filter_map(of).collect()
    }
}

/// A TrueType font's glyphs, moved along its axes, and how many more points they may move: past
/// that, a glyph is as it is drawn.
struct Moved<'a> {
    font: OutlineTables<'a>,
    left: Cell<usize>,
}

impl<'a> Moved<'a> {
    fn new(font: &OutlineTables<'a>, coords: &'a [F2Dot14]) -> Self {
        Moved { font: font.clone().at(coords, &[]), left: Cell::new(MOVES) }
    }
}

impl<'a> OutlineContext<'a> for Moved<'a> {
    fn glyph(&self, glyph: GlyphId) -> Option<LocaGlyph<'a>> {
        self.font.glyph(glyph)
    }
    fn glyph_variation_data(&self, glyph: GlyphId) -> Option<GlyphVariationData<'a>> {
        let data = self.font.glyph_variation_data(glyph)?;
        let points = match self.glyph(glyph).and_then(LocaGlyph::into_glyph) {
            Some(Glyph::Simple(simple)) => simple.num_points(),
            Some(Glyph::Composite(parts)) => parts.components().count(),
            _ => 0,
        };
        // (And the 4 it has for its sides.)
        self.left.set(self.left.get().checked_sub(data.tuples().count() * (points + 4))?);
        Some(data)
    }
    fn has_gvar(&self) -> bool {
        self.font.has_gvar()
    }
    fn phantom_point_deltas(&self, glyph: GlyphId) -> Option<[Point<Fixed>; PHANTOM_POINT_COUNT]> {
        self.glyph_variation_data(glyph)?;
        self.font.phantom_point_deltas(glyph)
    }
    fn coords(&self) -> &[F2Dot14] {
        self.font.coords()
    }
    fn units_per_em(&self) -> u16 {
        self.font.units_per_em
    }
    fn h_metrics(&self, glyph: GlyphId) -> (i32, i32) {
        self.font.h_metrics(glyph)
    }
    fn h_line_metrics(&self) -> (i32, i32) {
        self.font.h_line_metrics()
    }
}

/// A glyph's subroutines, and how much more of them it may call.
struct Program<'a> {
    /// The axes its variations are of.
    axes: usize,
    code: (&'a [u8], &'a Index<'a>, &'a Index<'a>, &'a Index<'a>),
    left: Cell<usize>,
}

impl Program<'_> {
    fn take<'c>(&self, code: &'c [u8]) -> Result<&'c [u8], Error> {
        // (A call is a step by itself, whatever it calls. A number to blend by past the 16th is
        // worked out over the axes; a `vsindex`, byte 15, though it may be part of a number, does so
        // for 16 of them.)
        let steps = (code.len() + 1) * (1 + self.axes / 16) + code.iter().filter(|byte| **byte == 15).count() * 16 * self.axes;
        self.left.set(self.left.get().checked_sub(steps).ok_or(Error::LimitExceeded)?);
        Ok(code)
    }
}

impl CharstringContext for Program<'_> {
    fn kind(&self) -> CharstringKind {
        self.code.kind()
    }
    fn seac_components(&self, base: i32, accent: i32) -> Result<[&[u8]; 2], Error> {
        let [a, b] = self.code.seac_components(base, accent)?;
        Ok([self.take(a)?, self.take(b)?])
    }
    fn global_subr(&self, index: i32) -> Result<&[u8], Error> {
        self.take(self.code.global_subr(index)?)
    }
    fn subr(&self, index: i32) -> Result<&[u8], Error> {
        self.take(self.code.subr(index)?)
    }
}

/// The outline of `glyph` of a CFF font, into `out`: `CffFontRef::draw`, but for `PROGRAM`.
fn run(cff: &CffFontRef, glyph: GlyphId, coords: &[F2Dot14], out: &mut Vec<PathElement>) -> Result<(), Error> {
    let part = cff.subfont(cff.subfont_index(glyph).ok_or(Error::Malformed)?, coords)?;
    let own = match part.subrs_offset() as usize {
        0 => Index::Empty,
        at => Index::new(cff.data().get(at..).ok_or(Error::Malformed)?, cff.version() == 2)?,
    };
    let code = cff.charstrings().get(glyph.to_u32() as usize).ok_or(Error::Malformed)?;
    let axes = cff.var_store().and_then(|store| store.variation_region_list().ok()).map_or(0, |list| list.axis_count() as usize);
    let program = Program { axes, code: (cff.data(), cff.charstrings(), cff.global_subrs(), &own), left: Cell::new(PROGRAM) };
    let blend = cff.var_store().and_then(|store| BlendState::new(store.clone(), coords, part.vs_index()).ok());
    let mut whole = NopFilterSink::new(out);
    charstring::evaluate(&program, blend, program.take(code)?, &mut TransformSink::new(&mut whole, cff.transform(&part, None)))?;
    Ok(())
}

/// The most work a value of `store` may be: regions times axes.
fn regions(store: &ItemVariationStore) -> usize {
    let axes = store.variation_region_list().map_or(0, |list| list.axis_count() as usize);
    store.item_variation_data().iter().flatten().filter_map(Result::ok).map(|data| data.region_index_count() as usize * axes).max().unwrap_or(0)
}

/// A shaper measures glyphs by the font as it is read here, within its limits (its own reader has
/// none, and reads a glyph anew each time it is asked).
#[cfg(feature = "shaping")]
impl harfrust::FontFuncs for Font<'_> {
    fn glyph_h_advance(&self, _: &harfrust::ShaperFont, glyph: GlyphId) -> i32 {
        self.advance(glyph) as i32
    }
    fn glyph_extents(&self, shaper: &harfrust::ShaperFont, glyph: GlyphId) -> Option<harfrust::GlyphExtents> {
        // (One that does not vary says its box itself.)
        if let (Outlines::TrueType(_), []) = (&self.outlines, &self.coords[..]) {
            return shaper.default_glyph_extents(glyph);
        }
        let [left, bottom, right, top] = *self.boxes.borrow_mut().entry(glyph).or_insert_with(|| {
            let mut around: Option<[f32; 4]> = None;
            let mut add = |points: &[(f32, f32)]| {
                for &(x, y) in points {
                    let [a, b, c, d] = around.unwrap_or([x, y, x, y]);
                    around = Some([a.min(x), b.min(y), c.max(x), d.max(y)]);
                }
            };
            for part in self.outline(glyph) {
                match part {
                    PathElement::MoveTo { x, y } | PathElement::LineTo { x, y } => add(&[(x, y)]),
                    PathElement::QuadTo { cx0, cy0, x, y } => add(&[(cx0, cy0), (x, y)]),
                    PathElement::CurveTo { cx0, cy0, cx1, cy1, x, y } => add(&[(cx0, cy0), (cx1, cy1), (x, y)]),
                    PathElement::Close => {}
                }
            }
            around.unwrap_or_default()
        });
        let (left, top) = (left.floor() as i32, top.ceil() as i32);
        Some(harfrust::GlyphExtents { x_bearing: left, y_bearing: top, width: right.ceil() as i32 - left, height: bottom.floor() as i32 - top })
    }
}

/// The lookups of the features `tags` of a GPOS or GSUB table, by number, in order: of one
/// script's default language (Latin, else the font's default script, else its first).
fn lookups_of(scripts: &ScriptList, features: &FeatureList, tags: &[&[u8; 4]]) -> Vec<u16> {
    let script = [b"latn", b"DFLT"].iter().find_map(|tag| scripts.index_for_tag(Tag::new(tag))).unwrap_or(0);
    let language = scripts.get(script).ok().and_then(|script| script.element.default_lang_sys()?.ok());
    let wanted = language.iter().flat_map(|language| language.feature_indices()).filter_map(|i| features.get(i.get()).ok());
    let wanted = wanted.filter(|feature| tags.iter().any(|tag| feature.tag == Tag::new(tag)));
    let indices: BTreeSet<u16> = wanted.flat_map(|feature| feature.element.lookup_list_indices()).map(|i| i.get()).take(4 * MOST).collect();
    indices.into_iter().take(MOST).collect()
}

/// `font`, for a shaper, without Apple's letter spacing by size (its `trak`, here by a name nothing
/// reads): harfrust puts it on every text, asked not to or not, and unshaped text has it not. None
/// where the font has none, as nearly all.
pub fn untracked(font: &[u8]) -> Option<Vec<u8>> {
    let tables = FontRef::from_index(font, 0).ok()?;
    let nth = tables.table_directory().table_records().iter().position(|record| record.tag() == Tag::new(b"trak"))?;
    // (The directory: a collection's first font says where its own is.)
    let at = if font.starts_with(b"ttcf") { u32::from_be_bytes(font.get(12..16)?.try_into().ok()?) as usize } else { 0 };
    let mut font = font.to_vec();
    *font.get_mut(at + 12 + nth * 16 + 3)? = b'l';
    Some(font)
}
