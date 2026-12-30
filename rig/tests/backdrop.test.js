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
      if (k === 'createRadialGradient' || k === 'createLinearGradient') return (...at) => (drawn.push({ kind: 'glow', at }), { addColorStop(_, col) { drawn.push({ kind: 'stop', colour: col }); } });
      if (k === 'arc') return (x, y, r) => drawn.push({ kind: 'arc', x, y, r, alpha: o.globalAlpha, colour: o.fillStyle });
      if (k === 'stroke') return () => drawn.push({ kind: 'stroke', alpha: o.globalAlpha, colour: o.strokeStyle, width: o.lineWidth });
      if (k === 'moveTo' || k === 'lineTo') return (x, y) => drawn.push({ kind: 'to', x, y });
      if (k === 'setTransform') return (...to) => drawn.push({ kind: 'set', to });
      if (k === 'fillText') return (s, x, y) => drawn.push({ kind: 'text', s, x, y, alpha: o.globalAlpha });
      if (k === 'fillRect') return (x, y, w, h) => drawn.push({ kind: 'rect', x, y, w, h, alpha: o.globalAlpha });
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
  const context = vm.createContext(world);
  const Backdrop = vm.runInContext(before + source + '\nBackdrop', context);
  const frame = () => { drawn.length = 0; now += 40; next(now); return [...drawn]; };
  return { Backdrop, canvas, frame, context, document: world.document };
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

test('Starfield through the room is as plain to see as a sky of a screen\'s own', () => {
  const space = fs.readFileSync(path.join(__dirname, '..', 'ui', 'space.js'), 'utf8');
  const Space = vm.runInNewContext(space + '\nSpace');
  const mm = 25.4 / 96, mean = (list) => list.reduce((a, b) => a + b, 0) / list.length;
  // A screen as Windows has it, another the owner has pulled round to the side, and a small
  // one leant back under the main screen.
  const screens = [
    [2560, 1440, { x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 2560 * mm, height: 1440 * mm }],
    [2560, 2880, { x: -527.5, y: -29.4, z: 153.5, yaw: 43.97, pitch: 0, roll: 0, width: 440.4, height: 495.4 }],
    [1920, 720, { x: 7.9, y: -261.2, z: 51.1, yaw: 0, pitch: 27.5, roll: 0, width: 337.7, height: 126.7 }],
  ];
  for (const [w, h, place] of screens) {
    const own = stage(w, h);
    own.Backdrop.set('stars');
    const alone = own.frame().filter((d) => d.kind === 'arc');
    // The clock is stopped, since how many stars a screen has in view comes and goes a little.
    const room = stage(w, h, space, { Date: { now: () => 1798650000000 } });
    room.Backdrop.setRoom(() => ({ eye: [0, 0, 600], panel: Space.panel(place) }));
    room.Backdrop.set('stars');
    const shared = room.frame().filter((d) => d.kind === 'arc' && d.x >= 0 && d.x <= w && d.y >= 0 && d.y <= h);
    // A small screen is a small window, and one turned to the side looks across the stars'
    // way, so each has a smaller share of the sky than the one straight ahead.
    assert.ok(shared.length >= alone.length * 0.5, `${shared.length} stars on a ${w} by ${h} screen in the room, for ${alone.length} alone`);
    assert.ok(mean(shared.map((d) => d.r)) >= mean(alone.map((d) => d.r)) * 0.85, `as big: ${mean(shared.map((d) => d.r))} for ${mean(alone.map((d) => d.r))}`);
    assert.ok(mean(shared.map((d) => d.alpha)) >= mean(alone.map((d) => d.alpha)) * 0.85, 'as bright');
    // Light on the screen, as discs of that size and strength: no less than half a sky of its own.
    const light = (list) => list.reduce((sum, d) => sum + d.r * d.r * d.alpha, 0);
    assert.ok(light(shared) >= light(alone) * 0.5, `as much light: ${Math.round(light(shared))} for ${Math.round(light(alone))}`);
  }
});

