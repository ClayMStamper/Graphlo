//! Keyboard shortcuts: Google Docs' own, wherever Graphlo has what they do.
//! The ones for text are carried out in `editor.rs`, the rest here.

use crate::app::{App, Dialog, Layout, Side};
use crate::backend::Backend;
use crate::editor::Editor;
use crate::{find::Find, paint};
use leptos::prelude::*;
use web_sys::KeyboardEvent;

/// A key with what is held down along with it.
pub struct Press {
    ctrl: bool,
    alt: bool,
    shift: bool,
    key: String,
}

impl Press {
    pub fn of(ev: &KeyboardEvent) -> Press {
        let (key, code) = (ev.key().to_lowercase(), ev.code());
        // By letter where there is one, so that every keyboard layout works.
        // Digits and Mac's Option change what the key types, so by its place.
        let key = if key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase() {
            key
        } else if let Some(k) = code.strip_prefix("Digit").or(code.strip_prefix("Key")) {
            k.to_lowercase()
        } else if key == " " {
            "space".into()
        } else {
            key
        };
        // AltGr counts as Ctrl and Alt on Windows, but it is for typing.
        let typing = ev.get_modifier_state("AltGraph");
        Press { ctrl: (ev.ctrl_key() || ev.meta_key()) && !typing, alt: ev.alt_key() && !typing, shift: ev.shift_key(), key }
    }

    /// Such as "ctrl alt m".
    pub fn combo(&self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.ctrl, "ctrl "), (self.alt, "alt "), (self.shift, "shift ")] {
            if on {
                out.push_str(name);
            }
        }
        out + &self.key
    }
}

pub fn listen(app: App, editor: Editor, find: Find) {
    // The first of two keys pressed while Ctrl and Alt are held.
    let first = StoredValue::new(None::<(String, f64)>);
    window_event_listener(leptos::ev::keydown, move |ev| {
        if ev.default_prevented() || app.dialog.get_untracked() != Dialog::None {
            return;
        }
        let press = Press::of(&ev);
        let combo = press.combo();
        let held = first.get_value().filter(|(_, t)| js_sys::Date::now() - t < 2000.0).map(|(k, _)| k);
        first.set_value(None);
        if let Some(second) = held.filter(|_| press.ctrl && press.alt) {
            match format!("{second} {}", press.key).as_str() {
                "n c" => step_comment(app, 1),
                "p c" => step_comment(app, -1),
                "e c" => crate::notes::focus(app),
                "u a" => editor.select_none(),
                "e i" => editor.select_list(false),
                "e o" => editor.select_list(true),
                _ => return,
            }
            return ev.prevent_default();
        }
        match combo.as_str() {
            "ctrl k" | "alt /" => app.dialog.set(Dialog::Search),
            "ctrl /" => app.dialog.set(Dialog::Shortcuts),
            "ctrl o" if app.backend.get_untracked() == Backend::Google => app.dialog.set(Dialog::OpenDoc),
            "ctrl s" => app.save_now(),
            "ctrl p" => {
                if app.layout.get_untracked() == Layout::Graph {
                    app.layout.set(Layout::Split);
                }
                paint::print_page();
            }
            "ctrl f" => find.open(false),
            "ctrl h" => find.open(true),
            "ctrl g" => find.step(1),
            "ctrl shift g" => find.step(-1),
            "ctrl shift f" => app.sidebar.update(|s| *s = !*s),
            "ctrl shift pagedown" => app.neighbour(1),
            "ctrl shift pageup" => app.neighbour(-1),
            "alt arrowleft" | "browserback" => app.travel(true),
            "alt arrowright" | "browserforward" => app.travel(false),
            "ctrl j" => toggle(app, Side::Chat),
            "ctrl alt shift a" => toggle(app, Side::Comments),
            "ctrl alt m" => editor.note(),
            "f2" => app.renaming.set(app.current.get_untracked()),
            "ctrl alt n" | "ctrl alt p" | "ctrl alt e" | "ctrl alt u" | "ctrl alt shift e" => {
                first.set_value(Some((press.key, js_sys::Date::now())));
            }
            _ => return,
        }
        ev.prevent_default();
    });

    // The two buttons on the side of a mouse.
    let side = |b: i16| match b {
        3 => Some(true),
        4 => Some(false),
        _ => None,
    };
    window_event_listener(leptos::ev::mousedown, move |ev| {
        if side(ev.button()).is_some() {
            ev.prevent_default();
        }
    });
    window_event_listener(leptos::ev::mouseup, move |ev| {
        if let Some(back) = side(ev.button()) {
            ev.prevent_default();
            if app.dialog.get_untracked() == Dialog::None {
                app.travel(back);
            }
        }
    });
}

