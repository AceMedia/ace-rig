// OBS on the dashboard: what a key can ask of it, when a key is lit, what the tile says, and
// when the page asks at all. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ui = (name) => fs.readFileSync(path.join(__dirname, '..', 'ui', name), 'utf8');
const box = {};
vm.createContext(box);
vm.runInContext(ui('dashkinds.js') + ';this.d = { DASH_KINDS, DASH_ADDS, DASH_KEY_DOES, DASH_OBS_FIXED, DASH_OBS_NAMED, dashKeyLit, dashKeyName, dashObsParts, dashObsChoices, dashObsWords, dashObsFace, dashObsLit, dashObsNeeded, dashObsSig, dashObsTime, dashObsLines };', box);
const d = box.d;
const plain = (v) => JSON.parse(JSON.stringify(v));
const open = () => ({ link: 'open', why: '', stream: { on: false, reconnecting: false, ms: 0, kbps: null, dropped: 0, frames: 0 }, record: { on: false, paused: false, ms: 0 }, camera: false, replay: null, scene: 'Game: one', scenes: ['Starting', 'Game: one'], inputs: [{ name: 'Mic/Aux', muted: true }, { name: 'Desktop Audio', muted: false }], armed: null });
const closed = { link: 'closed', why: 'OBS is not open.', stream: null, record: null, camera: null, replay: null, scene: null, scenes: [], inputs: [], armed: null };
const key = (what, name = '') => ({ id: 'k', name, does: 'obs', what });

test('OBS is a kind of key and a tile, offered with the others', () => {
  assert.ok(d.DASH_KEY_DOES.some(([v, name]) => v === 'obs' && name === 'OBS'));
  assert.deepStrictEqual(plain([d.DASH_KINDS.obs.w, d.DASH_KINDS.obs.h, d.DASH_KINDS.obs.min]), [3, 2, [2, 1]]);
  assert.ok(d.DASH_ADDS.some(([kind, name]) => kind === 'obs' && name === 'OBS'));
  const rust = fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'src', 'dash.rs'), 'utf8');
  assert.match(rust, /"obs"/);
});

test('what a key asks of OBS is one of a fixed few things, or a thing with a name', () => {
  const fixed = d.DASH_OBS_FIXED.flatMap(([, all]) => all.map(([v]) => v));
  assert.deepStrictEqual(plain(fixed), ['stream:toggle', 'stream:start', 'stream:stop', 'record:toggle', 'record:start', 'record:stop', 'camera:toggle', 'replay:save', 'open']);
  assert.deepStrictEqual(plain(d.DASH_OBS_NAMED.map(([v]) => v)), ['scene:', 'mutetoggle:', 'mute:', 'unmute:']);
  // A name is everything after the first colon, colons and all.
  assert.deepStrictEqual(plain(d.dashObsParts('scene:Game: one')), ['scene', 'Game: one']);
  assert.deepStrictEqual(plain(d.dashObsParts('open')), ['open', '']);
  // Scenes and sound inputs are offered only from what OBS itself says, while it is open.
  assert.deepStrictEqual(plain(d.dashObsChoices(closed).map(([row]) => row)), ['Stream', 'Recording', 'Camera and replay']);
  const rows = d.dashObsChoices(open());
  assert.deepStrictEqual(plain(rows.find(([row]) => row === 'Scene')[1]), [['scene:Starting', 'Starting'], ['scene:Game: one', 'Game: one']]);
  assert.deepStrictEqual(plain(rows.find(([row]) => row === 'Sound')[1].map(([v]) => v)), ['mutetoggle:Mic/Aux', 'mutetoggle:Desktop Audio']);
  assert.deepStrictEqual(plain(d.dashObsChoices(null).map(([row]) => row)), ['Stream', 'Recording', 'Camera and replay']);
});

test('a key says what it does, and one that goes either way says which way it goes now', () => {
  assert.strictEqual(d.dashObsWords('scene:Game: one'), 'Switch to scene Game: one');
  assert.strictEqual(d.dashObsWords('mutetoggle:Mic/Aux'), 'Mute or unmute Mic/Aux');
  assert.strictEqual(d.dashObsWords('replay:save'), 'Save replay');
  assert.deepStrictEqual([d.dashObsWords('scene:'), d.dashObsWords('nonsense:x'), d.dashObsWords('')], ['', '', '']);
  const live = open(); live.stream.on = true; live.record.on = true;
  assert.deepStrictEqual([d.dashKeyName(key('stream:toggle'), null, open()), d.dashKeyName(key('stream:toggle'), null, live), d.dashKeyName(key('stream:toggle'), null, closed)], ['Go live', 'End stream', 'Go live or end']);
  assert.deepStrictEqual([d.dashKeyName(key('record:toggle'), null, open()), d.dashKeyName(key('record:toggle'), null, live)], ['Record', 'Stop recording']);
  assert.deepStrictEqual([d.dashKeyName(key('scene:Starting'), null, open()), d.dashKeyName(key('mute:Mic/Aux'), null, closed), d.dashKeyName(key('scene:Starting', 'Intro'), null, open()), d.dashKeyName(key(''), null, open())], ['Starting', 'Mic/Aux', 'Intro', 'OBS']);
});

