// Loads after fake-google.js: goes through the connect dialog and opens a doc.
window.wait = ms => new Promise(r => setTimeout(r, ms));
window.press = (sel, text) => {
  const b = [...document.querySelectorAll(sel)].find(b => b.innerText.includes(text));
  if (!b) throw 'no ' + sel + ' saying ' + text;
  b.click();
};
window.connect = async name => {
  press('button', 'Connect Google Docs');
  await wait(300);
  const inputs = document.querySelectorAll('dialog input');
  for (const i of [inputs[0], inputs[1]]) { i.value = 'fake'; i.dispatchEvent(new Event('input', { bubbles: true })); }
  inputs[3].click();
  document.querySelector('dialog .primary').click();
  await wait(1200);
  if (name) press('dialog .results button', name);
  await wait(1200);
  return document.querySelector('.tree').innerText;
};
window.go = async n => { [...document.querySelectorAll('.row .name')].find(b => b.innerText === n).click(); await wait(150); };
window.type = (el, text) => { el.value = text; el.dispatchEvent(new Event('input', { bubbles: true })); };
// Selects the first place that has these words, as a mouse would.
window.pick = words => {
  const e = document.querySelector('.editor'), w = document.createTreeWalker(e, NodeFilter.SHOW_TEXT);
  e.focus();
  while (w.nextNode()) {
    const i = w.currentNode.data.indexOf(words);
    if (i < 0) continue;
    getSelection().setBaseAndExtent(w.currentNode, i, w.currentNode, i + words.length);
    e.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }));
    return true;
  }
  return false;
};
// A key press as a keyboard sends it: key('ctrl shift 7').
window.key = combo => {
  const parts = combo.split(' '), k = parts.pop();
  const code = /^\d$/.test(k) ? 'Digit' + k : /^[a-z]$/.test(k) ? 'Key' + k.toUpperCase() : k;
  const ev = new KeyboardEvent('keydown', { key: k === 'Space' ? ' ' : k, code, bubbles: true, cancelable: true,
    ctrlKey: parts.includes('ctrl'), altKey: parts.includes('alt'), shiftKey: parts.includes('shift') });
  (document.activeElement || document.body).dispatchEvent(ev);
  return ev.defaultPrevented;
};
// Dragging with the pointer. `pos` is where it is.
window.ptr = (t, x, y) => {
  const el = document.elementFromPoint(x, y) || document.body;
  const o = { bubbles: true, cancelable: true, clientX: x, clientY: y, button: t === 'pointermove' ? -1 : 0,
    buttons: t === 'pointerup' ? 0 : 1, pointerId: 1, isPrimary: true, pointerType: 'mouse' };
  el.dispatchEvent(new PointerEvent(t, o));
  if (t === 'pointerdown') el.dispatchEvent(new MouseEvent('mousedown', o));
  if (t === 'pointerup') el.dispatchEvent(new MouseEvent('mouseup', o));
};
window.glide = async (x, y, n = 12) => {
  const a = window.pos;
  for (let i = 1; i <= n; i++) { ptr('pointermove', a[0] + (x - a[0]) * i / n, a[1] + (y - a[1]) * i / n); await wait(16); }
  window.pos = [x, y];
};
window.grab = (sel = '.editor .atom img') => {
  const r = document.querySelector(sel).getBoundingClientRect();
  window.pos = [r.left + Math.min(30, r.width / 2), r.top + Math.min(20, r.height / 2)];
  ptr('pointerdown', ...pos);
};
window.drop = async () => { ptr('pointerup', ...pos); await wait(80); };
window.lines = () => [...document.querySelectorAll('.editor > *')].map(b => (b.querySelector('.atom') ? '[img]' : '') + b.innerText.trim().slice(0, 30));
window.say = async t => { const a = document.querySelector('.ask textarea'); a.focus(); type(a, t); await wait(60); key('Enter'); };
// The browser pane draws few frames. This keeps what waits for them going.
window.frames_by_timer = () => {
  window.requestAnimationFrame = f => setTimeout(() => f(performance.now()), 16);
  window.cancelAnimationFrame = clearTimeout;
};
