/* Pixel scenes share one animation clock. Subpage covers use pointer-lit WebGL;
   small icons use Canvas or opt into the shared WebGL lighting pass.
   SVG posters remain available when motion is reduced or rendering fails. */
(() => {
  'use strict';

  const MAX_WIDTH = 160;
  const MAX_HEIGHT = 160;
  const ICON_URL = '/assets/icons/motion/pixel-scenes.json?v=20261109-pixel-pack';
  // Plinth, tile and bare variants of every icon, used by the /icons/ page.
  const VARIANT_URL = '/assets/icons/motion/pixel-scenes-variants.json?v=20261109-pixel-pack';
  const SCENE_VERSION = 'arc-2';
  // Scenes sit beside this script, so the same file works from any page depth.
  const SCENE_BASE = new URL('img/scene/', document.currentScript.src).href;
  const motionPreference = matchMedia('(prefers-reduced-motion: reduce)');
  // A head script sets this class when a subpage cover may build itself in.
  const root = document.documentElement;
  const finePointer = matchMedia('(hover: hover) and (pointer: fine)');
  const figures = Array.from(document.querySelectorAll('.page-motion[data-motion-scene]'));
  const iconImages = Array.from(document.querySelectorAll(
    '.page-card-mark img[src*="/assets/icons/"],.scroll-node img[src*="/assets/icons/"],img.step-icon[src*="/assets/icons/"],img.feature-icon[src*="/assets/icons/"],.mega-item img[src*="/assets/icons/"],img[data-icon-webgl][src*="/assets/icons/"]'));
  if (!figures.length && !iconImages.length) return;

  const VERTEX_SOURCE = [
    'attribute vec2 aPosition;',
    'uniform vec2 uScene;',
    'varying vec2 vUv;',
    'void main(){vUv=(aPosition+1.0)*0.5*uScene;gl_Position=vec4(aPosition,0.0,1.0);}'
  ].join('\n');
  const FRAGMENT_SOURCE = `
    precision __PRECISION__ float;
    uniform sampler2D uColour, uDepth;
    uniform vec2 uLight, uCell, uScene;
    varying vec2 vUv;

    vec3 srgbToLinear(vec3 c) {
      return mix(c / 12.92, pow((c + 0.055) / 1.055, vec3(2.4)),
        step(vec3(0.04045), c));
    }
    vec3 linearToSrgb(vec3 c) {
      c = max(c, vec3(0.0));
      return mix(c * 12.92, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055,
        step(vec3(0.0031308), c));
    }
    // Ordered 4x4 dither threshold for a whole art cell: lighting and shadow are switched per cell, never blended.
    float b2(vec2 a) { a = floor(a); return fract(a.x / 2.0 + a.y * a.y * 0.75); }
    float bayer4(vec2 a) { return b2(0.5 * a) * 0.25 + b2(a); }
    vec4 metaAt(vec2 uv) {
      return texture2D(uDepth, clamp(uv, uCell * 0.5, uScene - uCell * 0.5));
    }

    void main() {
      vec4 base = texture2D(uColour, vUv);
      base.rgb = srgbToLinear(base.rgb);
      vec4 own = metaAt(vUv);
      float h = own.r * 3.0;
      vec2 cell = floor(vUv / uCell) + 0.5;
      vec2 toward = uLight - cell;
      float distanceToLight = length(toward);
      vec2 direction = toward / max(distanceToLight, 0.001);
      vec2 pixelDirection = vec2(
        abs(direction.x) > 0.38 ? sign(direction.x) : 0.0,
        abs(direction.y) > 0.38 ? sign(direction.y) : 0.0);
      if (length(pixelDirection) < 0.5) pixelDirection = vec2(0.0, 1.0);
      vec2 stepUv = pixelDirection * uCell;
      float lightEdge = 0.0;
      float darkEdge = 0.0;

      if (own.a > 0.01 && own.b > 0.9) {
        vec4 towardCell = metaAt(vUv + stepUv);
        vec4 awayCell = metaAt(vUv - stepUv);
        float towardHeight = towardCell.r * 3.0;
        float awayHeight = awayCell.r * 3.0;
        float towardInk = step(0.5, towardCell.a) *
          (1.0 - step(0.5, towardCell.b)) *
          (1.0 - step(0.02, abs(towardCell.r - own.r))) *
          (1.0 - step(0.02, abs(towardCell.g - own.g)));
        float awayInk = step(0.5, awayCell.a) *
          (1.0 - step(0.5, awayCell.b)) *
          (1.0 - step(0.02, abs(awayCell.r - own.r))) *
          (1.0 - step(0.02, abs(awayCell.g - own.g)));
        lightEdge = max(1.0 - step(h - 0.35, towardHeight), towardInk);
        darkEdge = max(1.0 - step(h - 0.35, awayHeight), awayInk);
      } else if (own.a > 0.01 && own.b > 0.75 && own.b < 0.9) {
        // 200 is a top-facing rack rim; 220 is the underside. UV y points up.
        float facing = own.b < 0.82 ? direction.y : -direction.y;
        // Light only whole pixel cells. A tilted pointer must not produce a
        // smooth brightness ramp across the title bar or rack rims.
        lightEdge = step(0.16, facing);
        darkEdge = step(0.16, -facing);
      }

      float shadowAmount = 0.0;
      // Window content stays flat and unlit, but its visible pixels still
      // receive shadows from objects raised in front of the window.
      bool receiver = own.a < 0.01 || own.b > 0.45;
      if (receiver && distanceToLight > 1.5) {
        for (int i = 1; i <= 7; i++) {
          float steps = float(i);
          if (steps >= distanceToLight) break;
          // Follow the cursor angle, then land the cast on whole art cells.
          vec2 cellOffset = sign(direction) * floor(abs(direction) * steps + 0.5);
          float travel = length(cellOffset);
          if (travel < 0.5) continue;
          vec2 casterUv = vUv + cellOffset * uCell;
          if (any(lessThan(casterUv, vec2(0.0))) ||
              any(greaterThanEqual(casterUv, uScene))) continue;
          vec4 caster = metaAt(casterUv);
          float casterHeight = caster.r * 3.0;
          // Browser ink is decoration inside the window, not a raised
          // object. Its frame and the other solid outlines still cast.
          bool windowInk = abs(caster.g - 60.0 / 255.0) < 0.025;
          bool casts = caster.b > 0.9 ||
            (caster.b > 0.2 && caster.b < 0.4 && !windowInk) ||
            (caster.b > 0.75 && caster.b < 0.9);
          float gap = casterHeight - h;
          // Near lights cast just one or two cells. The cast grows with
          // distance, but never floods the artwork. Caster distance is stable
          // across a given cast, so opacity has no gradient along its length.
          float casterDistance = length(uLight - (cell + cellOffset));
          float distanceFactor = clamp((casterDistance - 8.0) / 75.0, 0.0, 1.0);
          float reach = min(7.0,
            ceil(0.5 + gap * (0.4 + 1.7 * distanceFactor)));
          float rayHeight = h + (5.0 - h) * travel / max(distanceToLight, 1.0);
          if (casts && gap > 0.38 && casterHeight > rayHeight + 0.08 &&
              travel <= reach) {
            // Height difference sets density; distance only lightens it.
            // Every receiver cell gets one flat colour blend, no soft tail.
            float depthDarkness = clamp(gap / 2.8, 0.0, 1.0);
            float strength = (0.14 + 0.16 * depthDarkness) *
              mix(1.0, 0.38, distanceFactor);
            shadowAmount = max(shadowAmount, strength);
          }
        }
      }

      vec3 colour = base.rgb;
      // The homepage gives the browser title rim a stronger edge. Rack and
      // platform rims retain the same restrained one-cell treatment as solids.
      float titleRim = own.a > 0.01 &&
        own.b > 0.75 && own.b < 0.9 &&
        abs(own.g - 60.0 / 255.0) < 0.02 ? 1.0 : 0.0;
      float threshold = bayer4(floor(vUv / uCell));
      // Highlights and edge shade land on a dithered subset of cells, so lit faces read as texture, not a wash.
      colour = mix(colour, vec3(1.0),
        lightEdge * step(threshold + 0.01, 0.62) * mix(0.2, 0.3, titleRim));
      colour *= 1.0 - darkEdge * step(threshold + 0.01, 0.7) * mix(0.2, 0.28, titleRim);
      // Cast shadows only ever darken. Their density is carried by dither: a cell is in shadow or it is not.
      float inShadow = shadowAmount > 0.001 ? step(threshold + 0.04, shadowAmount * 2.7) : 0.0;
      colour = mix(colour, colour * 0.42, inShadow);
      // Off the artwork the shadow is plain black at part strength, so it darkens whatever ground is behind it,
      // light theme or dark.
      float backdropShadow = inShadow * 0.5;
      float alpha = base.a + (1.0 - base.a) * backdropShadow;
      vec3 result = alpha > 0.001
        ? (colour * base.a) / alpha
        : vec3(0.0);
      gl_FragColor = vec4(linearToSrgb(result), alpha);
    }
  `;
  const states = [];
  let engine = null;
  const iconManifests = new Map();
  let coverObserver = null;
  let iconObserver = null;
  let fallbackVisibilityQueued = false;
  let timer = 0;
  let raf = 0;
  let webglFailed = false;
  let bootReady = false;
  let lost = false;

  function canvas2d(width, height) {
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    return canvas;
  }
  function compile(gl, type, source) {
    const shader = gl.createShader(type);
    if (!shader) throw new Error('Cannot create a scene shader.');
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
      const error = gl.getShaderInfoLog(shader) || 'Scene shader error';
      gl.deleteShader(shader);
      throw new Error(error);
    }
    return shader;
  }
  function texture(gl, unit) {
    const result = gl.createTexture();
    if (!result) throw new Error('Cannot create a scene texture.');
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, result);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, MAX_WIDTH, MAX_HEIGHT, 0,
      gl.RGBA, gl.UNSIGNED_BYTE, null);
    return result;
  }
  function makeEngine(existingCanvas) {
    const canvas = existingCanvas || canvas2d(MAX_WIDTH, MAX_HEIGHT);
    const options = {alpha:true,premultipliedAlpha:false,antialias:false,
      preserveDrawingBuffer:true,powerPreference:'low-power'};
    const gl = canvas.getContext('webgl2', options) ||
      canvas.getContext('webgl', options) ||
      canvas.getContext('experimental-webgl', options);
    if (!gl) throw new Error('WebGL is unavailable.');
    const rendererInfo = gl.getExtension('WEBGL_debug_renderer_info');
    const rendererName = rendererInfo
      ? gl.getParameter(rendererInfo.UNMASKED_RENDERER_WEBGL) || ''
      : '';
    if (/SwiftShader|llvmpipe|Software Renderer/i.test(rendererName)) {
      const release = gl.getExtension('WEBGL_lose_context');
      if (release) release.loseContext();
      throw new Error('Software WebGL uses the SVG pixel artwork.');
    }
    const precision = gl.getShaderPrecisionFormat(gl.FRAGMENT_SHADER, gl.HIGH_FLOAT);
    const vertex = compile(gl, gl.VERTEX_SHADER, VERTEX_SOURCE);
    let fragment;
    let program;
    try {
      fragment = compile(gl, gl.FRAGMENT_SHADER,
        FRAGMENT_SOURCE.replace('__PRECISION__',
          precision && precision.precision ? 'highp' : 'mediump'));
      program = gl.createProgram();
      if (!program) throw new Error('Cannot create a scene program.');
      gl.attachShader(program, vertex);
      gl.attachShader(program, fragment);
      gl.linkProgram(program);
      if (!gl.getProgramParameter(program, gl.LINK_STATUS)) {
        throw new Error(gl.getProgramInfoLog(program) || 'Scene programme link failed.');
      }
    } finally {
      gl.deleteShader(vertex);
      if (fragment) gl.deleteShader(fragment);
    }
    gl.useProgram(program);
    const position = gl.getAttribLocation(program, 'aPosition');
    if (position < 0) throw new Error('Scene position attribute is missing.');
    const buffer = gl.createBuffer();
    if (!buffer) throw new Error('Cannot create a scene buffer.');
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    gl.bufferData(gl.ARRAY_BUFFER,
      new Float32Array([-1,-1,1,-1,-1,1,1,1]), gl.STATIC_DRAW);
    gl.enableVertexAttribArray(position);
    gl.vertexAttribPointer(position, 2, gl.FLOAT, false, 0, 0);
    const uniforms = {
      colour:gl.getUniformLocation(program,'uColour'),
      depth:gl.getUniformLocation(program,'uDepth'),
      light:gl.getUniformLocation(program,'uLight'),
      cell:gl.getUniformLocation(program,'uCell'),
      scene:gl.getUniformLocation(program,'uScene')
    };
    if (Object.values(uniforms).some(item => item === null)) {
      throw new Error('A scene uniform is missing.');
    }
    gl.uniform1i(uniforms.colour, 0);
    gl.uniform1i(uniforms.depth, 1);
    gl.uniform2f(uniforms.cell, 1 / MAX_WIDTH, 1 / MAX_HEIGHT);
    gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
    gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
    const colourTexture = texture(gl, 0);
    const depthTexture = texture(gl, 1);
    gl.disable(gl.DEPTH_TEST);
    gl.disable(gl.BLEND);

    function draw(colourCanvas, depthCanvas, width, height, lightX, lightY) {
      if (width > MAX_WIDTH || height > MAX_HEIGHT) throw new Error('Pixel scene exceeds the renderer atlas.');
      gl.useProgram(program);
      gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
      gl.enableVertexAttribArray(position);
      gl.vertexAttribPointer(position, 2, gl.FLOAT, false, 0, 0);
      gl.uniform2f(uniforms.scene, width / MAX_WIDTH, height / MAX_HEIGHT);
      gl.uniform2f(uniforms.light, lightX, height - lightY);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, colourTexture);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, colourCanvas);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, depthTexture);
      gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, depthCanvas);
      gl.enable(gl.SCISSOR_TEST);
      gl.scissor(0, MAX_HEIGHT - height, width, height);
      gl.viewport(0, MAX_HEIGHT - height, width, height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      gl.disable(gl.SCISSOR_TEST);
      gl.flush();
      // getError() is a synchronous GPU round trip; context loss has its own event.
      if (gl.isContextLost()) {
        throw new Error('The pixel scene could not draw.');
      }
      return canvas;
    }
    function dispose() {
      gl.deleteTexture(colourTexture);
      gl.deleteTexture(depthTexture);
      gl.deleteBuffer(buffer);
      gl.deleteProgram(program);
    }
    return {canvas, gl, draw, dispose};
  }
  function validateScene(raw) {
    if (!raw || raw.schema !== 1 || !Number.isInteger(raw.w) ||
        !Number.isInteger(raw.h) || !Array.isArray(raw.palette) ||
        !Array.isArray(raw.layers)) throw new Error('Pixel scene manifest is invalid.');
    const cell = raw.cell || 5;
    const width = raw.w / cell;
    const height = raw.h / cell;
    if (!Number.isInteger(width) || !Number.isInteger(height) ||
        width < 1 || height < 1 || width > MAX_WIDTH || height > MAX_HEIGHT ||
        !raw.palette.length || raw.layers.length > 80) {
      throw new Error('Pixel scene dimensions or layers are invalid.');
    }
    let count = 0;
    for (const layer of raw.layers) {
      if (!Array.isArray(layer.rects) || !Number.isFinite(layer.depth) ||
          layer.depth < 0 || layer.depth > 3 ||
          (layer.material && !['flat','content','rim-top','rim-bottom'].includes(layer.material))) {
        throw new Error('Pixel scene layer is invalid.');
      }
      if (layer.rectMeta !== undefined) {
        if (!layer.rectMeta || Array.isArray(layer.rectMeta) ||
            typeof layer.rectMeta !== 'object') {
          throw new Error('Pixel scene rectangle metadata is invalid.');
        }
        for (const [key, override] of Object.entries(layer.rectMeta)) {
          if (!/^(0|[1-9][0-9]*)$/.test(key) || Number(key) >= layer.rects.length ||
              !override || typeof override !== 'object' ||
              Array.isArray(override) || !Object.keys(override).length ||
              Object.keys(override).some(name => name !== 'depth' && name !== 'material') ||
              (override.depth !== undefined &&
                (!Number.isFinite(override.depth) || override.depth < 0 || override.depth > 3)) ||
              (override.material !== undefined &&
                !['flat','content','rim-top','rim-bottom'].includes(override.material))) {
            throw new Error('Pixel scene rectangle metadata is invalid.');
          }
        }
      }
      count += layer.rects.length;
      if (count > 10000) throw new Error('Pixel scene has too many cells.');
      for (const rect of layer.rects) {
        if (!Array.isArray(rect) || rect.length < 5 ||
            rect.slice(0,4).some(value => !Number.isInteger(value) || value % cell !== 0) ||
            !Number.isInteger(rect[4]) || !raw.palette[rect[4]]) {
          throw new Error('Pixel scene rectangle is invalid.');
        }
      }
    }
    if (!count) throw new Error('Pixel scene has no artwork.');
    return {raw, cell, width, height};
  }
  function makeSprite(scene, layer, layerIndex) {
    const colour = canvas2d(scene.width, scene.height);
    const depth = canvas2d(scene.width, scene.height);
    const paint = colour.getContext('2d');
    const meta = depth.getContext('2d');
    const group = Math.max(0, Math.min(12, Number.isFinite(layer.group) ? layer.group : layerIndex + 1));
    let left = scene.width, top = scene.height, right = 0, bottom = 0;
    for (let rectIndex = 0; rectIndex < layer.rects.length; rectIndex++) {
      const [x,y,w,h,paletteIndex] = layer.rects[rectIndex];
      const shade = scene.raw.palette[paletteIndex];
      const override = layer.rectMeta && layer.rectMeta[rectIndex] || {};
      const height = override.depth === undefined ? layer.depth : override.depth;
      const surface = override.material || layer.material;
      const bx = x / scene.cell + scene.pad, by = y / scene.cell + scene.pad;
      const bw = w / scene.cell, bh = h / scene.cell;
      left = Math.min(left,bx);
      top = Math.min(top,by);
      right = Math.max(right,bx+bw);
      bottom = Math.max(bottom,by+bh);
      paint.fillStyle = shade;
      paint.fillRect(bx, by, bw, bh);
      if (height > 0 || surface === 'flat' || surface === 'content') {
        const material = shade.toLowerCase() === '#10294b' ? 85 :
          surface === 'flat' ? 170 :
          surface === 'content' ? 140 :
          surface === 'rim-top' ? 200 :
          surface === 'rim-bottom' ? 220 :
          255;
        meta.fillStyle = 'rgb(' + Math.round(height / 3 * 255) +
          ',' + (group * 20) + ',' + material + ')';
        meta.fillRect(bx, by, bw, bh);
      }
    }
    return {layer, colour, depth,
      bounds:{x:left,y:top,w:right-left,h:bottom-top}};
  }
  // Covers get a transparent margin around the art, so intro pieces fly in
  // from beyond the cover's frame instead of appearing at an invisible edge.
  const COVER_MARGIN = 20;
  function prepareScene(raw, pad = 0) {
    const scene = validateScene(raw);
    scene.pad = pad;
    scene.artW = scene.width;
    scene.artH = scene.height;
    scene.width += pad * 2;
    scene.height += pad * 2;
    // Consecutive still layers are flattened once, in paint order, so each
    // frame only redraws the moving layers between them.
    scene.layers = [];
    raw.layers.forEach((layer,index) => {
      // The page's pipeline overlay draws these cables (with packets) in
      // exactly the same cells; the SVG poster keeps its own copy.
      if (layer.name === 'badge cables') return;
      const sprite = makeSprite(scene,layer,index);
      sprite.unit = Number.isInteger(layer.unit) ? layer.unit : -1 - index;
      const previous = scene.layers[scene.layers.length - 1];
      if (!layer.motion && previous && previous.still && previous.unit === sprite.unit) {
        previous.colour.getContext('2d').drawImage(sprite.colour,0,0);
        previous.depth.getContext('2d').drawImage(sprite.depth,0,0);
        const a = previous.bounds, b = sprite.bounds;
        const right = Math.max(a.x + a.w, b.x + b.w), bottom = Math.max(a.y + a.h, b.y + b.h);
        a.x = Math.min(a.x,b.x); a.y = Math.min(a.y,b.y);
        a.w = right - a.x; a.h = bottom - a.y;
      } else {
        sprite.still = !layer.motion;
        scene.layers.push(sprite);
      }
    });
    scene.units = introUnits(scene, raw);
    scene.colour = canvas2d(scene.width,scene.height);
    scene.depth = canvas2d(scene.width,scene.height);
    scene.colourContext = scene.colour.getContext('2d');
    scene.depthContext = scene.depth.getContext('2d');
    scene.colourContext.imageSmoothingEnabled = false;
    scene.depthContext.imageSmoothingEnabled = false;
    return scene;
  }
  function motionFor(item, frame, scene) {
    const layer = item.layer;
    const motion = layer.motion;
    if (!motion || !motion.kind) return {dx:0,dy:0,alpha:1,clip:null};
    const period = Math.max(1, motion.period || 120);
    if (motion.kind === 'rise' || motion.kind === 'draw') {
      // Chart bars and strokes share a cycle, then hold their completed shape.
      // Each layer can start a few frames after the previous one without
      // restarting the whole chart out of sequence.
      const delay = Math.max(0, motion.phase || 0);
      const duration = Math.max(1, motion.duration || Math.round(period / 4));
      // An optional exit (`until`, over `out` frames) takes it away again,
      // so a chart can play bars, then a line, rather than both at once.
      const f = frame % period;
      let progress = Math.max(0, Math.min(1, (f - delay) / duration));
      if (motion.until !== undefined) {
        progress *= 1 - Math.max(0, Math.min(1, (f - motion.until) / Math.max(1, motion.out || 12)));
      }
      const bounds = item.bounds;
      if (!progress) return {dx:0,dy:0,alpha:0,clip:null};
      const clip = motion.kind === 'rise'
        ? {x:bounds.x,y:bounds.y+bounds.h-Math.ceil(bounds.h*progress),
          w:bounds.w,h:Math.ceil(bounds.h*progress)}
        : {x:bounds.x,y:bounds.y,
          w:Math.ceil(bounds.w*progress),h:bounds.h};
      return {dx:0,dy:0,alpha:1,clip};
    }
    if (motion.kind === 'frame') {
      // Flip-book animation: a layer shows only during its own slot, so a
      // flame, cursor or cog swaps whole drawings rather than fading.
      const count = Math.max(1, motion.count || 1);
      const slot = Math.floor((((frame + (motion.phase || 0)) % period) + period) % period / period * count);
      return {dx:0,dy:0,alpha:slot === (motion.index || 0) ? 1 : 0,clip:null};
    }
    const delay = Math.max(0, motion.phase || 0);
    if (frame < delay) return {dx:0,dy:0,alpha:1,clip:null};
    const f = (frame - delay) % period;
    const t = f / period;
    let dx = 0, dy = 0, alpha = 1, clip = null;
    if (motion.kind === 'pulse') {
      const bounds = motion.opacity || [1,0.35];
      alpha = bounds[0] + (bounds[1] - bounds[0]) * (1 - Math.cos(t * Math.PI * 2)) / 2;
    } else if (motion.kind === 'blink') {
      const bounds = motion.opacity || [1,0.25];
      alpha = t < 0.76 ? bounds[0] : bounds[1];
    } else if (motion.kind === 'bob') {
      const span = Array.isArray(motion.amplitude) ? motion.amplitude[1] : (motion.dy || scene.cell);
      dy = Math.round((Math.sin(t * Math.PI * 2) * span) / scene.cell) * scene.cell;
    } else if (motion.kind === 'travel' && Array.isArray(motion.points) && motion.points.length > 1) {
      const points = motion.points;
      const lengths = [];
      let total = 0;
      for (let i=1;i<points.length;i++) {
        total += Math.abs(points[i][0]-points[i-1][0]) +
          Math.abs(points[i][1]-points[i-1][1]);
        lengths.push(total);
      }
      let distance = total * t;
      let segment = lengths.findIndex(length => distance <= length);
      if (segment < 0) segment = lengths.length - 1;
      const previous = segment ? lengths[segment-1] : 0;
      const start = points[segment], end = points[segment+1];
      const portion = (distance - previous) / Math.max(1,lengths[segment]-previous);
      dx = Math.round(((start[0]+(end[0]-start[0])*portion)-points[0][0]) / scene.cell) * scene.cell;
      dy = Math.round(((start[1]+(end[1]-start[1])*portion)-points[0][1]) / scene.cell) * scene.cell;
    } else if (motion.kind === 'reveal') {
      const progress = Math.min(1, t * 3);
      const cells = Math.max(0, Math.round(scene.width * progress));
      clip = {x:0,y:0,w:cells,h:scene.height};
    }
    return {dx:dx/scene.cell,dy:dy/scene.cell,
      alpha:Math.max(0,Math.min(1,alpha)),clip};
  }
  // ---- Intro: the cover assembles itself once (see pixel-intro.js).
  const Intro = window.AcePixelIntro;
  const artX = (scene, f) => (scene.pad || 0) + (scene.artW || scene.width) * f;
  const artY = (scene, f) => (scene.pad || 0) + (scene.artH || scene.height) * f;
  function introUnits(scene, raw) {
    const kinds = Array.isArray(raw.units) ? raw.units : [];
    const units = new Map();
    for (const item of scene.layers) {
      const b = item.bounds;
      if (!b.w || !b.h) continue;
      let unit = units.get(item.unit);
      if (!unit) {
        unit = {id:item.unit,kind:(kinds[item.unit] || {}).kind || 'object',
          x:b.x,y:b.y,r:b.x + b.w,b:b.y + b.h};
        units.set(item.unit,unit);
      }
      unit.x = Math.min(unit.x,b.x); unit.y = Math.min(unit.y,b.y);
      unit.r = Math.max(unit.r,b.x + b.w); unit.b = Math.max(unit.b,b.y + b.h);
    }
    const list = [...units.values()];
    return Intro ? Intro.plan(list, scene.width, scene.height) : list;
  }
  function composeIntro(scene, frame) {
    const colour = scene.colourContext, depth = scene.depthContext;
    const W = scene.width, H = scene.height;
    colour.clearRect(0,0,W,H);
    depth.clearRect(0,0,W,H);
    const offset = Intro.shake(scene.units, frame);
    const poses = new Map(scene.units.map(unit => [unit.id, Intro.pose(unit, frame)]));
    for (const item of scene.layers) {
      const pose = poses.get(item.unit);
      if (!pose || pose.alpha <= 0) continue;
      const effect = motionFor(item,0,scene);
      if (effect.alpha <= 0.01) continue;
      for (const [ctx,sprite] of [[colour,item.colour],[depth,item.depth]]) {
        ctx.save();
        ctx.globalAlpha = effect.alpha * pose.alpha;
        ctx.beginPath();
        let clipped = false;
        if (effect.clip) {
          ctx.rect(effect.clip.x + pose.dx,effect.clip.y + pose.dy,effect.clip.w,effect.clip.h);
          clipped = true;
        } else {
          clipped = Intro.clip(ctx,pose,W,H);
        }
        if (clipped) ctx.clip();
        ctx.drawImage(sprite,effect.dx + pose.dx + offset.x,effect.dy + pose.dy + offset.y);
        ctx.restore();
      }
    }
    Intro.decorate(colour,scene.units,frame,W,H,offset,{x:scene.pad,y:scene.pad,w:scene.artW,h:scene.artH});
  }

  // Returns false when the quantised layer state matches the last frame, so
  // a held chart or a slow fade does not recomposite every layer each tick.
  function compose(scene, frame, withDepth) {
    const effects = scene.layers.map(item => {
      const effect = motionFor(item,frame,scene);
      // Fades step in 10% increments, in keeping with whole-cell movement.
      effect.alpha = Math.round(effect.alpha * 10) / 10;
      return effect;
    });
    const key = (withDepth ? 'depth:' : 'colour:') + effects.map(effect => effect.alpha + ',' + effect.dx + ',' + effect.dy +
      (effect.clip ? ',' + effect.clip.y + ',' + effect.clip.w + ',' + effect.clip.h : '')).join(';');
    if (key === scene.lastKey) return false;
    scene.lastKey = key;
    const colour = scene.colourContext, depth = scene.depthContext;
    colour.clearRect(0,0,scene.width,scene.height);
    if (withDepth) depth.clearRect(0,0,scene.width,scene.height);
    scene.layers.forEach((item,index) => {
      const effect = effects[index];
      if (effect.alpha <= 0.01) return;
      const targets = withDepth ? [[colour,item.colour],[depth,item.depth]] : [[colour,item.colour]];
      for (const [ctx,sprite] of targets) {
        ctx.save();
        ctx.globalAlpha = effect.alpha;
        if (effect.clip) {
          ctx.beginPath();
          ctx.rect(effect.clip.x,effect.clip.y,effect.clip.w,effect.clip.h);
          ctx.clip();
        }
        ctx.drawImage(sprite,effect.dx,effect.dy);
        ctx.restore();
      }
    });
    return true;
  }
  function wrapIcon(img) {
    const match = img.getAttribute('src').match(/\/icons\/(x\/)?([a-z-]+)\.svg(?:\?|$)/);
    if (!match) return null;
    const wrap = document.createElement('span');
    const role = img.classList.contains('step-icon') ? ' step-icon' :
      img.classList.contains('feature-icon') ? ' feature-icon' : '';
    wrap.className = 'animated-icon pixel-icon' + role;
    img.parentNode.insertBefore(wrap,img);
    wrap.appendChild(img);
    img.classList.remove('step-icon','feature-icon');
    return {root:wrap,img,name:match[2],kind:'icon',webgl:img.hasAttribute('data-icon-webgl'),atlas:match[1] ? VARIANT_URL : ICON_URL};
  }
  function addState(base) {
    const canvas = document.createElement('canvas');
    canvas.className = 'pixel-scene-canvas';
    canvas.setAttribute('aria-hidden','true');
    canvas.style.cssText = 'position:absolute;inset:0;width:100%;height:100%;opacity:0;pointer-events:none;image-rendering:pixelated';
    base.root.appendChild(canvas);
    states.push({...base,canvas,ready:false,visible:false,loading:false,
      failed:false,scene:null,lastDraw:0,started:0,
      elapsedVisible:0,visibleSince:null,
      light:{x:0,y:0,targetX:0,targetY:0}});
  }
  for (const figure of figures) {
    const img = figure.querySelector(':scope > img');
    if (img) addState({root:figure,img,name:figure.dataset.motionScene,kind:'page',
      intro:root.classList.contains('cover-intro') ? {} : null});
  }
  for (const img of iconImages) {
    const wrapped = wrapIcon(img);
    if (wrapped) addState(wrapped);
  }
  if (!states.length) return;

  function showFallback(state) {
    if (state.kind === 'page') endIntro(state, true);
    state.ready = false;
    state.root.classList.remove('has-pixel-scene');
    state.canvas.style.opacity = '0';
    state.img.style.visibility = '';
  }
  function showCanvas(state) {
    state.ready = true;
    state.root.classList.add('has-pixel-scene');
    state.canvas.style.opacity = '1';
    state.img.style.visibility = 'hidden';
  }
  function stopLoop() {
    if (timer) clearTimeout(timer);
    if (raf) cancelAnimationFrame(raf);
    timer = raf = 0;
  }
  function canRun() {
    return !motionPreference.matches && !document.hidden &&
      states.some(state => state.visible && state.scene && !state.failed &&
        (state.kind === 'icon' || (!webglFailed && !lost)) && state.root.isConnected);
  }
  function schedule() {
    if (!canRun() || timer || raf) return;
    timer = setTimeout(() => {
      timer = 0;
      raf = requestAnimationFrame(tick);
    }, 45);
  }
  function ensureEngine() {
    if (!engine) {
      engine = makeEngine();
      engine.canvas.addEventListener('webglcontextlost', event => {
        event.preventDefault();
        lost = true;
        stopLoop();
        for (const state of states) if (state.kind === 'page') showFallback(state);
        schedule();
      });
      engine.canvas.addEventListener('webglcontextrestored', () => {
        try {
          engine = makeEngine(engine.canvas);
          lost = false;
          schedule();
        } catch (error) { failWebGL(error); }
      });
    }
    return engine;
  }
  function failWebGL(error) {
    webglFailed = true;
    for (const state of states) {
      if (state.kind !== 'page') continue;
      state.failed = true;
      showFallback(state);
    }
    if (engine && !lost) engine.dispose();
    engine = null;
    console.warn('AceMedia Host pixel covers: showing SVG fallbacks.', error);
    schedule();
  }
  function paintState(state, now) {
    const scene = state.scene;
    if (!scene) return;
    if (state.kind === 'page' && state.intro && state.intro.pending && !startIntro(state, now)) return;
    const building = state.kind === 'page' && state.intro && state.intro.start !== undefined;
    // Icons redraw at most 12 times a second and covers 15: every move is a
    // whole cell. A cover's one-off build-up runs at 30.
    if (state.lastDraw && now - state.lastDraw < (building ? 30 : state.kind === 'icon' ? 80 : 66)) return;
    state.lastDraw = now;
    // An icon's local clock pauses while it is offscreen. Returning to it
    // resumes the small authored movement rather than jumping a cycle ahead.
    const activeTime = state.kind === 'icon'
      ? state.elapsedVisible + (state.visibleSince === null ? 0 : now - state.visibleSince)
      : now - state.started;
    const frame = Math.floor(activeTime * 30 / 1000);
    if (building) {
      paintIntro(state, now);
      return;
    }
    const gpuIcon = state.kind === 'icon' && state.webgl && !webglFailed && !lost;
    const changed = compose(scene,frame,state.kind === 'page' || gpuIcon);
    const context = state.canvas.getContext('2d');
    context.imageSmoothingEnabled = false;
    if (state.kind === 'icon') {
      // Small UI icons use their authored highlights. Gallery and pack
      // examples can opt into the shared depth renderer with fixed light.
      if (!changed && state.ready && state.canvas.dataset.renderer === (gpuIcon ? 'webgl' : 'canvas')) return;
      let picture = scene.colour;
      if (gpuIcon) {
        try {
          picture = ensureEngine().draw(scene.colour,scene.depth,scene.width,scene.height,
            state.light.x,state.light.y);
        } catch (error) {
          state.webgl = false;
          if (!engine) failWebGL(error);
        }
      }
      state.canvas.dataset.renderer = picture === scene.colour ? 'canvas' : 'webgl';
      context.clearRect(0,0,scene.width,scene.height);
      context.drawImage(picture,0,0,scene.width,scene.height,0,0,scene.width,scene.height);
    } else {
      state.light.x += (state.light.targetX - state.light.x) * 0.18;
      state.light.y += (state.light.targetY - state.light.y) * 0.18;
      const drawn = state.drawnLight;
      if (!changed && state.ready && drawn &&
          Math.abs(drawn.x - state.light.x) < 0.05 && Math.abs(drawn.y - state.light.y) < 0.05) return;
      state.drawnLight = {x:state.light.x,y:state.light.y};
      context.clearRect(0,0,scene.width,scene.height);
      const glCanvas = ensureEngine().draw(scene.colour,scene.depth,scene.width,scene.height,
        state.light.x,state.light.y);
      context.drawImage(glCanvas,0,0,scene.width,scene.height,
        0,0,scene.width,scene.height);
    }
    if (!state.ready) showCanvas(state);
  }
  function startIntro(state, now) {
    // Wait until the cover itself is on screen; the poster stays hidden.
    const bounds = state.root.getBoundingClientRect();
    if (bounds.top > innerHeight * 0.85 || bounds.bottom < 0) return false;
    if (!root.classList.contains('cover-intro') || !Intro) {
      endIntro(state, true);
      return true;
    }
    Intro.remember();
    state.intro = {start:now,last:now,time:0};
    state.root.dispatchEvent(new CustomEvent('pixel-intro-start'));
    return true;
  }
  function paintIntro(state, now) {
    const scene = state.scene;
    // Advance at most 100 ms per tick: a slow first frame never skips ahead.
    state.intro.time += Math.min(100, now - state.intro.last);
    state.intro.last = now;
    const frame = Math.floor(state.intro.time * 30 / 1000);
    if (frame >= Intro.FRAMES) {
      endIntro(state, false);
      state.started = now;
      state.lastDraw = 0;
      scene.lastKey = null;
      return;
    }
    const orbit = Intro.light(frame, scene.width, scene.height, artX(scene, 0.72), artY(scene, 0.02));
    state.light.x = orbit.x;
    state.light.y = orbit.y;
    composeIntro(scene, frame);
    const context = state.canvas.getContext('2d');
    context.imageSmoothingEnabled = false;
    context.clearRect(0,0,scene.width,scene.height);
    const glCanvas = ensureEngine().draw(scene.colour,scene.depth,scene.width,scene.height,
      state.light.x,state.light.y);
    context.drawImage(glCanvas,0,0,scene.width,scene.height,0,0,scene.width,scene.height);
    if (!state.ready) showCanvas(state);
  }
  function endIntro(state, skipped) {
    if (!state.intro) return;
    state.intro = null;
    if (!states.some(item => item.intro)) root.classList.remove('cover-intro');
    state.root.dispatchEvent(new CustomEvent('pixel-intro-end',{detail:{skipped}}));
  }
  function tick(now) {
    raf = 0;
    if (!canRun()) return;
    for (const state of states) {
      if (!state.visible || !state.scene || state.failed ||
          (state.kind === 'page' && (webglFailed || lost))) continue;
      try {
        paintState(state,now);
      } catch (error) {
        if (state.kind === 'page') failWebGL(error);
        else {
          state.failed = true;
          showFallback(state);
          console.warn('AceMedia Host pixel icon fallback (' + state.name + ').', error);
        }
      }
    }
    schedule();
  }
  async function load(state) {
    if ((state.kind === 'page' && webglFailed) || state.loading ||
        state.failed || state.scene || motionPreference.matches) return;
    state.loading = true;
    try {
      let raw;
      if (state.kind === 'icon') {
        if (!iconManifests.has(state.atlas)) {
          iconManifests.set(state.atlas, fetch(state.atlas,{credentials:'same-origin'})
            .then(response => {
              if (!response.ok) throw new Error('Icon scene request failed.');
              return response.json();
            }));
        }
        const manifest = await iconManifests.get(state.atlas);
        raw = (manifest.scenes || manifest)[state.name];
      } else {
        // Check the renderer before fetching, so a software-only device shows
        // its poster at once instead of after the scene download.
        try {
          ensureEngine();
        } catch (error) {
          failWebGL(error);
          return;
        }
        const response = await fetch(SCENE_BASE +
          encodeURIComponent(state.name) + '.scene.json?v=' + SCENE_VERSION,
          {credentials:'same-origin'});
        if (!response.ok) throw new Error('Page scene request failed (' + response.status + ').');
        raw = await response.json();
      }
      if (!state.root.isConnected || motionPreference.matches) return;
      state.scene = prepareScene(raw, state.kind === 'page' ? COVER_MARGIN : 0);
      if (state.kind === 'page' && state.intro) state.intro.pending = true;
      state.canvas.width = state.scene.width;
      state.canvas.height = state.scene.height;
      if (state.scene.pad) {
        // Grow the canvas over the margin so the art itself lines up exactly.
        const {pad, artW, artH} = state.scene;
        Object.assign(state.canvas.style, {inset:'auto', left:(-pad / artW * 100) + '%',
          top:(-pad / artH * 100) + '%', width:((artW + pad * 2) / artW * 100) + '%',
          height:((artH + pad * 2) / artH * 100) + '%'});
      }
      // Rest just above the status ring, so a still cover casts down and left
      // like the homepage instead of fringing every edge of a compact scene.
      state.light.x = state.light.targetX = artX(state.scene, 0.72);
      state.light.y = state.light.targetY = artY(state.scene, 0.02);
      state.started = performance.now();
      state.elapsedVisible = 0;
      state.visibleSince = state.kind === 'icon' && state.visible &&
        !document.hidden && !motionPreference.matches ? state.started : null;
      state.lastDraw = 0;
      if (state.kind === 'page') {
        ensureEngine();
        // WebGL compiled: the head script's safety timer can stand down.
        root.dataset.coverIntro = 'armed';
      }
      schedule();
    } catch (error) {
      if (state.kind === 'page' && state.scene && !engine) {
        failWebGL(error);
      } else {
        state.failed = true;
        showFallback(state);
        console.warn('AceMedia Host pixel scene fallback (' + state.name + ').', error);
      }
    } finally {
      state.loading = false;
    }
  }
  function onVisibility(entries) {
    for (const entry of entries) {
      const state = states.find(item => item.root === entry.target);
      if (!state) continue;
      setVisible(state, entry.isIntersecting && entry.intersectionRatio > 0);
      if (state.visible && bootReady) load(state);
    }
    if (!canRun()) stopLoop();
    else schedule();
  }
  function setVisible(state, visible) {
    if (state.visible === visible) return;
    const now = performance.now();
    if (state.kind === 'icon') {
      if (state.visibleSince !== null) state.elapsedVisible += now - state.visibleSince;
      state.visibleSince = visible && !document.hidden && !motionPreference.matches ? now : null;
    }
    state.visible = visible;
    // Scrolled away mid build-up: finish it, so the cover's cables (and
    // anything that continues them down the page) do not wait for a return.
    if (state.kind === 'page' && !visible && state.intro) endIntro(state, true);
  }
  if ('IntersectionObserver' in window) {
    // Covers may fetch just before entering view; icon motion must start only
    // when actual icon pixels intersect the viewport.
    coverObserver = new IntersectionObserver(onVisibility,{rootMargin:'120px',threshold:0});
    iconObserver = new IntersectionObserver(onVisibility,{rootMargin:'0px',threshold:0});
    for (const state of states) {
      (state.kind === 'icon' ? iconObserver : coverObserver).observe(state.root);
    }
  } else {
    // The static SVG remains useful on older browsers. If they lack an
    // observer, check geometry on scroll rather than animating all icons.
    const updateFallbackVisibility = () => {
      fallbackVisibilityQueued = false;
      for (const state of states) {
        const bounds = state.root.getBoundingClientRect();
        const margin = state.kind === 'page' ? 120 : 0;
        setVisible(state, bounds.width > 0 && bounds.height > 0 &&
          bounds.bottom > -margin && bounds.top < innerHeight + margin &&
          bounds.right > -margin && bounds.left < innerWidth + margin);
        if (state.visible && bootReady) load(state);
      }
      if (!canRun()) stopLoop();
      else schedule();
    };
    const queueFallbackVisibility = () => {
      if (fallbackVisibilityQueued) return;
      fallbackVisibilityQueued = true;
      requestAnimationFrame(updateFallbackVisibility);
    };
    window.addEventListener('scroll',queueFallbackVisibility,{passive:true});
    window.addEventListener('resize',queueFallbackVisibility,{passive:true});
    queueFallbackVisibility();
  }
  function resetLight() {
    for (const state of states) {
      if (state.kind !== 'page' || !state.scene) continue;
      state.light.targetX = artX(state.scene, 0.72);
      state.light.targetY = artY(state.scene, 0.02);
    }
  }
  function onPointerMove(event) {
    if (!finePointer.matches || motionPreference.matches || event.pointerType === 'touch') return;
    for (const state of states) {
      if (state.kind !== 'page' || !state.visible || !state.scene) continue;
      const bounds = state.canvas.getBoundingClientRect();
      if (!bounds.width || !bounds.height) continue;
      const cover = state.kind === 'page' ? (state.root.closest('.page-hero, .host-cta') || state.root) : state.root;
      const active = cover.getBoundingClientRect();
      const inside = event.clientY >= active.top && event.clientY <= active.bottom &&
        (state.kind === 'page' || (event.clientX >= active.left && event.clientX <= active.right));
      state.light.targetX = inside
        ? (event.clientX-bounds.left)/bounds.width*state.scene.width
        : artX(state.scene, 0.72);
      state.light.targetY = inside
        ? (event.clientY-bounds.top)/bounds.height*state.scene.height
        : artY(state.scene, 0.02);
    }
  }
  document.addEventListener('pointermove',onPointerMove,{passive:true});
  // On a scroll-scene page the cover's light sinks and swings left as the
  // reader moves down, so the cover answers the page rather than the cursor.
  if (document.querySelector('main[data-scroll-scene]')) {
    window.addEventListener('scroll',() => {
      if (motionPreference.matches) return;
      for (const state of states) {
        if (state.kind !== 'page' || !state.scene || !state.visible) continue;
        const hero = state.root.closest('.page-hero') || state.root;
        const bounds = hero.getBoundingClientRect();
        const progress = Math.max(0, Math.min(1, -bounds.top / Math.max(1, bounds.height)));
        state.light.targetX = artX(state.scene, 0.72 - 0.5 * progress);
        state.light.targetY = artY(state.scene, 0.02 + 1.1 * progress);
      }
      schedule();
    },{passive:true});
  }
  window.addEventListener('blur',resetLight);
  document.addEventListener('pointerleave',resetLight);
  document.addEventListener('visibilitychange',() => {
    const now = performance.now();
    for (const state of states) {
      if (state.kind !== 'icon' || !state.visible) continue;
      if (document.hidden && state.visibleSince !== null) {
        state.elapsedVisible += now - state.visibleSince;
        state.visibleSince = null;
      } else if (!document.hidden && !motionPreference.matches) {
        state.visibleSince = now;
      }
    }
    if (document.hidden) { stopLoop(); resetLight(); }
    else schedule();
  });
  motionPreference.addEventListener('change',() => {
    if (motionPreference.matches) {
      const now = performance.now();
      for (const state of states) {
        if (state.kind === 'icon' && state.visibleSince !== null) {
          state.elapsedVisible += now - state.visibleSince;
          state.visibleSince = null;
        }
      }
      stopLoop();
      for (const state of states) showFallback(state);
    } else {
      const now = performance.now();
      for (const state of states) {
        if (state.kind === 'icon' && state.visible && !document.hidden) state.visibleSince = now;
      }
      for (const state of states) if (state.visible && bootReady) load(state);
      schedule();
    }
  });
  finePointer.addEventListener('change',() => {
    if (!finePointer.matches) resetLight();
  });
  window.addEventListener('pagehide',event => {
    stopLoop();
    const now = performance.now();
    for (const state of states) {
      if (state.kind === 'icon' && state.visibleSince !== null) {
        state.elapsedVisible += now - state.visibleSince;
        state.visibleSince = null;
      }
    }
    if (event.persisted) return;
    if (coverObserver) coverObserver.disconnect();
    if (iconObserver) iconObserver.disconnect();
    if (engine && !lost) engine.dispose();
  });
  window.addEventListener('pageshow',() => {
    const now = performance.now();
    for (const state of states) {
      if (state.kind === 'icon' && state.visible && state.visibleSince === null &&
          !document.hidden && !motionPreference.matches) state.visibleSince = now;
    }
    schedule();
  });
  // The pixel SVGs are the first paint. Wait until the page has settled before
  // compiling WebGL so the illustration cannot compete with reading and LCP.
  function boot() {
    if (bootReady) return;
    if (document.hidden) {
      document.addEventListener('visibilitychange',boot,{once:true});
      return;
    }
    bootReady = true;
    for (const state of states) if (state.visible) load(state);
  }
  function bootWhenSettled() {
    setTimeout(() => {
      if ('requestIdleCallback' in window) {
        requestIdleCallback(boot,{timeout:2400});
      } else {
        boot();
      }
    }, 1600);
  }
  if (root.classList.contains('cover-intro')) boot();
  else if (document.readyState === 'complete') bootWhenSettled();
  else window.addEventListener('load',bootWhenSettled,{once:true});
})();
