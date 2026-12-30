// The pages about the PC and Windows that are drawn from the core's own list of settings:
// Graphics, Gaming, Window tools, Explorer and desktop, and Startup apps.

const pageHead = (title, text, ...actions) => el('header', {}, el('div', {}, el('h1', {}, title), el('p', {}, text)), actions.length ? el('div', { class: 'actions' }, actions) : null);
const reading = (text) => el('div', { class: 'card' }, el('p', { class: 'muted' }, text));

// A page whose settings come from one command. `load`, `set`, `undo` and `run` each answer with
// the whole list, which is what is shown next.
function settingsPage(name, { load, set, undo, changed, run, pick = (list) => list, waiting, missing, empty, unset, quiet }) {
  const body = el('div', { class: 'settings-body' }, reading(waiting));
  let list = [], ids = null, waitingToDraw = 0;
  const mine = new Set(); // changed here, for a core that does not keep count
  const draw = () => {
    if (tab !== name || !body.isConnected) return;
    clearTimeout(waitingToDraw);
    if (inUse(body)) { waitingToDraw = setTimeout(draw, 200); return; }
    const shown = pick(list), top = page.scrollTop;
    if (!shown.length && quiet) { body.replaceChildren(); return; }
    redrawKeeping(body, () => body.replaceChildren(...(shown.length ? controlList(shown, ctx) : [el('div', { class: 'card calm' }, el('p', { class: 'muted' }, empty))])));
    page.scrollTop = top;
  };
  const take = async (next) => { if (Array.isArray(next)) list = next; if (changed) ids = await changed(); };
  const ctx = {
    key: name, redraw: draw, unset,
    set: async (c, v) => { const next = await set(c.id, v); mine.add(c.id); await take(next); },
    undo: undo && (async (c) => { const next = await undo(c.id); mine.delete(c.id); await take(next); }),
    canUndo: (c) => (ids ? ids.includes(c.id) : mine.has(c.id)),
    // Without a command of its own, an action is a setting sent with no value.
    run: async (c) => {
      const next = await (run ? run(c.id) : set(c.id, null));
      await take(next);
      if (typeof next === 'string' && next) toast(next);
      draw();
    },
  };
  const start = async () => {
    try { await take(await load()); draw(); } catch (e) { if (tab === name) body.replaceChildren(...(quiet ? [] : [trouble(e, missing, start)])); }
  };
  start();
  return body;
}

// Which page a tweak belongs on. Anything not about the taskbar or games is shown with Explorer,
// so a group added to the core later always appears somewhere.
const tweakPage = (c) => (/taskbar/i.test(c.group) ? 'taskbar' : /gam|mouse|input|latency|performance|fps|graphics/i.test(c.group) ? 'gaming' : 'desktop');
const tweaksFor = (name, more) => settingsPage(name, {
  load: API.tweaks, set: API.tweaksSet, undo: API.tweaksUndo, changed: API.tweaksChanged, unset: 'Nothing is chosen, so Windows decides.', pick: (l) => l.filter((c) => tweakPage(c) === name), waiting: 'Reading Windows settings...', ...more,
});

// A Windows switch from the Quick switches list, shown where it also belongs.
async function switchCard(ids, box, title) {
  try {
    const board = await invoke('get_switches');
    const again = () => switchCard(ids, box, title);
    const some = { switches: board.switches.filter((s) => ids.includes(s.id)).map((s) => ({ ...s, group: title })), links: [] };
    if (some.switches.length) box.replaceChildren(...switchRows(some, again));
  } catch { box.replaceChildren(); }
}

const agreeToPauseInMode = (m) => confirmBox(`Let ${m.name} pause WSL?`, PAUSE_COSTS + '\nYou are asked when you turn the mode on yourself. A rule that turns it on when a game starts pauses WSL without asking.', 'Let it', true);

// What each gaming mode does. The tray panel has the same controls, and turns them on and off.
function modeCards() {
  return (settings.modes || []).map((m) => {
    const card = el('div', { class: 'card' });
    const draw = (now) => redrawKeeping(card, () => card.replaceChildren(el('h3', {}, now.name), el('p', { class: 'muted' }, sentence(modeSays(now, hasWsl(snap))) + ' Turn it on from the tray panel. Leaving it puts back what it changed.'), modeEditor(now, settings.presets, hasWsl(snap), save, agreeToPauseInMode)));
    const save = async (next) => { try { await invoke('quick_mode_edit', { mode: next }); m = next; } catch (e) { toast(e, true); } draw(m); };
    draw(m);
    return card;
  });
}

