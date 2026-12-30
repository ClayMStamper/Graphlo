//! Looking for new versions, and installing them.

use crate::app::App;
use crate::shell::{self, Versions};
use crate::store;
use leptos::prelude::*;
use leptos::task::spawn_local;

const AUTO: &str = "graphlo.updates";
const RELEASES: &str = "https://github.com/ClayMStamper/Graphlo/releases/latest";

#[derive(Clone, PartialEq)]
enum State {
    Idle,
    Checking,
    Latest,
    Newer(String, bool),
    Installing(String),
    Failed(String),
}

#[derive(Clone, Copy)]
pub struct Updates {
    app: App,
    state: RwSignal<State>,
    /// Look every time Graphlo starts.
    auto: RwSignal<bool>,
    version: RwSignal<String>,
}

impl Updates {
    pub fn new(app: App) -> Updates {
        let u = Updates {
            app,
            state: RwSignal::new(State::Idle),
            auto: RwSignal::new(store::get(AUTO).unwrap_or(false)),
            version: RwSignal::new(String::new()),
        };
        spawn_local(async move {
            u.version.set(shell::app_version().await.unwrap_or_default());
            if u.auto.get_untracked() {
                u.look().await;
                // Nobody asked just now, so nobody has to hear that it failed.
                if matches!(u.state.get_untracked(), State::Failed(_)) {
                    u.state.set(State::Idle);
                }
            }
        });
        u
    }

    async fn look(self) {
        self.state.set(State::Checking);
        self.state.set(match shell::update_check().await {
            Ok(Versions { newer: Some(v), installs }) => State::Newer(v, installs),
            Ok(_) => State::Latest,
            Err(e) => State::Failed(e),
        });
    }

    fn install(self, version: String) {
        self.state.set(State::Installing(version));
        spawn_local(async move {
            if !self.app.settle().await {
                return self.state.set(State::Failed("Your last changes are not saved yet. Try again when they are.".into()));
            }
            if let Err(e) = shell::update_install().await {
                self.state.set(State::Failed(e));
            }
        });
    }

    /// The new version, if one was found.
    pub fn found(self) -> Option<String> {
        self.state.with(|s| if let State::Newer(v, _) = s { Some(v.clone()) } else { None })
    }
}

#[component]
pub fn UpdateSettings(updates: Updates) -> impl IntoView {
    let check = move |_| spawn_local(updates.look());
    view! {
        <h3>"Updates"</h3>
        <p>
            {move || match updates.version.get() {
                v if v.is_empty() => "This is the browser preview.".to_string(),
                v => format!("This is Graphlo {v}."),
            }}
        </p>
        {move || match updates.state.get() {
            State::Idle => view! { <button on:click=check>"Check for updates"</button> }.into_any(),
            State::Checking => view! { <p role="status">"Checking…"</p> }.into_any(),
            State::Latest => {
                view! {
                    <p role="status">"You have the latest version."</p>
                    <button on:click=check>"Check again"</button>
                }
                    .into_any()
            }
            State::Newer(v, installs) => {
                let text = format!("Graphlo {v} is available.");
                view! {
                    <p role="status">{text}</p>
                    {if installs {
                        view! {
                            <button class="primary" on:click=move |_| updates.install(v.clone())>"Download and install"</button>
                            <p class="hint">"Graphlo closes while the installer runs."</p>
                        }
                            .into_any()
                    } else {
                        view! {
                            <button class="primary" on:click=|_| shell::open_url(RELEASES)>"Open the download page"</button>
                        }
                            .into_any()
                    }}
                }
                    .into_any()
            }
            State::Installing(v) => view! { <p role="status">{format!("Downloading Graphlo {v}…")}</p> }.into_any(),
            State::Failed(e) => {
                view! {
                    <p class="error" role="alert">{e}</p>
                    <button on:click=check>"Try again"</button>
                }
                    .into_any()
            }
        }}
        <label class="choice">
            <input
                type="checkbox"
                prop:checked=move || updates.auto.get()
                on:change=move |ev| {
                    updates.auto.set(event_target_checked(&ev));
                    store::set(AUTO, &updates.auto.get_untracked());
                }
            />
            <span>"Check when Graphlo starts" <small>"Asks GitHub for the latest version. Nothing about you or your docs is sent."</small></span>
        </label>
    }
}