pub fn toggle(app: App, side: Side) {
    app.side.update(|s| *s = if *s == Some(side) { None } else { Some(side) });
}

pub fn step_comment(app: App, by: isize) {
    let next = app.comments.with_untracked(|all| {
        let open: Vec<_> = all.iter().filter(|c| !c.resolved && c.place.is_some()).collect();
        let now = app.comment.get_untracked();
        let at = open.iter().position(|c| Some(&c.id) == now.as_ref());
        let n = open.len();
        let to = match at {
            Some(i) => i as isize + by,
            None if by > 0 => 0,
            None => -1,
        };
        (n > 0).then(|| open[to.rem_euclid(n as isize) as usize].clone())
    });
    if let Some(c) = next {
        app.side.set(Some(Side::Comments));
        app.show_comment(&c);
    }
}

/// What the list of shortcuts shows.
pub const LIST: [(&str, &[(&str, &str)]); 5] = [
    ("Text", &[
        ("Bold, italic, underline", "Ctrl B, I, U"),
        ("Strikethrough", "Alt Shift 5"),
        ("Superscript, subscript", "Ctrl . and Ctrl ,"),
        ("Small caps", "Ctrl Shift K"),
        ("Code", "Ctrl E"),
        ("Link", "Ctrl K"),
        ("Open the link", "Alt Enter"),
        ("Clear formatting", "Ctrl \\ or Ctrl Space"),
        ("Copy, paste formatting", "Ctrl Alt C, V"),
        ("Paste without formatting", "Ctrl Shift V"),
        ("Move an image", "Drag it, Esc to put it back"),
        ("Delete a selected image", "Delete"),
        ("Undo, redo", "Ctrl Z, Ctrl Shift Z"),
        ("Select none", "Ctrl Alt U A"),
    ]),
    ("Paragraphs", &[
        ("Heading 1 to 6", "Ctrl 1 to 6, also with Alt"),
        ("Normal text", "Ctrl Alt 0"),
        ("Align left, center, right, justify", "Ctrl Shift L, E, R, J"),
        ("Numbered, bulleted, checklist", "Ctrl Shift 7, 8, 9"),
        ("List level", "Tab, Shift Tab, Ctrl ] and ["),
        ("Move paragraph", "Ctrl Shift Up, Down"),
        ("Select list item, all at its level", "Ctrl Alt Shift E I, E O"),
    ]),
    ("Pages", &[
        ("Point at a page", "@ or [["),
        ("Find a page", "Alt /, or Ctrl K outside the text"),
        ("Back, forward", "Alt Left, Right, or the mouse's side buttons"),
        ("Next, previous page", "Ctrl Shift Page Down, Up"),
        ("Rename", "F2"),
        ("Open another doc", "Ctrl O"),
        ("Show or hide the sidebar", "Ctrl Shift F"),
    ]),
    ("Find and save", &[
        ("Find", "Ctrl F"),
        ("Find and replace", "Ctrl H"),
        ("Next, previous match", "Ctrl G, Ctrl Shift G"),
        ("Save now", "Ctrl S"),
        ("Print the page", "Ctrl P"),
        ("Zoom", "Ctrl +, -, 0"),
    ]),
    ("Comments and chat", &[
        ("Comment", "Ctrl Alt M"),
        ("Comments panel", "Ctrl Alt Shift A"),
        ("Next, previous comment", "Ctrl Alt N C, P C"),
        ("Go into the comment", "Ctrl Alt E C"),
        ("On a comment: reply, resolve, next, previous, leave", "R, E, J, K, U"),
        ("Chat", "Ctrl J"),
        ("This list", "Ctrl /"),
    ]),
];
