// The Dashboard page of the main window: turns the dashboard on, chooses its screen, and
// arranges its pages of tiles (src-tauri/src/dash.rs). The dashboard itself is dash.html. A
// change is saved at once and the dashboard redraws as it is made.
const dashEdit = { st: null, at: 0, sel: null, timer: 0, hosts: [], keys: [], towns: [], notes: [], assist: { apps: [], prompts: [] } };

function dashSave() {
  clearTimeout(dashEdit.timer);
  const pages = dashEdit.st.pages;
  dashEdit.timer = setTimeout(() => invoke('dash_layout', { pages }).catch((e) => toast(e, true)), 200);
}
const dashNow = () => dashEdit.st.pages[dashEdit.at];
const dashPicked = () => dashNow()?.tiles.find((t) => t.id === dashEdit.sel);
const dashRedraw = () => { if (tab === 'dash') redrawKeeping(page, dashDraw); };

function dashAdd(kind, options = {}) {
  const t = dashNewTile(dashNow(), kind, options);
  if (typeof t === 'string') { toast(t, true); return; }
  dashEdit.sel = t.id;
  dashSave(); dashRedraw();
}
function dashRemove() {
  const p = dashNow();
  p.tiles = p.tiles.filter((t) => t.id !== dashEdit.sel);
  dashEdit.sel = null;
  dashSave(); dashRedraw();
}
const dashNudge = (t, dx, dy, dw, dh) => dashShift(dashNow(), t, dx, dy, dw, dh);


// One tile on the plan: drag it to move it, drag its corner to resize it.
function dashPlanTile(t, plan) {
  const place = () => `grid-column:${t.x + 1} / span ${t.w};grid-row:${t.y + 1} / span ${t.h}`;
  const grip = el('span', { class: 'grip', 'aria-hidden': 'true' });
  const box = el('button', { type: 'button', class: 'dash-plan-tile', 'data-k': 'dash-tile-' + t.id, 'aria-pressed': String(t.id === dashEdit.sel), style: place(),
    'aria-label': `${dashTileName(t)}, column ${t.x + 1}, row ${t.y + 1}, ${t.w} wide, ${t.h} high` }, el('span', {}, dashTileName(t)), grip);
  dashDrag(dashNow(), t, box, grip, plan, () => { box.style.cssText = place(); }, (changed) => {
    const was = dashEdit.sel;
    dashEdit.sel = t.id;
    if (changed) dashSave();
    if (changed || was !== t.id) dashRedraw();
  });
  // Arrows move it, with Shift they resize it, Delete removes it.
  box.onkeydown = (e) => {
    const step = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (e.key === 'Delete') { e.preventDefault(); dashEdit.sel = t.id; dashRemove(); return; }
    if (!step) return;
    e.preventDefault();
    dashEdit.sel = t.id;
    if (e.shiftKey ? dashNudge(t, 0, 0, ...step) : dashNudge(t, ...step, 0, 0)) dashSave();
    dashRedraw();
  };
  return box;
}

function dashOptions(t) {
  const k = DASH_KINDS[t.kind];
  const set = (key, v) => { t.options = { ...t.options, [key]: v }; dashSave(); dashRedraw(); };
  const fields = k.options.map(([key, label, type]) => {
    let input;
    if (type === 'bool') {
      input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': `dash-opt-${key}` });
      input.checked = !!dashOption(t, key);
      input.onchange = () => set(key, input.checked);
      input = el('label', {}, input);
    } else {
      const list = type === 'hosts' ? [['', 'The first one watched'], ...dashEdit.hosts.map((h) => [h, h])] : type === 'towns' ? [['', 'The first on the dock'], ...dashEdit.towns] : type === 'notes' ? [['', 'The first note'], ...dashEdit.notes.map((n, i) => [n.id, n.name || `Note ${i + 1}`])] : type;
      input = el('select', { 'data-ace': true, 'aria-label': label, 'data-k': `dash-opt-${key}` }, list.map(([v, text]) => el('option', { value: v }, text)));
      input.value = String(dashOption(t, key));
      input.onchange = () => set(key, input.value);
    }
    return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label)), input);
  });
  const remove = key('Remove this tile', dashRemove, 'close');
  remove.dataset.k = 'dash-remove';
  return [el('h2', { class: 'group' }, dashTileName(t)), el('div', { class: 'card' }, fields,
    el('div', { class: 'field' }, el('div', {}, el('div', { class: 'help' }, `${t.w} by ${t.h} cells. Drag it on the plan to move it, and its corner to resize it. With the keyboard: the arrow keys move it, with Shift they resize it, and Delete removes it.`)), el('div', { class: 'actions end' }, cassette(remove))))];
}

