// The gaming modes: what each does, in words, and the controls to change that. Used by the tray
// panel and by the Gaming page.
const POWER_WORDS = { efficiency: 'best power efficiency', balanced: 'balanced power', performance: 'best performance' };

/** What a mode does, as short parts. */
function modeSays(m, wsl = true) {
  return [
    m.power ? POWER_WORDS[m.power] : null,
    m.game_mode ? 'Windows Game Mode on' : null,
    m.keep_awake ? 'PC kept awake' : null,
    m.hold_wallpaper ? 'live wallpaper held still' : null,
    !wsl ? null : m.wsl === 'pause' ? 'WSL paused' : m.wsl === 'profile' ? `WSL limited to the ${m.profile} profile` : 'WSL left alone',
  ].filter(Boolean);
}
const sentence = (parts) => { const t = parts.join(', '); return t ? t[0].toUpperCase() + t.slice(1) + '.' : 'Nothing yet.'; };

/** The controls for one mode. `save` gets the changed copy. */
function modeEditor(m, presets, wsl, save) {
  const k = (name) => `edit-${m.id}-${name}`;
  const pick = (name, label, opts, value, take) => {
    const i = el('select', { 'data-ace': true, 'aria-label': `${label} in ${m.name}`, 'data-k': k(name) }, opts.map(([v, t]) => el('option', { value: v }, t)));
    i.value = value;
    i.onchange = () => save({ ...m, ...take(i.value) });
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
  return el('div', { class: 'mode-edit', role: 'group', 'aria-label': `What ${m.name} does` },
    pick('power', 'Power mode', [['', 'Leave alone'], ['efficiency', 'Best power efficiency'], ['balanced', 'Balanced'], ['performance', 'Best performance']], m.power, (power) => ({ power })),
    flip('game_mode', 'Windows Game Mode'), flip('keep_awake', 'Keep awake'), flip('hold_wallpaper', 'Hold the live wallpaper still'),
    wsl ? pick('wsl', 'WSL', [['', 'Leave alone'], ...profiles, ['pause', 'Pause']], m.wsl === 'profile' ? 'profile:' + m.profile : m.wsl, (v) => (v.startsWith('profile:') ? { wsl: 'profile', profile: v.slice(8) } : { wsl: v, profile: '' })) : null,
    wsl && m.wsl === 'pause' ? el('p', { class: 'muted' }, 'While WSL is paused, connections and tunnels through it do not answer.') : null);
}
