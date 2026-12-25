//! How long a glyph's program in a CFF font runs, before ttf-parser runs it: its subroutines
//! call one another 10 deep and any number of times, so 200 bytes can keep it busy for hours
//! (0.25.1, the last there is, counts none of it). This follows a program as `cff1.rs` and
//! `cff2.rs` there do, but for the drawing: what one of them reads and the other does not is a
//! loop that gets past.

use ttf_parser::{Face, GlyphId};

/// The most steps (operators and numbers) of one glyph: a third of a millisecond. The longest of
/// the 258,183 glyphs in 183 fonts of a Mac takes 5,269 (2026-12-25).
const STEPS: u32 = 1 << 17;

/// Whether `glyph`, which a `glyf` table does not draw, is drawn in no more than `STEPS`. One
/// that ttf-parser stops at sooner (what it reads is broken) is.
pub(crate) fn ends(face: &Face, glyph: GlyphId) -> bool {
    let table = |tag| crate::text::table(face, tag);
    let tables = face.tables();
    let made = match (tables.cff, tables.cff2) {
        (Some(_), _) => table(b"CFF ").and_then(|data| Program::cff1(data, glyph)),
        (_, Some(_)) => table(b"CFF2").and_then(Program::cff2),
        _ => None,
    };
    made.is_none_or(|mut p| p.glyphs.get(glyph.0 as usize).is_none_or(|code| !matches!(p.run(code, 0), Err(Stop::Refused))))
}

/// The `n` bytes at `at`, as a number.
fn be(data: &[u8], at: usize, n: usize) -> Option<usize> {
    Some(data.get(at..at.checked_add(n)?)?.iter().fold(0, |v, b| v << 8 | *b as usize))
}

/// An INDEX: its items' offsets (of `size` bytes each, one more than there are items), and
/// what they are offsets into.
#[derive(Clone, Copy, Default)]
struct Index<'a> {
    offsets: &'a [u8],
    size: usize,
    items: &'a [u8],
}

impl<'a> Index<'a> {
    /// The one at `at`, whose count is of `wide` bytes, and where it ends.
    fn at(data: &'a [u8], at: usize, wide: usize) -> Option<(Index<'a>, usize)> {
        let count = be(data, at, wide)?;
        let at = at + wide;
        if count == 0 || count == u32::MAX as usize {
            return Some((Index::default(), at));
        }
        let size = be(data, at, 1).filter(|size| (1..=4).contains(size))?;
        let end = (count + 1).checked_mul(size)?.checked_add(at + 1)?;
        let offsets = data.get(at + 1..end)?;
        let Some(last) = be(offsets, count * size, size)?.checked_sub(1) else { return Some((Index::default(), end)) };
        let items = data.get(end..end.checked_add(last)?)?;
        Some((Index { offsets, size, items }, end + last))
    }
    fn len(&self) -> usize {
        (self.offsets.len() / self.size.max(1)).saturating_sub(1)
    }
    fn get(&self, i: usize) -> Option<&'a [u8]> {
        let at = |i: usize| be(self.offsets, i.checked_mul(self.size)?, self.size)?.checked_sub(1);
        self.items.get(at(i)?..at(i.checked_add(1)?)?)
    }
}

/// What a dictionary gives operator `op` (1200 and more: of two bytes), the `first` time or the
/// last: nothing in it where one of its numbers cannot be read. What comes after the
/// dictionary breaks off is not there.
fn entry(dict: &[u8], op: usize, first: bool) -> Option<Vec<i32>> {
    let (mut at, mut given, mut found) = (0, Vec::new(), None);
    while let Some(&b) = dict.get(at) {
        at += 1;
        let long = match b {
            28 => 2,
            29 => 4,
            // (A decimal: half a byte a letter, to one that ends it.)
            30 => dict[at..].iter().position(|b| b >> 4 == 15 || b & 15 == 15).map_or(dict.len(), |last| last + 1),
            32..=246 => 0,
            247..=254 => 1,
            _ => {
                let mut this = b as usize;
                if b == 12 {
                    let Some(second) = be(dict, at, 1) else { break };
                    this = 1200 + second;
                    at += 1;
                }
                let given = std::mem::take(&mut given);
                if this == op {
                    found = Some(given.into_iter().take(48).collect::<Option<Vec<i32>>>().unwrap_or_default());
                    if first {
                        break;
                    }
                }
                continue;
            }
        };
        given.push(dict.get(at..at + long).and_then(|more| number(b, more)));
        at += long;
    }
    found
}

