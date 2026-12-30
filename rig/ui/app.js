// Ace Rig main window.
const win = T.window.getCurrentWindow();
const page = $('#page');
let snap = null;
let settings = null;
let tab = '';
const open = new Set(); // metric cards showing their detail

// Opens a dialog over the page. The page behind cannot be reached until it closes, and the
// keyboard goes back to where it was.
function openBox(title, onEscape, ...inside) {
  const back = document.activeElement;
  const scrim = el('div', { class: 'scrim', onkeydown: (e) => e.key === 'Escape' && onEscape() },
    el('div', { class: 'modal ace-controls', role: 'dialog', 'aria-modal': 'true', 'aria-label': title }, el('h3', {}, title), inside));
  document.body.append(scrim);
  $('.shell').inert = true;
  return () => { scrim.remove(); $('.shell').inert = !!$('.scrim'); if (back?.isConnected) back.focus({ preventScroll: true }); };
}

function confirmBox(title, body, okLabel = 'OK', danger = false) {
  return new Promise((resolve) => {
    const done = (v) => { close(); resolve(v); };
    const ok = key(okLabel, () => done(true), danger ? 'close' : '');
    const cancel = key('Cancel', () => done(false), 'btn-ghost');
    const close = openBox(title, () => done(false), ...[body].flat().map((p) => el('p', {}, p)), el('div', { class: 'actions' }, cassette(cancel, ok)));
    cancel.focus();
  });
}

