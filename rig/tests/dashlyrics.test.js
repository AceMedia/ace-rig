// Lyrics on the Now playing tile, and one tile over the whole page: what the page works out,
// and what it may and may not ask of the app. Every line of a song here is made up.
// Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ui = (name) => fs.readFileSync(path.join(__dirname, '..', 'ui', name), 'utf8');
const box = {};
vm.createContext(box);
vm.runInContext(ui('dashkinds.js') + ';this.d = { DASH_KINDS, dashOption, dashLyricAt, dashLyricLate, dashLyricLateWords, dashLyricLines, dashLyricWhy };', box);
const d = box.d;
const plain = (v) => JSON.parse(JSON.stringify(v));
const song = [{ ms: 1000, text: 'The kettle sings at seven' }, { ms: 5000, text: '' }, { ms: 9000, text: 'Nobody has fed the cat' }];

test('the line being sung is the last whose time has come', () => {
  assert.deepStrictEqual([0, 999, 1000, 4999, 5000, 9000, 600000].map((ms) => d.dashLyricAt(song, ms)), [-1, -1, 0, 0, 1, 2, 2]);
  assert.deepStrictEqual([d.dashLyricAt([], 5000), d.dashLyricAt(undefined, 5000)], [-1, -1]);
});

test('a tile can show its lyrics a little earlier or later, within ten seconds', () => {
  const late = (v) => d.dashLyricLate({ options: v === undefined ? {} : { late: v } });
  assert.deepStrictEqual([late(undefined), late(3), late(-4), late(99), late(-99), late('2'), late('soon'), late(1.4)], [0, 3, -4, 20, -20, 2, 0, 1]);
  assert.deepStrictEqual([d.dashLyricLateWords(0), d.dashLyricLateWords(1), d.dashLyricLateWords(-3)], ['In time', '0.5 s later', '1.5 s earlier']);
});

test('lines move by themselves only where the song has times and the player says where it is', () => {
  const found = { found: true, synced: song, plain: ['The kettle sings at seven', 'Nobody has fed the cat'] };
  assert.deepStrictEqual(plain(d.dashLyricLines(found, true)), { synced: true, lines: song });
  assert.deepStrictEqual(plain(d.dashLyricLines(found, false)), { synced: false, lines: [{ text: 'The kettle sings at seven' }, { text: 'Nobody has fed the cat' }] });
  // Times alone can still be read by hand; words alone are never given times.
  assert.deepStrictEqual(plain(d.dashLyricLines({ found: true, synced: song, plain: [] }, false).lines.map((l) => l.text)), ['The kettle sings at seven', '', 'Nobody has fed the cat']);
  assert.strictEqual(d.dashLyricLines({ found: true, synced: [], plain: ['Bread is warm'] }, true).synced, false);
  // Nothing found is nothing shown, and never an error.
  for (const none of [null, undefined, { found: false, synced: song, plain: ['x'] }]) assert.deepStrictEqual(plain(d.dashLyricLines(none, true)), { synced: false, lines: [] });
});

test('lyrics are a choice of the tile, on unless it is switched off', () => {
  assert.ok(d.DASH_KINDS.media.options.some(([name, label, type, usual]) => name === 'lyrics' && label === 'Lyrics' && type === 'bool' && usual === true));
  assert.strictEqual(d.dashOption({ kind: 'media', options: {} }, 'lyrics'), true);
  assert.strictEqual(d.dashOption({ kind: 'media', options: { lyrics: false } }, 'lyrics'), false);
});

