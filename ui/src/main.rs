mod app;
mod backend;
mod dialogs;
mod dom;
mod editor;
mod google;
mod graph_view;
mod sample;
mod shell;
mod sidebar;
mod store;

use app::{App, Dialog, Layout, Status};
use backend::Backend;
use dialogs::Dialogs;
use editor::{Editor, EditorView, Toolbar};
use graph_view::GraphView;
use graphlo_core::doc::doc_url;
use leptos::html::Input;
use leptos::prelude::*;
use sidebar::Sidebar;

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(Root);
}

#[component]
fn Root() -> impl IntoView {
    let app = App::provide();
    let editor = Editor::new(app);
    window_event_listener(leptos::ev::keydown, move |ev| {
        if (ev.ctrl_key() || ev.meta_key()) && ev.key().eq_ignore_ascii_case("k") {
            ev.prevent_default();
            app.dialog.set(Dialog::Search);
        }
    });
    window_event_listener(leptos::ev::focus, move |_| {
        if app.backend.get_untracked() == Backend::Google {
            leptos::task::spawn_local(async move { let _ = app.refresh().await; });
        }
    });
    let layout = move |label: &'static str, l: Layout| {
        view! {
            <button aria-pressed=move || (app.layout.get() == l).to_string() on:click=move |_| app.layout.set(l)>
                {label}
            </button>
        }
    };
    view! {
        <div class="app">
            <Sidebar />
            <main>
                <div class="top">
                    <Crumbs />
                    <StatusLine />
                    <div class="segments" role="group" aria-label="Layout">
                        {layout("Page", Layout::Page)} {layout("Split", Layout::Split)} {layout("Graph", Layout::Graph)}
                    </div>
                </div>
                <div class="panes">
                    // Hidden rather than removed: the editor holds the caret.
                    <div class="pane" class:hidden=move || app.layout.get() == Layout::Graph>
                        <PageView editor />
                    </div>
                    <Show when=move || app.layout.get() != Layout::Page>
                        <GraphView />
                    </Show>
                </div>
            </main>
        </div>
        <Dialogs editor />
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
fn PageView(editor: Editor) -> impl IntoView {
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
            <div class="scroll">
                <article>
                    <div class="page-actions">
                        <Show when=move || app.backend.get() == Backend::Google>
                            <button on:click=move |_| {
                                if let Some(id) = id.get_untracked() {
                                    shell::open_url(&doc_url(&id));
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
                <p>"No page yet."</p>
                <button class="primary" on:click=move |_| app.new_page(None)>"New page"</button>
            </div>
        </Show>
    }
}
