// Tray popup: the styled menu, or the detail view for one tray chart.
const pop = $('#pop');
let mode = 'menu';
let snap = null;
let settings = null;
let built = '';
let note = null;
// Which section of the tray menu is showing; kept while the app runs.
let menuTab = 'quick';
// The sections, in order. The WSL one is only there when WSL is installed.
const menuTabs = () => [['quick', 'Quick'], ['pc', 'This PC'], ['switches', 'Switches'], ...(hasWsl(snap) ? [['wsl', 'WSL']] : [])];
// What --popup may name: the sections, and what they were called before.
const TAB_NAMES = { quick: 'quick', pc: 'pc', charts: 'pc', switches: 'switches', wsl: 'wsl', limits: 'wsl' };
// The quick switches as Windows last reported them; read again each time the tab opens.
let board = null;
// The taskbar as the core last described it, and whether its menu was opened from the tray menu.
let bar = null;
let fromMenu = false;
// The shape that was chosen while the taskbar hides, until the question about that is answered.
let shapeAsked = null;
const barSend = taskbarSender((s) => { bar = s; shapeAsked = null; built = ''; build(); });
async function loadBar() { try { bar = await invoke('taskbar_state'); } catch (e) { toast(e, true); } built = ''; build(); }
async function openTaskbar() { fromMenu = true; mode = 'taskbar'; built = ''; await loadBar(); focusBar(); }
function closeTaskbar() { mode = 'menu'; built = ''; build(); loadBoard().then(() => $('[data-k="open-taskbar"]', pop)?.focus()); }
const focusBar = () => ($('.pop-bar [aria-pressed="true"]', pop) || $('.pop-foot button', pop))?.focus();

// The taskbar's menu: a right-click on the taskbar opens it, and so does the Switches section.
function buildTaskbar() {
  const s = bar;
  if (!s) { pop.replaceChildren(el('p', { class: 'muted' }, 'Reading the taskbar...')); return; }
  if (!s.hide) shapeAsked = null;
  const sig = 'taskbar' + fromMenu + shapeAsked + JSON.stringify(s);
  if (built === sig) return;
  built = sig;
  const on = s.status.state === 'on', c = s.config;
  const row = (k, label, opts, value, pick, disabled) => {
    const keys = opts.map(([v, t]) => {
      const b = key(t, () => pick(v));
      b.dataset.k = `${k}-${v}`; b.disabled = !!disabled;
      // Nothing is held down while the choices are not in force.
      b.setAttribute('aria-pressed', String(v === value && !disabled));
      return b;
    });
    const group = cassette(keys);
    group.setAttribute('aria-label', label);
    return el('div', { class: 'bar-row slim-row' }, el('span', { 'aria-hidden': 'true' }, label), group);
  };
  const hide = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Hide the taskbar', 'data-k': 'hide' });
  hide.checked = s.hide; hide.onchange = () => barSend.send({ hide: hide.checked });
  const why = s.waiting ? s.waiting : { off: 'Size, alignment and shape are off. Turn them on from the Taskbar page.', tripped: 'Size, alignment and shape were turned off by the guard. See the Taskbar page.', unsupported: 'Size, alignment and shape cannot be used on this PC.' }[s.status.state] || (s.hide ? 'Size and shape are set aside while the taskbar hides, because the two cannot work together.' : null);
  const ask = (v) => { shapeAsked = v; build(); if (v) $('[data-k="hide-off"]', pop)?.focus(); };
  const yes = key('Turn hiding off', () => barSend.send({ hide: false, shape: shapeAsked }));
  yes.dataset.k = 'hide-off';
  const open = (id) => invoke('open_settings', { id }).then(() => invoke('hide_popup')).catch((e) => toast(e, true));
  redrawKeeping(pop, () => pop.replaceChildren(
    el('header', {}, el('span', { class: 'pixel' }, 'Taskbar'), fromMenu ? el('button', { type: 'button', class: 'settings-link', 'data-k': 'back', onclick: closeTaskbar }, 'Back') : null),
    el('div', { class: 'ace-controls pop-limits pop-bar' },
      row('edge', 'Position', EDGES, s.edge, (v) => barSend.send({ edge: v })),
      el('label', { class: 'bar-hide' }, el('span', {}, 'Hide the taskbar'), hide),
      row('align', 'Alignment', alignNames(s.edge), c.align, (v) => barSend.send({ align: v }), !on),
      row('shape', 'Shape', SHAPES, c.look.shape, (v) => { if (!s.hide) barSend.send({ shape: v }); else if (v !== c.look.shape) ask(v); }, !on),
      row('size', 'Size', sizeNames(s.edge), c.thickness, (v) => barSend.send({ thickness: v }), !on || s.hide),
      shapeAsked ? el('div', {}, el('p', { class: 'bar-why', role: 'status' }, 'The taskbar cannot hide and be a dock at the same time. If you turn hiding on again later, it waits until you have signed out of Windows and in again.'), cassette(key('Keep hiding', () => ask(null), 'btn-ghost'), yes))
        : why ? el('p', { class: 'muted bar-why' }, why) : null),
    foot(footKey('Task Manager', openTaskManager), footKey('Windows settings', () => open('taskbar')), footKey('Taskbar page', () => invoke('show_main', { tab: 'taskbar' })))));
}

