//! The graph, drawn on a canvas and moved by `graphlo_core::graph`.

use crate::app::{App, Layout, Links};
use graphlo_core::graph::Graph;
use leptos::html::Canvas;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use wasm_bindgen::{closure::Closure, JsCast};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, PointerEvent};

#[derive(Clone, Copy, PartialEq)]
struct Camera {
    x: f64,
    y: f64,
    zoom: f64,
}

enum Grab {
    None,
    Node { i: usize, moved: bool, start: (f64, f64), speed: (f64, f64), last: (f64, f64) },
    Ground { last: (f64, f64) },
}

struct Colors {
    line: String,
    node: String,
    here: String,
    text: String,
    paper: String,
    font: String,
}

struct State {
    graph: Graph,
    titles: Vec<String>,
    current: Option<usize>,
    camera: Camera,
    /// Keep the whole graph in view, until the user moves the view themselves.
    follow: bool,
    grab: Grab,
    hover: Option<usize>,
    /// Kept while fading out, after `hover` is gone.
    focus: Option<usize>,
    fade: f64,
    arrows: bool,
    size: (f64, f64),
    running: bool,
    drawn_once: bool,
    /// When the last frame was drawn, and the time not yet played out.
    clock: f64,
    owed: f64,
}

type Shared = Rc<RefCell<State>>;

impl State {
    fn to_world(&self, x: f64, y: f64) -> (f64, f64) {
        let c = &self.camera;
        ((x - self.size.0 / 2.0) / c.zoom + c.x, (y - self.size.1 / 2.0) / c.zoom + c.y)
    }
    fn fit(&self) -> Camera {
        let Some((l, t, r, b)) = self.graph.bounds() else { return Camera { x: 0.0, y: 0.0, zoom: 1.0 } };
        let zoom = ((self.size.0 - 130.0).max(80.0) / (r - l).max(1.0))
            .min((self.size.1 - 150.0).max(80.0) / (b - t).max(1.0));
        Camera { x: (l + r) / 2.0, y: (t + b) / 2.0, zoom: zoom.clamp(0.08, 1.5) }
    }
    /// Catches up with the clock in steps of a 60th of a second, so that it
    /// moves the same on every screen. Returns whether there is more to come.
    fn catch_up(&mut self) -> bool {
        const STEP: f64 = 1000.0 / 60.0;
        let now = js_sys::Date::now();
        // After a rest or a long stall, go on from here instead of jumping.
        self.owed += (now - self.clock).clamp(0.0, 5.0 * STEP);
        self.clock = now;
        let mut busy = true;
        while busy && self.owed >= STEP {
            self.owed -= STEP;
            busy = self.advance();
        }
        busy
    }

    /// Moves everything on by one step. Returns whether there is more to come.
    fn advance(&mut self) -> bool {
        let moving = self.graph.is_moving();
        if moving {
            self.graph.step();
        }
        let mut busy = moving;
        if self.follow && !matches!(self.grab, Grab::Node { .. }) {
            let to = self.fit();
            let c = &mut self.camera;
            let ease = if self.drawn_once { 0.12 } else { 1.0 };
            c.x += (to.x - c.x) * ease;
            c.y += (to.y - c.y) * ease;
            c.zoom += (to.zoom - c.zoom) * ease;
            busy |= (to.x - c.x).abs() + (to.y - c.y).abs() > 0.3 || (to.zoom / c.zoom - 1.0).abs() > 0.002;
        }
        let goal = if self.hover.is_some() { 1.0 } else { 0.0 };
        self.fade += (goal - self.fade) * 0.25;
        if (goal - self.fade).abs() < 0.02 {
            self.fade = goal;
        } else {
            busy = true;
        }
        self.drawn_once = true;
        busy
    }

