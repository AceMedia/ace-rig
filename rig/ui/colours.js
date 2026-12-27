// The Colours page: Ace Rig's own accent, the colours of Windows that can be set, and the
// colours kept for the picker.
const coloursPage = (() => {
  let win = null, waiting = 0;
  const here = () => tab === 'colours';
  const ctx = {
    key: 'colours', slow: true, redraw: () => draw(), unset: 'Nothing is chosen, so Windows uses its own.',
    set: async (c, v) => { win = await invoke('colours_windows_set', { id: c.id, value: v }); applyTheme(settings.theme); },
    undo: async (c) => { win = await invoke('colours_windows_undo', { id: c.id }); applyTheme(settings.theme); },
    canUndo: (c) => win.changed.includes(c.id),
    older: (c) => {
      if (!(c.id in (win.older ?? {}))) return null;
      const v = win.older[c.id], words = v === 'auto' ? ' (from the wallpaper)' : v ? ` (${v})` : '';
      return { label: 'Use the colour from before Ace Rig' + words, run: async () => { win = await invoke('colours_windows_undo_all', { id: c.id }); applyTheme(settings.theme); } };
    },
  };
  function blocked() {
    const go = key('Go on without them', async () => { try { win = await invoke('colours_windows_go_on'); } catch (e) { toast(e?.message ?? e, true); } draw(); });
    go.dataset.k = 'colours/go-on';
    return el('div', { class: 'card', role: 'status' }, el('b', {}, 'Your old colours of Windows are not known'), el('p', { class: 'muted' }, win.blocked), el('div', { class: 'actions after' }, cassette(go)));
  }
  function own() {
    const field = ColourPicker.field({
      label: 'Colour of Ace Rig', k: 'colours/own', value: settings.accent ?? '', start: '#ff4fd8',
      words: [{ value: '', label: 'Ace Rig\'s own pink' }, { value: 'windows', label: 'Windows accent colour' }],
      oninput: (v) => paintAccent(Colours.isColour(v) ? v : null),
      onchange: async (v) => { settings.accent = v; await act(invoke('save_settings', { settings })); applyTheme(settings.theme); },
    });
    return el('div', { class: 'field control', role: 'group', 'aria-label': 'Colour of Ace Rig' },
      el('div', {}, el('div', { class: 'name' }, 'Colour of Ace Rig'), el('div', { class: 'help' }, 'Keys, marks and charts in this window, the tray menu, the tray charts and the live wallpaper. Made a little lighter or darker where it could not be seen, so text stays easy to read.')), field);
  }
  function saved() {
    const list = ColourPicker.kept().saved, keep = async (next) => { try { await ColourPicker.save(next); } catch (e) { toast(e?.message ?? e, true); } draw(); };
    const add = key('Add a colour', () => ColourPicker.open({ label: 'New colour', value: '#ff4fd8', back: null, alpha: true, gradient: true, live: false, anchor: add, k: 'colours/add', onchange: (v) => v && keep([...list, v]) }), 'btn-ghost');
    add.dataset.k = 'colours/add';
    return el('div', { class: 'card' },
      list.length ? el('div', { class: 'cp-saved' }, list.map((c, i) => {
        const b = el('button', { type: 'button', class: 'cp-open', 'data-k': 'colours/saved' + i, 'aria-label': 'Remove ' + Colours.words(c), title: 'Remove', onclick: () => keep(list.filter((x) => x !== c)) }, ColourPicker.chip(c), el('span', {}, Colours.isGradient(c) ? 'Gradient' : c));
        return b;
      })) : el('p', { class: 'muted' }, 'None yet. Save one here or in any colour picker.'),
      el('p', { class: 'muted small after' }, list.length ? 'These are in every colour picker. Press one to remove it.' : 'Saved colours are in every colour picker.'),
      el('div', { class: 'actions after' }, cassette(add)));
  }
  function draw() {
    const body = $('#colours-body');
    if (!here() || !body) return;
    clearTimeout(waiting);
    if (inUse(body)) { waiting = setTimeout(draw, 200); return; }
    const top = page.scrollTop;
    redrawKeeping(body, () => body.replaceChildren(
      el('h2', { class: 'group' }, 'Ace Rig'), el('div', { class: 'card' }, own()),
      ...(win?.blocked ? [blocked()] : []), ...(win?.controls ? [...controlList(win.controls, ctx), el('div', { class: 'card', role: 'note' }, el('b', {}, 'These colours stay without Ace Rig'), el('p', { class: 'muted' }, 'They belong to Windows, so they stay when you quit or uninstall Ace Rig. To have your old ones again, press "Put back as it was" under each colour first. It goes back to what you had just before. If that was not your very first colour, "Use the colour from before Ace Rig" is there too.')), el('div', { class: 'card' }, el('b', {}, 'What Windows does not let anyone set'), el('ul', { class: 'cannot' }, win.cannot.map((t) => el('li', {}, t))))] : [el('h2', { class: 'group' }, 'Windows\' own colours'), trouble(win?.error ?? '', 'Setting the colours of Windows needs a newer version of Ace Rig.', load)]),
      el('h2', { class: 'group' }, 'Saved colours'), saved()));
    page.scrollTop = top;
  }
  async function load() {
    await ColourPicker.load().catch(() => {});
    try { win = await invoke('colours_windows'); } catch (error) { win = { error }; }
    draw();
  }
  return () => {
    page.replaceChildren(pageHead('Colours', 'One picker for everything, with colours you keep. The colours of Windows change once you press Done.'),
      el('div', { id: 'colours-body', class: 'settings-body' }, reading('Reading the colours...')));
    load();
  };
})();