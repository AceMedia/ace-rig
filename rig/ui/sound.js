// The controls' click sound, kept to the user's own presses. The controls kit plays it through
// AudioContext and picks that up once, as it loads, so this file has to come before it.
//
// Nothing sounds unless "Click sounds" is on and a control was just pressed or let go, with the
// mouse, a finger or the keyboard: at most one click down and one up for each press. Until the
// setting has been read there is no sound at all.
//
// The kit only gives its keys a sound. Switches, tick boxes and choices get the same click from
// here: one for each press, and for a list one more when the user picks something in it.
window.AceSound = (() => {
  const Real = window.AudioContext || window.webkitAudioContext;
  // The kit plays the way up when the key has risen, up to 2.1 s after it was let go.
  const AFTER = 2400;
  const CONTROL = '.btn, button, a, input, select, label, [role="switch"]';
  let on = false, left = 0, at = -Infinity, held = false, loud = 1;
  // Each context's volume: every click, the kit's and the ones from here, goes out through it.
  const gains = new WeakMap();
  function out(c) {
    let g = gains.get(c);
    if (!g && c.createGain) { g = c.createGain(); g.gain.value = loud; g.connect(c.destination); gains.set(c, g); }
    return g || c.destination;
  }
  const context = new Set();
  const control = (e) => e.target instanceof Element && !!e.target.closest(CONTROL);
  const now = () => performance.now();
  const down = (e) => { if (e.isTrusted && control(e)) { held = true; left = 2; at = now(); } };
  const up = (e) => { if (e.isTrusted && held) { held = false; at = now(); } };
  const presses = (e) => e.key === 'Enter' || e.key === ' ';
  addEventListener('pointerdown', (e) => { if (e.button === 0) down(e); }, true);
  addEventListener('pointerup', up, true);
  addEventListener('keydown', (e) => { if (presses(e) && !e.repeat) down(e); }, true);
  addEventListener('keyup', (e) => { if (presses(e)) up(e); }, true);
  for (const end of ['pointercancel', 'blur', 'pagehide']) addEventListener(end, (e) => { if (end !== 'blur' || e.target === window) { held = false; left = 0; } }, true);

  const may = () => on && left > 0 && (held || now() - at < AFTER);
  // The kit's own way down, sample for sample; the test compares them.
  function click(rate) {
    const long = .029, out = new Float32Array(Math.ceil(rate * long));
    let seed = 43, last = 0;
    for (let i = 0; i < out.length; i++) {
      const t = i / rate;
      seed = Math.imul(seed, 1664525) + 1013904223 >>> 0;
      const noise = seed / 2147483648 - 1, tick = (noise - last) * .28 * Math.exp(-t * 580);
      last = noise;
      const high = Math.sin(2 * Math.PI * 1370 * t) * .32 * Math.exp(-t * 305), low = Math.sin(2 * Math.PI * 620 * t) * .3 * Math.exp(-t * 205);
      out[i] = (tick + high + low) * Math.min(1, t * 2400) * Math.min(1, (long - t) * 1800) * .066;
    }
    return out;
  }
  let own, buffer;
  async function play() {
    if (!on || !Real) return;
    const asked = now();
    try {
      if (!own) { own = new Real(); context.add(own); }
      if (own.state !== 'running') await own.resume();
      // Too late is worse than not at all.
      if (!on || own.state !== 'running' || now() - asked > 250) return;
      if (!buffer) { const wave = click(own.sampleRate); buffer = own.createBuffer(1, wave.length, own.sampleRate); buffer.getChannelData(0).set(wave); }
      const source = own.createBufferSource();
      source.buffer = buffer; source.connect(out(own)); source.start();
    } catch { /* no sound here */ }
  }

  const ARROWS = /^(Arrow|Home$|End$|Page)/;
  /** The switch, tick box or choice an event is on: [element, kind], or null. The kit's keys are its own. */
  function choice(e) {
    let c = e.target instanceof Element && e.target.closest('.btn, input, select, [role="switch"], [role="radio"], label');
    if (c && c.localName === 'label') c = c.control;
    if (!c || c.disabled || c.getAttribute('aria-disabled') === 'true' || c.matches('.btn')) return null;
    if (c.localName === 'select') return [c, 'list'];
    if (c.matches('input[type="checkbox"], input[type="radio"]')) return [c, 'box'];
    return c.localName !== 'input' && c.matches('[role="switch"], [role="radio"]') ? [c, 'button'] : null;
  }
  // `owed` is a press that has not made its sound yet; `key` is the key being held.
  let owed = false, key = null, last = -Infinity;
  const sound = () => { owed = false; last = now(); play(); };
  addEventListener('pointerdown', (e) => {
    owed = false;
    if (!e.isTrusted || e.button !== 0 || !choice(e)) return;
    // A finger may only be scrolling, so it sounds when it turns out to be a press.
    if (e.pointerType === 'touch') owed = true; else sound();
  }, true);
  addEventListener('click', (e) => { if (e.isTrusted && owed && key === null && choice(e)) sound(); }, true);
  // The kit waits for its key to sink, and forgets one that a redraw has replaced. After a quick
  // tap that would be silence, so such a press gets its click from here.
  addEventListener('click', (e) => {
    const k = e.isTrusted && left === 2 && e.target instanceof Element && e.target.closest('.btn');
    if (k) setTimeout(() => { if (left === 2 && !k.isConnected) { left = 0; sound(); } }, 150);
  }, true);
  addEventListener('keydown', (e) => {
    if (!e.isTrusted || e.repeat) return;
    owed = false; key = e.key;
    const [c, kind] = choice(e) || [];
    if (!c || e.ctrlKey || e.metaKey) return;
    const press = e.key === ' ' || e.key === 'Enter' && kind !== 'box';
    if (press && !e.altKey) sound();
    // Arrows only sound if they choose something: a list says so with a change.
    else if (kind === 'list' || kind === 'box') owed = true;
    else if (ARROWS.test(e.key) && !e.altKey && c.closest('[role="radiogroup"]')?.querySelector('[role="radio"][tabindex="-1"]')) sound();
  }, true);
  addEventListener('keyup', (e) => { if (e.isTrusted) { key = null; owed = false; } }, true);
  // Windows draws a list's choices, so a pick there reaches the page only as its change.
  addEventListener('change', (e) => {
    const [, kind] = e.isTrusted && choice(e) || [];
    if (owed && kind || kind === 'list' && key === null && now() - last > 80) sound();
  }, true);
  for (const end of ['pointercancel', 'blur', 'pagehide']) addEventListener(end, (e) => { if (end !== 'blur' || e.target === window) { owed = false; key = null; } }, true);

  /** Whether the controls click, and how loud: 100 is the kit's own level. */
  function set(value, percent) {
    on = value === true;
    loud = Math.min(4, Math.max(.25, (Number(percent) || 100) / 100));
    for (const c of context) { const g = gains.get(c); if (g) g.gain.value = loud; }
    if (!on) { left = 0; for (const c of context) c.suspend?.()?.catch?.(() => {}); }
  }
  if (Real) {
    const Gated = class extends Real {
      constructor(...a) { super(...a); context.add(this); }
      resume() { return may() ? super.resume() : Promise.resolve(); }
      createBufferSource() {
        const source = super.createBufferSource(), start = source.start.bind(source), connect = source.connect.bind(source);
        source.connect = (to, ...a) => connect(to === this.destination ? out(this) : to, ...a);
        source.start = (...a) => { if (!may()) return; left -= 1; start(...a); };
        return source;
      }
    };
    window.AudioContext = Gated;
    if (window.webkitAudioContext) window.webkitAudioContext = Gated;
  }
  const T = window.__TAURI__;
  T?.event.listen('settings', (e) => set(e.payload?.click_sounds, e.payload?.click_volume));
  T?.core.invoke('get_settings').then((s) => set(s?.click_sounds, s?.click_volume)).catch(() => {});
  return { set, click };
})();
