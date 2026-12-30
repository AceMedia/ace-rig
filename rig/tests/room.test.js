// The picture of the room on the page: the camera, picking, and the handles that move, turn
// and size a screen. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const read = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const { Room, Space } = vm.runInNewContext(read('space.js') + read('room.js') + '\n({ Room, Space })', { Math, Float32Array });

const W = 900, H = 460;
const near = (a, b, by = 1e-6) => Math.abs(a - b) < by;
const screen = (more = {}) => ({ id: 'a', name: 'A', here: true, set: false, main: false, x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 340, ...more });
const desk = () => ({ on: true, eye: [0, 0, 600], screens: [screen({ id: 'main', main: true }), screen({ id: 'side', x: 900, z: 300, yaw: -40 }), screen({ id: 'proj', x: -2500, y: 600, z: 800, yaw: 80, width: 2400, height: 1350 })] });
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
// A place turned about a line through `o`, the way a right hand's fingers curl.
function spun(p, o, axis, degrees) {
  const a = (degrees * Math.PI) / 180, v = [p[0] - o[0], p[1] - o[1], p[2] - o[2]], c = Math.cos(a), s = Math.sin(a), k = dot(axis, v) * (1 - c), x = cross(axis, v);
  return [0, 1, 2].map((i) => o[i] + v[i] * c + x[i] * s + axis[i] * k);
}

test('the camera has the whole room in view, and a spot in the picture leads back to its place', () => {
  const room = desk(), cam = Room.home(room), L = Room.lens(cam, W, H);
  for (const s of room.screens) for (const c of Space.corners(Space.panel(s))) {
    const at = Room.see(L, c);
    assert.ok(at && at[0] >= 0 && at[0] <= W && at[1] >= 0 && at[1] <= H, `${s.id} is in the picture`);
  }
  const you = Room.see(L, room.eye);
  assert.ok(you && you[0] >= 0 && you[0] <= W && you[1] >= 0 && you[1] <= H);
  // The line of sight through where a place shows passes through that place.
  const place = [420, -130, 77], at = Room.see(L, place), sight = Room.ray(L, at[0], at[1]);
  const to = [place[0] - sight.o[0], place[1] - sight.o[1], place[2] - sight.o[2]], far = Math.hypot(...to);
  assert.ok(near(dot(to, sight.d), far, 1e-6));
  assert.strictEqual(Room.see(L, [L.pos[0] - L.f[0] * 50, L.pos[1] - L.f[1] * 50, L.pos[2] - L.f[2] * 50]), null, 'nothing behind the camera shows');
});

test('looking round keeps the distance, sliding carries the room with the pointer, and zoom has ends', () => {
  const cam = Room.home(desk());
  const round = Room.orbit(cam, 140, -60), L0 = Room.lens(cam, W, H), L1 = Room.lens(round, W, H);
  const gone = (L) => Math.hypot(L.pos[0] - cam.at[0], L.pos[1] - cam.at[1], L.pos[2] - cam.at[2]);
  assert.ok(near(gone(L0), cam.far, 1e-6) && near(gone(L1), cam.far, 1e-6));
  assert.notDeepStrictEqual(L0.pos, L1.pos);
  assert.ok(Math.abs(Room.orbit(cam, 0, 1e6).up) < Math.PI / 2, 'it never goes over the top');
  // What was in the middle of the picture is 50 right and 30 down after sliding by that much.
  const slid = Room.pan(cam, W, H, 50, 30), at = Room.see(Room.lens(slid, W, H), cam.at);
  assert.ok(near(at[0], W / 2 + 50, 0.01) && near(at[1], H / 2 + 30, 0.01), `${at[0]}, ${at[1]}`);
  assert.ok(Room.zoom(cam, 1e-9).far >= 150 && Room.zoom(cam, 1e9).far <= 120000);
  assert.ok(near(Room.zoom(cam, 0.5).far, cam.far / 2));
  for (const where of ['above', 'front', 'side']) assert.ok(Room.see(Room.lens(Room.from(desk(), where), W, H), [0, 0, 0]), where);
});

