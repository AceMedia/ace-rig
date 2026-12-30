// The Mic mix card: what it sends, what it says, and that it only asks for levels while it is looked at. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '..', 'ui', 'micmix.js'), 'utf8');

const SET = { input: '', output: '', monitor: 30, gain: 0, gate: true, gate_level: -50, compressor: 30, reverb: false, reverb_amount: 25, steady: false, mode: 'headphones', duck: 0, with_rig: false };
const OFF = { phase: 'off', input: '', output: '', latency_ms: null, windows_listens: false, held_low: null, held_why: null, mode: 'headphones', suggested: null, duck_trouble: false, error: '', output_id: '' };
const ON = { ...OFF, phase: 'on', input: 'Mic', output: 'Phones', latency_ms: 22.5, output_id: 'p1' };
const DEVICES = { inputs: [{ id: 'm1', name: 'Mic' }], outputs: [{ id: 'p1', name: 'Phones', usual: true, suggested: 'headphones' }, { id: 'sp', name: 'Speakers', usual: false, suggested: 'speakers' }] };

async function card({ set = SET, state = OFF, start = ON, missing = false, slow = 0, refuse = false } = {}) {
  const calls = [], heard = {}, toasts = []; set = { ...set };
  const el = (tag, attrs = {}, ...kids) => {
    const e = {
      tag, attrs: { ...attrs }, dataset: {}, style: {}, kids: [], parentNode: null, isConnected: true, hidden: !!attrs.hidden,
      classList: { all: new Set(), toggle(n, on) { if (on) this.all.add(n); else this.all.delete(n); } },
      setAttribute(k, v) { this.attrs[k] = v; },
      replaceChildren(...k) { this.kids = []; this.append(...k); },
      append(...k) { for (const x of k.flat(9)) if (x != null) { this.kids.push(x); if (typeof x === 'object') x.parentNode = this; } },
      get firstChild() { return this.kids[0]; },
      get textContent() { return this.kids.map((k) => (typeof k === 'string' ? k : k.textContent)).join(''); },
      set textContent(v) { this.kids = v === '' ? [] : [String(v)]; },
    };
    for (const [k, v] of Object.entries(attrs)) if (k.startsWith('on')) e[k] = v;
    e.append(...kids);
    return e;
  };
  const document = { hidden: false }, win = { shown: true, isVisible: async () => win.shown }; let timers = [];
  const g = {
    $: () => null, el, key: (label, act) => el('button', { onclick: act }, label), cassette: (...k) => el('div', {}, ...k), document, win, Date, Promise, JSON, Math, Number,
    toast: (m) => toasts.push(m), listen: (n, f) => { heard[n] = f; }, isMissing: (e) => /not found/.test(e),
    setTimeout: (f, ms) => { if (ms === 2000) { timers.push(f); return f; } return setTimeout(f, ms); },
    clearTimeout: (t) => { if (typeof t === 'function') timers = timers.filter((f) => f !== t); else clearTimeout(t); },
    invoke: async (name, args) => {
      calls.push([name, args && JSON.parse(JSON.stringify(args))]);
      if (missing) throw 'command mic_mix_settings not found';
      if (name === 'mic_mix_change') { if (slow) await wait(slow); if (refuse) throw 'The disk is full.'; Object.assign(set, args.change); heard['mic-mix-settings']?.({ payload: { ...set } }); return { ...set }; }
      return { mic_mix_settings: { ...set }, mic_mix_state: state, mic_mix_devices: DEVICES, mic_mix_start: start, mic_mix_stop: OFF }[name];
    },
  };
  vm.runInNewContext(source + '\nthis.api = MicMix;', g);
  const [, body] = g.api.section();
  await wait(5);
  const all = (e = body) => (typeof e === 'object' ? [e, ...e.kids.flatMap(all)] : []);
  const named = (label) => all().find((e) => e.attrs['aria-label'] === label);
  const says = (e = body) => (typeof e === 'string' ? e : e.hidden ? '' : e.kids.map(says).join(' '));
  return { calls, heard, toasts, body, document, win, named, says, all, tick: () => timers.splice(0).forEach((f) => f()), press: () => all().find((e) => e.tag === 'button' && /^(Start|Stop)$/.test(e.textContent)).onclick(), button: () => all().find((e) => e.tag === 'button').textContent, sent: (n) => calls.filter(([c]) => c === n).map(([, a]) => a) };
}
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