// ----- keys of your own -----
// Each opens something or presses a shortcut. Only this page can say what a key does.
async function deckSave() {
  try { dashEdit.keys = await invoke('deck_set', { keys: dashEdit.keys }); } catch (e) { toast(e, true); return false; }
  return true;
}
function deckRows() {
  // Keys made on the dashboard for a tile of their own are set up there, and are not in this list.
  const keys = dashEdit.keys.filter((k) => !k.single);
  const rows = keys.map((k, i) => {
    const name = el('input', { type: 'text', 'data-ace': true, value: k.name, maxlength: 24, placeholder: 'Name', 'aria-label': `Name of key ${i + 1}`, 'data-k': `deck-name-${k.id}`, spellcheck: 'false' });
    const does = el('select', { 'data-ace': true, 'aria-label': `What key ${i + 1} does`, 'data-k': `deck-does-${k.id}` }, el('option', { value: 'open' }, 'Opens'), el('option', { value: 'keys' }, 'Presses'));
    does.value = k.does;
    const what = el('input', { type: 'text', 'data-ace': true, value: k.what, maxlength: 400, placeholder: k.does === 'keys' ? 'Ctrl+Shift+Esc' : 'A program, file, folder or link', 'aria-label': k.does === 'keys' ? `Shortcut of key ${i + 1}` : `What key ${i + 1} opens`, 'data-k': `deck-what-${k.id}`, spellcheck: 'false' });
    // The list is heard anew when a key is saved, here or on the dashboard, so a row looks its
    // key up in the list as it is now.
    const now = () => dashEdit.keys.find((x) => x.id === k.id);
    name.onchange = () => { const c = now(); if (!c) return; c.name = name.value; deckSave(); };
    what.onchange = async () => { const c = now(); if (!c) return; const was = c.what; c.what = what.value; if (!(await deckSave())) c.what = was; };
    does.onchange = async () => { const c = now(); if (!c) return; const was = [c.does, c.what]; c.does = does.value; c.what = ''; if (!(await deckSave())) [c.does, c.what] = was; dashRedraw(); };
    const tryIt = key('Try', () => invoke('deck_press', { id: k.id }).then((armed) => { if (armed) toast(armed.doing === 'start' ? 'Press again within four seconds to go live.' : 'Press again within four seconds to end the stream.'); }).catch((e) => toast(e, true)), 'btn-ghost');
    tryIt.dataset.k = `deck-try-${k.id}`; tryIt.disabled = !k.what;
    const gone = key('Remove', async () => { const was = dashEdit.keys; dashEdit.keys = dashEdit.keys.filter((x) => x.id !== k.id); if (!(await deckSave())) dashEdit.keys = was; dashRedraw(); }, 'close');
    gone.dataset.k = `deck-remove-${k.id}`;
    return el('div', { class: 'deck-row' }, name, does, what, cassette(tryIt, gone));
  });
  const add = key('Add a key', async () => {
    // A name no key has had, so nothing that named a removed key ever finds this one.
    const id = 'k' + Array.from(crypto.getRandomValues(new Uint8Array(6)), (b) => b.toString(16).padStart(2, '0')).join('');
    const was = dashEdit.keys;
    dashEdit.keys = [...dashEdit.keys, { id, name: '', does: 'open', what: '' }];
    if (!(await deckSave())) dashEdit.keys = was;
    dashRedraw();
  }, 'btn-ghost');
  add.dataset.k = 'deck-add'; add.disabled = keys.length >= 48;
  return [el('h2', { class: 'group' }, 'Shortcut keys'),
    el('div', { class: 'card' },
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Keys of your own'), el('div', { class: 'help' }, 'A Shortcut keys tile shows these. A key with a tile of its own is added and set up on the dashboard itself: hold a finger on an empty place there, or right-click it, and choose Key. A key here opens a program, a file, a folder or a link, or presses a shortcut for the window that has the keyboard: Ctrl, Shift, Alt and Win, then one key, as in Ctrl+Shift+Esc, Win+E, Alt+F4, F13 or PlayPause.')), rows.length ? el('div', { class: 'deck-rows' }, rows) : null),
      el('div', { class: 'actions' }, cassette(add)))];
}

