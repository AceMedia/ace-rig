// The dashboard (src-tauri/src/dash.rs): pages of tiles over a spare screen. What is on them is
// arranged on the Dashboard page of the main window (dashedit.js); the kinds are in dashkinds.js.
// Its window never takes the keyboard, so everything here works by pointer or touch alone.
let snap = null;
let quick = null;     // what Windows last said, as in the tray menu
let wait = false;     // a change is on its way
let pages = [];
let obs = null;       // what OBS says of itself, asked only while a tile or key of it is in view
let media = [];       // what plays, by every app that tells Windows
let mediaAt = 0;      // when that was heard, to move the bars along between two tellings
let sound = null;     // the main volume and each app's, as Windows' mixer has them
let deck = [];        // the keys of your own, set up on the Dashboard page
let weather = null;   // the dock's weather, for the towns chosen on the Dock page
let weatherAt = 0;    // when it was last asked for
let assist = null;    // Claude and ChatGPT: whether each is open, and the prompts for them
let assistAt = 0;      // when that was last asked for
// How it looks: the style, and colours of the user's own where they chose any (dash.css).
let look = { style: 'dither', accent: '', ground: '', line: '', label: '', data: '', page: '', ink: '', tint: '', key: '', back: '', picture: '', glass: 0, veil: 0, edge: '', flat: [] };
let themes = [];       // looks saved under names
// 'clear' is nothing at all: the window shows what is behind it, the live wallpaper itself.
const BACKS = [['', 'Colour'], ['picture', 'Picture'], ['wallpaper', 'Wallpaper'], ['clear', 'See-through']];
const LOOKS = [['dither', 'Dithered'], ['plain', 'Plain']];
const COLOURS = [['', 'Theme'], ['#ff4fd8', 'Pink'], ['#f39510', 'Amber'], ['#4ade80', 'Green'], ['#38d6e8', 'Cyan'], ['#6c8cff', 'Blue'], ['#ff5d5d', 'Red'], ['#e8e8e8', 'White']];
function applyLook() {
  document.body.dataset.look = look.style;
  // On the page itself, where charts read them, and on the body too: the app's own colour is
  // painted on the page later, and would take the look's away.
  const set = (name, v) => [document.documentElement.style, document.body.style].forEach((s) => (v ? s.setProperty(name, v) : s.removeProperty(name)));
  set('--accent', look.accent); set('--accent-text', look.accent); set('--dash-ground', look.ground); set('--dash-line', look.line); set('--dash-label', look.label); set('--dash-data', look.data);
  set('--dash-page', look.page); set('--ink', look.ink); set('--dash-tint', look.tint); set('--dash-key', look.key);
  set('--dash-glass', look.glass ? look.glass + '%' : '');
  set('--dash-veil', look.back && look.veil ? look.veil + '%' : '');
  if (look.back) document.body.dataset.back = look.back; else delete document.body.dataset.back;
  // What the dithered look draws flat: the charts read it as they draw, the rest is dash.css.
  if (look.flat?.length) document.body.dataset.flat = look.flat.join(' '); else delete document.body.dataset.flat;
  glassMark();
  document.body.toggleAttribute('data-keyed', !!look.key);
  backFollow();
  // Charts draw in the colour themselves.
  if (pages.length) fill();
}
// Each tile's own amount of see-through, and whether its words need an edge to be read by.
function glassMark() {
  for (const t of pages.length ? tilesNow() : []) {
    const box = document.querySelector(`.dash-tile[data-tile="${t.id}"]`);
    if (!box) continue;
    const own = t.options?.glass;
    if (own === '' || own == null) box.style.removeProperty('--dash-glass'); else box.style.setProperty('--dash-glass', dashTileGlass(t, look) + '%');
    box.toggleAttribute('data-thin', dashTileThin(t, look));
    const edge = dashTileEdge(t, look);
    if (edge) box.dataset.edge = edge; else delete box.dataset.edge;
    box.toggleAttribute('data-noband', !dashTileBand(t, look));
  }
}
// What is behind the tiles: the page's colour, a picture from this PC, or the scene the live
// wallpaper shows now. A wallpaper that is a video is not played twice: the colour stands in.
let backWant = 0, backPicture = null, backScene = 'none', backTune = {}, backStop = null;
async function backFollow() {
  const n = ++backWant;
  let picture = '', scene = 'none';
  if (look.back === 'picture') {
    if (backPicture?.path !== look.picture) { try { backPicture = { path: look.picture, at: await invoke('dash_picture') || '' }; } catch (e) { backPicture = null; toast(e?.message ?? e, true); } }
    picture = backPicture?.at ?? '';
  }
  if (look.back === 'wallpaper') { try { const wp = await invoke('wallpaper_get'); if (wp.kind === 'scene') scene = wp.scene; backTune = wp.tune ?? {}; } catch { /* the colour */ } }
  if (n !== backWant) return;
  document.body.style.backgroundImage = picture ? `url("${picture}")` : '';
  if (scene === backScene) return;
  backScene = scene;
  // With the wallpaper's own settings for the scene, read on every frame, where this build of
  // the scenes has them; as the scene stands without.
  if (!Backdrop.draw) return Backdrop.set(scene, () => backTune[scene]);
  backStop?.(); backStop = null;
  const on = Backdrop.names().some(([name]) => name === scene);
  document.body.classList.toggle('has-backdrop', on);
  if (on) backStop = Backdrop.draw(document.getElementById('backdrop'), scene, () => backTune[scene]);
}
const setLook = (change) => invoke('dash_look_set', { look: { ...look, ...change } }).then((l) => { look = l; applyLook(); }).catch((e) => toast(e?.message ?? e, true));
// Every colour of the look, chosen on the dashboard itself: first which part, then its colour
// from a row of swatches or one of the user's own. The page behind the tiles comes first.
const PARTS = [['page', 'Page'], ['ground', 'Tiles'], ['line', 'Edges'], ['accent', 'Lit'], ['label', 'Labels'], ['data', 'Values'], ['ink', 'Text'], ['tint', 'Dither'], ['key', 'Keys']];
const DARKS = ['#000000', '#0d0e10', '#1a1b1e', '#10182b', '#1d1026', '#0f1f17', '#2a1410', '#2a2b30', '#e8e8e8'];
let colourPart = 'page';
function coloursMenu(x, y) {
  const again = () => coloursMenu(x, y), part = colourPart;
  const chip = (v) => {
    const b = key(el('span', { class: 'chip', style: `background:${v}` }), () => setLook({ [part]: v }).then(again));
    b.classList.add('chip-key'); b.dataset.k = 'colour-' + v.slice(1);
    b.setAttribute('aria-label', v); b.setAttribute('aria-pressed', String(look[part] === v));
    return b;
  };
  const own = menuKey('Theme\u2019s own', () => setLook({ [part]: '' }).then(again), !look[part]);
  // A colour of the user's own is shown as it is dragged about, and kept when it is chosen.
  const custom = el('input', { type: 'color', 'aria-label': 'A colour of your own', 'data-k': 'colour-custom' });
  custom.value = look[part] || '#808080';
  custom.addEventListener('input', () => { look = { ...look, [part]: custom.value }; applyLook(); });
  custom.addEventListener('change', () => setLook({ [part]: custom.value }).then(again));
  const swatches = ['page', 'ground', 'line', 'key'].includes(part) ? DARKS : COLOURS.slice(1).map(([v]) => v);
  openMenu(x, y, 'Colours', [
    menuRow('Part', PARTS.map(([v, text]) => menuKey(text, () => { colourPart = v; again(); }, part === v))),
    el('div', { class: 'dash-menu-row chooser' }, el('span', { class: 'pixel label' }, 'Colour'), cassette([own, ...swatches.map(chip)]), el('label', { class: 'colour-own' }, custom, el('span', {}, 'Your own'))),
    menuRow(null, [menuKey('Back', () => boardMenu(x, y))])]);
  menuOf = { x, y };
}
// The plans, from the one key a power tile of one grid row has room for.
function planMenu() {
  const p = quick?.power, r = document.querySelector('.dash-tile.kind-power')?.getBoundingClientRect();
  if (!p || !r) return;
  const keys = p.plans.map((pl) => menuKey(pl.name.replace(/^AMD Ryzen\S*\s+/i, 'Ryzen '), () => { closeMenu(); quickDo('quick_power_plan', { guid: pl.guid }); }, pl.active));
  const rows = [];
  for (let i = 0; i < keys.length; i += 3) rows.push(menuRow(i ? null : 'Plan', keys.slice(i, i + 3)));
  openMenu(r.left, r.bottom, 'Power plan', rows);
}
const terms = {};       // each Terminal tile's screen, by the tile's own key
let typing = null;     // the key of the terminal that has the keyboard
let notes = null;     // the notes written on the Dashboard page
let counting = {};    // each timer tile's count, kept between two runs
let remote = [];      // what the watched computers last said
let at = 0;           // the page in view
let drawn = '';       // what the tiles with keys were last drawn from
let arranging = false; // the tiles are being moved about, here on the dashboard
let saving = 0;
let game = null;       // the listed game that runs now
let gameView = false;  // its own view is up, in place of the pages
let gameAsked = false; // the question about a mode has been answered
let gpu = null, gpuWhy = '', gpuDrawn = '';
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
// What the mode that is on does, in a line under its keys.
function modeSays(m) {
  if (!m) return 'No gaming mode is on.';
  const does = [m.power ? `${m.power[0].toUpperCase()}${m.power.slice(1)} power` : '', m.game_mode ? 'Game Mode' : '', m.keep_awake ? 'the PC kept awake' : '', m.hold_wallpaper ? 'the wallpaper held still' : '',
    m.brightness != null ? `brightness ${m.brightness}%` : '', m.wsl === 'pause' ? 'WSL paused' : m.wsl === 'profile' && m.profile ? `WSL on ${m.profile}` : ''].filter(Boolean);
  return does.length ? `${m.name} is on: ${does.join(', ')}.` : `${m.name} is on.`;
}

