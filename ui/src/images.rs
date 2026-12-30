//! The images of the open doc. The desktop shell fetches them, and they are
//! kept here, because the page is drawn anew all the time.

use crate::shell;
use leptos::prelude::*;
use leptos::task::spawn_local;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Blob, Element, Url};

/// How long until an image is fetched again, in case it was replaced in the doc.
const FRESH: f64 = 10.0 * 60_000.0;

struct Kept {
    blob: Blob,
    url: String,
    at: f64,
}

thread_local! {
    static KEPT: RefCell<HashMap<String, Kept>> = RefCell::default();
    static BUSY: RefCell<HashSet<String>> = RefCell::default();
}

/// Where the page can show this image from, if it was fetched before.
pub fn known(key: &str) -> Option<String> {
    KEPT.with_borrow(|k| k.get(key).map(|k| k.url.clone()))
}

fn all(root: &Element) -> Vec<Element> {
    let found = root.query_selector_all("img[data-image]").ok();
    found.map_or(vec![], |l| (0..l.length()).filter_map(|i| l.item(i)?.dyn_into().ok()).collect())
}

/// Remembers an image, and returns where the page can show it from.
pub fn keep(key: &str, blob: Blob) -> Option<String> {
    let url = Url::create_object_url_with_blob(&blob).ok()?;
    let kept = Kept { blob, url: url.clone(), at: js_sys::Date::now() };
    KEPT.with_borrow_mut(|k| k.insert(key.into(), kept));
    Some(url)
}

pub fn blob(key: &str) -> Option<Blob> {
    KEPT.with_borrow(|k| k.get(key).map(|k| k.blob.clone()))
}

/// Google gives an image a new name when it is inserted.
pub fn rename(old: &str, new: &str) {
    KEPT.with_borrow_mut(|k| {
        if let Some(i) = k.remove(old) {
            k.insert(new.into(), i);
        }
    });
}

#[wasm_bindgen(inline_js = "
const MOST = 24e6;
// Whether a JPEG says that it is to be turned before it is shown.
async function turned(file) {
  const b = new Uint8Array(await file.slice(0, 65536).arrayBuffer());
  for (let i = 0; i + 10 < b.length; i++) {
    if (b[i] === 0x01 && b[i + 1] === 0x12 && b[i + 2] === 0 && b[i + 3] === 3) return b[i + 9] > 1;
    if (b[i] === 0x12 && b[i + 1] === 0x01 && b[i + 2] === 3 && b[i + 3] === 0) return b[i + 8] > 1;
  }
  return false;
}
// Makes a file into something that Google Docs takes: [image, width, height].
export async function ready(file) {
  let map;
  try { map = await createImageBitmap(file); } catch { throw 'That file is not an image that can be shown.'; }
  let { width, height } = map;
  const known = ['image/png', 'image/jpeg', 'image/gif'].includes(file.type);
  const jpeg = file.type === 'image/jpeg';
  if (known && file.size < 2e7 && width * height < MOST && !(jpeg && await turned(file))) return [file, width, height];
  const by = Math.min(1, Math.sqrt(MOST / (width * height)));
  width = Math.max(1, Math.floor(width * by));
  height = Math.max(1, Math.floor(height * by));
  const c = new OffscreenCanvas(width, height);
  c.getContext('2d').drawImage(map, 0, 0, width, height);
  let blob = await c.convertToBlob(jpeg ? { type: 'image/jpeg', quality: 0.93 } : { type: 'image/png' });
  if (blob.size > 2e7) blob = await c.convertToBlob({ type: 'image/jpeg', quality: 0.9 });
  return [blob, width, height];
}
export function base64(blob) {
  return new Promise((done, fail) => {
    const r = new FileReader();
    r.onload = () => done(r.result.slice(r.result.indexOf(',') + 1));
    r.onerror = () => fail('The image could not be read.');
    r.readAsDataURL(blob);
  });
}
export async function size(blob) {
  const m = await createImageBitmap(blob);
  return [m.width, m.height];
}
// Asks for image files. Nothing comes back when the person changes their mind.
export function choose(then) {
  const i = document.createElement('input');
  i.type = 'file';
  i.accept = 'image/*';
  i.multiple = true;
  i.onchange = () => then([...i.files]);
  i.click();
}
")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn ready(file: &Blob) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn base64(blob: &Blob) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn size(blob: &Blob) -> Result<JsValue, JsValue>;
    fn choose(then: JsValue);
}