    fn draw(&self, g: &CanvasRenderingContext2d, c: &Colors) {
        let ratio = window().device_pixel_ratio();
        let cam = &self.camera;
        let _ = g.set_transform(ratio, 0.0, 0.0, ratio, 0.0, 0.0);
        g.clear_rect(0.0, 0.0, self.size.0, self.size.1);
        let at = |i: usize| {
            let n = &self.graph.nodes[i];
            ((n.x - cam.x) * cam.zoom + self.size.0 / 2.0, (n.y - cam.y) * cam.zoom + self.size.1 / 2.0)
        };
        let focus = self.focus.filter(|&i| i < self.graph.nodes.len());
        let near: HashSet<usize> = focus.map(|i| self.graph.neighbours(i)).unwrap_or_default();
        let dim = |lit: bool| if lit { 1.0 } else { 1.0 - 0.8 * self.fade };
        let scale = cam.zoom.sqrt().clamp(0.45, 1.6);
        let radius = |i: usize| self.graph.nodes[i].radius * scale;

        for &(a, b) in &self.graph.links {
            let lit = focus.is_none_or(|f| a == f || b == f);
            g.set_global_alpha(dim(lit));
            let strong = lit && focus.is_some() && self.fade > 0.3;
            let color = if strong { &c.node } else { &c.line };
            g.set_stroke_style_str(color);
            g.set_line_width(if strong { 2.0 } else { 1.4 });
            let ((x1, y1), (x2, y2)) = (at(a), at(b));
            let d = (x2 - x1).hypot(y2 - y1).max(0.01);
            let (ux, uy) = ((x2 - x1) / d, (y2 - y1) / d);
            let stop = if self.arrows { radius(b) + 4.0 } else { 0.0 };
            let (ex, ey) = (x2 - ux * stop, y2 - uy * stop);
            g.begin_path();
            g.move_to(x1, y1);
            g.line_to(ex, ey);
            g.stroke();
            if self.arrows && d > stop + 10.0 {
                let s = 7.0 * scale.max(0.7);
                g.set_fill_style_str(color);
                g.begin_path();
                g.move_to(ex + ux * 2.0, ey + uy * 2.0);
                g.line_to(ex - ux * s - uy * s * 0.5, ey - uy * s + ux * s * 0.5);
                g.line_to(ex - ux * s + uy * s * 0.5, ey - uy * s - ux * s * 0.5);
                g.close_path();
                g.fill();
            }
        }

        let lit = |i: usize| focus.is_none_or(|f| f == i || near.contains(&i));
        for i in 0..self.graph.nodes.len() {
            let (x, y) = at(i);
            let here = self.current == Some(i);
            let r = radius(i) * if here { 1.35 } else { 1.0 };
            let disc = |r: f64, color: &str| {
                g.set_fill_style_str(color);
                g.begin_path();
                let _ = g.arc(x, y, r, 0.0, std::f64::consts::TAU);
                g.fill();
            };
            g.set_global_alpha(1.0);
            disc(r + 2.0, &c.paper); // Lines stop short of the node.
            g.set_global_alpha(dim(lit(i)));
            disc(r, if here { &c.here } else { &c.node });
        }

        // Labels go in order of importance, and only where there is room.
        let mut order: Vec<usize> = (0..self.graph.nodes.len()).collect();
        let weight = |i: usize| {
            let n = &self.graph.nodes[i];
            let mut w = n.degree;
            w += 1000 * near.contains(&i) as usize;
            w += 5000 * (self.current == Some(i)) as usize;
            w + 100_000 * (focus == Some(i)) as usize
        };
        order.sort_by_key(|&i| (std::cmp::Reverse(weight(i)), i));
        g.set_font(&format!("500 12.5px {}", c.font));
        g.set_text_align("center");
        g.set_text_baseline("top");
        g.set_line_join("round");
        let mut taken: Vec<[f64; 4]> = vec![];
        let discs: Vec<(usize, [f64; 4])> = (0..self.graph.nodes.len())
            .map(|i| {
                let ((x, y), r) = (at(i), radius(i));
                (i, [x - r, y - r, x + r, y + r])
            })
            .collect();
        for i in order {
            let (x, y) = at(i);
            if x < -80.0 || y < -30.0 || x > self.size.0 + 80.0 || y > self.size.1 + 30.0 {
                continue;
            }
            let title = &self.titles[i];
            let text = if title.chars().count() > 26 {
                title.chars().take(25).collect::<String>().trim_end().to_string() + "…"
            } else {
                title.clone()
            };
            let w = g.measure_text(&text).map_or(60.0, |m| m.width()) / 2.0 + 3.0;
            let r = radius(i) * if self.current == Some(i) { 1.35 } else { 1.0 } + 5.0;
            let clash = |m: &[f64; 4]| {
                let over = |o: &[f64; 4]| m[0] < o[2] && m[2] > o[0] && m[1] < o[3] && m[3] > o[1];
                taken.iter().any(over) || discs.iter().any(|(j, d)| *j != i && over(d))
            };
            let spots = [(x, y + r), (x, y - r - 15.0), (x + r + w, y - 7.5), (x - r - w, y - 7.5)]
                .map(|(x, top)| [x - w, top, x + w, top + 15.0]);
            let inside = |m: &&[f64; 4]| m[0] >= 4.0 && m[2] <= self.size.0 - 4.0;
            let free = || spots.iter().filter(|m| !clash(m));
            let Some(me) = free().find(inside).or_else(|| free().next()).or((focus == Some(i)).then_some(&spots[0])).copied()
            else {
                continue;
            };
            let (x, top) = ((me[0] + me[2]) / 2.0, me[1]);
            taken.push(me);
            g.set_global_alpha(dim(lit(i)));
            g.set_line_width(4.0);
            g.set_stroke_style_str(&c.paper);
            let _ = g.stroke_text(&text, x, top);
            g.set_fill_style_str(&c.text);
            let _ = g.fill_text(&text, x, top);
        }
        g.set_global_alpha(1.0);
    }
}

