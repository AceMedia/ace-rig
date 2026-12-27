// What a dashboard tile can be: shared by the dashboard itself (dash.js) and its editor in the
// main window (dashedit.js). The names of the kinds are also in `KINDS` in src-tauri/src/dash.rs,
// which drops any other. `w` and `h` are the size a new tile gets and `min` the least it can
// have, in cells. An option is [key, label, 'bool' or a list of [value, label], default].
const DASH_METRICS = [['cpu', 'Processor'], ['mem', 'Memory'], ['gpu', 'Graphics'], ['disk', 'Disk'], ['net', 'Network']];
const DASH_KINDS = {
  clock: { name: 'Clock', w: 3, h: 3, min: [2, 1], options: [['date', 'Date', 'bool', true], ['seconds', 'Seconds', 'bool', false], ['hours', 'Hours', [['', 'As Windows has it'], ['24', '24 hours'], ['12', '12 hours']], '']] },
  chart: { name: 'Chart', w: 2, h: 3, min: [2, 1], options: [['metric', 'Shows', DASH_METRICS, 'cpu']] },
  power: { name: 'Power mode', w: 3, h: 2, min: [3, 1], options: [] },
  mode: { name: 'Gaming mode', w: 3, h: 2, min: [3, 1], options: [] },
  brightness: { name: 'Brightness', w: 3, h: 1, min: [2, 1], options: [] },
  keys: { name: 'Mute and lock', w: 3, h: 1, min: [2, 1], options: [['mute', 'Mute', 'bool', true], ['lock', 'Lock', 'bool', true]] },
};
// What a tile is set to, or the kind's own default.
const dashOption = (t, key) => { const o = DASH_KINDS[t.kind]?.options.find((x) => x[0] === key); return t.options?.[key] ?? o?.[3]; };
const dashTileName = (t) => (t.kind === 'chart' ? DASH_METRICS.find(([v]) => v === dashOption(t, 'metric'))?.[1] : DASH_KINDS[t.kind]?.name) || t.kind;
const dashOverlap = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
// Whether a tile would lie inside the page and on no other tile.
const dashFits = (page, t) => t.x >= 0 && t.y >= 0 && t.x + t.w <= page.columns && t.y + t.h <= page.rows && !page.tiles.some((o) => o.id !== t.id && dashOverlap(o, t));
// The first free place for a tile of this size, row by row. Null when the page is full.
function dashRoom(page, w, h) {
  for (let y = 0; y + h <= page.rows; y++) for (let x = 0; x + w <= page.columns; x++) if (dashFits(page, { id: '', x, y, w, h })) return { x, y };
  return null;
}
