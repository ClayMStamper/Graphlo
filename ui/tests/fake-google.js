// A stand-in for Google, for trying Graphlo's Google side without an account.
// Run it in the console of `trunk serve`, then connect with any client ID.
//
// `G` has the fake docs and a log of requests. Switches: `G.down` (offline),
// `G.expired` (signed out), `G.stuck` (moving a tab silently does nothing) and
// `G.countsSelf` (the index of a move counts the tab that is moving).
// `G.edit(tab, at, text)` is someone else typing in the first doc.
window.G = (() => {
  const files = {}, docs = {}, log = [];
  let n = 0, clock = Date.now();
  const stamp = () => new Date((clock += 1000)).toISOString();
  const cells = text => [...text].map(c => (c === '\n' ? { c, p: { k: 'NORMAL_TEXT' } } : { c, s: {} }));
  const tab = (id, title, text, parent = null) => ({ id, title, parent, cells: cells(text + '\n') });
  const add = (name, tabs) => {
    const id = 'gdoc' + ++n;
    files[id] = { id, name, mimeType: 'application/vnd.google-apps.document', modifiedTime: stamp() };
    docs[id] = { rev: 1, tabs };
    return id;
  };
  const json = (o, status = 200) =>
    new Response(JSON.stringify(o), { status, headers: { 'Content-Type': 'application/json' } });

  const content = t => {
    const out = [{ endIndex: 1, sectionBreak: {} }], lists = {};
    let i = 1, els = [], start = 1, run = null;
    const flush = () => { if (run) els.push(run); run = null; };
    for (const x of t.cells) {
      const st = JSON.stringify(x.s || {});
      if (!run || run._s !== st) {
        flush();
        run = { startIndex: i, endIndex: i, _s: st, textRun: { content: '', textStyle: x.s || {} } };
      }
      run.textRun.content += x.c;
      run.endIndex = i += x.c.length;
      if (x.c !== '\n') continue;
      flush();
      const p = { elements: els, paragraphStyle: { namedStyleType: x.p.k } };
      if (x.p.b) {
        const { preset, level } = x.p.b, L = 'L' + preset;
        const glyph = preset.startsWith('NUM') ? { glyphType: 'DECIMAL' }
          : preset.includes('CHECK') ? { glyphType: 'GLYPH_TYPE_UNSPECIFIED' } : { glyphSymbol: '●' };
        lists[L] = { listProperties: { nestingLevels: Array(9).fill(glyph) } };
        p.bullet = { listId: L, ...(level ? { nestingLevel: level } : {}) };
      }
      out.push({ startIndex: start, endIndex: i, paragraph: p });
      els = [];
      start = i;
    }
    return { body: { content: out }, lists };
  };
  const kids = (d, parent) => d.tabs.filter(t => t.parent === parent);
  const tree = (d, parent = null) => kids(d, parent).map((t, index) => ({
    tabProperties: { tabId: t.id, title: t.title, index, ...(parent && { parentTabId: parent }) },
    documentTab: content(t),
    childTabs: tree(d, t.id),
  }));

  const at = (t, idx) => {
    let p = 1;
    for (let i = 0; i < t.cells.length; i++) { if (p === idx) return i; p += t.cells[i].c.length; }
    if (p === idx) return t.cells.length;
    throw 'bad index ' + idx;
  };
  const ends = (t, r) => {
    const a = at(t, r.startIndex), b = at(t, r.endIndex), out = [];
    for (let i = a; i < t.cells.length; i++) if (t.cells[i].c === '\n') { out.push(i); if (i >= b - 1) break; }
    return out;
  };
  const known = (d, id) => d.tabs.find(t => t.id === id) || (() => { throw 'no tab ' + id; })();
  // Puts a tab at `index` among its siblings by reordering the flat list.
  const insert = (d, t, index) => {
    const next = kids(d, t.parent)[index];
    d.tabs.splice(next ? d.tabs.indexOf(next) : d.tabs.length, 0, t);
  };
  const apply = (d, r) => {
    const [k, v] = Object.entries(r)[0];
    if (k === 'addDocumentTab') {
      const { title = 'Tab', parentTabId = null, index } = v.tabProperties;
      if (parentTabId) known(d, parentTabId);
      const t = tab('t.n' + ++n, title, '', parentTabId);
      insert(d, t, index ?? 1e9);
      return { addDocumentTab: { tabProperties: { tabId: t.id, title } } };
    }
    if (k === 'deleteTab') {
      known(d, v.tabId);
      const gone = [v.tabId];
      for (const id of gone) gone.push(...kids(d, id).map(t => t.id));
      if (gone.length >= d.tabs.length) throw 'cannot delete the last tab';
      d.tabs = d.tabs.filter(t => !gone.includes(t.id));
      return {};
    }
    if (k === 'updateDocumentTabProperties') {
      const f = v.fields.split(','), p = v.tabProperties, t = known(d, p.tabId);
      if (f.includes('title')) t.title = p.title;
      if (f.includes('index') && !G.stuck) {
        const parent = p.parentTabId ?? null, old = kids(d, t.parent).indexOf(t);
        const down = parent === t.parent && old < p.index;
        d.tabs.splice(d.tabs.indexOf(t), 1);
        t.parent = parent;
        insert(d, t, G.countsSelf && down ? p.index - 1 : p.index);
      }
      return {};
    }
    const t = known(d, (v.range || v.location).tabId);
    if (k === 'insertText') {
      const i = at(t, v.location.index);
      if (i >= t.cells.length) throw 'insert past end';
      const e = t.cells.slice(i).find(c => c.c === '\n'), s = (t.cells[i - 1] || {}).s || {};
      t.cells.splice(i, 0, ...[...v.text].map(c => (c === '\n' ? { c, p: structuredClone(e.p) } : { c, s: { ...s } })));
    } else if (k === 'deleteContentRange') {
      const a = at(t, v.range.startIndex), b = at(t, v.range.endIndex);
      if (b >= t.cells.length || a >= b) throw 'bad delete';
      t.cells.splice(a, b - a);
    } else if (k === 'updateTextStyle') {
      if (v.textStyle.link?.tabId) known(d, v.textStyle.link.tabId);
      for (let i = at(t, v.range.startIndex); i < at(t, v.range.endIndex); i++)
        if (t.cells[i].s) for (const f of v.fields.split(','))
          if (v.textStyle[f] === undefined) delete t.cells[i].s[f]; else t.cells[i].s[f] = v.textStyle[f];
    } else if (k === 'updateParagraphStyle') {
      const name = v.paragraphStyle.namedStyleType;
      if (name) ends(t, v.range).forEach(i => (t.cells[i].p.k = name));
    } else if (k === 'deleteParagraphBullets') {
      ends(t, v.range).forEach(i => delete t.cells[i].p.b);
    } else if (k === 'createParagraphBullets') {
      for (const e of ends(t, v.range).reverse()) {
        let s = e, level = 0;
        while (s > 0 && t.cells[s - 1].c !== '\n') s--;
        while (t.cells[s + level].c === '\t') level++;
        t.cells[e].p.b = { preset: v.bulletPreset, level };
        t.cells.splice(s, level);
      }
    } else throw 'unknown ' + k;
    return {};
  };

  const real = window.fetch;
  window.fetch = async (req, opt) => {
    const r = new Request(req, opt), u = new URL(r.url);
    if (!u.host.endsWith('googleapis.com')) return real(req, opt);
    if (r.headers.get('Authorization') !== 'Bearer fake') return json({ error: { message: 'no auth' } }, 401);
    const body = r.method === 'GET' ? null : JSON.parse(await r.text());
    log.push([r.method, u.pathname, u.searchParams.get('q'), body]);
    await new Promise(f => setTimeout(f, 60));
    if (G.down) throw new TypeError('offline');
    if (u.pathname === '/drive/v3/files' && r.method === 'GET') {
      const q = u.searchParams.get('q'), word = (q.match(/name contains '(.*)'/) || [, ''])[1].toLowerCase();
      const type = q.includes("value='folder'") ? 'folder' : 'document';
      return json({ files: Object.values(files).filter(f => f.mimeType.endsWith(type) && f.name.toLowerCase().includes(word)) });
    }
    if (u.pathname === '/drive/v3/files') {
      if (body.mimeType.endsWith('document')) return json(files[add(body.name, [tab('t.0', 'Tab 1', '')])]);
      const id = 'folder' + ++n;
      return json((files[id] = { id, ...body }));
    }
    let m = u.pathname.match(/^\/drive\/v3\/files\/(\w+)$/);
    if (m) return files[m[1]] ? json(files[m[1]]) : json({ error: { message: 'gone' } }, 404);
    m = u.pathname.match(/^\/v1\/documents\/(\w+)(:batchUpdate)?$/);
    const d = docs[m[1]];
    if (!d) return json({ error: { message: 'gone' } }, 404);
    if (!m[2]) return json({ documentId: m[1], title: files[m[1]].name, revisionId: 'r' + d.rev, tabs: tree(d) });
    if (body.writeControl && body.writeControl.requiredRevisionId !== 'r' + d.rev)
      return json({ error: { message: 'revision mismatch' } }, 400);
    const copy = structuredClone(d);
    let replies;
    try { replies = body.requests.map(x => apply(copy, x)); } catch (e) {
      log.push(['REFUSED', String(e)]);
      return json({ error: { message: String(e) } }, 400);
    }
    copy.rev++;
    docs[m[1]] = copy;
    files[m[1]].modifiedTime = stamp();
    return json({ replies });
  };

  const main = add('Pattern Language', [
    tab('t.0', 'Patterns', 'All of them'),
    tab('t.1', 'Events', 'Held in a town, see Guilds', 't.0'),
    tab('t.2', 'Guilds', 'Pasted: https://docs.google.com/document/d/gdoc1/edit?tab=t.3', 't.0'),
    tab('t.3', 'Towns', 'Where people live', 't.0'),
    tab('t.4', 'Deprecated', 'Old'),
    tab('t.5', 'Old idea', 'Older', 't.4'),
  ]);
  // Someone linked the word "Guilds" in Google Docs.
  docs[main].tabs[1].cells.slice(-7, -1).forEach(c => (c.s.link = { tabId: 't.2' }));
  add('Another doc', [tab('t.0', 'Tab 1', 'Hello')]);

  let signed = false;
  window.__TAURI__ = { core: { invoke: async (c, x) => {
    if (c === 'sign_in') { signed = true; return { configured: true, signed_in: true, all_docs: x.allDocs }; }
    if (c === 'access_token') { if (!signed || G.expired) throw 'signed out'; return 'fake'; }
    if (c === 'account') return { configured: false, signed_in: false, all_docs: false };
    return null;
  } } };
  const text = id => docs[main].tabs.find(t => t.id === id).cells.map(c => c.c).join('');
  const edit = (id, index, t) => {
    apply(docs[main], { insertText: { location: { index, tabId: id }, text: t } });
    docs[main].rev++;
    files[main].modifiedTime = stamp();
  };
  const shape = (p = null) => kids(docs[main], p).map(t => t.title + (kids(docs[main], t.id).length ? `(${shape(t.id)})` : '')).join(' ');
  return { files, docs, log, text, edit, shape, main, down: false, expired: false, stuck: false, countsSelf: false };
})();
