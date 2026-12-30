// Keys of your own on the dashboard, one to a tile: what the page works out for them, and what
// it may ask the app to do. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ui = (name) => fs.readFileSync(path.join(__dirname, '..', 'ui', name), 'utf8');
const box = {};
vm.createContext(box);
vm.runInContext(ui('dashkinds.js') + ';this.d = { DASH_KINDS, DASH_ADDS, DASH_KEY_ICONS, DASH_KEY_COLOURS, DASH_KEY_DOES, dashRigChoices, dashKeyLit, dashKeyName, dashKeyArgs, dashKeyInk, dashNewTile, DASH_GLASS, DASH_VEIL, dashTileGlass, dashTileThin, DASH_EDGES, dashTileEdge, DASH_FLATS, dashFlatToggle, dashTileBand };', box);
const d = box.d;
const plain = (v) => JSON.parse(JSON.stringify(v));
const quick = { muted: false, power: { mode: 'balanced', mode_off: null, plans: [{ guid: 'a-1', name: 'Balanced', active: true }, { guid: 'b-2', name: 'Ultimate', active: false }] }, modes: { active: 'quiet', modes: [{ id: 'game', name: 'Gaming' }, { id: 'quiet', name: 'Quiet' }] } };
const rig = (what) => ({ id: 'k', name: '', does: 'rig', what });

test('a key is a tile of one cell that can be any size, and is offered with the others', () => {
  assert.deepStrictEqual(plain([d.DASH_KINDS.key.w, d.DASH_KINDS.key.h, d.DASH_KINDS.key.min]), [1, 1, [1, 1]]);
  assert.ok(d.DASH_ADDS.some(([kind, name]) => kind === 'key' && name === 'Key'));
  const page = { columns: 4, rows: 2, tiles: [] };
  const t = d.dashNewTile(page, 'key');
  assert.deepStrictEqual(plain([t.kind, t.w, t.h, t.options]), ['key', 1, 1, {}]);
});

test('a key is lit while what it does is on, and only Ace Rig\u2019s own actions have that', () => {
  assert.strictEqual(d.dashKeyLit(rig('mute'), quick), false);
  assert.strictEqual(d.dashKeyLit(rig('mute'), { ...quick, muted: true }), true);
  assert.strictEqual(d.dashKeyLit(rig('mute'), { ...quick, muted: null }), null, 'nothing here plays sound');
  assert.deepStrictEqual([d.dashKeyLit(rig('mode:quiet'), quick), d.dashKeyLit(rig('mode:game'), quick)], [true, false]);
  assert.deepStrictEqual([d.dashKeyLit(rig('power:balanced'), quick), d.dashKeyLit(rig('power:performance'), quick)], [true, false]);
  assert.strictEqual(d.dashKeyLit(rig('power:balanced'), { ...quick, power: { ...quick.power, mode_off: 'Not with this plan.' } }), false);
  assert.deepStrictEqual([d.dashKeyLit(rig('plan:a-1'), quick), d.dashKeyLit(rig('plan:b-2'), quick)], [true, false]);
  assert.strictEqual(d.dashKeyLit(rig('lock'), quick), null);
  for (const k of [{ does: 'open', what: 'notepad' }, { does: 'link', what: 'https://example.com' }, { does: 'keys', what: 'Win+E' }, undefined]) assert.strictEqual(d.dashKeyLit(k, quick), null);
  assert.strictEqual(d.dashKeyLit(rig('mute'), null), null, 'before Windows has been asked');
});

