// Draws any setting the core describes as a Control (src-tauri/src/controls.rs): toggle, range,
// choice, colour, hotkey, curve and action. The Graphics, Gaming, Window tools, Explorer and
// Style pages are all drawn from here, so a new setting in the core needs no new screen.

// ---------- the core's commands for these pages ----------
const API = {
  gpu: () => invoke('gpu_state'),
  gpuSet: (adapter, id, value) => invoke('gpu_set', { adapter, id, value }),
  gpuKeep: () => invoke('gpu_keep'),
  gpuUndo: () => invoke('gpu_undo'),
  gpuReset: (adapter) => invoke('gpu_reset', { adapter }),
  startup: () => invoke('startup_list'),
  startupSet: (id, enabled) => invoke('startup_set', { id, enabled }),
  tools: () => invoke('tools_board'),
  toolsSet: (id, value) => invoke('tools_set', { id, value }),
  toolsRun: (action) => invoke('tools_run', { action }),
  tweaks: () => invoke('tweaks_board'),
  tweaksSet: (id, value) => invoke('tweaks_set', { id, value }),
  tweaksUndo: (id) => invoke('tweaks_undo', { id }),
  // The ids that can be put back as they were. An older core does not say.
  tweaksChanged: () => invoke('tweaks_changed').catch(() => null),
};
// A build without the command answers "Command gpu_state not found".
const isMissing = (e) => /command \S+ not (found|allowed)/i.test(String(e?.message ?? e));

// What a page shows when it has nothing to show: a command this build lacks, or a real fault.
function trouble(e, what, retry) {
  if (isMissing(e)) return el('div', { class: 'card calm' }, el('b', {}, 'Not available in this build'), el('p', { class: 'muted' }, what));
  return el('div', { class: 'card calm', role: 'status' }, el('b', {}, 'This could not be read'), el('p', { class: 'muted' }, String(e?.message ?? e)), retry ? el('div', { class: 'actions' }, key('Try again', retry, 'btn-ghost')) : null);
}

// ---------- one setting ----------
const NEEDS = {
  signout: 'Shows after you sign out and back in.',
  explorer: 'Shows after Explorer restarts.',
  restart: 'Shows after the PC restarts.',
};
const sameValue = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const tidy = (n) => String(Number(Number(n).toFixed(3)));
const withUnit = (v, unit) => tidy(v) + (!unit ? '' : unit === '%' ? '%' : ' ' + unit);

function valueWords(c, v) {
  if (v == null) return '';
  if (c.kind === 'toggle') return v ? 'on' : 'off';
  if (c.kind === 'range') return withUnit(v, c.unit);
  if (c.kind === 'choice' || c.kind === 'colour') return c.choices.find((o) => o.value === v)?.label ?? String(v);
  if (c.kind === 'hotkey') return v || 'none';
  return '';
}

// One list of settings under its group headings. `ctx` says how to act on them:
//   key          a name for this list, so that a setting keeps its place and its focus
//   set(c, v)    sends a change; resolves once the core has answered
//   run(c)       runs an action
//   undo(c)      puts one setting back as it was; when missing, its default is sent instead
//   canUndo(c)   whether there is something to put back
//   older(c)     { label, run } for a second, older state to go back to, or nothing
//   mark         { x, label } a position to point out on a curve
//   redraw()     draws the list again from the latest state
const drafts = new Map(); // changes not sent yet, so that a redraw does not lose them
const timers = new Map();

function controlList(controls, ctx) {
  const groups = [];
  for (const c of controls) if (!groups.includes(c.group)) groups.push(c.group);
  return groups.map((g) => el('section', { class: 'control-group' }, g ? el('h2', { class: 'group' }, g) : null,
    el('div', { class: 'card' }, controls.filter((c) => c.group === g).map((c) => controlRow(c, ctx)))));
}

