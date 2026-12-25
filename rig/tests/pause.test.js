// WSL is only paused by someone who has read what it does. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');

// Just enough of a page to press keys and read what is drawn.
function panel({ can = true, running = true, distros = ['Ubuntu'], paused = { on: false }, modes, active = '' } = {}) {
  const calls = [], drawn = [];
  const el = (tag, attrs = {}, ...kids) => {
    const e = { tag, dataset: {}, attrs, kids: kids.flat(9).filter((k) => k != null), setAttribute(k, v) { attrs[k] = v; }, focus() {} };
    for (const [k, v] of Object.entries(attrs)) { if (k.startsWith('on')) e[k] = v; if (k === 'data-k') e.dataset.k = v; }
    drawn.push(e); return e;
  };
  const all = modes || [{ id: 'gaming', name: 'Gaming', power: '', wsl: '', profile: '' }, { id: 'quiet', name: 'Quiet', power: '', wsl: 'pause', profile: '' }];
  const g = {
    snap: { wsl_running: running, wsl_can_pause: can, distros: distros.map((name) => ({ name, state: 'Running' })), wsl_mem: 1 },
    settings: { confirm_shutdown: true, presets: [] }, mode: 'menu', built: '', pop: {}, board: null,
    $: () => null, el, key: (label, act) => { const b = el('button', {}, label); b.press = act; return b; }, cassette: (...k) => el('div', {}, k),
    runningDistros: (s) => s.distros, fmtGb: () => '1 GB', build() {}, toast() {}, matchTaskbar() {}, console,
    invoke: async (n, a) => { calls.push([n, a]); return state; },
  };
  const state = { power: { plans: [], mode: 'balanced' }, modes: { active, modes: all, notes: [] }, switches: { switches: [] }, muted: false, paused };
  vm.runInNewContext(`${read('modes.js')}\n${read('quick.js')}\nquick = state; this.api = { wslPress, pickMode, modeEditor, agreeToPause, linuxPart, press: (k) => wslDo[k](), asking: () => asking, no: () => ask(null) };`, Object.assign(g, { state }));
  const text = (e) => (typeof e === 'object' ? e.kids.map(text).join(' ') : String(e));
  return { calls, drawn, api: g.api, state, all, shown: () => { const e = g.api.linuxPart(g.snap, state); return text(e); }, wait: () => new Promise((r) => setTimeout(r, 5)), g };
}
const list = (p, m, saved) => { const from = p.drawn.length; p.api.modeEditor(m, [], true, (n) => saved.push(n), p.api.agreeToPause); return p.drawn.slice(from).find((e) => e.dataset.k === `edit-${m.id}-wsl`); };

test('passing over Pause in the list saves nothing until it is agreed to', async () => {
  const p = panel(), saved = [], m = p.all[0], i = list(p, m, saved);
  i.value = 'pause'; i.onchange(); await p.wait();
  assert.equal(p.api.asking(), 'edit'); assert.deepEqual([saved, p.calls], [[], []]);
  p.api.no(); await p.wait();
  assert.equal(i.value, ''); assert.equal(saved.length, 0);
  i.value = 'pause'; i.onchange(); await p.wait(); p.api.press('edit'); await p.wait();
  assert.equal(saved[0].wsl, 'pause');
});

test('turning on a mode that pauses asks first, and only then', async () => {
  const p = panel();
  p.api.pickMode(p.state.modes, 'quiet'); assert.equal(p.api.asking(), 'mode'); assert.equal(p.calls.length, 0);
  assert.match(p.shown(), /downloads, SSH sessions and builds.*may fail.*schedule still start/s);
  p.api.press('mode'); await p.wait(); assert.equal(p.calls[0][0], 'quick_mode');
  const q = panel(); q.api.pickMode(q.state.modes, 'gaming'); await q.wait(); assert.equal(q.calls[0][0], 'quick_mode');
});

test('while pausing is not offered there is no key and no choice for it', () => {
  const p = panel({ can: false });
  assert.ok(!/Pause/.test(p.shown())); assert.match(p.shown(), /Restart.*Stop/s);
  const i = list(p, p.all[0], []);
  assert.ok(!i.kids.some((o) => o.attrs.value === 'pause'));
  assert.match(panel({ can: false, paused: { on: true, stuck: [], secs: 5 } }).shown(), /Resume/);
  assert.match(panel().shown(), /Pause/);
});

test('a distro that did not go on still offers Resume, with a restart last', () => {
  const s = panel({ paused: { on: true, stuck: ['Ubuntu'], left_out: [], secs: 5 } }).shown();
  assert.match(s, /Resume/); assert.match(s, /Press Resume again.*restart WSL: that ends everything/s);
  assert.match(panel({ paused: { on: true, stuck: [], left_out: ['docker-desktop'], secs: 5 } }).shown(), /Not paused: docker-desktop/);
});

test('Stop and Restart ask while WSL runs, also without a list of distros', () => {
  for (const what of ['stop', 'restart']) { const p = panel({ distros: [] }); p.api.wslPress(what); assert.equal(p.api.asking(), what); assert.equal(p.calls.length, 0); assert.match(p.shown(), /could not be read/); }
});