/// Shows the system's window for picking files.
pub fn pick(then: impl FnOnce(Vec<Blob>) + 'static) {
    choose(Closure::once_into_js(move |files: js_sys::Array| then(blobs(&files))));
}
pub fn blobs(files: &js_sys::Array) -> Vec<Blob> {
    files.iter().filter_map(|f| f.dyn_into::<Blob>().ok()).filter(|b| b.type_().starts_with("image/")).collect()
}

fn numbers(a: &js_sys::Array, from: u32) -> (u32, u32) {
    let n = |i| a.get(i).as_f64().unwrap_or(1.0) as u32;
    (n(from), n(from + 1))
}

/// The image as Google Docs can take it, with its size in pixels.
pub async fn prepare(file: &Blob) -> Result<(Blob, (u32, u32)), String> {
    let out = ready(file).await.map_err(|e| e.as_string().unwrap_or("The image could not be read.".into()))?;
    let out: js_sys::Array = out.unchecked_into();
    Ok((out.get(0).unchecked_into(), numbers(&out, 1)))
}

pub async fn encode(blob: &Blob) -> Result<(String, (u32, u32)), String> {
    let bad = |_| "The image could not be read.".to_string();
    let data = base64(blob).await.map_err(bad)?.as_string().unwrap_or_default();
    let size: js_sys::Array = size(blob).await.map_err(bad)?.unchecked_into();
    Ok((data, numbers(&size, 0)))
}

/// Fetches what is missing on the page. `failed` runs when an image cannot be
/// had. Its address may have run out, so it can get new ones and draw again.
/// It returns whether it did.
pub fn load<F, R>(root: &Element, failed: F)
where
    F: Fn() -> R + Clone + 'static,
    R: std::future::Future<Output = bool> + 'static,
{
    for img in all(root) {
        let (Some(key), Some(src)) = (img.get_attribute("data-image"), img.get_attribute("data-src")) else { continue };
        let fresh = KEPT.with_borrow(|k| k.get(&key).is_some_and(|k| js_sys::Date::now() - k.at < FRESH));
        if fresh || !BUSY.with_borrow_mut(|b| b.insert(key.clone())) {
            continue;
        }
        let (root, failed) = (root.clone(), failed.clone());
        spawn_local(async move {
            let got = shell::image(&src).await;
            BUSY.with_borrow_mut(|b| b.remove(&key));
            // The page may have been drawn again meanwhile.
            let here = || all(&root).into_iter().filter(|i| i.get_attribute("data-image").as_ref() == Some(&key));
            let old = known(&key);
            let made = got.and_then(|b| {
                let blob = Blob::new_with_u8_array_sequence(&js_sys::Array::of1(&b)).ok();
                blob.and_then(|b| keep(&key, b)).ok_or("it could not be read".into())
            });
            match made {
                Ok(url) => {
                    here().for_each(|i| drop(i.set_attribute("src", &url)));
                    if let Some(old) = old {
                        // Once the new one is on screen.
                        set_timeout(move || drop(Url::revoke_object_url(&old)), std::time::Duration::from_secs(5));
                    }
                }
                Err(_) if old.is_some() => {}
                Err(why) => {
                    if !failed().await {
                        let text = format!("Image did not load: {why}");
                        here().filter(|i| !i.has_attribute("src")).for_each(|i| {
                            let _ = i.set_attribute("alt", &text);
                            let _ = i.set_attribute("title", &text);
                        });
                    }
                }
            }
        });
    }
}
