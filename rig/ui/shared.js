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
function applyTheme(theme) {
  const light = theme === 'light' || (theme !== 'dark' && matchMedia('(prefers-color-scheme: light)').matches);
  const mode = light ? 'light' : 'dark';
  document.documentElement.dataset.theme = mode;
  window.AceControls?.app?.setTheme(mode);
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
      const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': s.label });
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
function pushSnap(s) { history.push(s); if (history.length > HISTORY) history.shift(); }

const METRICS = {
  cpu: {
    title: 'CPU', max: () => 1,
    host: (s) => s.host_cpu, wsl: (s) => s.wsl_cpu,
    big: (s) => fmtPct(s.wsl_cpu), unit: 'of this PC',
    sub: (s) => 'PC total ' + fmtPct(s.host_cpu) + ' across ' + s.cores + ' threads',
  },
  gpu: {
    title: 'GPU', max: () => 1, solo: true, seen: (s) => s.gpu_seen,
    host: (s) => s.gpu_load, wsl: (s) => s.gpu_load,
    big: (s) => fmtPct(s.gpu_load), unit: 'busiest graphics card',
    sub: (s) => fmtGb(s.gpu_mem) + ' of graphics memory in use',
  },
  mem: {
    title: 'Memory', max: (s) => s.host_mem_total || 1,
    host: (s) => s.host_mem_used, wsl: (s) => s.wsl_mem,
    big: (s) => fmtGb(s.wsl_mem), unit: s => s.limit_mem_gb ? 'of ' + s.limit_mem_gb + ' GB limit' : 'no limit set',
    sub: (s) => 'PC using ' + fmtGb(s.host_mem_used) + ' of ' + fmtGb(s.host_mem_total, 0),
  },
  disk: {
    title: 'Disk', max: (s) => s.host_disk_total || 1,
    host: (s) => s.host_disk_used, wsl: (s) => s.wsl_disk,
    big: (s) => fmtGb(s.wsl_disk), unit: 'in distro disks',
    sub: (s) => 'System drive ' + fmtGb(s.host_disk_used, 0) + ' of ' + fmtGb(s.host_disk_total, 0) + ' used',
  },
  net: {
    title: 'Network', max: () => Math.max(65536, ...history.map((h) => Math.max(h.host_net_rx + h.host_net_tx, h.wsl_net_rx + h.wsl_net_tx))),
    host: (s) => s.host_net_rx + s.host_net_tx, wsl: (s) => s.wsl_net_rx + s.wsl_net_tx,
    big: (s) => fmtRate(s.wsl_net_rx + s.wsl_net_tx), unit: 'through WSL',
    sub: (s) => 'PC ' + fmtRate(s.host_net_rx) + ' down, ' + fmtRate(s.host_net_tx) + ' up',
  },
};

// Area chart: whole machine as a muted line, WSL's share filled in the accent colour.
function drawChart(canvas, metric) {
  const m = METRICS[metric];
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  if (canvas.width !== Math.round(w * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
  const c = canvas.getContext('2d');
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.clearRect(0, 0, w, h);
  const line = cssVar('--hairline'), muted = cssVar('--muted'), accent = cssVar('--accent');
  c.strokeStyle = line; c.lineWidth = 1;
  for (let i = 1; i < 4; i++) { const y = Math.round((h * i) / 4) + 0.5; c.beginPath(); c.moveTo(0, y); c.lineTo(w, y); c.stroke(); }
  if (!history.length) return;
  const last = history[history.length - 1];
  const max = m.max(last) || 1;
  const step = w / (HISTORY - 1);
  const x = (i) => w - (history.length - 1 - i) * step;
  const y = (v) => h - 2 - Math.min(1, v / max) * (h - 6);
  const path = (get) => { c.beginPath(); history.forEach((s, i) => (i ? c.lineTo(x(i), y(get(s))) : c.moveTo(x(i), y(get(s))))); };
  path(m.wsl); c.lineTo(w, h); c.lineTo(x(0), h); c.closePath();
  c.globalAlpha = 0.28; c.fillStyle = accent; c.fill(); c.globalAlpha = 1;
  if (!m.solo) { path(m.host); c.strokeStyle = muted; c.lineWidth = 1.5; c.stroke(); }
  path(m.wsl); c.strokeStyle = accent; c.lineWidth = 2; c.stroke();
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
  if (k) $(`[data-k="${k}"]`, root)?.focus({ preventScroll: true });
}
