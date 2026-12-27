// The dashboard (src-tauri/src/dash.rs): the clock, the PC's charts and the switches of the tray
// menu, over a spare screen. Its window never takes the keyboard, so everything here works by
// pointer or touch alone.
let snap = null;
let quick = null;     // what Windows last said, as in the tray menu
let wait = false;     // a change is on its way
let drawn = '';
const side = $('#dash-side');

function clock() {
  const now = new Date();
  $('#dash-time').textContent = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  $('#dash-date').textContent = now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' });
}

const tile = (id, m) => el('section', { class: 'card metric dash-tile', 'data-metric': id },
  el('div', { class: 'metric-head' }, el('span', { class: 'pixel label' }, m.title), el('span', { class: 'part', 'data-part': '' })),
  el('div', { class: 'big' }, el('span', { 'data-big': '' }, '--'), ' ', el('small', { 'data-unit': '' })),
  el('div', { class: 'sub', 'data-sub': '' }),
  chartBox({ 'aria-label': m.title + ' history' }));

// What the card itself tells, where it does: without a driver of ours, that is AMD's only.
const cardSays = (s) => [[s.gpu_temp_c, ' °C'], [s.gpu_fan_rpm, ' rpm'], [s.gpu_power_w, ' W']].filter(([v]) => v != null).map(([v, unit]) => Math.round(v) + unit).join(', ');

function drawTiles() {
  const s = snap;
  if (!s) return;
  for (const [id, m] of Object.entries(METRICS)) {
    const card = $(`[data-metric="${id}"]`), gone = !!m.seen && !m.seen(s);
    card.classList.toggle('hidden', gone);
    if (gone) continue;
    $('[data-big]', card).textContent = m.big(s);
    $('[data-unit]', card).textContent = unitOf(m, s);
    $('[data-part]', card).textContent = wslPart(m, s);
    $('[data-sub]', card).textContent = (id === 'gpu' && cardSays(s)) || m.sub(s).replace(' on the Windows drive', '');  // the tile is too narrow for the long form
    drawChart($('canvas', card), id);
  }
}

async function loadQuick() {
  try { const q = await invoke('quick_state', { poll: false }); if (q && !wait) quick = q; } catch { /* keep what is shown */ }
  drawSide();
}
// One thing at a time. The answer is how things are afterwards, also when it went wrong.
async function quickDo(cmd, args) {
  if (wait) return;
  wait = true; drawSide();
  try { const q = await invoke(cmd, args); if (q?.power) quick = q; } catch (e) { toast(e, true); }
  wait = false;
  await loadQuick();
}

function chooser(id, label, opts, value, pick, off) {
  const group = cassette(opts.map(([v, t, title]) => {
    const b = key(t, () => pick(v));
    b.dataset.k = `${id}-${v}`; b.disabled = !!off;
    if (title) b.title = title;
    b.setAttribute('aria-pressed', String(v === value && !off));
    return b;
  }));
  group.setAttribute('aria-label', label);
  return el('section', { class: 'dash-part chooser' }, el('span', { class: 'pixel label' }, label), group);
}

function pickMode(v) {
  const m = quick.modes, next = m.modes.find((x) => x.id === v);
  if (v === m.active) return;
  // The tray menu says what a pause costs and asks. There is no room for that question here.
  if (next?.wsl === 'pause' && snap?.wsl_can_pause && snap?.wsl_running && !quick.paused?.on) { toast(`${next.name} pauses WSL. Turn it on from the tray menu, which asks first.`, true); return; }
  quickDo('quick_mode', { id: v });
}

function parts() {
  if (!quick) return [el('p', { class: 'muted' }, 'Reading Windows settings...')];
  const p = quick.power, m = quick.modes, bright = canSet('brightness'), many = bright.length > 1;
  const power = chooser('power', p.battery ? 'Power mode on battery' : 'Power mode', [['efficiency', 'Efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Performance', 'Best performance']], p.mode_off ? null : p.mode, (v) => quickDo('quick_power_mode', { mode: v }), !!p.mode_off || wait);
  if (p.mode_off) power.append(el('p', { class: 'why' }, p.mode_off));
  const mode = chooser('mode', 'Gaming mode', [['', 'Off'], ...m.modes.map((x) => [x.id, x.name])], m.active, pickMode, wait || m.busy);
  const mean = Math.round(bright.reduce((n, s) => n + s.brightness.percent, 0) / (bright.length || 1));
  const light = bright.length ? el('section', { class: 'dash-part' }, el('span', { class: 'pixel label' }, many ? 'Brightness, all screens' : 'Brightness'),
    screenLine(many ? null : bright[0].id, 'brightness', { text: 'Brightness', aria: many ? 'Brightness of all screens' : `Brightness of ${bright[0].name}` }, mean)) : null;
  const mute = key('Mute', () => quickDo('quick_mute', { on: !quick.muted }));
  mute.dataset.k = 'do-mute'; mute.disabled = quick.muted == null || wait; mute.setAttribute('aria-pressed', String(!!quick.muted));
  if (quick.muted == null) mute.title = 'Nothing here plays sound';
  const lock = key('Lock', () => invoke('quick_lock').catch((e) => toast(e, true)));
  lock.dataset.k = 'do-lock';
  const keys = cassette(mute, lock);
  keys.setAttribute('aria-label', 'Quick actions');
  return [power, mode, light, el('section', { class: 'dash-part chooser' }, keys)];
}

function drawSide() {
  // What is being dragged is newer than what the screen last said.
  if ($('input:active', side)) { addEventListener('pointerup', () => setTimeout(drawSide, 700), { once: true }); return; }
  const sig = JSON.stringify([quick && { ...quick, paused: !!quick.paused?.on }, wait, screens]);
  if (sig === drawn) return;
  drawn = sig;
  redrawKeeping(side, () => side.replaceChildren(...parts().filter(Boolean)));
}

(async function init() {
  $('#dash-tiles').replaceChildren(...Object.entries(METRICS).map(([id, m]) => tile(id, m)));
  clock();
  setInterval(clock, 1000);
  const settings = await invoke('get_settings');
  let theme = settings.theme;
  applyTheme(theme);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => applyTheme(theme));
  listen('settings', (e) => { theme = e.payload.theme; applyTheme(theme); drawTiles(); });
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  drawTiles();
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); drawTiles(); });
  addEventListener('resize', drawTiles);
  screensDraw.on = drawSide;
  loadScreens();
  loadQuick();
  // A mode was turned on or off somewhere else. The power mode has no such word, so it is asked.
  listen('modes', loadQuick);
  setInterval(loadQuick, 15000);
})();