test('a scene picked while the wallpaper is held still draws once, then keeps that frame', () => {
  for (const [name] of stage().Backdrop.names()) {
    const { Backdrop, frame } = stage(1920, 1080);
    Backdrop.hold(true);
    Backdrop.set(name);
    const first = frame();
    assert.ok(first.some((d) => d.kind === 'arc' || d.kind === 'stroke' || d.kind === 'stop' || d.kind === 'text' || d.kind === 'rect'), `${name} is on the screen though held`);
    assert.strictEqual(frame().length, 0, `${name} is then left as it is`);
    Backdrop.hold(false);
    assert.ok(frame().length > 0, `${name} moves again when let go`);
  }
});

test('a held scene draws again when its screen changes size', () => {
  const { Backdrop, canvas, frame } = stage(1920, 1080);
  Backdrop.hold(true);
  Backdrop.set('grid');
  assert.ok(frame().length > 0);
  assert.strictEqual(frame().length, 0);
  canvas.clientWidth = 2560; canvas.clientHeight = 1440;
  assert.ok(frame().length > 0, 'drawn for the new size');
  assert.strictEqual(canvas.width, 2560);
  assert.strictEqual(frame().length, 0);
});

// The wallpaper window's own page, with Ace Rig answering as it would for a screen that is
// held still from the moment the window opens, as the touchscreen under the dashboard is.
test('a wallpaper window that opens held, in the room, shows every scene it is given', async () => {
  const dir = path.join(__dirname, '..', 'ui');
  const page = fs.readFileSync(path.join(dir, 'space.js'), 'utf8') + '\n';
  const heard = {};
  const placed = { eye: [0, 0, 600], screen: { x: 7.9, y: -261.2, z: 51.1, yaw: 0, pitch: 27.5, roll: 0, width: 337.7, height: 126.7 } };
  const answers = { colour_app: '#ff4fd8', wallpaper_paused: true, wallpaper_panel: placed, wallpaper_get: { kind: 'scene', scene: 'rain', tune: { rain: { size: 2.2 } } } };
  const video = { hidden: true, dataset: {}, pause() {}, load() {}, removeAttribute() {}, play: () => Promise.resolve() };
  const s = stage(1920, 720, page, {
    window: { __TAURI__: { core: { invoke: (name) => Promise.resolve(answers[name]), convertFileSrc: (f) => f }, event: { listen: (name, f) => { (heard[name] ||= []).push(f); } } } },
  });
  // The page's script runs in the same world as the scenes.
  const run = (code) => vm.runInContext(code, s.context);
  s.document.getElementById = (id) => (id === 'video' ? video : s.canvas);
  s.document.documentElement.style = { setProperty() {} };
  run(fs.readFileSync(path.join(dir, 'wallpaper.js'), 'utf8'));
  const settle = () => new Promise((r) => setImmediate(r));
  await settle();
  const marks = (list) => list.length;
  assert.ok(marks(s.frame()) > 0, 'the scene it opened with is on the screen');
  assert.strictEqual(s.frame().length, 0, 'and is then held');
  for (const [name] of s.Backdrop.names()) {
    for (const f of heard.wallpaper) f({ payload: { kind: 'scene', scene: name, tune: {} } });
    await settle();
    assert.ok(marks(s.frame()) > 0, `${name} shows when picked while held`);
  }
  // Let go, it moves; a new place in the room does not stop it.
  answers.wallpaper_paused = false;
  for (const f of heard['wallpaper-pause']) f({});
  answers.wallpaper_panel = { ...placed, screen: { ...placed.screen, yaw: 30 } };
  for (const f of heard['wallpaper-screens']) f({});
  await settle();
  assert.ok(s.frame().length > 0);
  assert.ok(s.frame().length > 0);
});

// ---------- every scene as one scene across the screens ----------