/// The number that starts with `b` in a dictionary, `more` being the rest of it.
fn number(b: u8, more: &[u8]) -> Option<i32> {
    let whole = |n: usize| be(more, 0, n);
    Some(match b {
        28 => whole(2)? as u16 as i16 as i32,
        29 => whole(4)? as u32 as i32,
        30 => {
            let letters = more.iter().flat_map(|b| [b >> 4, b & 15]).take_while(|n| *n != 15);
            let text = letters.map(|n| ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", ".", "E", "E-", "?", "-"][n as usize]).collect::<String>();
            text.parse::<f64>().ok().filter(|_| text.len() <= 64)? as i32
        }
        247..=250 => (b as i32 - 247) * 256 + whole(1)? as i32 + 108,
        251..=254 => -(b as i32 - 251) * 256 - whole(1)? as i32 - 108,
        _ => b as i32 - 139,
    })
}

/// The one number an entry gives, as an offset.
fn offset(given: Option<Vec<i32>>) -> Option<usize> {
    given.filter(|v| v.len() == 1).and_then(|v| usize::try_from(v[0]).ok())
}

/// The subroutines of the private dictionary that `dict` names (its size and where it is), the
/// `first` time or the last.
fn private<'a>(data: &'a [u8], dict: &[u8], first: bool, wide: usize) -> Option<Index<'a>> {
    let given = entry(dict, 18, first).filter(|v| v.len() == 2)?;
    let (len, start) = (usize::try_from(given[0]).ok()?, usize::try_from(given[1]).ok()?);
    let subrs = offset(entry(data.get(start..start.checked_add(len)?)?, 19, wide == 4))?;
    Some(Index::at(data, start.checked_add(subrs)?, wide)?.0)
}

enum Stop {
    /// Its end, or what ttf-parser stops at.
    End,
    /// More than `STEPS`, or what ttf-parser panics at.
    Refused,
}

/// A program as it runs.
#[derive(Default)]
struct Program<'a> {
    global: Index<'a>,
    local: Index<'a>,
    glyphs: Index<'a>,
    /// Where a CFF font says which letter each glyph is; a CFF2 font's variations (and only its).
    charset: Option<&'a [u8]>,
    variations: Option<&'a [u8]>,
    stack: Vec<f32>,
    /// The hints so far (a mask has a bit for each), whether the width has been given, and
    /// whether the glyph is two others.
    stems: usize,
    width: bool,
    seac: bool,
    /// In how many regions what follows varies.
    regions: usize,
    steps: u32,
}