// Gives an app its own line under Gaming, for the graphics card it should use.
async function addCardChoice() {
  const v = await formBox('Add an app', 'The app gets the faster graphics card. You can change that afterwards in the list on this page.', [
    { id: 'path', label: 'Program file', value: '', help: 'The full path, such as D:\\Games\\Name\\game.exe.' }], 'Add');
  if (!v?.path) return;
  try { await API.tweaksSet('gpu:' + v.path.replace(/^"|"$/g, ''), 'high'); toast('Added'); if (tab === 'gaming') systemPages.gaming(); } catch (e) { toast(e?.message ?? e, true); }
}

const systemPages = {
  graphics() {
    page.replaceChildren(
      pageHead('Graphics', 'What the graphics card is doing now, and what its maker lets this PC change.'),
      el('div', { id: 'gpu-body' }, reading('Reading the graphics card...')));
    Gpu.show();
  },

  gaming() {
    const mode = el('div', {});
    page.replaceChildren(
      pageHead('Gaming', 'Windows settings that matter while you play. Each one shows what Windows has now and can be put back.'),
      mode,
      tweaksFor('gaming', {
        empty: 'There is nothing else to set here on this PC.', missing: 'More gaming settings need a newer version of Ace Rig.',
        pick: (l) => {
          const some = l.filter((c) => tweakPage(c) === 'gaming');
          if (some.some((c) => /^game mode/i.test(c.label))) mode.hidden = true;
          return some;
        },
      }),
      el('div', { class: 'card linkrow' }, el('p', { class: 'muted' }, 'Choose which graphics card a game or app should use.'), key('Add an app', addCardChoice, 'btn-ghost')),
      el('h2', { class: 'group' }, 'Gaming modes'),
      ...modeCards(),
      el('h2', { class: 'group' }, 'When a game starts'),
      el('div', { class: 'card linkrow' }, el('p', { class: 'muted' }, hasWsl(snap) ? 'A rule can turn on a gaming mode, shrink WSL or shut it down when a game starts, and put it back afterwards.' : 'A rule can turn on a gaming mode when a game starts, and put things back afterwards.'), key('Profiles and rules', () => go('rules'), 'btn-ghost')));
    switchCard(['game_mode'], mode, 'Windows');
  },

  tools() {
    page.replaceChildren(
      pageHead('Window tools', 'Shortcuts and helpers for the windows on your desktop. They work while Ace Rig runs.'),
      settingsPage('tools', {
        load: API.tools, set: API.toolsSet, run: API.toolsRun,
        waiting: 'Reading the window tools...', empty: 'There are no window tools for this PC.',
        missing: 'Window tools need a newer version of Ace Rig.',
      }),
      ...dictateSection());
  },

  desktop() {
    page.replaceChildren(
      pageHead('Explorer and desktop', 'How File Explorer behaves, and what is behind your desktop icons.'),
      tweaksFor('desktop', { empty: 'There is nothing to set here on this PC.', missing: 'Explorer settings need a newer version of Ace Rig.' }),
      el('h2', { class: 'group' }, 'Desktop wallpaper'),
      el('div', { class: 'card', id: 'wallpaper' }),
      el('h2', { class: 'group' }, 'Screens in the room'),
      el('div', { class: 'card', id: 'room' }));
    drawWallpaper();
    Room.show($('#room'));
    readWallpaperScreens();
  },

  async startup() {
    const count = el('p', { class: 'muted count', role: 'status' }), body = el('div', {}, reading('Reading what starts with Windows...'));
    page.replaceChildren(pageHead('Startup apps', 'What starts by itself when you sign in. Turning one off does not remove it, and you can still open it yourself. Store apps and scheduled tasks are not listed here.'), count, body);
    const show = (list) => {
      if (tab !== 'startup') return;
      const on = list.filter((a) => a.enabled).length, top = page.scrollTop;
      count.textContent = list.length ? `${on} of ${list.length} start with Windows.` : '';
      redrawKeeping(body, () => body.replaceChildren(list.length ? el('div', { class: 'card' }, list.map((a) => {
        const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': `Start ${a.name} with Windows`, 'data-k': 'startup/' + a.id, disabled: !!a.locked });
        input.checked = !!a.enabled;
        input.onchange = async () => {
          input.disabled = true;
          try { show(await API.startupSet(a.id, input.checked)); } catch (e) { toast(e?.message ?? e, true); input.checked = !input.checked; input.disabled = false; }
        };
        return el('div', { class: 'field app-row' + (a.enabled ? '' : ' idle') },
          el('div', {},
            el('div', { class: 'name' }, a.name),
            el('div', { class: 'help' }, [a.publisher || 'Publisher not known', a.source].filter(Boolean).join(', ')),
            a.command ? el('div', { class: 'command', title: a.command }, a.command) : null,
            a.locked ? el('p', { class: 'note lock' }, typeof a.locked === 'string' ? a.locked : 'This one is set for the whole PC, so Ace Rig cannot change it.') : null),
          el('label', {}, input));
      })) : el('div', { class: 'card calm' }, el('p', { class: 'muted' }, 'Nothing starts by itself.'))));
      page.scrollTop = top;
    };
    const start = async () => { try { show(await API.startup()); } catch (e) { if (tab === 'startup') body.replaceChildren(trouble(e, 'Seeing and changing startup apps needs a newer version of Ace Rig.', start)); } };
    await start();
  },
};

