//! The panel with the doc's comments. They are Google Docs' own, tied to the
//! same words there and here.

use crate::app::{App, Picked};
use crate::backend::Backend;
use crate::keys::step_comment;
use graphlo_core::comments::{Action, Comment, Post};
use leptos::html::{Textarea, Ul};
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::future::Future;
use wasm_bindgen::JsCast;

/// Google takes no more than this in one comment, in UTF-16 units.
const MOST: usize = 2048;

/// Puts the keyboard on the comment that is lit up.
pub fn focus(app: App) {
    app.side.set(Some(crate::app::Side::Comments));
    request_animation_frame(|| {
        let el = document().query_selector(".thread.here").ok().flatten();
        if let Some(e) = el.and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = e.focus();
        }
    });
}

fn when(time: &str) -> String {
    moment(js_sys::Date::new(&time.into()).get_time())
}

/// A date and time to read, from milliseconds since 1970.
pub fn moment(time: f64) -> String {
    let d = js_sys::Date::new(&time.into());
    if d.get_time().is_nan() {
        return String::new();
    }
    let opts = js_sys::Object::new();
    for (k, v) in [("month", "short"), ("day", "numeric"), ("hour", "numeric"), ("minute", "2-digit")] {
        let _ = js_sys::Reflect::set(&opts, &k.into(), &v.into());
    }
    d.to_locale_string("default", &opts).into()
}

#[component]
pub fn CommentsPanel() -> impl IntoView {
    let app = App::get();
    let all = RwSignal::new(false);
    let list = NodeRef::<Ul>::new();
    let resolved = move || app.comments.with(|c| c.iter().filter(|c| c.resolved).count());
    let shown = Memo::new(move |_| {
        let (here, lit) = (app.current.get(), app.comment.get());
        app.comments.with(|c| {
            let on_page = |c: &Comment| c.place.as_ref().map(|p| &p.tab) == here.as_ref();
            let keep = |c: &&Comment| all.get() || !c.resolved || lit.as_ref() == Some(&c.id);
            let (mut page, rest): (Vec<_>, Vec<_>) = c.iter().filter(keep).cloned().partition(on_page);
            let first_elsewhere = page.len();
            page.extend(rest);
            (page, first_elsewhere)
        })
    });
    // Keeps the lit up comment in sight.
    Effect::new(move || {
        if app.comment.get().is_some() && list.get().is_some() {
            request_animation_frame(|| {
                if let Ok(Some(e)) = document().query_selector(".thread.here") {
                    crate::paint::nudge(&e);
                }
            });
        }
    });
    view! {
        <div class="side-top">
            <h2>"Comments"</h2>
            <span class="spring"></span>
            <Show when=move || { resolved() > 0 }>
                <button aria-pressed=move || all.get().to_string() on:click=move |_| all.update(|a| *a = !*a)>
                    {move || if all.get() { "Hide resolved".into() } else { format!("Show {} resolved", resolved()) }}
                </button>
            </Show>
            <button aria-label="Close" title="Close" on:click=move |_| app.side.set(None)>"✕"</button>
        </div>
        <div class="talk">
            {move || app.noting.get().map(|about| view! { <New about /> })}
            {move || {
                let none = shown.with(|s| s.0.is_empty()) && app.noting.with(Option::is_none);
                let text = if app.backend.get() == Backend::Sample {
                    "Comments come from Google Docs. Connect it to see and write them."
                } else {
                    "No comments. Select some text and press Ctrl+Alt+M to write one."
                };
                none.then(|| view! { <p class="hint">{text}</p> })
            }}
            <ul class="threads" node_ref=list>
                {move || {
                    let (list, split) = shown.get();
                    list.into_iter()
                        .enumerate()
                        .map(|(i, c)| {
                            view! {
                                {(i == split).then(|| view! { <li class="elsewhere">"Elsewhere in this doc"</li> })}
                                <Thread c />
                            }
                        })
                        .collect_view()
                }}
            </ul>
        </div>
    }
}

/// A text field with a button, that stays filled in when sending fails.
#[component]
fn Write<F, R>(label: &'static str, verb: &'static str, send: F, close: Callback<()>) -> impl IntoView
where
    F: Fn(String) -> R + Copy + Send + 'static,
    R: Future<Output = Result<(), String>> + 'static,
{
    let words = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let failed = RwSignal::new(None::<String>);
    let input = NodeRef::<Textarea>::new();
    Effect::new(move || {
        if let Some(i) = input.get() {
            request_animation_frame(move || drop(i.focus()));
        }
    });
    let go = move || {
        let text = words.get_untracked().trim().to_string();
        if text.is_empty() || busy.get_untracked() {
            return;
        }
        if text.encode_utf16().count() > MOST {
            return failed.set(Some(format!("Google Docs takes at most {MOST} characters.")));
        }
        busy.set(true);
        spawn_local(async move {
            let result = send(text).await;
            // The panel may have been closed, or drawn again, by now.
            let _ = busy.try_set(false);
            match result {
                Ok(()) => close.run(()),
                Err(e) => drop(failed.try_set(Some(e))),
            }
        });
    };
    view! {
        <div class="write">
            <textarea
                node_ref=input
                rows="2"
                placeholder=label
                aria-label=label
                on:input=move |ev| words.set(event_target_value(&ev))
                on:keydown=move |ev| {
                    ev.stop_propagation();
                    match ev.key().as_str() {
                        "Enter" if ev.ctrl_key() || ev.meta_key() => go(),
                        "Escape" => close.run(()),
                        _ => {}
                    }
                }
            ></textarea>
            {move || failed.get().map(|e| view! { <p class="error" role="alert">{e}</p> })}
            <div class="choose">
                <button
                    class="primary"
                    title="Ctrl+Enter"
                    disabled=move || busy.get() || words.with(|w| w.trim().is_empty())
                    on:click=move |_| go()
                >
                    {move || if busy.get() { "Sending…" } else { verb }}
                </button>
                <button on:click=move |_| close.run(())>"Cancel"</button>
            </div>
        </div>
    }
}

