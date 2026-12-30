//! Find and replace in the page on screen.

use crate::app::App;
use crate::editor::Editor;
use graphlo_core::doc::{Cell, Doc};
use leptos::html::Input;
use leptos::prelude::*;

/// Past this many, nobody goes through them one by one.
const MOST: usize = 2000;

#[derive(Clone, Copy)]
pub struct Find {
    app: App,
    editor: Editor,
    shown: RwSignal<bool>,
    replacing: RwSignal<bool>,
    words: RwSignal<String>,
    with: RwSignal<String>,
    hits: RwSignal<Vec<(usize, usize)>>,
    at: RwSignal<usize>,
    input: NodeRef<Input>,
}

fn search(doc: &Doc, words: &str) -> Vec<(usize, usize)> {
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let words: Vec<char> = words.chars().map(low).collect();
    let text: Vec<Option<char>> =
        doc.cells().iter().map(|c| if let Cell::Ch(c, _) = c { Some(low(*c)) } else { None }).collect();
    let mut out = vec![];
    let mut i = 0;
    while !words.is_empty() && i + words.len() <= text.len() && out.len() < MOST {
        if text[i..i + words.len()].iter().zip(&words).all(|(a, b)| *a == Some(*b)) {
            out.push((i, i + words.len()));
            i += words.len();
        } else {
            i += 1;
        }
    }
    out
}

impl Find {
    pub fn new(app: App, editor: Editor) -> Find {
        Find {
            app,
            editor,
            shown: RwSignal::new(false),
            replacing: RwSignal::new(false),
            words: RwSignal::new(String::new()),
            with: RwSignal::new(String::new()),
            hits: RwSignal::new(vec![]),
            at: RwSignal::new(0),
            input: NodeRef::new(),
        }
    }

    pub fn open(self, replace: bool) {
        let picked = self.app.picked.get_untracked().map(|p| p.text).filter(|t| !t.contains('\n'));
        if let Some(t) = picked {
            self.words.set(t);
        }
        self.replacing.set(replace);
        self.shown.set(true);
        self.look();
        request_animation_frame(move || {
            if let Some(i) = self.input.get_untracked() {
                let _ = i.focus();
                i.select();
            }
        });
    }

    fn close(self) {
        self.shown.set(false);
        self.editor.mark("find", &[]);
        self.editor.mark("find-here", &[]);
        if let Some(&(a, b)) = self.hits.get_untracked().get(self.at.get_untracked()) {
            self.editor.select(a, b);
        }
    }

    /// Searches again. The text may have changed since the last time.
    fn look(self) {
        let hits = self.app.document().map(|d| search(&d, &self.words.get_untracked())).unwrap_or_default();
        self.at.update(|a| *a = (*a).min(hits.len().saturating_sub(1)));
        self.hits.set(hits);
        self.show();
    }

    fn show(self) {
        let hits = self.hits.get_untracked();
        self.editor.mark("find", &hits);
        let here = hits.get(self.at.get_untracked()).copied();
        self.editor.mark("find-here", here.as_slice());
        if let Some((a, b)) = here {
            self.editor.reveal(a, b);
        }
    }

    pub fn step(self, by: isize) {
        if !self.shown.get_untracked() {
            return self.open(false);
        }
        self.look();
        let n = self.hits.with_untracked(Vec::len);
        if n > 0 {
            self.at.update(|a| *a = (*a as isize + by).rem_euclid(n as isize) as usize);
            self.show();
        }
    }

    fn replace(self, all: bool) {
        self.look();
        let hits = self.hits.get_untracked();
        let here = hits.get(self.at.get_untracked()).copied();
        let some = if all { &hits[..] } else { here.as_slice() };
        if some.is_empty() {
            return;
        }
        self.editor.replace(some, &self.with.get_untracked());
        self.look();
        // The editor took the focus to show its selection.
        if let Some(i) = self.input.get_untracked() {
            let _ = i.focus();
        }
    }
}

#[component]
pub fn FindBar(find: Find) -> impl IntoView {
    // Another page, or someone else's edit.
    Effect::new(move || {
        find.app.current.track();
        find.app.redraw.track();
        if find.shown.get_untracked() {
            request_animation_frame(move || find.look());
        }
    });
    let count = move || {
        let n = find.hits.with(Vec::len);
        match (n, find.words.with(String::is_empty)) {
            (_, true) => String::new(),
            (0, _) => "No matches".into(),
            _ => format!("{} of {n}", find.at.get() + 1),
        }
    };
    let keys = move |ev: web_sys::KeyboardEvent| match ev.key().as_str() {
        "Enter" => {
            ev.prevent_default();
            find.step(if ev.shift_key() { -1 } else { 1 });
        }
        "Escape" => {
            ev.prevent_default();
            find.close();
        }
        _ => {}
    };
    view! {
        <Show when=move || find.shown.get()>
            <div class="find-bar" role="search" on:keydown=keys>
                <div>
                    <input
                        node_ref=find.input
                        type="text"
                        placeholder="Find in this page"
                        aria-label="Find in this page"
                        prop:value=move || find.words.get()
                        on:input=move |ev| {
                            find.words.set(event_target_value(&ev));
                            find.at.set(0);
                            find.look();
                        }
                    />
                    <span class="count" role="status">{count}</span>
                    <button title="Previous (Shift+Enter)" aria-label="Previous" on:click=move |_| find.step(-1)>"↑"</button>
                    <button title="Next (Enter)" aria-label="Next" on:click=move |_| find.step(1)>"↓"</button>
                    <button title="Close (Esc)" aria-label="Close" on:click=move |_| find.close()>"✕"</button>
                </div>
                <Show when=move || find.replacing.get()>
                    <div>
                        <input
                            type="text"
                            placeholder="Replace with"
                            aria-label="Replace with"
                            prop:value=move || find.with.get()
                            on:input=move |ev| find.with.set(event_target_value(&ev))
                        />
                        <button on:click=move |_| find.replace(false)>"Replace"</button>
                        <button on:click=move |_| find.replace(true)>"All"</button>
                    </div>
                </Show>
            </div>
        </Show>
    }
}