// A whole setup as a file: the card on the Options page. What a file may hold, and what taking
// one may change, is decided in the core (setup.rs). The page only shows and asks.
let setupState = null, setupOpen = null, setupNote = [];
function setupCard() {
  const card = el('div', { class: 'card' });
  const say = (e) => toast(e?.message ?? e, true);
  const row = (name, help, ...rest) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, name), el('div', { class: 'help' }, help)), ...rest);
  const save = async (looksOnly) => {
    const what = looksOnly ? 'theme' : 'setup';
    const f = await formBox('Save a ' + what, (looksOnly ? 'It holds how Ace Rig looks.' : 'It holds how Ace Rig looks and behaves.') + ' Nothing that belongs to this PC goes into it: no pinned apps, shortcut keys, pictures, videos, towns or names of other computers.', [{ id: 'name', label: 'Name', value: '' }], 'Save');
    if (!f) return;
    try {
      const parts = setupState.parts.filter(([, , look]) => look || !looksOnly).map(([id]) => id);
      const { text, left_out: leftOut } = await invoke('setup_save', { name: f.name, parts });
      const url = URL.createObjectURL(new Blob([text], { type: 'application/json' }));
      el('a', { href: url, download: (f.name.replace(/[\\/:*?"<>|]/g, '').trim() || 'ace rig ' + what) + '.json' }).click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      setupNote = leftOut;
      draw();
    } catch (e) { say(e); }
  };
  const open = () => {
    const f = el('input', { type: 'file', accept: '.json,application/json' });
    f.onchange = async () => {
      const file = f.files[0];
      if (!file) return;
      if (file.size > 262144) { say('This is not a setup from Ace Rig.'); return; }
      try {
        const text = await file.text();
        const told = await invoke('setup_look', { text });
        setupOpen = { text, told, chosen: new Set(told.parts.map((p) => p.id)) };
        setupNote = [];
        draw();
      } catch (e) { say(e); }
    };
    f.click();
  };
  const settled = async (next) => {
    setupState = next;
    setupOpen = null;
    settings = await invoke('get_settings');
    applyTheme(settings.theme);
    applyCorners(settings.corners);
    Backdrop.set(settings.backdrop);
    pages.options();
    // A part that could not be changed, such as the window look before the window tools are up.
    if (next.trouble.length) toast('Not changed. ' + next.trouble.join(' '), true);
    return !next.trouble.length;
  };
  const take = async () => {
    try { if (await settled(await invoke('setup_take', { text: setupOpen.text, parts: [...setupOpen.chosen] }))) toast('Taken. What was set before is kept, below.'); } catch (e) { say(e); }
  };
  const undo = async () => {
    if (!(await confirmBox('Put back what was set before?', 'The parts that were taken go back to how they were. What you have changed since in the other parts stays.', 'Put it back'))) return;
    try { await settled(await invoke('setup_undo')); } catch (e) { say(e); }
  };
  const part = (o, p) => {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': p.name });
    input.checked = o.chosen.has(p.id);
    input.onchange = () => { if (input.checked) o.chosen.add(p.id); else o.chosen.delete(p.id); };
    return row(p.name, p.changes ? 'Different from what is set now.' : 'The same as what is set now.', el('label', {}, input));
  };
  const opened = (o) => [
    row(o.told.name ? '\u201c' + o.told.name + '\u201d' : 'The file you opened', o.told.parts.length ? 'Choose what to take. It never turns the dock, the dashboard or anything else on, and what is set now is kept so you can put it back.' : 'There is nothing in it that this version of Ace Rig can use.'),
    ...o.told.parts.map((p) => part(o, p)),
    o.told.unreadable.length ? el('p', { class: 'muted small' }, 'Could not be used: ' + o.told.unreadable.join(', ') + '.') : null,
    o.told.unknown.length ? el('p', { class: 'muted small' }, 'Not known to this version, and left alone: ' + o.told.unknown.join(', ') + '.') : null,
    el('div', { class: 'actions' }, cassette(key('Cancel', () => { setupOpen = null; draw(); }, 'btn-ghost'), o.told.parts.length ? key('Take what is chosen', take) : null)),
  ];
  const draw = () => {
    if (!setupState) return;
    card.replaceChildren(...[
      el('div', { class: 'field stack' },
        el('div', {}, el('div', { class: 'name' }, 'Keep how Ace Rig is set, or hand it on'), el('div', { class: 'help' }, 'A theme holds the looks: Ace Rig\'s own, the window look from the Style pages, your kept colours, the dock layout, the taskbar\'s size and shape, the wallpaper scene and the dashboard pages. A setup holds how Ace Rig behaves as well.')),
        el('div', { class: 'actions' }, cassette(key('Save a theme', () => save(true), 'btn-ghost'), key('Save a setup', () => save(false), 'btn-ghost'), key('Open a file', open, 'btn-ghost')))),
      setupNote.length ? row('Left out of the file', setupNote.join(' ')) : null,
      ...(setupOpen ? opened(setupOpen) : []),
      setupState.before !== null ? row('Before ' + (setupState.before ? '\u201c' + setupState.before + '\u201d' : 'the last setup you took'), 'What was set before you took it is kept on this PC.', key('Put it back', undo, 'btn-ghost')) : null,
    ].filter(Boolean));
  };
  if (setupState) draw();
  else invoke('setup_state').then((s) => { setupState = s; draw(); }).catch(() => {});
  return card;
}

// Signing in with TalkFuse: the heading and the card on the Options page. The signing in itself
// is done in the person's own browser and in the core (talkfuse.rs). No password is asked for
// here and no token ever reaches this page: it is only told who is signed in.
let fuseState = null, fuseDraw = null;
function fuseHeard(next) {
  fuseState = next;
  if (fuseDraw) fuseDraw();
}
function accountCard() {
  const card = el('div', { class: 'card' });
  const all = el('div', {}, el('h2', { class: 'group' }, 'TalkFuse account'), card);
  const say = (e) => toast(e?.message ?? e, true);
  const row = (name, help, ...rest) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, name), el('div', { class: 'help' }, help)), ...rest);
  const ask = (command) => async () => { try { fuseHeard(await invoke(command)); } catch (e) { say(e); } };
  const out = async () => {
    if (!(await confirmBox('Sign out of TalkFuse?', 'Ace Rig forgets the sign-in on this PC and tells TalkFuse to end it. Nothing else in Ace Rig changes.', 'Sign out'))) return;
    ask('talkfuse_sign_out')();
  };
  const draw = () => {
    const s = fuseState;
    // Shown when signing in is offered, and to anybody still signed in, so they can sign out.
    all.style.display = s && (s.offered || s.signed_in) ? 'contents' : 'none';
    if (!s) return;
    card.replaceChildren(...[
      s.waiting ? row('Waiting for your browser', 'Sign in on TalkFuse\'s page, which has opened in your browser, and say yes there. Ace Rig never sees your password.', key('Cancel', ask('talkfuse_cancel'), 'btn-ghost'))
        : s.signed_in ? row(s.name ? 'Signed in as ' + s.name : 'Signed in', 'TalkFuse tells Ace Rig your name and nothing more. Nothing is sent or fetched until you ask for it.', el('div', { class: 'actions' }, cassette(s.offered ? key('Check', ask('talkfuse_check'), 'btn-ghost') : null, key('Sign out', out, 'btn-ghost'))))
        : row('Not signed in', 'Signing in opens TalkFuse in your own browser. Ace Rig never asks for your password, and learns only your name.', key('Sign in with TalkFuse', ask('talkfuse_sign_in'))),
      s.note ? el('p', { class: 'muted small' }, s.note) : null,
    ].filter(Boolean));
  };
  fuseDraw = draw;
  draw();
  if (!fuseState) invoke('talkfuse_state').then(fuseHeard).catch(() => {});
  return all;
}

// A dialog with text fields. Resolves to { id: value } or null when cancelled.
function formBox(title, body, fields, okLabel = 'OK') {
  return new Promise((resolve) => {
    const inputs = {};
    const done = (v) => { close(); resolve(v); };
    const submit = () => done(Object.fromEntries(Object.entries(inputs).map(([id, i]) => [id, i.value.trim()])));
    const rows = fields.map((f) => {
      const i = inputs[f.id] = el('input', { type: f.number ? 'number' : 'text', 'data-ace': true, value: f.value ?? '', 'aria-label': f.label, spellcheck: 'false' });
      if (f.number) { i.min = 1; i.max = 16384; }
      i.onkeydown = (e) => { if (e.key === 'Enter') submit(); };
      return el('label', { class: 'form-row' }, el('span', {}, f.label), i, f.help ? el('small', {}, f.help) : null);
    });
    const cancel = key('Cancel', () => done(null), 'btn-ghost');
    const close = openBox(title, () => done(null), el('p', {}, body), ...rows, el('div', { class: 'actions' }, cassette(cancel, key(okLabel, submit))));
    // Dressing the fields moves them, which would drop the focus, so do that first.
    window.AceControls?.app?.scan($('.scrim'));
    Object.values(inputs)[0]?.focus();
  });
}

// A dialog that offers a few actions. Resolves to the chosen id or null.
function chooseBox(title, body, choices) {
  return new Promise((resolve) => {
    const done = (v) => { close(); resolve(v); };
    const cancel = key('Cancel', () => done(null), 'btn-ghost');
    const close = openBox(title, () => done(null), el('p', {}, body),
      el('div', { class: 'choices' }, choices.map((ch) => el('button', { type: 'button', class: 'settings-link', onclick: () => done(ch.id) }, el('span', {}, ch.label), el('small', {}, ch.help)))),
      el('div', { class: 'actions' }, cassette(cancel)));
    cancel.focus();
  });
}

function showDistroJob(job) {
  const box = $('#distro-job');
  if (!box) return;
  box.hidden = !job;
  if (!job) return;
  box.dataset.status = job.status;
  box.replaceChildren(
    el('b', {}, job.status === 'running' ? job.what + '...' : job.status === 'done' ? 'Done' : job.what + ' failed'),
    el('span', { class: 'muted' }, job.status === 'running' ? 'This can take several minutes for a large distro. You can keep using Ace Rig.' : job.message));
}

function stamp() {
  const d = new Date(), p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`;
}

async function distroTool(tool, d) {
  try {
    const def = await invoke('distro_defaults');
    if (tool === 'menu') {
      tool = await chooseBox(`Tools for ${d.name}`, `Disk now ${d.disk_bytes ? fmtGb(d.disk_bytes) : 'unknown'}${d.path ? ', stored in ' + d.path : ''}.`, [
        { id: 'export', label: 'Back up', help: 'Save to a file. The distro keeps running.' },
        { id: 'clone', label: 'Clone', help: 'A second copy under a new name.' },
        { id: 'move', label: 'Move', help: 'Put its disk in another folder. Shuts down WSL.' },
        { id: 'resize', label: 'Resize', help: 'Change how large its disk may grow. Shuts down WSL.' }]);
      if (!tool) return;
    }
    if (tool === 'export') {
      const v = await formBox(`Back up ${d.name}`, 'End the name in .tar to back up while the distro runs. A .vhdx copy of the disk only works when WSL is shut down.', [
        { id: 'file', label: 'Backup file', value: `${def.backup_dir}\\${d.name}-${stamp()}.tar` }], 'Back up');
      if (v) await invoke('distro_export', { name: d.name, file: v.file });
    } else if (tool === 'import') {
      const v = await formBox('Import a backup', 'Makes a new distro from a .tar or .vhdx backup. A .vhdx file is copied into the folder.', [
        { id: 'file', label: 'Backup file', value: def.backup_dir + '\\' },
        { id: 'name', label: 'Name for the new distro', value: '' },
        { id: 'folder', label: 'Folder for its disk', value: def.install_dir + '\\', help: 'Leave as it is to use a folder named after the distro.' }], 'Import');
      if (v) await invoke('distro_import', { name: v.name, file: v.file, folder: v.folder.endsWith('\\') ? v.folder + v.name : v.folder });
    } else if (tool === 'clone') {
      const v = await formBox(`Clone ${d.name}`, `Needs free space for a second copy, about ${d.disk_bytes ? fmtGb(d.disk_bytes) : 'the size of the distro'}, plus the same again while it works.`, [
        { id: 'name', label: 'Name for the copy', value: d.name + '-copy' },
        { id: 'folder', label: 'Folder for its disk', value: def.install_dir + '\\', help: 'Leave as it is to use a folder named after the copy.' }], 'Clone');
      if (v) await invoke('distro_clone', { name: d.name, newName: v.name, folder: v.folder.endsWith('\\') ? v.folder + v.name : v.folder });
    } else if (tool === 'move') {
      const v = await formBox(`Move ${d.name}`, `All of WSL will be shut down, and everything running in every distro ends. ` + runningList() + ` The disk then moves to the folder below, and the distros that were running start again.`, [
        { id: 'folder', label: 'New folder', value: `${def.install_dir}\\${d.name}` }], 'Shut down and move');
      if (v) await invoke('distro_move', { name: d.name, folder: v.folder });
    } else if (tool === 'resize') {
      const v = await formBox(`Resize ${d.name}`, `All of WSL will be shut down, and everything running in every distro ends. ` + runningList() + ` The distros that were running start again afterwards. The size is the most its disk may grow to, not the space it takes now. Making it smaller than what is in use fails and changes nothing.`, [
        { id: 'size', label: 'Largest size in GB', value: 1024, number: true }], 'Shut down and resize');
      if (v) await invoke('distro_resize', { name: d.name, sizeGb: Number(v.size) });
    }
  } catch (e) { toast(e, true); }
}

function runningList() {
  const r = (snap?.distros || []).filter((d) => d.state === 'Running').map((d) => d.name);
  return r.length ? 'Running now: ' + r.join(', ') + '.' : 'No distro is running.';
}
async function shutdown() {
  if (settings.confirm_shutdown && !(await confirmBox('Shut down WSL?', 'Everything running inside WSL will be stopped.\n' + runningList(), 'Shut down', true))) return;
  act(invoke('wsl_shutdown'), 'WSL shut down');
}
async function restart() {
  if (!(await confirmBox('Restart WSL?', 'Everything running inside WSL will be stopped, then WSL starts again with the saved settings.\n' + runningList(), 'Restart', true))) return;
  act(invoke('wsl_restart'), 'WSL restarting');
}

// ---------- navigation ----------
// Sections and their pages, in the order they are shown. `wsl` marks a section that is only
// there when WSL is installed.
const NAV = [
  { title: 'Home', items: [['overview', 'Overview'], ['specs', 'This PC'], ['dash', 'Dashboard'], ['remote', 'Computers']] },
  { title: 'Performance', items: [['graphics', 'Graphics'], ['power', 'Power'], ['gaming', 'Gaming']] },
  { title: 'Windows', items: [['taskbar', 'Taskbar'], ['dock', 'Dock'], ['tools', 'Window tools'], ['switches', 'Quick switches'], ['desktop', 'Explorer and desktop'], ['startup', 'Startup apps']] },
  { title: 'Style', items: [['looks', 'Looks'], ['windows', 'Windows'], ['colours', 'Colours']] },
  { title: 'Linux', wsl: true, items: [['distros', 'Distros'], ['limits', 'Limits'], ['wslconfig', 'WSL settings']] },
  { title: 'Automation', items: [['rules', 'Profiles and rules']] },
  { title: 'Ace Rig', items: [['options', 'Options'], ['about', 'About']] },
];
const needsWsl = (name) => NAV.some((s) => s.wsl && s.items.some(([id]) => id === name));

function buildNav() {
  $('#nav').replaceChildren(...NAV.map((s, i) => el('div', { class: 'nav-group', role: 'group', 'aria-labelledby': 'nav-' + i, 'data-wsl': !!s.wsl },
    el('span', { class: 'sect pixel', id: 'nav-' + i }, s.title),
    s.items.map(([id, label]) => el('button', { type: 'button', 'data-tab': id, onclick: () => go(id) }, label)))));
  // Tab reaches every page; the arrow keys are quicker.
  $('#nav').onkeydown = (e) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (!step) return;
    e.preventDefault();
    const all = $$('#nav button').filter((b) => b.offsetParent);
    all[(all.indexOf(document.activeElement) + step + all.length) % all.length].focus();
  };
}

// ---------- pages ----------
const pages = {
  ...systemPages,
  ...stylePages,
  colours: coloursPage,
  dock: dockPage,

  // The dashboard on a spare screen, and what is on it (dashedit.js).
  dash: dashPage,
  remote: remotePage,

  overview() {
    const pending = el('div', { class: 'banner hidden', id: 'ov-pending' },
      el('span', {}, 'WSL settings have changed since it started. They apply after a restart.'),
      key('Restart WSL', restart));
    const cards = Object.entries(METRICS).map(([id, m]) => el('section', {
      class: 'card metric', 'data-metric': id,
      onclick: (e) => { if (!e.target.closest('.detail')) toggleMetric(id); },
    },
      // The title is the button; a click anywhere on the card does the same.
      el('div', { class: 'metric-head' }, el('button', { type: 'button', class: 'pixel label expander', 'aria-expanded': String(open.has(id)) }, m.title), el('span', { class: 'part', 'data-part': '' })),
      el('div', { class: 'big' }, el('span', { 'data-big': '' }, '--'), ' ', el('small', { 'data-unit': '' })),
      el('div', { class: 'sub', 'data-sub': '' }),
      chartBox({ 'aria-label': m.title + ' history' }),
      el('div', { class: 'detail' + (open.has(id) ? '' : ' hidden'), 'data-detail': '' })));
    const wsl = el('section', { class: 'card wsl-tile hidden', id: 'ov-wsl', 'aria-label': 'Linux' },
      el('div', { class: 'metric-head' }, el('span', { class: 'pixel label' }, 'Linux'), el('span', { class: 'part', id: 'ov-legend' })),
      el('div', { class: 'big' }, el('span', { id: 'ov-wsl-big' }, '--')),
      el('div', { class: 'sub', id: 'ov-wsl-sub' }),
      el('div', { class: 'actions', id: 'ov-actions' }));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Overview'), el('p', { id: 'ov-line' }, ''))),
      pending, el('div', { class: 'board' }, ...cards, wsl));
  },

  async specs() {
    const body = el('div', { class: 'spec-grid' }, el('p', { class: 'muted' }, 'Reading this PC...'));
    let text = '';
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'This PC'), el('p', {}, 'What it is made of. Nothing here identifies the machine, so it is safe to share.')),
        el('div', { class: 'actions' }, key('Copy as text', () => text && act(navigator.clipboard.writeText(text), 'Specs copied')))),
      body);
    let d;
    try { d = await invoke('get_specs'); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); return; }
    if (tab !== 'specs') return;
    const gb = (b, dp = 0) => (b / GB).toFixed(dp) + ' GB';
    const list = (v) => (Array.isArray(v) ? v : v ? [v] : []);
    const groups = [
      ['System', [[[d.system.maker, d.system.model].filter(Boolean).join(' '), d.os.name + ' ' + d.os.arch, 'Version ' + d.os.version]]],
      ['Processor', list(d.cpu).map((c) => [c.name, `${c.cores} cores, ${c.threads} threads`, c.mhz ? (c.mhz / 1000).toFixed(1) + ' GHz base' : ''])],
      ['Graphics', list(d.gpu).map((g) => [g.name, g.vendor, g.width ? `${g.width} x ${g.height} at ${g.hz} Hz` : 'No display attached', 'Driver ' + g.driver])],
      ['Memory', [[gb(d.memory.total, 1) + ' installed', list(d.memory.sticks).length + ' modules'], ...list(d.memory.sticks).map((m) => [gb(m.size) + (m.mhz ? ' at ' + m.mhz + ' MHz' : ''), [m.maker, m.part].filter(Boolean).join(' ')])]],
      ['Drives', list(d.drives).map((v) => [v.name, [gb(v.size), v.kind !== 'Unspecified' ? v.kind : '', v.bus].filter(Boolean).join(', '), 'Health: ' + v.health])],
      ['Motherboard', [[[d.board.maker, d.board.model].filter(Boolean).join(' '), 'BIOS ' + d.board.bios]]],
    ];
    text = groups.map(([t, items]) => t + '\n' + items.map((i) => '  ' + i.filter(Boolean).join(' | ')).join('\n')).join('\n');
    body.replaceChildren(...groups.map(([t, items]) => el('section', { class: 'card' }, el('h3', {}, t),
      items.map((i) => { const [first, ...rest] = i.filter(Boolean); return el('div', { class: 'item' }, el('b', {}, first || 'Unknown'), rest.map((r) => el('span', {}, r))); }))));
  },

  async power() {
    const body = el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading power plans...'));
    const awake = el('div', {});
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Power'), el('p', {}, 'The Windows power plan decides how hard the processor is allowed to work. Switching takes effect at once and can be switched back here.'))),
      body, awake);
    switchCard(['keep_awake'], awake, 'Sleep');
    const show = (plans) => body.replaceChildren(...(plans.length ? plans.map((p) => el('div', { class: 'plan' },
      el('div', {}, el('b', {}, p.name), p.active ? [' ', el('span', { class: 'pill on' }, 'ACTIVE')] : null),
      p.active ? null : key('Switch to this', async () => { try { show(await invoke('set_power_plan', { guid: p.guid })); toast(p.name + ' is now active'); } catch (e) { toast(e, true); } }, 'btn-ghost')))
      : [el('p', { class: 'muted' }, 'Windows reported no power plans.')]));
    try { const plans = await invoke('get_power_plans'); if (tab === 'power') show(plans); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  async switches() {
    const body = el('div', {}, el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading Windows settings...')));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Quick switches'), el('p', {}, 'The Windows settings you flip most, in one place. Each switch shows what Windows has now; the Settings keys open the page for things Windows only lets you change there.'))),
      screensSection(), body, ...MicMix.section());
    const show = (board) => { if (tab === 'switches') body.replaceChildren(...switchRows(board, show, false, () => go('taskbar'))); };
    try { show(await invoke('get_switches')); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  async taskbar() {
    const body = el('div', { id: 'taskbar-body' }, el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading the taskbar...')));
    const reset = async () => {
      if (!(await confirmBox('Put everything back?', 'The taskbar goes back to how Windows draws it, where it was before Ace Rig moved it. Your choices on this page are cleared.', 'Put everything back'))) return;
      try { drawTaskbar(await invoke('taskbar_reset')); await changeNotices({ reset: true }); toast('The taskbar is back to Windows\' own'); } catch (e) { toast(e, true); }
    };
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Taskbar'), el('p', {}, 'Where the Windows taskbar sits, when it shows and how it looks. Changes apply at once.')),
        el('div', { class: 'actions' }, key('Put everything back', reset, 'btn-ghost'))),
      body, notifySection(), tweaksFor('taskbar', { quiet: true, pick: (l) => l.filter((c) => tweakPage(c) === 'taskbar').map((c) => ({ ...c, group: 'On the taskbar' })) }));
    try { drawTaskbar(await invoke('taskbar_state')); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  distros() {
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Distros'), el('p', {}, 'Every Linux distribution registered with WSL on this PC.'))),
      el('div', { class: 'card distros' }, el('table', {},
        el('thead', {}, el('tr', {}, el('th', {}, 'Name'), el('th', {}, 'State'), el('th', {}, 'Version'), el('th', { class: 'r' }, 'Disk'), el('th', {}, ''))),
        el('tbody', { id: 'distro-rows' }))),
      el('div', { class: 'card distro-job', id: 'distro-job', hidden: true }),
      el('div', { class: 'toolbar', style: 'margin-top:12px' }, cassette(key('Import a backup', () => distroTool('import'), 'btn-ghost'))),
      el('p', { class: 'muted', style: 'margin-top:12px' }, 'Back up saves a distro to a file while it keeps running. Clone makes a second copy under a new name. Move and Resize shut down all of WSL while they work, then start again the distros that were running. Nothing here deletes a distro.'));
    invoke('distro_job').then(showDistroJob).catch(() => {});
  },

  limits() {
    const totalGb = Math.round((snap?.host_mem_total || 16 * GB) / GB);
    const cores = snap?.cores || 4;
    const mem = Math.round(snap?.limit_mem_gb || Math.max(1, totalGb / 2));
    const cpu = snap?.limit_cpus || cores;
    const memIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: Math.max(2, totalGb - 2), value: Math.min(mem, totalGb - 2), 'aria-label': 'Memory limit in GB' });
    const cpuIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: cores, value: Math.min(cpu, cores), 'aria-label': 'Processor limit' });
    const memOut = el('b'), cpuOut = el('b');
    const show = () => { memOut.textContent = memIn.value + ' GB'; cpuOut.textContent = cpuIn.value + ' threads'; };
    memIn.oninput = cpuIn.oninput = show; show();
    const apply = async (m, c) => {
      let r;
      try { r = await invoke('set_limits_live', { memoryGb: Number(m), processors: Number(c) }); } catch (e) { toast(e, true); return; }
      memIn.value = m; cpuIn.value = c; show();
      liveOut.textContent = r.message;
      if (r.running && /restart is needed/.test(r.message)) {
        if (await confirmBox('Limit applied', r.message + '\nRestart WSL now for the rest? ' + runningList(), 'Restart now', true)) act(invoke('wsl_restart'), 'WSL restarting');
      } else toast(r.message);
    };
    const liveOut = el('p', { class: 'muted', role: 'status' }, 'While WSL runs, the processor limit takes hold at once, separately for terminal programs, user services and system services. A soft memory cap takes hold at once for services only: programs started from a terminal keep their memory until WSL restarts. Going above what WSL started with, and the hard memory limit, need a restart.');
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Limits'), el('p', {}, 'How much of this PC WSL may use.'))),
      el('div', { class: 'card' },
        el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Memory'), memOut), memIn,
        el('p', { class: 'muted' }, `This PC has ${totalGb} GB. Leave some for Windows and whatever else you run.`),
        el('div', { style: 'height:14px' }),
        el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Processors'), cpuOut), cpuIn,
        el('div', { class: 'actions', style: 'margin-top:14px' }, key('Apply', () => apply(memIn.value, cpuIn.value))), liveOut),
      el('h2', { class: 'group' }, 'Presets'),
      el('div', { class: 'card' }, el('div', { class: 'actions' }, cassette(
        (settings.presets || []).map((p) => key(`${p.name}  ${p.memory_gb} GB / ${p.processors}`, () => apply(p.memory_gb, p.processors), 'btn-ghost'))))));
  },

  async wslconfig() {
    const entries = await invoke('read_wslconfig');
    if (tab !== 'wslconfig') return;
    const current = (s, k) => entries.find((e) => e.section.toLowerCase() === s.toLowerCase() && e.key.toLowerCase() === k.toLowerCase())?.value ?? '';
    const changes = new Map();
    const saveBtn = key('Save changes', save); saveBtn.disabled = true;
    const note = (s, k, v, was, tag) => {
      if (v === was) changes.delete(s + '.' + k); else changes.set(s + '.' + k, { section: s, key: k, value: v === '' ? null : v });
      tag.textContent = changes.has(s + '.' + k) ? 'Changed, not saved' : '';
      saveBtn.disabled = !changes.size;
    };
    async function save() {
      if (!(await act(invoke('write_wslconfig', { changes: [...changes.values()] }), 'Saved to .wslconfig'))) return;
      if (snap?.wsl_running && (await confirmBox('Saved', 'These settings apply when WSL next starts.\nRestart WSL now? ' + runningList(), 'Restart now', true))) act(invoke('wsl_restart'), 'WSL restarting');
      go('wslconfig');
    }
    const groups = WSLCONFIG.flatMap((g) => [el('h2', { class: 'group' }, g.group), el('div', { class: 'card' }, g.items.map((it) => {
      const was = current(it.s, it.k);
      const tag = el('div', { class: 'changed' });
      let input;
      if (it.type === 'bool' || it.type === 'select') {
        const opts = it.type === 'bool' ? ['true', 'false'] : it.options;
        input = el('select', { 'data-ace': true, 'aria-label': it.label }, el('option', { value: '' }, `Default (${it.def})`), opts.map((o) => el('option', { value: o }, o)));
        input.value = opts.find((o) => o.toLowerCase() === was.toLowerCase()) ?? '';
        if (was && input.value === '') { input.append(el('option', { value: was }, was)); input.value = was; }
      } else {
        input = el('input', { type: 'text', 'data-ace': true, value: was, placeholder: it.def ? 'Default: ' + it.def : 'Not set', 'aria-label': it.label, spellcheck: 'false' });
      }
      input.oninput = input.onchange = () => {
        const v = input.value.trim();
        const bad = (it.type === 'number' && v && !/^-?\d+$/.test(v)) || (it.type === 'size' && v && !/^\d+(\.\d+)?\s*(GB|MB|KB|TB)?$/i.test(v));
        input.style.borderColor = bad ? 'var(--bad)' : '';
        if (bad) { tag.textContent = it.type === 'number' ? 'Needs a whole number' : 'Needs a size such as 8GB'; changes.delete(it.s + '.' + it.k); saveBtn.disabled = !changes.size; }
        else note(it.s, it.k, v, was, tag);
      };
      return el('div', { class: 'field' },
        el('div', {}, el('div', { class: 'name' }, it.label, el('code', {}, `[${it.s}] ${it.k}`)), el('div', { class: 'help' }, it.help), tag),
        input);
    }))]);
    const known = new Set(WSLCONFIG.flatMap((g) => g.items.map((i) => (i.s + '.' + i.k).toLowerCase())));
    const other = entries.filter((e) => !known.has((e.section + '.' + e.key).toLowerCase()));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'WSL settings'), el('p', {}, 'Global settings in .wslconfig. Only the lines you change are rewritten; comments and other keys stay.')), el('div', { class: 'actions' }, saveBtn)),
      ...groups,
      ...(other.length ? [el('h2', { class: 'group' }, 'Other keys in the file'), el('div', { class: 'card' }, other.map((e) => el('div', { class: 'field' }, el('div', { class: 'name' }, e.key, el('code', {}, `[${e.section}]`)), el('div', { class: 'mono' }, e.value))))] : []));
  },

  rules() {
    const s = settings;
    s.presets = s.presets || []; s.rules = s.rules || [];
    const save = () => act(invoke('save_settings', { settings: s }));
    const redraw = () => { save(); pages.rules(); };
    const text = (obj, prop, label, width) => {
      const i = el('input', { type: 'text', 'data-ace': true, value: obj[prop] ?? '', 'aria-label': label, placeholder: label, spellcheck: 'false' });
      i.onchange = () => { obj[prop] = i.value.trim(); redraw(); };
      return el('div', { class: 'cell', style: `flex:${width}` }, i);
    };
    const num = (obj, prop, label, max) => {
      const i = el('input', { type: 'number', 'data-ace': true, min: 1, max, value: obj[prop], 'aria-label': label });
      i.onchange = () => { obj[prop] = Math.min(max, Math.max(1, Math.round(Number(i.value) || 1))); redraw(); };
      return el('div', { class: 'cell', style: 'flex:1' }, i);
    };
    const pausing = (r) => canPause() && r.action === 'mode' && (s.modes?.find((m) => m.id === r.profile) || s.modes?.[0])?.wsl === 'pause';
    const pick = (obj, prop, label, opts, width) => {
      const i = el('select', { 'data-ace': true, 'aria-label': label }, opts.map(([v, t]) => el('option', { value: v }, t)));
      i.value = obj[prop];
      i.onchange = async () => {
        const was = obj[prop], before = pausing(obj);
        obj[prop] = i.value;
        // Nobody is there to ask when a game starts, so the question comes now.
        if (pausing(obj) && !before && !(await confirmBox('Pause WSL without asking?', `Each time ${obj.process || 'this program'} starts, this rule pauses WSL without asking you. ` + PAUSE_COSTS, 'Allow it', true))) obj[prop] = was;
        redraw();
      };
      return el('div', { class: 'cell', style: `flex:${width}` }, i);
    };
    const remove = (list, i, what) => key('Remove', () => { list.splice(i, 1); redraw(); }, 'btn-ghost');
    const totalGb = Math.round((snap?.host_mem_total || 16 * GB) / GB), cores = snap?.cores || 4;
    const watch = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Watch for these programs' });
    watch.checked = !!s.game_watch; watch.onchange = () => { s.game_watch = watch.checked; save(); };
    const head = (...names) => el('div', { class: 'row-edit head' }, names.map(([n, w]) => el('div', { class: 'cell pixel muted', style: `flex:${w}` }, n)), el('div', { class: 'cell end' }));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Profiles and rules'), el('p', {}, hasWsl(snap) ? 'Named limits for WSL, and what happens to WSL when a program such as a game starts.' : 'WSL is not installed on this PC, so only rules that turn on a gaming mode have an effect.'))),
      el('h2', { class: 'group' }, 'Profiles'),
      el('div', { class: 'card' },
        head(['Name', 3], ['Memory, GB', 1], ['Threads', 1]),
        s.presets.map((p, i) => el('div', { class: 'row-edit' }, text(p, 'name', 'Profile name', 3), num(p, 'memory_gb', 'Memory in GB', totalGb), num(p, 'processors', 'Threads', cores), el('div', { class: 'cell end' }, remove(s.presets, i)))),
        el('div', { class: 'actions', style: 'margin-top:10px' }, key('Add a profile', () => { s.presets.push({ name: 'New profile', memory_gb: Math.min(8, totalGb), processors: Math.max(1, Math.round(cores / 2)) }); redraw(); })),
        el('p', { class: 'muted' }, 'A profile sets how much of this PC WSL may use. Profiles appear as keys on the Limits page and in the WSL part of the tray menu.')),
      el('h2', { class: 'group' }, 'Rules'),
      el('div', { class: 'card' },
        el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Watch for these programs'), el('div', { class: 'help' }, 'When one starts, do what its rule says. Rules about WSL act only while WSL is running. Whatever a rule changes is put back when the program closes.')), el('label', {}, watch)),
        head(['Program', 3], ['What happens', 4], ['Profile', 2], ['On', 1]),
        s.rules.map((r, i) => {
          const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Rule enabled' });
          on.checked = !!r.enabled; on.onchange = () => { r.enabled = on.checked; save(); };
          if (r.action === 'mode' && !s.modes?.some((m) => m.id === r.profile)) r.profile = s.modes?.[0]?.id || '';
          if (r.action === 'live' && !s.presets.some((p) => p.name === r.profile)) r.profile = s.presets[0]?.name || '';
          return el('div', { class: 'row-edit' },
            text(r, 'process', 'Program name, for example vodka', 3),
            pick(r, 'action', 'What to do', [['ask', 'Ask what to do'], ['live', 'Apply a profile, no restart'], ['shutdown', 'Shut WSL down'], ['mode', 'Turn on a gaming mode'], ['none', 'Leave WSL alone']], 4),
            r.action === 'live' ? pick(r, 'profile', 'Profile', s.presets.map((p) => [p.name, p.name]), 2) : r.action === 'mode' ? pick(r, 'profile', 'Gaming mode', (s.modes || []).map((m) => [m.id, m.name]), 2) : el('div', { class: 'cell muted', style: 'flex:2' }, ''),
            el('div', { class: 'cell', style: 'flex:1' }, el('label', {}, on)),
            el('div', { class: 'cell end' }, remove(s.rules, i)));
        }),
        el('div', { class: 'actions', style: 'margin-top:10px' }, key('Add a rule', () => { s.rules.push({ process: '', action: 'ask', profile: s.presets[0]?.name || '', enabled: true }); redraw(); })),
        el('p', { class: 'muted' }, 'A program is named as Task Manager shows it, with or without .exe. Applying a profile without a restart limits processor time, and memory for services but not for programs started from a terminal. It cannot raise WSL above what it started with.' + (s.rules.some(pausing) ? ' A rule here turns on a mode that pauses WSL. It does so without asking.' : ''))));
  },

  options() {
    const s = settings;
    const save = () => act(invoke('save_settings', { settings: s }));
    const sw = (prop, label, help) => {
      const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label });
      input.checked = !!s[prop];
      input.onchange = () => { s[prop] = input.checked; save(); };
      return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('label', {}, input));
    };
    const sel = (prop, label, help, opts, num) => {
      const input = el('select', { 'data-ace': true, 'aria-label': label }, opts.map(([v, t]) => el('option', { value: v }, t)));
      input.value = String(s[prop]);
      input.onchange = () => { s[prop] = num ? Number(input.value) : input.value; save(); if (prop === 'theme') applyTheme(s.theme); };
      return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), input);
    };
    const markFile = { spliced: 'spliced', combined: 'combined', acemedia: 'acemedia', host: 'host' };
    const mark = (name, tint) => {
      const url = `url(marks/${markFile[name] || 'spliced'}.png)`;
      return el('span', { class: 'mark-prev', style: /^#[0-9a-f]{6}$/i.test(tint) ? `background:${tint};-webkit-mask-image:${url};mask-image:${url}` : `background-image:${url}` });
    };
    const tiles = (prop, label, help, opts, extra) => {
      const row = el('div', { class: 'tiles', role: 'radiogroup', 'aria-label': label }, opts.map(([v, t, preview]) =>
        el('button', { type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(String(s[prop]) === v), onclick: () => { s[prop] = v; save(); if (prop === 'theme') applyTheme(s.theme); if (prop === 'corners') applyCorners(v); if (prop === 'backdrop') Backdrop.set(v); pages.options(); } }, preview, el('span', {}, t))), extra);
      return el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), row);
    };
    const share = hasWsl(snap) ? ', with WSL\'s share picked out' : '';
    const known = ['', '#eeeef0', '#ff4fd8', '#f39510', '#3a86ff', '#4ade80', '#ffc23d'];
    const mine = !known.includes(s.tray_tint);
    const custom = el('button', { type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(mine), 'data-k': 'tray-tint' }, el('span', { class: 'colour', style: `background:${mine ? s.tray_tint : 'conic-gradient(#f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)'}` }), el('span', {}, 'Custom'));
    custom.onclick = () => ColourPicker.open({ label: 'Mark colour', value: mine ? s.tray_tint : '#ff4fd8', back: s.tray_tint, live: false, anchor: custom, k: 'tray-tint', onchange: (v) => { s.tray_tint = v; save(); pages.options(); } });
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Options'), el('p', {}, 'How Ace Rig itself looks and behaves.'))),
      el('h2', { class: 'group' }, 'Appearance'),
      el('div', { class: 'card' },
        tiles('theme', 'Theme', 'Follow Windows, or always dark or light.', [['system', 'Follow Windows', el('span', { class: 'swatch theme-system' })], ['dark', 'Dark', el('span', { class: 'swatch theme-dark' })], ['light', 'Light', el('span', { class: 'swatch theme-light' })]]),
        tiles('corners', 'Corners', 'Round, or squircles: corners that ease into the sides, as on Apple devices. The cassette keys keep their own.', [['round', 'Round', el('span', { class: 'swatch corner-prev' })], ['squircle', 'Squircle', el('span', { class: 'swatch corner-prev squircle' })]]),
        tiles('backdrop', 'Background', 'A moving scene behind the pages, in the theme\'s colours. Starfield, Code rain and Load pulse speed up as the PC works harder. Still if Windows is set to reduce motion.', [['none', 'None', el('span', { class: 'swatch backdrop-prev' })], ...Backdrop.names().map(([v, t]) => [v, t, Backdrop.preview(v)])])),
      el('h2', { class: 'group' }, 'Tray'),
      el('div', { class: 'card' },
        el('div', { class: 'field stack' },
          el('div', {}, el('div', { class: 'name' }, 'How it looks'), el('div', { class: 'help' }, 'The mark is shown in the tray, on the taskbar button and in the window corner.' + (s.glitch && hasWsl(snap) ? ' It glitches briefly now and then.' : ''))),
          el('div', { class: 'tray-preview' + (s.glitch ? ' live' : ''), 'aria-hidden': 'true' },
            s.show_cpu_icon ? el('span', { class: 'mini-chart' }) : null, s.show_mem_icon ? el('span', { class: 'mini-chart b' }) : null,
            mark(s.tray_icon, s.tray_tint), el('span', { class: 'clock' }, new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })))),
        tiles('tray_icon', 'Mark', 'Which Ace mark to use. Changes at once.', [['spliced', 'Spliced A'], ['combined', 'Combined glitch A'], ['acemedia', 'Ace Media A'], ['host', 'Host pixel A']].map(([v, t]) => [v, t, mark(v, s.tray_tint)])),
        tiles('tray_tint', 'Mark colour', 'Keep the mark\'s own colours or recolour it.', [['', 'Its own'], ['#eeeef0', 'White'], ['#ff4fd8', 'Pink'], ['#f39510', 'Orange'], ['#3a86ff', 'Blue'], ['#4ade80', 'Green'], ['#ffc23d', 'Gold']].map(([v, t]) => [v, t, v ? el('span', { class: 'colour', style: `background:${v}` }) : mark(s.tray_icon, '')]), custom),
        sw('show_cpu_icon', 'Processor chart icon', 'A tray icon charting how busy the processor is' + share + '. Click it for detail.'),
        sw('show_mem_icon', 'Memory chart icon', 'A tray icon charting how much memory is in use' + share + '. Click it for detail.'),
        sel('sample_ms', 'Refresh every', 'How often usage is measured. Faster uses slightly more processor.', [['500', 'Half a second'], ['1000', '1 second'], ['2000', '2 seconds'], ['5000', '5 seconds']], true)),
      el('h2', { class: 'group' }, 'Behaviour'),
      el('div', { class: 'card' },
        sw('close_to_tray', 'Close button keeps Ace Rig in the tray', 'Off: the close button quits Ace Rig.'),
        sw('click_sounds', 'Click sounds', 'A soft click when you press a key, a switch or a choice in any Ace Rig window. Only your own presses make it.'),
        sel('click_volume', 'Click volume', 'How loud the click is.', [['50', 'Quiet'], ['100', 'Normal'], ['200', 'Loud'], ['400', 'Loudest']], true),
        sw('hover_open', 'Open the tray menu on hover', 'Resting the pointer on a tray icon opens the menu. Off: it opens on a click only.'),
        sw('match_taskbar', 'Tray menu matches the taskbar', 'The tray menu takes the taskbar\'s colour, transparency, corners and outline. Off: it uses the Ace Rig theme.'),
        sw('debug_link', 'Debug link', 'Lets a coding tool on this PC, such as Claude Code, look into Ace Rig while it runs: its state, its log, its settings and pictures of its own windows. It can show and hide Ace Rig\'s windows and change nothing else. Only programs running as you can reach it. Leave it off unless you are debugging.')),
      el('h2', { class: 'group' }, 'Themes and setups'),
      setupCard(),
      accountCard(),
      ...(hasWsl(snap) ? [
        el('h2', { class: 'group' }, 'Linux (WSL)'),
        el('div', { class: 'card' },
          sw('confirm_shutdown', 'Ask before shutting WSL down', 'Shows what is running first.'),
          sw('glitch', 'Glitch the tray mark when WSL is active', 'A short glitch when WSL starts or stops, now and then while it runs, and more often while it is busy.'),
          sel('glitch_cpu_percent', 'Busy means', 'WSL processor use, as a share of the whole PC, that counts as busy.', [['2', '2% or more'], ['5', '5% or more'], ['10', '10% or more'], ['25', '25% or more']], true),
          sw('run_hooks', 'Stop and restart helper programs with WSL', 'Before WSL is shut down, stops the programs that would start it again. Once it is back, runs your follow-up commands. Both lists are the hooks in the original Ace WSL script\'s config.json.')),
      ] : []));
  },

  about() {
    const version = el('p', {}, 'Ace Rig');
    T.app.getVersion().then((v) => { version.textContent = 'Ace Rig ' + v; }).catch(() => {});
    const status = el('p', { class: 'muted' }, 'Updates come from the releases on GitHub. Nothing is checked until you ask.');
    const actions = el('div', { class: 'actions', style: 'margin-top:10px' });
    const install = async (v) => {
      if (!(await confirmBox('Install version ' + v + '?', 'Ace Rig closes while the installer runs, then starts again.' + (hasWsl(snap) ? ' WSL is left alone.' : ''), 'Install'))) return;
      status.textContent = 'Downloading version ' + v + '…';
      try { await invoke('update_install'); } catch (e) { status.textContent = String(e); }
    };
    const check = async () => {
      status.textContent = 'Checking…';
      let u;
      try { u = await invoke('update_check'); } catch (e) { status.textContent = String(e); return; }
      if (!u.available) status.textContent = 'Ace Rig ' + u.current + ' is the latest version.';
      else if (!u.can_install) status.textContent = 'Version ' + u.available + ' is out. This build cannot install updates by itself: get the installer from github.com/AceMedia/ace-rig/releases.';
      else {
        status.textContent = 'Version ' + u.available + ' is available.';
        actions.replaceChildren(key('Install ' + u.available, () => install(u.available)), key('Check again', check, 'btn-ghost'));
      }
    };
    actions.append(key('Check for updates', check, 'btn-ghost'));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'About'), version)),
      el('div', { class: 'card' }, el('h3', {}, 'Updates'), status, actions),
      el('div', { class: 'card' },
        el('p', {}, 'A control centre for this PC, by Ace Media: performance, graphics, the taskbar and desktop, and Linux through WSL. Free software under the GNU General Public License, version 3 or later.'),
        el('p', { class: 'muted', style: 'margin-top:10px' }, 'This is an early build. Port forwarding, snapshots, USB devices and boot media are planned and not in this build. The tray mark is a stand-in until the real artwork is added as glyph.png.')),
      el('div', { class: 'card' }, el('h3', {}, 'Weather and towns'),
        el('p', { class: 'muted' }, 'The weather on the dock: Data from MET Norway, CC BY 4.0. Town list from GeoNames, CC BY 4.0, shortened and with rounded positions. Neither of them has anything to do with Ace Rig.')),
      hasWsl(snap) ? '' : el('div', { class: 'card' }, el('h3', {}, 'Linux on this PC'),
        el('p', { class: 'muted' }, 'Windows can run Linux beside your other programs, through the Windows Subsystem for Linux (WSL). It is not installed here. To add it, run this in a terminal opened as administrator, then restart the PC. Ace Rig then shows a Linux section.'),
        el('div', { class: 'actions copyline' }, el('code', {}, 'wsl --install'), key('Copy', () => act(navigator.clipboard.writeText('wsl --install'), 'Copied'), 'btn-ghost'))),
      el('div', { class: 'card' }, el('div', { class: 'actions' }, key('Quit Ace Rig', () => invoke('quit'), 'btn-ghost'))));
  },
};

// ---------- Taskbar page ----------
const taskbarSend = taskbarSender((s) => drawTaskbar(s));

// A row of tiles to pick one from. One tab stop; the arrow keys move and choose.
function pickTiles(k, label, help, opts, value, pick, disabled) {
  const at = Math.max(0, opts.findIndex(([v]) => v === value));
  const tiles = opts.map(([v, t, preview], i) => el('button', {
    type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(v === value), tabindex: i === at ? 0 : -1, disabled: !!disabled, 'data-k': `${k}-${v}`,
    onclick: () => pick(v),
    onkeydown: (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = tiles[(i + step + tiles.length) % tiles.length];
      next.focus(); next.click();
    },
  }, preview, el('span', {}, t)));
  return el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('div', { class: 'tiles', role: 'radiogroup', 'aria-label': label }, tiles));
}

// The taskbar on a small screen, as the choices would have it.
function taskbarPreview(edge, hide, c) {
  const size = Math.round((c.thickness || 48) * 0.3), dock = c.look.shape === 'dock';
  const icon = Math.max(7, Math.min(size - 6, 20));
  const place = { windows: 'center', start: 'flex-start', center: 'center', end: 'flex-end' }[c.align];
  const vars = `--size:${size}px;--icon:${icon}px;--gap:${dock ? Math.round(c.look.gap * 0.6) : 0}px;--radius:${dock ? Math.round(c.look.radius * 0.6) : 0}px;--grow:${c.look.magnify / 100};--strength:${c.look.opacity ?? 88}%;--place:${place}`;
  return el('div', { class: 'bar-prev' + (hide ? ' hides' : ''), 'data-edge': edge, 'data-shape': c.look.shape, style: vars, 'aria-hidden': 'true' },
    el('div', { class: 'bar-prev-win' }), el('div', { class: 'bar-prev-bar' }, el('div', { class: 'bar-prev-icons' }, Array.from({ length: 6 }, () => el('i')))));
}

async function signOut() {
  if (!(await confirmBox('Sign out of Windows?', ['All your apps will close. Save your work first.', 'What waits on this page takes effect when you sign in again.'], 'Sign out', true))) return;
  invoke('taskbar_sign_out').catch((e) => toast(e, true));
}

// Asks before the part inside Explorer is turned on, unless that was settled before. Adds what
// was agreed to the change, or says no.
async function agreeToHook(s, change) {
  const tripped = s.status.state === 'tripped';
  change.hook = true;
  if (s.allowed && !s.off_file && !tripped) return true;
  const body = [
    tripped && 'The guard turned this off earlier. ' + s.status.reason,
    'Windows does not let programs change the size, shape or alignment of its taskbar from outside. So Ace Rig loads a small part into Windows Explorer, the program that draws the taskbar.',
    'A fault in it could restart the taskbar. If that happens, a guard turns this off and keeps it off until you turn it on again.',
    'You can turn it off on this page at any time. Going back from a size of your own or the dock may need you to sign out of Windows and in again.',
    s.off_file && `The emergency switch is set: the file ${s.off_file} keeps this part out, also while Ace Rig is closed. Turning it on removes that file.`,
  ].filter(Boolean);
  if (!(await confirmBox('Let Ace Rig work inside Explorer?', body, 'Turn it on'))) return false;
  change.allow = true;
  change.clear_off = !!s.off_file;
  return true;
}

// A look or shape was chosen. It needs the part inside Explorer, and a taskbar that does not hide.
async function chooseLook(s, change) {
  change = { ...change };
  if (s.hide) {
    const body = ['The taskbar cannot hide and have its own look at the same time. Windows Explorer would keep bringing it back.',
      s.stays ? 'With hiding off, the new look shows the next time you sign in to Windows.' : 'With hiding off, the new look shows at once.',
      s.used ? 'Hiding already waits until you next sign in, because the taskbar has had a size from Ace Rig.' : 'If you turn hiding on again after that, it waits until you have signed out of Windows and in again.'];
    if (!(await confirmBox('Turn hiding off?', body, 'Turn hiding off'))) return;
    change.hide = false;
  }
  if (s.status.state !== 'on' && !(await agreeToHook(s, change))) return;
  taskbarSend.send(change);
}
function drawTaskbar(s) {
  const body = $('#taskbar-body');
  // While a change is on its way, its reply is the state to show.
  if (tab !== 'taskbar' || !body || taskbarSend.waiting()) return;
  // Redrawing under a slider being dragged would drop it, so wait until it is let go.
  if ($('input[type="range"]:active', body)) { addEventListener('pointerup', () => setTimeout(() => drawTaskbar(s), 50), { once: true }); return; }
  const c = structuredClone(s.config), look = c.look, on = s.status.state === 'on', side = onSide(s.edge);
  const plain = { thickness: 0, align: 'windows', look: { shape: 'bar', gap: 0, radius: 0, magnify: 100, opacity: null } };
  const prev = el('div', {});
  const preview = () => prev.replaceChildren(taskbarPreview(s.edge, s.hide, on ? c : plain));
  const field = (label, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), control);
  const toggle = (k, label, help, checked, set, disabled) => {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': k, disabled: !!disabled });
    input.checked = checked; input.onchange = () => set(input.checked);
    return field(label, help, el('label', {}, input));
  };
  const slider = (k, label, help, min, max, step, value, words, change, disabled) => {
    const out = el('b');
    const input = el('input', { type: 'range', 'data-ace': true, min, max, step, 'aria-label': label, 'data-k': k, disabled: !!disabled });
    input.value = value;
    const show = () => { out.textContent = words(Number(input.value)); input.setAttribute('aria-valuetext', out.textContent); };
    input.oninput = () => { show(); change(Number(input.value)); preview(); };
    input.onchange = () => { show(); taskbarSend.send(change(Number(input.value)), true); };
    show();
    return field(label, help, el('div', { class: 'slide' }, out, input));
  };
  const time = (none) => (v) => (!v ? none : v < 1000 ? v + ' ms' : (v / 1000).toFixed(2).replace(/\.?0+$/, '') + ' s');
  const st = s.status.state;
  const turnOn = async () => { const c = {}, yes = await agreeToHook(s, c); if (yes) taskbarSend.send(c); return yes; };
  const pill = el('span', { class: 'pill ' + ({ on: 'on', tripped: 'bad' }[st] || '') }, st.toUpperCase());
  const note = st === 'tripped' ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, 'The guard turned this off. ' + s.status.reason + ' It stays off until you turn it on again.'), key('Turn it on again', turnOn))
    : st === 'unsupported' ? el('div', { class: 'banner', role: 'status' }, el('span', {}, 'This cannot be used on this PC. ' + s.status.reason + ' Position and hiding still work.'))
      : st === 'off' && s.off_file ? el('div', { class: 'banner', role: 'status' }, el('span', {}, `The emergency switch is set: the file ${s.off_file} keeps this off. You can remove it by turning this on.`))
      : st === 'off' && s.error ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, 'It could not be started. ' + s.error))
        : on && s.error ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, s.error)) : null;
  const master = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Change the taskbar from inside Explorer', 'data-k': 'hook', disabled: st === 'unsupported' });
  // Also while it only waits for the next sign-in.
  const inUse = on || !!(s.waiting && s.wanted && st === 'off');
  master.checked = inUse;
  master.onchange = async () => { if (!master.checked) taskbarSend.send({ hook: false }); else if (!(await turnOn())) master.checked = false; };
  // Without the part inside Explorer the taskbar has Windows' own look, whatever is saved.
  const shown = inUse ? s.preset : 'windows', shape = inUse ? look.shape : 'bar', here = 'at-' + s.edge;
  const mini = (cls, style) => el('span', { class: 'swatch bar-swatch ' + cls, style }, el('i'));
  // A taskbar that hides keeps Windows' own size and look.
  const off = !on, shapeless = off || s.hide || s.dock;
  const later = s.waiting ? el('div', { class: 'banner', role: 'status' }, el('span', {}, s.waiting), key('Sign out of Windows', signOut)) : null;

  const scroll = page.scrollTop;
  redrawKeeping(body, () => body.replaceChildren(
    prev, ...(s.dock ? [el('div', { class: 'banner', role: 'status' }, el('span', {}, 'Ace Rig\'s own dock is on, so this taskbar is tucked away. The times under Hiding are the dock\'s too.'), key('Open the Dock page', () => go('dock')))] : []), ...(later ? [later] : []),
    el('h2', { class: 'group' }, 'Position and look'),
    el('div', { class: 'card' },
      pickTiles('edge', 'Position', 'Moves the taskbar at once.', EDGES.map(([v, t]) => [v, t, mini('at-' + v)]), s.edge, (v) => taskbarSend.send({ edge: v })),
      pickTiles('preset', 'Ready-made look', 'Sets size, alignment and look together, on whichever edge the taskbar is. Slim keeps your alignment. Change anything further down to make it your own.', [
        ['windows', 'Windows', mini(here)], ['dock', 'Mac-style dock', mini(here + ' dock')], ['slim', 'Slim', mini(here + ' slim')]], shown, (v) => { if (v !== shown) chooseLook(s, { preset: v }); }, st === 'unsupported')),
    el('h2', { class: 'group' }, 'Hiding'),
    el('div', { class: 'card' },
      toggle('hide', 'Hide the taskbar', 'The taskbar goes off the screen, so windows maximise into all of it. Touch the edge with the pointer to bring the taskbar back over them. It returns when Ace Rig quits and hides again when Ace Rig starts. While this is on, the taskbar keeps Windows\' own size and look, because Explorer would bring a changed one back into view. Your size and look are kept for when you turn this off.', s.hide, (v) => taskbarSend.send({ hide: v })),
      slider('reveal', 'Wait before showing', 'How long the pointer rests on the edge before a hidden taskbar comes back.', 0, 2000, 10, s.reveal_ms, time('At once'), (v) => ({ reveal_ms: v })),
      slider('linger', 'Stay for', 'How long the taskbar stays after the pointer leaves it.', 0, 5000, 50, s.linger_ms, time('Leave at once'), (v) => ({ linger_ms: v })),
      slider('slide', 'Slide speed', 'How long the taskbar takes to slide in or out. Lower is faster.', 0, 600, 10, s.slide_ms, time('No animation'), (v) => ({ slide_ms: v }))),
    el('h2', { class: 'group' }, 'Inside Explorer'),
    el('div', { class: 'card' },
      el('div', { class: 'field' },
        el('div', {}, el('div', { class: 'name' }, 'Change the taskbar from inside Explorer ', pill), el('div', { class: 'help' }, 'Size, alignment and the dock look need this. Windows does not allow them from outside, so Ace Rig loads a small part into Explorer, the program that draws the taskbar. It asks you first.')),
        el('label', {}, master)),
      note),
    el('h2', { class: 'group' }, 'Size, alignment and shape'),
    el('div', { class: 'card' + (off ? ' waiting' : '') },
      off ? el('p', { class: 'muted needs' }, 'These work once "Change the taskbar from inside Explorer" is on.')
        : s.hide ? el('p', { class: 'muted needs' }, 'Size, shape and look are set aside while the taskbar hides, because the two cannot work together. They come back when you turn off "Hide the taskbar", and choosing a dock offers to do that.') : null,
      slider('size', side ? 'Width' : 'Height', `In pixels at 100% scaling. All the way down keeps Windows' own size. The sides and the top or bottom each remember theirs.`, 31, 400, 1, c.thickness || 31, (v) => (v < 32 ? 'Windows\' own' : v + ' px'), (v) => { c.thickness = v < 32 ? 0 : v; return { thickness: c.thickness }; }, shapeless),
      toggle('drag', 'Drag the edge to resize', 'Drag the taskbar\'s inner edge to make it larger or smaller.', c.drag_resize, (v) => taskbarSend.send({ drag_resize: v }), shapeless),
      toggle('context', 'Ace Rig menu on right-click', 'A right-click on an empty part of the taskbar opens Ace Rig\'s menu. Task Manager and the Windows taskbar settings are in it too.', c.context_menu, (v) => taskbarSend.send({ context_menu: v }), off),
      pickTiles('align', 'Alignment', `Where the icons sit ${side ? 'down' : 'along'} the taskbar. The first choice keeps Windows' own alignment.`, alignNames(s.edge).map(([v, t]) => [v, t, mini(`at-${s.edge} align-${v}`)]), c.align, (v) => taskbarSend.send({ align: v }), off),
      pickTiles('shape', 'Shape', 'A bar fills the edge. A dock floats clear of it, only as long as its icons need.', [['bar', 'Bar', mini(here)], ['dock', 'Dock', mini(here + ' dock')]], shape, (v) => { if (v !== shape) chooseLook(s, { shape: v }); }, st === 'unsupported'),
      shape === 'dock' ? [
        slider('gap', 'Gap', 'The space between the dock and the screen edge.', 0, 40, 1, look.gap, (v) => v + ' px', (v) => { look.gap = v; return { gap: v }; }, shapeless),
        slider('radius', 'Corner radius', 'How round the dock\'s corners are.', 0, 40, 1, look.radius, (v) => v + ' px', (v) => { look.radius = v; return { radius: v }; }, shapeless)] : null,
      slider('magnify', 'Icon growth (experimental)', 'How large an icon grows under the pointer. Not tried on a real taskbar yet.', 100, 200, 5, look.magnify, (v) => (v === 100 ? 'Off' : v + '%'), (v) => { look.magnify = v; return { magnify: v }; }, shapeless),
      toggle('own-bg', 'Windows\' own background', 'Off: choose how strong the background is. That is experimental, and not tried on a real taskbar yet.', look.opacity == null, (v) => taskbarSend.send({ opacity: v ? null : 80 }), shapeless),
      look.opacity == null ? null : slider('opacity', 'Background strength (experimental)', '0% is clear, 100% is solid.', 0, 100, 5, look.opacity, (v) => v + '%', (v) => { look.opacity = v; return { opacity: v }; }, shapeless))));
  preview();
  page.scrollTop = scroll;
}