// ---------- wallpaper ----------
// The screens that are there now, asked each time the page opens. Null until answered.
let wallpaperScreens = null;
async function readWallpaperScreens() {
  try { wallpaperScreens = (await invoke('wallpaper_screens')).screens; } catch { wallpaperScreens = null; }
  drawWallpaper();
}

function drawWallpaper() {
  const box = $('#wallpaper');
  if (!box) return;
  const s = settings, wp = s.wallpaper || (s.wallpaper = { kind: 'none', scene: '', video: '', playlist: [], rotate_mins: 10, pause_fullscreen: true, pause_battery: true });
  const save = () => act(invoke('save_settings', { settings: s }));
  const use = (change) => { s.wallpaper = { ...s.wallpaper, ...change }; save(); drawWallpaper(); };
  const still = (cls, text) => el('span', { class: 'swatch backdrop-prev ' + cls }, text);
  // The previews read the settings as they stand, so a slider shows in them while it moves.
  const tuneOf = (name) => () => s.wallpaper.tune?.[name];
  const opts = [['none', 'None', still('')], ...Backdrop.names().map(([v, t]) => ['scene:' + v, t, Backdrop.preview(v, tuneOf(v))])];
  if (wp.video) opts.push(['video', 'Video', still('video-prev', '▶')]);
  if ((wp.playlist || []).length) opts.push(['playlist', 'Playlist', still('video-prev', '↻')]);
  const path = el('input', { type: 'text', 'data-ace': true, value: wp.video || '', placeholder: 'D:\\Videos\\loop.mp4', 'aria-label': 'Video file', spellcheck: 'false' });
  const useVideo = () => { if (!path.value.trim()) { toast('Type the full path of a video file first.', true); return; } use({ kind: 'video', video: path.value.trim() }); };
  path.onkeydown = (e) => { if (e.key === 'Enter') useVideo(); };
  const list = el('textarea', { 'data-ace': true, rows: '4', 'aria-label': 'Playlist', spellcheck: 'false', placeholder: 'grid\nrain\nD:\\Videos\\loop.mp4' });
  list.value = (wp.playlist || []).join('\n');
  const mins = el('select', { 'data-ace': true, 'aria-label': 'Minutes each' }, [1, 5, 10, 30, 60].map((m) => el('option', { value: m }, m === 60 ? '1 hour each' : `${m} min each`)));
  mins.value = String(wp.rotate_mins || 10);
  const usePlaylist = () => {
    const entries = list.value.split('\n').map((x) => x.trim()).filter(Boolean);
    if (!entries.length) { toast('Add at least one scene name or video path, one per line.', true); return; }
    use({ kind: 'playlist', playlist: entries, rotate_mins: Number(mins.value) });
  };
  const rule = (prop, label, help) => {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': prop });
    input.checked = wp[prop] !== false;
    input.onchange = () => { s.wallpaper = { ...s.wallpaper, [prop]: input.checked }; save(); };
    return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('label', {}, input));
  };
  const stack = (label, help, ...rest) => el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), rest);
  // Which screens show it. No pick at all means every screen, also one plugged in later.
  const here = wallpaperScreens || [], picked = wp.screens || [];
  const shows = (id) => !picked.length || picked.includes(id);
  const pickScreen = (id, on) => {
    const want = here.map((p) => p.id).filter((x) => (x === id ? on : shows(x)));
    if (!want.length) { toast('The wallpaper needs at least one screen. Pick None above to take it off them all.', true); drawWallpaper(); return; }
    // A picked screen that is off or unplugged right now keeps its pick.
    const away = picked.filter((x) => !here.some((p) => p.id === x));
    use({ screens: want.length === here.length ? [] : [...away, ...want] });
  };
  const screenRows = here.length < 2 ? [] : here.map((p) => {
    const label = `Show on ${p.name}`;
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': 'wallpaper-screen/' + p.id });
    input.checked = shows(p.id);
    input.onchange = () => pickScreen(p.id, input.checked);
    return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, `${p.rect[2] - p.rect[0]} x ${p.rect[3] - p.rect[1]}${p.main ? ', the main screen' : ''}`)), el('label', {}, input));
  });
  const noneHere = picked.length && here.length && !here.some((p) => picked.includes(p.id))
    ? el('p', { class: 'muted', role: 'status' }, 'None of the screens you picked is connected now. The wallpaper comes back when one is.') : null;
  // The settings of the scene on show. They are kept per scene, so a playlist uses them too.
  const sceneRows = [];
  const name = wp.kind === 'scene' ? wp.scene : '', knobs = Backdrop.knobs(name);
  if (knobs.length) {
    const title = Backdrop.names().find(([v]) => v === name)[1];
    const mine = () => s.wallpaper.tune?.[name] || {};
    // Set while a slider moves, kept when it is let go. A setting put back to the scene's own is left out.
    const set = (knob, value, keep) => {
      const next = { ...mine(), [knob]: value };
      if (value === 1 || value === '') delete next[knob];
      const tune = { ...(s.wallpaper.tune || {}), [name]: next };
      if (!Object.keys(next).length) delete tune[name];
      s.wallpaper = { ...s.wallpaper, tune };
      if (keep) save();
    };
    const big = Backdrop.preview(name, tuneOf(name));
    big.classList.add('scene-big');
    sceneRows.push(stack(`${title} settings`, 'How this scene is drawn, on the desktop and in a playlist. The picture below moves as you change them.', big));
    for (const [knob, label] of knobs) {
      if (knob.startsWith('colour')) {
        const own = knob === 'colour' ? 'the theme\u2019s accent' : name === 'stars' ? 'the theme\u2019s text colour' : 'the theme\u2019s second colour';
        const input = el('input', { type: 'color', 'aria-label': label, 'data-k': `wallpaper-tune/${name}/${knob}` });
        input.value = mine()[knob] || '#808080';
        input.addEventListener('input', () => set(knob, input.value, false));
        input.addEventListener('change', () => { set(knob, input.value, true); drawWallpaper(); });
        sceneRows.push(el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, mine()[knob] ? `Your own colour, in place of ${own}.` : `Now ${own}.`)),
          el('div', { class: 'actions end' }, input, mine()[knob] ? cassette(key('Theme\u2019s own', () => { set(knob, '', true); drawWallpaper(); })) : null)));
        continue;
      }
      const out = el('b'), input = el('input', { type: 'range', 'data-ace': true, min: 0.25, max: 3, step: 0.05, 'aria-label': label, 'data-k': `wallpaper-tune/${name}/${knob}` });
      input.value = Backdrop.tuned(mine())[knob];
      const words = () => { out.textContent = Math.round(Number(input.value) * 100) + '%'; input.setAttribute('aria-valuetext', out.textContent); };
      input.oninput = () => { words(); set(knob, Number(input.value), false); };
      input.onchange = () => { words(); set(knob, Number(input.value), true); };
      words();
      sceneRows.push(el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, '100% is how the scene comes.')), el('div', { class: 'slide' }, out, input)));
    }
    sceneRows.push(el('div', { class: 'actions end' }, cassette(key(`Put ${title} back as it comes`, () => { const tune = { ...s.wallpaper.tune }; delete tune[name]; use({ tune }); }))));
  }
  redrawKeeping(box, () => box.replaceChildren(
    pickTiles('wallpaper', 'Live wallpaper', 'A moving scene or a video behind your desktop icons, filling every screen or the ones you pick below. None puts the normal Windows wallpaper back, and so does quitting Ace Rig.', opts, wp.kind === 'scene' ? 'scene:' + wp.scene : wp.kind, (v) => use(v.startsWith('scene:') ? { kind: 'scene', scene: v.slice(6) } : { kind: v })),
    ...sceneRows, ...screenRows, noneHere,
    stack('Video file', 'The full path of an .mp4, .webm, .mkv, .mov or .m4v file. It plays muted, on a loop, filling the screen.', el('div', { class: 'row-input' }, path, cassette(key('Use this video', useVideo, 'btn-ghost')))),
    stack('Playlist', 'One per line, shown in turn: a scene name (' + Backdrop.names().map(([v]) => v).join(', ') + ') or the full path of a video.', list, el('div', { class: 'row-input' }, mins, cassette(key('Use this playlist', usePlaylist, 'btn-ghost')))),
    rule('pause_fullscreen', 'Pause for full-screen apps', 'Holds the wallpaper still on a screen while a game, a video or another app fills that screen and hides it. The other screens keep moving; a gaming mode can hold them all.'),
    rule('pause_battery', 'Pause on battery', 'Holds the wallpaper still while the PC runs on its battery.')));
}