test('the page says only which player, and the words it gets are only ever text', () => {
  const dash = ui('dash.js');
  // The song is the app's to read from Windows: the page never sends a title or an artist.
  const asks = [...dash.matchAll(/invoke\('lyrics_for',\s*\{([^}]*)\}/g)].map((m) => m[1].trim());
  assert.deepStrictEqual(asks, ['id: p.id']);
  // Nothing is asked for a tile with lyrics off, or with nothing playing.
  assert.match(dash, /if \(!p \|\| dashOption\(t, 'lyrics'\) === false \|\| box\.clientHeight <= 150\) \{ slot\.hidden = true; return; \}\s*lyricsWant\(p\);/);
  // One asking for a song, however many tiles show it and however often they are filled.
  assert.match(dash, /if \(key === lyr\.key && !\(key && lyr\.at && !lyr\.data\?\.found && Date\.now\(\) - lyr\.at > 60000\)\) return;/);
  // A late answer never opens a menu that was closed, nor draws over another tile's.
  assert.ok(dash.includes('const mine = () => !!menu && menuOf?.id === t.id;'));
  // Where a line is, is counted from the lyrics themselves.
  assert.match(ui('dash.css'), /\.kind-media \.media-lyrics \{ position: relative;/);
  // A line is made as text. Nothing on the page reads markup from anywhere.
  assert.ok(dash.includes("slot.replaceChildren(...lines.map((l) => el('p', {}, l.text || '\\u00a0')));"));
  assert.ok(!/innerHTML|insertAdjacentHTML|outerHTML/.test(dash));
  // Looking online is switched from the tile's own menu, beside the line that says what is sent.
  assert.strictEqual(dash.split("invoke('lyrics_online_set'").length - 1, 1);
  assert.ok(dash.includes("el('p', { class: 'why' }, `${s.sends} ${s.credit}. ${s.kept} kept on this PC.`)"));
  // A chat tile, an assistant or a terminal has no say in it.
  for (const file of fs.readdirSync(path.join(__dirname, '..', 'ui')).filter((f) => /^(chat|assist|term)[^/]*\.js$/.test(f))) assert.ok(!/lyrics_/.test(ui(file)), file);
});

test('one tile can fill the page, and there is always a way back', () => {
  const dash = ui('dash.js'), css = ui('dash.css');
  // From any tile's menu, and by two taps on a heading.
  assert.ok(dash.includes("menuKey(full === t.id ? 'Leave full screen' : 'Full screen', () => fullSet(full === t.id ? '' : t.id))"));
  assert.ok(dash.includes("grid.addEventListener('dblclick'"));
  // Back by the key in the corner, by Escape, by turning the page, and by arranging.
  assert.ok(dash.includes("const out = key('Back', () => fullSet(''), 'btn-ghost');"));
  assert.ok(dash.includes("if (e.key === 'Escape' && full && !menu && !e.target.closest?.('input, textarea, select, [contenteditable], .term, .term-lines')) fullSet(''); }, true);"));
  assert.ok(dash.includes("at = to; full = '';"));
  assert.ok(dash.includes("if (arranging || !tilesNow().some((t) => t.id === full)) full = '';"));
  // It is never written with the layout: a dashboard starts as it was arranged.
  const save = dash.match(/function save\(\)[^\n]*\n(?:[^\n]*\n){0,6}/);
  assert.ok(save && !/full/.test(save[0]));
  // The other tiles keep their places and are not seen; the key back is finger-sized.
  assert.ok(css.includes('.dash-grid.has-full > .dash-tile:not(.full) { visibility: hidden; }'));
  assert.match(css, /body\.dash \.full-out \.ace-cassette > \.cassette-aperture > \.btn \{ --key: 56px;/);
});

test('a low tile has the one line being sung, and a lower one has none', () => {
  const css = ui('dash.css');
  assert.match(css, /@container \(max-height: 300px\) \{[^@]*\.media-lyrics p:not\(\.now\) \{ display: none; \}/);
  assert.match(css, /@container \(max-height: 150px\) \{ \.kind-media \.media-lyrics \{ display: none; \} \}/);
  // Lines that move by themselves take no finger; lines to read move under one, with no bar.
  assert.ok(css.includes('.kind-media .media-lyrics.synced { overflow-y: hidden; }'));
  assert.match(css, /\.dash-tile :is\([^)]*\.media-lyrics\) \{ overscroll-behavior: contain; scrollbar-width: none; \}/);
});

test('the menu says what was done to find the words', () => {
  const at = { playing: true, off: false, low: false, timed: true };
  const why = (how, trouble, more = {}) => ({ title: 'Teatime', artist: 'The Teapots', seconds: 185, how, trouble, ...more });
  const found = (w, more = {}) => ({ found: true, synced: [{ ms: 1000, text: 'Pour it out' }], plain: ['Pour it out'], from: 'lrclib', instrumental: false, why: w, ...more });
  assert.strictEqual(d.dashLyricWhy(null, { ...at, playing: false }), 'Nothing with a title is playing.');
  assert.strictEqual(d.dashLyricWhy(null, { ...at, off: true }), 'Lyrics are switched off for this tile.');
  assert.match(d.dashLyricWhy(found(why('exact', '')), { ...at, low: true }), /^This tile is too low to show a line/);
  assert.strictEqual(d.dashLyricWhy(null, at), 'Not asked yet.');
  assert.strictEqual(d.dashLyricWhy(found(why('exact', '')), at), 'Found on lrclib.net for \u201cTeatime\u201d by \u201cThe Teapots\u201d: timed lines.');
  assert.strictEqual(d.dashLyricWhy(found(why('names', '')), at), 'Found on lrclib.net by its names alone for \u201cTeatime\u201d by \u201cThe Teapots\u201d: timed lines.');
  assert.match(d.dashLyricWhy(found(why('search', ''), { synced: [] }), at), /^Found on lrclib\.net by a search for .*: words without times\.$/);
  assert.match(d.dashLyricWhy(found(why('kept', ''), { from: 'cache', instrumental: true, plain: [] }), at), /^Kept on this PC for .*: it has no words\.$/);
  assert.match(d.dashLyricWhy(found(why('exact', '')), { ...at, timed: false }), /shown without their times because the player does not say how far the song is\.$/);
  assert.match(d.dashLyricWhy(found(why('exact', '', { seconds: null })), at), /timed lines\. The player gives no length\.$/);
  const none = { found: false, synced: [], plain: [], from: 'lrclib', why: why('', '') };
  assert.strictEqual(d.dashLyricWhy(none, at), 'Asked lrclib.net for \u201cTeatime\u201d by \u201cThe Teapots\u201d: nothing found.');
  assert.match(d.dashLyricWhy({ ...none, from: 'cache' }, at), /^Asked lrclib\.net earlier for /);
  assert.strictEqual(d.dashLyricWhy({ ...none, from: '', why: why('', 'unnamed', { artist: '' }) }, at), 'The player gives no artist, so nothing was asked.');
  assert.strictEqual(d.dashLyricWhy({ ...none, from: '', why: why('', 'unnamed', { title: '' }) }, at), 'The player gives no title, so nothing was asked.');
  assert.match(d.dashLyricWhy({ ...none, from: '', why: why('', 'off') }, at), /^Finding lyrics online is off/);
  assert.match(d.dashLyricWhy({ ...none, from: '', why: why('', 'wait') }, at), /asked to be left alone/);
  assert.match(d.dashLyricWhy({ ...none, from: '', why: why('', 'failed') }, at), /could not be reached/);
  // An older answer without the reason still gets a sentence.
  assert.match(d.dashLyricWhy({ found: false, synced: [], plain: [], from: 'lrclib' }, at), /nothing found/);
});

test('the reason is drawn in the tile menu as text and written anew when the answer comes', () => {
  const js = ui('dash.js');
  assert.match(js, /const why = el\('p', \{ class: 'why lyrics-why' \}\);/);
  assert.match(js, /why\.textContent = dashLyricWhy\(/);
  assert.match(js, /fillMedia\(\); lyricsWhy\?\.\(\);/);
});