function controlRow(c, ctx) {
  const k = ctx.key + '/' + c.id, off = !!c.locked, value = drafts.has(k) ? drafts.get(k) : c.value;
  const send = async (v) => {
    drafts.set(k, v);
    try { await ctx.set(c, v); } catch (e) { toast(e?.message ?? e, true); }
    // Something newer may have been chosen while this was on its way.
    if (sameValue(drafts.get(k), v)) { drafts.delete(k); ctx.redraw(); }
  };
  const later = (v) => { drafts.set(k, v); clearTimeout(timers.get(k)); timers.set(k, setTimeout(() => send(v), 350)); };
  const row = { c, k, off, value, send, later, ctx };

  const notes = [];
  if (off) notes.push(el('p', { class: 'note lock' }, c.locked));
  else {
    if (c.value == null && c.kind !== 'action') notes.push(el('p', { class: 'note' }, ctx.unset || 'What it is set to now could not be read.'));
    if (NEEDS[c.needs]) notes.push(el('p', { class: 'note' }, NEEDS[c.needs]));
    if (c.confirm) notes.push(el('p', { class: 'note' }, 'Goes back by itself unless you choose to keep it.'));
  }
  const changed = ctx.undo ? ctx.canUndo(c) : c.default != null && c.value != null && !sameValue(c.value, c.default);
  const back = !off && c.kind !== 'action' && changed
    ? el('button', { type: 'button', class: 'quiet', 'data-k': k + '/back', 'aria-label': 'Put back: ' + c.label, onclick: async () => {
      clearTimeout(timers.get(k)); drafts.delete(k);
      if (!ctx.undo) return send(c.default);
      try { await ctx.undo(c); } catch (e) { toast(e?.message ?? e, true); }
      ctx.redraw();
    } }, ctx.undo ? 'Put back as it was' : valueWords(c, c.default) ? 'Put back to ' + valueWords(c, c.default) : 'Put back') : null;
  const older = off ? null : ctx.older?.(c);
  const further = older ? el('button', { type: 'button', class: 'quiet', 'data-k': k + '/older', 'aria-label': older.label + ': ' + c.label, onclick: async () => {
    clearTimeout(timers.get(k)); drafts.delete(k);
    try { await older.run(); } catch (e) { toast(e?.message ?? e, true); }
    ctx.redraw();
  } }, older.label) : null;
  const words = el('div', {}, el('div', { class: 'name' }, c.label), c.help ? el('div', { class: 'help' }, c.help) : null, notes, back, back && further ? el('br') : null, further);
  const wide = c.kind === 'curve' || (c.kind === 'choice' && segments(c));
  return el('div', { class: 'field control' + (wide && c.kind === 'curve' ? ' stack' : '') + (off ? ' off' : ''), 'data-kind': c.kind, role: 'group', 'aria-label': c.label }, words, KINDS[c.kind] ? KINDS[c.kind](row) : el('span', { class: 'muted' }, 'This kind of setting needs a newer window.'));
}

// A few short choices sit side by side; more go in a list.
const segments = (c) => c.choices.length <= 4 && c.choices.reduce((n, o) => n + o.label.length + 3, 0) <= 34;

