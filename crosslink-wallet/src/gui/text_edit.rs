//! The text and selection of a text box, and every way a key or the pointer changes them.
//! No drawing, no clipboard and no clock: `Context::textbox` in `ui.rs` brings those.

use super::keys::*;
use unicode_segmentation::GraphemeCursor;

/// The longest text a box takes, in bytes. A unified address with every receiver is under 600.
pub const MAX_TEXT: usize = 4096;
/// How many steps can be undone.
const MAX_STEPS: usize = 256;

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Platform { Windows, Mac, Linux }

pub const PLATFORM: Platform = if cfg!(target_os = "windows") {
    Platform::Windows
} else if cfg!(target_os = "macos") {
    Platform::Mac
} else {
    Platform::Linux
};

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    /// Command on macOS.
    pub meta: bool,
}

/// What a text box is sent, in the order it happened.
#[derive(Debug, Copy, Clone, PartialEq)]
pub enum TextInput { Key(u32, Mods), Char(char), Copy, Cut, Paste }

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Motion { CharLeft, CharRight, WordLeft, WordRight, LineStart, LineEnd, Up, Down, TextStart, TextEnd }

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Action {
    Move { to: Motion, extend: bool },
    /// Deletes the selection or, with none, from the caret to there.
    Delete(Motion),
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

/// What a key does to text on each platform. Copy, cut and paste by letter arrive as
/// `TextInput`s of their own, since softer_gui reads those letters by keyboard layout.
pub fn key_action(platform: Platform, key: u32, mods: Mods) -> Option<Action> {
    use Action::*;
    use Motion::*;
    let Mods { shift, ctrl, alt, meta } = mods;
    let go = |to| Some(Move { to, extend: shift });

    if platform == Platform::Mac {
        if meta {
            return match key {
                KEY_LEFT => go(LineStart),
                KEY_RIGHT => go(LineEnd),
                KEY_UP => go(TextStart),
                KEY_DOWN => go(TextEnd),
                KEY_BACKSPACE => Some(Delete(LineStart)),
                KEY_A => Some(SelectAll),
                KEY_Z => Some(if shift { Redo } else { Undo }),
                _ => None,
            };
        }
        if ctrl {
            return match key {
                KEY_A => go(LineStart),
                KEY_E => go(LineEnd),
                KEY_B => go(CharLeft),
                KEY_F => go(CharRight),
                KEY_H => Some(Delete(CharLeft)),
                KEY_D => Some(Delete(CharRight)),
                KEY_K => Some(Delete(LineEnd)),
                _ => None,
            };
        }
    } else {
        // Ctrl+Alt is AltGr, which types characters.
        if meta || ctrl && alt { return None; }
        if ctrl {
            return match key {
                KEY_HOME => go(TextStart),
                KEY_END => go(TextEnd),
                KEY_LEFT => go(WordLeft),
                KEY_RIGHT => go(WordRight),
                KEY_BACKSPACE => Some(Delete(WordLeft)),
                KEY_DELETE => Some(Delete(WordRight)),
                KEY_INSERT => Some(Copy),
                KEY_A => Some(SelectAll),
                KEY_Z => Some(if shift { Redo } else { Undo }),
                KEY_Y => Some(Redo),
                _ => None,
            };
        }
        if alt { return None; }
        if shift && key == KEY_DELETE { return Some(Cut); }
        if shift && key == KEY_INSERT { return Some(Paste); }
    }

    let word = alt;
    match key {
        KEY_LEFT => go(if word { WordLeft } else { CharLeft }),
        KEY_RIGHT => go(if word { WordRight } else { CharRight }),
        KEY_BACKSPACE => Some(Delete(if word { WordLeft } else { CharLeft })),
        KEY_DELETE => Some(Delete(if word { WordRight } else { CharRight })),
        KEY_UP => go(Up),
        KEY_DOWN => go(Down),
        KEY_HOME => go(LineStart),
        KEY_END => go(LineEnd),
        _ => None,
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum StepKind { Typing, Backspace, Delete, Other }

/// One step of undo: `removed` was at `at`, and `inserted` took its place.
#[derive(Debug, Clone, PartialEq)]
struct Step {
    kind: StepKind,
    at: usize,
    removed: String,
    inserted: String,
    /// The anchor and caret on each side of the step.
    before: (usize, usize),
    after: (usize, usize),
}

/// `anchor` and `caret` are byte offsets, always between two whole characters as a reader
/// counts them, so an accent or a joined emoji is never cut from what it belongs to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextEdit {
    pub text: String,
    pub anchor: usize,
    pub caret: usize,
    /// A secret can be pasted in, but is not copied out and leaves no undo history.
    pub secret: bool,
    steps: Vec<Step>,
    /// How many of `steps` are in the text; the rest can be redone.
    done: usize,
    /// The last step still takes the next character typed or deleted.
    open: bool,
}

// Characters as a reader counts them: an accent or a joined emoji is one with what it belongs to.
// All that is asked of `unicode_segmentation` is asked in these three.
fn is_boundary(text: &str, at: usize) -> bool {
    text.is_char_boundary(at) && GraphemeCursor::new(at, text.len(), true).is_boundary(text, 0) == Ok(true)
}

fn next_boundary(text: &str, at: usize) -> usize {
    GraphemeCursor::new(at, text.len(), true).next_boundary(text, 0).ok().flatten().unwrap_or(text.len())
}

fn prev_boundary(text: &str, at: usize) -> usize {
    GraphemeCursor::new(at, text.len(), true).prev_boundary(text, 0).ok().flatten().unwrap_or(0)
}

#[derive(PartialEq, Clone, Copy)]
enum Class { Space, Word, Mark }

/// What the first character of `text` is to word motion.
fn class(text: &str) -> Class {
    match text.chars().next() {
        Some(c) if c.is_whitespace() => Class::Space,
        Some(c) if c.is_alphanumeric() || c == '_' => Class::Word,
        _ => Class::Mark,
    }
}

impl TextEdit {
    /// Replaces the text from outside the box, which undo does not reach back past.
    pub fn set_text(&mut self, text: &str) {
        if self.text == text { return; }
        *self = TextEdit { text: text.to_string(), anchor: self.anchor, caret: self.caret, secret: self.secret, ..Default::default() };
        self.anchor = self.snap(self.anchor);
        self.caret = self.snap(self.caret);
    }

    pub fn range(&self) -> (usize, usize) { (self.anchor.min(self.caret), self.anchor.max(self.caret)) }

    /// The text to copy, if any may be.
    pub fn selected(&self) -> Option<&str> {
        let (lo, hi) = self.range();
        (lo < hi && !self.secret).then(|| &self.text[lo..hi])
    }

    pub fn select(&mut self, anchor: usize, caret: usize) {
        self.anchor = anchor;
        self.caret = caret;
        self.open = false;
    }

    pub fn select_all(&mut self) { self.select(0, self.text.len()); }

    /// The nearest place at or after `at` where the caret may stand.
    pub fn snap(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) { at += 1; }
        if is_boundary(&self.text, at) { at } else { self.next(at) }
    }

    /// The end of the character at `at`.
    pub fn next(&self, at: usize) -> usize { next_boundary(&self.text, at) }
    fn prev(&self, at: usize) -> usize { prev_boundary(&self.text, at) }

    fn skip_right(&self, mut at: usize, skip: impl Fn(Class) -> bool) -> usize {
        while at < self.text.len() && skip(class(&self.text[at..])) { at = self.next(at); }
        at
    }

    fn skip_left(&self, mut at: usize, skip: impl Fn(Class) -> bool) -> usize {
        while at > 0 && skip(class(&self.text[self.prev(at)..])) { at = self.prev(at); }
        at
    }

    /// Windows stops at the start of each word and each run of punctuation. The others stop at
    /// a word's far side and pass over punctuation.
    fn word_right(&self, platform: Platform) -> usize {
        if platform == Platform::Windows {
            let here = class(&self.text[self.caret..]);
            let past = if here == Class::Space { self.caret } else { self.skip_right(self.caret, |c| c == here) };
            self.skip_right(past, |c| c == Class::Space)
        } else {
            let word = self.skip_right(self.caret, |c| c != Class::Word);
            self.skip_right(word, |c| c == Class::Word)
        }
    }

    fn word_left(&self, platform: Platform) -> usize {
        if platform == Platform::Windows {
            let end = self.skip_left(self.caret, |c| c == Class::Space);
            let there = class(&self.text[self.prev(end)..]);
            self.skip_left(end, |c| c == there)
        } else {
            let end = self.skip_left(self.caret, |c| c != Class::Word);
            self.skip_left(end, |c| c == Class::Word)
        }
    }

    /// The word, gap or run of punctuation that holds the character at `at`.
    pub fn word_at(&self, at: usize) -> (usize, usize) {
        if self.text.is_empty() { return (0, 0); }
        let at = if at >= self.text.len() { self.prev(self.text.len()) } else { at };
        let here = class(&self.text[at..]);
        (self.skip_left(at, |c| c == here), self.skip_right(at, |c| c == here))
    }

    /// `line` is the start and end of the line the caret is on. Up and Down are here for a box
    /// of one line, and for the first and last line of a taller one.
    fn target(&self, to: Motion, platform: Platform, line: (usize, usize)) -> usize {
        match to {
            Motion::CharLeft => self.prev(self.caret),
            Motion::CharRight => self.next(self.caret),
            Motion::WordLeft => self.word_left(platform),
            Motion::WordRight => self.word_right(platform),
            Motion::LineStart => self.snap(line.0),
            Motion::LineEnd => self.snap(line.1),
            Motion::Up | Motion::TextStart => 0,
            Motion::Down | Motion::TextEnd => self.text.len(),
        }
    }

    pub fn move_caret(&mut self, to: Motion, extend: bool, platform: Platform, line: (usize, usize)) {
        let (lo, hi) = self.range();
        let target = match to {
            Motion::CharLeft if lo < hi && !extend => lo,
            Motion::CharRight if lo < hi && !extend => hi,
            _ => self.target(to, platform, line),
        };
        self.select(if extend { self.anchor } else { target }, target);
    }

    pub fn delete(&mut self, to: Motion, platform: Platform, line: (usize, usize)) {
        let (lo, hi) = self.range();
        if lo < hi { return self.replace(lo, hi, "", StepKind::Other); }
        let target = self.target(to, platform, line);
        let kind = match to {
            Motion::CharLeft => StepKind::Backspace,
            Motion::CharRight => StepKind::Delete,
            _ => StepKind::Other,
        };
        self.replace(self.caret.min(target), self.caret.max(target), "", kind);
    }

    pub fn type_char(&mut self, c: char) {
        if c.is_control() { return; }
        let (lo, hi) = self.range();
        self.replace(lo, hi, c.encode_utf8(&mut [0; 4]), StepKind::Typing);
    }

    /// Puts `text` in place of the selection as one step. The boxes hold one paragraph, so a
    /// line break inside it becomes a space and those at its ends go.
    pub fn paste(&mut self, text: &str) {
        let text = text.trim_matches(['\r', '\n']).replace("\r\n", "\n");
        let line: String = text.chars()
            .map(|c| if matches!(c, '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}') { ' ' } else { c })
            .filter(|c| !c.is_control())
            .collect();
        let (lo, hi) = self.range();
        if !line.is_empty() { self.replace(lo, hi, &line, StepKind::Other); }
    }

    fn replace(&mut self, lo: usize, hi: usize, new: &str, kind: StepKind) {
        let room = MAX_TEXT.saturating_sub(self.text.len() - (hi - lo));
        let mut fits = new.len().min(room);
        while !is_boundary(new, fits) { fits -= 1; }
        if fits == 0 && !new.is_empty() || lo == hi && new.is_empty() { return; }
        let new = &new[..fits];
        if self.text[lo..hi] == *new { return self.select(hi, hi); }

        let before = (self.anchor, self.caret);
        let removed = self.text[lo..hi].to_string();
        self.text.replace_range(lo..hi, new);
        self.caret = self.snap(lo + new.len());
        self.anchor = self.caret;
        if self.secret { return; }

        self.steps.truncate(self.done);
        let last = self.steps.last_mut().filter(|last| self.open && last.kind == kind && last.after == before);
        let joined = match (last, kind) {
            // A new word typed is a new step.
            (Some(last), StepKind::Typing) if lo == last.at + last.inserted.len()
                && !(last.inserted.ends_with(char::is_whitespace) && !new.starts_with(char::is_whitespace)) => {
                last.inserted.push_str(new);
                Some(last)
            }
            (Some(last), StepKind::Backspace) if hi == last.at => {
                last.removed.insert_str(0, &removed);
                last.at = lo;
                Some(last)
            }
            (Some(last), StepKind::Delete) if lo == last.at => {
                last.removed.push_str(&removed);
                Some(last)
            }
            _ => None,
        };
        let after = (self.anchor, self.caret);
        if let Some(last) = joined {
            last.after = after;
        } else {
            if self.steps.len() == MAX_STEPS { self.steps.remove(0); }
            self.steps.push(Step { kind, at: lo, removed, inserted: new.to_string(), before, after });
            self.done = self.steps.len();
        }
        self.open = kind != StepKind::Other;
    }

    pub fn can_undo(&self) -> bool { self.done > 0 }
    pub fn can_redo(&self) -> bool { self.done < self.steps.len() }

    pub fn undo(&mut self) {
        self.open = false;
        if self.done == 0 { return; }
        self.done -= 1;
        let step = &self.steps[self.done];
        self.text.replace_range(step.at..step.at + step.inserted.len(), &step.removed);
        (self.anchor, self.caret) = step.before;
    }

    pub fn redo(&mut self) {
        self.open = false;
        let Some(step) = self.steps.get(self.done) else { return };
        self.text.replace_range(step.at..step.at + step.removed.len(), &step.inserted);
        (self.anchor, self.caret) = step.after;
        self.done += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{RngExt, SeedableRng};
    use rand_chacha::ChaCha20Rng;
    use unicode_segmentation::UnicodeSegmentation;

    /// A character from a random corner of Unicode, or a piece that joins to its neighbours.
    fn random_text(rng: &mut ChaCha20Rng, most: usize) -> String {
        const PIECES: [&str; 26] = ["a", "B", "7", "_", " ", "  ", ".", ",", "-", "\u{301}", "\u{200d}", "👩", "👩\u{200d}👩\u{200d}👧", "🇫", "🇷", "👍", "\u{1f3fd}",
            "\u{fe0f}", "ש", "ل", "한", "\u{1112}", "\u{1161}", "漢", "\r\n", "\u{d7ff}\u{e000}"];
        let mut out = String::new();
        for _ in 0..rng.random_range(0..=most) {
            match rng.random_range(0..8) {
                0 => out.extend(char::from_u32(rng.random_range(0..0x110000))),
                1 => out.push(char::from(rng.random_range(0..128u8))),
                _ => out.push_str(PIECES[rng.random_range(0..PIECES.len())]),
            }
        }
        out
    }

    type State = (String, usize, usize);
    fn state(e: &TextEdit) -> State { (e.text.clone(), e.anchor, e.caret) }

    /// Random keys, text, pastes and presses on random text, held against a history that keeps
    /// the whole text at every step. `TEXT_EDIT_FUZZ_SEED` replays a run.
    #[test]
    fn fuzz_text_edit() {
        let seed: u64 = std::env::var("TEXT_EDIT_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(rand::random);
        println!("fuzz_text_edit TEXT_EDIT_FUZZ_SEED={seed}");
        let mut rng = ChaCha20Rng::seed_from_u64(seed);
        const KEYS: [u32; 20] = [KEY_LEFT, KEY_RIGHT, KEY_UP, KEY_DOWN, KEY_HOME, KEY_END, KEY_BACKSPACE, KEY_DELETE, KEY_BACKSPACE, KEY_DELETE,
            KEY_A, KEY_Z, KEY_Z, KEY_Y, KEY_E, KEY_B, KEY_F, KEY_H, KEY_D, KEY_K];
        let (mut ops, mut edits, mut joins, mut undone) = (0u64, 0u64, 0u64, 0u64);

        for _ in 0..4000 {
            let platform = [Platform::Windows, Platform::Mac, Platform::Linux][rng.random_range(0..3)];
            let long = rng.random_ratio(1, 40);
            let mut e = TextEdit { secret: rng.random_ratio(1, 8), ..Default::default() };
            e.set_text(&random_text(&mut rng, if long { 3000 } else { 12 }));
            let longest = MAX_TEXT.max(e.text.len());
            // The state before each step, then the state after the last of them.
            let mut before: Vec<State> = Vec::new();
            let mut after: Vec<State> = Vec::new();
            let mut done = 0;

            for _ in 0..rng.random_range(1..if long { 400 } else { 120 }) {
                ops += 1;
                let was = state(&e);
                let (mut undo, mut redo) = (false, false);
                let line = { let (a, b) = (rng.random_range(0..=e.text.len() + 3), rng.random_range(0..=e.text.len() + 3)); (a.min(b), a.max(b)) };
                match rng.random_range(0..12) {
                    0..4 => for c in random_text(&mut rng, 1).chars().take(1) { e.type_char(c); },
                    4 => { let text = random_text(&mut rng, if long { 2000 } else { 6 }); e.paste(&text); }
                    5 => { let (a, b) = (rng.random_range(0..=e.text.len()), rng.random_range(0..=e.text.len())); e.select(e.snap(a), e.snap(b)); }
                    6 => { let at = rng.random_range(0..=e.text.len()); let (a, b) = e.word_at(e.snap(at)); assert!(a <= b && (a < b || e.text.is_empty())); e.select(a, b); }
                    n => {
                        let bits: u8 = if rng.random_bool(0.4) { 0 } else { rng.random_range(0..16) };
                        let key = KEYS[rng.random_range(0..KEYS.len())];
                        let mods = Mods { shift: bits & 1 != 0, ctrl: bits & 2 != 0 || n == 11, alt: bits & 4 != 0, meta: bits & 8 != 0 };
                        match key_action(platform, key, mods) {
                            Some(Action::Move { to, extend }) => {
                                e.move_caret(to, extend, platform, line);
                                assert_eq!(e.anchor, if extend { was.1 } else { e.caret });
                                match to {
                                    Motion::WordRight | Motion::CharRight => assert!(e.caret > was.2 || e.caret == was.0.len() || was.1 != was.2),
                                    Motion::WordLeft | Motion::CharLeft => assert!(e.caret < was.2 || e.caret == 0 || was.1 != was.2),
                                    _ => {}
                                }
                            }
                            Some(Action::Delete(to)) => { e.delete(to, platform, line); assert!(e.text.len() <= was.0.len()); }
                            Some(Action::SelectAll) => e.select_all(),
                            Some(Action::Undo) => { undo = true; e.undo(); }
                            Some(Action::Redo) => { redo = true; e.redo(); }
                            Some(Action::Cut) => if e.selected().is_some() { e.delete(Motion::CharLeft, platform, line); },
                            Some(Action::Copy | Action::Paste) | None => {}
                        }
                    }
                }

                for at in [e.anchor, e.caret] {
                    assert!(at == e.text.len() || e.text.graphemes(true).scan(0, |end, g| { *end += g.len(); Some(*end) }).any(|end| end == at) || at == 0, "{at} is inside a character of {:?}", e.text);
                }
                assert!(e.text.len() <= longest);
                if e.secret {
                    assert!(e.steps.is_empty() && e.selected().is_none());
                    continue;
                }
                if undo {
                    if done > 0 { done -= 1; assert_eq!(state(&e), before[done]); undone += 1; } else { assert_eq!(state(&e), was); }
                } else if redo {
                    if done < after.len() { assert_eq!(state(&e), after[done]); done += 1; } else { assert_eq!(state(&e), was); }
                } else if e.text != was.0 {
                    edits += 1;
                    before.truncate(done);
                    after.truncate(done);
                    // Undoing it leads back to where it began or, joined to the step before, to where that did.
                    let mut back = e.clone();
                    back.undo();
                    if state(&back) == was {
                        before.push(was);
                        after.push(state(&e));
                        if before.len() > MAX_STEPS { before.remove(0); after.remove(0); }
                    } else {
                        assert_eq!(Some(&state(&back)), before.last());
                        joins += 1;
                        *after.last_mut().unwrap() = state(&e);
                    }
                    done = before.len();
                }
                assert_eq!((e.done, e.steps.len()), (done, before.len()));
            }

            // All the way back, all the way forward.
            while done > 0 { done -= 1; e.undo(); assert_eq!(state(&e), before[done]); }
            for want in &after { e.redo(); assert_eq!(state(&e), *want); }
        }
        println!("fuzz_text_edit: {ops} operations, {edits} edits, {joins} joined to the step before, {undone} undone");
        assert!(joins > 0 && undone > 0);
    }
}
