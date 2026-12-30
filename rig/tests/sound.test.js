// The click sound follows the user's own press and nothing else. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ui = path.join(__dirname, '..', 'ui');
const read = (f) => fs.readFileSync(path.join(ui, f), 'utf8');

function page({ setting = true } = {}) {
  const heard = [], on = {}, heardBy = {};
  let clock = 1000;
  class Element { constructor(isControl) { this.c = isControl; this.localName = 'button'; } closest() { return this.c ? this : null; } matches(s) { return s === '.btn'; } getAttribute() { return null; } }
  class AudioContext {
    constructor() { this.state = 'running'; }
    resume() { this.state = 'running'; return Promise.resolve(); }
    suspend() { this.state = 'suspended'; return Promise.resolve(); }
    get sampleRate() { return 48000; }
    createBuffer(_, n) { const d = new Float32Array(n); return { getChannelData: () => d }; }
    createBufferSource() { return { connect() {}, start: () => heard.push(clock) }; }
  }
  const window = {
    AudioContext,
    __TAURI__: { event: { listen: (n, f) => { heardBy[n] = f; } }, core: { invoke: async () => ({ click_sounds: setting }) } },
  };
  const g = { window, Element, performance: { now: () => clock }, addEventListener: (n, f) => (on[n] ||= []).push(f), Promise, Set, console, setTimeout };
  vm.runInNewContext(read('sound.js'), g);
  const fire = (n, e) => (on[n] || []).forEach((f) => f({ isTrusted: true, button: 0, target: new Element(true), ...e }));
  const kit = () => { const c = new window.AudioContext(); return () => c.createBufferSource().start(0); };
  return { heard, fire, kit, window, Element, wait: (ms) => { clock += ms; }, settings: (v) => heardBy.settings({ payload: { click_sounds: v } }), ready: () => new Promise((r) => setTimeout(r, 0)) };
}

test('a press gives one click down and one up, by mouse and by keyboard', async () => {
  const p = page(); await p.ready(); const play = p.kit();
  p.fire('pointerdown'); play(); p.wait(100); p.fire('pointerup'); p.wait(2000); play();
  assert.equal(p.heard.length, 2);
  play(); assert.equal(p.heard.length, 2, 'a third sound for the same press');
  p.fire('keydown', { key: 'Enter' }); play(); p.fire('keyup', { key: 'Enter' }); play();
  assert.equal(p.heard.length, 4);
});

test('a key held long still clicks when it is let go', async () => {
  const p = page(); await p.ready(); const play = p.kit();
  p.fire('pointerdown'); play(); p.wait(9000); p.fire('pointerup'); play();
  assert.equal(p.heard.length, 2);
});

test('a redraw, a hover, a timer or a value changing makes no sound', async () => {
  const p = page(); await p.ready(); const play = p.kit();
  play();
  for (const n of ['pointerover', 'pointermove', 'pointerout', 'focus', 'change', 'input']) { p.fire(n); play(); }
  p.fire('pointerdown'); p.fire('pointerup'); p.wait(2500); play();
  assert.equal(p.heard.length, 0);
});

test('only a real press on a control counts', async () => {
  const p = page(); await p.ready(); const play = p.kit();
  p.fire('pointerdown', { isTrusted: false }); play();
  p.fire('pointerdown', { target: new p.Element(false) }); play();
  p.fire('pointerdown', { button: 2 }); play();
  p.fire('keydown', { key: 'a' }); play();
  p.fire('keydown', { key: 'Enter', repeat: true }); play();
  p.fire('pointerup'); play();
  assert.equal(p.heard.length, 0);
});

test('off is silent at once, also for a press already made', async () => {
  const p = page({ setting: false }); await p.ready(); const play = p.kit();
  p.fire('pointerdown'); play(); assert.equal(p.heard.length, 0);
  p.settings(true); p.fire('pointerdown'); play(); assert.equal(p.heard.length, 1);
  p.settings(false); play(); assert.equal(p.heard.length, 1);
});

test('silent until the setting is known, and where there is no sound at all', async () => {
  const p = page(); const play = p.kit(); p.fire('pointerdown'); play();
  assert.equal(p.heard.length, 0);
  vm.runInNewContext(read('sound.js'), { window: {}, addEventListener() {}, Element: class {}, performance, Set, Promise });
});

