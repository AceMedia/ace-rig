// The Style pages: Looks and Windows. Both show one state from the core (src-tauri/src/style.rs),
// and every command answers with that state again.

// ---------- a small desktop as the choices would have it ----------
const SYSTEM_ACCENT = CSS.supports('color', 'AccentColor') ? 'AccentColor' : '#0078d4';
const paintOf = (v, windows) => (v === 'windows' ? windows : v === 'none' ? 'transparent' : v === 'accent' ? SYSTEM_ACCENT : v);

// The buttons come from the core as pixels, drawn by the same code as those on windows, so the
// preview cannot promise something else. Kept by everything they depend on.
const buttonArt = new Map();
function drawButtons(canvas, values, size, active, light, on = null, down = false) {
  const scale = size * (window.devicePixelRatio || 1), title = values['title_bar.colour'];
  const behind = /^#[0-9a-f]{6}$/i.test(title) ? [1, 3, 5].map((i) => parseInt(title.slice(i, i + 2), 16)) : light ? [243, 243, 245] : [32, 32, 34];
  const looks = Object.fromEntries(Object.entries(values).filter(([id]) => id.startsWith('buttons.')));
  const args = { values: looks, scale, active, on, down, behind }, name = JSON.stringify(args);
  if (buttonArt.size > 200) buttonArt.clear();
  if (!buttonArt.has(name)) buttonArt.set(name, invoke('style_buttons', args).catch(() => null));
  canvas.dataset.art = name;
  buttonArt.get(name).then((p) => {
    // A later question may have been answered first.
    if (!p || canvas.dataset.art !== name) return;
    canvas.width = p.width; canvas.height = p.height;
    canvas.style.width = `${140 * size}px`; canvas.style.height = `${30 * size}px`;
    const data = new Uint8ClampedArray(p.pixels.length / 2);
    for (let i = 0; i < data.length; i++) data[i] = parseInt(p.pixels.substr(i * 2, 2), 16);
    canvas.getContext('2d').putImageData(new ImageData(data, p.width, p.height), 0, 0);
  });
}
function buttonCanvas(values, size, active, light) {
  const canvas = el('canvas', { class: 'sty-keys', width: 1, height: 1 });
  const draw = (on, down) => drawButtons(canvas, values, size, active, light, on, down);
  draw();
  if (size === 1) {
    const at = (e) => { const x = e.offsetX; return x < 47 ? 0 : x < 93 ? 1 : 2; };
    canvas.onpointermove = (e) => draw(at(e), e.buttons === 1);
    canvas.onpointerdown = (e) => draw(at(e), true);
    canvas.onpointerup = (e) => draw(at(e), false);
    canvas.onpointerleave = () => draw();
  }
  return canvas;
}

// `mini` is the picture on a tile: a third of the size, one window and no words.
function stylePreview(values, mini) {
  const size = mini ? 0.5 : 1;
  const win = (which, title) => {
    const at = (f) => values[`outline.${which}.${f}`];
    const mode = values['title_bar.mode'], light = mode === 'light' || (mode === 'windows' && document.documentElement.dataset.theme === 'light');
    const round = { square: 0, small: 4 }[values['corners.style']] ?? 8, wide = at('thickness') * size, from = paintOf(at('colour'));
    const to = at('fade_to') === 'none' ? from : paintOf(at('fade_to'));
    const keys = values['buttons.style'] !== 'windows';
    const vars = `--round:${round * size}px;--wide:${wide}px;--edge-round:${at('follow') ? (round ? round * size + wide : 0) : 0}px;--glow:${at('glow') * size}px;--from:${from};--to:${to};--line:${paintOf(at('line'), light ? '#b8b8bc' : '#55565c')};--text:${paintOf(values['title_bar.text'], light ? '#1b1b1d' : '#f4f4f6')}`;
    const n = el('div', { class: 'sty-win ' + which + (light ? ' light' : ''), style: vars, 'data-glass': values['glass.backdrop'] },
      at('on') ? [at('glow') ? el('i', { class: 'sty-edge glow' }) : null, el('i', { class: 'sty-edge' })] : null,
      el('div', { class: 'sty-body' },
        el('div', { class: 'sty-title' }, el('span', {}, mini ? '' : title), keys ? buttonCanvas(values, size, which === 'active', light) : el('span', { class: 'sty-btns' }, el('i'), el('i'), el('i'))),
        el('div', { class: 'sty-text' }, el('i'), el('i'), el('i'))));
    // A colour covers the glass, as in Windows.
    if (values['title_bar.colour'] !== 'windows') n.style.setProperty('--title', paintOf(values['title_bar.colour']));
    return n;
  };
  return el('div', { class: 'sty-prev' + (mini ? ' mini' : ''), 'aria-hidden': 'true' }, mini ? null : win('others', 'Another window'), win('active', 'The window you are using'));
}