const spaceSource = fs.readFileSync(path.join(__dirname, '..', 'ui', 'space.js'), 'utf8');
const SpaceForTests = vm.runInNewContext(spaceSource + '\nSpace');
const MM = 25.4 / 96;
// The owner's three screens: the main one as Windows has it, a tall one pulled round to the
// left, and the small touchscreen leant back under the main one.
const ROOM = [
  [2560, 1440, { x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 2560 * MM, height: 1440 * MM }],
  [2560, 2880, { x: -527.5, y: -29.4, z: 153.5, yaw: 43.97, pitch: 0, roll: 0, width: 440.4, height: 495.4 }],
  [1920, 720, { x: 7.9, y: -261.2, z: 51.1, yaw: 0, pitch: 27.5, roll: 0, width: 337.7, height: 126.7 }],
];
// A wallpaper window on one of them, with the clock stopped at a given second.
function windowOn([w, h, place], name, seconds = 1798650000, tune) {
  const s = stage(w, h, spaceSource + '\n', { Date: { now: () => seconds * 1000 } });
  s.Backdrop.setRoom(() => ({ eye: [0, 0, 600], panel: SpaceForTests.panel(place) }));
  s.Backdrop.set(name, tune && (() => tune));
  return s;
}
const marks = (list) => list.filter((d) => d.kind !== 'stop' && d.kind !== 'glow' && d.kind !== 'to' && d.kind !== 'set');

test('there is a Light trails scene, with settings of its own', () => {
  const { Backdrop } = stage();
  assert.ok(Backdrop.names().some(([name, label]) => name === 'trails' && label === 'Light trails'));
  assert.deepStrictEqual([...Backdrop.knobs('trails')].map(([k]) => k).sort(), ['colour', 'colour2', 'count', 'size', 'speed', 'strength']);
});

test('every scene shows on every screen of the room', () => {
  for (const [name] of stage().Backdrop.names()) {
    for (const screen of ROOM) {
      // Over a minute, since a trail or a band is not on every screen at every moment.
      let most = 0;
      for (let at = 0; at < 60; at += 4) most = Math.max(most, marks(windowOn(screen, name, 1798650000 + at).frame()).length);
      assert.ok(most >= 3, `${name} on the ${screen[0]} by ${screen[1]} screen: ${most} marks`);
    }
  }
});

test('the scenes that are in the room put lines on a screen wherever it is', () => {
  // The owner's three, one stacked above the main screen, and one behind the person.
  const above = [1920, 1080, { x: 0, y: 400, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 340 }];
  const behind = [1920, 1080, { x: 0, y: 0, z: 1400, yaw: 180, pitch: 0, roll: 0, width: 520, height: 290 }];
  for (const name of ['grid', 'trails']) {
    for (const screen of [...ROOM, above, behind]) {
      // A piece of the floor or ceiling is only stroked when it crosses the screen.
      const ends = windowOn(screen, name).frame().filter((d) => d.kind === 'stroke');
      assert.ok(ends.length >= 2, `${name} on the screen at ${screen[2].x}, ${screen[2].y}, ${screen[2].z}: ${ends.length} lines on it`);
    }
  }
});

test('two screens side by side show one wall: the same picture, each its own piece of it', () => {
  const left = [1920, 1080, { x: -600, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 337.5 }];
  const right = [1920, 1080, { x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 337.5 }];
  const a = windowOn(left, 'plasma').frame(), b = windowOn(right, 'plasma').frame();
  const glows = (list) => JSON.stringify(list.filter((d) => d.kind === 'glow'));
  assert.ok(a.some((d) => d.kind === 'glow'));
  assert.strictEqual(glows(a), glows(b), 'the glows are in the same places on the wall');
  // Each canvas is set so that its piece of the wall fills it, and the pieces meet.
  const edges = (list, w) => { const [sx, , , , dx] = list.find((d) => d.kind === 'set').to; return [(0 - dx) / sx, (w - dx) / sx]; };
  const [, joinA] = edges(a, 1920), [joinB, endB] = edges(b, 1920);
  assert.ok(Math.abs(joinA - joinB) < 1e-6, `${joinA} and ${joinB}`);
  assert.ok(Math.abs(joinB + endB) < 1e-6, 'the one straight ahead is centred on the wall');
  // Rain: a letter drawn by both is the same letter in the same place.
  const letters = (list) => new Map(list.filter((d) => d.kind === 'text').map((d) => [d.x + ',' + d.y, d.s]));
  const wide = [2560, 1080, { ...right[2], width: 800 }];
  const one = letters(windowOn(right, 'rain').frame()), two = letters(windowOn(wide, 'rain').frame());
  assert.ok(one.size > 50);
  for (const [at, s] of one) assert.strictEqual(two.get(at), s, `the letter at ${at}`);
});

