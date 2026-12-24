// Tray popup: the styled menu, or the detail view for one tray chart.
const pop = $('#pop');
let mode = 'menu';
let snap = null;
let settings = null;
let built = '';
let note = null;

const kv = (v, k) => el('div', { class: 'kv' }, el('b', {}, v), el('span', {}, k));
const item = (label, onclick, hint, disabled) => el('button', { type: 'button', onclick, disabled: !!disabled }, el('span', {}, label), hint ? el('small', {}, hint) : null);

function build() {
  const s = snap;
  if (!s) return;
  if (mode === 'menu') {
    const sig = 'menu' + s.wsl_running + s.limit_mem_gb + s.limit_cpus + JSON.stringify(settings?.presets);
    if (built !== sig) {
      built = sig;
      pop.replaceChildren(
        el('header', {}, wordmark(), el('span', { class: 'muted', id: 'p-state' })),
        el('div', { class: 'menu', role: 'menu' },
          item('Open Ace Rig', () => invoke('show_main', { tab: 'overview' })),
          item('Distros', () => invoke('show_main', { tab: 'distros' }), s.distros.length + ' registered'),
          el('hr'),
          s.wsl_running
            ? item('Shut down WSL', () => { invoke('hide_popup'); invoke('wsl_shutdown'); })
            : item('Start WSL', () => { invoke('hide_popup'); invoke('wsl_start'); }),
          el('hr'),
          (settings?.presets || []).map((p) => item(p.name, async () => {
            await invoke('set_limits', { memoryGb: p.memory_gb, processors: p.processors });
            invoke('show_main', { tab: 'limits' });
          }, `${p.memory_gb} GB / ${p.processors} threads`)),
          el('hr'),
          item('Options', () => invoke('show_main', { tab: 'options' })),
          item('Quit', () => invoke('quit'))));
    }
    $('#p-state').textContent = s.wsl_running ? `Running, ${fmtGb(s.wsl_mem)}` : 'Stopped';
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
          el('p', { class: 'muted' }, 'Shutting down or lowering stops anything running inside WSL. The limit is put back when the game closes.')),
        el('div', { class: 'menu', role: 'menu' },
          item('Shut down WSL', () => answer('shutdown'), 'frees it all'),
          item(`Lower to ${n.low_gb} GB`, () => answer('lower'), 'restarts WSL'),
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
  if (built !== mode) {
    built = mode;
    pop.replaceChildren(
      el('header', {}, el('span', { class: 'pixel' }, m.title), el('span', { class: 'muted' }, 'WSL against this PC')),
      el('div', {}, el('span', { class: 'big', id: 'p-big' }), ' ', el('span', { class: 'muted', id: 'p-unit' })),
      el('canvas', { id: 'p-chart', 'aria-label': m.title + ' history' }),
      el('div', { class: 'legend' }, el('span', {}, el('i', { class: 'w' }), 'WSL'), el('span', {}, el('i', {}), 'Whole PC')),
      el('div', { class: 'grid', id: 'p-grid' }),
      el('div', { class: 'foot' }, cassette(
        key('Overview', () => invoke('show_main', { tab: 'overview' }), 'btn-ghost'),
        key('Limits', () => invoke('show_main', { tab: 'limits' })))));
  }
  $('#p-big').textContent = m.big(s);
  $('#p-unit').textContent = typeof m.unit === 'function' ? m.unit(s) : m.unit;
  drawChart($('#p-chart'), mode);
  const peak = (get) => Math.max(...history.map(get));
  $('#p-grid').replaceChildren(...(mode === 'cpu'
    ? [kv(fmtPct(s.host_cpu), 'Whole PC now'), kv(fmtPct(peak((h) => h.wsl_cpu)), 'WSL peak'), kv(s.limit_cpus ? s.limit_cpus + ' of ' + s.cores : 'All ' + s.cores, 'Threads WSL may use'), kv(s.wsl_running ? 'Running' : 'Stopped', 'WSL')]
    : [kv(fmtGb(s.host_mem_used) + ' of ' + fmtGb(s.host_mem_total, 0), 'Whole PC now'), kv(fmtGb(peak((h) => h.wsl_mem)), 'WSL peak'), kv(s.limit_mem_gb ? s.limit_mem_gb + ' GB' : 'Default', 'Limit'), kv(fmtGb(s.host_mem_total - s.host_mem_used), 'Free on the PC')]));
}

(async function init() {
  settings = await invoke('get_settings');
  applyTheme(settings.theme);
  mode = await invoke('popup_mode');
  if (mode === 'game') note = await invoke('get_game_note');
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  build();
  listen('snapshot', (e) => { snap = e.payload; pushSnap(snap); build(); });
  listen('settings', (e) => { settings = e.payload; applyTheme(settings.theme); built = ''; build(); });
  listen('popup-mode', async (e) => { mode = METRICS[e.payload] || e.payload === 'game' ? e.payload : 'menu'; if (mode === 'game') note = await invoke('get_game_note'); built = ''; build(); if (mode === 'game') return; const f = $('.menu button, .btn', pop); if (f) f.focus(); });
  // Test hook: the core only sends this in a dry run started with ACE_RIG_TEST_CHOICE.
  listen('game-test-choice', (e) => invoke('game_choice', { choice: e.payload }));
  addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { if (mode === 'game') invoke('game_choice', { choice: 'leave' }); else invoke('hide_popup'); }
    if (mode === 'game' && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) { const items = $$('.menu button', pop); const i = items.indexOf(document.activeElement); items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus(); e.preventDefault(); }
    if (mode === 'menu' && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
      const items = $$('.menu button:not([disabled])', pop);
      const i = items.indexOf(document.activeElement);
      items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
      e.preventDefault();
    }
  });
})();
