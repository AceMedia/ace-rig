// Makes the app's icons from the mark in src-tauri/icons/glyph.png, which make-logo.ps1 drew: 48 by
// 48 cells of 2 points each. The mark itself is not changed. It stands alone, without a tile behind
// it, and has a thin dark line around it: its light parts would be gone on a light taskbar without
// one, and on a dark one the line is not seen.
//
//   node rig/docs/make-icons.mjs [folder for a sheet to look at]
import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';
import { fileURLToPath } from 'node:url';

const icons = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src-tauri', 'icons');
const CELLS = 48, LINE = [0x1a, 0x1b, 0x1e], LINE_ALPHA = 0.9;

// ---------- PNG ----------
const table = Array.from({ length: 256 }, (_, n) => { for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1; return n >>> 0; });
const crc = (b) => { let c = 0xffffffff; for (const v of b) c = table[(c ^ v) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
function chunk(name, data) {
  const out = Buffer.alloc(data.length + 12);
  out.writeUInt32BE(data.length, 0);
  out.write(name, 4, 'latin1');
  data.copy(out, 8);
  out.writeUInt32BE(crc(out.subarray(4, data.length + 8)), data.length + 8);
  return out;
}
function png(width, height, rgba) {
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head[8] = 8; head[9] = 6;
  const lines = Buffer.alloc((width * 4 + 1) * height);
  for (let y = 0; y < height; y++) Buffer.from(rgba.buffer, rgba.byteOffset + y * width * 4, width * 4).copy(lines, y * (width * 4 + 1) + 1);
  return Buffer.concat([Buffer.from('\x89PNG\r\n\x1a\n', 'latin1'), chunk('IHDR', head), chunk('IDAT', zlib.deflateSync(lines, { level: 9 })), chunk('IEND', Buffer.alloc(0))]);
}
function readPng(file) {
  const b = fs.readFileSync(file), width = b.readUInt32BE(16), height = b.readUInt32BE(20), parts = [];
  if (b[24] !== 8 || b[25] !== 6 || b[28]) throw new Error('Only a plain PNG with 8 bits and alpha is read here.');
  for (let at = 8; at < b.length; at += b.readUInt32BE(at) + 12) if (b.toString('latin1', at + 4, at + 8) === 'IDAT') parts.push(b.subarray(at + 8, at + 8 + b.readUInt32BE(at)));
  const raw = zlib.inflateSync(Buffer.concat(parts)), long = width * 4, data = new Uint8Array(long * height);
  for (let y = 0; y < height; y++) {
    const how = raw[y * (long + 1)];
    for (let x = 0; x < long; x++) {
      const left = x > 3 ? data[y * long + x - 4] : 0, up = y ? data[(y - 1) * long + x] : 0, both = x > 3 && y ? data[(y - 1) * long + x - 4] : 0;
      const p = left + up - both, [pa, pb, pc] = [left, up, both].map((v) => Math.abs(p - v));
      data[y * long + x] = raw[y * (long + 1) + 1 + x] + [0, left, up, (left + up) >> 1, pa <= pb && pa <= pc ? left : pb <= pc ? up : both][how];
    }
  }
  return { width, height, data };
}

// ---------- the mark ----------
const glyph = readPng(path.join(icons, 'glyph.png')), by = glyph.width / CELLS;
const cell = (x, y) => {
  if (x < 0 || y < 0 || x >= CELLS || y >= CELLS) return null;
  const at = (y * by * glyph.width + x * by) * 4;
  return glyph.data[at + 3] ? glyph.data.subarray(at, at + 3) : null;
};
const all = [];
for (let y = 0; y < CELLS; y++) for (let x = 0; x < CELLS; x++) if (cell(x, y)) all.push([x, y]);
const box = [0, 1].map((n) => [Math.min(...all.map((c) => c[n])), Math.max(...all.map((c) => c[n])) + 1]);

/** How long the side of a cell and how thick the line is, in points, for an icon of this size. Large
 *  ones have whole points for each cell, small ones as much of the room as there is. */
function measure(size) {
  const line = size < 40 ? 0.35 + size / 64 : size / 64;
  const most = (size - line * 2) / Math.max(...box.map(([a, b]) => b - a));
  return { line, step: size >= 128 ? Math.floor(most) : most };
}

export function draw(size) {
  const FINE = size > 128 ? 4 : 16, { line, step } = measure(size), out = new Uint8Array(size * size * 4);
  // Where the mark begins: in the middle, and on a whole point when its cells are whole.
  const from = box.map(([a, b]) => { const at = (size - (b - a) * step) / 2; return size >= 128 ? Math.round(at) : at; });
  const reach = Math.ceil(line / step);
  const point = (px, py) => {
    const x = (px - from[0]) / step + box[0][0], y = (py - from[1]) / step + box[1][0], cx = Math.floor(x), cy = Math.floor(y);
    const own = cell(cx, cy);
    if (own) return [own, 1];
    for (let j = -reach; j <= reach; j++) for (let i = -reach; i <= reach; i++) {
      if (cell(cx + i, cy + j) && Math.hypot(Math.max(cx + i - x, x - cx - i - 1, 0), Math.max(cy + j - y, y - cy - j - 1, 0)) * step <= line) return [LINE, LINE_ALPHA];
    }
    return null;
  };
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) {
    const sum = [0, 0, 0, 0];
    for (let j = 0; j < FINE; j++) for (let i = 0; i < FINE; i++) {
      const p = point(x + (i + 0.5) / FINE, y + (j + 0.5) / FINE);
      if (p) { for (let c = 0; c < 3; c++) sum[c] += p[0][c] * p[1]; sum[3] += p[1]; }
    }
    if (sum[3]) out.set([...sum.slice(0, 3).map((v) => Math.round(v / sum[3])), Math.round(sum[3] / FINE / FINE * 255)], (y * size + x) * 4);
  }
  return out;
}

// ---------- the files ----------
const made = new Map(), file = (size) => made.get(size) || made.set(size, png(size, size, draw(size))).get(size);
const save = (name, data) => fs.writeFileSync(path.join(icons, name), data);
for (const [name, size] of [['32x32', 32], ['64x64', 64], ['128x128', 128], ['128x128@2x', 256], ['icon', 512], ['StoreLogo', 50], ...[30, 44, 71, 89, 107, 142, 150, 284, 310].map((n) => [`Square${n}x${n}Logo`, n])]) save(name + '.png', file(size));

const sizes = [16, 20, 24, 32, 40, 48, 64, 256], head = Buffer.alloc(6 + sizes.length * 16);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(sizes.length, 4);
let at = head.length;
sizes.forEach((size, n) => {
  const o = 6 + n * 16;
  head[o] = head[o + 1] = size % 256;
  head.writeUInt16LE(1, o + 4);
  head.writeUInt16LE(32, o + 6);
  head.writeUInt32LE(file(size).length, o + 8);
  head.writeUInt32LE(at, o + 12);
  at += file(size).length;
});
save('icon.ico', Buffer.concat([head, ...sizes.map(file)]));

const parts = [['icp4', 16], ['icp5', 32], ['icp6', 64], ['ic07', 128], ['ic08', 256], ['ic09', 512], ['ic11', 32], ['ic12', 64], ['ic13', 256], ['ic14', 512]].map(([name, size]) => {
  const b = Buffer.alloc(8);
  b.write(name, 0, 'latin1');
  b.writeUInt32BE(file(size).length + 8, 4);
  return Buffer.concat([b, file(size)]);
});
const whole = Buffer.alloc(8);
whole.write('icns', 0, 'latin1');
whole.writeUInt32BE(8 + parts.reduce((sum, p) => sum + p.length, 0), 4);
save('icon.icns', Buffer.concat([whole, ...parts]));

// ---------- to look at ----------
const sheet = process.argv[2];
if (sheet) {
  for (const size of [16, 32, 256]) fs.writeFileSync(path.join(sheet, `app-icon-${size}.png`), file(size));
  // Every size of the .ico on a dark and a light taskbar, the small ones four times as large too.
  const wide = 1000, high = 2 * 300, px = new Uint8Array(wide * high * 4);
  for (let i = 0; i < wide * high; i++) px.set(i < wide * high / 2 ? [0x20, 0x20, 0x20, 255] : [0xee, 0xee, 0xee, 255], i * 4);
  const lay = (size, left, top, k) => {
    const d = draw(size);
    for (let y = 0; y < size * k; y++) for (let x = 0; x < size * k; x++) {
      const s = (Math.floor(y / k) * size + Math.floor(x / k)) * 4, t = ((top + y) * wide + left + x) * 4, a = d[s + 3] / 255;
      for (let c = 0; c < 3; c++) px[t + c] = Math.round(d[s + c] * a + px[t + c] * (1 - a));
    }
  };
  for (const top of [0, 300]) {
    lay(256, 10, top + 22, 1);
    let left = 280, big = 280;
    for (const size of [16, 20, 24, 32, 40, 48, 64]) { lay(size, left, top + 20, 1); left += size + 14; }
    for (const size of [16, 24, 32, 48]) { lay(size, big, top + 100, 4); big += size * 4 + 14; }
  }
  fs.writeFileSync(path.join(sheet, 'app-icon-sheet.png'), png(wide, high, px));
}