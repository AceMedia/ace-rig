// The tray panel's first tab: power, gaming modes, WSL and quick actions. Everything shown is
// what Windows and WSL last said. `quick` is null until they have.
let quick = null;
let quickWait = '';     // what is being done, while it is
let asking = null;      // the question to answer first: 'pause', 'stop', 'restart', 'mode' or 'edit'
let asked = null;       // what the last two are about: the mode, and what to do with the answer
let editing = null;     // the mode whose settings are open

const quickDraw = () => { if (mode === 'menu') build(); };
async function loadQuick(poll = false) {
  if (quickWait) return;
  try { const q = await invoke('quick_state', { poll }); if (q && !quickWait) { quick = q; quickDraw(); } }
  catch (e) { if (!poll) toast(e, true); }
}
// One thing at a time. The answer is how things are afterwards, also when it went wrong.
async function quickDo(wait, cmd, args) {
  if (quickWait) return;
  quickWait = wait; asking = asked = null; quickDraw();
  try { const q = await invoke(cmd, args); if (q?.power) quick = q; }
  catch (e) { toast(e, true); }
  quickWait = '';
  await loadQuick();
  quickDraw();
}
function ask(what, about = null) {
  const back = asked?.back || 'wsl-' + (asking || 'pause');
  if (!what) asked?.answer?.(false);
  asking = what; asked = about; build();
  $(`[data-k="${what ? 'ask-no' : back}"]`, pop)?.focus();
}
// Asks before a mode that pauses WSL is saved. The Rules page has no one to ask when a game starts.
const agreeToPause = (m) => new Promise((answer) => ask('edit', { mode: m, back: `edit-${m.id}-wsl`, answer }));
function pickMode(m, v) {
  if (v === m.active) return;
  const go = () => quickDo(v ? 'Turning the mode on...' : 'Putting things back...', 'quick_mode', { id: v });
  const next = m.modes.find((x) => x.id === v);
  if (next?.wsl === 'pause' && canPause() && snap?.wsl_running && !quick.paused?.on) ask('mode', { mode: next, back: 'mode-' + v, go }); else go();
}

// A row of keys to choose one from, beside its label. `short` is the label where there is little room.
function chooser(id, label, opts, value, pick, disabled, short = label) {
  const group = cassette(opts.map(([v, t, title]) => {
    const b = key(t, () => pick(v));
    b.dataset.k = `${id}-${v}`; b.disabled = !!disabled;
    if (title) b.title = title;
    b.setAttribute('aria-pressed', String(v === value && !disabled));
    return b;
  }));
  group.setAttribute('aria-label', label);
  return el('div', { class: 'bar-row slim-row' }, el('span', { 'aria-hidden': 'true', title: label }, short), group);
}
const small = (text, attrs = {}) => el('p', { class: 'muted bar-why', ...attrs }, text);
const forLong = (secs) => (secs < 60 ? 'less than a minute' : secs < 7200 ? Math.round(secs / 60) + ' min' : Math.round(secs / 3600) + ' hours');

function powerPart(q) {
  const p = q.power, held = !p.mode_off && p.working && p.working !== p.mode && POWER_WORDS[p.working];
  const plan = el('select', { 'data-ace': true, 'aria-label': 'Power plan', 'data-k': 'plan', disabled: !!p.plan_off || !!quickWait }, p.plans.map((x) => el('option', { value: x.guid }, x.name)));
  plan.value = p.plans.find((x) => x.active)?.guid ?? '';
  plan.onchange = () => quickDo('Changing the power plan...', 'quick_power_plan', { guid: plan.value });
  return el('section', { class: 'quick-part' },
    chooser('power', p.battery ? 'Power mode on battery' : 'Power mode', [['efficiency', 'Efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Performance', 'Best performance']], p.mode_off ? null : p.mode, (v) => quickDo('Changing the power mode...', 'quick_power_mode', { mode: v }), !!p.mode_off || !!quickWait, p.battery ? 'On battery' : 'Power mode'),
    p.mode_off ? small(p.mode_off) : held ? small(`Windows is working with ${held} for now, for example to save the battery.`) : null,
    p.plans.length ? el('label', { class: 'mode-line slim-row' }, el('span', {}, 'Power plan'), plan) : null,
    p.plan_off && p.plan_off !== p.mode_off ? small(p.plan_off) : null);
}

