//! Keyboard events as winit sends them.

use iced::Event;
use iced::advanced::input_method;
use iced::keyboard::{self, Key, Location, Modifiers, key};

pub fn key(key: Key, modifiers: Modifiers) -> Event {
    let text = match &key {
        Key::Character(c) => Some(c.clone()),
        Key::Named(key::Named::Space) => Some(" ".into()),
        Key::Named(key::Named::Enter) => Some("\r".into()),
        _ => None,
    };
    let code = match key.as_ref() {
        Key::Character(c) => c.chars().next().and_then(code),
        Key::Named(key::Named::Enter) => Some(key::Code::Enter),
        _ => None,
    };
    let modified_key = match &key {
        Key::Character(c) if modifiers.shift() => Key::Character(c.to_uppercase().into()),
        key => key.clone(),
    };
    Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modified_key,
        physical_key: code.map_or(
            key::Physical::Unidentified(key::NativeCode::Unidentified),
            key::Physical::Code,
        ),
        location: Location::Standard,
        modifiers,
        text,
        repeat: false,
    })
}

pub fn character(c: char) -> Event {
    if c == ' ' {
        return key(Key::Named(key::Named::Space), Modifiers::empty());
    }
    key(Key::Character(c.to_string().into()), Modifiers::empty())
}

pub fn command(c: char) -> Event {
    key(Key::Character(c.to_string().into()), Modifiers::COMMAND)
}

pub fn named(name: key::Named) -> Event {
    key(Key::Named(name), Modifiers::empty())
}

pub fn ime(event: input_method::Event) -> Event {
    Event::InputMethod(event)
}

fn code(c: char) -> Option<key::Code> {
    use key::Code as C;
    Some(match c {
        'a' => C::KeyA,
        'b' => C::KeyB,
        'c' => C::KeyC,
        'd' => C::KeyD,
        'e' => C::KeyE,
        'f' => C::KeyF,
        'g' => C::KeyG,
        'h' => C::KeyH,
        'j' => C::KeyJ,
        'k' => C::KeyK,
        'l' => C::KeyL,
        'n' => C::KeyN,
        'p' => C::KeyP,
        's' => C::KeyS,
        't' => C::KeyT,
        'v' => C::KeyV,
        'w' => C::KeyW,
        'x' => C::KeyX,
        'y' => C::KeyY,
        'z' => C::KeyZ,
        '/' => C::Slash,
        '.' => C::Period,
        _ => return None,
    })
}