test('Ace Rig offers what it knows of, and nothing that is hard to undo', () => {
  const all = plain(d.dashRigChoices(quick));
  assert.deepStrictEqual(all.map(([label]) => label), ['Sound and screen', 'Gaming mode', 'Power mode', 'Power plan']);
  assert.deepStrictEqual(all[1][1], [['mode:game', 'Gaming'], ['mode:quiet', 'Quiet']]);
  assert.deepStrictEqual(all[3][1], [['plan:a-1', 'Balanced'], ['plan:b-2', 'Ultimate']]);
  const whats = all.flatMap(([, list]) => list.map(([v]) => v));
  assert.ok(whats.every((v) => /^(mute|lock|mode:.+|power:(efficiency|balanced|performance)|plan:.+)$/.test(v)), whats.join(' '));
  assert.ok(!whats.some((v) => /shut|sign|restart|sleep|hibernate|log ?o/i.test(v)));
  // With nothing known, only what needs nothing known; a power mode Windows will not take is not offered.
  assert.deepStrictEqual(plain(d.dashRigChoices(null)).map(([label]) => label), ['Sound and screen']);
  assert.ok(!plain(d.dashRigChoices({ ...quick, power: { ...quick.power, mode_off: 'No.' } })).some(([label]) => label === 'Power mode'));
});

test('a key with no name says what it does', () => {
  const name = (k) => d.dashKeyName(k, quick);
  assert.strictEqual(name(undefined), 'New key');
  assert.strictEqual(name({ name: 'Mine', does: 'open', what: 'x' }), 'Mine');
  assert.strictEqual(name({ name: '', does: 'open', what: 'C:\\Apps\\Spotify.exe' }), 'Spotify');
  assert.strictEqual(name({ name: '', does: 'open', what: 'D:/Docs/plan.txt' }), 'plan.txt');
  assert.strictEqual(name({ name: '', does: 'open', what: '' }), 'Key');
  assert.strictEqual(name({ name: '', does: 'link', what: 'https://www.example.com/a/b' }), 'example.com');
  assert.strictEqual(name({ name: '', does: 'keys', what: 'Ctrl+Shift+Esc' }), 'Ctrl+Shift+Esc');
  assert.deepStrictEqual([name(rig('mode:quiet')), name(rig('mute')), name(rig('mode:gone'))], ['Quiet', 'Mute', 'Ace Rig']);
});

test('arguments are written one to a line and kept as a list, never as one string', () => {
  assert.deepStrictEqual(plain(d.dashKeyArgs('  --profile work \n\n--open "a b"\n')), ['--profile work', '--open "a b"']);
  assert.deepStrictEqual(plain(d.dashKeyArgs('')), []);
});