function toggleMetric(id) {
  open.has(id) ? open.delete(id) : open.add(id);
  const card = $(`[data-metric="${id}"]`);
  if (!card) return;
  $('.expander', card).setAttribute('aria-expanded', String(open.has(id)));
  $('[data-detail]', card).classList.toggle('hidden', !open.has(id));
  render();
}

const kv = (v, k) => el('div', { class: 'kv' }, el('b', {}, v), el('span', {}, k));
function detail(id, s) {
  const peak = (get) => Math.max(...history.map(get)), linux = hasWsl(s);
  const peakOf = 'Highest, last ' + history.length + ' samples';
  if (id === 'cpu') return [
    kv(fmtPct(s.host_cpu), 'Whole PC now'), kv(fmtPct(peak((h) => h.host_cpu)), peakOf),
    ...(linux ? [kv(fmtPct(s.wsl_cpu), 'WSL now'), kv(fmtPct(peak((h) => h.wsl_cpu)), 'WSL highest'), kv(s.limit_cpus ? s.limit_cpus + ' of ' + s.cores : 'All ' + s.cores, 'Threads WSL may use')] : [])];
  if (id === 'mem') return [
    kv(fmtGb(s.host_mem_total - s.host_mem_used), 'Free on the PC'), kv(fmtGb(peak((h) => h.host_mem_used)), peakOf),
    ...(linux ? [kv(fmtGb(s.wsl_mem), 'WSL now'), kv(fmtGb(peak((h) => h.wsl_mem)), 'WSL highest'), kv(s.limit_mem_gb ? s.limit_mem_gb + ' GB' : 'Half of RAM (default)', 'WSL limit')] : [])];
  if (id === 'gpu') return [kv(fmtPct(s.gpu_load), 'Busiest 3D engine'), kv(fmtGb(s.gpu_mem), 'Dedicated memory in use'), kv('All vendors', 'From Windows counters, no driver'), el('div', { class: 'actions' }, key('Open Graphics', () => go('graphics'), 'btn-ghost'))];
  if (id === 'disk') return [
    kv(fmtGb(s.host_disk_used, 0), 'Used on the Windows drive'), kv(fmtGb(s.host_disk_total - s.host_disk_used, 0), 'Free on the Windows drive'),
    ...(!linux ? [] : s.distros.length ? s.distros.map((d) => el('div', { class: 'kv' },
      el('b', {}, fmtGb(d.disk_bytes)), el('span', {}, d.name + ' (WSL)'),
      el('div', { class: 'bar' }, el('i', { style: `width:${s.wsl_disk ? (d.disk_bytes / s.wsl_disk) * 100 : 0}%` })))) : [kv('None', 'No distros found')])];
  return [
    kv(fmtRate(s.host_net_rx), 'PC download'), kv(fmtRate(s.host_net_tx), 'PC upload'),
    ...(linux ? [kv(fmtRate(s.wsl_net_rx), 'WSL download'), kv(fmtRate(s.wsl_net_tx), 'WSL upload')] : [])];
}

