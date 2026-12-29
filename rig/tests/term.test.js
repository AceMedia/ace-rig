// The Terminal tile's own terminal: what a shell writes, and what a key is. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const box = {};
vm.createContext(box);
vm.runInContext(fs.readFileSync(path.join(__dirname, '..', 'ui', 'term.js'), 'utf8') + ';this.t = { termScreen, termKey, termColour, TERM_KEPT };', box);
const { termScreen, termKey, termColour, TERM_KEPT } = box.t;
const lines = (s) => Array.from({ length: s.rows }, (_, y) => s.text(y));

test('words go along the line, wrap at its end and scroll at the bottom', () => {
  const s = termScreen(10, 3);
  s.write('hello\r\nworld');
  assert.deepStrictEqual([lines(s), s.x, s.y], [['hello', 'world', ''], 5, 1]);
  s.write('\r\n0123456789');
  // The line is full and the cursor waits: the next letter wraps, and the top line leaves.
  assert.deepStrictEqual([s.x, s.y, s.back.length], [9, 2, 0]);
  s.write('ab');
  assert.deepStrictEqual([lines(s), s.x, s.y, s.back.length], [['world', '0123456789', 'ab'], 2, 2, 1]);
  assert.strictEqual(s.back[0].map((c) => c.ch).join('').trim(), 'hello');
});

test('the cursor goes where it is sent and lines are wiped as asked', () => {
  const s = termScreen(12, 4);
  s.write('aaaa\r\nbbbb\r\ncccc\r\ndddd');
  s.write('\x1b[2;3H\x1b[K');
  assert.deepStrictEqual([lines(s)[1], s.x, s.y], ['bb', 2, 1]);
  s.write('\x1b[A\x1b[2C!\x1b[3;1H\x1b[1K\x1b[4;2H\x1b[J');
  assert.deepStrictEqual(lines(s), ['aaaa!', 'bb', ' ccc', 'd']);
  s.write('\x1b[2J\x1b[H');
  assert.deepStrictEqual([lines(s), s.x, s.y], [['', '', '', ''], 0, 0]);
  s.write('abcdef\x1b[1;3H\x1b[2P\x1b[1@_\b\b\x1b[X');
  assert.strictEqual(lines(s)[0], 'a _ef');
});

test('colours and the like stay with the letters written in them', () => {
  const s = termScreen(20, 2);
  s.write('\x1b[1;31mred\x1b[0m \x1b[38;5;208;48;2;1;2;3mx\x1b[39;49;7my\x1b[m.');
  const c = s.lines[0];
  assert.deepStrictEqual([c[0].fg, c[0].bold, c[3].fg, c[3].bold], [1, true, null, false]);
  assert.deepStrictEqual([c[4].fg, c[4].bg, c[5].fg, c[5].inv, c[6].inv], [208, 'rgb(1,2,3)', null, true, false]);
  assert.deepStrictEqual([termColour(1), termColour(null), termColour('rgb(1,2,3)'), termColour(16), termColour(231), termColour(232)], ['#e5534b', null, 'rgb(1,2,3)', 'rgb(0,0,0)', 'rgb(255,255,255)', 'rgb(8,8,8)']);
});

test('a full-screen program gets a screen of its own and gives the old one back', () => {
  const s = termScreen(10, 4);
  s.write('shell$ ');
  s.write('\x1b[?1049h\x1b[?25l\x1b[?1h\x1b[2;3r\x1b[HTOP\x1b[4;1HBOT\x1b[2;1Hone\r\ntwo\r\nthree');
  // Only the two lines between scrolled.
  assert.deepStrictEqual([lines(s), s.hidden, s.keys, s.back.length], [['TOP', 'two', 'three', 'BOT'], true, true, 0]);
  s.write('\x1b[2;1H\x1bM');
  assert.deepStrictEqual(lines(s), ['TOP', '', 'two', 'BOT']);
  s.write('\x1b[?1049l\x1b[?25h\x1b[?1l');
  assert.deepStrictEqual([lines(s)[0], s.x, s.y, s.hidden, s.keys], ['shell$', 7, 0, false, false]);
});

test('a piece may end anywhere and a title is no text', () => {
  const s = termScreen(20, 2), said = [];
  const t = termScreen(20, 2, (r) => said.push(r));
  for (const piece of ['a\x1b', '[3', '1mb\x1b]0;My ti', 'tle\x07c\ud83d', '\ude00\x1b]2;x\x1b\\d']) s.write(piece);
  assert.deepStrictEqual([s.text(0), s.title, s.lines[0][1].fg], ['abc\u{1f600}d', 'x', 1]);
  t.write('\x1b[3;5H\x1b[6n\x1b[c\x1b[5n');
  assert.deepStrictEqual(said, ['\x1b[2;5R', '\x1b[?1;2c', '\x1b[0n']);
  // A mark that joins the letter before it takes no cell.
  const u = termScreen(5, 1);
  u.write('e\u0301x');
  assert.deepStrictEqual([u.lines[0][0].ch, u.lines[0][1].ch, u.x], ['e\u0301', 'x', 2]);
});

test('a new size keeps what is there, and old lines are kept only so far', () => {
  const s = termScreen(10, 4);
  s.write('one\r\ntwo\r\nthree\r\nfour');
  s.resize(6, 2);
  assert.deepStrictEqual([lines(s), s.y, s.back.length, s.cols, s.rows], [['three', 'four'], 1, 2, 6, 2]);
  s.resize(8, 3);
  assert.deepStrictEqual([lines(s), s.lines.every((l) => l.length === 8)], [['three', 'four', ''], true]);
  const many = termScreen(4, 2);
  for (let i = 0; i < TERM_KEPT + 50; i++) many.write(`${i}\r\n`);
  assert.deepStrictEqual([many.back.length, many.gone > 0], [TERM_KEPT, true]);
});

test('a key is what a shell expects of it', () => {
  const k = (key, mods = {}) => termKey({ key, shiftKey: false, altKey: false, ctrlKey: false, ...mods }, false);
  assert.deepStrictEqual([k('a'), k('A', { shiftKey: true }), k('Enter'), k('Backspace'), k('Tab'), k('Tab', { shiftKey: true }), k('Escape')], ['a', 'A', '\r', '\x7f', '\t', '\x1b[Z', '\x1b']);
  assert.deepStrictEqual([k('c', { ctrlKey: true }), k('d', { ctrlKey: true }), k('[', { ctrlKey: true }), k(' ', { ctrlKey: true }), k('1', { ctrlKey: true })], ['\x03', '\x04', '\x1b', '\0', null]);
  assert.deepStrictEqual([k('ArrowUp'), k('ArrowLeft', { ctrlKey: true }), k('Home'), k('Delete'), k('PageDown'), k('F1'), k('F5'), k('F12', { shiftKey: true })], ['\x1b[A', '\x1b[1;5D', '\x1b[H', '\x1b[3~', '\x1b[6~', '\x1bOP', '\x1b[15~', '\x1b[24;2~']);
  assert.strictEqual(termKey({ key: 'ArrowUp', shiftKey: false, altKey: false, ctrlKey: false }, true), '\x1bOA');
  assert.deepStrictEqual([k('x', { altKey: true }), k('@', { altKey: true, ctrlKey: true }), k('Shift'), k('Control'), k('CapsLock')], ['\x1bx', '@', null, null, null]);
});