// Up and down go through the rows, left and right along a row's keys. Lists and sliders keep
// the arrow keys for themselves.
const ROWS = '.bar-row, .pop-foot, .live-tiles';
function moveInPanel(e) {
  const at = document.activeElement, step = { ArrowDown: 1, ArrowUp: -1, ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!step || at?.matches('select, input[type="range"]')) return;
  if (at?.getAttribute('role') === 'tab' && /Left|Right/.test(e.key)) return;
  e.preventDefault();
  let stops;
  if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
    stops = $$('button:not([disabled])', at?.closest(ROWS) || el('i'));
  } else {
    const group = at?.closest(ROWS);
    stops = $$(`.pop-tabs [aria-selected="true"], ${ROWS}, .bar-hide input, .slim-row > * input, .mode-line :is(input, select), .fold, .pop-switches input, .settings-link, .distro-row`, pop).filter((n) => n.offsetParent && !n.disabled)
      .map((n) => (!n.matches(ROWS) ? n : n === group ? at : $('.btn[aria-pressed="true"]:not([disabled])', n) || $('button:not([disabled])', n))).filter(Boolean);
  }
  if (stops.length) stops[(stops.indexOf(at) + step + stops.length) % stops.length].focus();
}

async function loadBoard() { try { board = await invoke('get_switches'); } catch { board = null; } built = ''; build(); }

const kv = (v, k) => el('div', { class: 'kv' }, el('b', {}, v), el('span', {}, k));
const item = (label, onclick, hint, disabled) => el('button', { type: 'button', onclick, disabled: !!disabled }, el('span', {}, label), hint ? el('small', {}, hint) : null);

// The last row of the panel: one slim line, on every tab.
const openTaskManager = () => invoke('open_task_manager').then(() => invoke('hide_popup')).catch((e) => toast(e, true));
const footKey = (label, onclick) => el('button', { type: 'button', 'data-k': 'foot-' + label, onclick }, label);
const foot = (...keys) => el('div', { class: 'pop-foot', role: 'group', 'aria-label': 'Ace Rig' }, keys);

