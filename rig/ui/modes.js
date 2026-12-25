// The gaming modes: what each does, in words, and the controls to change that. Used by the tray
// panel and by the Gaming page.
const POWER_WORDS = { efficiency: 'best power efficiency', balanced: 'balanced power', performance: 'best performance' };

/** What a mode does, as short parts. */
function modeSays(m, wsl = true) {
  return [
    m.power ? POWER_WORDS[m.power] : null,
    m.game_mode ? 'Game Mode on' : null,
    m.keep_awake ? 'PC kept awake' : null,
    m.hold_wallpaper ? 'live wallpaper held still' : null,
    m.brightness != null ? `screens at ${m.brightness}%` : null,
    !wsl ? null : m.wsl === 'pause' ? 'WSL paused' : m.wsl === 'profile' ? `WSL limited to the ${m.profile} profile` : null,
  ].filter(Boolean);
}
const sentence = (parts) => { const t = parts.join(', '); return t ? t[0].toUpperCase() + t.slice(1) + '.' : 'Nothing yet.'; };

/** Pausing WSL is offered in this version. */
const canPause = () => !!snap?.wsl_can_pause;
/** What a pause does, said before anyone agrees to one. */
const PAUSE_COSTS = 'Everything in it stops where it is and goes on when you resume. That frees processor time, not memory. Connections and tunnels through WSL stop answering meanwhile: downloads, SSH sessions and builds that use the network may fail. Jobs on a schedule still start. A service that is stopped or restarted while paused is ended without saving.';

/** The controls for one mode. `save` gets the changed copy. `agree` asks before a mode may pause
 *  WSL, and answers true or false; the arrow keys pass over "Pause" on the way to something else.
 *  `wsl` is false without WSL, and 'later' for a mode that is not on: then nothing waits. */
function modeEditor(m, presets, wsl, save, agree) {
  const k = (name) => `edit-${m.id}-${name}`;
  const pick = (name, label, opts, value, take) => {
    const i = el('select', { 'data-ace': true, 'aria-label': `${label} in ${m.name}`, 'data-k': k(name) }, opts.map(([v, t]) => el('option', { value: v }, t)));
    i.value = value;
    i.onchange = async () => {
      const next = { ...m, ...take(i.value) };
      if (next.wsl === 'pause' && m.wsl !== 'pause' && !(await agree(next))) { i.value = value; return; }
      save(next);
    };
    return el('label', { class: 'mode-line' }, el('span', {}, label), i);
  };
  const flip = (name, label) => {
    const i = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': `${label} in ${m.name}`, 'data-k': k(name) });
    i.checked = !!m[name];
    i.onchange = () => save({ ...m, [name]: i.checked });
    return el('label', { class: 'mode-line' }, el('span', {}, label), i);
  };
  const profiles = (presets || []).map((p) => ['profile:' + p.name, `Limit to ${p.name} (${p.memory_gb} GB, ${p.processors} threads)`]);
  if (m.wsl === 'profile' && !profiles.some(([v]) => v === 'profile:' + m.profile)) profiles.push(['profile:' + m.profile, `${m.profile} (missing)`]);
  const levels = [100, 90, 80, 70, 60, 50, 40, 30, 20, 10, 0];
  if (m.brightness != null && !levels.includes(m.brightness)) levels.push(m.brightness);
  return el('div', { class: 'mode-edit', role: 'group', 'aria-label': `What ${m.name} does` },
    pick('power', 'Power mode', [['', 'Leave alone'], ['efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Best performance']], m.power, (power) => ({ power })),
    flip('game_mode', 'Game Mode'), flip('keep_awake', 'Keep awake'), flip('hold_wallpaper', 'Hold the live wallpaper still'),
    pick('brightness', 'Screen brightness', [['', 'Leave alone'], ...levels.map((n) => [String(n), n + '%'])], m.brightness == null ? '' : String(m.brightness), (v) => ({ brightness: v === '' ? null : Number(v) })),
    wsl ? pick('wsl', 'WSL', [['', 'Leave alone'], ...profiles, ...(canPause() ? [['pause', 'Pause']] : [])], m.wsl === 'profile' ? 'profile:' + m.profile : m.wsl, (v) => (v.startsWith('profile:') ? { wsl: 'profile', profile: v.slice(8) } : { wsl: v, profile: '' })) : null,
    wsl === true || m.wsl === 'pause' ? el('p', { class: 'muted' }, [wsl === true ? 'A change to WSL here waits until this mode is next turned on.' : '', m.wsl === 'pause' ? 'While WSL is paused, connections and tunnels through it do not answer.' : ''].join(' ').trim()) : null);
}
