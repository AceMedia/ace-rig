/* The arcade build-up shared by the homepage and subpage covers: a CRT
   flash, a deck that slams up, objects that drop or swing in through
   scanlines, badges that spring up, sparks, dust, shake and a glint, while
   the light orbits. Renderers supply object bounds and draw each layer with
   the pose returned here; every offset is a whole cell. */
window.AcePixelIntro = (() => {
  'use strict';

  const FRAMES = 88;

  function easeOutBack(t) {
    const c = 2.2, u = t - 1;
    return 1 + (c + 1) * u * u * u + c * u * u;
  }
  function easeOutBounce(t) {
    const n = 7.5625, d = 2.75;
    if (t < 1 / d) return n * t * t;
    if (t < 2 / d) return n * (t -= 1.5 / d) * t + 0.75;
    if (t < 2.5 / d) return n * (t -= 2.25 / d) * t + 0.9375;
    return n * (t -= 2.625 / d) * t + 0.984375;
  }

  // units: [{id, kind, x, y, r, b}] in cells. Kinds: deck, object, ring,
  // badge, cable, spark, backdrop. Timings are written onto each unit.
  function plan(list, W, H) {
    const objects = list.filter(unit => unit.kind === 'object' || unit.kind === 'ring');
    const largest = objects.reduce((best, unit) =>
      !best || (unit.r - unit.x) * (unit.b - unit.y) > (best.r - best.x) * (best.b - best.y) ? unit : best, null);
    const gap = Math.max(3, Math.min(6, Math.floor(42 / Math.max(1, objects.length))));
    let badge = 0, spark = 0;
    objects.forEach((unit, order) => {
      const centre = (unit.x + unit.r) / 2;
      unit.start = 12 + order * gap;
      unit.length = 20;
      // Alternate drops from the sky with swings in from the nearer side.
      if (order % 3 === 1) {
        unit.from = {x:centre < W / 2 ? -unit.r - 2 : W - unit.x + 2, y:0};
        unit.ease = easeOutBack;
      } else {
        unit.from = {x:0, y:-unit.b - 2};
        unit.ease = easeOutBounce;
      }
      unit.shake = unit === largest;
    });
    const settled = objects.length ? 12 + (objects.length - 1) * gap + 20 : 20;
    for (const unit of list) {
      if (unit.kind === 'deck') {
        Object.assign(unit,{start:2,length:16,from:{x:0,y:H - unit.y + 2},ease:easeOutBounce,shake:true});
      } else if (unit.kind === 'backdrop') {
        Object.assign(unit,{start:6,length:14,fade:true});
      } else if (unit.kind === 'cable') {
        Object.assign(unit,{start:20,length:24,wipe:true});
      } else if (unit.kind === 'badge') {
        Object.assign(unit,{start:Math.min(56, settled - 8) + badge++ * 4,length:14,
          from:{x:0,y:H - unit.y + 2},ease:easeOutBack,dust:true});
      } else if (unit.kind === 'spark') {
        Object.assign(unit,{start:58 + (spark++ % 5) * 3,length:9,blink:true});
      }
      if (unit.start === undefined) Object.assign(unit,{start:30,length:12,fade:true});
      unit.iris = false;
      unit.dust = unit.dust || unit.ease === easeOutBounce;
      // The first frame where an object touches down, for dust and shake.
      unit.land = unit.ease === easeOutBounce ? unit.start + Math.round(unit.length * 0.36)
        : unit.ease ? unit.start + Math.round(unit.length * 0.55) : -1;
    }
    return list;
  }

  // null means "not yet visible". Otherwise: offset, alpha and an optional
  // clip (wipe rectangle, square iris or alternate scanlines).
  function pose(unit, frame) {
    if (frame < unit.start) return null;
    const t = Math.min(1, (frame - unit.start) / unit.length);
    const result = {dx:0,dy:0,alpha:1};
    if (unit.ease) {
      const k = 1 - unit.ease(t);
      result.dx = Math.round(unit.from.x * k);
      result.dy = Math.round(unit.from.y * k);
    }
    if (unit.fade) result.alpha = Math.round(t * 4) / 4;
    if (unit.blink) result.alpha = t >= 1 || (frame - unit.start) % 3 !== 2 ? 1 : 0;
    // Moving objects materialise through alternate scanlines, then go solid.
    if (unit.ease && t < 0.35 && unit.kind !== 'deck') result.interlace = frame & 1;
    if (unit.wipe) {
      result.wipe = {x:unit.x,y:unit.y,w:Math.ceil((unit.r - unit.x) * t),h:Math.ceil((unit.b - unit.y) * t)};
    }
    if (unit.iris) {
      const half = Math.ceil(Math.max(unit.r - unit.x, unit.b - unit.y) * Math.min(1, t * 1.6) / 2);
      result.iris = {x:(unit.x + unit.r) / 2 - half,y:(unit.y + unit.b) / 2 - half,w:half * 2,h:half * 2};
    }
    return result;
  }

  // Adds the pose's clip to the current path; returns true when it clipped.
  function clip(ctx, result, W, H) {
    if (result.wipe) {
      ctx.rect(result.wipe.x,result.wipe.y,result.wipe.w,result.wipe.h);
      return true;
    }
    if (result.iris) {
      ctx.rect(result.iris.x + result.dx,result.iris.y + result.dy,result.iris.w,result.iris.h);
      return true;
    }
    if (result.interlace !== undefined) {
      for (let y = result.interlace; y < H; y += 2) ctx.rect(0,y,W,1);
      return true;
    }
    return false;
  }

  function shake(units, frame) {
    let x = 0, y = 0;
    for (const unit of units) {
      if (!unit.shake || unit.land < 0) continue;
      const since = frame - unit.land;
      if (since >= 0 && since < 5) {
        y += [1,-1,1,-1,0][since];
        x += [0,1,-1,0,0][since];
      }
    }
    return {x, y};
  }

  // Dust, the CRT power-on and the closing glint, painted on the colour layer.
  function decorate(colour, units, frame, W, H, offset, area = {x:0,y:0,w:W,h:H}) {
    const dust = ['#ffd361','#46bde6','#f4f8f5','#f3a320'];
    for (const unit of units) {
      if (!unit.dust || unit.land < 0) continue;
      const since = frame - unit.land;
      if (since < 0 || since > 11) continue;
      colour.globalAlpha = Math.round((1 - since / 12) * 4) / 4;
      for (let i = 0; i < 8; i++) {
        const side = i % 2 ? 1 : -1;
        const lift = [1.6, 1.6, 0.9, 0.9, 0.4, 0.4, 2.2, 2.2][i];
        const spread = [1, 1, 1.6, 1.6, 2.2, 2.2, 0.5, 0.5][i];
        const x = (side < 0 ? unit.x : unit.r - 1) + side * Math.round(since * spread);
        const y = unit.b - 1 - Math.round(since * lift) + Math.round(since * since / 9);
        colour.fillStyle = dust[(Math.abs(unit.id) + i) & 3];
        colour.fillRect(x + offset.x,y + offset.y,1,1);
      }
      colour.globalAlpha = 1;
    }
    // The CRT power-on stays inside the cover's own area.
    const {x:ax, y:ay, w:aw, h:ah} = area;
    if (frame < 5) {
      const width = Math.min(aw, Math.ceil(aw * (frame + 1) / 4));
      colour.fillStyle = '#46bde6';
      colour.fillRect(ax + Math.floor((aw - width) / 2),ay + Math.floor(ah / 2) - 1,width,3);
      colour.fillStyle = '#ffffff';
      colour.fillRect(ax + Math.floor((aw - width) / 2),ay + Math.floor(ah / 2),width,1);
    } else if (frame < 11) {
      const half = Math.ceil(ah / 2 * (frame - 4) / 3);
      colour.globalAlpha = [0.5, 0.35, 0.25, 0.15, 0.1, 0.05][frame - 5];
      colour.fillStyle = '#9fe4fb';
      colour.fillRect(ax,ay + Math.max(0,Math.floor(ah / 2) - half),aw,Math.min(ah,half * 2));
      colour.globalAlpha = 1;
    }
    if (frame >= 66 && frame < 84) {
      const sweep = Math.round((frame - 66) / 16 * (W + H)) - H;
      colour.save();
      colour.globalCompositeOperation = 'source-atop';
      for (const [shift, width, alpha] of [[0, 4, 0.6], [-7, 2, 0.35]]) {
        colour.fillStyle = 'rgba(255,255,255,' + alpha + ')';
        for (let y = 0; y < H; y++) colour.fillRect(sweep + shift + Math.floor((H - y) / 2),y,width,1);
      }
      colour.restore();
    }
  }

  // Two fast orbits of the light, then a glide to its resting place.
  function light(frame, W, H, restX, restY) {
    const t = frame / FRAMES;
    const angle = -Math.PI / 2 + t * Math.PI * 4;
    const ox = W / 2 + Math.cos(angle) * W * 0.6;
    const oy = H / 2 + Math.sin(angle) * H * 0.6;
    const blend = t < 0.7 ? 0 : Math.min(1, (t - 0.7) / 0.3);
    return {x:ox + (restX - ox) * blend, y:oy + (restY - oy) * blend};
  }

  // Covers build themselves in on every load and refresh, so there is
  // nothing to remember; kept so existing callers need no change.
  function remember() {}

  return {FRAMES, plan, pose, clip, shake, decorate, light, remember};
})();
