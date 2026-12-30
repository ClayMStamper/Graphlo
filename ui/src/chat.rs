//! The chat with an AI service about the doc. It answers in text, and suggests
//! edits that do nothing until they are accepted here. Every chat is saved, and
//! can be gone on with later.

use crate::app::{App, Side, Status};
use crate::editor::{go_to, Editor};
use crate::notes::moment;
use crate::shell::{self, Ask, ChatEntry, Event, Service};
use crate::{dom, store};
use graphlo_core::assist::{self, Edit, Part};
use graphlo_core::doc::Doc;
use graphlo_core::thread::{self, Fate, Thread, Turn};
use leptos::html::{Div, Textarea};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use wasm_bindgen::JsCast;

const CHOICE: &str = "graphlo.ai";

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Choice {
    service: String,
    model: String,
    effort: String,
}

#[derive(Clone, Copy)]
pub struct Chat {
    app: App,
    editor: Editor,
    services: RwSignal<Option<Result<Vec<Service>, String>>>,
    choice: RwSignal<Choice>,
    /// All that is saved of this chat, except for its turns.
    thread: RwSignal<Thread>,
    turns: RwSignal<Vec<RwSignal<Turn>>>,
    /// The saved chats about this doc, and whether they are being shown.
    saved: RwSignal<Vec<ChatEntry>>,
    listing: RwSignal<bool>,
    draft: RwSignal<String>,
    /// The pages as the service last got them.
    sent: StoredValue<String>,
    seen: StoredValue<Arc<HashMap<String, Doc>>>,
    busy: RwSignal<bool>,
    run: RwSignal<Option<u32>>,
    /// Goes up with every question and whenever one is dropped, to tell late
    /// answers.
    talk: RwSignal<u32>,
}

impl Chat {
    pub fn new(app: App, editor: Editor) -> Chat {
        let c = Chat {
            app,
            editor,
            services: RwSignal::new(None),
            choice: RwSignal::new(store::get(CHOICE).unwrap_or_default()),
            thread: RwSignal::new(Thread::default()),
            turns: RwSignal::new(vec![]),
            saved: RwSignal::new(vec![]),
            listing: RwSignal::new(false),
            draft: RwSignal::new(String::new()),
            sent: StoredValue::new(String::new()),
            seen: StoredValue::new(Arc::default()),
            busy: RwSignal::new(false),
            run: RwSignal::new(None),
            talk: RwSignal::new(0),
        };
        Effect::new(move || store::set(CHOICE, &c.choice.get()));
        // A conversation is about one doc.
        Effect::new(move |before: Option<Option<String>>| {
            let now = app.book.with(|b| b.as_ref().map(|b| b.id.clone()));
            if before.as_ref() != Some(&now) {
                c.restart();
                c.saved.set(vec![]);
                c.look_for_chats();
            }
            now
        });
        c
    }

    fn look_for_services(self) {
        spawn_local(async move { self.services.set(Some(shell::ai_services().await)) });
    }

    fn service(self) -> Option<Service> {
        let id = self.choice.with(|c| c.service.clone());
        self.services.with(|s| {
            let all = s.as_ref()?.as_ref().ok()?;
            all.iter().find(|s| s.id == id).or(all.first()).cloned()
        })
    }

    fn restart(self) {
        self.stop();
        self.talk.update(|t| *t += 1);
        self.turns.set(vec![]);
        self.thread.set(Thread::default());
        self.listing.set(false);
        self.sent.set_value(String::new());
    }

    // ---- Saved chats ----

    fn look_for_chats(self) {
        let book = self.app.book_id();
        if book.is_empty() || !shell::is_desktop() {
            return;
        }
        spawn_local(async move {
            let found = shell::chats_list(&book).await;
            if let (Ok(l), true) = (found, self.app.book_id() == book) {
                self.saved.set(l);
            }
        });
    }

