// The Dashboard page of the main window: turns the dashboard on, chooses its screen, and
// arranges its pages of tiles (src-tauri/src/dash.rs). The dashboard itself is dash.html. A
// change is saved at once and the dashboard redraws as it is made.
const dashEdit = { st: null, at: 0, sel: null, timer: 0 };

function dashSave() {
  clearTimeout(dashEdit.timer);
  const pages = dashEdit.st.pages;
  dashEdit.timer = setTimeout(() => invoke('dash_layout', { pages }).catch((e) => toast(e, true)), 200);
}
const dashNow = () => dashEdit.st.pages[dashEdit.at];
const dashPicked = () => dashNow()?.tiles.find((t) => t.id === dashEdit.sel);
const dashRedraw = () => { if (tab === 'dash') redrawKeeping(page, dashDraw); };
const dashNewId = (p) => { for (let n = 1; ; n++) if (!p.tiles.some((t) => t.id === 't' + n)) return 't' + n; };

function dashAdd(kind, options = {}) {
  const p = dashNow(), k = DASH_KINDS[kind];
  // Its usual size, or the least it can do with, wherever there is room.
  const size = [[k.w, k.h], [k.min[0], k.h], k.min].map(([w, h]) => [Math.min(w, p.columns), Math.min(h, p.rows)]).find(([w, h]) => dashRoom(p, w, h));
  if (p.tiles.length >= 40) { toast('A page holds 40 tiles at most.', true); return; }
  if (!size) { toast('There is no room left on this page. Make a tile smaller, or add a page.', true); return; }
  const t = { id: dashNewId(p), kind, ...dashRoom(p, ...size), w: size[0], h: size[1], options };
  p.tiles.push(t);
  dashEdit.sel = t.id;
  dashSave(); dashRedraw();
}
function dashRemove() {
  const p = dashNow();
  p.tiles = p.tiles.filter((t) => t.id !== dashEdit.sel);
  dashEdit.sel = null;
  dashSave(); dashRedraw();
}
// Moves or resizes the chosen tile by so many cells, if it then still fits.
function dashNudge(t, dx, dy, dw, dh) {
  const min = DASH_KINDS[t.kind].min, next = { ...t, x: t.x + dx, y: t.y + dy, w: Math.max(min[0], t.w + dw), h: Math.max(min[1], t.h + dh) };
  if (!dashFits(dashNow(), next)) return false;
  Object.assign(t, next);
  return true;
}

