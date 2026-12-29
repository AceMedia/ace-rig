// A small terminal for the dashboard's Terminal tile: what a shell writes becomes a grid of
// letters with colours, and a pressed key becomes what a shell expects of it. It reads the
// plain stream that Windows' pseudo-console gives (src-tauri/src/term.rs), which is enough for
// a shell, its colours and a full-screen program. A letter that is two cells wide is drawn in
// one, so columns after it can be off by one.
//
// `termScreen` is the grid by itself, with nothing of the page in it, so it is tested by
// itself (tests/term.test.js). `termDraw` puts it on the page.
const TERM_KEPT = 600; // lines that have scrolled off the top and can still be scrolled back to

function termScreen(cols, rows, reply = () => {}) {
  const plain = () => ({ fg: null, bg: null, bold: false, dim: false, italic: false, under: false, inv: false });
  let pen = plain();
  const cell = (ch = ' ') => ({ ch, ...pen });
  const empty = () => ({ ch: ' ', ...plain(), bg: pen.bg });
  const line = (n = cols) => Array.from({ length: n }, empty);
  const s = {
    cols, rows, x: 0, y: 0, lines: Array.from({ length: rows }, () => line()), back: [], gone: 0,
    title: '', hidden: false, keys: false, pasting: false, alt: null, changed: 0,
  };
  let top = 0, bot = rows - 1, wrap = false, saved = null, state = 0, args = '', osc = '', held = '';
  const clampX = () => { s.x = Math.max(0, Math.min(s.cols - 1, s.x)); };
  const clampY = () => { s.y = Math.max(0, Math.min(s.rows - 1, s.y)); };
  // The lines from `from` to the bottom of the scrolling part move up by `n`. From the very top
  // of the main screen, what leaves is kept to scroll back to.
  function up(n, from = top) {
    for (let i = 0; i < n; i++) {
      const out = s.lines.splice(from, 1)[0];
      if (from === 0 && !s.alt) { s.back.push(out); if (s.back.length > TERM_KEPT) { s.back.shift(); s.gone++; } }
      s.lines.splice(bot, 0, line());
    }
  }
  function down(n, from = top) { for (let i = 0; i < n; i++) { s.lines.splice(bot, 1); s.lines.splice(from, 0, line()); } }
  function feed() { if (s.y === bot) up(1); else if (s.y < s.rows - 1) s.y++; }
  function put(ch) {
    if (wrap) { wrap = false; s.x = 0; feed(); }
    s.lines[s.y][s.x] = cell(ch);
    if (s.x === s.cols - 1) wrap = true; else s.x++;
  }
  const colour = (list, i) => {
    if (list[i + 1] === 5) return [list[i + 2] ?? 0, 2];
    if (list[i + 1] === 2) return [`rgb(${list[i + 2] || 0},${list[i + 3] || 0},${list[i + 4] || 0})`, 4];
    return [null, 0];
  };
  function sgr(list) {
    if (!list.length) list = [0];
    for (let i = 0; i < list.length; i++) {
      const n = list[i];
      if (n === 0) pen = plain();
      else if (n === 1) pen.bold = true; else if (n === 2) pen.dim = true; else if (n === 3) pen.italic = true; else if (n === 4) pen.under = true; else if (n === 7) pen.inv = true;
      else if (n === 22) { pen.bold = false; pen.dim = false; } else if (n === 23) pen.italic = false; else if (n === 24) pen.under = false; else if (n === 27) pen.inv = false;
      else if (n >= 30 && n <= 37) pen.fg = n - 30; else if (n >= 90 && n <= 97) pen.fg = n - 82; else if (n === 39) pen.fg = null;
      else if (n >= 40 && n <= 47) pen.bg = n - 40; else if (n >= 100 && n <= 107) pen.bg = n - 92; else if (n === 49) pen.bg = null;
      else if (n === 38 || n === 48) { const [c, skip] = colour(list, i); if (n === 38) pen.fg = c; else pen.bg = c; i += skip; }
    }
  }
  function mode(n, on) {
    if (n === 1) s.keys = on;
    else if (n === 25) s.hidden = !on;
    else if (n === 2004) s.pasting = on;
    else if (n === 1049 || n === 47 || n === 1047) {
      if (on && !s.alt) { s.alt = { lines: s.lines, x: s.x, y: s.y }; s.lines = Array.from({ length: s.rows }, () => line()); s.x = 0; s.y = 0; }
      else if (!on && s.alt) { s.lines = s.alt.lines; s.x = s.alt.x; s.y = s.alt.y; s.alt = null; clampX(); clampY(); }
      top = 0; bot = s.rows - 1;
    }
  }
  function csi(final) {
    const priv = args.startsWith('?'), list = args.replace(/^[?>=!]/, '').split(/[;:]/).map((v) => (v === '' ? null : Number(v)));
    const n = (i, or = 1) => (list[i] == null || Number.isNaN(list[i]) ? or : list[i]), row = s.lines[s.y];
    wrap = false;
    switch (final) {
      case 'A': s.y = Math.max(s.y < top ? 0 : top, s.y - Math.max(1, n(0))); break;
      case 'B': case 'e': s.y = Math.min(s.y > bot ? s.rows - 1 : bot, s.y + Math.max(1, n(0))); break;
      case 'C': case 'a': s.x += Math.max(1, n(0)); clampX(); break;
      case 'D': s.x -= Math.max(1, n(0)); clampX(); break;
      case 'E': s.y += Math.max(1, n(0)); s.x = 0; clampY(); break;
      case 'F': s.y -= Math.max(1, n(0)); s.x = 0; clampY(); break;
      case 'G': case '`': s.x = n(0) - 1; clampX(); break;
      case 'd': s.y = n(0) - 1; clampY(); break;
      case 'H': case 'f': s.y = n(0) - 1; s.x = n(1) - 1; clampX(); clampY(); break;
      case 'J': {
        const how = n(0, 0);
        if (how === 0) { for (let x = s.x; x < s.cols; x++) row[x] = empty(); for (let y = s.y + 1; y < s.rows; y++) s.lines[y] = line(); }
        else if (how === 1) { for (let x = 0; x <= s.x; x++) row[x] = empty(); for (let y = 0; y < s.y; y++) s.lines[y] = line(); }
        else { for (let y = 0; y < s.rows; y++) s.lines[y] = line(); if (how === 3) { s.gone += s.back.length; s.back = []; } }
        break;
      }
      case 'K': { const how = n(0, 0), from = how === 0 ? s.x : 0, to = how === 1 ? s.x : s.cols - 1; for (let x = from; x <= to; x++) row[x] = empty(); break; }
      case 'L': if (s.y >= top && s.y <= bot) down(Math.min(n(0), bot - s.y + 1), s.y); break;
      case 'M': if (s.y >= top && s.y <= bot) up(Math.min(n(0), bot - s.y + 1), s.y); break;
      case 'P': row.splice(s.x, Math.min(n(0), s.cols - s.x)); while (row.length < s.cols) row.push(empty()); break;
      case '@': for (let i = Math.min(n(0), s.cols - s.x); i > 0; i--) row.splice(s.x, 0, empty()); row.length = s.cols; break;
      case 'X': for (let x = s.x; x < Math.min(s.cols, s.x + n(0)); x++) row[x] = empty(); break;
      case 'S': up(Math.min(n(0), s.rows)); break;
      case 'T': down(Math.min(n(0), s.rows)); break;
      case 'm': if (!priv && !/^[>=]/.test(args)) sgr(list.map((v) => v ?? 0)); break;
      case 'r': top = Math.max(0, n(0) - 1); bot = Math.min(s.rows - 1, n(1, s.rows) - 1); if (top >= bot) { top = 0; bot = s.rows - 1; } s.x = 0; s.y = 0; break;
      case 's': saved = { x: s.x, y: s.y, pen: { ...pen } }; break;
      case 'u': if (saved) { s.x = saved.x; s.y = saved.y; pen = { ...saved.pen }; clampX(); clampY(); } break;
      case 'h': case 'l': if (priv) for (const v of list) mode(v, final === 'h'); break;
      case 'n': if (n(0, 0) === 6) reply(`\x1b[${s.y + 1};${s.x + 1}R`); else if (n(0, 0) === 5) reply('\x1b[0n'); break;
      case 'c': if (!/^[>=]/.test(args)) reply('\x1b[?1;2c'); break;
      default: break;
    }
  }
  function escape(ch) {
    switch (ch) {
      case '[': state = 2; args = ''; return;
      case ']': state = 3; osc = ''; return;
      case '(': case ')': case '*': case '+': case '#': case '%': case ' ': state = 4; return;
      case 'P': case '^': case '_': case 'X': state = 3; osc = '\0'; return;
      case '7': saved = { x: s.x, y: s.y, pen: { ...pen } }; break;
      case '8': if (saved) { s.x = saved.x; s.y = saved.y; pen = { ...saved.pen }; clampX(); clampY(); } break;
      case 'D': feed(); break;
      case 'E': s.x = 0; feed(); break;
      case 'M': if (s.y === top) down(1); else if (s.y > 0) s.y--; break;
      case 'c': pen = plain(); s.lines = Array.from({ length: s.rows }, () => line()); s.x = 0; s.y = 0; top = 0; bot = s.rows - 1; s.hidden = false; s.keys = false; s.pasting = false; s.alt = null; break;
      default: break;
    }
    state = 0;
  }
  // What the shell wrote. A piece may end in the middle of anything; the rest comes with the next.
  s.write = (text) => {
    text = held + text; held = '';
    // Half of a pair of code units waits for its other half.
    const lastCode = text.charCodeAt(text.length - 1);
    if (lastCode >= 0xd800 && lastCode <= 0xdbff) { held = text.slice(-1); text = text.slice(0, -1); }
    for (const ch of text) {
      const c = ch.codePointAt(0);
      if (state === 3) {
        // A title or the like, to its end: a bell, or an escape and a backslash.
        if (c === 7 || (c === 0x5c && osc.endsWith('\x1b'))) { const m = /^[02];(.*?)\x1b?$/s.exec(osc); if (m) s.title = m[1]; state = 0; } else if (osc.length < 2048) osc += ch;
        continue;
      }
      if (c === 0x1b) { state = 1; continue; }
      if (c < 0x20 || c === 0x7f) {
        if (c === 0x0d) { s.x = 0; wrap = false; }
        else if (c === 0x0a || c === 0x0b || c === 0x0c) { wrap = false; feed(); }
        else if (c === 0x08) { wrap = false; if (s.x > 0) s.x--; }
        else if (c === 0x09) { wrap = false; s.x = Math.min(s.cols - 1, (Math.floor(s.x / 8) + 1) * 8); }
        continue;
      }
      if (state === 1) { escape(ch); continue; }
      if (state === 2) { if (c >= 0x40 && c <= 0x7e) { state = 0; csi(ch); } else if (args.length < 64) args += ch; continue; }
      if (state === 4) { state = 0; continue; }
      // Marks that join the letter before them take no cell of their own.
      if ((c >= 0x300 && c <= 0x36f) || c === 0x200d || (c >= 0xfe00 && c <= 0xfe0f)) { const at = wrap ? s.cols - 1 : s.x - 1; if (at >= 0) s.lines[s.y][at].ch += ch; continue; }
      put(ch);
    }
    s.changed++;
  };
  s.resize = (c, r) => {
    c = Math.max(2, c); r = Math.max(1, r);
    if (c === s.cols && r === s.rows) return;
    const fit = (lines) => { for (const l of lines) { l.length = Math.min(l.length, c); while (l.length < c) l.push({ ch: ' ', ...plain() }); } };
    // Fewer rows: the top goes to what can be scrolled back to, as far as the cursor allows.
    while (s.lines.length > r) { if (s.y > 0 || s.lines.length - 1 > s.y) { if (s.y > 0) { const out = s.lines.shift(); if (!s.alt) { s.back.push(out); if (s.back.length > TERM_KEPT) { s.back.shift(); s.gone++; } } s.y--; } else s.lines.pop(); } else break; }
    s.cols = c; s.rows = r;
    while (s.lines.length < r) s.lines.push(Array.from({ length: c }, () => ({ ch: ' ', ...plain() })));
    fit(s.lines);
    if (s.alt) { s.alt.lines.length = Math.min(s.alt.lines.length, r); while (s.alt.lines.length < r) s.alt.lines.push(Array.from({ length: c }, () => ({ ch: ' ', ...plain() }))); fit(s.alt.lines); }
    top = 0; bot = r - 1; wrap = false; clampX(); clampY();
    s.changed++;
  };
  // A line as its words, without the spaces after them.
  s.text = (y) => s.lines[y].map((c) => c.ch).join('').replace(/\s+$/, '');
  return s;
}