// The usual slider, for a finger: its knob is wide enough to carry the number, which rides on
// it, and a drag along it is the slider's and never a swipe (dash.css).
// A pad lies over it and reads the pointer itself. A finger moves the knob by as far as it
// moves, from where the knob was: a touch that lands beside the knob does not throw the value
// there, and a tap changes nothing. A mouse or a pen sets it to where it points, as usual.
function slider(line) {
  // Its name can be shown inside the track, on the side the knob is not.
  const input = $('input', line), place = () => { line.style.setProperty('--v', String(input.value / 100)); line.classList.toggle('knob-right', Number(input.value) > 50); };
  input.addEventListener('input', place);
  place();
  const pad = el('i', { class: 'slide-pad', 'aria-hidden': 'true' });
  let drag = null;
  const tell = (what) => input.dispatchEvent(new Event(what, { bubbles: true }));
  const move = (e) => {
    // The knob runs along the slider itself, which lies a little inside its well.
    const room = input.getBoundingClientRect(), knob = parseFloat(getComputedStyle(line).fontSize) * 3.6, run = Math.max(1, room.width - knob);
    if (drag.touch && !drag.going) { if (Math.abs(e.clientX - drag.x) < 6) return; drag.going = true; drag.x = e.clientX; }
    const to = drag.touch ? drag.from + (e.clientX - drag.x) / run * 100 : (e.clientX - room.left - knob / 2) / run * 100;
    const v = String(Math.round(Math.min(100, Math.max(0, to))));
    if (v !== input.value) { input.value = v; tell('input'); }
  };
  const end = (e) => { if (!drag || e.pointerId !== drag.id) return; drag = null; line.classList.remove('dragging'); tell('change'); dispatchEvent(new Event('slid')); };
  pad.addEventListener('pointerdown', (e) => {
    if (drag || input.disabled || (e.pointerType === 'mouse' && e.button !== 0)) return;
    e.preventDefault();
    drag = { id: e.pointerId, touch: e.pointerType === 'touch', x: e.clientX, from: Number(input.value), going: false };
    line.classList.add('dragging');
    try { pad.setPointerCapture(e.pointerId); } catch { /* the pointer is already gone */ }
    if (!drag.touch) move(e);
  });
  pad.addEventListener('pointermove', (e) => { if (drag && e.pointerId === drag.id) move(e); });
  pad.addEventListener('pointerup', end);
  pad.addEventListener('pointercancel', end);
  pad.addEventListener('click', (e) => e.preventDefault());
  line.append(pad);
  return line;
}
const TILES = {
  clock: {
    make: () => [el('div', { class: 'time' }), el('div', { class: 'date' })],
    fill(box, t) { const [time, date] = clockWords(t); box.classList.toggle('secs', !!dashOption(t, 'seconds')); $('.time', box).textContent = time; $('.date', box).textContent = date; },
  },
  chart: {
    make(t) {
      const m = METRICS[dashOption(t, 'metric')];
      // The chart is the whole tile, and the words lie over it.
      return [chartBox({ 'aria-label': m.title + ' history' }),
        el('div', { class: 'chart-words' },
          el('div', { class: 'metric-head' }, el('span', { class: 'pixel label' }, dashWslOnly(t) ? 'WSL ' + m.title.toLowerCase() : m.title), el('span', { class: 'part', 'data-part': '' })),
          el('div', { class: 'big' }, el('span', { 'data-big': '' }, '--'), ' ', el('small', { 'data-unit': '' })),
          el('div', { class: 'sub', 'data-sub': '' }))];
    },
    fill(box, t) {
      const s = snap, id = dashOption(t, 'metric'), m = METRICS[id], wsl = dashOption(t, 'wsl'), canvas = $('canvas', box);
      if (!s) return;
      // How full, where the reading has a whole to be a part of. The network has none.
      const full = id === 'net' ? null : (dashWslOnly(t) ? m.wsl(s) : m.host(s)) / m.max(s);
      const percent = dashOption(t, 'percent') && full >= 0 ? `${Math.round(full * 100)}%` : null;
      box.dataset.words = dashOption(t, 'words');
      canvas.dataset.grid = dashOption(t, 'grid') ? 'on' : 'off';
      // The scale in the reading's own measure, or in hundredths of the whole.
      canvas.scale = !dashOption(t, 'scale') ? null : percent != null ? (f) => `${Math.round(f * 100)}%` : (f, max) => m.fmt(f * max);
      if (dashWslOnly(t)) {
        // WSL's own share, on its own scale. Its disks are there whether it runs or not.
        const none = !hasWsl(s), idle = !s.wsl_running && id !== 'disk', n = runningDistros(s).length;
        box.classList.toggle('none', none || idle);
        $('[data-big]', box).textContent = none ? 'None' : idle ? 'Off' : percent ?? m.fmt(m.wsl(s));
        $('[data-unit]', box).textContent = none || idle ? '' : id === 'cpu' ? 'of the PC' : id === 'mem' ? 'in use' : id === 'disk' ? 'on disk' : 'in and out';
        $('[data-part]', box).textContent = '';
        $('[data-sub]', box).textContent = none ? 'WSL is not set up here.' : idle ? 'WSL is not running.' : id === 'net' ? `${fmtRate(s.wsl_net_rx)} down, ${fmtRate(s.wsl_net_tx)} up` : n ? `${n} ${n === 1 ? 'distro' : 'distros'} running` : '';
        if (!none && !idle) drawChart(canvas, id, 'wsl');
        return;
      }
      const gone = !!m.seen && !m.seen(s);
      box.classList.toggle('none', gone);
      $('[data-big]', box).textContent = gone ? 'None' : percent ?? m.big(s);
      $('[data-unit]', box).textContent = gone ? '' : percent && id !== 'cpu' && id !== 'gpu' ? 'used' : unitOf(m, s);
      $('[data-part]', box).textContent = gone || wsl === 'off' ? '' : wslPart(m, s);
      // The tile is too narrow for the long form of the disk's line.
      $('[data-sub]', box).textContent = gone ? 'Windows reports no graphics card.' : (id === 'gpu' && cardSays(s)) || m.sub(s).replace(' on the Windows drive', '');
      if (!gone) drawChart(canvas, id, wsl === 'off' ? 'pc' : undefined);
    },
  },
  host: {
    make: () => [el('div', { class: 'remote-slot' })],
    fill(box, t) {
      const want = dashOption(t, 'host'), r = want ? remote.find((x) => x.host === want) : remote[0];
      $('.remote-slot', box).replaceChildren(r ? remoteCard(r) : el('p', { class: 'why' }, want ? ` is not being watched. Turn it on on the Computers page in Ace Rig.` : 'No computer is being watched. Choose one on the Computers page in Ace Rig.'));
    },
  },
  media: {
    make: () => [el('span', { class: 'pixel label' }, 'Now playing'), el('div', { class: 'media-list' }), el('div', { class: 'media-lyrics', 'aria-label': 'Lyrics', hidden: '' })],
    fill(box, t) {
      const list = $('.media-list', box), shown = dashOption(t, 'show') === 'one' ? media.slice(0, 1) : media;
      // Built anew only when something but the place in a track has changed, so a key under a
      // finger stays where it is.
      const sig = JSON.stringify(shown.map((p) => ({ ...p, position_s: 0 })));
      if (list.dataset.sig !== sig) {
        list.dataset.sig = sig;
        redrawKeeping(list, () => list.replaceChildren(...(shown.length ? shown.map(mediaCard) : [el('p', { class: 'why' }, 'Nothing is playing. A player shows here once it tells Windows what it plays.')])));
      }
      shown.forEach((p, i) => mediaBar(list.children[i], p));
      lyricsShow(box, t, shown[0]);
    },
  },
  weather: {
    make: () => [el('div', { class: 'wx' })],
    fill(box, t) {
      // Asked for only while a weather tile is in view, and then once a minute: the asking is
      // what lets the core fetch a town whose time has come.
      if (Date.now() - weatherAt > 60000) loadWeather();
      const w = weather, town = w?.towns.find((x) => x.id === dashOption(t, 'town')) || w?.towns[0];
      const slot = $('.wx', box), sig = JSON.stringify([w?.agreed, town, t.options]);
      if (slot.dataset.sig === sig) return;
      slot.dataset.sig = sig;
      slot.replaceChildren(...weatherParts(w, town, t).filter(Boolean));
      const c = $('canvas', slot), sky = town?.sky;
      if (c && sky) c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(sky.picture), sky.side, sky.side), 0, 0);
    },
  },
  calendar: {
    make: () => [el('div', { class: 'cal' })],
    fill(box, t) {
      const now = new Date(), slot = $('.cal', box), sig = JSON.stringify([now.toDateString(), t.options]);
      if (slot.dataset.sig === sig) return;
      slot.dataset.sig = sig;
      const set = dashOption(t, 'first'), locale = new Intl.Locale(navigator.language);
      const first = set !== '' ? Number(set) : ((locale.getWeekInfo?.() ?? locale.weekInfo)?.firstDay ?? 1) % 7;
      const m = dashMonth(now, first), weeks = !!dashOption(t, 'weeks');
      slot.classList.toggle('numbered', weeks);
      slot.replaceChildren(el('span', { class: 'pixel label' }, m.name),
        el('div', { class: 'cal-grid', role: 'grid', 'aria-label': m.name },
          weeks ? el('span', { class: 'cal-head' }, 'Wk') : null, ...m.days.map((d) => el('span', { class: 'cal-head' }, d)),
          ...m.weeks.flatMap((w) => [weeks ? el('span', { class: 'cal-week' }, String(w.number)) : null, ...w.days.map((d) => el('span', { class: 'cal-day' + (d.inMonth ? '' : ' out') + (d.today ? ' today' : ''), ...(d.today ? { 'aria-current': 'date' } : {}) }, String(d.n)))])));
    },
  },
  deck: {
    make: () => [el('div', { class: 'deck-keys' })],
    fill(box) {
      // Those made for a tile of their own are on that tile.
      const mine = deck.filter((k) => !k.single), list = $('.deck-keys', box), sig = JSON.stringify(mine);
      if (list.dataset.sig === sig) return;
      list.dataset.sig = sig;
      redrawKeeping(list, () => list.replaceChildren(...(mine.length ? mine.map((k) => {
        const b = key(k.name || k.what || 'Key', () => invoke('deck_press', { id: k.id }).catch((e) => toast(e?.message ?? e, true)), 'btn-ghost');
        b.dataset.k = 'deck-' + k.id; b.title = k.does === 'keys' ? `Presses ${k.what}` : `Opens ${k.what}`;
        return cassette(b);
      }) : [el('p', { class: 'why' }, 'No keys yet. Set them up on the Dashboard page in Ace Rig.')])));
    },
  },
  timer: {
    make(t) {
      const up = dashOption(t, 'counts') === 'up';
      const step = (text, by) => { const b = key(text, () => timerStep(t, by), 'btn-ghost'); b.dataset.k = `timer-step-${by < 0 ? 'less' : 'more'}-${t.id}`; b.setAttribute('aria-label', by < 0 ? 'A minute less' : 'A minute more'); return b; };
      const s = timerOf(t), go = key(s.at ? 'Pause' : s.done ? 'Again' : 'Start', () => timerGo(t));
      go.dataset.k = 'timer-go-' + t.id; go.setAttribute('aria-pressed', String(!!s.at));
      const again = key('Reset', () => timerReset(t), 'btn-ghost');
      again.dataset.k = 'timer-reset-' + t.id;
      const keys = cassette(up ? null : step('\u2212 1', -1), up ? null : step('+ 1', 1), go, again);
      keys.setAttribute('aria-label', up ? 'Stopwatch' : 'Timer');
      return [el('div', { class: 'timer' }, el('span', { class: 'pixel label' }, up ? 'Stopwatch' : 'Timer'), el('div', { class: 'timer-time', role: 'timer' }), el('div', { class: 'chooser' }, keys))];
    },
    fill(box, t) {
      const s = timerOf(t), now = dashTimerNow(s, Date.now()), sig = `${!!s.at}${!!s.done}`;
      // Its keys are built anew when it starts, stops or runs out: the middle one changes its word.
      if ((box.dataset.sig ?? sig) !== sig) redrawKeeping(box, () => box.replaceChildren(...TILES.timer.make(t)));
      box.dataset.sig = sig;
      $('.timer-time', box).textContent = dashTimerWords(now, s.up);
      box.classList.toggle('running', !!s.at);
      box.classList.toggle('done', !!s.done);
      const less = $('[data-k^="timer-step-less"]', box);
      if (less) less.disabled = now <= 60000;
    },
  },
  note: {
    make: () => [el('span', { class: 'pixel label' }, 'Note'), el('div', { class: 'note-lines' })],
    fill(box, t) {
      if (!notes) return;
      const n = notes.find((x) => x.id === dashOption(t, 'note')) || notes[0], ticks = !!dashOption(t, 'ticks');
      const list = $('.note-lines', box), sig = JSON.stringify([n, ticks]);
      if (list.dataset.sig === sig) return;
      list.dataset.sig = sig;
      $('.label', box).textContent = n?.name || 'Note';
      const top = list.scrollTop;
      list.replaceChildren(...noteRows(n, ticks));
      list.scrollTop = top;
    },
  },
  assist: {
    make: (t) => [el('div', { class: 'assist-head' }, el('span', { class: 'pixel label' }, dashTileName(t)), el('div', { class: 'assist-ways chooser' })), el('div', { class: 'assist-body' })],
    fill(box, t) {
      // Whether the app is open is asked for only while such a tile is in view.
      if (Date.now() - assistAt > 5000) loadAssist();
      if (!chats && !chatsAsked) { chatsAsked = true; loadChats(); }
      const which = dashOption(t, 'app'), body = $('.assist-body', box);
      if (!assist) return;
      // `a` is the app that can be opened, which a local model has none of; `way` is how to chat.
      const way = chats?.ways.find((w) => w.id === which), view = chatOf.get(t.id);
      const a = assist.apps.find((x) => x.id === which) ?? { id: which, name: way?.name ?? 'Local model', open: false, none: true };
      const all = which === 'claude' && way?.there;
      if (all && !found.asked) loadFound();
      const mine = assist.prompts.filter((p) => p.to === which), recent = chats?.chats.filter((c) => c.way === which) ?? [];
      // A tile of one grid row has room for one row of keys and no more.
      const small = !view && box.clientHeight < 170;
      const sig = JSON.stringify([small, which, a.open, way?.there, way?.note, mine, view ? [view.id, view.resume, view.busy, view.error, view.turns.length] : [recent, all ? [found.rows.length, found.more, found.busy] : 0]]);
      box.classList.toggle('open', a.open);
      if (body.dataset.sig === sig) return;
      body.dataset.sig = sig;
      // The toggle: which assistant this tile is for.
      const toggle = () => cassette((chats?.ways ?? assist.apps).map((x) => {
        const b = key(x.short ?? x.name, () => { if (x.id === which) return; chatRest(); chatOf.delete(t.id); t.options = { ...t.options, app: x.id }; save(); fillAssist(); });
        b.dataset.k = 'assist-way-' + x.id; b.setAttribute('aria-pressed', String(x.id === which));
        return b;
      }));
      $('.assist-ways', box).replaceChildren(small ? '' : toggle());
      box.classList.toggle('small', small);
      const press = (cmd, args) => () => invoke(cmd, args).then(() => setTimeout(loadAssist, 1500)).catch((e) => toast(e?.message ?? e, true));
      const app = key(a.open ? 'Show the app' : 'Open the app', press('assist_open', { which }), 'btn-ghost');
      app.dataset.k = 'assist-open-' + which; app.title = a.open ? `Brings ${a.name} to the front` : `Opens ${a.name}`;
      if (view) return chatDraw(body, t, a, way, view);
      if (small) {
        // The chat itself needs more room than this, and the key says how much.
        const chat = way?.there ? key('New chat', () => toast('A chat needs a taller tile: three rows or more. Hold the tile, or right-click it, and choose Taller.'), 'btn-ghost') : app;
        if (way?.there) chat.dataset.k = 'chat-new-' + which;
        return redrawKeeping(body, () => body.replaceChildren(el('div', { class: 'assist-small chooser' }, a.none && !way?.there ? el('p', { class: 'why' }, way?.why ?? '') : cassette(chat), toggle())));
      }
      const opens = a.none ? null : cassette(app);
      // The list: a new chat, the app, the prompts as quick starts, and the chats begun here.
      const begin = (text, more) => { chatOf.set(t.id, { id: null, turns: [], busy: false, draft: text || '', ...more }); fillAssist(); if (text) chatSay(t, which, text); else chatTake(box); };
      const fresh = way?.there ? key('New chat', () => begin(''), 'btn-ghost') : null;
      if (fresh) fresh.dataset.k = 'chat-new-' + which;
      const rows = recent.map((c) => {
        const row = el('div', { class: 'chat-row', role: 'button', 'data-k': 'chat-' + c.id }, el('span', {}, c.title), el('small', {}, c.busy ? 'answering' : chatAge(c.at)));
        tap(row, () => invoke('chat_read', { id: c.id }).then((whole) => { chatOf.set(t.id, { id: whole.id, turns: whole.turns, project: whole.project, busy: c.busy, partial: '', draft: '' }); fillAssist(); }).catch((e) => { toast(e?.message ?? e, true); loadChats(); }));
        return row;
      });
      // Every chat of Claude Code's on this PC, a page at a time, under those begun here.
      if (all) {
        const mineToo = new Set(recent.map((c) => c.session));
        for (const f of found.rows) {
          if (mineToo.has(f.id)) continue;
          const row = el('div', { class: 'chat-row', role: 'button', 'data-k': 'chat-found-' + f.id }, el('span', {}, f.title), el('small', {}, `${f.project} \u00b7 ${chatAge(f.at)}`));
          tap(row, () => begin('', { resume: f.id, title: f.title, project: f.project }));
          rows.push(row);
        }
        if (found.more) { const more = key(found.busy ? 'Looking...' : 'More', loadFound, 'btn-ghost'); more.dataset.k = 'chat-more'; more.disabled = found.busy; rows.push(cassette(more)); }
      }
      redrawKeeping(body, () => body.replaceChildren(...[
        el('div', { class: 'deck-keys' }, fresh ? cassette(fresh) : null, opens, ...mine.map((p) => {
          const b = key(p.name || p.text.trim().split(/\s+/).slice(0, 3).join(' ') || 'Prompt', way?.there ? () => begin(p.text) : press('assist_ask', { id: p.id }), 'btn-ghost');
          b.dataset.k = 'assist-ask-' + p.id; b.title = p.text;
          return cassette(b);
        })),
        way && !way.there ? el('p', { class: 'why' }, way.why) : null,
        way?.there && way.note ? el('p', { class: 'why' }, way.note) : null,
        rows.length ? el('div', { class: 'chat-list' }, rows) : way?.there ? el('p', { class: 'why' }, `No chats yet. ${way.sends}`) : null].filter(Boolean)));
    },
  },
  term: {
    make(t) {
      const lines = el('div', { class: 'term-lines', 'aria-hidden': 'true' });
      // What is typed lands in this box, which is not seen: it takes letters as the keyboard
      // and its language make them, and anything pasted.
      const input = el('textarea', { class: 'term-in', 'aria-label': 'Terminal', autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false' });
      return [el('div', { class: 'assist-head' }, el('span', { class: 'pixel label' }, 'Terminal'), el('span', { class: 'part' })),
        el('div', { class: 'term-screen' }, lines, input), el('div', { class: 'chooser term-keys' })];
    },
    fill(box, t) { termFill(box, t); },
  },
  volume: {
    make: () => [el('span', { class: 'pixel label' }, 'Volume'), el('div', { class: 'sound-list' })],
    fill(box, t) {
      soundFill(box, [sound?.main, dashOption(t, 'mute')], () => (sound?.main ? [soundRow(null, 'Volume', sound.main, dashOption(t, 'mute'))] : [el('p', { class: 'why' }, sound ? 'Nothing here plays sound.' : 'Asking Windows...')]));
    },
  },
  mixer: {
    make: () => [el('span', { class: 'pixel label' }, 'Mixer'), el('div', { class: 'sound-list' })],
    fill(box, t) {
      const apps = (sound?.apps || []).filter((a) => dashOption(t, 'show') === 'all' || a.active), main = dashOption(t, 'main') && sound?.main;
      soundFill(box, [apps, main], () => {
        const rows = [main ? soundRow(null, 'Everything', main, true, true) : null, ...apps.map((a) => soundRow(a.id, a.name, a, true, true))].filter(Boolean);
        return rows.length ? rows : [el('p', { class: 'why' }, !sound ? 'Asking Windows...' : sound.main ? 'No app is making sound.' : 'Nothing here plays sound.')];
      });
    },
  },
  power: {
    keys: true,
    make() {
      if (!quick) return reading();
      const p = quick.power;
      // The plans of this PC on a row of their own, over Windows' power mode, which only a
      // balanced plan uses: with another plan picked, the mode's keys are plainly off.
      // Three to a row, so that a name has room: a PC with AMD's plans has six.
      const names = p.plans.map((x) => [x.guid, x.name.replace(/^AMD Ryzen\S*\s+/i, 'Ryzen ')]), plans = [];
      // More than three share one recess, three to a row, like the keys of a keyboard.
      if (names.length > 1) plans.push(...chooser('plan', 'Power plan', names, p.plans.find((x) => x.active)?.guid ?? null, (v) => quickDo('quick_power_plan', { guid: v }), !!p.plan_off || wait));
      if (names.length > 3) plans.at(-1).classList.add('plan-grid');
      plans.forEach((n) => { n.classList.add('plan-row'); n.classList.toggle('plan-two', names.length > 3); });
      const dead = !!p.mode_off;
      const active = names.find(([guid]) => guid === p.plans.find((x) => x.active)?.guid)?.[1];
      const now = plans.length && active ? key(active, planMenu) : null;
      if (now) { now.dataset.k = 'plan-now'; now.disabled = !!p.plan_off || wait; now.title = 'The power plan in force. Press for the others.'; }
      const one = now ? cassette(now) : null;
      one?.classList.add('plan-now');
      one?.classList.toggle('plan-only', dead);
      return [...plans, one, ...chooser('power', p.battery ? 'Power mode on battery' : 'Power mode', [['efficiency', 'Efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Performance', 'Best performance']], p.mode_off ? null : p.mode, (v) => quickDo('quick_power_mode', { mode: v }), !!p.mode_off || wait).map((n) => { n.classList.add('mode-row'); n.classList.toggle('mode-dead', dead && plans.length > 0); return n; }),
        p.mode_off ? el('p', { class: 'why' }, p.mode_off) : null];
    },
  },
  mode: {
    keys: true,
    make() {
      if (!quick) return reading();
      const m = quick.modes;
      return [...chooser('mode', 'Gaming mode', [['', 'Off'], ...m.modes.map((x) => [x.id, x.name])], m.active, pickMode, wait || m.busy), el('p', { class: 'why' }, modeSays(m.modes.find((x) => x.id === m.active)))];
    },
  },
  brightness: {
    keys: true,
    make() {
      const bright = canSet('brightness'), many = bright.length > 1;
      if (!bright.length) return [el('span', { class: 'pixel label' }, 'Brightness'), el('p', { class: 'why' }, screens ? 'No screen here lets Windows set its brightness.' : 'Asking the screens...')];
      const mean = Math.round(bright.reduce((n, s) => n + s.brightness.percent, 0) / bright.length);
      const id = many ? null : bright[0].id;
      return [el('span', { class: 'pixel label' }, many ? 'Brightness, all screens' : 'Brightness'),
        slider(screenLine(id, 'brightness', { text: 'Brightness', aria: many ? 'Brightness of all screens' : `Brightness of ${bright[0].name}` }, mean))];
    },
  },
  keys: {
    keys: true,
    make(t) {
      if (!quick) return reading();
      const mute = key(muteIcon(), () => quickDo('quick_mute', { on: !quick.muted }));
      mute.setAttribute('aria-label', quick.muted ? 'Sound is muted' : 'Mute all sound'); mute.classList.toggle('is-muted', !!quick.muted);
      mute.dataset.k = 'do-mute'; mute.disabled = quick.muted == null || wait; mute.setAttribute('aria-pressed', String(!!quick.muted));
      if (quick.muted == null) mute.title = 'Nothing here plays sound';
      const lock = key('Lock', () => invoke('quick_lock').catch((e) => toast(e, true)));
      lock.dataset.k = 'do-lock';
      const keys = cassette(dashOption(t, 'mute') ? mute : null, dashOption(t, 'lock') ? lock : null);
      keys?.setAttribute('aria-label', 'Quick actions');
      return [keys];
    },
  },
  // What OBS is doing: live or not and for how long, the scene, the bitrate, frames dropped and
  // the recording. Closed, it says so and offers to open OBS.
  obs: {
    make: () => [el('span', { class: 'pixel label' }, 'OBS'), el('div', { class: 'obs-body' })],
    fill(box, t) {
      const body = $('.obs-body', box), lines = dashObsLines(obs, t.options), closed = obs?.link === 'closed';
      // Built anew only when the lines there are change; the words in them change in place.
      const sig = JSON.stringify([lines.map(([c]) => c), closed]);
      if (body.dataset.sig !== sig) {
        body.dataset.sig = sig;
        const open = closed ? cassette(key('Open OBS', () => invoke('obs_open').then(loadObs).catch((e) => toast(e?.message ?? e, true)), 'btn-ghost')) : null;
        redrawKeeping(body, () => body.replaceChildren(...lines.map(([c]) => el('p', { class: c })), ...(open ? [open] : [])));
      }
      lines.forEach(([, words], i) => { if (body.children[i].textContent !== words) body.children[i].textContent = words; });
    },
  },
  // Your own voice in with what plays (src-tauri/src/mic_mix): its key, how loud you hear
  // yourself, how far the music goes down while you sing, and what there is room for besides.
  micmix: {
    make: () => [el('span', { class: 'pixel label' }, 'Mic mix'), el('div', { class: 'mic-body' })],
    fill(box, t) { micFill(box, t); },
  },
  // One key of your own, as large as its tile. What it does is kept with the settings under
  // the key's id, and a press only ever says which key it was.
  key: {
    keys: true,
    make(t) {
      const k = deck.find((x) => x.id === t.options?.key), lit = dashKeyLit(k, quick, obs), sign = DASH_KEY_ICONS[k?.icon];
      // Going live and ending a stream take two presses: after the first the key says so, and
      // a line across it runs out with the time there is for the second.
      const armed = k && obs?.armed?.key === k.id ? obs.armed : null;
      const words = armed ? (armed.doing === 'start' ? 'Press again to go live' : 'Press again to end the stream') : dashKeyName(k, quick, obs);
      const b = key(el('span', { class: 'key-face' }, sign && !armed ? el('span', { class: 'key-icon', 'aria-hidden': 'true' }, sign) : null, el('span', { class: 'key-name' }, words), armed ? el('i', { class: 'key-left', 'aria-hidden': 'true' }) : null), () => keyPress(t, k, b), lit == null ? 'btn-ghost' : '');
      if (armed) { b.classList.add('armed'); b.style.setProperty('--left', Math.max(0, armed.left_ms) + 'ms'); }
      // A key held down on a keyboard is one press, never the second of two.
      b.addEventListener('keydown', (e) => { if (e.repeat) e.preventDefault(); });
      b.dataset.k = 'key-' + t.id;
      if (lit != null) b.setAttribute('aria-pressed', String(lit));
      if (!k?.what) b.classList.add('unset');
      if (k?.colour) { b.classList.add('own-colour'); b.style.setProperty('--key-own', k.colour); b.style.setProperty('--key-ink', dashKeyInk(k.colour)); }
      b.title = !k?.what ? 'Press to say what this key does' : k.does === 'keys' ? `Presses ${k.what}` : k.does === 'rig' ? '' : k.does === 'obs' ? `OBS: ${dashObsWords(k.what)}` : `Opens ${k.what}`;
      return [cassette(b)];
    },
  },
};
// The page a tile is on, counted from the first: the one in view where it is on none.
const pageOf = (t) => { const i = pages.findIndex((p) => p.tiles.some((x) => x === t)); return i < 0 ? at : i; };
// A key of your own was pressed. One that does nothing yet asks what it is to do.
async function keyPress(t, k, b) {
  if (!k?.what) { const r = b.getBoundingClientRect(); keyWrite(t, k, r.left + r.width / 2, r.top + r.height / 2); return; }
  if (k.does === 'rig' && k.what.startsWith('mode:')) {
    // Not before it is known what the mode would do.
    if (!quick || !snap) return;
    const m = quick.modes, id = k.what.slice(5), next = m?.modes.find((x) => x.id === id);
    // As in the Gaming mode tile: the tray menu says what a pause costs and asks.
    if (m?.active !== id && next?.wsl === 'pause' && snap?.wsl_can_pause && snap?.wsl_running && !quick.paused?.on) { toast(`${next.name} pauses WSL. Turn it on from the tray menu, which asks first.`, true); return; }
  }
  try { await invoke('deck_press', { id: k.id }); } catch (e) { toast(e?.message ?? e, true); }
  if (k.does === 'rig') loadQuick();
  if (k.does === 'obs') loadObs();
}

// ---------- OBS ----------
// Asked only while a tile or a key of it is on the page in view: the asking is what keeps the
// app's link to OBS open, and without it the app leaves OBS alone.
let obsAsking = false;
async function loadObs() {
  if (obsAsking) return;
  obsAsking = true;
  try { obsHeard(await invoke('obs_state')); } catch { /* keep what is shown */ }
  obsAsking = false;
}
// ---------- mic mix ----------
// What the app last said of it: the settings, how it is going, and why it could not be read.
let mic = { set: null, state: null, gone: '' };
const micTiles = () => tilesNow().filter((t) => t.kind === 'micmix' && boxOf(t));
function fillMic() { for (const t of micTiles()) TILES.micmix.fill(boxOf(t), t); micWhy?.(); }
let micAsking = false;
async function loadMic() {
  if (micAsking) return;
  micAsking = true;
  try { const [set, state] = await Promise.all([invoke('mic_mix_settings'), invoke('mic_mix_state')]); mic = { set, state, gone: '' }; } catch (e) { mic = { set: null, state: null, gone: String(e?.message ?? e) || 'Mic mix could not be read.' }; }
  micAsking = false;
  fillMic();
}
// One change is on its way at a time, and what comes meanwhile goes after it as one, so that an
// older one never arrives last. While a slider moves it is heard at once, a few times a second,
// and kept when it is let go.
const micSend = { next: null, busy: false, timer: 0, last: 0 };
async function micChange(change, keep, heard) {
  clearTimeout(micSend.timer);
  micSend.next = { change: { ...micSend.next?.change, ...change }, keep: keep || !!micSend.next?.keep, heard: heard ?? micSend.next?.heard };
  if (micSend.busy) return;
  micSend.busy = true;
  while (micSend.next) {
    const n = micSend.next;
    micSend.next = null; micSend.last = Date.now();
    try { mic.set = await invoke('mic_mix_change', { change: n.change, keep: n.keep, ...(n.heard == null ? {} : { heard: n.heard }) }); } catch (e) { toast(e?.message ?? e, true); micSend.next = null; await loadMic(); }
  }
  micSend.busy = false;
  fillMic();
}
function micSoon(change, heard) {
  clearTimeout(micSend.timer);
  const wait = micSend.last + 100 - Date.now();
  if (wait <= 0) micChange(change, false, heard); else micSend.timer = setTimeout(() => micChange(change, false, heard), wait);
}
// A slider of the tile. `put` stands it somewhere without telling the app, and never under a finger.
function micLine(k, name, aria, words, on) {
  const input = el('input', { type: 'range', 'data-ace': true, min: 0, max: 100, step: 1, 'aria-label': aria, 'data-k': 'mic-' + k }), out = el('b');
  let quiet = false, moved = false;
  const show = () => { out.textContent = words(Number(input.value)); input.setAttribute('aria-valuetext', out.textContent); };
  input.oninput = () => { show(); if (quiet) return; moved = true; on(Number(input.value), false); };
  // A tap that moved nothing says nothing: a level that is held low stays held.
  input.onchange = () => { if (!moved) return; moved = false; on(Number(input.value), true); };
  show();
  const line = slider(el('label', { class: 'screen-line slim-row mic-' + k }, el('span', {}, name), input, out));
  line.put = (v) => { if (line.classList.contains('dragging') || moved || input.value === String(v)) return; quiet = true; input.value = String(v); input.dispatchEvent(new Event('input')); quiet = false; };
  return line;
}
function micFill(box, t) {
  const body = $('.mic-body', box), set = mic.set, s = mic.state;
  if (!set || !s) {
    if (!mic.gone) loadMic();
    if (body.dataset.sig !== 'none' || body.firstChild?.textContent !== (mic.gone || 'Reading the microphone...')) { body.dataset.sig = 'none'; body.mic = null; body.replaceChildren(el('p', { class: 'why' }, mic.gone || 'Reading the microphone...')); }
    return;
  }
  const meters = dashOption(t, 'meters') !== false, reverb = dashOption(t, 'reverb') !== false, sig = JSON.stringify([meters, reverb]);
  if (body.dataset.sig !== sig || !body.mic) {
    body.dataset.sig = sig;
    const m = body.mic = { meters: {} };
    m.key = key('Start', async () => {
      m.key.disabled = true;
      try { mic.state = await invoke(mic.state?.phase === 'off' ? 'mic_mix_start' : 'mic_mix_stop'); } catch (e) { toast(e?.message ?? e, true); }
      m.key.disabled = false;
      fillMic();
    });
    m.key.dataset.k = 'mic-key';
    // The level is for the output that is in use as it is moved.
    m.voice = micLine('monitor', 'Your voice', 'How loud you hear yourself', (v) => v + '%', (v, keep) => (keep ? micChange : micSoon)({ monitor: v }, ...(keep ? [true] : []), mic.state?.output_id || ''));
    m.duck = micLine('duck', 'Duck the music', 'How far the music goes down while you sing', dashMicDuckWords, (v, keep) => (keep ? micChange : micSoon)({ duck: dashMicDuckOf(v) }, ...(keep ? [true] : [])));
    m.mode = chooser('mic-mode', 'Played on', [['headphones', 'Headphones'], ['speakers', 'Speakers']], set.mode, (v) => { if (v !== mic.set?.mode) micChange({ mode: v }, true); })[1];
    m.reverb = reverb ? key('Reverb', () => micChange({ reverb: !mic.set?.reverb }, true)) : null;
    if (m.reverb) m.reverb.dataset.k = 'mic-reverb';
    m.amount = reverb ? micLine('reverb_amount', 'Amount of reverb', 'Amount of reverb', (v) => v + '%', (v, keep) => (keep ? micChange : micSoon)({ reverb_amount: v }, ...(keep ? [true] : []))) : null;
    const meter = (k, label) => { const fill = el('i'), text = el('b', {}, '--'), bar = el('div', { class: 'bar', 'aria-hidden': 'true' }, fill); m.meters[k] = { fill, text, bar }; return el('div', { class: 'mic-meter mic-meter-' + k }, el('span', {}, label), bar, text); };
    m.levels = meters ? el('div', { class: 'mic-meters', role: 'group', 'aria-label': 'Levels' }, meter('in', 'Voice in'), meter('down', 'Held down'), meter('duck', 'Music down'), meter('out', 'Out')) : null;
    m.line = el('p', { class: 'mic-line', role: 'status' });
    m.warn = el('div', { class: 'mic-warn', role: 'status' });
    redrawKeeping(body, () => body.replaceChildren(...[
      el('div', { class: 'mic-top' }, el('div', { class: 'chooser' }, cassette(m.key)), m.voice),
      m.warn, m.duck,
      el('div', { class: 'chooser mic-modes' }, m.mode, m.reverb ? cassette(m.reverb) : null),
      m.amount, m.levels, m.line].filter(Boolean)));
  }
  const m = body.mic, on = s.phase !== 'off';
  const words = on ? 'Stop' : 'Start', face = $('.btn-text', m.key) || m.key;
  if (face.textContent !== words) face.textContent = words;
  m.key.setAttribute('aria-pressed', String(on));
  m.key.setAttribute('aria-label', on ? 'Stop the mic mix' : 'Start the mic mix');
  m.voice.put(dashMicStands(set, s));
  m.duck.put(dashMicDuckAt(set.duck));
  for (const b of m.mode.querySelectorAll('button')) b.setAttribute('aria-pressed', String(b.dataset.k === 'mic-mode-' + set.mode));
  m.reverb?.setAttribute('aria-pressed', String(!!set.reverb));
  if (m.amount) { m.amount.hidden = !set.reverb; m.amount.put(set.reverb_amount); }
  if (m.levels) { m.levels.hidden = s.phase !== 'on'; m.meters.duck.bar.parentNode.hidden = !set.duck; }
  const line = dashMicLine(s), warns = dashMicWarns(s, set);
  if (m.line.textContent !== line) m.line.textContent = line;
  if (m.warn.dataset.sig !== JSON.stringify(warns)) { m.warn.dataset.sig = JSON.stringify(warns); m.warn.replaceChildren(...warns.map((w) => el('p', { class: 'why' }, w))); }
  box.classList.toggle('mic-on', s.phase === 'on');
}
// The levels, a few times a second while the app is told that somebody is looking.
function micLevels(l) {
  if (document.hidden) return;
  const all = dashMicMeters(l);
  for (const t of micTiles()) {
    const m = $('.mic-body', boxOf(t))?.mic;
    if (!m?.levels) continue;
    for (const [k, v] of Object.entries(all)) { const at = m.meters[k]; at.fill.style.width = (v.part * 100).toFixed(1) + '%'; at.text.textContent = v.words; at.bar.classList.toggle('high', !!v.high); }
  }
}
const micWatched = () => !document.hidden && mic.state?.phase === 'on' && micTiles().some((t) => dashOption(t, 'meters') !== false);
// Writes anew, into the menu that is open, what the mix is doing.
let micWhy = null;
function micRows(t) {
  const why = el('p', { class: 'why mic-why' });
  micWhy = () => { if (!why.isConnected) { micWhy = null; return; } why.textContent = mic.set && mic.state ? [dashMicLine(mic.state), ...dashMicWarns(mic.state, mic.set)].join(' ') : mic.gone || 'Reading the microphone...'; };
  setTimeout(() => micWhy?.());
  return [why];
}
// The key set-up menu while it is on OBS: how to draw it again, and what it was drawn from.
let obsMenu = null;
const obsMenuSig = () => JSON.stringify([obs?.link === 'open', obs?.scenes, (obs?.inputs || []).map((i) => i.name)]);
function obsHeard(state) {
  obs = state;
  if (obsMenu && menu && $('.key-obs', menu)) { if (obsMenuSig() !== obsMenu.sig) obsMenu.again(); } else obsMenu = null;
  for (const t of tilesNow()) if (t.kind === 'obs' && boxOf(t)) TILES.obs.fill(boxOf(t), t);
  drawKeys();
}
const obsWanted = () => !document.hidden && !(game && gameView) && (dashObsNeeded(tilesNow(), deck) || !!$('.key-obs', menu || document.createElement('div')));

// ---------- what plays ----------
const mediaTime = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
async function mediaPress(p, what) {
  try { media = await invoke('media_press', { id: p.id, what }); mediaAt = Date.now(); fillMedia(); } catch (e) { toast(e?.message ?? e, true); }
}
function mediaCard(p) {
  const keys = [['back', 'Back', p.can_back], ['toggle', p.playing ? 'Pause' : 'Play', p.can_toggle], ['next', 'Next', p.can_next]].map(([what, text, can]) => {
    const b = key(text, () => mediaPress(p, what), what === 'toggle' ? undefined : 'btn-ghost');
    b.dataset.k = `media-${what}-${p.id}`; b.disabled = !can;
    if (what === 'toggle') b.setAttribute('aria-pressed', String(p.playing));
    return b;
  });
  const group = cassette(keys);
  group.setAttribute('aria-label', `${p.app}: ${p.title || 'playing'}`);
  return el('div', { class: 'media-card' + (p.playing ? ' playing' : '') },
    el('div', { class: 'media-words' }, el('span', { class: 'media-app' }, p.app), el('strong', {}, p.title || (p.playing ? 'Playing' : 'Paused')), p.artist ? el('span', { class: 'media-by' }, p.album ? `${p.artist}, ${p.album}` : p.artist) : null),
    el('div', { class: 'chooser' }, group),
    p.length_s ? el('div', { class: 'media-bar' }, el('i'), el('span')) : null);
}
// A player says where it is now and then; in between, one that plays is moved along by the clock.
function mediaBar(card, p) {
  const bar = card && $('.media-bar', card);
  if (!bar || !p.length_s) return;
  const at = Math.min(p.length_s, (p.position_s || 0) + (p.playing ? (Date.now() - mediaAt) / 1000 : 0));
  bar.firstChild.style.width = `${(100 * at) / p.length_s}%`;
  bar.lastChild.textContent = `${mediaTime(at)} / ${mediaTime(p.length_s)}`;
}
// ---------- lyrics ----------
// The words of what the player in front plays, where the app has them: from its own store of
// songs found before, or looked up if the owner switched that on. The app takes the song from
// Windows itself; the page says only which player.
let lyr = { key: '', data: null };
function lyricsWant(p) {
  const key = p && p.title ? [p.id, p.title, p.artist].join('\n') : '';
  // Asked once for a song; where nothing came, once more after a minute, which costs the app
  // nothing where it already knows there is none.
  if (key === lyr.key && !(key && lyr.at && !lyr.data?.found && Date.now() - lyr.at > 60000)) return;
  lyr = { key, data: key === lyr.key ? lyr.data : null, at: 0 };
  // Not at once: a player names its new song a piece at a time, and the length comes last.
  if (key) setTimeout(() => { if (lyr.key === key) invoke('lyrics_for', { id: p.id }).then((r) => { if (lyr.key === key) { lyr.data = r; lyr.at = Date.now(); fillMedia(); lyricsWhy?.(); } }).catch(() => { if (lyr.key === key) lyr.at = Date.now(); }); }, 1500);
}
function lyricsShow(box, t, p) {
  const slot = $('.media-lyrics', box);
  if (!slot) return;
  // A tile too low for a line shows none, and so asks for none.
  if (!p || dashOption(t, 'lyrics') === false || box.clientHeight <= 150) { slot.hidden = true; return; }
  lyricsWant(p);
  const timed = p.position_s != null, { synced, lines } = dashLyricLines(lyr.data, timed), sig = JSON.stringify([lyr.key, synced, lines.length]);
  if (slot.dataset.sig !== sig) {
    slot.dataset.sig = sig; delete slot.dataset.now;
    // The words are text and nothing else, whatever they say.
    slot.replaceChildren(...lines.map((l) => el('p', {}, l.text || '\u00a0')));
    slot.classList.toggle('synced', synced);
    slot.scrollTop = 0;
  }
  slot.hidden = !lines.length;
  if (!synced || !lines.length) return;
  const at = (p.position_s || 0) + (p.playing ? (Date.now() - mediaAt) / 1000 : 0), now = dashLyricAt(lines, at * 1000 - dashLyricLate(t) * 500);
  if (slot.dataset.now === String(now)) return;
  slot.dataset.now = String(now);
  [...slot.children].forEach((c, i) => c.classList.toggle('now', i === now));
  const line = slot.children[Math.max(0, now)];
  slot.scrollTo({ top: line.offsetTop - slot.clientHeight / 2 + line.offsetHeight / 2, behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' });
}
function lyricsTick() { if (lyr.data?.found && !document.hidden) for (const t of tilesNow()) if (t.kind === 'media' && boxOf(t)) lyricsShow(boxOf(t), t, (dashOption(t, 'show') === 'one' ? media.slice(0, 1) : media)[0]); }
// Finding lyrics online is the owner's to switch on, here, where it says what is sent and to whom.
let lyricsState = null;
// Writes anew, into the menu that is open, what was done to find the words.
let lyricsWhy = null;
let lyricsStateAt = 0;
function lyricsRows(t, again, x, y) {
  // An answer that comes late draws this tile's menu again only while it is still the one open,
  // and never writes the layout: nothing in it changed.
  const mine = () => !!menu && menuOf?.id === t.id;
  const redraw = () => { if (mine()) tileMenu(tilesNow().find((n) => n.id === t.id) || t, x, y); };
  const heard = (s) => { lyricsState = s; lyricsStateAt = Date.now(); };
  // Asked anew when the menu opens, so that what it says is kept is what is kept.
  if (!lyricsState || Date.now() - lyricsStateAt > 5000) { const first = !lyricsState; lyricsStateAt = Date.now(); invoke('lyrics_state').then((s) => { const changed = first || JSON.stringify(s) !== JSON.stringify(lyricsState); heard(s); if (changed) redraw(); }).catch(() => { /* the rows stay away */ }); }
  if (!lyricsState) return [];
  const s = lyricsState, late = dashLyricLate(t);
  const anew = () => { lyr = { key: '', data: null, at: 0 }; fillMedia(); redraw(); };
  const turn = (on) => invoke('lyrics_online_set', { on }).then(() => invoke('lyrics_state')).then((n) => { heard(n); anew(); }).catch((e) => toast(e?.message ?? e, true));
  const shift = (n) => { t.options = { ...t.options, late: Math.max(-20, Math.min(20, n)) }; again(); };
  // Why there are words or none, for the song in front: said here and written down nowhere.
  const why = el('p', { class: 'why lyrics-why' });
  lyricsWhy = () => {
    if (!why.isConnected) { lyricsWhy = null; return; }
    const p = (dashOption(t, 'show') === 'one' ? media.slice(0, 1) : media)[0], box = boxOf(t);
    why.textContent = dashLyricWhy(p && lyr.key === [p.id, p.title, p.artist].join('\n') ? lyr.data : null, { playing: !!(p && p.title), off: dashOption(t, 'lyrics') === false, low: !!box && box.clientHeight <= 150, timed: p?.position_s != null });
  };
  setTimeout(() => lyricsWhy?.());
  // Looking online can be switched off, and what was found forgotten, also where the tile shows no lyrics.
  return [
    why,
    menuRow('Find lyrics online', [menuKey('On', () => turn(true), !!s.online), menuKey('Off', () => turn(false), !s.online)]),
    el('p', { class: 'why' }, `${s.sends} ${s.credit}. ${s.kept} kept on this PC.`),
    menuRow('Lyrics kept', [menuKey('Forget lyrics', () => invoke('lyrics_forget').then(() => invoke('lyrics_state')).then((n) => { heard(n); anew(); }).catch((e) => toast(e?.message ?? e, true)))]),
    dashOption(t, 'lyrics') === false ? null : menuRow('Lyrics timing', [menuKey('Earlier', () => shift(late - 1)), menuKey(dashLyricLateWords(late), () => shift(0), late === 0), menuKey('Later', () => shift(late + 1))]),
  ];
}
function fillMedia() { for (const t of tilesNow()) if (t.kind === 'media' && boxOf(t)) TILES.media.fill(boxOf(t), t); }

// ---------- the weather ----------
async function loadWeather() {
  weatherAt = Date.now();
  try { weather = await invoke('dash_weather'); } catch { return; }
  for (const t of tilesNow()) if (t.kind === 'weather' && boxOf(t)) TILES.weather.fill(boxOf(t), t);
}
// From tenths of a degree Celsius, and tenths of a metre a second.
const degrees = (tenths, t) => { const n = Math.round(dashOption(t, 'unit') === 'f' ? tenths * 0.18 + 32 : tenths / 10); return `${n < 0 ? '\u2212' : ''}${Math.abs(n)}\u00b0`; };
const windOf = (tenths, t) => { const u = dashOption(t, 'wind'); return u === 'mph' ? `${Math.round(tenths * 0.223694)} mph` : u === 'kmh' ? `${Math.round(tenths * 0.36)} km/h` : `${Math.round(tenths / 10)} m/s`; };
function weatherParts(w, town, t) {
  const why = (text) => [el('span', { class: 'pixel label' }, 'Weather'), el('p', { class: 'why' }, text)];
  if (!w) return why('Asking...');
  if (!w.agreed || !town) return why('No town yet. Hold a finger here, or right-click, and choose Find a town.');
  const place = [town.name, town.region, town.country].filter(Boolean).join(', ');
  if (town.temp == null) return [el('span', { class: 'pixel label' }, place), el('p', { class: 'why' }, town.trouble || 'There is no forecast yet.'), el('span', { class: 'wx-credit' }, w.credit)];
  const more = [town.wind != null ? `Wind ${windOf(town.wind, t)}` : '', town.chance != null ? `rain ${town.chance}%` : ''].filter(Boolean).join(', ');
  const days = dashOption(t, 'days') ? town.days.map((d) => el('div', { class: 'wx-day', title: d.words }, el('b', {}, d.name), el('span', {}, `${degrees(d.high, t)} / ${degrees(d.low, t)}`), el('small', {}, d.words))) : [];
  return [el('span', { class: 'pixel label' }, place),
    el('div', { class: 'wx-now' }, town.sky ? el('canvas', { width: town.sky.side, height: town.sky.side, 'aria-hidden': 'true' }) : null,
      el('strong', {}, degrees(town.temp, t)), el('div', { class: 'wx-words' }, el('span', {}, town.sky?.words || ''), el('small', {}, more))),
    days.length ? el('div', { class: 'wx-days' }, days) : null,
    el('span', { class: 'wx-credit' }, [town.trouble, town.old ? `Asked for at ${town.old}` : '', w.credit].filter(Boolean).join('. '))];
}

// ---------- timers ----------
// A count is this window's own: `counting` holds one for each timer tile and is kept between
// two runs, so a timer that was going still ends when it should. `opt` is the minutes the tile
// was set to when the count began. A count goes by an id of the tile's own, kept with the tile
// as its `key`, so that removing a page or another tile never hands it to a different timer.
try { counting = JSON.parse(localStorage.getItem('timers')) || {}; } catch { counting = {}; }
const timersKeep = () => { try { localStorage.setItem('timers', JSON.stringify(counting)); } catch { /* it lasts as long as the window then */ } };
const timerTiles = () => pages.flatMap((p, i) => p.tiles.filter((t) => t.kind === 'timer').map((t) => [t, i]));
// The tile's own id, given when it is first met. A count from before there were such ids, kept
// by page and tile, comes along.
function timerKey(t, p = at) {
  const taken = timerTiles().filter(([o]) => o !== t).map(([o]) => o.options?.key);
  let k = t.options?.key;
  if (typeof k === 'string' && k && !taken.includes(k)) return k;
  do { k = 'k' + Math.random().toString(36).slice(2, 10); } while (taken.includes(k) || counting[k]);
  t.options = { ...t.options, key: k };
  const old = `${p}:${t.id}`;
  if (counting[old]) { counting[k] = counting[old]; delete counting[old]; timersKeep(); }
  save();
  return k;
}
function timerOf(t, p = at) {
  const up = dashOption(t, 'counts') === 'up', opt = up ? 0 : Number(dashOption(t, 'minutes')) || 5, id = timerKey(t, p);
  let s = counting[id];
  // One that stands still follows the tile when it is set to count another way or from another number.
  if (!s || s.up !== up || (!s.at && s.opt !== opt)) s = counting[id] = { up, opt, ms: opt * 60000, at: 0 };
  return s;
}
function timersDraw() { for (const t of tilesNow()) if (t.kind === 'timer' && boxOf(t)) TILES.timer.fill(boxOf(t), t); }
function timerGo(t) {
  const s = timerOf(t), now = Date.now();
  if (s.at) { s.ms = dashTimerNow(s, now); s.at = 0; }
  else { if (s.done || (!s.up && s.ms <= 0)) { s.ms = s.opt * 60000; s.done = false; } s.at = now; }
  timersKeep(); timersDraw();
}
function timerReset(t) { delete counting[timerKey(t)]; timersKeep(); timersDraw(); }
// A minute more or less, also while it runs. Never under a minute by hand, nor over ten hours.
function timerStep(t, by) {
  const s = timerOf(t), now = Date.now(), left = dashTimerNow(s, now);
  if (s.up || (by < 0 && left <= 60000)) return;
  s.ms = Math.min(600 * 60000, Math.max(60000, left + by * 60000)); s.done = false;
  if (s.at) s.at = now;
  timersKeep(); timersDraw();
}
// Every timer is looked at, on whatever page it is: one that has run out says so, and one
// whose tile is gone is forgotten.
function timersTick() {
  const now = Date.now();
  let changed = false;
  // Each timer has its id by now, and a count that came by page and tile has moved to it.
  const all = timerTiles().map(([t, p]) => [arranging ? t.options?.key : timerKey(t, p), t, p]);
  for (const [id, s] of Object.entries(counting)) {
    const [, t, p] = all.find(([k]) => k === id) || [];
    if (!t) { if (pages.length && !arranging) { delete counting[id]; changed = true; } continue; }
    if (!s.up && s.at && now - s.at >= s.ms) {
      s.ms = 0; s.at = 0; s.done = true; changed = true;
      // Windows says so too, with its own sound, from Ace Rig's tray icon.
      if (dashOption(t, 'tell')) invoke('dash_timer_done').catch(() => {});
      toast(pages.length > 1 ? `The timer on ${pages[p].name} has run out.` : 'The timer has run out.');
    }
  }
  if (changed) timersKeep();
  timersDraw();
}

// ---------- chatting with an assistant, in its tile ----------
// The words go to a tool the person has on this PC and is signed in to (chat.rs): Ace Rig
// keeps no key. `chats` is which ways there are and the chats begun here; `chatOf` is the
// chat each tile is showing, by the tile's id.
let chats = null, chatsAsked = false;
const chatOf = new Map();
// Claude Code's own chats on this PC, as far as they have been asked for: only what the list
// shows of each, and held nowhere but here.
const found = { rows: [], next: 0, more: false, busy: false, asked: false };
async function loadFound() {
  if (found.busy) return;
  found.busy = found.asked = true;
  fillAssist();
  try { const page = await invoke('chat_found', { from: found.next }); found.rows.push(...page.chats); found.next = page.next; found.more = page.more; } catch (e) { toast(e?.message ?? e, true); found.more = false; }
  found.busy = false;
  fillAssist();
}
async function loadChats() {
  try { chats = await invoke('chat_state'); } catch { return; }
  fillAssist();
}
function chatAge(at) {
  const s = Math.max(0, Date.now() / 1000 - at);
  return s < 90 ? 'now' : s < 3600 ? Math.round(s / 60) + ' min' : s < 86400 ? Math.round(s / 3600) + ' h' : Math.round(s / 86400) + ' d';
}
// The keyboard is the dashboard's while a chat is being typed in, as for a note.
async function chatTake(box) {
  writing = true;
  try { await invoke('dash_keyboard', { on: true }); } catch { /* typing then does nothing */ }
  $('.chat-in textarea', box)?.focus();
}
function chatRest() { if (writing && !menu) { writing = false; invoke('dash_keyboard', { on: false }).catch(() => {}); } }
async function chatSay(t, which, text) {
  const view = chatOf.get(t.id);
  text = text.trim();
  if (!view || !text || view.busy) return;
  try {
    const c = await invoke('chat_say', { way: which, id: view.id, text, resume: view.id ? null : view.resume ?? null });
    Object.assign(view, { id: c.id, turns: c.turns, project: c.project, resume: null, busy: true, partial: '', error: null, draft: '' });
  } catch (e) { toast(e?.message ?? e, true); return; }
  fillAssist();
}
function chatDraw(body, t, a, way, view) {
  const typed = document.activeElement?.closest?.('.assist-body') === body;
  const log = el('div', { class: 'chat-log' },
    view.turns.map((turn) => el('div', { class: 'chat-turn' + (turn.you ? ' you' : '') }, turn.text)),
    view.busy ? (view.live = el('div', { class: 'chat-turn live' }, view.partial || '...')) : null,
    view.error ? el('p', { class: 'why' }, view.error) : null,
    view.resume && !view.turns.length ? el('p', { class: 'why' }, `This carries on \u201c${view.title}\u201d, a Claude Code chat from ${view.project}. Its earlier words are not shown here, but Claude has them. From this tile it can only talk: it has no tools.`) : null,
    !view.turns.length && way ? el('p', { class: 'why' }, way.sends) : null);
  if (view.project && view.turns.length) log.prepend(el('small', { class: 'chat-from' }, `Claude Code chat from ${view.project}`));
  const input = el('textarea', { rows: '1', maxlength: '8000', placeholder: `Say something to ${a.name}`, 'aria-label': `Say something to ${a.name}`, spellcheck: 'false', 'data-k': 'chat-input' });
  input.value = view.draft || '';
  input.addEventListener('input', () => { view.draft = input.value; });
  input.addEventListener('pointerdown', () => { if (!writing || !document.hasFocus()) chatTake(body); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); chatSay(t, a.id, input.value); }
    if (e.key === 'Escape') { input.blur(); chatRest(); }
  });
  const back = key('Chats', () => { chatRest(); chatOf.delete(t.id); loadChats(); }, 'btn-ghost');
  back.dataset.k = 'chat-back';
  const act = view.busy ? key('Stop', () => invoke('chat_stop', { id: view.id }).catch((e) => toast(e?.message ?? e, true))) : key('Send', () => chatSay(t, a.id, input.value));
  act.dataset.k = view.busy ? 'chat-stop' : 'chat-send';
  const forget = view.id && !view.busy ? key('Forget', () => invoke('chat_forget', { id: view.id }).then((s) => { chats = s; chatRest(); chatOf.delete(t.id); fillAssist(); }).catch((e) => toast(e?.message ?? e, true)), 'btn-ghost') : null;
  if (forget) { forget.dataset.k = 'chat-forget'; forget.title = 'Takes this chat off the list here'; }
  body.replaceChildren(log, el('div', { class: 'chat-in' }, input, cassette(act)), el('div', { class: 'chat-foot' }, cassette(back, forget), way?.sends ? el('small', {}, way.sends) : null));
  log.scrollTop = log.scrollHeight;
  if (typed) input.focus();
}
// More of a reply, or its end.
function chatHeard(p) {
  for (const view of chatOf.values()) {
    if (view.id !== p.id) continue;
    if (p.more) {
      view.partial = (view.partial || '') + p.more;
      if (view.live?.isConnected) { const log = view.live.parentElement, low = log.scrollHeight - log.scrollTop - log.clientHeight < 60; view.live.textContent = view.partial; if (low) log.scrollTop = log.scrollHeight; }
    }
    if (p.done) {
      view.busy = false; view.error = p.error || null;
      invoke('chat_read', { id: p.id }).then((c) => { view.turns = c.turns; }).catch(() => { if (view.partial) view.turns = [...view.turns, { you: false, text: view.partial }]; }).finally(fillAssist);
    }
  }
  if (p.done) loadChats();
}

// ---------- Claude and ChatGPT ----------
async function loadAssist() {
  assistAt = Date.now();
  try { assist = await invoke('assist_state'); } catch { return; }
  fillAssist();
}
function fillAssist() { for (const t of tilesNow()) if (t.kind === 'assist' && boxOf(t)) TILES.assist.fill(boxOf(t), t); }

// ---------- terminals ----------
// A shell runs in the core (src-tauri/src/term.rs) and belongs to its tile by the tile's own
// key, so it lives on while the dashboard is drawn anew. Its screen is kept here (term.js) and
// drawn into whichever box shows the tile now. The dashboard takes the keyboard only while a
// terminal is typed into: a press on the terminal asks for it, and a press anywhere else, or
// on another window, gives it back.
const SHELL_NAMES = { powershell: 'PowerShell', cmd: 'Command Prompt', wsl: 'WSL' };
function termKeyOf(t) {
  const taken = pages.flatMap((p) => p.tiles).filter((o) => o.kind === 'term' && o !== t).map((o) => o.options?.key);
  let k = t.options?.key;
  if (typeof k === 'string' && k && !taken.includes(k)) return k;
  do { k = 'k' + Math.random().toString(36).slice(2, 10); } while (taken.includes(k) || terms[k]);
  t.options = { ...t.options, key: k };
  save();
  return k;
}
const termTile = (key) => tilesNow().find((t) => t.kind === 'term' && t.options?.key === key);
const termSend = (key, data) => invoke('term_write', { key, data }).catch(() => {});
function termOf(key) { return terms[key] || (terms[key] = { screen: termScreen(80, 24, (r) => termSend(key, r)), alive: false, asked: false, wait: false }); }
let termPaint = 0;
function termShow(key) {
  cancelAnimationFrame(termPaint);
  termPaint = requestAnimationFrame(() => { for (const t of tilesNow()) if (t.kind === 'term' && boxOf(t) && (!key || t.options?.key === key)) termFill(boxOf(t), t); });
}
function termFill(box, t) {
  const key = termKeyOf(t), T = termOf(key), lines = $('.term-lines', box), input = $('.term-in', box);
  const px = Number(dashOption(t, 'letters')) || 14, high = Math.round(px * 1.3);
  lines.style.fontSize = px + 'px'; lines.style.lineHeight = high + 'px';
  if (!box.dataset.term) {
    box.dataset.term = key;
    // How wide a letter is, from ten of them.
    const probe = el('span', { style: 'position:absolute;visibility:hidden' }, 'WWWWWWWWWW');
    lines.append(probe);
    box.dataset.wide = String(probe.getBoundingClientRect().width / 10 || px * 0.6);
    probe.remove();
    termWire(box, t, key);
  }
  const cols = Math.max(10, Math.floor(lines.clientWidth / Number(box.dataset.wide))), rows = Math.max(2, Math.floor(lines.clientHeight / high));
  if (lines.clientWidth > 0 && (cols !== T.screen.cols || rows !== T.screen.rows)) {
    T.screen.resize(cols, rows);
    if (T.alive) invoke('term_size', { key, cols, rows }).catch(() => {});
  }
  // Whether one runs already, from before the dashboard was last opened.
  if (!T.asked && lines.clientWidth > 0) {
    T.asked = true;
    invoke('term_attach', { key, shell: dashOption(t, 'shell'), cols, rows, start: false }).then((got) => {
      if (!got) return;
      T.alive = true; T.shell = got.shell;
      T.screen = termScreen(cols, rows, (r) => termSend(key, r));
      T.screen.write(got.kept);
      termShow(key);
    }).catch(() => {});
  }
  const mine = typing === key;
  box.classList.toggle('typing', mine);
  box.classList.toggle('alive', T.alive);
  $('.label', box).textContent = SHELL_NAMES[T.alive ? T.shell : dashOption(t, 'shell')] || 'Terminal';
  $('.part', box).textContent = T.wait ? 'Starting...' : !T.alive ? 'Not running' : mine ? 'Typing' : 'Press it to type';
  if (mine && document.activeElement !== input) input.focus({ preventScroll: true });
  const sig = `${T.alive}${T.wait}`, keys = $('.term-keys', box);
  if (keys.dataset.sig !== sig) {
    keys.dataset.sig = sig;
    const send = (text, data, label) => { const b = key2(text, () => termSend(key, typeof data === 'function' ? data() : data), label); return b; };
    const key2 = (text, act, label) => { const b = window.key(text, () => { act(); if (typing === key) $('.term-in', box)?.focus({ preventScroll: true }); }, 'btn-ghost'); b.dataset.k = `term-${(label || text).toLowerCase().replace(/[^a-z0-9]+/g, '-')}-${key}`; if (label) b.setAttribute('aria-label', label); return b; };
    const start = key2('Start', () => termStart(t, key));
    start.disabled = T.wait;
    const end = key2('End', () => { invoke('term_close', { key }).catch((e) => toast(e?.message ?? e, true)); termEnded(key); });
    redrawKeeping(keys, () => keys.replaceChildren(T.alive
      ? cassette(send('Ctrl+C', '\x03'), send('Esc', '\x1b'), send('Tab', '\t'), send('\u2191', () => (T.screen.keys ? '\x1bOA' : '\x1b[A'), 'Up'), send('\u2193', () => (T.screen.keys ? '\x1bOB' : '\x1b[B'), 'Down'), send('Enter', '\r'), end)
      : cassette(start)));
  }
  termDraw(T.screen, lines, mine);
}
async function termStart(t, key) {
  const T = termOf(key);
  if (T.alive || T.wait) return;
  T.wait = true; termShow(key);
  try {
    const got = await invoke('term_attach', { key, shell: dashOption(t, 'shell'), cols: T.screen.cols, rows: T.screen.rows, start: true });
    T.alive = !!got; T.shell = got?.shell;
    T.screen = termScreen(T.screen.cols, T.screen.rows, (r) => termSend(key, r));
    if (got?.kept) T.screen.write(got.kept);
  } catch (e) { toast(e?.message ?? e, true); }
  T.wait = false;
  termShow(key);
  const box = termTile(key) && boxOf(termTile(key));
  if (T.alive && box) termType(box, key);
}
function termEnded(key) {
  const T = termOf(key);
  if (!T.alive) return;
  T.alive = false;
  T.screen.write('\r\n\x1b[0;2m[The shell has ended.]\x1b[0m');
  if (typing === key) termRest();
  termShow(key);
}
// Takes the keyboard for this terminal.
async function termType(box, key) {
  if (!termOf(key).alive) return;
  let has = false;
  try { has = await invoke('dash_keyboard', { on: true }); } catch (e) { toast(e?.message ?? e, true); return; }
  if (!has) { toast('Windows did not give the dashboard the keyboard. Press the terminal once more.', true); }
  typing = key;
  $('.term-in', box)?.focus({ preventScroll: true });
  termShow();
}
// Gives the keyboard back: the dashboard is again a window that never takes it.
function termRest() {
  if (!typing) return;
  typing = null;
  document.activeElement?.blur?.();
  invoke('dash_keyboard', { on: false }).catch(() => {});
  termShow();
}
function termWire(box, t, key) {
  const input = $('.term-in', box), screen = $('.term-screen', box);
  tap(screen, () => termType(box, key));
  input.addEventListener('keydown', (e) => {
    if (e.isComposing || typing !== key) return;
    const T = termOf(key);
    // Pasting is the browser's: the words come by the paste below.
    if (e.ctrlKey && !e.altKey && e.key.toLowerCase() === 'v') return;
    const seq = termKey(e, T.screen.keys);
    if (seq == null) return;
    // A plain letter comes by `input`, as the keyboard and its language make it.
    if (e.key.length === 1 && !e.ctrlKey && !e.altKey) return;
    e.preventDefault();
    termSend(key, seq);
  });
  input.addEventListener('input', (e) => { if (e.isComposing) return; const text = input.value; input.value = ''; if (text && typing === key) termSend(key, text.replace(/\r?\n/g, '\r')); });
  input.addEventListener('compositionend', () => { const text = input.value; input.value = ''; if (text && typing === key) termSend(key, text); });
  input.addEventListener('paste', (e) => {
    e.preventDefault();
    const text = (e.clipboardData?.getData('text') || '').replace(/\r?\n/g, '\r');
    if (text && typing === key) termSend(key, termOf(key).screen.pasting ? `\x1b[200~${text}\x1b[201~` : text);
  });
}

// ---------- notes ----------
// A touch that stayed where it began and did not last: not a swipe, a scroll or a hold.
function tap(node, act) {
  let down = null, ok = false;
  node.addEventListener('pointerdown', (e) => { down = e.button ? null : [e.clientX, e.clientY, Date.now()]; ok = false; });
  node.addEventListener('pointerup', (e) => { ok = !!down && Math.hypot(e.clientX - down[0], e.clientY - down[1]) < 10 && Date.now() - down[2] < 400; down = null; });
  node.addEventListener('click', () => { if (ok) { ok = false; act(); } });
}
function noteRows(n, ticks) {
  const why = (text) => [el('p', { class: 'why' }, text)];
  if (!n) return why('No note yet. Hold a finger here, or right-click, and choose A new note.');
  const lines = dashNoteLines(n.text);
  if (!lines.length) return why('Nothing is written here yet. Hold a finger here, or right-click, and choose This note.');
  return lines.map((l) => {
    if (!ticks) return el('div', { class: 'note-line' + (l.done ? ' done' : '') }, l.words);
    const row = el('div', { class: 'note-line tick' + (l.done ? ' done' : ''), role: 'checkbox', 'aria-checked': String(l.done), 'data-k': `note-${n.id}-${l.i}` }, el('i', { 'aria-hidden': 'true' }), el('span', {}, l.words));
    tap(row, () => invoke('notes_tick', { id: n.id, line: l.i }).then((all) => { notes = all; fillNotes(); }).catch((e) => toast(e?.message ?? e, true)));
    return row;
  });
}
function fillNotes() { for (const t of tilesNow()) if (t.kind === 'note' && boxOf(t)) TILES.note.fill(boxOf(t), t); }

// ---------- how loud ----------
// A tile is built anew only when what it shows has changed, and never under a finger: what is
// being dragged is newer than what Windows last said.
function soundFill(box, shows, rows) {
  const list = $('.sound-list', box), sig = JSON.stringify(shows);
  if (list.dataset.sig === sig) return;
  if ($('.dragging', list)) { addEventListener('slid', () => setTimeout(fillSound, 400), { once: true }); return; }
  list.dataset.sig = sig;
  redrawKeeping(list, () => list.replaceChildren(...rows()));
}
async function soundSet(id, change) {
  try { sound = await invoke('sound_set', { id, ...change }); } catch (e) { toast(e?.message ?? e, true); invoke('sound_state').then((s) => { sound = s; fillSound(); }).catch(() => {}); return; }
  fillSound();
}
// A speaker, drawn in pixels (dash.css): with a cross where its key is held down.
const muteIcon = () => el('i', { class: 'mute-icon', 'aria-hidden': 'true' });
// Where each knob was last drawn, so that a row built anew can slide from there.
const knobAt = new Map();
// One volume: the slider, with a key that mutes beside it. `id` null is the main volume.
// A muted row's knob lies at nothing and slides back to its level when the mute is lifted:
// Windows keeps the level while it is muted.
function soundRow(id, name, level, withMute, named) {
  const input = el('input', { type: 'range', 'data-ace': true, min: 0, max: 100, step: 1, 'aria-label': id ? `Volume of ${name}` : 'Volume', 'data-k': `sound-${id ?? 'main'}` });
  const rest = level.muted ? 0 : level.percent, was = knobAt.get(id ?? 'main');
  input.value = was ?? rest;
  const out = el('b');
  const show = () => { out.textContent = input.value + '%'; input.setAttribute('aria-valuetext', input.value + ' percent'); };
  let sent = String(rest), last = 0, timer = 0;
  const send = () => {
    clearTimeout(timer);
    if (input.value === sent) return;
    sent = input.value; last = Date.now();
    knobAt.set(id ?? 'main', Number(sent));
    // A knob that is moved is heard: moving it lifts the mute.
    soundSet(id, level.muted ? { percent: Number(sent), muted: false } : { percent: Number(sent) });
  };
  input.oninput = () => { show(); clearTimeout(timer); const hold = last + 80 - Date.now(); if (hold <= 0) send(); else timer = setTimeout(send, hold); };
  input.onchange = send;
  show();
  const mute = withMute ? key(muteIcon(), () => soundSet(id, { muted: !level.muted }), level.muted ? undefined : 'btn-ghost') : null;
  if (mute) { mute.dataset.k = `sound-mute-${id ?? 'main'}`; mute.setAttribute('aria-pressed', String(level.muted)); mute.setAttribute('aria-label', level.muted ? `${id ? name : 'All sound'} is muted` : `Mute ${id ? name : 'all sound'}`); mute.classList.toggle('is-muted', level.muted); }
  const line = slider(el('label', { class: 'screen-line slim-row' }, el('span', {}, name), input, out));
  knobAt.set(id ?? 'main', rest);
  // The slide: from where the knob was to where it rests now, without telling Windows anything.
  if (was != null && was !== rest) {
    const from = was, began = performance.now(), took = 320;
    const step = (now) => {
      if (!line.isConnected && now - began > 50) return;
      if (line.classList.contains('dragging')) return;
      const f = Math.min(1, (now - began) / took), eased = 1 - (1 - f) ** 3;
      input.value = String(Math.round(from + (rest - from) * eased));
      line.style.setProperty('--v', String((from + (rest - from) * eased) / 100));
      line.classList.toggle('knob-right', from + (rest - from) * eased > 50);
      show();
      if (f < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
  }
  return el('div', { class: 'sound-row' + (level.muted ? ' muted' : '') + (level.active ? ' sounding' : '') },
    named ? el('span', { class: 'sound-name' }, name) : null,
    line,
    mute ? el('div', { class: 'chooser' }, cassette(mute)) : null);
}
function fillSound() { for (const t of tilesNow()) if ((t.kind === 'volume' || t.kind === 'mixer') && boxOf(t)) TILES[t.kind].fill(boxOf(t), t); }

// ---------- the page in view ----------
const tilesNow = () => pages[at]?.tiles.filter((t) => TILES[t.kind]) || [];
// One tile over the whole page, until it is put back: by its key in the corner, Escape, its menu,
// or a turn of the page. Kept only while the dashboard runs.
let full = '';
function fullSet(id) { full = id || ''; closeMenu(); build(); }
const boxOf = (t) => $(`[data-tile="${CSS.escape(t.id)}"]`, stage);

function build() {
  menu = null; menuOf = null;
  stage.classList.toggle('gaming', !!(game && gameView));
  if (game && gameView) { stage.classList.remove('arranging'); redrawKeeping(stage, () => stage.replaceChildren(gameBox())); drawn = ''; gameFill(); return; }
  at = Math.max(0, Math.min(at, pages.length - 1));
  const p = pages[at];
  if (!p) { stage.replaceChildren(); return; }
  if (arranging || !tilesNow().some((t) => t.id === full)) full = '';
  const isFull = (t) => t.id === full;
  const grid = el('div', { class: 'dash-grid', style: `grid-template-columns:repeat(${p.columns},minmax(0,1fr));grid-template-rows:repeat(${p.rows},minmax(0,1fr))` },
    tilesNow().map((t) => el('section', { class: `dash-tile card kind-${t.kind}${t.kind === 'chart' ? ' metric' : ''}${TILES[t.kind].keys ? ' chooser' : ''}${isFull(t) ? ' full' : ''}`, 'data-tile': t.id, 'aria-label': dashTileName(t), style: isFull(t) ? 'grid-column:1 / -1;grid-row:1 / -1' : `grid-column:${t.x + 1} / span ${t.w};grid-row:${t.y + 1} / span ${t.h}` },
      TILES[t.kind].keys ? [] : TILES[t.kind].make(t))));
  grid.classList.toggle('has-full', !!full);
  if (full) { const out = key('Back', () => fullSet(''), 'btn-ghost'); out.dataset.k = 'full-out'; out.setAttribute('aria-label', 'Leave full screen'); grid.append(el('div', { class: 'full-out chooser' }, cassette(out))); }
  // Two taps on a tile's heading fill the page with it, and two more put it back.
  grid.addEventListener('dblclick', (e) => { const label = e.target.closest?.('.label'), id = label?.closest('.dash-tile')?.dataset.tile; if (id && !arranging) fullSet(full === id ? '' : id); });
  stage.classList.toggle('arranging', arranging);
  if (arranging) {
    grid.style.setProperty('--cols', p.columns); grid.style.setProperty('--rows', p.rows);
    grid.append(...tilesNow().map((t) => arrangeTile(p, t, grid)));
  }
  // Which page this is: a thin strip along the bottom edge that takes no room from the tiles.
  // It only shows. The arrows at the sides, a swipe and the menu turn the page.
  const strip = pages.length > 1 ? el('div', { class: 'dash-strip', role: 'img', 'aria-label': `Page ${at + 1} of ${pages.length}: ${p.name}` }, pages.map((_, i) => el('i', { class: i === at ? 'on' : '' }))) : null;
  stage.replaceChildren(grid, ...(arranging ? [arrangeBar(p)] : []), ...(strip ? [strip] : []), ...arrows);
  edgeShow(edge);
  glassMark();
  drawn = '';
  fill();
  drawKeys();
}

// ---------- arranging, on the dashboard itself ----------
// The menu's Arrange key starts it. Each tile then lies under a
// cover that is dragged to move it, with a corner to resize it and a key to remove it; a bar
// along the bottom adds tiles and ends it. What a tile shows is chosen on the Dashboard page.
function save() {
  clearTimeout(saving);
  saving = setTimeout(() => invoke('dash_layout', { pages }).catch((e) => toast(e, true)), 200);
}
function arrange(on) {
  arranging = on;
  build();
}
function arrangeTile(p, t, grid) {
  const place = () => `grid-column:${t.x + 1} / span ${t.w};grid-row:${t.y + 1} / span ${t.h}`;
  const grip = el('span', { class: 'grip', 'aria-hidden': 'true' });
  const gone = el('button', { type: 'button', class: 'gone', 'aria-label': `Remove ${dashTileName(t)}`, 'data-k': 'arrange-remove-' + t.id, onclick: () => { p.tiles = p.tiles.filter((x) => x !== t); save(); build(); } }, '\u00d7');
  const box = el('div', { class: 'dash-cover', 'data-k': 'arrange-' + t.id, style: place() }, el('span', { class: 'pixel label' }, dashTileName(t)), gone, grip);
  dashDrag(p, t, box, grip, grid, () => { box.style.cssText = place(); const real = boxOf(t); if (real) { real.style.gridColumn = ` / span `; real.style.gridRow = ` / span `; } }, (changed) => { if (changed) { save(); fill(); } });
  return box;
}
function arrangeBar(p) {
  const adds = cassette(DASH_ADDS.map(([kind, text, options]) => {
    const b = key(text, () => { const t = dashNewTile(p, kind, options); if (typeof t === 'string') toast(t, true); else { save(); build(); } }, 'btn-ghost');
    b.dataset.k = `arrange-add-${kind}-${options.metric || ''}`;
    return b;
  }));
  adds.setAttribute('aria-label', 'Add a tile');
  const done = key('Done', () => arrange(false));
  done.dataset.k = 'arrange-done';
  return el('div', { class: 'dash-arrange-bar' }, el('span', { class: 'pixel label' }, 'Add'), adds, cassette(done));
}

// ---------- the game's own view ----------
// While a listed game runs, this takes the place of the pages: a question about a gaming mode,
// then the mode's keys, with the graphics card's own game settings beside them. The Dashboard
// key goes back to the pages, and their menu comes back here. A mode chosen here is the game's:
// it goes off again when the game closes.
const GAME_PICTURE = /\.(saturation|brightness|contrast)$/;
function gameCard() {
  const a = gpu?.adapters?.find((x) => x.controls.some((c) => c.group === 'Games'));
  return a && { a, list: a.controls.filter((c) => c.group === 'Games' || GAME_PICTURE.test(c.id)) };
}
function pickGameMode(v) {
  const m = quick.modes, next = m.modes.find((x) => x.id === v), asked = gameAsked;
  gameAsked = true;
  if (v === (m.active || '')) { if (!asked) gameDraw(true); return; }
  if (next?.wsl === 'pause' && snap?.wsl_can_pause && snap?.wsl_running && !quick.paused?.on) { toast(`${next.name} pauses WSL. Turn it on from the tray menu, which asks first.`, true); gameDraw(true); return; }
  quickDo('game_mode', { id: v });
}
async function gpuAnswer(cmd, args) {
  try { gpu = await invoke(cmd, args); gpuWhy = ''; } catch (e) { toast(e?.message ?? e, true); }
  gameDraw();
}
function gameBox() {
  const m = quick?.modes, asking = !!m && !gameAsked && !m.active;
  const modes = !m ? reading() : chooser('game-mode', asking ? `Turn on a gaming mode for ${game}?` : 'Gaming mode', [['', asking ? 'Not now' : 'Off'], ...m.modes.map((x) => [x.id, x.name])], asking ? null : m.active || '', pickGameMode, wait || m.busy);
  const back = key('Dashboard', () => { gameView = false; build(); }, 'btn-ghost');
  back.dataset.k = 'game-back';
  const got = gameCard(), wait5 = gpu?.pending;
  const keep = wait5 ? el('div', { class: 'dash-game-keep', role: 'status' }, el('span', {}, `${wait5.label} goes back in ${wait5.seconds_left} s unless you keep it.`),
    cassette(key('Put back', () => gpuAnswer('gpu_undo'), 'btn-ghost'), key('Keep it', () => gpuAnswer('gpu_keep')))) : null;
  const settings = got
    ? controlList(got.list, { key: 'game/' + got.a.id, set: async (c, v) => { gpu = await invoke('gpu_set', { adapter: got.a.id, id: c.id, value: v }); }, run: async (c) => { gpu = await invoke('gpu_set', { adapter: got.a.id, id: c.id, value: null }); }, redraw: () => gameDraw(true) })
    : [el('p', { class: 'why' }, gpuWhy || (gpu ? 'This graphics card offers no game settings that Ace Rig can change. For now they come from AMD cards only.' : 'Asking the graphics card...'))];
  return el('div', { class: 'dash-game' },
    el('div', { class: 'dash-game-side' },
      el('span', { class: 'pixel label' }, 'Game running'), el('div', { class: 'game-name' }, game),
      el('div', { class: 'game-reads', 'data-reads': '' }),
      el('div', { class: 'game-fps', 'data-fps': '' }),
      el('div', { class: 'chooser game-mode' + (asking ? ' asking' : '') }, modes),
      cassette(back)),
    el('div', { class: 'dash-game-settings' }, keep, settings));
}
function gameFill() {
  const s = snap, box = $('[data-reads]', stage);
  if (!s || !box) return;
  // The card counts frames only for a game in exclusive full screen, and only AMD's tell.
  const fps = $('[data-fps]', stage);
  fps.classList.toggle('none', s.gpu_fps == null);
  fps.replaceChildren(...(s.gpu_fps == null ? ['No frame rate. The graphics card gives one only for a game in exclusive full screen.'] : [el('b', {}, String(Math.round(s.gpu_fps))), ' frames a second']));
  const card = cardSays(s);
  box.textContent = `Processor ${fmtPct(s.host_cpu)}` + (s.gpu_seen ? `, graphics ${fmtPct(s.gpu_load)}` + (card ? ` (${card})` : '') : '');
}
// Drawn anew when what it shows has changed, and never under a finger.
function gameDraw(now) {
  if (!(game && gameView)) return;
  const sig = JSON.stringify([gpu, gpuWhy, quick?.modes, wait, gameAsked, game]);
  if (!now && sig === gpuDrawn) return;
  if (inUse(stage)) { setTimeout(() => gameDraw(now), 700); return; }
  gpuDrawn = sig;
  const top = $('.dash-game-settings', stage)?.scrollTop || 0;
  redrawKeeping(stage, () => stage.replaceChildren(gameBox()));
  const list = $('.dash-game-settings', stage);
  if (list) list.scrollTop = top;
  gameFill();
}
async function loadGpu() {
  try { gpu = await invoke('gpu_state'); gpuWhy = ''; } catch (e) { gpuWhy = isMissing(e) ? 'This build cannot read the graphics card.' : String(e?.message ?? e); }
  gameDraw();
}
function setGame(name) {
  name = name || null;
  if (name === game) return;
  game = name; gameAsked = false;
  // Not in the middle of arranging: the view is in the dashboard's menu when that is done.
  gameView = !!name && !arranging;
  if (arranging) return;
  closeMenu();
  build();
  if (name) loadGpu();
}
// The settings are asked for again now and then, and each second while one waits to be kept.
let gameTick = 0;
setInterval(() => { if (game && gameView && (gpu?.pending || ++gameTick % 5 === 0)) loadGpu(); }, 1000);

// ---------- menus ----------
// A right-click, or a finger held still, opens a menu where it was: on a tile, what the tile
// shows, its size, and removing it; on the bare dashboard, adding a tile, the pages, and the
// way to arranging and to the Dashboard page. Every choice is a key large enough for a finger.
// `menuOf` is what the open menu is for, so it can come back when the dashboard is drawn anew.
let menu = null, menuOf = null;
// `writing` is while a note is being written in a menu: the dashboard has the keyboard then.
let writing = false;
// A layout heard while something was being typed in a menu is drawn when the menu closes.
let drawLater = false;
function closeMenu() {
  menu?.remove(); menu = null; menuOf = null;
  if (writing) { writing = false; invoke('dash_keyboard', { on: false }).catch(() => {}); }
  if (drawLater) { drawLater = false; setTimeout(() => { if (!menu) { drawn = ''; build(); } }); }
}
// A town for a weather tile, searched for here with the PC's keyboard. What is sent and to whom
// is said before a town can be chosen, and choosing one agrees to it, as on the Dock page.
async function townFind(t, x, y) {
  const input = el('input', { type: 'search', class: 'note-name', maxlength: '60', placeholder: 'Name of a town', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Search for a town' });
  const found = el('div', { class: 'town-found' });
  const pick = (town) => invoke('dash_weather_set', { add: town }).then(() => {
    closeMenu();
    t.options = { ...t.options, town: `${town.lat},${town.lon}` };
    save(); build(); loadWeather();
  }).catch((e) => toast(e?.message ?? e, true));
  let turn = 0, timer = 0;
  input.addEventListener('input', () => {
    clearTimeout(timer);
    const mine = ++turn, text = input.value.trim();
    timer = setTimeout(async () => {
      let list = [];
      try { if (text.length > 1) list = await invoke('dash_find_town', { text }); } catch (e) { toast(e?.message ?? e, true); }
      if (mine !== turn) return;
      found.replaceChildren(...(list.length ? list.map((town) => { const b = key([town.name, town.region, town.country].filter(Boolean).join(', '), () => pick(town), 'btn-ghost'); b.dataset.k = `town-${town.lat},${town.lon}`; return b; })
        : text.length > 1 ? [el('p', { class: 'why' }, 'No town of that name.')] : []));
    }, 250);
  });
  const box = el('div', { class: 'note-write' },
    el('p', { class: 'why' }, 'The forecast comes from MET Norway, the Norwegian weather service. While a weather tile is in view, Ace Rig asks it for a new one about once an hour.'),
    el('p', { class: 'why' }, 'Each time it is sent the position of the town, rounded to about a kilometre, and the name and version of Ace Rig. Like any website it also sees the internet address of this PC. MET Norway keeps a log of both. Choosing a town agrees to this.'),
    input, found);
  openMenu(x, y, 'Find a town', [box, menuRow(null, [menuKey('Cancel', closeMenu)])]);
  menuOf = null; writing = true;
  box.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMenu(); });
  const take = async () => { try { await invoke('dash_keyboard', { on: true }); } catch { /* typing then does nothing */ } input.focus(); };
  input.addEventListener('pointerdown', () => take());
  await take();
}
// A note written here: its name and its words, with the PC's keyboard. `t` is the tile, which
// takes a new note as the one it shows.
async function noteWrite(t, n, x, y) {
  const name = el('input', { type: 'text', class: 'note-name', maxlength: '24', placeholder: 'Name', 'aria-label': 'Name of the note', autocomplete: 'off' });
  const text = el('textarea', { class: 'note-text', maxlength: '2000', spellcheck: 'false', 'aria-label': 'The note', placeholder: 'A line each. A tap on a line ticks it off.' });
  name.value = n?.name || ''; text.value = n?.text || '';
  const keep = () => invoke('notes_write', { id: n?.id ?? null, name: name.value, text: text.value }).then((all) => {
    notes = all;
    closeMenu();
    if (!n) { t.options = { ...t.options, note: all[all.length - 1].id }; save(); build(); } else fillNotes();
  }).catch((e) => toast(e?.message ?? e, true));
  const box = el('div', { class: 'note-write' }, name, text);
  openMenu(x, y, n ? 'Write the note' : 'A new note', [box, menuRow(null, [menuKey('Save', keep), menuKey('Cancel', closeMenu)])]);
  menuOf = null; writing = true;
  const take = async (field) => { try { await invoke('dash_keyboard', { on: true }); } catch { /* it says so when typing does nothing */ } field.focus(); };
  // Ctrl+Enter saves, Escape leaves it.
  box.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMenu(); else if (e.key === 'Enter' && e.ctrlKey) { e.preventDefault(); keep(); } });
  for (const f of [name, text]) f.addEventListener('pointerdown', () => take(f));
  await take(text);
  text.setSelectionRange(text.value.length, text.value.length);
}
// A key of your own, set up here: its name, sign and colour, and the one thing it does. `t` is
// its tile and `k` the key, none yet for a new one. `d` is what has been chosen so far, kept
// while the menu is drawn anew for each choice. Only what is typed and chosen here is kept.
function keyWrite(t, k, x, y, d) {
  const first = !d;
  d = d || { name: k?.name || '', icon: k?.icon || '', colour: k?.colour || '', does: k?.does || 'open', what: k?.what || '', args: (k?.args || []).join('\n'), typed: k?.does === 'obs' && DASH_OBS_NAMED.some(([v]) => k.what.startsWith(v)) ? dashObsParts(k.what)[1] : '' };
  const again = () => keyWrite(t, k, x, y, d);
  const field = (tag, name, attrs) => { const f = el(tag, { 'data-k': 'key-' + name, autocomplete: 'off', spellcheck: 'false', ...attrs }); f.value = d[name]; f.addEventListener('input', () => { d[name] = f.value; }); return f; };
  const name = field('input', 'name', { type: 'text', class: 'note-name', maxlength: '24', placeholder: 'Name', 'aria-label': 'Name on the key' });
  const sign = (n) => { const b = key(n ? el('span', { class: 'key-icon' }, DASH_KEY_ICONS[n]) : 'None', () => { d.icon = n; again(); }); b.classList.add('chip-key'); b.dataset.k = 'key-icon-' + (n || 'none'); b.setAttribute('aria-label', n || 'No sign'); b.setAttribute('aria-pressed', String(d.icon === n)); return b; };
  const signs = ['', ...Object.keys(DASH_KEY_ICONS)], half = Math.ceil(signs.length / 2);
  const chip = (v) => { const b = key(el('span', { class: 'chip', style: `background:${v}` }), () => { d.colour = v; again(); }); b.classList.add('chip-key'); b.dataset.k = 'key-colour-' + v.slice(1); b.setAttribute('aria-label', v); b.setAttribute('aria-pressed', String(d.colour === v)); return b; };
  const does = DASH_KEY_DOES.find(([v]) => v === d.does) || DASH_KEY_DOES[0];
  const what = d.does === 'rig' || d.does === 'obs' ? null : field('input', 'what', { type: 'text', class: 'note-name', maxlength: '400', placeholder: does[2], 'aria-label': does[1] });
  const args = d.does === 'open' ? field('textarea', 'args', { class: 'note-text key-args', maxlength: '1600', 'aria-label': 'Arguments', placeholder: 'For a program: what to start it with, one to a line. Leave empty otherwise.' }) : null;
  const rig = d.does !== 'rig' ? [] : quick ? dashRigChoices(quick).map(([label, all]) => menuRow(label, all.map(([v, text]) => menuKey(text.replace(/^AMD Ryzen\S*\s+/i, 'Ryzen '), () => { d.what = v; again(); }, d.what === v)))) : [el('p', { class: 'why' }, 'Asking Windows...')];
  // OBS: what it always has, its scenes and sound inputs while it is open, and a name typed
  // for one of those while it is closed. Asked once here, and drawn again when OBS answers.
  let obsRows = [], typed = null;
  obsMenu = null;
  if (d.does === 'obs') {
    // Drawn again when OBS opens or closes or its lists change, and not otherwise: the page asks
    // once a second while this menu is up.
    obsMenu = { again, sig: obsMenuSig() };
    if (!d.asked) { d.asked = true; loadObs(); }
    typed = field('input', 'typed', { type: 'text', class: 'note-name', maxlength: '200', placeholder: 'A scene or sound input, by its name in OBS', 'aria-label': 'Name of a scene or sound input' });
    obsRows = [
      ...dashObsChoices(obs).map(([label, all]) => menuRow(label, all.map(([v, text]) => menuKey(text, () => { d.what = v; again(); }, d.what === v)))),
      obs?.link === 'open' ? null : el('p', { class: 'why' }, 'OBS is not answering, so its scenes and sound inputs are not listed. Type a name as OBS has it, then say what the key does with it.'),
      obs?.link === 'open' ? null : el('div', { class: 'note-write key-write' }, typed),
      obs?.link === 'open' ? null : menuRow('With that name', DASH_OBS_NAMED.map(([v, text]) => menuKey(text, () => { const n = (d.typed || '').trim(); if (!n) { toast('Type the name first.', true); return; } d.what = v + n; again(); }, !!d.what && d.what === v + (d.typed || '').trim()))),
      el('p', { class: 'why key-obs-now' }, d.what ? `This key: ${dashObsWords(d.what)}.` + (d.what.startsWith('stream:') ? ' Going live and ending the stream take a second press within four seconds.' : '') : 'Choose what the key does.'),
    ];
  }
  // A new key belongs to the tile it was made on: the app writes both at once, and the layout
  // with the key's name in it is heard from the app like any other change to it.
  const keep = () => invoke('deck_write', { key: { id: k?.id || '', name: d.name, icon: d.icon, colour: d.colour, does: d.does, what: d.what.trim().replace(/^"(.*)"$/, '$1'), args: d.does === 'open' ? dashKeyArgs(d.args) : [], single: k?.single ?? true }, tile: k ? null : t.id, page: k ? null : pageOf(t) }).then((all) => {
    deck = all;
    closeMenu();
    drawn = ''; build();
  }).catch((e) => toast(e?.message ?? e, true));
  const box = el('div', { class: 'note-write key-write' }, name, what, args);
  // Drawn anew for a choice, it keeps the keyboard it has.
  // and stays where it was scrolled to.
  const was = first ? 0 : menu?.scrollTop || 0;
  if (!first) writing = false;
  openMenu(x, y, k ? 'Set up the key' : 'A new key', [
    box,
    el('div', { class: 'dash-menu-row chooser' }, el('span', { class: 'pixel label' }, 'Sign'), cassette(signs.slice(0, half).map(sign)), cassette(signs.slice(half).map(sign))),
    el('div', { class: 'dash-menu-row chooser' }, el('span', { class: 'pixel label' }, 'Colour'), cassette([menuKey('Theme\u2019s own', () => { d.colour = ''; again(); }, !d.colour), ...DASH_KEY_COLOURS.map(chip)])),
    menuRow('Does', DASH_KEY_DOES.map(([v, text]) => menuKey(text, () => { if (d.does !== v) { d.does = v; d.what = ''; d.args = ''; } again(); }, d.does === v))),
    rig.length ? el('div', { class: 'key-rig' }, rig) : null,
    obsRows.length ? el('div', { class: 'key-rig key-obs' }, obsRows) : null,
    el('div', { class: 'dash-menu-row key-save' }, cassette([menuKey('Save', () => keep()), menuKey('Cancel', closeMenu)]))]);
  menuOf = null; writing = true;
  // Once more when its keys have their full size: until then it is too short to scroll that far.
  const mine = menu, put = () => { if (menu === mine) mine.scrollTop = was; };
  put();
  if (was) requestAnimationFrame(() => requestAnimationFrame(put));
  const take = async (f) => { try { await invoke('dash_keyboard', { on: true }); } catch { /* it says so when typing does nothing */ } f.focus(); };
  box.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMenu(); else if (e.key === 'Enter' && (e.ctrlKey || e.target !== args)) { e.preventDefault(); keep(); } });
  // Asked for at every press: the page can think it has the keyboard when Windows has taken it away.
  for (const f of [name, what, args, typed]) f?.addEventListener('pointerdown', () => take(f));
  // A name put right after its use was chosen is the name that is saved.
  typed?.addEventListener('input', () => { const use = DASH_OBS_NAMED.find(([v]) => d.what.startsWith(v)); if (!use) return; const n = typed.value.trim(); d.what = n ? use[0] + n : ''; const now = $('.key-obs-now', menu); if (now) now.textContent = d.what ? `This key: ${dashObsWords(d.what)}.` : 'Choose what the key does.'; });
  typed?.addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMenu(); else if (e.key === 'Enter') { e.preventDefault(); keep(); } });
  if (first) take(name);
}
function menuBack(of) {
  if (!of || arranging) return;
  const t = of.id && tilesNow().find((x) => x.id === of.id);
  if (t) tileMenu(t, of.x, of.y); else if (!of.id) boardMenu(of.x, of.y);
}
function openMenu(x, y, title, rows) {
  closeMenu();
  const shut = el('button', { type: 'button', class: 'gone', 'aria-label': 'Close the menu', 'data-k': 'menu-close', onclick: closeMenu }, '\u00d7');
  menu = el('div', { class: 'dash-menu', role: 'dialog', 'aria-label': title }, el('div', { class: 'dash-menu-head' }, el('span', { class: 'pixel label' }, title), shut), ...rows.filter(Boolean));
  stage.append(menu);
  // It opens away from the nearer edges, held by the corner at the pointer, so it stays on
  // the screen whatever size its keys come to.
  const room = stage.getBoundingClientRect(), s = menu.style;
  if (x < room.width / 2) s.left = Math.max(6, x) + 'px'; else { s.left = 'auto'; s.right = Math.max(6, room.right - x) + 'px'; }
  if (y < room.height / 2) s.top = Math.max(6, y) + 'px'; else { s.top = 'auto'; s.bottom = Math.max(6, room.bottom - y) + 'px'; }
  // A menu taller or wider than the room on that side is held to the edge it would have left by.
  // Once more when its keys have their full size, which they get a moment after they are made.
  const mine = menu, fit = () => {
    if (menu !== mine) return;
    const got = mine.getBoundingClientRect();
    if (got.top < 6) { s.top = '6px'; s.bottom = 'auto'; } else if (got.bottom > room.bottom - 6) { s.top = 'auto'; s.bottom = '6px'; }
    if (got.left < 6) { s.left = '6px'; s.right = 'auto'; } else if (got.right > room.right - 6) { s.left = 'auto'; s.right = '6px'; }
  };
  fit();
  requestAnimationFrame(() => requestAnimationFrame(fit));
}
// A key that shows a choice is a full key, so the chosen one lights up; one that acts is plain.
const menuKey = (text, act, on, kind) => { const b = key(text, act, kind ?? (on == null ? 'btn-ghost' : undefined)); b.dataset.k = 'menu-' + text.toLowerCase().replace(/[^a-z0-9]+/g, '-'); if (on != null) b.setAttribute('aria-pressed', String(!!on)); return b; };
const menuRow = (label, all, keys = all.filter(Boolean)) => el('div', { class: 'dash-menu-row' + (keys.some((b) => b.hasAttribute('aria-pressed')) ? ' chooser' : '') }, label ? el('span', { class: 'pixel label' }, label) : null, cassette(keys));
function tileMenu(t, x, y) {
  const p = pages[at];
  // The menu stays, drawn anew over what changed.
  const again = () => { save(); build(); tileMenu(t, x, y); };
  const set = (name, v) => { t.options = { ...t.options, [name]: v }; again(); };
  const rows = DASH_KINDS[t.kind].options.map(([name, label, type]) => {
    const now = dashOption(t, name);
    if (type === 'bool') return menuRow(label, [menuKey('On', () => set(name, true), !!now), menuKey('Off', () => set(name, false), !now)]);
    const list = type === 'hosts' ? [['', 'First watched'], ...remote.map((r) => [r.host, r.host])] : type === 'towns' ? [['', 'First on the dock'], ...(weather?.towns || []).map((x) => [x.id, x.name])] : type === 'notes' ? [['', 'The first'], ...(notes || []).map((x, i) => [x.id, x.name || `Note ${i + 1}`])] : type;
    return menuRow(label, list.map(([v, text]) => menuKey(text, () => set(name, v), String(now) === v)));
  });
  const size = (dw, dh) => () => { if (dashShift(p, t, 0, 0, dw, dh)) again(); else toast('There is no room for that here.', true); };
  // What can be written or set up from here, for the kinds that have something of the kind.
  const shown = t.kind === 'note' && notes ? notes.find((n) => n.id === dashOption(t, 'note')) || notes[0] : null;
  const page = (tab) => () => { closeMenu(); invoke('show_main', { tab }).catch((e) => toast(e?.message ?? e, true)); };
  const own = t.kind === 'note' ? menuRow('Write', [shown ? menuKey('This note', () => noteWrite(t, shown, x, y)) : null, menuKey('A new note', () => noteWrite(t, null, x, y))])
    : t.kind === 'weather' ? menuRow('Towns', [menuKey('Find a town', () => townFind(t, x, y)), ...(weather?.towns || []).filter((w) => w.own).map((w) => menuKey('Forget ' + w.name, () => invoke('dash_weather_set', { remove: w.id }).then(() => { if (dashOption(t, 'town') === w.id) { t.options = { ...t.options, town: '' }; save(); } return loadWeather(); }).then(() => { build(); tileMenu(t, x, y); }).catch((e) => toast(e?.message ?? e, true))))])
      : t.kind === 'key' ? menuRow('Key', [menuKey('Set up', () => keyWrite(t, deck.find((k) => k.id === t.options?.key), x, y))])
      : t.kind === 'micmix' ? menuRow('Set up', [menuKey('All its settings', page('switches'))])
      : t.kind === 'deck' || t.kind === 'assist' ? menuRow('Set up', [menuKey(t.kind === 'deck' ? 'Edit the keys' : 'Edit the prompts', page('dash'))]) : null;
  // How see-through this tile is: as the look has it, or an amount of its own.
  const glass = menuRow('See-through', [menuKey('As the rest', () => set('glass', ''), (t.options?.glass ?? '') === ''), ...DASH_GLASS.map(([v, text]) => menuKey(text, () => set('glass', String(v)), String(t.options?.glass ?? '') === String(v)))]);
  // What is round this tile: as the look has it, or a choice of its own.
  const edge = menuRow('Edge', [menuKey('As the rest', () => set('edge', ''), (t.options?.edge ?? '') === ''), ...DASH_EDGES.map(([v, text]) => menuKey(text, () => set('edge', v || 'line'), (t.options?.edge ?? '') === (v || 'line')))]);
  const band = look.style === 'dither' ? menuRow('Heading band', [['', 'As the rest'], ['on', 'Dithered'], ['off', 'None']].map(([v, text]) => menuKey(text, () => set('band', v), (t.options?.band ?? '') === v))) : null;
  // A key of your own has no panel for any of the three to show on.
  const panel = t.kind === 'key' ? [] : [glass, edge, band];
  openMenu(x, y, dashTileName(t), [own, ...rows, ...(t.kind === 'media' ? lyricsRows(t, again, x, y) : []), ...(t.kind === 'micmix' ? micRows(t) : []), ...panel,
    menuRow('Size', [menuKey('Narrower', size(-1, 0)), menuKey('Wider', size(1, 0)), menuKey('Shorter', size(0, -1)), menuKey('Taller', size(0, 1))]),
    menuRow(null, [menuKey(full === t.id ? 'Leave full screen' : 'Full screen', () => fullSet(full === t.id ? '' : t.id)), menuKey('Arrange', () => arrange(true)), menuKey('Remove', () => { p.tiles = p.tiles.filter((x) => x !== t); save(); build(); }, null, 'close')])]);
  menuOf = { id: t.id, x, y };
}
function boardMenu(x, y) {
  const p = pages[at];
  const add = ([kind, text, options]) => menuKey(text, () => { const t = dashNewTile(p, kind, { ...options }); if (typeof t === 'string') toast(t, true); else { save(); build(); boardMenu(x, y); } });
  openMenu(x, y, p.name, [
    menuRow('Add a chart', DASH_ADDS.filter(([k]) => k === 'chart').map(add)),
    // In rows of five, so that none runs off the side of the menu.
    ...dashRows(DASH_ADDS.filter(([k]) => k !== 'chart'), 5).map((some, i) => menuRow(i ? '\u00a0' : 'Add', some.map(add))),
    pages.length > 1 ? menuRow('Page', pages.map((pg, i) => menuKey(pg.name, () => turn(i), i === at))) : null,
    menuRow('Look', LOOKS.map(([v, text]) => menuKey(text, () => setLook({ style: v }).then(() => boardMenu(x, y)), look.style === v))),
    menuRow('Behind', BACKS.filter(([v]) => v !== 'picture' || look.picture).map(([v, text]) => menuKey(text, () => setLook({ back: v }).then(() => boardMenu(x, y)), look.back === v))),
    menuRow('Tiles', DASH_GLASS.map(([v, text]) => menuKey(text, () => setLook({ glass: v }).then(() => boardMenu(x, y)), (look.glass || 0) === v))),
    menuRow('Edges', DASH_EDGES.map(([v, text]) => menuKey(text, () => setLook({ edge: v }).then(() => boardMenu(x, y)), (look.edge || '') === v))),
    look.style === 'dither' ? menuRow('Dithered', DASH_FLATS.map(([v, text]) => menuKey(text, () => setLook({ flat: dashFlatToggle(look, v) }).then(() => boardMenu(x, y)), !(look.flat || []).includes(v)))) : null,
    look.back ? menuRow('Shade', DASH_VEIL.map(([v, text]) => menuKey(text, () => setLook({ veil: v }).then(() => boardMenu(x, y)), (look.veil || 0) === v))) : null,
    themes.length ? menuRow('Theme', themes.map((t) => menuKey(t.name, () => setLook(t.look).then(() => boardMenu(x, y)), JSON.stringify(t.look) === JSON.stringify(look)))) : null,
    menuRow(null, [menuKey('Colours', () => coloursMenu(x, y)), game ? menuKey('Game view', () => { gameView = true; build(); loadGpu(); }) : null, menuKey('Arrange', () => arrange(true)), menuKey('Dashboard page', () => { closeMenu(); invoke('show_main', { tab: 'dash' }).catch((e) => toast(e, true)); })])]);
  menuOf = { x, y };
}
function menuAt(e) {
  if (arranging || (game && gameView) || e.target.closest('.dash-menu')) return;
  const id = e.target.closest('.dash-tile')?.dataset.tile, t = tilesNow().find((x) => x.id === id);
  if (t) tileMenu(t, e.clientX, e.clientY); else boardMenu(e.clientX, e.clientY);
}
stage.addEventListener('contextmenu', (e) => { e.preventDefault(); menuAt(e); });
// The right button by itself as well, for where its click comes with no such event. The menu
// only opens anew at the same place when both come.
stage.addEventListener('pointerup', (e) => { if (e.button === 2 && e.pointerType === 'mouse') menuAt(e); });

