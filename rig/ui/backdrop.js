// Animated backgrounds for the Ace Rig window. Each scene draws into a canvas with the
// theme's colours. One engine drives the window's backdrop, the live wallpaper and the small
// previews in Options.
//
// A scene is { label, knobs, init(state, w, h), draw(c, state, w, h, t, look) }. `t` is seconds,
// already run through the scene's speed. `look` is { accent, second, ink, load, speed, strength,
// count, size, a(alpha), hex(colour, alpha) } where load is 0..1 (the PC's processor use) and
// the four numbers are the scene's own settings, 1 when nobody has touched them.
//
// `knobs` names the settings a scene answers to, with the words the Wallpaper page shows:
// speed, strength, count and size are sliders, colour and colour2 are colours.
//
// On the wallpaper, when the screens have places in the room (see space.js), every scene is
// one scene across them. Starfield, Grid and Light trails are in the room itself: `look.room`
// is { eye, panel } and each screen is a window onto them. The flat scenes hang on a wall
// that curves round the person, and have `wall(c, piece, seconds, look)` for it: `piece` is
// the { left, top, w, h } of the wall this screen shows, in millimetres, and the canvas is
// already set to draw in them. `seconds` is the clock every window shares, and `look.px` is
// how many millimetres a pixel is. Nothing in a wall scene is left to chance, so that every
// window draws the same thing.