// A switch, tick box, list or choice, as sound.js asks about it.
function part(p, kind, more = {}) {
  const e = new p.Element(true);
  const group = { querySelector: () => (more.moves === false ? null : {}) };
  return Object.assign(e, {
    localName: { box: 'input', slider: 'input', text: 'input', list: 'select', tile: 'button', label: 'label' }[kind],
    getAttribute: (n) => (n === 'aria-disabled' ? more.off || null : null),
    matches: (s) => (kind === 'box' ? s.includes('checkbox') : kind === 'tile' ? s.includes('[role="radio"]') && !s.includes('input') : false),
    closest: (s) => (s === '[role="radiogroup"]' ? group : e),
  }, more.disabled ? { disabled: true } : {}, more.control ? { control: more.control } : {});
}
const settled = () => new Promise((r) => setTimeout(r, 0));

test('a switch, a tick box and a choice click once for each press, by mouse and by keyboard', async () => {
  const p = page(); await p.ready();
  const press = async (target) => { p.fire('pointerdown', { target }); p.wait(90); p.fire('pointerup', { target }); p.fire('click', { target }); p.fire('change', { target }); await settled(); p.wait(500); };
  const type = async (key, target) => { p.fire('keydown', { key, target }); p.fire('keydown', { key, target, repeat: true }); p.fire('click', { target }); p.fire('change', { target }); p.fire('keyup', { key, target }); await settled(); p.wait(500); };
  const box = part(p, 'box'), tile = part(p, 'tile');
  await press(box); assert.equal(p.heard.length, 1);
  await press(part(p, 'label', { control: box })); assert.equal(p.heard.length, 2);
  await type(' ', box); assert.equal(p.heard.length, 3);
  await press(tile); await type('Enter', tile); await type(' ', tile); await type('ArrowRight', tile);
  assert.equal(p.heard.length, 7);
  // Arrows that move nothing, and Tab.
  await type('ArrowRight', part(p, 'tile', { moves: false }));
  p.fire('keydown', { key: 'Tab', target: tile }); p.fire('keyup', { key: 'Tab', target: tile }); await settled();
  assert.equal(p.heard.length, 7);
});

test('a quick tap on a key that the press replaces still clicks, once', async () => {
  const later = () => new Promise((r) => setTimeout(r, 200));
  const p = page(); await p.ready(); const play = p.kit();
  const tap = (target) => { p.fire('pointerdown', { target }); p.fire('pointerup', { target }); p.fire('click', { target }); };
  const gone = Object.assign(new p.Element(true), { isConnected: true });
  tap(gone); gone.isConnected = false; await later(); assert.equal(p.heard.length, 1);
  await later(); play(); assert.equal(p.heard.length, 1, 'the kit has nothing left to add');
  // One that stays is the kit's, and so is one that had its sound before it went.
  tap(Object.assign(new p.Element(true), { isConnected: true })); await later(); assert.equal(p.heard.length, 1);
  const heard = Object.assign(new p.Element(true), { isConnected: false });
  p.fire('pointerdown', { target: heard }); play(); p.fire('pointerup', { target: heard }); p.fire('click', { target: heard }); await later();
  assert.equal(p.heard.length, 2);
});

test('a list clicks when it is opened and when something is picked', async () => {
  const p = page(); await p.ready(); const target = part(p, 'list');
  p.fire('pointerdown', { target }); await settled(); p.wait(900); p.fire('change', { target }); await settled();
  assert.equal(p.heard.length, 2);
  p.wait(900); p.fire('keydown', { key: 'ArrowDown', target }); await settled();
  assert.equal(p.heard.length, 2, 'an arrow at the end of the list changes nothing');
  p.fire('change', { target });
  for (let i = 0; i < 4; i++) { p.wait(200); p.fire('keydown', { key: 'ArrowDown', target, repeat: true }); p.fire('change', { target }); }
  await settled(); assert.equal(p.heard.length, 3, 'holding the key is one press');
  p.fire('keyup', { key: 'ArrowDown', target });
  p.wait(900); p.fire('keydown', { key: 'Enter', target }); p.wait(100); p.fire('change', { target }); p.fire('keyup', { key: 'Enter', target }); await settled();
  assert.equal(p.heard.length, 4);
});

test('a finger clicks when it presses and not when it scrolls', async () => {
  const p = page(); await p.ready(); const target = part(p, 'box');
  p.fire('pointerdown', { target, pointerType: 'touch' }); p.fire('pointercancel', { target }); p.fire('click', { target }); await settled();
  assert.equal(p.heard.length, 0);
  p.fire('pointerdown', { target, pointerType: 'touch' }); p.fire('pointerup', { target }); p.fire('click', { target }); p.fire('click', { target }); p.fire('change', { target }); await settled();
  assert.equal(p.heard.length, 1);
});