// ----- notes -----
// Written here, where there is a keyboard. The dashboard shows them and ticks their lines off.
async function notesSave() {
  try { dashEdit.notes = await invoke('notes_set', { notes: dashEdit.notes }); } catch (e) { toast(e, true); return false; }
  return true;
}
function noteRows() {
  const notes = dashEdit.notes;
  const rows = notes.map((n, i) => {
    const name = el('input', { type: 'text', 'data-ace': true, value: n.name, maxlength: 24, placeholder: 'Name', 'aria-label': `Name of note ${i + 1}`, 'data-k': `note-name-${n.id}`, spellcheck: 'false' });
    const text = el('textarea', { 'data-ace': true, rows: '5', maxlength: 2000, placeholder: 'One thing to a line', 'aria-label': `Lines of ${n.name || 'note ' + (i + 1)}`, 'data-k': `note-text-${n.id}` });
    text.value = n.text;
    // The list may have come anew from the dashboard since this row was drawn.
    const mine = () => dashEdit.notes.find((x) => x.id === n.id) || n;
    name.onchange = async () => { const m = mine(), was = m.name; m.name = name.value; if (!(await notesSave())) m.name = was; dashRedraw(); };
    text.onchange = async () => { const m = mine(), was = m.text; m.text = text.value; if (!(await notesSave())) m.text = was; };
    const gone = key('Remove', async () => {
      if (n.text.trim() && !(await confirmBox(`Remove ${n.name || 'this note'}?`, 'What is written in it goes with it.', 'Remove', true))) return;
      const was = dashEdit.notes; dashEdit.notes = was.filter((x) => x.id !== n.id);
      if (!(await notesSave())) dashEdit.notes = was;
      dashRedraw();
    }, 'close');
    gone.dataset.k = `note-remove-${n.id}`;
    return el('div', { class: 'note-row' }, name, cassette(gone), text);
  });
  const add = key('Add a note', async () => {
    let k = 1;
    while (notes.some((n) => n.id === 'n' + k)) k++;
    const was = dashEdit.notes;
    dashEdit.notes = [...was, { id: 'n' + k, name: '', text: '' }];
    if (!(await notesSave())) dashEdit.notes = was;
    dashRedraw();
  }, 'btn-ghost');
  add.dataset.k = 'note-add'; add.disabled = notes.length >= 12;
  return [el('h2', { class: 'group' }, 'Notes'),
    el('div', { class: 'card' },
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Notes of your own'), el('div', { class: 'help' }, 'A Note tile shows one of these, a line for each thing. The dashboard has no keyboard, so a note is written here; on the dashboard a tap ticks a line off, and another tap brings it back. A ticked line starts with [x] here.')), rows.length ? el('div', { class: 'note-rows' }, rows) : null),
      el('div', { class: 'actions' }, cassette(add)))];
}

