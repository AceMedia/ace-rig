// The dashboard's menus on the 1920 by 720 touchscreen: nothing runs off the side, a set-up
// stays where it was scrolled to, and a field asks for the keyboard at every press.
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const ui = (f) => fs.readFileSync(path.join(__dirname, '..', 'ui', f), 'utf8');
const box = {};
vm.createContext(box);
vm.runInContext(ui('dashkinds.js') + ';this.d = { DASH_ADDS, dashRows };', box);
const d = box.d;
const plain = (v) => JSON.parse(JSON.stringify(v));

test('a list goes into rows of at most so many, in order and with none lost', () => {
  assert.deepStrictEqual(plain(d.dashRows([1, 2, 3, 4, 5, 6, 7], 3)), [[1, 2, 3], [4, 5, 6], [7]]);
  assert.deepStrictEqual(plain(d.dashRows([], 5)), []);
  const adds = d.DASH_ADDS.filter(([k]) => k !== 'chart');
  const rows = d.dashRows(adds, 5);
  assert.ok(rows.every((r) => r.length <= 5));
  assert.deepStrictEqual(plain(rows.flat()), plain(adds));
});

test('the tiles to add are drawn in rows of five', () => {
  assert.match(ui('dash.js'), /dashRows\(DASH_ADDS\.filter\(\(\[k\]\) => k !== 'chart'\), 5\)/);
});

test('a field in a menu asks for the keyboard at every press', () => {
  const js = ui('dash.js');
  assert.ok(!/pointerdown', \(\) => \{ if \(!document\.hasFocus\(\)\) take\(/.test(js));
  assert.strictEqual((js.match(/addEventListener\('pointerdown', \(\) => take\(/g) || []).length, 3);
});

test('a key set-up drawn anew stays where it was scrolled to', () => {
  const js = ui('dash.js');
  const f = js.slice(js.indexOf('function keyWrite('), js.indexOf('function menuBack('));
  assert.match(f, /const was = first \? 0 : menu\?\.scrollTop \|\| 0;/);
  assert.ok(f.indexOf('mine.scrollTop = was;') > f.indexOf('openMenu('));
});
