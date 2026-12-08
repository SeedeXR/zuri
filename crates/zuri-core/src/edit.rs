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

/// What a character is to a word, as Rive's `RawTextInput::Delineator`.
const LOWER: u8 = 1;
const UPPER: u8 = 2;
const SYMBOL: u8 = 4;
const UNDER: u8 = 8;
const SPACE: u8 = 16;
const WORD: u8 = LOWER | UPPER | UNDER;

/// The characters, the caret (before the character of that number) and the selection's other
/// end; and whether it is `obscured` (its words are then one run of bullets: none is told).
#[derive(Clone, Debug)]
pub struct Editing {
    pub text: Vec<char>,
    pub caret: usize,
    pub anchor: usize,
    pub obscured: bool,
}

impl Editing {
    /// Text set from outside: the caret at its start, nothing selected (as Rive's).
    pub fn new(text: &str) -> Self {
        Editing { text: text.chars().collect(), caret: 0, anchor: 0, obscured: false }
    }

    fn line_start(&self, at: usize) -> usize {
        self.text[..at].iter().rposition(|c| *c == '\n').map_or(0, |n| n + 1)
    }

    fn line_end(&self, at: usize) -> usize {
        self.text[at..].iter().position(|c| *c == '\n').map_or(self.text.len(), |n| at + n)
    }

    /// What the character at `at` is to a word (past the end: a space), as Rive's `classify`.
    fn class(&self, at: usize) -> u8 {
        let Some(&c) = self.text.get(at) else { return SPACE };
        match if self.obscured { '\u{2022}' } else { c } {
            c if c.is_whitespace() => SPACE,
            '_' => UNDER,
            '\0'..='/' | ':'..='@' | '['..='`' | '{'..='\u{7f}' => SYMBOL,
            'A'..='Z' => UPPER,
            _ => LOWER,
        }
    }

    /// From `at` a place at a time the way `dir` goes, to where the character passed is of
    /// `mask` (or an end): what that character is (Rive's `find`).
    fn find(&self, mask: u8, at: &mut usize, dir: isize) -> u8 {
        let mut last = 0;
        while let Some(next) = at.checked_add_signed(dir).filter(|next| *next <= self.text.len()) {
            *at = next;
            last = self.class(if dir < 0 { next.saturating_sub(1) } else { next });
            if last & mask != 0 {
                break;
            }
        }
        last
    }

    /// From `at` a word the way `dir` goes, past what is between (or, `sub`, to where its case
    /// changes too: `HTML|Parser`), as Rive's word and sub-word steps.
    fn word(&self, mut at: usize, dir: isize, sub: bool) -> usize {
        let mut class = self.class(if dir < 0 { at.saturating_sub(1) } else { at });
        if class == SPACE || class == UNDER {
            class = self.find(!class, &mut at, dir);
        }
        match class {
            LOWER if sub => {
                if self.find(!LOWER, &mut at, dir) == UPPER && dir < 0 {
                    at = at.saturating_sub(1);
                }
            }
            UPPER if sub => {
                let start = at;
                if self.find(!UPPER, &mut at, dir) == LOWER && dir > 0 {
                    at -= 1;
                    if at == start {
                        self.find(!LOWER, &mut at, dir);
                    }
                }
            }
            LOWER | UPPER => _ = self.find(!WORD, &mut at, dir),
            _ => _ = self.find(!class, &mut at, dir),
        }
        at
    }

    /// The word at the selection's start selected (from the one ending there where it is
    /// none), or the run of what else is there: a double press, as Rive's `selectWord`.
    pub fn select_word(&mut self) {
        let mut at = self.anchor;
        let mut class = self.class(at);
        if class & WORD == 0 && self.class(at.saturating_sub(1)) & WORD != 0 {
            at = at.saturating_sub(1);
            class = self.class(at);
        }
        if class & WORD != 0 {
            class = WORD;
        }
        let reach = |dir: isize| {
            let mut to = at;
            while let Some(next) = to.checked_add_signed(dir).filter(|next| *next < self.text.len() && self.class(*next) & !class == 0) {
                to = next;
            }
            to
        };
        (self.anchor, self.caret) = (reach(-1), (reach(1) + 1).min(self.text.len()));
    }

