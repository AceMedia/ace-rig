// What the Dock page works out by itself. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
global.window = {};
// The page part of the script needs the other scripts, so only its first part is loaded here.
const text = fs.readFileSync(path.join(__dirname, '..', 'ui', 'dock.js'), 'utf8');
const m = { exports: {} };
new Function('module', text.slice(0, text.indexOf('const dockPage')))(m);
const Look = m.exports;

const skin = (o) => ({ back: '#1a1b1e8c', radius: 20, border: 1, border_colour: '#ffffff33', shadow: 24, shadow_colour: '#00000066', glow: 0, glow_colour: 'accent', glass: true, ...o });

test('0% opacity leaves no border, shadow or glow', () => {
  assert.deepEqual(Look.skin(skin({ back: '#1a1b1e00', glow: 10 }), 1), {});
  assert.deepEqual(Look.skin(skin({ back: { angle: 90, stops: [{ at: 0, colour: '#ff000000' }, { at: 100, colour: '#00ff0000' }] } }), 1), {});
  const s = Look.skin(skin(), 1);
  assert.match(s['box-shadow'], /inset 0 0 0 1\.00px #ffffff33/);
  assert.doesNotMatch(Look.skin(skin({ border_colour: '#ffffff00' }), 1)['box-shadow'], /inset/);
  assert.ok(!('box-shadow' in Look.skin(skin({ border: 0, shadow: 0 }), 1)));
});

test('the two switches take the background and the border away and bring them back', () => {
  const s = skin({ border: 3 }), kept = {};
  Look.setBorder(s, false, kept);
  assert.deepEqual([s.border, Look.hasBorder(s)], [0, false]);
  Look.setBorder(s, true, kept);
  assert.deepEqual([s.border, s.border_colour, Look.hasBorder(s)], [3, '#ffffff33', true]);
  Look.setBack(s, false, kept);
  assert.ok(Look.clear(s.back));
  assert.deepEqual(Look.skin(s, 1), {});
  Look.setBack(s, true, kept);
  assert.equal(s.back, '#1a1b1e8c');
  // With nothing to bring back there is still something to see.
  const bare = skin({ back: '#00000000', border: 0, border_colour: '#ffffff00' });
  Look.setBack(bare, true, {});
  Look.setBorder(bare, true, {});
  assert.deepEqual([bare.back, bare.border, bare.border_colour], ['#1a1b1ecc', 1, '#ffffff33']);
  // A width with a clear colour is no border, and the switch says so.
  assert.equal(Look.hasBorder(skin({ border_colour: '#ffffff00' })), false);
  // Asked for what is already so, nothing changes.
  const same = skin();
  Look.setBack(same, true, { back: '#ff0000' });
  Look.setBorder(same, true, { border: 9 });
  assert.deepEqual(same, skin());
});

test('squircle corners show in the preview, with a radius and without the cassette', () => {
  assert.equal(Look.skin(skin({ squircle: true }), 1)['corner-shape'], 'squircle');
  for (const o of [{}, { squircle: true, radius: 0 }, { squircle: true, cassette: true }]) assert.ok(!('corner-shape' in Look.skin(skin(o), 1)), JSON.stringify(o));
});

test('gradients and words become CSS', () => {
  assert.equal(Look.css({ angle: 45, stops: [{ at: 0, colour: '#ff0000' }, { at: 100, colour: '#0000ff' }] }), 'linear-gradient(45deg, #ff0000 0%, #0000ff 100%)');
  assert.equal(Look.css('accent'), 'var(--accent)');
});

test('icons grow most under the pointer and not beyond its reach', () => {
  assert.equal(Look.grown(0, 100, 1.6), 1.6);
  assert.equal(Look.grown(100, 100, 1.6), 1);
  assert.ok(Look.grown(30, 100, 1.6) > Look.grown(60, 100, 1.6));
});

test('things move by one and stay in the list', () => {
  assert.deepEqual(Look.move(['a', 'b', 'c'], 0, 1), ['b', 'a', 'c']);
  assert.deepEqual(Look.move(['a', 'b', 'c'], 2, 1), ['a', 'b', 'c']);
  assert.deepEqual(Look.move(['a', 'b'], 0, -1), ['a', 'b']);
  assert.equal(Look.fresh('group', ['group-1', 'group-3']), 'group-2');
});

test('the first switch-on shows the way back, and later ones do not', () => {
  assert.equal(Look.asksFirst({ dock: { kept: false } }, true), true);
  assert.equal(Look.asksFirst({ dock: { kept: true } }, true), false);
  assert.equal(Look.asksFirst({ dock: { kept: false } }, false), false);
});

test('"Keep this dock?" opens once and closes when the dock has gone or stays', () => {
  const at = (on, kept, trial) => ({ dock: { on, kept }, trial });
  assert.equal(Look.trialStep(false, at(true, false, 20)), 'open');
  assert.equal(Look.trialStep(true, at(true, false, 12)), '');
  assert.equal(Look.trialStep(true, at(false, false, null)), 'close');
  assert.equal(Look.trialStep(true, at(true, true, null)), 'close');
  assert.equal(Look.trialStep(false, at(true, true, null)), '');
  assert.equal(Look.trialStep(false, at(false, false, 5)), '');
});

test('no question promises a shortcut that another program has', () => {
  const dock = { escape: 'Ctrl+Alt+Shift+K' };
  assert.match(Look.wayBack({ dock, escape_taken: false }), /^Ctrl\+Alt\+Shift\+K turns the dock off/);
  assert.match(Look.wayBack({ dock, escape_taken: true }), /^Another program uses Ctrl\+Alt\+Shift\+K.*Choose another/);
});
test('grain, pictures and the cassette lie over the background, and go with it', () => {
  const s = Look.skin(skin({ noise: 40, picture: 'C:\\a.png' }), 1);
  assert.match(s.background, /^repeating-conic.*repeating-linear.*linear-gradient\(#1a1b1e8c, #1a1b1e8c\)$/);
  assert.equal(Look.skin(skin(), 1).background, '#1a1b1e8c');
  const c = Look.skin(skin({ cassette: true }), 1);
  assert.match(c['box-shadow'], /#9c9ea2.*#08080a.*#00000066/);
  assert.doesNotMatch(c['box-shadow'], /#ffffff33/, 'its frame takes the place of the border');
  assert.deepEqual(Look.skin(skin({ back: '#00000000', noise: 40, picture: 'C:\\a.png', cassette: true }), 1), {});
});
test('the preview shows the pieces that are on, and text only where there is room', () => {
  const words = (kind, o = {}, side = false) => Look.marks(kind, o, side).filter((m) => m[1]).map((m) => m[0].join('/'));
  assert.equal(Look.marks('apps', {}, false), null);
  assert.equal(Look.marks('controls', {}, false).length, 5);
  assert.equal(Look.marks('controls', { volume: false, mode: true, wsl: true }, false).length, 6);
  assert.deepEqual(words('controls', { numbers: true }), ['40%', '80%']);
  assert.deepEqual(words('stats', { gpu: true, memory: false }), ['CPU 12%', 'GPU 8%']);
  assert.deepEqual(words('stats', {}, true), ['CPU/12%', 'RAM/47%']);
  assert.equal(words('media').length, 1);
  assert.equal(words('media', {}, true).length, 0);
  assert.deepEqual(words('desktops', { names: true }, true), ['1', '2', '3']);
  assert.deepEqual(Look.marks('text', { text: ' ' }, false), []);
});

test('the Start key shows what is behind its sign, and a time of nothing is at once', () => {
  assert.equal(Look.start({}), 'start');
  assert.equal(Look.start(undefined), 'start');
  assert.equal(Look.start({ back: 'none' }), 'start');
  assert.equal(Look.start({ back: 'windows', motion: 'lively' }), 'start windows');
  assert.equal(Look.start({ back: 'accent' }), 'start accent');
  assert.equal(Look.start({ back: 'x" onload="' }), 'start');
  assert.deepEqual([Look.ms(0), Look.ms(90), Look.ms(1000)], ['At once', '90 ms', '1000 ms']);
});

test('the bin has the colours of the Start key unless Windows\' own is asked for', () => {
  assert.equal(Look.bin({}), 'bin windows');
  assert.equal(Look.bin(undefined), 'bin windows');
  assert.equal(Look.bin({ back: 'x" onload="' }), 'bin windows');
  assert.deepEqual(['windows', 'accent', 'none', 'plain'].map((back) => Look.bin({ back })), ['bin windows', 'bin accent', 'bin', 'app bin']);
  assert.ok(text.includes('bin: () => [') && text.includes("['plain', 'Windows\\' own bin']"));
});

test('the editor offers the times of growth, the Start key\'s look and the size of a space', () => {
  for (const k of ["slider('grow_in'", "slider('grow_out'", "k + '/back'", "k + '/motion'", "k + '/contrast'", "spacer: () => [slider(k + '/size'"]) assert.ok(text.includes(k), k);
  // The same words as the core reads.
  for (const word of ["['none', ", "['windows', ", "['accent', ", "['slow', ", "['lively', ", "['still', ", "['auto', ", "['light', ", "['dark', "]) assert.ok(text.includes(word), word);
});

test('the shortcut to the dock says what is true of it', () => {
  const said = (on, reveal, reveal_taken) => Look.reveals({ dock: { on, reveal }, reveal_taken });
  assert.match(said(true, '', false), /^None is set/);
  assert.match(said(true, 'Ctrl+Alt+Home', true), /^Another program uses Ctrl\+Alt\+Home/);
  assert.match(said(false, 'Ctrl+Alt+Home', false), /^Ctrl\+Alt\+Home brings every part/);
});

test('the weather says what it sends before anything is asked', () => {
  const words = (o, side) => Look.marks('weather', o, side).filter((m) => m[1]).map((m) => m[0].join('/'));
  assert.deepEqual(words({}), ['Town?']);
  assert.equal(Look.marks('weather', { town: 'Oslo' }).length, 2);
  assert.deepEqual(words({ town: 'Oslo', unit: 'f', range: false, wind: true, wind_unit: 'mph' }, true), ['37\u00b0', '9 mph']);
  assert.equal(Look.townName({ name: 'Oslo', region: '', country: 'NO' }), 'Oslo, Norway');
  assert.equal(Look.townName({ name: 'Bath', region: 'near Rome', country: 'US' }), 'Bath, near Rome, United States');
  const said = Look.weatherTerms('Oslo, Norway').join(' ');
  for (const part of [/MET Norway/, /position of Oslo, Norway, rounded to about a kilometre/, /internet address of this PC/, /keeps a log/, /never looked up/]) assert.match(said, part);
});
