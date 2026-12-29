// The voice typing button over chosen apps, on the Window tools page (dictate.rs).
function dictateSection() {
  const body = el('div', { class: 'card', id: 'dictate' }, el('p', { class: 'muted' }, 'Reading the voice typing button...'));
  const corners = [['top_left', 'Top left'], ['top_right', 'Top right'], ['bottom_left', 'Bottom left'], ['bottom_right', 'Bottom right']];
  const looks = [['disc', 'Accent disc'], ['light', 'Plain, light icon'], ['dark', 'Plain, dark icon']];
  const fresh = (process) => ({ process, on: true, corner: 'bottom_right', x: 16, y: 80, look: 'disc' });
  let d = { on: false, apps: [] }, running = [];
  // A row whose program has not been named yet stays on the page and is not saved.
  const save = async () => {
    const drafts = d.apps.filter((a) => !a.process);
    try { d = await invoke('dictate_set', { dictate: { on: d.on, apps: d.apps.filter((a) => a.process) } }); } catch (e) {
      toast(e, true);
      try { d = await invoke('dictate_state'); } catch { /* keeps what is shown */ }
    }
    d.apps.push(...drafts);
    draw();
  };
  const plain = (name) => name.trim().toLowerCase().replace(/\.exe$/, '');
  const draw = () => {
    const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Show a voice typing button' });
    on.checked = !!d.on; on.onchange = () => { d.on = on.checked; save(); };
    const head = el('div', { class: 'row-edit head' }, [['Program', 3], ['Corner', 2], ['Look', 2], ['From the side', 1], ['From the top or bottom', 1], ['On', 1]].map(([n, w]) => el('div', { class: 'cell pixel muted', style: `flex:${w}` }, n)), el('div', { class: 'cell end' }));
    const rows = d.apps.map((a, i) => {
      const name = el('input', { type: 'text', 'data-ace': true, value: a.process, 'aria-label': 'Program name', placeholder: 'Program name, for example Discord.exe', spellcheck: 'false' });
      name.onchange = () => { a.process = name.value.trim(); save(); };
      const corner = el('select', { 'data-ace': true, 'aria-label': 'Corner' }, corners.map(([v, t]) => el('option', { value: v }, t)));
      corner.value = a.corner; corner.onchange = () => { a.corner = corner.value; save(); };
      const look = el('select', { 'data-ace': true, 'aria-label': 'Look' }, looks.map(([v, t]) => el('option', { value: v }, t)));
      look.value = a.look || 'disc'; look.onchange = () => { a.look = look.value; save(); };
      const far = (prop, label) => {
        const n = el('input', { type: 'number', 'data-ace': true, min: 0, max: 2000, value: a[prop], 'aria-label': label });
        n.onchange = () => { a[prop] = Math.min(2000, Math.max(0, Math.round(Number(n.value) || 0))); save(); };
        return el('div', { class: 'cell', style: 'flex:1' }, n);
      };
      const one = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': `Show the button over ${a.process || 'this program'}` });
      one.checked = !!a.on; one.onchange = () => { a.on = one.checked; save(); };
      return el('div', { class: 'row-edit' },
        el('div', { class: 'cell', style: 'flex:3' }, name), el('div', { class: 'cell', style: 'flex:2' }, corner), el('div', { class: 'cell', style: 'flex:2' }, look),
        far('x', 'Distance from the side'), far('y', 'Distance from the top or bottom'),
        el('div', { class: 'cell', style: 'flex:1' }, el('label', {}, one)),
        el('div', { class: 'cell end' }, key('Remove', () => { d.apps.splice(i, 1); save(); }, 'btn-ghost')));
    });
    const left = running.filter((p) => !d.apps.some((a) => plain(a.process) === plain(p)));
    const pick = el('select', { 'data-ace': true, 'aria-label': 'Add a program that is running now' }, el('option', { value: '' }, left.length ? 'Add a program that is running now...' : 'No other program has a window open'), left.map((p) => el('option', { value: p }, p)));
    pick.onchange = () => { if (pick.value) { d.apps.push(fresh(pick.value)); save(); } };
    body.replaceChildren(
      el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Show a voice typing button'), el('div', { class: 'help' }, 'A small microphone at a corner of the apps listed here, while one of them is in front. Pressing it starts Windows voice typing where you were typing, the same as Win+H.')), el('label', {}, on)),
      d.apps.length ? [head, ...rows] : el('p', { class: 'muted' }, 'No app is chosen yet, so nothing is shown.'),
      el('div', { class: 'actions', style: 'margin-top:10px' }, pick, key('Add by name', () => { d.apps.push(fresh('')); draw(); }, 'btn-ghost')),
      el('p', { class: 'muted' }, 'A program is named as Task Manager shows it, with or without .exe. Distances are in pixels from the chosen corner of the window. A plain icon has no disc, so it can sit among the icons an app already has: light for a dark app, dark for a light one. The button is hidden over full-screen games, while the app is minimised and when another window lies over its place. Ace Rig draws it over the app and adds nothing to the app itself.'));
  };
  (async () => {
    try { d = await invoke('dictate_state'); } catch { body.replaceChildren(el('p', { class: 'muted' }, 'The voice typing button needs a newer version of Ace Rig.')); return; }
    draw();
    try { running = await invoke('dictate_programs'); draw(); } catch { /* the list can still be filled in by name */ }
  })();
  return [el('h2', { class: 'group' }, 'Voice typing button'), body];
}