// ---------- graphics ----------
const gbOf = (mb) => (mb / 1024).toFixed(1) + ' GB';
// Readings with a chart, in the order they are shown. The first four always have a place, so a
// card that does not report one says so. `load` runs from 0 to 100.
const READINGS = [
  ['load', 'Load', (v) => Math.round(v) + '%', () => 100, true],
  ['temp_c', 'Temperature', (v) => Math.round(v) + ' °C', () => 110, true],
  ['power_w', 'Power', (v) => Math.round(v) + ' W', (top) => Math.max(50, top * 1.25), true],
  ['vram_used_mb', 'Graphics memory', gbOf, (top, m) => m.vram_total_mb || top * 1.25, true],
  ['core_mhz', 'Core clock', (v) => Math.round(v) + ' MHz', (top) => top * 1.25],
  ['fan_rpm', 'Fan', (v) => Math.round(v) + ' rpm', (top) => Math.max(1000, top * 1.25)],
];
const MORE = [['hotspot_c', 'Hot spot', (v) => Math.round(v) + ' °C'], ['mem_temp_c', 'Memory temperature', (v) => Math.round(v) + ' °C'], ['mem_mhz', 'Memory clock', (v) => Math.round(v) + ' MHz'], ['voltage_mv', 'Voltage', (v) => Math.round(v) + ' mV']];

