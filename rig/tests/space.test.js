// The screens in the room: looking through a screen, one sky across them all, and the page
// that places them. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const Space = vm.runInNewContext(read('space.js') + '\nSpace', { Math, Float32Array });
const Room = vm.runInNewContext(read('space.js') + read('room.js') + '\nRoom', { Math, Float32Array });

const near = (a, b, by = 1e-6) => Math.abs(a - b) < by;
const screen = (more = {}) => ({ id: 'a', name: 'A', here: true, set: false, main: false, x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 300, ...more });
const eye = [0, 0, 600];

test('a screen flat on the wall shows what is straight behind each part of it', () => {
  const p = Space.panel(screen());
  assert.deepStrictEqual([...Space.through(p, eye, [0, 0, -5000])].map((n) => Math.round(n * 1e6) / 1e6), [0.5, 0.5]);
  // Behind the top right corner, as far behind the wall as the eye is in front, twice as far out.
  const [across, down] = Space.through(p, eye, [600, 300, -600]);
  assert.ok(near(across, 1) && near(down, 0), `${across}, ${down}`);
  assert.strictEqual(Space.through(p, eye, [0, 0, 900]), null, 'a thing behind the eye is not seen through the screen');
});

test('the three angles turn a screen the way their names say', () => {
  const round = (v) => Array.from(v, (n) => Math.round(n * 1000) / 1000 + 0);
  assert.deepStrictEqual(round(Space.panel(screen({ yaw: 90 })).n), [1, 0, 0], 'turned to the right, it faces right');
  assert.deepStrictEqual(round(Space.panel(screen({ pitch: 90 })).n), [0, 1, 0], 'leant right back, it faces up');
  assert.deepStrictEqual(round(Space.panel(screen({ roll: 90 })).r), [0, -1, 0], 'rolled clockwise, its right edge points down');
  for (const s of [screen({ yaw: 33, pitch: -12, roll: 70 }), screen({ yaw: -140, pitch: 80, roll: -5 })]) {
    const p = Space.panel(s), dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for (const v of [p.r, p.u, p.n]) assert.ok(near(dot(v, v), 1));
    assert.ok(near(dot(p.r, p.u), 0) && near(dot(p.r, p.n), 0) && near(dot(p.u, p.n), 0));
  }
  const [tl, tr, br] = Space.corners(Space.panel(screen({ x: 100 })));
  assert.deepStrictEqual([tl, tr, br].map(round), [[-200, 150, 0], [400, 150, 0], [400, -150, 0]]);
});

test('a point on the join of two screens is on the edge of both, flat or angled', () => {
  const left = Space.panel(screen({ x: -300 }));
  // The right screen is hinged on the join and swung in towards the person.
  const swung = { yaw: -30 }, half = 300;
  const right = Space.panel(screen({ ...swung, x: half * Math.cos(Math.PI / 6), z: half * Math.sin(Math.PI / 6) }));
  for (const y of [-120, 0, 90]) {
    const a = Space.through(left, eye, [0, y, 0]), b = Space.through(right, eye, [0, y, 0]);
    assert.ok(near(a[0], 1) && near(b[0], 0, 1e-6), `${a[0]} and ${b[0]}`);
    assert.ok(near(a[1], b[1]), 'at the same height on both');
  }
  // A thing far behind them is on one or the other, never both, as it crosses.
  let both = 0, neither = 0;
  for (let x = -2000; x <= 2000; x += 10) {
    const a = Space.through(left, eye, [x, 0, -4000]), b = Space.through(right, eye, [x, 0, -4000]);
    const onA = a && a[0] >= 0 && a[0] < 1, onB = b && b[0] >= 0 && b[0] <= 1;
    if (onA && onB) both++;
    if (!onA && !onB && x > -1500 && x < 1500) neither++;
  }
  assert.deepStrictEqual([both, neither], [0, 0]);
});

