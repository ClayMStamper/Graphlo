use crate::app::{App, Dialog};
use crate::backend::Found;
use crate::editor::{path, Editor};
use crate::shell;
use leptos::html::{Dialog as DialogEl, Input};
use leptos::prelude::*;
use leptos::task::spawn_local;

#[component]
pub fn Dialogs(editor: Editor) -> impl IntoView {
    let app = App::get();
    let el = NodeRef::<DialogEl>::new();
    Effect::new(move || {
        let open = app.dialog.get() != Dialog::None;
        if let Some(d) = el.get() {
            if open && !d.open() {
                let _ = d.show_modal();
            } else if !open && d.open() {
                d.close();
            }
        }
    });
    view! {
        <dialog
            node_ref=el
            on:close=move |_| app.dialog.set(Dialog::None)
            // A click on the backdrop is a click on the dialog itself.
            on:mousedown=move |ev| {
                if ev.target() == ev.current_target() {
                    app.dialog.set(Dialog::None);
                }
            }
        >
            {move || match app.dialog.get() {
                Dialog::None => ().into_any(),
                Dialog::Search => view! { <Search /> }.into_any(),
                Dialog::Connect => view! { <Connect /> }.into_any(),
                Dialog::AddDocs => view! { <AddDocs /> }.into_any(),
                Dialog::Delete(id) => view! { <Delete id /> }.into_any(),
                Dialog::Link => view! { <Link editor /> }.into_any(),
            }}
        </dialog>
    }
}

fn focus_soon(input: NodeRef<Input>) {
    Effect::new(move || {
        if let Some(i) = input.get() {
            request_animation_frame(move || drop(i.focus()));
        }
    });
}

#[component]
fn Search() -> impl IntoView {
    let app = App::get();
    let words = RwSignal::new(String::new());
    let pick = RwSignal::new(0usize);
    let input = NodeRef::new();
    focus_soon(input);
    let found = Memo::new(move |_| app.matching(&words.get()).into_iter().take(12).collect::<Vec<_>>());
    let go = move |id: &str| {
        app.dialog.set(Dialog::None);
        app.open(id);
    };
    view! {
        <div class="box search">
            <input
                node_ref=input
                type="text"
                placeholder="Find a page"
                aria-label="Find a page"
                prop:value=words
                on:input=move |ev| {
                    words.set(event_target_value(&ev));
                    pick.set(0);
                }
                on:keydown=move |ev| {
                    let n = found.with(Vec::len).max(1);
                    match ev.key().as_str() {
                        "ArrowDown" => pick.update(|p| *p = (*p + 1) % n),
                        "ArrowUp" => pick.update(|p| *p = (*p + n - 1) % n),
                        "Enter" => {
                            if let Some(p) = found.get_untracked().get(pick.get_untracked()) {
                                go(&p.id);
                            }
                        }
                        _ => return,
                    }
                    ev.prevent_default();
                }
            />
            <div class="results">
                {move || {
                    let list = found.get();
                    if list.is_empty() {
                        return view! { <p class="hint">"No page has that in its title."</p> }.into_any();
                    }
                    list.into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let under = path(app, &p.id);
                            view! {
                                <button aria-selected=move || (pick.get() == i).to_string() on:click=move |_| go(&p.id)>
                                    <span>{p.title.clone()}</span>
                                    <small>{under}</small>
                                </button>
                            }
                        })
                        .collect_view()
                        .into_any()
                }}
            </div>
        </div>
    }
}

#[component]
fn Connect() -> impl IntoView {
    let app = App::get();
    let known = app.account.with_untracked(|a| a.configured);
    let change = RwSignal::new(!known);
    let id = RwSignal::new(String::new());
    let secret = RwSignal::new(String::new());
    let all = RwSignal::new(app.account.with_untracked(|a| a.all_docs));
    let busy = RwSignal::new(false);
    let error = RwSignal::new(None::<String>);
    let submit = move |ev: web_sys::SubmitEvent| {
        ev.prevent_default();
        let client = change
            .get_untracked()
            .then(|| (id.get_untracked().trim().to_string(), secret.get_untracked().trim().to_string()));
        busy.set(true);
        error.set(None);
        spawn_local(async move {
            match app.sign_in(client, all.get_untracked()).await {
                Ok(()) => app.dialog.set(Dialog::None),
                Err(e) => {
                    let _ = error.try_set(Some(e));
                }
            }
            let _ = busy.try_set(false);
        });
    };
    if !shell::is_desktop() {
        return view! {
            <div class="box">
                <h2>"Connect Google Docs"</h2>
                <p>"Signing in to Google needs the desktop app. This browser preview only has the sample pages."</p>
                <div class="actions">
                    <button class="primary" on:click=move |_| app.dialog.set(Dialog::None)>"Close"</button>
                </div>
            </div>
        }
            .into_any();
    }
    view! {
        <form class="box" on:submit=submit>
            <h2>"Connect Google Docs"</h2>
            <Show
                when=move || change.get()
                fallback=move || {
                    view! {
                        <p>
                            "Uses the Google client saved on this computer. "
                            <button type="button" class="link" on:click=move |_| change.set(true)>"Use another"</button>
                        </p>
                    }
                }
            >
                <p>
                    "Graphlo talks to Google with a client that you own. The README shows how to make one, which takes a few minutes. "
                    <button
                        type="button"
                        class="link"
                        on:click=|_| shell::open_url("https://github.com/ClayMStamper/Graphlo#connect-google-docs")
                    >
                        "Open the steps"
                    </button>
                </p>
                <label>
                    "Client ID"
                    <input
                        type="text"
                        required
                        autocomplete="off"
                        placeholder="….apps.googleusercontent.com"
                        prop:value=id
                        on:input=move |ev| id.set(event_target_value(&ev))
                    />
                </label>
                <label>
                    "Client secret"
                    <input
                        type="password"
                        required
                        autocomplete="off"
                        prop:value=secret
                        on:input=move |ev| secret.set(event_target_value(&ev))
                    />
                </label>
            </Show>
            <fieldset>
                <legend>"Graphlo may use"</legend>
                <label class="choice">
                    <input type="radio" name="scope" prop:checked=move || !all.get() on:change=move |_| all.set(false) />
                    <span>"Only docs made in Graphlo"</span>
                </label>
                <label class="choice">
                    <input type="radio" name="scope" prop:checked=move || all.get() on:change=move |_| all.set(true) />
                    <span>
                        "All my Google Drive files"
                        <small>"Needed to add docs you already have, or that others put in the Graphlo folder"</small>
                    </span>
                </label>
            </fieldset>
            <Show when=move || busy.get()>
                <p class="hint" role="status">"Finish signing in in your browser, then come back here."</p>
            </Show>
            {move || error.get().map(|e| view! { <p class="error" role="alert">{e}</p> })}
            <div class="actions">
                <button type="button" on:click=move |_| app.dialog.set(Dialog::None)>"Cancel"</button>
                <button class="primary" disabled=move || busy.get()>"Sign in with Google"</button>
            </div>
        </form>
    }
        .into_any()
}