test('opening the page starts nothing and changes nothing', async () => {
  const c = await card();
  assert.deepEqual(c.calls.map(([n]) => n).sort(), ['mic_mix_devices', 'mic_mix_settings', 'mic_mix_state']);
  assert.equal(c.button(), 'Start');
  assert.match(c.says(), /Headphones sound best/);
});

test('Start and Stop, with the delay and what is in use', async () => {
  const c = await card();
  await c.press();
  assert.equal(c.button(), 'Stop');
  assert.match(c.says(), /Mic to Phones, about 23 ms/);
  await c.press();
  assert.equal(c.sent('mic_mix_stop').length, 1);
  assert.equal(c.button(), 'Start');
});

test('a reason it did not start is shown, not only flashed up', async () => {
  const c = await card({ start: { ...OFF, error: 'Another app has the microphone to itself.' } });
  await c.press();
  assert.equal(c.button(), 'Start');
  assert.match(c.says(), /microphone to itself/);
});

test('says when Windows plays the microphone back too, and that it is held low', async () => {
  const c = await card({ state: ON });
  assert.doesNotMatch(c.says(), /makes an echo/);
  c.heard['mic-mix']({ payload: { ...ON, windows_listens: true, held_low: 20 } });
  assert.match(c.says(), /Windows is also playing this microphone back, which makes an echo/);
  assert.match(c.says(), /Held at 20% for now, because that level was set for something else/);
  c.heard['mic-mix']({ payload: ON });
  assert.doesNotMatch(c.says(), /makes an echo|Held at/);
});

test('a slider is heard while it moves and saved once, when it is let go', async () => {
  const c = await card(), s = c.named('How loud you hear yourself');
  for (let v = 31; v <= 60; v++) { s.value = String(v); s.oninput(); await wait(8); }
  s.onchange(); await wait(150);
  const sent = c.sent('mic_mix_change');
  assert.ok(sent.length >= 2 && sent.length < 8, `${sent.length} sent for 30 steps`);
  assert.deepEqual(sent.filter((a) => a.keep).map((a) => a.change.monitor), [60]);
  assert.equal(sent.at(-1).keep, true);
  assert.deepEqual(sent.at(-1), { change: { monitor: 60 }, keep: true, heard: '' });
});

test('with a slow core the last change is still the last to arrive, and it is saved', async () => {
  const c = await card({ slow: 25 }), s = c.named('How loud you hear yourself');
  // As an arrow key held down does it.
  for (const v of [31, 32, 33, 34, 35]) { s.value = String(v); s.oninput(); s.onchange(); await wait(3); }
  await wait(80);
  const sent = c.sent('mic_mix_change');
  assert.ok(sent.length <= 3, `${sent.length}`);
  assert.deepEqual([sent.at(-1).change.monitor, sent.at(-1).keep], [35, true]);
  assert.equal(s.value, '35');
});

test('held low, the slider stands where it is heard, and the saved level is kept until it is moved', async () => {
  const c = await card({ set: { ...SET, monitor: 80 }, state: { ...ON, held_low: 20 } }), s = c.named('How loud you hear yourself');
  assert.equal(s.value, '20');
  const gate = c.named('Noise gate'); gate.checked = false; gate.onchange(); await wait(2);
  assert.deepEqual(c.sent('mic_mix_change')[0], { change: { gate: false }, keep: true, heard: null });
  assert.equal(s.value, '20');
  s.value = '21'; s.onchange(); await wait(2);
  assert.deepEqual(c.sent('mic_mix_change')[1], { change: { monitor: 21 }, keep: true, heard: 'p1' });
  c.heard['mic-mix']({ payload: ON });
  assert.equal(s.value, '21');
});

