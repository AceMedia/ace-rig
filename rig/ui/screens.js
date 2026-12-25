// Brightness and contrast of the screens (src-tauri/src/monitors.rs): a slim row in the tray panel
// and the Screens part of the Quick switches page. `screens` is null until the core has answered.
let screens = null;
const screensDraw = { on: () => {} };   // what to redraw, set by the window
const canSet = (what) => (screens?.screens || []).filter((s) => s[what] && !s.resting);

async function loadScreens(again = false) {
  try { const b = await invoke('monitors_state', { again }); if (b) { screens = b; screensDraw.on(); } }
  catch (e) { if (again) toast(e, true); }
}
listen('monitors', (e) => {
  // What is being dragged is newer than what the screen last said.
  if ($('.screen-line input:active')) { addEventListener('pointerup', () => setTimeout(() => loadScreens(), 700), { once: true }); return; }
  screens = e.payload; screensDraw.on();
});

/** One slider. `id` null sets all screens together. The core keeps the pace and the last value. */
function screenLine(id, what, label, value, off) {
  const input = el('input', { type: 'range', 'data-ace': true, min: 0, max: 100, step: 1, 'aria-label': label.aria, 'data-k': `screen-${what}-${id ?? 'all'}`, disabled: !!off });
  input.value = value ?? 0;
  const out = el('b');
  const show = () => { out.textContent = value == null ? '' : input.value + '%'; input.setAttribute('aria-valuetext', input.value + ' percent'); };
  let sent = String(value), last = 0, timer = 0;
  const send = async () => {
    clearTimeout(timer);
    if (input.value === sent) return;
    sent = input.value; last = Date.now();
    try { await invoke('monitors_set', { id, what, percent: Number(sent) }); } catch (e) { toast(e, true); loadScreens(); }
  };
  input.oninput = () => { show(); clearTimeout(timer); const wait = last + 120 - Date.now(); if (wait <= 0) send(); else timer = setTimeout(send, wait); };
  input.onchange = send;
  show();
  return el('label', { class: 'screen-line slim-row' }, el('span', { title: label.text }, label.text), input, out);
}
const lineFor = (s, what, text) => screenLine(s.id, what, { text, aria: `${what === 'brightness' ? 'Brightness' : 'Contrast'} of ${s.name}` }, s[what]?.percent, s.resting);

// ---------- the row in the tray panel ----------
let screensOpen = false;
function screensPart() {
  if (!screens) return null;
  // A question or a mode's settings, which are on the Quick tab, need the room more.
  const busy = !!asking || (!!editing && menuTab === 'quick');
  const all = screens.screens, bright = canSet('brightness'), contrast = canSet('contrast');
  if (!bright.length && !contrast.length) {
    if (screens.reading) return el('section', { class: 'quick-part' }, screenLine(null, 'brightness', { text: 'Brightness', aria: 'Brightness' }, null, true));
    // The page in the main window has the whole reason.
    const why = all.length === 1 ? (/DDC/.test(all[0].note) ? `${all[0].name} cannot be dimmed from here. DDC/CI may be off in its own menu.` : `${all[0].name}: ${all[0].note}`) : all.length ? 'None of the screens lets Windows set its brightness.' : 'Windows reports no screen.';
    return el('section', { class: 'quick-part' }, el('div', { class: 'mode-says' }, small(why), el('button', { type: 'button', class: 'settings-link', 'data-k': 'screens-again', onclick: () => loadScreens(true) }, 'Look again')));
  }
  // More than one: the row is for all of them, and each has its own below.
  const many = all.length > 1, folded = many || contrast.length > 0;
  const mean = Math.round(bright.reduce((n, s) => n + s.brightness.percent, 0) / (bright.length || 1));
  const row = bright.length ? screenLine(many ? null : bright[0].id, 'brightness', { text: 'Brightness', aria: many ? 'Brightness of all screens' : `Brightness of ${bright[0].name}` }, mean) : el('div', { class: 'slim-row' }, el('span', {}, 'Contrast'));
  const more = folded ? el('button', { type: 'button', class: 'fold', 'data-k': 'screens-more', 'aria-expanded': String(screensOpen && !busy), disabled: busy, 'aria-label': many ? 'Each screen, and contrast' : 'Contrast', onclick: () => { screensOpen = !screensOpen; build(); } }) : null;
  return el('section', { class: 'quick-part screens' }, el('div', { class: 'fold-row' }, row, more),
    !screensOpen || busy ? null : many ? all.map((s) => el('div', { class: 'screen-one' }, el('span', { class: 'screen-name' }, s.name),
      s.note ? small(s.note) : null, s.brightness && !s.resting ? lineFor(s, 'brightness', 'Brightness') : null, s.contrast && !s.resting ? lineFor(s, 'contrast', 'Contrast') : null))
      : contrast.map((s) => lineFor(s, 'contrast', 'Contrast')));
}
const screensSig = () => JSON.stringify([screens, screensOpen]);

// ---------- the main window ----------
function screensSection() {
  const root = el('div', { id: 'screens-body' });
  screensDraw.on = drawScreens;
  screens = null;
  setTimeout(drawScreens); loadScreens();
  return root;
}
function drawScreens() {
  const root = $('#screens-body');
  if (!root) return;
  if ($('input:active', root)) { addEventListener('pointerup', () => setTimeout(drawScreens, 50), { once: true }); return; }
  const all = screens?.screens || [], both = canSet('brightness').length > 1;
  const again = key('Look again', () => { again.disabled = true; loadScreens(true); }, 'btn-ghost');
  again.dataset.k = 'screens-again'; again.disabled = !screens || screens.reading;
  const mean = (what) => { const l = canSet(what); return Math.round(l.reduce((n, s) => n + s[what].percent, 0) / (l.length || 1)); };
  const one = (s) => el('div', { class: 'field screen-field' },
    el('div', {}, el('div', { class: 'name' }, s.name), el('div', { class: 'help' }, s.note || (s.reading ? 'Asking the screen...' : s.laptop || s.contrast ? '' : 'It does not offer contrast.'))),
    el('div', { class: 'screen-lines' }, s.brightness ? lineFor(s, 'brightness', 'Brightness') : null, s.contrast ? lineFor(s, 'contrast', 'Contrast') : null));
  redrawKeeping(root, () => root.replaceChildren(el('h2', { class: 'group' }, 'Screens'), el('div', { class: 'card' },
    !screens ? el('p', { class: 'muted' }, 'Asking the screens...') : null,
    screens && !all.length && !screens.reading ? el('p', { class: 'muted' }, 'Windows reports no screen.') : null,
    both ? el('div', { class: 'field screen-field' }, el('div', {}, el('div', { class: 'name' }, 'All screens'), el('div', { class: 'help' }, 'Each goes to the same share of its own range.')),
      el('div', { class: 'screen-lines' }, screenLine(null, 'brightness', { text: 'Brightness', aria: 'Brightness of all screens' }, mean('brightness')), canSet('contrast').length > 1 ? screenLine(null, 'contrast', { text: 'Contrast', aria: 'Contrast of all screens' }, mean('contrast')) : null)) : null,
    all.map(one),
    el('div', { class: 'field screen-foot' }, el('div', { class: 'help' }, 'This changes the screen itself, as its own buttons do. Shortcuts are under Window tools, and a gaming mode can set the brightness too.'), el('div', { class: 'actions end' }, again)))));
}