test('a key is lit from what OBS says, and has no light while OBS is closed', () => {
  const lit = (what, obs) => d.dashKeyLit(key(what), null, obs);
  const now = open();
  assert.deepStrictEqual(['stream:toggle', 'record:start', 'camera:toggle', 'scene:Game: one', 'scene:Starting', 'mutetoggle:Mic/Aux', 'mute:Desktop Audio', 'unmute:Mic/Aux', 'unmute:Desktop Audio'].map((w) => lit(w, now)), [false, false, false, true, false, true, false, false, true]);
  now.stream.on = true; now.record.on = true; now.camera = true;
  assert.deepStrictEqual(['stream:start', 'stream:stop', 'record:toggle', 'camera:toggle'].map((w) => lit(w, now)), [true, true, true, true]);
  // No state: a thing done once, a name OBS does not have, and everything while it is closed.
  assert.deepStrictEqual(['replay:save', 'open', 'mute:Nobody'].map((w) => lit(w, now)), [null, null, null]);
  assert.deepStrictEqual(['stream:toggle', 'scene:Starting', 'mute:Mic/Aux'].map((w) => lit(w, closed)), [null, null, null]);
  assert.strictEqual(lit('stream:toggle', null), null);
  // Ace Rig's own keys are lit as before, whatever OBS says.
  assert.strictEqual(d.dashKeyLit({ id: 'k', does: 'rig', what: 'mute' }, { muted: true }, now), true);
});