    /// Writes down the chat as it is now.
    fn save(self) {
        let mut thread = self.thread.get_untracked();
        if thread.id.is_empty() || !thread.can_write() {
            return;
        }
        thread.turns = self.turns.with_untracked(|t| t.iter().map(|t| t.get_untracked()).collect());
        spawn_local(async move {
            let done = match thread.write() {
                Ok(text) => shell::chat_write(&thread.book, &thread.id, &text).await,
                Err(e) => Err(e),
            };
            match done {
                Ok(()) => self.look_for_chats(),
                Err(e) => self.app.status.set(Status::Problem(e)),
            }
        });
    }

    fn open(self, id: String) {
        self.restart();
        let (book, talk) = (self.app.book_id(), self.talk.get_untracked());
        spawn_local(async move {
            let read = shell::chat_read(&book, &id).await.and_then(|t| thread::read(&t));
            if self.talk.get_untracked() != talk {
                return;
            }
            match read {
                Ok(mut t) => {
                    // The file's name and place count, whatever it says itself.
                    (t.id, t.book) = (id, book);
                    self.turns.set(std::mem::take(&mut t.turns).into_iter().map(RwSignal::new).collect());
                    let known = untrack(|| self.services.with(|s| {
                        let all = s.as_ref().and_then(|s| s.as_ref().ok());
                        all.and_then(|all| all.iter().find(|s| s.id == t.service)).cloned()
                    }));
                    if let Some(s) = known {
                        let has = |l: &[(String, String)], v: &str| l.iter().any(|(id, _)| id == v);
                        if has(&s.models, &t.model) && has(&s.efforts, &t.effort) {
                            self.choice.set(Choice { service: s.id, model: t.model.clone(), effort: t.effort.clone() });
                        }
                    } else {
                        t.session = None; // It was with a service that is not here.
                    }
                    self.thread.set(t);
                }
                Err(e) => self.app.status.set(Status::Problem(format!("This chat could not be opened: {e}"))),
            }
        });
    }

    fn forget(self, id: String) {
        let book = self.app.book_id();
        if self.thread.with_untracked(|t| t.id == id) {
            self.restart();
            self.listing.set(true);
        }
        spawn_local(async move {
            if let Err(e) = shell::chat_delete(&book, &id).await {
                self.app.status.set(Status::Problem(e));
            }
            self.look_for_chats();
        });
    }

    fn stop(self) {
        if let Some(run) = self.run.get_untracked() {
            spawn_local(shell::ai_stop(run));
            // It may not have got as far as remembering the doc.
            self.sent.set_value(String::new());
        }
        self.run.set(None);
        if self.busy.get_untracked() {
            self.talk.update(|t| *t += 1);
            self.busy.set(false);
            self.save();
        }
    }

    /// What goes along with a question: the doc, unless the service has it
    /// already, what is selected, and the comments on this page.
    fn material(self) -> String {
        let app = self.app;
        let here = app.current.get_untracked();
        let mut seen = HashMap::new();
        let context = app.tree.with_untracked(|t| {
            for (id, _) in t.walk() {
                seen.extend(app.page_doc(&id).map(|d| (id, d)));
            }
            assist::context(t, |id| seen.get(id).cloned(), here.as_deref())
        });
        let mut out = String::new();
        if self.sent.with_value(|s| *s != context) {
            out.push_str(&context);
            self.sent.set_value(context);
            self.seen.set_value(Arc::new(seen));
        } else {
            out.push_str("(The doc is unchanged.)");
        }
        if let Some(p) = app.picked.get_untracked() {
            let (a, b) = (assist::line_at(&p.doc, p.from), assist::line_at(&p.doc, p.to.max(1) - 1));
            out.push_str(&format!("\n<selection page=\"{}\" lines=\"{a}-{b}\">\n{}\n</selection>", p.tab, p.text));
        }
        let comments: Vec<String> = app.comments.with_untracked(|all| {
            all.iter()
                .filter(|c| !c.resolved)
                .filter_map(|c| {
                    let (tab, from, _) = app.place_of(c)?;
                    let line = assist::line_at(&app.page_doc(&tab)?, from);
                    let posts: Vec<_> = c.posts.iter().map(|p| format!("{}: {}", p.author, p.text)).collect();
                    (Some(&tab) == here.as_ref())
                        .then(|| format!("line {line}, on \"{}\": {}", c.quote, posts.join(" / ")))
                })
                .collect()
        });
        if !comments.is_empty() {
            out.push_str(&format!("\n<comments page-on-screen>\n{}\n</comments>", comments.join("\n")));
        }
        out
    }

