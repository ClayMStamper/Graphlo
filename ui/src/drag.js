// Dragging images in the page. The image comes along with the pointer, and the
// text makes room for it on the way, so what is on screen is what a drop makes.
//
// `root` is the editable page: flat blocks, with images as `.atom` in them.
// `dropped(moved)` is called at the end. Whoever owns the page then reads it, or
// draws it again if nothing moved.

const REFLOW = 170; // How long the text takes to make room, in milliseconds.
const calm = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
const clamp = (x, a, b) => Math.min(Math.max(x, a), b);
const inside = (r, x, y) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;

export function watch(root, dropped, picked) {
  const hit = e => {
    const atom = e.button === 0 && !e.ctrlKey && !e.metaKey && e.target.closest?.('.atom.movable');
    return atom && root.contains(atom) ? atom : null;
  };
  // Or the browser would start to select text.
  root.addEventListener('mousedown', e => { if (hit(e)) e.preventDefault(); });
  root.addEventListener('dragstart', e => { if (e.target.closest?.('.atom')) e.preventDefault(); });
  root.addEventListener('pointerdown', e => {
    const atom = e.isPrimary && hit(e);
    if (atom) hold(root, atom, e, dropped, picked);
  });
}

// Until the pointer has moved a little, it may still be a click.
function hold(root, atom, down, dropped, picked) {
  const over = new AbortController(), on = { signal: over.signal };
  addEventListener('pointermove', e => {
    if (e.pointerId !== down.pointerId || Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 4) return;
    over.abort();
    if (atom.isConnected) drag(root, atom, down, e, dropped);
  }, on);
  addEventListener('pointerup', () => { over.abort(); if (atom.isConnected) picked(atom); }, on);
  addEventListener('pointercancel', () => over.abort(), on);
}

function drag(root, atom, down, first, dropped) {
  const img = atom.querySelector('img'), from = img.getBoundingClientRect();
  const scroll = root.closest('.scroll'), home = atom.closest('.b');
  // An image that has its line to itself takes the line along.
  const alone = [...home.childNodes].every(n => n === atom || n.nodeName === 'BR' || !n.textContent && n.nodeType === 3);
  let line = home;
  if (!alone) {
    line = document.createElement('div');
    line.className = 'b';
    line.dataset.kind = 'normal';
  }

  const ghost = img.cloneNode();
  ghost.className = 'ghost';
  ghost.removeAttribute('data-image');
  // Held where it was taken, and small enough to see the text around it.
  const hx = (down.clientX - from.left) / from.width, hy = (down.clientY - from.top) / from.height;
  const small = Math.min(1.03, 260 / Math.max(from.width, from.height));
  Object.assign(ghost.style, {
    width: from.width + 'px', height: from.height + 'px', transformOrigin: `${hx * 100}% ${hy * 100}%`,
  });
  document.body.append(ghost);
  document.body.classList.add('dragging-image');
  atom.classList.add('slot');

  const at = { x: down.clientX, y: down.clientY, scale: 1, tilt: 0 };
  const pointer = { x: first.clientX, y: first.clientY };
  const shape = () => `translate(${at.x - hx * from.width}px, ${at.y - hy * from.height}px) rotate(${at.tilt}deg) scale(${at.scale})`;
  let last = performance.now(), rest = 0, asked = true, moved = false, frame;

  const step = now => {
    if (!atom.isConnected) return end(null); // The page was drawn anew.
    const dt = Math.min(now - last, 50);
    last = now;
    const k = calm() ? 1 : 1 - Math.exp(-dt / 38), dx = pointer.x - at.x;
    at.x += dx * k;
    at.y += (pointer.y - at.y) * k;
    at.scale += (small - at.scale) * (calm() ? 1 : 1 - Math.exp(-dt / 70));
    at.tilt = calm() ? 0 : at.tilt + (clamp(dx * 0.12, -6, 6) - at.tilt) * k;
    ghost.style.transform = shape();
    if (scroll) {
      const r = scroll.getBoundingClientRect(), near = 64;
      const by = pointer.y < r.top + near ? pointer.y - r.top - near : pointer.y > r.bottom - near ? pointer.y - r.bottom + near : 0;
      const was = scroll.scrollTop;
      scroll.scrollTop += clamp(by, -near, near) * dt * 0.014;
      asked ||= scroll.scrollTop !== was;
    }
    if (asked && now >= rest) {
      asked = false;
      const to = aim(root, line, atom, pointer.x, pointer.y);
      if (to && reflow(root, line, () => put(to, line, atom))) {
        moved = true;
        rest = now + 90; // Let the text settle before looking at it again.
        asked = true;
      }
    }
    frame = requestAnimationFrame(step);
  };

  const over = new AbortController(), on = { signal: over.signal, capture: true };
  const end = done => {
    over.abort();
    cancelAnimationFrame(frame);
    document.body.classList.remove('dragging-image');
    atom.classList.remove('slot');
    const key = img.dataset.image;
    if (done !== null) dropped(done && moved);
    // The image lands in its place, which may have been drawn anew by now.
    const now = done !== null && root.querySelector(`img[data-image="${CSS.escape(key)}"]`);
    if (!now || calm()) return ghost.remove();
    const r = now.getBoundingClientRect(), s = r.width / from.width;
    ghost.style.transformOrigin = '0 0';
    const a = at.x - hx * from.width * at.scale, b = at.y - hy * from.height * at.scale;
    now.style.opacity = 0;
    const land = ghost.animate([
      { transform: `translate(${a}px, ${b}px) scale(${at.scale})` },
      { transform: `translate(${r.left}px, ${r.top}px) scale(${s})`, boxShadow: 'none' },
    ], { duration: 190, easing: 'cubic-bezier(.2, .9, .25, 1)' });
    land.onfinish = land.oncancel = () => { now.style.removeProperty('opacity'); ghost.remove(); };
  };
  addEventListener('pointermove', e => {
    if (e.pointerId !== down.pointerId) return;
    pointer.x = e.clientX;
    pointer.y = e.clientY;
    asked = true;
  }, on);
  addEventListener('pointerup', e => {
    if (e.pointerId !== down.pointerId) return;
    // Quick hands let go before the text caught up.
    const to = atom.isConnected && aim(root, line, atom, e.clientX, e.clientY);
    if (to && put(to, line, atom)) moved = true;
    end(atom.isConnected ? true : null);
  }, on);
  addEventListener('pointercancel', () => end(false), on);
  addEventListener('blur', e => { if (e.target === window) end(false); }, on);
  addEventListener('keydown', e => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === 'Escape') end(false);
  }, on);
  frame = requestAnimationFrame(step);
}

