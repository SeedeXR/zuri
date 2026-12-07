//! Text being typed into, as Rive's TextInput edits it (rive-runtime `raw_text_input.cpp` and
//! `text_input.cpp`, read 2026-12-07): the characters, a caret, and a selection from where it
//! was started (`anchor`) to the caret.
// ponytail: a character at a time, where Rive's steps over a glyph's cluster (a letter and its
// marks); lines are the text's own (between line breaks), where Rive's are the lines it is set
// in, and up and down keep the column, not the place across. Step by what the layout sets when
// a TextInput is laid out (memory/todo.md, "Text input").

/// The keys held with another, as Rive's KeyModifiers: Shift, Ctrl, Alt, Meta.
pub const SHIFT: u8 = 1;
pub const CTRL: u8 = 2;
pub const ALT: u8 = 4;
pub const META: u8 = 8;

/// The characters, the caret (before the character of that number) and the selection's other end.
#[derive(Clone, Debug)]
pub struct Editing {
    pub text: Vec<char>,
    pub caret: usize,
    pub anchor: usize,
}

impl Editing {
    /// Text set from outside: the caret at its start, nothing selected (as Rive's).
    pub fn new(text: &str) -> Self {
        Editing { text: text.chars().collect(), caret: 0, anchor: 0 }
    }

    pub fn string(&self) -> String {
        self.text.iter().collect()
    }

    /// What is selected, from its first character to past its last.
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// The selected text, for a copy.
    pub fn selected(&self) -> String {
        self.text[self.selection()].iter().collect()
    }

    /// Typed (or pasted) text in place of the selection: a line break (`\n`, `\r\n` or `\r`)
    /// is one `\n`, or in one line (`multiline` false) a space, and other control characters go; no more than `most` characters
    /// in all (0: no limit), so only as much as fits. False where none of it does.
    pub fn type_in(&mut self, typed: &str, multiline: bool, most: usize) -> bool {
        // (Nothing typed, an empty paste, changes nothing: what is selected stays.)
        if typed.is_empty() {
            return false;
        }
        let cut = self.selection();
        let room = if most == 0 { usize::MAX } else { most.saturating_sub(self.text.len() - cut.len()) };
        // (What else is a control character, a Backspace's or an Escape's a host passes on, is
        // not text.)
        let typed = typed.replace("\r\n", "\n").replace('\r', "\n");
        let chars: Vec<char> =
            typed.chars().filter(|c| *c == '\n' || !c.is_control()).map(|c| if c == '\n' && !multiline { ' ' } else { c }).take(room).collect();
        if chars.is_empty() && !typed.is_empty() {
            return false;
        }
        self.caret = cut.start + chars.len();
        self.anchor = self.caret;
        self.text.splice(cut, chars);
        true
    }