    fn send(self) {
        let words = self.draft.get_untracked().trim().to_string();
        let Some(service) = untrack(|| self.service()).filter(|s| s.help.is_empty()) else { return };
        let closed = self.app.book.with_untracked(Option::is_none) || !self.thread.with_untracked(Thread::can_write);
        if words.is_empty() || self.busy.get_untracked() || closed {
            return;
        }
        self.listing.set(false);
        let about = self.app.picked.get_untracked().map(|p| p.text);
        let choice = self.choice.get_untracked();
        let now = js_sys::Date::now();
        self.thread.update(|t| {
            if t.id.is_empty() {
                t.id = format!("{:x}-{:x}", now as u64, (js_sys::Math::random() * 4e9) as u64);
                t.book = self.app.book_id();
                t.title = thread::title(&words);
                t.created = now;
            }
            if t.service != service.id {
                t.session = None;
            }
            (t.service, t.model, t.effort) = (service.id.clone(), choice.model.clone(), choice.effort.clone());
            t.updated = now;
        });
        let material = self.material();
        // Said before with another service, or before this one lost track.
        let told = self.thread.with_untracked(|t| t.session.is_some()) || self.turns.with_untracked(Vec::is_empty);
        let before = if told { String::new() } else { self.transcript() };
        let answer = RwSignal::new(Turn { seen: self.seen.with_value(|s| (**s).clone()), ..Default::default() });
        let asked = RwSignal::new(Turn { mine: true, text: words.clone(), about, ..Default::default() });
        let first = format!("{before}{material}\n\n{words}");
        let story = self.transcript();
        self.turns.update(|t| t.extend([asked, answer]));
        self.draft.set(String::new());
        self.busy.set(true);
        self.save(); // So that the question is there even if this goes wrong.
        self.talk.update(|t| *t += 1);
        let talk = self.talk.get_untracked();
        let current = move || self.talk.get_untracked() == talk;
        spawn_local(async move {
            let session = self.thread.with_untracked(|t| t.session.clone());
            let mut lost = self.ask(&service.id, &choice, session, first, answer, current).await;
            if lost && current() {
                // The service has forgotten the conversation. We have not.
                self.thread.update(|t| t.session = None);
                self.sent.set_value(String::new());
                let material = self.material();
                answer.update(|t| t.seen = self.seen.with_value(|s| (**s).clone()));
                let all = format!("{story}{material}\n\n{words}");
                lost = self.ask(&service.id, &choice, None, all, answer, current).await;
            }
            if lost {
                answer.update(|t| t.failed = Some("This conversation could not be continued.".into()));
            }
            if current() {
                self.run.set(None);
                self.busy.set(false);
                self.thread.update(|t| t.updated = js_sys::Date::now());
                self.save();
            }
        });
    }

    fn transcript(self) -> String {
        let turns: Vec<Turn> = self.turns.with_untracked(|t| t.iter().map(|t| t.get_untracked()).collect());
        if turns.is_empty() { String::new() } else { Thread { turns, ..Default::default() }.transcript() }
    }