const bare = b => !b.textContent.trim() && !b.querySelector('.atom');

// Where the image would go: a line of its own next to the block `by`, the empty
// line `into`, or in the text at `node` and `offset`. Nothing if it should stay.
function aim(root, line, atom, x, y) {
  if (inside(atom.getBoundingClientRect(), x, y)) return null;
  const page = root.getBoundingClientRect();
  x = clamp(x, page.left + 3, page.right - 3);
  let by = null, r = null, far = Infinity;
  for (const b of root.children) {
    if (b === line) continue;
    const q = b.getBoundingClientRect(), d = Math.max(q.top - y, y - q.bottom, 0);
    if (d < far) [by, r, far] = [b, q, d];
  }
  if (!by) return null;
  if (bare(by) && !by.matches('.opaque')) return { into: by };
  const edge = Math.min(9, r.height * 0.32), middle = (r.top + r.bottom) / 2;
  if (by.matches('.opaque')) return { by, after: y > middle };
  if (y < r.top + edge) return { by, after: false };
  if (y > r.bottom - edge) return { by, after: true };

  const c = document.caretRangeFromPoint(x, y);
  if (!c || !by.contains(c.startContainer)) return { by, after: y > middle };
  let node = c.startContainer, offset = c.startOffset;
  // Not in the middle of a link, a reference or a chip.
  const whole = (node.nodeType === 1 ? node : node.parentElement).closest('a, .bare, .atom');
  if (whole && by.contains(whole)) {
    if (whole === atom) return null;
    const w = whole.getBoundingClientRect(), i = [...whole.parentNode.childNodes].indexOf(whole);
    return { node: whole.parentNode, offset: x > (w.left + w.right) / 2 ? i + 1 : i };
  }
  if (node.nodeType === 3) {
    // Nor of a word.
    const t = node.data;
    let a = offset, b = offset;
    while (a > 0 && /[\p{L}\p{N}'’_-]/u.test(t[a - 1])) a--;
    while (b < t.length && /[\p{L}\p{N}'’_-]/u.test(t[b])) b++;
    if (a < offset && offset < b) offset = offset - a < b - offset ? a : b;
  }
  return { node, offset };
}

// Puts it there. Returns whether that changed anything.
function put(to, line, atom) {
  if (to.into) {
    if (to.into.contains(atom)) return false;
    line.remove();
    to.into.prepend(atom);
    return true;
  }
  if (to.by) {
    if (to.by.parentNode === null) return false;
    if (line.contains(atom) && (to.after ? to.by.nextSibling : to.by.previousSibling) === line) return false;
    line.replaceChildren(atom);
    if (to.after) to.by.after(line); else to.by.before(line);
    return true;
  }
  const r = document.createRange();
  r.setStart(to.node, to.offset);
  const block = (to.node.nodeType === 1 ? to.node : to.node.parentElement).closest('.b');
  if (block.contains(atom)) {
    // Right next to where it is already.
    const gap = document.createRange(), i = [...atom.parentNode.childNodes].indexOf(atom);
    const before = r.comparePoint(atom.parentNode, i) > 0;
    if (before) { gap.setStart(to.node, to.offset); gap.setEnd(atom.parentNode, i); }
    else { gap.setStart(atom.parentNode, i + 1); gap.setEnd(to.node, to.offset); }
    const between = gap.cloneContents();
    if (!between.textContent && !between.querySelector?.('.atom, br')) return false;
  }
  if (!line.contains(to.node)) line.remove();
  r.insertNode(atom);
  block.normalize();
  return true;
}

// Runs `change`, and lets the blocks that it moved glide to their new places.
function reflow(root, line, change) {
  const seen = [...root.children].filter(b => {
    const r = b.getBoundingClientRect();
    return r.bottom > -300 && r.top < innerHeight + 300;
  });
  const was = new Map(seen.map(b => [b, b.getBoundingClientRect().top]));
  if (!change()) return false;
  if (calm()) return true;
  for (const b of seen) b.getAnimations().forEach(a => a.id === 'reflow' && a.cancel());
  for (const b of seen) {
    if (!b.isConnected || b === line) continue;
    const by = was.get(b) - b.getBoundingClientRect().top;
    if (Math.abs(by) < 1) continue;
    b.animate([{ transform: `translateY(${by}px)` }, { transform: 'none' }],
      { id: 'reflow', duration: REFLOW, easing: 'cubic-bezier(.2, .8, .2, 1)' });
  }
  return true;
}
