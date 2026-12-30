// What a dashboard tile can be: shared by the dashboard itself (dash.js) and its editor in the
// main window (dashedit.js). The names of the kinds are also in `KINDS` in src-tauri/src/dash.rs,
// which drops any other. `w` and `h` are the size a new tile gets and `min` the least it can
// have, in cells. An option is [key, label, 'bool' or a list of [value, label], default]; the
// list 'hosts' is the computers being watched (remote.js), 'towns' the dock's towns and 'notes'
// the notes written on the Dashboard page.
const DASH_METRICS = [['cpu', 'Processor'], ['mem', 'Memory'], ['gpu', 'Graphics'], ['disk', 'Disk'], ['net', 'Network']];
const DASH_KINDS = {
  clock: { name: 'Clock', w: 3, h: 3, min: [2, 1], options: [['date', 'Date', 'bool', true], ['seconds', 'Seconds', 'bool', false], ['hours', 'Hours', [['', 'As Windows has it'], ['24', '24 hours'], ['12', '12 hours']], '']] },
  chart: { name: 'Chart', w: 2, h: 3, min: [2, 1], options: [['metric', 'Shows', DASH_METRICS, 'cpu'], ['wsl', 'WSL', [['over', 'Over the PC'], ['only', 'By itself'], ['off', 'Left out']], 'over'], ['words', 'Words', [['all', 'Reading and details'], ['big', 'Reading only'], ['none', 'None']], 'all'], ['percent', 'Reading as a percentage', 'bool', false], ['grid', 'Lines across', 'bool', true], ['scale', 'Numbers on the scale', 'bool', false]] },
  power: { name: 'Power mode', w: 3, h: 2, min: [3, 1], options: [] },
  mode: { name: 'Gaming mode', w: 3, h: 2, min: [3, 1], options: [] },
  brightness: { name: 'Brightness', w: 3, h: 1, min: [2, 1], options: [] },
  host: { name: 'Computer', w: 3, h: 3, min: [2, 2], options: [['host', 'Computer', 'hosts', '']] },
  media: { name: 'Now playing', w: 3, h: 2, min: [2, 1], options: [['show', 'Shows', [['all', 'Every player'], ['one', 'The one in front']], 'all'], ['lyrics', 'Lyrics', 'bool', true]] },
  volume: { name: 'Volume', w: 3, h: 1, min: [2, 1], options: [['mute', 'Mute key', 'bool', true]] },
  mixer: { name: 'Mixer', w: 3, h: 3, min: [2, 2], options: [['show', 'Shows', [['all', 'Every app'], ['active', 'Only what sounds now']], 'all'], ['main', 'Main volume', 'bool', false]] },
  weather: { name: 'Weather', w: 3, h: 2, min: [2, 1], options: [['town', 'Town', 'towns', ''], ['unit', 'Degrees', [['c', 'Celsius'], ['f', 'Fahrenheit']], 'c'], ['wind', 'Wind in', [['ms', 'm/s'], ['mph', 'mph'], ['kmh', 'km/h']], 'ms'], ['days', 'Days ahead', 'bool', true]] },
  calendar: { name: 'Calendar', w: 3, h: 3, min: [2, 2], options: [['first', 'Week starts', [['', 'As Windows has it'], ['1', 'Monday'], ['0', 'Sunday']], ''], ['weeks', 'Week numbers', 'bool', false]] },
  deck: { name: 'Shortcut keys', w: 3, h: 2, min: [1, 1], options: [] },
  timer: { name: 'Timer', w: 3, h: 2, min: [2, 1], options: [['counts', 'Counts', [['down', 'Down'], ['up', 'Up']], 'down'], ['minutes', 'Minutes', ['1', '3', '5', '10', '15', '20', '25', '30', '45', '60'].map((m) => [m, m]), '5'], ['tell', 'Notification at the end', 'bool', true]] },
  note: { name: 'Note', w: 3, h: 3, min: [2, 1], options: [['note', 'Note', 'notes', ''], ['ticks', 'Tick lines off', 'bool', true]] },
  assist: { name: 'Assistant', w: 3, h: 2, min: [2, 1], options: [['app', 'Assistant', [['claude', 'Claude'], ['gpt', 'ChatGPT'], ['local', 'Local model']], 'claude']] },
  term: { name: 'Terminal', w: 5, h: 3, min: [3, 2], options: [['shell', 'Shell', [['powershell', 'PowerShell'], ['cmd', 'Command Prompt'], ['wsl', 'WSL']], 'powershell'], ['letters', 'Letters', [['12', 'Small'], ['14', 'Medium'], ['17', 'Large']], '14']] },
  keys: { name: 'Mute and lock', w: 3, h: 1, min: [2, 1], options: [['mute', 'Mute', 'bool', true], ['lock', 'Lock', 'bool', true]] },
  key: { name: 'Key', w: 1, h: 1, min: [1, 1], options: [] },
  micmix: { name: 'Mic mix', w: 3, h: 1, min: [2, 1], options: [['meters', 'Level meters', 'bool', true], ['reverb', 'Reverb', 'bool', true]] },
  obs: { name: 'OBS', w: 3, h: 2, min: [2, 1], options: [['bitrate', 'Bitrate', 'bool', true], ['dropped', 'Dropped frames', 'bool', true], ['record', 'Recording', 'bool', true]] },
};
// ---------- the mic mix tile ----------
// "Duck the music" is 0 to 24 dB, 0 for off, on a slider that runs 0 to 100 as they all do.
const DASH_DUCK_MOST = 24;
const dashMicDuckAt = (db) => Math.round(Math.max(0, Math.min(DASH_DUCK_MOST, Number(db) || 0)) / DASH_DUCK_MOST * 100);
const dashMicDuckOf = (at) => Math.round(Math.max(0, Math.min(100, Number(at) || 0)) / 100 * DASH_DUCK_MOST);
const dashMicDuckWords = (at) => (dashMicDuckOf(at) ? `${dashMicDuckOf(at)} dB` : 'Off');
// Where the voice's slider stands: held low, it stands where it is heard, so that a small move
// is a small change.
const dashMicStands = (set, state) => (state?.held_low == null || state.phase === 'off' ? set.monitor : Math.min(state.held_low, set.monitor));
// What the mix is doing, in a line.
function dashMicLine(s) {
  if (!s || s.phase === 'off') return 'Off.';
  if (s.phase === 'moving') return 'Waiting for the sound devices...';
  return `${s.input} to ${s.output}${s.latency_ms == null ? '' : `, about ${Math.round(s.latency_ms)} ms`}.`;
}
// What is wrong or worth knowing, most pressing first.
function dashMicWarns(s, set) {
  if (!s) return [];
  const out = [], held = s.held_low != null && s.phase !== 'off';
  if (s.error) out.push(String(s.error));
  if (held) out.push(`${s.held_why === 'howl' ? 'The microphone began to howl, so your voice is held' : s.held_why === 'output' ? 'The output is another one, so your voice is held' : 'The mix started by itself, so your voice is held'} at ${s.held_low}%. Move its level to set it yourself.`);
  if (s.windows_listens) out.push('Windows is also playing this microphone back, which makes an echo. Switch off "Listen to this device" for it in Sound settings.');
  if (s.duck_trouble) out.push('The music is not turned down, because the volumes to go back to could not be saved.');
  if (s.suggested && set && s.suggested !== set.mode && s.phase !== 'off') out.push(s.suggested === 'speakers' ? 'This output looks like speakers. Speakers mode guards against a howl.' : 'This output looks like headphones.');
  return out;
}
// The meters, from levels in dB: each how full its bar is, 0 to 1, and its words.
function dashMicMeters(l) {
  const share = (v) => Math.max(0, Math.min(1, ((Number(v) || 0) + 60) / 60)), part = (v) => Math.max(0, Math.min(1, (Number(v) || 0) / DASH_DUCK_MOST));
  const words = (v) => (!(v > -60) ? 'silent' : Math.round(v) + ' dB'), down = (v) => Math.round(Math.max(0, Number(v) || 0)) + ' dB';
  return { in: { part: share(l?.in_rms ?? -120), words: words(l?.in_peak ?? -120), high: (l?.in_peak ?? -120) > -3 }, down: { part: part(l?.reduction), words: down(l?.reduction) }, duck: { part: part(l?.duck), words: down(l?.duck) }, out: { part: share(l?.out_peak ?? -120), words: words(l?.out_peak ?? -120), high: (l?.out_peak ?? -120) > -1 } };
}
// A month for the calendar tile: its name, the short names of the days from the first day of
// the week, and whole weeks of days, each with whether it is in the month and whether it is
// today. `first` is 0 for Sunday to 6 for Saturday. The week's number is the ISO one of its
// Thursday.
function dashMonth(now, first) {
  const y = now.getFullYear(), m = now.getMonth(), start = new Date(y, m, 1);
  start.setDate(1 - ((start.getDay() - first + 7) % 7));
  const weeks = [];
  for (const d = new Date(start); weeks.length < 6 && (weeks.length === 0 || d.getMonth() === m && d.getFullYear() === y || weeks.length * 7 < 28); ) {
    const days = [];
    for (let i = 0; i < 7; i++, d.setDate(d.getDate() + 1)) days.push({ n: d.getDate(), inMonth: d.getMonth() === m, today: d.toDateString() === now.toDateString(), at: new Date(d) });
    const thu = new Date(days.find((x) => x.at.getDay() === 4).at), jan = new Date(thu.getFullYear(), 0, 1);
    weeks.push({ number: Math.floor((thu - jan) / 6048e5) + 1, days });
    if (d.getMonth() !== m) break;
  }
  return { name: now.toLocaleDateString([], { month: 'long', year: 'numeric' }), days: weeks[0].days.map((x) => x.at.toLocaleDateString([], { weekday: 'short' })), weeks };
}
// A timer tile's count: `ms` is what was left (or, counting up, had run) when it last stood
// still, and `at` when it was set going, 0 while it stands. What it shows now:
const dashTimerNow = (s, now) => (!s.at ? s.ms : s.up ? s.ms + (now - s.at) : Math.max(0, s.ms - (now - s.at)));
// As 4:05, or 1:04:05 from an hour on. What is left rounds up, so 0:00 is shown only at the end.
function dashTimerWords(ms, up) {
  const s = up ? Math.floor(ms / 1000) : Math.ceil(ms / 1000), two = (n) => String(n).padStart(2, '0');
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
}
// The lines of a note that have words, each with its number among all the lines and whether it
// is ticked off: a ticked line starts with "[x] ".
const dashNoteLines = (text) => text.split('\n').map((line, i) => ({ i, done: line.startsWith('[x] '), words: line.startsWith('[x] ') ? line.slice(4) : line })).filter((l) => l.words.trim());
// What a tile is set to, or the kind's own default.
const dashOption = (t, key) => { const o = DASH_KINDS[t.kind]?.options.find((x) => x[0] === key); return t.options?.[key] ?? o?.[3]; };
// A chart of WSL by itself. Graphics has no share of WSL's to show.
const dashWslOnly = (t) => t.kind === 'chart' && dashOption(t, 'wsl') === 'only' && dashOption(t, 'metric') !== 'gpu';
const dashTileName = (t) => (dashWslOnly(t) ? 'WSL ' + DASH_METRICS.find(([v]) => v === dashOption(t, 'metric'))?.[1].toLowerCase() : '') || (t.kind === 'host' && dashOption(t, 'host')) || (t.kind === 'assist' && (dashOption(t, 'app') === 'gpt' ? 'ChatGPT' : 'Claude')) || (t.kind === 'chart' ? DASH_METRICS.find(([v]) => v === dashOption(t, 'metric'))?.[1] : DASH_KINDS[t.kind]?.name) || t.kind;
const dashOverlap = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
// Whether a tile would lie inside the page and on no other tile.
const dashFits = (page, t) => t.x >= 0 && t.y >= 0 && t.x + t.w <= page.columns && t.y + t.h <= page.rows && !page.tiles.some((o) => o.id !== t.id && dashOverlap(o, t));
// The first free place for a tile of this size, row by row. Null when the page is full.
function dashRoom(page, w, h) {
  for (let y = 0; y + h <= page.rows; y++) for (let x = 0; x + w <= page.columns; x++) if (dashFits(page, { id: '', x, y, w, h })) return { x, y };
  return null;
}
// Moves or resizes a tile by so many cells, if it then still fits. Says whether it did.
function dashShift(page, t, dx, dy, dw, dh) {
  const min = DASH_KINDS[t.kind].min, next = { ...t, x: t.x + dx, y: t.y + dy, w: Math.max(min[0], t.w + dw), h: Math.max(min[1], t.h + dh) };
  if (!dashFits(page, next)) return false;
  Object.assign(t, next);
  return true;
}
// A drag on a tile, on the plan in the main window or on the dashboard itself: `box` is what is
// dragged, `grip` its corner for resizing, `area` the grid it lies on. Each way goes by itself,
// so a tile slides along another that is in its way. `moved` is told at each step, `done` at
// the end with whether anything changed.
function dashDrag(page, t, box, grip, area, moved, done) {
  box.addEventListener('pointerdown', (e) => {
    if (e.button || e.target.closest('button:not(.dash-plan-tile)') && e.target.closest('button') !== box) return;
    const r = area.getBoundingClientRect(), cell = [r.width / page.columns, r.height / page.rows], from = { ...t }, sizing = e.target === grip;
    let changed = false;
    box.setPointerCapture(e.pointerId);
    box.onpointermove = (m) => {
      const dx = Math.round((m.clientX - e.clientX) / cell[0]), dy = Math.round((m.clientY - e.clientY) / cell[1]);
      const want = sizing ? [0, 0, from.x + from.w + dx - t.x - t.w, from.y + from.h + dy - t.y - t.h] : [from.x + dx - t.x, from.y + dy - t.y, 0, 0];
      const went = [dashShift(page, t, want[0], 0, want[2], 0), dashShift(page, t, 0, want[1], 0, want[3])];
      if (went.some(Boolean)) { changed = true; moved(); }
    };
    box.onpointerup = box.onpointercancel = () => { box.onpointermove = box.onpointerup = box.onpointercancel = null; done(changed); };
  });
}
// A new tile of this kind where there is room: its usual size, or the least it can do with.
// Gives the tile, or the reason there is none.
function dashNewTile(page, kind, options = {}) {
  const k = DASH_KINDS[kind];
  if (page.tiles.length >= 40) return 'A page holds 40 tiles at most.';
  const size = [[k.w, k.h], [k.min[0], k.h], k.min].map(([w, h]) => [Math.min(w, page.columns), Math.min(h, page.rows)]).find(([w, h]) => dashRoom(page, w, h));
  if (!size) return 'There is no room left on this page. Make a tile smaller, or add a page.';
  let id = 't1';
  for (let n = 1; page.tiles.some((t) => t.id === id); n++) id = 't' + n;
  const t = { id, kind, ...dashRoom(page, ...size), w: size[0], h: size[1], options };
  page.tiles.push(t);
  return t;
}
// What to add, in the order it is offered: [kind, name, options].
const DASH_ADDS = [...DASH_METRICS.map(([m, text]) => ['chart', text, { metric: m }]), ...Object.entries(DASH_KINDS).filter(([k]) => k !== 'chart').flatMap(([k, v]) => (k === 'assist' ? [[k, 'Claude', { app: 'claude' }], [k, 'ChatGPT', { app: 'gpt' }]] : [[k, v.name, {}]]))];
// A list in rows of at most `n`.
function dashRows(all, n) {
  const rows = [];
  for (let i = 0; i < all.length; i += n) rows.push(all.slice(i, i + n));
  return rows;
}
// ---------- a key of your own, one to a tile ----------
// The icons a key can have, by the names `ICONS` in src-tauri/src/deck.rs keeps: each a sign that
// the Segoe UI Symbol font draws in one colour.
const DASH_KEY_ICONS = { play: '\u25b6', pause: '\u23f8', stop: '\u23f9', music: '\u266a', speaker: '\u{1f50a}', mic: '\u{1f3a4}', game: '\u{1f3ae}', film: '\u{1f3ac}', camera: '\u{1f4f7}', chat: '\u{1f4ac}', mail: '\u2709', phone: '\u260e', globe: '\u{1f310}', folder: '\u{1f4c1}', pen: '\u270e', keyboard: '\u2328', gear: '\u2699', home: '\u2302', lock: '\u{1f512}', power: '\u23fb', bolt: '\u26a1', sun: '\u2600', moon: '\u263e', cloud: '\u2601', clock: '\u23f1', flag: '\u2691', star: '\u2605', heart: '\u2665' };
// The colours a key's face can have, besides the theme's own.
const DASH_KEY_COLOURS = ['#c0392b', '#d9822b', '#c9a227', '#3f8f4f', '#2a9d8f', '#2f6fb5', '#6c4fc4', '#b0408f', '#5a6068'];
// What a key does: [value, name, what goes in its field].
const DASH_KEY_DOES = [['open', 'Opens', 'A program, file or folder'], ['link', 'Web address', 'https://'], ['keys', 'Presses', 'Ctrl+Shift+Esc'], ['rig', 'Ace Rig', ''], ['obs', 'OBS', '']];
// What Ace Rig can do from a key, from what the quick panel knows: [what, name] in rows by kind.
// Nothing here is hard to undo.
function dashRigChoices(quick) {
  const p = quick?.power, m = quick?.modes;
  return [
    ['Sound and screen', [['mute', 'Mute'], ['lock', 'Lock']]],
    ['Gaming mode', (m?.modes || []).map((x) => ['mode:' + x.id, x.name])],
    ['Power mode', p && !p.mode_off ? [['power:efficiency', 'Efficiency'], ['power:balanced', 'Balanced'], ['power:performance', 'Performance']] : []],
    ['Power plan', (p?.plans || []).map((x) => ['plan:' + x.guid, x.name])],
  ].filter(([, all]) => all.length);
}
// Whether what a key does is on now, so that the key is lit. Only Ace Rig's own actions have a
// state; null where there is none to show.
function dashKeyLit(k, quick, obs) {
  if (k?.does === 'obs') return dashObsLit(k.what, obs);
  if (k?.does !== 'rig' || !quick) return null;
  const [kind, id] = [k.what.split(':')[0], k.what.slice(k.what.indexOf(':') + 1)];
  if (k.what === 'mute') return quick.muted == null ? null : !!quick.muted;
  if (kind === 'mode') return quick.modes?.active === id;
  if (kind === 'power') return !quick.power?.mode_off && quick.power?.mode === id;
  if (kind === 'plan') return !!quick.power?.plans?.some((x) => x.guid === id && x.active);
  return null;
}
// The words on a key that has no name of its own.
function dashKeyName(k, quick, obs) {
  if (!k) return 'New key';
  if (k.name) return k.name;
  if (k.does === 'obs') return dashObsFace(k.what, obs) || 'OBS';
  if (k.does === 'rig') return dashRigChoices(quick).flatMap(([, all]) => all).find(([v]) => v === k.what)?.[1] || 'Ace Rig';
  if (k.does === 'link') return k.what.replace(/^https?:\/\/(www\.)?/, '').split('/')[0] || 'Web address';
  if (k.does === 'keys') return k.what || 'Shortcut';
  return k.what.split(/[\\/]/).filter(Boolean).pop()?.replace(/\.(exe|lnk)$/i, '') || 'Key';
}
// Arguments as they are written, one to a line, and as they are kept, a list.
const dashKeyArgs = (text) => text.split('\n').map((a) => a.trim()).filter(Boolean);
// Dark or light words on a face of this colour.
function dashKeyInk(colour) {
  const n = parseInt(colour.slice(1), 16), lum = (0.299 * (n >> 16) + 0.587 * (n >> 8 & 255) + 0.114 * (n & 255)) / 255;
  return lum > 0.6 ? '#16171a' : '#ffffff';
}
// ---------- seen through ----------
// How see-through tiles can be made from the dashboard's menus, in percent, and how much shade
// of the page's colour can lie over a background.
const DASH_GLASS = [[0, 'Solid'], [25, '25%'], [50, '50%'], [75, '75%'], [100, 'Clear']];
const DASH_VEIL = [[0, 'None'], [20, '20%'], [40, '40%'], [60, '60%'], [80, '80%']];
// How see-through a tile is: its own amount where it has one, the look's otherwise.
function dashTileGlass(t, look) {
  const own = t?.options?.glass;
  const n = own === '' || own == null ? NaN : Number(own);
  return Number.isFinite(n) ? Math.min(100, Math.max(0, Math.round(n))) : Math.min(100, Math.max(0, Number(look?.glass) || 0));
}
// Whether a tile lets so much through that its words need an edge to be read by. Only where
// there is something behind the tiles to show.
const dashTileThin = (t, look) => !!look?.back && dashTileGlass(t, look) >= 60;
// ---------- round a tile ----------
// The line round a tile: as the look draws it, or without the line and the tick on it.
const DASH_EDGES = [['', 'Line'], ['none', 'No line']];
// What is round a tile: its own choice where it has one ("line" asks for the line among tiles
// that have none), the look's otherwise. '' is the line.
function dashTileEdge(t, look) {
  const own = t?.options?.edge;
  if (own === 'line') return '';
  if (own === 'none') return own;
  return look?.edge === 'none' ? 'none' : '';
}
// What the dithered look dithers, each of which can be flat by itself: the band behind a tile's
// heading, the fill of a chart, the empty part of a bar. The look keeps the ones that are flat.
const DASH_FLATS = [['band', 'Headings'], ['charts', 'Charts'], ['bars', 'Bars']];
const dashFlatToggle = (look, what) => { const now = look?.flat || []; return DASH_FLATS.map(([v]) => v).filter((v) => (v === what) !== now.includes(v)); };
// Whether a tile has the dithered band behind its heading: its own choice ("on" or "off"),
// the look's otherwise.
function dashTileBand(t, look) {
  const own = t?.options?.band;
  if (own === 'on') return true;
  if (own === 'off') return false;
  return !(look?.flat || []).includes('band');
}// ---------- OBS ----------
// What a key can ask of OBS: "stream:start", "scene:Main" and so on, as src-tauri/src/obs.rs
// reads them. Split at the first colon only, since a scene's name can have one.
const dashObsParts = (what) => { const i = String(what || '').indexOf(':'); return i < 0 ? [String(what || ''), ''] : [what.slice(0, i), what.slice(i + 1)]; };
const DASH_OBS_FIXED = [
  ['Stream', [['stream:toggle', 'Go live or end'], ['stream:start', 'Go live'], ['stream:stop', 'End stream']]],
  ['Recording', [['record:toggle', 'Record or stop'], ['record:start', 'Record'], ['record:stop', 'Stop recording']]],
  ['Camera and replay', [['camera:toggle', 'Virtual camera'], ['replay:save', 'Save replay'], ['open', 'Open OBS']]],
];
// What a key is to do with a name that is typed while OBS is closed: [start of what, words].
const DASH_OBS_NAMED = [['scene:', 'Switch to scene'], ['mutetoggle:', 'Mute or unmute'], ['mute:', 'Mute'], ['unmute:', 'Unmute']];
// The choices in rows: the ones OBS always has, then its scenes and sound inputs while it is open.
function dashObsChoices(obs) {
  const open = obs?.link === 'open';
  return [...DASH_OBS_FIXED,
    ['Scene', open ? (obs.scenes || []).map((s) => ['scene:' + s, s]) : []],
    ['Sound', open ? (obs.inputs || []).map((i) => ['mutetoggle:' + i.name, i.name]) : []],
  ].filter(([, all]) => all.length);
}
// What a key does, in words; `short` is what goes on a key that has no name.
function dashObsWords(what, short) {
  const fixed = DASH_OBS_FIXED.flatMap(([, all]) => all).find(([v]) => v === what);
  if (fixed) return fixed[1];
  const [kind, name] = dashObsParts(what), named = DASH_OBS_NAMED.find(([v]) => v === kind + ':');
  if (!named || !name) return '';
  return short ? name : `${named[1]} ${name}`;
}
// The words on an OBS key with no name: a key that goes either way says which way it goes now.
// A key that waits for its second press says so in its own place.
function dashObsFace(what, obs) {
  const open = obs?.link === 'open';
  // While OBS is on its way to the streaming service or away from it, every stream key says so:
  // a press then would do nothing, and the key must not look as if it had not been pressed.
  const changing = open && what.startsWith('stream:') ? obs.stream?.changing : '';
  if (changing === 'starting') return 'Starting';
  if (changing === 'stopping') return 'Stopping';
  if (what === 'stream:toggle' && open) return obs.stream?.on ? 'End stream' : 'Go live';
  if (what === 'record:toggle' && open) return obs.record?.on ? 'Stop recording' : 'Record';
  return dashObsWords(what, true);
}
// Whether what an OBS key does is on now. Null while OBS is closed and where there is no state.
function dashObsLit(what, obs) {
  if (obs?.link !== 'open') return null;
  const [kind, name] = dashObsParts(what);
  if (kind === 'stream') return !!obs.stream?.on;
  if (kind === 'record') return !!obs.record?.on;
  if (kind === 'camera') return obs.camera == null ? null : !!obs.camera;
  if (kind === 'scene') return obs.scene === name;
  const input = (obs.inputs || []).find((i) => i.name === name);
  if (kind === 'mute' || kind === 'mutetoggle') return input ? !!input.muted : null;
  if (kind === 'unmute') return input ? !input.muted : null;
  return null;
}
// Whether anything on the page in view needs to hear from OBS: a tile of it, or a key for it.
const dashObsNeeded = (tiles, deck) => (tiles || []).some((t) => t.kind === 'obs' || (t.kind === 'key' && (deck || []).some((k) => k.id === t.options?.key && k.does === 'obs')));
// What of OBS's state changes how keys are drawn: never the time or the bitrate, which move
// every second and would draw a key anew under a finger.
const dashObsSig = (obs) => (obs ? [obs.link, !!obs.stream?.on, !!obs.record?.on, obs.camera, obs.scene, (obs.inputs || []).map((i) => [i.name, i.muted]), obs.stream?.changing || '', obs.armed ? [obs.armed.key, obs.armed.doing] : null] : null);
// Hours, minutes and seconds of a stream or a recording.
function dashObsTime(ms) {
  const s = Math.max(0, Math.floor((ms || 0) / 1000)), two = (n) => String(n).padStart(2, '0');
  return `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}`;
}
// The lines of the OBS tile: [class, words]. Closed, it says why.
function dashObsLines(obs, options) {
  if (obs?.link !== 'open') return [['why', obs?.why || (obs?.link === 'connecting' ? 'Looking for OBS.' : 'OBS is not open.')]];
  const s = obs.stream || {}, r = obs.record || {}, on = (k) => options?.[k] !== false, n = (v) => Number(v || 0).toLocaleString('en-GB');
  return [
    ['obs-live' + (s.on ? ' on' : ''), s.changing === 'starting' ? 'Starting the stream' : s.changing === 'stopping' ? 'Ending the stream' : s.on ? (s.reconnecting ? 'Reconnecting ' : 'Live ') + dashObsTime(s.ms) : 'Not live'],
    obs.scene ? ['obs-scene', obs.scene] : null,
    s.on && on('bitrate') ? ['obs-rate', s.kbps == null ? 'Measuring the bitrate' : `${n(Math.round(s.kbps))} kb/s`] : null,
    s.on && on('dropped') ? ['obs-drop', `${n(s.dropped)} of ${n(s.frames)} frames dropped` + (s.frames ? ` (${(100 * (s.dropped || 0) / s.frames).toFixed(2)}%)` : '')] : null,
    r.on && on('record') ? ['obs-rec', (r.paused ? 'Recording paused ' : 'Recording ') + dashObsTime(r.ms)] : null,
  ].filter(Boolean);
}// ---------- lyrics ----------
// The line of a song that is being sung at `ms`: the last whose time has come, -1 before the first.
function dashLyricAt(lines, ms) {
  let at = -1;
  for (let i = 0; i < (lines || []).length; i++) { if (lines[i].ms <= ms) at = i; else break; }
  return at;
}
// How late a tile shows its lyrics, in half seconds either way, kept within ten seconds.
const dashLyricLate = (t) => Math.max(-20, Math.min(20, Math.round(Number(t?.options?.late) || 0)));
const dashLyricLateWords = (n) => (n === 0 ? 'In time' : `${Math.abs(n) / 2} s ${n > 0 ? 'later' : 'earlier'}`);
// What is shown of what was found: lines with a time where the song has them and the player
// says where it is, lines to read otherwise. Nothing found is nothing shown.
// What was done to find the words of the song in front, in a sentence for the tile's menu.
// `d` is what the app said of it, none while it was not asked. `at` is how the tile stands:
// whether a song plays, whether its lyrics are off, whether it is too low for a line, and
// whether the player says how far the song is.
function dashLyricWhy(d, at) {
  if (!at.playing) return 'Nothing with a title is playing.';
  if (at.off) return 'Lyrics are switched off for this tile.';
  if (at.low) return 'This tile is too low to show a line, so nothing is asked. Make it taller, or open it full screen.';
  if (!d) return 'Not asked yet.';
  const w = d.why || {}, names = `\u201c${w.title || ''}\u201d by \u201c${w.artist || ''}\u201d`;
  if (w.trouble === 'unnamed') return `The player gives ${w.title ? 'no artist' : 'no title'}, so nothing was asked.`;
  if (w.trouble === 'off') return `Finding lyrics online is off, and nothing is kept for ${names}.`;
  if (w.trouble === 'wait') return `lrclib.net asked to be left alone for a while, so ${names} was not asked for.`;
  if (w.trouble === 'failed') return `lrclib.net could not be reached for ${names}. It is tried again shortly.`;
  const length = w.seconds ? '' : ' The player gives no length.';
  if (!d.found) return `${d.from === 'cache' ? 'Asked lrclib.net earlier' : 'Asked lrclib.net'} for ${names}: nothing found.${length}`;
  const how = { kept: 'Kept on this PC', exact: 'Found on lrclib.net', names: 'Found on lrclib.net by its names alone', search: 'Found on lrclib.net by a search' }[w.how] || 'Found';
  const kind = d.instrumental ? 'it has no words' : !(d.synced || []).length ? 'words without times' : at.timed ? 'timed lines' : 'timed lines, shown without their times because the player does not say how far the song is';
  return `${how} for ${names}: ${kind}.${length}`;
}function dashLyricLines(found, timed) {
  if (!found?.found) return { synced: false, lines: [] };
  if (timed && found.synced?.length) return { synced: true, lines: found.synced };
  const plain = found.plain?.length ? found.plain : (found.synced || []).map((l) => l.text);
  return { synced: false, lines: plain.map((text) => ({ text })) };
}