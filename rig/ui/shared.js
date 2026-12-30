// Helpers shared by the main window and the tray popup.
const T = window.__TAURI__;
const invoke = T.core.invoke;
const listen = T.event.listen;
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];

const GB = 1073741824;
const fmtGb = (b, d = 1) => (b / GB).toFixed(d) + ' GB';
const fmtPct = (f) => Math.round(f * 100) + '%';
function fmtRate(bps) {
  if (bps >= 1048576) return (bps / 1048576).toFixed(1) + ' MB/s';
  if (bps >= 1024) return (bps / 1024).toFixed(0) + ' KB/s';
  return Math.round(bps) + ' B/s';
}
function el(tag, attrs = {}, ...kids) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (k === 'class') n.className = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else if (v !== false && v != null) n.setAttribute(k, v === true ? '' : v);
  }
  for (const kid of kids.flat()) if (kid != null) n.append(kid);
  return n;
}

// Keys are plain buttons marked data-ace; the Ace Controls app kit (ace-app.js) adds the
// layers when they reach the page. cls takes 'btn-ghost' for a quiet key, 'close' for a red one.
function key(label, onclick, cls = '') {
  const names = cls.split(/\s+/).filter(Boolean);
  const ghost = names.includes('btn-ghost');
  const rest = names.filter((n) => n !== 'btn-ghost').join(' ');
  return el('button', { 'data-ace': ghost ? 'small ghost' : 'small', class: rest || null, type: 'button', onclick }, label);
}
const isLight = (theme) => theme === 'light' || (theme !== 'dark' && matchMedia('(prefers-color-scheme: light)').matches);
function applyTheme(theme) {
  const light = isLight(theme);
  const mode = light ? 'light' : 'dark';
  document.documentElement.dataset.theme = mode;
  window.AceControls?.app?.setTheme(mode);
  followAccent();
}
// Round corners, or squircles: app.css has the one rule that reads this.
function applyCorners(corners) {
  if (corners === 'squircle') document.documentElement.dataset.corners = corners; else delete document.documentElement.dataset.corners;
}
// The accent chosen for Ace Rig, on top of the theme. The core knows it as a colour, whatever
// it follows. The tray menu does the same with what panel.rs says, so it is left alone here.
function paintAccent(colour) {
  const root = document.documentElement, vars = PanelColours.app(colour, root.dataset.theme === 'light');
  for (const p of ['--accent', '--accent-text', '--on-accent', '--key-mix']) if (vars[p]) root.style.setProperty(p, vars[p]); else root.style.removeProperty(p);
  window.AceControls?.app?.setAccent(vars['--accent'] || null);
}
function followAccent() {
  if (document.body.classList.contains('popup')) return;
  invoke('colour_app').then(paintAccent).catch(() => {});
}
const cssVar = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

// Quick switches, shared by the main window's page and the tray menu's tab. `onBoard` gets
// the fresh board after every change. `compact` leaves out the help text. `onTaskbar` opens
// the taskbar's own controls.
function switchRows(board, onBoard, compact, onTaskbar) {
  const groups = [];
  for (const g of [...board.switches, ...board.links].map((x) => x.group)) if (!groups.includes(g)) groups.push(g);
  return groups.map((g) => {
    const toggles = board.switches.filter((s) => s.group === g).map((s) => {
      const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': s.label, 'data-k': 'switch-' + s.id });
      input.checked = s.on;
      input.onchange = async () => {
        input.disabled = true;
        try { onBoard(await invoke('set_switch', { id: s.id, on: input.checked })); }
        catch (e) { input.checked = !input.checked; input.disabled = false; toast(e, true); }
      };
      return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, s.label), compact ? null : el('div', { class: 'help' }, s.help)), el('label', {}, input));
    });
    const links = board.links.filter((l) => l.group === g).map((l) =>
      el('button', { type: 'button', class: 'settings-link', title: 'Opens this page in Windows Settings', onclick: () => invoke('open_settings', { id: l.id }).catch((e) => toast(e, true)) }, el('span', {}, l.label), el('small', {}, 'Settings')));
    if (g === 'Appearance' && onTaskbar) links.unshift(el('button', { type: 'button', class: 'settings-link', 'data-k': 'open-taskbar', onclick: onTaskbar }, el('span', {}, 'Taskbar controls'), el('small', {}, 'Ace Rig')));
    return el('section', { class: 'switch-group' }, el('h2', { class: 'group' }, g), el('div', { class: compact ? 'switch-list' : 'card switch-list' }, toggles, links.length ? el('div', { class: 'settings-links' }, links) : null));
  });
}

