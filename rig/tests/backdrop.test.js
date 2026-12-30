// The moving scenes: their settings, and a Starfield that can be seen. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '..', 'ui', 'backdrop.js'), 'utf8');

// A page with one canvas that notes what is drawn, and frames that come when asked for.
function stage(w = 2560, h = 1440, before = '', more = {}) {
  let next = null, now = 0;
  const drawn = [];
  const c = new Proxy({ globalAlpha: 1, fillStyle: '', strokeStyle: '' }, {
    get(o, k) {
      if (k in o) return o[k];
      if (k === 'createRadialGradient' || k === 'createLinearGradient') return () => ({ addColorStop(_, col) { drawn.push({ kind: 'stop', colour: col }); } });
      if (k === 'arc') return (x, y, r) => drawn.push({ kind: 'arc', x, y, r, alpha: o.globalAlpha, colour: o.fillStyle });
      if (k === 'stroke') return () => drawn.push({ kind: 'stroke', alpha: o.globalAlpha, colour: o.strokeStyle, width: o.lineWidth });
      return () => {};
    },
  });
  const canvas = { clientWidth: w, clientHeight: h, width: 0, height: 0, dataset: {}, isConnected: true, classList: { add() {} }, getContext: () => c };
  const world = {
    matchMedia: () => ({ matches: false }),
    getComputedStyle: () => ({ getPropertyValue: (n) => ({ '--accent': '#ff4fd8', '--hot': '#ffc23d', '--ink': '#eeeef0' }[n] || '') }),
    document: { documentElement: {}, hidden: false, body: { classList: { toggle() {} } }, getElementById: () => canvas, createElement: () => canvas },
    requestAnimationFrame: (f) => { next = f; return 1; }, cancelAnimationFrame() {}, setInterval: () => 0, clearInterval() {}, ...more,
  };
  const Backdrop = vm.runInNewContext(before + source + '\nBackdrop', world);
  const frame = () => { drawn.length = 0; now += 40; next(now); return [...drawn]; };
  return { Backdrop, canvas, frame };
}

test('settings that are missing or odd are the scene\'s own', () => {
  const { Backdrop } = stage();
  assert.deepStrictEqual({ ...Backdrop.tuned(undefined) }, { speed: 1, strength: 1, count: 1, size: 1, colour: '', colour2: '' });
  const t = Backdrop.tuned({ speed: 99, strength: -1, count: 'lots', size: 0.01, colour: 'red', colour2: '#12ABef' });
  assert.deepStrictEqual([t.speed, t.strength, t.count, t.size, t.colour, t.colour2], [4, 1, 1, 0.1, '', '#12ABef']);
});

test('Starfield as it comes is plain to see on a big screen', () => {
  const { Backdrop, frame } = stage(2560, 1440);
  Backdrop.set('stars');
  const stars = frame().filter((d) => d.kind === 'arc');
  assert.ok(stars.length > 250, `${stars.length} stars on show`);
  assert.ok(stars.every((s) => s.alpha >= 0.4 && s.r >= 0.8), 'no star is a faint speck');
  assert.ok(Backdrop.starCount(2560, 2880, 1) > Backdrop.starCount(1920, 720, 1), 'a bigger screen has more stars');
});

test('a change of settings shows on the next frame, without starting again', () => {
  const { Backdrop, frame } = stage(1920, 1080);
  let tune = {};
  Backdrop.set('stars', () => tune);
  const before = frame().filter((d) => d.kind === 'arc');
  tune = { count: 2, size: 2, strength: 0.5, colour: '#00ff00', colour2: '#0000ff' };
  const after = frame().filter((d) => d.kind === 'arc');
  assert.ok(after.length > before.length * 1.5, 'more stars');
  assert.ok(Math.max(...after.map((s) => s.r)) > Math.max(...before.map((s) => s.r)) * 1.5, 'bigger stars');
  assert.ok(Math.max(...after.map((s) => s.alpha)) <= 0.5, 'dimmer');
  assert.ok(after.every((s) => s.colour === '#00ff00' || s.colour === '#0000ff'), 'in the colours picked');
});

test('every scene has a speed, a strength and a colour to set, and draws at both ends of them', () => {
  for (const [name] of stage().Backdrop.names()) {
    const { Backdrop, frame } = stage(800, 600);
    const knobs = Backdrop.knobs(name).map(([k]) => k);
    for (const k of ['speed', 'strength', 'colour']) assert.ok(knobs.includes(k), `${name} has ${k}`);
    let tune = { speed: 0.1, strength: 0.1, count: 0.1, size: 0.1 };
    Backdrop.set(name, () => tune);
    frame();
    tune = { speed: 4, strength: 4, count: 4, size: 4, colour: '#102030', colour2: '#405060' };
    const drawn = frame();
    for (const d of drawn) if (d.kind === 'stop') assert.match(d.colour, /^#[0-9a-f]{6}([0-9a-f]{2})?$/i, `${name} gradient colour`);
    for (const d of drawn) if ('alpha' in d) assert.ok(d.alpha >= 0 && d.alpha <= 1, `${name} alpha`);
  }
  assert.strictEqual(stage().Backdrop.knobs('none').length, 0);
});

test('with a place in the room, Starfield is one sky across the screens', () => {
  const space = fs.readFileSync(path.join(__dirname, '..', 'ui', 'space.js'), 'utf8');
  const clock = { Date: { now: () => 5e9 } };
  const flat = (x, width) => ({ x, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width, height: 300 });
  const sky = (x, width, px) => {
    const { Backdrop, frame } = stage(px, 500, space, clock);
    const Space = vm.runInNewContext(space + '\nSpace');
    Backdrop.setRoom(() => ({ eye: [0, 0, 600], panel: Space.panel(flat(x, width)) }));
    Backdrop.set('stars');
    return frame().filter((d) => d.kind === 'arc' && d.y >= 0 && d.y <= 500);
  };
  const whole = sky(0, 1200, 2000), left = sky(-300, 600, 1000), right = sky(300, 600, 1000);
  const on = (list, from, to) => list.filter((d) => d.x >= from && d.x < to).map((d) => [Math.round(d.x), Math.round(d.y)]);
  assert.ok(on(whole, 0, 2000).length > 60, 'stars on show');
  // The left half of the wide screen is the left screen, and the right half the right one.
  assert.deepStrictEqual(on(left, 0, 1000), on(whole, 0, 1000));
  assert.deepStrictEqual(on(right, 0, 1000), on(whole, 1000, 2000).map(([x, y]) => [x - 1000, y]));
  // A window with no place in the room keeps a sky of its own.
  const { Backdrop, frame } = stage(1000, 500, space, clock);
  Backdrop.setRoom(() => null);
  Backdrop.set('stars');
  assert.ok(frame().some((d) => d.kind === 'arc'));
});