// ---------- what both pages share ----------
const Style = (() => {
  let state = null, waiting = 0, programs = [];
  const on = () => tab === 'looks' || tab === 'windows';
  const plainLook = () => Object.fromEntries(Object.entries(state.now).map(([id]) => [id, state.looks.find((l) => l.id === 'windows').values[id]]));
  // What is on its way counts as chosen, so a slider shows what it does while it is dragged.
  const live = () => ({ ...(state.on ? state.now : plainLook()), ...Object.fromEntries(Object.keys(state.now).filter((id) => drafts.has('style/' + id)).map((id) => [id, drafts.get('style/' + id)])) });
  const preview = () => $('#style-preview')?.replaceChildren(stylePreview(live()));
  const take = (next) => { if (next?.now) state = next; draw(); };
  const send = async (command, args, said) => {
    try { take(await invoke(command, args)); if (said) toast(said); return true; } catch (e) { toast(e?.message ?? e, true); draw(); return false; }
  };

  function draw() {
    const body = $('#style-body');
    if (!on() || !body || !state) return;
    clearTimeout(waiting);
    if (inUse(body)) { waiting = setTimeout(draw, 200); return; }
    const top = page.scrollTop;
    redrawKeeping(body, () => body.replaceChildren(...[
      state.trouble ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, state.trouble)) : null,
      ...(tab === 'looks' ? looks() : windows())].flat().filter(Boolean)));
    preview();
    page.scrollTop = top;
  }

  const nameOf = (id) => [...state.looks, ...state.mixes].find((l) => l.id === id)?.name ?? '';
  const reset = async () => {
    if (await confirmBox('Put everything back?', 'Windows get back the buttons, corners, lines, title bars and glass they had, and the outlines go. Your choices on the Style pages are cleared. Looks you saved and the programs you leave alone stay in their lists.', 'Put everything back')) send('style_reset', {}, 'Windows look the way they did');
  };
  const save = async () => {
    const own = state.chosen.startsWith('mix:') ? nameOf(state.chosen) : '';
    const v = await formBox('Save this mix', 'Everything set on the Style pages is kept under this name. Using the name of a look you saved replaces that look.', [{ id: 'name', label: 'Name', value: own || 'My mix' }], 'Save');
    if (v) send('style_save', { name: v.name }, 'Saved');
  };

  // ----- Looks -----
  function looks() {
    const s = state, all = [...s.looks, ...s.mixes];
    const master = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Style my windows', 'data-k': 'style-on' });
    master.checked = s.on;
    master.onchange = () => send('style_set', { id: 'on', value: master.checked });
    const words = s.looks.find((l) => l.id === s.chosen)?.words ?? 'One of your own.';
    return [
      el('div', { class: 'card' }, el('div', { class: 'field' },
        el('div', {}, el('div', { class: 'name' }, 'Style my windows'), el('div', { class: 'help' }, 'Off: windows look the way Windows and their programs have them. Your choices are kept.')), el('label', {}, master))),
      el('h2', { class: 'group' }, 'Ready-made looks'),
      el('div', { class: 'card' },
        pickTiles('look', !s.on ? 'Choose a look' : s.changed ? `${nameOf(s.chosen)}, changed` : nameOf(s.chosen), !s.on ? 'Choosing one turns styling on.' : s.changed ? 'You have changed parts of it. Choosing it again starts afresh.' : words,
          s.looks.map((l) => [l.id, l.name, stylePreview(l.values, true)]), s.on && !s.changed ? s.chosen : '', (id) => send('style_choose', { id })),
        el('p', { class: 'muted small' }, 'A look sets window buttons, corners, outlines, title bars and glass. The dock is set on the Taskbar page.')),
      el('h2', { class: 'group' }, 'Your mix'),
      el('div', { class: 'card' },
        s.parts.map((p) => {
          const input = el('select', { 'data-ace': true, 'aria-label': p.name, 'data-k': 'part/' + p.id }, all.map((l) => el('option', { value: l.id }, l.id === 'windows' ? 'As Windows has it' : l.name)));
          if (!p.from) input.prepend(el('option', { value: '', disabled: true }, 'Set by hand'));
          input.value = p.from;
          input.onchange = () => send('style_part', { part: p.id, from: input.value });
          return el('div', { class: 'field control', role: 'group', 'aria-label': p.name }, el('div', {}, el('div', { class: 'name' }, p.name)), input);
        }),
        el('div', { class: 'actions after' }, cassette(key('Change the details', () => go('windows'), 'btn-ghost'), key('Save this mix', save)))),
      el('h2', { class: 'group' }, 'Saved looks'),
      el('div', { class: 'card' },
        s.mixes.length ? s.mixes.map(savedRow) : el('p', { class: 'muted' }, 'None yet. Save your mix, or import a look someone sent you.'),
        el('div', { class: 'actions after' }, cassette(key('Import a look', importLook, 'btn-ghost'), key('Export what is set now', () => exportLook(''), 'btn-ghost')))),
    ];
  }

  function savedRow(l) {
    const used = state.on && state.chosen === l.id && !state.changed;
    const keys = [
      ['use', 'Use', () => send('style_choose', { id: l.id })],
      ['export', 'Export', () => exportLook(l.id)],
      ['rename', 'Rename', async () => { const v = await formBox('Rename ' + l.name, 'Only the name changes.', [{ id: 'name', label: 'Name', value: l.name }], 'Rename'); if (v) send('style_rename', { id: l.id, name: v.name }); }],
      ['delete', 'Delete', async () => { if (await confirmBox(`Delete ${l.name}?`, 'Your windows stay as they are. Only the saved look goes, and it cannot be brought back.', 'Delete', true)) send('style_delete', { id: l.id }); }],
    ].filter(([id]) => id !== 'use' || !used).map(([id, label, run]) => { const b = key(label, run, 'btn-ghost'); b.dataset.k = `${l.id}/${id}`; b.setAttribute('aria-label', `${label}: ${l.name}`); return b; });
    return el('div', { class: 'field sty-saved' }, el('div', { class: 'sty-named' }, stylePreview(l.values, true), el('div', { class: 'name' }, l.name, used ? [' ', el('span', { class: 'pill on' }, 'IN USE')] : null)), el('div', { class: 'actions end' }, cassette(keys)));
  }

  async function exportLook(id) {
    try { toast('Saved as ' + await invoke('style_export', { id })); } catch (e) { toast(e?.message ?? e, true); }
  }
  function importLook() {
    const input = el('input', { type: 'file', accept: '.json,application/json' });
    input.onchange = async () => {
      const file = input.files[0];
      if (!file) return;
      // The core checks as well. This only saves reading a film.
      if (file.size > 65536) { toast('That file is too large to be a look.', true); return; }
      try {
        const [next, leftOut] = await invoke('style_import', { text: await file.text() });
        take(next);
        const name = next.mixes.at(-1)?.name;
        if (!leftOut.length) { toast(`${name} is in your saved looks`); return; }
        const close = openBox(`${name} was added`, () => close(), el('p', {}, 'Some of it was left out:'), el('p', {}, leftOut.join('\n')), el('div', { class: 'actions' }, cassette(key('OK', () => close()))));
        $('.scrim .btn, .scrim button')?.focus();
      } catch (e) { toast(e?.message ?? e, true); }
    };
    input.click();
  }

  // ----- Windows -----
  const ctx = {
    key: 'style', redraw: () => draw(),
    set: async (c, v) => { const next = await invoke('style_set', { id: c.id, value: v }); if (next?.now) state = next; },
  };
  function windows() {
    const s = state;
    return [
      s.on ? null : el('div', { class: 'banner', role: 'status' }, el('span', {}, 'Styling is off. Changing anything here turns it on.')),
      ...controlList(s.controls, ctx),
      ...buttonNotes(),
      el('p', { class: 'muted small after' }, 'Outlines and corners are for every window with a title bar or an edge to size it by. Title bar and glass settings only show in programs that use Windows\' own title bar: browsers and many newer apps draw their own over it. A program that had chosen its own colours may need restarting to get them back.'),
      el('h2', { class: 'group' }, 'Programs to leave alone'),
      el('div', { class: 'card' },
        el('p', { class: 'muted' }, 'These keep the look they came with. Full-screen games and programs run as administrator are always left alone.'),
        s.skip.map((name) => { const b = key('Remove', () => send('style_skip', { name, skip: false }), 'btn-ghost'); b.dataset.k = 'skip/' + name; b.setAttribute('aria-label', 'Remove: ' + name); return el('div', { class: 'field app-row' }, el('div', { class: 'name' }, name), el('div', { class: 'actions end' }, cassette(b))); }),
        addProgram()),
    ];
  }
  // What the button choices cannot do, said where people look for it.
  function buttonNotes() {
    if (!state.on || state.now['buttons.style'] === 'windows') return [];
    const left = state.buttons_left ?? [];
    return [
      el('h2', { class: 'group' }, 'Windows\' own buttons'),
      el('div', { class: 'card' },
        el('p', { class: 'muted' }, 'Ace Rig draws its buttons where the title bar is one plain colour and Windows says for certain where the buttons are. Browsers, Office, File Explorer and other programs that draw their own title bar keep theirs for now.'),
        left.length ? el('ul', { class: 'sty-left', 'aria-label': 'Open programs that keep their own buttons' }, left.map(([name, why]) => el('li', {}, el('div', { class: 'name' }, name), el('div', { class: 'help' }, why)))) : el('p', { class: 'muted small' }, 'No open program is listed right now.')),
    ];
  }
  function addProgram() {
    const input = el('input', { type: 'text', 'data-ace': true, placeholder: 'notepad.exe', 'aria-label': 'Program to leave alone', 'data-k': 'skip-name', spellcheck: 'false' });
    const add = async () => { if (await send('style_skip', { name: input.value, skip: true })) input.value = ''; };
    input.onkeydown = (e) => { if (e.key === 'Enter') add(); };
    const open = programs.filter((p) => !state.skip.includes(p));
    const pick = open.length ? el('select', { 'data-ace': true, 'aria-label': 'Programs open now', 'data-k': 'skip-open' }, el('option', { value: '' }, 'Open now...'), open.map((p) => el('option', { value: p }, p))) : null;
    if (pick) pick.onchange = () => { input.value = pick.value; };
    return el('div', { class: 'row-input sty-add' }, pick, input, cassette(key('Leave alone', add, 'btn-ghost')));
  }

  function show(title, text) {
    page.replaceChildren(
      pageHead(title, text, (() => { const b = key('Put everything back', reset, 'btn-ghost'); return b; })()),
      el('div', { id: 'style-preview' }), el('div', { id: 'style-body', class: 'settings-body' }, reading('Reading how windows look...')));
    $('#style-body').addEventListener('input', () => state && preview());
    const start = async () => {
      try {
        if (tab === 'windows') programs = await invoke('style_programs').catch(() => []);
        take(await invoke('style_state'));
      } catch (e) { if (on()) $('#style-body')?.replaceChildren(trouble(e, 'Styling windows needs a newer version of Ace Rig.', start)); }
    };
    start();
  }
  return { show, preview };
})();

const stylePages = {
  looks: () => Style.show('Looks', 'How your windows look. Start from a ready-made look, then swap any part.'),
  windows: () => Style.show('Windows', 'Buttons, outlines, corners, title bars and glass. Changes apply at once to every open window.'),
};