test('the words on a key of its own colour can be read, and every sign and colour is a plain one', () => {
  assert.deepStrictEqual([d.dashKeyInk('#000000'), d.dashKeyInk('#ffffff'), d.dashKeyInk('#c9a227'), d.dashKeyInk('#2f6fb5')], ['#ffffff', '#16171a', '#16171a', '#ffffff']);
  assert.ok(d.DASH_KEY_COLOURS.every((c) => /^#[0-9a-f]{6}$/.test(c)));
  assert.ok(Object.entries(d.DASH_KEY_ICONS).every(([n, sign]) => /^[a-z]+$/.test(n) && [...sign].length === 1));
  assert.deepStrictEqual(plain(d.DASH_KEY_DOES.map(([v]) => v)), ['open', 'link', 'keys', 'rig', 'obs']);
});

test('the page only ever says which key was pressed, and only the set-up menu writes one', () => {
  const dash = ui('dash.js');
  // A press names the key and nothing of what it is to do.
  const presses = [...dash.matchAll(/invoke\('deck_press',\s*\{([^}]*)\}/g)].map((m) => m[1].trim());
  assert.ok(presses.length >= 2 && presses.every((a) => a === 'id: k.id'), presses.join(' | '));
  // One place writes a key: the menu the owner opens on the tile, from what is typed and chosen there.
  assert.strictEqual(dash.split("invoke('deck_write'").length - 1, 1);
  const write = dash.slice(dash.indexOf('function keyWrite('), dash.indexOf('function menuBack('));
  assert.ok(write.includes("invoke('deck_write'"));
  // What a chat tile or a terminal says is never the source of a key: their code names no key command.
  const from = dash.indexOf('function chatAge('), to = dash.indexOf('\n// ----------', dash.indexOf('function chatHeard('));
  const chat = dash.slice(from, to);
  assert.ok(from > 0 && to > from && chat.includes('function chatSay(') && chat.includes('function chatDraw('));
  assert.ok(!/deck_|keyWrite|keyPress/.test(chat));
  for (const file of ['chat.js', 'assist.js', 'term.js'].filter((f) => fs.existsSync(path.join(__dirname, '..', 'ui', f)))) assert.ok(!/deck_(write|set|press)/.test(ui(file)), file);
});
test('a tile is as see-through as the look says, unless it has an amount of its own', () => {
  const look = { back: 'clear', glass: 40 };
  assert.strictEqual(d.dashTileGlass({ options: {} }, look), 40);
  assert.strictEqual(d.dashTileGlass({ options: { glass: '' } }, look), 40);
  assert.strictEqual(d.dashTileGlass({ options: { glass: '0' } }, look), 0, 'a solid tile among see-through ones');
  assert.strictEqual(d.dashTileGlass({ options: { glass: '100' } }, look), 100);
  assert.deepStrictEqual([d.dashTileGlass({ options: { glass: '900' } }, look), d.dashTileGlass({ options: { glass: '-4' } }, look), d.dashTileGlass({ options: { glass: 'lots' } }, look)], [100, 0, 40]);
  assert.strictEqual(d.dashTileGlass({}, undefined), 0);
  // Its words get an edge to be read by only where much shows through and there is something to show.
  assert.deepStrictEqual([d.dashTileThin({ options: {} }, { back: 'clear', glass: 75 }), d.dashTileThin({ options: {} }, look), d.dashTileThin({ options: { glass: '100' } }, look), d.dashTileThin({ options: { glass: '100' } }, { back: '', glass: 0 })], [true, false, true, false]);
  assert.deepStrictEqual(plain(d.DASH_GLASS.map(([v]) => v)), [0, 25, 50, 75, 100]);
  assert.ok(d.DASH_VEIL.every(([v]) => v >= 0 && v <= 90));
});

test('a see-through dashboard paints nothing behind its tiles, and the choice is on the dashboard itself', () => {
  const css = ui('dash.css'), dash = ui('dash.js');
  assert.match(css, /html:has\(> body\.dash\[data-back="clear"\]\), body\.dash\[data-back="clear"\] \{ background: transparent !important; \}/);
  assert.ok(dash.includes("['clear', 'See-through']"));
  // The scene is not drawn a second time for it: only "wallpaper" asks for the scene.
  assert.ok(!/look\.back === 'clear'[^\n]*wallpaper_get/.test(dash));
  assert.ok(dash.includes("menuRow('Tiles', DASH_GLASS") && dash.includes("menuRow('Shade', DASH_VEIL") && dash.includes("menuRow('See-through'"));
  // The kinds the app knows of and the page offers are the same.
  const rust = fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'src', 'dash.rs'), 'utf8');
  assert.match(rust, /pub const BACKS: \[&str; 4\] = \["", "picture", "wallpaper", "clear"\];/);
});
test('what is round a tile is the look\u2019s choice, unless the tile has its own', () => {
  const edge = (own, look) => d.dashTileEdge({ options: own === undefined ? {} : { edge: own } }, { edge: look });
  assert.deepStrictEqual([edge(undefined, ''), edge(undefined, 'none'), edge('', 'none')], ['', 'none', 'none']);
  // A tile that keeps its line among tiles that have none, and the other way round.
  assert.deepStrictEqual([edge('line', 'none'), edge('none', '')], ['', 'none']);
  // Anything else is the look's, and a look that says something else is the line.
  assert.deepStrictEqual([edge('dotted', 'none'), edge(undefined, 'dotted'), d.dashTileEdge(undefined, undefined)], ['none', '', '']);
  assert.deepStrictEqual(plain(d.DASH_EDGES.map(([v]) => v)), ['', 'none']);
  const rust = fs.readFileSync(path.join(__dirname, '..', 'src-tauri', 'src', 'dash.rs'), 'utf8');
  assert.match(rust, /pub const EDGES: \[&str; 2\] = \["", "none"\];/);
  assert.match(rust, /pub const FLATS: \[&str; 3\] = \["band", "charts", "bars"\];/);
});

