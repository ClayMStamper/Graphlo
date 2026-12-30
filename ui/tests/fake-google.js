// A stand-in for Google, for trying Graphlo's Google side without an account.
// Run it in the console of `trunk serve`, then connect with any client ID.
//
// `G` has the fake docs and a log of requests. Switches: `G.down` (offline),
// `G.expired` (signed out), `G.stuck` (moving a tab silently does nothing) and
// `G.countsSelf` (the index of a move counts the tab that is moving).
// `G.edit(tab, at, text)` is someone else typing in the first doc.
// `G.noComments` refuses to show comments. `G.answers` is what the stand-in for
// the AI says next, and `G.asked` what it was sent.
window.G = (() => {
  const files = {}, docs = {}, log = [];
  let n = 0, clock = Date.now();
  const stamp = () => new Date((clock += 1000)).toISOString();
  const cells = text => [...text].map(c => (c === '\n' ? { c, p: { k: 'NORMAL_TEXT' } } : { c, s: {} }));
  const tab = (id, title, text, parent = null) => ({ id, title, parent, cells: cells(text + '\n') });
  const add = (name, tabs) => {
    const id = 'gdoc' + ++n;
    files[id] = { id, name, mimeType: 'application/vnd.google-apps.document', modifiedTime: stamp() };
    docs[id] = { rev: 1, tabs, notes: [] };
    return id;
  };
  const json = (o, status = 200) =>
    new Response(JSON.stringify(o), { status, headers: { 'Content-Type': 'application/json' } });

  const content = t => {
    const out = [{ endIndex: 1, sectionBreak: {} }], lists = {}, objects = {};
    // Addresses of images run out. The first one here already has.
    const uri = G.stale ? 'https://127.0.0.1:9/expired.png' : PICTURE;
    const o = { embeddedObject: { size: { width: { magnitude: 120 } }, imageProperties: { contentUri: uri } } };
    let i = 1, els = [], start = 1, run = null;
    const flush = () => { if (run) els.push(run); run = null; };
    for (const x of t.cells) {
      const st = JSON.stringify(x.s || {});
      if (x.obj) {
        flush();
        els.push({ startIndex: i, endIndex: ++i, inlineObjectElement: { inlineObjectId: x.obj } });
        objects[x.obj] = { inlineObjectProperties: { embeddedObject: { ...o.embeddedObject, ...x.alt,
          size: { width: { magnitude: x.w || 120 }, height: { magnitude: x.h || 40 } } } } };
        continue;
      }
      if (!run || run._s !== st) {
        flush();
        run = { startIndex: i, endIndex: i, _s: st, textRun: { content: '', textStyle: x.s || {} } };
      }
      run.textRun.content += x.c;
      run.endIndex = i += x.c.length;
      if (x.c !== '\n') continue;
      flush();
      const p = { elements: els, paragraphStyle: { namedStyleType: x.p.k, ...(x.p.al && { alignment: x.p.al }) } };
      if (x.p.floats) p.positionedObjectIds = x.p.floats;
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
    return {
      body: { content: out }, lists,
      inlineObjects: objects,
      positionedObjects: { pic: { positionedObjectProperties: o } },
    };
  };
  const PICTURE = 'https://www.google.com/images/branding/googlelogo/1x/googlelogo_color_272x92dp.png';
  const threads = d => d.notes.map(({ cells, ...t }) => t);
  const anchors = (d, t) => Object.fromEntries(d.notes.flatMap(n => {
    const on = t.cells.map((c, i) => (n.cells.includes(c) ? i : -1)).filter(i => i >= 0);
    if (!on.length) return [];
    const at = i => 1 + t.cells.slice(0, i).reduce((s, c) => s + c.c.length, 0);
    const ranges = [{ startIndex: at(on[0]), endIndex: at(on[on.length - 1] + 1), tabId: t.id }];
    return [[n.anchorId, { anchorId: n.anchorId, ranges }]];
  }));
  const post = (content, me = true, more = {}) => ({
    postId: 'p' + ++n, content, author: { displayName: me ? 'You' : 'Ann Lee', me }, createTime: stamp(), ...more });
  const note = (d, t, from, to, content, me) => {
    const cs = t.cells.slice(from, to);
    const x = { commentId: 'c' + ++n, anchorId: 'a' + n, status: 'OPEN', plainTextQuote: cs.map(c => c.c).join(''),
      headPost: post(content, me), replies: [], cells: cs };
    d.notes.push(x);
    return x;
  };
  const kids = (d, parent) => d.tabs.filter(t => t.parent === parent);
  const tree = (d, parent = null) => kids(d, parent).map((t, index) => ({
    tabProperties: { tabId: t.id, title: t.title, index, ...(parent && { parentTabId: parent }) },
    documentTab: { ...content(t), commentAnchors: anchors(d, t) },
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
    const thread = () => d.notes.find(x => x.commentId === v.commentId) || (() => { throw 'no comment'; })();
    if (k === 'addCommentReply') {
      const x = thread(), a = v.post.commentAction;
      if (!v.post.content && !a) throw 'empty post';
      if (a) x.status = a === 'RESOLVE' ? 'RESOLVED' : 'OPEN';
      x.replies.push(post(v.post.content || '', true, a ? { commentAction: a } : {}));
      return {};
    }
    if (k === 'deleteComment') {
      if (!thread().headPost.author.me) throw 'not yours';
      d.notes = d.notes.filter(x => x !== thread());
      return {};
    }
    if (k === 'deleteCommentReply') {
      const x = thread();
      x.replies = x.replies.filter(p => p.postId !== v.postId || !p.author.me);
      return {};
    }
    const t = known(d, (v.range || v.location).tabId);
    if (k === 'insertComment') {
      if (!v.content || v.range.startIndex >= v.range.endIndex) throw 'bad comment';
      note(d, t, at(t, v.range.startIndex), at(t, v.range.endIndex), v.content, true);
      return {};
    }
    if (k === 'insertText') {
      const i = at(t, v.location.index);
      if (i >= t.cells.length) throw 'insert past end';
      const e = t.cells.slice(i).find(c => c.c === '\n'), s = (t.cells[i - 1] || {}).s || {};
      t.cells.splice(i, 0, ...[...v.text].map(c => (c === '\n' ? { c, p: structuredClone(e.p) } : { c, s: { ...s } })));
    } else if (k === 'insertInlineImage') {
      const i = at(t, v.location.index), { width, height } = v.objectSize;
      if (i >= t.cells.length) throw 'insert past end';
      if (v.uri !== PICTURE || G.noInsert) throw 'insertInlineImage: there was a problem retrieving the image';
      const id = 'kix.' + ++n;
      t.cells.splice(i, 0, { c: '\uE000', obj: id, w: width.magnitude, h: height.magnitude });
      return { insertInlineImage: { objectId: id } };
    } else if (k === 'deleteContentRange') {
      const a = at(t, v.range.startIndex), b = at(t, v.range.endIndex);
      if (b >= t.cells.length || a >= b) throw 'bad delete';
      t.cells.slice(a, b).forEach(c => c.obj && G.deleted.push(c.obj));
      t.cells.splice(a, b - a);
    } else if (k === 'updateTextStyle') {
      if (v.textStyle.link?.tabId) known(d, v.textStyle.link.tabId);
      for (let i = at(t, v.range.startIndex); i < at(t, v.range.endIndex); i++)
        if (t.cells[i].s) for (const f of v.fields.split(','))
          if (v.textStyle[f] === undefined) delete t.cells[i].s[f]; else t.cells[i].s[f] = v.textStyle[f];
    } else if (k === 'updateParagraphStyle') {
      const name = v.paragraphStyle.namedStyleType;
      if (name) ends(t, v.range).forEach(i => (t.cells[i].p.k = name));
      if (v.fields.includes('alignment')) ends(t, v.range).forEach(i => (t.cells[i].p.al = v.paragraphStyle.alignment));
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
    const body = JSON.parse((r.method !== 'GET' && (await r.text())) || 'null');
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
    if (m && r.method === 'DELETE') { G.removed.push(files[m[1]].name); delete files[m[1]]; delete docs[m[1]]; return new Response(null, { status: 204 }); }
    if (m) return files[m[1]] ? json(files[m[1]]) : json({ error: { message: 'gone' } }, 404);
    m = u.pathname.match(/^\/v1\/documents\/(\w+)(:batchUpdate)?$/);
    const d = docs[m[1]];
    if (!d) return json({ error: { message: 'gone' } }, 404);
    if (!m[2] && G.noComments && u.searchParams.get('commentsViewMode')) return json({ error: { message: 'no' } }, 403);
    if (!m[2]) return json({ documentId: m[1], title: files[m[1]].name, revisionId: 'r' + d.rev, tabs: tree(d),
      ...(u.searchParams.get('commentsViewMode') && { comments: threads(d) }) });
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
  const D = docs[main];
  note(D, D.tabs[1], 10, 14, 'Which town?', false).replies.push(post('Any of them', true));
  note(D, D.tabs[3], 0, 5, 'Rename to villages?', false);
  Object.assign(note(D, D.tabs[1], 0, 4, 'Old question', true), { status: 'RESOLVED' });
  D.tabs[2].cells.splice(-1, 0, { c: '\uE000', obj: 'pic' });
  D.tabs[3].cells.push(...cells('Beside a floating image\nEnd\n'));
  D.tabs[3].cells.filter(c => c.p)[1].p.floats = ['pic'];
  add('Another doc', [tab('t.0', 'Tab 1', 'Hello')]);

  let signed = false;
  const runs = {};
  window.__TAURI__ = { core: { invoke: async (c, x) => {
    if (c === 'sign_in') { signed = true; return { configured: true, signed_in: true, all_docs: x.allDocs }; }
    if (c === 'access_token') { if (!signed || G.expired) throw 'signed out'; return 'fake'; }
    if (c === 'ai_services') return [{ id: 'claude', name: 'Claude', help: G.noClaude ? 'Install it.' : '',
      models: [['', 'Default model'], ['opus', 'Opus'], ['haiku', 'Haiku']], efforts: [['', 'Default effort'], ['low', 'Low effort']] }];
    if (c === 'ai_start') {
      G.asked.push(x);
      if (x.session && G.forgotten) { runs[++n] = [{ type: 'lost' }]; return n; }
      runs[++n] = [{ type: 'session', id: 'ab-1' }, { type: 'thinking' }, ...(G.answers.shift() || 'Hello.').match(/[^]{1,9}/g).map(text => ({ type: 'text', text }))];
      return n;
    }
    if (c === 'ai_next') { await new Promise(f => setTimeout(f, G.slow || 5)); return (runs[x.run] || []).splice(0, 2); }
    if (c === 'ai_stop') { G.stopped = x.run; delete runs[x.run]; return null; }
    if (c === 'image') {
      G.images.push(x.url);
      if (x.url !== PICTURE || G.noImages) throw '127.0.0.1 answered 403 Forbidden';
      const v = new OffscreenCanvas(272, 92), g = v.getContext('2d');
      g.fillStyle = '#c33'; g.fillRect(0, 0, 272, 92);
      return (await v.convertToBlob()).arrayBuffer();
    }
    if (c === 'upload_image') {
      if (G.noUpload) throw 'Google did not take the image: storage is full';
      await new Promise(f => setTimeout(f, G.slowUpload || 30));
      const id = add('Graphlo image (temporary)', [tab('t.0', 'Tab 1', '')]);
      docs[id].tabs[0].cells.unshift({ c: '\uE000', obj: 'up' + n, w: x.width, h: x.height });
      G.uploads.push([x.width, x.height, x.data.length]);
      return id;
    }
    if (c === 'chats_list') return Object.entries(G.chats).filter(([k]) => k.startsWith(x.book + '/'))
      .map(([k, t]) => { const { title, updated } = JSON.parse(t); return { id: k.split('/')[1], title, updated }; }).sort((a, b) => b.updated - a.updated);
    if (c === 'chat_read') return G.chats[x.book + '/' + x.id];
    if (c === 'chat_write') { G.chats[x.book + '/' + x.id] = x.text; return null; }
    if (c === 'chat_delete') { delete G.chats[x.book + '/' + x.id]; return null; }
    if (c === 'app_version') return '0.3.0';
    if (c === 'update_check') { if (G.down) throw 'GitHub could not be reached.'; return { current: '0.3.0', newer: G.newer || null, installs: true }; }
    if (c === 'update_install') { G.installed = docs[main].rev; throw 'The download failed.'; }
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
  return { files, docs, log, text, edit, shape, main, down: false, expired: false, stuck: false, countsSelf: false, answers: [], asked: [], images: [], stale: false, deleted: [], removed: [], uploads: [], chats: {},
    notes: () => docs[main].notes };
})();