test('the page asks of OBS only while a tile or a key of it is on the page in view', () => {
  const deck = [{ id: 'a', does: 'obs', what: 'open' }, { id: 'b', does: 'link', what: 'https://example.org' }];
  const tile = (kind, k) => ({ kind, options: k ? { key: k } : {} });
  assert.strictEqual(d.dashObsNeeded([tile('clock'), tile('key', 'b')], deck), false);
  assert.strictEqual(d.dashObsNeeded([tile('clock'), tile('key', 'a')], deck), true);
  assert.strictEqual(d.dashObsNeeded([tile('obs')], []), true);
  assert.strictEqual(d.dashObsNeeded([], deck), false);
  const dash = ui('dash.js');
  assert.ok(dash.includes("setInterval(() => { if (obsWanted()) loadObs(); }, 1000);"));
  assert.match(dash, /const obsWanted = \(\) => !document\.hidden && !\(game && gameView\) && \(dashObsNeeded\(tilesNow\(\), deck\)/);
  // Nothing else on the page asks.
  assert.strictEqual([...dash.matchAll(/invoke\('obs_state'/g)].length, 1);
});

test('keys are drawn anew for what changes them, never for the time or the bitrate', () => {
  const a = open(), b = open();
  a.stream.on = b.stream.on = true;
  b.stream.ms = 5000; b.stream.kbps = 6000; b.stream.frames = 300; b.record.ms = 900;
  assert.deepStrictEqual(plain(d.dashObsSig(a)), plain(d.dashObsSig(b)));
  const c = open(); c.stream.on = true; c.inputs[1].muted = true;
  assert.notDeepStrictEqual(plain(d.dashObsSig(a)), plain(d.dashObsSig(c)));
  const e = open(); e.stream.on = true; e.armed = { key: 'k', doing: 'stop', left_ms: 3000 };
  const f = open(); f.stream.on = true; f.armed = { key: 'k', doing: 'stop', left_ms: 2000 };
  assert.notDeepStrictEqual(plain(d.dashObsSig(a)), plain(d.dashObsSig(e)));
  assert.deepStrictEqual(plain(d.dashObsSig(e)), plain(d.dashObsSig(f)));
  assert.strictEqual(d.dashObsSig(null), null);
  assert.ok(ui('dash.js').includes('deck, dashObsSig(obs)]);'));
});

test('the tile says what OBS is doing, and why when it is closed', () => {
  assert.deepStrictEqual([d.dashObsTime(0), d.dashObsTime(59999), d.dashObsTime(3723000), d.dashObsTime(undefined)], ['0:00:00', '0:00:59', '1:02:03', '0:00:00']);
  assert.deepStrictEqual(plain(d.dashObsLines(closed, {})), [['why', 'OBS is not open.']]);
  assert.deepStrictEqual(plain(d.dashObsLines(null, {})), [['why', 'OBS is not open.']]);
  assert.deepStrictEqual(plain(d.dashObsLines(open(), {})), [['obs-live', 'Not live'], ['obs-scene', 'Game: one']]);
  const live = open();
  Object.assign(live.stream, { on: true, ms: 65000, kbps: 5999.6, dropped: 12, frames: 90000 });
  Object.assign(live.record, { on: true, ms: 61000 });
  assert.deepStrictEqual(plain(d.dashObsLines(live, {})), [['obs-live on', 'Live 0:01:05'], ['obs-scene', 'Game: one'], ['obs-rate', '6,000 kb/s'], ['obs-drop', '12 of 90,000 frames dropped (0.01%)'], ['obs-rec', 'Recording 0:01:01']]);
  // Each of the three can be left out, from the tile's own menu.
  assert.deepStrictEqual(plain(d.dashObsLines(live, { bitrate: false, dropped: false, record: false }).map(([c]) => c)), ['obs-live on', 'obs-scene']);
  live.stream.reconnecting = true; live.stream.kbps = null; live.record.paused = true;
  const lines = plain(d.dashObsLines(live, {}));
  assert.deepStrictEqual([lines[0][1], lines[2][1], lines[4][1]], ['Reconnecting 0:01:05', 'Measuring the bitrate', 'Recording paused 0:01:01']);
});

test('going live takes two presses, and nothing but a key in the owner\u2019s hand presses', () => {
  const dash = ui('dash.js');
  // A press says only which key it was: what the key does is the app's to know.
  for (const m of dash.matchAll(/invoke\('deck_press',\s*\{([^}]*)\}/g)) assert.strictEqual(m[1].trim(), 'id: k.id');
  // The key says it waits for its second press, and a key held down is one press.
  assert.ok(dash.includes("'Press again to go live'") && dash.includes("'Press again to end the stream'"));
  assert.ok(dash.includes("b.addEventListener('keydown', (e) => { if (e.repeat) e.preventDefault(); });"));
  // The page never asks OBS to start or stop anything itself: it has two commands, to hear and to open.
  assert.deepStrictEqual([...new Set([...dash.matchAll(/invoke\('(obs_[a-z_]+)'/g)].map((m) => m[1]))].sort(), ['obs_open', 'obs_state']);
  // What a chat tile, an assistant or a terminal says is never the source of a press or of OBS.
  for (const file of fs.readdirSync(path.join(__dirname, '..', 'ui')).filter((f) => /^(chat|assist|term)[^/]*\.js$/.test(f))) assert.ok(!/obs_|deck_press/.test(ui(file)), file);
  // The password is the app's alone: the page has no word for it.
  for (const file of ['dash.js', 'dashkinds.js', 'dashedit.js']) assert.ok(!/password/i.test(ui(file)), file);
});

test('while OBS is starting or ending the stream, the keys and the tile say so', () => {
  const now = open(); now.stream.changing = 'starting';
  assert.deepStrictEqual(['stream:toggle', 'stream:start', 'stream:stop'].map((w) => d.dashKeyName(key(w), null, now)), ['Starting', 'Starting', 'Starting']);
  assert.strictEqual(d.dashObsLines(now, {})[0][1], 'Starting the stream');
  now.stream.on = true; now.stream.changing = 'stopping';
  assert.deepStrictEqual([d.dashKeyName(key('stream:toggle'), null, now), d.dashObsLines(now, {})[0][1]], ['Stopping', 'Ending the stream']);
  // Other keys keep their words, and a key with a name of its own keeps that.
  assert.deepStrictEqual([d.dashKeyName(key('record:toggle'), null, now), d.dashKeyName(key('stream:toggle', 'Twitch'), null, now)], ['Record', 'Twitch']);
  // The change draws the keys anew.
  const settled = open(); settled.stream.on = true;
  assert.notDeepStrictEqual(plain(d.dashObsSig(now)), plain(d.dashObsSig(settled)));
  // The main window's Try cannot go live, and does not read as if it could.
  assert.ok(!/go live|end the stream/i.test(ui('dashedit.js')));
});