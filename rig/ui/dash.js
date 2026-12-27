// The dashboard (src-tauri/src/dash.rs): pages of tiles over a spare screen. What is on them is
// arranged on the Dashboard page of the main window (dashedit.js); the kinds are in dashkinds.js.
// Its window never takes the keyboard, so everything here works by pointer or touch alone.
let snap = null;
let quick = null;     // what Windows last said, as in the tray menu
let wait = false;     // a change is on its way
let pages = [];
let at = 0;           // the page in view
let drawn = '';       // what the tiles with keys were last drawn from
const stage = $('#dash');

// ---------- what each kind draws ----------
// `make` builds a tile once; `fill` puts the latest into it. Tiles with keys are built anew
// whenever what they show has changed, by `drawKeys`.
function clockWords(t) {
  const now = new Date(), hours = dashOption(t, 'hours');
  const time = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', ...(dashOption(t, 'seconds') ? { second: '2-digit' } : {}), ...(hours ? { hour12: hours === '12' } : {}) });
  return [time, dashOption(t, 'date') ? now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' }) : ''];
}
// What the card itself tells, where it does: without a driver of ours, that is AMD's only.
const cardSays = (s) => [[s.gpu_temp_c, ' °C'], [s.gpu_fan_rpm, ' rpm'], [s.gpu_power_w, ' W']].filter(([v]) => v != null).map(([v, unit]) => Math.round(v) + unit).join(', ');

function chooser(id, label, opts, value, pick, off) {
  const group = cassette(opts.map(([v, t, title]) => {
    const b = key(t, () => pick(v));
    b.dataset.k = `${id}-${v}`; b.disabled = !!off;
    if (title) b.title = title;
    b.setAttribute('aria-pressed', String(v === value && !off));
    return b;
  }));
  group.setAttribute('aria-label', label);
  return [el('span', { class: 'pixel label' }, label), group];
}
function pickMode(v) {
  const m = quick.modes, next = m.modes.find((x) => x.id === v);
  if (v === m.active) return;
  // The tray menu says what a pause costs and asks. There is no room for that question here.
  if (next?.wsl === 'pause' && snap?.wsl_can_pause && snap?.wsl_running && !quick.paused?.on) { toast(`${next.name} pauses WSL. Turn it on from the tray menu, which asks first.`, true); return; }
  quickDo('quick_mode', { id: v });
}
const reading = () => [el('p', { class: 'why' }, 'Reading Windows settings...')];

const KINDS = {
  clock: {
    make: () => [el('div', { class: 'time' }), el('div', { class: 'date' })],
    fill(box, t) { const [time, date] = clockWords(t); box.classList.toggle('secs', !!dashOption(t, 'seconds')); $('.time', box).textContent = time; $('.date', box).textContent = date; },
  },
  chart: {
    make(t) {
      const m = METRICS[dashOption(t, 'metric')];
      return [el('div', { class: 'metric-head' }, el('span', { class: 'pixel label' }, m.title), el('span', { class: 'part', 'data-part': '' })),
        el('div', { class: 'big' }, el('span', { 'data-big': '' }, '--'), ' ', el('small', { 'data-unit': '' })),
        el('div', { class: 'sub', 'data-sub': '' }),
        chartBox({ 'aria-label': m.title + ' history' })];
    },
    fill(box, t) {
      const s = snap, id = dashOption(t, 'metric'), m = METRICS[id];
      if (!s) return;
      const gone = !!m.seen && !m.seen(s);
      box.classList.toggle('none', gone);
      $('[data-big]', box).textContent = gone ? 'None' : m.big(s);
      $('[data-unit]', box).textContent = gone ? '' : unitOf(m, s);
      $('[data-part]', box).textContent = gone ? '' : wslPart(m, s);
      // The tile is too narrow for the long form of the disk's line.
      $('[data-sub]', box).textContent = gone ? 'Windows reports no graphics card.' : (id === 'gpu' && cardSays(s)) || m.sub(s).replace(' on the Windows drive', '');
      if (!gone) drawChart($('canvas', box), id);
    },
  },
  power: {
    keys: true,
    make() {
      if (!quick) return reading();
      const p = quick.power;
      return [...chooser('power', p.battery ? 'Power mode on battery' : 'Power mode', [['efficiency', 'Efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Performance', 'Best performance']], p.mode_off ? null : p.mode, (v) => quickDo('quick_power_mode', { mode: v }), !!p.mode_off || wait),
        p.mode_off ? el('p', { class: 'why' }, p.mode_off) : null];
    },
  },
  mode: {
    keys: true,
    make() {
      if (!quick) return reading();
      const m = quick.modes;
      return chooser('mode', 'Gaming mode', [['', 'Off'], ...m.modes.map((x) => [x.id, x.name])], m.active, pickMode, wait || m.busy);
    },
  },
  brightness: {
    keys: true,
    make() {
      const bright = canSet('brightness'), many = bright.length > 1;
      if (!bright.length) return [el('span', { class: 'pixel label' }, 'Brightness'), el('p', { class: 'why' }, screens ? 'No screen here lets Windows set its brightness.' : 'Asking the screens...')];
      const mean = Math.round(bright.reduce((n, s) => n + s.brightness.percent, 0) / bright.length);
      return [el('span', { class: 'pixel label' }, many ? 'Brightness, all screens' : 'Brightness'),
        screenLine(many ? null : bright[0].id, 'brightness', { text: 'Brightness', aria: many ? 'Brightness of all screens' : `Brightness of ${bright[0].name}` }, mean)];
    },
  },
  keys: {
    keys: true,
    make(t) {
      if (!quick) return reading();
      const mute = key('Mute', () => quickDo('quick_mute', { on: !quick.muted }));
      mute.dataset.k = 'do-mute'; mute.disabled = quick.muted == null || wait; mute.setAttribute('aria-pressed', String(!!quick.muted));
      if (quick.muted == null) mute.title = 'Nothing here plays sound';
      const lock = key('Lock', () => invoke('quick_lock').catch((e) => toast(e, true)));
      lock.dataset.k = 'do-lock';
      const keys = cassette(dashOption(t, 'mute') ? mute : null, dashOption(t, 'lock') ? lock : null);
      keys?.setAttribute('aria-label', 'Quick actions');
      return [keys];
    },
  },
};

// ---------- the page in view ----------
const tilesNow = () => pages[at]?.tiles.filter((t) => KINDS[t.kind]) || [];
const boxOf = (t) => $(`[data-tile="${CSS.escape(t.id)}"]`, stage);

function build() {
  at = Math.max(0, Math.min(at, pages.length - 1));
  const p = pages[at];
  if (!p) { stage.replaceChildren(); return; }
  const grid = el('div', { class: 'dash-grid', style: `grid-template-columns:repeat(${p.columns},minmax(0,1fr));grid-template-rows:repeat(${p.rows},minmax(0,1fr))` },
    tilesNow().map((t) => el('section', { class: `dash-tile kind-${t.kind}${t.kind === 'chart' ? ' card metric' : ''}${KINDS[t.kind].keys ? ' chooser' : ''}`, 'data-tile': t.id, 'aria-label': dashTileName(t), style: `grid-column:${t.x + 1} / span ${t.w};grid-row:${t.y + 1} / span ${t.h}` },
      KINDS[t.kind].keys ? [] : KINDS[t.kind].make(t))));
  const dots = pages.length > 1 ? el('nav', { class: 'dash-dots', 'aria-label': 'Pages' }, pages.map((pg, i) => el('button', { type: 'button', 'aria-label': pg.name, title: pg.name, 'aria-current': i === at ? 'page' : false, onclick: () => turn(i) }))) : null;
  stage.replaceChildren(grid, ...(dots ? [dots] : []));
  drawn = '';
  fill();
  drawKeys();
}
function turn(to) {
  if (to < 0 || to >= pages.length || to === at) return;
  at = to;
  build();
}
function fill() {
  for (const t of tilesNow()) { const box = boxOf(t); if (box) KINDS[t.kind].fill?.(box, t); }
}
function drawKeys() {
  // What is being dragged is newer than what the screen last said.
  if ($('input:active', stage)) { addEventListener('pointerup', () => setTimeout(drawKeys, 700), { once: true }); return; }
  const sig = JSON.stringify([quick && { ...quick, paused: !!quick.paused?.on }, wait, screens, at]);
  if (sig === drawn) return;
  drawn = sig;
  for (const t of tilesNow().filter((x) => KINDS[x.kind].keys)) { const box = boxOf(t); if (box) redrawKeeping(box, () => box.replaceChildren(...KINDS[t.kind].make(t).filter(Boolean))); }
}

async function loadQuick() {
  try { const q = await invoke('quick_state', { poll: false }); if (q && !wait) quick = q; } catch { /* keep what is shown */ }
  drawKeys();
}
// One thing at a time. The answer is how things are afterwards, also when it went wrong.
async function quickDo(cmd, args) {
  if (wait) return;
  wait = true; drawKeys();
  try { const q = await invoke(cmd, args); if (q?.power) quick = q; } catch (e) { toast(e, true); }
  wait = false;
  await loadQuick();
}

// A swipe along the screen turns the page. One that starts on a key or a slider is theirs.
let swipe = null;
stage.addEventListener('pointerdown', (e) => { swipe = e.target.closest('button, input, select') ? null : [e.clientX, e.clientY]; });
stage.addEventListener('pointerup', (e) => {
  if (!swipe) return;
  const dx = e.clientX - swipe[0], dy = e.clientY - swipe[1];
  swipe = null;
  if (Math.abs(dx) > 90 && Math.abs(dx) > 2 * Math.abs(dy)) turn(at + (dx < 0 ? 1 : -1));
});

(async function init() {
  const settings = await invoke('get_settings');
  let theme = settings.theme;
  applyTheme(theme);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => applyTheme(theme));
  listen('settings', (e) => { theme = e.payload.theme; applyTheme(theme); fill(); });
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  pages = await invoke('dash_pages');
  build();
  setInterval(() => { for (const t of tilesNow()) if (t.kind === 'clock') KINDS.clock.fill(boxOf(t), t); }, 1000);
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); fill(); });
  // The layout was changed on the Dashboard page.
  listen('dash', (e) => { pages = e.payload; build(); });
  addEventListener('resize', fill);
  screensDraw.on = drawKeys;
  loadScreens();
  loadQuick();
  // A mode was turned on or off somewhere else. The power mode has no such word, so it is asked.
  listen('modes', loadQuick);
  setInterval(loadQuick, 15000);
})();
