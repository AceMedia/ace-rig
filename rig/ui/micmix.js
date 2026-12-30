// Mic mix, on the Quick switches page: your own voice in with what plays (src-tauri/src/mic_mix).
// The controls are made once and then kept up to date, so that nothing moves under a finger.
const MicMix = (() => {
  // What is on the page now. Null while the card is not shown.
  let view = null;
  // The newest the core has said, which may come before there is a card to show it on.
  let last = null;
  const OFF = { phase: 'off', input: '', output: '', latency_ms: null, windows_listens: false, held_low: null, held_why: null, mode: 'headphones', suggested: null, duck_trouble: false, error: '', output_id: '' };
  const WHY = { output: 'that level was set for something else', start: 'it started by itself', howl: 'it was howling' };
  const db = (v) => `${v > 0 ? '+' : ''}${Number(v).toFixed(v % 1 ? 1 : 0)} dB`;
  const percent = (v) => v + '%';
  const less = (v) => (v ? `-${v} dB` : 'off');

  function section() {
    const body = el('div', { class: 'card', id: 'mic-mix' }, el('p', { class: 'muted' }, 'Reading the microphone...'));
    view = null;
    load(body);
    return [el('h2', { class: 'group' }, 'Mic mix'), body];
  }

  async function load(body) {
    let set, state, devices;
    try { [set, state, devices] = await Promise.all([invoke('mic_mix_settings'), invoke('mic_mix_state'), invoke('mic_mix_devices')]); } catch (e) {
      body.replaceChildren(el('p', { class: 'muted' }, isMissing(e) ? 'Mic mix needs a newer version of Ace Rig.' : String(e?.message ?? e)));
      return;
    }
    if (body.isConnected) draw(body, set, last || state || OFF, devices);
  }

  function draw(body, set, state, devices) {
    const v = view = { body, set, state, meters: {}, change: {}, heard: '', last: 0, timer: 0, busy: false, next: null, stale: false, moved: false, unsaved: false, other: null, follow: [] };

    // While a slider moves it is heard at once, a few times a second, and saved when it is let go.
    // One change is on its way at a time, and what comes meanwhile goes after it as one, so that
    // an older one never arrives last.
    // Only what was changed here is sent, because the dashboard may be changing something else.
    const send = async (keep) => {
      clearTimeout(v.timer); v.timer = 0;
      if (!keep && !Object.keys(v.change).length) return;
      v.next = { keep: keep || !!v.next?.keep };
      if (v.busy) return;
      v.busy = true;
      let now = null;
      while (v.next) {
        const change = v.change, { keep } = v.next;
        v.next = null; v.change = {}; v.last = Date.now(); v.unsaved = !keep;
        try { now = await invoke('mic_mix_change', { change, keep, heard: 'monitor' in change ? v.heard : null }); } catch (e) { now = v.other = null; v.moved = false; toast(e?.message ?? e, true); }
      }
      v.busy = false;
      // What was refused is shown as it is, and not as it was meant.
      const newest = v.other || now; v.other = null;
      try { v.take(newest || await invoke('mic_mix_settings')); } catch { /* it stays as it is shown */ }
    };
    const soon = () => { clearTimeout(v.timer); const wait = v.last + 100 - Date.now(); if (wait <= 0) send(false); else v.timer = setTimeout(() => send(false), wait); };
    const put = (k, to) => { v.set[k] = v.change[k] = to; };
    /** The settings as they are now, from here or from another window. What is still on its way from here is newer. */
    v.take = (now) => {
      if (v.busy) { if (Object.keys(now).length) v.other = now; return; }
      if (v.next || v.timer || Object.keys(v.change).length) return;
      Object.assign(v.set, now);
      v.follow.forEach((f) => f());
    };
    const field = (name, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, name), help ? el('div', { class: 'help' }, help) : null), control);
    const slider = (k, label, min, max, step, words) => {
      const out = el('b'), input = el('input', { type: 'range', 'data-ace': true, min, max, step, 'aria-label': label, 'data-k': 'mic-' + k });
      const show = () => { out.textContent = words(Number(input.value)); input.setAttribute('aria-valuetext', out.textContent); };
      input.value = v.set[k];
      const level = k === 'monitor';
      let settle = null;
      // The level is for the output that is in use as it is moved.
      const take = () => { put(k, Number(input.value)); if (level) { v.heard = v.state.output_id || ''; v.moved = true; } show(); };
      const pressed = () => input.matches?.(':active');
      // Let go where it was taken hold of, it has missed what came meanwhile.
      input.onpointerup = input.onpointercancel = () => setTimeout(() => { if (level && v.stale) settle(); else v.take({}); }, 50);
      input.oninput = () => { if (level && v.stale) return; take(); soon(); };
      input.onchange = () => { if (level && v.stale) { settle(); return; } take(); send(true); };
      show();
      if (!level) v.follow.push(() => { if (!pressed() && input.value !== String(v.set[k])) { input.value = String(v.set[k]); show(); } });
      if (!level) return el('div', { class: 'slide' }, out, input);
      // Held low, it stands where it is heard, so that a small move is a small change.
      const stand = () => { const held = v.moved ? null : v.state.held_low, to = String(held == null ? v.set.monitor : Math.min(held, v.set.monitor)); if (input.value !== to) { input.value = to; show(); } };
      settle = () => { v.stale = false; stand(); };
      // The output changed under a finger, or it howled: what is left of that press says nothing about the new one.
      v.level = (moved) => {
        if (!pressed()) { settle(); return; }
        // What was heard of it until now was meant, for what it was heard on.
        if (moved) { v.stale = true; delete v.change.monitor; if (v.unsaved) send(true); }
      };
      v.follow.push(() => v.level(false));
      return el('div', { class: 'slide' }, out, input);
    };
    const toggle = (k, label, then) => {
      const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': 'mic-' + k });
      input.checked = !!v.set[k];
      input.onchange = () => { put(k, input.checked); then?.(); send(true); };
      v.follow.push(() => { input.checked = !!v.set[k]; then?.(); });
      return el('label', {}, input);
    };
    const picker = (k, label, usual) => {
      const input = el('select', { 'data-ace': true, 'aria-label': label, 'data-k': 'mic-' + k });
      let had = [];
      input.onchange = () => { put(k, input.value); suggest(); send(true); };
      const fill = (list = had) => {
        had = list;
        const known = list.some((d) => d.id === v.set[k]);
        input.replaceChildren(el('option', { value: '' }, usual), ...list.map((d) => el('option', { value: d.id }, d.name)), ...(v.set[k] && !known ? [el('option', { value: v.set[k] }, 'The one you chose, not connected now')] : []));
        input.value = v.set[k];
      };
      v.follow.push(() => { if (input.value !== v.set[k]) fill(); });
      return { input, fill, now: () => had.find((d) => (v.set[k] ? d.id === v.set[k] : d.usual)) };
    };
    /** What the output looks like, where that is not what was chosen. */
    const suggest = v.suggest = () => {
      const looks = v.state.phase === 'on' ? v.state.suggested : v.pick.outputs.now()?.suggested;
      v.hint.hidden = !looks || looks === v.set.mode;
      v.hint.textContent = looks === 'speakers' ? 'This output looks like speakers. If it is, choose Speakers.' : 'This output looks like headphones. If it is, choose Headphones.';
    };
    const extra = (on, node) => { node.hidden = !on; return node; };
    const meter = (k, label) => {
      const fill = el('i'), text = el('b', {}, '--');
      v.meters[k] = { fill, text };
      return el('div', { class: 'mic-meter' }, el('span', { class: 'label' }, label), el('div', { class: 'bar', 'aria-hidden': 'true' }, fill), text);
    };

    v.key = key('Start', async () => {
      const on = v.state.phase !== 'off';
      v.key.disabled = true;
      try { heard(await invoke(on ? 'mic_mix_stop' : 'mic_mix_start')); } catch (e) { toast(e?.message ?? e, true); }
      v.key.disabled = false;
    });
    v.key.dataset.k = 'mic-key';
    v.line = el('div', { class: 'help', role: 'status' });
    v.warn = el('div', { class: 'banner', role: 'status', hidden: true },
      el('span', {}, 'Windows is also playing this microphone back, which makes an echo. Switch off "Listen to this device" for it in Sound settings, under More sound settings, Recording, Properties, Listen.'),
      key('Sound settings', () => invoke('open_settings', { id: 'sound' }).catch((e) => toast(e, true)), 'btn-ghost'));
    v.error = el('div', { class: 'banner bad', role: 'status', hidden: true }, el('span'));
    v.pick = { inputs: picker('input', 'Microphone', 'The one Windows uses'), outputs: picker('output', 'Played on', 'The one Windows uses') };
    v.levels = el('div', { class: 'mic-meters', role: 'group', 'aria-label': 'Levels' }, meter('in', 'Microphone'), meter('down', 'Held down'), meter('out', 'You hear'), meter('duck', 'Music down'));
    v.hint = el('div', { class: 'help', role: 'status', hidden: true });
    v.trouble = el('div', { class: 'banner', role: 'status', hidden: true }, el('span', {}, 'The music is not turned down, because Ace Rig could not save the volumes to go back to. The disk may be full.'));
    const mode = el('select', { 'data-ace': true, 'aria-label': 'What you listen on', 'data-k': 'mic-mode' }, el('option', { value: 'headphones' }, 'Headphones'), el('option', { value: 'speakers' }, 'Speakers'));
    const loud = el('div', { class: 'help' }, 'With speakers there will always be some of the room in it: the microphone hears the music, and you again. Sing close to it and keep it away from the speakers. It listens for a second before it lets you in, and again when the first music starts, so stay quiet for that. Your voice comes in lower, there is always a gate, and it turns itself down if it starts to howl.');
    const moded = () => { mode.value = v.set.mode; loud.hidden = v.set.mode !== 'speakers'; suggest(); };
    mode.onchange = () => { put('mode', mode.value); moded(); send(true); };
    v.follow.push(moded);
    const gate = extra(set.gate, field('Opens at', 'Anything quieter than this is not heard.', slider('gate_level', 'Level the gate opens at', -70, -20, 1, db)));
    const room = extra(set.reverb, field('Amount of reverb', '', slider('reverb_amount', 'Amount of reverb', 0, 100, 1, percent)));

    body.replaceChildren(
      field('Hear yourself with the music', 'Plays your microphone in with whatever else is playing, with as little delay as the devices allow. Headphones sound best: through speakers the microphone hears itself and can howl. If another app or your headset plays your voice back as well, switch that off, or you hear yourself twice.',
        el('div', { class: 'actions end' }, cassette(v.key))),
      v.line, v.error, v.warn, v.trouble, v.levels,
      field('Microphone', '', v.pick.inputs.input),
      field('Played on', '', v.pick.outputs.input),
      field('You listen on', '', mode), v.hint, loud,
      field('Your voice in the mix', 'How loud you hear yourself.', slider('monitor', 'How loud you hear yourself', 0, 100, 1, percent)),
      field('Duck the music', 'Turns other apps down while you sing, and back to where they were when you stop.', slider('duck', 'How far the music goes down while you sing', 0, 24, 1, less)),
      field('Microphone gain', 'For a microphone that is too quiet or too loud.', slider('gain', 'Microphone gain', -12, 30, 0.5, db)),
      field('Noise gate', 'Shuts the microphone while you are not singing.', toggle('gate', 'Noise gate', () => { gate.hidden = !v.set.gate; })), gate,
      field('Compressor', 'Evens out loud and quiet singing. 0% leaves your voice as it is.', slider('compressor', 'Compressor', 0, 100, 1, percent)),
      field('Reverb', 'A small room around your voice. Off, there is none at all.', toggle('reverb', 'Reverb', () => { room.hidden = !v.set.reverb; })), room,
      field('Steadier sound', 'For a device that crackles. Adds a little delay.', toggle('steady', 'Steadier sound')),
      field('Start with Ace Rig', 'Off, the mix only ever starts when you press Start. Started this way, your voice comes in quietly until you move its level.', toggle('with_rig', 'Start the mic mix with Ace Rig')));
    v.pick.inputs.fill(devices.inputs); v.pick.outputs.fill(devices.outputs);
    moded();
    heard(state);
    watch();
  }

  const shown = () => view && view.body.isConnected;

  /** The core says how it is going. */
  function heard(state) {
    last = state || OFF;
    if (!shown()) { view = null; return; }
    const v = view, was = v.state;
    v.state = last; v.moved = false;
    const s = v.state, on = s.phase === 'on';
    // The kit keeps a key's words in a layer of its own, once it has dressed it.
    ($('.btn-text', v.key) || v.key).textContent = s.phase === 'off' ? 'Start' : 'Stop';
    v.line.textContent = s.phase === 'moving' ? 'Waiting for the sound devices...'
      : on ? `${s.input} to ${s.output}${s.latency_ms == null ? '' : `, about ${Math.round(s.latency_ms)} ms, plus what the devices add themselves`}.${s.held_low == null ? '' : ` Held at ${s.held_low}% for now, because ${WHY[s.held_why] || WHY.output}. Move your voice's level to set it yourself.`}`
        : 'Off.';
    v.error.hidden = !s.error; v.error.firstChild.textContent = s.error;
    v.warn.hidden = !s.windows_listens;
    v.trouble.hidden = !s.duck_trouble;
    v.suggest();
    v.levels.hidden = !on;
    v.level((was.output_id || '') !== (s.output_id || '') || (s.held_why === 'howl' && was.held_low !== s.held_low));
    if (on && was.phase !== 'on') watch();
    // A device came or went.
    if (was.phase !== s.phase || was.input !== s.input || was.output !== s.output) {
      invoke('mic_mix_devices').then((d) => { if (view === v) { v.pick.inputs.fill(d.inputs); v.pick.outputs.fill(d.outputs); v.suggest(); } }).catch(() => {});
    }
  }

  // The levels are sent only while this says that somebody is looking.
  let timer = 0;
  async function watch() {
    clearTimeout(timer);
    if (!shown()) { view = null; return; }
    timer = setTimeout(watch, 2000);
    // A window that is closed to the tray does not count as hidden, so that is asked as well.
    if (view.state.phase !== 'on' || document.hidden) return;
    if ((await win.isVisible?.().catch(() => true)) !== false) invoke('mic_mix_watch').catch(() => {});
  }
  const share = (level) => Math.max(0, Math.min(1, (level + 60) / 60));
  function levels(l) {
    if (!shown() || document.hidden) return;
    const put = (m, part, text) => { m.fill.style.width = (part * 100).toFixed(1) + '%'; m.text.textContent = text; };
    const words = (v) => (v <= -60 ? 'silent' : Math.round(v) + ' dB');
    const { in: mic, down, out, duck } = view.meters;
    put(mic, share(l.in_rms), words(l.in_peak));
    mic.fill.parentNode.classList.toggle('high', l.in_peak > -3);
    put(down, Math.min(1, l.reduction / 24), Math.round(l.reduction) + ' dB');
    put(out, share(l.out_peak), words(l.out_peak));
    put(duck, Math.min(1, (l.duck || 0) / 24), Math.round(l.duck || 0) + ' dB');
  }
  listen('mic-mix', (e) => heard(e.payload));
  listen('mic-mix-settings', (e) => { if (shown()) view.take(e.payload); });
  listen('mic-meter', (e) => levels(e.payload));
  return { section, heard, levels };
})();
