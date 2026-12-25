// The controls' click sound, kept to the user's own presses. The controls kit plays it through
// AudioContext and picks that up once, as it loads, so this file has to come before it.
//
// Nothing sounds unless "Click sounds" is on and a control was just pressed or let go, with the
// mouse, a finger or the keyboard: at most one click down and one up for each press. Until the
// setting has been read there is no sound at all.
window.AceSound = (() => {
  const Real = window.AudioContext || window.webkitAudioContext;
  // The kit plays the way up when the key has risen, up to 2.1 s after it was let go.
  const AFTER = 2400;
  const CONTROL = '.btn, button, a, input, select, label, [role="switch"]';
  let on = false, left = 0, at = -Infinity, held = false;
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
  function set(value) {
    on = value === true;
    if (!on) { left = 0; for (const c of context) c.suspend?.()?.catch?.(() => {}); }
  }
  if (Real) {
    const Gated = class extends Real {
      constructor(...a) { super(...a); context.add(this); }
      resume() { return may() ? super.resume() : Promise.resolve(); }
      createBufferSource() {
        const source = super.createBufferSource(), start = source.start.bind(source);
        source.start = (...a) => { if (!may()) return; left -= 1; start(...a); };
        return source;
      }
    };
    window.AudioContext = Gated;
    if (window.webkitAudioContext) window.webkitAudioContext = Gated;
  }
  const T = window.__TAURI__;
  T?.event.listen('settings', (e) => set(e.payload?.click_sounds));
  T?.core.invoke('get_settings').then((s) => set(s?.click_sounds)).catch(() => {});
  return { set };
})();
