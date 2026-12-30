// The Mic mix tile on the dashboard: its kind, its sliders' numbers, what it says and warns of,
// its meters, and how it talks to the app. All with made-up data: no microphone is opened.
// Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ui = (name) => fs.readFileSync(path.join(__dirname, '..', 'ui', name), 'utf8');
const box = {};
vm.createContext(box);
vm.runInContext(ui('dashkinds.js') + ';this.d = { DASH_KINDS, DASH_ADDS, dashOption, dashMicDuckAt, dashMicDuckOf, dashMicDuckWords, dashMicStands, dashMicLine, dashMicWarns, dashMicMeters };', box);
const d = box.d;
const plain = (v) => JSON.parse(JSON.stringify(v));
const off = { phase: 'off', input: '', output: '', latency_ms: null, windows_listens: false, held_low: null, held_why: null, mode: 'headphones', suggested: null, duck_trouble: false, error: '', output_id: '' };
const on = { ...off, phase: 'on', input: 'Desk mic', output: 'Big cans', latency_ms: 11.6, output_id: 'o1' };
const set = { monitor: 60, mode: 'headphones', duck: 6, reverb: true, reverb_amount: 25 };

test('there is a Mic mix tile, one row high, that the app keeps', () => {
  const k = d.DASH_KINDS.micmix;
  assert.deepStrictEqual(plain([k.name, k.w, k.h, k.min]), ['Mic mix', 3, 1, [2, 1]]);
  assert.deepStrictEqual(plain(k.options.map(([key, , type, usual]) => [key, type, usual])), [['meters', 'bool', true], ['reverb', 'bool', true]]);
  assert.ok(d.DASH_ADDS.some(([kind, name]) => kind === 'micmix' && name === 'Mic mix'));
  const rust = fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'src', 'dash.rs'), 'utf8');
  assert.match(rust, /KINDS: \[&str; 20\]/);
  assert.match(rust, /"micmix"/);
});

test('the music slider runs 0 to 24 dB, with 0 for off', () => {
  assert.deepStrictEqual([0, 6, 12, 24, 30, -3, 'x'].map(d.dashMicDuckAt), [0, 25, 50, 100, 100, 0, 0]);
  assert.deepStrictEqual([0, 2, 25, 50, 100, 140, -5].map(d.dashMicDuckOf), [0, 0, 6, 12, 24, 24, 0]);
  for (let db = 0; db <= 24; db++) assert.strictEqual(d.dashMicDuckOf(d.dashMicDuckAt(db)), db);
  assert.deepStrictEqual([0, 1, 25, 100].map(d.dashMicDuckWords), ['Off', 'Off', '6 dB', '24 dB']);
});

test('a level that is held low stands where it is heard', () => {
  assert.strictEqual(d.dashMicStands(set, on), 60);
  assert.strictEqual(d.dashMicStands(set, { ...on, held_low: 20 }), 20);
  assert.strictEqual(d.dashMicStands({ ...set, monitor: 10 }, { ...on, held_low: 20 }), 10);
  assert.strictEqual(d.dashMicStands(set, { ...off, held_low: 20 }), 60);
  assert.strictEqual(d.dashMicStands(set, null), 60);
});

test('says what it is doing, with the delay', () => {
  assert.strictEqual(d.dashMicLine(null), 'Off.');
  assert.strictEqual(d.dashMicLine(off), 'Off.');
  assert.strictEqual(d.dashMicLine({ ...on, phase: 'moving' }), 'Waiting for the sound devices...');
  assert.strictEqual(d.dashMicLine(on), 'Desk mic to Big cans, about 12 ms.');
  assert.strictEqual(d.dashMicLine({ ...on, latency_ms: null }), 'Desk mic to Big cans.');
});