test('an output that changes under a finger does not get the level meant for the old one', async () => {
  const c = await card({ set: { ...SET, monitor: 80 }, state: ON }), s = c.named('How loud you hear yourself');
  s.matches = () => true;
  s.value = '79'; s.oninput(); await wait(2);
  s.value = '78'; s.oninput();
  c.heard['mic-mix']({ payload: { ...ON, output: 'Speakers', output_id: 'sp', held_low: 20 } });
  s.value = '77'; s.oninput(); s.onchange(); await wait(150);
  assert.ok(c.sent('mic_mix_change').every((a) => !('monitor' in a.change) || a.heard === 'p1'));
  assert.equal(s.value, '20');
  s.matches = () => false;
  s.value = '22'; s.onchange(); await wait(2);
  assert.deepEqual(c.sent('mic_mix_change').at(-1), { change: { monitor: 22 }, keep: true, heard: 'sp' });
});

test('reverb is off, and its amount only shows once it is on', async () => {
  const c = await card(), s = c.named('Reverb');
  assert.equal(s.checked, false);
  assert.doesNotMatch(c.says(), /Amount of reverb/);
  s.checked = true; s.onchange();
  assert.match(c.says(), /Amount of reverb/);
  assert.deepEqual(c.sent('mic_mix_change')[0].change, { reverb: true });
});

test('ducking is off until its slider is moved', async () => {
  const c = await card(), s = c.named('How far the music goes down while you sing');
  assert.equal(String(s.value), '0');
  s.value = '12'; s.onchange(); await wait(2);
  assert.deepEqual(c.sent('mic_mix_change'), [{ change: { duck: 12 }, keep: true, heard: null }]);
  assert.match(c.says(), /-12 dB/);
  c.heard['mic-mix']({ payload: { ...ON, duck_trouble: true } });
  assert.match(c.says(), /not turned down, because/);
});

test('speakers are suggested, never chosen by themselves, and it is honest about them', async () => {
  const c = await card({ set: { ...SET, output: 'sp' } }), m = c.named('What you listen on');
  assert.equal(m.value, 'headphones');
  assert.match(c.says(), /looks like speakers/);
  assert.doesNotMatch(c.says(), /always be some of the room/);
  m.value = 'speakers'; m.onchange(); await wait(2);
  assert.deepEqual(c.sent('mic_mix_change')[0].change, { mode: 'speakers' });
  assert.match(c.says(), /always be some of the room/);
  assert.doesNotMatch(c.says(), /looks like/);
  c.heard['mic-mix']({ payload: { ...ON, suggested: 'headphones' } });
  assert.match(c.says(), /looks like headphones/);
});

test('what the dashboard changes shows here, but not under a finger', async () => {
  const c = await card({ state: ON }), duck = c.named('How far the music goes down while you sing'), voice = c.named('How loud you hear yourself');
  const now = { ...SET, duck: 9, monitor: 44, reverb: true, mode: 'speakers' };
  c.heard['mic-mix-settings']({ payload: now });
  assert.deepEqual([duck.value, voice.value, c.named('Reverb').checked, c.named('What you listen on').value], ['9', '44', true, 'speakers']);
  assert.match(c.says(), /Amount of reverb/);
  assert.equal(c.sent('mic_mix_change').length, 0, 'and is not sent back');
  duck.matches = () => true; duck.value = '10';
  c.heard['mic-mix-settings']({ payload: { ...now, duck: 3 } });
  assert.equal(duck.value, '10');
});

test('a drag cut short by another output is saved as far as it was heard', async () => {
  const c = await card({ state: ON }), s = c.named('How loud you hear yourself');
  s.matches = () => true;
  s.value = '40'; s.oninput(); await wait(5);
  c.heard['mic-mix']({ payload: { ...ON, output: 'Speakers', output_id: 'sp' } });
  s.value = '50'; s.oninput(); s.onchange(); await wait(120);
  assert.deepEqual(c.sent('mic_mix_change'), [{ change: { monitor: 40 }, keep: false, heard: 'p1' }, { change: {}, keep: true, heard: null }]);
});