test('with Windows set to reduce motion, the shared scenes still have something to show', () => {
  for (const name of ['scan', 'trails']) {
    const s = stage(2560, 1440, spaceSource + '\n', { matchMedia: () => ({ matches: true }) });
    s.Backdrop.setRoom(() => ({ eye: [0, 0, 600], panel: SpaceForTests.panel(ROOM[0][2]) }));
    s.Backdrop.set(name);
    const drawn = s.frame();
    if (name === 'scan') assert.ok(drawn.some((d) => d.kind === 'rect' && d.h > 5 && d.y < 190 && d.y + d.h > -190), 'a band is on the main screen');
    else assert.ok(drawn.some((d) => d.kind === 'stroke' && d.colour !== '#ff4fd8'), 'a trail is on the main screen');
  }
});

test('a held scene draws again when its screen is given a new place in the room', () => {
  const s = stage(1920, 1080, spaceSource + '\n');
  let room = { eye: [0, 0, 600], panel: SpaceForTests.panel(ROOM[0][2]) };
  s.Backdrop.setRoom(() => room);
  s.Backdrop.hold(true);
  s.Backdrop.set('grid');
  assert.ok(s.frame().length > 0);
  assert.strictEqual(s.frame().length, 0);
  room = { eye: [0, 0, 600], panel: SpaceForTests.panel(ROOM[1][2]) };
  assert.ok(s.frame().length > 0, 'drawn from the new place');
  assert.strictEqual(s.frame().length, 0);
});

test('in the room nothing is left to chance: two windows on one screen draw the same', () => {
  for (const [name] of stage().Backdrop.names()) {
    for (const screen of ROOM) {
      const one = windowOn(screen, name).frame(), two = windowOn(screen, name).frame();
      assert.ok(one.length > 0 || name === 'scan' || name === 'trails', name);
      assert.strictEqual(JSON.stringify(one), JSON.stringify(two), `${name} on the ${screen[0]} by ${screen[1]} screen`);
    }
  }
});

test('a scene in the room moves with the clock, and answers to its settings', () => {
  for (const [name] of stage().Backdrop.names()) {
    const now = JSON.stringify(windowOn(ROOM[0], name, 1798650000).frame());
    assert.notStrictEqual(now, JSON.stringify(windowOn(ROOM[0], name, 1798650007).frame()), `${name} moves`);
    assert.notStrictEqual(now, JSON.stringify(windowOn(ROOM[0], name, 1798650000, { strength: 3, size: 2.5, count: 2.5, colour: '#00e5ff', colour2: '#ffffff' }).frame()), `${name} is set`);
  }
});

test('Light trails draws on a screen that stands alone, and without the room\'s arithmetic', () => {
  const alone = stage(1920, 1080, spaceSource + '\n');
  alone.Backdrop.set('trails');
  assert.ok(alone.frame().filter((d) => d.kind === 'stroke').length > 50, 'the floor and the trails');
  const bare = stage(1920, 1080);
  bare.Backdrop.set('trails');
  assert.ok(bare.frame().length > 0, 'the page that has no room draws the plain grid instead');
});

test('a screen behind the person keeps a flat scene of its own', () => {
  const behind = [1920, 1080, { x: 0, y: 0, z: 1400, yaw: 180, pitch: 0, roll: 0, width: 520, height: 290 }];
  for (const name of ['rain', 'plasma', 'scan', 'pulse']) assert.ok(marks(windowOn(behind, name).frame()).length > 0, name);
});

// ---------- the alignment guide ----------

// A window showing the guide on a screen of the room.
function guideOn([w, h, place], more = {}) {
  const s = stage(w, h, spaceSource + '\n');
  s.Backdrop.setRoom(() => ({ eye: [0, 0, 600], panel: SpaceForTests.panel(place), screen: { name: 'Main', sized: 'guessed', ...place, ...more } }));
  s.Backdrop.set('guide');
  return s.frame();
}
// The lines of a frame, as pairs of ends.
function linesOf(list) {
  const out = [];
  for (let i = 0; i + 1 < list.length; i++) if (list[i].kind === 'to' && list[i + 1].kind === 'to') out.push([list[i], list[i + 1]]);
  return out;
}

