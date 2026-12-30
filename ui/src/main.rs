mod app;
mod backend;
mod chat;
mod dialogs;
mod dom;
mod editor;
mod find;
mod google;
mod graph_view;
mod images;
mod keys;
mod menu;
mod notes;
mod paint;
mod sample;
mod shell;
mod sidebar;
mod store;
mod updates;

use app::{App, Dialog, Layout, Side, Status};
use backend::Backend;
use chat::{Chat, ChatPanel, SideButtons};
use dialogs::Dialogs;
use editor::{Editor, EditorView, Toolbar};
use find::{Find, FindBar};
use graph_view::GraphView;
use graphlo_core::doc::tab_url;
use leptos::html::{Div, Input};
use leptos::prelude::*;
use notes::CommentsPanel;
use sidebar::Sidebar;
use updates::Updates;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(Root);
}

#[component]
fn Root() -> impl IntoView {
    let app = App::provide();
    let editor = Editor::new(app);
    let find = Find::new(app, editor);
    let chat = Chat::new(app, editor);
    let updates = Updates::new(app);
    keys::listen(app, editor, find);
    window_event_listener(leptos::ev::focus, move |_| {
        if app.backend.get_untracked() == Backend::Google {
            leptos::task::spawn_local(app.refresh());
        }
    });
    let panes = NodeRef::<Div>::new();
    let side = RwSignal::new(store::get::<f64>(SIDE_WIDTH).unwrap_or(SIDE));
    let split = RwSignal::new(store::get::<f64>(SPLIT).unwrap_or(HALF).clamp(0.1, 0.9));
    let layout = move |label: &'static str, l: Layout| {
        view! {
            <button aria-pressed=move || (app.layout.get() == l).to_string() on:click=move |_| app.layout.set(l)>
                {label}
            </button>
        }
    };
    view! {
        <div class="app" class:no-sidebar=move || !app.sidebar.get() class:with-side=move || app.side.get().is_some() style=move || format!("--side-width:{}px", side.get())>
            <Sidebar updates />
            <main>
                <div class="top">
                    <Ways />
                    <Crumbs />
                    <StatusLine />
                    <div class="segments" role="group" aria-label="Layout">
                        {layout("Page", Layout::Page)} {layout("Split", Layout::Split)} {layout("Graph", Layout::Graph)}
                    </div>
                    <SideButtons />
                </div>
                <div class="panes" node_ref=panes style=move || format!("--split:{}%", split.get() * 100.0)>
                    // Hidden rather than removed: the editor holds the caret.
                    <div class="pane" class:hidden=move || app.layout.get() == Layout::Graph>
                        <PageView editor find />
                    </div>
                    <Show when=move || app.layout.get() == Layout::Split>
                        <Divider split panes />
                    </Show>
                    <Show when=move || app.layout.get() != Layout::Page>
                        <GraphView />
                    </Show>
                </div>
            </main>
            {move || {
                app.side
                    .get()
                    .map(|s| {
                        let label = if s == Side::Chat { "Chat" } else { "Comments" };
                        view! {
                            <aside class="side" aria-label=label>
                                <SideEdge side />
                                {match s {
                                    Side::Chat => view! { <ChatPanel chat /> }.into_any(),
                                    Side::Comments => view! { <CommentsPanel /> }.into_any(),
                                }}
                            </aside>
                        }
                    })
            }}
        </div>
        <Dialogs editor updates />
    }
}

const SPLIT: &str = "graphlo.split";
/// The page's share of the width, to begin with.
const HALF: f64 = 0.54;

