//! The page tree.

use crate::app::{App, Dialog};
use crate::backend::Backend;
use crate::shell;
use graphlo_core::doc::tab_url;
use leptos::html::{Div, Input};
use leptos::prelude::*;
use std::collections::HashSet;
use wasm_bindgen::JsCast;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Row {
    id: String,
    title: String,
    icon: Option<String>,
    depth: usize,
    parent: bool,
    open: bool,
}

/// The menu that a right click on a page opens.
#[derive(Clone, PartialEq)]
struct Menu {
    id: String,
    x: i32,
    y: i32,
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

    let menu = RwSignal::new(None::<Menu>);

    // Going to a page opens the way to it. So does renaming it.
    Effect::new(move || {
        if let Some(id) = app.renaming.get().or(app.current.get()) {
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
                    let (title, icon) = t.get(&id).map(|p| (p.title.clone(), p.icon.clone())).unwrap_or_default();
                    out.push(Row { title, icon, depth, parent: !t.children(Some(&id)).is_empty(), open, id });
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
        let renaming = move || app.renaming.with(|r| r.as_ref().is_some_and(|r| id.with_value(|x| x == r)));
        let title = StoredValue::new(r.title.clone());
        view! {
            <li
                class="row"
                style=format!("--depth:{}", r.depth)
                class:current=move || app.current.with(|c| c.as_ref().is_some_and(|c| id.with_value(|x| x == c)))
                class:before=move || is(Drop::Before)
                class:inside=move || is(Drop::Inside)
                class:after=move || is(Drop::After)
                class:marked=move || menu.with(|m| m.as_ref().is_some_and(|m| id.with_value(|x| *x == m.id)))
                draggable=move || (!renaming()).to_string()
                on:contextmenu=move |ev| {
                    ev.prevent_default();
                    // The menu key has no pointer: open below the row.
                    let (mut x, mut y) = (ev.client_x(), ev.client_y());
                    if let Some(el) = ev.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                        let b = el.get_bounding_client_rect();
                        if (y as f64) < b.top() || (y as f64) > b.bottom() || x == 0 {
                            (x, y) = (b.left() as i32 + 30, b.bottom() as i32);
                        }
                    }
                    menu.set(Some(Menu { id: id.get_value(), x, y }));
                }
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
                <Show
                    when=renaming
                    fallback=move || {
                        view! {
                            <button
                                class="name"
                                on:click=move |_| app.open(&id.get_value())
                                on:keydown=move |ev| {
                                    if ev.key() == "Delete" {
                                        app.dialog.set(Dialog::Delete(id.get_value()));
                                    }
                                }
                                on:dblclick=move |_| app.renaming.set(Some(id.get_value()))
                            >
                                {r.icon.clone().map(|i| view! { <span class="icon" aria-hidden="true">{i}</span> })}
                                {title.get_value()}
                            </button>
                        }
                    }
                >
                    <Rename id=id.get_value() title=title.get_value() />
                </Show>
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
            <button
                class="book"
                title="Open another doc"
                disabled=move || app.backend.get() == Backend::Sample
                on:click=move |_| app.dialog.set(Dialog::OpenDoc)
            >
                <span>{move || app.book.get().map_or("Open a doc".into(), |b| b.title)}</span>
                <Show when=move || app.backend.get() == Backend::Google>
                    <svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 4.5 6 8l3.5-3.5" /></svg>
                </Show>
            </button>
            <button class="find" on:click=move |_| app.dialog.set(Dialog::Search)>
                <span>"Find a page"</span>
                <kbd>"Ctrl K"</kbd>
            </button>
            <ul class="tree">
                <For each=move || rows.get() key=|r| r.clone() children=row />
            </ul>
            <Show when=move || app.loading.get()>
                <p class="hint">"Reading the doc…"</p>
            </Show>
            <Show when=move || app.book.with(Option::is_some) && !app.loading.get()>
                <button class="new" on:click=move |_| app.new_page(None)>"+ New page"</button>
            </Show>
            <footer>
                {move || {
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
                            <button on:click=move |_| app.sign_out()>"Sign out of Google"</button>
                        }
                            .into_any()
                    }
                }}
                {(!shell::is_desktop()).then(|| view! { <p class="hint">"Browser preview"</p> })}
            </footer>
            {move || menu.get().map(|m| view! { <PageMenu m menu /> })}
        </nav>
    }
}

