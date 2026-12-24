// Ace Rig main window.
const win = T.window.getCurrentWindow();
const page = $('#page');
let snap = null;
let settings = null;
let tab = 'overview';
const open = new Set(); // metric cards showing their detail

function confirmBox(title, body, okLabel = 'OK', danger = false) {
  return new Promise((resolve) => {
    const done = (v) => { scrim.remove(); resolve(v); };
    const ok = key(okLabel, () => done(true), danger ? 'close' : '');
    const cancel = key('Cancel', () => done(false), 'btn-ghost');
    const scrim = el('div', { class: 'scrim', onkeydown: (e) => e.key === 'Escape' && done(false) },
      el('div', { class: 'modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
        el('h3', {}, title), el('p', {}, body), el('div', { class: 'actions' }, cassette(cancel, ok))));
    document.body.append(scrim);
    cancel.focus();
  });
}

// A dialog with text fields. Resolves to { id: value } or null when cancelled.
function formBox(title, body, fields, okLabel = 'OK') {
  return new Promise((resolve) => {
    const inputs = {};
    const done = (v) => { scrim.remove(); resolve(v); };
    const submit = () => done(Object.fromEntries(Object.entries(inputs).map(([id, i]) => [id, i.value.trim()])));
    const rows = fields.map((f) => {
      const i = inputs[f.id] = el('input', { type: f.number ? 'number' : 'text', 'data-ace': true, value: f.value ?? '', 'aria-label': f.label, spellcheck: 'false' });
      if (f.number) { i.min = 1; i.max = 16384; }
      i.onkeydown = (e) => { if (e.key === 'Enter') submit(); };
      return el('label', { class: 'form-row' }, el('span', {}, f.label), i, f.help ? el('small', {}, f.help) : null);
    });
    const cancel = key('Cancel', () => done(null), 'btn-ghost');
    const scrim = el('div', { class: 'scrim', onkeydown: (e) => e.key === 'Escape' && done(null) },
      el('div', { class: 'modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
        el('h3', {}, title), el('p', {}, body), rows, el('div', { class: 'actions' }, cassette(cancel, key(okLabel, submit)))));
    document.body.append(scrim);
    Object.values(inputs)[0]?.focus();
  });
}

// A dialog that offers a few actions. Resolves to the chosen id or null.
function chooseBox(title, body, choices) {
  return new Promise((resolve) => {
    const done = (v) => { scrim.remove(); resolve(v); };
    const cancel = key('Cancel', () => done(null), 'btn-ghost');
    const scrim = el('div', { class: 'scrim', onkeydown: (e) => e.key === 'Escape' && done(null) },
      el('div', { class: 'modal', role: 'dialog', 'aria-modal': 'true', 'aria-label': title },
        el('h3', {}, title), el('p', {}, body),
        el('div', { class: 'choices' }, choices.map((ch) => el('button', { type: 'button', class: 'settings-link', onclick: () => done(ch.id) }, el('span', {}, ch.label), el('small', {}, ch.help)))),
        el('div', { class: 'actions' }, cassette(cancel))));
    document.body.append(scrim);
    cancel.focus();
  });
}

function showDistroJob(job) {
  const box = $('#distro-job');
  if (!box) return;
  box.hidden = !job;
  if (!job) return;
  box.dataset.status = job.status;
  box.replaceChildren(
    el('b', {}, job.status === 'running' ? job.what + '...' : job.status === 'done' ? 'Done' : job.what + ' failed'),
    el('span', { class: 'muted' }, job.status === 'running' ? 'This can take several minutes for a large distro. You can keep using Ace Rig.' : job.message));
}

function stamp() {
  const d = new Date(), p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`;
}

async function distroTool(tool, d) {
  try {
    const def = await invoke('distro_defaults');
    if (tool === 'menu') {
      tool = await chooseBox(`Tools for ${d.name}`, `Disk now ${d.disk_bytes ? fmtGb(d.disk_bytes) : 'unknown'}${d.path ? ', stored in ' + d.path : ''}.`, [
        { id: 'export', label: 'Back up', help: 'Save to a file. The distro keeps running.' },
        { id: 'clone', label: 'Clone', help: 'A second copy under a new name.' },
        { id: 'move', label: 'Move', help: 'Put its disk in another folder. Shuts down WSL.' },
        { id: 'resize', label: 'Resize', help: 'Change how large its disk may grow. Shuts down WSL.' }]);
      if (!tool) return;
    }
    if (tool === 'export') {
      const v = await formBox(`Back up ${d.name}`, 'End the name in .tar to back up while the distro runs. A .vhdx copy of the disk only works when WSL is shut down.', [
        { id: 'file', label: 'Backup file', value: `${def.backup_dir}\\${d.name}-${stamp()}.tar` }], 'Back up');
      if (v) await invoke('distro_export', { name: d.name, file: v.file });
    } else if (tool === 'import') {
      const v = await formBox('Import a backup', 'Makes a new distro from a .tar or .vhdx backup. A .vhdx file is copied into the folder.', [
        { id: 'file', label: 'Backup file', value: def.backup_dir + '\\' },
        { id: 'name', label: 'Name for the new distro', value: '' },
        { id: 'folder', label: 'Folder for its disk', value: def.install_dir + '\\', help: 'Leave as it is to use a folder named after the distro.' }], 'Import');
      if (v) await invoke('distro_import', { name: v.name, file: v.file, folder: v.folder.endsWith('\\') ? v.folder + v.name : v.folder });
    } else if (tool === 'clone') {
      const v = await formBox(`Clone ${d.name}`, `Needs free space for a second copy, about ${d.disk_bytes ? fmtGb(d.disk_bytes) : 'the size of the distro'}, plus the same again while it works.`, [
        { id: 'name', label: 'Name for the copy', value: d.name + '-copy' },
        { id: 'folder', label: 'Folder for its disk', value: def.install_dir + '\\', help: 'Leave as it is to use a folder named after the copy.' }], 'Clone');
      if (v) await invoke('distro_clone', { name: d.name, newName: v.name, folder: v.folder.endsWith('\\') ? v.folder + v.name : v.folder });
    } else if (tool === 'move') {
      const v = await formBox(`Move ${d.name}`, `All of WSL will be shut down, and everything running in every distro ends. ` + runningList() + ` The disk then moves to the folder below, and the distros that were running start again.`, [
        { id: 'folder', label: 'New folder', value: `${def.install_dir}\\${d.name}` }], 'Shut down and move');
      if (v) await invoke('distro_move', { name: d.name, folder: v.folder });
    } else if (tool === 'resize') {
      const v = await formBox(`Resize ${d.name}`, `All of WSL will be shut down, and everything running in every distro ends. ` + runningList() + ` The distros that were running start again afterwards. The size is the most its disk may grow to, not the space it takes now. Making it smaller than what is in use fails and changes nothing.`, [
        { id: 'size', label: 'Largest size in GB', value: 1024, number: true }], 'Shut down and resize');
      if (v) await invoke('distro_resize', { name: d.name, sizeGb: Number(v.size) });
    }
  } catch (e) { toast(e, true); }
}

function runningList() {
  const r = (snap?.distros || []).filter((d) => d.state === 'Running').map((d) => d.name);
  return r.length ? 'Running now: ' + r.join(', ') + '.' : 'No distro is running.';
}
async function shutdown() {
  if (settings.confirm_shutdown && !(await confirmBox('Shut down WSL?', 'Everything running inside WSL will be stopped.\n' + runningList(), 'Shut down', true))) return;
  act(invoke('wsl_shutdown'), 'WSL shut down');
}
async function restart() {
  if (!(await confirmBox('Restart WSL?', 'Everything running inside WSL will be stopped, then WSL starts again with the saved settings.\n' + runningList(), 'Restart', true))) return;
  act(invoke('wsl_restart'), 'WSL restarting');
}

// ---------- pages ----------
const pages = {
  overview() {
    const head = el('header', {},
      el('div', {}, el('h1', {}, 'Overview'), el('p', { id: 'ov-line' }, '')),
      el('div', { class: 'actions', id: 'ov-actions' }));
    const pending = el('div', { class: 'banner hidden', id: 'ov-pending' },
      el('span', {}, 'WSL settings have changed since it started. They apply after a restart.'),
      key('Restart WSL', restart));
    const cards = Object.entries(METRICS).map(([id, m]) => el('section', {
      class: 'card metric', tabindex: '0', role: 'button', 'aria-expanded': String(open.has(id)), 'data-metric': id,
      onclick: (e) => { if (!e.target.closest('.detail')) toggleMetric(id); },
      onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggleMetric(id); } },
    },
      el('div', {},
        el('div', { class: 'pixel label' }, m.title),
        el('div', { class: 'big' }, el('span', { 'data-big': '' }, '--'), ' ', el('small', { 'data-unit': '' })),
        el('div', { class: 'sub', 'data-sub': '' }),
        el('div', { class: 'legend' }, m.solo ? el('span', {}, el('i', { class: 'w' }), 'Whole PC') : [el('span', {}, el('i', { class: 'w' }), 'WSL'), el('span', {}, el('i', {}), 'Whole PC')])),
      el('canvas', { 'aria-label': m.title + ' history' }),
      el('div', { class: 'detail' + (open.has(id) ? '' : ' hidden'), 'data-detail': '' })));
    page.replaceChildren(head, pending, ...cards);
  },

  async specs() {
    const body = el('div', { class: 'spec-grid' }, el('p', { class: 'muted' }, 'Reading this PC...'));
    let text = '';
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Specs'), el('p', {}, 'What this PC is made of. Nothing here identifies the machine, so it is safe to share.')),
        el('div', { class: 'actions' }, key('Copy as text', () => text && act(navigator.clipboard.writeText(text), 'Specs copied')))),
      body);
    let d;
    try { d = await invoke('get_specs'); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); return; }
    if (tab !== 'specs') return;
    const gb = (b, dp = 0) => (b / GB).toFixed(dp) + ' GB';
    const list = (v) => (Array.isArray(v) ? v : v ? [v] : []);
    const groups = [
      ['System', [[[d.system.maker, d.system.model].filter(Boolean).join(' '), d.os.name + ' ' + d.os.arch, 'Version ' + d.os.version]]],
      ['Processor', list(d.cpu).map((c) => [c.name, `${c.cores} cores, ${c.threads} threads`, c.mhz ? (c.mhz / 1000).toFixed(1) + ' GHz base' : ''])],
      ['Graphics', list(d.gpu).map((g) => [g.name, g.vendor, g.width ? `${g.width} x ${g.height} at ${g.hz} Hz` : 'No display attached', 'Driver ' + g.driver])],
      ['Memory', [[gb(d.memory.total, 1) + ' installed', list(d.memory.sticks).length + ' modules'], ...list(d.memory.sticks).map((m) => [gb(m.size) + (m.mhz ? ' at ' + m.mhz + ' MHz' : ''), [m.maker, m.part].filter(Boolean).join(' ')])]],
      ['Drives', list(d.drives).map((v) => [v.name, [gb(v.size), v.kind !== 'Unspecified' ? v.kind : '', v.bus].filter(Boolean).join(', '), 'Health: ' + v.health])],
      ['Motherboard', [[[d.board.maker, d.board.model].filter(Boolean).join(' '), 'BIOS ' + d.board.bios]]],
    ];
    text = groups.map(([t, items]) => t + '\n' + items.map((i) => '  ' + i.filter(Boolean).join(' | ')).join('\n')).join('\n');
    body.replaceChildren(...groups.map(([t, items]) => el('section', { class: 'card' }, el('h3', {}, t),
      items.map((i) => { const [first, ...rest] = i.filter(Boolean); return el('div', { class: 'item' }, el('b', {}, first || 'Unknown'), rest.map((r) => el('span', {}, r))); }))));
  },

  async power() {
    const body = el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading power plans...'));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Power'), el('p', {}, 'The Windows power plan decides how hard the processor is allowed to work. Switching takes effect at once and can be switched back here.'))),
      body);
    const show = (plans) => body.replaceChildren(...(plans.length ? plans.map((p) => el('div', { class: 'plan' },
      el('div', {}, el('b', {}, p.name), p.active ? [' ', el('span', { class: 'pill on' }, 'ACTIVE')] : null),
      p.active ? null : key('Switch to this', async () => { try { show(await invoke('set_power_plan', { guid: p.guid })); toast(p.name + ' is now active'); } catch (e) { toast(e, true); } }, 'btn-ghost')))
      : [el('p', { class: 'muted' }, 'Windows reported no power plans.')]));
    try { const plans = await invoke('get_power_plans'); if (tab === 'power') show(plans); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  async switches() {
    const body = el('div', {}, el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading Windows settings...')));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Quick switches'), el('p', {}, 'The Windows settings you flip most, in one place. Each switch shows what Windows has now; the Settings keys open the page for things Windows only lets you change there.'))),
      body);
    const show = (board) => { if (tab === 'switches') body.replaceChildren(...switchRows(board, show, false, () => go('taskbar'))); };
    try { show(await invoke('get_switches')); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  async taskbar() {
    const body = el('div', { id: 'taskbar-body' }, el('div', { class: 'card' }, el('p', { class: 'muted' }, 'Reading the taskbar...')));
    const reset = async () => {
      if (!(await confirmBox('Put everything back?', 'The taskbar goes back to how Windows draws it, where it was before Ace Rig moved it. Your choices on this page are cleared.', 'Put everything back'))) return;
      try { drawTaskbar(await invoke('taskbar_reset')); toast('The taskbar is back to Windows\' own'); } catch (e) { toast(e, true); }
    };
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Taskbar'), el('p', {}, 'Where the Windows taskbar sits, when it shows and how it looks. Changes apply at once.')),
        el('div', { class: 'actions' }, key('Put everything back', reset, 'btn-ghost'))),
      body);
    try { drawTaskbar(await invoke('taskbar_state')); } catch (e) { body.replaceChildren(el('p', { class: 'muted' }, String(e))); }
  },

  distros() {
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Distros'), el('p', {}, 'Every Linux distribution registered with WSL on this PC.'))),
      el('div', { class: 'card' }, el('table', {},
        el('thead', {}, el('tr', {}, el('th', {}, 'Name'), el('th', {}, 'State'), el('th', {}, 'WSL'), el('th', { class: 'r' }, 'Disk'), el('th', {}, ''))),
        el('tbody', { id: 'distro-rows' }))),
      el('div', { class: 'card distro-job', id: 'distro-job', hidden: true }),
      el('div', { class: 'toolbar', style: 'margin-top:12px' }, cassette(key('Import a backup', () => distroTool('import'), 'btn-ghost'))),
      el('p', { class: 'muted', style: 'margin-top:12px' }, 'Back up saves a distro to a file while it keeps running. Clone makes a second copy under a new name. Move and Resize shut down all of WSL while they work, then start again the distros that were running. Nothing here deletes a distro.'));
    invoke('distro_job').then(showDistroJob).catch(() => {});
  },

  limits() {
    const totalGb = Math.round((snap?.host_mem_total || 16 * GB) / GB);
    const cores = snap?.cores || 4;
    const mem = Math.round(snap?.limit_mem_gb || Math.max(1, totalGb / 2));
    const cpu = snap?.limit_cpus || cores;
    const memIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: Math.max(2, totalGb - 2), value: Math.min(mem, totalGb - 2), 'aria-label': 'Memory limit in GB' });
    const cpuIn = el('input', { type: 'range', 'data-ace': true, min: 1, max: cores, value: Math.min(cpu, cores), 'aria-label': 'Processor limit' });
    const memOut = el('b'), cpuOut = el('b');
    const show = () => { memOut.textContent = memIn.value + ' GB'; cpuOut.textContent = cpuIn.value + ' threads'; };
    memIn.oninput = cpuIn.oninput = show; show();
    const apply = async (m, c) => {
      let r;
      try { r = await invoke('set_limits_live', { memoryGb: Number(m), processors: Number(c) }); } catch (e) { toast(e, true); return; }
      memIn.value = m; cpuIn.value = c; show();
      liveOut.textContent = r.message;
      if (r.running && /restart is needed/.test(r.message)) {
        if (await confirmBox('Limit applied', r.message + '\nRestart WSL now for the rest? ' + runningList(), 'Restart now', true)) act(invoke('wsl_restart'), 'WSL restarting');
      } else toast(r.message);
    };
    const liveOut = el('p', { class: 'muted', role: 'status' }, 'Processors and a soft memory cap change at once while WSL runs. Going above what WSL started with, and the hard memory limit, need a restart.');
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Limits'), el('p', {}, 'How much of this PC WSL may use.'))),
      el('div', { class: 'card' },
        el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Memory'), memOut), memIn,
        el('p', { class: 'muted' }, `This PC has ${totalGb} GB. Leave some for Windows and whatever else you run.`),
        el('div', { style: 'height:14px' }),
        el('div', { class: 'slider-head' }, el('span', { class: 'pixel muted' }, 'Processors'), cpuOut), cpuIn,
        el('div', { class: 'actions', style: 'margin-top:14px' }, key('Apply', () => apply(memIn.value, cpuIn.value))), liveOut),
      el('h2', { class: 'group' }, 'Presets'),
      el('div', { class: 'card' }, el('div', { class: 'actions' }, cassette(
        (settings.presets || []).map((p) => key(`${p.name}  ${p.memory_gb} GB / ${p.processors}`, () => apply(p.memory_gb, p.processors), 'btn-ghost'))))));
  },

  async wslconfig() {
    const entries = await invoke('read_wslconfig');
    const current = (s, k) => entries.find((e) => e.section.toLowerCase() === s.toLowerCase() && e.key.toLowerCase() === k.toLowerCase())?.value ?? '';
    const changes = new Map();
    const saveBtn = key('Save changes', save); saveBtn.disabled = true;
    const note = (s, k, v, was, tag) => {
      if (v === was) changes.delete(s + '.' + k); else changes.set(s + '.' + k, { section: s, key: k, value: v === '' ? null : v });
      tag.textContent = changes.has(s + '.' + k) ? 'Changed, not saved' : '';
      saveBtn.disabled = !changes.size;
    };
    async function save() {
      if (!(await act(invoke('write_wslconfig', { changes: [...changes.values()] }), 'Saved to .wslconfig'))) return;
      if (snap?.wsl_running && (await confirmBox('Saved', 'These settings apply when WSL next starts.\nRestart WSL now? ' + runningList(), 'Restart now', true))) act(invoke('wsl_restart'), 'WSL restarting');
      go('wslconfig');
    }
    const groups = WSLCONFIG.flatMap((g) => [el('h2', { class: 'group' }, g.group), el('div', { class: 'card' }, g.items.map((it) => {
      const was = current(it.s, it.k);
      const tag = el('div', { class: 'changed' });
      let input;
      if (it.type === 'bool' || it.type === 'select') {
        const opts = it.type === 'bool' ? ['true', 'false'] : it.options;
        input = el('select', { 'data-ace': true, 'aria-label': it.label }, el('option', { value: '' }, `Default (${it.def})`), opts.map((o) => el('option', { value: o }, o)));
        input.value = opts.find((o) => o.toLowerCase() === was.toLowerCase()) ?? '';
        if (was && input.value === '') { input.append(el('option', { value: was }, was)); input.value = was; }
      } else {
        input = el('input', { type: 'text', 'data-ace': true, value: was, placeholder: it.def ? 'Default: ' + it.def : 'Not set', 'aria-label': it.label, spellcheck: 'false' });
      }
      input.oninput = input.onchange = () => {
        const v = input.value.trim();
        const bad = (it.type === 'number' && v && !/^-?\d+$/.test(v)) || (it.type === 'size' && v && !/^\d+(\.\d+)?\s*(GB|MB|KB|TB)?$/i.test(v));
        input.style.borderColor = bad ? 'var(--bad)' : '';
        if (bad) { tag.textContent = it.type === 'number' ? 'Needs a whole number' : 'Needs a size such as 8GB'; changes.delete(it.s + '.' + it.k); saveBtn.disabled = !changes.size; }
        else note(it.s, it.k, v, was, tag);
      };
      return el('div', { class: 'field' },
        el('div', {}, el('div', { class: 'name' }, it.label, el('code', {}, `[${it.s}] ${it.k}`)), el('div', { class: 'help' }, it.help), tag),
        input);
    }))]);
    const known = new Set(WSLCONFIG.flatMap((g) => g.items.map((i) => (i.s + '.' + i.k).toLowerCase())));
    const other = entries.filter((e) => !known.has((e.section + '.' + e.key).toLowerCase()));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'WSL settings'), el('p', {}, 'Global settings in .wslconfig. Only the lines you change are rewritten; comments and other keys stay.')), el('div', { class: 'actions' }, saveBtn)),
      ...groups,
      ...(other.length ? [el('h2', { class: 'group' }, 'Other keys in the file'), el('div', { class: 'card' }, other.map((e) => el('div', { class: 'field' }, el('div', { class: 'name' }, e.key, el('code', {}, `[${e.section}]`)), el('div', { class: 'mono' }, e.value))))] : []));
  },

  rules() {
    const s = settings;
    s.presets = s.presets || []; s.rules = s.rules || [];
    const save = () => act(invoke('save_settings', { settings: s }));
    const redraw = () => { save(); pages.rules(); };
    const text = (obj, prop, label, width) => {
      const i = el('input', { type: 'text', 'data-ace': true, value: obj[prop] ?? '', 'aria-label': label, placeholder: label, spellcheck: 'false' });
      i.onchange = () => { obj[prop] = i.value.trim(); redraw(); };
      return el('div', { class: 'cell', style: `flex:${width}` }, i);
    };
    const num = (obj, prop, label, max) => {
      const i = el('input', { type: 'number', 'data-ace': true, min: 1, max, value: obj[prop], 'aria-label': label });
      i.onchange = () => { obj[prop] = Math.min(max, Math.max(1, Math.round(Number(i.value) || 1))); redraw(); };
      return el('div', { class: 'cell', style: 'flex:1' }, i);
    };
    const pick = (obj, prop, label, opts, width) => {
      const i = el('select', { 'data-ace': true, 'aria-label': label }, opts.map(([v, t]) => el('option', { value: v }, t)));
      i.value = obj[prop];
      i.onchange = () => { obj[prop] = i.value; redraw(); };
      return el('div', { class: 'cell', style: `flex:${width}` }, i);
    };
    const remove = (list, i, what) => key('Remove', () => { list.splice(i, 1); redraw(); }, 'btn-ghost');
    const totalGb = Math.round((snap?.host_mem_total || 16 * GB) / GB), cores = snap?.cores || 4;
    const watch = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Watch for these programs' });
    watch.checked = !!s.game_watch; watch.onchange = () => { s.game_watch = watch.checked; save(); };
    const head = (...names) => el('div', { class: 'row-edit head' }, names.map(([n, w]) => el('div', { class: 'cell pixel muted', style: `flex:${w}` }, n)), el('div', { class: 'cell end' }));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Profiles and rules'), el('p', {}, 'Named limits, and what happens to WSL when a program such as a game starts.'))),
      el('h2', { class: 'group' }, 'Profiles'),
      el('div', { class: 'card' },
        head(['Name', 3], ['Memory, GB', 1], ['Threads', 1]),
        s.presets.map((p, i) => el('div', { class: 'row-edit' }, text(p, 'name', 'Profile name', 3), num(p, 'memory_gb', 'Memory in GB', totalGb), num(p, 'processors', 'Threads', cores), el('div', { class: 'cell end' }, remove(s.presets, i)))),
        el('div', { class: 'actions', style: 'margin-top:10px' }, key('Add a profile', () => { s.presets.push({ name: 'New profile', memory_gb: Math.min(8, totalGb), processors: Math.max(1, Math.round(cores / 2)) }); redraw(); })),
        el('p', { class: 'muted' }, 'Profiles appear as the preset keys in the tray menu and on the Limits page.')),
      el('h2', { class: 'group' }, 'Rules'),
      el('div', { class: 'card' },
        el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, 'Watch for these programs'), el('div', { class: 'help' }, 'When one starts while WSL is running, do what its rule says. Whatever a rule changes is put back when the program closes.')), el('label', {}, watch)),
        head(['Program', 3], ['When it starts', 4], ['Profile', 2], ['On', 1]),
        s.rules.map((r, i) => {
          const on = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Rule enabled' });
          on.checked = !!r.enabled; on.onchange = () => { r.enabled = on.checked; save(); };
          if (r.action === 'live' && !s.presets.some((p) => p.name === r.profile)) r.profile = s.presets[0]?.name || '';
          return el('div', { class: 'row-edit' },
            text(r, 'process', 'Program name, for example vodka', 3),
            pick(r, 'action', 'What to do', [['ask', 'Ask what to do'], ['live', 'Apply a profile, no restart'], ['shutdown', 'Shut WSL down'], ['none', 'Do nothing']], 4),
            r.action === 'live' ? pick(r, 'profile', 'Profile', s.presets.map((p) => [p.name, p.name]), 2) : el('div', { class: 'cell muted', style: 'flex:2' }, ''),
            el('div', { class: 'cell', style: 'flex:1' }, el('label', {}, on)),
            el('div', { class: 'cell end' }, remove(s.rules, i)));
        }),
        el('div', { class: 'actions', style: 'margin-top:10px' }, key('Add a rule', () => { s.rules.push({ process: '', action: 'ask', profile: s.presets[0]?.name || '', enabled: true }); redraw(); })),
        el('p', { class: 'muted' }, 'A program is named as Task Manager shows it, with or without .exe. Applying a profile without a restart takes WSL processors offline and caps its memory; it cannot raise WSL above what it started with.')));
  },

  options() {    const s = settings;
    const save = () => act(invoke('save_settings', { settings: s }));
    const sw = (prop, label, help) => {
      const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label });
      input.checked = !!s[prop];
      input.onchange = () => { s[prop] = input.checked; save(); };
      return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('label', {}, input));
    };
    const sel = (prop, label, help, opts, num) => {
      const input = el('select', { 'data-ace': true, 'aria-label': label }, opts.map(([v, t]) => el('option', { value: v }, t)));
      input.value = String(s[prop]);
      input.onchange = () => { s[prop] = num ? Number(input.value) : input.value; save(); if (prop === 'theme') applyTheme(s.theme); };
      return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), input);
    };
    const markFile = { spliced: 'spliced', combined: 'combined', acemedia: 'acemedia', host: 'host' };
    const mark = (name, tint) => {
      const url = `url(marks/${markFile[name] || 'spliced'}.png)`;
      return el('span', { class: 'mark-prev', style: /^#[0-9a-f]{6}$/i.test(tint) ? `background:${tint};-webkit-mask-image:${url};mask-image:${url}` : `background-image:${url}` });
    };
    const tiles = (prop, label, help, opts, extra) => {
      const row = el('div', { class: 'tiles', role: 'radiogroup', 'aria-label': label }, opts.map(([v, t, preview]) =>
        el('button', { type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(String(s[prop]) === v), onclick: () => { s[prop] = v; save(); if (prop === 'theme') applyTheme(s.theme); if (prop === 'backdrop') Backdrop.set(v); pages.options(); } }, preview, el('span', {}, t))), extra);
      return el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), row);
    };
    const known = ['', '#eeeef0', '#ff4fd8', '#f39510', '#3a86ff', '#4ade80', '#ffc23d'];
    const picker = el('input', { type: 'color', value: /^#[0-9a-f]{6}$/i.test(s.tray_tint) ? s.tray_tint : '#ff4fd8', 'aria-label': 'Custom mark colour' });
    picker.onchange = () => { s.tray_tint = picker.value; save(); pages.options(); };
    const custom = el('label', { class: 'tile', 'aria-checked': String(!known.includes(s.tray_tint)) }, picker, el('span', {}, 'Custom'));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'Options'), el('p', {}, 'How Ace Rig itself looks and behaves.'))),
      el('h2', { class: 'group' }, 'Appearance'),
      el('div', { class: 'card' },
        tiles('theme', 'Theme', 'Follow Windows, or always dark or light.', [['system', 'Follow Windows', el('span', { class: 'swatch theme-system' })], ['dark', 'Dark', el('span', { class: 'swatch theme-dark' })], ['light', 'Light', el('span', { class: 'swatch theme-light' })]]),
        tiles('backdrop', 'Background', 'A moving scene behind the pages, in the theme\'s colours. Starfield, Code rain and Load pulse speed up as the PC works harder. Still if Windows is set to reduce motion.', [['none', 'None', el('span', { class: 'swatch backdrop-prev' })], ...Backdrop.names().map(([v, t]) => [v, t, Backdrop.preview(v)])])),
      el('h2', { class: 'group' }, 'Desktop wallpaper'),
      el('div', { class: 'card' }, (() => {
        const wp = s.wallpaper || (s.wallpaper = { kind: 'none', scene: '', video: '', playlist: [], rotate_mins: 10, pause_fullscreen: true, pause_battery: true });
        const on = (kind, scene) => wp.kind === kind && (kind !== 'scene' || wp.scene === scene);
        const pick = (kind, scene) => { s.wallpaper = { ...wp, kind, scene: scene || wp.scene }; save(); pages.options(); };
        const tile = (kind, scene, label, preview) => el('button', { type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(on(kind, scene)), onclick: () => pick(kind, scene) }, preview, el('span', {}, label));
        const path = el('input', { type: 'text', 'data-ace': true, value: wp.video || '', placeholder: 'D:\\Videos\\loop.mp4', 'aria-label': 'Video file', spellcheck: 'false' });
        const useVideo = () => { if (!path.value.trim()) { toast('Type the full path of a video file first.', true); return; } s.wallpaper = { ...wp, kind: 'video', video: path.value.trim() }; save(); pages.options(); };
        path.onkeydown = (e) => { if (e.key === 'Enter') useVideo(); };
        return [
          el('div', { class: 'field stack' },
            el('div', {}, el('div', { class: 'name' }, 'Live wallpaper'), el('div', { class: 'help' }, 'A moving scene or a video behind your desktop icons, on the main screen. None puts the normal Windows wallpaper back, and so does quitting Ace Rig.')),
            el('div', { class: 'tiles', role: 'radiogroup', 'aria-label': 'Live wallpaper' },
              tile('none', '', 'None', el('span', { class: 'swatch backdrop-prev' })),
              Backdrop.names().map(([v, t]) => tile('scene', v, t, Backdrop.preview(v))),
              wp.video ? tile('video', '', 'Video', el('span', { class: 'swatch backdrop-prev video-prev' }, '▶')) : null,
              (wp.playlist || []).length ? tile('playlist', '', 'Playlist', el('span', { class: 'swatch backdrop-prev video-prev' }, '↻')) : null)),
          el('div', { class: 'field stack' },
            el('div', {}, el('div', { class: 'name' }, 'Video file'), el('div', { class: 'help' }, 'The full path of an .mp4, .webm, .mkv, .mov or .m4v file. It plays muted, on a loop, filling the screen.')),
            el('div', { class: 'row-input' }, path, cassette(key('Use this video', useVideo, 'btn-ghost')))),
          (() => {
            const list = el('textarea', { 'data-ace': true, rows: '4', 'aria-label': 'Playlist', spellcheck: 'false', placeholder: 'grid\nrain\nD:\\Videos\\loop.mp4' });
            list.value = (wp.playlist || []).join('\n');
            const mins = el('select', { 'data-ace': true, 'aria-label': 'Minutes each' }, [1, 5, 10, 30, 60].map((m) => el('option', { value: m }, m === 60 ? '1 hour each' : `${m} min each`)));
            mins.value = String(wp.rotate_mins || 10);
            const usePlaylist = () => {
              const entries = list.value.split('\n').map((x) => x.trim()).filter(Boolean);
              if (!entries.length) { toast('Add at least one scene name or video path, one per line.', true); return; }
              s.wallpaper = { ...wp, kind: 'playlist', playlist: entries, rotate_mins: Number(mins.value) }; save(); pages.options();
            };
            return el('div', { class: 'field stack' },
              el('div', {}, el('div', { class: 'name' }, 'Playlist'), el('div', { class: 'help' }, 'One per line, shown in turn: a scene name (' + Backdrop.names().map(([v]) => v).join(', ') + ') or the full path of a video.')),
              list,
              el('div', { class: 'row-input' }, mins, cassette(key('Use this playlist', usePlaylist, 'btn-ghost'))));
          })(),
          (() => {
            const rule = (prop, label, help) => {
              const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label });
              input.checked = wp[prop] !== false;
              input.onchange = () => { s.wallpaper = { ...s.wallpaper, [prop]: input.checked }; save(); };
              return el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('label', {}, input));
            };
            return [
              rule('pause_fullscreen', 'Pause for full-screen apps', 'Holds the wallpaper still while a game or other full-screen app is in front, so it costs nothing while you play.'),
              rule('pause_battery', 'Pause on battery', 'Holds the wallpaper still while the PC runs on its battery.'),
            ];
          })(),
        ];
      })()),
      el('h2', { class: 'group' }, 'Tray'),
      el('div', { class: 'card' },
        el('div', { class: 'field stack' },
          el('div', {}, el('div', { class: 'name' }, 'How it looks'), el('div', { class: 'help' }, 'The mark is shown in the tray, on the taskbar button and in the window corner.' + (s.glitch ? ' It glitches briefly now and then.' : ''))),
          el('div', { class: 'tray-preview' + (s.glitch ? ' live' : ''), 'aria-hidden': 'true' },
            s.show_cpu_icon ? el('span', { class: 'mini-chart' }) : null, s.show_mem_icon ? el('span', { class: 'mini-chart b' }) : null,
            mark(s.tray_icon, s.tray_tint), el('span', { class: 'clock' }, new Date().toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })))),
        tiles('tray_icon', 'Mark', 'Which Ace mark to use. Changes at once.', [['spliced', 'Spliced A'], ['combined', 'Combined glitch A'], ['acemedia', 'Ace Media A'], ['host', 'Host pixel A']].map(([v, t]) => [v, t, mark(v, s.tray_tint)])),
        tiles('tray_tint', 'Mark colour', 'Keep the mark\'s own colours or recolour it.', [['', 'Its own'], ['#eeeef0', 'White'], ['#ff4fd8', 'Pink'], ['#f39510', 'Orange'], ['#3a86ff', 'Blue'], ['#4ade80', 'Green'], ['#ffc23d', 'Gold']].map(([v, t]) => [v, t, v ? el('span', { class: 'colour', style: `background:${v}` }) : mark(s.tray_icon, '')]), custom),
        sw('show_cpu_icon', 'CPU chart icon', 'A tray icon charting WSL\'s share of the PC\'s processor. Click it for detail.'),
        sw('show_mem_icon', 'Memory chart icon', 'A tray icon charting WSL\'s share of the PC\'s memory. Click it for detail.'),
        sw('glitch', 'Glitch when WSL is busy', 'The tray glyph glitches while WSL starts, stops or works hard.'),
        sel('glitch_cpu_percent', 'Busy means', 'WSL processor use, as a share of the whole PC, that counts as busy.', [['2', '2% or more'], ['5', '5% or more'], ['10', '10% or more'], ['25', '25% or more']], true),
        sel('sample_ms', 'Refresh every', 'How often usage is measured. Faster uses slightly more processor.', [['500', 'Half a second'], ['1000', '1 second'], ['2000', '2 seconds'], ['5000', '5 seconds']], true)),
      el('h2', { class: 'group' }, 'Behaviour'),
      el('div', { class: 'card' },
        sw('close_to_tray', 'Close button keeps Ace Rig in the tray', 'Off: the close button quits Ace Rig.'),
        sw('confirm_shutdown', 'Ask before shutting WSL down', 'Shows what is running first.'),
        sw('hover_open', 'Open the tray menu on hover', 'Resting the pointer on a tray icon opens the menu. Off: it opens on a click only.'),
        sw('match_taskbar', 'Tray menu matches the taskbar', 'The tray menu takes the taskbar\'s colour. Off: it uses the Ace Rig theme.'),
        sw('run_hooks', 'Run Ace WSL hooks', 'Stop the keep-alive programs and run the after-restore commands set up for the original Ace WSL script.')));
  },

  about() {
    const version = el('p', {}, 'Ace Rig');
    T.app.getVersion().then((v) => { version.textContent = 'Ace Rig ' + v; }).catch(() => {});
    const status = el('p', { class: 'muted' }, 'Updates come from the releases on GitHub. Nothing is checked until you ask.');
    const actions = el('div', { class: 'actions', style: 'margin-top:10px' });
    const install = async (v) => {
      if (!(await confirmBox('Install version ' + v + '?', 'Ace Rig closes while the installer runs, then starts again. WSL is left alone.', 'Install'))) return;
      status.textContent = 'Downloading version ' + v + '…';
      try { await invoke('update_install'); } catch (e) { status.textContent = String(e); }
    };
    const check = async () => {
      status.textContent = 'Checking…';
      let u;
      try { u = await invoke('update_check'); } catch (e) { status.textContent = String(e); return; }
      if (!u.available) status.textContent = 'Ace Rig ' + u.current + ' is the latest version.';
      else if (!u.can_install) status.textContent = 'Version ' + u.available + ' is out. This build cannot install updates by itself: get the installer from github.com/AceMedia/ace-rig/releases.';
      else {
        status.textContent = 'Version ' + u.available + ' is available.';
        actions.replaceChildren(key('Install ' + u.available, () => install(u.available)), key('Check again', check, 'btn-ghost'));
      }
    };
    actions.append(key('Check for updates', check, 'btn-ghost'));
    page.replaceChildren(
      el('header', {}, el('div', {}, el('h1', {}, 'About'), version)),
      el('div', { class: 'card' }, el('h3', {}, 'Updates'), status, actions),
      el('div', { class: 'card' },
        el('p', {}, 'A tray power tool for the Windows Subsystem for Linux, by Ace Media. Free software under the GNU General Public License, version 3 or later.'),
        el('p', { class: 'muted', style: 'margin-top:10px' }, 'This is an early build. Port forwarding, snapshots, USB devices and boot media are planned and not in this build. The tray glyph is a stand-in until the real artwork is added as glyph.png.')),
      el('div', { class: 'card' }, el('div', { class: 'actions' }, key('Quit Ace Rig', () => invoke('quit'), 'btn-ghost'))));
  },
};

// ---------- Taskbar page ----------
const taskbarSend = taskbarSender((s) => drawTaskbar(s));

// A row of tiles to pick one from. One tab stop; the arrow keys move and choose.
function pickTiles(k, label, help, opts, value, pick, disabled) {
  const at = Math.max(0, opts.findIndex(([v]) => v === value));
  const tiles = opts.map(([v, t, preview], i) => el('button', {
    type: 'button', class: 'tile', role: 'radio', 'aria-checked': String(v === value), tabindex: i === at ? 0 : -1, disabled: !!disabled, 'data-k': `${k}-${v}`,
    onclick: () => pick(v),
    onkeydown: (e) => {
      const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!step) return;
      e.preventDefault();
      const next = tiles[(i + step + tiles.length) % tiles.length];
      next.focus(); next.click();
    },
  }, preview, el('span', {}, t)));
  return el('div', { class: 'field stack' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), el('div', { class: 'tiles', role: 'radiogroup', 'aria-label': label }, tiles));
}

// The taskbar on a small screen, as the choices would have it.
function taskbarPreview(edge, hide, c) {
  const size = Math.round((c.thickness || 48) * 0.3), dock = c.look.shape === 'dock';
  const icon = Math.max(7, Math.min(size - 6, 20));
  const place = { windows: 'center', start: 'flex-start', center: 'center', end: 'flex-end' }[c.align];
  const vars = `--size:${size}px;--icon:${icon}px;--gap:${dock ? Math.round(c.look.gap * 0.6) : 0}px;--radius:${dock ? Math.round(c.look.radius * 0.6) : 0}px;--grow:${c.look.magnify / 100};--strength:${c.look.opacity ?? 88}%;--place:${place}`;
  return el('div', { class: 'bar-prev' + (hide ? ' hides' : ''), 'data-edge': edge, 'data-shape': c.look.shape, style: vars, 'aria-hidden': 'true' },
    el('div', { class: 'bar-prev-win' }), el('div', { class: 'bar-prev-bar' }, el('div', { class: 'bar-prev-icons' }, Array.from({ length: 6 }, () => el('i')))));
}

function drawTaskbar(s) {
  const body = $('#taskbar-body');
  // While a change is on its way, its reply is the state to show.
  if (tab !== 'taskbar' || !body || taskbarSend.waiting()) return;
  // Redrawing under a slider being dragged would drop it, so wait until it is let go.
  if ($('input[type="range"]:active', body)) { addEventListener('pointerup', () => setTimeout(() => drawTaskbar(s), 50), { once: true }); return; }
  const c = structuredClone(s.config), look = c.look, on = s.status.state === 'on', side = onSide(s.edge);
  const plain = { thickness: 0, align: 'windows', look: { shape: 'bar', gap: 0, radius: 0, magnify: 100, opacity: null } };
  const prev = el('div', {});
  const preview = () => prev.replaceChildren(taskbarPreview(s.edge, s.hide, on ? c : plain));
  const field = (label, help, control) => el('div', { class: 'field' }, el('div', {}, el('div', { class: 'name' }, label), el('div', { class: 'help' }, help)), control);
  const toggle = (k, label, help, checked, set, disabled) => {
    const input = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': label, 'data-k': k, disabled: !!disabled });
    input.checked = checked; input.onchange = () => set(input.checked);
    return field(label, help, el('label', {}, input));
  };
  const slider = (k, label, help, min, max, step, value, words, change, disabled) => {
    const out = el('b');
    const input = el('input', { type: 'range', 'data-ace': true, min, max, step, 'aria-label': label, 'data-k': k, disabled: !!disabled });
    input.value = value;
    const show = () => { out.textContent = words(Number(input.value)); input.setAttribute('aria-valuetext', out.textContent); };
    input.oninput = () => { show(); change(Number(input.value)); preview(); };
    input.onchange = () => { show(); taskbarSend.send(change(Number(input.value)), true); };
    show();
    return field(label, help, el('div', { class: 'slide' }, out, input));
  };
  const time = (none) => (v) => (!v ? none : v < 1000 ? v + ' ms' : (v / 1000).toFixed(2).replace(/\.?0+$/, '') + ' s');
  const st = s.status.state, turnOn = () => taskbarSend.send({ hook: true });
  const pill = el('span', { class: 'pill ' + ({ on: 'on', tripped: 'bad' }[st] || '') }, st.toUpperCase());
  const note = st === 'tripped' ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, 'The guard turned this off. ' + s.status.reason + ' It stays off until you turn it on again.'), key('Turn it on again', turnOn))
    : st === 'unsupported' ? el('div', { class: 'banner', role: 'status' }, el('span', {}, 'This cannot be used on this PC. ' + s.status.reason + ' Position and hiding still work.'))
      : st === 'off' && s.error ? el('div', { class: 'banner bad', role: 'status' }, el('span', {}, 'It could not be started. ' + s.error)) : null;
  const master = el('input', { type: 'checkbox', 'data-ace': 'switch', role: 'switch', 'aria-label': 'Change the taskbar from inside Explorer', 'data-k': 'hook', disabled: st === 'unsupported' });
  master.checked = on; master.onchange = () => taskbarSend.send({ hook: master.checked });
  const mini = (cls, style) => el('span', { class: 'swatch bar-swatch ' + cls, style }, el('i'));
  const off = !on;

  const scroll = page.scrollTop;
  redrawKeeping(body, () => body.replaceChildren(
    prev,
    el('h2', { class: 'group' }, 'Position and hiding'),
    el('div', { class: 'card' },
      pickTiles('edge', 'Position', 'Moves the taskbar at once.', EDGES.map(([v, t]) => [v, t, mini('at-' + v)]), s.edge, (v) => taskbarSend.send({ edge: v })),
      toggle('hide', 'Hide the taskbar', 'The taskbar goes off the screen, so windows maximise into all of it. Touch the edge with the pointer to bring the taskbar back over them. It returns when Ace Rig quits and hides again when Ace Rig starts.', s.hide, (v) => taskbarSend.send({ hide: v })),
      slider('reveal', 'Wait before showing', 'How long the pointer rests on the edge before a hidden taskbar comes back.', 0, 2000, 10, s.reveal_ms, time('At once'), (v) => ({ reveal_ms: v })),
      slider('linger', 'Stay for', 'How long the taskbar stays after the pointer leaves it.', 0, 5000, 50, s.linger_ms, time('Leave at once'), (v) => ({ linger_ms: v })),
      slider('slide', 'Slide speed', 'How long the taskbar takes to slide in or out. Lower is faster.', 0, 600, 10, s.slide_ms, time('No animation'), (v) => ({ slide_ms: v }))),
    el('h2', { class: 'group' }, 'Inside Explorer'),
    el('div', { class: 'card' },
      el('div', { class: 'field' },
        el('div', {}, el('div', { class: 'name' }, 'Change the taskbar from inside Explorer ', pill), el('div', { class: 'help' }, 'Size, alignment and the dock look need this. Windows does not allow them from outside, so Ace Rig loads a small library into Explorer, the program that draws the taskbar. A fault there could restart the taskbar. If that happens, a guard turns this off.')),
        el('label', {}, master)),
      note),
    el('h2', { class: 'group' }, 'Size, alignment and look'),
    el('div', { class: 'card' + (off ? ' waiting' : '') },
      off ? el('p', { class: 'muted needs' }, 'These work once "Change the taskbar from inside Explorer" is on.') : null,
      pickTiles('preset', 'Ready-made look', 'Sets size, alignment and look together. Slim keeps your alignment. Change anything below to make it your own.', [
        ['windows', 'Windows', mini('at-bottom')], ['dock', 'Mac-style dock', mini('at-bottom dock')], ['slim', 'Slim', mini('at-bottom slim')]], s.preset, (v) => taskbarSend.send({ preset: v }), off),
      slider('size', side ? 'Width' : 'Height', `In pixels at 100% scaling. All the way down keeps Windows' own size. The sides and the top or bottom each remember theirs.`, 31, 400, 1, c.thickness || 31, (v) => (v < 32 ? 'Windows\' own' : v + ' px'), (v) => { c.thickness = v < 32 ? 0 : v; return { thickness: c.thickness }; }, off),
      toggle('drag', 'Drag the edge to resize', 'Drag the taskbar\'s inner edge to make it larger or smaller.', c.drag_resize, (v) => taskbarSend.send({ drag_resize: v }), off),
      toggle('context', 'Ace Rig menu on right-click', 'A right-click on an empty part of the taskbar opens Ace Rig\'s menu. Task Manager and the Windows taskbar settings are in it too.', c.context_menu, (v) => taskbarSend.send({ context_menu: v }), off),
      pickTiles('align', 'Alignment', `Where the icons sit ${side ? 'down' : 'along'} the taskbar. The first choice keeps Windows' own alignment.`, alignNames(s.edge).map(([v, t]) => [v, t, mini(`at-${s.edge} align-${v}`)]), c.align, (v) => taskbarSend.send({ align: v }), off),
      pickTiles('shape', 'Shape', 'A bar fills the edge. A dock floats clear of it, only as long as its icons need.', [['bar', 'Bar', mini('at-' + s.edge)], ['dock', 'Dock', mini(`at-${s.edge} dock`)]], look.shape, (v) => taskbarSend.send({ shape: v }), off),
      look.shape === 'dock' ? [
        slider('gap', 'Gap', 'The space between the dock and the screen edge.', 0, 40, 1, look.gap, (v) => v + ' px', (v) => { look.gap = v; return { gap: v }; }, off),
        slider('radius', 'Corner radius', 'How round the dock\'s corners are.', 0, 40, 1, look.radius, (v) => v + ' px', (v) => { look.radius = v; return { radius: v }; }, off)] : null,
      slider('magnify', 'Icon growth', 'How large an icon grows under the pointer.', 100, 200, 5, look.magnify, (v) => (v === 100 ? 'Off' : v + '%'), (v) => { look.magnify = v; return { magnify: v }; }, off),
      toggle('own-bg', 'Windows\' own background', 'Off: choose how strong the background is.', look.opacity == null, (v) => taskbarSend.send({ opacity: v ? null : 80 }), off),
      look.opacity == null ? null : slider('opacity', 'Background strength', '0% is clear, 100% is solid.', 0, 100, 5, look.opacity, (v) => v + '%', (v) => { look.opacity = v; return { opacity: v }; }, off))));
  preview();
  page.scrollTop = scroll;
}