test('the alignment guide is not a wallpaper to pick, and draws on every screen of the room', () => {
  const { Backdrop } = stage();
  assert.ok(!Backdrop.names().some(([name]) => name === 'guide'));
  for (const screen of ROOM) {
    const colours = new Set(guideOn(screen).filter((d) => d.kind === 'stroke').map((d) => d.colour));
    assert.ok(colours.has('#3a4a5c') && colours.has('#8fa3b8'), `the wall's squares on the ${screen[0]} by ${screen[1]} screen`);
    assert.ok(colours.has('#ff5ad1'), 'and a ring');
  }
  const main = new Set(guideOn(ROOM[0]).filter((d) => d.kind === 'stroke').map((d) => d.colour));
  assert.ok(main.has('#ffd23d') && main.has('#3de0ff'), 'eye height and the upright straight ahead, on the screen in front');
});

test('on a screen flat on the wall the guide\'s squares are 5 cm by the size the screen is set to', () => {
  // 600 mm across 2400 pixels: four pixels to the millimetre, so 200 pixels to a square.
  const flat = [2400, 1200, { x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 300 }];
  const uprights = linesOf(guideOn(flat)).filter(([a, b]) => Math.abs(a.x - b.x) < 1e-6 && Math.abs(a.y - b.y) > 1200).map(([a]) => Math.round(a.x * 1000) / 1000);
  const across = [...new Set(uprights)].sort((a, b) => a - b);
  assert.ok(across.length >= 12, `${across.length} uprights`);
  for (let i = 1; i < across.length; i++) assert.ok(Math.abs(across[i] - across[i - 1] - 200) < 0.01, `${across[i - 1]} to ${across[i]}`);
  assert.ok(across.includes(1200), 'one is straight ahead');
  // Told it is half as wide, the same screen draws its squares twice as far apart: the
  // pattern is the room's, so a wrong size shows against a tape measure.
  const half = [2400, 1200, { ...flat[2], width: 300, height: 150 }];
  const wide = [...new Set(linesOf(guideOn(half)).filter(([a, b]) => Math.abs(a.x - b.x) < 1e-6 && Math.abs(a.y - b.y) > 1200).map(([a]) => Math.round(a.x)))].sort((a, b) => a - b);
  assert.strictEqual(wide[1] - wide[0], 400);
});

test('the guide has a ruler in centimetres on each screen, and says what the screen is taken to be', () => {
  const flat = [2400, 1200, { x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 300 }];
  const drawn = guideOn(flat, { name: 'LG SDQHD', sized: 'screen' });
  // Ticks rise from the bottom edge every centimetre: 40 pixels apart here.
  const ticks = [...new Set(linesOf(drawn).filter(([a, b]) => a.y === 1200 && a.x === b.x && b.y < 1200 && b.y > 1100).map(([a]) => a.x))].sort((a, b) => a - b);
  assert.strictEqual(ticks.length, 61);
  assert.ok(ticks.every((x, i) => Math.abs(x - i * 40) < 1e-6));
  const words = drawn.filter((d) => d.kind === 'text').map((d) => d.s);
  for (const cm of ['10', '20', '50']) assert.ok(words.includes(cm), `the ${cm} cm mark is numbered`);
  assert.ok(words.includes('LG SDQHD'));
  assert.ok(words.includes('60.0 x 30.0 cm, 26.4 inches corner to corner'), words.join(' | '));
  assert.ok(words.includes('2400 x 1200 pixels, 102 to the inch'));
  // Where Windows has the page count in bigger pixels, the screen's own are what is told.
  assert.ok(guideOn([1600, 800, flat[2]], { pixels: [2400, 1200] }).some((d) => d.kind === 'text' && d.s === '2400 x 1200 pixels, 102 to the inch'));
  assert.ok(words.includes('Size as the screen reports it'));
  assert.ok(words.includes('10 cm each way'));
});

