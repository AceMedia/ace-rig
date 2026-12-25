// The Notifications section of the Taskbar page: where Windows' pop-ups go (src-tauri/src/notify.rs).
const SPOTS = [['top-left', 'Top left'], ['top', 'Top middle'], ['top-right', 'Top right'], ['bottom-left', 'Bottom left'], ['bottom', 'Bottom middle'], ['bottom-right', 'Bottom right']];
const notices = { state: null, edge: 'bottom', timer: 0 };

function notifySection() {
  const root = el('div', { id: 'notify-body' });
  invoke('notify_state').then((s) => { notices.state = s; drawNotices(); }).catch((e) => root.replaceChildren(el('h2', { class: 'group' }, 'Notifications'), trouble(e, 'This build cannot place notifications.')));
  invoke('taskbar_state').then((s) => { notices.edge = s.edge; drawNotices(); }).catch(() => {});
  return root;
}

async function changeNotices(change) {
  clearTimeout(notices.timer);
  try { notices.state = await invoke('notify_change', { change }); } catch (e) { toast(e, true); }
  drawNotices();
}

function drawNotices() {
  const root = $('#notify-body'), s = notices.state;
  if (!root || !s) return;
  // Redrawing under a slider being dragged would drop it, so wait until it is let go.
  if ($('input[type="range"]:active', root)) { addEventListener('pointerup', () => setTimeout(drawNotices, 50), { once: true }); return; }
  const field = (label, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), help ? el('div', { class: 'help' }, help) : null), control);

  const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Keep notifications clear of the taskbar', 'data-k': 'notify-on' });
  on.checked = s.on;
  on.onchange = () => changeNotices({ on: on.checked });

  // One set of choices: six places on the picture, and Windows' own below it.
  const order = [...SPOTS.map(([v]) => v), 'auto'], radios = {};
  const radio = (v, cls, ...inside) => (radios[v] = el('button', {
    type: 'button', role: 'radio', class: cls, 'aria-checked': String(s.spot === v), tabindex: s.spot === v ? 0 : -1, disabled: !s.on, 'data-k': 'notify-' + v, 'data-spot': v,
    onclick: () => { if (s.spot !== v) changeNotices({ spot: v }); },
    onkeydown: (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = radios[order[(order.indexOf(v) + step + order.length) % order.length]];
      next.focus(); next.click();
    },
  }, inside));
  const picture = el('div', { class: 'notify-screen', 'data-edge': notices.edge }, el('div', { class: 'notify-bar', 'aria-hidden': 'true' }),
    el('div', { class: 'notify-spots' }, SPOTS.map(([v, label]) => { const b = radio(v, 'notify-spot'); b.setAttribute('aria-label', label); b.title = label; return b; })));
  const auto = radio('auto', 'tile notify-auto', el('span', {}, 'Where Windows puts it, clear of the taskbar'));
  const now = s.spot === 'auto' ? 'Where Windows puts it' : SPOTS.find(([v]) => v === s.spot)?.[1];

  const out = el('b');
  const pad = el('input', { type: 'range', 'data-ace': true, min: 0, max: 60, step: 1, 'aria-label': 'Space around it', 'data-k': 'notify-padding', disabled: !s.on });
  pad.value = s.padding;
  const words = () => { out.textContent = pad.value === '0' ? 'None' : pad.value + ' px'; pad.setAttribute('aria-valuetext', out.textContent); };
  pad.oninput = words;
  pad.onchange = () => { words(); clearTimeout(notices.timer); const v = Number(pad.value); notices.timer = setTimeout(() => changeNotices({ padding: v }), 250); };
  words();

  const test = key('Show a test notification', async () => {
    test.disabled = true;
    try { await invoke('notify_test'); toast('Sent. If nothing shows, "Do not disturb" may be on in Windows.'); } catch (e) { toast(e, true); }
    test.disabled = false;
  }, 'btn-ghost');
  test.dataset.k = 'notify-test';

  redrawKeeping(root, () => root.replaceChildren(
    el('h2', { class: 'group' }, 'Notifications'),
    el('div', { class: 'card' },
      field('Keep notifications clear of the taskbar', 'Windows\' pop-ups move aside when the taskbar comes into view, and back when it hides. Off: they stay where Windows puts them.', el('label', {}, on)),
      el('div', { class: 'field stack' + (s.on ? '' : ' waiting') },
        el('div', {}, el('div', { class: 'name' }, 'Where they appear: ', el('span', { class: 'notify-now' }, now)), el('div', { class: 'help' }, 'Pick a place on the screen.')),
        el('div', { class: 'notify-pick', role: 'radiogroup', 'aria-label': 'Where notifications appear' }, picture, auto)),
      el('div', { class: s.on ? '' : 'waiting' }, field('Space around it', 'Between a notification and the taskbar or the screen edge. In pixels at 100% scaling.', el('div', { class: 'slide' }, out, pad))),
      field('Try it', 'Sends one notification from Ace Rig.', el('div', { class: 'actions end' }, test)))));
}

listen('notifications', (e) => { notices.state = e.payload; drawNotices(); });
listen('taskbar', (e) => { if (notices.edge !== e.payload.edge) { notices.edge = e.payload.edge; drawNotices(); } });
