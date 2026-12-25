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
  class Element { constructor(isControl) { this.c = isControl; } closest() { return this.c ? this : null; } }
  class AudioContext {
    constructor() { this.state = 'running'; }
    resume() { this.state = 'running'; return Promise.resolve(); }
    suspend() { this.state = 'suspended'; return Promise.resolve(); }
    createBufferSource() { return { start: () => heard.push(clock) }; }
  }
  const window = {
    AudioContext,
    __TAURI__: { event: { listen: (n, f) => { heardBy[n] = f; } }, core: { invoke: async () => ({ click_sounds: setting }) } },
  };
  const g = { window, Element, performance: { now: () => clock }, addEventListener: (n, f) => (on[n] ||= []).push(f), Promise, Set, console };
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
