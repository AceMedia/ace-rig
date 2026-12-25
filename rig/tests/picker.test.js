// The colour maths behind the picker and Ace Rig's own accent. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const C = require('../ui/picker.js');
const Look = require('../ui/look.js');
const steps = [0, 17, 51, 102, 119, 153, 204, 238, 255];
const every = function* () { for (const r of steps) for (const g of steps) for (const b of steps) yield [r, g, b]; };

test('reads what people type and paste', () => {
  for (const [t, c] of [['#FF4fd8', [255, 79, 216, 255]], ['ff4fd880', [255, 79, 216, 128]], ['#abc', [170, 187, 204, 255]], ['255, 79 216', [255, 79, 216, 255]], ['rgb(1, 2, 3)', [1, 2, 3, 255]], ['rgba(1,2,3,.5)', [1, 2, 3, 128]], ['rgb(1 2 3 / 0%)', [1, 2, 3, 0]]]) assert.deepEqual(C.parse(t), c, t);
  for (const t of ['', '#12', '#12345', 'red', '256 0 0', '1 2', 'url(x)', null, undefined, {}]) assert.equal(C.parse(t), null, String(t));
});

test('hue, saturation and brightness lose nothing', () => {
  for (const c of every()) assert.deepEqual(C.fromHsv(...C.toHsv(c)), c);
  assert.equal(C.write([255, 79, 216, 255]), '#ff4fd8');
  assert.equal(C.write([255, 79, 216, 0]), '#ff4fd800');
});

test('gradients', () => {
  const stops = [{ at: 100, colour: '#ffffff' }, { at: 0, colour: '#000000' }];
  assert.deepEqual(C.along(stops, 50), [128, 128, 128, 255]);
  assert.deepEqual(C.along([{ at: 30, colour: '#010101' }, { at: 60, colour: '#020202' }], 0), [1, 1, 1, 255]);
  assert.equal(C.gap(stops), 50);
  assert.equal(C.gap([{ at: 0, colour: '#000000' }, { at: 20, colour: '#000000' }]), 60);
  assert.equal(C.css({ angle: 90, stops }), 'linear-gradient(90deg, #000000 0%, #ffffff 100%)');
  assert.ok(C.GRADIENTS.every(C.isGradient) && C.SETS.every(([, l]) => l.every(C.isColour)));
  assert.ok(!C.isGradient({ stops: [stops[0]] }) && !C.isGradient({ stops: [stops[0], { at: 1, colour: 'url(x)' }] }));
});

test('nothing is drawn at 0%', () => {
  assert.ok(!C.shows('#ff4fd800') && C.shows('#ff4fd801') && C.shows('#ff4fd8') && !C.shows('none'));
  assert.ok(C.shows({ angle: 0, stops: [{ at: 0, colour: '#00000000' }, { at: 100, colour: '#000000' }] }));
});

test('text on any solid colour can be read, and it is said where it cannot', () => {
  for (const c of every()) assert.ok(C.ink(C.write(c)).contrast >= 4.5, C.write(c));
  assert.ok(C.ink('#ffffff00').contrast < 4.5);
  assert.ok(C.ink({ angle: 0, stops: [{ at: 0, colour: '#000000' }, { at: 100, colour: '#ffffff' }] }).contrast < 4.5);
});

test('Ace Rig can be read in any accent, in both themes', () => {
  const themes = [[false, ['#1a1b1e', '#222327', '#2a2b30'], '#eeeef0'], [true, ['#f1f1f3', '#e6e6ea', '#dadae0'], '#232429']];
  for (const c of every()) for (const [light, backs, ink] of themes) {
    const v = Look.app(C.write(c), light), rgb = Look.rgb, name = C.write(c) + (light ? ' light' : ' dark');
    for (const b of backs) assert.ok(Look.contrast(rgb(v['--accent-text']), rgb(b)) >= 4.5, name + ' on ' + b);
    assert.ok(Look.contrast(rgb(v['--accent']), rgb(backs[0])) >= 2.95, name + ' cannot be seen');
    assert.ok(Look.contrast(rgb(v['--on-accent']), rgb(v['--accent'])) >= 4.4, name + ' keys');
    assert.ok(Look.contrast(rgb(ink), Look.over(rgb(v['--accent']), rgb(backs[0]), parseInt(v['--key-mix'], 10) / 100)) >= 4.5, name + ' held-down key');
  }
  assert.deepEqual(Look.app('', false), {});
  assert.deepEqual(Look.app(null, true), {});
});

test('the backgrounds the accent is measured against are those in app.css', () => {
  const css = require('node:fs').readFileSync(require('node:path').join(__dirname, '../ui/app.css'), 'utf8');
  for (const c of ['--bg: #1a1b1e; --bg-2: #222327; --bg-3: #2a2b30; --ink: #eeeef0', '--bg: #f1f1f3; --bg-2: #e6e6ea; --bg-3: #dadae0; --ink: #232429']) assert.ok(css.includes(c), c);
});

test('the tray menu can be read in any accent, on any taskbar', () => {
  for (const own of every()) for (const colour of ['#1c1c1c', '#f3f3f3', '#0067c0', '#7b0e0a', '#ffd34d']) for (const solid of [55, 100]) {
    const p = Look.panel({ matched: true, colour, accent: colour[1] !== '1' && colour !== '#f3f3f3', own: C.write(own), solid, blur: true, radius: 8, outline: 14 });
    for (const b of [[0, 0, 0], [255, 255, 255]]) assert.ok(Look.contrast(Look.rgb(p.vars['--accent-text']), Look.over(Look.rgb(p.vars['--bg']), b, p.solid)) >= 4.45, `${C.write(own)} on ${colour}`);
  }
});