    /// Asks once, and writes what comes back into `answer`. Returns whether the
    /// service no longer knows the conversation.
    async fn ask(
        self,
        service: &str,
        choice: &Choice,
        session: Option<String>,
        prompt: String,
        answer: RwSignal<Turn>,
        current: impl Fn() -> bool,
    ) -> bool {
        let fail = move |e: String| {
            answer.update(|t| t.failed = Some(e));
            // It may not have got the doc. Send it again next time.
            self.sent.set_value(String::new());
        };
        let run = shell::ai_start(Ask {
            service,
            model: &choice.model,
            effort: &choice.effort,
            session: session.as_deref(),
            instructions: assist::INSTRUCTIONS,
            prompt: &prompt,
        })
        .await;
        let run = match run {
            Ok(run) => run,
            Err(e) => {
                fail(e);
                return false;
            }
        };
        if !current() {
            shell::ai_stop(run).await;
            return false;
        }
        self.run.set(Some(run));
        loop {
            let some = match shell::ai_next(run).await {
                Ok(s) if !s.is_empty() => s,
                Ok(_) => return false,
                Err(e) => {
                    fail(e);
                    return false;
                }
            };
            if !current() || self.run.get_untracked() != Some(run) {
                return false;
            }
            let mut text = String::new();
            for e in some {
                match e {
                    Event::Session { id } => self.thread.update(|t| t.session = Some(id)),
                    Event::Thinking => {}
                    Event::Lost => return true,
                    Event::Text { text: t } => text.push_str(&t),
                    Event::Failed { message } => fail(message),
                }
            }
            if !text.is_empty() {
                answer.update(|t| t.text.push_str(&text));
            }
        }
    }

    fn decide(self, turn: RwSignal<Turn>, at: usize, fate: Fate) {
        turn.update(|t| {
            t.fates.insert(at, fate);
        });
        self.save();
    }

    /// Makes one of the edits of an answer.
    fn accept(self, turn: RwSignal<Turn>, at: usize) {
        let t = turn.get_untracked();
        let parts = assist::parts(&t.text);
        let Some(Part::Edit(Ok(edit))) = parts.get(at) else { return };
        let done: Vec<&Edit> = parts
            .iter()
            .enumerate()
            .filter(|(i, _)| t.fates.get(i).is_some_and(|f| f.is(Fate::ACCEPTED)))
            .filter_map(|(_, p)| if let Part::Edit(Ok(e)) = p { Some(e) } else { None })
            .filter(|e| e.page() == edit.page())
            .collect();
        let page = edit.page().to_string();
        let made = match (t.seen.get(&page), self.app.page_doc(&page)) {
            (Some(seen), Some(now)) => assist::accept(seen, &done, edit, &now),
            _ => Err("That page is no longer there.".into()),
        };
        let fate = match made {
            Ok(doc) => {
                if self.app.current.get_untracked().as_ref() == Some(&page) {
                    self.editor.accept(doc);
                } else {
                    self.app.put(page, doc);
                }
                Fate::new(Fate::ACCEPTED, "")
            }
            Err(e) => Fate::new(Fate::REFUSED, &e),
        };
        self.decide(turn, at, fate);
    }
}

