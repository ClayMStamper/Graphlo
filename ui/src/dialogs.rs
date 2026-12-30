use crate::app::{App, Dialog};
use crate::backend::Found;
use crate::editor::{path, Editor};
use crate::keys;
use crate::shell;
use crate::updates::{UpdateSettings, Updates};
use leptos::html::{Dialog as DialogEl, Input};
use leptos::prelude::*;
use leptos::task::spawn_local;

#[component]
pub fn Dialogs(editor: Editor, updates: Updates) -> impl IntoView {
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
                Dialog::OpenDoc => view! { <OpenDoc /> }.into_any(),
                Dialog::Delete(id) => view! { <Delete id /> }.into_any(),
                Dialog::Settings => view! { <Settings updates /> }.into_any(),
                Dialog::Shortcuts => view! { <Shortcuts /> }.into_any(),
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
    let all = RwSignal::new(app.account.with_untracked(|a| a.all_docs || !a.configured));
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
                // Signing in may have opened the list of docs already.
                Ok(()) if app.dialog.get_untracked() == Dialog::Connect => app.dialog.set(Dialog::None),
                Ok(()) => {}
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
                        <small>"Needed to open docs you already have"</small>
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
fn OpenDoc() -> impl IntoView {
    let app = App::get();
    let words = RwSignal::new(String::new());
    let found = RwSignal::new(None::<Result<Vec<Found>, String>>);
    let input = NodeRef::new();
    focus_soon(input);
    Effect::new(move |before: Option<()>| {
        let w = words.get();
        spawn_local(async move {
            if before.is_some() {
                gloo_timers::future::TimeoutFuture::new(250).await;
            }
            if words.try_get_untracked().as_ref() != Some(&w) {
                return;
            }
            let got = app.backend.get_untracked().docs(&w).await.map_err(|e| e.to_string());
            if words.try_get_untracked().as_ref() == Some(&w) {
                found.set(Some(got));
            }
        });
    });
    let make = move |_| {
        let name = words.get_untracked().trim().to_string();
        app.dialog.set(Dialog::None);
        app.create_book(if name.is_empty() { "Untitled".into() } else { name });
    };
    view! {
        <div class="box search">
            <input
                node_ref=input
                type="text"
                placeholder="Open a Google Doc by name"
                aria-label="Open a Google Doc by name"
                on:input=move |ev| words.set(event_target_value(&ev))
            />
            <div class="results">
                {move || match found.get() {
                    None => view! { <p class="hint">"Looking…"</p> }.into_any(),
                    Some(Err(e)) => view! { <p class="error">{e}</p> }.into_any(),
                    Some(Ok(list)) if list.is_empty() => {
                        view! { <p class="hint">"No doc by that name."</p> }.into_any()
                    }
                    Some(Ok(list)) => {
                        list.into_iter()
                            .map(|f| {
                                let here = app.book.with(|b| b.as_ref().is_some_and(|b| b.id == f.id));
                                view! {
                                    <button
                                        aria-selected=here.to_string()
                                        on:click=move |_| {
                                            app.dialog.set(Dialog::None);
                                            app.open_book(f.clone(), None);
                                        }
                                    >
                                        <span>{f.title.clone()}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                            .into_any()
                    }
                }}
            </div>
            <Show when=move || !app.account.with(|a| a.all_docs)>
                <p class="hint">
                    "Only docs made in Graphlo are listed. "
                    <button class="link" on:click=move |_| app.dialog.set(Dialog::Connect)>
                        "Let it open your other docs"
                    </button>
                </p>
            </Show>
            <div class="actions">
                <button on:click=make>
                    {move || {
                        let w = words.get();
                        if w.trim().is_empty() { "New doc".to_string() } else { format!("New doc “{}”", w.trim()) }
                    }}
                </button>
            </div>
        </div>
    }
}

#[component]
fn Delete(id: String) -> impl IntoView {
    let app = App::get();
    let (title, kids) = app.tree.with_untracked(|t| {
        (t.get(&id).map(|p| p.title.clone()).unwrap_or_default(), t.clone().remove(&id).len() - 1)
    });
    let sample = app.backend.get_untracked() == crate::backend::Backend::Sample;
    view! {
        <div class="box">
            <h2>"Delete “" {title} "”?"</h2>
            <p>
                {match kids {
                    0 => String::new(),
                    1 => "The page inside it is deleted too. ".into(),
                    n => format!("The {n} pages inside it are deleted too. "),
                }}
                {if sample {
                    "This is a sample page, so it will be gone for good."
                } else {
                    "Tabs do not go to a trash. To get one back, use the doc's version history in Google Docs."
                }}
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
    let old = editor.link_here().unwrap_or_default();
    let url = RwSignal::new(old.clone());
    let had = !old.is_empty();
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
                let has_scheme = u.contains("://") || u.starts_with("mailto:") || u.starts_with('#');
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
                    value=old
                    placeholder="https://"
                    on:input=move |ev| url.set(event_target_value(&ev))
                />
            </label>
            <div class="actions">
                {had.then(|| view! { <button type="button" on:click=move |_| done(None)>"Remove link"</button> })}
                <button type="button" on:click=move |_| app.dialog.set(Dialog::None)>"Cancel"</button>
                <button class="primary">"Set link"</button>
            </div>
        </form>
    }
}

#[component]
fn Settings(updates: Updates) -> impl IntoView {
    let app = App::get();
    let account = move || app.account.get();
    view! {
        <div class="box settings">
            <h2>"Settings"</h2>
            <UpdateSettings updates />
            <h3>"Google"</h3>
            <p>
                {move || match (account().signed_in, account().all_docs) {
                    (false, _) => "Not connected.",
                    (true, true) => "Connected, with access to all your docs.",
                    (true, false) => "Connected, with access to docs made in Graphlo.",
                }}
            </p>
            <button on:click=move |_| app.dialog.set(Dialog::Connect)>
                {move || if account().signed_in { "Change access" } else { "Connect Google Docs" }}
            </button>
            <h3>"Keyboard"</h3>
            <button on:click=move |_| app.dialog.set(Dialog::Shortcuts)>"Show shortcuts"</button>
            <div class="actions">
                <button class="primary" on:click=move |_| app.dialog.set(Dialog::None)>"Close"</button>
            </div>
        </div>
    }
}

#[component]
fn Shortcuts() -> impl IntoView {
    let app = App::get();
    let mac = window().navigator().user_agent().is_ok_and(|u| u.contains("Mac"));
    let name = move |k: &str| if mac { k.replace("Ctrl", "⌘").replace("Alt", "Option") } else { k.to_string() };
    view! {
        <div class="box shortcuts">
            <h2>"Keyboard shortcuts"</h2>
            {keys::LIST
                .into_iter()
                .map(|(title, list)| {
                    view! {
                        <h3>{title}</h3>
                        <dl>
                            {list
                                .iter()
                                .map(|(what, key)| view! { <div><dt>{*what}</dt><dd>{name(key)}</dd></div> })
                                .collect_view()}
                        </dl>
                    }
                })
                .collect_view()}
            <div class="actions">
                <button class="primary" on:click=move |_| app.dialog.set(Dialog::None)>"Close"</button>
            </div>
        </div>
    }
}
