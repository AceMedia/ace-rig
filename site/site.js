// rig.acemedia.ninja: hero line drawing, small pixel diagrams and scroll reveals. Adapted from the shared AceMedia site script.
(() => {
  const root = document.documentElement;
  const motion = matchMedia('(prefers-reduced-motion: reduce)');

  // The line drawing is HTML so it remains available without JavaScript.
  const art = document.querySelector('.hero-art');
  // Ink the hero drawing before the dither reads its lines, so hatching and contours glow with the rest.
  if (art && window.rigInk) { const svg = art.querySelector('svg'), roles = ['chip', 'memory', 'card', 'tower'], groups = svg ? [...svg.querySelectorAll('.scene > g')] : [];
    try { if (svg) window.rigInk(svg, g => roles[groups.indexOf(g)] || '', true); } catch (e) { console.warn('inking skipped', e); } }
  // The route runs along the floor, so it must vanish where an object stands in front of it,
  // even though the objects themselves are see-through. A mask cut from each object's outline does that.
  if (art) { const svg = art.querySelector('svg'), scene = svg && svg.querySelector('.scene'), NS = 'http://www.w3.org/2000/svg';
    if (scene) [...scene.querySelectorAll(':scope > g[transform]')].forEach((g, i) => g.style.setProperty('--o', i));
    const lines = scene ? [...scene.children].filter(el => el.matches('.route, path[stroke="var(--accent)"], .hero-packet')) : [];
    if (lines.length) { const mask = document.createElementNS(NS, 'mask'); mask.id = 'route-mask'; mask.setAttribute('maskUnits', 'userSpaceOnUse'); mask.setAttribute('x', '-200'); mask.setAttribute('y', '-200'); mask.setAttribute('width', '1600'); mask.setAttribute('height', '1100');
      mask.innerHTML = '<rect x="-200" y="-200" width="1600" height="1100" fill="#fff"/>' + [...scene.querySelectorAll(':scope > g')].map(g => [...g.querySelectorAll('.contour')].map(c => `<path d="${c.getAttribute('d')}" transform="${g.getAttribute('transform')}" fill="#000" stroke="#000" stroke-width="5"/>`).join('')).join('');
      const wrap = document.createElementNS(NS, 'g'); wrap.setAttribute('class', 'routes'); wrap.setAttribute('mask', 'url(#route-mask)'); scene.prepend(mask); lines[0].before(wrap); lines.forEach(el => wrap.appendChild(el)); } }

  if (art && window.mountCoverLattice) {
    const start = () => { try { window.mountCoverLattice(art); } catch (e) { console.warn('lattice unavailable', e); } };
    // Mount once the page has settled, so first paint and input are never waiting on WebGL.
    ('requestIdleCallback' in window) ? requestIdleCallback(start, { timeout: 1500 }) : setTimeout(start, 300);
  }

  // Static dither fills: an ordered (Bayer 8x8) threshold over a simple gradient, drawn small and scaled up hard-edged.
  const b2 = (x, y) => { x = Math.floor(x); y = Math.floor(y); const v = x * .5 + y * y * .75; return v - Math.floor(v); };
  const bayer = (x, y) => (b2(x / 4, y / 4) * .25 + b2(x / 2, y / 2)) * .25 + b2(x, y);
  const shapes = {
    corner: (u, v) => Math.pow(Math.max(0, u * (1 - v)), 1.5) * 1.15,
    flat: (u, v, c) => +c.dataset.level || .5,
    // Sky above a planet arc: a glow hugging the limb, a faint band of Milky Way, and scattered faint stars. Nothing below the arc.
    sky: (u, v, c, i, j) => { const ch = c.clientHeight, p = c.parentElement.clientHeight / ch, arc = (1 - p) + p * (1 - 2.9 * u * (1 - u)); if (v >= arc) return 0;
      const glow = .5 * Math.exp(-(arc - v) * ch / 46), fade = Math.max(0, Math.min(1, (v - .14) / .4));
      const band = Math.exp(-Math.pow(v - (.1 + .5 * u), 2) / .012) * .2 * (.55 + .45 * Math.sin(u * 37) * Math.sin(v * 21 + u * 9));
      const h = Math.sin(i * 127.1 + j * 311.7) * 43758.5453; return Math.max((h - Math.floor(h)) < .0035 ? fade : 0, (glow + band) * fade); },
    fade: u => Math.pow(1 - u, 1.25) * .95,
    rise: (u, v) => Math.pow(v, 1.7) * .9 * (.6 + .4 * Math.sin(u * 9 + v * 3) * Math.sin(u * 2.3 + 1)),
  };
  const paint = c => {
    const w = Math.max(1, Math.round(c.clientWidth / 3)), h = Math.max(1, Math.round(c.clientHeight / 3));
    c.width = w; c.height = h;
    const x = c.getContext('2d'), f = shapes[c.dataset.dither] || shapes.corner;
    if (!x) return;
    x.fillStyle = getComputedStyle(c).color;
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) if (bayer(i, j) < f(i / w, j / h, c, i, j)) x.fillRect(i, j, 1, 1);
  };
  const fills = [...document.querySelectorAll('canvas.dither, canvas.dz')];
  if (fills.length && 'ResizeObserver' in window) {
    const ro = new ResizeObserver(es => es.forEach(e => paint(e.target)));
    fills.forEach(c => ro.observe(c));
    matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => fills.forEach(paint));
    addEventListener('rig-theme', () => requestAnimationFrame(() => fills.forEach(paint)));
  }

  // The nav marks whichever section is in view.
  if ('IntersectionObserver' in window) {
    const links = new Map(); document.querySelectorAll('.nav nav a[href^="#"]').forEach(l => links.set(l.hash.slice(1), l));
    const spy = new IntersectionObserver(es => es.forEach(e => { const l = links.get(e.target.id); if (l) l.classList.toggle('here', e.isIntersecting); }), { rootMargin: '-45% 0px -50% 0px' });
    links.forEach((l, id) => { const el = document.getElementById(id); if (el) spy.observe(el); });
  }

  // Small pixel diagrams. Same grid and frame rate, different loops; they pause off screen. None shows real readings.
  const vz = [...document.querySelectorAll('canvas.vz')];
  if (vz.length) {
    const rgbOf = c => { c = c.trim(); if (c[0] === '#') { const n = parseInt(c.slice(1), 16); return [n >> 16, n >> 8 & 255, n & 255]; } return (c.match(/[\d.]+/g) || [255, 255, 255]).slice(0, 3).map(Number); };
    const clamp = v => Math.max(0, Math.min(1, v));
    const draw = {
      // Scrolling load bars for processor, memory and graphics. Made-up values.
      charts({ w, h, t, put, dith, ink, acc }) {
        const g = Math.max(3, Math.round(w * .03)), pw = Math.floor((w - 2 * g) / 3), step = 4;
        for (let n = 0; n < 3; n++) { const x0 = n * (pw + g), cols = Math.floor(pw / step);
          for (let j = 0; j < h; j++) for (let i = 0; i < cols * step - 1; i++) dith(x0 + i, j, .07, ink);
          for (let c = 0; c < cols; c++) { const s = Math.floor(t * 3) + c, k = [.42 + .3 * Math.sin(s * .31) + .16 * Math.sin(s * 1.13), .56 + .06 * Math.sin(s * .12), .3 + .26 * Math.max(0, Math.sin(s * .17)) + .08 * Math.sin(s * .9)][n];
            const top = Math.round(h * (1 - clamp(k))), now = c === cols - 1;
            for (let j = top; j < h; j++) for (let i = 0; i < step - 1; i++) { const x = x0 + c * step + i; if (j < top + 2 || now) put(x, j, acc); else dith(x, j, .5, ink); } } }
      },
      // A change on trial: fifteen blocks count down, and the bar goes back to where it was.
      trial({ w, h, t, put, dith, ink, acc }) {
        const T = 10, ph = (t % T) / T, n = 15, gap = 2, bw = Math.floor((w - gap * (n - 1)) / n), left = ph < .12 ? n : Math.max(0, Math.ceil(n * (1 - (ph - .12) / .7)));
        const bh = Math.round(h * .34), y = h - bh, trackH = Math.round(h * .26), ty = Math.round(h * .12);
        for (let b = 0; b < n; b++) for (let j = y; j < h; j++) for (let i = 0; i < bw; i++) if (b < left) put(b * (bw + gap) + i, j, acc); else dith(b * (bw + gap) + i, j, .14, ink);
        const was = .42, want = .78, k = ph < .06 ? was + (want - was) * (ph / .06) : ph < .82 ? want : want + (was - want) * clamp((ph - .82) / .06);
        for (let j = ty; j < ty + trackH; j++) for (let i = 0; i < w; i++) { const u = i / w; if (u < Math.min(k, was)) put(i, j, ink); else if (u < k) dith(i, j, .55, acc); else dith(i, j, .1, ink); }
        for (let j = ty - 3; j < ty + trackH + 3; j++) put(Math.round(w * was), j, ink);
      },
      // Windows stepping through layouts; the active one keeps its border while the others are dimmed.
      snap({ w, h, t, put, dith, ink, acc }) {
        const sets = [[[0, 0, 2 / 3, 1], [2 / 3, 0, 1 / 3, 1]], [[0, 0, 1 / 3, 1], [1 / 3, 0, 1 / 3, 1], [2 / 3, 0, 1 / 3, 1]], [[0, 0, .5, .5], [.5, 0, .5, .5], [0, .5, .5, .5], [.5, .5, .5, .5]], [[0, 0, 1 / 3, 1], [1 / 3, 0, 2 / 3, 1]]];
        const step = Math.floor(t / 2.2), set = sets[step % sets.length], inn = clamp((t % 2.2) / .35), on = step % set.length;
        set.forEach(([x, y, ww, hh], n) => { const g = 2, x0 = Math.round(x * w) + g, y0 = Math.round(y * h) + g, x1 = Math.round((x + ww) * w) - g, y1 = Math.round((y + hh) * h) - g, yb = Math.round(y0 + (y1 - y0) * inn);
          for (let j = y0; j < yb; j++) for (let i = x0; i < x1; i++) { const edge = i < x0 + 2 || i >= x1 - 2 || j < y0 + 2 || j >= y1 - 2;
            if (n === on && edge) put(i, j, acc); else dith(i, j, j < y0 + 6 ? .8 : n === on ? .34 : .13, ink); } });
      },
      // The whole PC, with the part Linux uses picked out, moving under a limit that slides.
      share({ w, h, t, put, dith, ink, acc }) {
        const lim = .5 + .16 * Math.sin(Math.floor(t / 1.4) * 1.9), ly = Math.round(h * (1 - lim));
        for (let i = 0; i < w; i++) { const s = i * .045 + t * .7, pc = .74 + .08 * Math.sin(s) + .04 * Math.sin(s * 2.7), lx = Math.min(lim - .03, .34 + .14 * Math.sin(s * .8 + 1) + .07 * Math.sin(s * 2.1));
          const yp = Math.round(h * (1 - pc)), yl = Math.round(h * (1 - lx));
          for (let j = yp; j < h; j++) if (j >= yl) { if (j < yl + 2) put(i, j, acc); else dith(i, j, .6, acc); } else dith(i, j, j < yp + 2 ? 2 : .2, ink);
          if (i % 6 < 4) { put(i, ly, ink); put(i, ly + 1, ink); } }
      },
      // You, Ace Rig, the saved earlier value and Windows, as PC parts.
      read: o => lane(o, 'read'), change: o => lane(o, 'change'), undo: o => lane(o, 'undo'),
    };
    // The four stations are parts of a PC, joined by a trace on the board: a monitor (you), a processor (Ace Rig),
    // a memory stick (the saved earlier value) and a tower (Windows), whose side window shows the setting as a level.
    const lane = ({ w, h, t, put, dith, ink, acc }, kind) => {
      const X = [0, 1, 2, 3].map(n => Math.round(w * (.125 + n * .25))), base = Math.round(h * .74), bus = base + 6, WAS = .4, NOW = .85;
      const T = kind === 'read' ? 5 : 7, ph = (t % T) / T, span = (a, b) => clamp((ph - a) / (b - a)), going = k => k > 0 && k < 1;
      const box = (x, y, bw, bh, lvl, col) => { for (let j = 0; j < bh; j++) for (let i = 0; i < bw; i++) dith(x + i, y + j, lvl, col); };
      const edge = (x, y, bw, bh, col) => { box(x, y, bw, 1, 2, col); box(x, y + bh - 1, bw, 1, 2, col); box(x, y, 1, bh, 2, col); box(x + bw - 1, y, 1, bh, 2, col); };
      const level = (x, y, bw, bh, v, col) => { box(x, y, bw, bh, .1, ink); const n = Math.round(bh * v); box(x, y + bh - n, bw, n, 2, col); };
      // A value on the move: down off one part, along the trace, up into the next, with a short tail.
      const send = (from, to, k, col) => { const drop = bus - base, run = Math.abs(X[to] - X[from]), all = run + drop * 2, dir = Math.sign(X[to] - X[from]);
        const spot = d => d < drop ? [X[from], base + d] : d < drop + run ? [X[from] + dir * (d - drop), bus] : [X[to], bus - (d - drop - run)];
        for (let n = 3; n >= 0; n--) { const [x, y] = spot(Math.max(0, k * all - n * 4)).map(Math.round), s = n ? 1 : 2; for (let j = -s; j <= s; j++) for (let i = -s; i <= s; i++) if (n < 3 || (i + j) % 2) put(x + i, y + j, col, n ? 170 : 255); } };
      let shown = 0, shownCol = ink, saved = 0, set = WAS, setCol = ink, busy = false; const sends = [];
      if (kind === 'read') { const ask = span(.06, .3), back = span(.4, .72); if (going(ask)) sends.push([1, 3, ask, acc]); if (going(back)) sends.push([3, 0, back, ink]); shown = WAS * span(.72, .82) * (1 - span(.96, 1)); busy = ph < .1; }
      if (kind === 'change') { const ask = span(.04, .16), keep = span(.22, .42), go = span(.52, .72), k = span(.72, .82);
        if (going(ask)) sends.push([0, 1, ask, acc]); if (going(keep)) sends.push([3, 2, keep, ink]); if (going(go)) sends.push([1, 3, go, acc]);
        shown = NOW; shownCol = acc; saved = span(.42, .5); set = WAS + (NOW - WAS) * k; if (k > 0) setCol = acc; busy = ph > .15 && ph < .55; }
      if (kind === 'undo') { const ask = span(.04, .2), back = span(.32, .6), k = span(.6, .7); if (going(ask)) sends.push([0, 1, ask, acc]); if (going(back)) sends.push([2, 3, back, ink]);
        shown = k >= 1 ? WAS : NOW; shownCol = k >= 1 ? ink : acc; saved = 1 - span(.88, .97); set = NOW + (WAS - NOW) * k; if (k < 1) setCol = acc; busy = ph > .19 && ph < .34; }
      // The trace, with a solder pad under each part.
      for (let i = X[0]; i <= X[3]; i++) put(i, bus, ink, 90);
      X.forEach(x => { for (let j = base; j < bus; j++) put(x, j, ink, 90); box(x - 1, bus - 1, 3, 3, 2, ink); });
      // Monitor.
      const mx = X[0] - 11, my = base - 22; edge(mx, my, 23, 17, ink); level(mx + 9, my + 3, 5, 11, shown, shownCol); box(mx + 3, my + 4, 4, 1, .5, ink); box(mx + 3, my + 7, 4, 1, .5, ink); box(mx + 16, my + 4, 4, 1, .5, ink); box(X[0] - 1, base - 5, 3, 3, 2, ink); box(X[0] - 5, base - 2, 11, 2, 2, ink);
      // Processor: pins on all four sides, and a core that lights while it works.
      const cx = X[1] - 8, cy = base - 20; for (let k = 2; k < 16; k += 3) { box(cx + k, cy - 2, 1, 2, 2, ink); box(cx + k, cy + 17, 1, 2, 2, ink); box(cx - 2, cy + k, 2, 1, 2, ink); box(cx + 17, cy + k, 2, 1, 2, ink); }
      box(cx, cy, 17, 17, .4, acc); edge(cx, cy, 17, 17, acc); for (let j = 4; j < 13; j++) for (let i = 4; i < 13; i++) put(cx + i, cy + j, ink, 0); if (busy) box(cx + 5, cy + 5, 7, 7, Math.floor(t * 6) % 2 ? 2 : .6, acc); else edge(cx + 5, cy + 5, 7, 7, acc);
      // Memory stick: its four chips fill as the earlier value is kept.
      const rx = X[2] - 12, ry = base - 16; edge(rx, ry, 25, 13, ink); for (let k = 0; k < 4; k++) { const on = saved * 4 > k; box(rx + 3 + k * 5, ry + 3, 4, 7, on ? 2 : .16, ink); } for (let k = 1; k < 24; k += 2) if (k !== 13) box(rx + k, ry + 13, 1, 3, 2, ink);
      // Tower.
      const tx = X[3] - 9, ty = base - 26; edge(tx, ty, 19, 26, ink); box(tx + 3, ty + 3, 8, 1, 2, ink); box(tx + 3, ty + 5, 8, 1, 2, ink); box(tx + 14, ty + 3, 2, 2, 2, acc); edge(tx + 3, ty + 9, 13, 14, ink); level(tx + 5, ty + 11, 9, 10, set, setCol);
      sends.forEach(s => send(...s));
    };
    // The moment each of these is shown at when nothing may move.
    const STILL = { read: 4.4, change: 6.3, undo: 5.6 }, stillAt = c => STILL[c.dataset.viz] ?? 3.2 + c._off;
    const render = (c, t) => {
      const w = Math.max(8, Math.round(c.clientWidth / 3)), h = Math.max(8, Math.round(c.clientHeight / 3));
      if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
      const x = c.getContext('2d'), img = x.createImageData(w, h), d = img.data;
      const put = (i, j, col, a = 255) => { if (i < 0 || j < 0 || i >= w || j >= h) return; const k = (j * w + i) * 4; d[k] = col[0]; d[k + 1] = col[1]; d[k + 2] = col[2]; d[k + 3] = a; };
      const ink = rgbOf(getComputedStyle(c).color), acc = rgbOf(getComputedStyle(document.documentElement).getPropertyValue('--accent') || '#ff4fd8');
      draw[c.dataset.viz]({ w, h, t, put, ink, acc, dith: (i, j, l, col) => { if (bayer(i, j) < l) put(i, j, col); } });
      x.putImageData(img, 0, 0);
    };
    const quiet = matchMedia('(prefers-reduced-motion: reduce)').matches, seen = new Set(); let last = 0;
    vz.forEach((c, n) => { c._off = n * 1.7; render(c, stillAt(c)); });
    if (!quiet && 'IntersectionObserver' in window) {
      const vo = new IntersectionObserver(es => es.forEach(e => e.isIntersecting ? seen.add(e.target) : seen.delete(e.target)));
      vz.forEach(c => vo.observe(c));
      const loop = now => { requestAnimationFrame(loop); if (now - last < 83 || !seen.size) return; last = now; seen.forEach(c => render(c, now / 1000 + c._off)); };
      requestAnimationFrame(loop);
    } else addEventListener('resize', () => vz.forEach(c => render(c, stillAt(c))));
  }

  // Planet arcs. Each is one canvas: random (not ordered) dither for the sky glow and Milky Way, a star field,
  // and the planet itself with a ragged dithered limb. Scrolling moves the whole field and pulls the horizon nearer.
  const planets = [...document.querySelectorAll('canvas.planet-sky')];
  if (planets.length) {
    const col = v => { const n = (v.match(/-?[\d.]+/g) || []).map(Number); return /^color\(/.test(v) ? n.slice(0, 3).map(x => Math.round(x * 255)) : n.slice(0, 3); };
    const hash = (x, y) => { let h = (x * 374761393 + y * 668265263) | 0; h = (h ^ (h >>> 13)) * 1274126177 | 0; return ((h ^ (h >>> 16)) >>> 0) / 4294967295; };
    planets.forEach(c => { const sky = c.parentElement.querySelector(':scope > .sky'); if (sky) { const wrap = document.createElement('div'); wrap.className = 'sky-clip'; sky.before(wrap); wrap.appendChild(sky); } });
    const drawPlanet = (c, p) => {
      const w = Math.max(8, Math.round(c.clientWidth / 3)), h = Math.max(8, Math.round(c.clientHeight / 3));
      if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
      const cs = getComputedStyle(c), ink = col(cs.color), below = col(cs.outlineColor), star = col(cs.textDecorationColor);
      const x = c.getContext('2d'), img = x.createImageData(w, h), d = img.data;
      // The canvas runs from well above the arc to well below it, so the sky can thin out upwards and the planet can
      // dissolve downwards behind the start of the next section.
      const H = c.clientHeight, P = c.parentElement.clientHeight, A = 300, ph = P / H, pb = (A + P) / H;
      const top = pb - ph * (.92 + .2 * p), amp = ph * 2.9 * (1.12 - .34 * p), ang = (p - .5) * .9, ca = Math.cos(ang), sa = Math.sin(ang), cx = w / 2, py = h * (A / H) * .9;
      for (let j = 0; j < h; j++) { const v = j / h, ypx = v * H;
        for (let i = 0; i < w; i++) { const u = i / w, arc = top + ph - amp * u * (1 - u) * .82 - ph * .1, k = (j * w + i) * 4, depth = (v - arc) * H;   // depth in CSS pixels
          if (depth > (hash(i, j) - .5) * 14) {
            // The planet: dark at the limb, then stippled away with distance below the curve, so the fade keeps the arc's shape.
            const t = depth / 400;
            if (t < 1 && hash(i * 3 + 1, j * 7) >= Math.pow(t, .8)) { d[k] = below[0]; d[k + 1] = below[1]; d[k + 2] = below[2]; d[k + 3] = 255; }
            continue; }
          const up = -depth, rise = Math.max(0, Math.min(1, (ypx - 50) / 190));
          let a = 0;
          // A thin glow off the world. It belongs to the planet, so it stays put while the stars turn.
          if (hash(i + 17, j + 101) < .21 * Math.exp(-up / 62) * (.4 + .6 * rise)) a = 115;
          const fx = Math.round(ca * (i - cx) - sa * (j - py) + cx), fy = Math.round(sa * (i - cx) + ca * (j - py) + py), n = hash(fx + 911, fy + 37);
          // The glow is grey; the stars themselves take the accent.
          let tone = ink; if (n < .0034 * rise) { a = n < .0009 ? 255 : 190; tone = star; }
          if (a) { d[k] = tone[0]; d[k + 1] = tone[1]; d[k + 2] = tone[2]; d[k + 3] = a; } } }
      x.putImageData(img, 0, 0);
      // The turning stars are separate elements. Clip them to the sky, so none shows through the planet or below it.
      const clip = c.parentElement.querySelector('.sky-clip');
      if (clip) { const W = c.clientWidth, pts = [`0px -700px`, `${W}px -700px`];
        for (let s = 24; s >= 0; s--) { const u = s / 24, arc = top + ph - amp * u * (1 - u) * .82 - ph * .1; pts.push(`${(u * W).toFixed(0)}px ${(arc * H - A - 9).toFixed(0)}px`); }
        clip.style.clipPath = `polygon(${pts.join(',')})`; }
    };
    const live = new Set(), calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
    const progress = c => { const r = c.parentElement.getBoundingClientRect(); return Math.max(0, Math.min(1, 1 - (r.top + r.height) / (innerHeight + r.height))); };
    const paintPosition = c => {
      const p = calm ? .5 : Math.round(progress(c) * 160) / 160;
      if (p !== c._p) {
        drawPlanet(c, p);
        c._p = p;
      }
    };
    let frame = 0;
    const tick = () => {
      live.forEach(paintPosition);
      frame = !calm && live.size ? requestAnimationFrame(tick) : 0;
    };
    if ('IntersectionObserver' in window) {
      // Paint each divider as it approaches the viewport. Its first frame uses the current scroll position.
      const observer = new IntersectionObserver(entries => {
        for (const entry of entries) {
          if (entry.isIntersecting) live.add(entry.target);
          else live.delete(entry.target);
        }
        if (live.size && !frame) tick();
      }, { rootMargin: '320px 0px' });
      planets.forEach(c => observer.observe(c));
    } else {
      planets.forEach(c => live.add(c));
      tick();
    }
    const redraw = () => {
      planets.forEach(c => { c._p = -1; });
      live.forEach(paintPosition);
    };
    addEventListener('rig-theme', () => requestAnimationFrame(redraw));
    matchMedia('(prefers-color-scheme: dark)').addEventListener('change', redraw);
    addEventListener('resize', redraw);
  }

  // Ember band: the rising dither drifts like slow lava and throws the odd spark. Not interactive; pauses off screen.
  const band = document.querySelector('canvas.dither[data-dither="rise"]');
  if (band && !matchMedia('(prefers-reduced-motion: reduce)').matches && 'IntersectionObserver' in window) {
    const x = band.getContext('2d'); let on = false, raf = 0, last = 0;
    const sparks = Array.from({ length: 36 }, (_, n) => ({ u: (n * .6180339) % 1, v: 1 + (n * .37) % 1, s: .05 + (n % 7) * .012, w: (n * 2.3) % 6.28 }));
    const rgb = col => (col.match(/[\d.]+/g) || [255, 255, 255]).slice(0, 3).map(Number);
    const frame = now => {
      if (!on) return; raf = requestAnimationFrame(frame);
      if (now - last < 80) return; const dt = Math.min(.2, (now - last) / 1000); last = now;   // about 12 frames a second
      const w = Math.max(1, Math.round(band.clientWidth / 3)), h = Math.max(1, Math.round(band.clientHeight / 3));
      if (band.width !== w || band.height !== h) { band.width = w; band.height = h; }
      const t = now / 1000, img = x.createImageData(w, h), d = img.data, [r, g, b] = rgb(getComputedStyle(band).color);
      for (let j = 0; j < h; j++) { const v = j / h, base = Math.pow(v, 1.7);
        for (let i = 0; i < w; i++) { const u = i / w;
          const lava = .6 + .4 * Math.sin(u * 9 + v * 3 + Math.sin(t * .23 + u * 4) * 1.4) * Math.sin(u * 2.3 + 1 - t * .11);
          const plume = Math.max(0, Math.sin(u * 17 + t * .31) * Math.sin(v * 7 - t * .8 + u * 5)) * .35 * v;
          if (bayer(i, j) < base * .9 * lava + plume) { const k = (j * w + i) * 4; d[k] = r; d[k + 1] = g; d[k + 2] = b; d[k + 3] = 255; } } }
      x.putImageData(img, 0, 0);
      x.fillStyle = getComputedStyle(document.documentElement).getPropertyValue('--accent') || '#ff4fd8';
      for (const s of sparks) { s.v -= s.s * dt * 2.2; s.u += Math.sin(t * .9 + s.w) * .0012;
        if (s.v < .05) { s.v = 1; s.u = (s.u + .37) % 1; }
        if (bayer(Math.floor(s.u * w), Math.floor(s.v * h)) < s.v * 1.1) x.fillRect(Math.floor(s.u * w), Math.floor(s.v * h), 1, 1); }
    };
    new IntersectionObserver(([e]) => { on = e.isIntersecting; cancelAnimationFrame(raf); if (on) raf = requestAnimationFrame(frame); }).observe(band);
  }

  // Pixel labels inside drawings: size each so it lands on exactly 8 screen pixels, whatever the drawing's scale.
  const fitLabels = () => document.querySelectorAll('.hero-art text, .map-art text').forEach(t => { const m = t.getScreenCTM(); if (m && m.a) t.setAttribute('font-size', (8 / m.a).toFixed(2)); });
  addEventListener('resize', fitLabels); document.fonts && document.fonts.ready.then(fitLabels); setTimeout(fitLabels, 0);

  // What Ace Rig reads and what it changes, on an isometric floor. x runs down-right, y down-left.
  const map = document.querySelector('.map-art');
  if (map) {
    const P = (x, y, z) => `${+(x - y).toFixed(1)} ${+((x + y) / 2 - z).toFixed(1)}`;
    const face = (pts, extra) => `<path class="ink" d="M${pts.join(' L')} Z" fill="var(--surface)" pathLength="1"${extra}/>`;
    const box = (w, d, h, z = 0, cx = 0, cy = 0, extra = '') => { const a = cx - w / 2, A = cx + w / 2, b = cy - d / 2, B = cy + d / 2, t = z + h;
      return face([P(a, B, z), P(A, B, z), P(A, B, t), P(a, B, t)], extra) + face([P(A, b, z), P(A, B, z), P(A, B, t), P(A, b, t)], extra) + face([P(a, b, t), P(A, b, t), P(A, B, t), P(a, B, t)], extra); };
    const mark = (pts, close = ' Z') => `<path class="ink" d="M${pts.join(' L')}${close}" stroke="var(--accent)" pathLength="1"/>`;
    const ring = (cx, r, z) => mark(Array.from({ length: 16 }, (_, i) => P(cx + r * Math.cos(i * Math.PI / 8), r * Math.sin(i * Math.PI / 8), z)));
    const U = 46, OX = 80, OY = 44, S = (x, y) => [OX + (x - y) * U, OY + (x + y) * U / 2];
    const line = pts => 'M' + pts.map(([x, y]) => S(x, y).map(v => +v.toFixed(1)).join(' ')).join(' L');
    const node = (x, y, role, inner) => { const [sx, sy] = S(x, y); return [x + y, `<g data-role="${role}" transform="translate(${sx.toFixed(1)} ${sy.toFixed(1)})">${inner}</g>`]; };
    const HUB = [9.5, 1.5], ins = [-1.5, .5, 2.5, 4.5], outs = [-6, -3, 0];
    const inRuns = ins.map(y => [[4, y], [6.75, y], [6.75, HUB[1]], HUB]), outRuns = outs.map(y => [HUB, [12.25, HUB[1]], [12.25, y], [14.75, y]]), you = [HUB, [9.5, -3.6]];
    const flow = (runs, cls = '') => runs.map(r => `<path class="flow${cls}" d="${line(r)}"/>`).join('');
    const joints = [...ins.map(y => [6.75, y]), [6.75, HUB[1]], [12.25, HUB[1]], ...outs.map(y => [12.25, y])].map(([x, y]) => { const [sx, sy] = S(x, y); return `<rect x="${sx - 2.5}" y="${sy - 2.5}" width="5" height="5" fill="currentColor" stroke="none" opacity=".55"/>`; }).join('');
    const nodes = [
      node(4, -1.5, 'chip', box(62, 62, 6) + box(40, 40, 12, 10)),
      node(4, .5, 'memory', [-18, 0, 18].map(y => box(60, 7, 28, 0, 0, y)).join('')),
      node(4, 2.5, 'card', box(84, 40, 16) + ring(-21, 14, 16) + ring(21, 14, 16)),
      node(4, 4.5, 'drive', box(56, 42, 13) + box(56, 42, 13, 20)),
      node(...HUB, 'hub', box(74, 74, 18) + box(74, 74, 18, 26) + box(74, 74, 18, 52) + mark([P(-20, -20, 70), P(20, -20, 70), P(20, 20, 70), P(-20, 20, 70)])),
      node(9.5, -3.6, 'screen', box(40, 26, 4) + box(104, 8, 66, 12) + mark([P(-44, 4, 30), P(-26, 4, 46), P(-12, 4, 36), P(8, 4, 62), P(24, 4, 44), P(44, 4, 56)], '')),
      node(14.75, 0, 'windows', [[-19, -19], [19, -19], [-19, 19], [19, 19]].map(([x, y]) => box(32, 32, 16, 0, x, y)).join('')),
      node(14.75, -3, 'windows', box(74, 74, 6) + box(50, 50, 6, 18) + box(28, 28, 8, 36)),
      node(14.75, -6, 'linux', box(52, 52, 46, 0, 0, 0, ' stroke-dasharray="5 4"').replaceAll('class="ink" ', '')),
    ].sort((a, b) => a[0] - b[0]).map(n => n[1]).join('');
    const tag = (x, y, dy, t) => { const [sx, sy] = S(x, y); return `<text x="${sx}" y="${sy + dy}" text-anchor="middle" fill="currentColor">${t}</text>`; };
    const pkt = (r, t, d, fill = 'var(--accent)') => `<rect class="pkt" width="7" height="7" x="-3.5" y="-3.5" fill="${fill}" stroke="none" style="offset-path:path('${line(r)}');--t:${t}s;--d:${d}s"/>`;
    map.innerHTML = `<svg viewBox="0 0 1100 470" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round" stroke-linecap="round">
      ${flow(inRuns)}${flow([you])}${flow(outRuns.slice(1))}${flow(outRuns.slice(0, 1), ' rare')}${joints}${nodes}
      ${inRuns.map((r, i) => pkt(r, 3.6 + i * .4, -i * 1.3, 'currentColor')).join('')}${pkt(you, 2.6, -.4, 'currentColor')}${outRuns.map((r, i) => pkt(r, 4.2 + i * .6, -i * 1.7)).join('')}
      ${tag(4, -1.5, 52, 'Processor')}${tag(4, .5, 50, 'Memory')}${tag(4, 2.5, 52, 'Graphics')}${tag(4, 4.5, 46, 'Drives')}${tag(...HUB, 62, 'Ace Rig')}${tag(9.5, -3.6, 48, 'Window and tray')}${tag(14.75, 0, 60, 'Windows settings')}${tag(14.75, -3, 58, 'Open windows')}${tag(14.75, -6, 48, 'Linux')}
    </svg>`;
  }

  if (map && window.rigInk) { try { window.rigInk(map.querySelector('svg'), g => g.dataset.role || (g.parentNode.dataset && g.parentNode.dataset.role) || ''); } catch (e) { console.warn('inking skipped', e); } }
  fitLabels();

  // Keep the final accessible value stable while the decorative digits count.
  const fmt = new Intl.NumberFormat('en-GB');
  const activeCounts = new Map();
  const count = el => {
    const to = +el.dataset.count, t0 = performance.now(), dur = to > 100 ? 2600 : 900;
    const tick = t => {
      if (motion.matches) { el.textContent = fmt.format(to); activeCounts.delete(el); return; }
      const k = Math.min(1, (t - t0) / dur), e = 1 - Math.pow(1 - k, 4);
      el.textContent = fmt.format(Math.round(to * e));
      if (k < 1) activeCounts.set(el, requestAnimationFrame(tick));
      else activeCounts.delete(el);
    };
    activeCounts.set(el, requestAnimationFrame(tick));
  };
  motion.addEventListener('change', () => {
    if (!motion.matches) return;
    activeCounts.forEach((id, el) => { cancelAnimationFrame(id); el.textContent = fmt.format(+el.dataset.count); });
    activeCounts.clear();
  });
  if ('IntersectionObserver' in window) {
    const counts = document.querySelectorAll('[data-count]');
    counts.forEach(el => {
      const label = document.createElement('span'); label.className = 'sr-only'; label.textContent = el.textContent;
      el.before(label); el.setAttribute('aria-hidden', 'true');
    });
    const io = new IntersectionObserver(es => es.forEach(e => {
      e.target.classList.toggle('is-visible', e.isIntersecting);
      if (!e.isIntersecting || e.target.classList.contains('in')) return;
      e.target.classList.add('in');
      if (e.target.matches('[data-count]') && !motion.matches) count(e.target);
    }), { threshold: .15 });
    document.querySelectorAll('.reveal, .hero-art, .map-art, .stat, [data-count]').forEach(el => io.observe(el));
    // Only opt into hiding reveals once the observer is ready.
    root.classList.add('js');
  }
})();
