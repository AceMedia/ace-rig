// The colour picker, for every page that needs a colour.
//
//   ColourPicker.field({ label, value, onchange, ... })   a control for a settings row
//   ColourPicker.open({ label, value, anchor, onchange, ... })   only the picker
//
// A value is "#rrggbb", "#rrggbbaa" when it is see-through, { angle, stops: [{ at, colour }] }
// for a gradient, or one of the words a field offers. src-tauri/src/colour.rs reads the same.
//
// Options of both:
//   label      what the colour is for
//   value      what it is now, a colour or gradient for open()
//   back       of open(): what Cancel goes back to, when that is not the value
//   k          a name of its own on the page (data-k), so the focus finds its way back
//   anchor     of open(): the element to open beside
//   alpha      true: opacity can be chosen. 0 means there is nothing there
//   gradient   true: a gradient can be chosen
//   clear      what 0% opacity means here, such as "No border"
//   live       false: only tell onchange at the end, for changes that are slow or seen everywhere
//   oninput    each step while choosing, for a preview
//   onchange   the value to keep. After Cancel it gets the first value again
// Of a field as well: words [{ value, label }], start (the first own colour), off.
const Colours = (() => {
  const C = typeof PanelColours === 'object' ? PanelColours : require('./look.js');
  const two = (n) => Math.round(Math.min(255, Math.max(0, n))).toString(16).padStart(2, '0');
  // [r, g, b, a], each 0 to 255, from what someone may type or paste. Null when it is no colour.
  function parse(text) {
    const t = String(text ?? '').trim().toLowerCase(), h = /^#?([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/.exec(t)?.[1];
    if (h) {
      const full = h.length < 6 ? [...h].map((c) => c + c).join('') : h;
      return [0, 2, 4, 6].map((i) => (i < full.length ? parseInt(full.slice(i, i + 2), 16) : 255));
    }
    const m = /^(?:rgba?\()?\s*(\d{1,3})[\s,]+(\d{1,3})[\s,]+(\d{1,3})(?:[\s,/]+(\d*\.?\d+)(%?))?\s*\)?$/.exec(t);
    if (!m) return null;
    const c = m.slice(1, 4).map(Number), a = m[4] == null ? 255 : Math.round(Number(m[4]) * (m[5] ? 2.55 : 255));
    return c.some((v) => v > 255) || a > 255 ? null : [...c, a];
  }
  const write = ([r, g, b, a = 255]) => '#' + two(r) + two(g) + two(b) + (a >= 255 ? '' : two(a));
  const isColour = (v) => typeof v === 'string' && /^#([0-9a-f]{6}|[0-9a-f]{8})$/i.test(v);
  const isGradient = (v) => !!v && Array.isArray(v.stops) && v.stops.length >= 2 && v.stops.every((s) => isColour(s.colour));
  const isOwn = (v) => isColour(v) || isGradient(v);
  function toHsv([r, g, b]) {
    const max = Math.max(r, g, b), d = max - Math.min(r, g, b);
    const h = !d ? 0 : max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4;
    return [h * 60, max ? d / max : 0, max / 255];
  }
  function fromHsv(h, s, v) {
    const f = (n) => { const k = (n + h / 60) % 6; return 255 * (v - v * s * Math.max(0, Math.min(k, 4 - k, 1))); };
    return [f(5), f(3), f(1)].map(Math.round);
  }
  const sorted = (stops) => [...stops].sort((a, b) => a.at - b.at);
  // The colour of a gradient `at` percent of the way.
  function along(stops, at) {
    const l = sorted(stops), n = l.findIndex((s) => s.at >= at);
    if (n <= 0) return parse(l[n < 0 ? l.length - 1 : 0].colour);
    const a = l[n - 1], b = l[n], part = (at - a.at) / Math.max(0.001, b.at - a.at), from = parse(a.colour), to = parse(b.colour);
    return from.map((v, i) => Math.round(v + (to[i] - v) * part));
  }
  // Where a new stop goes: the middle of the widest gap.
  function gap(stops) {
    const at = [0, ...sorted(stops).map((s) => s.at), 100];
    let best = 0;
    for (let i = 1; i < at.length - 1; i++) if (at[i + 1] - at[i] > at[best + 1] - at[best]) best = i;
    return Math.round((at[best] + at[best + 1]) / 2);
  }
  const css = (v) => (isGradient(v) ? `linear-gradient(${v.angle || 0}deg, ${sorted(v.stops).map((s) => `${s.colour} ${s.at}%`).join(', ')})` : isColour(v) ? v : 'transparent');
  const shows = (v) => (isGradient(v) ? v.stops.map((s) => s.colour) : [v]).some((c) => isColour(c) && parse(c)[3] > 0);
  // Black or white, whichever can be read better on all of it, whatever is behind, and the
  // contrast at the worst place.
  function ink(v) {
    const all = isGradient(v) ? Array.from({ length: 33 }, (_, i) => along(v.stops, i * 100 / 32)) : [parse(v) || [0, 0, 0, 0]];
    const backs = all.flatMap((c) => [[0, 0, 0], [255, 255, 255]].map((b) => C.over(c.slice(0, 3), b, c[3] / 255)));
    const worst = (i) => Math.min(...backs.map((b) => C.contrast(i, b))), white = worst([255, 255, 255]), black = worst([0, 0, 0]);
    return white >= black ? { colour: '#ffffff', contrast: white } : { colour: '#000000', contrast: black };
  }
  const words = (v) => (isGradient(v) ? 'Gradient, ' + sorted(v.stops).map((s) => s.colour).join(' to ') : isColour(v) ? v : 'None');
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const SETS = [
    ['Ace', ['#ff4fd8', '#ff8de6', '#ffc23d', '#f39510', '#4fdc7a', '#2ae8ff', '#1a1b1e', '#eeeef0']],
    ['Bright', ['#ff3b30', '#ff9500', '#ffcc00', '#34c759', '#00c7be', '#0a84ff', '#5e5ce6', '#ff2d55']],
    ['Soft', ['#f6b8c8', '#f9d5b0', '#f7eeb0', '#c4e8c2', '#b5e3e8', '#b9d0f5', '#cfc2f0', '#e6c3ea']],
    ['Deep', ['#6b1230', '#7a3b0c', '#5c4a08', '#1c5130', '#0c4f57', '#143c7a', '#35246f', '#54205c']],
    ['Greys', ['#ffffff', '#d6d6db', '#a9aab2', '#7c7d86', '#55565e', '#303136', '#1a1b1e', '#000000']],
  ];
  const GRADIENTS = [['#ff4fd8', '#2ae8ff'], ['#ff9500', '#ff2d55'], ['#5e5ce6', '#ff4fd8'], ['#34c759', '#0a84ff'], ['#ffcc00', '#ff3b30', '#5e5ce6'], ['#303136', '#1a1b1e']]
    .map((l) => ({ angle: 135, stops: l.map((colour, i) => ({ at: Math.round(i * 100 / (l.length - 1)), colour })) }));
  return { parse, write, isColour, isGradient, isOwn, toHsv, fromHsv, sorted, along, gap, css, shows, ink, words, same, SETS, GRADIENTS, MOST_STOPS: 8 };
})();

