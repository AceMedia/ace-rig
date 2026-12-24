// Download buttons: show the current release's version and size, and point straight at its zip.
// Without this script the buttons still work: they go to the latest release page on GitHub.
(() => {
  const links = document.querySelectorAll('a[href$="/releases/latest"]'); if (!links.length) return;
  const show = d => links.forEach(a => {
    if (d.url) a.href = d.url;
    a.title = `Download Ace Redis Cache ${d.tag}`;
    const text = a.querySelector('.btn-text');
    if (!text || a.classList.contains('btn-small') || text.querySelector('.btn-meta')) return;
    const m = document.createElement('span'); m.className = 'btn-meta'; m.textContent = `${d.tag}  zip  ${d.size}`; text.append(m);
  });
  try { const c = JSON.parse(sessionStorage.getItem('arc-release')); if (c) return show(c); } catch (e) {}
  fetch('https://api.github.com/repos/AceMedia/Ace-Redis-Cache/releases/latest', { headers: { Accept: 'application/vnd.github+json' } })
    .then(r => r.ok ? r.json() : Promise.reject()).then(r => {
      const zip = (r.assets || []).find(a => a.name.endsWith('.zip'));
      const kb = zip ? zip.size / 1024 : 0;
      const d = { tag: r.tag_name, url: zip ? zip.browser_download_url : '', size: kb >= 1024 ? (kb / 1024).toFixed(1) + ' MB' : Math.round(kb) + ' KB' };
      try { sessionStorage.setItem('arc-release', JSON.stringify(d)); } catch (e) {}
      show(d);
    }).catch(() => {});
})();