// What a pressed key is to a shell, or null for a key that is nothing to it. `keys` is the
// screen's own say on the arrow keys, which a full-screen program asks to have differently.
function termKey(e, keys) {
  const k = e.key, mod = (e.shiftKey ? 1 : 0) + (e.altKey ? 2 : 0) + (e.ctrlKey ? 4 : 0);
  const arrows = { ArrowUp: 'A', ArrowDown: 'B', ArrowRight: 'C', ArrowLeft: 'D', Home: 'H', End: 'F' };
  if (arrows[k]) return mod ? `\x1b[1;${mod + 1}${arrows[k]}` : `\x1b${keys ? 'O' : '['}${arrows[k]}`;
  const tilde = { Insert: 2, Delete: 3, PageUp: 5, PageDown: 6, F5: 15, F6: 17, F7: 18, F8: 19, F9: 20, F10: 21, F11: 23, F12: 24 };
  if (tilde[k]) return mod ? `\x1b[${tilde[k]};${mod + 1}~` : `\x1b[${tilde[k]}~`;
  const early = { F1: 'P', F2: 'Q', F3: 'R', F4: 'S' };
  if (early[k]) return mod ? `\x1b[1;${mod + 1}${early[k]}` : `\x1bO${early[k]}`;
  const alt = e.altKey && !e.ctrlKey ? '\x1b' : '';
  if (k === 'Enter') return alt + '\r';
  if (k === 'Backspace') return alt + (e.ctrlKey ? '\x08' : '\x7f');
  if (k === 'Tab') return e.shiftKey ? '\x1b[Z' : '\t';
  if (k === 'Escape') return '\x1b';
  if (k.length !== 1) return null;
  if (e.ctrlKey && !e.altKey) {
    const c = k.toUpperCase().charCodeAt(0);
    if (c >= 0x40 && c <= 0x5f) return String.fromCharCode(c - 0x40);
    if (k === ' ') return '\0';
    if (k === '?') return '\x7f';
    return null;
  }
  // Ctrl and Alt together is how some keyboards type a letter (AltGr), so it is the letter.
  return (e.ctrlKey ? '' : alt) + k;
}