fn colors(canvas: &HtmlCanvasElement) -> Colors {
    let css = window().get_computed_style(canvas).ok().flatten();
    let get = |k: &str| {
        css.as_ref().and_then(|c| c.get_property_value(k).ok()).unwrap_or_default().trim().to_string()
    };
    Colors {
        line: get("--edge"),
        node: get("--node"),
        here: get("--here"),
        text: get("--ink"),
        paper: get("--canvas"),
        font: get("font-family"),
    }
}

fn context(canvas: &HtmlCanvasElement) -> Option<CanvasRenderingContext2d> {
    canvas.get_context("2d").ok().flatten()?.dyn_into().ok()
}

fn wake(state: &Shared, canvas: &HtmlCanvasElement) {
    if std::mem::replace(&mut state.borrow_mut().running, true) {
        return;
    }
    let (state, canvas) = (state.clone(), canvas.clone());
    request_animation_frame(move || frame(state, canvas));
}

fn frame(state: Shared, canvas: HtmlCanvasElement) {
    if !canvas.is_connected() {
        state.borrow_mut().running = false;
        return;
    }
    let Some(g) = context(&canvas) else { return };
    let busy = {
        let mut s = state.borrow_mut();
        let busy = s.catch_up();
        s.draw(&g, &colors(&canvas));
        s.running = busy;
        busy
    };
    if busy {
        request_animation_frame(move || frame(state, canvas));
    }
}

fn calm() -> bool {
    window().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|m| m.matches())
}