function render() {
  if (!snap) return;
  const s = snap;
  const st = $('#tb-state');
  const linux = hasWsl(s);
  $$('#nav [data-wsl]').forEach((g) => (g.hidden = !linux));
  if (!linux && needsWsl(tab)) { go('overview'); return; }
  st.firstElementChild.className = 'dot' + (s.active ? ' busy' : s.wsl_running ? ' on' : '');
  // The wordmark glitches in the same short bursts as the tray and taskbar mark.
  if (s.glitch && settings.glitch) {
    document.body.classList.add('glitching');
    clearTimeout(render.glitchTimer);
    render.glitchTimer = setTimeout(() => document.body.classList.remove('glitching'), 1100);
  }
  const stats = $('#tb-stats');
  if (!stats.childElementCount) {
    for (const id of ['cpu', 'mem', 'gpu']) stats.append(el('button', { class: 'chip', 'data-chip': id, type: 'button', title: METRICS[id].title + ', whole PC', onclick: () => go(id === 'gpu' ? 'graphics' : 'overview') },
      el('span', { class: 'pixel' }, id.toUpperCase()), el('b'), el('i', { class: 'bar' }, el('i'))));
    stats.append(el('button', { class: 'chip warn', 'data-chip': 'pending', type: 'button', title: 'WSL is still running with its earlier limits', onclick: () => go('limits') }, 'WSL restart needed'));
  }
  const chip = (id, text, frac, show = true) => {
    const c = $(`[data-chip="${id}"]`, stats);
    c.hidden = !show;
    if (text != null) { c.children[1].textContent = text; c.children[2].firstElementChild.style.width = Math.round(Math.min(1, Math.max(0, frac)) * 100) + '%'; }
  };
  chip('cpu', fmtPct(s.host_cpu), s.host_cpu);
  chip('mem', fmtGb(s.host_mem_used), s.host_mem_used / (s.host_mem_total || 1));
  chip('gpu', fmtPct(s.gpu_load), s.gpu_load, !!s.gpu_seen);
  chip('pending', null, 0, linux && !!s.config_pending);
  st.hidden = !linux || !s.cores;
  st.lastElementChild.textContent = s.wsl_running ? `WSL ${fmtGb(s.wsl_mem)}` : 'WSL stopped';
  st.title = s.wsl_running ? `WSL is running, using ${fmtGb(s.wsl_mem)} of memory` : 'WSL is stopped';

  if (tab === 'overview') {
    const up = runningDistros(s).length;
    $('#ov-line').textContent = s.cores ? `${s.cores} processor threads and ${fmtGb(s.host_mem_total, 0)} of memory.` : '';
    $('#ov-wsl').classList.toggle('hidden', !linux);
    $('#ov-wsl-big').textContent = s.wsl_running ? 'WSL is running' : 'WSL is stopped';
    $('#ov-wsl-sub').textContent = s.wsl_running
      ? `${up} of ${s.distros.length} distros, ${fmtGb(s.wsl_mem)} of memory, ${fmtPct(s.wsl_cpu)} of the processor.`
      : `${s.distros.length} ${s.distros.length === 1 ? 'distro' : 'distros'} registered. Nothing in use.`;
    if (!$('#ov-legend').childElementCount) $('#ov-legend').append(legend(s));
    const a = $('#ov-actions');
    const want = s.wsl_running ? 'run' : 'stop';
    if (a.dataset.mode !== want) {
      a.dataset.mode = want;
      a.replaceChildren(cassette(s.wsl_running ? [key('Restart WSL', restart, 'btn-ghost'), key('Shut down WSL', shutdown, 'close')] : [key('Start WSL', () => act(invoke('wsl_start'), 'Starting WSL'))]));
    }
    $('#ov-pending').classList.toggle('hidden', !linux || !s.config_pending);
    for (const [id, m] of Object.entries(METRICS)) {
      const card = $(`[data-metric="${id}"]`);
      card.classList.toggle('hidden', !!m.seen && !m.seen(s));
      if (m.seen && !m.seen(s)) continue;
      $('[data-big]', card).textContent = m.big(s);
      $('[data-unit]', card).textContent = unitOf(m, s);
      $('[data-part]', card).textContent = wslPart(m, s);
      $('[data-sub]', card).textContent = m.sub(s);
      drawChart($('canvas', card), id);
      if (open.has(id)) {
        // Rebuilt at every sample, so keep the keyboard where it was.
        const box = $('[data-detail]', card), had = box.contains(document.activeElement);
        if (!had) box.replaceChildren(...detail(id, s));
      }
    }
    // Two to a row; an open card, or the odd one out, takes a whole row.
    const shown = $$('.board > .card:not(.hidden)');
    let left = 0;
    shown.forEach((card, i) => {
      const wide = open.has(card.dataset.metric) || (!left && (i === shown.length - 1 || open.has(shown[i + 1].dataset.metric)));
      card.classList.toggle('wide', wide);
      left = wide ? 0 : 1 - left;
    });
  } else if (tab === 'distros') {
    const rows = $('#distro-rows');
    const sig = JSON.stringify(s.distros);
    if (rows.dataset.sig !== sig) {
      rows.dataset.sig = sig;
      rows.replaceChildren(...(s.distros.length ? s.distros.map((d) => {
        const on = d.state === 'Running';
        return el('tr', {},
          el('td', {}, el('b', {}, d.name), d.is_default ? [' ', el('span', { class: 'pill def' }, 'DEFAULT')] : null),
          el('td', {}, el('span', { class: 'pill' + (on ? ' on' : '') }, d.state.toUpperCase())),
          el('td', {}, 'WSL ' + d.version),
          el('td', { class: 'r' }, d.disk_bytes ? fmtGb(d.disk_bytes) : 'unknown'),
          el('td', {}, el('div', { class: 'actions' }, cassette(
            key('Shell', () => act(invoke('distro_shell', { name: d.name })), 'btn-ghost'),
            on ? key('Stop', async () => { if (await confirmBox(`Stop ${d.name}?`, 'Everything running in this distro will be stopped.', 'Stop', true)) act(invoke('distro_terminate', { name: d.name }), d.name + ' stopped'); }, 'btn-ghost')
               : key('Start', () => act(invoke('distro_start', { name: d.name }), 'Starting ' + d.name), 'btn-ghost'),
            key('Tools', () => distroTool('menu', d), 'btn-ghost'),
            d.is_default ? null : key('Make default', () => act(invoke('distro_set_default', { name: d.name }), d.name + ' is now the default'), 'btn-ghost')))));
      }) : [el('tr', {}, el('td', { colspan: 5, class: 'muted' }, 'No distros are registered with WSL.'))]));
    }
  }
}