test('the guide\'s rings are round on a screen that faces the person, and a line meets itself across a join', () => {
  const S = SpaceForTests, eye = [0, 0, 600];
  const p = S.panel({ x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 300 });
  const far = [];
  S.ring(eye, 200, (a, b) => { const at = S.through(p, eye, a); far.push(Math.hypot((at[0] - 0.5) * 600, (at[1] - 0.5) * 300)); assert.ok(b); });
  assert.strictEqual(far.length, 96);
  assert.ok(far.every((d) => Math.abs(d - 200) < 1e-6), 'every point of the 20 cm ring is 20 cm from the middle of the glass');
  // The eye-height line on a screen turned to the side leaves it where it enters the next.
  const side = S.panel({ x: -520, y: 0, z: 160, yaw: 40, pitch: 0, roll: 0, width: 440, height: 300 });
  const corner = S.corners(side)[1], onWall = [eye[0] + (corner[0] - eye[0]) * 600 / (600 - corner[2]), 0, 0];
  const a = S.through(side, eye, onWall), b = S.through(side, eye, [onWall[0] - 400, 0, 0]);
  assert.ok(Math.abs(a[0] - 1) < 1e-6 && Math.abs(a[1] - 0.5) < 1e-6 && Math.abs(b[1] - 0.5) < 1e-6, 'eye height is the middle of a screen whose middle is at eye height, however it is turned');
});

test('a diagonal in inches gives a screen its width and height by its shape', () => {
  const S = SpaceForTests, size = S.fromDiagonal(27, 2560, 1440);
  assert.ok(Math.abs(size.width - 597.7) < 0.1 && Math.abs(size.height - 336.2) < 0.1, JSON.stringify(size));
  const square = S.fromDiagonal(10, 100, 100);
  assert.ok(Math.abs(square.width - square.height) < 1e-9 && Math.abs(Math.hypot(square.width, square.height) - 254) < 1e-9);
  assert.deepStrictEqual([...S.told({ name: '', sized: 'guessed', width: 508, height: 285.75 }, 1920, 1080)], ['A screen', '50.8 x 28.6 cm, 22.9 inches corner to corner', '1920 x 1080 pixels, 96 to the inch', 'Size guessed, at 96 pixels to the inch']);
});

test('the wallpaper window shows the guide while it is asked for, and its scene again after', async () => {
  const dir = path.join(__dirname, '..', 'ui'), heard = {};
  const screen = { name: 'Main', sized: 'guessed', x: 0, y: 0, z: 0, yaw: 0, pitch: 0, roll: 0, width: 600, height: 337.5 };
  const answers = { colour_app: '#ff4fd8', wallpaper_paused: true, wallpaper_panel: { eye: [0, 0, 600], screen, guide: false }, wallpaper_get: { kind: 'scene', scene: 'stars', tune: {} } };
  const video = { hidden: true, dataset: {}, pause() {}, load() {}, removeAttribute() {}, play: () => Promise.resolve() };
  const s = stage(1920, 1080, spaceSource + '\n', {
    window: { __TAURI__: { core: { invoke: (name) => Promise.resolve(answers[name]), convertFileSrc: (f) => f }, event: { listen: (name, f) => { (heard[name] ||= []).push(f); } } } },
  });
  s.document.getElementById = (id) => (id === 'video' ? video : s.canvas);
  s.document.documentElement.style = { setProperty() {} };
  vm.runInContext(fs.readFileSync(path.join(dir, 'wallpaper.js'), 'utf8'), s.context);
  const settle = () => new Promise((r) => setImmediate(r));
  const ask = async (guide, more = {}) => { answers.wallpaper_panel = { eye: [0, 0, 600], screen: { ...screen, ...more }, guide }; for (const f of heard['wallpaper-screens']) f({}); await settle(); return s.frame(); };
  await settle();
  assert.ok(s.frame().some((d) => d.kind === 'arc'), 'stars to begin with');
  // Held all the while, as a screen under a window is: the guide still comes and goes.
  const on = await ask(true);
  assert.ok(on.some((d) => d.kind === 'text' && d.s === '10 cm each way') && !on.some((d) => d.kind === 'arc'), 'the guide in place of the stars');
  const moved = await ask(true, { width: 500 });
  assert.ok(moved.some((d) => d.kind === 'text' && d.s.startsWith('50.0 x')), 'it follows a change of size while held');
  // A new scene picked meanwhile waits behind the guide.
  for (const f of heard.wallpaper) f({ payload: { kind: 'scene', scene: 'grid', tune: {} } });
  await settle();
  assert.ok(!s.frame().some((d) => d.kind === 'glow'));
  const off = await ask(false);
  assert.ok(off.some((d) => d.kind === 'glow') && !off.some((d) => d.kind === 'text'), 'the scene picked last is back');
});