/// The line between the page and the graph. Drag it, use the arrow keys, or
/// double-click to put it back.
#[component]
fn Divider(split: RwSignal<f64>, panes: NodeRef<Div>) -> impl IntoView {
    let dragging = RwSignal::new(false);
    // On a narrow window the graph is below the page instead of beside it.
    let area = move || {
        let r = panes.get_untracked()?.get_bounding_client_rect();
        let stacked = window().match_media("(max-width: 820px)").ok().flatten().is_some_and(|m| m.matches());
        Some(if stacked { (true, r.top(), r.height()) } else { (false, r.left(), r.width()) })
    };
    let set = move |share: f64| {
        let Some((stacked, _, size)) = area() else { return };
        // Both sides stay big enough to use.
        let least = (if stacked { 140.0 } else { 260.0 } / size.max(1.0)).min(0.45);
        split.set(share.clamp(least, 1.0 - least));
        store::set(SPLIT, &split.get_untracked());
    };
    view! {
        <div
            class="divider"
            class:dragging=dragging
            role="separator"
            tabindex="0"
            aria-label="Resize the page and the graph"
            aria-valuenow=move || (split.get() * 100.0).round().to_string()
            aria-valuemin="0"
            aria-valuemax="100"
            title="Drag to resize. Double-click to reset."
            on:pointerdown=move |ev| {
                if ev.button() != 0 {
                    return;
                }
                ev.prevent_default(); // No text selection on the way.
                dragging.set(true);
                if let Some(t) = ev.target() {
                    let _ = wasm_bindgen::JsCast::unchecked_into::<web_sys::Element>(t).set_pointer_capture(ev.pointer_id());
                }
            }
            on:pointermove=move |ev| {
                if dragging.get_untracked() {
                    if let Some((stacked, start, size)) = area() {
                        let at = if stacked { ev.client_y() } else { ev.client_x() } as f64;
                        set((at - start) / size.max(1.0));
                    }
                }
            }
            on:pointerup=move |_| dragging.set(false)
            on:pointercancel=move |_| dragging.set(false)
            on:dblclick=move |_| set(HALF)
            on:keydown=move |ev| {
                let step = match ev.key().as_str() {
                    "ArrowLeft" | "ArrowUp" => -0.03,
                    "ArrowRight" | "ArrowDown" => 0.03,
                    _ => return,
                };
                ev.prevent_default();
                set(split.get_untracked() + step);
            }
        ></div>
    }
}

const SIDE_WIDTH: &str = "graphlo.side.width";
/// The width of the panel on the right, to begin with.
const SIDE: f64 = 348.0;

/// The left edge of the panel on the right. Works like the divider.
#[component]
fn SideEdge(side: RwSignal<f64>) -> impl IntoView {
    let width = || window().inner_width().ok().and_then(|w| w.as_f64()).unwrap_or(1200.0);
    let set = move |px: f64| {
        side.set(px.min(width() * 0.7).clamp(280.0, 900.0).round());
        store::set(SIDE_WIDTH, &side.get_untracked());
    };
    // Where in the edge it was taken, while it is being dragged.
    let held = RwSignal::new(None::<f64>);
    view! {
        <div
            class="divider"
            class:dragging=move || held.get().is_some()
            role="separator"
            tabindex="0"
            aria-label="Resize the panel"
            aria-valuenow=move || side.get().to_string()
            aria-valuemin="280"
            aria-valuemax="900"
            title="Drag to resize. Double-click to reset."
            on:pointerdown=move |ev| {
                if ev.button() != 0 {
                    return;
                }
                ev.prevent_default();
                if let Some(t) = ev.target() {
                    let e: web_sys::Element = wasm_bindgen::JsCast::unchecked_into(t);
                    let _ = e.set_pointer_capture(ev.pointer_id());
                    held.set(Some(ev.client_x() as f64 - e.get_bounding_client_rect().left()));
                }
            }
            on:pointermove=move |ev| {
                if let Some(h) = held.get_untracked() {
                    set(width() - (ev.client_x() as f64 - h));
                }
            }
            on:pointerup=move |_| held.set(None)
            on:pointercancel=move |_| held.set(None)
            on:dblclick=move |_| set(SIDE)
            on:keydown=move |ev| {
                let step = match ev.key().as_str() {
                    "ArrowLeft" => 24.0,
                    "ArrowRight" => -24.0,
                    _ => return,
                };
                ev.prevent_default();
                ev.stop_propagation();
                set(side.get_untracked() + step);
            }
        ></div>
    }
}

/// Back and forward through the visited pages.
#[component]
fn Ways() -> impl IntoView {
    let app = App::get();
    let button = move |back: bool, title: &'static str, face: &'static str| {
        let off = move || {
            let (b, f) = app.ways.get();
            !(if back { b } else { f })
        };
        view! {
            <button title=title aria-label=title disabled=off on:click=move |_| app.travel(back)>
                <svg viewBox="0 0 12 12" aria-hidden="true"><path d=face /></svg>
            </button>
        }
    };
    view! {
        <div class="ways">
            {button(true, "Back (Alt+Left)", "M7.5 2.5 4 6l3.5 3.5")}
            {button(false, "Forward (Alt+Right)", "M4.5 2.5 8 6l-3.5 3.5")}
        </div>
    }
}