// History of snapshots, newest last.
const HISTORY = 120;
const history = [];
function pushSnap(s) { s.at = Date.now(); history.push(s); if (history.length > HISTORY) history.shift(); }

// Whether WSL is set up here. Until the core has looked, the pages keep room for it.
const hasWsl = (s) => s?.wsl_installed !== false;
const runningDistros = (s) => (s?.distros || []).filter((d) => d.state === 'Running');

// Each metric is the whole PC's. `part` is WSL's share of it, in words.
const METRICS = {
  cpu: {
    title: 'Processor', max: () => 1, fmt: fmtPct,
    host: (s) => s.host_cpu, wsl: (s) => s.wsl_cpu,
    big: (s) => fmtPct(s.host_cpu), unit: 'in use',
    sub: (s) => s.cores + ' threads',
  },
  mem: {
    title: 'Memory', max: (s) => s.host_mem_total || 1, fmt: fmtGb,
    host: (s) => s.host_mem_used, wsl: (s) => s.wsl_mem,
    big: (s) => fmtGb(s.host_mem_used), unit: (s) => 'of ' + fmtGb(s.host_mem_total, 0),
    sub: (s) => fmtGb(s.host_mem_total - s.host_mem_used) + ' free',
  },
  gpu: {
    title: 'Graphics', max: () => 1, fmt: fmtPct, solo: true, seen: (s) => s.gpu_seen,
    host: (s) => s.gpu_load, wsl: () => 0,
    big: (s) => fmtPct(s.gpu_load), unit: 'busiest card',
    sub: (s) => fmtGb(s.gpu_mem) + ' of graphics memory in use',
  },
  disk: {
    title: 'Disk', max: (s) => s.host_disk_total || 1, fmt: (b) => fmtGb(b, 0),
    host: (s) => s.host_disk_used, wsl: (s) => s.wsl_disk,
    big: (s) => fmtGb(s.host_disk_used, 0), unit: (s) => 'of ' + fmtGb(s.host_disk_total, 0),
    sub: (s) => fmtGb(s.host_disk_total - s.host_disk_used, 0) + ' free on the Windows drive',
  },
  net: {
    title: 'Network', max: () => Math.max(65536, ...history.map((h) => Math.max(h.host_net_rx + h.host_net_tx, h.wsl_net_rx + h.wsl_net_tx))), fmt: fmtRate,
    host: (s) => s.host_net_rx + s.host_net_tx, wsl: (s) => s.wsl_net_rx + s.wsl_net_tx,
    big: (s) => fmtRate(s.host_net_rx + s.host_net_tx), unit: 'in and out',
    sub: (s) => fmtRate(s.host_net_rx) + ' down, ' + fmtRate(s.host_net_tx) + ' up',
  },
};
const unitOf = (m, s) => (typeof m.unit === 'function' ? m.unit(s) : m.unit);
// WSL's part of a metric while it runs, or its disks at any time. Empty when there is none.
const wslPart = (m, s) => (m.solo || !hasWsl(s) || (!s.wsl_running && m !== METRICS.disk) ? '' : 'WSL ' + m.fmt(m.wsl(s)));

// The key to a chart: only needed where WSL's share is drawn as well.
function legend(s, solo) {
  return el('div', { class: 'legend' }, solo || !hasWsl(s) ? null : [el('span', {}, el('i', {}), 'Whole PC'), el('span', {}, el('i', { class: 'w' }), 'WSL')]);
}

// A canvas with a readout that follows the pointer.
function chartBox(attrs) {
  const canvas = el('canvas', { role: 'img', ...attrs }), tip = el('span', { class: 'chart-tip', hidden: true });
  canvas.onpointermove = (e) => { canvas.at = e.offsetX; canvas.redraw?.(); };
  canvas.onpointerleave = () => { canvas.at = null; tip.hidden = true; canvas.redraw?.(); };
  return el('div', { class: 'plot' }, canvas, tip);
}