const ColourPicker = (() => {
  const { parse, write, isColour, isGradient, isOwn, toHsv, fromHsv, sorted, along, gap, css, shows, ink, words, same, SETS, GRADIENTS, MOST_STOPS } = Colours;
  let kept = { saved: [], recent: [] }, close = null;
  const take = (k) => { if (k?.saved) kept = k; };
  const layer = (v) => (isGradient(v) ? css(v) : `linear-gradient(${css(v)}, ${css(v)})`);
  const paint = (n, v) => { n.style.setProperty('--fill', layer(v)); return n; };
  const chip = (v) => paint(el('i', { class: 'cp-chip', 'aria-hidden': 'true' }), v);

  function open(o) {
    close?.();
    const first = o.value, back = 'back' in o ? o.back : first;
    let gradient = !!o.gradient && isGradient(first), angle = gradient ? first.angle || 0 : 135;
    let stops = gradient ? sorted(first.stops).map((s) => ({ ...s })) : [{ at: 0, colour: isColour(first) ? first : isGradient(first) ? first.stops[0].colour : '#ff4fd8' }];
    let on = stops[0], h = 0, s = 0, v = 0, a = 255, timer = 0, told = back;
    // Hue and saturation are remembered, since grey and black have none to go back to.
    const load = () => {
      const c = parse(on.colour), n = toHsv(c);
      if (n[1] > 0 && n[2] > 0) h = n[0];
      if (n[2] > 0) s = n[1];
      v = n[2]; a = o.alpha ? c[3] : 255;
    };
    load();
    const value = () => (gradient ? { angle, stops: sorted(stops).map((x) => ({ at: x.at, colour: x.colour })) } : on.colour);

    const tell = () => { clearTimeout(timer); const now = value(); if (same(now, told)) return; told = now; o.onchange?.(now); };
    // `on` got a new colour, or the gradient a new shape.
    function changed(from) {
      draw(from);
      o.oninput?.(value());
      clearTimeout(timer);
      if (o.live !== false) timer = setTimeout(tell, 250);
    }
    const put = (from) => { on.colour = write([...fromHsv(h, s, v), a]); changed(from); };
    const choose = (c) => { on.colour = write([...c.slice(0, 3), o.alpha ? c[3] : 255]); load(); changed(); };

    // ----- the parts -----
    const says = el('p', { class: 'cp-says', role: 'status' });
    const spot = el('i', { class: 'cp-spot', 'aria-hidden': 'true' });
    const area = el('div', { class: 'cp-area', role: 'slider', tabindex: 0, 'aria-label': 'Saturation and brightness', 'aria-roledescription': 'two-way slider', 'aria-valuemin': 0, 'aria-valuemax': 100 }, spot);
    const clamp = (n) => Math.min(1, Math.max(0, n));
    area.onpointerdown = (e) => {
      if (e.button) return;
      e.preventDefault(); area.focus(); area.setPointerCapture(e.pointerId);
      const move = (ev) => { const r = area.getBoundingClientRect(); s = clamp((ev.clientX - r.left) / r.width); v = 1 - clamp((ev.clientY - r.top) / r.height); put(); };
      move(e);
      area.onpointermove = move;
      area.onlostpointercapture = () => { area.onpointermove = null; };
    };
    area.onkeydown = (e) => {
      const by = e.shiftKey ? 0.1 : 0.01, d = { ArrowLeft: [-by, 0], ArrowRight: [by, 0], ArrowUp: [0, by], ArrowDown: [0, -by], PageUp: [0, 0.1], PageDown: [0, -0.1], Home: [-1, 0], End: [1, 0] }[e.key];
      if (!d) return;
      e.preventDefault(); s = clamp(s + d[0]); v = clamp(v + d[1]); put();
    };
    const slider = (cls, label, max, set) => { const i = el('input', { type: 'range', class: 'cp-slide ' + cls, min: 0, max, step: 1, 'aria-label': label }); i.oninput = () => set(Number(i.value)); return i; };
    const hue = slider('hue', 'Hue', 359, (n) => { h = n; put(hue); });
    const opacity = o.alpha ? slider('alpha', 'Opacity', 100, (n) => { a = Math.round(n * 2.55); put(opacity); }) : null;

    const text = el('input', { type: 'text', class: 'cp-text', 'aria-label': 'Colour as hex', spellcheck: 'false', autocomplete: 'off' });
    text.oninput = () => { const c = parse(text.value); text.setAttribute('aria-invalid', String(!c)); if (!c) return; if (!o.alpha || !/^#?([0-9a-f]{4}|[0-9a-f]{8})$|[/%]/i.test(text.value.trim())) c[3] = a; on.colour = write(c); load(); changed(text); };
    text.onblur = () => draw();
    const number = (label, max, get, set) => {
      const i = el('input', { type: 'number', min: 0, max, step: 1, 'aria-label': label });
      i.oninput = () => { const n = Number(i.value); if (i.value === '' || !(n >= 0 && n <= max)) return; set(Math.round(n)); changed(i); };
      i.onblur = () => draw();
      i.show = () => { i.value = get(); };
      return i;
    };
    const rgb = ['Red', 'Green', 'Blue'].map((label, n) => number(label, 255, () => parse(on.colour)[n], (x) => { const c = parse(on.colour); c[n] = x; on.colour = write([...c.slice(0, 3), a]); load(); }));
    const percent = o.alpha ? number('Opacity in percent', 100, () => Math.round(a / 2.55), (x) => { a = Math.round(x * 2.55); on.colour = write([...parse(on.colour).slice(0, 3), a]); }) : null;
    const cell = (label, i) => el('label', {}, i, el('span', { 'aria-hidden': 'true' }, label));

    const dropper = key('Pick from the screen', async () => {
      dropper.disabled = true;
      says.textContent = 'Point at a colour and press. Arrow keys move the pointer, Enter picks, Escape cancels.';
      try { const c = await invoke('colour_pick'); if (c && box.isConnected) choose([...parse(c).slice(0, 3), a || 255]); }
      catch (e) { problem = isGone(e) ? 'Picking from the screen needs a newer version of Ace Rig.' : String(e?.message ?? e); }
      dropper.disabled = false; draw(); dropper.focus(); problem = '';
    }, 'btn-ghost');
    let problem = '';
    const isGone = (e) => /command \S+ not (found|allowed)/i.test(String(e?.message ?? e));

    // ----- one colour or a gradient -----
    const mode = (label, to) => { const b = key(label, () => { if (gradient === to) return; setMode(to); changed(); place(); }); b.show = () => b.setAttribute('aria-pressed', String(gradient === to)); return b; };
    const modes = o.gradient ? [mode('One colour', false), mode('Gradient', true)] : [];
    function setMode(to) {
      gradient = to;
      if (to && stops.length < 2) stops = [{ at: 0, colour: on.colour }, { at: 100, colour: write([...fromHsv((h + 60) % 360, Math.max(s, 0.5), Math.max(v, 0.6)), a]) }];
      on = to ? stops.find((x) => x === on) || stops[0] : on;
      load();
    }
    const rail = el('div', { class: 'cp-rail', role: 'group', 'aria-label': 'Colours of the gradient' });
    const turn = el('input', { type: 'range', class: 'cp-slide', min: 0, max: 359, step: 1, 'aria-label': 'Angle' }), turned = el('b');
    turn.oninput = () => { angle = Number(turn.value); changed(turn); };
    const add = key('Add a colour', () => { const at = gap(stops); on = { at, colour: write(along(stops, at)) }; stops.push(on); load(); changed(); focusStop(); }, 'btn-ghost');
    const drop = key('Remove it', () => remove(), 'btn-ghost');
    const remove = () => { if (stops.length < 3) return; const l = sorted(stops), n = l.indexOf(on); stops = l.filter((x) => x !== on); on = stops[Math.min(n, stops.length - 1)]; load(); changed(); focusStop(); };
    const focusStop = () => $('[aria-current="true"]', rail)?.focus();
    const shape = o.gradient ? el('div', { class: 'cp-shape' }, rail, el('label', { class: 'cp-turn' }, el('span', {}, 'Angle'), turn, turned), el('div', { class: 'actions' }, cassette(drop, add))) : null;
    const knobs = new Map();
    function drawRail() {
      for (const [x, n] of knobs) if (!stops.includes(x)) { n.remove(); knobs.delete(x); }
      paint(rail, { angle: 90, stops });
      const order = sorted(stops);
      for (const x of stops) {
        if (!knobs.has(x)) {
          const n = el('button', { type: 'button', class: 'cp-stop', role: 'slider', 'aria-valuemin': 0, 'aria-valuemax': 100 });
          n.onfocus = () => { if (on !== x) { on = x; load(); draw(); } };
          n.onkeydown = (e) => {
            const by = { ArrowLeft: -1, ArrowDown: -1, ArrowRight: 1, ArrowUp: 1, PageUp: 10, PageDown: -10 }[e.key];
            if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); remove(); return; }
            if (!by) return;
            e.preventDefault(); x.at = Math.min(100, Math.max(0, x.at + by * (e.shiftKey ? 10 : 1))); changed();
          };
          n.onpointerdown = (e) => {
            e.preventDefault(); n.focus(); n.setPointerCapture(e.pointerId);
            n.onpointermove = (ev) => { const r = rail.getBoundingClientRect(); x.at = Math.round(clamp((ev.clientX - r.left) / r.width) * 100); changed(); };
            n.onlostpointercapture = () => { n.onpointermove = null; };
          };
          knobs.set(x, n); rail.append(n);
        }
        const n = knobs.get(x);
        n.style.left = x.at + '%'; paint(n, x.colour);
        n.setAttribute('aria-label', `Colour ${order.indexOf(x) + 1} of ${stops.length}`);
        n.setAttribute('aria-valuenow', x.at); n.setAttribute('aria-valuetext', `${x.colour} at ${x.at}%`);
        n.setAttribute('aria-current', String(x === on));
      }
    }

    // ----- kept colours -----
    const lists = el('div', { class: 'cp-lists' });
    const useKept = (c) => {
      if (isGradient(c)) { gradient = true; angle = c.angle || 0; stops = c.stops.map((x) => ({ ...x })); on = stops[0]; load(); changed(); place(); }
      else choose(parse(c));
    };
    const fits = (c) => isColour(c) || (o.gradient && isGradient(c));
    function row(label, list) {
      const all = list.filter(fits);
      if (!all.length) return null;
      return el('div', { class: 'cp-row', role: 'group', 'aria-label': label }, el('span', {}, label), el('div', {}, all.map((c) => paint(el('button', { type: 'button', class: 'cp-swatch', title: words(c), 'aria-label': words(c), onclick: () => useKept(c) }), c))));
    }
    const set = el('select', { class: 'cp-set', 'aria-label': 'Ready-made colours' }, SETS.map(([name]) => el('option', {}, name)), o.gradient ? el('option', {}, 'Gradients') : null);
    set.onchange = () => drawLists();
    function drawLists() {
      const ready = set.value === 'Gradients' ? GRADIENTS : SETS.find(([n]) => n === set.value)[1];
      const r = row(set.value, ready);
      r.firstChild.replaceWith(set);
      lists.replaceChildren(...[row('Saved', kept.saved), row('Recent', kept.recent), r].filter(Boolean));
    }
    const isSaved = () => kept.saved.some((c) => same(c, value()));
    const save = key('Save colour', async () => {
      const now = value(), list = isSaved() ? kept.saved.filter((c) => !same(c, now)) : [...kept.saved, now];
      try { take(await invoke('colours_save', { saved: list })); drawLists(); }
      catch (e) { problem = isGone(e) ? 'Saving colours needs a newer version of Ace Rig.' : String(e?.message ?? e); }
      draw(); problem = '';
    }, 'btn-ghost');
    let saveWords = 'Save colour';

    const sample = el('div', { class: 'cp-sample' }, el('span', {}, 'Text on it'));
    const done = key('Done', () => finish(true)), cancel = key('Cancel', () => finish(false), 'btn-ghost');
    const box = el('dialog', { class: 'cp ace-controls', 'aria-label': o.label },
      el('div', { class: 'cp-head' }, el('b', {}, o.label), modes.length ? el('div', { class: 'chooser' }, cassette(modes)) : null),
      shape, area,
      el('div', { class: 'cp-slides' }, hue, opacity),
      el('div', { class: 'cp-numbers' }, cell('Hex', text), rgb.map((i, n) => cell('RGB'[n], i)), percent ? cell('Opacity %', percent) : null),
      sample, says,
      el('div', { class: 'actions' }, cassette(dropper, save)), lists,
      el('div', { class: 'actions cp-end' }, cassette(cancel, done)));

    // `from` is what is being used now, which must not be written to under the user's hands.
    function draw(from) {
      const now = value(), c = parse(on.colour), solid = write(c.slice(0, 3)), t = ink(now);
      box.style.setProperty('--hue', `hsl(${h} 100% 50%)`); box.style.setProperty('--solid', solid);
      spot.style.left = s * 100 + '%'; spot.style.top = (1 - v) * 100 + '%';
      area.setAttribute('aria-valuenow', Math.round(s * 100));
      area.setAttribute('aria-valuetext', `Saturation ${Math.round(s * 100)}%, brightness ${Math.round(v * 100)}%, ${on.colour}`);
      if (from !== hue) hue.value = h;
      hue.setAttribute('aria-valuetext', Math.round(h) + ' degrees');
      if (opacity) { if (from !== opacity) opacity.value = Math.round(a / 2.55); opacity.setAttribute('aria-valuetext', Math.round(a / 2.55) + '%'); }
      if (from !== text) { text.value = on.colour; text.setAttribute('aria-invalid', 'false'); }
      for (const i of [...rgb, percent]) if (i && i !== from) i.show();
      modes.forEach((b) => b.show());
      if (shape) { shape.hidden = !gradient; if (gradient) { drawRail(); turn.value = angle; turned.textContent = angle + '\u00b0'; add.disabled = stops.length >= MOST_STOPS; drop.disabled = stops.length < 3; } }
      paint(sample, now).style.color = t.colour;
      const clear = !shows(now);
      sample.classList.toggle('clear', clear);
      says.textContent = problem || (clear ? (o.clear || 'Nothing is drawn') + ' at 0% opacity.' : t.contrast < 4.5 ? (gradient ? 'Text across all of this can be hard to read.' : 'What is behind may make text on this hard to read.') : `${t.colour === '#ffffff' ? 'White' : 'Black'} text on this is easy to read.`);
      const label = isSaved() ? 'Remove from saved' : 'Save colour';
      if (label !== saveWords) { saveWords = label; ($('.btn-text', save) || save).textContent = label; }
    }

    function finish(yes) {
      if (!box.isConnected) return;
      clearTimeout(timer);
      close = null;
      const end = value();
      if (yes) {
        tell();
        if (!same(end, back)) invoke('colours_used', { value: end }).then(take).catch(() => {});
      } else if (!same(end, back)) {
        o.oninput?.(back);
        if (!same(told, back)) o.onchange?.(back);
      }
      box.close(); box.remove();
      o.onclose?.();
      const to = [o.k + '/own', o.k].map((k) => $(`[data-k="${CSS.escape(k)}"]`)).find((n) => n?.offsetParent) || o.anchor;
      if (to?.isConnected) to.focus({ preventScroll: true });
    }
    close = () => finish(true);
    // Escape, wherever the focus is.
    box.addEventListener('cancel', (e) => { e.preventDefault(); finish(false); });
    box.addEventListener('keydown', (e) => { e.stopPropagation(); if (e.key === 'Enter' && e.target.matches('input')) { e.preventDefault(); finish(true); } });
    // A press beside it means done, as in Windows' own flyouts.
    box.addEventListener('pointerdown', (e) => { if (e.target !== box) return; const r = box.getBoundingClientRect(); if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) finish(true); });

    document.body.append(box);
    drawLists(); draw();
    window.AceControls?.app?.scan(box);
    box.showModal();
    const place = () => {
      const r = o.anchor?.getBoundingClientRect(), W = innerWidth, H = innerHeight, w = box.offsetWidth, t = box.offsetHeight, M = 8;
      if (!r) return;
      box.style.left = Math.max(M, r.left - w - M >= M ? r.left - w - M : Math.min(r.left, W - w - M)) + 'px';
      box.style.top = Math.max(M, Math.min(r.top - 40, H - t - M)) + 'px';
    };
    place();
    area.focus();
    if (gradient) focusStop();
    invoke('colours_kept').then((k) => { take(k); if (box.isConnected) { drawLists(); draw(document.activeElement); place(); } }).catch(() => {});
  }

  function field(o) {
    const list = o.words || [], k = o.k || 'colour/' + o.label;
    let now = o.value;
    const swatch = el('button', { type: 'button', class: 'cp-open', 'data-k': k + '/own', disabled: !!o.off, 'aria-haspopup': 'dialog' }, el('span'));
    const input = list.length ? el('select', { 'data-ace': true, 'aria-label': o.label, 'data-k': k, disabled: !!o.off }, list.map((w) => el('option', { value: w.value }, w.label)), el('option', { value: 'own' }, 'Your own colour')) : null;
    if (input && now == null) input.prepend(el('option', { value: '', disabled: true }, 'Not known'));
    const box = el('div', { class: 'colour-pick' }, swatch, input);
    const show = () => {
      const own = isOwn(now);
      swatch.hidden = !!input && !own;
      swatch.replaceChildren(chip(own ? now : null), input ? '' : el('span', {}, own ? (isGradient(now) ? 'Gradient' : now) : 'Choose a colour'));
      swatch.setAttribute('aria-label', `${o.label}, ${own ? words(now) : 'not set'}. Change the colour`);
      if (input) input.value = own ? 'own' : now ?? '';
    };
    const set = (v) => { now = v; show(); };
    const openIt = () => {
      const before = now, start = isOwn(now) ? now : o.start || '#ff4fd8';
      set(start);
      box.dataset.busy = '1'; // the page waits with redrawing
      open({
        ...o, value: start, back: before, anchor: swatch, k,
        oninput: (v) => { set(v); o.oninput?.(v); },
        onchange: (v) => { set(v); o.onchange?.(v); },
        onclose: () => { delete box.dataset.busy; show(); },
      });
    };
    swatch.onclick = openIt;
    if (input) input.onchange = () => { if (input.value === 'own') openIt(); else { set(input.value); o.onchange?.(now); } };
    show();
    return box;
  }
  return { open, field, chip, kept: () => kept, load: async () => { take(await invoke('colours_kept')); return kept; }, save: async (saved) => { take(await invoke('colours_save', { saved })); return kept; } };
})();
if (typeof module === 'object') module.exports = Colours;