test('warns of what is wrong, the most pressing first', () => {
  assert.deepStrictEqual(plain(d.dashMicWarns(null, set)), []);
  assert.deepStrictEqual(plain(d.dashMicWarns(on, set)), []);
  const all = d.dashMicWarns({ ...on, error: 'The microphone went away.', held_low: 20, held_why: 'howl', windows_listens: true, duck_trouble: true, suggested: 'speakers' }, set);
  assert.strictEqual(all.length, 5);
  assert.strictEqual(all[0], 'The microphone went away.');
  assert.match(all[1], /^The microphone began to howl, so your voice is held at 20%\./);
  assert.match(all[2], /^Windows is also playing this microphone back/);
  assert.match(all[3], /^The music is not turned down/);
  assert.match(all[4], /looks like speakers/);
  assert.match(d.dashMicWarns({ ...on, held_low: 15, held_why: 'output' }, set)[0], /^The output is another one, so your voice is held at 15%/);
  assert.match(d.dashMicWarns({ ...on, held_low: 15, held_why: 'start' }, set)[0], /^The mix started by itself, so your voice is held at 15%/);
  // Nothing is held and nothing looked at while it is off, and a mode that fits is not spoken of.
  assert.deepStrictEqual(plain(d.dashMicWarns({ ...off, held_low: 15, held_why: 'start', suggested: 'speakers' }, set)), []);
  assert.deepStrictEqual(plain(d.dashMicWarns({ ...on, suggested: 'headphones' }, set)), []);
  assert.match(d.dashMicWarns({ ...on, suggested: 'headphones' }, { ...set, mode: 'speakers' })[0], /looks like headphones/);
});

test('the meters read levels in dB', () => {
  const m = d.dashMicMeters({ in_peak: -2, in_rms: -30, out_peak: -12, reduction: 6, duck: 12 });
  assert.deepStrictEqual(plain(m.in), { part: 0.5, words: '-2 dB', high: true });
  assert.deepStrictEqual(plain(m.down), { part: 0.25, words: '6 dB' });
  assert.deepStrictEqual(plain(m.duck), { part: 0.5, words: '12 dB' });
  assert.deepStrictEqual(plain(m.out), { part: 0.8, words: '-12 dB', high: false });
  const quiet = d.dashMicMeters({ in_peak: -90, in_rms: -90, out_peak: -60, reduction: 0, duck: 40 });
  assert.deepStrictEqual(plain([quiet.in, quiet.out.words, quiet.duck.part]), [{ part: 0, words: 'silent', high: false }, 'silent', 1]);
  const none = d.dashMicMeters(undefined);
  assert.deepStrictEqual(plain([none.in.part, none.in.words, none.down.words, none.out.part]), [0, 'silent', '0 dB', 0]);
});

test('the tile talks to the app only through the mic mix commands, and never starts it by itself', () => {
  const js = ui('dash.js').replace(/\r\n/g, '\n');
  const part = js.slice(js.indexOf('// ---------- mic mix ----------'), js.indexOf('// The key set-up menu while it is on OBS'));
  const asked = [...part.matchAll(/'(mic_mix_\w+)'/g)].map((m) => m[1]).sort();
  assert.deepStrictEqual([...new Set(asked)], ['mic_mix_change', 'mic_mix_settings', 'mic_mix_start', 'mic_mix_state', 'mic_mix_stop', 'mic_mix_watch'].filter((n) => n !== 'mic_mix_watch'));
  // Starting and stopping happen in the key's own press and nowhere else.
  assert.strictEqual(part.split('mic_mix_start').length, 2);
  assert.match(part, /m\.key = key\('Start', async \(\) => \{[^}]*'mic_mix_start' : 'mic_mix_stop'/);
  // The level goes with the output it was moved for, and a tap that moved nothing sends nothing.
  assert.match(part, /\{ monitor: v \}, \.\.\.\(keep \? \[true\] : \[\]\), mic\.state\?\.output_id \|\| ''\)/);
  assert.match(part, /input\.onchange = \(\) => \{ if \(!moved\) return;/);
  // Nothing of the old command is left, and the levels are asked for only while somebody looks.
  assert.doesNotMatch(js, /'mic_mix_set'/);
  assert.match(js, /setInterval\(\(\) => \{ if \(micWatched\(\)\) invoke\('mic_mix_watch'\)/);
  assert.match(js, /const micWatched = \(\) => !document\.hidden && mic\.state\?\.phase === 'on'/);
  // No sound is made by the page: that is the app's.
  assert.doesNotMatch(part, /AudioContext|new Audio|getUserMedia/);
});

test('one row shows the key and the voice, and taller tiles the rest', () => {
  const css = ui('dash.css').replace(/\r\n/g, '\n');
  assert.match(css, /@container \(max-height: 150px\) \{ \.mic-body > :not\(\.mic-top\) \{ display: none; \} \}/);
  assert.match(css, /\.dash-tile\.kind-micmix \.screen-line > span:first-child \{ display: block; \}/);
  assert.match(css, /body\.dash \.mic-body \.ace-cassette > \.cassette-aperture > \.btn \{ --key: 52px; \}/);
  assert.match(css, /body\.dash \.mic-body \.ace-range \{ min-block-size: 52px; \}/);
});