function toggleMetric(id) {
  open.has(id) ? open.delete(id) : open.add(id);
  const card = $(`[data-metric="${id}"]`);
  if (!card) return;
  card.setAttribute('aria-expanded', String(open.has(id)));
  $('[data-detail]', card).classList.toggle('hidden', !open.has(id));
  render();
}

const kv = (v, k) => el('div', { class: 'kv' }, el('b', {}, v), el('span', {}, k));
function detail(id, s) {
  const peak = (get) => Math.max(...history.map(get));
  if (id === 'cpu') return [
    kv(fmtPct(s.wsl_cpu), 'WSL now'), kv(fmtPct(peak((h) => h.wsl_cpu)), 'WSL peak, last ' + history.length + ' samples'),
    kv(fmtPct(s.host_cpu), 'Whole PC now'), kv(s.limit_cpus ? s.limit_cpus + ' of ' + s.cores : 'All ' + s.cores, 'Threads WSL may use')];
  if (id === 'mem') return [
    kv(fmtGb(s.wsl_mem), 'WSL now'), kv(fmtGb(peak((h) => h.wsl_mem)), 'WSL peak'),
    kv(s.limit_mem_gb ? s.limit_mem_gb + ' GB' : 'Half of RAM (default)', 'Limit'),
    kv(fmtGb(s.host_mem_total - s.host_mem_used), 'Free on the PC')];
  if (id === 'gpu') return [kv(fmtPct(s.gpu_load), 'Busiest 3D engine'), kv(fmtGb(s.gpu_mem), 'Dedicated memory in use'), kv('All vendors', 'From Windows counters, no driver'), kv('See Specs', 'For the cards fitted')];
  if (id === 'disk') return s.distros.length ? s.distros.map((d) => el('div', { class: 'kv' },
    el('b', {}, fmtGb(d.disk_bytes)), el('span', {}, d.name),
    el('div', { class: 'bar' }, el('i', { style: `width:${s.wsl_disk ? (d.disk_bytes / s.wsl_disk) * 100 : 0}%` })))) : [kv('None', 'No distros found')];
  return [
    kv(fmtRate(s.wsl_net_rx), 'WSL download'), kv(fmtRate(s.wsl_net_tx), 'WSL upload'),
    kv(fmtRate(s.host_net_rx), 'PC download'), kv(fmtRate(s.host_net_tx), 'PC upload')];
}