// ----- Claude and ChatGPT -----
// A prompt written here becomes a key on that assistant's tile. Pressed, it opens a new chat
// with those words, handed over in a link.
async function assistSave() {
  const a = dashEdit.assist, ways = (id) => { const x = a.apps.find((y) => y.id === id); return { open: x?.opens || '', ask: x?.asks || '' }; };
  try { dashEdit.assist = await invoke('assist_set', { assist: { claude: ways('claude'), gpt: ways('gpt'), prompts: a.prompts } }); } catch (e) { toast(e, true); return false; }
  return true;
}
function assistRows() {
  const a = dashEdit.assist, prompts = a.prompts;
  if (!a.apps.length) return [];
  const again = async () => { try { dashEdit.assist = await invoke('assist_state'); } catch { /* keep what is shown */ } dashRedraw(); };
  const rows = prompts.map((p, i) => {
    const name = el('input', { type: 'text', 'data-ace': true, value: p.name, maxlength: 24, placeholder: 'Name on the key', 'aria-label': `Name of prompt ${i + 1}`, 'data-k': `assist-name-${p.id}`, spellcheck: 'false' });
    const to = el('select', { 'data-ace': true, 'aria-label': `Who prompt ${i + 1} is for`, 'data-k': `assist-to-${p.id}` }, a.apps.map((x) => el('option', { value: x.id }, x.name)));
    to.value = p.to;
    const text = el('textarea', { 'data-ace': true, rows: '3', maxlength: 600, placeholder: 'What to ask', 'aria-label': `Words of ${p.name || 'prompt ' + (i + 1)}`, 'data-k': `assist-text-${p.id}` });
    text.value = p.text;
    const set = (prop, input) => async () => { const was = p[prop]; p[prop] = input.value; if (!(await assistSave())) { p[prop] = was; await again(); } else dashRedraw(); };
    name.onchange = set('name', name); to.onchange = set('to', to); text.onchange = set('text', text);
    const tryIt = key('Try', () => invoke('assist_ask', { id: p.id }).catch((e) => toast(e, true)), 'btn-ghost');
    tryIt.dataset.k = `assist-try-${p.id}`; tryIt.disabled = !p.text.trim();
    const gone = key('Remove', async () => { a.prompts = prompts.filter((x) => x !== p); if (!(await assistSave())) await again(); else dashRedraw(); }, 'close');
    gone.dataset.k = `assist-remove-${p.id}`;
    return el('div', { class: 'assist-row' }, name, to, cassette(tryIt, gone), text);
  });
  const add = key('Add a prompt', async () => {
    let k = 1;
    while (prompts.some((p) => p.id === 'p' + k)) k++;
    a.prompts = [...prompts, { id: 'p' + k, name: '', to: 'claude', text: '' }];
    if (!(await assistSave())) await again(); else dashRedraw();
  }, 'btn-ghost');
  add.dataset.k = 'assist-add'; add.disabled = prompts.length >= 24;
  const ways = a.apps.flatMap((x) => {
    const field = (prop, label, help, usual) => {
      const input = el('input', { type: 'text', 'data-ace': true, value: x[prop], maxlength: 400, placeholder: usual, 'aria-label': `${label} for ${x.name}`, 'data-k': `assist-${prop}-${x.id}`, spellcheck: 'false' });
      input.onchange = async () => { const was = x[prop]; x[prop] = input.value.trim(); if (!(await assistSave())) { x[prop] = was; await again(); } };
      return el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, `${x.name}: ${label.toLowerCase()}`), el('div', { class: 'help' }, help)), input);
    };
    return [field('opens', 'Opens with', `What the tile's key opens while ${x.name} is not open: a link, a program or a shortcut. Empty for the usual, ${x.usual_opens}`, x.usual_opens),
      field('asks', 'Prompt link', 'The link a prompt goes in, with {prompt} where its words belong. Empty for the usual, which opens a new chat in the browser.', x.usual_asks)];
  });
  return [el('h2', { class: 'group' }, 'Claude and ChatGPT'),
    el('div', { class: 'card' },
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Prompts of your own'), el('div', { class: 'help' }, 'A Claude or ChatGPT tile shows whether the app is open, a key that opens it or brings it to the front, and a key for each prompt here. A prompt opens a new chat with its words, handed over in a link, so the words are in the address that your browser or the app is given. Ace Rig sends nothing itself and holds no account.')), rows.length ? el('div', { class: 'note-rows' }, rows) : null),
      el('div', { class: 'actions' }, cassette(add)),
      ways)];
}