#[component]
fn New(about: Picked) -> impl IntoView {
    let app = App::get();
    let quote = about.text.clone();
    let about = StoredValue::new(about);
    view! {
        <div class="thread new-note">
            <blockquote>{quote}</blockquote>
            <Write
                label="Write a comment"
                verb="Comment"
                send=move |w| app.add_comment(about.get_value(), w)
                close=Callback::new(move |_| app.noting.set(None))
            />
        </div>
    }
}

#[component]
fn Thread(c: Comment) -> impl IntoView {
    let app = App::get();
    let id = StoredValue::new(c.id.clone());
    let replying = RwSignal::new(false);
    let failed = RwSignal::new(None::<String>);
    let run = move |f: std::pin::Pin<Box<dyn Future<Output = Result<(), String>>>>| {
        spawn_local(async move {
            if let Err(e) = f.await {
                let _ = failed.try_set(Some(e));
            }
        });
    };
    let action = if c.resolved { Action::Reopen } else { Action::Resolve };
    let toggle = move || run(Box::pin(app.resolve(id.get_value(), action)));
    let lost = c.place.is_none();
    let page = c.place.as_ref().map(|p| p.tab.clone());
    let page = move || {
        let tab = page.clone().filter(|t| app.current.with(|c| c.as_ref() != Some(t)))?;
        app.tree.with(|t| t.get(&tab).map(|p| p.title.clone()))
    };
    let first = c.posts.first().map(|p| p.id.clone());
    let whole = StoredValue::new(c.clone());
    let show = move || app.show_comment(&whole.get_value());
    view! {
        <li
            class="thread"
            class:here=move || app.comment.with(|c| c.as_ref().is_some_and(|c| id.with_value(|x| x == c)))
            class:resolved=c.resolved
            tabindex="0"
            on:click=move |_| show()
            on:keydown=move |ev| {
                if ev.ctrl_key() || ev.alt_key() || ev.meta_key() || ev.target() != ev.current_target() {
                    return;
                }
                match ev.key().to_lowercase().as_str() {
                    "r" => replying.set(true),
                    "e" => toggle(),
                    "j" | "k" => {
                        step_comment(app, if ev.key().eq_ignore_ascii_case("j") { 1 } else { -1 });
                        focus(app);
                    }
                    "u" => app.comment.set(None),
                    "enter" => show(),
                    _ => return,
                }
                ev.prevent_default();
            }
        >
            {move || page().map(|t| view! { <small class="on">{t}</small> })}
            {(!c.quote.is_empty()).then(|| view! { <blockquote>{c.quote.clone()}</blockquote> })}
            {lost.then(|| view! { <small>"The text this was about is gone."</small> })}
            {c.posts
                .into_iter()
                .map(|p| {
                    let whole = Some(&p.id) == first.as_ref();
                    view! { <PostView p comment=id.get_value() whole run=Callback::new(run) /> }
                })
                .collect_view()}
            {move || failed.get().map(|e| view! { <p class="error" role="alert">{e}</p> })}
            <Show
                when=move || replying.get()
                fallback=move || {
                    view! {
                        <div class="choose">
                            <button on:click=move |ev| {
                                ev.stop_propagation();
                                replying.set(true);
                            }>"Reply"</button>
                            <button on:click=move |ev| {
                                ev.stop_propagation();
                                toggle();
                            }>{if action == Action::Resolve { "Resolve" } else { "Reopen" }}</button>
                        </div>
                    }
                }
            >
                <Write
                    label="Reply"
                    verb="Reply"
                    send=move |w| app.reply(id.get_value(), w)
                    close=Callback::new(move |_| {
                        let _ = replying.try_set(false);
                    })
                />
            </Show>
        </li>
    }
}

type Job = std::pin::Pin<Box<dyn Future<Output = Result<(), String>>>>;

#[component]
fn PostView(p: Post, comment: String, whole: bool, run: Callback<Job>) -> impl IntoView {
    let app = App::get();
    let sure = RwSignal::new(false);
    let ids = StoredValue::new((comment, (!whole).then(|| p.id.clone())));
    let label = if whole { "Delete this comment and its replies?" } else { "Delete this reply?" };
    // Google keeps the replies that did something.
    let mine = p.mine && p.action.is_none();
    let text = match p.action {
        Some(Action::Resolve) if p.text.is_empty() => "Marked as resolved".into(),
        Some(Action::Reopen) if p.text.is_empty() => "Reopened".into(),
        _ => p.text,
    };
    view! {
        <div class="post">
            <strong>{p.author}</strong>
            <time>{when(&p.time)}</time>
            {mine
                .then(|| {
                    view! {
                        <button class="bin" aria-label="Delete" title="Delete" on:click=move |ev| {
                            ev.stop_propagation();
                            sure.set(true);
                        }>"✕"</button>
                    }
                })}
            <p>{text}</p>
            <Show when=move || sure.get()>
                <div class="choose" on:click=|ev| ev.stop_propagation()>
                    <span>{label}</span>
                    <button class="danger" on:click=move |_| {
                        sure.set(false);
                        let (c, p) = ids.get_value();
                        run.run(Box::pin(app.delete_comment(c, p)));
                    }>"Delete"</button>
                    <button on:click=move |_| sure.set(false)>"Keep"</button>
                </div>
            </Show>
        </div>
    }
}