// Lines over time, newest on the right. Each line is { values, colour, fill }; a null value
// leaves a gap. `words(i)` says what a sample was, for the readout.
// On the dashboard's dithered look a chart is filled with an ordered dither, never a blend:
// a 4 by 4 Bayer matrix in cells of two pixels, with `level` of its 16 points drawn.
const PLOT_BAYER = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
function plotDither(c, colour, level) {
  const tile = document.createElement('canvas');
  tile.width = tile.height = 8;
  const p = tile.getContext('2d');
  p.fillStyle = colour;
  PLOT_BAYER.forEach((v, i) => { if (v < level) p.fillRect((i % 4) * 2, Math.floor(i / 4) * 2, 2, 2); });
  return c.createPattern(tile, 'repeat');
}
function plot(canvas, lines, max, words) {
  canvas.redraw = () => plot(canvas, lines, max, words);
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
  const c = canvas.getContext('2d');
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.clearRect(0, 0, w, h);
  c.strokeStyle = cssVar('--hairline'); c.lineWidth = 1;
  // The lines across are at the heights the numbers of the scale stand for.
  const high = (f) => h - 2 - f * (h - 6);
  if (canvas.dataset.grid !== 'off') for (let i = 1; i < 4; i++) { const y = Math.round(canvas.scale ? high(i / 4) : (h * i) / 4) + 0.5; c.beginPath(); c.moveTo(0, y); c.lineTo(w, y); c.stroke(); }
  const n = lines[0].values.length;
  if (!n) return;
  // In the tray panel a short history takes the whole width: the span grows as it fills up.
  const span = canvas.dataset.span === 'grow' ? Math.min(HISTORY, Math.max(15, n)) : HISTORY;
  const step = w / (span - 1);
  const x = (i) => w - (n - 1 - i) * step;
  const y = (v) => h - 2 - Math.min(1, Math.max(0, v / (max || 1))) * (h - 6);
  for (const line of lines) {
    // One run for each stretch without a gap.
    let run = [];
    const done = () => {
      if (run.length) {
        const path = () => { c.beginPath(); run.forEach(([px, py], i) => (i ? c.lineTo(px, py) : c.moveTo(px, py))); };
        c.strokeStyle = c.fillStyle = line.colour;
        path(); c.lineTo(run[run.length - 1][0], h); c.lineTo(run[0][0], h); c.closePath();
        if (document.body.dataset.look === 'dither' && !(document.body.dataset.flat || '').split(' ').includes('charts')) { c.fillStyle = plotDither(c, line.colour, Math.min(12, Math.max(3, Math.round(line.fill * 28)))); c.fill(); c.fillStyle = line.colour; } else { c.globalAlpha = line.fill; c.fill(); c.globalAlpha = 1; }
        path(); c.lineWidth = 2; c.stroke();
      }
      run = [];
    };
    line.values.forEach((v, i) => (v == null ? done() : run.push([x(i), y(v)])));
    done();
  }
  // The numbers of the scale, at the right, each over its line. `canvas.scale(f)` is the words
  // for the height `f`, from 0 to 1.
  if (canvas.scale) {
    c.font = '600 11px ' + getComputedStyle(canvas).fontFamily; c.textAlign = 'right'; c.textBaseline = 'bottom'; c.fillStyle = cssVar('--muted');
    for (let i = 1; i <= 4; i++) { const y = Math.round(high(i / 4)); if (y > 13) c.fillText(canvas.scale(i / 4, max), w - 5, y - 2); }
  }
  const tip = canvas.nextElementSibling;
  if (canvas.at == null || !tip || !words) return;
  const i = Math.min(n - 1, Math.max(0, Math.round((canvas.at - x(0)) / step)));
  c.strokeStyle = cssVar('--ink'); c.lineWidth = 1; c.globalAlpha = 0.6;
  c.beginPath(); c.moveTo(Math.round(x(i)) + 0.5, 0); c.lineTo(Math.round(x(i)) + 0.5, h); c.stroke(); c.globalAlpha = 1;
  tip.textContent = words(i); tip.hidden = false;
  tip.style.left = Math.min(w - tip.offsetWidth - 4, Math.max(4, x(i) - tip.offsetWidth / 2)) + 'px';
}
const ago = (at) => { const s = Math.round((Date.now() - at) / 1000); return s < 2 ? 'now' : s < 60 ? s + ' s ago' : Math.round(s / 60) + ' min ago'; };

