use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ScreenKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    Space,
    Enter,
    Esc,
    CtrlC,
    Char(char),
    Resize(u16, u16),
    Other,
}

pub(crate) fn map(event: Event) -> ScreenKey {
    let key = match event {
        Event::Resize(width, height) => return ScreenKey::Resize(width, height),
        Event::Key(key) if key.kind != KeyEventKind::Release => key,
        _ => return ScreenKey::Other,
    };

    match key.modifiers.difference(KeyModifiers::SHIFT) {
        KeyModifiers::CONTROL if matches!(key.code, KeyCode::Char('c' | 'C')) => {
            return ScreenKey::CtrlC;
        }
        KeyModifiers::NONE => {}
        _ => return ScreenKey::Other,
    }

    match key.code {
        KeyCode::Up => ScreenKey::Up,
        KeyCode::Down => ScreenKey::Down,
        KeyCode::PageUp => ScreenKey::PageUp,
        KeyCode::PageDown => ScreenKey::PageDown,
        KeyCode::Home => ScreenKey::Home,
        KeyCode::End => ScreenKey::End,
        KeyCode::Char(' ') => ScreenKey::Space,
        KeyCode::Enter => ScreenKey::Enter,
        KeyCode::Esc => ScreenKey::Esc,
        KeyCode::Char(character) => ScreenKey::Char(character),
        _ => ScreenKey::Other,
    }
}
