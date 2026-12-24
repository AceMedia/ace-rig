// Tray popup: the styled menu, or the detail view for one tray chart.
const pop = $('#pop');
let mode = 'menu';
let snap = null;
let settings = null;
let built = '';
let note = null;
// Which section of the tray menu is showing; kept while the app runs.
let menuTab = 'pc';
// The sections, in order. The WSL one is only there when WSL is installed.
const menuTabs = () => [['pc', 'This PC'], ['switches', 'Switches'], ...(hasWsl(snap) ? [['wsl', 'WSL']] : [])];
// What --popup may name: the sections, and what they were called before.
const TAB_NAMES = { pc: 'pc', charts: 'pc', switches: 'switches', wsl: 'wsl', limits: 'wsl' };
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
const focusBar = () => ($('.pop-bar [aria-pressed="true"]', pop) || $('.menu button', pop))?.focus();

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
    return el('div', { class: 'bar-row' }, el('span', { class: 'pixel muted', 'aria-hidden': 'true' }, label), group);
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
    el('div', { class: 'menu' },
      el('hr'),
      item('Task Manager', () => invoke('open_task_manager').then(() => invoke('hide_popup')).catch((e) => toast(e, true))),
      item('Windows taskbar settings', () => open('taskbar')),
      item('Ace Rig taskbar page', () => invoke('show_main', { tab: 'taskbar' })))));
}

// Up and down go through the rows, left and right along a row's keys.
function moveInTaskbar(e) {
  const at = document.activeElement, step = { ArrowDown: 1, ArrowUp: -1, ArrowRight: 1, ArrowLeft: -1 }[e.key];
  if (!step) return;
  e.preventDefault();
  let stops;
  if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
    stops = $$('.btn:not([disabled])', at?.closest('.bar-row') || el('i'));
  } else {
    const group = at?.closest('.bar-row');
    stops = [...$$('.bar-row, .bar-hide input, .menu button', pop)].map((n) => (!n.matches('.bar-row') ? n : n === group ? at : $('.btn[aria-pressed="true"]:not([disabled])', n) || $('.btn:not([disabled])', n))).filter(Boolean);
  }
  if (stops.length) stops[(stops.indexOf(at) + step + stops.length) % stops.length].focus();
}

async function loadBoard() { try { board = await invoke('get_switches'); } catch { board = null; } built = ''; build(); }

// What a shutdown stops, beside the item that does it.
const stops = (s) => { const n = runningDistros(s).length; return n ? `stops ${n} ${n === 1 ? 'distro' : 'distros'}` : ''; };
const kv = (v, k) => el('div', { class: 'kv' }, el('b', {}, v), el('span', {}, k));
const item = (label, onclick, hint, disabled) => el('button', { type: 'button', onclick, disabled: !!disabled }, el('span', {}, label), hint ? el('small', {}, hint) : null);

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
  const status = el('p', { class: 'muted live-note', id: 'p-live', role: 'status' }, liveNote || (s.wsl_running ? 'Changes apply to the running WSL at once where they can.' : 'WSL is stopped. Changes apply when it next starts.'));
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
  return el('div', { class: 'ace-controls pop-limits' },
    el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Memory'), memOut), memIn,
    el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Processors'), cpuOut), cpuIn,
    presets.length ? cassette(presets) : null,
    status);
}

