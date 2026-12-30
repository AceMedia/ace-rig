// The page part that places the screens in the room: a flat picture of the room from above,
// from the front or from the side, in which a screen or the person can be dragged, and the
// same numbers to type. `space.js` has the arithmetic and `space.rs` keeps what is set.
//
// Lengths are kept in millimetres and shown in centimetres.

const Room = (() => {
  const VIEWS = [['above', 'From above'], ['front', 'From the front'], ['side', 'From the side']];
  // What can be typed for a screen: [what it is in the settings, its words, its unit].
  const PLACE = [['x', 'Across', 'cm'], ['y', 'Up', 'cm'], ['z', 'Towards you', 'cm']];
  const TURN = [['yaw', 'Turned to the right', '°'], ['pitch', 'Leant back', '°'], ['roll', 'Rolled clockwise', '°']];
  const SIZE = [['width', 'Width', 'cm'], ['height', 'Height', 'cm']];
  const EYE = 'eye';

  // A place in the room as it lies in a view: to the right and down, still in millimetres.
  // From above the person is at the bottom; from the side they are on the right.
  const flat = (view, p) => (view === 'above' ? [p[0], p[2]] : view === 'front' ? [p[0], -p[1]] : [p[2], -p[1]]);
  // A drag to the right and down in a view, as a move in the room.
  const moved = (view, dx, dy) => (view === 'above' ? [dx, 0, dy] : view === 'front' ? [dx, -dy, 0] : [0, -dy, dx]);

  // Everything a view has to show, flat: the corners of every screen and the person.
  function points(room, view) {
    const out = [flat(view, room.eye)];
    for (const s of room.screens) for (const c of Space.corners(Space.panel(s))) out.push(flat(view, c));
    return out;
  }

  // How a view fits a picture of w by h: pixels to the millimetre, and where 0,0 lands.
  function fit(room, view, w, h, edge = 44) {
    const pts = points(room, view), xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
    const left = Math.min(...xs), right = Math.max(...xs), top = Math.min(...ys), bottom = Math.max(...ys);
    const scale = Math.min((w - edge * 2) / Math.max(200, right - left), (h - edge * 2) / Math.max(200, bottom - top));
    return { scale, ox: w / 2 - ((left + right) / 2) * scale, oy: h / 2 - ((top + bottom) / 2) * scale };
  }
  const onto = (f, p) => [f.ox + p[0] * f.scale, f.oy + p[1] * f.scale];

  // What is nearest a spot in the picture: a screen's id, the person, or nothing within reach.
  // What is picked already wins where two things lie on top of each other in a view.
  function nearest(room, view, f, x, y, picked = '', reach = 40) {
    let best = '', gap = reach;
    const tryOne = (id, p) => { const [px, py] = onto(f, flat(view, p)), d = Math.hypot(px - x, py - y) - (id === picked ? 12 : 0); if (d < gap && d + (id === picked ? 12 : 0) < reach) { gap = d; best = id; } };
    for (const s of room.screens) tryOne(s.id, [s.x, s.y, s.z]);
    tryOne(EYE, room.eye);
    return best;
  }

  // The room with one thing changed. Changing a screen makes its place the user's own.
  function change(room, id, more) {
    if (id === EYE) return { ...room, eye: more.eye };
    return { ...room, screens: room.screens.map((s) => (s.id === id ? { ...s, ...more, set: true } : s)) };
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
  // held is the fit to keep to, so the picture does not shift under a drag.
  function paint(canvas, room, view, picked, held) {
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return null;
    canvas.width = w; canvas.height = h;
    const c = canvas.getContext('2d'), cs = getComputedStyle(document.documentElement), v = (n, or) => cs.getPropertyValue(n).trim() || or;
    const accent = v('--accent', '#ff4fd8'), ink = v('--ink', '#eeeef0'), muted = v('--muted', '#9a9aa5');
    const f = held || fit(room, view, w, h);
    c.clearRect(0, 0, w, h);
    c.font = '12px system-ui, sans-serif'; c.textAlign = 'center'; c.lineJoin = 'round';
    for (const s of room.screens) {
      const p = Space.panel(s), on = s.id === picked, shape = Space.corners(p).map((k) => onto(f, flat(view, k)));
      c.beginPath(); shape.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y))); c.closePath();
      c.globalAlpha = s.here ? 1 : 0.45;
      c.fillStyle = (on ? accent : ink) + '2a'; c.fill();
      c.strokeStyle = on ? accent : ink; c.lineWidth = on ? 3 : 2; c.stroke();
      // A short line out of the middle of the screen, the way it faces.
      const mid = onto(f, flat(view, p.c)), face = onto(f, flat(view, [0, 1, 2].map((i) => p.c[i] + p.n[i] * Math.min(p.w, p.h) * 0.35)));
      c.beginPath(); c.moveTo(mid[0], mid[1]); c.lineTo(face[0], face[1]); c.lineWidth = 2; c.stroke();
      c.fillStyle = on ? accent : ink;
      c.fillText(s.name || 'A screen', mid[0], Math.max(...shape.map((k) => k[1])) + 16);
      c.globalAlpha = 1;
    }
    const you = onto(f, flat(view, room.eye)), on = picked === EYE;
    c.beginPath(); c.arc(you[0], you[1], 9, 0, 6.2832); c.fillStyle = on ? accent : muted; c.fill();
    c.fillStyle = on ? accent : ink; c.fillText('You', you[0], you[1] + 26);
    return f;
  }

  // ---------- the page part ----------
  let room = null, picked = '', view = 'above', failed = '';

  async function read(box) {
    try { room = await invoke('space_get'); failed = ''; } catch (e) { room = null; failed = String(e); }
    if (room && picked !== EYE && !room.screens.some((s) => s.id === picked)) picked = (room.screens.find((s) => s.main) || room.screens[0] || { id: EYE }).id;
    draw(box);
  }

  function draw(box) {
    if (!box || !box.isConnected) return;
    if (!room) { box.replaceChildren(el('p', { class: 'muted', role: 'status' }, failed ? 'The room needs a newer version of Ace Rig.' : 'Looking at the screens…')); return; }
    const save = () => act(invoke('space_set', { space: kept(room) }));
    // Read back after it is kept, so the page shows a number as the app took it.
    const set = (id, more) => { room = change(room, id, more); draw(box); save().then(() => read(box)); };

    const canvas = el('canvas', { class: 'room-view', 'aria-label': 'The screens in the room. Drag a screen or yourself to move it.' });
    let f = null, drag = null;
    const repaint = () => { const now = paint(canvas, room, view, picked, drag ? f : null); if (!drag) f = now; };
    if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => { if (canvas.isConnected && !drag) repaint(); }).observe(canvas);
    const spot = (e) => { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    canvas.addEventListener('pointerdown', (e) => {
      if (!f) return;
      const [x, y] = spot(e), id = nearest(room, view, f, x, y, picked);
      if (!id) return;
      picked = id;
      const s = room.screens.find((k) => k.id === id);
      drag = { id, x, y, from: id === EYE ? [...room.eye] : [s.x, s.y, s.z], went: false };
      canvas.setPointerCapture?.(e.pointerId);
      repaint();
    });
    canvas.addEventListener('pointermove', (e) => {
      if (!drag) return;
      const [x, y] = spot(e), [dx, dy, dz] = moved(view, (x - drag.x) / f.scale, (y - drag.y) / f.scale);
      // A press that barely moves is a pick, not a move.
      if (Math.hypot(x - drag.x, y - drag.y) > 3) drag.went = true;
      if (!drag.went) return;
      const to = [drag.from[0] + dx, drag.from[1] + dy, drag.from[2] + dz].map((n) => Math.round(n));
      room = change(room, drag.id, drag.id === EYE ? { eye: to } : { x: to[0], y: to[1], z: to[2] });
      repaint();
    });
    const drop = () => { if (!drag) return; const went = drag.went; drag = null; if (went) save(); draw(box); };
    canvas.addEventListener('pointerup', drop);
    canvas.addEventListener('pointercancel', drop);

    const choose = (pairs, now, pick) => el('div', { class: 'chooser' }, cassette(pairs.map(([v, text]) => { const b = key(text, () => pick(v)); b.setAttribute('aria-pressed', String(now === v)); return b; })));
    const number = (label, unit, value, give) => {
      const input = el('input', { type: 'number', 'data-ace': true, step: 'any', value: String(value), 'aria-label': `${label}, in ${unit === '°' ? 'degrees' : 'centimetres'}`, 'data-k': 'room/' + picked + '/' + label });
      input.onchange = () => { const n = Number(input.value); if (input.value.trim() !== '' && Number.isFinite(n)) give(n); else draw(box); };
      return el('label', { class: 'room-number' }, el('span', {}, label), el('span', { class: 'row-input' }, input, el('b', {}, unit)));
    };
    const s = room.screens.find((k) => k.id === picked);
    const numbers = picked === EYE
      ? PLACE.map(([k, label, unit], i) => number(label, unit, shown(k, room.eye[i]), (n) => set(EYE, { eye: room.eye.map((was, j) => (j === i ? typed(k, n) : was)) })))
      : s ? [...PLACE, ...TURN, ...SIZE].map(([k, label, unit]) => number(label, unit, shown(k, s[k]), (n) => set(s.id, { [k]: typed(k, n) }))) : [];
    const about = picked === EYE ? 'Where you sit. Screens are looked through from here.'
      : !s ? '' : !s.here ? 'This screen is not connected now. Its place is kept for when it comes back.'
        : s.set ? 'Placed by you.' : 'Where Windows has it, flat on the wall. Move it, or type its real place and size.';
    const forget = () => { room = { ...room, screens: room.screens.filter((k) => k.id !== s.id || k.here).map((k) => (k.id === s.id ? { ...k, set: false } : k)) }; save().then(() => read(box)); };
    const onSwitch = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'One room across the screens', 'data-k': 'room-on' });
    onSwitch.checked = !!room.on;
    onSwitch.onchange = () => { room = { ...room, on: onSwitch.checked }; save(); };

    redrawKeeping(box, () => box.replaceChildren(...[
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'One room across the screens'), el('div', { class: 'help' }, 'Starfield is drawn as one sky that every screen looks into from its own place, so a star that leaves one screen comes onto the next. Off, each screen has a sky of its own. None of this changes how Windows arranges the screens.')), el('label', {}, onSwitch)),
      el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, 'Where the screens are'), el('div', { class: 'help' }, 'Drag a screen, or yourself, to where it really is. The short line shows which way a screen faces. Lengths are in centimetres, measured from the middle of the main screen as Windows has it.')),
        choose(VIEWS, view, (v) => { view = v; draw(box); }), canvas,
        choose([...room.screens.map((k) => [k.id, k.name || 'A screen']), [EYE, 'You']], picked, (v) => { picked = v; draw(box); })),
      el('p', { class: 'muted', role: 'status' }, about),
      el('div', { class: 'room-numbers' }, numbers),
      s && s.set ? el('div', { class: 'actions end' }, cassette(key(s.here ? 'Put it back where Windows has it' : 'Forget this screen', forget, 'btn-ghost'))) : null].filter(Boolean)));
    requestAnimationFrame(repaint);
  }

  return {
    // Fills `box` with the room, asking the app for it first.
    show(box) { draw(box); return read(box); },
    flat, moved, fit, nearest, change, kept, shown, typed, EYE,
  };
})();