function modePart(q, wsl) {
  const m = q.modes, on = m.modes.find((x) => x.id === m.active), open = m.modes.find((x) => x.id === editing);
  const edit = el('button', { type: 'button', class: 'settings-link', 'data-k': 'mode-edit', 'aria-expanded': String(!!open), onclick: () => { editing = open ? null : on?.id || m.modes[0].id; build(); } }, open ? 'Done' : 'Change');
  return el('section', { class: 'quick-part' },
    chooser('mode', 'Gaming mode', [['', 'Off'], ...m.modes.map((x) => [x.id, x.name, sentence(modeSays(x, wsl))])], m.active, (v) => pickMode(m, v), !!quickWait || m.busy),
    el('div', { class: 'mode-says' },
      small(open ? 'Changes are saved at once.' : on ? sentence(modeSays(on, wsl)) + (m.by ? ` On while ${m.by} runs.` : '') + ' Off puts it all back.' : 'Off. Nothing is changed for games.', { role: 'status' }), edit),
    m.notes.length && !open ? el('ul', { class: 'bar-why mode-notes' }, m.notes.map((n) => el('li', {}, n))) : null,
    // The question stands in for the settings it is about, so that both fit.
    open && !asking ? el('div', { class: 'mode-open' },
      chooser('which', 'Settings of', m.modes.map((x) => [x.id, x.name]), open.id, (v) => { editing = v; build(); }),
      modeEditor(open, settings?.presets, wsl && (m.active === open.id ? true : 'later'), (next) => quickDo('Saving...', 'quick_mode_edit', { mode: next }), agreeToPause),
      el('div', { class: 'mode-says' }, small('Windows itself silences notifications.'),
        el('button', { type: 'button', class: 'settings-link', 'data-k': 'dnd', onclick: () => invoke('open_settings', { id: 'focus' }).then(() => invoke('hide_popup')).catch((e) => toast(e, true)) }, 'Settings'))) : null);
}

const ASK = {
  pause: ['Pause WSL?', PAUSE_COSTS, 'Pause'],
  mode: ['This mode pauses WSL', PAUSE_COSTS, 'Turn it on'],
  edit: ['Let this mode pause WSL?', PAUSE_COSTS + ' You are asked when you turn the mode on yourself. A rule that turns it on when a game starts pauses WSL without asking.', 'Let it'],
  stop: ['Stop WSL?', 'Everything running inside WSL will be stopped.', 'Stop'],
  restart: ['Restart WSL?', 'Everything running inside WSL will be stopped, then WSL starts again with the saved settings.', 'Restart'],
};
const wslDo = {
  pause: () => quickDo('Pausing WSL...', 'quick_pause', { on: true }),
  mode: () => asked.go(),
  edit: () => { const { answer } = asked; asking = asked = null; answer(true); },
  resume: () => quickDo('Resuming WSL...', 'quick_pause', { on: false }),
  stop: () => quickDo('Stopping WSL...', 'wsl_shutdown'),
  restart: () => quickDo('Restarting WSL...', 'wsl_restart'),
  start: () => quickDo('Starting WSL...', 'wsl_start'),
};
// Stop and Restart ask when WSL runs, also when the list of distros did not come, unless that is turned off in Options. Pause
// always says what it does first.
function wslPress(what) {
  const asks = what === 'pause' || ((what === 'stop' || what === 'restart') && snap?.wsl_running && settings?.confirm_shutdown !== false);
  if (asks) ask(what); else wslDo[what]();
}

function linuxPart(s, q) {
  const names = runningDistros(s).map((d) => d.name), paused = s.wsl_running && !!q?.paused?.on;
  const state = quickWait && /WSL/.test(quickWait) ? quickWait : !s.wsl_running ? 'WSL is stopped.'
    : paused && q.paused.stuck?.length ? `${q.paused.stuck.join(' and ')} did not say that it is running again. Press Resume again. If that does not help either, restart WSL: that ends everything running in it.`
    : paused ? `Paused for ${forLong(q.paused.secs)}: ${q.paused.programs} programs and ${q.paused.services} services. They use no processor time but keep their memory. Connections and tunnels through WSL do not answer until you resume.${q.paused.left_out?.length ? ` Not paused: ${q.paused.left_out.join(", ")}.` : ""}`
      : `Running${names.length ? ': ' + names.join(', ') : ''}. ${fmtGb(s.wsl_mem)} in use.`;
  const does = (id, label, cls) => { const b = key(label, () => wslPress(id), cls); b.dataset.k = 'wsl-' + id; b.disabled = !!quickWait; return b; };
  if (asking) {
    const [title, text, yes] = ASK[asking], what = asking;
    const no = key('Cancel', () => ask(null), 'btn-ghost'), ok = key(yes, wslDo[what]);
    no.dataset.k = 'ask-no'; ok.dataset.k = 'ask-yes';
    const keys = cassette(no, ok);
    keys.setAttribute('aria-label', title);
    return el('section', { class: 'quick-part ask', role: 'alertdialog', 'aria-label': title, 'aria-describedby': 'ask-text' },
      el('b', {}, title), el('p', { class: 'bar-why', id: 'ask-text' }, text + (what === 'stop' || what === 'restart' ? (names.length ? ` Running now: ${names.join(', ')}.` : ' What is running could not be read.') : '')), el('div', { class: 'bar-row' }, keys));
  }
  const keys = cassette(s.wsl_running ? [paused ? does('resume', 'Resume') : canPause() ? does('pause', 'Pause') : null, does('restart', 'Restart'), does('stop', 'Stop')].filter(Boolean) : [does('start', 'Start')]);
  keys.setAttribute('aria-label', 'Linux (WSL)');
  return el('section', { class: 'quick-part' }, el('div', { class: 'bar-row slim-row' }, el('span', { 'aria-hidden': 'true' }, 'Linux (WSL)'), keys), small(state, { role: 'status' }));
}