function dashDraw() {
  const e = dashEdit, st = e.st;
  e.at = Math.max(0, Math.min(e.at, st.pages.length - 1));
  const p = dashNow(), picked = dashPicked();
  // ----- on, and where -----
  const pick = el('select', { 'data-ace': true, 'aria-label': 'Screen', 'data-k': 'dash-screen', disabled: !st.screens.length },
    st.screens.map((s) => el('option', { value: s.id }, `${s.name}, ${s.rect[2] - s.rect[0]} x ${s.rect[3] - s.rect[1]}${s.main ? ' (main)' : ''}`)));
  // Until one is chosen: a screen that is not the main one, if there is one.
  const there = st.screens.find((s) => s.id === st.screen) || st.screens.find((s) => !s.main) || st.screens[0];
  pick.value = there?.id ?? '';
  const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Show the dashboard', 'data-k': 'dash-on', disabled: !st.screens.length });
  on.checked = st.on;
  const send = async () => {
    on.disabled = pick.disabled = true;
    let next = null;
    try { next = await invoke('dash_set', { on: on.checked, screen: pick.value }); } catch (err) { toast(err, true); try { next = await invoke('dash_state'); } catch { /* keep what is shown */ } }
    // The pages here are newer than a reply's: one may be on its way.
    if (next) e.st = { ...next, pages: e.st.pages };
    dashRedraw();
  };
  on.onchange = send;
  pick.onchange = () => { if (on.checked) send(); else { e.st.screen = pick.value; dashRedraw(); } };

  // ----- pages -----
  const tabs = cassette(st.pages.map((pg, i) => { const b = key(pg.name, () => { e.at = i; e.sel = null; dashRedraw(); }, 'btn-ghost'); b.dataset.k = 'dash-page-' + i; b.setAttribute('aria-pressed', String(i === e.at)); return b; }));
  tabs.setAttribute('aria-label', 'Pages');
  const add = key('Add a page', () => { st.pages.push({ name: 'Page ' + (st.pages.length + 1), columns: p.columns, rows: p.rows, tiles: [] }); e.at = st.pages.length - 1; e.sel = null; dashSave(); dashRedraw(); }, 'btn-ghost');
  add.dataset.k = 'dash-page-add'; add.disabled = st.pages.length >= 8;
  const name = el('input', { type: 'text', 'data-ace': true, value: p.name, maxlength: 24, 'aria-label': 'Name of this page', 'data-k': 'dash-name', spellcheck: 'false' });
  name.onchange = () => { p.name = name.value.trim() || 'Page ' + (e.at + 1); dashSave(); dashRedraw(); };
  // The grid can only shrink as far as its tiles reach.
  const least = (far, floor) => Math.max(floor, ...p.tiles.map(far));
  const count = (prop, label, from, to) => {
    const s = el('select', { 'data-ace': true, 'aria-label': label, 'data-k': 'dash-' + prop }, Array.from({ length: to - from + 1 }, (_, i) => el('option', { value: from + i }, String(from + i))));
    s.value = String(p[prop]);
    s.onchange = () => { p[prop] = Number(s.value); dashSave(); dashRedraw(); };
    return s;
  };
  const gone = key('Remove this page', async () => {
    if (p.tiles.length && !(await confirmBox(`Remove ${p.name}?`, `Its ${p.tiles.length} tiles go with it.`, 'Remove', true))) return;
    st.pages.splice(e.at, 1); e.sel = null; dashSave(); dashRedraw();
  }, 'close');
  gone.dataset.k = 'dash-page-remove'; gone.disabled = st.pages.length < 2;
  const first = key('Put the first layout back', async () => {
    if (!(await confirmBox('Put the first layout back?', 'Every page and tile you arranged is replaced by the one page a new dashboard has.', 'Put it back', true))) return;
    try { e.st = await invoke('dash_layout', { pages: [] }); e.at = 0; e.sel = null; } catch (err) { toast(err, true); }
    dashRedraw();
  }, 'btn-ghost');
  first.dataset.k = 'dash-first';

  // ----- the plan -----
  const screen = there ? [there.rect[2] - there.rect[0], there.rect[3] - there.rect[1]] : [1920, 720];
  const plan = el('div', { class: 'dash-plan', role: 'group', 'aria-label': `Plan of ${p.name}: ${p.columns} columns, ${p.rows} rows`,
    style: `aspect-ratio:${screen[0]} / ${screen[1]};--cols:${p.columns};--rows:${p.rows};grid-template-columns:repeat(${p.columns},minmax(0,1fr));grid-template-rows:repeat(${p.rows},minmax(0,1fr))` });
  plan.append(...p.tiles.filter((t) => DASH_KINDS[t.kind]).map((t) => dashPlanTile(t, plan)));
  // Rows of keys: the charts, and the rest by fives, so that no row is wider than the card.
  const others = DASH_ADDS.filter(([k]) => k !== 'chart');
  const adders = [[DASH_ADDS.filter(([k]) => k === 'chart'), 'Add a chart'], ...Array.from({ length: Math.ceil(others.length / 5) }, (_, i) => [others.slice(5 * i, 5 * i + 5), 'Add a tile'])].map(([list, label]) => {
    const c = cassette(list.map(([kind, text, options]) => { const b = key(text, () => dashAdd(kind, options), 'btn-ghost'); b.dataset.k = `dash-add-${kind}-${options.metric || ''}`; return b; }));
    c.setAttribute('aria-label', label);
    return c;
  });

  page.replaceChildren(...[
    el('header', {}, el('div', {}, el('h1', {}, 'Dashboard'), el('p', {}, 'Pages of tiles that you arrange, over a spare screen.'))),
    st.note ? el('div', { class: 'banner', role: 'status' }, el('span', {}, st.note)) : null,
    el('div', { class: 'actions dash-jumps' }, el('span', { class: 'muted' }, 'On this page:'), cassette([['Colours and look', 'dash-look'], ['Background', 'dash-behind'], ['Themes', 'dash-themes']].map(([text, id]) => { const b = key(text, () => document.getElementById(id)?.scrollIntoView({ behavior: 'smooth', block: 'start' }), 'btn-ghost'); b.dataset.k = 'jump-' + id; return b; }))),
    el('div', { class: 'card' },
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Show the dashboard'), el('div', { class: 'help' }, 'It lies under your windows, like a desktop, and leaves the taskbar its room. A click or a touch on it does not take the keyboard from a game.')), el('label', {}, on)),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Screen'), el('div', { class: 'help' }, 'It stays on this screen. If the screen is unplugged the dashboard closes, and it comes back with the screen.')), pick)),
    el('h2', { class: 'group' }, 'Pages'),
    el('div', { class: 'card' },
      el('div', { class: 'actions' }, tabs, cassette(add)),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Name'), el('div', { class: 'help' }, 'With more than one page the dashboard shows a mark for each along its bottom edge. Swipe along the screen to turn the page, or touch its left or right edge for an arrow.')), name),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Grid'), el('div', { class: 'help' }, 'Columns and rows over the whole screen. More of them place tiles more finely.')),
        el('div', { class: 'dash-grid-size' }, count('columns', 'Columns', least((t) => t.x + t.w, 4), 24), el('span', { 'aria-hidden': 'true' }, 'by'), count('rows', 'Rows', least((t) => t.y + t.h, 2), 12))),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'help' }, 'Removing a page removes its tiles.')), el('div', { class: 'actions end' }, cassette(first, gone)))),
    el('h2', { class: 'group' }, 'Tiles on ' + p.name),
    el('div', { class: 'card' },
      plan,
      el('p', { class: 'muted dash-plan-help' }, p.tiles.length ? 'Press a tile to choose it. Drag it to move it, and its lower right corner to resize it. On the dashboard itself, right-click, or hold a finger still for a moment, for a menu: on a tile for what it shows and its size, elsewhere for adding tiles and arranging.' : 'This page is empty. Add a tile below.'),
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Add a tile'), el('div', { class: 'help' }, 'It goes where there is room, and can be moved from there.')), el('div', { class: 'actions dash-adders' }, adders))),
    ...lookRows(),
    ...(picked ? dashOptions(picked) : []),
    ...deckRows(),
    ...noteRows(),
    ...assistRows(),
    el('p', { class: 'muted' }, 'On a touchscreen, Windows sends touches to the main screen until it knows which screen is the touchscreen: in Control Panel, open Tablet PC Settings and press Setup. The dashboard works by mouse all the same.')].filter(Boolean));
}