// The whole PC as one line, with WSL's share in the accent colour, as on the tray icons.
// Where there is only the PC to show, it takes the accent.
// `show` is which lines: both the PC's and WSL's (as when it is left out), 'pc' for the PC's
// alone, or 'wsl' for WSL's alone, on a scale of its own where the PC's would dwarf it.
function drawChart(canvas, metric, show) {
  const m = METRICS[metric], last = history[history.length - 1];
  if (!last) return;
  const accent = cssVar('--accent'), both = !m.solo && hasWsl(last) && show !== 'pc';
  if (show === 'wsl' && both) {
    const max = metric === 'cpu' ? 1 : Math.max(metric === 'net' ? 65536 : 1, ...history.map(m.wsl)) * 1.25;
    plot(canvas, [{ values: history.map(m.wsl), colour: accent, fill: 0.28 }], max, (i) => 'WSL ' + m.fmt(m.wsl(history[i])) + ', ' + ago(history[i].at));
    return;
  }
  const lines = [{ values: history.map(m.host), colour: both ? cssVar('--muted') : accent, fill: both ? 0.16 : 0.28 }];
  if (both) lines.push({ values: history.map(m.wsl), colour: accent, fill: 0.34 });
  plot(canvas, lines, m.max(last), (i) => { const s = history[i], part = wslPart(m, s); return m.fmt(m.host(s)) + (part ? ', ' + part : '') + ', ' + ago(s.at); });
}

function toast(msg, isErr = false) {
  $$('.toast').forEach((t) => t.remove());
  const t = el('div', { class: 'toast' + (isErr ? ' err' : ''), role: 'status' }, String(msg));
  document.body.append(t);
  setTimeout(() => t.remove(), isErr ? 7000 : 3200);
}
async function act(promise, okMsg) {
  try { await promise; if (okMsg) toast(okMsg); return true; } catch (e) { toast(e, true); return false; }
}

// A group of keys sharing one shallow recess (Ace Controls cassette, reduced depth).
function cassette(...keys) {
  const list = keys.flat().filter(Boolean);
  if (!list.length) return null;
  return el('div', { class: 'ace-cassette ace-tight', style: '--ace-cassette-depth:.3', role: 'group' }, el('div', { class: 'cassette-aperture' }, list));
}

// The Ace Rig wordmark, set in Ace Pixel. Three layers so it can glitch like the tray glyph.
function wordmark() {
  const NS = 'http://www.w3.org/2000/svg';
  const W = window.WORDMARK;
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('viewBox', `-4 0 ${W.width + 8} ${W.height}`);
  svg.setAttribute('width', W.width + 8); svg.setAttribute('height', W.height);
  svg.setAttribute('shape-rendering', 'crispEdges'); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', 'Ace Rig');
  svg.classList.add('wordmark');
  for (const c of ['g-r', 'g-c', 'g-m']) { const p = document.createElementNS(NS, 'path'); p.setAttribute('d', W.d); p.setAttribute('class', c); svg.append(p); }
  return svg;
}

// ---------- the Windows taskbar ----------
// Shared by the Taskbar page and the taskbar's right-click menu.
const EDGES = [['left', 'Left'], ['top', 'Top'], ['right', 'Right'], ['bottom', 'Bottom']];
const SHAPES = [['bar', 'Bar'], ['dock', 'Dock']];
const onSide = (edge) => edge === 'left' || edge === 'right';
const alignNames = (edge) => [['windows', 'Windows'], ...(onSide(edge) ? [['start', 'Top'], ['center', 'Middle'], ['end', 'Bottom']] : [['start', 'Left'], ['center', 'Centre'], ['end', 'Right']])];
// A side taskbar has room to be much wider than one along the top or bottom can be tall.
const sizeNames = (edge) => (onSide(edge) ? [[0, 'Windows'], [36, 'Slim'], [96, 'Wide'], [200, 'Extra']] : [[0, 'Windows'], [36, 'Slim'], [64, 'Large'], [96, 'Extra']]);

// Sends changes to the core. Quick ones, such as a slider moved with the keyboard, are gathered
// and sent together, and `onState` only hears the reply once nothing newer is waiting.
function taskbarSender(onState) {
  let queue = {}, timer = 0, busy = false;
  const waiting = () => busy || Object.keys(queue).length > 0;
  async function flush() {
    if (busy || !Object.keys(queue).length) return;
    const change = queue;
    queue = {}; busy = true;
    let state = null;
    try { state = await invoke('taskbar_change', { change }); }
    catch (e) { toast(e, true); try { state = await invoke('taskbar_state'); } catch { /* keep what is shown */ } }
    busy = false;
    if (Object.keys(queue).length) flush();
    else if (state) onState(state);
  }
  const send = (change, soon = false) => { Object.assign(queue, change); clearTimeout(timer); if (soon) timer = setTimeout(flush, 250); else flush(); };
  return { send, waiting };
}

