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

// Ace Controls keys need their recess, rim, glow and sheen layers around the label.
function keycap(node) {
  if (node.querySelector(':scope > .btn-text')) return node;
  const text = el('span', { class: 'btn-text' });
  text.append(...node.childNodes);
  for (const c of ['arc-recess-socket', 'arc-recess-rim', 'arc-cap-glow', 'arc-cap-sheen']) node.append(el('span', { class: c, 'aria-hidden': 'true' }));
  node.append(text);
  if (node.tagName === 'BUTTON' && !node.type) node.type = 'button';
  return node;
}
function key(label, onclick, cls = '') {
  return keycap(el('button', { class: ('btn btn-small ' + cls).trim(), type: 'button', onclick }, label));
}
function upgradeKeys(root = document) { $$('.btn', root).forEach(keycap); }

function applyTheme(theme) {
  const light = theme === 'light' || (theme !== 'dark' && matchMedia('(prefers-color-scheme: light)').matches);
  document.documentElement.dataset.theme = light ? 'light' : 'dark';
}
const cssVar = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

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
  return el('div', { class: 'ace-cassette', style: '--ace-cassette-depth:.3', role: 'group' }, el('div', { class: 'cassette-aperture' }, list));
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