impl<'a> Program<'a> {
    fn cff1(data: &'a [u8], glyph: GlyphId) -> Option<Program<'a>> {
        let (_, at) = Index::at(data, be(data, 2, 1)?.max(4), 2)?;
        let (tops, at) = Index::at(data, at, 2)?;
        let (_, at) = Index::at(data, at, 2)?;
        let global = Index::at(data, at, 2)?.0;
        let top = tops.get(0)?;
        let of = |op| offset(entry(top, op, false));
        let glyphs = Index::at(data, of(17)?, 2)?.0;
        // (A font of many: each glyph's own dictionary has its subroutines.)
        let local = if entry(top, 1230, false).is_some() {
            let (dicts, which) = (Index::at(data, of(1236)?, 2)?.0, data.get(of(1237)?..)?);
            let glyph = glyph.0 as usize;
            let dict = match which.first()? {
                0 => be(which, 1 + glyph, 1),
                _ => (0..be(which, 1, 2)?)
                    .map(|i| 3 + i * 3)
                    .find(|at| be(which, *at, 2).is_some_and(|from| from <= glyph) && be(which, at + 3, 2).is_some_and(|to| glyph < to))
                    .and_then(|at| be(which, at + 2, 1)),
            };
            dict.and_then(|dict| private(data, dicts.get(dict)?, true, 2))
        } else {
            private(data, top, false, 2)
        };
        let charset = match of(15) {
            None | Some(0) => None,
            Some(at) => Some(if at <= 2 { &[][..] } else { data.get(at..)? }),
        };
        Some(Program { global, local: local.unwrap_or_default(), glyphs, charset, ..Program::default() })
    }

    fn cff2(data: &'a [u8]) -> Option<Program<'a>> {
        let at = be(data, 2, 1)?.max(5);
        let end = at + be(data, 3, 2)?;
        let top = data.get(at..end)?;
        let of = |op| offset(entry(top, op, false));
        let (global, glyphs) = (Index::at(data, end, 4)?.0, Index::at(data, of(17)?, 4)?.0);
        let dicts = of(1236).and_then(|at| Index::at(data, at, 4)).unwrap_or_default().0;
        // (ttf-parser's: the first dictionary's that has any, whichever the glyph's is.)
        let local = (0..dicts.len()).find_map(|i| private(data, dicts.get(i)?, true, 4)).unwrap_or_default();
        let variations = Some(data.get(of(24)?.checked_add(2)?..)?);
        let program = Program { global, local, glyphs, variations, ..Program::default() };
        Some(Program { regions: program.regions_of(0)?, ..program })
    }

    /// The glyph of the letter with number `code` in Adobe's standard encoding.
    fn letter(&mut self, code: usize) -> Option<usize> {
        // (From a code to a code, and the name's number at the first.)
        const NAMES: [(usize, usize, usize); 14] = [
            (32, 126, 1),
            (161, 175, 96),
            (177, 180, 111),
            (182, 189, 115),
            (191, 191, 123),
            (193, 200, 124),
            (202, 203, 132),
            (205, 208, 134),
            (225, 225, 138),
            (227, 227, 139),
            (232, 235, 140),
            (241, 241, 144),
            (245, 245, 145),
            (248, 251, 146),
        ];
        let name = NAMES.iter().find(|(from, to, _)| (*from..=*to).contains(&code)).map_or(0, |(from, _, name)| name + code - from);
        let Some(charset) = self.charset else { return (code <= 228).then_some(name) };
        let format = *charset.first()?;
        if name == 0 {
            return Some(0);
        }
        if format == 0 {
            let found = (1..self.glyphs.len()).find(|glyph| be(charset, glyph * 2 - 1, 2) == Some(name));
            // (Each looked at is a step: there may be 65,535 for each of two letters.)
            self.steps += found.unwrap_or(self.glyphs.len()) as u32;
            return found;
        }
        let (mut glyph, mut at, wide) = (1, 1, format as usize);
        while glyph < self.glyphs.len() {
            self.steps += 1;
            let (from, left) = (be(charset, at, 2)?, be(charset, at + 2, wide)?);
            if (from..=from + left).contains(&name) {
                return Some(glyph + name - from);
            }
            (glyph, at) = (glyph + left + 1, at + 2 + wide);
        }
        None
    }

    fn pop(&mut self) -> Result<f32, Stop> {
        self.stack.pop().ok_or(Stop::End)
    }

    /// Runs `code`, `deep` calls down.
    fn run(&mut self, code: &'a [u8], deep: u32) -> Result<(), Stop> {
        let (mut at, two) = (0, self.variations.is_some());
        while let Some(&op) = code.get(at) {
            at += 1;
            self.steps += 1;
            if self.steps > STEPS {
                return Err(Stop::Refused);
            }
            let byte = |i: usize| code.get(at + i).map(|b| f32::from(*b)).ok_or(Stop::End);
            let had = self.stack.len();
            let (n, long) = match op {
                28 => (be(code, at, 2).ok_or(Stop::End)? as u16 as i16 as f32, 2),
                32..=246 => (f32::from(op) - 139.0, 0),
                247..=250 => ((f32::from(op) - 247.0) * 256.0 + byte(0)? + 108.0, 1),
                251..=254 => (-(f32::from(op) - 251.0) * 256.0 - byte(0)? - 108.0, 1),
                255 => (be(code, at, 4).ok_or(Stop::End)? as u32 as i32 as f32 / 65536.0, 4),
                10 | 29 => {
                    let subrs = if op == 10 { self.local } else { self.global };
                    let n = self.pop()?;
                    if deep == 10 {
                        return Err(Stop::End);
                    }
                    // (One that a variation gave is not followed here: no font has it.)
                    if n.is_nan() {
                        return Err(Stop::Refused);
                    }
                    let bias = if subrs.len() < 1240 { 107 } else { 1131 + (subrs.len() >= 33900) as i64 * (32768 - 1131) };
                    let code = usize::try_from(n as i64 + bias).ok().and_then(|i| subrs.get(i)).ok_or(Stop::End)?;
                    self.run(code, deep + 1)?;
                    continue;
                }
                11 if !two => break,
                14 if !two => {
                    if had == 4 || had == 5 && !self.width {
                        let mut letter = || self.pop().map(|n| u8::try_from(n as i32).ok().and_then(|code| self.letter(code as usize)));
                        let (accent, base) = (letter()?.ok_or(Stop::End)?, letter()?.ok_or(Stop::End)?);
                        self.stack.clear();
                        self.width |= had == 5;
                        self.seac = true;
                        if deep == 10 {
                            return Err(Stop::End);
                        }
                        for glyph in [base, accent] {
                            self.run(self.glyphs.get(glyph).ok_or(Stop::End)?, deep + 1)?;
                        }
                    } else if had == 1 && !self.width {
                        (self.width, _) = (true, self.pop()?);
                    }
                    // (Of a glyph that is two others, only that one ends.)
                    return if self.seac && at == code.len() { Ok(()) } else { Err(Stop::End) };
                }
                15 | 16 if two => {
                    // (A blend of nothing at all: it takes the number from below its stack. And as
                    // above, not followed where a variation gave the number.)
                    let n = self.pop().map_err(|end| if op == 16 { Stop::Refused } else { end })?;
                    if n.is_nan() {
                        return Err(Stop::Refused);
                    }
                    let n = n as usize;
                    if op == 15 {
                        self.regions = self.regions_of(n).ok_or(Stop::End)?;
                    } else if self.regions == 0 {
                        // (Nothing varies: the numbers are as they are.)
                        (n < had).then_some(()).ok_or(Stop::End)?;
                    } else {
                        let blended = n.checked_mul(self.regions + 1).filter(|all| *all < had).ok_or(Stop::End)?;
                        self.stack.truncate(had - 1 - blended);
                        self.stack.resize(had - 1 - blended + n, f32::NAN);
                    }
                    continue;
                }
                0 | 2 | 9 | 11 | 13..=17 => return Err(Stop::End),
                _ => {
                    // (Hints, a mask of them, a move with the width before it; else it draws.)
                    let hints = matches!(op, 1 | 3 | 18..=20 | 23);
                    self.width |= hints && had % 2 == 1 || matches!(op, 4 | 22) && had == 2 || op == 21 && had == 3;
                    self.stems += if hints { had / 2 } else { 0 };
                    at += match op {
                        12 => 1,
                        19 | 20 => self.stems.div_ceil(8),
                        _ => 0,
                    };
                    self.stack.clear();
                    continue;
                }
            };
            // (As many as ttf-parser holds.)
            if had == if two { 513 } else { 48 } {
                return Err(Stop::End);
            }
            self.stack.push(n);
            at += long;
        }
        Ok(())
    }

    /// How many regions the variations with number `n` are given in.
    fn regions_of(&self, n: usize) -> Option<usize> {
        let store = self.variations?;
        let at = be(store, 8usize.checked_add(n.checked_mul(4)?)?, 4).filter(|_| be(store, 6, 2).is_some_and(|count| n < count))?;
        be(store, at.checked_add(4)?, 2).filter(|regions| *regions <= 64)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_looked_at_for_a_letter_counts() {
        // 60,000 glyphs, none of which is the letter's; as a list, and as stretches of one.
        let (offsets, zeros) = (vec![1; 60_001], vec![0; 180_000]);
        for charset in [&zeros[..], &[&[1], &zeros[..]].concat()] {
            let glyphs = super::Index { offsets: &offsets, size: 1, items: &[] };
            let mut program = super::Program { glyphs, charset: Some(charset), ..Default::default() };
            assert_eq!(program.letter(65), None);
            assert!(program.steps >= 59_999, "{}", program.steps);
        }
    }
}
