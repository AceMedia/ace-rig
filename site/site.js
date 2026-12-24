// arc.acemedia.ninja: hero line drawing, static dither fills and scroll reveals.
(() => {
  const root = document.documentElement;
  const motion = matchMedia('(prefers-reduced-motion: reduce)');

  // The line drawing is HTML so it remains available without JavaScript.
  const art = document.querySelector('.hero-art');
  // Ink the hero drawing before the dither reads its lines, so hatching and contours glow with the rest.
  if (art && window.arcInk) { const svg = art.querySelector('svg'), roles = ['pages', 'gate', 'redis', 'wp'], groups = svg ? [...svg.querySelectorAll('.scene > g')] : [];
    try { if (svg) window.arcInk(svg, g => roles[groups.indexOf(g)] || '', true); } catch (e) { console.warn('inking skipped', e); } }
  // The request route runs along the floor, so it must vanish where an object stands in front of it,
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
    addEventListener('arc-theme', () => requestAnimationFrame(() => fills.forEach(paint)));
  }

  // Section addresses: /features/ and friends open the home page at that section, with no hashes in the history.
  const SECTIONS = { 'how-it-works': 'how', 'where-it-sits': 'map', differences: 'different', features: 'features', 'at-scale': 'scale', requirements: 'requirements', questions: 'faq', download: 'get' };
  const slugOf = path => path.replace(/^\/|\/$/g, '');
  const skip = document.querySelector('a.skip');
  const syncSkip = () => { if (skip) skip.href = location.pathname + location.search + '#main'; };
  const visit = (slug, push, smooth) => {
    const el = slug ? document.getElementById(SECTIONS[slug]) : null;
    if (slug && !el) return false;
    const behavior = smooth && !motion.matches ? 'smooth' : 'instant';
    if (push && (slugOf(location.pathname) !== slug || location.hash || location.search)) {
      history.pushState({ slug }, '', '/' + (slug ? slug + '/' : ''));
    }
    syncSkip();
    if (el) el.scrollIntoView({ behavior });
    else scrollTo({ top: 0, behavior });
    return true;
  };
  document.addEventListener('click', e => {
    const a = e.target.closest('a[href]');
    if (!a || e.defaultPrevented || a.target || a.hasAttribute('download') || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || e.button) return;
    const u = new URL(a.href);
    if (u.origin !== location.origin || u.hash || u.search) return;
    const slug = slugOf(u.pathname);
    if ((slug === '' || SECTIONS[slug]) && visit(slug, true, true)) e.preventDefault();
  });
  const restore = () => {
    syncSkip();
    if (!location.hash) visit(slugOf(location.pathname), false, false);
  };
  addEventListener('popstate', restore);
  syncSkip();
  if (SECTIONS[slugOf(location.pathname)] && !location.hash) requestAnimationFrame(restore);

  // The nav marks whichever section is in view.
  if ('IntersectionObserver' in window) {
    const links = new Map(); document.querySelectorAll('.nav nav a').forEach(l => { const id = SECTIONS[slugOf(new URL(l.href, location.href).pathname)]; if (id) links.set(id, l); });
    const spy = new IntersectionObserver(es => es.forEach(e => { const l = links.get(e.target.id); if (l) l.classList.toggle('here', e.isIntersecting); }), { rootMargin: '-45% 0px -50% 0px' });
    links.forEach((l, id) => { const el = document.getElementById(id); if (el) spy.observe(el); });
  }

  // Rails: each orange pixel travels exactly as far as its line.
  document.querySelectorAll('.track').forEach(t => {
    const rail = t.querySelector('.rail'); if (!rail) return; const reach = +getComputedStyle(t).getPropertyValue('--reach') || 2;
    const set = () => { rail.style.setProperty('--travel', (rail.clientWidth * reach / 4) + 'px'); rail.style.setProperty('--trip', (reach * 1.4) + 's'); };
    set(); if ('ResizeObserver' in window) new ResizeObserver(set).observe(rail);
  });


  // Four small pixel diagrams. Same grid and frame rate, different loops; they pause off screen.
  const vz = [...document.querySelectorAll('canvas.vz')];
  if (vz.length) {
    const rgbOf = c => { c = c.trim(); if (c[0] === '#') { const n = parseInt(c.slice(1), 16); return [n >> 16, n >> 8 & 255, n & 255]; } return (c.match(/[\d.]+/g) || [255, 255, 255]).slice(0, 3).map(Number); };
    const clamp = v => Math.max(0, Math.min(1, v));
    const draw = {
      // Three visitor groups, each with its own stored copy: denser means more shared hits. A slow wave passes through.
      roles({ w, h, t, dith, ink, acc }) {
        const g = Math.max(2, Math.round(w * .03)), pw = (w - 2 * g) / 3;
        [.16, .42, .72].forEach((l, n) => { const x0 = Math.round(n * (pw + g)), x1 = Math.round(x0 + pw);
          for (let j = 0; j < h; j++) for (let i = x0; i < x1; i++)
            dith(i, j, l + .1 * Math.sin(t * 1.1 - n * 1.3 + (i - x0) * .09 + j * .05) + .05 * Math.sin(t * .47 + j * .3 + n), n === 2 ? acc : ink); });
      },
      // A page ages from solid to sparse while its replacement builds on the right, then the new copy sweeps across.
      stale({ w, h, t, put, dith, ink, acc }) {
        // A row of page copies as blocks: the fresh one solid, older ones thinner, and the rebuilt copy arriving block by block.
        const n = 7, gap = Math.max(2, Math.round(w * .014)), bw = Math.floor((w - gap * (n - 1)) / n), ph = (t % 8) / 8;
        const age = clamp(ph / .2), build = clamp((ph - .25) / .3), sweep = clamp((ph - .58) / .26), settle = clamp((ph - .86) / .14);
        for (let b = 0; b < n; b++) { const x0 = b * (bw + gap), last = b === n - 1, taken = sweep > 0 && (n - 1 - b) <= Math.floor(sweep * n);
          for (let j = 0; j < h; j++) for (let i = 0; i < bw; i++) {
            if (taken) { if (bayer(x0 + i, j) < settle) put(x0 + i, j, ink); else put(x0 + i, j, acc); }
            else if (last) { if (j >= h * (1 - build)) put(x0 + i, j, acc); else dith(x0 + i, j, .1, acc); }
            else dith(x0 + i, j, 1.02 - age * (b / (n - 2)) * .86, ink); } }
      },
      // Redis dissolves; the request looks up, finds nothing, and carries straight on to WordPress.
      aside({ w, h, t, put, dith, ink, acc }) {
        const ph = (t % 6) / 6, sq = Math.max(5, Math.round(h * .24)), y = Math.round(h * .62), xa = Math.round(w * .18), xb = Math.round(w * .82), xm = Math.round(w * .5);
        const rs = Math.round(sq * 1.25), ry = Math.round(h * .04), top = y + Math.ceil(sq / 2) + 2;
        for (let j = top; j < h; j++) for (let i = 0; i < w; i++) dith(i, j, .22 * (j - top) / (h - top) * (1 + .5 * Math.sin(i * .07 + t * .6)), ink);
        const health = ph < .2 ? 1 : ph < .4 ? 1 - (ph - .2) / .2 * .86 : ph < .9 ? .14 : .14 + (ph - .9) / .1 * .86;
        for (let j = 0; j < rs; j++) for (let i = 0; i < rs; i++) dith(xm - (rs >> 1) + i, ry + j, health * .98 + (health < .5 ? .06 * Math.sin(t * 9 + i * 2 + j) : 0), ink);
        for (let j = ry + rs + 1; j < y - 1; j += 2) put(xm, j, ink, 150);
        const go = clamp((ph - .08) / .7), px = Math.round(xa + (xb - xa) * go), near = 1 - clamp(Math.abs(px - xm) / (w * .06));
        for (let i = xa; i <= px; i++) put(i, y, acc);
        for (const cx of [xa, xb]) for (let j = 0; j < sq; j++) for (let i = 0; i < sq; i++) put(cx - (sq >> 1) + i, y - (sq >> 1) + j, ink);
        if (go < 1) { const py = y - Math.round(near * (y - ry - rs - 3) * .6); for (let j = -1; j <= 1; j++) for (let i = -1; i <= 1; i++) put(px + i, py + j, acc); }
        else for (let j = 0; j < sq; j++) for (let i = 0; i < sq; i++) if ((i + j + Math.floor(t * 6)) % 2) put(xb - (sq >> 1) + i, y - (sq >> 1) + j, acc);
      },
      // Keys scattered over cluster slots, read one after another, then the next request.
      slots({ w, h, t, put, dith, ink, acc }) {
        const cs = 8, cols = Math.floor((w + 1) / cs), rows = Math.floor((h + 1) / cs), ox = (w - cols * cs + 1) >> 1, oy = (h - rows * cs + 1) >> 1;
        const cyc = Math.floor(t / 5), ph = (t % 5) / 5, rnd = n => { const v = Math.sin(n * 127.1 + cyc * 311.7) * 43758.5453; return v - Math.floor(v); };
        const keys = Array.from({ length: 7 }, (_, k) => Math.floor(rnd(k + 1) * cols * rows)), lit = Math.floor(clamp(ph / .7) * 7), fade = clamp((ph - .85) / .15);
        for (let r = 0; r < rows; r++) for (let c = 0; c < cols; c++) { const k = keys.indexOf(r * cols + c), x0 = ox + c * cs, y0 = oy + r * cs;
          for (let dy = 0; dy < cs - 1; dy++) for (let dx = 0; dx < cs - 1; dx++) {
            if (k >= 0 && k < lit) { if (bayer(x0 + dx, y0 + dy) >= fade) put(x0 + dx, y0 + dy, acc); }
            else if (k === lit && ph < .7 && Math.floor(t * 8) % 2) put(x0 + dx, y0 + dy, ink);
            else dith(x0 + dx, y0 + dy, .2 + .13 * Math.sin(t * .9 + c * .35 - r * .6), ink); } }
      },
      // The three ways a page comes back. Stations: visitor, drop-in, Redis, WordPress. The bar along the top is elapsed time to scale.
      hit: o => lane(o, 'hit'), stale: o => lane(o, 'stale'), miss: o => lane(o, 'miss'),
    };
    const lane = ({ w, h, t, put, dith, ink, acc }, kind) => {
      // Four stations as blocks. What they hold shows as density: Redis is dense when it has the page, WordPress is nearly empty until it has to build.
      const bw = Math.round(w * .17), bh = Math.round(h * .58), y1 = Math.round(h * .3), X = [0, 1, 2, 3].map(n => Math.round(w * (.125 + n * .25))), mid = y1 + (bh >> 1);
      const T = kind === 'hit' ? 4.6 : 7.6, ph = (t % T) / T, span = (a, b) => clamp((ph - a) / (b - a)), lerp = (a, b, k) => Math.round(a + (b - a) * k);
      const block = (xc, lvl, col, from = 0) => { const x0 = xc - (bw >> 1); for (let j = Math.round(bh * from); j < bh; j++) for (let i = 0; i < bw; i++) dith(x0 + i, y1 + j, lvl, col); };
      const chip = (x, y, s, col, lvl = 2) => { for (let j = 0; j < s; j++) for (let i = 0; i < s; i++) dith(x - (s >> 1) + i, y - (s >> 1) + j, lvl, col); };
      let reqX = -1, pageX = -1, pageLvl = 2, redis = .5, hot = 0, wp = 0, awake = false, behind = -1, elapsed = 0, limit = 1;
      if (kind === 'hit') { const out = span(.05, .3), back = span(.42, .72); if (out < 1) reqX = lerp(X[0], X[2], out); else if (back < 1) pageX = lerp(X[2], X[0], back);
        hot = span(.3, .36) * (1 - span(.36, .5)); elapsed = clamp(ph / .72); limit = .012; }
      if (kind === 'stale') { const out = span(.04, .2), back = span(.28, .46), go = span(.36, .52), build = span(.52, .78), store = span(.78, .9);
        if (out < 1) reqX = lerp(X[0], X[2], out); else if (back < 1) { pageX = lerp(X[2], X[0], back); pageLvl = .5; }
        if (go > 0 && go < 1) behind = lerp(X[2], X[3], go); awake = go >= 1 && store < 1; wp = build; if (store > 0 && store < 1) behind = lerp(X[3], X[2], store);
        redis = .34; hot = Math.max(span(.2, .26) * (1 - span(.26, .36)), span(.9, .94) * (1 - span(.94, 1))); elapsed = clamp(ph / .46); limit = .012; }
      if (kind === 'miss') { const out = span(.04, .3), build = span(.3, .62), store = span(.62, .76), back = span(.78, .96);
        if (out < 1) reqX = lerp(X[0], X[3], out); else if (store < 1 && build >= 1) pageX = lerp(X[3], X[2], store); else if (back > 0 && back < 1) pageX = lerp(X[2], X[0], back);
        awake = out >= 1 && store < 1; wp = build; redis = store >= 1 ? .5 : .07; hot = span(.76, .8) * (1 - span(.8, .9)); elapsed = clamp(ph / .96); limit = 1; }
      // Elapsed time to scale across the top: a hit is a sliver of what a miss fills.
      const full = w - 2, lenT = Math.max(2, Math.round(full * limit * elapsed)), th = Math.max(3, Math.round(h * .09));
      for (let j = 0; j < th; j++) for (let i = 0; i < full; i++) dith(1 + i, 2 + j, i < lenT ? 2 : .1, i < lenT ? acc : ink);
      block(X[0], .92, ink);                                                    // visitor
      block(X[1], .2, ink); block(X[1], reqX >= 0 && Math.abs(reqX - X[1]) < bw ? .95 : .5, acc, .3);   // drop-in, lit as the request passes
      block(X[2], hot > 0 ? .4 + hot : redis, hot > 0 ? acc : ink);             // Redis
      block(X[3], awake ? .16 : .07, ink); if (wp > 0 && awake) block(X[3], .82, ink, 1 - wp);            // WordPress, filling as it builds
      for (let s = 1; s < 3; s++) for (let i = 0; i < bw; i++) put(X[2] - (bw >> 1) + i, y1 + Math.round(bh * s / 3), ink, 0);   // slab gaps in Redis
      if (behind >= 0) chip(behind, y1 + bh + 4, 3, ink);
      if (reqX >= 0) chip(reqX, mid, 5, acc);
      if (pageX >= 0) chip(pageX, mid, 7, ink, pageLvl);
    };
    const render = (c, t) => {
      const w = Math.max(8, Math.round(c.clientWidth / 3)), h = Math.max(8, Math.round(c.clientHeight / 3));
      if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
      const x = c.getContext('2d'), img = x.createImageData(w, h), d = img.data;
      const put = (i, j, col, a = 255) => { if (i < 0 || j < 0 || i >= w || j >= h) return; const k = (j * w + i) * 4; d[k] = col[0]; d[k + 1] = col[1]; d[k + 2] = col[2]; d[k + 3] = a; };
      const ink = rgbOf(getComputedStyle(c).color), acc = rgbOf(getComputedStyle(document.documentElement).getPropertyValue('--accent') || '#f39510');
      draw[c.dataset.viz]({ w, h, t, put, ink, acc, dith: (i, j, l, col) => { if (bayer(i, j) < l) put(i, j, col); } });
      x.putImageData(img, 0, 0);
    };
    const quiet = matchMedia('(prefers-reduced-motion: reduce)').matches, seen = new Set(); let last = 0;
    vz.forEach((c, n) => { c._off = n * 1.7; render(c, 3.2 + c._off); });
    if (!quiet && 'IntersectionObserver' in window) {
      const vo = new IntersectionObserver(es => es.forEach(e => e.isIntersecting ? seen.add(e.target) : seen.delete(e.target)));
      vz.forEach(c => vo.observe(c));
      const loop = now => { requestAnimationFrame(loop); if (now - last < 83 || !seen.size) return; last = now; seen.forEach(c => render(c, now / 1000 + c._off)); };
      requestAnimationFrame(loop);
    } else addEventListener('resize', () => vz.forEach(c => render(c, 3.2 + c._off)));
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
    addEventListener('arc-theme', () => requestAnimationFrame(redraw));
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
      x.fillStyle = getComputedStyle(document.documentElement).getPropertyValue('--accent') || '#f39510';
      for (const s of sparks) { s.v -= s.s * dt * 2.2; s.u += Math.sin(t * .9 + s.w) * .0012;
        if (s.v < .05) { s.v = 1; s.u = (s.u + .37) % 1; }
        if (bayer(Math.floor(s.u * w), Math.floor(s.v * h)) < s.v * 1.1) x.fillRect(Math.floor(s.u * w), Math.floor(s.v * h), 1, 1); }
    };
    new IntersectionObserver(([e]) => { on = e.isIntersecting; cancelAnimationFrame(raf); if (on) raf = requestAnimationFrame(frame); }).observe(band);
  }

  // Cluster slots: a strip of squares with a handful of keys lit, in the order they are read.
  document.querySelectorAll('.slots').forEach(g => { const keys = [5, 19, 44, 58, 77, 90]; g.innerHTML = Array.from({ length: 96 }, (_, n) => { const k = keys.indexOf(n); return `<i${k < 0 ? '' : ` class="key" style="--n:${k}"`}></i>`; }).join(''); });

  // Pixel labels inside drawings: size each so it lands on exactly 8 screen pixels, whatever the drawing's scale.
  const fitLabels = () => document.querySelectorAll('.hero-art text, .map-art text').forEach(t => { const m = t.getScreenCTM(); if (m && m.a) t.setAttribute('font-size', (8 / m.a).toFixed(2)); });
  addEventListener('resize', fitLabels); document.fonts && document.fonts.ready.then(fitLabels); setTimeout(fitLabels, 0);

  // Busiest day: one bar per hour, scaled to the peak.
  document.querySelectorAll('.day').forEach(d => {
    const v = d.dataset.hours.split(',').map(Number), ms = (d.dataset.ms || '').split(',').map(Number), max = Math.max(...v), nf = new Intl.NumberFormat('en-GB');
    const read = d.parentNode.querySelector('.day-read'), strip = d.parentNode.querySelector('.day-ms'), idle = read ? read.textContent : '';
    // Density follows the hour's share of the peak, on a square-root scale so the quiet hours still show texture.
    d.innerHTML = v.map((x, n) => { const q = Math.sqrt(x / max), cls = x === max ? 'peak' : 'd' + Math.min(5, 1 + Math.floor(q * 5));
      return `<i class="${cls}" tabindex="0" data-n="${n}" style="--h:${(x / max * 100).toFixed(1)}%;--n:${n}"></i>`; }).join('');
    // Bars are stacks of whole 16px dither blocks: heights snap to the block, and they grow a block at a time.
    const snap = () => { const H = d.clientHeight; [...d.children].forEach((b, n) => { b.style.height = Math.max(8, Math.round(v[n] / max * H / 16) * 16) + 'px'; }); };
    snap(); addEventListener('resize', snap);
    if (strip) strip.innerHTML = ms.map(m => `<i style="--b:${(m / 2 * 100).toFixed(1)}%"></i>`).join('');
    const show = n => { if (!read) return; const hh = String(n).padStart(2, '0'), next = String((n + 1) % 24).padStart(2, '0');
      read.textContent = `${hh}:00 to ${next}:00   ${nf.format(v[n])} requests   median ${ms[n] ? ms[n].toFixed(2) : '?'} ms`;
      if (strip) [...strip.children].forEach((e, k) => e.classList.toggle('on', k === n)); };
    const clear = () => { if (read) read.textContent = idle; if (strip) [...strip.children].forEach(e => e.classList.remove('on')); };
    d.addEventListener('pointerover', e => { const b = e.target.closest('i'); if (b) show(+b.dataset.n); });
    d.addEventListener('focusin', e => { const b = e.target.closest('i'); if (b) show(+b.dataset.n); });
    d.addEventListener('pointerleave', clear); d.addEventListener('focusout', clear);
  });

  // Pixel grid: light the first N of 100 squares.
  document.querySelectorAll('.pixels').forEach(g => { const on = +g.dataset.on; g.innerHTML = Array.from({ length: 100 }, (_, n) => `<i style="--n:${n}"${n < on ? ' class="on"' : ''}></i>`).join(''); });

  // Abstract infrastructure map, drawn with the same 2:1 pixel-isometric kit as the hero.
  const map = document.querySelector('.map-art');
  if (map) {
    const P = (x, y, z) => `${+(x - y).toFixed(1)} ${+((x + y) / 2 - z).toFixed(1)}`;
    const face = (pts, extra = '') => `<path class="ink" d="M${pts.join(' L')} Z" fill="var(--surface)" pathLength="1"${extra}/>`;
    const box = (w, d, h, z = 0, extra = '') => { const a = w / 2, b = d / 2, t = z + h;
      return face([P(-a, b, z), P(a, b, z), P(a, b, t), P(-a, b, t)], extra) + face([P(a, -b, z), P(a, b, z), P(a, b, t), P(a, -b, t)], extra) + face([P(-a, -b, t), P(a, -b, t), P(a, b, t), P(-a, b, t)], extra); };
    const at = (x, y, inner) => `<g transform="translate(${x} ${y})">${inner}</g>`;
    const label = (x, y, t) => `<text x="${x}" y="${y}" text-anchor="middle" fill="currentColor" opacity=".8">${t}</text>`;
    // Laid out on an isometric floor grid: x runs down-right, y down-left. Connectors follow the grid, so every run is visible.
    const U = 46, OX = 96, OY = -8, S = (x, y) => [OX + (x - y) * U, OY + (x + y) * U / 2];
    const pt = (x, y) => S(x, y).map(v => +v.toFixed(1)).join(' ');
    const line = pts => 'M' + pts.map(([x, y]) => pt(x, y)).join(' L');
    const node = (x, y, inner, role = '') => { const [sx, sy] = S(x, y); return [x + y, at(sx.toFixed(1), sy.toFixed(1), inner).replace('<g ', `<g data-role="${role}" `)]; };
    const dropin = `<path class="ink" d="M${P(24, -14, 10)} L${P(24, 14, 10)} L${P(24, 14, 38)} L${P(24, -14, 38)} Z" stroke="var(--accent)" pathLength="1"/>`;
    // The route zigzags across the floor so the drawing fills a wide band: in, up to the firewall, fanned over three servers, gathered into Redis.
    const lanes = [-3.5, -0.5, 2.5], lead = [[3, 3], [6.5, 3], [6.5, -0.5], [8, -0.5]];
    const routes = lanes.map(k => [...lead, [8, k], [9.5, k], [11.5, k], [11.5, -5], [13.6, -5]]);
    const rare = [[11.5, -0.5], [13.6, -0.5]];
    const floor = routes.map(r => `<path class="flow" d="${line(r)}"/>`).join('') + `<path class="flow rare" d="${line(rare)}"/>`;
    const joints = [[6.5, 3], [6.5, -0.5], [8, -0.5], [8, -3.5], [8, 2.5], [11.5, -3.5], [11.5, -0.5], [11.5, 2.5], [11.5, -5]].map(([x, y]) => { const [sx, sy] = S(x, y); return `<rect x="${sx - 2.5}" y="${sy - 2.5}" width="5" height="5" fill="currentColor" stroke="none" opacity=".55"/>`; }).join('');
    const nodes = [
      node(3, 3, at(-16, -6, box(18, 18, 18)) + at(16, -14, box(18, 18, 18)) + at(0, 10, box(18, 18, 18)), 'visitors'),
      node(5, 3, box(60, 60, 7) + box(60, 60, 7, 18), 'edge'),
      node(6.5, 0.9, box(76, 10, 78), 'gate'),
      ...lanes.map(k => node(9.5, k, box(46, 46, 46) + dropin, 'web')),
      node(13.6, -5, box(70, 70, 22) + box(70, 70, 22, 30) + box(70, 70, 22, 60) + `<path class="ink" d="M${P(-20, -20, 82)} L${P(20, -20, 82)} L${P(20, 20, 82)} L${P(-20, 20, 82)} Z" stroke="var(--accent)" pathLength="1"/>`, 'redis'),
      node(13.6, -0.5, box(56, 56, 52, 0, ' stroke-dasharray="5 4"').replaceAll('class="ink" ', ''), 'db'),
    ].sort((a, b) => a[0] - b[0]).map(n => n[1]).join('');
    const tag = (x, y, dx, dy, t, anchor = 'middle') => { const [sx, sy] = S(x, y); return `<text x="${sx + dx}" y="${sy + dy}" text-anchor="${anchor}" fill="currentColor">${t}</text>`; };
    map.innerHTML = `<svg viewBox="0 0 1100 430" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round" stroke-linecap="round">
      ${floor}${joints}${nodes}
      ${routes.map((r, i) => `<rect class="pkt" width="7" height="7" x="-3.5" y="-3.5" fill="var(--accent)" stroke="none" style="offset-path:path('${line(r)}');--t:${5 + i * .8}s;--d:${-i * 1.9}s"/><rect class="pkt" width="7" height="7" x="-3.5" y="-3.5" fill="var(--accent)" stroke="none" style="offset-path:path('${line(r)}');--t:${5 + i * .8}s;--d:${-i * 1.9 - 2.6}s"/>`).join('')}
      <rect class="pkt" width="7" height="7" x="-3.5" y="-3.5" fill="var(--blue-text)" stroke="none" style="offset-path:path('${line(rare)}');--t:3.4s;--d:-1s"/>
      ${tag(3, 3, 0, -44, 'Visitors')}${tag(5, 3, 0, 58, 'Edge')}${tag(6.5, 0.9, 0, -112, 'Firewall')}${tag(9.5, 2.5, 0, 52, 'Web servers')}${tag(13.6, -5, 0, 60, 'Redis')}${tag(13.6, -0.5, 0, 56, 'Database')}
    </svg>`;
  }

  if (map && window.arcInk) { try { window.arcInk(map.querySelector('svg'), g => g.dataset.role || (g.parentNode.dataset && g.parentNode.dataset.role) || ''); } catch (e) { console.warn('inking skipped', e); } }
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
