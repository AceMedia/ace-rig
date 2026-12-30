// The page part that places the screens in the room: a picture of the room in depth that can
// be looked round, with handles on the picked screen to move it, turn it and size it, and the
// same numbers to type. `space.js` has the arithmetic of a screen in the room and `space.rs`
// keeps what is set. Everything here is drawn on one canvas; there is no 3D library.
//
// Lengths are kept in millimetres and shown in centimetres. Angles are in degrees.

const Room = (() => {
  const PLACE = [['x', 'Across', 'cm'], ['y', 'Up', 'cm'], ['z', 'Towards you', 'cm']];
  const TURN = [['yaw', 'Turned to the right', '°'], ['pitch', 'Leant back', '°'], ['roll', 'Rolled clockwise', '°']];
  const SIZE = [['width', 'Width', 'cm'], ['height', 'Height', 'cm']];
  const MODES = [['move', 'Move'], ['turn', 'Turn'], ['size', 'Size']];
  const EYE = 'eye', EYE_HOME = [0, 0, 600];
  // Steps while snapping: a centimetre and five degrees.
  const STEP_MM = 10, STEP_DEG = 5;
  // The handles' length in the picture, and how near a press has to be to take one, in pixels.
  const REACH = 92, GRIP = 24;
  const RED = '#ff6b6b', GREEN = '#5fd47a', BLUE = '#6ba8ff';

  // ---------- arithmetic on places ----------
  const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
  const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const mul = (a, k) => [a[0] * k, a[1] * k, a[2] * k];
  const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const len = (a) => Math.hypot(a[0], a[1], a[2]);
  const unit = (a) => { const l = len(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
  const deg = (r) => (r * 180) / Math.PI;
  // An angle in degrees brought into -180 to 180.
  const wrap = (d) => { const t = ((((d + 180) % 360) + 360) % 360) - 180; return t === -180 && d > 0 ? 180 : t; };
  const step = (v, by, on) => (on ? Math.round(v / by) * by : v);

  // ---------- the camera ----------
  // It looks at `at` from `far` millimetres away, `round` radians to the right of straight in
  // front and `up` radians above level.

  // A camera that has every screen and the person in view, from in front and a little above.
  // `w` and `h` are the size of the picture it has to fit.
  const home = (room, w = 900, h = 430) => from(room, '', w, h);
  // The same room from straight above, in front or the side.
  function from(room, where, w = 900, h = 430) {
    const pts = [room.eye];
    for (const s of room.screens) pts.push(...Space.corners(Space.panel(s)));
    const low = [0, 1, 2].map((i) => Math.min(...pts.map((p) => p[i]))), high = [0, 1, 2].map((i) => Math.max(...pts.map((p) => p[i])));
    const at = mul(add(low, high), 0.5), size = Math.max(600, len(sub(high, low)));
    const look = where === 'above' ? { round: 0, up: Math.PI / 2 - 0.001 } : where === 'front' ? { round: 0, up: 0 } : where === 'side' ? { round: Math.PI / 2, up: 0 } : { round: 0.5, up: 0.4 };
    let cam = { at, far: size * 0.7, ...look };
    // Back off until everything is inside the picture with room for the names.
    for (let n = 0; n < 60; n++) {
      const L = lens(cam, w, h), edge = 34;
      if (pts.every((p) => { const s = see(L, p); return s && s[0] >= edge && s[0] <= w - edge && s[1] >= edge && s[1] <= h - edge; })) break;
      cam = { ...cam, far: cam.far * 1.08 };
    }
    return cam;
  }

  const UP_MOST = Math.PI / 2 - 0.001;
  // Looking round: a drag of dx, dy pixels swings the camera about what it looks at.
  const orbit = (cam, dx, dy) => ({ ...cam, round: cam.round - dx * 0.008, up: Math.max(-UP_MOST, Math.min(UP_MOST, cam.up + dy * 0.008)) });
  // Coming closer (by < 1) or going back, kept between a hand's width and the far end of a hall.
  const zoom = (cam, by) => ({ ...cam, far: Math.max(150, Math.min(120000, cam.far * by)) });

  // What the camera sees with, for a picture of w by h: where it is, the three ways it looks
  // (ahead, to its right and up), and how many pixels a millimetre is at one millimetre away.
  function lens(cam, w, h) {
    const cu = Math.cos(cam.up), pos = add(cam.at, mul([Math.sin(cam.round) * cu, Math.sin(cam.up), Math.cos(cam.round) * cu], cam.far));
    const f = unit(sub(cam.at, pos)), r = unit(cross(f, [0, 1, 0])), u = cross(r, f);
    return { pos, f, r, u, k: (Math.min(w, h * 1.6) / 2) / Math.tan(0.42), w, h };
  }
  // Sliding the view: a drag of dx, dy pixels carries what is looked at with the pointer.
  function pan(cam, w, h, dx, dy) {
    const L = lens(cam, w, h), by = cam.far / L.k;
    return { ...cam, at: add(cam.at, add(mul(L.r, -dx * by), mul(L.u, dy * by))) };
  }
  // How far ahead of the camera a place is.
  const ahead = (L, p) => dot(sub(p, L.pos), L.f);
  // Where a place shows in the picture, with how far ahead it is. Null when it is behind.
  function see(L, p) {
    const v = sub(p, L.pos), z = dot(v, L.f);
    if (z < 1) return null;
    return [L.w / 2 + (dot(v, L.r) * L.k) / z, L.h / 2 - (dot(v, L.u) * L.k) / z, z];
  }
  // The line of sight through a spot in the picture: where it starts and which way it goes.
  const ray = (L, x, y) => ({ o: L.pos, d: unit(add(mul(L.f, L.k), add(mul(L.r, x - L.w / 2), mul(L.u, L.h / 2 - y)))) });

  // A shape's outline as it shows, with whatever is behind the camera cut away.
  function outline(L, pts) {
    const NEAR = 5, out = [];
    for (let i = 0; i < pts.length; i++) {
      const a = pts[i], b = pts[(i + 1) % pts.length], za = ahead(L, a), zb = ahead(L, b);
      if (za >= NEAR) out.push(a);
      if ((za >= NEAR) !== (zb >= NEAR)) out.push(add(a, mul(sub(b, a), (NEAR - za) / (zb - za))));
    }
    return out.map((p) => see(L, p)).filter(Boolean);
  }

  // ---------- the handles ----------

  // How far along a line (from `o`, the way `d` points, a unit length) the place is that comes
  // nearest a line of sight. Null when the two run side by side.
  function along(o, d, sight) {
    const w = sub(o, sight.o), b = dot(d, sight.d), lack = 1 - b * b;
    if (lack < 1e-6) return null;
    return (b * dot(sight.d, w) - dot(d, w)) / lack;
  }
  // Where a line of sight meets the flat through `o` that faces `n`. Null when it never does.
  function meets(o, n, sight) {
    const go = dot(sight.d, n);
    if (Math.abs(go) < 1e-6) return null;
    const t = dot(sub(o, sight.o), n) / go;
    return t > 0 ? add(sight.o, mul(sight.d, t)) : null;
  }
  // Two ways across the flat that faces `axis`, square to each other, to measure a turn in.
  function across(axis) {
    const e1 = unit(cross(Math.abs(axis[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0], axis));
    return [e1, cross(axis, e1)];
  }
  // The angle, in degrees, of a spot in the picture about `axis` through `o`: it grows the way
  // a right hand's fingers curl when its thumb points along the axis. Null where the line of
  // sight never meets the flat the ring lies in.
  function angle(L, o, axis, x, y) {
    const p = meets(o, axis, ray(L, x, y));
    if (!p) return null;
    const [e1, e2] = across(axis), v = sub(p, o);
    return deg(Math.atan2(dot(v, e2), dot(v, e1)));
  }
  // A ring seen nearly edge on is a line in the picture, and an angle cannot be read off it.
  const edgeOn = (L, o, axis) => Math.abs(dot(axis, unit(sub(L.pos, o)))) < 0.3;
  // For such a ring: the way the ring runs in the picture at the spot nearest the press, and
  // how many pixels along that a turn of one radian is. Dragging along it turns the ring.
  // Null where the ring runs straight at the camera there, so no drag could say anything.
  function slide(L, handle, x, y) {
    // Edge on, the near and far halves of the ring lie over each other: the near one is meant.
    const gaps = handle.line.map((p) => Math.hypot(p[0] - x, p[1] - y)), least = Math.min(...gaps);
    let i = 0;
    handle.line.forEach((p, n) => { if (gaps[n] <= least + 6 && (gaps[i] > least + 6 || p[2] < handle.line[i][2])) i = n; });
    const a = (i / (handle.line.length - 1)) * Math.PI * 2, [e1, e2] = across(handle.d), bit = 0.05;
    const on = (t) => see(L, add(handle.o, add(mul(e1, Math.cos(t) * handle.size), mul(e2, Math.sin(t) * handle.size))));
    const here = on(a), next = on(a + bit);
    if (!here || !next) return null;
    const tx = next[0] - here[0], ty = next[1] - here[1], long = Math.hypot(tx, ty);
    return long / bit < 12 ? null : { x, y, tx: tx / long, ty: ty / long, perRadian: long / bit };
  }

  // The thing that is picked, as the handles need it: its middle, and for a screen its panel.
  function held(room, picked) {
    if (picked === EYE) return { o: room.eye, eye: true };
    const s = room.screens.find((k) => k.id === picked);
    return s ? { o: [s.x, s.y, s.z], s, p: Space.panel(s) } : null;
  }

  // The handles on the picked thing in a mode. Each has what it changes (`key`), the line it
  // moves along or turns about (`d`), which way a turn counts (`sign`), its colour, and its
  // shape in the picture as a run of spots (`line`). They keep one size in the picture however
  // far away the thing is.
  function handles(room, picked, mode, L) {
    const h = held(room, picked);
    if (!h || !see(L, h.o)) return [];
    const size = (REACH * ahead(L, h.o)) / L.k, out = [];
    const shaft = (key, d, colour) => out.push({ kind: 'move', key, o: h.o, d, colour, line: [h.o, add(h.o, mul(d, size))].map((p) => see(L, p)) });
    if (mode === 'move' || h.eye) {
      shaft('x', [1, 0, 0], RED); shaft('y', [0, 1, 0], GREEN); shaft('z', [0, 0, 1], BLUE);
    } else if (mode === 'turn') {
      // The upright, then the screen's own right once it is turned, then the way it faces.
      const yaw = (h.s.yaw * Math.PI) / 180, right = [Math.cos(yaw), 0, -Math.sin(yaw)];
      for (const [key, d, sign, colour] of [['yaw', [0, 1, 0], 1, GREEN], ['pitch', right, -1, RED], ['roll', h.p.n, -1, BLUE]]) {
        const [e1, e2] = across(d), line = [];
        for (let i = 0; i <= 48; i++) { const a = (i / 48) * Math.PI * 2; line.push(see(L, add(h.o, add(mul(e1, Math.cos(a) * size), mul(e2, Math.sin(a) * size))))); }
        out.push({ kind: 'turn', key, o: h.o, d, sign, colour, line, size });
      }
    } else {
      // Out towards the top right corner: pulling it out makes the screen bigger.
      const d = unit(add(mul(h.p.r, h.p.w), mul(h.p.u, h.p.h)));
      out.push({ kind: 'size', key: 'size', o: h.o, d, colour: '', line: [h.o, add(h.o, mul(d, size))].map((p) => see(L, p)) });
    }
    // An arrow that points nearly at the camera is a dot: it is left out, since the least
    // drag of it would send the screen a long way.
    const long = (k) => k.kind === 'turn' || Math.hypot(k.line[1][0] - k.line[0][0], k.line[1][1] - k.line[0][1]) >= 22;
    return out.filter((k) => k.line.every(Boolean) && long(k));
  }

  // How far a spot is from a stretch between two spots in the picture.
  function gap(x, y, a, b) {
    const dx = b[0] - a[0], dy = b[1] - a[1], l = dx * dx + dy * dy;
    const t = l ? Math.max(0, Math.min(1, ((x - a[0]) * dx + (y - a[1]) * dy) / l)) : 0;
    return Math.hypot(x - a[0] - dx * t, y - a[1] - dy * t);
  }
  // The handle under a spot, if one is within a finger's reach. An arrow is taken by its outer
  // two thirds, so the three do not fight over the middle where they meet.
  function grab(list, x, y, reach = GRIP) {
    let best = null, least = reach;
    for (const h of list) {
      let d = Infinity;
      if (h.kind === 'turn') for (let i = 1; i < h.line.length; i++) d = Math.min(d, gap(x, y, h.line[i - 1], h.line[i]));
      else if (h.kind === 'size') d = Math.hypot(x - h.line[1][0], y - h.line[1][1]);
      else { const [a, b] = h.line; d = gap(x, y, [a[0] + (b[0] - a[0]) / 3, a[1] + (b[1] - a[1]) / 3], b); }
      if (d < least) { least = d; best = h; }
    }
    return best;
  }

  // Where a drag of a handle starts: what the thing was, and where on the handle the press was.
  function take(room, picked, handle, L, x, y) {
    const h = held(room, picked), flat = handle.kind === 'turn' && edgeOn(L, handle.o, handle.d) ? slide(L, handle, x, y) : null;
    if (handle.kind === 'turn' && edgeOn(L, handle.o, handle.d) && !flat) return null;
    const at = flat ? 0 : handle.kind === 'turn' ? angle(L, handle.o, handle.d, x, y) : along(handle.o, handle.d, ray(L, x, y));
    if (at == null || (handle.kind === 'size' && at < 1)) return null;
    return { handle, at, flat, was: h.eye ? { eye: [...room.eye] } : { ...h.s } };
  }
  // What the thing becomes when the pointer is at x, y: only what the handle changes. Null
  // when the spot says nothing, as when the line of sight runs along the handle.
  function pull(drag, L, x, y, snap) {
    const { handle, was } = drag;
    if (handle.kind === 'turn') {
      const f = drag.flat, now = f ? deg(((x - f.x) * f.tx + (y - f.y) * f.ty) / f.perRadian) : angle(L, handle.o, handle.d, x, y);
      if (now == null) return null;
      return { [handle.key]: wrap(step(was[handle.key] + wrap(now - drag.at) * handle.sign, STEP_DEG, snap)) };
    }
    const now = along(handle.o, handle.d, ray(L, x, y));
    if (now == null) return null;
    if (handle.kind === 'size') {
      // Between the smallest and largest either side may be, so the shape is kept.
      const least = 50 / Math.min(was.width, was.height), most = 20000 / Math.max(was.width, was.height);
      const width = Math.max(was.width * least, Math.min(was.width * most, step(was.width * (now / drag.at), STEP_MM, snap)));
      return { width, height: (was.height * width) / was.width };
    }
    const i = 'xyz'.indexOf(handle.key), from = was.eye || [was.x, was.y, was.z], to = [...from];
    to[i] = step(from[i] + (now - drag.at), STEP_MM, snap);
    return was.eye ? { eye: to } : { x: to[0], y: to[1], z: to[2] };
  }

  // What is under a spot in the picture: the nearest screen it falls inside, or the person,
  // or nothing.
  function under(room, L, x, y) {
    let best = '', least = Infinity;
    const you = see(L, room.eye);
    if (you && Math.hypot(you[0] - x, you[1] - y) < GRIP) { best = EYE; least = you[2]; }
    for (const s of room.screens) {
      const p = Space.panel(s), shape = outline(L, Space.corners(p)), mid = see(L, p.c);
      if (shape.length < 3 || !mid || mid[2] >= least) continue;
      let inside = false;
      for (let i = 0, j = shape.length - 1; i < shape.length; j = i++) {
        const a = shape[i], b = shape[j];
        if ((a[1] > y) !== (b[1] > y) && x < ((b[0] - a[0]) * (y - a[1])) / (b[1] - a[1]) + a[0]) inside = !inside;
      }
      // A screen seen edge on is a line: take it when the press is close to that line.
      if (!inside) inside = shape.some((a, i) => gap(x, y, a, shape[(i + 1) % shape.length]) < 10);
      if (inside) { best = s.id; least = mid[2]; }
    }
    return best;
  }

  // ---------- what is kept ----------

  // The room with one thing changed. Changing a screen makes its place the user's own.
  function change(room, id, more) {
    if (id === EYE) return { ...room, eye: more.eye };
    return { ...room, screens: room.screens.map((s) => (s.id === id ? { ...s, ...more, set: true, sized: 'width' in more || 'height' in more ? 'set' : s.sized } : s)) };
  }
  // What goes in the settings: only the screens somebody has placed.
  function kept(room) {
    const screens = {};
    for (const s of room.screens) if (s.set) screens[s.id] = { name: s.name, x: s.x, y: s.y, z: s.z, yaw: s.yaw, pitch: s.pitch, roll: s.roll, width: s.width, height: s.height };
    return { on: !!room.on, eye: [...room.eye], screens };
  }
  // A length or an angle as it is shown, and what is typed as it is kept.
  const shown = (key, v) => (TURN.some(([k]) => k === key) ? Math.round(v * 10) / 10 : Math.round(v) / 10);
  const typed = (key, v) => (TURN.some(([k]) => k === key) ? v : v * 10);

  // ---------- the picture ----------
  function paint(canvas, room, cam, picked, mode, hot) {
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return null;
    const dpr = Math.max(1, Math.min(3, window.devicePixelRatio || 1));
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
    const c = canvas.getContext('2d'), cs = getComputedStyle(document.documentElement), v = (n, or) => cs.getPropertyValue(n).trim() || or;
    const accent = v('--accent', '#ff4fd8'), ink = v('--ink', '#eeeef0'), muted = v('--muted', '#9a9aa5');
    const L = lens(cam, w, h);
    c.setTransform(dpr, 0, 0, dpr, 0, 0);
    c.clearRect(0, 0, w, h);
    c.font = '12px system-ui, sans-serif'; c.textAlign = 'center'; c.lineJoin = 'round'; c.lineCap = 'round';
    const path = (pts, shut) => { c.beginPath(); pts.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y))); if (shut) c.closePath(); };

    // A floor of half metre squares under the lowest thing, to give the room some depth.
    const panels = room.screens.map((s) => ({ s, p: Space.panel(s) }));
    const floor = Math.min(room.eye[1], ...panels.flatMap(({ p }) => Space.corners(p).map((k) => k[1]))) - 100;
    const span = Math.ceil(Math.max(3000, cam.far * 0.9) / 500) * 500, cx = Math.round(cam.at[0] / 500) * 500, cz = Math.round(cam.at[2] / 500) * 500;
    c.strokeStyle = muted; c.lineWidth = 1; c.globalAlpha = 0.22;
    for (let d = -span; d <= span; d += 500) {
      for (const pts of [[[cx + d, floor, cz - span], [cx + d, floor, cz + span]], [[cx - span, floor, cz + d], [cx + span, floor, cz + d]]]) {
        const shape = outline(L, pts);
        if (shape.length >= 2) { path(shape.slice(0, 2)); c.stroke(); }
      }
    }
    c.globalAlpha = 1;

    // Far things first, so near ones are drawn over them.
    const things = panels.map(({ s, p }) => ({ s, p, z: ahead(L, p.c) }));
    things.push({ you: true, z: ahead(L, room.eye) });
    things.sort((a, b) => b.z - a.z);
    for (const t of things) {
      if (t.you) {
        const you = see(L, room.eye), foot = see(L, [room.eye[0], floor, room.eye[2]]), on = picked === EYE;
        if (!you) continue;
        if (foot) { c.strokeStyle = muted; c.globalAlpha = 0.5; c.lineWidth = 1; path([you, foot]); c.stroke(); c.globalAlpha = 1; }
        c.beginPath(); c.arc(you[0], you[1], 9, 0, 6.2832); c.fillStyle = on ? accent : muted; c.fill();
        c.fillStyle = on ? accent : ink; c.fillText('You', you[0], you[1] + 26);
        continue;
      }
      const { s, p } = t, on = s.id === picked, shape = outline(L, Space.corners(p));
      if (shape.length < 3) continue;
      // The back of a screen is drawn fainter than its face.
      const facing = dot(p.n, sub(L.pos, p.c)) >= 0;
      c.globalAlpha = s.here ? 1 : 0.45;
      path(shape, true);
      c.fillStyle = (on ? accent : ink) + (facing ? '3a' : '14'); c.fill();
      c.strokeStyle = on ? accent : ink; c.lineWidth = on ? 3 : 2; c.stroke();
      // A short line out of the middle of the screen, the way it faces.
      const nose = outline(L, [p.c, add(p.c, mul(p.n, Math.min(p.w, p.h) * 0.3))]);
      if (nose.length === 2) { path(nose); c.lineWidth = 2; c.stroke(); }
      const mid = see(L, p.c);
      if (mid) { c.fillStyle = on ? accent : ink; c.fillText(s.name || 'A screen', mid[0], Math.max(...shape.map((k) => k[1])) + 16); }
      c.globalAlpha = 1;
    }

    // The handles go on top of everything.
    const list = handles(room, picked, mode, L);
    for (const g of list) {
      const lit = hot === g.key, colour = g.colour || ink;
      c.strokeStyle = colour; c.fillStyle = colour; c.lineWidth = lit ? 6 : 4; c.globalAlpha = lit ? 1 : 0.9;
      path(g.line); c.stroke();
      const tip = g.line[g.line.length - 1], back = g.line[0];
      if (g.kind === 'move') {
        // An arrow head, pointing the way the shaft runs in the picture.
        const a = Math.atan2(tip[1] - back[1], tip[0] - back[0]), r = lit ? 13 : 11;
        path([[tip[0] + Math.cos(a) * r, tip[1] + Math.sin(a) * r], [tip[0] + Math.cos(a + 2.4) * r, tip[1] + Math.sin(a + 2.4) * r], [tip[0] + Math.cos(a - 2.4) * r, tip[1] + Math.sin(a - 2.4) * r]], true); c.fill();
      } else if (g.kind === 'size') {
        const r = lit ? 10 : 8;
        c.fillRect(tip[0] - r, tip[1] - r, r * 2, r * 2);
      }
      c.globalAlpha = 1;
    }
    return { L, list };
  }

  // ---------- the page part ----------
  let room = null, picked = '', mode = 'move', cam = null, snap = false, failed = '';
  // The picture and what a press is doing in it. There is one, kept while the rest of the card
  // is built again round it, and nothing is built again while a finger is down.
  let stage = null;
  const busy = () => !!stage && stage.fingers.size > 0;
  // The alignment guide on the screens. While it is on the app is told so every few seconds.
  // It is taken away when this card leaves the page and when the window is put away, which
  // in Ace Rig only hides it; and the app drops it by itself when it stops hearing.
  let guide = false, beat = 0;
  const away = async () => !stage?.canvas.isConnected || document.hidden || (typeof win !== 'undefined' && (await win.isVisible?.()) === false);
  function setGuide(on) {
    guide = !!on;
    clearInterval(beat); beat = 0;
    const tell = () => invoke('space_guide', { on: guide }).catch(() => {});
    if (guide) beat = setInterval(async () => { if (!(await away())) { if (guide) tell(); return; } if (!guide) return; setGuide(false); if (stage?.box) draw(stage.box); }, 2000);
    return tell();
  }
  const save = () => act(invoke('space_set', { space: kept(room) }));
  const sized = () => [stage?.canvas.clientWidth || 900, stage?.canvas.clientHeight || 430];

  async function read(box) {
    if (busy()) { stage.again = true; return; }
    let got = null;
    try { got = await invoke('space_get'); failed = ''; } catch (e) { failed = String(e); }
    // A press that began while the app was asked goes first; this is asked again after it.
    if (busy()) { stage.again = true; return; }
    room = got;
    if (room && picked !== EYE && !room.screens.some((s) => s.id === picked)) picked = (room.screens.find((s) => s.main) || room.screens[0] || { id: EYE }).id;
    draw(box);
  }

  function makeStage() {
    const canvas = el('canvas', { class: 'room-view', tabindex: '0', 'data-k': 'room-view', 'aria-label': 'The screens in the room. Drag a handle to move, turn or size the picked screen. Drag the room to look round it.' });
    const st = { canvas, fingers: new Map(), doing: null, shot: null, hot: '', inputs: {}, box: null, again: false, stale: false, sent: 0, owed: 0 };
    const repaint = st.repaint = () => { if (room && cam) st.shot = paint(canvas, room, cam, picked, picked === EYE ? 'move' : mode, st.hot) || st.shot; };
    // The number fields follow a drag without the card being built again under the pointer.
    const follows = () => {
      const s = room.screens.find((k) => k.id === picked);
      for (const [k, input] of Object.entries(st.inputs)) input.value = String(picked === EYE ? shown(k, room.eye['xyz'.indexOf(k)]) : shown(k, s[k]));
    };
    // The wallpapers follow a drag as it goes, a few times a second. Nothing is written down
    // until the drag ends.
    const follow = () => {
      const wait = 120 - (Date.now() - st.sent);
      if (wait > 0) { if (!st.owed) st.owed = setTimeout(() => { st.owed = 0; follow(); }, wait); return; }
      st.sent = Date.now();
      invoke('space_try', { space: kept(room) }).catch(() => {});
    };
    const spot = (e) => { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    const middle = () => { const [a, b] = [...st.fingers.values()]; return { x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2, wide: Math.hypot(a[0] - b[0], a[1] - b[1]) || 1 }; };
    // Ends a drag of a handle: what it changed is kept, and read back once every finger is up.
    const settle = () => {
      const went = st.doing?.kind === 'handle' && st.doing.went;
      st.doing = null; st.hot = '';
      if (went) { clearTimeout(st.owed); st.owed = 0; st.again = true; save(); }
    };
    // Every finger is up: whatever waited for that is done now.
    const rest = () => {
      if (st.fingers.size) return;
      st.doing = null;
      if (st.again) { st.again = false; st.stale = false; read(st.box); } else if (st.stale) { st.stale = false; draw(st.box); } else repaint();
    };

    canvas.addEventListener('pointerdown', (e) => {
      if (!st.shot || !room) return;
      if (e.button === 1) e.preventDefault();
      const [x, y] = spot(e);
      st.fingers.set(e.pointerId, [x, y]);
      // Taking the keyboard from a number field keeps what was typed in it; the card is not
      // built again for that until the finger is up.
      canvas.focus?.({ preventScroll: true });
      try { canvas.setPointerCapture?.(e.pointerId); } catch { /* the press still works without it */ }
      if (st.fingers.size >= 2) {
        // More fingers: slide and pinch the view. A handle that was being dragged is let go.
        if (st.doing?.kind === 'handle') settle();
        st.doing = { kind: 'two', ...middle(), cam };
        return;
      }
      if (e.button === 2 || e.button === 1 || e.shiftKey) { st.doing = { kind: 'pan', x, y, cam }; return; }
      const handle = grab(st.shot.list, x, y), start = handle && take(room, picked, handle, st.shot.L, x, y);
      if (start) { st.doing = { kind: 'handle', ...start, L: st.shot.L, x, y, went: false }; st.hot = handle.key; repaint(); return; }
      // A press that does not move picks what is under it; one that moves looks round.
      st.doing = { kind: 'orbit', x, y, cam, tap: under(room, st.shot.L, x, y), went: false };
    });
    canvas.addEventListener('pointermove', (e) => {
      const [x, y] = spot(e), d = st.doing;
      if (!st.fingers.has(e.pointerId)) {
        // Nothing pressed: light the handle the pointer is over.
        const now = st.shot && !st.fingers.size ? grab(st.shot.list, x, y)?.key || '' : st.hot;
        if (now !== st.hot) { st.hot = now; repaint(); }
        return;
      }
      st.fingers.set(e.pointerId, [x, y]);
      if (!d) return;
      if (d.kind === 'two') {
        if (st.fingers.size < 2) return;
        const m = middle();
        cam = zoom(pan(d.cam, canvas.clientWidth, canvas.clientHeight, m.x - d.x, m.y - d.y), d.wide / m.wide);
      } else if (d.kind === 'handle') {
        // A press that barely moves changes nothing.
        if (!d.went && Math.hypot(x - d.x, y - d.y) < 4) return;
        const more = pull(d, d.L, x, y, snap || e.ctrlKey);
        if (!more) return;
        d.went = true;
        room = change(room, picked, more);
        follows(); follow();
      } else if (d.kind === 'pan') cam = pan(d.cam, canvas.clientWidth, canvas.clientHeight, x - d.x, y - d.y);
      else {
        if (!d.went && Math.hypot(x - d.x, y - d.y) < 6) return;
        d.went = true;
        cam = orbit(d.cam, x - d.x, y - d.y);
      }
      repaint();
    });
    const lift = (e) => {
      if (!st.fingers.delete(e.pointerId)) return;
      const d = st.doing;
      if (d?.kind === 'handle') settle();
      else if (d?.kind === 'orbit' && !d.went && d.tap && d.tap !== picked) { picked = d.tap; st.stale = true; }
      // With fingers still down, the view carries on from where they are now.
      if (st.fingers.size >= 2) st.doing = { kind: 'two', ...middle(), cam }; else st.doing = null;
      rest();
    };
    canvas.addEventListener('pointerup', lift);
    canvas.addEventListener('pointercancel', lift);
    canvas.addEventListener('lostpointercapture', lift);
    canvas.addEventListener('pointerleave', () => { if (!st.fingers.size && st.hot) { st.hot = ''; repaint(); } });
    canvas.addEventListener('contextmenu', (e) => e.preventDefault());
    canvas.addEventListener('wheel', (e) => { e.preventDefault(); if (st.doing || !cam) return; cam = zoom(cam, e.deltaY > 0 ? 1.12 : 1 / 1.12); repaint(); }, { passive: false });
    canvas.addEventListener('keydown', (e) => {
      const to = { w: 'move', e: 'turn', r: 'size' }[e.key.toLowerCase()];
      if (!to || e.ctrlKey || e.altKey || e.metaKey || to === mode || busy() || picked === EYE) return;
      mode = to; draw(st.box);
    });
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => { if (canvas.isConnected) repaint(); }).observe(canvas);
    return st;
  }

  function draw(box) {
    if (!box || !box.isConnected) return;
    if (!room) { box.replaceChildren(el('p', { class: 'muted', role: 'status' }, failed ? 'The room needs a newer version of Ace Rig.' : 'Looking at the screens…')); return; }
    if (busy()) { stage.stale = true; return; }
    if (!stage) stage = makeStage();
    stage.box = box;
    if (!cam) cam = home(room, ...sized());
    // Read back after it is kept, so the page shows a number as the app took it.
    const set = (id, more) => { room = change(room, id, more); draw(box); save().then(() => read(box)); };

    const choose = (pairs, now, pick) => el('div', { class: 'chooser' }, cassette(pairs.map(([v, text]) => { const b = key(text, () => pick(v)); b.setAttribute('aria-pressed', String(now === v)); return b; })));
    const inputs = stage.inputs = {};
    const number = (k, label, unit, value, give) => {
      const input = el('input', { type: 'number', 'data-ace': true, step: 'any', value: String(value), 'aria-label': `${label}, in ${unit === '°' ? 'degrees' : 'centimetres'}`, 'data-k': 'room/' + picked + '/' + k });
      input.onchange = () => { const n = Number(input.value); if (input.value.trim() !== '' && Number.isFinite(n)) give(n); else draw(box); };
      inputs[k] = input;
      return el('label', { class: 'room-number' }, el('span', {}, label), el('span', { class: 'row-input' }, input, el('b', {}, unit)));
    };
    const s = room.screens.find((k) => k.id === picked);
    const numbers = picked === EYE
      ? PLACE.map(([k, label, unit], i) => number(k, label, unit, shown(k, room.eye[i]), (n) => set(EYE, { eye: room.eye.map((was, j) => (j === i ? typed(k, n) : was)) })))
      : s ? [...PLACE, ...TURN, ...SIZE].map(([k, label, unit]) => number(k, label, unit, shown(k, s[k]), (n) => set(s.id, { [k]: typed(k, n) }))) : [];
    const about = picked === EYE ? 'Where you sit. Screens are looked through from here. It can only be moved.'
      : !s ? '' : !s.here ? 'This screen is not connected now. Its place is kept for when it comes back.'
        : s.set ? 'Placed by you.' : 'Where Windows has it, flat on the wall. Move it, or type its real place and size.';
    // How big the screen is taken to be, and where that came from. Pixels alone do not say:
    // two screens with the same pixels can be very different sizes.
    const shape = s && (s.pixels?.[0] > 0 ? s.pixels : [s.width, s.height]);
    const size = !s || picked === EYE ? '' : ({ set: 'Its size is as you set it', screen: 'Its size is what the screen itself reports', guessed: 'Its size is a guess at 96 pixels to the inch, since the screen does not say: measure it, or type its diagonal' }[s.sized] || 'Its size is as kept')
      + (s.pixels?.[0] > 0 ? `. That makes ${Math.round(s.pixels[0] / (s.width / 25.4))} pixels to the inch.` : '.');
    const reported = s && s.reports && s.sized !== 'screen' ? () => set(s.id, { width: s.reports[0], height: s.reports[1] }) : null;
    const diagonal = () => {
      const input = el('input', { type: 'number', 'data-ace': true, step: 'any', min: '1', value: String(Math.round((Math.hypot(s.width, s.height) / 25.4) * 10) / 10), 'aria-label': 'Corner to corner, in inches', 'data-k': 'room/' + picked + '/diagonal' });
      input.onchange = () => { const n = Number(input.value); if (input.value.trim() !== '' && Number.isFinite(n) && n > 0) set(s.id, Space.fromDiagonal(n, shape[0], shape[1])); else draw(box); };
      return el('label', { class: 'room-number' }, el('span', {}, 'Corner to corner'), el('span', { class: 'row-input' }, input, el('b', {}, 'in')));
    };
    const forget = () => { room = { ...room, screens: room.screens.filter((k) => k.id !== s.id || k.here).map((k) => (k.id === s.id ? { ...k, set: false } : k)) }; save().then(() => read(box)); };
    const forgetAll = () => { room = { ...room, eye: [...EYE_HOME], screens: room.screens.filter((k) => k.here).map((k) => ({ ...k, set: false })) }; save().then(() => read(box)).then(() => { if (room) { cam = home(room, ...sized()); stage.repaint(); } }); };
    const moved = room.screens.some((k) => k.set) || room.eye.some((n, i) => n !== EYE_HOME[i]);
    const flip = (label, k, on, give) => { const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': k }); input.checked = on; input.onchange = () => give(input.checked); return input; };
    const field = (label, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('label', {}, control));

    redrawKeeping(box, () => box.replaceChildren(...[
      field('One room across the screens', 'Starfield is drawn as one sky that every screen looks into from its own place, so a star that leaves one screen comes onto the next. Off, each screen has a sky of its own. None of this changes how Windows arranges the screens.',
        flip('One room across the screens', 'room-on', !!room.on, (on) => { room = { ...room, on }; save(); })),
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Where the screens are'), el('div', { class: 'help' }, 'Press a screen, or yourself, to pick it. Drag an arrow to move it along that line, a ring to turn it, or the square to size it. Drag the room to look round it; drag with two fingers or the right button to slide it, and pinch or roll the wheel to come closer. The short line shows which way a screen faces.')),
        choose(picked === EYE ? [MODES[0]] : MODES, picked === EYE ? 'move' : mode, (v) => { mode = v; draw(box); }),
        stage.canvas,
        choose([['home', 'Put the view back'], ['above', 'From above'], ['front', 'From the front'], ['side', 'From the side']], '', (v) => { cam = from(room, v === 'home' ? '' : v, ...sized()); stage.repaint(); }),
        choose([...room.screens.map((k) => [k.id, k.name || 'A screen']), [EYE, 'You']], picked, (v) => { picked = v; draw(box); })),
      el('p', { class: 'muted', role: 'status' }, [about, size].filter(Boolean).join(' ')),
      el('div', { class: 'room-numbers' }, s && picked !== EYE ? [...numbers, diagonal()] : numbers),
      field('Alignment guide', room.wallpaper === false
        ? 'Shows on the moving wallpaper, so pick a scene on the Wallpaper card first. It puts a pattern on every screen to line them up and get their real sizes right.'
        : 'Puts a pattern on every screen that shows the wallpaper, in its place, while you work here: a wall of 5 cm squares, rings 10 cm apart round the point straight ahead of you, a line at eye height, and rulers in centimetres along the bottom and left of each screen. Hold a tape measure to a ruler: if it reads wrong, that screen\'s size is wrong. When the sizes and places are right, lines and rings carry on unbroken from one screen to the next. It goes when you switch it off or leave this page.',
        flip('Alignment guide', 'room-guide', guide, (on) => { setGuide(on); })),
      field('Move and turn in steps', 'A centimetre at a time, and five degrees at a time. Holding Ctrl while dragging does the same.', flip('Move and turn in steps', 'room-snap', snap, (on) => { snap = on; })),
      (s && s.set) || moved || reported ? el('div', { class: 'actions end' }, cassette(
        s && s.set ? key(s.here ? 'Put it back where Windows has it' : 'Forget this screen', forget, 'btn-ghost') : null,
        reported ? key('Use the size the screen reports', reported, 'btn-ghost') : null,
        moved ? key('Put everything back', forgetAll, 'btn-ghost') : null)) : null,
    ].filter(Boolean)));
    requestAnimationFrame(stage.repaint);
  }

  return {
    // Fills `box` with the room, asking the app for it first.
    show(box) { draw(box); return read(box); },
    home, from, orbit, zoom, pan, lens, see, ray, along, meets, angle, slide, handles, grab, take, pull, under, change, kept, shown, typed, wrap, EYE,
  };
})();