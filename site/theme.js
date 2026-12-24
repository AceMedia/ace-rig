// Light and dark switch.
// The icon is a handful of loose pixels: the sun's pixels walk into the shape of the moon and back.
// The page changes theme as a dither ripple spreading from the click (see ::view-transition-new in style.css).
// It is a real button, works from the keyboard, remembers the choice, and switches at once when motion is reduced.
(() => {
  const root = document.documentElement, btn = document.querySelector('.theme-toggle'); if (!btn) return;
  const current = () => root.dataset.theme || (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark');
  const calm = () => matchMedia('(prefers-reduced-motion: reduce)').matches;
  const label = () => { const next = current() === 'dark' ? 'light' : 'dark'; btn.setAttribute('aria-label', `Switch to the ${next} theme`); btn.title = `Switch to the ${next} theme`; };
  const apply = t => { root.dataset.theme = t; try { localStorage.setItem('arc-theme', t); } catch (e) {} label(); dispatchEvent(new Event('arc-theme')); };

  // ---- Icon
  const grid = rows => { const out = []; rows.forEach((r, y) => [...r].forEach((ch, x) => { if (ch === '#') out.push([x, y]); })); return out; };
  const SHAPES = {
    light: grid(['.....##.....', '.#...##...#.', '..#......#..', '....####....', '...######...', '##.######.##', '##.######.##', '...######...', '....####....', '..#......#..', '.#...##...#.', '.....##.....']),
    dark: grid(['....#####...', '..####......', '.####.......', '.###........', '####........', '####........', '####........', '.####.......', '.#####....#.', '..#########.', '...#######..', '.....###....']),
  };
  // Pair pixels by angle round the centre so the walk reads as one shape turning into the other.
  const byAngle = pts => [...pts].sort((a, b) => Math.atan2(a[1] - 5.5, a[0] - 5.5) - Math.atan2(b[1] - 5.5, b[0] - 5.5));
  const cv = btn.querySelector('canvas'), cx = cv && cv.getContext('2d');
  const drawIcon = pts => { if (!cx) return; cx.clearRect(0, 0, 12, 12); cx.fillStyle = getComputedStyle(btn).color; pts.forEach(([x, y]) => cx.fillRect(Math.round(x), Math.round(y), 1, 1)); };
  let shown = current();
  if (cx) { btn.classList.add('live'); drawIcon(SHAPES[shown]); addEventListener('arc-theme', () => requestAnimationFrame(() => { if (!morphing) drawIcon(SHAPES[shown]); })); }
  let morphing = false, run = 0;
  const morph = to => {
    const mine = ++run;
    if (!cx || calm()) { shown = to; drawIcon(SHAPES[to]); return; }
    const a = byAngle(SHAPES[shown]), b = byAngle(SHAPES[to]), n = Math.max(a.length, b.length), STEPS = 9; let step = 0; morphing = true; shown = to;
    const tick = () => {
      if (mine !== run) return;
      step++; const k = step / STEPS, pts = [];
      for (let i = 0; i < n; i++) { const p = a[Math.floor(i * a.length / n)], q = b[Math.floor(i * b.length / n)]; pts.push([p[0] + (q[0] - p[0]) * k, p[1] + (q[1] - p[1]) * k]); }
      drawIcon(pts);
      if (step < STEPS) setTimeout(tick, 40); else { morphing = false; drawIcon(SHAPES[to]); }
    };
    tick();
  };

  // ---- Fallback wipe for browsers without view transitions: an ordered-dither front spreading from the click.
  const b2 = (x, y) => { const v = x * .5 + y * y * .75; return v - Math.floor(v); };
  const bayer = (x, y) => (b2(Math.floor(x / 4), Math.floor(y / 4)) * .25 + b2(Math.floor(x / 2), Math.floor(y / 2))) * .25 + b2(x, y);
  const wipe = (next, px, py, done) => {
    const S = 8, w = Math.ceil(innerWidth / S), h = Math.ceil(innerHeight / S), c = document.createElement('canvas');
    c.width = w; c.height = h; c.className = 'theme-wipe'; c.setAttribute('aria-hidden', 'true'); document.body.append(c);
    const x = c.getContext('2d'), ox = px / S, oy = py / S, far = Math.hypot(Math.max(ox, w - ox), Math.max(oy, h - oy)), fill = next === 'light' ? [239, 241, 240] : [27, 29, 30];
    let t0 = 0, switched = false;
    const frame = now => {
      if (!t0) t0 = now; const k = Math.min(1, (now - t0) / 2200), img = x.createImageData(w, h), d = img.data;
      if (!switched && k >= .5) { apply(next); switched = true; }
      const edge = (k < .5 ? k / .5 : (k - .5) / .5) * 1.06;
      for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) {
        const v = Math.hypot(i - ox, j - oy) / far * .62 + bayer(i, j) * .38;
        if (k < .5 ? v < edge : v >= edge) { const q = (j * w + i) * 4; d[q] = fill[0]; d[q + 1] = fill[1]; d[q + 2] = fill[2]; d[q + 3] = 255; }
      }
      x.putImageData(img, 0, 0);
      if (k < 1) requestAnimationFrame(frame); else { c.remove(); done(); }
    };
    requestAnimationFrame(frame);
  };

  // Every click also throws a dithered ring in the colour of the theme it is heading for. Quick clicks stack rings,
  // so the page flickers between the two until the last one settles.
  const rings = []; let ringCv = null, ringOn = false;
  const ring = (px, py, to) => {
    if (!ringCv) { ringCv = document.createElement('canvas'); ringCv.className = 'theme-rings'; ringCv.setAttribute('aria-hidden', 'true'); document.body.append(ringCv); }
    rings.push({ x: px, y: py, t0: performance.now(), col: to === 'light' ? [239, 241, 240] : [27, 29, 30] }); if (rings.length > 8) rings.shift();
    if (ringOn) return; ringOn = true;
    const S = 6, draw = now => {
      const w = Math.ceil(innerWidth / S), h = Math.ceil(innerHeight / S); if (ringCv.width !== w || ringCv.height !== h) { ringCv.width = w; ringCv.height = h; }
      const x = ringCv.getContext('2d'), img = x.createImageData(w, h), d = img.data, far = Math.hypot(innerWidth, innerHeight) + 200;
      for (let n = rings.length - 1; n >= 0; n--) if ((now - rings[n].t0) * 1.5 > far) rings.splice(n, 1);
      for (const r of rings) { const rad = (now - r.t0) * 1.5 / S, band = 150 / S, ox = r.x / S, oy = r.y / S;
        const x0 = Math.max(0, Math.floor(ox - rad - band)), x1 = Math.min(w, Math.ceil(ox + rad + band)), y0 = Math.max(0, Math.floor(oy - rad - band)), y1 = Math.min(h, Math.ceil(oy + rad + band));
        for (let j = y0; j < y1; j++) for (let i = x0; i < x1; i++) { const off = Math.abs(Math.hypot(i - ox, j - oy) - rad); if (off < band && bayer(i, j) < (1 - off / band) * .9) { const q = (j * w + i) * 4; d[q] = r.col[0]; d[q + 1] = r.col[1]; d[q + 2] = r.col[2]; d[q + 3] = 255; } } }
      x.putImageData(img, 0, 0);
      if (rings.length) requestAnimationFrame(draw); else { ringOn = false; x.clearRect(0, 0, w, h); }
    };
    requestAnimationFrame(draw);
  };
  // Stackable ripples. `pending` counts sheets still travelling; the icon and label follow where the clicks are heading.
  let pending = 0, wiping = null;
  const other = t => t === 'dark' ? 'light' : 'dark', heading = () => pending % 2 ? other(current()) : current();
  const relabel = () => { const next = other(heading()); btn.setAttribute('aria-label', `Switch to the ${next} theme`); btn.title = `Switch to the ${next} theme`; };
  const sheets = CSS.supports('mix-blend-mode', 'difference');
  // Two ways to invert what is behind a sheet. A backdrop filter keeps hues (orange stays orange) but Firefox does not
  // draw one without hardware compositing, and gives no way to tell; a white sheet blended by difference draws
  // everywhere but turns orange blue while the ripple is passing. Firefox gets the second unless ?ripple=filter is set.
  const byFilter = (CSS.supports('backdrop-filter', 'invert(1)') || CSS.supports('-webkit-backdrop-filter', 'invert(1)')) && (!/Firefox\//.test(navigator.userAgent) || /[?&]ripple=filter/.test(location.search));
  // Each ripple is two things. A sheet that inverts what is behind it, clipped to a growing circle, changes the theme
  // where the ripple has passed. A shared canvas on top scatters inverting pixels either side of each circle's edge,
  // thinning with distance, so the boundary is a band of dither and not a hard line. (An earlier version masked the
  // sheet itself with dither, but Firefox does not draw a backdrop filter through a mask.)
  const active = []; let edge = null, edgeHue = null, edging = false;
  const drawEdges = () => {
    if (!active.length) { edging = false; if (edge) { edge.remove(); edge = null; } if (edgeHue) { edgeHue.remove(); edgeHue = null; } return; }
    const S = 6, w = Math.ceil(innerWidth / S), h = Math.ceil(innerHeight / S); if (edge.width !== w || edge.height !== h) { edge.width = w; edge.height = h; }
    const x = edge.getContext('2d'), img = x.createImageData(w, h), d = img.data, band = 132 / S;
    for (const a of active) { const ox = a.x / S, oy = a.y / S, r = a.r / S;
      const x0 = Math.max(0, Math.floor(ox - r - band)), x1 = Math.min(w, Math.ceil(ox + r + band)), y0 = Math.max(0, Math.floor(oy - r - band)), y1 = Math.min(h, Math.ceil(oy + r + band));
      for (let j = y0; j < y1; j++) for (let i = x0; i < x1; i++) { const off = Math.abs(Math.hypot(i - ox, j - oy) - r); if (off >= band) continue;
        if (bayer(i, j) < Math.pow(1 - off / band, 1.25) * .62) { const q = (j * w + i) * 4; d[q] = d[q + 1] = d[q + 2] = d[q + 3] = 255; } } }
    x.putImageData(img, 0, 0);
    // The same scattered pixels again in the accent colour, blended by hue, so the edge specks do not turn orange blue either.
    if (edgeHue) { if (edgeHue.width !== w || edgeHue.height !== h) { edgeHue.width = w; edgeHue.height = h; } for (let q = 0; q < d.length; q += 4) if (d[q + 3]) { d[q] = 243; d[q + 1] = 149; d[q + 2] = 16; } edgeHue.getContext('2d').putImageData(img, 0, 0); }
    requestAnimationFrame(drawEdges);
  };
  // ---- Ripples as one view transition (the preferred way). The browser holds a picture of the old theme and a live
  // rendering of the new one; a mask made of one circle per ripple, combined by exclusion, decides which of the two
  // shows at each point. So what a ripple has passed is the real other theme, colour for colour, and nothing has to
  // be swapped at the end. Quick clicks add circles to the same transition: where two overlap the old theme is back.
  const VT = !!document.startViewTransition && CSS.supports('clip-path', 'path(evenodd, "M0 0Z")') && !/[?&]ripple=sheet/.test(location.search);
  const SLOTS = 8, DUR = 1700, BG = { light: [239, 241, 240], dark: [27, 29, 30] };
  let vt = null, closing = null, speck = null;
  const vtHeading = () => ((vt.flipped ? 1 : 0) + vt.ripples.length) % 2 ? vt.to : vt.from;
  // The clip is one path: a circle per ripple, plus the whole screen once a ripple has finished, filled by the
  // even-odd rule so overlaps cancel. (A mask of gradients did the same in Chromium, but Firefox would not paint it.)
  const vtVars = v => { let d = v && v.flipped ? `M-9 -9H${innerWidth + 9}V${innerHeight + 9}H-9Z` : '';
    if (v) for (const r of v.ripples) if (r.r > .5) { const q = r.r.toFixed(1); d += `M${(r.x - r.r).toFixed(1)} ${r.y.toFixed(1)}a${q} ${q} 0 1 0 ${(2 * r.r).toFixed(1)} 0a${q} ${q} 0 1 0 ${(-2 * r.r).toFixed(1)} 0Z`; }
    root.style.setProperty('--tclip', `path(evenodd, "${d || 'M0 0Z'}")`); };
  // Dither along each ripple's edge, in the two real background colours: specks of the coming theme ahead of the
  // front, specks of the outgoing one just behind it, thinning with distance.
  const drawSpecks = v => { if (!speck) return; const S = 6, w = Math.ceil(innerWidth / S), h = Math.ceil(innerHeight / S); if (speck.width !== w || speck.height !== h) { speck.width = w; speck.height = h; }
    const x = speck.getContext('2d'); if (!v || !v.ripples.length) return x.clearRect(0, 0, w, h);
    const img = x.createImageData(w, h), d = img.data, band = 108 / S;
    for (const a of v.ripples) { const ox = a.x / S, oy = a.y / S, r = a.r / S, ahead = BG[a.to], behind = BG[other(a.to)];
      const x0 = Math.max(0, Math.floor(ox - r - band)), x1 = Math.min(w, Math.ceil(ox + r + band)), y0 = Math.max(0, Math.floor(oy - r - band)), y1 = Math.min(h, Math.ceil(oy + r + band));
      for (let j = y0; j < y1; j++) for (let i = x0; i < x1; i++) { const off = Math.hypot(i - ox, j - oy) - r, m = Math.abs(off); if (m >= band) continue;
        if (bayer(i, j) < Math.pow(1 - m / band, 1.25) * .62) { const q = (j * w + i) * 4, c = off > 0 ? ahead : behind; d[q] = c[0]; d[q + 1] = c[1]; d[q + 2] = c[2]; d[q + 3] = 255; } } }
    x.putImageData(img, 0, 0); };
  const vtClear = () => { root.classList.remove('theme-rippling'); vtVars(null); drawSpecks(null); relabelTo(current()); };
  const relabelTo = t => { const next = other(t); btn.setAttribute('aria-label', `Switch to the ${next} theme`); btn.title = `Switch to the ${next} theme`; };
  const vtEnd = v => { const final = v.flipped ? v.to : v.from; vt = null; vtVars(v); drawSpecks(null);
    const done = () => { closing = null; try { v.t.skipTransition(); } catch (e) {} vtClear(); };
    // Ending on the theme we started from: the mask is empty, so the old picture covers the screen while the live page
    // goes back underneath it. Give the canvases two frames to repaint, then lift the picture.
    if (final !== current()) { apply(final); closing = done; requestAnimationFrame(() => requestAnimationFrame(() => { if (closing === done) done(); })); } else done(); };
  const vtFrame = now => { const v = vt; if (!v) return;
    for (const r of [...v.ripples]) { if (r.t0 == null) r.t0 = now; const k = Math.min(1, (now - r.t0) / DUR), ez = k < .5 ? 2 * k * k : 1 - Math.pow(-2 * k + 2, 2) / 2; r.r = ez * r.far;
      if (k >= 1) { v.ripples.splice(v.ripples.indexOf(r), 1); v.flipped = !v.flipped; } }
    if (!v.ripples.length) return vtEnd(v);
    vtVars(v); drawSpecks(v); requestAnimationFrame(vtFrame); };
  const vtClick = (px, py) => {
    if (closing) closing();
    if (!speck) { speck = document.createElement('canvas'); speck.className = 'theme-rings'; speck.setAttribute('aria-hidden', 'true'); document.body.append(speck); }
    const next = other(vt ? vtHeading() : current()); morph(next); relabelTo(next);
    if (!vt) { const v = vt = { from: current(), to: next, flipped: false, ripples: [], t: null }; root.classList.add('theme-rippling'); vtVars(v);
      v.t = document.startViewTransition(() => { apply(next); return new Promise(res => { let once = false; const go = () => { if (!once) { once = true; res(); } }; requestAnimationFrame(() => requestAnimationFrame(go)); setTimeout(go, 120); }); });
      v.t.ready.then(() => { if (vt === v) requestAnimationFrame(vtFrame); }, () => {});
      // If the browser ends the transition itself (a second one started elsewhere, a resize), keep whatever is on screen.
      v.t.finished.then(() => { if (vt === v) { vt = null; vtClear(); } }, () => { if (vt === v) { vt = null; vtClear(); } }); }
    if (vt.ripples.length >= SLOTS) { vt.ripples.shift(); vt.flipped = !vt.flipped; }
    vt.ripples.push({ x: px, y: py, r: 0, t0: null, to: next, far: Math.ceil(Math.hypot(Math.max(px, innerWidth - px), Math.max(py, innerHeight - py)) + 120) });
  };
  // Scrolling or resizing would move the live page under a still picture of the old theme, so either settles the switch at once.
  const vtSettle = () => { if (!vt) return; const v = vt; v.flipped = vtHeading() === v.to; v.ripples.length = 0; vtEnd(v); };
  addEventListener('scroll', vtSettle, { passive: true }); addEventListener('resize', vtSettle);
  label();
  btn.addEventListener('click', e => {
    const r = btn.getBoundingClientRect();
    // Keyboard activation has no pointer position, so the ripple starts at the button.
    const px = e.clientX || r.left + r.width / 2, py = e.clientY || r.top + r.height / 2, next = other(heading());
    if (calm()) { morph(next); return apply(next); }
    if (VT) return vtClick(px, py);
    morph(next);
    if (sheets) {
      pending++; relabel();
      const s = document.createElement('div'); s.className = 'theme-flip' + (byFilter ? '' : ' diff'); s.setAttribute('aria-hidden', 'true');
      s.style.setProperty('--cx', px + 'px'); s.style.setProperty('--cy', py + 'px'); s.style.setProperty('--rr', '0px');
      const hue = byFilter ? null : s.cloneNode(false); if (hue) hue.className = 'theme-flip hue';
      const far = Math.ceil(Math.hypot(Math.max(px, innerWidth - px), Math.max(py, innerHeight - py)) + 150), t0 = performance.now(), DUR = 1700, me = { x: px, y: py, r: 0 };
      // The radius is driven from here, frame by frame, so it behaves the same in every browser.
      const grow = now => { const k = Math.min(1, (now - t0) / DUR), ez = k < .5 ? 2*k*k : 1 - Math.pow(-2*k + 2, 2) / 2;
        me.r = ez * far; s.style.setProperty('--rr', me.r.toFixed(1) + 'px'); if (hue) hue.style.setProperty('--rr', me.r.toFixed(1) + 'px');
        if (k < 1) return requestAnimationFrame(grow);
        // When this ripple has covered the screen, make it real: switch the theme and lift the sheet in the same frame.
        // The sheet shows an inversion of the old theme, which is close to the new one but not identical. So the swap to
        // the real theme is cross-faded where the browser can do that, and only for the last ripple standing: a fade
        // would freeze any ripples still travelling.
        const settle = () => { apply(other(current())); s.remove(); if (hue) hue.remove(); relabel(); };
        pending--; active.splice(active.indexOf(me), 1);
        if (!active.length && document.startViewTransition) { try { document.startViewTransition(settle); } catch (err) { settle(); } } else settle(); };
      // Sheets go under the shared edge canvas, newest on top of older sheets.
      if (!edge) { edge = document.createElement('canvas'); edge.className = 'theme-edge'; edge.setAttribute('aria-hidden', 'true'); document.body.append(edge);
        if (!byFilter) { edgeHue = document.createElement('canvas'); edgeHue.className = 'theme-edge hue'; edgeHue.setAttribute('aria-hidden', 'true'); edge.after(edgeHue); } }
      // Without a backdrop filter the inversion flips hues as well (orange to blue). A second sheet over the same circle,
      // blended by hue in the accent colour, pulls every hue inside back to orange and leaves greys alone.
      edge.before(s); if (hue) s.after(hue); active.push(me); requestAnimationFrame(grow);
      if (!edging) { edging = true; requestAnimationFrame(drawEdges); }
      return;
    }
    document.querySelectorAll('.theme-wipe').forEach(c => c.remove());
    if (wiping) { apply(next); wiping = null; return; }
    wiping = next; wipe(next, px, py, () => { wiping = null; });
  });
})();

// Key sounds. Buttons and the theme switch click going down and tick coming back up, like a crisp keyboard switch:
// a very short burst of bright noise for the snap, a brief high tone for the "tick", and only a trace of body under
// it. The sounds are made here, so nothing is downloaded, and the audio context is only created on the first press.
(() => {
  const AC = window.AudioContext || window.webkitAudioContext; if (!AC) return;
  const KEYS = '.btn, .theme-toggle, button, .beacon, .hop, a.suite-tile';
  let ac = null, noise = null;
  const ready = () => { if (!ac) { try { ac = new AC(); } catch (e) { return false; }
      const n = ac.sampleRate * .1 | 0; noise = ac.createBuffer(1, n, ac.sampleRate); const d = noise.getChannelData(0); for (let i = 0; i < n; i++) d[i] = Math.random() * 2 - 1; }
    if (ac.state === 'suspended') ac.resume(); return true; };
  const burst = (t, out, type, freq, q, len, level) => { const src = ac.createBufferSource(); src.buffer = noise; src.playbackRate.value = .9 + Math.random() * .25;
    const f = ac.createBiquadFilter(); f.type = type; f.frequency.value = freq * (.94 + Math.random() * .12); f.Q.value = q;
    const g = ac.createGain(); g.gain.setValueAtTime(level, t); g.gain.exponentialRampToValueAtTime(.0008, t + len); src.connect(f); f.connect(g); g.connect(out); src.start(t); src.stop(t + len + .01); };
  const tone = (t, out, from, to, len, level) => { const o = ac.createOscillator(), g = ac.createGain(); o.type = 'triangle'; o.frequency.setValueAtTime(from, t); o.frequency.exponentialRampToValueAtTime(to, t + len);
    g.gain.setValueAtTime(level, t); g.gain.exponentialRampToValueAtTime(.0008, t + len); o.connect(g); g.connect(out); o.start(t); o.stop(t + len + .01); };
  const play = down => { if (!ready()) return; const t = ac.currentTime, out = ac.createGain(); out.gain.value = down ? .3 : .2; out.connect(ac.destination);
    if (down) { burst(t, out, 'highpass', 3200, .7, .014, 1); tone(t, out, 2300, 1500, .018, .5); burst(t + .002, out, 'bandpass', 900, 1.4, .03, .28); }
    else { burst(t, out, 'highpass', 4600, .7, .009, .8); tone(t, out, 3100, 2400, .011, .32); } };
  let held = null;
  addEventListener('pointerdown', e => { if (e.button) return; const k = e.target.closest && e.target.closest(KEYS); if (!k || k.disabled) return; held = k; play(true); }, true);
  addEventListener('pointerup', () => { if (held) { held = null; play(false); } }, true);
  addEventListener('pointercancel', () => { held = null; }, true);
  // From the keyboard the key goes down and up as it does under a pointer.
  addEventListener('keydown', e => { if (e.repeat || (e.key !== 'Enter' && e.key !== ' ')) return; const k = e.target.closest && e.target.closest(KEYS); if (!k) return; k.classList.add('is-down'); play(true); }, true);
  addEventListener('keyup', e => { const k = e.target.closest && e.target.closest('.is-down'); if (k) { k.classList.remove('is-down'); play(false); } }, true);
})();
