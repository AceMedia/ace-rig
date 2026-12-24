// Inking pass for the isometric drawings.
// Each box is three faces (left, right, top). This adds what a pen would: a heavy outer contour, directional
// hatching on the face in shadow, stipple gathering towards the ground on the lit side, and a little machinery
// drawn in the face's own perspective. Everything is deterministic, and each box costs three extra paths.
window.arcInk = function arcInk(svg, roleOf, float) {
  const NS = 'http://www.w3.org/2000/svg';
  const points = d => (d.match(/-?[\d.]+ -?[\d.]+/g) || []).map(s => s.split(' ').map(Number));
  const f = n => n.toFixed(1);
  const seg = (a, b) => `M${f(a[0])} ${f(a[1])}L${f(b[0])} ${f(b[1])}`;
  // A point inside a face, in the face's own coordinates: u along the base, v up the side.
  const at = (q, u, v) => { const a = [q[0][0] + (q[1][0] - q[0][0]) * u, q[0][1] + (q[1][1] - q[0][1]) * u], b = [q[3][0] + (q[2][0] - q[3][0]) * u, q[3][1] + (q[2][1] - q[3][1]) * u]; return [a[0] + (b[0] - a[0]) * v, a[1] + (b[1] - a[1]) * v]; };
  const len = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);
  const rect = (q, u0, v0, u1, v1) => { const a = at(q, u0, v0), b = at(q, u1, v0), c = at(q, u1, v1), d = at(q, u0, v1); return `M${f(a[0])} ${f(a[1])}L${f(b[0])} ${f(b[1])}L${f(c[0])} ${f(c[1])}L${f(d[0])} ${f(d[1])}Z`; };
  // Diagonal hatching across a face, denser where `weight` is higher.
  const hatch = (q, gap) => { const w = len(q[0], q[1]), h = len(q[0], q[3]), n = Math.max(2, Math.round((w + h) / gap)); let d = '';
    for (let i = 1; i < n; i++) { const t = i / n * (w + h), a = t <= h ? at(q, 0, t / h) : at(q, (t - h) / w, 1), b = t <= w ? at(q, t / w, 0) : at(q, 1, (t - w) / h); d += seg(a, b); } return d; };
  // Stipple that thickens towards the bottom of a face, from a fixed seed so it never shimmers.
  const stipple = (q, seed) => { const w = len(q[0], q[1]), h = len(q[0], q[3]), n = Math.round(w * h / 46); let d = '', s = seed;
    const rnd = () => { s = (s * 16807) % 2147483647; return s / 2147483647; };
    for (let i = 0; i < n; i++) { const u = .06 + rnd() * .88, v = Math.pow(rnd(), 2.2) * .8 + .04, p = at(q, u, v); d += `M${f(p[0])} ${f(p[1])}h.01`; } return d; };
  const hull = pts => { const p = pts.slice().sort((a, b) => a[0] - b[0] || a[1] - b[1]), cr = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]), lo = [], up = [];
    for (const q of p) { while (lo.length > 1 && cr(lo[lo.length - 2], lo[lo.length - 1], q) <= 0) lo.pop(); lo.push(q); }
    for (const q of p.reverse()) { while (up.length > 1 && cr(up[up.length - 2], up[up.length - 1], q) <= 0) up.pop(); up.push(q); }
    return lo.slice(0, -1).concat(up.slice(0, -1)); };
  // Small pieces of machinery per kind of object, all drawn through `at` so they sit in perspective.
  const detail = {
    redis: (L, R) => { let d = ''; for (let i = 0; i < 6; i++) d += rect(L, .08 + i * .15, .28, .18 + i * .15, .72); return d + seg(at(R, .1, .5), at(R, .9, .5)); },
    web: (L, R) => { let d = ''; for (let i = 0; i < 4; i++) d += seg(at(L, .14, .66 + i * .07), at(L, .5, .66 + i * .07)); return d + rect(L, .62, .1, .86, .46) + seg(at(L, .14, .2), at(L, .5, .2)); },
    wp: (L, R, T) => { let d = rect(L, .08, .08, .92, .44) + seg(at(L, .08, .26), at(L, .92, .26)); for (let i = 0; i < 7; i++) d += seg(at(L, .12 + i * .06, .62), at(L, .12 + i * .06, .86));
      d += rect(L, .64, .58, .88, .9) + rect(T, .2, .2, .8, .8) + seg(at(T, .5, .2), at(T, .5, .8)); return d; },
    gate: (L, R, T, flip) => { let d = ''; const big = len(L[0], L[1]) > len(R[0], R[1]) ? L : R; for (let r = 1; r < 6; r++) { d += seg(at(big, .06, r / 6), at(big, .94, r / 6)); for (let c = 1; c < 5; c++) d += seg(at(big, (c + (r % 2) * .5) / 5.5, (r - 1) / 6), at(big, (c + (r % 2) * .5) / 5.5, r / 6)); } // (The cobweb is added separately below so it can be spun after everything else.)
      return d; },
    edge: (L, R, T) => rect(T, .14, .14, .86, .86) + rect(T, .3, .3, .7, .7) + seg(at(T, .5, .14), at(T, .5, .3)) + seg(at(T, .5, .7), at(T, .5, .86)),
    db: (L, R) => { let d = ''; for (let i = 1; i < 4; i++) d += seg(at(L, 0, i / 4), at(L, 1, i / 4)) + seg(at(R, 0, i / 4), at(R, 1, i / 4)); return d; },
  };
  // A cobweb for the top corner of a wall: comic-book style, heavy spokes, threads that sag between them, a few broken ends.
  const cobweb = (big, flip) => { const cu = flip ? 1 : 0, sx = flip ? -1 : 1, spokes = [0, .25, .5, .75, 1].map(q => [Math.cos(q * Math.PI / 2), Math.sin(q * Math.PI / 2)]);
    const wp = (r, s) => at(big, cu + sx * r * s[0] * .7, 1 - r * s[1] * .56); let d = '';
    spokes.forEach((s, n) => { d += seg(wp(0, s), wp(n % 2 ? .82 : 1, s)); });
    [.3, .52, .74, .94].forEach((r, ring) => { for (let n = 0; n < 4; n++) { if (ring === 3 && n === 1) continue; const a = wp(r, spokes[n]), b = wp(r, spokes[n + 1]), m = wp(r * .84, [(spokes[n][0] + spokes[n + 1][0]) / 2, (spokes[n][1] + spokes[n + 1][1]) / 2]); d += seg(a, m) + seg(m, b); } });
    const tip = wp(.6, spokes[2]), drop = [tip[0], tip[1] + 14]; return d + seg(tip, drop) + `M${f(drop[0] - 2)} ${f(drop[1])}h4v4h-4z`; };
  const add = (parent, after, d, cls, extra = {}) => { if (!d) return after; const p = document.createElementNS(NS, 'path'); p.setAttribute('d', d); p.setAttribute('class', cls); p.setAttribute('pathLength', '1'); for (const k in extra) p.setAttribute(k, extra[k]); after.after(p); return p; };

  let seed = 7;
  const parents = new Set([...svg.querySelectorAll('path[fill="var(--surface)"]')].map(p => p.parentNode));
  parents.forEach(parent => {
    const faces = [...parent.children].filter(p => p.matches && p.matches('path[fill="var(--surface)"]')), role = roleOf ? roleOf(parent) : '';
    const slabs = [];
    for (let i = 0; i + 2 < faces.length; i += 3) {
      const [l, r, t] = [faces[i], faces[i + 1], faces[i + 2]], L = points(l.getAttribute('d')), R = points(r.getAttribute('d')), T = points(t.getAttribute('d'));
      if (L.length < 4 || R.length < 4 || T.length < 4) continue;
      const asleep = l.hasAttribute('stroke-dasharray'), tall = len(L[0], L[3]), thin = tall < 9, last = i + 3 >= faces.length;
      let tail = t;
      if (!thin) {
        // The right face is away from the light: hatch it. The lowest slab of a stack goes fully dark.
        // In the map the lowest slab of the stack goes fully dark; in the hero every slab is hatched alike.
        if (role === 'redis' && i === 0 && !asleep && !float) { r.setAttribute('fill', 'currentColor'); r.setAttribute('class', (r.getAttribute('class') || '') + ' shade'); }
        else tail = add(parent, tail, hatch(R, asleep ? 9 : 5.5), 'hatch');
        tail = add(parent, tail, stipple(L, seed += 13), 'stipple');
        if (detail[role] && (last || role === 'redis' || role === 'db')) tail = add(parent, tail, detail[role](L, R, T, !float), 'detail');
        if (role === 'gate') tail = add(parent, tail, cobweb(len(L[0], L[1]) > len(R[0], R[1]) ? L : R, !float), 'web');
      }
      const edge = add(parent, tail, 'M' + hull([...L, ...R, ...T]).map(p => `${f(p[0])} ${f(p[1])}`).join('L') + 'Z', 'contour' + (asleep ? ' asleep' : ''), { pathLength: '1' });
      // Everything belonging to this box goes into its own group, so stacked slabs can drift separately.
      if (float) { const g = document.createElementNS(NS, 'g'); g.setAttribute('class', 'slab'); g.style.setProperty('--i', slabs.length); l.before(g);
        let el = l; while (el) { const next = el.nextSibling; g.appendChild(el); if (el === edge) break; el = next; } slabs.push(g); }
    }
    // Loose accent lines (the lit slot, the marked top) ride with the top slab.
    if (float && slabs.length) [...parent.children].forEach(el => { if (el.tagName === 'path') slabs[slabs.length - 1].appendChild(el); });
  });
};
