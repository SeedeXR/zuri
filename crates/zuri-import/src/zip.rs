//! Reading a ZIP archive: the files a `.lottie` holds.
//!
//! Read against PKWARE's APPNOTE (the end of central directory record, the central
//! directory's file headers, the local file headers). The directory at the end says
//! where each file is and how large; a file is stored as it is or deflated.
// ponytail: an archive gives 64 MB of unpacked files and no more (the animation and
// its pictures: a file from a tool is a few). No ZIP64 (archives and files of 4 GB and more), no encryption, no other
// compression than Deflate, and the checksums are not checked (what is damaged shows
// when it is read as JSON or as a picture). The `zip` crate if any of that is needed.

use zuri_core::{Error, Result};

/// What the files read from an archive may come to in all when they are unpacked: a
/// deflated megabyte can ask for a thousand, and many names can be the same bytes.
const MOST: usize = 64 << 20;

pub struct Zip<'a> {
    data: &'a [u8],
    /// Each file: its name, how it is packed (0 stored, 8 deflated), how many bytes it
    /// takes in the archive, how many it is, and where its local header starts.
    files: Vec<(String, u16, usize, usize, usize)>,
    /// How many more bytes may be read out of it.
    room: std::cell::Cell<usize>,
}

/// A number of `size` bytes, the least first, at `at`.
fn number(data: &[u8], at: usize, size: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(size)?)?;
    Some(bytes.iter().rev().fold(0, |sum, byte| sum << 8 | *byte as usize))
}

impl<'a> Zip<'a> {
    pub fn open(data: &'a [u8]) -> Result<Zip<'a>> {
        let broken = || Error("this is not a ZIP archive that can be read (no directory at its end, or one that is cut short)".into());
        // The record at the end: 22 bytes and a comment of up to 65535 after them, which
        // it says the length of. The comment may have the record's mark in it: the
        // record is the one whose comment ends the file, or else (a file with something
        // more after it) the one that the directory it names ends at.
        let marks = || (0..=data.len().saturating_sub(22)).rev().take(1 << 16).filter(|at| data[*at..].starts_with(b"PK\x05\x06"));
        let ends = |at: &usize| number(data, at + 20, 2).is_some_and(|comment| at + 22 + comment == data.len());
        let follows = |at: &usize| number(data, at + 12, 4).zip(number(data, at + 16, 4)).is_some_and(|(size, start)| start.checked_add(size) == Some(*at));
        let end = marks().find(ends).or_else(|| marks().find(follows)).ok_or_else(broken)?;
        let (count, mut at) = (number(data, end + 10, 2).ok_or_else(broken)?, number(data, end + 16, 4).ok_or_else(broken)?);
        // (A directory said to be past the end is none: and no sum below goes past what a number holds.)
        if at > data.len() {
            return Err(broken());
        }
        let mut files = Vec::new();
        for _ in 0..count {
            let field = |offset: usize, size: usize| number(data, at + offset, size);
            let header = (|| {
                data.get(at..)?.starts_with(b"PK\x01\x02").then_some(())?;
                let (name, extra, comment) = (field(28, 2)?, field(30, 2)?, field(32, 2)?);
                let text = String::from_utf8_lossy(data.get(at + 46..at + 46 + name)?).into_owned();
                Some(((text, field(10, 2)? as u16, field(20, 4)?, field(24, 4)?, field(42, 4)?), 46 + name + extra + comment))
            })();
            let (file, size) = header.ok_or_else(broken)?;
            files.push(file);
            at += size;
        }
        Ok(Zip { data, files, room: std::cell::Cell::new(MOST) })
    }

    /// The names of the files, in the order of the directory.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|file| file.0.as_str())
    }

    /// The bytes of the file called `name`. None where there is none, or it cannot be
    /// unpacked, or the archive has given all it may.
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        let (_, method, packed, size, at) = self.files.iter().find(|file| file.0 == name)?;
        self.data.get(*at..)?.starts_with(b"PK\x03\x04").then_some(())?;
        // (The local header has a name and an extra field of its own lengths.)
        let start = at + 30 + number(self.data, at + 26, 2)? + number(self.data, at + 28, 2)?;
        let bytes = self.data.get(start..start.checked_add(*packed)?)?;
        let read = match method {
            0 => bytes.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, (*size).min(self.room.get())).ok()?,
            _ => return None,
        };
        self.room.set(self.room.get().checked_sub(read.len())?);
        Some(read)
    }
}
