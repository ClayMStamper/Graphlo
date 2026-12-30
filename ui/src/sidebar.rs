//! The page tree.

use crate::app::{App, Dialog};
use crate::backend::Backend;
use crate::shell;
use leptos::prelude::*;
use std::collections::HashSet;
use wasm_bindgen::JsCast;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    id: String,
    title: String,
    depth: usize,
    parent: bool,
    open: bool,
}

/// Where a dragged page would land, relative to the row it is over.
#[derive(Clone, Copy, PartialEq)]
enum Drop {
    Before,
    Inside,
    After,
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let app = App::get();
    let closed = RwSignal::new(HashSet::<String>::new());
    let dragged = RwSignal::new(None::<String>);
    let over = RwSignal::new(None::<(String, Drop)>);

    // Going to a page opens the way to it.
    Effect::new(move || {
        if let Some(id) = app.current.get() {
            let up = app.tree.with_untracked(|t| t.ancestors(&id));
            if closed.with_untracked(|c| up.iter().any(|a| c.contains(a))) {
                closed.update(|c| c.retain(|x| !up.contains(x)));
            }
        }
    });

    let rows = Memo::new(move |_| {
        app.tree.with(|t| {
            closed.with(|closed| {
                let mut hidden: Option<usize> = None;
                let mut out = vec![];
                for (id, depth) in t.walk() {
                    if hidden.is_some_and(|h| depth > h) {
                        continue;
                    }
                    let open = !closed.contains(&id);
                    hidden = (!open).then_some(depth);
                    let title = t.get(&id).map(|p| p.title.clone()).unwrap_or_default();
                    out.push(Row { title, depth, parent: !t.children(Some(&id)).is_empty(), open, id });
                }
                out
            })
        })
    });

    let land = move || {
        let (Some(id), Some((target, place))) = (dragged.get_untracked(), over.get_untracked()) else { return };
        dragged.set(None);
        over.set(None);
        if id == target {
            return;
        }
        if place == Drop::Inside {
            closed.update(|c| {
                c.remove(&target);
            });
            return app.place(id, Some(target), usize::MAX);
        }
        let (parent, index) = app.tree.with_untracked(|t| {
            let parent = t.parent(&target).map(String::from);
            let index = t
                .children(parent.as_deref())
                .iter()
                .filter(|c| **c != id)
                .position(|c| *c == target)
                .unwrap_or(usize::MAX - 1);
            (parent, index)
        });
        app.place(id, parent, index + (place == Drop::After) as usize);
    };

    let row = move |r: Row| {
        let id = StoredValue::new(r.id.clone());
        let is = move |place: Drop| over.with(|o| o.as_ref().is_some_and(|(i, p)| *p == place && id.with_value(|x| x == i)));
        view! {
            <li
                class="row"
                style=format!("--depth:{}", r.depth)
                class:current=move || app.current.with(|c| c.as_ref().is_some_and(|c| id.with_value(|x| x == c)))
                class:before=move || is(Drop::Before)
                class:inside=move || is(Drop::Inside)
                class:after=move || is(Drop::After)
                draggable="true"
                on:dragstart=move |ev| {
                    if let Some(d) = ev.data_transfer() {
                        let _ = d.set_data("text/plain", "");
                        d.set_effect_allowed("move");
                    }
                    dragged.set(Some(id.get_value()));
                }
                on:dragend=move |_| {
                    dragged.set(None);
                    over.set(None);
                }
                on:dragover=move |ev| {
                    let Some(from) = dragged.get_untracked() else { return };
                    let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
                    let b = el.get_bounding_client_rect();
                    let at = (ev.client_y() as f64 - b.top()) / b.height();
                    let place = if at < 0.28 { Drop::Before } else if at > 0.72 { Drop::After } else { Drop::Inside };
                    let target = id.get_value();
                    let fine = app.tree.with_untracked(|t| {
                        let to = if place == Drop::Inside { Some(target.as_str()) } else { t.parent(&target) };
                        from != target && t.can_move(&from, to)
                    });
                    let next = fine.then_some((target, place));
                    if fine {
                        ev.prevent_default();
                    }
                    if over.with_untracked(|o| *o != next) {
                        over.set(next);
                    }
                }
                on:drop=move |ev| {
                    ev.prevent_default();
                    land();
                }
            >
                {if r.parent {
                    let label = if r.open { "Collapse" } else { "Expand" };
                    view! {
                        <button
                            class="twist"
                            aria-label=format!("{label} {}", r.title)
                            aria-expanded=r.open.to_string()
                            on:click=move |_| {
                                closed.update(|c| {
                                    let id = id.get_value();
                                    if !c.remove(&id) {
                                        c.insert(id);
                                    }
                                })
                            }
                        >
                            <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4 2.5 8 6l-4 3.5" /></svg>
                        </button>
                    }
                        .into_any()
                } else {
                    view! { <span class="twist"><i></i></span> }.into_any()
                }}
                <button class="name" on:click=move |_| app.open(&id.get_value())>{r.title.clone()}</button>
                <button
                    class="add"
                    title="Add a page inside this one"
                    aria-label=format!("Add a page inside {}", r.title)
                    on:click=move |_| {
                        closed.update(|c| {
                            c.remove(&id.get_value());
                        });
                        app.new_page(Some(id.get_value()));
                    }
                >
                    "+"
                </button>
            </li>
        }
    };

    view! {
        <nav class="sidebar" aria-label="Pages">
            <header>
                <img src="/logo.svg" alt="" width="26" height="26" />
                <strong>"Graphlo"</strong>
            </header>
            <button class="find" on:click=move |_| app.dialog.set(Dialog::Search)>
                <span>"Find a page"</span>
                <kbd>"Ctrl K"</kbd>
            </button>
            <ul class="tree">
                <For each=move || rows.get() key=|r| r.clone() children=row />
            </ul>
            <Show when=move || app.loading.get()>
                <p class="hint">"Reading your pages…"</p>
            </Show>
            <button class="new" on:click=move |_| app.new_page(None)>"+ New page"</button>
            <footer>
                {move || {
                    let account = app.account.get();
                    if app.backend.get() == Backend::Sample {
                        view! {
                            <p>"Sample pages, kept on this computer."</p>
                            <button class="primary" on:click=move |_| app.dialog.set(Dialog::Connect)>
                                "Connect Google Docs"
                            </button>
                        }
                            .into_any()
                    } else {
                        view! {
                            {account
                                .all_docs
                                .then(|| {
                                    view! {
                                        <button on:click=move |_| app.dialog.set(Dialog::AddDocs)>
                                            "Add existing docs"
                                        </button>
                                    }
                                })}
                            <button on:click=move |_| app.sign_out()>"Sign out of Google"</button>
                        }
                            .into_any()
                    }
                }}
                {(!shell::is_desktop()).then(|| view! { <p class="hint">"Browser preview"</p> })}
            </footer>
        </nav>
    }
}
