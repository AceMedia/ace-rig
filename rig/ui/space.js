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

  return { panel, corners, through, stars, starsThrough, SEEN, WIDE, LONG, PACE };
})();