const KINDS = {
  toggle({ c, k, off, value, send }) {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': c.label, 'data-k': k, disabled: off });
    input.checked = value === true;
    input.onchange = () => send(input.checked);
    // Neither on nor off until it is known.
    input.indeterminate = value == null;
    return el('label', {}, input);
  },

  range({ c, k, off, value, send, later }) {
    const start = value ?? c.default ?? c.min, out = el('b');
    const input = el('input', { type: 'range', 'data-ace': true, min: c.min, max: c.max, step: c.step, 'aria-label': c.label, 'data-k': k, disabled: off });
    input.value = start;
    const show = () => { out.textContent = withUnit(input.value, c.unit); input.setAttribute('aria-valuetext', out.textContent); };
    show();
    // A slider only stops at its steps, and what is set now may lie between two of them.
    const first = input.value;
    out.textContent = value == null ? 'Not known' : withUnit(value, c.unit);
    if (!c.confirm) {
      input.oninput = () => { show(); drafts.set(k, Number(input.value)); };
      input.onchange = () => { show(); later(Number(input.value)); };
      return el('div', { class: 'slide' }, out, input);
    }
    // A change that has to be kept is only sent when asked for, not at every step of the slider.
    const apply = key('Apply', () => send(Number(input.value)));
    apply.dataset.k = k + '/apply';
    const ready = () => { apply.disabled = off || !drafts.has(k) || (c.value != null && sameValue(drafts.get(k), c.value)); };
    input.oninput = () => {
      if (!drafts.has(k) && input.value === first) return;
      drafts.set(k, Number(input.value)); show(); ready();
    };
    ready();
    return el('div', { class: 'slide with-apply' }, out, input, apply);
  },

  choice({ c, k, off, value, send }) {
    if (segments(c)) {
      const group = cassette(c.choices.map((o) => {
        const b = key(o.label, () => send(o.value));
        b.dataset.k = k + '/' + o.value; b.disabled = off;
        b.setAttribute('aria-pressed', String(o.value === value));
        return b;
      }));
      group.setAttribute('aria-label', c.label);
      return el('div', { class: 'chooser' }, group);
    }
    const input = el('select', { 'data-ace': true, 'aria-label': c.label, 'data-k': k, disabled: off }, c.choices.map((o) => el('option', { value: o.value }, o.label)));
    if (value == null) input.prepend(el('option', { value: '', disabled: true }, 'Not known'));
    input.value = value ?? '';
    input.onchange = () => send(input.value);
    return input;
  },

  // The value is one of the choices or a colour from the picker (picker.js).
  colour({ c, k, off, value, send, ctx }) {
    const box = ColourPicker.field({
      label: c.label, k, off, value, words: c.choices, alpha: !!c.alpha, gradient: !!c.gradient, clear: c.clear, live: !ctx.slow,
      start: Colours.isOwn(c.default) ? c.default : null,
      // Pages listen for `input` to keep their preview up to date.
      oninput: (v) => { drafts.set(k, v); box.dispatchEvent(new Event('input', { bubbles: true })); },
      onchange: (v) => send(v),
    });
    return box;
  },
  hotkey({ c, k, off, value, send }) {
    const caps = (text) => (text ? text.split('+').map((p) => el('kbd', {}, p)) : [el('span', { class: 'muted' }, 'None')]);
    const field = el('button', { type: 'button', class: 'recorder', 'data-k': k, disabled: off, 'aria-label': `${c.label}. ${value ? 'Now ' + value : 'No keys set'}. Press to choose new keys.` }, caps(value));
    const says = el('p', { class: 'note', role: 'status' });
    const clear = key('Clear', () => send(''), 'btn-ghost');
    clear.dataset.k = k + '/clear'; clear.disabled = off || !value;
    const cancel = key('Cancel', () => stop(), 'btn-ghost');
    // Keeps the press from moving the focus, which would end the recording first.
    cancel.addEventListener('pointerdown', (e) => e.preventDefault());
    const buttons = el('div', { class: 'actions' }, cassette(clear));
    const box = el('div', { class: 'hotkey' }, field, buttons, says);
    const swap = (b) => buttons.replaceChildren(cassette(b));
    const onKey = (e) => {
      e.preventDefault(); e.stopImmediatePropagation();
      if (e.type === 'keyup') { const held = heldKeys(e); if (!held.length) field.replaceChildren(el('span', {}, 'Press the keys')); return; }
      if (e.key === 'Escape' && !heldKeys(e).length) return stop();
      const name = keyName(e), held = heldKeys(e);
      if (!name) { field.replaceChildren(...held.map((p) => el('kbd', {}, p)), el('span', {}, '...')); return; }
      if (!held.length && !/^F\d+$/.test(name)) { says.textContent = 'Hold Win, Ctrl, Alt or Shift with it.'; return; }
      stop();
      const keys = [...held, name].join('+');
      field.replaceChildren(...caps(keys));
      send(keys);
    };
    const stop = () => {
      removeEventListener('keydown', onKey, true); removeEventListener('keyup', onKey, true);
      box.classList.remove('live'); delete box.dataset.busy;
      field.replaceChildren(...caps(value)); says.textContent = ''; swap(clear);
    };
    field.onclick = () => {
      if (box.dataset.busy) return;
      box.classList.add('live'); box.dataset.busy = '1';
      field.replaceChildren(el('span', {}, 'Press the keys'));
      says.textContent = 'Esc cancels. Windows keeps some combinations, such as Win+L, for itself.';
      swap(cancel);
      addEventListener('keydown', onKey, true); addEventListener('keyup', onKey, true);
    };
    field.onblur = () => { if (box.dataset.busy) stop(); };
    return box;
  },

  curve: (row) => curveEditor(row),

  action({ c, k, off, ctx }) {
    const b = key(c.verb || 'Run', async () => { b.disabled = true; try { await ctx.run(c); } catch (e) { toast(e?.message ?? e, true); } b.disabled = off; }, 'btn-ghost');
    b.dataset.k = k; b.disabled = off;
    // The label is the setting's name; the key alone may only say "Run".
    b.setAttribute('aria-label', `${c.verb || 'Run'}: ${c.label}`);
    return el('div', { class: 'actions end' }, b);
  },
};