// How the dashboard looks: its style and colours of the user's own.
let dashLook = null, dashThemes = [];
async function lookSave(change) {
  try { dashLook = await invoke('dash_look_set', { look: { ...dashLook, ...change } }); } catch (e) { toast(e, true); }
  dashRedraw();
}
function lookRows() {
  if (!dashLook) return [];
  const style = el('div', { class: 'chooser' }, cassette([['dither', 'Dithered'], ['plain', 'Plain']].map(([v, text]) => { const b = key(text, () => lookSave({ style: v })); b.setAttribute('aria-pressed', String(dashLook.style === v)); return b; })));
  const colour = (name, label, help) => {
    const input = el('input', { type: 'color', 'aria-label': label });
    input.value = dashLook[name] || '#808080';
    input.addEventListener('change', () => lookSave({ [name]: input.value }));
    return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help + (dashLook[name] ? '' : ' Now the theme\u2019s own.'))),
      el('div', { class: 'actions end' }, input, dashLook[name] ? cassette(key('Theme\u2019s own', () => lookSave({ [name]: '' }), 'btn-ghost')) : null));
  };
  const back = el('div', { class: 'chooser' }, cassette([['', 'Colour'], ['picture', 'Picture'], ['wallpaper', 'Wallpaper'], ['clear', 'See-through']].map(([v, text]) => {
    const b = key(text, () => { if (v === 'picture' && !file.value.trim()) { toast('Type the full path of a picture first.', true); return; } lookSave(v === 'picture' ? { back: v, picture: file.value.trim() } : { back: v }); });
    b.setAttribute('aria-pressed', String((dashLook.back || '') === v));
    return b;
  })));
  const file = el('input', { type: 'text', 'data-ace': true, value: dashLook.picture || '', placeholder: 'D:\\Pictures\\sky.jpg', 'aria-label': 'Picture file', spellcheck: 'false', 'data-k': 'look-picture' });
  const usePicture = () => { if (file.value.trim()) lookSave({ back: 'picture', picture: file.value.trim() }).then(() => { if (dashLook.back !== 'picture') toast('That is not a picture Ace Rig can show (.png, .jpg, .webp, .bmp or .gif).', true); }); };
  file.onkeydown = (e) => { if (e.key === 'Enter') usePicture(); };
  const glass = el('input', { type: 'range', 'data-ace': true, min: '0', max: '100', step: '5', value: String(dashLook.glass || 0), 'aria-label': 'How see-through the tiles are', 'data-k': 'look-glass' });
  glass.addEventListener('change', () => lookSave({ glass: Number(glass.value) }));
  const edges = el('div', { class: 'chooser' }, cassette(DASH_EDGES.map(([v, text]) => { const b = key(text, () => lookSave({ edge: v })); b.dataset.k = 'look-edge-' + (v || 'line'); b.setAttribute('aria-pressed', String((dashLook.edge || '') === v)); return b; })));
  const flats = el('div', { class: 'chooser' }, cassette(DASH_FLATS.map(([v, text]) => { const b = key(text, () => lookSave({ flat: dashFlatToggle(dashLook, v) })); b.dataset.k = 'look-dither-' + v; b.setAttribute('aria-pressed', String(!(dashLook.flat || []).includes(v))); return b; })));
  const veil = el('input', { type: 'range', 'data-ace': true, min: '0', max: '90', step: '5', value: String(dashLook.veil || 0), 'aria-label': 'How much shade lies over the background', 'data-k': 'look-veil' });
  veil.addEventListener('change', () => lookSave({ veil: Number(veil.value) }));
  const saved = dashThemes.map((t) => { const b = key(t.name, () => lookSave(t.look)); b.setAttribute('aria-pressed', String(JSON.stringify(t.look) === JSON.stringify(dashLook))); return b; });
  const now = dashThemes.find((t) => JSON.stringify(t.look) === JSON.stringify(dashLook));
  const themeSet = (name, remove) => invoke('dash_theme_set', { name, remove }).then((t) => { dashThemes = t; dashRedraw(); }).catch((e) => toast(e?.message ?? e, true));
  const keep = key('Save as a theme', async () => { const f = await formBox('Save a theme', 'It keeps every colour and the background as they are now, to pick again here or from the dashboard\u2019s own menu. Saving under a name there is replaces that theme.', [{ id: 'name', label: 'Name', value: now?.name ?? '' }], 'Save'); if (f?.name?.trim()) themeSet(f.name.trim(), false); });
  const drop = now ? key('Remove ' + now.name, () => themeSet(now.name, true), 'btn-ghost') : null;
  return [el('h2', { class: 'group', id: 'dash-look' }, 'Look'),
    el('div', { class: 'card' },
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Style'), el('div', { class: 'help' }, 'Dithered has cut corners and dithered shading, like Ace Kit. Plain is the look the dashboard had before.')), style),
      el('p', { class: 'muted' }, 'These are on the dashboard itself too: right-click it, or hold a finger still on it, and press Colours.'),
      colour('accent', 'Colour', 'What is lit and drawn in colour: chosen keys, charts and the dithering.'),
      colour('ground', 'Panels', 'The ground of each tile.'),
      colour('line', 'Edges', 'The line around each tile.'),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Round each tile'), el('div', { class: 'help' }, 'The line, or no line and no tick on it. A tile can have its own choice, from its menu on the dashboard.')), edges),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Dithered'), el('div', { class: 'help' }, 'What the dithered look dithers, each by itself: the band behind each heading, the fill of the charts, and the empty part of the bars. One that is not lit is flat, and a band that is flat is gone. A tile can have its own choice for its band.')), flats),
      colour('label', 'Headings', 'The name at the top of each tile, and the tick on its edge. Orange on the dithered look until you choose.'),
      colour('data', 'Live numbers', 'The numbers that change: a chart\u2019s reading and a slider\u2019s. Cyan on the dithered look until you choose.'),
      colour('ink', 'Text', 'The words and numbers that are not live.'),
      colour('tint', 'Shading', 'The dithered shading at the top of each tile. It follows Colour until you choose.'),
      colour('key', 'Keys', 'The faces of the keys.')),
    el('h2', { class: 'group', id: 'dash-behind' }, 'Behind the tiles'),
    el('div', { class: 'card' },
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Background'), el('div', { class: 'help' }, 'A colour, a picture from this PC, or the scene the live wallpaper shows now, drawn again behind the tiles. A wallpaper that is a video is not played a second time: the colour stands in for it. See-through draws nothing: the dashboard shows what is behind it on its screen, which is the live wallpaper itself, in step with the other screens.')), back),
      colour('page', 'Page colour', 'The page behind the tiles, and around a picture that does not fill it.'),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Picture'), el('div', { class: 'help' }, 'The full path of a .png, .jpg, .webp, .bmp or .gif file, 12 MB at most. Press Enter to use it. It is read from the disk and goes nowhere.')), file),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'See-through tiles'), el('div', { class: 'help' }, 'How much of the background shows through each tile. None at the left, all of it at the right: the words, charts, keys and edges stay as they are. A tile can have an amount of its own, from its menu on the dashboard.')), glass),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Shade'), el('div', { class: 'help' }, 'How much of the page colour lies over a background that is not the colour, so that the tiles are easier to read. None at the left.')), veil)),
    el('h2', { class: 'group', id: 'dash-themes' }, 'Themes'),
    el('div', { class: 'card' },
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Saved themes'), el('div', { class: 'help' }, saved.length ? 'Press one to use it. They are in the dashboard\u2019s own menu too.' : 'None yet. Set the colours and the background as you like them, then save them under a name.')),
        el('div', { class: 'actions' }, saved.length ? cassette(saved) : null, cassette(keep, drop))))];
}