test('each thing the dithered look dithers can be flat by itself, and a tile can choose its band', () => {
  assert.deepStrictEqual(plain(d.DASH_FLATS.map(([v]) => v)), ['band', 'charts', 'bars']);
  // Pressing one changes that one alone, and the list keeps one order.
  assert.deepStrictEqual(plain(d.dashFlatToggle({ flat: [] }, 'charts')), ['charts']);
  assert.deepStrictEqual(plain(d.dashFlatToggle({ flat: ['charts'] }, 'band')), ['band', 'charts']);
  assert.deepStrictEqual(plain(d.dashFlatToggle({ flat: ['band', 'charts', 'bars'] }, 'charts')), ['band', 'bars']);
  assert.deepStrictEqual(plain(d.dashFlatToggle(undefined, 'bars')), ['bars']);
  const band = (own, flat) => d.dashTileBand({ options: own === undefined ? {} : { band: own } }, { flat });
  assert.deepStrictEqual([band(undefined, []), band(undefined, ['band']), band('on', ['band']), band('off', []), band('', ['charts'])], [true, false, true, false, true]);
  // The charts read the same list as they draw, and the bars and bands are the stylesheet's.
  assert.ok(ui('shared.js').includes("!(document.body.dataset.flat || '').split(' ').includes('charts')"));
  const css = ui('dash.css');
  assert.ok(css.includes('body.dash[data-look="dither"][data-flat~="bars"] .dash-tile .bar') && css.includes('.dash-tile.card[data-noband]::after'));
});

test('no list in a tile shows a scroll bar, and what plays fits the room it has', () => {
  const css = ui('dash.css');
  // Every list of a tile that can be longer than its room is named in the rule that hides the bar.
  const hidden = css.match(/\.dash-tile :is\(([^)]*)\) \{ overscroll-behavior: contain; scrollbar-width: none; \}/);
  assert.ok(hidden, 'the rule that hides scroll bars in tiles');
  const named = hidden[1].split(',').map((s) => s.trim());
  const lists = [...css.matchAll(/(?:^|\n)([^\n{}]*)\{[^}]*overflow-y: auto[^}]*\}/g)].map((m) => m[1].trim()).filter((sel) => !/dash-menu|dash-game-settings|town-found|term-lines/.test(sel));
  assert.ok(lists.length >= 5, lists.join(' ; '));
  for (const sel of lists) assert.ok(named.some((n) => sel.endsWith(n)), `${sel} would show a scroll bar`);
  // The time under the bar has room inside its card, and one card never scrolls.
  assert.match(css, /\.media-bar \{[^}]*margin-bottom: 22px; \}/);
  assert.match(css, /\.kind-media \.media-list:has\(> \.media-card:only-child\) \{[^}]*overflow: hidden; \}/);
});

test('a low slider tile carries its name in its track, and low keys fill their tile', () => {
  const css = ui('dash.css'), dash = ui('dash.js');
  // The name is there to show: a slider's line begins with it, and the knob says which side is free,
  // also while the knob slides by itself after a mute.
  assert.ok(dash.includes("line.classList.toggle('knob-right', Number(input.value) > 50)"));
  assert.ok(dash.includes("line.classList.toggle('knob-right', from + (rest - from) * eased > 50)"));
  assert.match(css, /@container \(max-height: 96px\) \{ \.dash-tile:is\(\.kind-brightness, \.kind-volume\) \.screen-line > span:first-child \{ display: block; \} \}/);
  // The heading goes at the same height the name comes in at.
  assert.match(css, /@container \(max-height: 96px\) \{ \.dash-tile\.kind-brightness > \.label \{ display: none; \} \}/);
  assert.match(css, /@container \(max-height: 96px\) \{ \.dash-tile\.kind-volume > \.label \{ display: none; \} \}/);
  // It never takes a touch from the slider under it, and it keeps to the side the knob leaves.
  assert.match(css, /\.dash-tile \.screen-line > span:first-child \{[^}]*pointer-events: none;/);
  assert.match(css, /max-width: calc\(\(100% - 81px\) \* \(1 - var\(--v, 0\)\) - 16px\)/);
  // Keys are never lower than a finger needs.
  assert.match(css, /--key: max\(52px, calc\(100cqh - 14px\)\); \}/);
});