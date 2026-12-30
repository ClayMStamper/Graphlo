//! Marks on the text that are not part of it: comments, search hits. Drawn
//! with the CSS highlight API, so that the editable page is left alone.

use wasm_bindgen::prelude::*;
use web_sys::Range;

#[wasm_bindgen(inline_js = "
export function paint(name, ranges) {
  if (typeof Highlight === 'undefined' || !CSS.highlights) return;
  if (ranges.length) CSS.highlights.set(name, new Highlight(...ranges));
  else CSS.highlights.delete(name);
}
export function reveal(range) {
  const n = range.startContainer;
  const e = n.nodeType === 1 ? (n.childNodes[range.startOffset] || n) : n.parentElement;
  (e.scrollIntoView ? e : e.parentElement).scrollIntoView({ block: 'center' });
}
export function nudge(e) { e.scrollIntoView({ block: 'nearest' }); }
export function copy(cut) { document.execCommand(cut ? 'cut' : 'copy'); }
// The editor has its own way with what is pasted, so hand it over as a paste.
export async function paste(root) {
  const data = new DataTransfer();
  for (const item of await navigator.clipboard.read())
    for (const type of item.types) {
      const blob = await item.getType(type);
      if (type.startsWith('text/')) data.setData(type, await blob.text());
      else data.items.add(new File([blob], 'pasted', { type }));
    }
  root.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true, cancelable: true }));
}
export function print_page() { setTimeout(() => window.print(), 0); }
")]
extern "C" {
    fn paint(name: &str, ranges: js_sys::Array);
    pub fn reveal(range: &Range);
    pub fn nudge(e: &web_sys::Element);
    pub fn copy(cut: bool);
    #[wasm_bindgen(catch)]
    pub async fn paste(root: &web_sys::Element) -> Result<(), JsValue>;
    pub fn print_page();
}

#[wasm_bindgen(module = "/src/drag.js")]
extern "C" {
    /// Lets the images in the page be dragged, for as long as it exists.
    fn watch(root: &web_sys::Element, dropped: JsValue, picked: JsValue);
}

pub fn drag_images(root: &web_sys::Element, dropped: impl Fn(bool) + 'static, picked: impl Fn(web_sys::Node) + 'static) {
    let dropped = Closure::<dyn Fn(bool)>::new(dropped).into_js_value();
    let picked = Closure::<dyn Fn(web_sys::Node)>::new(picked).into_js_value();
    watch(root, dropped, picked);
}

pub fn mark(name: &str, ranges: impl IntoIterator<Item = Range>) {
    paint(name, ranges.into_iter().collect());
}
