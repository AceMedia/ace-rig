// A pixel cross in place of the pointer, on devices with a real mouse. It changes shape over links, over the hero and on press.
// Text fields keep the system caret, touch devices and reduced-motion users keep their own cursor.
(() => {
  if (!matchMedia('(hover: hover) and (pointer: fine)').matches || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  const c = document.createElement('div'); c.className = 'cur'; c.setAttribute('aria-hidden', 'true'); c.innerHTML = '<i></i><i></i><i></i><i></i><b></b>';
  document.body.append(c); document.documentElement.classList.add('has-cur');
  let x = -100, y = -100, raf = 0;
  // Position with the separate `translate` property, so the hover spin (the `rotate` property) turns the cross on the spot.
  const place = () => { raf = 0; c.style.translate = `${x}px ${y}px`; };
  addEventListener('pointermove', e => {
    if (e.pointerType !== 'mouse') return; x = e.clientX; y = e.clientY; if (!raf) raf = requestAnimationFrame(place); c.style.opacity = '1';
    const t = e.target && e.target.closest ? e.target : null;
    const kind = !t ? '' : t.closest('input, textarea, select, [contenteditable]') ? 'text' : t.closest('a, button, summary, label, [role="button"], .day i') ? 'link' : t.closest('.hero') ? 'draw' : '';
    if (c.dataset.k !== kind) c.dataset.k = kind;
  }, { passive: true });
  addEventListener('pointerdown', () => c.classList.add('down'));
  addEventListener('pointerup', () => c.classList.remove('down'));
  document.documentElement.addEventListener('pointerleave', () => { c.style.opacity = '0'; });
})();
