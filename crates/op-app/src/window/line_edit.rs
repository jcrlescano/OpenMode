//! A one-line text being edited: the text, a cursor (byte offset on a char
//! boundary) and an "all selected" flag. No GPUI here, so it is unit-tested;
//! the name field in the Profiles page draws it and feeds it keys.

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineEdit {
    pub text: String,
    /// Byte offset, always on a char boundary.
    pub cursor: usize,
    /// Everything selected (after Ctrl+A or a double-click): typing replaces it.
    pub all: bool,
    /// Longest text, in chars.
    pub max: usize,
}

impl LineEdit {
    /// Editing `text`, all selected (so typing replaces the old name).
    pub fn new(text: &str, max: usize) -> Self {
        Self {
            text: text.to_owned(),
            cursor: text.len(),
            all: true,
            max,
        }
    }

    fn take_selection(&mut self) {
        if self.all {
            self.text.clear();
            self.cursor = 0;
            self.all = false;
        }
    }

    /// Types `s` at the cursor (control characters and line breaks dropped).
    pub fn insert(&mut self, s: &str) {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        self.take_selection();
        let room = self.max.saturating_sub(self.text.chars().count());
        let clean: String = clean.chars().take(room).collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    pub fn backspace(&mut self) {
        if self.all {
            return self.take_selection();
        }
        if let Some(prev) = self.prev() {
            self.text.replace_range(prev..self.cursor, "");
            self.cursor = prev;
        }
    }

    pub fn delete(&mut self) {
        if self.all {
            return self.take_selection();
        }
        if let Some(next) = self.next() {
            self.text.replace_range(self.cursor..next, "");
        }
    }

    pub fn left(&mut self) {
        if std::mem::take(&mut self.all) {
            self.cursor = 0;
        } else if let Some(p) = self.prev() {
            self.cursor = p;
        }
    }

    pub fn right(&mut self) {
        if std::mem::take(&mut self.all) {
            self.cursor = self.text.len();
        } else if let Some(n) = self.next() {
            self.cursor = n;
        }
    }

    pub fn home(&mut self) {
        self.all = false;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.all = false;
        self.cursor = self.text.len();
    }

    pub fn select_all(&mut self) {
        self.all = true;
    }

    /// Puts the cursor at byte `index` (from a click), snapped to a char boundary.
    pub fn place(&mut self, index: usize) {
        self.all = false;
        let mut i = index.min(self.text.len());
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        self.cursor = i;
    }

    fn prev(&self) -> Option<usize> {
        self.text[..self.cursor]
            .char_indices()
            .last()
            .map(|(i, _)| i)
    }

    fn next(&self) -> Option<usize> {
        self.text[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_all_selected_and_typing_replaces() {
        let mut e = LineEdit::new("Profile 1", 40);
        e.insert("V");
        assert_eq!((e.text.as_str(), e.cursor, e.all), ("V", 1, false));
    }

    #[test]
    fn spaces_cursor_moves_and_edits_in_the_middle() {
        let mut e = LineEdit::new("", 40);
        for s in ["M", "y", " ", "g", "a", "m", "e"] {
            e.insert(s);
        }
        assert_eq!(e.text, "My game");
        e.home();
        e.right();
        e.right();
        e.insert(" new");
        assert_eq!(e.text, "My new game");
        e.end();
        e.backspace();
        assert_eq!(e.text, "My new gam");
        e.home();
        e.delete();
        assert_eq!(e.text, "y new gam");
        e.left(); // at the start already
        assert_eq!(e.cursor, 0);
    }

    #[test]
    fn select_all_then_backspace_clears() {
        let mut e = LineEdit::new("Work", 40);
        e.end();
        e.select_all();
        e.backspace();
        assert_eq!((e.text.as_str(), e.cursor), ("", 0));
    }

    #[test]
    fn clicks_snap_to_chars_and_paste_is_cleaned_and_capped() {
        let mut e = LineEdit::new("Café 2", 8);
        e.place(4); // inside "é" (bytes 3..5)
        assert_eq!(e.cursor, 3);
        e.place(99);
        assert_eq!(e.cursor, e.text.len());
        e.insert("line\nbreak");
        assert_eq!(e.text, "Café 2li", "capped at 8 chars, no line break");
    }

    #[test]
    fn arrows_collapse_a_selection() {
        let mut e = LineEdit::new("abc", 40);
        e.left();
        assert_eq!((e.cursor, e.all), (0, false));
        e.select_all();
        e.right();
        assert_eq!((e.cursor, e.all), (3, false));
    }
}