// Rebuilds part of the page and puts the keyboard back on the same control, found by data-k.
function redrawKeeping(root, draw) {
  const k = root.contains(document.activeElement) ? document.activeElement.dataset.k : null;
  draw();
  // Dressing a new control moves it into its well, which would drop the focus, so do that first.
  window.AceControls?.app?.scan(root);
  if (k) $(`[data-k="${CSS.escape(k)}"]`, root)?.focus({ preventScroll: true });
}

// The rim of a cassette lights where a key in it is down, and faintly under the pointer: under
// the key, over it, and at the side when it is an end key. The kit does this itself, but only
// for cassettes that are on the page with their keys when its script runs, and every cassette
// here is made later. So the same is done here for each one as it reaches the page. A block of
// several rows lights only the edges its keys lie against.
function rimLight(box) {
  box.classList.add('local-cassette');
  const draw = () => {
    const n = box.getBoundingClientRect();
    if (!n.width || !n.height) return;
    // The rim is drawn on a layer that starts a little below the top of the box.
    const shell = parseFloat(getComputedStyle(box).getPropertyValue('--cassette-shell-top')) || 0;
    const lit = [], keys = [...box.querySelectorAll('.cassette-aperture > .btn')], rects = keys.map((k) => k.getBoundingClientRect());
    // The edges the keys lie against are those of the block they make together.
    const edge = { left: Math.min(...rects.map((r) => r.left)), right: Math.max(...rects.map((r) => r.right)), top: Math.min(...rects.map((r) => r.top)), bottom: Math.max(...rects.map((r) => r.bottom)) };
    for (const [i, k] of keys.entries()) {
      const down = k.matches(':active, .arc-key-down');
      if (!down && !k.matches(':hover')) continue;
      const s = rects[i], near = s.height / 4;
      const left = s.left - edge.left < near, right = edge.right - s.right < near, top = s.top - edge.top < near, bottom = edge.bottom - s.bottom < near;
      const from = left ? 0 : 100 * (s.left - n.left) / n.width, to = right ? 100 : 100 * (s.right - n.left) / n.width, soft = Math.min((to - from) / 6, 3);
      const colour = down ? 'var(--rim-bottom)' : 'color-mix(in srgb,var(--ink) 26%,transparent)';
      const band = (c) => `linear-gradient(to right,transparent ${from}%,${c} ${left ? from : from + soft}% ${right ? to : to - soft}%,transparent ${to}%)`;
      if (bottom) lit.push(band(colour) + ' bottom / 100% var(--cassette-rim) no-repeat');
      if (down && top) lit.push(band('var(--rim-top)') + ' top / 100% var(--cassette-rim) no-repeat');
      if (down && (left || right)) lit.push(`linear-gradient(var(--rim-side),var(--rim-side)) ${left ? '0' : '100%'} ${s.top - n.top - shell}px / 12px ${s.height}px no-repeat`);
    }
    box.style.setProperty('--local-rim', lit.join(',') || 'linear-gradient(transparent,transparent)');
  };
  const soon = () => requestAnimationFrame(draw);
  new MutationObserver(soon).observe(box, { attributes: true, attributeFilter: ['class'], subtree: true, childList: true });
  for (const n of ['pointerover', 'pointerout', 'pointerdown', 'pointerup', 'pointercancel', 'keydown', 'keyup', 'focusout']) box.addEventListener(n, soon);
  new ResizeObserver(draw).observe(box);
  draw();
}
if (typeof document !== 'undefined' && typeof MutationObserver !== 'undefined') {
  let asked = false;
  const look = () => { asked = false; document.querySelectorAll('.ace-cassette:not(.local-cassette)').forEach((c) => { if (c.querySelector('.cassette-aperture > .btn')) rimLight(c); }); };
  const start = () => { new MutationObserver(() => { if (!asked) { asked = true; requestAnimationFrame(look); } }).observe(document.body, { childList: true, subtree: true }); look(); };
  if (document.body) start(); else document.addEventListener('DOMContentLoaded', start, { once: true });
}
