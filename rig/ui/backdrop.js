// Animated backgrounds for the Ace Rig window. Each scene draws into a canvas with the
// theme's colours. One engine drives the window's backdrop and the small previews in Options.
//
// A scene is { name, label, init(state, w, h), draw(c, state, w, h, t, look) }. `t` is seconds,
// `look` is { accent, ink, bg, load } where load is 0..1 (the PC's processor use).

const Backdrop = (() => {
  const rand = (a, b) => a + Math.random() * (b - a);
  const GLYPHS = '01<>[]{}/\\|=+-*#ACERIG';

  const scenes = {
    grid: {
      label: 'Grid',
      draw(c, s, w, h, t, k) {
        // A floor of lines running to a horizon, with a slow sun behind it.
        const horizon = h * 0.42;
        const sun = c.createRadialGradient(w / 2, horizon, 0, w / 2, horizon, h * 0.5);
        sun.addColorStop(0, k.accent + '55'); sun.addColorStop(1, k.accent + '00');
        c.fillStyle = sun; c.fillRect(0, 0, w, h);
        c.strokeStyle = k.accent; c.lineWidth = 1;
        const rows = 14, shift = (t * 0.35) % 1;
        for (let i = 0; i < rows; i++) {
          const z = (i + shift) / rows, y = horizon + (h - horizon) * z * z;
          c.globalAlpha = 0.12 + 0.5 * z; c.beginPath(); c.moveTo(0, y); c.lineTo(w, y); c.stroke();
        }
        for (let i = -12; i <= 12; i++) {
          c.globalAlpha = 0.28; c.beginPath(); c.moveTo(w / 2 + i * w * 0.02, horizon); c.lineTo(w / 2 + i * w * 0.16, h); c.stroke();
        }
        c.globalAlpha = 1;
      },
    },
    rain: {
      label: 'Code rain',
      init(s, w) { s.cols = Array.from({ length: Math.ceil(w / 16) }, () => ({ y: rand(-40, 0), v: rand(6, 16) })); },
      draw(c, s, w, h, t, k) {
        c.font = '13px ui-monospace, Consolas, monospace';
        s.cols.forEach((col, i) => {
          col.y += col.v * (0.6 + k.load) / 30;
          if (col.y * 16 > h + 200) { col.y = rand(-20, 0); col.v = rand(6, 16); }
          for (let j = 0; j < 12; j++) {
            const y = (Math.floor(col.y) - j) * 16;
            if (y < 0 || y > h) continue;
            c.globalAlpha = j === 0 ? 0.9 : 0.42 * (1 - j / 12);
            c.fillStyle = j === 0 ? k.ink : k.accent;
            c.fillText(GLYPHS[(i * 7 + Math.floor(col.y) - j + 9999) % GLYPHS.length], i * 16, y);
          }
        });
        c.globalAlpha = 1;
      },
    },
    stars: {
      label: 'Starfield',
      init(s) { s.stars = Array.from({ length: 170 }, () => ({ x: rand(-1, 1), y: rand(-1, 1), z: rand(0.05, 1) })); },
      draw(c, s, w, h, t, k) {
        const speed = 0.0025 + 0.012 * k.load;
        for (const st of s.stars) {
          st.z -= speed;
          if (st.z <= 0.02) { st.x = rand(-1, 1); st.y = rand(-1, 1); st.z = 1; }
          const x = w / 2 + (st.x / st.z) * w * 0.5, y = h / 2 + (st.y / st.z) * h * 0.5, r = (1 - st.z) * 2.2;
          if (x < 0 || x > w || y < 0 || y > h) continue;
          c.globalAlpha = 0.25 + 0.7 * (1 - st.z); c.fillStyle = st.z < 0.3 ? k.accent : k.ink;
          c.fillRect(x, y, r, r);
        }
        c.globalAlpha = 1;
      },
    },
    plasma: {
      label: 'Plasma',
      draw(c, s, w, h, t, k) {
        // Big soft blobs drifting past each other.
        const blobs = [[0.3, 0.4, 0.55, 0.11, 0.07], [0.7, 0.6, 0.5, -0.08, 0.1], [0.5, 0.25, 0.45, 0.06, -0.09], [0.45, 0.8, 0.5, -0.05, -0.06]];
        blobs.forEach(([bx, by, br, fx, fy], i) => {
          const x = w * (bx + 0.22 * Math.sin(t * fx * 3 + i)), y = h * (by + 0.22 * Math.cos(t * fy * 3 + i * 2)), r = Math.max(w, h) * br;
          const g = c.createRadialGradient(x, y, 0, x, y, r);
          g.addColorStop(0, (i % 2 ? k.accent : k.second) + '3d'); g.addColorStop(1, k.accent + '00');
          c.fillStyle = g; c.fillRect(0, 0, w, h);
        });
      },
    },
    scan: {
      label: 'Scanlines',
      draw(c, s, w, h, t, k) {
        c.fillStyle = k.ink;
        c.globalAlpha = 0.045;
        for (let y = (t * 12) % 4; y < h; y += 4) c.fillRect(0, y, w, 1);
        // Two bright bands roll down the picture, and now and then a row tears sideways.
        for (const [speed, size, a] of [[70, 90, 0.07], [31, 40, 0.05]]) {
          const y = ((t * speed) % (h + size * 2)) - size;
          const g = c.createLinearGradient(0, y, 0, y + size);
          g.addColorStop(0, k.accent + '00'); g.addColorStop(0.5, k.accent); g.addColorStop(1, k.accent + '00');
          c.globalAlpha = a * 4; c.fillStyle = g; c.fillRect(0, y, w, size);
        }
        if (Math.sin(t * 1.7) > 0.93) { c.globalAlpha = 0.16; c.fillStyle = k.second; c.fillRect(0, (Math.sin(t * 91) * 0.5 + 0.5) * h, w, 3); }
        c.globalAlpha = 1;
      },
    },
    pulse: {
      label: 'Load pulse',
      init(s) { s.level = 0; },
      draw(c, s, w, h, t, k) {
        // Waves that grow and quicken with the PC's processor use.
        s.level += (k.load - s.level) * 0.04;
        const amp = h * (0.03 + 0.2 * s.level);
        for (let n = 0; n < 4; n++) {
          c.beginPath();
          for (let x = 0; x <= w; x += 8) {
            const y = h * (0.45 + n * 0.12) + Math.sin(x * 0.006 + t * (0.6 + s.level * 2) + n * 1.3) * amp + Math.sin(x * 0.017 - t * 0.9 + n) * amp * 0.35;
            if (x) c.lineTo(x, y); else c.moveTo(x, y);
          }
          c.strokeStyle = n % 2 ? k.second : k.accent; c.globalAlpha = 0.5 - n * 0.09; c.lineWidth = 1.5; c.stroke();
        }
        c.globalAlpha = 1;
      },
    },
  };

  const still = matchMedia('(prefers-reduced-motion: reduce)');
  let load = 0;

  function look() {
    const cs = getComputedStyle(document.documentElement), v = (n) => cs.getPropertyValue(n).trim();
    return { accent: v('--accent') || '#ff4fd8', second: v('--hot') || '#ffc23d', ink: v('--ink') || '#eeeef0', load };
  }

  // Runs one scene in one canvas until stop() is called.
  function run(canvas, name) {
    const scene = scenes[name];
    const c = canvas.getContext('2d');
    let state = {}, size = '', raf = 0, last = 0, stopped = false;
    const frame = (now) => {
      if (stopped) return;
      raf = requestAnimationFrame(frame);
      if (held || document.hidden || !canvas.isConnected && canvas.dataset.live) return;
      if (now - last < 33) return;
      last = now;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (!w || !h) return;
      if (size !== w + 'x' + h) { size = w + 'x' + h; canvas.width = w; canvas.height = h; state = {}; scene.init?.(state, w, h); }
      c.clearRect(0, 0, w, h);
      scene.draw(c, state, w, h, still.matches ? 3 : now / 1000, look());
      if (still.matches) stopped = true;
    };
    if (scene) raf = requestAnimationFrame(frame);
    return () => { stopped = true; cancelAnimationFrame(raf); c.clearRect(0, 0, canvas.width, canvas.height); };
  }

  let stopMain = null, held = false;
  return {
    // Holds every scene on its current frame, or lets them move again.
    hold(on) { held = !!on; },
    names: () => Object.entries(scenes).map(([name, s]) => [name, s.label]),
    // Sets the window's backdrop. Anything that is not a scene name turns it off.
    set(name) {
      stopMain?.(); stopMain = null;
      const canvas = document.getElementById('backdrop');
      document.body.classList.toggle('has-backdrop', !!scenes[name]);
      if (canvas && scenes[name]) stopMain = run(canvas, name);
    },
    // A small live preview. It stops by itself once its canvas leaves the page.
    preview(name) {
      const canvas = document.createElement('canvas');
      canvas.className = 'swatch backdrop-prev';
      if (!scenes[name]) return canvas;
      const stop = run(canvas, name);
      const watch = setInterval(() => { if (!canvas.isConnected) { stop(); clearInterval(watch); } }, 2000);
      return canvas;
    },
    setLoad(v) { load = Math.max(0, Math.min(1, v || 0)); },
  };
})();