function render() {
  if (!snap) return;
  const s = snap;
  const st = $('#tb-state');
  st.firstElementChild.className = 'dot' + (s.active ? ' busy' : s.wsl_running ? ' on' : '');
  // The wordmark glitches in the same short bursts as the tray and taskbar mark.
  if (s.glitch && settings.glitch) {
    document.body.classList.add('glitching');
    clearTimeout(render.glitchTimer);
    render.glitchTimer = setTimeout(() => document.body.classList.remove('glitching'), 1100);
  }
  const stats = $('#tb-stats');
  if (!stats.childElementCount) {
    for (const id of ['cpu', 'mem', 'gpu']) stats.append(el('button', { class: 'chip', 'data-chip': id, type: 'button', title: 'Open Overview', onclick: () => $('[data-tab="overview"]').click() },
      el('span', { class: 'pixel' }, id.toUpperCase()), el('b'), el('i', { class: 'bar' }, el('i'))));
    stats.append(el('button', { class: 'chip warn', 'data-chip': 'pending', type: 'button', title: 'WSL is still running with its earlier limits', onclick: () => $('[data-tab="limits"]').click() }, 'Restart to apply'));
  }
  const chip = (id, text, frac, show = true) => {
    const c = $(`[data-chip="${id}"]`, stats);
    c.hidden = !show;
    if (text != null) { c.children[1].textContent = text; c.children[2].firstElementChild.style.width = Math.round(Math.min(1, Math.max(0, frac)) * 100) + '%'; }
  };
  chip('cpu', fmtPct(s.wsl_cpu), s.wsl_cpu);
  chip('mem', fmtGb(s.wsl_mem), s.wsl_mem / ((s.limit_mem_gb ? s.limit_mem_gb * GB : s.host_mem_total) || 1));
  chip('gpu', fmtPct(s.gpu_load), s.gpu_load, !!s.gpu_seen);
  chip('pending', null, 0, !!s.config_pending);
  st.lastElementChild.textContent = s.wsl_running ? `WSL running, ${fmtGb(s.wsl_mem)}` : 'WSL stopped';

  if (tab === 'overview') {
    $('#ov-line').textContent = s.wsl_running
      ? `WSL is running ${s.distros.filter((d) => d.state === 'Running').length} of ${s.distros.length} distros.`
      : `WSL is stopped. ${s.distros.length} distros registered.`;
    const a = $('#ov-actions');
    const want = s.wsl_running ? 'run' : 'stop';
    if (a.dataset.mode !== want) {
      a.dataset.mode = want;
      a.replaceChildren(cassette(s.wsl_running ? [key('Restart', restart, 'btn-ghost'), key('Shut down WSL', shutdown, 'close')] : [key('Start WSL', () => act(invoke('wsl_start'), 'Starting WSL'))]));
    }
    $('#ov-pending').classList.toggle('hidden', !s.config_pending);
    for (const [id, m] of Object.entries(METRICS)) {
      const card = $(`[data-metric="${id}"]`);
      card.classList.toggle('hidden', !!m.seen && !m.seen(s));
      if (m.seen && !m.seen(s)) continue;
      $('[data-big]', card).textContent = m.big(s);
      $('[data-unit]', card).textContent = typeof m.unit === 'function' ? m.unit(s) : m.unit;
      $('[data-sub]', card).textContent = m.sub(s);
      drawChart($('canvas', card), id);
      if (open.has(id)) $('[data-detail]', card).replaceChildren(...detail(id, s));
    }
  } else if (tab === 'distros') {
    const rows = $('#distro-rows');
    const sig = JSON.stringify(s.distros);
    if (rows.dataset.sig !== sig) {
      rows.dataset.sig = sig;
      rows.replaceChildren(...(s.distros.length ? s.distros.map((d) => {
        const on = d.state === 'Running';
        return el('tr', {},
          el('td', {}, el('b', {}, d.name), d.is_default ? [' ', el('span', { class: 'pill def' }, 'DEFAULT')] : null),
          el('td', {}, el('span', { class: 'pill' + (on ? ' on' : '') }, d.state.toUpperCase())),
          el('td', {}, d.version),
          el('td', { class: 'r' }, d.disk_bytes ? fmtGb(d.disk_bytes) : 'unknown'),
          el('td', {}, el('div', { class: 'actions' }, cassette(
            key('Shell', () => act(invoke('distro_shell', { name: d.name })), 'btn-ghost'),
            on ? key('Stop', async () => { if (await confirmBox(`Stop ${d.name}?`, 'Everything running in this distro will be stopped.', 'Stop', true)) act(invoke('distro_terminate', { name: d.name }), d.name + ' stopped'); }, 'btn-ghost')
               : key('Start', () => act(invoke('distro_start', { name: d.name }), 'Starting ' + d.name), 'btn-ghost'),
            key('Tools', () => distroTool('menu', d), 'btn-ghost'),
            d.is_default ? null : key('Make default', () => act(invoke('distro_set_default', { name: d.name }), d.name + ' is now the default'), 'btn-ghost')))));
      }) : [el('tr', {}, el('td', { colspan: 5, class: 'muted' }, 'No distros are registered with WSL.'))]));
    }
  }
}