// One tile on the plan: drag it to move it, drag its corner to resize it.
function dashPlanTile(t, plan) {
  const place = () => `grid-column:${t.x + 1} / span ${t.w};grid-row:${t.y + 1} / span ${t.h}`;
  const grip = el('span', { class: 'grip', 'aria-hidden': 'true' });
  const box = el('button', { type: 'button', class: 'dash-plan-tile', 'data-k': 'dash-tile-' + t.id, 'aria-pressed': String(t.id === dashEdit.sel), style: place(),
    'aria-label': `${dashTileName(t)}, column ${t.x + 1}, row ${t.y + 1}, ${t.w} wide, ${t.h} high` }, el('span', {}, dashTileName(t)), grip);
  box.onpointerdown = (e) => {
    const p = dashNow(), r = plan.getBoundingClientRect(), cell = [r.width / p.columns, r.height / p.rows], from = { ...t }, sizing = e.target === grip;
    let moved = false;
    box.setPointerCapture(e.pointerId);
    box.onpointermove = (m) => {
      const dx = Math.round((m.clientX - e.clientX) / cell[0]), dy = Math.round((m.clientY - e.clientY) / cell[1]);
      const want = sizing ? [0, 0, from.x + from.w + dx - t.x - t.w, from.y + from.h + dy - t.y - t.h] : [from.x + dx - t.x, from.y + dy - t.y, 0, 0];
      // Each way by itself, so a tile slides along another that is in its way.
      const went = [dashNudge(t, want[0], 0, want[2], 0), dashNudge(t, 0, want[1], 0, want[3])];
      if (went.some(Boolean) && (t.x !== from.x || t.y !== from.y || t.w !== from.w || t.h !== from.h || moved)) { moved = true; box.style.cssText = place(); }
    };
    box.onpointerup = () => {
      box.onpointermove = box.onpointerup = null;
      const was = dashEdit.sel;
      dashEdit.sel = t.id;
      if (moved) dashSave();
      if (moved || was !== t.id) dashRedraw();
    };
  };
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
      input = el('select', { 'data-ace': true, 'aria-label': label, 'data-k': `dash-opt-${key}` }, type.map(([v, text]) => el('option', { value: v }, text)));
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
  // Two rows of keys: the charts, and the rest.
  const adders = [[DASH_METRICS.map(([m, text]) => ['chart', text, { metric: m }]), 'Add a chart'], [Object.entries(DASH_KINDS).filter(([k]) => k !== 'chart').map(([k, v]) => [k, v.name, {}]), 'Add a tile']].map(([list, label]) => {
    const c = cassette(list.map(([kind, text, options]) => { const b = key(text, () => dashAdd(kind, options), 'btn-ghost'); b.dataset.k = `dash-add-${kind}-${options.metric || ''}`; return b; }));
    c.setAttribute('aria-label', label);
    return c;
  });

  page.replaceChildren(...[
    el('header', {}, el('div', {}, el('h1', {}, 'Dashboard'), el('p', {}, 'Pages of tiles that you arrange, over a spare screen.'))),
    st.note ? el('div', { class: 'banner', role: 'status' }, el('span', {}, st.note)) : null,
    el('div', { class: 'card' },
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Show the dashboard'), el('div', { class: 'help' }, 'It lies under your windows, like a desktop, and leaves the taskbar its room. A click or a touch on it does not take the keyboard from a game.')), el('label', {}, on)),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Screen'), el('div', { class: 'help' }, 'It stays on this screen. If the screen is unplugged the dashboard closes, and it comes back with the screen.')), pick)),
    el('h2', { class: 'group' }, 'Pages'),
    el('div', { class: 'card' },
      el('div', { class: 'actions' }, tabs, cassette(add)),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Name'), el('div', { class: 'help' }, 'With more than one page the dashboard shows a dot for each. Press a dot, or swipe along the screen, to turn the page.')), name),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Grid'), el('div', { class: 'help' }, 'Columns and rows over the whole screen. More of them place tiles more finely.')),
        el('div', { class: 'dash-grid-size' }, count('columns', 'Columns', least((t) => t.x + t.w, 4), 24), el('span', { 'aria-hidden': 'true' }, 'by'), count('rows', 'Rows', least((t) => t.y + t.h, 2), 12))),
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'help' }, 'Removing a page removes its tiles.')), el('div', { class: 'actions end' }, cassette(first, gone)))),
    el('h2', { class: 'group' }, 'Tiles on ' + p.name),
    el('div', { class: 'card' },
      plan,
      el('p', { class: 'muted dash-plan-help' }, p.tiles.length ? 'Press a tile to choose it. Drag it to move it, and its lower right corner to resize it.' : 'This page is empty. Add a tile below.'),
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Add a tile'), el('div', { class: 'help' }, 'It goes where there is room, and can be moved from there.')), el('div', { class: 'actions dash-adders' }, adders))),
    ...(picked ? dashOptions(picked) : []),
    el('p', { class: 'muted' }, 'On a touchscreen, Windows sends touches to the main screen until it knows which screen is the touchscreen: in Control Panel, open Tablet PC Settings and press Setup. The dashboard works by mouse all the same.')].filter(Boolean));
}

async function dashPage() {
  clearTimeout(dashEdit.timer);
  try { dashEdit.st = await invoke('dash_state'); } catch (e) { toast(e, true); return; }
  dashEdit.sel = null;
  redrawKeeping(page, dashDraw);
}
