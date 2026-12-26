//! Font subsetting at build time: a `.zur` carries only the glyphs its texts can show.
//!
//! Glyph numbers are kept, so every table that refers to glyphs stays valid as it is. The
//! outlines (`glyf`) and the variation data (`gvar`) of the glyphs that are not needed are
//! emptied, which is where a font's bytes are, and the tables the runtime does not read
//! are left out.
//
// ponytail: TrueType outlines only. A CFF font (most .otf) is embedded whole; subset
// `CFF ` charstrings the same way when someone ships one. Of a collection (.ttc) the
// first font is kept, which is the one the runtime reads.
// ponytail: the result holds what Zuri's text layout reads today, nothing else. `post`,
// hinting (`cvt `, `fpgm`, `prep`, `gasp`), GDEF and the vertical metrics are left out
// (GPOS where a `kern` table is smaller, GSUB where no ligature is kept: kept, it is the whole
// table, about 4 KB of Outfit; a GSUB of the kept ligatures alone if that matters): add a table to
// TABLES when the runtime starts to read it (they stay valid, because glyph numbers do not change).
// ponytail: a glyph that is not kept loses its variation data too. In a variable font
// with no `HVAR` table its advance then stays at the default weight's, so run-time text
// with characters that were not kept (they draw nothing) can be spaced slightly off.

use read_fonts::collections::IntSet;
use read_fonts::tables::{glyf::Glyph, gsub::Gsub, name::Name};
use read_fonts::{FontData, FontRead, FontRef, ReadError, TableProvider};
use zuri_core::font::{Font, GlyphId, Tag};

/// What the runtime reads, plus `name` (it carries the font's copyright and license).
const TABLES: [&[u8; 4]; 17] =
    [b"GPOS", b"GSUB", b"HVAR", b"MVAR", b"OS/2", b"avar", b"cmap", b"fvar", b"glyf", b"gvar", b"head", b"hhea", b"hmtx", b"kern", b"loca", b"maxp", b"name"];

/// Whether a shaper may draw this character other than as its own glyph: a combining mark, a
/// joiner or variation selector, a letter of a script with marks, joining, reordering or
/// composing (Hebrew to Sinhala, Thai to Myanmar and Hangul's jamo, Khmer to Sundanese, ...), or
/// a presentation form of one.
pub(crate) fn shaped(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0590..=0x0DFF | 0x0E00..=0x109F | 0x1100..=0x11FF | 0x1700..=0x1CFF | 0x1DC0..=0x1DFF
        | 0x200C..=0x200D | 0x20D0..=0x20FF | 0x302A..=0x302F | 0x3099..=0x309A | 0xA800..=0xABFF | 0xD7B0..=0xD7FF
        | 0xFB1D..=0xFDFF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x11000..=0x11FFF
        | 0x16AD0..=0x16F9F | 0x1E800..=0x1EFFF | 0xE0100..=0xE01EF)
}

/// Adds to `kept` what GSUB makes of its glyphs with the features a shaper turns on by itself (not
/// those of ss01, tnum, sups, ...), in any context: more than a shaper reaches, never less. And
/// whether it makes anything of them.
fn close_over(gsub: &Gsub, kept: &mut IntSet<GlyphId>, count: u32) -> Result<bool, ReadError> {
    const ON: [&[u8; 4]; 16] =
        [b"rvrn", b"ccmp", b"locl", b"rlig", b"liga", b"clig", b"calt", b"rclt", b"frac", b"numr", b"dnom", b"rand", b"ltra", b"ltrm", b"rtla", b"rtlm"];
    let features = gsub.feature_list()?;
    let on = features.feature_records().iter().enumerate().filter(|(_, feature)| ON.iter().any(|tag| feature.feature_tag() == Tag::new(tag)));
    let mut lookups = gsub.collect_lookups(&on.map(|(i, _)| i as u16).collect())?;
    // (Those their contexts call too, as if called anywhere: a text bound later may hold a mark that
    // was not kept, after an i that was.)
    let mut all = IntSet::empty();
    all.insert_range(GlyphId::NOTDEF..=GlyphId::new(count.saturating_sub(1)));
    gsub.closure_lookups(&all, &mut lookups)?;
    gsub.closure_glyphs_with_num_glyphs(&lookups, kept, count)?;
    gsub.closure_lookups(kept, &mut lookups)?;
    Ok(!lookups.is_empty())
}

