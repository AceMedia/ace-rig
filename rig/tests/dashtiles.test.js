// What the timer and note tiles of the dashboard work out. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const box = {};
vm.createContext(box);
vm.runInContext(fs.readFileSync(path.join(__dirname, '..', 'ui', 'dashkinds.js'), 'utf8') + ';this.d = { DASH_KINDS, DASH_ADDS, dashOption, dashTimerNow, dashTimerWords, dashNoteLines };', box);
const d = box.d;

test('a timer that stands shows what it holds, and one that runs counts from when it was started', () => {
  assert.strictEqual(d.dashTimerNow({ ms: 5000, at: 0 }, 99999), 5000);
  assert.strictEqual(d.dashTimerNow({ ms: 5000, at: 1000 }, 3000), 3000);
  assert.strictEqual(d.dashTimerNow({ ms: 5000, at: 1000 }, 9000), 0);
  assert.strictEqual(d.dashTimerNow({ ms: 5000, at: 1000, up: true }, 3000), 7000);
});

test('what is left rounds up and what has run rounds down, with hours from an hour on', () => {
  assert.deepStrictEqual([300000, 299001, 1, 0, 3600000, 3845000].map((ms) => d.dashTimerWords(ms)), ['5:00', '5:00', '0:01', '0:00', '1:00:00', '1:04:05']);
  assert.deepStrictEqual([0, 999, 61999].map((ms) => d.dashTimerWords(ms, true)), ['0:00', '0:00', '1:01']);
});

test('a note gives its lines with words, each with its own number and whether it is ticked', () => {
  assert.deepStrictEqual(JSON.parse(JSON.stringify(d.dashNoteLines('milk\n\n[x] eggs\n   \n[x] '))), [{ i: 0, done: false, words: 'milk' }, { i: 2, done: true, words: 'eggs' }]);
  assert.strictEqual(d.dashNoteLines('').length, 0);
});

test('both tiles are offered, with the choices the dashboard reads', () => {
  assert.ok(d.DASH_ADDS.some(([k, name]) => k === 'timer' && name === 'Timer') && d.DASH_ADDS.some(([k, name]) => k === 'note' && name === 'Note'));
  const t = { kind: 'timer', options: {} };
  assert.deepStrictEqual([d.dashOption(t, 'counts'), d.dashOption(t, 'minutes'), d.dashOption(t, 'tell')], ['down', '5', true]);
  assert.deepStrictEqual([d.dashOption({ kind: 'note', options: {} }, 'note'), d.dashOption({ kind: 'note', options: { ticks: false } }, 'ticks')], ['', false]);
  // One kind for both assistants, offered once for each.
  assert.deepStrictEqual(JSON.parse(JSON.stringify(d.DASH_ADDS.filter(([k]) => k === 'assist'))), [['assist', 'Claude', { app: 'claude' }], ['assist', 'ChatGPT', { app: 'gpt' }]]);
  // The core keeps only the kinds it knows.
  const kinds = fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'src', 'dash.rs'), 'utf8').match(/pub const KINDS: \[&str; \d+\] = \[(.*?)\];/)[1];
  for (const k of Object.keys(d.DASH_KINDS)) assert.ok(kinds.includes(`"${k}"`), k);
});