// ---------- hotkeys ----------
const heldKeys = (e) => [e.metaKey && 'Win', e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift'].filter(Boolean);
const KEY_NAMES = { ' ': 'Space', ArrowUp: 'Up', ArrowDown: 'Down', ArrowLeft: 'Left', ArrowRight: 'Right', Escape: 'Esc' };
// The key itself, named by where it is so that Shift does not turn 1 into !. Empty for a
// modifier on its own.
function keyName(e) {
  if (['Meta', 'Control', 'Alt', 'AltGraph', 'Shift', 'OS'].includes(e.key)) return '';
  const letter = /^Key([A-Z])$/.exec(e.code) || /^Digit(\d)$/.exec(e.code);
  if (letter) return letter[1];
  // The number pad has keys of its own: Num5 is not 5.
  if (/^Numpad(\d|Add|Subtract|Multiply|Divide|Decimal)$/.test(e.code)) return e.code.replace('Numpad', 'Num');
  if (/^F\d{1,2}$/.test(e.key) || ['Tab', 'Enter', 'Backspace', 'Delete', 'Insert', 'Home', 'End', 'PageUp', 'PageDown', 'Pause', 'PrintScreen'].includes(e.key)) return e.key;
  if (KEY_NAMES[e.key]) return KEY_NAMES[e.key];
  return { Minus: 'Minus', Equal: '=', Comma: 'Comma', Period: 'Period', Slash: '/', Backslash: '\\', Semicolon: ';', Quote: "'", BracketLeft: '[', BracketRight: ']', Backquote: '`' }[e.code] || '';
}

// ---------- curves ----------
// Moves point i, keeping the points in order from left to right and never letting a later point
// sit below an earlier one: a fan that slows as the card heats is never what was meant. Points
// in the way are carried along.
function movePoint(points, i, x, y, c) {
  const p = points.map((q) => [...q]);
  const lo = i ? p[i - 1][0] + 1 : c.x_min, hi = i < p.length - 1 ? p[i + 1][0] - 1 : c.x_max;
  p[i] = [Math.round(Math.min(hi, Math.max(lo, x))), Math.round(Math.min(c.y_max, Math.max(c.y_min, y)))];
  for (let j = 0; j < p.length; j++) if ((j < i && p[j][1] > p[i][1]) || (j > i && p[j][1] < p[i][1])) p[j][1] = p[i][1];
  return p;
}
function startingCurve(c) {
  const n = Math.max(2, c.points || 5);
  return Array.from({ length: n }, (_, i) => [Math.round(c.x_min + ((c.x_max - c.x_min) * i) / (n - 1)), Math.round(c.y_min + ((c.y_max - c.y_min) * i) / (n - 1))]);
}

function curveEditor({ c, k, off, value, send, ctx }) {
  const NS = 'http://www.w3.org/2000/svg', W = 640, H = 250, L = 46, R = 16, TOP = 14, B = 30;
  const svgEl = (tag, attrs, text) => { const n = document.createElementNS(NS, tag); for (const [a, v] of Object.entries(attrs)) n.setAttribute(a, v); if (text) n.textContent = text; return n; };
  const saved = Array.isArray(c.value) && c.value.length ? c.value : null;
  let points = (Array.isArray(value) && value.length ? value : c.default?.length ? c.default : startingCurve(c)).map((p) => [...p]);
  const px = (x) => L + ((x - c.x_min) / (c.x_max - c.x_min)) * (W - L - R);
  const py = (y) => H - B - ((y - c.y_min) / (c.y_max - c.y_min)) * (H - TOP - B);
  const svg = svgEl('svg', { viewBox: `0 0 ${W} ${H}`, class: 'curve', role: 'group', 'aria-label': c.label + ', one point for each handle' });
  for (let i = 0; i <= 4; i++) {
    const x = c.x_min + ((c.x_max - c.x_min) * i) / 4, y = c.y_min + ((c.y_max - c.y_min) * i) / 4;
    svg.append(svgEl('line', { x1: L, x2: W - R, y1: py(y), y2: py(y), class: 'grid' }),
      svgEl('text', { x: L - 8, y: py(y) + 4, 'text-anchor': 'end' }, withUnit(y, c.y_unit)),
      svgEl('text', { x: px(x), y: H - 9, 'text-anchor': i === 4 ? 'end' : i ? 'middle' : 'start' }, withUnit(x, c.x_unit)));
  }
  const area = svgEl('path', { class: 'area' }), line = svgEl('path', { class: 'line' });
  const now = svgEl('g', { class: 'now' });
  now.append(svgEl('line', { y1: TOP, y2: H - B }), svgEl('text', { y: TOP + 11 }));
  svg.append(area, line, now);
  const mark = () => {
    const m = ctx.mark?.();
    now.style.display = m?.x == null ? 'none' : '';
    if (m?.x == null) return;
    const x = px(Math.min(c.x_max, Math.max(c.x_min, m.x))), right = x > W - 130;
    now.firstChild.setAttribute('x1', x); now.firstChild.setAttribute('x2', x);
    now.lastChild.setAttribute('x', x + (right ? -6 : 6)); now.lastChild.setAttribute('text-anchor', right ? 'end' : 'start');
    now.lastChild.textContent = m.label;
  };
  svg.addEventListener('mark', mark);

  const says = el('p', { class: 'note' }, 'Drag a point, or choose one and use the arrow keys. Hold Shift for steps of five.');
  const apply = key('Apply curve', () => send(points)), revert = key('Undo my edits', () => { drafts.delete(k); ctx.redraw(); }, 'btn-ghost');
  apply.dataset.k = k + '/apply'; revert.dataset.k = k + '/revert';
  const words = (p) => `${withUnit(p[0], c.x_unit)}, ${withUnit(p[1], c.y_unit)}`;
  const dots = points.map((_, i) => {
    const g = svgEl('g', { class: 'dot-handle', role: 'slider', tabindex: off ? -1 : 0, 'data-k': `${k}/${i}`, 'aria-label': `Point ${i + 1} of ${points.length}`, 'aria-valuemin': c.y_min, 'aria-valuemax': c.y_max, 'aria-disabled': off });
    g.append(svgEl('circle', { r: 16, class: 'hit' }), svgEl('rect', { x: -6, y: -6, width: 12, height: 12 }));
    if (off) return g;
    g.addEventListener('keydown', (e) => {
      const step = (e.shiftKey ? 5 : 1), d = { ArrowUp: [0, step], ArrowDown: [0, -step], ArrowRight: [step, 0], ArrowLeft: [-step, 0], PageUp: [0, 10], PageDown: [0, -10] }[e.key];
      if (!d) return;
      e.preventDefault();
      change(movePoint(points, i, points[i][0] + d[0], points[i][1] + d[1], c), i);
    });
    g.addEventListener('focus', () => { says.textContent = `Point ${i + 1}: ${words(points[i])}`; });
    g.addEventListener('pointerdown', (e) => {
      e.preventDefault(); g.focus(); g.setPointerCapture(e.pointerId); svg.dataset.busy = '1';
      const from = points;
      const move = (ev) => {
        const r = svg.getBoundingClientRect(), x = ((ev.clientX - r.left) / r.width) * W, y = ((ev.clientY - r.top) / r.height) * H;
        // Always worked out from where the drag began, so points carried along go back too.
        change(movePoint(from, i, c.x_min + ((x - L) / (W - L - R)) * (c.x_max - c.x_min), c.y_min + ((H - B - y) / (H - TOP - B)) * (c.y_max - c.y_min), c), i);
      };
      const up = () => { delete svg.dataset.busy; g.removeEventListener('pointermove', move); };
      g.addEventListener('pointermove', move);
      g.addEventListener('lostpointercapture', up, { once: true });
    });
    return g;
  });
  svg.append(...dots);
  function change(next, i) { points = next; drafts.set(k, points); draw(); says.textContent = `Point ${i + 1}: ${words(points[i])}`; }
  function draw() {
    // Level before the first point and after the last, as the card will run it.
    const path = [[c.x_min, points[0][1]], ...points, [c.x_max, points[points.length - 1][1]]].map((p, i) => `${i ? 'L' : 'M'}${px(p[0])} ${py(p[1])}`).join('');
    line.setAttribute('d', path); area.setAttribute('d', `${path}L${px(c.x_max)} ${H - B}L${px(c.x_min)} ${H - B}Z`);
    dots.forEach((g, i) => { g.setAttribute('transform', `translate(${px(points[i][0])} ${py(points[i][1])})`); g.setAttribute('aria-valuenow', points[i][1]); g.setAttribute('aria-valuetext', words(points[i])); });
    apply.disabled = off || (saved && sameValue(points, saved));
    revert.disabled = off || !drafts.has(k);
  }
  draw(); mark();
  return el('div', { class: 'curve-box' }, svg, off ? null : says, off ? null : el('div', { class: 'actions' }, cassette(revert, apply)));
}

// Redraws are put off while a control is being dragged or is listening for keys.
const inUse = (root) => !!$('input[type="range"]:active, [data-busy]', root);