const Gpu = (() => {
  let state = null, chosen = null, timer = 0, gone = false, wrong = null, shape = '', drawn = '', settingsDrawn = '';
  const past = new Map(); // adapter id -> [{ at, ...metrics }]
  const seen = new Map(); // adapter id -> readings it has given at least once
  const card = () => state?.adapters.find((a) => a.id === chosen) ?? state?.adapters[0];

  function take(next) {
    if (!next?.adapters) return;
    state = next; wrong = null;
    Keep.show(state.pending);
    draw();
  }
  function record() {
    for (const a of state.adapters) {
      const list = past.get(a.id) ?? past.set(a.id, []).get(a.id), had = seen.get(a.id) ?? seen.set(a.id, new Set()).get(a.id);
      list.push({ at: Date.now(), ...a.metrics });
      if (list.length > HISTORY) list.shift();
      for (const [name, v] of Object.entries(a.metrics)) if (v != null) had.add(name);
    }
  }
  // Read once a second while the page is open and the window can be seen.
  async function poll() {
    clearTimeout(timer);
    if (tab !== 'graphics' || gone) return;
    let next = 1000;
    try {
      if (!document.hidden && (await win.isVisible?.()) !== false) { const s = await API.gpu(); if (s?.adapters) { state = s; record(); } take(s); }
    } catch (e) { gone = isMissing(e); wrong = e; next = 5000; draw(); }
    clearTimeout(timer);
    if (tab === 'graphics' && !gone) timer = setTimeout(poll, next);
  }
  const ctx = {
    get key() { return 'gpu/' + card()?.id; },
    set: async (c, v) => take(await API.gpuSet(card().id, c.id, v)),
    run: async (c) => take(await API.gpuSet(card().id, c.id, null)),
    mark: () => { const t = card()?.metrics.temp_c; return t == null ? null : { x: t, label: `Now ${Math.round(t)} °C` }; },
    redraw: () => { settingsDrawn = ''; draw(); },
  };

  function draw() {
    const body = $('#gpu-body');
    if (tab !== 'graphics' || !body) return;
    if (wrong && !(state && !gone)) { shape = drawn = ''; body.replaceChildren(trouble(wrong, 'Readings and controls for the graphics card need a newer version of Ace Rig. Overview still charts how busy it is.', () => { wrong = null; poll(); })); return; }
    if (!state) return;
    const a = card();
    if (!a) { shape = ''; body.replaceChildren(el('div', { class: 'card calm' }, el('p', { class: 'muted' }, 'No graphics card was found.'))); return; }
    const had = seen.get(a.id) ?? new Set(), list = past.get(a.id) ?? [];
    const charts = READINGS.filter((r) => r[4] || had.has(r[0])), more = MORE.filter(([id]) => had.has(id));
    const none = [...READINGS.filter((r) => !r[4]), ...MORE].filter(([id]) => !had.has(id)).map(([, t]) => t.toLowerCase());
    // The frame only changes when the card, or what it can report, does.
    const now = JSON.stringify([a.id, a.name, a.driver, a.note, state.adapters.map((x) => x.name), charts.map((r) => r[0]), more.map((r) => r[0])]);
    if (shape !== now || !body.contains($('#gpu-charts'))) {
      shape = now; settingsDrawn = '';
      redrawKeeping(body, () => body.replaceChildren(...[
        ...(state.adapters.length > 1 ? [el('div', { class: 'chooser card-pick' }, (() => { const g = cassette(state.adapters.map((x) => { const b = key(x.name, () => { chosen = x.id; draw(); }); b.setAttribute('aria-pressed', String(x.id === a.id)); b.dataset.k = 'card/' + x.id; return b; })); g.setAttribute('aria-label', 'Graphics card'); return g; })())] : []),
        el('p', { class: 'muted card-line' }, el('b', {}, a.name), [a.vendor, a.driver ? 'driver ' + a.driver : ''].filter(Boolean).map((t) => ', ' + t).join('')),
        el('div', { class: 'gpu-grid', id: 'gpu-charts' }, charts.map(([id, title]) => el('section', { class: 'card tile-metric', 'data-reading': id },
          el('div', { class: 'pixel label' }, title), el('div', { class: 'big' }, '--'), el('div', { class: 'sub' }), had.has(id) ? chartBox({ 'aria-label': title + ' over the last two minutes' }) : null))),
        el('dl', { class: 'card more-readings', hidden: !more.length }, more.map(([id, title]) => el('div', { class: 'kv', 'data-reading': id }, el('dt', {}, title), el('dd', {}, '--')))),
        none.length ? el('p', { class: 'muted small' }, 'Not available from this card: ' + none.join(', ') + '.') : null,
        a.note ? el('p', { class: 'muted small' }, a.note) : null,
        el('div', { id: 'gpu-settings' })].filter(Boolean)));
    }
    for (const [id, , words, max] of charts) {
      const box = $(`[data-reading="${id}"]`, body), v = a.metrics[id], values = list.map((m) => m[id]), top = Math.max(1, ...values.filter((x) => x != null));
      $('.big', box).textContent = v == null ? 'Not available' : words(v);
      box.classList.toggle('none', v == null);
      $('.sub', box).textContent = v == null ? '' : id === 'vram_used_mb' && a.metrics.vram_total_mb ? 'of ' + gbOf(a.metrics.vram_total_mb) : 'highest ' + words(top);
      const canvas = $('canvas', box);
      if (canvas) plot(canvas, [{ values, colour: cssVar('--accent'), fill: 0.28 }], max(top, a.metrics), (i) => (values[i] == null ? 'Not available' : words(values[i])) + ', ' + ago(list[i].at));
    }
    for (const [id, , words] of more) $(`[data-reading="${id}"] dd`, body).textContent = a.metrics[id] == null ? 'Not available' : words(a.metrics[id]);
    drawSettings(a);
  }

  function drawSettings(a) {
    const root = $('#gpu-settings');
    $$('.curve', root).forEach((s) => s.dispatchEvent(new Event('mark')));
    const sig = JSON.stringify([a.id, a.controls]);
    // A setting being changed is left alone; the next reading brings it up to date.
    if (settingsDrawn === sig || inUse(root)) return;
    settingsDrawn = sig;
    const reset = async () => {
      if (!(await confirmBox('Reset power and fan?', `Power, fan, clock, voltage and memory settings for ${a.name} go back to what its maker set. That includes changes made in the maker's own program, and it cannot be undone. The game and display settings on this page stay as they are.`, 'Reset', true))) return;
      try { const next = await API.gpuReset(a.id); drafts.clear(); settingsDrawn = ''; take(next); toast('Power, fan and clocks are back to standard'); } catch (e) { toast(e?.message ?? e, true); }
    };
    const top = page.scrollTop, resetKey = key('Reset power and fan', reset, 'btn-ghost');
    resetKey.dataset.k = 'gpu-reset';
    redrawKeeping(root, () => root.replaceChildren(...(a.controls.length
      ? [...controlList(a.controls, ctx), el('div', { class: 'actions after' }, cassette(resetKey))]
      : [el('div', { class: 'card calm after' }, el('b', {}, 'Nothing to change'), el('p', { class: 'muted' }, 'This card can be watched here, but its driver does not let other programs change it.'))])));
    page.scrollTop = top;
  }
  return { show: () => { shape = ''; settingsDrawn = ''; gone = false; draw(); poll(); }, take, resume: poll };
})();

