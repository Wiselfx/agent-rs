use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

#[derive(Clone, Default)]
pub struct Input {
    pub chars: Vec<char>,
    pub cursor: usize,
}

impl Input {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    pub fn set_text(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }

    pub fn clear(&mut self) {
        self.chars.clear();
        self.cursor = 0;
    }

    pub(super) fn insert(&mut self, ch: char) {
        self.chars.insert(self.cursor, ch);
        self.cursor += 1;
    }

    pub(super) fn insert_str(&mut self, text: &str) {
        for ch in text.chars() {
            self.insert(ch);
        }
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }

    pub(super) fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }

    fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }
}

impl From<&str> for Input {
    fn from(text: &str) -> Self {
        let mut input = Self::default();
        input.set_text(text);
        input
    }
}

pub(super) fn insert_login_text(input: &mut Input, text: &str) {
    for ch in text.chars().filter(|ch| !matches!(*ch, '\r' | '\n')) {
        input.insert(ch);
    }
}

pub(super) enum Edit {
    Changed,
    Submit,
    Newline,
    Complete,
    CompleteBack,
    Up,
    Down,
    Cancel,
    Interrupt,
    Eof,
    Ignored,
}

pub(super) fn edit_input(input: &mut Input, key: KeyEvent) -> Edit {
    if key.kind == KeyEventKind::Release {
        return Edit::Ignored;
    }
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('c') if control => Edit::Interrupt,
        KeyCode::Char('d') if control => Edit::Eof,
        KeyCode::Char('j') if control => Edit::Newline,
        KeyCode::Enter if alt => Edit::Newline,
        KeyCode::Enter => Edit::Submit,
        KeyCode::Tab => Edit::Complete,
        KeyCode::BackTab => Edit::CompleteBack,
        KeyCode::Esc => Edit::Cancel,
        KeyCode::Up => Edit::Up,
        KeyCode::Down => Edit::Down,
        KeyCode::Left => {
            input.left();
            Edit::Changed
        }
        KeyCode::Right => {
            input.right();
            Edit::Changed
        }
        KeyCode::Home => {
            input.cursor = 0;
            Edit::Changed
        }
        KeyCode::End => {
            input.cursor = input.chars.len();
            Edit::Changed
        }
        KeyCode::Backspace => {
            input.backspace();
            Edit::Changed
        }
        KeyCode::Delete => {
            input.delete();
            Edit::Changed
        }
        KeyCode::Char(ch) if !control && !alt => {
            input.insert(ch);
            Edit::Changed
        }
        _ => Edit::Ignored,
    }
}