    /// A key pressed, named as the web's KeyboardEvent.key, with the keys held (`mods`: `SHIFT`
    /// and the rest) and which of them is the system's (`system`: `META`, or `CTRL` on Windows):
    /// true where the text input takes it. As Rive's: Meta and an arrow go to the line's end,
    /// the system key and A select all. Enter is a new line in many lines (taken where no more
    /// fit, too); in one it is not taken (it goes on to what holds the input).
    pub fn key(&mut self, key: &str, mods: u8, system: u8, multiline: bool, most: usize) -> bool {
        let (shift, edge, all) = (mods & SHIFT != 0, mods & META != 0, mods & system != 0);
        let line_start = |at: usize| self.text[..at].iter().rposition(|c| *c == '\n').map_or(0, |n| n + 1);
        let line_end = |at: usize| self.text[at..].iter().position(|c| *c == '\n').map_or(self.text.len(), |n| at + n);
        let to = match key {
            "Backspace" | "Delete" => {
                let mut cut = self.selection();
                if cut.is_empty() {
                    cut = if key == "Backspace" { self.caret.saturating_sub(1)..self.caret } else { self.caret..(self.caret + 1).min(self.text.len()) };
                }
                self.text.drain(cut.clone());
                self.caret = cut.start;
                self.anchor = cut.start;
                return true;
            }
            "Enter" => return multiline && (self.type_in("\n", true, most) || true),
            "a" | "A" if all => {
                (self.anchor, self.caret) = (0, self.text.len());
                return true;
            }
            // Without Shift, a selection's arrow goes to its side first.
            "ArrowLeft" if !shift && !edge && self.caret != self.anchor => self.selection().start,
            "ArrowRight" if !shift && !edge && self.caret != self.anchor => self.selection().end,
            "ArrowLeft" if edge => line_start(self.caret),
            "ArrowRight" if edge => line_end(self.caret),
            "ArrowLeft" => self.caret.saturating_sub(1),
            "ArrowRight" => (self.caret + 1).min(self.text.len()),
            "Home" => line_start(self.caret),
            "End" => line_end(self.caret),
            // (The first line's up is its start; the last's down its end.)
            "ArrowUp" | "ArrowDown" => {
                let (start, end) = (line_start(self.caret), line_end(self.caret));
                let column = self.caret - start;
                match key {
                    "ArrowUp" if start == 0 => 0,
                    "ArrowUp" => (line_start(start - 1) + column).min(start - 1),
                    _ if end == self.text.len() => end,
                    _ => (end + 1 + column).min(line_end(end + 1)),
                }
            }
            _ => return false,
        };
        self.caret = to;
        if !shift {
            self.anchor = to;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Editing, CTRL, META, SHIFT};

    #[test]
    fn editing_types_selects_and_moves_as_rives_text_input() {
        let mut e = Editing::new("");
        assert!(e.type_in("hello", false, 0) && e.string() == "hello" && e.caret == 5);
        // (An empty paste takes nothing away.)
        e.anchor = 0;
        assert!(!e.type_in("", false, 0) && e.string() == "hello");
        e.anchor = 5;
        // Shift and the arrows select; typing replaces what is selected.
        assert!(e.key("ArrowLeft", SHIFT, META, false, 0) && e.key("ArrowLeft", SHIFT, META, false, 0));
        assert_eq!((e.selected(), e.selection()), ("lo".to_string(), 3..5));
        e.type_in("p!", false, 0);
        assert_eq!((e.string(), e.caret, e.anchor), ("help!".to_string(), 5, 5));
        // In one line a line break is a space, and Enter is not taken; no more than `most`.
        assert!(e.type_in("\r\nx", false, 0) && e.string() == "help! x");
        // (A line break as \r alone is one too; and \r\n takes one place under `most`.)
        let mut short = Editing::new("");
        assert!(short.type_in("a\rb", true, 0) && short.string() == "a\nb");
        let mut short = Editing::new("");
        assert!(short.type_in("\r\nx", true, 2) && short.string() == "\nx");
        // (A Backspace's or a tab's character a host passes on is no text.)
        assert!(short.type_in("\u{8}\ty", true, 0) && short.string() == "\nxy");
        assert!(!e.key("Enter", 0, META, false, 0));
        assert!(e.type_in("abcdef", false, 9) && e.string() == "help! xab" && !e.type_in("c", false, 9));
        // (At the most, what replaces a selection fits in its room.)
        e.anchor = 7;
        assert!(e.type_in("cd", false, 9) && e.string() == "help! xcd");
        // Backspace and Delete take the selection, or one character.
        assert!(e.key("a", META, META, false, 0) && e.selection() == (0..9));
        assert!(e.key("Backspace", 0, META, false, 0) && e.string().is_empty() && e.caret == 0);
        let mut e = Editing::new("one\ntwo\nthree");
        assert!(e.key("Delete", 0, META, true, 0) && e.string() == "ne\ntwo\nthree");
        // A selection's arrow goes to its side; Home and End to the line's ends.
        (e.anchor, e.caret) = (4, 6);
        assert!(e.key("ArrowLeft", 0, META, true, 0) && (e.caret, e.anchor) == (4, 4));
        assert!(e.key("End", 0, META, true, 0) && e.caret == 6 && e.key("Home", SHIFT, META, true, 0) && e.selection() == (3..6));
        // Up and down keep the column, held to a shorter line's end; Enter is a new line here.
        e.caret = 5;
        e.anchor = 5;
        assert!(e.key("ArrowDown", 0, META, true, 0) && e.caret == 9);
        assert!(e.key("ArrowUp", 0, META, true, 0) && e.key("ArrowUp", 0, META, true, 0) && e.caret == 2);
        assert!(e.key("ArrowUp", 0, META, true, 0) && e.caret == 0);
        assert!(e.key("Enter", 0, META, true, 0) && e.string() == "\nne\ntwo\nthree" && e.caret == 1);
        // Enter in many lines is taken where no more fit; Ctrl and an arrow is a step, not the
        // line's end (Meta's), though Ctrl is the system key (Windows) for all of it.
        let mut full = Editing::new("abc");
        assert!(full.key("Enter", 0, META, true, 3) && full.string() == "abc");
        (full.caret, full.anchor) = (1, 1);
        assert!(full.key("ArrowRight", CTRL, CTRL, true, 0) && full.caret == 2 && full.key("a", CTRL, CTRL, true, 0) && full.selection() == (0..3));
        // A key it does not know is left for what holds it.
        assert!(!e.key("Tab", 0, META, true, 0));
    }
}