// Memory and processor sliders with the presets, applied from here without opening the window.
let liveNote = '';
let applying = false;
function limitsPanel(s) {
  const GBs = 1024 ** 3;
  const totalGb = Math.round((s.host_mem_total || 16 * GBs) / GBs);
  const cores = s.cores || 4;
  const memMax = Math.max(2, totalGb - 2);
  const memIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: memMax, value: Math.min(Math.round(s.limit_mem_gb || totalGb / 2), memMax), 'aria-label': 'Memory limit in GB' });
  const cpuIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: cores, value: Math.min(s.limit_cpus || cores, cores), 'aria-label': 'Processor limit' });
  const memOut = el('b'), cpuOut = el('b');
  const status = el('p', { class: 'muted live-note', id: 'p-live', role: 'status' }, liveNote || (s.wsl_running ? 'Applies at once. Memory for programs started from a terminal needs a WSL restart.' : 'WSL is stopped. Changes apply when it next starts.'));
  const presets = (settings?.presets || []).map((p) => {
    const k = key(p.name, () => apply(p.memory_gb, p.processors));
    k.title = `${p.memory_gb} GB / ${p.processors} threads`;
    k.dataset.mem = p.memory_gb; k.dataset.cpu = p.processors;
    return k;
  });
  const show = () => {
    memOut.textContent = memIn.value + ' GB'; cpuOut.textContent = cpuIn.value + ' threads';
    for (const k of presets) {
      const on = k.dataset.mem === memIn.value && k.dataset.cpu === cpuIn.value;
      // The active profile is held down. Every key stays the same kind of key, so they all
      // keep the same layers; the colours for up and down are in app.css.
      k.setAttribute('aria-pressed', String(on));
    }
  };
  async function apply(m, c) {
    if (applying) return;
    applying = true;
    memIn.value = Math.min(m, memMax); cpuIn.value = Math.min(c, cores); show();
    status.textContent = 'Applying…';
    try {
      const r = await invoke('set_limits_live', { memoryGb: Number(memIn.value), processors: Number(cpuIn.value) });
      liveNote = r.message;
    } catch (e) { liveNote = String(e); }
    applying = false;
    const live = $('#p-live'); if (live) live.textContent = liveNote;
  }
  memIn.oninput = cpuIn.oninput = show;
  memIn.onchange = cpuIn.onchange = () => apply(memIn.value, cpuIn.value);
  show();
  const group = cassette(presets);
  group?.setAttribute('aria-label', 'Profile');
  return el('div', { class: 'ace-controls pop-limits' },
    el('label', { class: 'slim-row' }, el('span', {}, 'Memory'), memIn, memOut),
    el('label', { class: 'slim-row' }, el('span', {}, 'Processors'), cpuIn, cpuOut),
    group ? el('div', { class: 'bar-row slim-row' }, el('span', { 'aria-hidden': 'true' }, 'Profile'), group) : null,
    status);
}

// WSL's own history, against what it may use, and its distros.
const wslMax = { cpu: (s) => (s.limit_cpus || s.cores || 1) / (s.cores || 1), mem: (s) => (s.limit_mem_gb ? s.limit_mem_gb * GB : s.host_mem_total) || 1 };
const wslCharts = (s) => (!s.wsl_running ? null : [['cpu', 'Processor'], ['mem', 'Memory']].map(([k, title]) => el('section', { class: 'chart' },
  el('div', { class: 'chart-head' }, el('span', {}, 'WSL ' + title.toLowerCase()), el('b', { id: 'wsl-big-' + k }), el('small', { class: 'muted' }, k === 'cpu' ? `of its ${s.limit_cpus || s.cores} threads` : `of ${fmtGb(wslMax.mem(s), 0)}`)),
  el('canvas', { id: 'wsl-' + k, role: 'img', 'aria-label': `WSL ${title.toLowerCase()} history`, 'data-span': 'grow' }))));
function drawWsl(s) {
  if (!$('#wsl-cpu')) return;
  for (const k of ['cpu', 'mem']) {
    $('#wsl-big-' + k).textContent = k === 'cpu' ? fmtPct(s.wsl_cpu / wslMax.cpu(s)) : fmtGb(s.wsl_mem);
    plot($('#wsl-' + k), [{ values: history.map(METRICS[k].wsl), colour: cssVar('--accent'), fill: 0.34 }], wslMax[k](s));
  }
}
function distroRows(s) {
  const row = (id, name, state) => el('button', { type: 'button', class: 'distro-row', 'data-k': 'distro-' + id, title: 'Open Distros', onclick: () => invoke('show_main', { tab: 'distros' }) }, el('span', {}, name), el('small', { class: 'muted' }, state));
  const some = s.distros.slice(0, s.distros.length > 4 ? 3 : 4);
  return el('div', { class: 'distro-rows' }, some.map((d) => row(d.name, d.name, d.state)), s.distros.length > some.length ? row('', `${s.distros.length - some.length} more`, '') : null);
}

// This PC: every chart takes its share of the height. Disk space hardly moves, so it is a bar.
const chartHead = (k) => el('div', { class: 'chart-head' }, el('span', {}, METRICS[k].title), el('b', { id: 'pc-big-' + k }), el('small', { class: 'muted', id: 'pc-sub-' + k }));
const pcCharts = (shown) => el('div', { class: 'pop-charts', role: 'tabpanel' },
  shown.map((k) => el('section', { class: 'chart' }, chartHead(k), el('canvas', { id: 'pc-' + k, role: 'img', 'aria-label': METRICS[k].title + ' history', 'data-span': 'grow' }))),
  el('section', { class: 'chart is-disk' }, chartHead('disk'), el('div', { class: 'disk-bar', 'aria-hidden': 'true' }, el('i', { id: 'pc-disk-all' }), el('i', { class: 'w', id: 'pc-disk-wsl' }))));
