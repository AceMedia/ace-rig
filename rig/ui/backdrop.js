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

  const scenes = {
    grid: {
      label: 'Grid',
      knobs: { strength: 'Brightness', size: 'Line weight', speed: 'Speed', colour: 'Colour' },
      draw(c, s, w, h, t, k) {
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
    },
  };

  const still = matchMedia('(prefers-reduced-motion: reduce)');
  let load = 0;

  function look(o) {
    const cs = getComputedStyle(document.documentElement), v = (n) => cs.getPropertyValue(n).trim();
    const t = tuned(o);
    return {
      accent: t.colour || v('--accent') || '#ff4fd8', second: t.colour2 || v('--hot') || '#ffc23d', second2: t.colour2, ink: v('--ink') || '#eeeef0', load,
      speed: t.speed, strength: t.strength, count: t.count, size: t.size,
      a: (alpha) => Math.max(0, Math.min(1, alpha * t.strength)), hex,
      // This window's screen in the room, when it has one, and the clock every window shares.
      room: room?.() || null, wall: still.matches ? 0 : Date.now() / 1000,
    };
  }

  // Runs one scene in one canvas until the function it gives back is called. `opts`, when
  // given, is asked on every frame for the scene's settings, so a change shows at once.
  function run(canvas, name, opts) {
    const scene = scenes[name];
    const c = canvas.getContext('2d');
    let state = {}, size = '', raf = 0, last = 0, clock = 0, stopped = false, drawn = false;
    const frame = (now) => {
      if (stopped) return;
      raf = requestAnimationFrame(frame);
      if (document.hidden || !canvas.isConnected && canvas.dataset.live) return;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (!w || !h) return;
      // Held still, a scene keeps the frame it has. One that has none yet draws its first, and
      // so does one whose screen has changed size: a wallpaper that starts or is given a new
      // scene while it is held is not a blank screen until it is let go.
      const fits = size === w + 'x' + h;
      if (held && drawn && fits) return;
      if (now - last < 33 && fits) return;
      const k = look(opts?.());
      // The scene's own clock, so a change of speed carries on from where it was.
      clock += Math.min(0.25, last ? (now - last) / 1000 : 0) * k.speed;
      last = now;
      if (!fits) { size = w + 'x' + h; canvas.width = w; canvas.height = h; state = {}; scene.init?.(state, w, h); }
      c.clearRect(0, 0, w, h);
      scene.draw(c, state, w, h, still.matches ? 3 : clock, k);
      drawn = true;
      if (still.matches) stopped = true;
    };
    if (scene) raf = requestAnimationFrame(frame);
    return () => { stopped = true; cancelAnimationFrame(raf); c.clearRect(0, 0, canvas.width, canvas.height); };
  }

  let stopMain = null, held = false, room = null;
  return {
    // Holds every scene on its current frame, or lets them move again.
    hold(on) { held = !!on; },
    names: () => Object.entries(scenes).map(([name, s]) => [name, s.label]),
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