fn be16(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn be32(d: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// `font` with only the glyphs for `chars` (and `.notdef`). None when the font is not one
/// this can subset: the caller then embeds it whole.
pub fn subset(font: &[u8], chars: &str) -> Option<Vec<u8>> {
    // (What a shaper makes of such text, GDEF and the forms GSUB reaches, is more than its glyphs.)
    // ponytail: by Unicode blocks; keep the GSUB closure of the kept glyphs instead when a whole
    // Arabic or Indic font is too much to carry.
    let own = Font::new(font, [])?;
    if chars.chars().any(|c| shaped(c) && own.glyph(c).is_some()) {
        return None;
    }
    let table = |tag: &[u8; 4]| own.tables.table_data(Tag::new(tag)).map(|data| data.as_bytes());
    let (glyf, loca) = (table(b"glyf")?, table(b"loca")?);
    let count = own.tables.maxp().ok()?.num_glyphs() as usize;
    let long = own.tables.head().ok()?.index_to_loc_format() == 1;
    // Where glyph `g`'s outline is in `glyf`.
    let outline = |g: usize| {
        let at = |i: usize| if long { be32(loca, i * 4) } else { be16(loca, i * 2).map(|v| v * 2) };
        glyf.get(at(g)?..at(g + 1)?)
    };

    // The glyphs to keep: .notdef, one per character, what a shaper (or the runtime's own
    // ligatures: `Font::ligatures`) makes of them, and the parts composite glyphs are made of.
    // (And a bracket's mirror: set right to left, a shaped runtime draws that.)
    // ponytail: the common pairs; all of Unicode's (unicode-bidi-mirroring) if another is missed.
    const MIRRORED: [(char, char); 6] = [('(', ')'), ('[', ']'), ('{', '}'), ('<', '>'), ('\u{ab}', '\u{bb}'), ('\u{2039}', '\u{203a}')];
    let mirrors = chars.chars().filter_map(|c| MIRRORED.iter().find_map(|&(a, b)| [(a, b), (b, a)].into_iter().find(|pair| pair.0 == c)).map(|pair| pair.1));
    let mut kept: IntSet<GlyphId> = chars.chars().chain(mirrors).filter_map(|c| own.glyph(c)).chain([GlyphId::NOTDEF]).collect();
    // (GSUB is kept if it makes anything of them, a ligature or other. One that is broken: the font
    // stays whole.)
    let joined = own.tables.gsub().ok().map_or(Ok(false), |gsub| close_over(&gsub, &mut kept, count as u32)).ok()?;
    let mut keep = vec![false; count];
    let mut todo: Vec<usize> = kept.iter().map(|g| g.to_u32() as usize).collect();
    while let Some(g) = todo.pop() {
        if g >= count || std::mem::replace(&mut keep[g], true) {
            continue;
        }
        // (An empty one has no parts.)
        if let Ok(Glyph::Composite(whole)) = Glyph::read(FontData::new(outline(g)?)) {
            todo.extend(whole.component_glyphs_and_flags().map(|(part, _)| part.to_u32() as usize));
        }
    }

    let (mut new_glyf, mut new_loca) = (Vec::new(), Vec::new());
    for g in 0..=count {
        match long {
            true => new_loca.extend((new_glyf.len() as u32).to_be_bytes()),
            false => new_loca.extend(((new_glyf.len() / 2) as u16).to_be_bytes()),
        }
        if keep.get(g) == Some(&true) {
            new_glyf.extend(outline(g)?);
            new_glyf.resize(new_glyf.len().next_multiple_of(2), 0); // short offsets count in pairs
        }
    }
    let new_gvar = match table(b"gvar") {
        Some(gvar) => Some(subset_gvar(gvar, &keep)?),
        None => None,
    };

    let new_kern = kern_table(&own, &keep);
    // The font's own kerning tables instead, when that is the smaller way to keep it (many
    // glyphs kept, kerned by class).
    let own = table(b"GPOS").filter(|gpos| new_kern.as_ref().is_some_and(|kern| kern.len() > gpos.len()));

    let tables: Vec<(&[u8; 4], &[u8])> = TABLES
        .iter()
        .filter_map(|tag| {
            let data = match *tag {
                b"glyf" => &new_glyf[..],
                b"loca" => &new_loca[..],
                b"gvar" => new_gvar.as_deref()?,
                b"GPOS" => own?,
                b"GSUB" if !joined => return None,
                b"kern" if own.is_some() => table(tag)?,
                b"kern" => new_kern.as_deref()?,
                _ => table(tag)?,
            };
            Some((*tag, data))
        })
        .collect();
    Some(assemble([0, 1, 0, 0], &tables)) // a font with TrueType outlines
}

/// A `kern` table of the kerning between the kept glyphs, as the runtime reads it from
/// the font (`Font::kerning`). None when no two of them are kerned.
// ponytail: every pair of kept glyphs is asked for, which is slow for thousands of them
// (a CJK font listed whole); walk the font's own pair tables if a build ever waits on it.
fn kern_table(font: &Font, keep: &[bool]) -> Option<Vec<u8>> {
    let kern = font.kerning();
    let kept: Vec<u16> = (0..keep.len()).filter(|g| keep[*g]).map(|g| g as u16).collect();
    // In order of (left, right), which is the order the table is searched in.
    let mut pairs = Vec::new();
    for &left in &kept {
        for &right in &kept {
            let by = kern(GlyphId::from(left), GlyphId::from(right));
            if by != 0 {
                pairs.push([left, right, by.clamp(i16::MIN.into(), i16::MAX.into()) as u16]);
            }
        }
    }
    // A subtable says its length in 16 bits: 10,920 pairs fit.
    (!pairs.is_empty()).then(|| kern_bytes(&pairs, 10_920))
}

/// The pairs (left, right, by), in order, as a `kern` table of subtables of at most `most`.
fn kern_bytes(pairs: &[[u16; 3]], most: usize) -> Vec<u8> {
    let subtables = pairs.chunks(most);
    let mut out = vec![0, 0];
    out.extend((subtables.len() as u16).to_be_bytes());
    for pairs in subtables {
        let n = pairs.len() as u16;
        let log = n.ilog2() as u16;
        // Version, length, format 0 with horizontal kerning, the search header, the pairs.
        for v in [0, 14 + 6 * n, 1, n, 6 << log, log, 6 * n - (6 << log)].iter().chain(pairs.iter().flatten()) {
            out.extend(v.to_be_bytes());
        }
    }
    out
}

/// `gvar` with the variation data of the glyphs that are not kept left out.
fn subset_gvar(gvar: &[u8], keep: &[bool]) -> Option<Vec<u8>> {
    let (axes, tuples, tuples_at, count, flags, data_at) = (be16(gvar, 4)?, be16(gvar, 6)?, be32(gvar, 8)?, be16(gvar, 12)?, be16(gvar, 14)?, be32(gvar, 16)?);
    let at = |i: usize| if flags & 1 != 0 { be32(gvar, 20 + i * 4) } else { be16(gvar, 20 + i * 2).map(|v| v * 2) };
    let shared = gvar.get(tuples_at..tuples_at + tuples * axes * 2)?;
    let (mut offsets, mut data) = (Vec::new(), Vec::<u8>::new());
    for g in 0..=count {
        offsets.extend((data.len() as u32).to_be_bytes());
        if g < count && keep.get(g) == Some(&true) {
            data.extend(gvar.get(data_at + at(g)?..data_at + at(g + 1)?)?);
        }
    }
    // Header, long offsets, the shared tuples, the data.
    let mut out = gvar.get(..20)?.to_vec();
    let shared_at = 20 + offsets.len();
    out[8..12].copy_from_slice(&(shared_at as u32).to_be_bytes());
    out[14..16].copy_from_slice(&((flags | 1) as u16).to_be_bytes());
    out[16..20].copy_from_slice(&((shared_at + shared.len()) as u32).to_be_bytes());
    out.extend(offsets);
    out.extend(shared);
    out.extend(data);
    Some(out)
}

/// Family and style from a font's `name` table ("Outfit", "Bold"): its typographic names
/// when it has them, in English when it says so. None when it has no family name that
/// can be read.
pub fn names(name_table: &[u8]) -> Option<(String, String)> {
    let table = Name::read(FontData::new(name_table)).ok()?;
    let pick = |ids: [u16; 2]| {
        ids.iter().find_map(|id| {
            let said: Vec<_> = table.name_record().iter().filter(|name| name.name_id().to_u16() == *id && name.is_unicode()).collect();
            let name = said.iter().find(|name| name.language_id() == 0x409).or(said.first())?;
            Some(name.string(table.string_data()).ok()?.to_string()).filter(|text| !text.is_empty())
        })
    };
    Some((pick([16, 1])?, pick([17, 2]).unwrap_or_else(|| "Regular".into())))
}

/// Font number `index` of a file as a file of its own: a collection (.ttc) holds
/// several, and the runtime reads the first. A file that is one font comes back as it is.
pub fn single_face(font: &[u8], index: u32) -> Option<Vec<u8>> {
    if !font.starts_with(b"ttcf") {
        return (index == 0).then(|| font.to_vec());
    }
    let face = FontRef::from_index(font, index).ok()?;
    // What kind of outlines it has is the first four bytes of the font inside the collection.
    let kind = face.table_directory().sfnt_version().to_be_bytes();
    // Its tables, which cannot hold more than the file does: a file that says otherwise
    // (tables on top of each other, thousands of them) is not copied out.
    let (mut tables, mut total) = (Vec::new(), 0);
    for record in face.table_directory().table_records() {
        let (at, tag) = (record.offset() as usize, record.tag().to_be_bytes());
        tables.push((tag, font.get(at..at.checked_add(record.length() as usize)?)?));
        total += record.length() as usize;
    }
    if tables.is_empty() || tables.len() > 256 || total > font.len() {
        return None;
    }
    tables.sort_by_key(|table| table.0);
    let tables: Vec<(&[u8; 4], &[u8])> = tables.iter().map(|(tag, data)| (tag, *data)).collect();
    Some(assemble(kind, &tables))
}

/// A font file of `kind` (its first four bytes) from its tables, which must be in tag
/// order, with valid checksums.
fn assemble(kind: [u8; 4], tables: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let checksum = |d: &[u8]| d.chunks(4).fold(0u32, |sum, c| sum.wrapping_add(c.iter().enumerate().fold(0, |w, (i, b)| w | (*b as u32) << (24 - 8 * i))));
    let n = tables.len() as u16;
    let log = 15 - n.leading_zeros() as u16; // floor(log2(n)); a font has at least one table
    let mut out = kind.to_vec();
    for v in [n, 16 << log, log, n * 16 - (16 << log)] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    let mut head_at = None;
    for (tag, data) in tables {
        let mut data = data.to_vec();
        if *tag == b"head" && data.len() >= 12 {
            data[8..12].fill(0); // the file's own checksum adjustment, filled in below
            head_at = Some(at);
        }
        out.extend(*tag);
        for v in [checksum(&data), at as u32, data.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        data.resize(data.len().next_multiple_of(4), 0);
        at += data.len();
        body.extend(data);
    }
    out.extend(body);
    if let Some(head_at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{FontRead, GlyphId, TableProvider};

    #[test]
    fn a_font_of_a_collection_becomes_a_file_of_its_own() {
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
        let table = |font: &[u8], tag: &[u8; 4]| super::FontRef::new(font).unwrap().table_data(super::Tag::new(tag)).unwrap().as_bytes().to_vec();
        assert_eq!(super::names(&table(&font, b"name")), Some(("Outfit".into(), "Thin".into())));
        // One font is its own file already, and has no second font.
        assert_eq!((super::single_face(&font, 0).as_deref(), super::single_face(&font, 1)), (Some(&font[..]), None));

        // A collection of two: a padding font, then Outfit, each with its tables where
        // the collection puts them (a table's place is counted from the start of the file).
        let moved = |by: usize| {
            let mut copy = font.clone();
            for record in 0..u16::from_be_bytes([font[4], font[5]]) as usize {
                let at = 12 + 16 * record + 8;
                let place = u32::from_be_bytes(font[at..at + 4].try_into().unwrap()) + by as u32;
                copy[at..at + 4].copy_from_slice(&place.to_be_bytes());
            }
            copy
        };
        let mut collection = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        collection.extend(20u32.to_be_bytes());
        collection.extend((20 + font.len() as u32).to_be_bytes());
        collection.extend(moved(20));
        collection.extend(moved(20 + font.len()));
        let second = super::single_face(&collection, 1).unwrap();
        assert!(super::single_face(&collection, 2).is_none() && second.len() <= font.len());
        // A collection whose font claims more than the file holds (every table the whole
        // of the first font, twice over) is refused, not copied out table by table.
        let mut greedy = collection.clone();
        for record in 0..u16::from_be_bytes([font[4], font[5]]) as usize {
            let at = 20 + 12 + 16 * record + 8;
            greedy[at..at + 4].copy_from_slice(&0u32.to_be_bytes());
            greedy[at + 4..at + 8].copy_from_slice(&(collection.len() as u32 / 8).to_be_bytes());
        }
        assert!(super::single_face(&greedy, 0).is_none() && super::single_face(&greedy, 1).is_some());
        // The same font: its names, and every glyph's outline data.
        assert_eq!(super::names(&table(&second, b"name")), Some(("Outfit".into(), "Thin".into())));
        assert_eq!((table(&second, b"glyf"), table(&second, b"GPOS")), (table(&font, b"glyf"), table(&font, b"GPOS")));
        assert!(super::Font::new(&second, []).unwrap().glyph('Z').is_some());
    }

    #[test]
    fn a_subset_keeps_the_ligatures_of_what_it_keeps() {
        // Of "fi", Outfit's fi (261) and its GSUB; of x, y and z, no ligature, and no GSUB. (By
        // the letters kept, not the order they come in: "f" alone keeps ff, which a text bound
        // later may hold.)
        let font = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/assets/Outfit.ttf")).unwrap();
        let has = |chars: &str| {
            let small = super::subset(&font, chars).unwrap();
            let small = super::Font::new(&small, []).unwrap();
            (!small.outline(GlyphId::new(261)).is_empty(), small.tables.gsub().is_ok())
        };
        assert_eq!((has("fi"), has("xyz")), ((true, true), (false, false)));
        // Text a shaper composes or joins keeps the font whole (é from e and its mark; Arabic).
        // (Only a character the font has: Outfit has no Arabic, and a text in another font is no
        // part of its own.)
        assert!(super::subset(&font, "e\u{301}").is_none() && super::subset(&font, "ab\u{628}").is_some());
        // What GSUB makes of the kept glyphs is kept, and GSUB with it: Outfit's dotless i, an i
        // before a mark (ccmp, in context; glyph 157), for "fi" and for "xyzi"; of "xyz", not.
        let dotless = GlyphId::new(157);
        let drawn = |chars: &str, g| !super::Font::new(&super::subset(&font, chars).unwrap(), []).unwrap().outline(g).is_empty();
        assert!(drawn("fi", dotless) && drawn("xyzi", dotless) && !drawn("xyz", dotless));
        assert!(super::Font::new(&super::subset(&font, "xyzi").unwrap(), []).unwrap().tables.gsub().is_ok());
        // Not what only a feature the text does not turn on makes: e's ss01 form (glyph 235).
        assert!(!drawn("fie", GlyphId::new(235)));
        // A bracket keeps its mirror.
        let close = super::Font::new(&font, []).unwrap().glyph(')').unwrap();
        assert!(drawn("x(", close) && !drawn("x", close));
        // (Its glyph kept by its own character too, U+FB01, which Outfit may draw with it: GSUB still.)
        assert_eq!(has("fi\u{fb01}"), (true, true));
        // Kept for "ff", the font joins no f and i at run time into the fi it left out (which
        // would draw nothing): the f is drawn.
        let small = super::subset(&font, "ff").unwrap();
        let drawn = |text: &str| {
            let span = zuri_core::text::Span { font: small[..].into(), text, size: 20.0, weight: 400.0, axes: ["", ""], spacing: 0.0 };
            let frame = zuri_core::text::Frame { width: 0.0, height: 0.0, align: 0, vertical: 0, line_height: 0.0, paragraph: 0.0, overflow: 0, nowrap: true };
            zuri_core::text::layout(&[span], frame, &[], None).0.concat().len()
        };
        assert!(drawn("fi") >= drawn("f") && drawn("f") > 0, "{} {}", drawn("fi"), drawn("f"));
    }

    #[test]
    fn a_kern_table_in_several_subtables_reads_back() {
        // 25 pairs, 10 to a subtable: the lengths and headers of all three have to be right.
        let pairs: Vec<[u16; 3]> = (0..25u16).map(|i| [3 + i / 5, 40 + i % 5, (-(i as i16) - 1) as u16]).collect();
        let bytes = super::kern_bytes(&pairs, 10);
        let table = read_fonts::tables::kern::Kern::read(super::FontData::new(&bytes)).unwrap();
        assert_eq!(table.subtables().count(), 3);
        let read = |left: u16, right: u16| {
            let of = |sub: read_fonts::tables::kern::Subtable| match sub.kind() {
                Ok(read_fonts::tables::kern::SubtableKind::Format0(sub)) => sub.kerning(left.into(), right.into()),
                _ => None,
            };
            table.subtables().filter_map(|sub| of(sub.unwrap())).sum::<i32>()
        };
        for [left, right, by] in &pairs {
            assert_eq!(read(*left, *right), i32::from(*by as i16));
        }
        assert_eq!((read(3, 45), read(2, 40)), (0, 0));
    }
}