function drawPc(s, shown) {
  for (const k of [...shown, 'disk']) {
    const m = METRICS[k], part = wslPart(m, s), more = k === 'net' ? m.sub(s) : k === 'gpu' ? fmtGb(s.gpu_mem) + ' in use' : unitOf(m, s);
    $('#pc-big-' + k).textContent = m.big(s);
    // WSL's share has the colour of its line, which is all the key a chart needs.
    $('#pc-sub-' + k).replaceChildren(more, ...(part ? [el('span', { class: 'w-part' }, part)] : []));
    if (k !== 'disk') drawChart($('#pc-' + k), k);
  }
  const share = (b) => (100 * b) / (s.host_disk_total || 1) + '%';
  $('#pc-disk-all').style.width = share(s.host_disk_used);
  $('#pc-disk-wsl').style.width = share(hasWsl(s) ? s.wsl_disk : 0);
}
// The screens' brightness belongs with the other display settings.
function withScreens(groups) { const part = screensPart(), at = part && groups.find((g) => $('h2', g).textContent === 'Display'); if (at) $('h2', at).after(part); return groups; }
function showTab(id) { menuTab = id; openTab(); built = ''; build(); $('.pop-tabs [aria-selected=true]', pop)?.focus(); }

function build() {
  if (mode === 'taskbar') { buildTaskbar(); return; }
  const s = snap;
  if (!s) return;
  // Redrawing would drop a slider that is being dragged. The next look at the PC draws it.
  if ($('input[type="range"]:active', pop)) return;
  if (mode === 'menu') {
    if (!menuTabs().some(([id]) => id === menuTab)) menuTab = 'quick';
    const linux = hasWsl(s), shown = ['cpu', 'mem', 'gpu', 'net'].filter((k) => !METRICS[k].seen || METRICS[k].seen(s));
    const sig = 'menu' + menuTab + JSON.stringify(menuTab === 'switches' ? [board, screensSig()] : 0) + (menuTab === 'quick' || menuTab === 'wsl' ? quickSig() + runningDistros(s).map((d) => d.name) + (s.wsl_running ? fmtGb(s.wsl_mem, 0) : '') : '') + linux + s.wsl_running + runningDistros(s).length + s.distros.length + s.limit_mem_gb + s.limit_cpus + s.distros.map((d) => d.name + d.state) + shown + JSON.stringify(settings?.presets);
    if (built !== sig) {
      built = sig;
      const tab = (id, label) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(menuTab === id), tabindex: menuTab === id ? 0 : -1, 'data-k': 'tab-' + id, onclick: () => showTab(id) }, label);
      const body = menuTab === 'quick' ? quickPanel(s) : menuTab === 'pc' ? pcCharts(shown)
        : menuTab === 'switches'
          ? el('div', { class: 'ace-controls pop-switches', role: 'tabpanel' }, board ? withScreens(switchRows(board, (b) => { board = b; built = ''; build(); }, true, openTaskbar)) : el('p', { class: 'muted' }, 'Reading Windows settings...'))
          : el('div', { class: 'pop-wsl', role: 'tabpanel' }, limitsPanel(s), el('div', { class: 'ace-controls pop-limits pop-quick' }, linuxPart(s, quick)), wslCharts(s), distroRows(s));
      body.classList.add('pop-body');
      // The same place in the list, unless another tab was opened.
      const old = $('.pop-body', pop), top = old?.dataset.tab === menuTab ? old.scrollTop : 0;
      body.dataset.tab = menuTab;
      redrawKeeping(pop, () => pop.replaceChildren(
        el('header', {}, wordmark(), el('span', { class: 'muted', id: 'p-state' })),
        el('div', { class: 'pop-tabs', role: 'tablist', 'aria-label': 'Tray menu sections' }, menuTabs().map(([id, label]) => tab(id, label))),
        body,
        foot(footKey('Open Ace Rig', () => invoke('show_main', { tab: 'overview' })), footKey('Task Manager', openTaskManager), footKey('Options', () => invoke('show_main', { tab: 'options' })), footKey('Quit', () => invoke('quit')))));
      body.scrollTop = top;
    }
    $('#p-state').textContent = !linux ? '' : s.wsl_running ? `WSL ${fmtGb(s.wsl_mem)}` : 'WSL stopped';
    if (menuTab === 'pc') drawPc(s, shown);
    if (menuTab === 'quick') drawTiles(s);
    if (menuTab === 'wsl') drawWsl(s);
    return;
  }
  if (mode === 'game') {
    const n = note;
    if (!n) return;
    const sig = 'game' + JSON.stringify(n);
    if (built === sig) return;
    built = sig;
    const answer = (choice) => invoke('game_choice', { choice });
    if (n.kind === 'ask') {
      pop.replaceChildren(
        el('header', {}, wordmark(), el('span', { class: 'muted' }, 'Game started')),
        el('div', { class: 'game-msg' },
          el('p', {}, el('b', {}, n.game), ` has started and WSL is running, using ${n.used_gb.toFixed(1)} GB (limit ${n.limit}).`),
          el('p', { class: 'muted' }, 'Capping squeezes the memory of WSL services and keeps everything running, but does not touch programs started from a terminal. Shutting down or restarting stops what is running inside. Either way it is put back when the game closes.')),
        el('div', { class: 'menu', role: 'menu' },
          item(`Cap services at ${n.low_gb} GB now`, () => answer('live'), 'no restart'),
          item('Shut down WSL', () => answer('shutdown'), 'frees it all'),
          item(`Limit to ${n.low_gb} GB`, () => answer('lower'), 'restarts WSL'),
          item('Leave it', () => answer('leave'), 'Esc')));
      $$('.menu button', pop).pop()?.focus();
    } else {
      pop.replaceChildren(
        el('header', {}, wordmark(), el('span', { class: 'muted' }, 'Game closed')),
        el('div', { class: 'game-msg' },
          el('p', {}, el('b', {}, n.game), ` has closed. The WSL limit is back to ${n.limit}` + (n.wsl_running ? '. Restart WSL to apply it.' : '.'))),
        el('div', { class: 'menu', role: 'menu' }, item('OK', () => answer('ok'))));
      $('.menu button', pop)?.focus();
    }
    return;
  }
  const m = METRICS[mode];
  const linux = hasWsl(s);
  if (built !== mode + linux) {
    built = mode + linux;
    pop.replaceChildren(
      el('header', { class: 'is-detail' }, el('span', { class: 'pixel' }, m.title), el('span', { class: 'muted' }, 'This PC')),
      el('div', {}, el('span', { class: 'big', id: 'p-big' }), ' ', el('span', { class: 'muted', id: 'p-unit' })),
      el('canvas', { id: 'p-chart', role: 'img', 'aria-label': m.title + ' history', 'data-span': 'grow' }),
      legend(s, m.solo),
      el('div', { class: 'grid', id: 'p-grid' }),
      el('div', { class: 'foot' }, cassette(
        key('Overview', () => invoke('show_main', { tab: 'overview' }), 'btn-ghost'),
        linux ? key('WSL limits', () => invoke('show_main', { tab: 'limits' })) : key('Task Manager', () => invoke('open_task_manager').then(() => invoke('hide_popup')).catch((e) => toast(e, true))))));
  }
  $('#p-big').textContent = m.big(s);
  $('#p-unit').textContent = unitOf(m, s);
  drawChart($('#p-chart'), mode);
  const peak = (get) => Math.max(...history.map(get));
  $('#p-grid').replaceChildren(...(mode === 'cpu'
    ? [kv(fmtPct(peak((h) => h.host_cpu)), 'Highest lately'), kv(s.cores, 'Threads'),
      ...(linux ? [kv(fmtPct(s.wsl_cpu), 'WSL now'), kv(fmtPct(peak((h) => h.wsl_cpu)), 'WSL highest'), kv(s.limit_cpus ? s.limit_cpus + ' of ' + s.cores : 'All ' + s.cores, 'Threads WSL may use'), kv(s.wsl_running ? 'Running' : 'Stopped', 'WSL')] : [])]
    : [kv(fmtGb(s.host_mem_total - s.host_mem_used), 'Free on the PC'), kv(fmtGb(peak((h) => h.host_mem_used)), 'Highest lately'),
      ...(linux ? [kv(fmtGb(s.wsl_mem), 'WSL now'), kv(fmtGb(peak((h) => h.wsl_mem)), 'WSL highest'), kv(s.limit_mem_gb ? s.limit_mem_gb + ' GB' : 'Default', 'WSL limit'), kv(s.wsl_running ? 'Running' : 'Stopped', 'WSL')] : [])]));
}

