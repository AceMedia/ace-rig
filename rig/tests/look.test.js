// Every colour the tray panel can take is readable. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const C = require('../ui/look.js');
const rgb = (s) => (s[0] === '#' ? C.rgb(s) : s.match(/\d+/g).slice(0, 3).map(Number));
const at = (colour, solid, extra) => C.panel({ matched: true, colour, accent: true, solid, blur: true, radius: 8, outline: 14, ...extra });
const hex = (...c) => '#' + c.map((v) => v.toString(16).padStart(2, '0')).join('');

function readable(p, what) {
  const base = rgb(p.vars['--bg']);
  for (const behind of [[0, 0, 0], [255, 255, 255]]) {
    const back = C.over(base, behind, p.solid);
    for (const ink of ['--ink', '--muted', '--accent-text']) assert.ok(C.contrast(rgb(p.vars[ink]), back) >= 4.45, `${what} ${ink} over ${behind}: ${C.contrast(rgb(p.vars[ink]), back).toFixed(2)}`);
  }
  // Raised parts of the panel are solid.
  for (const part of ['--bg-2', '--bg-3']) for (const ink of ['--ink', '--muted', '--accent-text']) assert.ok(C.contrast(rgb(p.vars[ink]), rgb(p.vars[part])) >= 4.45, `${what} ${ink} on ${part}`);
}

test('text can be read on any accent colour, however see-through', () => {
  let n = 0;
  for (let r = 0; r <= 255; r += 17) for (let g = 0; g <= 255; g += 17) for (let b = 0; b <= 255; b += 17) {
    for (const solid of [0, 55, 78, 100]) { const c = hex(r, g, b), p = at(c, solid); assert.ok(p.theme, c); readable(p, `${c} ${solid}%`); n++; }
  }
  assert.equal(n, 16 ** 3 * 4);
});

test('the plain dark and light taskbars', () => {
  for (const [colour, theme] of [['#1c1c1c', 'dark'], ['#f3f3f3', 'light']]) for (const solid of [40, 78, 100]) {
    const p = at(colour, solid, { accent: false });
    assert.equal(p.theme, theme); readable(p, colour);
  }
});

test('see-through as asked where it can be read, more solid without the blur', () => {
  assert.equal(at('#1c1c1c', 78, { accent: false }).solid, 0.78);
  assert.equal(at('#1c1c1c', 78, { accent: false, blur: false }).solid, 0.9);
  assert.equal(at('#1c1c1c', 100).solid, 1);
  assert.ok(at('#0067c0', 40).solid > 0.4);
});

test('corners and outline come from the look, and the app theme stays when it is not matched', () => {
  const p = at('#1c1c1c', 90, { radius: 18, outline: 22 });
  assert.equal(p.vars['--panel-radius'], '18px'); assert.match(p.vars['--panel-outline'], /22%/);
  for (const look of [null, { matched: false, radius: 8 }, { matched: true, colour: 'red;}' }]) assert.deepEqual([C.panel(look).theme, Object.keys(C.panel(look).vars)], [null, ['--panel-radius']]);
});
