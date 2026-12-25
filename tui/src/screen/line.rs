// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A line of text that the user types.

/// Text with a cursor in it. It never holds control characters or invisible ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    text: String,
    /// In bytes, always between two characters.
    cursor: usize,
}

impl Line {
    /// The cursor is at the end.
    pub fn new(text: &str) -> Self {
        let mut line = Self::default();
        line.insert(text);
        line
    }

    /// The cursor is before the extension, which mostly stays.
    pub fn for_file_name(name: &str) -> Self {
        let mut line = Self::new(name);
        if let Some(dot) = line.text.rfind('.').filter(|dot| *dot > 0) {
            line.cursor = dot;
        }
        line
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// What is before the cursor, and what follows.
    pub fn parts(&self) -> (&str, &str) {
        self.text.split_at(self.cursor)
    }

    pub fn insert(&mut self, text: &str) {
        for c in text.chars().filter(|c| !crate::text::is_unsafe(*c)) {
            self.text.insert(self.cursor, c);
            self.cursor += c.len_utf8();
        }
    }

    pub fn left(&mut self) {
        let before = self.parts().0.chars().next_back();
        self.cursor -= before.map_or(0, char::len_utf8);
    }

    pub fn right(&mut self) {
        let after = self.parts().1.chars().next();
        self.cursor += after.map_or(0, char::len_utf8);
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.left();
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cursor_stays_between_characters() {
        let mut line = Line::for_file_name("写真.tar.gz");
        assert_eq!(line.parts(), ("写真.tar", ".gz"));
        for _ in 0..20 {
            line.left();
        }
        line.right();
        line.delete();
        assert_eq!(line.parts(), ("写", ".tar.gz"));
        line.backspace();
        line.backspace();
        line.insert("é\x1b\u{202e}");
        assert_eq!(line.parts(), ("é", ".tar.gz"));
        line.end();
        line.delete();
        line.right();
        line.backspace();
        assert_eq!(line.text(), "é.tar.g");
        assert_eq!(Line::for_file_name(".hidden").parts(), (".hidden", ""));
    }
}
