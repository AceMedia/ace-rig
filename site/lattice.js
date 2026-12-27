// Interactive pixel-dither field behind the hero line artwork (carried over from the learn.courses cover lattice).
// Mount on the element that holds the drawing; returns a cleanup function. Works with any line artwork:
// it reads the strokes and paper fills of whatever SVG is inside, and follows the active theme and palette.
window.mountCoverLattice = function mountCoverLattice(art) {
  const svg = art && art.querySelector('svg');
  const main = document.body;
  const noop = () => {};
  if (!svg) return noop;
  const abort = new AbortController(); const signal = abort.signal;
  const observers = []; let dead = false, raf = 0;
  let lw = 0, lh = 0, builtAt = 0, builtX = .7, builtY = .5, builtAmt = 0;   // the line texture is rebuilt once the drawing settles somewhere new
  const mq = matchMedia('(prefers-reduced-motion: reduce)');
  const reduce = { get matches(){ return mq.matches || document.documentElement.dataset.motion === 'off'; } };

  // Canvas sits inside the cover art, under the line drawing, so the books' paper fills mask the dither.
  const canvas = document.createElement('canvas');
  canvas.className = 'cover-lattice';
  canvas.setAttribute('aria-hidden', 'true');
  art.prepend(canvas);
  const gl = canvas.getContext('webgl2', { alpha: true, antialias: false, premultipliedAlpha: true });
  if (!gl) { canvas.remove(); return noop; }
  canvas.addEventListener('webglcontextlost', e => { e.preventDefault(); console.warn('cover lattice: WebGL context lost'); }, { signal });
  canvas.addEventListener('webglcontextrestored', () => { cleanup(); mountCoverLattice(art); }, { signal });

  const MAX_R = 8, TRAIL = 32, LIFE = 1.6;
  const vs = `#version 300 es
  in vec2 p; out vec2 vUv; void main(){ vUv = p*.5+.5; gl_Position = vec4(p,0,1); }`;
  const fs = `#version 300 es
  precision highp float;
  in vec2 vUv; out vec4 o;
  uniform vec2 uRes; uniform float uTime, uCell, uIntro; uniform vec3 uPointer;
  uniform vec3 uRipples[${MAX_R}]; uniform vec3 uTrail[${TRAIL}]; uniform float uDrag;
  uniform vec3 uInk, uWarm; uniform vec4 uCopy; uniform float uDark; uniform vec3 uShade;
  uniform sampler2D uLines;   // r = stroke halo (blurred), g = sharp strokes
  uniform sampler2D uLinesB; uniform float uMix;   // a second picture of the lines, cross-faded in when the drawing settles somewhere new
  vec4 L(vec2 p){ return mix(texture(uLines, p), texture(uLinesB, p), uMix); }

  float h21(vec2 p){ return fract(sin(dot(p, vec2(127.1,311.7)))*43758.5453); }
  float b2(vec2 a){ a = floor(a); return fract(dot(a, vec2(.5, a.y*.75))); }
  float b4(vec2 a){ return b2(.5*a)*.25 + b2(a); }
  float bayer8(vec2 a){ return b4(.5*a)*.25 + b2(a); }
  float vnoise(vec2 p){ vec2 i = floor(p), f = fract(p); f = f*f*(3.-2.*f);
    return mix(mix(h21(i), h21(i+vec2(1,0)), f.x), mix(h21(i+vec2(0,1)), h21(i+vec2(1,1)), f.x), f.y); }
  float fbm(vec2 p){ float v = 0., a = .5; for (int i=0;i<4;i++){ v += a*vnoise(p); p = p*2.03+7.1; a *= .5; } return v; }

  float beam(vec2 uv, vec2 c, float ang, float th, float scale, float ph){
    vec2 a = vec2(uRes.x/uRes.y,1.);
    vec2 dir = vec2(cos(ang), sin(ang)); vec2 cp = (uv-c)*a;
    float proj = dot(cp,dir); float dl = length(cp-proj*dir);
    float core = th/(dl+th);
    return (core*core + exp(-dl*dl*30.)*.25)*smoothstep(scale, 0., abs(proj-ph));
  }

  // Slow lava-lamp blobs: metaballs on drifting Lissajous paths, warped by low noise.
  float lava(vec2 uv, float t){
    vec2 a = vec2(uRes.x/uRes.y,1.);
    vec2 w = uv*a + .08*vec2(fbm(uv*3.+t*.05), fbm(uv*3.-t*.04+3.));
    float s = 0.;
    for (int i=0;i<6;i++){
      float fi = float(i);
      vec2 c = vec2(.42 + .5*fract(fi*.37) + .16*sin(t*(.05+.013*fi)+fi*2.1),
                    .5 + .36*sin(t*(.037+.011*fi)+fi*1.3)) * a;
      float r = .07 + .035*sin(fi*1.7 + t*.09);
      vec2 d = w-c; s += r*r/dot(d,d);
    }
    return smoothstep(.55, 1.6, s);
  }

  void main(){
    vec2 a = vec2(uRes.x/uRes.y,1.);
    vec2 id = floor(gl_FragCoord.xy / uCell);
    vec2 uv = (id + .5) * uCell / uRes;
    float px = uCell / uRes.y;   // one pixel cell, in uv height units

    // Ripples: a crisp one-cell leading ring plus a thinner echo, pushing pixels as they pass.
    vec2 disp = vec2(0.); float ring = 0., wake = 0.;
    for (int i=0;i<${MAX_R};i++){
      vec3 r = uRipples[i]; float age = uTime - r.z;
      if (r.z < 0. || age > 2.4) continue;
      vec2 v = (uv - r.xy)*a; float d = length(v);
      float front = age*.8*(1.-.18*age);
      float fade = 1.-age/2.4;
      float lead = exp(-pow((d-front)/(px*3.4), 2.));
      float echo = exp(-pow((d-(front-.055))/(px*2.4), 2.)) * .55;
      float trail = smoothstep(front, front-.09, d)*step(d, front) ;
      ring = max(ring, max(lead, echo)*fade);
      wake = max(wake, trail*fade);
      disp += normalize(v+1e-5) * exp(-pow((d-front)*30., 2.)) * fade * .016;
    }
    vec2 suv = uv + disp/a;
    vec4 ln = L(vec2(suv.x, 1.-suv.y));

    float t = uTime;
    // Drag trail: a comet of pixel stardust that drifts upward and spreads as it ages, with a swirl at the head.
    float dust = 0., dustCore = 0.;
    for (int i=0;i<${TRAIL}-1;i++){
      vec3 p0 = uTrail[i], p1 = uTrail[i+1];
      if (p0.z < 0. || p1.z < 0.) continue;
      float age = t - p1.z; if (age > ${LIFE.toFixed(1)}) continue;
      float life = 1. - age/${LIFE.toFixed(1)};
      vec2 q = (uv - vec2(0., age*.035)) * a;           // embers rise
      vec2 A = p0.xy*a, B = p1.xy*a, ab = B-A;
      float h = clamp(dot(q-A, ab)/max(dot(ab,ab),1e-6), 0., 1.);
      float d = length(q - A - ab*h);
      float w = px*2.5 + age*.035;
      dust = max(dust, exp(-d*d/(w*w)) * life);
      dustCore = max(dustCore, step(d, px*1.2) * life * life);
    }
    {
      vec3 hd = uTrail[${TRAIL}-1];
      if (hd.z >= 0.) { vec2 v = (uv-hd.xy)*a; float e = exp(-dot(v,v)*160.)*uDrag;
        suv += vec2(-v.y, v.x)/a * e * .12; ln = L(vec2(suv.x, 1.-suv.y)); }
    }
    // Cast shadow: the books' silhouettes, offset away from a light that trails the cursor, breathing slowly outward.
    vec2 rest = vec2(.010, -.016);
    vec2 away = (suv - uShade.xy); away = away/max(length(away*a), .15) * .028;
    vec2 off = mix(rest, away, uShade.z);
    float breathe = .5 + .5*sin(t*.55);
    float grow = smoothstep(.5, 2.6, uIntro);
    vec2 suvS = suv - off*(.7 + .6*breathe)*grow;
    float silHere = ln.b/1.;
    float castW = L(vec2(suvS.x, 1.-suvS.y)).a;
    float castN = L(vec2(suv.x, 1.-suv.y)).a;
    float shadow = max(castW - silHere, 0.) * grow;
    float rim = max(castN - silHere, 0.) * (1.-castN) * 4. * grow;   // thin spreading lip right at the edge
    float f = 0.;
    f += .5*beam(suv, vec2(.6,.52), -.06, .003, 1.4, 0.);
    f += .45*beam(suv, vec2(.76,.55), 1.42, .003, 1.3, 0.);
    f += .85*beam(suv, vec2(.76,.55), 1.42, .0025, .3, fract(t*.06)*3.-1.5);
    f += .35*beam(suv, vec2(.55,.62), .5, .0025, .9, fract(t*.045+.4)*3.-1.5);
    float blob = lava(suv, t);
    f += blob*.55;
    // fine grain fills the field out so mid-tones carry texture rather than flat screens
    f += (fbm(suv*a*22. + t*.03) - .5)*.18;

    vec2 pd = (suv-uPointer.xy)*a; float pdl = length(pd);
    float near = uPointer.z*exp(-pdl*pdl*70.);
    // Line work: its halo glows, and wherever a ring, the cursor or a blob meets a stroke, the stroke itself ignites.
    float hit = ln.g*clamp(ring*1.6 + wake*.9 + near*1.3 + blob*.35 + dust*2., 0., 1.);
    f += ln.r*(.5 + 1.5*near + 1.2*wake + .4*blob);
    f += near*.3 + wake*.25 + dust*.5 + ln.r*dust*1.2;
    float inCopy = smoothstep(uCopy.z+.02, uCopy.z-.12, uv.x) * smoothstep(uCopy.y-.05, uCopy.y+.05, uv.y) * smoothstep(uCopy.w+.05, uCopy.w-.05, uv.y);
    f += ring*1.5*(1.-inCopy*.5);   // the ripple ring glows through the dither instead of being drawn as a hard line
    f += shadow*(.75 + .25*breathe) + rim*(.35 + .45*breathe) + wake*shadow*.8;
    f *= mix(1., .55, silHere);   // paper stays see-through, just a touch quieter
    f *= mix(1., .22, inCopy);
    float level = 1.-exp(-f*1.8);

    float chaos = uPointer.z*smoothstep(.14, .0, pdl);
    float th = mix(bayer8(id), h21(id + floor(t*12.)*.731), chaos);
    float on = step(th, level*.92);
    on = max(on, step(.5, hit));                 // strokes that are hit light solid
    float sparkle = dust > .002 ? step(h21(id*1.31 + floor(t*24.)) + .001, dust*.75) : 0.;
    on = max(on, max(sparkle, dustCore));

    // Intro: pixels resolve outward from the art, the dither edge sweeping across as a hard front.
    float reveal = uIntro*1.5 - length((uv-vec2(.78,.5))*a)*1.1;
    float edge = step(abs(reveal - bayer8(id)*.25), .02);
    on *= step(bayer8(id)*.25, reveal);
    on = max(on, edge*step(uIntro, 1.4)*(1.-inCopy));

    float warm = clamp(ln.r*(near*2. + wake*2.) + hit + ring*.8 + edge*.6, 0., 1.);
    vec3 col = mix(uInk, uWarm, warm);
    // Hover pixels contrast with the mode: lifted toward white in dark, pressed toward deep ink in light.
    vec3 contrast = mix(mix(uInk, vec3(0.), .55), mix(uInk, vec3(1.), .7), uDark);
    col = mix(col, contrast, chaos*(1.-hit));
    float glint = step(.55, h21(id + floor(t*16.)*1.7));
    col = mix(col, mix(uWarm, mix(contrast, vec3(1.), uDark*.6), glint), max(sparkle, dustCore));
    float alpha = on * clamp(.3 + .6*level + hit*.4 + ring*.5 + dust, 0., 1.);
    o = vec4(col*alpha, alpha);
  }`;
  const sh = (t, s) => { const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x);
    if (!gl.getShaderParameter(x, gl.COMPILE_STATUS)) { console.error('cover lattice shader:', gl.getShaderInfoLog(x)); throw new Error(gl.getShaderInfoLog(x)); } return x; };
  const prog = gl.createProgram();
  gl.attachShader(prog, sh(gl.VERTEX_SHADER, vs)); gl.attachShader(prog, sh(gl.FRAGMENT_SHADER, fs)); gl.linkProgram(prog);
  gl.useProgram(prog);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1,-1,3,-1,-1,3]), gl.STATIC_DRAW);
  const loc = gl.getAttribLocation(prog, 'p'); gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
  const U = n => gl.getUniformLocation(prog, n);
  const u = { res: U('uRes'), time: U('uTime'), cell: U('uCell'), ptr: U('uPointer'), rip: U('uRipples[0]'),
    ink: U('uInk'), intro: U('uIntro'), dark: U('uDark'), trail: U('uTrail[0]'), drag: U('uDrag'), shade: U('uShade'), warm: U('uWarm'), copy: U('uCopy'), lines: U('uLines') };

  // Line texture: rasterise the drawing's strokes only (fills off), once sharp and once blurred.
  const tex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  const texB = gl.createTexture();
  gl.activeTexture(gl.TEXTURE1); gl.bindTexture(gl.TEXTURE_2D, texB);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  gl.uniform1i(gl.getUniformLocation(prog, 'uLinesB'), 1); const uMixLoc = gl.getUniformLocation(prog, 'uMix'); let built = false, mixT = 0, mixV = 0;
  gl.uniform1i(u.lines, 0);
  gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
  let bent = false;
  const buildLines = (w, h) => {
    const clone = svg.cloneNode(true);
    if (bent) clone.querySelectorAll('.orb path, .routes path').forEach(p => p.style.removeProperty('d'));
    clone.setAttribute('stroke', '#000'); clone.setAttribute('width', w); clone.setAttribute('height', h);
    clone.querySelectorAll('text').forEach(n => n.remove());   // labels stay out of the line texture
    clone.querySelectorAll('[fill]').forEach(n => n.setAttribute('fill', 'none'));
    clone.querySelectorAll('[stroke]').forEach(n => n.setAttribute('stroke', '#000'));
    clone.querySelectorAll('[opacity]').forEach(n => n.removeAttribute('opacity'));
    const sil = svg.cloneNode(true);
    if (bent) sil.querySelectorAll('.orb path, .routes path').forEach(p => p.style.removeProperty('d'));
    sil.setAttribute('stroke', 'none'); sil.setAttribute('width', w); sil.setAttribute('height', h);
    sil.querySelectorAll('[stroke]').forEach(n => n.setAttribute('stroke', 'none'));
    sil.querySelectorAll('[opacity]').forEach(n => n.removeAttribute('opacity'));
    sil.querySelectorAll('[fill]').forEach(n => { if (n.getAttribute('fill') !== 'none' && /surface/.test(n.getAttribute('fill'))) { n.setAttribute('fill', '#000'); n.setAttribute('fill-opacity', '1'); } else n.setAttribute('fill', 'none'); });
    const load = src => new Promise(r => { const i = new Image(); i.onload = () => r(i); i.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(new XMLSerializer().serializeToString(src)); });
    Promise.all([load(clone), load(sil)]).then(([img, silImg]) => {
      const c = document.createElement('canvas'); c.width = w; c.height = h; const x = c.getContext('2d');
      const sharp = document.createElement('canvas'); sharp.width = w; sharp.height = h; sharp.getContext('2d').drawImage(img, 0, 0, w, h);
      x.filter = `blur(${Math.round(w/140)}px)`; for (let i = 0; i < 3; i++) x.drawImage(sharp, 0, 0);
      x.filter = 'none';
      const blur = x.getImageData(0, 0, w, h).data, sh = sharp.getContext('2d').getImageData(0, 0, w, h).data;
      const sc = document.createElement('canvas'); sc.width = w; sc.height = h; const sx = sc.getContext('2d'); sx.drawImage(silImg, 0, 0, w, h);
      const silSharp = sx.getImageData(0, 0, w, h).data;
      const bc = document.createElement('canvas'); bc.width = w; bc.height = h; const bx = bc.getContext('2d');
      bx.filter = `blur(${Math.round(w/45)}px)`; bx.drawImage(sc, 0, 0); bx.drawImage(sc, 0, 0);
      const silBlur = bx.getImageData(0, 0, w, h).data;
      const out = new Uint8Array(w*h*4);
      for (let i = 0; i < w*h; i++) { out[i*4] = Math.min(255, blur[i*4+3]*1.6); out[i*4+1] = sh[i*4+3]; out[i*4+2] = silSharp[i*4+3]; out[i*4+3] = Math.min(255, silBlur[i*4+3]*1.3); }
      // The first picture fills both textures. Later ones go into whichever is not showing, and the shader fades across.
      const into = !built ? [[tex, gl.TEXTURE0], [texB, gl.TEXTURE1]] : (mixT < .5 ? [[texB, gl.TEXTURE1]] : [[tex, gl.TEXTURE0]]);
      into.forEach(([tx, unit]) => { gl.activeTexture(unit); gl.bindTexture(gl.TEXTURE_2D, tx); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, out); });
      if (built) mixT = mixT < .5 ? 1 : 0; built = true;
      kick();
    });
  };

  // Paper faces go translucent so the dither shows through every book alike.
  const papers = [...svg.querySelectorAll('[fill*="surface"]')];
  papers.forEach(n => { n.style.transition = 'fill-opacity 1.2s ease'; n.style.fillOpacity = '.14'; });

  const parse = c => (c.match(/[\d.]+/g) || [0,0,0]).slice(0,3).map(v => v/255);
  const readColours = () => { const cs = getComputedStyle(svg);
    const probe = svg.querySelector('[stroke*="accent"]');
    return { dark: (document.documentElement.dataset.theme ? document.documentElement.dataset.theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches) ? 1 : 0, ink: parse(cs.stroke), warm: probe ? parse(getComputedStyle(probe).stroke) : [.8,.59,.47] }; };
  let colours = readColours();
  // Follow the site's appearance settings: light/dark mode and the named palettes both live on <html>.
  const mo = new MutationObserver(() => requestAnimationFrame(() => { colours = readColours(); kick(); }));
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-palette', 'data-appearance-mode', 'class', 'style'] }); observers.push(mo);
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => requestAnimationFrame(() => { colours = readColours(); kick(); }), { signal });

  // Match the canvas to the svg's box inside the art layer.
  const copy = document.querySelector('.hero-copy');
  let copyBox = [0, 0, 0, 0], box;
  const resize = () => {
    const d = 1/2;   // one texel per 2px pixel cell; CSS scales it up with hard edges
    const ar = art.getBoundingClientRect(); box = svg.getBoundingClientRect();
    Object.assign(canvas.style, { left: (box.left-ar.left)+'px', top: (box.top-ar.top)+'px', width: box.width+'px', height: box.height+'px' });
    canvas.width = Math.round(box.width*d); canvas.height = Math.round(box.height*d); gl.viewport(0, 0, canvas.width, canvas.height);
    if (copy) { const c = copy.getBoundingClientRect();
      copyBox = [(c.left-box.left)/box.width, 1-(c.bottom-box.top)/box.height, (c.right-box.left)/box.width, 1-(c.top-box.top)/box.height]; }
    colours = readColours();
    const k = Math.min(1, 1400/box.width);
    const width = Math.round(box.width*k), height = Math.round(box.height*k);
    if (width !== lw || height !== lh) {
      lw = width;
      lh = height;
      buildLines(lw, lh);
    }
  };
  const ro = new ResizeObserver(resize); ro.observe(art); observers.push(ro); resize();

  // Book groups lean towards the cursor by depth, and redraw their ink when a ripple reaches them.
  // Any artwork works: every innermost transformed group that carries ink-in strokes counts as an object.
  const groups = [...svg.querySelectorAll('g[transform]')].filter(g => !g.querySelector('g[transform]') && g.querySelector('[pathLength]')).map(g => {
    const base = g.getAttribute('transform') || ''; const s = +(base.match(/scale\(([\d.]+)/)||[0,1])[1] || 1;
    return { g, base, depth: s, bb: null, struck: -9, slabs: [...g.querySelectorAll('.slab')].map(el => ({ el, x: 0, y: 0 })) };
  });
  const measure = () => groups.forEach(o => { const r = o.g.getBoundingClientRect(); o.bb = r; });
  measure(); addEventListener('resize', measure, { signal });

  const ripples = new Float32Array(MAX_R*3).fill(-1); let ri = 0;
  let downAt = -1, slashed = false, quiet = -2;   // the ripple that began a slash does no damage of its own
  const trail = new Float32Array(TRAIL*3).fill(-1); let dragging = false, lastX = 0, lastY = 0, dragAmt = 0;
  const pushTrail = (x, y) => { trail.copyWithin(0, 3); trail.set([x, y, now()], (TRAIL-1)*3); };
  const ptr = { x: .7, y: .5, tx: .7, ty: .5, amt: 0, target: 0, px: 0, py: 0 };
  const shade = { x: .7, y: .5, amt: 0 };   // lags behind the pointer so shadows trail
  const toUv = e => { box = svg.getBoundingClientRect(); return [(e.clientX-box.left)/box.width, 1-(e.clientY-box.top)/box.height]; };
  main.addEventListener('pointermove', e => {
    if (dragging && Math.hypot(e.clientX-lastX, e.clientY-lastY) > 7) { const [x, y] = toUv(e); pushTrail(x, y); lastX = e.clientX; lastY = e.clientY; }
    // A drag that crosses a drawing slashes it: that object's lines are inked again from scratch.
    if (dragging) for (const o of groups) { if (!o.bb) continue; const r = o.g.getBoundingClientRect(); if (e.clientX > r.left && e.clientX < r.right && e.clientY > r.top && e.clientY < r.bottom && now() - (o.slashed || -9) > 1.4) { o.slashed = now(); reink(o.g, e.clientX, e.clientY, true, e.clientX - ptr.px, e.clientY - ptr.py); slashed = true; quiet = downAt; if (!reduce.matches) slashMark(e.clientX, e.clientY, e.clientX - ptr.px, e.clientY - ptr.py); } }
    [ptr.tx, ptr.ty] = toUv(e); ptr.target = ptr.ty > -.05 && ptr.ty < 1.05 ? 1 : 0; ptr.px = e.clientX; ptr.py = e.clientY; kick(); }, { passive: true, signal });
  main.addEventListener('pointerleave', () => { ptr.target = 0; }, { signal });
  main.addEventListener('pointerdown', e => {
    if (e.button !== 0 || e.target.closest('a,button,input,select,textarea,label,summary,[role="button"],[contenteditable]')) return;
    if (window.scrollY > innerHeight * .8) return;   // the hero has scrolled away
    const [x, y] = toUv(e); if (y < 0 || y > 1) return;
    downAt = now(); slashed = false; ripples.set([x, y, downAt], ri*3); ri = (ri+1) % MAX_R; measure(); kick();
    // Drags start only on empty space, so text stays selectable.
    if (e.target.closest('p,h1,h2,h3,h4,li,blockquote,figcaption,small,span,strong,em') || e.pointerType !== 'mouse') return;
    dragging = true; lastX = e.clientX; lastY = e.clientY; trail.fill(-1); pushTrail(x, y);
    e.preventDefault();
  }, { signal });
  addEventListener('pointerup', e => {
    if (!dragging) return; dragging = false;
    const [x, y] = toUv(e);
    // A drag that slashed something ends quietly: the cut is the event, not another ripple.
    if (!slashed && (Math.hypot(e.clientX-lastX, e.clientY-lastY) > 1 || trail[(TRAIL-2)*3+2] >= 0)) { ripples.set([x, y, now()], ri*3); ri = (ri+1) % MAX_R; }
  }, { signal });

  // Replay the site's ink-in stroke animation, slower than the page-load draw and staggered stroke by stroke.
  // Strokes are taken apart one after another, nearest the point of impact first, and only then inked back in the same order.
  // A slash undoes them faster and in the other direction, so lines seem to be cut loose rather than wound back.
  const reink = (g, px, py, slash, dx = 1, dy = 0) => {
    const dl = Math.hypot(dx, dy) || 1, nx = -dy/dl, ny = dx/dl;
    const paths = [...g.querySelectorAll('[pathLength]')].map(p => {
      const r = p.getBoundingClientRect(); let d = Math.hypot(r.left + r.width/2 - px, r.top + r.height/2 - py), at = .5;
      if (slash && p.getTotalLength) {
        // Find where the slash line passes closest to this stroke: that is where it is cut.
        const m = p.getScreenCTM(), L = p.getTotalLength(); let best = 1e9;
        if (m && L) for (let k = 0; k <= 20; k++) { const q = p.getPointAtLength(L*k/20), sx = m.a*q.x + m.c*q.y + m.e, sy = m.b*q.x + m.d*q.y + m.f;
          const off = Math.abs((sx - px)*nx + (sy - py)*ny); if (off < best) { best = off; at = k/20; d = Math.hypot(sx - px, sy - py); } }
      }
      return { p, d, at };
    }).sort((a, b) => a.d - b.d);
    if (!paths.length || !paths[0].p.animate) return;
    const gap = slash ? 18 : 32, out = slash ? 260 : 230, wait = paths.length*gap + out + (slash ? 420 : 240);
    paths.forEach(({ p, at }, i) => {
      p.getAnimations().forEach(a => a.cancel()); p.style.animation = 'none'; p.style.strokeDasharray = '1';
      if (slash) p.animate([{ strokeDasharray: `${at} 0 ${1 - at}`, strokeDashoffset: 0 }, { strokeDasharray: '0 1 0', strokeDashoffset: 0 }], { duration: out, delay: i*gap, easing: 'steps(8, end)', fill: 'forwards' });
      else p.animate([{ strokeDashoffset: 0 }, { strokeDashoffset: 1 }], { duration: out, delay: i*gap, easing: 'steps(6, end)', fill: 'forwards' });
      p.animate([{ strokeDasharray: '1', strokeDashoffset: 1 }, { strokeDasharray: '1', strokeDashoffset: 0 }], { duration: 900, delay: wait + i*50, easing: 'cubic-bezier(.22,.8,.2,1)', fill: 'forwards' });
    });
  };
  // The cut itself: a hard orange stroke along the direction of travel, and a few pixel shards thrown off it.
  const slashMark = (x, y, dx, dy) => {
    const ar = art.getBoundingClientRect(), ang = Math.atan2(dy, dx), mk = (cls, css) => { const el = document.createElement('i'); el.className = cls; Object.assign(el.style, css); art.appendChild(el); return el; };
    const cut = mk('slash', { left: (x - ar.left) + 'px', top: (y - ar.top) + 'px', transform: `translate(-50%, -50%) rotate(${ang}rad) scaleX(0)` });
    if (!cut.animate) { cut.remove(); return; }
    cut.animate([{ transform: `translate(-50%, -50%) rotate(${ang}rad) scaleX(0)`, opacity: 1 }, { transform: `translate(-50%, -50%) rotate(${ang}rad) scaleX(1)`, opacity: 1, offset: .25 }, { transform: `translate(-50%, -50%) rotate(${ang}rad) scaleX(1.15)`, opacity: 0 }], { duration: 460, easing: 'steps(9, end)' }).onfinish = () => cut.remove();
    for (let i = 0; i < 9; i++) { const side = i % 2 ? 1 : -1, a = ang + side*(Math.PI/2) + (i - 4)*.16, far = 60 + (i*37 % 90), along = (i - 4)*22;
      const sh = mk('shard', { left: (x - ar.left + Math.cos(ang)*along) + 'px', top: (y - ar.top + Math.sin(ang)*along) + 'px' });
      sh.animate([{ transform: 'translate(-50%, -50%)', opacity: 1 }, { transform: `translate(calc(-50% + ${Math.cos(a)*far}px), calc(-50% + ${Math.sin(a)*far}px))`, opacity: 0 }], { duration: 420 + i*30, easing: 'steps(8, end)' }).onfinish = () => sh.remove(); }
  };

  const t0 = performance.now(); const now = () => (performance.now()-t0)/1000;
  let introAt = 0.15;
  let visible = true, running = false;
  const io = new IntersectionObserver(([en]) => { visible = en.isIntersecting; kick(); }); io.observe(art); observers.push(io);
  document.addEventListener('visibilitychange', kick, { signal });
  function kick(){ if (!dead && !running && visible && !document.hidden) { running = true; raf = requestAnimationFrame(frame); } }

  // On slow or software renderers, stop animating continuously: draw only while the pointer is active.
  const info = gl.getExtension('WEBGL_debug_renderer_info'), renderer = info ? String(gl.getParameter(info.UNMASKED_RENDERER_WEBGL)) : '';
  let slow = /swiftshader|llvmpipe|software/i.test(renderer), lastFrame = 0, slowFrames = 0, counted = 0;
  // Keep the original SVG paths and sample long spans so a passing wave bends
  // the middle of a straight line as well as its ends. Only sky and floor ink
  // participate. The drawings, their labels and the moving packet are separate.
  const lineLayers = ['.orb', '.routes'].map(selector => {
    const group = svg.querySelector(selector);
    return group && { group, paths: [...group.querySelectorAll(':scope > path:not(.hero-packet)')] };
  }).filter(Boolean);
  function sampleLine(path) {
    const knots = [];
    let x = 0, y = 0, startX = 0, startY = 0;
    function knot(command, x, y) {
      knots.push({ command, x, y, rest:command + x + ' ' + y });
    }
    // These are the commands emitted by the suite's decorative line generators.
    // Leave any future path syntax in its native renderer.
    for (const [,cmd,args] of path.getAttribute('d').matchAll(/([a-z])([^a-z]*)/gi)) {
      const v = args.match(/-?(?:\d*\.)?\d+/g)?.map(Number) || [];
      if (cmd === 'M' && v.length === 2) {
        [x,y] = v; startX = x; startY = y; knot('M', x, y); continue;
      }
      let ex, ey;
      if (cmd === 'L' && v.length === 2) [ex,ey] = v;
      else if (cmd === 'h' && v.length === 1) { ex = x+v[0]; ey = y; }
      else if (cmd === 'v' && v.length === 1) { ex = x; ey = y+v[0]; }
      else if (cmd === 'Q' && v.length === 4) [ex,ey] = v.slice(2);
      else if (cmd.toUpperCase() === 'Z') { ex = startX; ey = startY; }
      else return [];
      const curve = cmd === 'Q';
      const length = curve ? Math.hypot(v[0]-x,v[1]-y)+Math.hypot(ex-v[0],ey-v[1]) : Math.hypot(ex-x,ey-y);
      const steps = Math.max(1, Math.ceil(length/14));
      for (let j = 1; j <= steps; j++) {
        const t = j/steps, u = 1-t;
        if (curve) {
          // Exact quadratic subcurve: its control lies on the starting tangent.
          const a = (j-1)/steps, b = 1-a;
          knot('Q', b*u*x+(a*u+b*t)*v[0]+a*t*ex, b*u*y+(a*u+b*t)*v[1]+a*t*ey);
        }
        knot(curve ? ' ' : 'L', curve ? u*u*x+2*u*t*v[0]+t*t*ex : x+(ex-x)*t,
          curve ? u*u*y+2*u*t*v[1]+t*t*ey : y+(ey-y)*t);
      }
      if (cmd.toUpperCase() === 'Z') knots.push({rest:'Z'});
      x = ex; y = ey;
    }
    return knots;
  }

  function resetLines() {
    if (!bent) return;
    for (const layer of lineLayers) for (const path of layer.paths) path.style.removeProperty('d');
    bent = false;
  }
  function drawLineWaves(t) {
    const latest = ripples[((ri+MAX_R-1)%MAX_R)*3+2];
    if (latest < 0 || t-latest >= 2.4 || reduce.matches) { resetLines(); return; }
    for (const layer of lineLayers) {
      if (layer.width !== box.width || layer.height !== box.height) {
        layer.matrix = layer.group.getCTM(); layer.width = box.width; layer.height = box.height;
        layer.visible = getComputedStyle(layer.group).display !== 'none';
      }
      const m = layer.matrix;
      if (!layer.visible || !m || !m.a) continue;
      layer.knots ||= layer.paths.map(sampleLine);
      const height = box.height/m.a, width = Math.max(9, height*.048);
      const waves = [];
      for (let i = 0; i < MAX_R; i++) {
        const start = ripples[i*3+2], age = t-start;
        if (start < 0 || age >= 2.4) continue;
        const front = age*.8*(1-.18*age)*height;
        waves.push({ x:(ripples[i*3]*box.width-m.e)/m.a, y:((1-ripples[i*3+1])*box.height-m.f)/m.d,
          front, inner:Math.max(0, front-width*2)**2, outer:(front+width*2)**2,
          amplitude:Math.min(15,height*.022)*(1-age/2.4) });
      }
      layer.knots.forEach((knots, index) => {
        let changed = false;
        const d = knots.map(k => {
          if (!k.command) return k.rest;
          let ox = 0, oy = 0;
          for (const wave of waves) {
            const dx = k.x-wave.x, dy = k.y-wave.y, r2 = dx*dx+dy*dy;
            if (r2 < wave.inner || r2 > wave.outer || r2 === 0) continue;
            const r = Math.sqrt(r2), phase = (r-wave.front)/width;
            const shift = wave.amplitude*Math.cos(phase*2.8)*Math.exp(-phase*phase*2)/r;
            ox += dx*shift; oy += dy*shift;
          }
          if (Math.abs(ox)+Math.abs(oy) < .04) return k.rest;
          changed = true;
          return k.command + (k.x+ox).toFixed(2) + ' ' + (k.y+oy).toFixed(2);
        });
        const path = layer.paths[index];
        if (changed) { path.style.d = 'path("' + d.join(' ') + '")'; bent = true; }
        else if (path.style.d) path.style.removeProperty('d');
      });
    }
  }
  function frame(){
    if (dead) return;
    const stamp = performance.now();
    if (lastFrame && counted < 6) { counted++; if (stamp - lastFrame > 40) slowFrames++; if (counted === 6 && slowFrames > 2) slow = true; }
    lastFrame = stamp;
    const t = now();
    drawLineWaves(t);
    ptr.x += (ptr.tx-ptr.x)*.16; ptr.y += (ptr.ty-ptr.y)*.16; ptr.amt += (ptr.target-ptr.amt)*.1;
    shade.x += (ptr.x-shade.x)*.035; shade.y += (ptr.y-shade.y)*.035; shade.amt += (ptr.amt-shade.amt)*.03; dragAmt += ((dragging ? 1 : 0)-dragAmt)*.12;
    const d = canvas.width / (canvas.clientWidth || 1);
    gl.uniform2f(u.res, canvas.width, canvas.height); gl.uniform1f(u.time, reduce.matches ? 4 : t);
    gl.uniform1f(u.cell, 1);
    gl.uniform1f(u.intro, reduce.matches ? 9 : t - introAt);
    gl.uniform3f(u.ptr, ptr.x, ptr.y, ptr.amt); gl.uniform3fv(u.rip, ripples);
    gl.uniform3fv(u.ink, colours.ink); gl.uniform3fv(u.warm, colours.warm); gl.uniform4fv(u.copy, copyBox); gl.uniform1f(u.dark, colours.dark); gl.uniform3f(u.shade, shade.x, shade.y, shade.amt); gl.uniform3fv(u.trail, trail); gl.uniform1f(u.drag, dragAmt);
    mixV += (mixT - mixV)*.06; if (Math.abs(mixT - mixV) < .004) mixV = mixT; gl.uniform1f(uMixLoc, mixV);
    gl.clearColor(0,0,0,0); gl.clear(gl.COLOR_BUFFER_BIT); gl.drawArrays(gl.TRIANGLES, 0, 3);

    if (!reduce.matches && box) {
      const cx = box.left + ptr.x*box.width, cy = box.top + (1-ptr.y)*box.height;
      for (const o of groups) {
        if (!o.bb) continue;
        const gx = o.bb.left + o.bb.width/2, gy = o.bb.top + o.bb.height/2;
        const dx = (cx-gx)/box.width, dy = (cy-gy)/box.height;
        const k = ptr.amt * o.depth * 14;
        o.g.setAttribute('transform', `translate(${(dx*k).toFixed(2)} ${(dy*k).toFixed(2)}) ${o.base}`);
        // Stacked slabs lean further the higher they sit and take longer to arrive, so a stack sways like a wave.
        o.slabs.forEach((s, n) => { const reach = .35 + n*.5, ease = Math.max(.035, .16 - n*.035); s.x += (dx*k*reach - s.x)*ease; s.y += (dy*k*reach*.6 - s.y)*ease; s.el.style.translate = `${s.x.toFixed(2)}px ${s.y.toFixed(2)}px`; });
        for (let i = 0; i < MAX_R; i++) {
          const rt = ripples[i*3+2]; if (rt < 0 || rt <= o.struck || rt === quiet) continue;
          const rx = box.left + ripples[i*3]*box.width, ry = box.top + (1-ripples[i*3+1])*box.height;
          // Tear-down starts the moment the ring's leading edge touches the object's nearest edge, using the same
          // front the shader draws (it slows slightly as it ages).
          const ex = Math.max(o.bb.left - rx, 0, rx - o.bb.right), ey = Math.max(o.bb.top - ry, 0, ry - o.bb.bottom), dist = Math.hypot(ex, ey)/box.height;
          const age = t - rt, front = age*.8*(1 - .18*age);
          if (front >= dist) { o.struck = rt; reink(o.g, rx, ry); }
        }
      }
    }
    // The glow and cast shadows come from a picture of the lines. Once the drawing has come to rest somewhere new,
    // take that picture again so the glow catches up and nothing is left ghosting behind.
    if (!slow && !reduce.matches && lw && t - builtAt > .7 && Math.abs(mixT - mixV) < .02 && Math.abs(ptr.tx - ptr.x) + Math.abs(ptr.ty - ptr.y) < .004 && Math.abs(ptr.target - ptr.amt) < .03
        && Math.abs(ptr.x - builtX) + Math.abs(ptr.y - builtY) + Math.abs(ptr.amt - builtAmt)*.2 > .02) { builtAt = t; builtX = ptr.x; builtY = ptr.y; builtAmt = ptr.amt; buildLines(lw, lh); }
    const busy = (!reduce.matches && !slow) || ptr.amt > .01 || ptr.target || ripples.some((v, i) => i%3===2 && v>=0 && t-v<2.4) || dragging || trail.some((v, i) => i%3===2 && v>=0 && t-v<LIFE);
    running = busy && visible && !document.hidden;
    if (!running) lastFrame = 0;
    if (running) raf = requestAnimationFrame(frame);
  }
  kick();
  function cleanup(){
    resetLines();
    dead = true; cancelAnimationFrame(raf); abort.abort(); observers.forEach(o => o.disconnect());
    groups.forEach(o => o.g.setAttribute('transform', o.base));
    papers.forEach(n => { n.style.fillOpacity = ''; n.style.transition = ''; });
    gl.getExtension('WEBGL_lose_context')?.loseContext(); canvas.remove();
  }
  return cleanup;
};