/// The name of a page, being edited in its row.
#[component]
fn Rename(id: String, title: String) -> impl IntoView {
    let app = App::get();
    let input = NodeRef::<Input>::new();
    let id = StoredValue::new(id);
    Effect::new(move || {
        if let Some(i) = input.get() {
            request_animation_frame(move || {
                let _ = i.focus();
                i.select();
            });
        }
    });
    // Closing the field also blurs it, so only the first way out counts.
    let finish = move |keep: bool| {
        let Some(me) = id.try_get_value() else { return };
        if app.renaming.with_untracked(|r| r.as_ref() != Some(&me)) {
            return;
        }
        let Some(value) = input.try_get_untracked().flatten().map(|i| i.value()) else { return };
        app.renaming.set(None);
        if keep && !value.trim().is_empty() {
            app.rename(me, value);
        }
    };
    view! {
        <input
            node_ref=input
            class="rename"
            type="text"
            aria-label="Page name"
            value=title
            on:blur=move |_| finish(true)
            on:keydown=move |ev| {
                ev.stop_propagation();
                match ev.key().as_str() {
                    "Enter" => finish(true),
                    "Escape" => finish(false),
                    _ => {}
                }
            }
        />
    }
}

#[component]
fn PageMenu(m: Menu, menu: RwSignal<Option<Menu>>) -> impl IntoView {
    let app = App::get();
    let el = NodeRef::<Div>::new();
    let id = StoredValue::new(m.id);
    let items = move || -> Vec<web_sys::HtmlElement> {
        // The menu may be gone by the time its first frame comes.
        let Some(el) = el.try_get_untracked().flatten() else { return vec![] };
        let kids = el.children();
        (0..kids.length()).filter_map(|i| kids.item(i)?.dyn_into().ok()).collect()
    };
    Effect::new(move || {
        if el.get().is_some() {
            request_animation_frame(move || {
                if let Some(first) = items().first() {
                    let _ = first.focus();
                }
            });
        }
    });
    let item = move |label: &'static str, key: &'static str, danger: bool, run: fn(App, String)| {
        view! {
            <button
                role="menuitem"
                class:risky=danger
                on:click=move |_| {
                    let id = id.get_value();
                    menu.set(None);
                    run(app, id);
                }
            >
                <span>{label}</span>
                <kbd>{key}</kbd>
            </button>
        }
    };
    view! {
        <div
            class="backdrop"
            on:pointerdown=move |_| menu.set(None)
            on:contextmenu=move |ev| {
                ev.prevent_default();
                menu.set(None);
            }
        ></div>
        <div
            node_ref=el
            class="menu"
            role="menu"
            aria-label="Page"
            style=format!("left:min({}px, 100vw - 236px);top:min({}px, 100vh - 170px)", m.x, m.y)
            on:keydown=move |ev| {
                let list = items();
                let at = list.iter().position(|i| document().active_element().is_some_and(|a| a.is_same_node(Some(i))));
                let n = list.len();
                let to = match (ev.key().as_str(), at) {
                    ("ArrowDown", Some(a)) => (a + 1) % n,
                    ("ArrowUp", Some(a)) => (a + n - 1) % n,
                    ("ArrowDown" | "ArrowUp", None) => 0,
                    ("Escape" | "Tab", _) => {
                        ev.prevent_default();
                        return menu.set(None);
                    }
                    _ => return,
                };
                ev.prevent_default();
                let _ = list[to].focus();
            }
        >
            {item("Rename", "F2", false, |app, id| app.renaming.set(Some(id)))}
            {item("Add a page inside", "", false, |app, id| app.new_page(Some(id)))}
            {(app.backend.get_untracked() == Backend::Google)
                .then(|| item("Open in Google Docs", "", false, |app, id| shell::open_url(&tab_url(&app.book_id(), &id))))}
            {item("Delete", "Del", true, |app, id| app.dialog.set(Dialog::Delete(id)))}
        </div>
    }
}