// The layout was changed on the dashboard itself.
let dashHears = false;
function dashListen() {
  if (dashHears) return;
  dashHears = true;
  listen('dash', (e) => {
    if (tab !== 'dash' || !dashEdit.st || JSON.stringify(e.payload) === JSON.stringify(dashEdit.st.pages)) return;
    dashEdit.st.pages = e.payload;
    dashRedraw();
  });
  // The look, which the dashboard's own menu sets too.
  const looked = (l) => { dashLook = l; if (tab === 'dash' && dashEdit.st) dashRedraw(); };
  invoke('dash_look').then(looked).catch(() => {});
  listen('dash-look', (e) => looked(e.payload));
  invoke('dash_themes').then((t) => { dashThemes = t; }).catch(() => {});
  listen('dash-themes', (e) => { dashThemes = e.payload; if (tab === 'dash' && dashEdit.st) dashRedraw(); });
  // A key was set up on the dashboard. What is being typed here is left alone.
  listen('deck', (e) => {
    dashEdit.keys = e.payload;
    if (tab === 'dash' && dashEdit.st && !document.activeElement?.matches?.('.deck-row input, .deck-row select')) dashRedraw();
  });
  // A line was ticked on the dashboard. What is being typed here is left alone.
  listen('notes', (e) => {
    dashEdit.notes = e.payload;
    if (tab === 'dash' && dashEdit.st && !document.activeElement?.matches?.('.note-row textarea, .note-row input')) dashRedraw();
  });
}

async function dashPage() {
  dashListen();
  clearTimeout(dashEdit.timer);
  try { dashEdit.st = await invoke('dash_state'); } catch (e) { toast(e, true); return; }
  dashEdit.sel = null;
  try { dashEdit.hosts = (await invoke('remote_state')).hosts; } catch { dashEdit.hosts = []; }
  try { dashEdit.keys = await invoke('deck_state'); } catch { dashEdit.keys = []; }
  try { dashEdit.towns = await invoke('dash_towns'); } catch { dashEdit.towns = []; }
  try { dashEdit.notes = await invoke('notes_state'); } catch { dashEdit.notes = []; }
  try { dashEdit.assist = await invoke('assist_state'); } catch { dashEdit.assist = { apps: [], prompts: [] }; }
  redrawKeeping(page, dashDraw);
}