// ---------- "Keep this?" ----------
// A risky change undoes itself in the core after 15 seconds. This asks, on whichever page is
// open, and only counts down what the core is already counting.
const Keep = (() => {
  let bar = null, until = 0, tick = 0, asked = 0, id = null, back = null, total = 15;
  const left = () => Math.max(0, Math.ceil((until - Date.now()) / 1000));
  function hide() {
    if (!bar) return;
    clearInterval(tick);
    const had = bar.contains(document.activeElement);
    bar.remove(); bar = null; id = null;
    if (had) { const again = back?.dataset.k && $(`[data-k="${CSS.escape(back.dataset.k)}"]`); (again || (back?.isConnected ? back : page)).focus({ preventScroll: true }); }
  }
  async function answer(call, said) {
    try { const s = await call(); hide(); Gpu.take(s); toast(said); } catch (e) { toast(e?.message ?? e, true); sync(); }
  }
  async function sync() { try { Gpu.take(await API.gpu()); } catch { hide(); } }
  function show(p) {
    if (!p) return hide();
    until = Date.now() + p.seconds_left * 1000;
    // No time left and still here: the driver has not taken the earlier value back.
    const stuck = p.seconds_left === 0;
    const name = p.id + p.label + stuck;
    if (bar && id === name) return;
    hide();
    id = name; back = document.activeElement; total = Math.max(15, p.seconds_left);
    const undo = () => answer(API.gpuUndo, 'Put back as it was');
    const undoKey = key('Put it back', undo, 'btn-ghost'), secs = el('b', { class: 'secs', 'aria-hidden': 'true' }), fill = el('i'), says = el('span', { class: 'sr', role: 'status' });
    bar = el('div', { class: 'keep', role: 'alertdialog', 'aria-label': stuck ? 'Not put back yet' : 'Keep this change?', 'aria-describedby': 'keep-what', onkeydown: (e) => { if (e.key === 'Escape') undo(); } },
      secs,
      el('div', { class: 'keep-text' }, el('b', {}, stuck ? 'Not put back yet' : 'Keep this change?'), el('span', { id: 'keep-what' }, p.label + (stuck ? '. Ace Rig keeps trying.' : '. It goes back by itself if you do nothing.'))),
      cassette(undoKey, stuck ? key('Stop trying', () => answer(API.gpuKeep, 'Left as it is')) : key('Keep it', () => answer(API.gpuKeep, 'Kept'))),
      el('span', { class: 'keep-time', 'aria-hidden': 'true' }, fill), says);
    document.body.append(bar);
    const step = () => {
      const n = left();
      secs.textContent = n; fill.style.width = (n / total) * 100 + '%';
      if (n === 5) says.textContent = '5 seconds left.';
      // Out of time: the core has undone it, or is about to.
      if (!n && Date.now() - asked > 1000) { asked = Date.now(); sync(); }
    };
    step(); clearInterval(tick); tick = setInterval(step, 250);
    window.AceControls?.app?.scan(bar);
    // The safe answer has the focus, so a stray Enter undoes the change.
    undoKey.focus();
  }
  return { show };
})();
