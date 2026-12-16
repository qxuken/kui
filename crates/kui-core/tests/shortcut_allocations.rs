//! Menu declarations can be read every frame. Parsing should only borrow.
use kui_core::{Accel, Platform, input::KeyCode};
use std::hint::black_box;

#[path = "support/allocations.rs"]
mod allocations;
use allocations::requests;

#[test]
fn parsing_shortcuts_never_allocates() {
    for platform in Platform::ALL {
        for (token, expected) in [
            ("MoD+ShIfT+A", Some(KeyCode::Char('a'))),
            ("⌥⌘⌫", Some(KeyCode::Backspace)),
            ("⌘ß", Some(KeyCode::Char('ß'))),
            ("Ctrl+Page Up", Some(KeyCode::PageUp)),
            ("CMDOrCtrl+PaGeDoWn", Some(KeyCode::PageDown)),
            ("Option+F35", Some(KeyCode::F(35))),
            ("ctrl+capslock", None),
            ("mod+unrecognized key", None),
            ("mod+s+s", None),
        ] {
            let before = requests();
            let result = black_box(Accel::parse_on(black_box(token), platform));
            let requests = requests() - before;
            assert_eq!(result.map(|a| a.code), expected, "{token}");
            assert_eq!(requests, 0, "{token}");
        }
    }
    // The binding API keeps exact wire names.
    assert_eq!(KeyCode::from_name("PageDown"), None);
    assert_eq!(KeyCode::from_name("F35"), None);
    assert_eq!(KeyCode::from_name("A"), Some(KeyCode::Char('A')));
}