#[component]
fn Crumbs() -> impl IntoView {
    let app = App::get();
    view! {
        <nav class="crumbs" aria-label="Where this page is">
            {move || {
                let id = app.current.get()?;
                app.tree.with(|t| {
                    let up = t.ancestors(&id);
                    Some(
                        up.into_iter()
                            .filter_map(|a| t.get(&a).cloned())
                            .map(|p| {
                                view! {
                                    <button on:click=move |_| app.open(&p.id)>{p.title.clone()}</button>
                                    <span aria-hidden="true">"/"</span>
                                }
                            })
                            .collect_view(),
                    )
                })
            }}
        </nav>
    }
}

#[component]
fn StatusLine() -> impl IntoView {
    let app = App::get();
    view! {
        <div class="status" role="status">
            {move || match app.status.get() {
                Status::Saved => {
                    let text = match app.backend.get() {
                        Backend::Google => "Saved to Google Docs",
                        Backend::Sample => "Saved on this computer",
                    };
                    view! { <span>{text}</span> }.into_any()
                }
                Status::Saving => view! { <span>"Saving…"</span> }.into_any(),
                Status::Problem(e) => {
                    let sign_in = e.contains("signed out");
                    view! {
                        <span class="error" title=e.clone()>{e.clone()}</span>
                        {sign_in
                            .then(|| {
                                view! { <button on:click=move |_| app.dialog.set(Dialog::Connect)>"Sign in"</button> }
                            })}
                    }
                        .into_any()
                }
            }}
        </div>
    }
}

#[component]
fn PageView(editor: Editor, find: Find) -> impl IntoView {
    let app = App::get();
    let title = NodeRef::<Input>::new();
    let page = Memo::new(move |_| app.current.get().and_then(|id| app.tree.with(|t| t.get(&id).cloned())));
    let name = Memo::new(move |_| page.with(|p| p.as_ref().map(|p| p.title.clone()).unwrap_or_default()));
    let id = Memo::new(move |_| app.current.get());

    // A new page starts with its name selected.
    Effect::new(move || {
        let want = app.name_me.get();
        if want.is_some() && want == id.get() {
            app.name_me.set(None);
            request_animation_frame(move || {
                if let Some(t) = title.get_untracked() {
                    let _ = t.focus();
                    t.select();
                }
            });
        }
    });

    let kids = move || {
        let id = id.get()?;
        let list: Vec<(String, String)> = app.tree.with(|t| {
            t.children(Some(&id)).iter().filter_map(|c| t.get(c)).map(|p| (p.id.clone(), p.title.clone())).collect()
        });
        Some(list).filter(|l| !l.is_empty())
    };
    let back = move || id.get().map(|id| app.referenced_by(&id)).filter(|l| !l.is_empty());
    let links = move |heading: &'static str, list: Vec<(String, String)>| {
        view! {
            <section class="related">
                <h2>{heading}</h2>
                {list
                    .into_iter()
                    .map(|(id, title)| view! { <button on:click=move |_| app.open(&id)>{title}</button> })
                    .collect_view()}
            </section>
        }
    };
    let shown = move || page.with(Option::is_some);

    view! {
        <div class="page" class:hidden=move || !shown()>
            <div class="bar">
                <Toolbar editor />
            </div>
            <FindBar find />
            <div class="scroll">
                <article>
                    <div class="page-actions">
                        <Show when=move || app.backend.get() == Backend::Google>
                            <button on:click=move |_| {
                                if let Some(id) = id.get_untracked() {
                                    shell::open_url(&tab_url(&app.book_id(), &id));
                                }
                            }>"Open in Google Docs"</button>
                        </Show>
                        <button on:click=move |_| {
                            if let Some(id) = id.get_untracked() {
                                app.dialog.set(Dialog::Delete(id));
                            }
                        }>"Delete"</button>
                    </div>
                    <input
                        node_ref=title
                        class="title"
                        type="text"
                        aria-label="Page title"
                        prop:value=name
                        on:change=move |ev| {
                            if let Some(id) = id.get_untracked() {
                                app.rename(id, event_target_value(&ev));
                            }
                        }
                        on:keydown=move |ev| {
                            if ev.key() == "Enter" {
                                ev.prevent_default();
                                if let Some(t) = title.get_untracked() {
                                    let _ = t.blur();
                                }
                                editor.focus_start();
                            }
                        }
                    />
                    <EditorView editor />
                    {move || kids().map(|l| links("Pages inside", l))}
                    {move || back().map(|l| links("Referenced by", l))}
                </article>
            </div>
        </div>
        <Show when=move || !shown() && !app.loading.get()>
            <div class="nothing">
                <img src="/logo.svg" alt="" width="72" height="72" />
                <p>"No doc is open."</p>
                <button class="primary" on:click=move |_| app.dialog.set(Dialog::OpenDoc)>"Open a doc"</button>
            </div>
        </Show>
    }
}