async function go(name) {
  tab = pages[name] && (hasWsl(snap) || !needsWsl(name)) ? name : 'overview';
  drafts.clear();
  $$('#nav button').forEach((b) => (b.dataset.tab === tab ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current')));
  await pages[tab]();
  page.scrollTop = 0;
  $('#nav [aria-current]')?.scrollIntoView({ block: 'nearest' });
  render();
}

(async function init() {
  $('#brand').append(wordmark());
  $('#win-min').onclick = () => win.minimize();
  $('#win-max').onclick = () => win.toggleMaximize();
  $('#win-close').onclick = () => invoke('close_main');
  $('#tb-state').onclick = () => go('distros');
  buildNav();
  settings = await invoke('get_settings');
  applyTheme(settings.theme);
  applyCorners(settings.corners);
  Backdrop.set(settings.backdrop);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => applyTheme(settings.theme));
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  await go('overview');
  listen('snapshot', (e) => { snap = e.payload; Backdrop.setLoad(snap.host_cpu / 100); pushSnap(snap); render(); });
  listen('settings', (e) => { const was = settings?.backdrop; settings = e.payload; applyTheme(settings.theme); applyCorners(settings.corners); if (was !== settings.backdrop) Backdrop.set(settings.backdrop); });
  listen('goto', (e) => go(e.payload));
listen('talkfuse', (e) => fuseHeard(e.payload));
  listen('taskbar', (e) => drawTaskbar(e.payload));
listen('dock', (e) => dockPage.heard(e.payload));
  // A window tool's shortcut was pressed. Only a failure needs saying.
  listen('tools', (e) => { if (e.payload?.error) toast(e.payload.error, true); });
  listen('wallpaper-error', (e) => toast(e.payload, true));
  // A test hook: shows a scene without saving it as the setting.
  listen('backdrop', (e) => Backdrop.set(e.payload));
  listen('distro-job', (e) => { showDistroJob(e.payload); if (e.payload && e.payload.status !== 'running') toast(e.payload.message, e.payload.status === 'failed'); });
  // Windows' accent may have been changed elsewhere.
  addEventListener('focus', () => { if (settings.accent === 'windows') followAccent(); });
  addEventListener('resize', render);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) Gpu.resume(); });
})();