// The sixteen named colours, for a dark ground whatever the app's own theme.
const TERM_COLOURS = ['#1c1d21', '#e5534b', '#57ab5a', '#c69026', '#539bf5', '#b083f0', '#39c5cf', '#c5cdd6', '#636e7b', '#ff938a', '#8ddb8c', '#daaa3f', '#6cb6ff', '#dcbdfb', '#56d4dd', '#f0f3f6'];
function termColour(c) {
  if (c == null) return null;
  if (typeof c === 'string') return c;
  if (c < 16) return TERM_COLOURS[c];
  if (c < 232) { const n = c - 16, v = (i) => (i ? 55 + i * 40 : 0); return `rgb(${v(Math.floor(n / 36))},${v(Math.floor(n / 6) % 6)},${v(n % 6)})`; }
  const g = 8 + (c - 232) * 10;
  return `rgb(${g},${g},${g})`;
}
// One line as spans, a span for each run of letters that look alike. `at` is where the cursor
// is on it, or -1.
function termLine(cells, at) {
  const out = document.createElement('div');
  let run = null, like = '';
  const last = Math.max(at, cells.reduce((n, c, i) => (c.ch !== ' ' || c.bg != null || c.inv ? i : n), -1));
  for (let i = 0; i <= last; i++) {
    const c = cells[i], cur = i === at;
    let fg = termColour(c.fg), bg = termColour(c.bg);
    if (c.inv) [fg, bg] = [bg || '#0b0c0e', fg || '#d9dde3'];
    const look = `${cur ? 'c' : ''}|${fg}|${bg}|${c.bold ? 'b' : ''}${c.dim ? 'd' : ''}${c.italic ? 'i' : ''}${c.under ? 'u' : ''}`;
    if (look !== like || !run) {
      run = document.createElement('span'); like = look;
      if (cur) run.className = 'cur';
      if (fg) run.style.color = fg;
      if (bg) run.style.background = bg;
      if (c.bold) run.style.fontWeight = '700';
      if (c.dim) run.style.opacity = '.6';
      if (c.italic) run.style.fontStyle = 'italic';
      if (c.under) run.style.textDecoration = 'underline';
      out.append(run);
    }
    run.textContent += c.ch;
  }
  if (!out.firstChild) out.textContent = '\u200b';
  return out;
}
// Puts a screen into `box`: what can be scrolled back to, then the screen itself. Only lines
// that changed are built anew. It stays at the bottom unless it was scrolled up.
function termDraw(s, box, typing) {
  const drawn = box.termDrawn || (box.termDrawn = { gone: 0, back: 0, rows: [] });
  const low = box.scrollHeight - box.scrollTop - box.clientHeight < 8;
  // Lines that left the store of old ones, and new ones that came to it.
  for (let n = Math.min(s.gone - drawn.gone, drawn.back); n > 0; n--) { box.firstChild?.remove(); drawn.back--; }
  drawn.gone = s.gone;
  if (drawn.back > s.back.length) { while (drawn.back > s.back.length) { box.firstChild?.remove(); drawn.back--; } }
  const first = box.children[drawn.back] || null;
  for (let i = drawn.back; i < s.back.length; i++) box.insertBefore(termLine(s.back[i], -1), first);
  drawn.back = s.back.length;
  const show = typing && !s.hidden;
  for (let y = 0; y < s.rows; y++) {
    const at = show && y === s.y ? s.x : -1, was = drawn.rows[y], line = s.lines[y];
    const sig = at + '|' + line.map((c) => `${c.ch}${c.fg ?? ''},${c.bg ?? ''}${c.bold ? 'b' : ''}${c.dim ? 'd' : ''}${c.italic ? 'i' : ''}${c.under ? 'u' : ''}${c.inv ? 'v' : ''}`).join('\x01');
    const node = box.children[drawn.back + y];
    if (was === sig && node) continue;
    drawn.rows[y] = sig;
    const made = termLine(line, at);
    if (node) node.replaceWith(made); else box.append(made);
  }
  while (box.children.length > drawn.back + s.rows) { box.lastChild.remove(); }
  drawn.rows.length = s.rows;
  if (low) box.scrollTop = box.scrollHeight;
}