test('every window works the same sky out from the clock, and stars cross a join in step', () => {
  const left = Space.panel(screen({ x: -300 })), right = Space.panel(screen({ x: 300 }));
  const seen = (p, at) => { const out = []; Space.starsThrough(p, eye, at, 1, 1, (x, y, n) => out.push([x, y, n])); return out; };
  assert.deepStrictEqual(seen(left, 1234.5), seen(left, 1234.5), 'the same at the same moment');
  assert.notDeepStrictEqual(seen(left, 1234.5).slice(0, 5), seen(left, 1235.5).slice(0, 5), 'and moving');
  assert.ok(seen(left, 10).length > 40, `${seen(left, 10).length} stars on a desk screen`);
  assert.ok(seen(left, 10).every(([, , n]) => n >= 0 && n <= 1));
  // One wide screen sees exactly what the two halves see between them.
  const wide = Space.panel(screen({ width: 1200 })), at = 77;
  const whole = seen(wide, at).filter(([x, y]) => x >= 0 && x <= 1 && y >= 0 && y <= 1).length;
  const halves = [...seen(left, at).filter(([x]) => x >= 0 && x < 1), ...seen(right, at).filter(([x]) => x >= 0 && x <= 1)].filter(([, y]) => y >= 0 && y <= 1).length;
  assert.strictEqual(halves, whole);
  // More stars keep the ones that were there.
  const few = Array.from(Space.stars(100).slice(0, 300));
  assert.deepStrictEqual(Array.from(Space.stars(5000).slice(0, 300)), few);
});

test('a screen turned to the side sees the stars go by, not come at it', () => {
  // On the person's right, facing back at them: the sky runs along it.
  const side = Space.panel(screen({ x: 900, z: 600, yaw: -90, width: 1200, height: 700 }));
  const at = (t) => { const m = new Map(); let i = 0; Space.starsThrough(side, eye, t, 1, 0.2, (x) => m.set(i++, x)); return m; };
  const a = [...at(50).values()], b = [...at(50.05).values()];
  const n = Math.min(a.length, b.length, 20);
  // Its picture runs to its own right, which is the way the stars travel: past the person.
  let towardsPerson = 0;
  for (let i = 0; i < n; i++) if (b[i] > a[i]) towardsPerson++;
  assert.ok(n > 5 && towardsPerson >= n - 2, `${towardsPerson} of ${n} drift the same way`);
});

test('the page lays the room flat three ways, and a drag moves what it should', () => {
  assert.deepStrictEqual([...Room.flat('above', [1, 2, 3])], [1, 3]);
  assert.deepStrictEqual([...Room.flat('front', [1, 2, 3])], [1, -2]);
  assert.deepStrictEqual([...Room.flat('side', [1, 2, 3])], [3, -2]);
  for (const v of ['above', 'front', 'side']) {
    const d = Room.moved(v, 7, -4), was = Room.flat(v, [10, 20, 30]), now = Room.flat(v, [10 + d[0], 20 + d[1], 30 + d[2]]);
    assert.deepStrictEqual([now[0] - was[0], now[1] - was[1]], [7, -4], v);
  }
  const room = { on: true, eye: [0, 0, 600], screens: [screen({ id: 'main', main: true }), screen({ id: 'side', x: 1500, z: 400, yaw: -60 })] };
  const f = Room.fit(room, 'above', 800, 320);
  for (const s of room.screens) {
    for (const c of Space.corners(Space.panel(s))) { const p = Room.flat('above', c), x = f.ox + p[0] * f.scale, y = f.oy + p[1] * f.scale; assert.ok(x >= 0 && x <= 800 && y >= 0 && y <= 320, 'everything is in the picture'); }
  }
  const spot = Room.flat('above', [1500, 0, 400]);
  assert.strictEqual(Room.nearest(room, 'above', f, f.ox + spot[0] * f.scale + 5, f.oy + spot[1] * f.scale - 5), 'side');
  assert.strictEqual(Room.nearest(room, 'above', f, f.ox + 0, f.oy + 600 * f.scale), Room.EYE);
  assert.strictEqual(Room.nearest(room, 'above', f, 2, 2), '');
});

test('only placed screens are kept, in millimetres, and lengths are shown in centimetres', () => {
  let room = { on: true, eye: [0, 0, 600], screens: [screen({ id: 'main' }), screen({ id: 'proj', name: 'Projector' })] };
  assert.deepStrictEqual(Object.keys(Room.kept(room).screens), []);
  room = Room.change(room, 'proj', { x: Room.typed('x', 250), yaw: Room.typed('yaw', -90), width: Room.typed('width', 240) });
  room = Room.change(room, Room.EYE, { eye: [0, 100, 900] });
  const kept = Room.kept(room);
  assert.deepStrictEqual(Object.keys(kept.screens), ['proj']);
  assert.deepStrictEqual([kept.screens.proj.x, kept.screens.proj.yaw, kept.screens.proj.width, kept.screens.proj.name, kept.eye[2]], [2500, -90, 2400, 'Projector', 900]);
  assert.deepStrictEqual([Room.shown('x', 2500), Room.shown('yaw', -90), Room.shown('width', 677.3)], [250, -90, 67.7]);
});