async function go(name) {
  tab = pages[name] ? name : 'overview';
  $$('.nav button').forEach((b) => (b.dataset.tab === tab ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current')));
  await pages[tab]();
  page.scrollTop = 0;
  render();
}

(async function init() {
  $('#brand').append(wordmark());
  $('#win-min').onclick = () => win.minimize();
  $('#win-max').onclick = () => win.toggleMaximize();
  $('#win-close').onclick = () => invoke('close_main');
  $$('.nav button').forEach((b) => (b.onclick = () => go(b.dataset.tab)));
  settings = await invoke('get_settings');
  applyTheme(settings.theme);
  Backdrop.set(settings.backdrop);
  matchMedia('(prefers-color-scheme: light)').addEventListener('change', () => applyTheme(settings.theme));
  snap = await invoke('get_snapshot');
  if (snap.cores) pushSnap(snap);
  await go('overview');
  listen('snapshot', (e) => { snap = e.payload; Backdrop.setLoad(snap.host_cpu / 100); pushSnap(snap); render(); });
  listen('settings', (e) => { const was = settings?.backdrop; settings = e.payload; applyTheme(settings.theme); if (was !== settings.backdrop) Backdrop.set(settings.backdrop); });
  listen('goto', (e) => go(e.payload));
  listen('taskbar', (e) => drawTaskbar(e.payload));
listen('wallpaper-error', (e) => toast(e.payload, true));
// A test hook: shows a scene without saving it as the setting.
listen('backdrop', (e) => Backdrop.set(e.payload));
listen('distro-job', (e) => { showDistroJob(e.payload); if (e.payload && e.payload.status !== 'running') toast(e.payload.message, e.payload.status === 'failed'); });
  addEventListener('resize', render);
})();