#[component]
pub fn ChatPanel(chat: Chat) -> impl IntoView {
    let app = chat.app;
    if chat.services.with_untracked(|s| !matches!(s, Some(Ok(l)) if l.iter().any(|s| s.help.is_empty()))) {
        chat.look_for_services();
    }
    let input = NodeRef::<Textarea>::new();
    let scroll = NodeRef::<Div>::new();
    Effect::new(move || {
        if let Some(i) = input.get() {
            request_animation_frame(move || drop(i.focus()));
        }
    });
    // Follows the answer as it grows, unless someone scrolled up to read.
    Effect::new(move |count: Option<usize>| {
        let turns = chat.turns.get();
        if let Some(t) = turns.last() {
            t.track();
        }
        let n = turns.len();
        if let Some(el) = scroll.get() {
            let near = el.scroll_height() - el.scroll_top() - el.client_height() < 120;
            if near || count != Some(n) {
                request_animation_frame(move || el.set_scroll_top(el.scroll_height()));
            }
        }
        n
    });
    let service = Memo::new(move |_| chat.service());
    let name = move || service.with(|s| s.as_ref().map_or("AI".into(), |s| s.name.clone()));
    let pick = move |label: &'static str, list: fn(&Service) -> &Vec<(String, String)>, get: fn(&mut Choice) -> &mut String| {
        view! {
            <select
                aria-label=label
                title=label
                on:change=move |ev| chat.choice.update(|c| *get(c) = event_target_value(&ev))
            >
                {move || {
                    let now = get(&mut chat.choice.get()).clone();
                    service
                        .with(|s| s.as_ref().map(|s| list(s).clone()).unwrap_or_default())
                        .into_iter()
                        .map(|(id, name)| {
                            let on = id == now;
                            view! { <option value=id selected=on>{name}</option> }
                        })
                        .collect_view()
                }}
            </select>
        }
    };
    view! {
        <div class="side-top">
            <h2>{name}</h2>
            <Show when=move || chat.services.with(|s| matches!(s, Some(Ok(l)) if l.len() > 1))>
                <select
                    aria-label="AI service"
                    on:change=move |ev| {
                        let service = event_target_value(&ev);
                        chat.choice.set(Choice { service, ..Default::default() });
                        chat.restart();
                    }
                >
                    {move || {
                        let now = service.with(|s| s.as_ref().map(|s| s.id.clone()));
                        let all = chat.services.with(|s| s.clone().and_then(Result::ok)).unwrap_or_default();
                        all.into_iter()
                            .map(|s| {
                                let on = Some(&s.id) == now.as_ref();
                                view! { <option value=s.id selected=on>{s.name}</option> }
                            })
                            .collect_view()
                    }}
                </select>
            </Show>
            <span class="spring"></span>
            <Show when=move || chat.turns.with(|t| !t.is_empty())>
                <Show when=move || chat.saved.with(|s| !s.is_empty())>
                    <button
                        aria-pressed=move || chat.listing.get().to_string()
                        on:click=move |_| chat.listing.update(|l| *l = !*l)
                    >
                        "Chats"
                    </button>
                </Show>
                <button on:click=move |_| chat.restart()>"New chat"</button>
            </Show>
            <button aria-label="Close" title="Close (Ctrl+J)" on:click=move |_| app.side.set(None)>"✕"</button>
        </div>
        <div class="talk" node_ref=scroll>
            <Show when=move || chat.turns.with(Vec::is_empty) && !chat.listing.get()>
                {move || match (chat.services.get(), service.get()) {
                    (None, _) => ().into_any(),
                    (Some(Err(e)), _) => view! { <p class="hint">{e}</p> }.into_any(),
                    (_, Some(s)) if !s.help.is_empty() => {
                        view! {
                            <p class="hint">{s.help}</p>
                            <button class="try" on:click=move |_| chat.look_for_services()>"Try again"</button>
                        }
                            .into_any()
                    }
                    (_, s) => {
                        let name = s.map(|s| s.name).unwrap_or_default();
                        view! {
                            <p class="hint">
                                "Ask about this doc, or ask for changes. Select text first to talk about just that. Changes wait here until you accept them."
                            </p>
                            <p class="hint">
                                {format!("The text of this doc is sent to {name} with your question, through your own sign-in.")}
                            </p>
                        }
                            .into_any()
                    }
                }}
            </Show>
            <Show when=move || (chat.listing.get() || chat.turns.with(Vec::is_empty)) && chat.saved.with(|s| !s.is_empty())>
                <h3 class="elsewhere">"Earlier chats about this doc"</h3>
                <ul class="chats">
                    <For each=move || chat.saved.get() key=|c| (c.id.clone(), c.updated as u64) let:c>
                        <Saved chat c />
                    </For>
                </ul>
            </Show>
            <div class:hidden=move || chat.listing.get()>
                <For each=move || chat.turns.get() key=|t| *t let:turn>
                    <TurnView chat turn />
                </For>
            </div>
            <Show when=move || !chat.thread.with(Thread::can_write)>
                <p class="hint">"This chat was saved by a newer version of Graphlo. Update Graphlo to go on with it."</p>
            </Show>
        </div>
        <div class="ask">
            {move || {
                app.picked
                    .get()
                    .map(|p| {
                        view! {
                            <div class="about">
                                <span>{p.text}</span>
                                <button aria-label="Leave the selection out" title="Leave the selection out" on:click=move |_| app.picked.set(None)>
                                    "✕"
                                </button>
                            </div>
                        }
                    })
            }}
            <textarea
                node_ref=input
                rows="3"
                placeholder="Ask, or describe a change"
                aria-label="Message"
                prop:value=move || chat.draft.get()
                on:input=move |ev| chat.draft.set(event_target_value(&ev))
                on:keydown=move |ev| {
                    if ev.key() == "Enter" && !ev.shift_key() && !ev.is_composing() {
                        ev.prevent_default();
                        chat.send();
                    }
                }
            ></textarea>
            <div class="with">
                {pick("Model", |s| &s.models, |c| &mut c.model)}
                {pick("Effort", |s| &s.efforts, |c| &mut c.effort)}
                <span class="spring"></span>
                {move || {
                    if chat.busy.get() {
                        view! { <button class="stop" on:click=move |_| chat.stop()>"Stop"</button> }.into_any()
                    } else {
                        let ready = move || {
                            !chat.draft.with(|d| d.trim().is_empty()) && service.with(|s| s.as_ref().is_some_and(|s| s.help.is_empty()))
                        };
                        view! {
                            <button class="primary" disabled=move || !ready() on:click=move |_| chat.send()>"Send"</button>
                        }
                            .into_any()
                    }
                }}
            </div>
        </div>
    }
}