test('switches are silent when the app changes them, when they are off limits, and with the setting off', async () => {
  const p = page(); await p.ready(); const box = part(p, 'box');
  for (const n of ['change', 'click', 'input', 'pointerover', 'focus']) { p.fire(n, { target: box, isTrusted: false }); p.fire(n, { target: box }); }
  p.fire('change', { target: part(p, 'list'), isTrusted: false });
  for (const target of [part(p, 'box', { disabled: true }), part(p, 'tile', { off: 'true' }), part(p, 'text'), part(p, 'slider')]) { p.fire('pointerdown', { target }); p.fire('change', { target }); }
  p.fire('pointerdown', { target: box, isTrusted: false }); p.fire('pointerdown', { target: box, button: 2 });
  p.fire('keydown', { key: ' ', target: box, ctrlKey: true }); p.fire('keyup', { key: ' ' });
  await settled(); assert.equal(p.heard.length, 0);
  p.settings(false); p.fire('pointerdown', { target: box }); await settled(); assert.equal(p.heard.length, 0);
  p.settings(true); p.fire('pointerdown', { target: box }); await settled(); assert.equal(p.heard.length, 1);
});

test('it is the click the kit makes', () => {
  const kit = read('ace-controls-web/vendor/controls.js');
  const made = kit.match(/function h\(e\)\{.*?return u\}/)[0];
  const r = { sampleRate: 48000, createBuffer: (_, n) => { const d = new Float32Array(n); return { getChannelData: () => d }; } };
  const theirs = new Function('r', made + 'return h(false).getChannelData(0)')(r);
  const p = page();
  assert.deepEqual([...p.window.AceSound.click(48000)], [...theirs]);
});

test('each window with controls loads it before the kit, and the wallpaper has no sound', () => {
  for (const f of ['index.html', 'popup.html']) {
    const html = read(f), at = html.indexOf('src="sound.js"');
    assert.ok(at > 0 && at < html.indexOf('vendor/controls.js'), f);
    assert.ok(!/<script[^>]*defer[^>]*sound\.js/.test(html), f);
  }
  const wall = read('wallpaper.html');
  assert.ok(!wall.includes('controls') && /<video[^>]*\smuted\b/.test(wall));
  for (const f of ['wallpaper.js', 'backdrop.js']) assert.ok(!/AudioContext|new Audio|\.muted|\.volume/.test(read(f)), f);
});

test('nothing else in the app makes sound', () => {
  for (const f of fs.readdirSync(ui).filter((n) => n.endsWith('.js') && n !== 'sound.js')) assert.ok(!/AudioContext|new Audio\b/.test(read(f)), f);
});

test('the click volume sets how loud the kit\'s click goes out, and follows the setting', async () => {
  const gains = [], on = {}; let told;
  class AudioContext {
    constructor() { this.state = 'running'; this.destination = { is: 'out' }; }
    resume() { return Promise.resolve(); }
    suspend() { return Promise.resolve(); }
    createGain() { const g = { gain: { value: 1 }, to: null, connect(d) { this.to = d; } }; gains.push(g); return g; }
    createBufferSource() { return { to: null, connect(d) { this.to = d; }, start() {} }; }
  }
  const window = { AudioContext, __TAURI__: { event: { listen: (n, f) => { told = f; } }, core: { invoke: async () => ({ click_sounds: true, click_volume: 200 }) } } };
  vm.runInNewContext(read('sound.js'), { window, Element: class {}, performance: { now: () => 0 }, addEventListener: (n, f) => (on[n] ||= []).push(f), Promise, Set, console, setTimeout });
  await new Promise((r) => setTimeout(r, 0));
  const c = new window.AudioContext(), source = c.createBufferSource();
  source.connect(c.destination);
  assert.equal(gains.length, 1); assert.equal(source.to, gains[0]); assert.equal(gains[0].to, c.destination); assert.equal(gains[0].gain.value, 2);
  told({ payload: { click_sounds: true, click_volume: 50 } }); assert.equal(gains[0].gain.value, .5);
  told({ payload: { click_sounds: true, click_volume: 9000 } }); assert.equal(gains[0].gain.value, 4);
  told({ payload: { click_sounds: true } }); assert.equal(gains[0].gain.value, 1);
  const other = { is: 'elsewhere' }, second = c.createBufferSource(); second.connect(other); assert.equal(second.to, other);
});
