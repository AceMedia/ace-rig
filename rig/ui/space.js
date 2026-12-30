// The room the screens are in, and how to look through a screen into it.
//
// x runs to the right, y up and z towards the person looking, in millimetres. A screen is a
// flat panel: its middle at x, y, z, turned by yaw (to the right, about the upright), pitch
// (leant back) and roll (clockwise as looked at), in degrees, with a real width and height.
// `src-tauri/src/space.rs` keeps the screens' places; this file is the arithmetic, shared by
// the wallpaper windows and the page that sets the room.

const Space = (() => {
  const rad = (d) => (d * Math.PI) / 180;
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

  // A screen ready to look through: its middle, the way its picture runs to the right and up,
  // and the way it faces, as unit lengths in the room.
  function panel(s) {
    const cy = Math.cos(rad(s.yaw || 0)), sy = Math.sin(rad(s.yaw || 0));
    const cp = Math.cos(rad(s.pitch || 0)), sp = Math.sin(rad(s.pitch || 0));
    const cr = Math.cos(rad(s.roll || 0)), sr = Math.sin(rad(s.roll || 0));
    // Roll about the way it faces, then lean back, then turn about the upright.
    const turn = ([x, y, z]) => {
      const x1 = x * cr + y * sr, y1 = -x * sr + y * cr;
      const y2 = y1 * cp + z * sp, z2 = -y1 * sp + z * cp;
      return [x1 * cy + z2 * sy, y2, -x1 * sy + z2 * cy];
    };
    return { c: [s.x || 0, s.y || 0, s.z || 0], r: turn([1, 0, 0]), u: turn([0, 1, 0]), n: turn([0, 0, 1]), w: Math.max(1, s.width || 1), h: Math.max(1, s.height || 1) };
  }

  // The four corners of a screen in the room: top left, top right, bottom right, bottom left.
  function corners(p) {
    const at = (a, b) => [0, 1, 2].map((i) => p.c[i] + p.r[i] * a * p.w / 2 + p.u[i] * b * p.h / 2);
    return [at(-1, 1), at(1, 1), at(1, -1), at(-1, -1)];
  }

  // Where a point in the room shows on a screen, for an eye at `eye`: across and down the
  // picture as 0..1 each (outside that is off the screen). Null when the point is not on the
  // far side of the eye from the screen's plane, so it cannot be seen through it.
  function through(p, eye, at) {
    const d = [at[0] - eye[0], at[1] - eye[1], at[2] - eye[2]];
    const go = dot(d, p.n), reach = (p.c[0] - eye[0]) * p.n[0] + (p.c[1] - eye[1]) * p.n[1] + (p.c[2] - eye[2]) * p.n[2];
    if (Math.abs(go) < 1e-9) return null;
    const t = reach / go;
    if (!(t > 0)) return null;
    const rel = [eye[0] + d[0] * t - p.c[0], eye[1] + d[1] * t - p.c[1], eye[2] + d[2] * t - p.c[2]];
    return [dot(rel, p.r) / p.w + 0.5, 0.5 - dot(rel, p.u) / p.h];
  }

  // ---------- a sky of stars that fills the room ----------
  // Every window works the same stars out from the same clock, so nothing has to be passed
  // between them for a star to leave one screen and come onto the next.

  // How far a star can be seen, how wide the sky is to each side of the eye, and how long the
  // run of sky is that the stars come down, all in millimetres.
  const SEEN = 8000, WIDE = 6000, LONG = 16000;
  // Stars in the whole sky at 100%. About one in thirty is in front of a desk screen at a time,
  // which is as many as a screen with a sky of its own has.
  const STARS = 14000;
  // Millimetres a second at 100% speed.
  const PACE = 600;

  // The same numbers every time, in every window.
  function dice(seed) {
    let a = seed >>> 0;
    return () => { a = (a + 0x6d2b79f5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  }

  let sky = null;
  // `count` stars: across, up and along the run, three numbers each. More stars are added to
  // the end, so the ones already there stay where they are.
  function stars(count) {
    const want = Math.max(1, Math.round(count));
    if (!sky || sky.length < want * 3) {
      const roll = dice(0xace5), all = new Float32Array(want * 3);
      for (let i = 0; i < want * 3; i += 3) { all[i] = (roll() * 2 - 1) * WIDE; all[i + 1] = (roll() * 2 - 1) * WIDE; all[i + 2] = roll() * LONG; }
      sky = all;
    }
    return sky;
  }

  // Calls `draw(across, down, near)` for every star that shows on the screen at `seconds` on
  // the clock: across and down as 0..1 of the picture, near as 0 (far off) to 1 (at the eye).
  // Most of a sky is far away, so near is not the plain distance: it is spread so that the
  // stars in view run evenly from small and far to big and near, as a sky of a screen's own
  // does. By the plain distance nearly all of them would be specks.
  // The stars come towards the person and on past them.
  function starsThrough(p, eye, seconds, speed, count, draw) {
    const all = stars(STARS * count), n = Math.round(STARS * count) * 3;
    const gone = (seconds * PACE * speed) % LONG;
    const reach = (p.c[0] - eye[0]) * p.n[0] + (p.c[1] - eye[1]) * p.n[1] + (p.c[2] - eye[2]) * p.n[2];
    const [nx, ny, nz] = p.n, [rx, ry, rz] = p.r, [ux, uy, uz] = p.u;
    // From the eye to the screen's middle, to measure from once the ray has met the plane.
    const mx = p.c[0] - eye[0], my = p.c[1] - eye[1], mz = p.c[2] - eye[2];
    for (let i = 0; i < n; i += 3) {
      const dx = all[i], dy = all[i + 1], dz = ((all[i + 2] + gone) % LONG) - LONG / 2;
      const far = dx * dx + dy * dy + dz * dz;
      if (far > SEEN * SEEN) continue;
      const go = dx * nx + dy * ny + dz * nz;
      if (go === 0) continue;
      const t = reach / go;
      if (!(t > 0)) continue;
      const x = dx * t - mx, y = dy * t - my, z = dz * t - mz;
      const across = (x * rx + y * ry + z * rz) / p.w + 0.5;
      if (across < -0.05 || across > 1.05) continue;
      const down = 0.5 - (x * ux + y * uy + z * uz) / p.h;
      if (down < -0.05 || down > 1.05) continue;
      draw(across, down, 1 - far / (SEEN * SEEN));
    }
  }

  // ---------- the wall round the person ----------
  // A flat scene, such as rain or bands of light, is hung on a wall that curves round the
  // person at arm's length. Each screen shows the piece of that wall it lies in front of, so
  // a band that leaves the bottom of one screen comes onto the top of the one below it.

  // How far off the wall is, in millimetres. A screen at this distance shows it life size.
  const ARM = 600;

  // Where on the wall a point in the room is seen: along it to the right, and down it.
  function bearing(eye, at) {
    const x = at[0] - eye[0], y = at[1] - eye[1], z = at[2] - eye[2];
    return [Math.atan2(x, -z) * ARM, -Math.atan2(y, Math.hypot(x, z)) * ARM];
  }

  // The piece of the wall a screen shows: { left, top, w, h } in millimetres, down the wall
  // being positive. It runs between the middles of the screen's edges, so two screens that
  // share an edge share it on the wall as well. Null for a screen seen from behind or edge on,
  // or one that is behind the person: that one keeps a scene of its own.
  function wall(p, eye) {
    const at = (a, b) => [0, 1, 2].map((i) => p.c[i] + p.r[i] * a * p.w / 2 + p.u[i] * b * p.h / 2);
    const left = bearing(eye, at(-1, 0))[0], right = bearing(eye, at(1, 0))[0];
    const top = bearing(eye, at(0, 1))[1], bottom = bearing(eye, at(0, -1))[1];
    // Its face has to be towards the person, and it cannot wrap round behind them.
    const facing = (p.c[0] - eye[0]) * p.n[0] + (p.c[1] - eye[1]) * p.n[1] + (p.c[2] - eye[2]) * p.n[2] < 0;
    if (!facing || !(right - left > 1) || !(bottom - top > 1) || right - left > Math.PI * ARM) return null;
    return { left, top, w: right - left, h: bottom - top };
  }

  // ---------- lines in the room ----------

  // A straight line in the room as it shows on a screen: its two ends as [across, down], with
  // the part that is not beyond the screen cut off. Null when none of it is.
  function line(p, eye, a, b) {
    const reach = (p.c[0] - eye[0]) * p.n[0] + (p.c[1] - eye[1]) * p.n[1] + (p.c[2] - eye[2]) * p.n[2];
    const side = reach < 0 ? -1 : 1, least = Math.abs(reach) * 0.05;
    const deep = (q) => side * ((q[0] - eye[0]) * p.n[0] + (q[1] - eye[1]) * p.n[1] + (q[2] - eye[2]) * p.n[2]);
    const da = deep(a), db = deep(b);
    if (da < least && db < least) return null;
    const cut = (from, to, f) => [0, 1, 2].map((i) => from[i] + (to[i] - from[i]) * f);
    if (da < least) a = cut(a, b, (least - da) / (db - da) + 1e-6);
    else if (db < least) b = cut(b, a, (least - db) / (da - db) + 1e-6);
    const A = through(p, eye, a), B = through(p, eye, b);
    return A && B ? [A, B] : null;
  }

  // The floor is a grid of squares this size, this far below the eye, running this far to
  // each side, this far behind the person and this far ahead.
  // The ceiling is the same grid, this far above the eye, for a screen that looks up.
  const SQUARE = 500, DROP = 450, RISE = 1400, ASIDE = 8000, BEHIND = 8000, AHEAD = 16000;

  // Calls `draw(a, b, near)` for every piece of the floor's lines that shows on the screen:
  // the two ends as [across, down], and near as 0 (far off) to 1 (at the person's feet).
  // `shift` slides the cross lines towards the person, in millimetres. `lift` is how far above
  // the eye the grid lies: the floor when it is left out.
  function floorThrough(p, eye, shift, draw, lift = -DROP) {
    const y = eye[1] + lift, slid = ((shift % SQUARE) + SQUARE) % SQUARE;
    const piece = (a, b) => {
      const seen = line(p, eye, a, b);
      if (!seen) return;
      const mx = (a[0] + b[0]) / 2 - eye[0], mz = (a[2] + b[2]) / 2 - eye[2];
      draw(seen[0], seen[1], Math.max(0, 1 - Math.hypot(mx, mz) / AHEAD));
    };
    // Lines running away from the person, in lengths so that each fades with its distance.
    for (let x = -ASIDE; x <= ASIDE; x += SQUARE) {
      for (let z = BEHIND; z > -AHEAD; z -= 2500) piece([eye[0] + x, y, eye[2] + z], [eye[0] + x, y, eye[2] + Math.max(-AHEAD, z - 2500)]);
    }
    // Lines across, in halves.
    for (let z = BEHIND + slid; z > -AHEAD; z -= SQUARE) {
      piece([eye[0] - ASIDE, y, eye[2] + z], [eye[0], y, eye[2] + z]);
      piece([eye[0], y, eye[2] + z], [eye[0] + ASIDE, y, eye[2] + z]);
    }
  }

  // ---------- trails of light on the floor ----------
  // Each trail runs along the floor's lines, turning square now and then, on a course that is
  // worked out once from its number. So every window knows where every trail is from the clock.

  // How long a trail's light lasts behind it, and how fast it goes at 100%, in millimetres.
  const TAIL = 7000, RUN = 2600;
  const courses = [];
  function course(i) {
    if (courses[i]) return courses[i];
    const roll = dice(0x7a11 + i * 977), turns = [[1, 0], [0, -1], [-1, 0], [0, 1]];
    let x = Math.round((roll() * 2 - 1) * 8) * SQUARE, z = -Math.round(2 + roll() * 18) * SQUARE, way = Math.floor(roll() * 4);
    const at = [[x, z]], far = [0];
    for (let n = 0; n < 48; n++) {
      // Turn left or right, and back towards the middle when the next run would leave the floor.
      let next = (way + (roll() < 0.5 ? 1 : 3)) % 4;
      const run = (1 + Math.floor(roll() * 6)) * SQUARE;
      const out = (w) => Math.abs(x + turns[w][0] * run) > 5000 || z + turns[w][1] * run > 500 || z + turns[w][1] * run < -11000;
      if (out(next)) next = (next + 2) % 4;
      if (out(next)) continue;
      way = next; x += turns[way][0] * run; z += turns[way][1] * run;
      at.push([x, z]); far.push(far[far.length - 1] + run);
    }
    return (courses[i] = { at, far, total: far[far.length - 1] });
  }

  // Calls `draw(a, b, bright, i)` for every piece of every trail that shows on the screen at
  // `seconds`: the two ends as [across, down], bright as 1 at the head down to 0 at the end of
  // its light, and the trail's number. A piece with `a` equal to `b` is the head itself.
  function trailsThrough(p, eye, seconds, count, draw) {
    const y = eye[1] - DROP + 4;
    for (let i = 0; i < count; i++) {
      const c = course(i);
      if (!(c.total > 0)) continue;
      // The whole course and then the time its light takes to die away, over and over.
      const head = (seconds * RUN + 9000 + i * 3700) % (c.total + TAIL);
      const from = Math.max(0, head - TAIL), to = Math.min(head, c.total);
      const spot = (d, n) => { const f = (d - c.far[n]) / (c.far[n + 1] - c.far[n]); return [eye[0] + c.at[n][0] + (c.at[n + 1][0] - c.at[n][0]) * f, y, eye[2] + c.at[n][1] + (c.at[n + 1][1] - c.at[n][1]) * f]; };
      for (let n = 0; n + 1 < c.at.length; n++) {
        if (c.far[n + 1] <= from || c.far[n] >= to) continue;
        // In short lengths, so that the light fades along a straight run.
        for (let d = Math.max(from, c.far[n]); d < Math.min(to, c.far[n + 1]); d += SQUARE) {
          const end = Math.min(to, c.far[n + 1], d + SQUARE), seen = line(p, eye, spot(d, n), spot(end, n));
          if (seen) draw(seen[0], seen[1], 1 - (head - (d + end) / 2) / TAIL, i);
          if (seen && end === head) { const tip = through(p, eye, spot(end, n)); if (tip) draw(tip, tip, 1, i); }
        }
      }
    }
  }

  // ---------- the alignment guide ----------

  // The guide's wall: the size of its squares and how far it runs each way, in millimetres.
  const GUIDE_SQUARE = 50, GUIDE_WIDE = 3000, GUIDE_TALL = 2000;

  // Calls `draw(a, b)` for each short length of a ring on that wall, `radius` round the point
  // straight ahead of the person.
  function ring(eye, radius, draw) {
    const steps = 96, at = (i) => [eye[0] + Math.cos((i / steps) * 2 * Math.PI) * radius, eye[1] + Math.sin((i / steps) * 2 * Math.PI) * radius, 0];
    for (let i = 0; i < steps; i++) draw(at(i), at(i + 1));
  }

  // What a screen is taken to be, in words, for the guide to show on it: its name, its size
  // and the pixels to the inch that makes of the `w` by `h` pixels it has.
  function told(s, w, h) {
    const inch = 25.4, one = (n) => (Math.round(n * 10) / 10).toFixed(1);
    const from = { set: 'Size set by you', screen: 'Size as the screen reports it', guessed: 'Size guessed, at 96 pixels to the inch' }[s.sized] || '';
    return [
      s.name || 'A screen',
      `${one(s.width / 10)} x ${one(s.height / 10)} cm, ${one(Math.hypot(s.width, s.height) / inch)} inches corner to corner`,
      `${w} x ${h} pixels, ${Math.round(w / (s.width / inch))} to the inch`,
      from,
    ].filter(Boolean);
  }

  // The width and height of a screen that measures `inches` from corner to corner and has
  // `across` by `down` pixels (or is that shape), in millimetres.
  function fromDiagonal(inches, across, down) {
    const long = Math.hypot(across, down) || 1, mm = inches * 25.4;
    return { width: (mm * across) / long, height: (mm * down) / long };
  }

  return { panel, corners, through, stars, starsThrough, dice, ring, told, fromDiagonal, GUIDE_SQUARE, GUIDE_WIDE, GUIDE_TALL, bearing, wall, line, floorThrough, course, trailsThrough, SEEN, WIDE, LONG, PACE, ARM, SQUARE, DROP, RISE, TAIL, RUN };
})();