/// One chat in the list.
#[component]
fn Saved(chat: Chat, c: ChatEntry) -> impl IntoView {
    let id = StoredValue::new(c.id);
    let sure = RwSignal::new(false);
    let here = move || chat.thread.with(|t| id.with_value(|i| t.id == *i));
    view! {
        <li class:here=here>
            <Show
                when=move || sure.get()
                fallback=move || {
                    view! {
                        <button class="open" on:click=move |_| if here() { chat.listing.set(false) } else { chat.open(id.get_value()) }>
                            <span>{c.title.clone()}</span>
                            <small>{moment(c.updated)}</small>
                        </button>
                        <button class="bin" aria-label="Delete this chat" title="Delete this chat" on:click=move |_| sure.set(true)>"✕"</button>
                    }
                }
            >
                <div class="choose">
                    <span>"Delete this chat?"</span>
                    <button class="danger" on:click=move |_| chat.forget(id.get_value())>"Delete"</button>
                    <button on:click=move |_| sure.set(false)>"Keep"</button>
                </div>
            </Show>
        </li>
    }
}

#[component]
fn TurnView(chat: Chat, turn: RwSignal<Turn>) -> impl IntoView {
    let app = chat.app;
    if turn.with_untracked(|t| t.mine) {
        let t = turn.get_untracked();
        return view! {
            <div class="mine">
                {t.about.map(|a| view! { <blockquote>{a}</blockquote> })}
                <p>{t.text}</p>
            </div>
        }
        .into_any();
    }
    let parts = Memo::new(move |_| turn.with(|t| assist::parts(&t.text)));
    let last = move || chat.turns.with(|t| t.last() == Some(&turn));
    let open = move || {
        turn.with(|t| {
            parts.with(|p| {
                let free = |(i, p): (usize, &Part)| (matches!(p, Part::Edit(Ok(_))) && !t.fates.contains_key(&i)).then_some(i);
                p.iter().enumerate().filter_map(free).collect::<Vec<_>>()
            })
        })
    };
    view! {
        <div class="answer">
            {move || {
                parts
                    .get()
                    .into_iter()
                    .enumerate()
                    .map(|(at, p)| match p {
                        Part::Text(text) => {
                            let html = app.tree.with_untracked(|t| {
                                dom::render(&assist::read_text(&text), t, &app.book_id())
                            });
                            view! {
                                <div
                                    class="said"
                                    inner_html=html
                                    on:click=move |ev| {
                                        let link = ev
                                            .target()
                                            .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                                            .and_then(|e| e.closest("a[href]").ok().flatten())
                                            .and_then(|a| a.get_attribute("href"));
                                        if let Some(url) = link {
                                            ev.prevent_default();
                                            go_to(app, &url);
                                        }
                                    }
                                ></div>
                            }
                                .into_any()
                        }
                        Part::Edit(Ok(edit)) => view! { <Suggestion chat turn at edit /> }.into_any(),
                        Part::Edit(Err(e)) => view! { <p class="error">{e}</p> }.into_any(),
                        Part::Unfinished => {
                            let text = if last() && chat.busy.get_untracked() { "Writing a change…" } else { "This change was cut off." };
                            view! { <p class="hint">{text}</p> }.into_any()
                        }
                    })
                    .collect_view()
            }}
            <Show when=move || { open().len() > 1 && !(last() && chat.busy.get()) }>
                <button class="all" on:click=move |_| open().into_iter().for_each(|i| chat.accept(turn, i))>
                    {move || format!("Accept all {}", open().len())}
                </button>
            </Show>
            <Show when=move || last() && chat.busy.get() && turn.with(|t| t.text.is_empty())>
                <p class="hint" role="status">"Thinking…"</p>
            </Show>
            {move || turn.with(|t| t.failed.clone()).map(|e| view! { <p class="error" role="alert">{e}</p> })}
        </div>
    }
    .into_any()
}