test('an arrow key goes on from where it was, and a slider let go unmoved shows what came meanwhile', async () => {
  const c = await card({ set: { ...SET, monitor: 80 }, state: { ...ON, held_low: 20 } }), s = c.named('How loud you hear yourself'), duck = c.named('How far the music goes down while you sing');
  s.value = '21'; s.oninput(); s.onchange(); await wait(5);
  assert.equal(s.value, '21', 'before the core has said that it is no longer held');
  duck.matches = () => true;
  c.heard['mic-mix-settings']({ payload: { ...SET, monitor: 21, duck: 7 } });
  assert.equal(String(duck.value), '0');
  duck.matches = () => false; duck.onpointerup(); await wait(70);
  assert.equal(duck.value, '7');
});

test('what another window changes while something is on its way is not lost', async () => {
  const c = await card({ slow: 20 }), r = c.named('Reverb');
  r.checked = true; r.onchange(); await wait(40);
  const g = c.named('Noise gate'); g.checked = false; g.onchange();
  c.heard['mic-mix-settings']({ payload: { ...SET, reverb: true, gate: false, duck: 5 } });
  assert.equal(String(c.named('How far the music goes down while you sing').value), '0');
  await wait(5);
});

test('a change that is refused is taken back, and the level stands where it is heard', async () => {
  const c = await card({ set: { ...SET, monitor: 80 }, state: { ...ON, held_low: 20 }, refuse: true, slow: 60 }), s = c.named('How loud you hear yourself');
  s.value = '21'; s.onchange(); s.onpointerup(); await wait(100);
  assert.deepEqual(c.toasts, ['The disk is full.']);
  assert.equal(s.value, '20');
});

test('a howl under a finger is not undone by what is left of the press', async () => {
  const c = await card({ set: { ...SET, monitor: 80 }, state: ON }), s = c.named('How loud you hear yourself');
  s.matches = () => true;
  c.heard['mic-mix']({ payload: { ...ON, held_low: 57, held_why: 'howl' } });
  s.value = '81'; s.oninput(); s.onchange(); await wait(150);
  assert.equal(c.sent('mic_mix_change').length, 0);
  assert.equal(s.value, '57');
  assert.match(c.says(), /because it was howling/);
});

test('a chosen device that is not there keeps its place in the list', async () => {
  const c = await card({ set: { ...SET, input: 'gone' } }), p = c.named('Microphone');
  assert.equal(p.value, 'gone');
  assert.match(p.textContent, /not connected now/);
});

test('levels are asked for only while the mix runs and the page is looked at', async () => {
  const c = await card();
  c.tick(); assert.equal(c.sent('mic_mix_watch').length, 0, 'off');
  c.heard['mic-mix']({ payload: ON });
  await wait(2); assert.equal(c.sent('mic_mix_watch').length, 1);
  c.heard['mic-meter']({ payload: { in_peak: -1, in_rms: -30, out_peak: -90, reduction: 6, duck: 11.6 } });
  assert.match(c.says(), /-1 dB.*6 dB.*silent.*12 dB/s);
  c.tick(); await wait(2); assert.equal(c.sent('mic_mix_watch').length, 2);
  c.win.shown = false; c.tick(); await wait(2);
  assert.equal(c.sent('mic_mix_watch').length, 2, 'closed to the tray');
  c.win.shown = true; c.document.hidden = true; c.tick(); await wait(2);
  assert.equal(c.sent('mic_mix_watch').length, 2, 'the window is put away');
  c.document.hidden = false; c.body.isConnected = false; c.tick(); c.tick(); await wait(2);
  assert.equal(c.sent('mic_mix_watch').length, 2, 'another page is open');
});

test('a core without it is said plainly', async () => {
  assert.match((await card({ missing: true })).says(), /newer version/);
});