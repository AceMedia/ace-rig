// The Dock page: Ace Rig's own dock and top bar. The core (src-tauri/src/dock) keeps the
// layout and answers every command with the whole state.

// ---------- what a layout looks like, for the preview ----------
const DockLook = (() => {
  // A colour, gradient or word as CSS. Words are looked up on the PC, so here they are a stand-in.
  const css = (p) => (p === 'accent' ? 'var(--accent)' : p === 'wallpaper' ? 'color-mix(in srgb, var(--accent) 40%, #333)'
    : p?.stops ? `linear-gradient(${p.angle}deg, ${p.stops.map((s) => `${s.colour} ${s.at}%`).join(', ')})` : p || 'transparent');
  // The same rule as in the core: a clear background has no border, shadow or glow.
  const clear = (p) => (p?.stops ? p.stops.every((s) => /^#.{6}00$/.test(s.colour)) : /^#.{6}00$/.test(p || '#00000000'));
  const first = (p) => (p?.stops ? p.stops[0].colour : css(p));
  function skin(s, by) {
    if (clear(s.back)) return {};
    const px = (n) => (n * by).toFixed(2) + 'px', shadows = [];
    if (s.shadow && !clear(s.shadow_colour)) shadows.push(`0 ${px(s.shadow / 4)} ${px(s.shadow)} ${first(s.shadow_colour)}`);
    if (s.glow && !clear(s.glow_colour)) shadows.push(`0 0 ${px(s.glow)} ${first(s.glow_colour)}`);
    if (s.border && !clear(s.border_colour)) shadows.unshift(`inset 0 0 0 ${Math.max(1, s.border * by).toFixed(2)}px ${first(s.border_colour)}`);
    // Which picture it is cannot be shown here, only that there is one, and grain likewise.
    const over = [...(s.noise ? [`repeating-conic-gradient(rgb(255 255 255 / ${(s.noise / 400).toFixed(2)}) 0 25%, rgb(0 0 0 / ${(s.noise / 400).toFixed(2)}) 0 50%) 0 0 / 3px 3px`] : []), ...(s.picture ? ['repeating-linear-gradient(135deg, rgb(255 255 255 / 22%) 0 6px, rgb(0 0 0 / 22%) 6px 12px)'] : [])];
    const background = [...over, over.length && !s.back.stops ? `linear-gradient(${css(s.back)}, ${css(s.back)})` : css(s.back)].join(', ');
    if (s.cassette) return { background, 'border-radius': '3px', 'box-shadow': ['inset 0 0 0 1px #9c9ea2', 'inset 0 0 0 3px #08080a', ...shadows.filter((x) => !x.startsWith('inset'))].join(', ') };
    return { background, 'border-radius': px(s.radius), ...(s.squircle && s.radius ? { 'corner-shape': 'squircle' } : {}), ...(shadows.length ? { 'box-shadow': shadows.join(', ') } : {}), ...(s.glass ? { 'backdrop-filter': 'blur(6px)' } : {}) };
  }
  // How large an icon is with the pointer `away` from its middle.
  const grown = (away, reach, grow) => (Math.abs(away) >= reach ? 1 : 1 + (grow - 1) * (1 + Math.cos(Math.PI * away / reach)) / 2);
  const move = (list, from, by) => {
    const to = from + by, next = [...list];
    if (to < 0 || to >= list.length) return next;
    next.splice(to, 0, ...next.splice(from, 1));
    return next;
  };
  // An id nothing else has.
  const fresh = (kind, taken) => { for (let n = 1; ; n++) if (!taken.includes(`${kind}-${n}`)) return `${kind}-${n}`; };
  return { css, clear, skin, grown, move, fresh };
})();
// The two plain switches of a skin. `kept` holds what one took away, for when it is turned on
// again. A border is only there with a width and a colour that shows.
DockLook.hasBorder = (s) => s.border > 0 && !DockLook.clear(s.border_colour);
DockLook.setBack = (s, on, kept) => {
  if (on === !DockLook.clear(s.back)) return;
  if (!on) kept.back = s.back;
  s.back = on ? kept.back || '#1a1b1ecc' : '#00000000';
};
DockLook.setBorder = (s, on, kept) => {
  if (on === DockLook.hasBorder(s)) return;
  if (!on) { kept.border = s.border; s.border = 0; return; }
  s.border ||= kept.border || 1;
  if (DockLook.clear(s.border_colour)) s.border_colour = '#ffffff33';
};
// How the Start key is drawn in the preview: what is behind its sign, if anything.
DockLook.start = (options) => 'start' + (['windows', 'accent'].includes(options?.back) ? ' ' + options.back : '');
// A time for growing or getting small again.
// The bin has Start's colours in it unless told otherwise. 'plain' is Windows' own.
DockLook.bin = (options) => (options?.back === 'plain' ? 'app bin' : 'bin' + ({ accent: ' accent', none: '' }[options?.back] ?? ' windows'));
DockLook.ms = (v) => (v ? v + ' ms' : 'At once');
// The first time, the way back is shown before the taskbar goes. Afterwards the switch just works.
DockLook.asksFirst = (state, on) => on && !state.dock.kept;
// What the box "Keep this dock?" does with a new state: open it, close it, or leave it as it is.
DockLook.trialStep = (open, state) => {
  const asked = state.dock.on && !state.dock.kept && state.trial != null;
  return asked === open ? '' : asked ? 'open' : 'close';
};
// The way back, in the words that are true now.
DockLook.wayBack = (state) => (state.escape_taken
  ? `Another program uses ${state.dock.escape}, so it does not turn the dock off now. Choose another emergency shortcut on the Dock page.`
  : `${state.dock.escape} turns the dock off at any time and brings Windows' taskbar back, also when you cannot see this window.`);
// The state of the shortcut that brings the dock out.
DockLook.reveals = (state) => (!state.dock.reveal ? 'None is set. Choose one to use the dock without a mouse.'
  : state.dock.on && state.reveal_taken ? `Another program uses ${state.dock.reveal}. Choose another one.`
    : `${state.dock.reveal} brings every part of the dock out and gives it the keyboard. Arrows and letters move, Tab goes to the next group, Enter opens, the menu key shows more, and Escape goes back.`);
// The marks a piece has in the preview: [sign or text, is it text].
DockLook.marks = (kind, o, side) => {
  const on = (k, d) => o[k] ?? d, sign = (n) => [String.fromCharCode(n), false], text = (...t) => [t, true];
  const stat = (name, v) => text(...(side || o.stacked ? [name, v] : [`${name} ${v}`]));
  const all = {
    search: () => [sign(0xe721)],
    overview: () => [sign(0xe7c4)],
    peek: () => [sign(0xe7f4)],
    controls: () => [['volume', 0xe994, '40%'], ['network', 0xe774], ['battery', 0xe858, '80%'], ['brightness', 0xe706], ['power', 0xec49], ['mode', 0xe7fc, '', false], ['wsl', 0xe756, '', false]]
      .filter(([k, , , d]) => on(k, d ?? true)).flatMap(([, n, t]) => [sign(n), ...(t && o.numbers ? [text(t)] : [])]),
    stats: () => [...[['cpu', 'CPU', '12%', true], ['memory', 'RAM', '47%', true], ['gpu', 'GPU', '8%', false], ['disk', 'Disk', '61%', false]].filter(([k, , , d]) => on(k, d)).map(([, n, v]) => stat(n, v)), ...(o.net ? [text('\u2193 1.2 MB/s', '\u2191 80 KB/s')] : [])],
    media: () => [...(on('buttons', true) ? [sign(0xe892)] : []), sign(0xe769), ...(on('buttons', true) ? [sign(0xe893)] : []), ...(on('title', true) && !side ? [text('Song \u2013 Artist')] : [])],
    desktops: () => ['1', '2', '3'].map((n) => text(o.names && !side ? 'Desktop ' + n : n)),
    weather: () => {
      const f = o.unit === 'f', now = f ? '37\u00b0' : '3\u00b0', range = f ? '41\u00b0 / 28\u00b0' : '5\u00b0 / \u22122\u00b0', all = on('range', true) ? [now, range] : [now];
      if (!o.town) return [text('Town?')];
      return [sign(0xe753), text(...(side || o.stacked ? all : [all.join('  ')])), ...(o.wind ? [text({ kmh: '14 km/h', mph: '9 mph', knots: '8 knots' }[o.wind_unit] || '4 m/s')] : [])];
    },
    text: () => (String(o.text ?? 'Text').trim() ? [text(String(o.text ?? 'Text'))] : []),
  };
  return all[kind]?.() || null;
};
// A town with what tells it from others of its name.
DockLook.townName = (t) => {
  let land = t.country || '';
  try { land = new Intl.DisplayNames(['en'], { type: 'region' }).of(land); } catch { /* the two letters then */ }
  return [t.name ?? t.town, t.region, land].filter(Boolean).join(', ');
};
// What the user agrees to before the first forecast is asked for.
DockLook.weatherTerms = (name) => [
  `The forecast comes from MET Norway, the Norwegian weather service. While the weather is in view on the dock, Ace Rig asks it for a new one about once an hour.`,
  `Each time it is sent the position of ${name}, rounded to about a kilometre, and the name and version of Ace Rig. Like any website it also sees the internet address of this PC. MET Norway keeps a log of both.`,
  'Where this PC is, is never looked up or sent. What you type in the search stays on this PC. Take the piece or the town away and nothing is asked any more.'];
if (typeof module === 'object') module.exports = DockLook;

const dockPage = (() => {
  let state = null, strips = [], at = 0, group = 0, waiting = 0, sending = 0, timer = 0;
  const here = () => tab === 'dock';
  const SHOWS = [['hide', 'Hide'], ['cover', 'Hide when covered'], ['always', 'Always show']];
  const PLACES = (edge) => (onSide(edge) ? [['start', 'Top'], ['center', 'Middle'], ['end', 'Bottom']] : [['start', 'Left'], ['center', 'Middle'], ['end', 'Right']]);
  const NONE = () => ({ back: '#00000000', glass: false, radius: 0, squircle: false, border: 0, border_colour: '#ffffff33', shadow: 0, shadow_colour: '#00000066', glow: 0, glow_colour: 'accent', noise: 0, picture: '', cassette: false });
  // What the switches of a skin took away, by where the skin is. Gone when the page is.
  const taken = new Map();

  function take(s) {
    state = s;
    trial();
    if (!sending) strips = structuredClone(s.dock.strips);
    at = Math.min(at, Math.max(0, strips.length - 1));
    group = Math.min(group, Math.max(0, (strips[at]?.groups.length || 1) - 1));
  }
  async function ask(command, args) {
    try { take(await invoke(command, args)); } catch (e) { toast(e?.message ?? e, true); }
    draw();
  }
  // ---------- on and off ----------
  // "Keep this dock?", as Windows asks after a new screen resolution. Ace Rig itself counts, and
  // turns the dock off at the end, so it also works when this page is closed or stuck.
  let box = null;
  function trial() {
    const step = DockLook.trialStep(!!box, state);
    if (step === 'close') { box.close(); box = null; }
    if (box) box.way.textContent = DockLook.wayBack(state);
    if (step !== 'open') return;
    const left = el('b'), way = el('p', { role: 'status' }, DockLook.wayBack(state)), end = Date.now() + state.trial * 1000;
    const show = () => {
      const s = Math.max(0, Math.ceil((end - Date.now()) / 1000));
      left.textContent = s + (s === 1 ? ' second' : ' seconds');
      if (!s && box && !box.asked) { box.asked = true; load(); }
    };
    const answer = (keep) => {
      if (!box) return;
      box.close();
      box = null;
      ask('dock_keep', { keep });
    };
    const yes = key('Keep it', () => answer(true)), no = key('Go back', () => answer(false), 'btn-ghost');
    const close = openBox('Keep this dock?', () => answer(false),
      el('p', {}, 'Move the pointer to where your dock is and try it. Without an answer it goes, and Windows\' taskbar comes back, in ', left, '.'),
      way,
      el('div', { class: 'actions' }, cassette(no, yes)));
    const tick = setInterval(show, 250);
    box = { asked: false, way, close: () => { clearInterval(tick); close(); } };
    show();
    no.focus();
  }
  async function turn(on) {
    // Whether the shortcut is free may have changed since the page was read.
    if (DockLook.asksFirst(state, on)) await invoke('dock_state').then(take).catch(() => {});
    if (DockLook.asksFirst(state, on) && !(await confirmBox('Turn on the dock?', [
      'It takes the place of Windows\' taskbar, which is tucked away.',
      DockLook.wayBack(state),
      'After it is on you have 20 seconds to say that you want to keep it. If you do not, it goes again by itself.'], 'Turn it on'))) { draw(); return; }
    ask('dock_on', { on });
  }

  // The preview follows at once, the dock itself a moment later.
  function changed(whole) {
    preview();
    clearTimeout(timer);
    sending ||= 1;
    timer = setTimeout(async () => {
      const mine = ++sending;
      let s = null;
      try { s = await invoke('dock_strips', { strips }); } catch (e) { toast(e?.message ?? e, true); }
      if (mine !== sending) return;
      sending = 0;
      if (s) take(s);
      draw();
    }, 250);
    if (whole) draw();
  }

  // ---------- controls ----------
  const row = (label, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), help ? el('div', { class: 'help' }, help) : null), control);
  function toggle(k, label, help, on, set) {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': 'dock/' + k });
    input.checked = on;
    input.onchange = () => set(input.checked);
    return row(label, help, el('label', {}, input));
  }
  function slider(k, label, help, obj, prop, min, max, words = (v) => v + ' px', step = 1) {
    const out = el('b'), input = el('input', { type: 'range', 'data-ace': true, min, max, step, 'aria-label': label, 'data-k': 'dock/' + k });
    input.value = obj[prop];
    const show = () => { out.textContent = words(Number(input.value)); input.setAttribute('aria-valuetext', out.textContent); };
    input.oninput = () => { obj[prop] = Number(input.value); show(); preview(); };
    input.onchange = () => { obj[prop] = Number(input.value); show(); changed(); };
    show();
    return row(label, help, el('div', { class: 'slide' }, out, input));
  }
  function choice(k, label, help, options, value, set) {
    const input = el('select', { 'data-ace': true, 'aria-label': label, 'data-k': 'dock/' + k }, options.map(([v, t]) => el('option', { value: v }, t)));
    input.value = value;
    input.onchange = () => set(input.value);
    return row(label, help, input);
  }
  function colour(k, label, help, s, prop, clear) {
    return row(label, help, ColourPicker.field({
      label, k: 'dock/' + k, value: s[prop], alpha: true, gradient: prop === 'back' || prop === 'border_colour', clear, start: '#1a1b1ecc',
      words: state.words.map(([value, text]) => ({ value, label: text })),
      oninput: (v) => { s[prop] = v; preview(); }, onchange: (v) => { s[prop] = v; changed(true); },
    }));
  }
  // A file is only known by its path, so Windows' own dialog asks for it and not the page's.
  async function choosePicture(set) {
    try { const path = await invoke('dock_choose_picture'); if (path) set(path); } catch (e) { toast(e?.message ?? e, true); }
  }
  const fileName = (path) => path.split(/[\\/]/).pop();
  function pictureKeys(k, label, path, set, word = 'Choose') {
    const pick = key(path ? 'Another' : word, () => choosePicture(set), 'btn-ghost'), none = path ? key('Remove', () => set(''), 'btn-ghost') : null;
    pick.dataset.k = 'dock/' + k;
    pick.setAttribute('aria-label', `${path ? 'Choose another' : 'Choose a'} picture: ${label}`);
    none?.setAttribute('aria-label', `Remove the picture: ${label}`);
    return el('div', { class: 'dock-keys' }, cassette(pick, none));
  }
  const pictureRow = (k, label, help, path, set) => row(label, path ? `${fileName(path)}. ${help}` : help, pictureKeys(k, label, path, set));
  function skinRows(k, s) {
    const none = DockLook.clear(s.back), where = `${strips[at]?.id}/${k === 'strip' ? '' : strips[at]?.groups[group]?.id}/${k}`;
    const kept = taken.get(where) || taken.set(where, {}).get(where);
    return [
      toggle(k + '/back_on', 'Background', 'Off: nothing is drawn behind, so there is no border, shadow or glow either.', !none, (v) => { DockLook.setBack(s, v, kept); changed(true); }),
      ...(none || s.cassette ? [] : [toggle(k + '/border_on', 'Border', 'A line around the background.', DockLook.hasBorder(s), (v) => { DockLook.setBorder(s, v, kept); changed(true); })]),
      colour(k + '/back', 'Background colour', 'At 0% opacity there is nothing: no border, shadow or glow either.', s, 'back', 'No background'),
      ...(none ? [] : [
        toggle(k + '/glass', 'Glass', 'What is behind shows through blurred. Needs a background that is partly clear, and "Transparency effects" on in Windows.', s.glass, (v) => { s.glass = v; changed(); }),
        pictureRow(k + '/picture', 'Picture', 'Fills the background and is cut to its shape. Text on it turns light or dark by what is under it. The preview shows stripes in its place.', s.picture, (v) => { s.picture = v; changed(true); }),
        slider(k + '/noise', 'Grain', '', s, 'noise', 0, 100, (v) => (v ? v + '%' : 'None')),
        toggle(k + '/cassette', 'Cassette look', 'The housing of Ace Rig\'s own keys: a light line, a black rim and corners in steps.', s.cassette, (v) => { s.cassette = v; changed(true); }),
        ...(s.cassette ? [] : [
          slider(k + '/radius', 'Corner radius', '', s, 'radius', 0, 100),
          ...(s.radius ? [toggle(k + '/squircle', 'Squircle corners', 'Corners that ease into the sides, as on Apple devices.', s.squircle, (v) => { s.squircle = v; changed(); })] : []),
          slider(k + '/border', 'Border width', '', s, 'border', 0, 12, (v) => (v ? v + ' px' : 'None')),
          colour(k + '/border_colour', 'Border colour', '', s, 'border_colour', 'No border')]),
        slider(k + '/shadow', 'Shadow', '', s, 'shadow', 0, 60, (v) => (v ? v + ' px' : 'None')),
        colour(k + '/shadow_colour', 'Shadow colour', '', s, 'shadow_colour', 'No shadow'),
        slider(k + '/glow', 'Glow', '', s, 'glow', 0, 60, (v) => (v ? v + ' px' : 'None')),
        colour(k + '/glow_colour', 'Glow colour', '', s, 'glow_colour', 'No glow')])];
  }

  // ---------- the preview ----------
  const WIDE = 1920, HIGH = 1080;
  function screen(list, mini) {
    const box = el('div', { class: 'dock-prev' + (mini ? ' mini' : ''), 'aria-hidden': 'true' }, el('div', { class: 'dock-prev-win' }));
    const by = mini ? 92 / WIDE : 640 / WIDE;
    const size = (v) => (v * by).toFixed(2) + 'px';
    for (const s of list) {
      const side = onSide(s.edge), chosen = !mini && s === strips[at];
      const bar = el('div', { class: 'dock-prev-strip' + (chosen ? ' chosen' : ''), 'data-edge': s.edge });
      Object.assign(bar.style, { [s.edge]: size(s.margin), [side ? 'width' : 'height']: size(s.thickness), [side ? 'paddingBlock' : 'paddingInline']: size(s.ends) });
      const back = el('div', { class: 'dock-prev-back' });
      for (const [name, v] of Object.entries(DockLook.skin(s.skin, by))) back.style.setProperty(name, v);
      bar.append(back);
      for (const place of ['start', 'center', 'end']) {
        const run = el('div', { class: 'dock-prev-run' });
        run.style.gap = size(s.split);
        for (const g of s.groups.filter((x) => x.place === place)) {
          const show = g.show || s.show, box = el('div', { class: 'dock-prev-group' + (show === 'hide' ? ' hides' : '') });
          for (const [name, v] of Object.entries(DockLook.skin(g.skin, by))) box.style.setProperty(name, v);
          box.style.gap = size(g.gap);
          box.style[side ? 'paddingBlock' : 'paddingInline'] = size(g.pad);
          for (const p of g.pieces) box.append(...pieceMarks(p, s, size));
          if (box.childElementCount) run.append(box);
        }
        bar.append(run);
      }
      if (!mini && s.grow > 100) growing(bar, s, by, side);
      box.append(bar);
    }
    return box;
  }
  function pieceMarks(p, s, size) {
    if (!state.kinds.find((k) => k.id === p.kind)?.ready) return [];
    const square = (cls) => { const i = el('i', { class: cls }); i.style.width = i.style.height = size(s.icon); return i; };
    if (p.kind === 'apps') return Array.from({ length: 5 }, (_, n) => square('app a' + n));
    if (p.kind === 'tray') return Array.from({ length: 3 }, () => square('tray'));
    if (p.kind === 'launcher') return [square(DockLook.start(p.options))];
    if (p.kind === 'bin') return [square(DockLook.bin(p.options))];
    if (p.kind === 'folder') return p.options.path ? [square('app folder')] : [];
    const marks = DockLook.marks(p.kind, p.options, onSide(s.edge));
    if (marks) return marks.map(([what, isText]) => {
      const t = el('span', { class: isText ? 'clock' : 'sign' }, isText ? what.flatMap((x, i) => (i ? [el('br'), x] : [x])) : what);
      t.style.fontSize = isText ? size(Math.min(15, Math.max(11, s.thickness * 0.22)) * 1.3) : size(s.icon * 0.6);
      if (!isText) t.style.width = t.style.height = size(s.icon);
      return t;
    });
    if (p.kind === 'divider') return [el('i', { class: 'line' })];
    if (p.kind === 'spacer') { const i = el('i'); i.style.width = i.style.height = size(p.options.size ?? 12); return [i]; }
    const t = el('span', { class: 'clock' }, onSide(s.edge) || p.options.stacked ? ['12:30', el('br'), '2 Jan'] : p.options.date === false ? '12:30' : '12:30  2 Jan');
    t.style.fontSize = size(Math.min(15, Math.max(11, s.thickness * 0.22)) * 1.3);
    return [t];
  }
  function growing(bar, s, by, side) {
    const icons = () => $$('i.app, i.start, i.bin, i.tray', bar), rest = s.icon * by, reach = rest * s.reach / 10;
    const mid = (n) => { const r = n.getBoundingClientRect(); return side ? (r.top + r.bottom) / 2 : (r.left + r.right) / 2; };
    bar.onpointermove = (e) => { const p = side ? e.clientY : e.clientX; icons().map((n) => [n, DockLook.grown(mid(n) - p, reach, s.grow / 100)]).forEach(([n, f]) => { n.style.width = n.style.height = rest * f + 'px'; }); };
    bar.onpointerleave = () => icons().forEach((n) => { n.style.width = n.style.height = rest + 'px'; });
  }
  function preview() {
    $('#dock-preview')?.replaceChildren(screen(strips));
  }

  // ---------- the editor ----------
  const orderKeys = (list, i, what, set) => el('div', { class: 'actions end' },
    el('button', { type: 'button', class: 'dock-step', disabled: i === 0, 'aria-label': `Move ${what} back`, onclick: () => set(DockLook.move(list, i, -1), i - 1) }, '\u2190'),
    el('button', { type: 'button', class: 'dock-step', disabled: i === list.length - 1, 'aria-label': `Move ${what} on`, onclick: () => set(DockLook.move(list, i, 1), i + 1) }, '\u2192'),
    el('button', { type: 'button', class: 'dock-step', 'aria-label': `Remove ${what}`, onclick: () => set(list.filter((_, n) => n !== i), Math.max(0, i - 1)) }, '\u00d7'));

  function pieceRows(p, i, g) {
    const kind = state.kinds.find((k) => k.id === p.kind), name = kind?.name || p.kind, k = `piece/${group}/${i}`;
    const set = (prop, v) => { p.options = { ...p.options, [prop]: v }; changed(true); };
    const flag = (prop, label, help = '', on = true) => toggle(`${k}/${prop}`, label, help, p.options[prop] ?? on, (v) => set(prop, v));
    // What Start and the bin have in common.
    const signRows = (back, line) => [
      ...(back === 'windows' ? [choice(k + '/motion', 'The colours move', 'Still when animations are off in Windows, and nothing runs while the strip is out of view.', [['slow', 'Slowly'], ['lively', 'Lively'], ['still', 'Not at all']], p.options.motion || 'slow', (v) => set('motion', v))] : []),
      line ? choice(k + '/contrast', 'Line around it', 'Thin, so that it is seen on anything.', [['auto', 'Light or dark by its colours'], ['light', 'Light'], ['dark', 'Dark']], p.options.contrast || 'auto', (v) => set('contrast', v))
        : choice(k + '/contrast', 'Sign', 'It has a thin line of the other tone around it, so it is seen on anything.', [['auto', 'Light or dark by what is behind it'], ['light', 'Light'], ['dark', 'Dark']], p.options.contrast || 'auto', (v) => set('contrast', v))];
    const more = {
      apps: () => [
        choice(k + '/labels', 'Names', '', [['hover', 'Under the pointer'], ['beside', onSide(strips[at].edge) ? 'Beside the icon (only at the top or bottom)' : 'Beside the icon'], ['none', 'Off']], p.options.labels || 'hover', (v) => set('labels', v)),
        choice(k + '/which', 'Show', '', [['all', 'Pinned and running'], ['pinned', 'Pinned only'], ['running', 'Running only']], p.options.which || 'all', (v) => set('which', v)),
        choice(k + '/click', 'Click on an app with several windows', '', [['switch', 'Switch to the last one, or minimise it'], ['cycle', 'Go round its windows'], ['choose', 'Show them to choose from']], p.options.click || 'switch', (v) => set('click', v)),
        choice(k + '/middle', 'Middle click', '', [['another', 'Open another'], ['close', 'Close its windows'], ['nothing', 'Nothing']], p.options.middle || 'another', (v) => set('middle', v)),
        toggle(k + '/dots', 'Dots for open windows', '', p.options.dots !== false, (v) => set('dots', v)),
        toggle(k + '/previews', 'Window previews', 'Rest the pointer on an app to see its windows.', p.options.previews !== false, (v) => set('previews', v)),
        flag('bounce', 'Icons jump', 'While an app starts, and when one wants your attention. Not when animations are off in Windows.'),
        flag('badges', 'Numbers on icons', 'From window titles such as "(3) Chat". Windows does not tell other programs the numbers on its own taskbar.'),
        flag('progress', 'Progress on icons', 'From window titles such as "45% complete", as when files are copied.')],
      controls: () => [
        flag('volume', 'Volume', 'Click for quick settings, turn the wheel to change it, middle click to mute.'),
        flag('network', 'Network'),
        flag('battery', 'Battery', 'Not shown on a PC without one.'),
        flag('brightness', 'Screen brightness', 'Turn the wheel, or click to choose.'),
        flag('power', 'Power mode'),
        flag('mode', 'Gaming mode', '', false),
        flag('wsl', 'WSL', 'Whether it runs. Click for its page in Ace Rig.', false),
        flag('numbers', 'Percentages too', 'Beside the volume and the battery.', false)],
      stats: () => [
        flag('cpu', 'Processor'), flag('memory', 'Memory'), flag('gpu', 'Graphics card', '', false), flag('disk', 'Disk in use', '', false), flag('net', 'Network speed', '', false),
        flag('stacked', 'Name above the number', 'Always so down a side.', false)],
      media: () => [flag('title', 'Title and artist', 'Only at the top or bottom.'), flag('buttons', 'Back and next')],
      desktops: () => [flag('names', 'Names', 'The ones you gave them in Windows. Off: numbers.', false)],
      folder: () => {
        const path = p.options.path || '', pick = key(path ? 'Another' : 'Choose', async () => {
          try { const to = await invoke('dock_choose_folder'); if (to) set('path', to); } catch (e) { toast(e?.message ?? e, true); }
        }, 'btn-ghost');
        pick.dataset.k = `dock/${k}/path`;
        pick.setAttribute('aria-label', path ? 'Choose another folder' : 'Choose a folder');
        return [
          row('Folder', path || 'It shows once you have chosen one. Click lists what is in it, and a right click opens it.', el('div', { class: 'dock-keys' }, cassette(pick))),
          choice(k + '/sort', 'First in the list', '', [['newest', 'The newest'], ['name', 'By name']], p.options.sort || 'newest', (v) => set('sort', v))];
      },
      text: () => {
        const input = el('input', { type: 'text', 'data-ace': true, maxlength: 40, 'aria-label': 'Text', 'data-k': `dock/${k}/text` });
        input.value = p.options.text ?? 'Text';
        input.onchange = () => set('text', input.value);
        return [row('Text', '', input)];
      },
      weather: () => [
        ...townRows(p, k),
        choice(k + '/unit', 'Degrees', '', [['c', 'Celsius'], ['f', 'Fahrenheit']], p.options.unit || 'c', (v) => set('unit', v)),
        flag('range', 'Today\'s high and low'),
        flag('rain', 'Chance of rain', 'Only when the forecast tells it.'),
        flag('wind', 'Wind', '', false),
        choice(k + '/wind_unit', 'Wind in', '', [['ms', 'm/s'], ['kmh', 'km/h'], ['mph', 'mph'], ['knots', 'Knots']], p.options.wind_unit || 'ms', (v) => set('wind_unit', v)),
        flag('stacked', 'High and low below', 'Always so down a side.', false),
        row('Where it comes from', 'The hours and days are by the clock of this PC, also for a town far away. Rest the pointer on the piece for the next hours and days.', el('div', { class: 'dock-credits' }, credits()))],
      clock: () => [
        toggle(k + '/date', 'Date', '', p.options.date !== false, (v) => set('date', v)),
        toggle(k + '/stacked', 'Date below the time', 'Always so down a side.', !!p.options.stacked, (v) => set('stacked', v))],
      tray: () => [toggle(k + '/hidden', 'Hidden icons too', 'Off: they are behind a button, as on Windows\' own taskbar.', !!p.options.hidden, (v) => set('hidden', v))],
      spacer: () => [slider(k + '/size', 'Size', 'A gap with nothing in it: it sets things apart as a divider does, without the line.', { get v() { return p.options.size ?? 12; }, set v(n) { p.options = { ...p.options, size: n }; } }, 'v', 1, 200)],
      launcher: () => [
        choice(k + '/back', 'Behind the sign', 'A tile as large as the icon. Windows\' colours go round its corners.', [['none', 'Nothing'], ['windows', 'Windows\' colours'], ['accent', 'Windows accent colour']], p.options.back || 'none', (v) => set('back', v)),
        ...signRows(p.options.back || 'none')],
      bin: () => [
        choice(k + '/back', 'Look', 'The bin itself has the colours, with nothing behind it. When there is something in it its lid is up.', [['windows', 'Windows\' colours'], ['accent', 'Windows accent colour'], ['none', 'One tone, light or dark'], ['plain', 'Windows\' own bin']], p.options.back || 'windows', (v) => set('back', v)),
        ...(p.options.back === 'plain' ? [] : signRows(p.options.back || 'windows', p.options.back !== 'none'))],
    }[p.kind]?.() || [];
    return el('details', { class: 'dock-piece', open: opened.has(k), ontoggle: (e) => (e.target.open ? opened.add(k) : opened.delete(k)) },
      el('summary', {}, el('b', {}, name), kind?.ready ? null : el('span', { class: 'muted small' }, ' In a later version'), orderKeys(g.pieces, i, name, (next) => { g.pieces = next; opened.clear(); changed(true); })),
      ...more, ...skinRows(k, p.skin));
  }
  const opened = new Set();
  const credits = () => (state.credits || []).map(([text, name]) => el('button', { type: 'button', class: 'dock-link', onclick: () => invoke('dock_link', { name }).catch((e) => toast(e?.message ?? e, true)) }, text));

  // ---------- the town of a weather piece ----------
  // What was typed and found stays through a redraw. It is looked up in Ace Rig itself.
  const looking = { k: '', text: '', found: null, timer: 0, turn: 0 };
  function townRows(p, k) {
    if (looking.k !== k) Object.assign(looking, { k, text: '', found: null, turn: looking.turn + 1 });
    const list = el('div', { class: 'dock-towns', role: 'group', 'aria-label': 'Towns found' }), said = el('p', { class: 'muted small', role: 'status' });
    const show = () => {
      list.replaceChildren(...(looking.found || []).map((t) => el('button', { type: 'button', class: 'dock-town', onclick: () => pick(t) }, DockLook.townName(t))));
      said.textContent = !looking.found ? '' : looking.found.length ? `${looking.found.length} found. The largest come first.` : 'No town of that name is in the list. It has those with more than about 5,000 people.';
    };
    const pick = async (t) => {
      if (!state.dock.weather && !(await confirmBox('Show the weather?', DockLook.weatherTerms(DockLook.townName(t)), 'Agree and show it'))) return;
      const agreed = state.dock.weather;
      Object.assign(looking, { text: '', found: null });
      p.options = { ...p.options, town: t.name, country: t.country, region: t.region, lat: t.lat, lon: t.lon };
      changed(true);
      // After the line above, so that the new layout is not taken for an old one.
      if (!agreed) ask('dock_weather', { on: true });
    };
    const input = el('input', { type: 'search', 'data-ace': true, maxlength: 60, placeholder: 'Name of a town', autocomplete: 'off', spellcheck: 'false', 'aria-label': 'Search for a town', 'data-k': `dock/${k}/town` });
    input.value = looking.text;
    input.oninput = () => {
      looking.text = input.value;
      clearTimeout(looking.timer);
      const mine = ++looking.turn;
      looking.timer = setTimeout(async () => {
        let found = null;
        try { if (looking.text.trim().length > 1) found = await invoke('dock_find_town', { text: looking.text }); } catch (e) { toast(e?.message ?? e, true); }
        if (mine !== looking.turn) return;
        looking.found = found;
        show();
      }, 250);
    };
    show();
    const none = p.options.town ? key('Remove the town', () => { const { town, country, region, lat, lon, ...rest } = p.options; p.options = rest; changed(true); }, 'btn-ghost') : null;
    return [row('Town', p.options.town ? `${DockLook.townName({ ...p.options, name: p.options.town })}. Search to choose another.` : 'Nothing is asked for until you have chosen one. The search does not leave this PC.', input), list, said, ...(none ? [el('div', { class: 'actions end' }, none)] : [])];
  }

  function groupCard(s) {
    const g = s.groups[group];
    if (!g) return null;
    const add = el('select', { 'data-ace': true, 'aria-label': 'Add a piece', 'data-k': 'dock/add-piece' }, el('option', { value: '' }, 'Add a piece'), state.kinds.filter((k) => k.ready).map((k) => el('option', { value: k.id }, k.name)));
    add.onchange = () => { if (add.value) { g.pieces.push({ kind: add.value, skin: NONE(), options: {} }); changed(true); } };
    return el('div', { class: 'card' },
      choice('group/place', 'Place', 'Where along the edge it stands.', PLACES(s.edge), g.place, (v) => { g.place = v; changed(true); }),
      choice('group/show', 'When it shows', 'A hidden group comes when the pointer touches its own part of the edge.', [['', 'As its strip'], ...SHOWS], g.show || '', (v) => { g.show = v || null; changed(true); }),
      slider('group/gap', 'Gap between pieces', '', g, 'gap', 0, 60),
      slider('group/pad', 'Room at the ends', '', g, 'pad', 0, 60),
      ...skinRows('group', g.skin),
      el('div', { class: 'dock-pieces' }, el('div', { class: 'name' }, 'Pieces'), g.pieces.map((p, i) => pieceRows(p, i, g)), add));
  }

  const tabs = (what, names, now, pick) => el('div', { class: 'dock-tabs', role: 'group', 'aria-label': what }, names.map((n, i) => el('button', { type: 'button', class: 'tile', 'aria-pressed': String(i === now), 'aria-checked': String(i === now), 'data-k': `dock/${what}/${i}`, onclick: () => pick(i) }, n)));

  function stripCard(s) {
    return el('div', { class: 'card' },
      choice('edge', 'Edge', '', EDGES, s.edge, (v) => { s.edge = v; changed(true); }),
      choice('screens', 'Screens', '', [['main', 'Main screen'], ['others', 'The other screens'], ['all', 'Every screen']], s.screens, (v) => { s.screens = v; changed(); }),
      choice('show', 'When it shows', 'Hide: it comes when the pointer touches its edge. The wait, stay and slide times are those on the Taskbar page.', SHOWS, s.show, (v) => { s.show = v; if (v !== 'always') s.reserve = false; changed(true); }),
      s.show === 'always' ? toggle('reserve', 'Windows maximise beside it', 'Off: it floats over them.', s.reserve, (v) => { s.reserve = v; changed(); }) : null,
      toggle('whole', 'The whole edge brings it out', 'Off: each group comes out only where it is.', s.whole_edge, (v) => { s.whole_edge = v; changed(); }),
      slider('thickness', onSide(s.edge) ? 'Width' : 'Height', 'At 100% scaling.', s, 'thickness', 20, 200),
      slider('icon', 'Icon size', 'At most 12 less than the strip, so the dots of open windows have room.', s, 'icon', 12, 128),
      slider('grow', 'Icon growth', 'How large an icon gets under the pointer.', s, 'grow', 100, 250, (v) => (v === 100 ? 'Off' : v + '%'), 5),
      s.grow > 100 ? slider('reach', 'Growth reaches', 'How many neighbours swell with it.', s, 'reach', 10, 60, (v) => (v / 10).toFixed(1) + ' icons', 5) : null,
      s.grow > 100 ? slider('grow_in', 'Growing takes', 'Not when animations are off in Windows.', s, 'grow_in_ms', 0, 1000, DockLook.ms, 10) : null,
      s.grow > 100 ? slider('grow_out', 'Getting small again takes', 'Longer than growing leaves a trail of larger icons behind the pointer.', s, 'grow_out_ms', 0, 1000, DockLook.ms, 10) : null,
      slider('margin', 'Gap to the screen edge', '', s, 'margin', 0, 80),
      slider('split', 'Gap between groups', '', s, 'split', 0, 400),
      slider('ends', 'Kept free at both ends', '', s, 'ends', 0, 400),
      toggle('fill', 'Background along the whole edge', 'Off: only as long as its groups.', s.fill, (v) => { s.fill = v; changed(); }),
      ...skinRows('strip', s.skin));
  }

  function status() {
    if (state.error) return el('div', { class: 'banner bad', role: 'status' }, el('span', {}, state.error));
    if (state.dock.on && state.escape_taken) return el('div', { class: 'banner bad', role: 'status' }, el('span', {}, DockLook.wayBack(state)));
    if (state.waiting) return el('div', { class: 'banner', role: 'status' }, el('span', {}, state.waiting), key('Sign out of Windows', signOut));
    if (state.dock.on && state.stays) return el('div', { class: 'banner', role: 'status' }, el('span', {}, state.stays));
    return null;
  }
  async function layout(id) {
    if (id === state.dock.layout) return;
    if (state.dock.layout === 'own' && !(await confirmBox('Replace your own layout?', ['This takes the place of the strips, groups and pieces you have now. Your pinned apps stay.', 'To keep it, cancel and save it to a file first.'], 'Replace it', true))) return;
    at = group = 0;
    ask('dock_layout', { id });
  }
  async function exported() {
    try {
      const url = URL.createObjectURL(new Blob([await invoke('dock_export')], { type: 'application/json' }));
      const a = el('a', { href: url, download: 'dock layout.json' });
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch (e) { toast(e?.message ?? e, true); }
  }
  function imported() {
    const f = el('input', { type: 'file', accept: '.json,application/json' });
    f.onchange = async () => {
      const file = f.files[0];
      if (!file) return;
      if (file.size > 262144) { toast('This is not a dock layout from Ace Rig.', true); return; }
      at = group = 0;
      ask('dock_import', { text: await file.text() });
    };
    f.click();
  }

  function draw() {
    const body = $('#dock-body');
    if (!here() || !body || !state) return;
    clearTimeout(waiting);
    // A slider or the colour picker in use would be lost.
    if (inUse(body)) { waiting = setTimeout(draw, 200); return; }
    const d = state.dock, s = strips[at], top = page.scrollTop;
    redrawKeeping(body, () => body.replaceChildren(...[
      status(),
      el('div', { class: 'card' },
        toggle('on', 'Use Ace Rig\'s own dock', 'It takes the place of Windows\' taskbar, which is tucked away and comes straight back when you turn this off or Ace Rig closes. Start, Alt+Tab and the Windows key shortcuts keep working. Nothing is loaded into Windows Explorer.', d.on, turn),
        choice('escape', 'Emergency shortcut', DockLook.wayBack(state), state.escapes.map((k) => [k, k]), d.escape, (v) => ask('dock_escape', { key: v })),
        choice('reveal', 'Shortcut to the dock', DockLook.reveals(state), state.reveals.map((k) => [k, k || 'None']), d.reveal, (v) => ask('dock_reveal', { key: v })),
        toggle('with-start', 'Windows\' taskbar comes with Start', 'It shows while Start or search is open, and goes with them.', d.taskbar_with_start, (on) => ask('dock_with_start', { on }))),
      el('div', { id: 'dock-preview' }),
      el('h2', { class: 'group' }, 'Layout'),
      el('div', { class: 'card' },
        pickTiles('dock/layout', 'Ready-made layouts', d.layout === 'own' ? 'You have a layout of your own now.' : state.presets.find((p) => p.id === d.layout)?.about || '', state.presets.map((p) => [p.id, p.name, screen(p.strips, true)]), d.layout, layout),
        el('div', { class: 'actions' }, cassette(key('Save to a file', exported, 'btn-ghost'), key('Open a file', imported, 'btn-ghost'))),
        el('p', { class: 'muted small after' }, 'A saved layout holds how it looks and never your pinned apps.')),
      el('h2', { class: 'group' }, 'Strips'),
      tabs('Strips', strips.map((x) => x.name || x.id), at, (i) => { at = i; group = 0; draw(); preview(); }),
      el('div', { class: 'actions' },
        key('Add a strip', () => { strips.push({ ...structuredClone(strips[at] || state.presets[0].strips[0]), id: DockLook.fresh('strip', strips.map((x) => x.id)), name: 'New strip', groups: [], reserve: false }); at = strips.length - 1; group = 0; changed(true); }, 'btn-ghost'),
        strips.length > 1 ? key('Remove this strip', () => { strips.splice(at, 1); at = Math.max(0, at - 1); group = 0; changed(true); }, 'btn-ghost') : null),
      s ? stripCard(s) : null,
      ...(s ? [
        el('h2', { class: 'group' }, 'Groups'),
        s.groups.length ? tabs('Groups', s.groups.map((g) => g.name || g.id), group, (i) => { group = i; opened.clear(); draw(); }) : el('p', { class: 'muted' }, 'This strip is empty. Add a group, then put pieces in it.'),
        el('div', { class: 'actions' },
          key('Add a group', () => { s.groups.push({ id: DockLook.fresh('group', strips.flatMap((x) => x.groups.map((g) => g.id))), name: 'New group', place: 'center', gap: 6, pad: 8, show: null, skin: { ...NONE(), back: '#1a1b1ecc', radius: 16 }, pieces: [] }); group = s.groups.length - 1; changed(true); }, 'btn-ghost'),
          s.groups.length ? key('Remove this group', () => { s.groups.splice(group, 1); group = Math.max(0, group - 1); changed(true); }, 'btn-ghost') : null),
        groupCard(s)] : []),
      el('h2', { class: 'group' }, 'Pinned apps'),
      el('div', { class: 'card' },
        d.pins.length ? d.pins.map((p, i) => el('div', { class: 'dock-pin' }, el('span', {}, p.name || p.id, p.icon ? el('small', { class: 'muted' }, '  ' + fileName(p.icon)) : null), pictureKeys('pin-icon/' + i, 'icon of ' + (p.name || p.id), p.icon, (icon) => ask('dock_pin_icon', { id: p.id, icon }), 'Own icon'), orderKeys(d.pins, i, p.name || p.id, (pins) => ask('dock_pins', { pins })))) : el('p', { class: 'muted' }, 'None yet. Right-click an app on the dock and choose "Keep on the dock".')),
    ].filter(Boolean)));
    preview();
    page.scrollTop = top;
  }

  async function load() {
    try { take(await invoke('dock_state')); } catch (e) {
      $('#dock-body')?.replaceChildren(trouble(e, 'The dock needs a newer version of Ace Rig.', load));
      return;
    }
    draw();
  }
  function open() {
    page.replaceChildren(pageHead('Dock', 'Ace Rig\'s own dock and top bar, in the place of the Windows taskbar. Changes show at once.'),
      el('div', { id: 'dock-body', class: 'settings-body' }, reading('Reading the dock...')));
    ColourPicker.load().catch(() => {});
    return load();
  }
  // The dock changed by itself, as when an app was pinned on it.
  open.heard = (s) => { if (sending && here()) { state = { ...state, trial: s.trial, escape_taken: s.escape_taken, reveal_taken: s.reveal_taken, dock: { ...state.dock, on: s.dock.on, kept: s.dock.kept, escape: s.dock.escape, reveal: s.dock.reveal } }; trial(); } else { take(s); draw(); } };
  return open;
})();