function actionPart(q) {
  const is = (id) => q.switches.switches.find((x) => x.id === id)?.on;
  const flip = (id, label) => {
    const on = is(id), b = key(label, async () => {
      b.disabled = true;
      try { quick.switches = await invoke('set_switch', { id, on: !on }); board = quick.switches; } catch (e) { toast(e, true); }
      if (id === 'dark') matchTaskbar();
      built = ''; build();
    });
    b.dataset.k = 'do-' + id; b.setAttribute('aria-pressed', String(!!on)); return b;
  };
  const run = (id, label, act) => { const b = key(label, act); b.dataset.k = 'do-' + id; return b; };
  const mute = run('mute', 'Mute', () => quickDo('Changing the sound...', 'quick_mute', { on: !q.muted }));
  mute.disabled = q.muted == null; mute.setAttribute('aria-pressed', String(!!q.muted));
  if (q.muted == null) mute.title = 'Nothing here plays sound';
  const row = (...b) => { const c = cassette(b); c.setAttribute('aria-label', 'Quick actions'); return el('div', { class: 'bar-row' }, c); };
  const leave = (cmd) => () => invoke(cmd).then(() => invoke('hide_popup')).catch((e) => toast(e, true));
  return el('section', { class: 'quick-part' },
    row(flip('keep_awake', 'Keep awake'), flip('dark', 'Dark mode'), flip('taskbar_hide', 'Hide taskbar')),
    row(flip('transparency', 'Transparency'), mute, run('lock', 'Lock', leave('quick_lock'))));
}

const quickPanel = (s) => (quick
  ? el('div', { class: 'ace-controls pop-limits pop-quick', role: 'tabpanel', 'aria-label': 'Quick' }, powerPart(quick), modePart(quick, hasWsl(s)), hasWsl(s) && (asking || !editing) ? linuxPart(s, quick) : null, screensPart(), actionPart(quick), liveTiles(s))
  : el('div', { class: 'pop-quick', role: 'tabpanel' }, el('p', { class: 'muted' }, 'Reading Windows settings...')));
// The room that is left shows how the PC is doing. It gives way to a question or a mode's settings.
const tileMetrics = (s) => ['cpu', 'mem', 'gpu', 'net'].filter((k) => !METRICS[k].seen || METRICS[k].seen(s));
const liveTiles = (s) => el('div', { class: 'live-room' }, el('div', { class: 'live-tiles', role: 'group', 'aria-label': 'This PC now' }, tileMetrics(s).map((k) => el('button', { type: 'button', class: 'live-tile', 'data-k': 'tile-' + k, title: 'Open This PC', onclick: () => showTab('pc') },
  el('span', {}, METRICS[k].title), el('b', { id: 'tile-' + k }), el('canvas', { id: 'tile-chart-' + k, 'data-span': 'grow', 'aria-hidden': 'true' })))));
function drawTiles(s) {
  for (const k of tileMetrics(s)) {
    const b = $('#tile-' + k);
    if (b) { b.textContent = METRICS[k].big(s); drawChart($('#tile-chart-' + k), k); }
  }
}
// What the drawing depends on. The minutes of a pause count, its seconds do not.
const quickSig = () => JSON.stringify([quick && { ...quick, paused: quick.paused && { ...quick.paused, secs: Math.floor(quick.paused.secs / 60) } }, quickWait, asking, editing]) + screensSig();
