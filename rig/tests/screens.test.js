// Brightness and contrast: the pace while dragging, and what is said when a screen has none. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '..', 'ui', 'screens.js'), 'utf8');

const level = (percent) => ({ percent, min: 0, max: 100 });
const screen = (id, more = {}) => ({ id, name: 'Screen ' + id, laptop: false, brightness: level(80), contrast: level(75), reading: false, resting: false, note: '', ...more });
function page(list, { asking = null, editing = null } = {}) {
  const calls = [];
  const el = (tag, attrs = {}, ...kids) => {
    const e = { tag, attrs: { ...attrs }, dataset: {}, kids: kids.flat(9).filter((k) => k != null), setAttribute(k, v) { this.attrs[k] = v; } };
    for (const [k, v] of Object.entries(attrs)) if (k.startsWith('on')) e[k] = v;
    return e;
  };
  const board = { screens: list, reading: false };
  const g = {
    $: () => null, el, key: (label, act) => el('button', { onclick: act }, label), small: (t) => el('p', {}, t), asking, editing, menuTab: 'quick', build() {}, toast() {}, listen() {}, addEventListener() {},
    invoke: async (name, args) => { calls.push([name, args]); return name === 'monitors_state' ? board : undefined; }, setTimeout, clearTimeout, Date,
  };
  vm.runInNewContext(source + '\nscreens = board; this.api = { part: screensPart, open: (on) => { screensOpen = on; } };', Object.assign(g, { board }));
  const all = (e) => (typeof e === 'object' && e ? [e, ...e.kids.flatMap(all)] : []);
  return { calls, api: g.api, sliders: () => all(g.api.part()).filter((e) => e.tag === 'input'), text: () => all(g.api.part()).flatMap((e) => e.kids.filter((k) => typeof k === 'string')).join(' ') };
}
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test('dragging sends a few values and always the last one', async () => {
  const p = page([screen('a')]), [s] = p.sliders();
  for (let v = 79; v >= 40; v--) { s.value = String(v); s.oninput(); await wait(8); }
  s.onchange(); await wait(160);
  const sent = p.calls.filter(([n]) => n === 'monitors_set').map(([, a]) => a);
  assert.ok(sent.length >= 2 && sent.length <= 9, `${sent.length} sent for 40 steps`);
  assert.deepEqual({ ...sent.at(-1) }, { id: 'a', what: 'brightness', percent: 40 });
});

test('letting go where it was sends nothing', async () => {
  const p = page([screen('a')]), [s] = p.sliders();
  s.value = '80'; s.onchange(); await wait(150);
  assert.deepEqual(p.calls, []);
});

test('contrast is folded away, and each screen has its own when there are more', () => {
  const one = page([screen('a')]);
  assert.equal(one.sliders().length, 1);
  one.api.open(true); assert.deepEqual(one.sliders().map((s) => s.attrs['data-k']), ['screen-brightness-a', 'screen-contrast-a']);
  const two = page([screen('a'), screen('b', { contrast: null, brightness: level(60) })]);
  assert.deepEqual([two.sliders()[0].attrs['data-k'], two.sliders()[0].value], ['screen-brightness-all', 70]);
  two.api.open(true); assert.equal(two.sliders().length, 4);
});

test('a question or the settings of a mode take the room of the fold', () => {
  for (const busy of [{ asking: 'stop' }, { editing: 'gaming' }]) {
    const p = page([screen('a')], busy);
    p.api.open(true); assert.equal(p.sliders().length, 1);
  }
});

test('a screen that cannot be set is named, with what to do about it', () => {
  const p = page([screen('a', { brightness: null, contrast: null, resting: true, note: 'It does not answer over DDC/CI. Long text.' })]);
  assert.equal(p.sliders().length, 0);
  assert.match(p.text(), /Screen a .*DDC\/CI.*Look again/);
  const mixed = page([screen('a'), screen('b', { resting: true, note: 'It stopped answering.' })]);
  mixed.api.open(true); assert.equal(mixed.sliders()[0].value, 80);
  assert.match(mixed.text(), /It stopped answering\./);
});