test('a press picks the nearest screen under it, or the person, or nothing', () => {
  const room = desk(), L = Room.lens(Room.home(room), W, H);
  for (const s of room.screens) { const at = Room.see(L, [s.x, s.y, s.z]); assert.strictEqual(Room.under(room, L, at[0], at[1]), s.id); }
  const you = Room.see(L, room.eye);
  assert.strictEqual(Room.under(room, L, you[0] + 4, you[1] - 4), Room.EYE);
  assert.strictEqual(Room.under(room, L, 2, 2), '');
  // Two screens one behind the other: the one in front is picked.
  const two = { ...room, screens: [screen({ id: 'back', z: -400 }), screen({ id: 'front', z: 200 })] }, L2 = Room.lens(Room.from(two, 'front'), W, H);
  // Off to one side, since from the front the person is in the middle of the picture.
  const mid = Room.see(L2, [200, 100, 200]);
  assert.strictEqual(Room.under(two, L2, mid[0], mid[1]), 'front');
});

test('each mode has its handles, a finger takes one by its end, and they keep their size', () => {
  const room = desk(), L = Room.lens(Room.home(room), W, H);
  const keys = (mode, picked = 'side') => Array.from(Room.handles(room, picked, mode, L), (h) => h.key);
  assert.deepStrictEqual(keys('move'), ['x', 'y', 'z']);
  assert.deepStrictEqual(keys('turn'), ['yaw', 'pitch', 'roll']);
  assert.deepStrictEqual(keys('size'), ['size']);
  assert.deepStrictEqual(keys('turn', Room.EYE), ['x', 'y', 'z'], 'the person can only be moved');
  assert.deepStrictEqual(keys('move', 'nobody'), []);
  const list = Room.handles(room, 'side', 'move', L);
  for (const h of list) { const tip = h.line[1]; assert.strictEqual(Room.grab(list, tip[0] + 6, tip[1] - 6).key, h.key); }
  assert.strictEqual(Room.grab(list, 3, 3), null);
  // A handle that points nearly at the camera is short in the picture; the up arrow never is.
  for (const cam of [Room.home(room), Room.zoom(Room.home(room), 3), Room.zoom(Room.home(room), 0.4)]) {
    const Lz = Room.lens(cam, W, H), up = Room.handles(room, 'main', 'move', Lz).find((h) => h.key === 'y');
    const long = Math.hypot(up.line[1][0] - up.line[0][0], up.line[1][1] - up.line[0][1]);
    assert.ok(long > 70 && long < 100, `${long} pixels`);
  }
  const ring = Room.handles(room, 'side', 'turn', L).find((h) => h.key === 'yaw');
  assert.strictEqual(Room.grab(Room.handles(room, 'side', 'turn', L), ring.line[7][0], ring.line[7][1]).key !== undefined, true);
});

test('dragging an arrow moves the screen along that line and no other', () => {
  const room = desk(), L = Room.lens(Room.home(room), W, H), was = room.screens[1];
  for (const [key, i] of [['x', 0], ['y', 1], ['z', 2]]) {
    const handle = Room.handles(room, 'side', 'move', L).find((h) => h.key === key);
    // Press where 60 mm along the arrow shows, let go where 310 mm along it shows.
    const at = (mm) => Room.see(L, [0, 1, 2].map((j) => handle.o[j] + handle.d[j] * mm));
    const a = at(60), b = at(310), drag = Room.take(room, 'side', handle, L, a[0], a[1]);
    const more = Room.pull(drag, L, b[0], b[1], false), to = [more.x, more.y, more.z], from = [was.x, was.y, was.z];
    for (let j = 0; j < 3; j++) assert.ok(near(to[j] - from[j], j === i ? 250 : 0, 1e-6), `${key}: ${to[j] - from[j]}`);
    // In steps, it lands on a whole centimetre.
    const c = at(313.7), stepped = Room.pull(drag, L, c[0], c[1], true), now = [stepped.x, stepped.y, stepped.z][i];
    assert.ok(near(now / 10, Math.round(now / 10)), `${now}`);
  }
  // The person moves the same way.
  const handle = Room.handles(room, Room.EYE, 'move', L).find((h) => h.key === 'z');
  const a = Room.see(L, [0, 0, 650]), b = Room.see(L, [0, 0, 850]), more = Room.pull(Room.take(room, Room.EYE, handle, L, a[0], a[1]), L, b[0], b[1], false);
  assert.ok(near(more.eye[0], 0) && near(more.eye[1], 0) && near(more.eye[2], 800, 1e-6));
});

