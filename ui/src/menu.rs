//! The menus that open with a right click.

use leptos::html::Div;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// A menu at a place on the screen. The arrow keys go through its buttons.
#[component]
pub fn MenuBox(x: i32, y: i32, label: &'static str, close: Callback<()>, children: Children) -> impl IntoView {
    let el = NodeRef::<Div>::new();
    let place = RwSignal::new((x, y));
    let items = move || -> Vec<web_sys::HtmlElement> {
        // The menu may be gone by the time its first frame comes.
        let Some(el) = el.try_get_untracked().flatten() else { return vec![] };
        let kids = el.query_selector_all("button:not(:disabled)").ok();
        kids.map_or(vec![], |k| (0..k.length()).filter_map(|i| k.item(i)?.dyn_into().ok()).collect())
    };
    Effect::new(move || {
        if el.get().is_some() {
            request_animation_frame(move || {
                if let Some(first) = items().first() {
                    let _ = first.focus();
                }
                // Now that its size is known, keep it in the window.
                if let Some(r) = el.try_get_untracked().flatten().map(|e| e.get_bounding_client_rect()) {
                    let size = |v: Result<wasm_bindgen::JsValue, _>| v.ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
                    let (w, h) = (size(window().inner_width()), size(window().inner_height()));
                    let within = |at: i32, len: f64, all: f64| (at as f64).min(all - len - 8.0).max(8.0) as i32;
                    let _ = place.try_set((within(x, r.width(), w), within(y, r.height(), h)));
                }
            });
        }
    });
    view! {
        <div
            class="backdrop"
            on:pointerdown=move |_| close.run(())
            on:contextmenu=move |ev| {
                ev.prevent_default();
                close.run(());
            }
        ></div>
        <div
            node_ref=el
            class="menu"
            role="menu"
            aria-label=label
            style=move || format!("left:{}px;top:{}px", place.get().0, place.get().1)
            on:keydown=move |ev| {
                let list = items();
                let at = list.iter().position(|i| document().active_element().is_some_and(|a| a.is_same_node(Some(i))));
                let n = list.len();
                let to = match (ev.key().as_str(), at) {
                    ("ArrowDown", Some(a)) => (a + 1) % n,
                    ("ArrowUp", Some(a)) => (a + n - 1) % n,
                    ("ArrowDown" | "ArrowUp", None) if n > 0 => 0,
                    ("Escape" | "Tab", _) => {
                        ev.prevent_default();
                        return close.run(());
                    }
                    _ => return,
                };
                ev.prevent_default();
                let _ = list[to].focus();
            }
        >
            {children()}
        </div>
    }
}