function turn(to) {
  if (to < 0 || to >= pages.length || to === at) return;
  at = to; full = '';
  build();
}
// Touch the left or right edge of the screen, or bring the mouse to it, and an arrow comes out
// there to turn the page that way. It goes back in by itself, and there is none where there is
// no page that way. The same two keys are kept from one drawing of the page to the next, so one
// can be pressed again and again.
const EDGE = 28;
let edge = 0, edgeOff = 0, edgeOver = false, edgeArmed = false, edgeTap = null;
const arrows = [-1, 1].map((d) => {
  const k = key(el('span', { class: 'chev' }), (e) => {
    // Only a press that began on the arrow counts: not the tap that brought it out, let go over it.
    if (e.detail && !edgeArmed) return;
    edgeArmed = false; turn(at + d); edgeShow(d);
  }, 'btn-ghost');
  k.setAttribute('aria-label', d < 0 ? 'Previous page' : 'Next page');
  const box = cassette(k);
  box.classList.add('dash-edge', d < 0 ? 'left' : 'right');
  box.inert = true;
  box.addEventListener('pointerdown', () => { edgeArmed = true; });
  // A mouse resting on the arrow keeps it out.
  box.addEventListener('pointerenter', (e) => { if (e.pointerType === 'mouse') edgeOver = true; });
  box.addEventListener('pointerleave', () => { edgeOver = false; });
  return box;
});
function edgeShow(d) {
  clearTimeout(edgeOff);
  edge = d && !arranging && !(game && gameView) && pages[at + d] ? d : 0;
  arrows.forEach((a, i) => { const on = edge === (i ? 1 : -1); a.classList.toggle('out', on); a.inert = !on; });
  if (!edge) edgeOver = false;
  // Not while it is held down or the mouse is on it.
  else edgeOff = setTimeout(() => edgeShow(edgeOver || arrows.some((a) => a.querySelector(':active')) ? edge : 0), 2500);
}
const edgeOf = (e, reach) => { const r = stage.getBoundingClientRect(); return e.clientX - r.left < reach ? -1 : r.right - e.clientX < reach ? 1 : 0; };
stage.addEventListener('pointerdown', (e) => {
  edgeTap = null;
  if (e.target.closest('.dash-edge')) { edgeShow(edge); return; }
  edgeArmed = false;
  const d = edgeOf(e, EDGE);
  // A finger brings the arrow out when it lifts, if it stayed put: the start of a swipe from
  // the edge is not a call for the arrow, which would then lie under the next swipe.
  if (d && e.pointerType === 'touch') { edgeTap = [d, e.clientX, e.clientY]; if (edge !== d) edgeShow(0); }
  else if (d || edge) edgeShow(d);
}, true);
stage.addEventListener('pointerup', (e) => {
  const t = edgeTap; edgeTap = null;
  if (t && Math.hypot(e.clientX - t[1], e.clientY - t[2]) <= 12) edgeShow(t[0]);
}, true);
stage.addEventListener('pointercancel', () => { edgeTap = null; }, true);
stage.addEventListener('pointermove', (e) => {
  if (e.pointerType !== 'mouse') return;
  const d = edgeOf(e, EDGE);
  if (d) { if (d !== edge) edgeShow(d); }
  // Away from the arrow that is out: it goes back in.
  else if (edge && edgeOf(e, 140) !== edge) edgeShow(0);
});
function fill() {
  if (game && gameView) { gameFill(); return; }
  for (const t of tilesNow()) { const box = boxOf(t); if (box) TILES[t.kind].fill?.(box, t); }
}
function drawKeys() {
  if (game && gameView) { gameDraw(); return; }
  // What is being dragged is newer than what the screen last said.
  if ($('.dragging', stage)) { addEventListener('slid', () => setTimeout(drawKeys, 700), { once: true }); return; }
  const sig = JSON.stringify([quick && { ...quick, paused: !!quick.paused?.on }, wait, screens, at, deck, dashObsSig(obs)]);
  if (sig === drawn) return;
  drawn = sig;
  for (const t of tilesNow().filter((x) => TILES[x.kind].keys)) { const box = boxOf(t); if (box) redrawKeeping(box, () => box.replaceChildren(...TILES[t.kind].make(t).filter(Boolean))); }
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
// Held still for a moment instead, it opens the menu, as a right-click does, and so does a tap
// with two fingers. None of this waits for Windows' own word that a menu is wanted, which does
// not always come: the touches themselves are read.
let swipe = null, hold = 0, held = null, pair = null, downAt = 0;
// A key of your own fills its tile, so a finger held on the key is the hold on that tile, and
// the click the lifted finger would give the key is not a press.
let keyAt = null, keyHeld = 0;
const keyHold = (e) => { keyAt = null; held = null; keyHeld = Date.now(); menuAt(e); };
stage.addEventListener('click', (e) => { if (Date.now() - keyHeld < 800 && e.target.closest('.kind-key')) { keyHeld = 0; e.stopPropagation(); e.preventDefault(); } }, true);
const fingers = new Set();
stage.addEventListener('pointerdown', (e) => {
  clearTimeout(hold);
  if (menu && !e.target.closest('.dash-menu')) closeMenu();
  if (e.pointerType === 'touch') {
    fingers.add(e.pointerId);
    // A second finger: no swipe and no hold, but perhaps a tap with two.
    if (fingers.size === 2) { pair = { at: Date.now(), e: held || e }; swipe = null; held = null; return; }
  }
  downAt = Date.now();
  swipe = arranging || (game && gameView) || e.target.closest('button, input, select, label, .dash-menu, .term-screen') ? null : [e.clientX, e.clientY];
  held = swipe ? e : null;
  if (swipe) hold = setTimeout(() => { swipe = null; held = null; menuAt(e); }, 450);
  else if (!arranging && e.pointerType !== 'mouse' && e.target.closest('.kind-key button')) { keyAt = [e.clientX, e.clientY]; held = e; hold = setTimeout(() => keyHold(e), 450); }
});
stage.addEventListener('pointermove', (e) => { const from = swipe || keyAt; if (from && Math.hypot(e.clientX - from[0], e.clientY - from[1]) > 12) { clearTimeout(hold); held = null; keyAt = null; } });
stage.addEventListener('pointercancel', (e) => {
  clearTimeout(hold);
  fingers.delete(e.pointerId);
  // The browser takes a finger held still for a long press of its own and stops telling of
  // it. That is the hold. A list that starts to scroll under the finger ends the same way,
  // but sooner, and is no hold.
  const was = Date.now() - downAt > 350 ? held : null;
  swipe = null; held = null; keyAt = null;
  if (!fingers.size) pair = null;
  else if (pair) return;
  if (was && e.pointerType === 'touch') menuAt(was);
});
stage.addEventListener('pointerup', (e) => {
  clearTimeout(hold);
  fingers.delete(e.pointerId);
  held = null; keyAt = null;
  if (pair) {
    const p = pair;
    if (!fingers.size) { pair = null; if (Date.now() - p.at < 500) menuAt(p.e); }
    swipe = null;
    return;
  }
  if (!swipe) return;
  const dx = e.clientX - swipe[0], dy = e.clientY - swipe[1];
  swipe = null;
  if (Math.abs(dx) > 90 && Math.abs(dx) > 2 * Math.abs(dy)) { turn(at + (dx < 0 ? 1 : -1)); edgeShow(0); }
});

(async function init() {
  const settings = await invoke('get_settings');
  let theme = settings.theme;
  applyTheme(theme);
  applyCorners(settings.corners);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => applyTheme(theme));
  listen('settings', (e) => { theme = e.payload.theme; applyTheme(theme); applyCorners(e.payload.corners); fill(); });
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  pages = await invoke('dash_pages');
  try { look = await invoke('dash_look'); } catch { /* the look it starts with */ }
  // Once more after the app's own colour has been painted (shared.js), which is asked for first.
  invoke('colour_app').catch(() => {}).finally(() => setTimeout(applyLook, 0));
  applyLook();
  listen('dash-look', (e) => { look = e.payload; applyLook(); });
  invoke('dash_themes').then((t) => { themes = t; }).catch(() => {});
  listen('dash-themes', (e) => { themes = e.payload; });
  listen('wallpaper', () => { if (look.back === 'wallpaper') backFollow(); });
  build();
  setInterval(() => { for (const t of tilesNow()) if (t.kind === 'clock' && boxOf(t)) TILES.clock.fill(boxOf(t), t); }, 1000);
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); fill(); });
  const hosts = () => { for (const t of tilesNow()) if (t.kind === 'host' && boxOf(t)) TILES.host.fill(boxOf(t), t); };
  invoke('remote_state').then((s) => { remote = s.readings; hosts(); }).catch(() => {});
  listen('remote', (e) => { remote = e.payload; hosts(); });
  invoke('media_state').then((m) => { media = m; mediaAt = Date.now(); fillMedia(); }).catch(() => {});
  listen('media', (e) => { media = e.payload; mediaAt = Date.now(); fillMedia(); });
  setInterval(fillMedia, 1000);
  setInterval(lyricsTick, 250);
  // Escape puts a full tile back, but not while a menu is up or something in the tile is typed into.
  addEventListener('keydown', (e) => { if (e.key === 'Escape' && full && !menu && !e.target.closest?.('input, textarea, select, [contenteditable], .term, .term-lines')) fullSet(''); }, true);
  invoke('sound_state').then((s) => { sound = s; fillSound(); }).catch(() => {});
  listen('sound', (e) => { sound = e.payload; fillSound(); });
  const keysOfOurs = (k) => { deck = k; for (const t of tilesNow()) if (t.kind === 'deck' && boxOf(t)) TILES.deck.fill(boxOf(t), t); drawKeys(); };
  invoke('deck_state').then(keysOfOurs).catch(() => {});
  listen('deck', (e) => keysOfOurs(e.payload));
  invoke('notes_state').then((n) => { notes = n; fillNotes(); }).catch(() => { notes = []; fillNotes(); });
  listen('notes', (e) => { notes = e.payload; fillNotes(); });
  setInterval(timersTick, 250);
  listen('term', (e) => {
    const { key, data, end } = e.payload;
    if (end) { termEnded(key); return; }
    termOf(key).screen.write(data);
    termShow(key);
  });
  // Another window was clicked, or the dashboard was pressed outside the terminal.
  addEventListener('blur', () => setTimeout(() => { if (document.hasFocus()) return; if (typing) termRest(); else if (writing) invoke('dash_keyboard', { on: false }).catch(() => {}); }, 150));
  stage.addEventListener('pointerdown', (e) => { if (typing && e.target.closest('.dash-tile')?.dataset.term !== typing) termRest(); }, true);
  listen('assist', (e) => { assist = e.payload; assistAt = Date.now(); fillAssist(); });
  listen('chat', (e) => chatHeard(e.payload));
  setInterval(fillAssist, 5000);
  // The layout was changed on the Dashboard page.
  // While it is being arranged here, what comes back is this window's own saving.
  listen('dash', (e) => {
    if (arranging) return;
    // What is being typed in a menu is not wiped by a layout that comes meanwhile.
    if (writing && menu) { pages = e.payload; drawLater = true; return; }
    const of = menuOf; pages = e.payload; build(); menuBack(of);
  });
  addEventListener('resize', fill);
  screensDraw.on = drawKeys;
  loadScreens();
  loadQuick();
  // A mode was turned on or off somewhere else. The power mode has no such word, so it is asked.
  listen('modes', loadQuick);
  // A listed game started or closed.
  listen('game', (e) => setGame(e.payload));
  invoke('game_now').then(setGame).catch(() => {});
  setInterval(loadQuick, 15000);
  listen('obs', (e) => obsHeard(e.payload));
  listen('mic-mix', (e) => { mic.state = e.payload; if (mic.set) fillMic(); });
  listen('mic-mix-settings', (e) => { mic.set = e.payload; if (mic.state) fillMic(); });
  listen('mic-meter', (e) => micLevels(e.payload));
  setInterval(() => { if (micWatched()) invoke('mic_mix_watch').catch(() => {}); }, 2000);
  setInterval(() => { if (obsWanted()) loadObs(); }, 1000);
})();