test('dragging a ring turns the screen as the ring shows, by the angle its name has', () => {
  const start = screen({ id: 'side', x: 900, z: 300, yaw: -40, pitch: 10, roll: 5 });
  const room = { on: true, eye: [0, 0, 600], screens: [start] };
  for (const cam of [Room.home(room), Room.orbit(Room.home(room), -260, 90), Room.from(room, 'above')]) {
    const L = Room.lens(cam, W, H);
    for (const handle of Room.handles(room, 'side', 'turn', L)) {
      // Follow a spot on the ring as it goes a little way round it.
      const e = cross(Math.abs(handle.d[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0], handle.d), l = Math.hypot(...e);
      // Seen edge on, a ring is dragged along the way it runs: start where it runs across the picture.
      let best = null;
      for (let step = 0; step < 24; step++) {
        const p0 = spun([0, 1, 2].map((i) => handle.o[i] + (e[i] / l) * handle.size), handle.o, handle.d, step * 15), a = Room.see(L, p0);
        const drag = Room.take(room, 'side', handle, L, a[0], a[1]);
        if (drag && (!best || (drag.flat && drag.flat.perRadian > best.drag.flat.perRadian))) best = { drag, p0 };
        if (drag && !drag.flat) break;
      }
      assert.ok(best, `${handle.key} can be taken somewhere on its ring`);
      const { drag, p0 } = best, by = drag.flat ? 6 : 25, b = Room.see(L, spun(p0, handle.o, handle.d, by));
      const more = Room.pull(drag, L, b[0], b[1], false), turned = { ...start, ...more };
      assert.deepStrictEqual(Object.keys(more), [handle.key], 'only that angle changes');
      // The screen's own three ways are where that turn about the ring's line puts them. A
      // ring read off the picture edge on is right to within a degree or so.
      const want = Space.panel(start), got = Space.panel(turned);
      for (const side of ['r', 'u', 'n']) {
        const there = spun(want[side], [0, 0, 0], handle.d, by);
        for (let i = 0; i < 3; i++) assert.ok(near(got[side][i], there[i], drag.flat ? 0.03 : 1e-6), `${handle.key} ${side}: ${got[side][i]} for ${there[i]}`);
      }
    }
  }
  // In steps, an angle lands on a multiple of five, and stays between -180 and 180.
  const L = Room.lens(Room.home(room), W, H), yaw = Room.handles(room, 'side', 'turn', L).find((h) => h.key === 'yaw');
  const p0 = [yaw.o[0] + 300, yaw.o[1], yaw.o[2]], a = Room.see(L, p0), b = Room.see(L, spun(p0, yaw.o, yaw.d, -163));
  const more = Room.pull(Room.take(room, 'side', yaw, L, a[0], a[1]), L, b[0], b[1], true);
  assert.strictEqual(more.yaw, 155, '-40 less 163 is -203, which is 157, which steps to 155');
  assert.deepStrictEqual([Room.wrap(190), Room.wrap(-190), Room.wrap(180), Room.wrap(540), Room.wrap(-45)], [-170, 170, 180, 180, -45]);
});

test('dragging the square sizes the screen and keeps its shape', () => {
  const room = desk(), L = Room.lens(Room.home(room), W, H), was = room.screens[1];
  const handle = Room.handles(room, 'side', 'size', L)[0];
  const at = (mm) => Room.see(L, [0, 1, 2].map((j) => handle.o[j] + handle.d[j] * mm));
  const a = at(200), b = at(500), drag = Room.take(room, 'side', handle, L, a[0], a[1]), more = Room.pull(drag, L, b[0], b[1], false);
  assert.ok(near(more.width, was.width * 2.5, 1e-6) && near(more.height, was.height * 2.5, 1e-6));
  assert.deepStrictEqual(Object.keys(more), ['width', 'height']);
  const tiny = at(-900), least = Room.pull(drag, L, tiny[0], tiny[1], false);
  assert.ok(least.width >= 50 && least.height >= 50, 'it cannot be pulled inside out');
});