const Backdrop = (() => {
  const rand = (a, b) => a + Math.random() * (b - a);
  const GLYPHS = '01<>[]{}/\\|=+-*#ACERIG';
  const NUMBERS = ['speed', 'strength', 'count', 'size'];
  const LOW = 0.1, HIGH = 4;

  // What a scene is drawn with, from what was saved for it. Anything missing or odd is the
  // scene's own: 1 for a number, the theme's colour for a colour.
  function tuned(o) {
    const out = {};
    for (const n of NUMBERS) { const v = Number(o?.[n]); out[n] = Number.isFinite(v) && v > 0 ? Math.max(LOW, Math.min(HIGH, v)) : 1; }
    for (const n of ['colour', 'colour2']) out[n] = /^#[0-9a-f]{6}$/i.test(o?.[n] || '') ? o[n] : '';
    return out;
  }

  // A #rrggbb colour with an alpha on the end, kept inside what a canvas takes.
  const hex = (colour, alpha) => colour + Math.round(Math.max(0, Math.min(1, alpha)) * 255).toString(16).padStart(2, '0');

  // How many stars a canvas has: more on a big screen, so the sky is as full on each. Well
  // under half of them are in view at a time; the rest are on their way in from the edges.
  const starCount = (w, h, count) => Math.round(Math.max(60, Math.min(1600, (w * h) / 4000)) * count);

  // A screen that stands alone, for a scene that is drawn in the room: straight ahead at
  // arm's length.
  const alone = (w, h) => ({ eye: [0, 0, 600], panel: Space.panel({ width: 600, height: (600 * h) / w }) });
  const inRoom = (k) => k.room && typeof Space !== 'undefined';
  // The floor's lines as a screen shows them.
  function floor(c, w, h, k, room, shift, low, high) {
    const piece = (dim) => (a, b, near) => {
      // Only what is on the screen is drawn: most of a floor is not.
      if (Math.max(a[0], b[0]) < 0 || Math.min(a[0], b[0]) > 1 || Math.max(a[1], b[1]) < 0 || Math.min(a[1], b[1]) > 1) return;
      c.globalAlpha = k.a((low + (high - low) * near) * dim); c.beginPath(); c.moveTo(a[0] * w, a[1] * h); c.lineTo(b[0] * w, b[1] * h); c.stroke();
    };
    Space.floorThrough(room.panel, room.eye, shift, piece(1));
    // And a fainter ceiling, so a screen that looks up over the floor is not left empty.
    Space.floorThrough(room.panel, room.eye, shift, piece(0.55), Space.RISE);
  }
  // A column of rain on the wall: where down its fall it starts, and how fast it falls.
  const drops = new Map();
  function drop(i) {
    if (!drops.has(i)) { if (drops.size > 4000) drops.clear(); const roll = Space.dice(i * 7919 + 13); drops.set(i, [roll(), 6 + roll() * 10]); }
    return drops.get(i);
  }
  // How hard the PC is working, eased, for the waves on the wall.
  let level = 0;

  const scenes = {
    grid: {
      label: 'Grid',
      knobs: { strength: 'Brightness', size: 'Line weight', speed: 'Speed', colour: 'Colour' },
      draw(c, s, w, h, t, k) {
        // In the room it is the room's own floor, running away under every screen, and the
        // sun is straight ahead of the person and a long way off.
        if (inRoom(k)) {
          const { eye, panel } = k.room, sun = Space.through(panel, eye, [eye[0], eye[1], eye[2] - 1e7]), rim = Space.through(panel, eye, [eye[0], eye[1] + 5e6, eye[2] - 1e7]);
          if (sun && rim) {
            const x = sun[0] * w, y = sun[1] * h, g = c.createRadialGradient(x, y, 0, x, y, Math.hypot((rim[0] - sun[0]) * w, (rim[1] - sun[1]) * h));
            g.addColorStop(0, k.hex(k.accent, 0.33 * k.strength)); g.addColorStop(1, k.hex(k.accent, 0));
            c.fillStyle = g; c.fillRect(0, 0, w, h);
          }
          c.strokeStyle = k.accent; c.lineWidth = k.size;
          floor(c, w, h, k, k.room, k.wall * k.speed * 0.35 * Space.SQUARE, 0.1, 0.62);
          c.globalAlpha = 1;
          return;
        }
        // A floor of lines running to a horizon, with a slow sun behind it.
        const horizon = h * 0.42;
        const sun = c.createRadialGradient(w / 2, horizon, 0, w / 2, horizon, h * 0.5);
        sun.addColorStop(0, k.hex(k.accent, 0.33 * k.strength)); sun.addColorStop(1, k.hex(k.accent, 0));
        c.fillStyle = sun; c.fillRect(0, 0, w, h);
        c.strokeStyle = k.accent; c.lineWidth = k.size;
        const rows = 14, shift = (t * 0.35) % 1;
        for (let i = 0; i < rows; i++) {
          const z = (i + shift) / rows, y = horizon + (h - horizon) * z * z;
          c.globalAlpha = k.a(0.12 + 0.5 * z); c.beginPath(); c.moveTo(0, y); c.lineTo(w, y); c.stroke();
        }
        for (let i = -12; i <= 12; i++) {
          c.globalAlpha = k.a(0.28); c.beginPath(); c.moveTo(w / 2 + i * w * 0.02, horizon); c.lineTo(w / 2 + i * w * 0.16, h); c.stroke();
        }
        c.globalAlpha = 1;
      },
    },
    rain: {
      label: 'Code rain',
      knobs: { strength: 'Brightness', size: 'Letter size', speed: 'Speed', colour: 'Colour' },
      draw(c, s, w, h, t, k) {
        const cell = Math.max(6, Math.round(16 * k.size)), want = Math.ceil(w / cell);
        if (s.cell !== cell || !s.cols || s.cols.length !== want) { s.cell = cell; // Spread down the screen to begin with, so the first frame already has rain in it.
          s.cols = Array.from({ length: want }, () => ({ y: rand(-20, h / cell), v: rand(6, 16) })); }
        c.font = Math.round(cell * 0.8) + 'px ui-monospace, Consolas, monospace';
        s.cols.forEach((col, i) => {
          col.y += col.v * (0.6 + k.load) * k.speed / 30;
          if (col.y * cell > h + 200) { col.y = rand(-20, 0); col.v = rand(6, 16); }
          for (let j = 0; j < 12; j++) {
            const y = (Math.floor(col.y) - j) * cell;
            if (y < 0 || y > h) continue;
            c.globalAlpha = k.a(j === 0 ? 0.9 : 0.42 * (1 - j / 12));
            c.fillStyle = j === 0 ? k.ink : k.accent;
            c.fillText(GLYPHS[(i * 7 + Math.floor(col.y) - j + 9999) % GLYPHS.length], i * cell, y);
          }
        });
        c.globalAlpha = 1;
      },
      wall(c, W, T, k) {
        const cell = Math.max(1.6, 4.2 * k.size), rows = Math.ceil(1700 / cell) + 30, first = Math.floor(-850 / cell), n = GLYPHS.length, many = Math.max(1, Math.round(rows / (300 / cell + 25)));
        c.font = cell * 0.8 + 'px ui-monospace, Consolas, monospace';
        for (let i = Math.floor(W.left / cell); i * cell < W.left + W.w; i++) {
          // Several drops follow each other down a column, about a screen's height apart.
          const [start, pace] = drop(i);
          for (let m = 0; m < many; m++) {
            const head = first + Math.floor(((start + m / many + 0.1 * Math.sin(i * 12.9898 + m * 78.233)) * rows + rows + pace * 0.6 * T) % rows);
            for (let j = 0; j < 12; j++) {
              const row = head - j, y = row * cell;
              if (y < W.top || y > W.top + W.h + cell) continue;
              c.globalAlpha = k.a(j === 0 ? 0.9 : 0.42 * (1 - j / 12));
              c.fillStyle = j === 0 ? k.ink : k.accent;
              c.fillText(GLYPHS[(((i * 7 + row) % n) + n) % n], i * cell, y);
            }
          }
        }
      },
    },
    stars: {
      label: 'Starfield',
      knobs: { strength: 'Brightness', count: 'Number of stars', size: 'Star size', speed: 'Speed', colour: 'Colour of the near stars', colour2: 'Colour of the far stars' },
      draw(c, s, w, h, t, k) {
        // With a place in the room, this screen is a window onto one sky that every screen
        // shares: a star that leaves this one comes onto the next. See space.js.
        if (k.room && typeof Space !== 'undefined') {
          const scale = Math.max(1, Math.min(w, h) / 900) * k.size, far = k.second2 || k.ink;
          Space.starsThrough(k.room.panel, k.room.eye, k.wall, k.speed, k.count, (across, down, near) => {
            c.globalAlpha = k.a(0.4 + 0.6 * near); c.fillStyle = near > 0.7 ? k.accent : far;
            c.beginPath(); c.arc(across * w, down * h, (0.5 + near * 1.6) * scale, 0, 6.2832); c.fill();
          });
          c.globalAlpha = 1;
          return;
        }
        const want = starCount(w, h, k.count), stars = s.stars || (s.stars = []);
        while (stars.length < want) stars.push({ x: rand(-1, 1), y: rand(-1, 1), z: rand(0.05, 1) });
        stars.length = want;
        const speed = (0.0025 + 0.012 * k.load) * k.speed;
        // Stars are sized for the screen they are on, so a big one is not a field of specks.
        const scale = Math.max(1, Math.min(w, h) / 900) * k.size, far = k.second2 || k.ink;
        for (const st of stars) {
          st.z -= speed;
          if (st.z <= 0.02) { st.x = rand(-1, 1); st.y = rand(-1, 1); st.z = 1; }
          const x = w / 2 + (st.x / st.z) * w * 0.5, y = h / 2 + (st.y / st.z) * h * 0.5, near = 1 - st.z, r = (0.5 + near * 1.6) * scale;
          if (x < -r || x > w + r || y < -r || y > h + r) continue;
          c.globalAlpha = k.a(0.4 + 0.6 * near); c.fillStyle = st.z < 0.3 ? k.accent : far;
          c.beginPath(); c.arc(x, y, r, 0, 6.2832); c.fill();
        }
        c.globalAlpha = 1;
      },
    },
    plasma: {
      label: 'Plasma',
      knobs: { strength: 'Strength', size: 'Size of the glows', speed: 'Speed', colour: 'First colour', colour2: 'Second colour' },
      draw(c, s, w, h, t, k) {
        // Big soft blobs drifting past each other.
        const blobs = [[0.3, 0.4, 0.55, 0.11, 0.07], [0.7, 0.6, 0.5, -0.08, 0.1], [0.5, 0.25, 0.45, 0.06, -0.09], [0.45, 0.8, 0.5, -0.05, -0.06]];
        blobs.forEach(([bx, by, br, fx, fy], i) => {
          const x = w * (bx + 0.22 * Math.sin(t * fx * 3 + i)), y = h * (by + 0.22 * Math.cos(t * fy * 3 + i * 2)), r = Math.max(w, h) * br * k.size;
          const g = c.createRadialGradient(x, y, 0, x, y, r), col = i % 2 ? k.accent : k.second;
          g.addColorStop(0, k.hex(col, 0.24 * k.strength)); g.addColorStop(1, k.hex(col, 0));
          c.fillStyle = g; c.fillRect(0, 0, w, h);
        });
      },
      wall(c, W, T, k) {
        // The same glows, on a stretch of wall two and a half metres wide.
        const blobs = [[0.3, 0.4, 0.55, 0.11, 0.07], [0.7, 0.6, 0.5, -0.08, 0.1], [0.5, 0.25, 0.45, 0.06, -0.09], [0.45, 0.8, 0.5, -0.05, -0.06]];
        blobs.forEach(([bx, by, br, fx, fy], i) => {
          const x = 2400 * (bx - 0.5 + 0.22 * Math.sin(T * fx * 3 + i)), y = 1200 * (by - 0.5 + 0.22 * Math.cos(T * fy * 3 + i * 2)), r = 1400 * br * k.size;
          const g = c.createRadialGradient(x, y, 0, x, y, r), col = i % 2 ? k.accent : k.second;
          g.addColorStop(0, k.hex(col, 0.24 * k.strength)); g.addColorStop(1, k.hex(col, 0));
          c.fillStyle = g; c.fillRect(W.left, W.top, W.w, W.h);
        });
      },
    },
    scan: {
      label: 'Scanlines',
      knobs: { strength: 'Strength', size: 'Size of the bands', speed: 'Speed', colour: 'Colour of the bands', colour2: 'Colour of the tear' },
      draw(c, s, w, h, t, k) {
        c.fillStyle = k.ink;
        c.globalAlpha = k.a(0.045);
        for (let y = (t * 12) % 4; y < h; y += 4) c.fillRect(0, y, w, 1);
        // Two bright bands roll down the picture, and now and then a row tears sideways.
        for (const [speed, base, a] of [[70, 90, 0.07], [31, 40, 0.05]]) {
          const size = base * k.size, y = ((t * speed) % (h + size * 2)) - size;
          const g = c.createLinearGradient(0, y, 0, y + size);
          g.addColorStop(0, k.hex(k.accent, 0)); g.addColorStop(0.5, k.accent); g.addColorStop(1, k.hex(k.accent, 0));
          c.globalAlpha = k.a(a * 4); c.fillStyle = g; c.fillRect(0, y, w, size);
        }
        if (Math.sin(t * 1.7) > 0.93) { c.globalAlpha = k.a(0.16); c.fillStyle = k.second; c.fillRect(0, (Math.sin(t * 91) * 0.5 + 0.5) * h, w, 3); }
        c.globalAlpha = 1;
      },
      wall(c, W, T, k) {
        // The bands roll down a wall a metre and a half tall, from one screen onto the next.
        const gap = 1.1, slid = (T * 3.2) % gap, tall = 1500;
        c.fillStyle = k.ink; c.globalAlpha = k.a(0.045);
        for (let y = Math.ceil((W.top - slid) / gap) * gap + slid; y < W.top + W.h; y += gap) c.fillRect(W.left, y, W.w, Math.max(k.px, 0.27));
        for (const [speed, base, a] of [[70, 90, 0.07], [31, 40, 0.05]]) {
          const size = base * 0.27 * k.size, y = ((T * speed * 0.27 + tall / 2) % (tall + size * 2)) - size - tall / 2;
          if (y > W.top + W.h || y + size < W.top) continue;
          const g = c.createLinearGradient(0, y, 0, y + size);
          g.addColorStop(0, k.hex(k.accent, 0)); g.addColorStop(0.5, k.accent); g.addColorStop(1, k.hex(k.accent, 0));
          c.globalAlpha = k.a(a * 4); c.fillStyle = g; c.fillRect(W.left, y, W.w, size);
        }
        // The tear holds its row for a quarter of a second, so that every window has it on the same one.
        const beat = Math.floor(T * 4);
        if (Math.sin(beat * 1.7) > 0.8) { c.globalAlpha = k.a(0.16); c.fillStyle = k.second; c.fillRect(W.left, Math.sin(beat * 91) * 0.3 * tall, W.w, 3 * k.px); }
      },
    },
    pulse: {
      label: 'Load pulse',
      knobs: { strength: 'Brightness', count: 'Number of waves', size: 'Line weight', speed: 'Speed', colour: 'First colour', colour2: 'Second colour' },
      init(s) { s.level = 0; },
      draw(c, s, w, h, t, k) {
        // Waves that grow and quicken with the PC's processor use.
        s.level += (k.load - s.level) * 0.04;
        const amp = h * (0.03 + 0.2 * s.level), waves = Math.max(1, Math.min(12, Math.round(4 * k.count)));
        for (let n = 0; n < waves; n++) {
          c.beginPath();
          for (let x = 0; x <= w; x += 8) {
            const y = h * (0.45 + (n * 0.48) / waves) + Math.sin(x * 0.006 + t * (0.6 + s.level * 2) + n * 1.3) * amp + Math.sin(x * 0.017 - t * 0.9 + n) * amp * 0.35;
            if (x) c.lineTo(x, y); else c.moveTo(x, y);
          }
          c.strokeStyle = n % 2 ? k.second : k.accent; c.globalAlpha = k.a(0.5 - (n * 0.36) / waves); c.lineWidth = 1.5 * k.size; c.stroke();
        }
        c.globalAlpha = 1;
      },
      wall(c, W, T, k) {
        // The waves run along the wall from screen to screen. They grow with the PC's work
        // here too, but keep one pace, since every window has to agree where a wave is.
        level += (k.load - level) * 0.04;
        const tall = 340, amp = tall * (0.03 + 0.2 * level), waves = Math.max(1, Math.min(12, Math.round(4 * k.count)));
        // The set of waves comes again every so far down the wall, so a screen above or
        // below the one in front has waves as well.
        const again = tall * 0.75, reach = amp * 1.35 + 2;
        for (let set = Math.floor((W.top - tall) / again); set * again < W.top + W.h + tall; set++) {
          for (let n = 0; n < waves; n++) {
            const mid = set * again + tall * ((n * 0.48) / waves - 0.05);
            if (mid + reach < W.top || mid - reach > W.top + W.h) continue;
            c.beginPath();
            for (let x = W.left; x <= W.left + W.w + 2; x += 2) {
              const y = mid + Math.sin(x * 0.0227 + T * 0.6 + n * 1.3) * amp + Math.sin(x * 0.0643 - T * 0.9 + n) * amp * 0.35;
              if (x > W.left) c.lineTo(x, y); else c.moveTo(x, y);
            }
            c.strokeStyle = n % 2 ? k.second : k.accent; c.globalAlpha = k.a(0.5 - (n * 0.36) / waves); c.lineWidth = 1.5 * k.size * k.px; c.stroke();
          }
        }
      },
    },
    // Not a wallpaper to pick: it is shown on the screens while they are being placed in the
    // room, to line them up and to get their real sizes right. See the room card.
    guide: {
      label: 'Alignment guide', hidden: true, knobs: {},
      draw(c, s, w, h, t, k) {
        c.fillStyle = '#0a0f15'; c.fillRect(0, 0, w, h);
        if (!inRoom(k)) return;
        const { eye, panel, screen } = k.room, thick = Math.max(1, Math.round(Math.min(w, h) / 900));
        const stroke = (a, b) => {
          const seen = Space.line(panel, eye, a, b);
          if (!seen) return;
          const [[ax, ay], [bx, by]] = seen;
          if (Math.max(ax, bx) < 0 || Math.min(ax, bx) > 1 || Math.max(ay, by) < 0 || Math.min(ay, by) > 1) return;
          c.beginPath(); c.moveTo(ax * w, ay * h); c.lineTo(bx * w, by * h); c.stroke();
        };
        // A wall of true squares where the room's middle is, five centimetres each, with a
        // heavier line every twenty-five. A line carries on unbroken from one screen to the
        // next when the two are placed right.
        const { GUIDE_SQUARE: sq, GUIDE_WIDE: wide, GUIDE_TALL: tall } = Space;
        for (const heavy of [false, true]) {
          c.strokeStyle = heavy ? '#8fa3b8' : '#3a4a5c'; c.lineWidth = heavy ? thick * 1.5 : thick;
          for (let x = -wide; x <= wide; x += sq) if ((x % (sq * 5) === 0) === heavy) stroke([x, -tall, 0], [x, tall, 0]);
          for (let y = -tall; y <= tall; y += sq) if ((y % (sq * 5) === 0) === heavy) stroke([-wide, y, 0], [wide, y, 0]);
        }
        // Rings round the point straight ahead of the person, ten centimetres apart. A ring
        // that is oval on a screen facing the person, or does not meet itself across a join,
        // shows a wrong size or place.
        for (let r = 100; r <= 1500; r += 100) {
          c.strokeStyle = '#ff5ad1'; c.lineWidth = r % 500 === 0 ? thick * 2.5 : thick * 1.5;
          Space.ring(eye, r, (a, b) => stroke(a, b));
        }
        // Eye height, and the upright straight ahead.
        c.lineWidth = thick * 2.5;
        c.strokeStyle = '#ffd23d'; stroke([-wide, eye[1], 0], [wide, eye[1], 0]);
        c.strokeStyle = '#3de0ff'; stroke([eye[0], -tall, 0], [eye[0], tall, 0]);

        // On the glass itself, by the size this screen is set to: rulers along the bottom
        // and the left edge to hold a tape measure to, and a square that should be 10 cm.
        const mm = w / panel.w, up = h / panel.h, text = Math.max(13, Math.round(Math.min(w, h) / 45));
        c.font = `600 ${text}px ui-monospace, Consolas, monospace`; c.textBaseline = 'alphabetic';
        c.fillStyle = '#ffffff'; c.strokeStyle = '#ffffff'; c.lineWidth = thick;
        for (const [length, step, along] of [[panel.w, mm, true], [panel.h, up, false]]) {
          for (let at = 0; at <= length; at += 10) {
            const far = at * step, long = (at % 100 === 0 ? 3 : at % 50 === 0 ? 2 : 1) * text * 0.6;
            c.beginPath();
            if (along) { c.moveTo(far, h); c.lineTo(far, h - long); } else { c.moveTo(0, h - far); c.lineTo(long, h - far); }
            c.stroke();
            if (at % 100 === 0 && at > 0) { if (along) c.fillText(String(at / 10), far + 4 * thick, h - long); else c.fillText(String(at / 10), long + 4 * thick, h - far - 4 * thick); }
          }
        }
        c.lineWidth = thick * 2; c.strokeStyle = '#3dff8f';
        c.strokeRect(w / 2 - 50 * mm, h / 2 - 50 * up, 100 * mm, 100 * up);
        c.fillStyle = '#3dff8f'; c.fillText('10 cm each way', w / 2 - 50 * mm, h / 2 - 50 * up - text * 0.5);
        // What this screen is taken to be.
        // The screen's own pixels: Windows may have this page count in bigger ones.
        const [across, down] = screen?.pixels?.[0] > 0 ? screen.pixels : [w, h];
        const lines = Space.told({ ...screen, width: panel.w, height: panel.h }, across, down);
        const left = text * 2.6, top = text * 2.2;
        c.fillStyle = '#0a0f15'; c.globalAlpha = 0.8; c.fillRect(left - text * 0.6, top - text * 1.3, text * 0.62 * Math.max(...lines.map((l) => l.length)) + text * 1.2, text * 1.5 * lines.length + text * 0.5); c.globalAlpha = 1;
        c.fillStyle = '#ffffff';
        lines.forEach((line, i) => c.fillText(line, left, top + i * text * 1.5));
      },
    },
    trails: {
      label: 'Light trails',
      knobs: { strength: 'Brightness', count: 'Number of trails', size: 'Line weight', speed: 'Speed', colour: 'Colour of the floor', colour2: 'Colour of the trails' },
      draw(c, s, w, h, t, k) {
        // A dark floor of faint squares, and lines of light that run along it, turn square and
        // fade behind themselves. It is in the room, so a trail crosses from screen to screen.
        if (typeof Space === 'undefined') return scenes.grid.draw(c, s, w, h, t, k);
        const room = k.room || alone(w, h), T = k.room ? k.wall * k.speed : t;
        const scale = Math.max(1, Math.min(w, h) / 900) * k.size;
        c.lineCap = 'round';
        c.strokeStyle = k.accent; c.lineWidth = scale;
        floor(c, w, h, k, room, 0, 0.05, 0.34);
        Space.trailsThrough(room.panel, room.eye, T, Math.max(1, Math.round(6 * k.count)), (a, b, bright, i) => {
          if (Math.max(a[0], b[0]) < -0.02 || Math.min(a[0], b[0]) > 1.02 || Math.max(a[1], b[1]) < -0.02 || Math.min(a[1], b[1]) > 1.02) return;
          const colour = i % 3 === 2 ? k.ink : k.second, x = a[0] * w, y = a[1] * h;
          if (a === b) {
            // The head: a point of light with a glow round it.
            c.fillStyle = colour;
            c.globalAlpha = k.a(0.25); c.beginPath(); c.arc(x, y, 7 * scale, 0, 6.2832); c.fill();
            c.globalAlpha = k.a(1); c.beginPath(); c.arc(x, y, 2.4 * scale, 0, 6.2832); c.fill();
            return;
          }
          c.strokeStyle = colour;
          for (const [wide, strong] of [[7, 0.14], [2, 0.95]]) {
            c.globalAlpha = k.a(strong * bright * bright); c.lineWidth = wide * scale;
            c.beginPath(); c.moveTo(x, y); c.lineTo(b[0] * w, b[1] * h); c.stroke();
          }
        });
        c.globalAlpha = 1; c.lineCap = 'butt';
      },
    },
  };

  const still = matchMedia('(prefers-reduced-motion: reduce)');
  // The shared clock is counted from here (the start of 2026), to keep its numbers small.
  const EPOCH = 1767225600;
  let load = 0;

  function look(o) {
    const cs = getComputedStyle(document.documentElement), v = (n) => cs.getPropertyValue(n).trim();
    const t = tuned(o);
    return {
      accent: t.colour || v('--accent') || '#ff4fd8', second: t.colour2 || v('--hot') || '#ffc23d', second2: t.colour2, ink: v('--ink') || '#eeeef0', load,
      speed: t.speed, strength: t.strength, count: t.count, size: t.size,
      a: (alpha) => Math.max(0, Math.min(1, alpha * t.strength)), hex,
      // This window's screen in the room, when it has one, and the clock every window shares.
      room: room?.() || null, wall: still.matches ? 3 : Math.max(0, Date.now() / 1000 - EPOCH), px: 1,
    };
  }

  // Runs one scene in one canvas until the function it gives back is called. `opts`, when
  // given, is asked on every frame for the scene's settings, so a change shows at once.
  function run(canvas, name, opts) {
    const scene = scenes[name];
    const c = canvas.getContext('2d');
    let state = {}, size = '', raf = 0, last = 0, clock = 0, stopped = false, drawn = false, placed = null;
    const frame = (now) => {
      if (stopped) return;
      raf = requestAnimationFrame(frame);
      if (document.hidden || !canvas.isConnected && canvas.dataset.live) return;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (!w || !h) return;
      // Held still, a scene keeps the frame it has. One that has none yet draws its first, and
      // so does one whose screen has changed size: a wallpaper that starts or is given a new
      // scene while it is held is not a blank screen until it is let go.
      // A new place in the room counts as well: the frame it holds is of the old one.
      const fits = size === w + 'x' + h, place = room?.() || null;
      if (held && drawn && fits && place === placed) return;
      if (now - last < 33 && fits) return;
      const k = look(opts?.());
      // The scene's own clock, so a change of speed carries on from where it was.
      clock += Math.min(0.25, last ? (now - last) / 1000 : 0) * k.speed;
      last = now;
      if (!fits) { size = w + 'x' + h; canvas.width = w; canvas.height = h; state = {}; scene.init?.(state, w, h); }
      c.clearRect(0, 0, w, h);
      // A flat scene on the wall round the person, when this screen has a place on it.
      const piece = scene.wall && inRoom(k) ? Space.wall(k.room.panel, k.room.eye) : null;
      if (piece) {
        k.px = piece.w / w;
        c.save();
        c.setTransform(w / piece.w, 0, 0, h / piece.h, (-piece.left * w) / piece.w, (-piece.top * h) / piece.h);
        scene.wall(c, piece, k.wall * k.speed, k);
        c.restore();
        c.globalAlpha = 1;
      } else scene.draw(c, state, w, h, still.matches ? 3 : clock, k);
      drawn = true; placed = place;
      if (still.matches) stopped = true;
    };
    if (scene) raf = requestAnimationFrame(frame);
    return () => { stopped = true; cancelAnimationFrame(raf); c.clearRect(0, 0, canvas.width, canvas.height); };
  }

  let stopMain = null, held = false, room = null;
  return {
    // Holds every scene on its current frame, or lets them move again.
    hold(on) { held = !!on; },
    // The scenes to pick from. The alignment guide is not one of them.
    names: () => Object.entries(scenes).filter(([, s]) => !s.hidden).map(([name, s]) => [name, s.label]),
    // The settings a scene answers to, as [key, words] pairs. Empty for a name that is no scene.
    knobs: (name) => Object.entries(scenes[name]?.knobs || {}),
    // The lowest and highest a slider setting goes, and the checked form of saved settings.
    range: [LOW, HIGH],
    tuned, starCount,
    // Sets the window's backdrop. Anything that is not a scene name turns it off.
    set(name, opts) {
      stopMain?.(); stopMain = null;
      const canvas = document.getElementById('backdrop');
      document.body.classList.toggle('has-backdrop', !!scenes[name]);
      if (canvas && scenes[name]) stopMain = run(canvas, name, opts);
    },
    // Draws a scene in a canvas of the caller's. Gives back the function that stops it.
    draw: (canvas, name, opts) => (scenes[name] ? run(canvas, name, opts) : () => {}),
    // A small live preview. It stops by itself once its canvas leaves the page.
    preview(name, opts) {
      const canvas = document.createElement('canvas');
      canvas.className = 'swatch backdrop-prev';
      if (!scenes[name]) return canvas;
      const stop = run(canvas, name, opts);
      const watch = setInterval(() => { if (!canvas.isConnected) { stop(); clearInterval(watch); } }, 2000);
      return canvas;
    },
    // Tells the scenes where this window's screen is in the room: a function that gives
    // { eye, panel } as space.js makes them, or nothing for a window that stands alone.
    setRoom(f) { room = f; },
    setLoad(v) { load = Math.max(0, Math.min(1, v || 0)); },
  };
})();