#[component]
fn AddDocs() -> impl IntoView {
    let app = App::get();
    let words = RwSignal::new(String::new());
    let found = RwSignal::new(None::<Result<Vec<Found>, String>>);
    let input = NodeRef::new();
    focus_soon(input);
    Effect::new(move || {
        let w = words.get();
        spawn_local(async move {
            gloo_timers::future::TimeoutFuture::new(250).await;
            if words.try_get_untracked().as_ref() != Some(&w) {
                return;
            }
            let got = app.backend.get_untracked().find(&w).await.map_err(|e| e.to_string());
            if words.try_get_untracked().as_ref() == Some(&w) {
                found.set(Some(got));
            }
        });
    });
    view! {
        <div class="box search">
            <input
                node_ref=input
                type="text"
                placeholder="Search your Google Docs by name"
                aria-label="Search your Google Docs by name"
                on:input=move |ev| words.set(event_target_value(&ev))
            />
            <div class="results">
                {move || match found.get() {
                    None => view! { <p class="hint">"Looking…"</p> }.into_any(),
                    Some(Err(e)) => view! { <p class="error">{e}</p> }.into_any(),
                    Some(Ok(list)) => {
                        let list: Vec<_> =
                            list.into_iter().filter(|f| app.tree.with(|t| t.get(&f.id).is_none())).collect();
                        if list.is_empty() {
                            return view! { <p class="hint">"Nothing left to add here."</p> }.into_any();
                        }
                        list.into_iter()
                            .map(|f| {
                                view! {
                                    <button on:click=move |_| app.adopt(f.clone())>
                                        <span>{f.title.clone()}</span>
                                        <small>"Add"</small>
                                    </button>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }
                }}
            </div>
            <p class="hint">"Adding a doc leaves the doc itself as it is."</p>
        </div>
    }
}

#[component]
fn Delete(id: String) -> impl IntoView {
    let app = App::get();
    let (title, kids) = app.tree.with_untracked(|t| {
        (t.get(&id).map(|p| p.title.clone()).unwrap_or_default(), t.children(Some(&id)).len())
    });
    let sample = app.backend.get_untracked() == crate::backend::Backend::Sample;
    view! {
        <div class="box">
            <h2>"Delete “" {title} "”?"</h2>
            <p>
                {if sample {
                    "This sample page will be gone for good."
                } else {
                    "The doc goes to the trash in Google Drive, where you can restore it for 30 days."
                }}
                {(kids > 0).then_some(" The pages inside it move up a level.")}
            </p>
            <div class="actions">
                <button on:click=move |_| app.dialog.set(Dialog::None)>"Cancel"</button>
                <button
                    class="danger"
                    on:click=move |_| {
                        app.dialog.set(Dialog::None);
                        app.delete(id.clone());
                    }
                >
                    "Delete page"
                </button>
            </div>
        </div>
    }
}

#[component]
fn Link(editor: Editor) -> impl IntoView {
    let app = App::get();
    let url = RwSignal::new(String::new());
    let input = NodeRef::new();
    focus_soon(input);
    let done = move |url: Option<String>| {
        app.dialog.set(Dialog::None);
        // After the dialog has handed the focus back.
        request_animation_frame(move || editor.set_link(url));
    };
    view! {
        <form
            class="box"
            on:submit=move |ev| {
                ev.prevent_default();
                let u = url.get_untracked().trim().to_string();
                let has_scheme = u.contains("://") || u.starts_with("mailto:");
                done(Some(if has_scheme { u } else { format!("https://{u}") }));
            }
        >
            <h2>"Link"</h2>
            <label>
                "Address"
                <input
                    node_ref=input
                    type="text"
                    required
                    placeholder="https://"
                    on:input=move |ev| url.set(event_target_value(&ev))
                />
            </label>
            <div class="actions">
                <button type="button" on:click=move |_| done(None)>"Remove link"</button>
                <button class="primary">"Set link"</button>
            </div>
        </form>
    }
}
