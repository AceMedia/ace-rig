// Other computers, watched over SSH (src-tauri/src/remote.rs): what one of them says, drawn as
// rows of bars, for the Computers page here and the dashboard's Computer tile (dash.js), and
// the Computers page itself.
const remoteUp = (s) => { const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return d ? `${d} d ${h} h` : h ? `${h} h ${m} min` : `${m} min`; };
function remoteMeter(label, share, text) {
  const part = Math.round(Math.max(0, Math.min(1, share || 0)) * 100);
  return el('div', { class: 'remote-meter' }, el('span', { class: 'pixel label' }, label),
    el('span', { class: 'bar' + (part >= 90 ? ' high' : ''), 'aria-hidden': 'true' }, el('i', { style: `width:${part}%` })), el('b', {}, text));
}
// One computer: its name and how long it has been up, then a row each for the processor,
// memory, disk and network. One that does not answer says why, in ssh's own words.
function remoteCard(r) {
  const head = el('div', { class: 'remote-head' }, el('span', { class: 'remote-dot' + (r.up ? ' up' : ''), 'aria-hidden': 'true' }), el('strong', {}, r.host),
    el('span', { class: 'muted' }, r.up ? `up ${remoteUp(r.uptime_s)}, load ${r.load.toFixed(2)}` : 'not answering'));
  if (!r.up) return el('section', { class: 'remote-host away', 'aria-label': r.host }, head, el('p', { class: 'why' }, r.note || 'Not reached.'));
  return el('section', { class: 'remote-host', 'aria-label': r.host }, head,
    remoteMeter('CPU', r.cpu, `${fmtPct(r.cpu)} of ${r.cores}`),
    remoteMeter('MEM', r.mem_used / r.mem_total, `${fmtGb(r.mem_used)} of ${fmtGb(r.mem_total, 0)}`),
    r.disk_total ? remoteMeter('DISK', r.disk_used / r.disk_total, `${fmtGb(r.disk_used, 0)} of ${fmtGb(r.disk_total, 0)}`) : null,
    el('div', { class: 'remote-meter net' }, el('span', { class: 'pixel label' }, 'NET'), el('b', {}, `${fmtRate(r.net_rx)} down, ${fmtRate(r.net_tx)} up`)));
}

// ---------- the Computers page of the main window ----------
let remoteSt = null, remoteHears = false;
function remoteDraw() {
  const st = remoteSt;
  const rows = st.known.map((h) => {
    const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': `Watch ${h}`, 'data-k': 'remote-' + h });
    on.checked = st.hosts.includes(h);
    on.onchange = async () => {
      const hosts = st.known.filter((k) => (k === h ? on.checked : st.hosts.includes(k)));
      try { remoteSt = await invoke('remote_set', { hosts }); } catch (e) { toast(e, true); }
      if (remoteSt.hosts.includes(h) !== on.checked && on.checked) toast('Twelve computers at most are watched.', true);
      if (tab === 'remote') redrawKeeping(page, remoteDraw);
    };
    return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, h)), el('label', {}, on));
  });
  page.replaceChildren(...[
    el('header', {}, el('div', {}, el('h1', {}, 'Computers'), el('p', {}, 'Other computers of yours, read over SSH.'))),
    el('div', { class: 'card' }, rows.length ? rows : el('p', { class: 'muted' }, 'No host is named in the file .ssh\\config in your user folder. Add one there, with a key that needs no password typed, and it can be watched from here.')),
    st.hosts.length ? el('h2', { class: 'group' }, 'Now') : null,
    st.hosts.length ? el('div', { class: 'remote-list', id: 'remote-now' }, st.readings.map(remoteCard)) : null,
    el('p', { class: 'muted' }, 'These are the hosts your SSH settings name. Ace Rig reaches a chosen one with your own keys, never asks for a password, and installs nothing there: it keeps one connection open and reads what the host says about itself every two seconds. It reads Linux hosts. Add a Computer tile on the Dashboard page to see one on the dashboard.')].filter(Boolean));
}
async function remotePage() {
  if (!remoteHears) {
    remoteHears = true;
    listen('remote', (e) => {
      if (tab !== 'remote' || !remoteSt) return;
      remoteSt.readings = e.payload;
      $('#remote-now')?.replaceChildren(...e.payload.map(remoteCard));
    });
  }
  try { remoteSt = await invoke('remote_state'); } catch (e) { toast(e, true); return; }
  redrawKeeping(page, remoteDraw);
}
