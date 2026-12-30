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

// ---------- the wall round the person, the floor and the trails ----------

test('two screens that share an edge share it on the wall', () => {
  const left = Space.wall(Space.panel(screen({ x: -600 })), eye), right = Space.wall(Space.panel(screen()), eye);
  assert.ok(near(left.left + left.w, right.left), `${left.left + left.w} and ${right.left}`);
  const above = Space.wall(Space.panel(screen({ y: 300 })), eye);
  assert.ok(near(above.top + above.h, right.top), 'and one above the other');
  // Straight ahead at arm's length the wall is life size.
  assert.ok(Math.abs(right.w - 2 * Math.atan(0.5) * 600) < 1e-6 && near(right.left, -right.w / 2));
  assert.ok(right.top < 0 && near(right.top, -right.h / 2), 'down the wall is positive');
});

test('a screen turned to face the person has its own piece of the wall, further round', () => {
  const side = Space.wall(Space.panel(screen({ x: -527.5, z: 153.5, yaw: 43.97, width: 440, height: 495 })), eye);
  const front = Space.wall(Space.panel(screen()), eye);
  assert.ok(side && side.left + side.w / 2 < front.left, 'to the left of the one in front');
  assert.strictEqual(Space.wall(Space.panel(screen({ z: 1400, yaw: 180 })), eye), null, 'none for one behind the person');
  assert.strictEqual(Space.wall(Space.panel(screen({ yaw: 180 })), eye), null, 'or one seen from the back');
  assert.strictEqual(Space.wall(Space.panel(screen({ z: 1400, width: 520, height: 290 })), eye), null, 'or one behind the person that has not been turned round');
});

test('a line in the room is cut where it comes too near, and shows where its ends do', () => {
  const p = Space.panel(screen());
  const whole = Space.line(p, eye, [-300, -150, -600], [300, 150, -600]);
  assert.deepStrictEqual(Array.from(whole, (e) => Array.from(e, (n) => Math.round(n * 1e6) / 1e6)), [[0.25, 0.75], [0.75, 0.25]]);
  assert.strictEqual(Space.line(p, eye, [0, 0, 700], [50, 0, 900]), null, 'all of it behind the person');
  // From under the person's feet out to the horizon: the near end is cut, the far end is not.
  const cut = Space.line(p, eye, [0, -450, 2000], [0, -450, -9000]);
  assert.ok(cut && cut.flat().every(Number.isFinite));
  const far = Space.through(p, eye, [0, -450, -9000]);
  assert.ok(near(cut[1][0], far[0]) && near(cut[1][1], far[1]));
  assert.ok(cut[0][1] > 1, 'the near end is below the screen');
});

test('the floor lies below the horizon, and its far lines are the faint ones', () => {
  const p = Space.panel(screen()), pieces = [];
  Space.floorThrough(p, eye, 0, (a, b, close) => pieces.push([a, b, close]));
  assert.ok(pieces.length > 100);
  assert.ok(pieces.every(([a, b]) => a[1] > 0.5 - 1e-9 && b[1] > 0.5 - 1e-9), 'none of it above the middle of a screen at eye height');
  assert.ok(pieces.every(([, , close]) => close >= 0 && close <= 1));
  const onScreen = pieces.filter(([a, b]) => [a, b].some((e) => e[0] > 0 && e[0] < 1 && e[1] > 0 && e[1] < 1));
  assert.ok(onScreen.length > 40, `${onScreen.length} pieces in view`);
  // Slid by a whole square it is the same floor.
  const again = [];
  Space.floorThrough(p, eye, Space.SQUARE, (a, b) => again.push([a, b]));
  assert.strictEqual(JSON.stringify(again), JSON.stringify(pieces.map(([a, b]) => [a, b])));
});

test('a trail keeps to the floor\'s lines, turns square, and is the same in every window', () => {
  for (let i = 0; i < 12; i++) {
    const c = Space.course(i);
    assert.ok(c.at.length > 10 && c.total > 20000, `trail ${i} goes somewhere: ${c.total}`);
    for (let n = 0; n + 1 < c.at.length; n++) {
      const [x, z] = c.at[n], [x2, z2] = c.at[n + 1];
      assert.ok((x === x2) !== (z === z2), 'each run is along one line');
      assert.ok(x2 % Space.SQUARE === 0 && z2 % Space.SQUARE === 0, 'and ends on a crossing');
      assert.ok(Math.abs(x2) <= 5000 && z2 <= 500 && z2 >= -11000, 'on the floor');
      if (n > 0) assert.ok((c.at[n - 1][0] === x) !== (x === x2), 'with a square turn between runs');
    }
  }
  const other = vm.runInNewContext(read('space.js') + '\nSpace', { Math, Float32Array });
  assert.strictEqual(JSON.stringify(other.course(3)), JSON.stringify(Space.course(3)));
});

test('a trail is brightest at its head, fades behind it, and moves on with the clock', () => {
  const p = Space.panel(screen({ width: 4000, height: 3000 }));
  const at = (seconds) => { const all = []; Space.trailsThrough(p, eye, seconds, 1, (a, b, bright, i) => all.push({ a, b, bright, i, head: a === b })); return all; };
  // Part of the way down the first trail's course.
  const now = at(10), heads = now.filter((d) => d.head);
  assert.strictEqual(heads.length, 1);
  assert.ok(now.length > 5 && now.every((d) => d.bright > 0 && d.bright <= 1 && d.i === 0));
  const lines = now.filter((d) => !d.head);
  assert.ok(lines[lines.length - 1].bright > lines[0].bright, 'the newest piece is the brightest');
  const later = at(11).filter((d) => d.head)[0];
  assert.ok(Math.hypot(later.a[0] - heads[0].a[0], later.a[1] - heads[0].a[1]) > 0.001, 'the head has moved');
  // Once the course is run the light dies away and there is no head, then it starts again.
  const c = Space.course(0), end = (c.total + Space.TAIL / 2) / Space.RUN;
  assert.strictEqual(at(end).filter((d) => d.head).length, 0);
  assert.ok(at(end).length > 0, 'its light is still dying away');
  assert.strictEqual(JSON.stringify(at(10 + (c.total + Space.TAIL) / Space.RUN).length), JSON.stringify(now.length));
});

test('a trail that crosses from one screen to the next meets itself at the edge', () => {
  // Two screens side by side on the wall: a point on the floor seen at the right edge of the
  // left one is at the left edge of the right one, at the same height.
  const left = Space.panel(screen({ x: -600 })), right = Space.panel(screen());
  const y = eye[1] - Space.DROP;
  for (const z of [-900, -2500, -7000]) {
    // Where the ray through the shared edge meets the floor at this depth.
    const x = -300 * (600 - z) / 600, a = Space.through(left, eye, [x, y, z]), b = Space.through(right, eye, [x, y, z]);
    assert.ok(near(a[0], 1) && near(b[0], 0) && near(a[1], b[1]), `${a} and ${b}`);
  }
});