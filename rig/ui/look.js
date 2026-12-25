// Turns the core's `panel_look` into colours the tray panel can be read in. Pure functions, so
// that rig/tests can try every accent colour. The values themselves come from panel.rs.
const PanelColours = (() => {
  const READABLE = 4.5;
  const rgb = (hex) => { const n = parseInt(hex.slice(1), 16); return [n >> 16 & 255, n >> 8 & 255, n & 255]; };
  const hex = (c) => '#' + c.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, '0')).join('');
  // `part` of a over b.
  const over = (a, b, part) => a.map((v, i) => v * part + b[i] * (1 - part));
  const lum = (c) => { const [r, g, b] = c.map((v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const contrast = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  const hue = ([r, g, b]) => {
    const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
    if (d < 6) return null;
    return (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) * 60;
  };
  const hsl = (h, s, l) => { const k = (n) => (n + h / 30) % 12, a = s * Math.min(l, 1 - l); return [0, 8, 4].map((n) => 255 * (l - a * Math.max(-1, Math.min(k(n) - 3, 9 - k(n), 1)))); };
  const WHITE = [255, 255, 255], BLACK = [0, 0, 0], DARK = [22, 23, 26];
  const PINK = { light: [163, 16, 127], dark: [255, 141, 230] };

  // The first of a row of colours that can be read on every one of these backgrounds.
  const first = (colours, backs) => colours.find((c) => backs.every((b) => contrast(c, b) >= READABLE));
  const range = (from, to, step) => Array.from({ length: Math.floor(Math.abs(to - from) / step + 0.001) + 1 }, (_, i) => from + Math.sign(to - from) * step * i);

  /** { theme, solid, vars } for a look, or no vars when the panel keeps the app's own theme. */
  function panel(look) {
    const shape = { '--panel-radius': (look?.radius ?? 8) + 'px' };
    if (!look?.matched || !/^#[0-9a-f]{6}$/i.test(look.colour)) return { theme: null, solid: 1, vars: shape };
    const base = rgb(look.colour), h = look.accent ? hue(base) : null;
    // Without the blur, what is behind shows sharply and disturbs the text.
    const least = look.solid >= 100 ? 1 : look.blur ? 0.55 : 0.9;
    for (const solid of [...range(Math.max(least, look.solid / 100), 1, 0.02), 1]) {
      // Whatever is behind the panel lies between black and white.
      const backs = [over(base, BLACK, solid), over(base, WHITE, solid)];
      const ink = first([WHITE, DARK, BLACK], backs);
      if (!ink) continue;
      const light = ink !== WHITE, anti = light ? WHITE : BLACK;
      const muted = first(range(0.72, 1, 0.04).map((k) => over(ink, base, k)), backs);
      const tone = (l) => (h == null ? hsl(0, 0, l) : hsl(h, 0.85, l));
      const own = look.accent ? range(light ? 0.3 : 0.82, light ? 0 : 1, 0.03).map(tone) : [light ? PINK.light : PINK.dark, ink];
      const text = first([...own, ink], backs);
      if (!muted || !text) continue;
      const accent = look.accent ? tone(light ? 0.34 : 0.74) : light ? [216, 31, 176] : [255, 79, 216];
      const line = (part) => `rgb(${ink.join(' ')} / ${part}%)`;
      return {
        theme: light ? 'light' : 'dark', solid,
        vars: {
          ...shape,
          '--panel': `rgb(${base.join(' ')} / ${Math.round(solid * 100)}%)`,
          '--panel-outline': line(look.outline ?? 14),
          '--bg': hex(base),
          // Raised and sunken parts move away from the ink, so text on them only gets clearer.
          '--bg-2': hex(over(anti, base, 0.08)), '--bg-3': hex(over(anti, base, 0.18)), '--below': hex(over(anti, base, 0.34)),
          '--ink': hex(ink), '--muted': hex(muted), '--accent': hex(accent), '--accent-text': hex(text),
          '--on-accent': hex(contrast(accent, WHITE) >= READABLE ? WHITE : BLACK), '--hairline': line(20),
        },
      };
    }
    return { theme: null, solid: 1, vars: shape };
  }
  return { panel, contrast, rgb, over, READABLE };
})();
if (typeof module === 'object') module.exports = PanelColours;
