// A stand-in for Google, for trying Graphlo's Google side without an account.
// Run it in the console of `trunk serve`, then connect with any client ID.
// `G` has the fake docs, a log of requests, and switches for being offline
// (`G.down`) or signed out (`G.expired`). `G.edit` is someone else typing.
window.G = (() => {
  const files = {}, docs = {}; let n = 0, clock = Date.now(); const log = [];
  const stamp = () => new Date(clock += 1000).toISOString();
  // doc = {rev, chars:[{c,s}], paras by '\n' cell p:{style,bullet}}
  const mk = (id, text) => { docs[id] = { rev: 1, cells: [...text].map(c => c === '\n' ? { c, p: { k: 'NORMAL_TEXT' } } : { c, s: {} }) }; };
  const add = (name, props, text, folder) => { const id = 'gdoc' + (++n); files[id] = { id, name, mimeType: 'application/vnd.google-apps.document', appProperties: props, modifiedTime: stamp(), folder }; mk(id, text + '\n'); return id; };
  const json = (o, status = 200) => new Response(JSON.stringify(o), { status, headers: { 'Content-Type': 'application/json' } });
  const get = id => {
    const d = docs[id], content = [{ endIndex: 1, sectionBreak: {} }], lists = {}; let i = 1, els = [], start = 1, run = null;
    const flush = () => { if (run) els.push(run); run = null; };
    for (const x of d.cells) {
      const st = JSON.stringify(x.s || {});
      if (!run || run._s !== st) { flush(); run = { startIndex: i, endIndex: i, _s: st, textRun: { content: '', textStyle: x.s || {} } }; }
      run.textRun.content += x.c; i += x.c.length; run.endIndex = i;
      if (x.c === '\n') { flush(); const p = { elements: els, paragraphStyle: { namedStyleType: x.p.k } };
        if (x.p.b) { const L = 'L' + x.p.b.preset; lists[L] = { listProperties: { nestingLevels: Array(9).fill(x.p.b.preset.startsWith('NUM') ? { glyphType: 'DECIMAL' } : x.p.b.preset.includes('CHECK') ? { glyphType: 'GLYPH_TYPE_UNSPECIFIED' } : { glyphSymbol: '●' }) } }; p.bullet = { listId: L, ...(x.p.b.level ? { nestingLevel: x.p.b.level } : {}) }; }
        content.push({ startIndex: start, endIndex: i, paragraph: p }); els = []; start = i; }
    }
    return { documentId: id, revisionId: 'r' + d.rev, body: { content }, lists };
  };
  const at = (d, idx) => { let p = 1; for (let i = 0; i < d.cells.length; i++) { if (p === idx) return i; p += d.cells[i].c.length; } if (p === idx) return d.cells.length; throw 'bad index ' + idx; };
  const ends = (d, r) => { const a = at(d, r.startIndex), b = at(d, r.endIndex), out = []; for (let i = a; i < d.cells.length; i++) if (d.cells[i].c === '\n') { out.push(i); if (i >= b - 1) break; } return out; };
  const apply = (d, r) => {
    const [k, v] = Object.entries(r)[0];
    if (k === 'insertText') { const i = at(d, v.location.index); if (i >= d.cells.length) throw 'insert past end'; const e = d.cells.slice(i).find(c => c.c === '\n'); const s = (d.cells[i - 1] || {}).s || {}; d.cells.splice(i, 0, ...[...v.text].map(c => c === '\n' ? { c, p: structuredClone(e.p) } : { c, s: { ...s } })); }
    else if (k === 'deleteContentRange') { const a = at(d, v.range.startIndex), b = at(d, v.range.endIndex); if (b >= d.cells.length || a >= b) throw 'bad delete'; d.cells.splice(a, b - a); }
    else if (k === 'updateTextStyle') { const a = at(d, v.range.startIndex), b = at(d, v.range.endIndex); for (let i = a; i < b; i++) if (d.cells[i].s) for (const f of v.fields.split(',')) { if (v.textStyle[f] === undefined) delete d.cells[i].s[f]; else d.cells[i].s[f] = v.textStyle[f]; } }
    else if (k === 'updateParagraphStyle') { if (v.paragraphStyle.namedStyleType) ends(d, v.range).forEach(i => d.cells[i].p.k = v.paragraphStyle.namedStyleType); }
    else if (k === 'deleteParagraphBullets') ends(d, v.range).forEach(i => delete d.cells[i].p.b);
    else if (k === 'createParagraphBullets') { for (const e of ends(d, v.range).reverse()) { let s = e; while (s > 0 && d.cells[s - 1].c !== '\n') s--; let t = 0; while (d.cells[s + t].c === '\t') t++; d.cells[e].p.b = { preset: v.bulletPreset, level: t }; d.cells.splice(s, t); } }
    else throw 'unknown ' + k;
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
    if (u.pathname === '/drive/v3/files' && r.method === 'GET') { const q = u.searchParams.get('q'); let fs = Object.values(files).filter(f => !f.trashed);
      if (q.includes("value='folder'")) fs = fs.filter(f => f.appProperties?.graphlo === 'folder');
      else { fs = fs.filter(f => f.mimeType.endsWith('document')); if (q.includes("value='page'")) fs = fs.filter(f => f.appProperties?.graphlo === 'page' || f.folder); }
      return json({ files: fs }); }
    if (u.pathname === '/drive/v3/files') { const id = (body.mimeType.endsWith('folder') ? 'folder' : 'gdoc') + (++n); files[id] = { id, ...body, modifiedTime: stamp() }; if (!body.mimeType.endsWith('folder')) mk(id, '\n'); return json(files[id]); }
    let m = u.pathname.match(/^\/drive\/v3\/files\/(\w+)$/);
    if (m) { const f = files[m[1]]; const { appProperties, ...rest } = body; Object.assign(f, rest); if (appProperties) { f.appProperties = { ...f.appProperties }; for (const [k, v] of Object.entries(appProperties)) if (v === null) delete f.appProperties[k]; else f.appProperties[k] = v; } return json({ id: f.id }); }
    m = u.pathname.match(/^\/v1\/documents\/(\w+)(:batchUpdate)?$/); const d = docs[m[1]];
    if (!m[2]) return json(get(m[1]));
    if (body.writeControl && body.writeControl.requiredRevisionId !== 'r' + d.rev) return json({ error: { message: 'revision mismatch' } }, 400);
    const copy = structuredClone(d);
    try { body.requests.forEach(x => apply(copy, x)); } catch (e) { log.push(['REFUSED', String(e)]); return json({ error: { message: String(e) } }, 400); }
    copy.rev++; docs[m[1]] = copy; files[m[1]].modifiedTime = stamp(); return json({});
  };
  const a = add('Roadmap', { graphlo: 'page', graphloOrder: '0' }, 'Our plan for the year\nSecond line');
  const b = add('Hiring', { graphlo: 'page', graphloParent: a, graphloOrder: '0' }, 'See https://docs.google.com/document/d/' + a + '/edit for context');
  add('Dropped in by a colleague', undefined, 'Hello', true);
  add('Unrelated doc', undefined, 'Not a page');
  let signed = false;
  window.__TAURI__ = { core: { invoke: async (c, x) => { log.push(['invoke', c]); if (c === 'sign_in') { signed = true; return { configured: true, signed_in: true, all_docs: x.allDocs }; } if (c === 'access_token') { if (!signed || G.expired) throw 'signed out'; return 'fake'; } if (c === 'account') return { configured: false, signed_in: false, all_docs: false }; return null; } } };
  const text = id => docs[id].cells.map(c => c.c).join('');
  const edit = (id, idx, t) => { apply(docs[id], { insertText: { location: { index: idx }, text: t } }); docs[id].rev++; files[id].modifiedTime = stamp(); };
  return { files, docs, log, text, get, edit, a, b, down: false, expired: false };
})(); Object.keys(G.files)