// The tray menu dresses as an extension of the taskbar: its light or dark mode and, when
// Windows shows the accent colour on the taskbar, that colour. The game prompt keeps the
// app's own theme.
// panel.rs says how the taskbar looks now, and look.js makes colours of it that can be read.
let dressed = '';
let dressing = false;
async function matchTaskbar() {
  if (dressing) return;
  dressing = true;
  let look = null;
  try { look = await invoke('panel_look'); } catch { /* keep the app's theme */ }
  dressing = false;
  if (mode === 'game') look = { ...look, matched: false };
  const sig = JSON.stringify([look, settings?.theme]);
  if (sig === dressed) return;
  const root = document.documentElement, { theme, vars } = PanelColours.panel(look);
  // In the app's own theme it takes the app's own accent.
  if (!theme) Object.assign(vars, PanelColours.app(look?.own, isLight(settings?.theme)));
  for (const p of matchTaskbar.set || []) root.style.removeProperty(p);
  matchTaskbar.set = Object.keys(vars);
  for (const [p, v] of Object.entries(vars)) root.style.setProperty(p, v);
  applyTheme(theme || settings?.theme);
  document.body.classList.toggle('is-dock', !!look?.dock);
  document.body.classList.toggle('is-accent', !!(look?.matched && look.accent));
  document.body.classList.toggle('is-light', theme === 'light');
  dressed = sig;
  built = ''; if (snap) build();
}
// Fresh facts for the tab that is showing.
function openTab() { asking = asked = null; if (menuTab === 'switches') loadBoard(); if (menuTab === 'quick' || menuTab === 'wsl') loadQuick(); if (menuTab === 'quick' || menuTab === 'switches') loadScreens(); }
screensDraw.on = quickDraw;
(async function init() {
  settings = await invoke('get_settings');
  applyTheme(settings.theme);
  applyCorners(settings.corners);
  mode = await invoke('popup_mode');
  // --popup switches opens the menu on that section.
  if (TAB_NAMES[mode]) { menuTab = TAB_NAMES[mode]; mode = 'menu'; }
  if (mode === 'menu') openTab();
  if (mode === 'game') note = await invoke('get_game_note');
  if (mode === 'taskbar') loadBar();
  await matchTaskbar();
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  build();
  let ticks = 0;
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); build(); matchTaskbar(); if (mode === 'menu' && ++ticks % 4 === 0 && (menuTab === 'quick' || menuTab === 'wsl')) loadQuick(true); });
  listen('modes', () => loadQuick(true));
  listen('settings', async (e) => { settings = e.payload; applyCorners(settings.corners); await matchTaskbar(); built = ''; build(); });
  listen('popup-mode', async (e) => { if (TAB_NAMES[e.payload]) menuTab = TAB_NAMES[e.payload]; fromMenu = false; mode = METRICS[e.payload] || e.payload === 'game' || e.payload === 'taskbar' ? e.payload : 'menu'; if (mode === 'taskbar') { bar = null; await matchTaskbar(); await loadBar(); focusBar(); return; } if (mode === 'game') note = await invoke('get_game_note'); await matchTaskbar(); built = ''; build(); if (mode === 'game') return; if (mode === 'menu') openTab(); ($('.pop-tabs [aria-selected=true]', pop) || $('.menu button, .btn', pop))?.focus(); });
  listen('taskbar', (e) => { if (barSend.waiting()) return; bar = e.payload; if (mode === 'taskbar') build(); });
  // Test hook: the core only sends this in a dry run started with ACE_RIG_TEST_CHOICE.
  listen('game-test-choice', (e) => invoke('game_choice', { choice: e.payload }));
  addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { if (mode === 'menu' && asking) ask(null); else if (mode === 'game') invoke('game_choice', { choice: 'leave' }); else invoke('hide_popup'); }
    if (mode === 'taskbar') moveInPanel(e);
    if (mode === 'game' && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { const items = $$('.menu button', pop); const i = items.indexOf(document.activeElement); items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus(); e.preventDefault(); }
    if (mode === 'menu' && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') && document.activeElement?.getAttribute('role') === 'tab') { const order = menuTabs().map(([id]) => id); showTab(order[(order.indexOf(menuTab) + (e.key === 'ArrowRight' ? 1 : -1) + order.length) % order.length]); e.preventDefault(); }
    else if (mode === 'menu') moveInPanel(e);
  });
})();