#[component]
pub fn GraphView() -> impl IntoView {
    let app = App::get();
    let node_ref = NodeRef::<Canvas>::new();
    let state = StoredValue::new_local(Rc::new(RefCell::new(State {
        graph: Graph::default(),
        titles: vec![],
        current: None,
        camera: Camera { x: 0.0, y: 0.0, zoom: 1.0 },
        follow: true,
        grab: Grab::None,
        hover: None,
        focus: None,
        fade: 0.0,
        arrows: false,
        size: (0.0, 0.0),
        running: false,
        drawn_once: false,
        clock: 0.0,
        owed: 0.0,
    })));
    let shared = move || state.get_value();
    let awake = move || {
        if let Some(c) = node_ref.get_untracked() {
            wake(&shared(), &c);
        }
    };

    let edges = Memo::new(move |_| {
        let mut e: Vec<(String, String)> = match app.links.get() {
            Links::Hierarchy => app.tree.with(|t| t.edges()),
            Links::References => app
                .refs
                .with(|r| r.iter().flat_map(|(a, bs)| bs.iter().map(|b| (a.clone(), b.clone()))).collect()),
        };
        e.sort(); // The maps they come from have no order of their own.
        e
    });

    Effect::new(move || {
        let pages: Vec<(String, String)> = app.tree.with(|t| {
            t.walk().into_iter().map(|(id, _)| (id.clone(), t.get(&id).map(|p| p.title.clone()).unwrap_or_default())).collect()
        });
        let current = app.current.get();
        {
            let s = shared();
            let mut s = s.borrow_mut();
            let (ids, titles): (Vec<_>, Vec<_>) = pages.into_iter().unzip();
            let fresh = s.graph.nodes.is_empty();
            // Node numbers are about to change.
            if ids.len() != s.graph.nodes.len() {
                if let Grab::Node { i, .. } = s.grab {
                    s.graph.release(i, 0.0, 0.0);
                }
                (s.hover, s.focus, s.grab) = (None, None, Grab::None);
            }
            s.current = ids.iter().position(|i| Some(i) == current.as_ref());
            s.titles = titles;
            s.arrows = app.links.get() == Links::References;
            edges.with(|e| s.graph.set(&ids, e));
            if fresh {
                s.graph.settle(12); // Past the first burst, still visibly moving.
            }
            if calm() {
                s.graph.settle(1000);
            }
        }
        awake();
    });

    // The canvas has to be told its size in real pixels.
    Effect::new(move || {
        let Some(canvas) = node_ref.get() else { return };
        let c = canvas.clone();
        let resized = Closure::<dyn Fn()>::new(move || {
            let r = c.get_bounding_client_rect();
            let ratio = window().device_pixel_ratio();
            let (w, h) = ((r.width() * ratio).round() as u32, (r.height() * ratio).round() as u32);
            shared().borrow_mut().size = (r.width(), r.height());
            if (c.width(), c.height()) != (w, h) {
                c.set_width(w);
                c.set_height(h);
                // That wiped the canvas. Waiting for the next frame would show
                // it empty, which flickers while the divider is dragged.
                if let Some(g) = context(&c) {
                    shared().borrow().draw(&g, &colors(&c));
                }
            }
            awake();
        });
        if let Ok(o) = web_sys::ResizeObserver::new(resized.as_ref().unchecked_ref()) {
            o.observe(&canvas);
            let keep = StoredValue::new_local((o, resized));
            on_cleanup(move || keep.with_value(|k| k.0.disconnect()));
        }
        if let Ok(Some(m)) = window().match_media("(prefers-color-scheme: dark)") {
            let themed = Closure::<dyn Fn()>::new(awake);
            m.set_onchange(Some(themed.as_ref().unchecked_ref()));
            let keep = StoredValue::new_local((m, themed));
            on_cleanup(move || keep.with_value(|k| k.0.set_onchange(None)));
        }
    });

    let here = |ev: &PointerEvent| (ev.offset_x() as f64, ev.offset_y() as f64);
    let find = |s: &State, (x, y): (f64, f64)| {
        let (wx, wy) = s.to_world(x, y);
        s.graph.at(wx, wy, 7.0 / s.camera.zoom)
    };

    let down = move |ev: PointerEvent| {
        if ev.button() > 1 {
            return;
        }
        if let Some(c) = node_ref.get_untracked() {
            let _ = c.set_pointer_capture(ev.pointer_id());
        }
        let s = shared();
        let mut s = s.borrow_mut();
        let p = here(&ev);
        s.grab = match find(&s, p) {
            Some(i) => Grab::Node { i, moved: false, start: p, speed: (0.0, 0.0), last: p },
            None => Grab::Ground { last: p },
        };
    };
    let moved = move |ev: PointerEvent| {
        {
            let s = shared();
            let mut s = s.borrow_mut();
            let p = here(&ev);
            let zoom = s.camera.zoom;
            match &mut s.grab {
                Grab::Node { i, moved, start, speed, last } => {
                    *moved |= (p.0 - start.0).hypot(p.1 - start.1) > 4.0;
                    let step = ((p.0 - last.0) / zoom, (p.1 - last.1) / zoom);
                    *speed = (speed.0 * 0.5 + step.0 * 0.5, speed.1 * 0.5 + step.1 * 0.5);
                    *last = p;
                    let (i, go) = (*i, *moved);
                    if go {
                        let (x, y) = s.to_world(p.0, p.1);
                        s.graph.hold(i, x, y);
                    }
                }
                Grab::Ground { last } => {
                    let (dx, dy) = (p.0 - last.0, p.1 - last.1);
                    *last = p;
                    if dx != 0.0 || dy != 0.0 {
                        s.camera.x -= dx / zoom;
                        s.camera.y -= dy / zoom;
                        s.follow = false;
                    }
                }
                Grab::None => {
                    let h = find(&s, p);
                    if h == s.hover {
                        return;
                    }
                    s.hover = h;
                    if h.is_some() {
                        s.focus = h;
                    }
                }
            }
        }
        if let Some(c) = node_ref.get_untracked() {
            let s = shared();
            let s = s.borrow();
            let shape = match s.grab {
                Grab::None if s.hover.is_some() => "pointer",
                Grab::None => "grab",
                _ => "grabbing",
            };
            let _ = web_sys::HtmlElement::style(&c).set_property("cursor", shape);
        }
        awake();
    };
    let up = move |_: PointerEvent| {
        let clicked = {
            let s = shared();
            let mut s = s.borrow_mut();
            match std::mem::replace(&mut s.grab, Grab::None) {
                Grab::Node { i, moved: true, speed, .. } => {
                    s.graph.release(i, speed.0, speed.1);
                    None
                }
                Grab::Node { i, .. } => s.graph.nodes.get(i).map(|n| n.id.clone()),
                _ => None,
            }
        };
        if let Some(id) = clicked {
            if app.layout.get_untracked() == Layout::Graph {
                app.layout.set(Layout::Split);
            }
            app.open(&id);
        }
        awake();
    };
    let cancel = move |_: PointerEvent| {
        {
            let s = shared();
            let mut s = s.borrow_mut();
            if let Grab::Node { i, .. } = std::mem::replace(&mut s.grab, Grab::None) {
                s.graph.release(i, 0.0, 0.0);
            }
            s.hover = None;
        }
        awake();
    };
    let leave = move |_: PointerEvent| {
        shared().borrow_mut().hover = None;
        awake();
    };
    let zoom_at = move |x: f64, y: f64, by: f64| {
        {
            let s = shared();
            let mut s = s.borrow_mut();
            let before = s.to_world(x, y);
            s.camera.zoom = (s.camera.zoom * by).clamp(0.08, 5.0);
            let after = s.to_world(x, y);
            s.camera.x += before.0 - after.0;
            s.camera.y += before.1 - after.1;
            s.follow = false;
        }
        awake();
    };
    let wheel = move |ev: web_sys::WheelEvent| {
        ev.prevent_default();
        let line = if ev.delta_mode() == 1 { 30.0 } else { 1.0 };
        zoom_at(ev.offset_x() as f64, ev.offset_y() as f64, (-ev.delta_y() * line * 0.0015).exp());
    };
    let middle = move |by: f64| {
        let (w, h) = shared().borrow().size;
        zoom_at(w / 2.0, h / 2.0, by);
    };
    let fit = move |_| {
        shared().borrow_mut().follow = true;
        awake();
    };

    let mode = move |label: &'static str, links: Links| {
        view! {
            <button aria-pressed=move || (app.links.get() == links).to_string() on:click=move |_| app.links.set(links)>
                {label}
            </button>
        }
    };
    view! {
        <section class="graph" aria-label="Graph of pages">
            <canvas
                node_ref=node_ref
                aria-label="Every page in the sidebar, drawn as a node"
                on:pointerdown=down
                on:pointermove=moved
                on:pointerup=up
                on:pointercancel=cancel
                on:pointerleave=leave
                on:wheel=wheel
            ></canvas>
            <div class="segments over" role="group" aria-label="What the lines show">
                {mode("Hierarchy", Links::Hierarchy)} {mode("References", Links::References)}
            </div>
            <Show when=move || app.links.get() == Links::References && !app.loading.get() && edges.with(Vec::is_empty)>
                <p class="empty">"No page points at another yet. Type @ in a page to add a reference."</p>
            </Show>
            <div class="zoom">
                <button aria-label="Zoom in" title="Zoom in" on:click=move |_| middle(1.35)>"+"</button>
                <button aria-label="Zoom out" title="Zoom out" on:click=move |_| middle(1.0 / 1.35)>"−"</button>
                <button class="word" title="Show the whole graph" on:click=fit>"Fit"</button>
            </div>
        </section>
    }
}