function build() {
  if (mode === 'taskbar') { buildTaskbar(); return; }
  const s = snap;
  if (!s) return;
  if (mode === 'menu') {
    if (!menuTabs().some(([id]) => id === menuTab)) menuTab = 'pc';
    const linux = hasWsl(s), shown = ['cpu', 'mem', 'gpu', 'net'].filter((k) => !METRICS[k].seen || METRICS[k].seen(s));
    const sig = 'menu' + menuTab + JSON.stringify(menuTab === 'switches' ? board : 0) + linux + s.wsl_running + runningDistros(s).length + s.distros.length + s.limit_mem_gb + s.limit_cpus + shown + JSON.stringify(settings?.presets);
    if (built !== sig) {
      built = sig;
      const tab = (id, label) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(menuTab === id), tabindex: menuTab === id ? 0 : -1, onclick: () => { menuTab = id; if (id === 'switches') loadBoard(); built = ''; build(); $('.pop-tabs [aria-selected=true]', pop)?.focus(); } }, label);
      const body = menuTab === 'pc'
        ? el('div', { class: 'pop-charts', role: 'tabpanel' },
          ...shown.map((k) => el('section', {},
            el('div', { class: 'chart-head' }, el('span', { class: 'pixel muted' }, METRICS[k].title), el('b', { id: 'pc-big-' + k }), el('small', { class: 'muted', id: 'pc-sub-' + k })),
            el('canvas', { id: 'pc-' + k, role: 'img', 'aria-label': METRICS[k].title + ' history' }))),
          linux ? legend(s) : null)
        : menuTab === 'switches'
          ? el('div', { class: 'ace-controls pop-switches', role: 'tabpanel' }, board ? switchRows(board, (b) => { board = b; built = ''; build(); }, true, openTaskbar) : el('p', { class: 'muted' }, 'Reading Windows settings...'))
          : el('div', { role: 'tabpanel' }, limitsPanel(s), el('div', { class: 'menu' },
            s.wsl_running
              ? item('Shut down WSL', () => { invoke('hide_popup'); invoke('wsl_shutdown'); }, stops(s))
              : item('Start WSL', () => { invoke('hide_popup'); invoke('wsl_start'); }),
            item('Distros', () => invoke('show_main', { tab: 'distros' }), s.distros.length + ' registered')));
      pop.replaceChildren(
        el('header', {}, wordmark(), el('span', { class: 'muted', id: 'p-state' })),
        el('div', { class: 'pop-tabs', role: 'tablist', 'aria-label': 'Tray menu sections' }, menuTabs().map(([id, label]) => tab(id, label))),
        body,
        el('div', { class: 'menu', role: 'menu' },
          el('hr'),
          item('Open Ace Rig', () => invoke('show_main', { tab: 'overview' })),
          item('Task Manager', () => invoke('open_task_manager').then(() => invoke('hide_popup')).catch((e) => toast(e, true))),
          item('Options', () => invoke('show_main', { tab: 'options' })),
          item('Quit', () => invoke('quit'))));
    }
    $('#p-state').textContent = !linux ? '' : s.wsl_running ? `WSL ${fmtGb(s.wsl_mem)}` : 'WSL stopped';
    if (menuTab === 'pc') {
      for (const k of shown) {
        const m = METRICS[k];
        $('#pc-big-' + k).textContent = m.big(s);
        // WSL's share says more than the free space, when there is one.
        $('#pc-sub-' + k).textContent = wslPart(m, s) || (k === 'net' ? m.sub(s) : k === 'gpu' ? fmtGb(s.gpu_mem) + ' in use' : unitOf(m, s));
        drawChart($('#pc-' + k), k);
      }
    }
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
          el('p', { class: 'muted' }, 'Capping keeps everything in WSL running and squeezes its memory. Shutting down or restarting stops what is running inside. Either way it is put back when the game closes.')),
        el('div', { class: 'menu', role: 'menu' },
          item(`Cap at ${n.low_gb} GB now`, () => answer('live'), 'no restart'),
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
      el('header', {}, el('span', { class: 'pixel' }, m.title), el('span', { class: 'muted' }, 'This PC')),
      el('div', {}, el('span', { class: 'big', id: 'p-big' }), ' ', el('span', { class: 'muted', id: 'p-unit' })),
      el('canvas', { id: 'p-chart', 'aria-label': m.title + ' history' }),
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
// The colours the controls use, worked out from the taskbar's colour so that keys, switches,
// sliders, hovers and the active tab all sit in the same family as the taskbar.
const PALETTE = ['--bg', '--bg-2', '--bg-3', '--below', '--accent', '--accent-text', '--on-accent', '--hairline', '--muted'];
function paletteFrom(hex) {
  const n = parseInt(hex.slice(1), 16), rgb = [n >> 16 & 255, n >> 8 & 255, n & 255];
  const mix = (to, k) => '#' + rgb.map((v) => Math.round(v + (to - v) * k).toString(16).padStart(2, '0')).join('');
  // The accent keeps the taskbar's hue, pushed bright enough to read on it.
  const [r, g, b] = rgb.map((v) => v / 255), max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
  const hue = d === 0 ? 0 : max === r ? ((g - b) / d + 6) % 6 * 60 : max === g ? ((b - r) / d + 2) * 60 : ((r - g) / d + 4) * 60;
  const sat = d === 0 ? 0 : Math.max(78, Math.round(d / (1 - Math.abs(max + min - 1)) * 100));
  return {
    '--bg': hex, '--bg-2': mix(255, 0.07), '--bg-3': mix(255, 0.16), '--below': mix(0, 0.42),
    '--accent': `hsl(${hue.toFixed(0)} ${sat}% 74%)`, '--accent-text': `hsl(${hue.toFixed(0)} ${sat}% 84%)`, '--on-accent': mix(0, 0.72),
    '--hairline': 'rgb(255 255 255 / 20%)', '--muted': 'rgb(255 255 255 / 72%)',
  };
}

async function matchTaskbar() {
  const root = document.documentElement;
  const plain = () => PALETTE.forEach((p) => root.style.removeProperty(p));
  if (mode === 'game' || settings?.match_taskbar === false) { plain(); root.style.removeProperty('--taskbar'); document.body.classList.remove('on-accent'); applyTheme(settings.theme); return; }
  let look = null;
  try { look = await invoke('taskbar_look'); } catch { /* keep the app theme */ }
  if (!look) { applyTheme(settings.theme); return; }
  applyTheme(look.accent ? 'dark' : look.light ? 'light' : 'dark');
  root.style.setProperty('--taskbar', look.accent || (look.light ? '#f3f3f3' : '#1c1c1c'));
  document.body.classList.toggle('on-accent', !!look.accent);
  plain();
  if (look.accent) for (const [p, v] of Object.entries(paletteFrom(look.accent))) root.style.setProperty(p, v);
  built = ''; if (typeof build === 'function' && snap) build();
}

(async function init() {
  settings = await invoke('get_settings');
  applyTheme(settings.theme);
  mode = await invoke('popup_mode');
  // --popup switches opens the menu on that section.
  if (TAB_NAMES[mode]) { menuTab = TAB_NAMES[mode]; mode = 'menu'; if (menuTab === 'switches') loadBoard(); }
  if (mode === 'game') note = await invoke('get_game_note');
  if (mode === 'taskbar') loadBar();
  await matchTaskbar();
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  build();
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); build(); });
  listen('settings', async (e) => { settings = e.payload; await matchTaskbar(); built = ''; build(); });
  listen('popup-mode', async (e) => { if (TAB_NAMES[e.payload]) menuTab = TAB_NAMES[e.payload]; if (menuTab === 'switches') loadBoard(); fromMenu = false; mode = METRICS[e.payload] || e.payload === 'game' || e.payload === 'taskbar' ? e.payload : 'menu'; if (mode === 'taskbar') { bar = null; await matchTaskbar(); await loadBar(); focusBar(); return; } if (mode === 'game') note = await invoke('get_game_note'); await matchTaskbar(); built = ''; build(); if (mode === 'game') return; const f = $('.menu button, .btn', pop); if (f) f.focus(); });
  listen('taskbar', (e) => { if (barSend.waiting()) return; bar = e.payload; if (mode === 'taskbar') build(); });
  // Test hook: the core only sends this in a dry run started with ACE_RIG_TEST_CHOICE.
  listen('game-test-choice', (e) => invoke('game_choice', { choice: e.payload }));
  addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { if (mode === 'game') invoke('game_choice', { choice: 'leave' }); else invoke('hide_popup'); }
    if (mode === 'taskbar') moveInTaskbar(e);
    if (mode === 'game' && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { const items = $$('.menu button', pop); const i = items.indexOf(document.activeElement); items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus(); e.preventDefault(); }
    if (mode === 'menu' && (e.key === 'ArrowLeft' || e.key === 'ArrowRight') && document.activeElement?.getAttribute('role') === 'tab') { { const order = menuTabs().map(([id]) => id); menuTab = order[(order.indexOf(menuTab) + (e.key === 'ArrowRight' ? 1 : -1) + order.length) % order.length]; if (menuTab === 'switches') loadBoard(); } built = ''; build(); $('.pop-tabs [aria-selected=true]', pop)?.focus(); e.preventDefault(); }
    if (mode === 'menu' && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      const items = $$('.menu button:not([disabled])', pop);
      const i = items.indexOf(document.activeElement);
      items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
      e.preventDefault();
    }
  });
})();