    /// The line at the selection's start selected: a triple press.
    pub fn select_line(&mut self) {
        (self.anchor, self.caret) = (self.line_start(self.anchor), self.line_end(self.anchor));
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
        let cut = self.selection();
        let room = if most == 0 { usize::MAX } else { most.saturating_sub(self.text.len() - cut.len()) };
        // (What else is a control character, a Backspace's or an Escape's a host passes on, is
        // not text.)
        let typed = typed.replace("\r\n", "\n").replace('\r', "\n");
        let chars: Vec<char> =
            typed.chars().filter(|c| *c == '\n' || !c.is_control()).map(|c| if c == '\n' && !multiline { ' ' } else { c }).take(room).collect();
        // (Nothing to type, an empty paste too, changes nothing: what is selected stays.)
        if chars.is_empty() {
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
            // With Alt a word (and Ctrl too, a part of one), from a selection's start leftwards.
            "ArrowLeft" if mods & ALT != 0 && !edge => self.word(if shift { self.caret } else { self.selection().start }, -1, mods & CTRL != 0),
            "ArrowRight" if mods & ALT != 0 && !edge => self.word(self.caret, 1, mods & CTRL != 0),
            // Without Shift, a selection's arrow goes to its side first.
            "ArrowLeft" if !shift && !edge && self.caret != self.anchor => self.selection().start,
            "ArrowRight" if !shift && !edge && self.caret != self.anchor => self.selection().end,
            "ArrowLeft" if edge => self.line_start(self.caret),
            "ArrowRight" if edge => self.line_end(self.caret),
            "ArrowLeft" => self.caret.saturating_sub(1),
            "ArrowRight" => (self.caret + 1).min(self.text.len()),
            "Home" => self.line_start(self.caret),
            "End" => self.line_end(self.caret),
            // (The first line's up is its start; the last's down its end.)
            "ArrowUp" | "ArrowDown" => {
                let (start, end) = (self.line_start(self.caret), self.line_end(self.caret));
                let column = self.caret - start;
                match key {
                    "ArrowUp" if start == 0 => 0,
                    "ArrowUp" => (self.line_start(start - 1) + column).min(start - 1),
                    _ if end == self.text.len() => end,
                    _ => (end + 1 + column).min(self.line_end(end + 1)),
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
    use super::{Editing, ALT, CTRL, META, SHIFT};

    #[test]
    fn words_go_by_alt_and_by_a_double_press_as_rives() {
        let mut e = Editing::new("say  helloWorld, HTMLParser_x");
        let right = |e: &mut Editing, mods: u8| {
            e.key("ArrowRight", mods, META, false, 0);
            e.caret
        };
        // Alt: to a word's end, past what is between; a symbol is a word of its own; `_` is in one.
        let steps: Vec<usize> = (0..4).map(|_| right(&mut e, ALT)).collect();
        assert_eq!(steps, [3, 15, 16, 29]);
        assert!(e.key("ArrowLeft", ALT, META, false, 0) && e.caret == 17);
        // Alt and Ctrl: where the case changes too (`HTML|Parser`, `Parser|_x`, `hello|World`).
        assert_eq!((right(&mut e, ALT | CTRL), right(&mut e, ALT | CTRL)), (21, 27));
        (e.caret, e.anchor) = (15, 15);
        assert!(e.key("ArrowLeft", ALT | CTRL, META, false, 0) && e.caret == 10);
        // With Shift it selects; without, leftwards it goes from a selection's start.
        (e.caret, e.anchor) = (0, 0);
        assert!(e.key("ArrowRight", ALT | SHIFT, META, false, 0) && e.selection() == (0..3));
        (e.anchor, e.caret) = (5, 15);
        assert!(e.key("ArrowLeft", ALT, META, false, 0) && (e.caret, e.anchor) == (0, 0));
        // A double press: the word there, the one ending there, or the run of spaces.
        let word = |e: &mut Editing, at: usize| {
            (e.anchor, e.caret) = (at, at);
            e.select_word();
            e.selection()
        };
        assert_eq!([word(&mut e, 7), word(&mut e, 15), word(&mut e, 3), word(&mut e, 4)], [5..15, 5..15, 0..3, 3..5]);
        // Obscured, it is one run of bullets: nothing of its words is told.
        e.obscured = true;
        assert_eq!(word(&mut e, 7), 0..29);
        assert!(e.key("ArrowLeft", ALT, META, false, 0) && e.caret == 0 && right(&mut e, ALT) == 29);
        // A triple press: the line.
        let mut lines = Editing::new("one\ntwo\nthree");
        lines.anchor = 5;
        lines.select_line();
        assert_eq!(lines.selection(), 4..7);
    }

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