/// One edit, with what it takes out and puts in.
#[component]
fn Suggestion(chat: Chat, turn: RwSignal<Turn>, at: usize, edit: Edit) -> impl IntoView {
    let app = chat.app;
    let page = StoredValue::new(edit.page().to_string());
    let seen = turn.with_untracked(|t| t.seen.get(edit.page()).cloned()).unwrap_or_default();
    let look = edit.preview(&seen);
    let title = move || {
        app.tree.with(|t| page.with_value(|p| t.get(p).map(|p| p.title.clone()))).unwrap_or("A page that is gone".into())
    };
    let fate = Memo::new(move |_| turn.with(|t| t.fates.get(&at).cloned()));
    let lines = |l: Vec<String>| l.join("\n");
    view! {
        <div class="edit" class:settled=move || fate.get().is_some_and(|f| !f.is(Fate::ACCEPTED))>
            <button class="where" on:click=move |_| app.open(&page.get_value())>{title}</button>
            {(!look.out.is_empty()).then(|| view! { <del>{lines(look.out)}</del> })}
            {(!look.new.is_empty()).then(|| view! { <ins>{lines(look.new)}</ins> })}
            {move || match fate.get() {
                None => {
                    view! {
                        <div class="choose">
                            <button class="primary" on:click=move |_| chat.accept(turn, at)>"Accept"</button>
                            <button on:click=move |_| chat.decide(turn, at, Fate::new(Fate::DISMISSED, ""))>"Dismiss"</button>
                        </div>
                    }
                        .into_any()
                }
                Some(f) if f.is(Fate::ACCEPTED) => view! { <small>"Accepted"</small> }.into_any(),
                Some(f) if f.is(Fate::REFUSED) => view! { <small class="error">{f.why}</small> }.into_any(),
                Some(_) => view! { <small>"Dismissed"</small> }.into_any(),
            }}
        </div>
    }
}

/// The buttons at the top right that open the panels.
#[component]
pub fn SideButtons() -> impl IntoView {
    let app = App::get();
    let open = move || app.comments.with(|c| c.iter().filter(|c| !c.resolved).count());
    let button = move |side: Side, title: &'static str| {
        (title, move || (app.side.get() == Some(side)).to_string(), move |_| crate::keys::toggle(app, side))
    };
    let (t1, on1, go1) = button(Side::Comments, "Comments (Ctrl+Alt+Shift+A)");
    let (t2, on2, go2) = button(Side::Chat, "Chat about this doc (Ctrl+J)");
    view! {
        <div class="side-buttons">
            <button title=t1 aria-pressed=on1 on:click=go1>
                "Comments"
                {move || (open() > 0).then(|| view! { <span class="badge">{open()}</span> })}
            </button>
            <button title=t2 aria-pressed=on2 on:click=go2>"Chat"</button>
        </div>
    }
}
