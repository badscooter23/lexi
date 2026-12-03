// Lexi Code (docs/coding-app-design.md, step C1): tasks for coding agents —
// one agent, in a folder of its own or reading one of yours — with live
// steps, the answer, Stop and Continue; the agents and their setup.

const { invoke, Channel } = window.__TAURI__.core;
const api = (method, path, body) => invoke('api', { method, path, body: body ?? null });
const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const md = (text) => window.DOMPurify.sanitize(window.marked.parse(text || ''));
const shq = (s) => (/^[\w./~#:@=-]+$/.test(s) ? s : `'${String(s).replace(/'/g, `'\\''`)}'`);

// --- the command line for each action (the ">_" in a button's hover help) --
const CLI_COMMANDS = {
  'agents-list': () => 'lexi agents list',
  'agent-set': (el) => `lexi agents set ${el?.dataset.agent || 'NAME'} --model MODEL --set NAME=VALUE`,
  'agent-setup': (el) => `lexi agents show ${el?.dataset.agent || 'NAME'}`,
  'task-run': () => {
    const where = document.querySelector('input[name="where"]:checked')?.value;
    const folder = $('folder').value.trim();
    return `lexi agents run ${$('agent').value || 'AGENT'} ${shq($('prompt').value.trim() || 'PROMPT')}${where === 'read' ? ` --folder ${shq(folder || 'PATH')}` : ''}`;
  },
  'task-continue': () => `lexi agents tasks continue --task ${current?.id || 'ID'} ${shq($('more')?.value.trim() || 'PROMPT')}`,
  'task-rm': () => `lexi agents tasks rm ${current?.id || 'ID'}`,
  'trust': () => `lexi agents trust ${shq($('folder').value.trim() || 'PATH')}`,
};

// --- the message area, and hover help -------------------------------------
const recentMessages = [];
function setStatus(text, tone = 'muted') {
  const el = $('status');
  el.textContent = text;
  el.dataset.tone = tone;
  if (tone !== 'busy') recentMessages.unshift({ text, tone, at: new Date().toLocaleTimeString() });
  recentMessages.length = Math.min(recentMessages.length, 30);
}
$('status').addEventListener('click', () => {
  const body = recentMessages.length
    ? `<ul style="padding-left:18px;margin:0;">${recentMessages.map((m) => `<li><span class="muted">${esc(m.at)}</span> ${esc(m.text)}</li>`).join('')}</ul>`
    : '<p class="muted">Nothing yet.</p>';
  openDialog({ title: 'Recent messages', body, okLabel: 'Close', cancel: false });
});

const tipEl = $('tip');
document.addEventListener('mouseover', (e) => {
  const el = e.target.closest('[data-tip]');
  if (!el) { tipEl.hidden = true; return; }
  const cmd = el.dataset.cmd && el.dataset.cmd !== 'none' && CLI_COMMANDS[el.dataset.cmd];
  tipEl.innerHTML = `${esc(el.dataset.tip)}${cmd ? `<span class="cli">&gt;_ ${esc(cmd(el))}</span>` : ''}`;
  tipEl.hidden = false;
  const r = el.getBoundingClientRect();
  const w = tipEl.offsetWidth;
  tipEl.style.left = `${Math.max(8, Math.min(window.innerWidth - w - 8, r.left))}px`;
  tipEl.style.top = `${r.bottom + 6 + tipEl.offsetHeight > window.innerHeight ? r.top - tipEl.offsetHeight - 6 : r.bottom + 6}px`;
});

// --- dialogs (never window.confirm) ---------------------------------------
function openDialog({ title, body, okLabel = 'OK', danger = false, cancel = true, cancelLabel = 'Cancel', onOk, onOpen }) {
  return new Promise((resolve) => {
    const dlg = document.createElement('dialog');
    dlg.innerHTML = `<form method="dialog">
      <div class="d-head"><h3></h3><button type="button" class="link-btn d-x" aria-label="Close">✕</button></div>
      <div class="d-body"></div><div class="d-error"></div>
      <div class="d-actions">${cancel ? `<button type="button" class="btn d-cancel">${cancelLabel}</button>` : ''}<button type="submit" class="btn ${danger ? 'btn-danger' : 'btn-primary'} d-ok"></button></div>
    </form>`;
    dlg.querySelector('h3').textContent = title;
    dlg.querySelector('.d-ok').textContent = okLabel;
    const bodyEl = dlg.querySelector('.d-body');
    if (typeof body === 'string') bodyEl.innerHTML = body; else if (body) bodyEl.appendChild(body);
    let result = null;
    const close = (v) => { result = v; dlg.close(); };
    dlg.addEventListener('close', () => { dlg.remove(); resolve(result); });
    dlg.querySelector('.d-x').addEventListener('click', () => close(null));
    dlg.querySelector('.d-cancel')?.addEventListener('click', () => close(null));
    dlg.querySelector('form').addEventListener('submit', async (e) => {
      e.preventDefault();
      try { close(onOk ? await onOk(dlg) : true); } catch (err) { dlg.querySelector('.d-error').textContent = err.message || String(err); }
    });
    document.body.appendChild(dlg);
    dlg.showModal();
    if (onOpen) onOpen(dlg);
  });
}
const confirmDialog = (title, text, okLabel, danger = false) => openDialog({ title, body: `<p>${esc(text)}</p>`, okLabel, danger });

// --- agents ---------------------------------------------------------------
let AGENTS = null;
let DRIVERS = null;
async function loadAgents(fresh) {
  if (AGENTS && !fresh) return AGENTS;
  AGENTS = await api('GET', '/api/agents');
  return AGENTS;
}
const ready = (a) => a.installed && a.signed_in !== false;
function fillAgentPicker() {
  const sel = $('agent');
  const was = sel.value;
  sel.innerHTML = (AGENTS || []).map((a) => `<option value="${esc(a.name)}">${esc(a.name)}${ready(a) ? '' : a.installed ? ' (not signed in)' : ' (not installed)'}</option>`).join('');
  const firstReady = (AGENTS || []).find(ready);
  sel.value = was && AGENTS.some((a) => a.name === was) ? was : (firstReady || AGENTS[0] || {}).name || '';
  noteAgent();
}
function noteAgent() {
  const a = (AGENTS || []).find((x) => x.name === $('agent').value);
  $('agentNote').innerHTML = !a ? '' : ready(a)
    ? `${esc(a.title)} ${esc(a.version || '')}${a.model ? ` · ${esc(a.model)}` : ''} · ${a.billing === 'signin' ? 'its own sign-in' : `billed to ${esc(a.billing)}`}`
    : `<span class="warn-text">${a.installed ? 'Not signed in' : 'Not installed'}</span> — <button type="button" class="link-btn" data-act="setup" data-agent="${esc(a.name)}" data-cmd="agent-setup" data-tip="How to install it and sign in">Set up…</button>`;
}
$('agent').addEventListener('change', noteAgent);
$('agentNote').addEventListener('click', (e) => { const b = e.target.closest('[data-act="setup"]'); if (b) setupAgent(b.dataset.agent); });

async function showAgents() {
  const body = document.createElement('div');
  body.innerHTML = '<p class="muted">Checking the agents…</p>';
  const render = () => {
    body.innerHTML = `<table class="data"><thead><tr><th>Agent</th><th>Driver</th><th>Installed</th><th>Signed in</th><th>Model</th><th>Billed to</th><th></th></tr></thead><tbody>${
      AGENTS.map((a) => `<tr>
        <td>${esc(a.title)}<div class="muted" style="font-size:0.78rem;">${esc(a.name)}</div></td>
        <td>${esc(a.driver)} <span class="muted">(${esc(a.kind)})</span></td>
        <td>${a.installed ? esc(a.version || '✓') : '<span class="warn-text">Not installed</span>'}</td>
        <td>${a.signed_in === true ? '✓' : a.signed_in === false ? '<span class="warn-text">No</span>' : '—'}</td>
        <td>${esc(a.model || '—')}</td>
        <td>${a.billing === 'signin' ? 'its sign-in' : esc(a.billing)}</td>
        <td style="white-space:nowrap;">${ready(a) ? '' : `<button type="button" class="link-btn" data-act="setup" data-agent="${esc(a.name)}" data-cmd="agent-setup" data-tip="How to install it and sign in">Set up…</button> `}<button type="button" class="link-btn" data-act="edit" data-agent="${esc(a.name)}" data-cmd="agent-set" data-tip="Its model, settings and billing">Edit…</button></td>
      </tr>`).join('')}</tbody></table>
      <p class="hint">Each agent runs the command you installed, signed in your own way: your runs count against that account, unless an agent is billed to one of Lexi's keys.</p>`;
  };
  body.addEventListener('click', async (e) => {
    const b = e.target.closest('button[data-act]');
    if (!b) return;
    if (b.dataset.act === 'setup') await setupAgent(b.dataset.agent);
    if (b.dataset.act === 'edit' && await editAgent(b.dataset.agent)) render();
  });
  const dlg = openDialog({ title: 'Agents', body, okLabel: 'Check again', cancelLabel: 'Close', onOk: async () => {
    body.innerHTML = '<p class="muted">Checking the agents…</p>';
    await loadAgents(true); render(); fillAgentPicker();
    throw new Error(''); // stay open
  } });
  await loadAgents(true).catch((err) => { body.innerHTML = `<p class="error">${esc(err)}</p>`; });
  if (AGENTS) { render(); fillAgentPicker(); }
  await dlg;
}

async function setupAgent(name) {
  const a = (AGENTS || []).find((x) => x.name === name);
  if (!a) return;
  const steps = ((a.setup || {}).steps || []).map((s) => `<li>${esc(s)}</li>`).join('');
  const signin = a.setup && a.setup.signin
    ? `<p>Sign in, in a terminal:</p><div class="row" style="margin-top:0;"><code style="flex:1;">${esc(a.setup.signin)}</code><button type="button" class="btn" data-copy="${esc(a.setup.signin)}" data-cmd="none" data-tip="Copy the command">Copy</button></div>` : '';
  const body = document.createElement('div');
  body.innerHTML = `<p>${esc(a.title)} ${a.installed ? `${esc(a.version || '')} is installed${a.signed_in === false ? ', but not signed in' : ''}.` : "isn't installed."}</p><ol>${steps}</ol>${signin}`;
  body.addEventListener('click', async (e) => {
    const b = e.target.closest('[data-copy]');
    if (b) { await navigator.clipboard.writeText(b.dataset.copy); setStatus('Copied the command.', 'success'); }
  });
  await openDialog({ title: `Set up ${a.title}`, body, okLabel: 'Close', cancel: false });
}

async function editAgent(name) {
  const a = AGENTS.find((x) => x.name === name);
  DRIVERS = DRIVERS || await api('GET', '/api/drivers');
  const d = DRIVERS.find((x) => x.name === a.driver) || { settings: {} };
  const models = [...new Set([...(a.models || []), ...(a.model ? [a.model] : [])])];
  const settingRows = Object.entries(d.settings || {}).map(([k, spec]) => {
    const v = (a.settings || {})[k];
    const input = spec.enum
      ? `<select data-setting="${esc(k)}"><option value="">(its default)</option>${spec.enum.map((o) => `<option ${v === o ? 'selected' : ''}>${esc(o)}</option>`).join('')}</select>`
      : `<input type="text" data-setting="${esc(k)}" data-type="${esc(spec.type)}" value="${esc(v ?? '')}" placeholder="(its default)">`;
    return `<label>${esc(k)} <span class="muted">— ${esc(spec.description || spec.type)}</span></label>${input}`;
  }).join('');
  const body = `<label for="eModel">Model</label>
    <select id="eModel"><option value="">(the CLI's default)</option>${models.map((m) => `<option ${a.model === m ? 'selected' : ''}>${esc(m)}</option>`).join('')}<option value="__other">Other…</option></select>
    <input type="text" id="eModelOther" placeholder="a model name the CLI takes" hidden>
    <label for="eBilling">Billed to</label>
    <input type="text" id="eBilling" value="${esc(a.billing)}" placeholder="signin, or a provider key: anthropic#work">
    <p class="hint">"signin" uses its own sign-in; a provider key (${esc(Object.keys(a.keys || {}).map((p) => `${p}#KEY`).join(', ') || 'none it takes')}) bills that key instead.</p>
    ${settingRows}`;
  return openDialog({
    title: `Edit ${a.title}`, body, okLabel: 'Save',
    onOpen: (dlg) => dlg.querySelector('#eModel').addEventListener('change', (e) => { dlg.querySelector('#eModelOther').hidden = e.target.value !== '__other'; }),
    onOk: async (dlg) => {
      const sel = dlg.querySelector('#eModel').value;
      const model = sel === '__other' ? dlg.querySelector('#eModelOther').value.trim() || null : sel || null;
      const settings = {};
      dlg.querySelectorAll('[data-setting]').forEach((el) => {
        const raw = el.value.trim();
        if (!raw) { settings[el.dataset.setting] = null; return; }
        const t = el.dataset.type;
        settings[el.dataset.setting] = t === 'integer' || t === 'number' ? Number(raw) : raw;
      });
      const saved = await api('POST', '/api/agents/set', { name, patch: { model, billing: dlg.querySelector('#eBilling').value.trim() || 'signin', settings } });
      Object.assign(a, saved);
      fillAgentPicker();
      setStatus(`Saved ${name}.`, 'success');
      return true;
    },
  });
}
$('agentsBtn').addEventListener('click', showAgents);

// --- the task form ------------------------------------------------------------
document.querySelectorAll('input[name="where"]').forEach((r) => r.addEventListener('change', () => {
  $('folder').hidden = document.querySelector('input[name="where"]:checked').value !== 'read';
}));
$('newBtn').addEventListener('click', () => showNew());
$('prompt').addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) $('runBtn').click(); });

function showNew() {
  current = null;
  $('newTask').hidden = false;
  $('taskView').hidden = true;
  markActive();
  $('prompt').focus();
}

$('runBtn').addEventListener('click', async () => {
  if (running) return;
  const prompt = $('prompt').value.trim();
  const agent = $('agent').value;
  if (!prompt) { setStatus('Write what the agent should do.', 'error'); return; }
  if (!agent) { setStatus('Pick an agent.', 'error'); return; }
  const where = document.querySelector('input[name="where"]:checked').value;
  const spec = { agent, prompt };
  if (where === 'read') {
    const folder = $('folder').value.trim();
    if (!folder) { setStatus('Give the folder it should read.', 'error'); return; }
    let trusted;
    try { trusted = (await api('POST', '/api/trusted/check', { path: folder })).trusted; } catch (err) { setStatus(String(err), 'error'); return; }
    if (!trusted) {
      const ok = await confirmDialog('Let agents work in this folder?', `Agents will read ${folder} and run read-only commands there, and send what they read to their own accounts. You're asked once for each folder.`, 'Allow');
      if (!ok) { setStatus(`Not allowed: agents won't work in ${folder}.`, 'warn'); return; }
      spec.trust = true;
    }
    spec.folder = folder;
  }
  startRun({ kind: 'new', spec, prompt });
});

// --- running a turn ---------------------------------------------------------
let current = null; // the task shown
let running = null; // {requestId, el}

function liveTurnEl(prompt) {
  const el = document.createElement('div');
  el.className = 'turn live';
  el.innerHTML = `<div class="prompt"></div><div class="plan" hidden></div><ul class="timeline"></ul><div class="answer live-text"></div>
    <div class="row"><button type="button" class="btn btn-danger" data-act="stop" data-cmd="none" data-tip="Stop the agent (this turn isn't kept)">Stop</button><span class="muted live-state">Starting…</span></div>`;
  el.querySelector('.prompt').textContent = prompt;
  return el;
}

function onEvent(el, ev) {
  const tl = el.querySelector('.timeline');
  if (ev.event === 'started') {
    el.querySelector('.live-state').textContent = `Turn ${ev.turn} — working…`;
    if (!current) loadRecent(ev.task);
  } else if (ev.event === 'delta') {
    el.querySelector('.answer').textContent += ev.text;
  } else if (ev.event === 'step') {
    const li = document.createElement('li');
    li.className = ev.kind === 'wait' ? 'pending' : 'pending';
    if (ev.id) li.dataset.id = ev.id;
    li.innerHTML = `<span class="icon">${ev.kind === 'wait' ? '⏳' : '›'}</span>${esc(ev.label)}`;
    tl.appendChild(li);
  } else if (ev.event === 'tool') {
    const li = [...tl.querySelectorAll('li')].reverse().find((x) => x.dataset.id === ev.id);
    if (li) {
      li.className = ev.status;
      li.querySelector('.icon').textContent = { completed: '✓', failed: '✗', in_progress: '…' }[ev.status] || '›';
    }
  } else if (ev.event === 'refused') {
    const li = document.createElement('li');
    li.className = 'refused';
    li.innerHTML = `<span class="icon">⛔</span>Refused: ${esc(ev.label)} <span class="muted">(${esc(ev.reason)})</span>`;
    tl.appendChild(li);
  } else if (ev.event === 'plan') {
    const p = el.querySelector('.plan');
    p.hidden = false;
    p.innerHTML = `<strong>Plan</strong><ol>${(ev.entries || []).map((x) => `<li>${esc(x.content)} <span class="muted">${esc(x.status || '')}</span></li>`).join('')}</ol>`;
  }
}

async function startRun({ kind, spec, prompt, id }) {
  const requestId = `run-${Date.now()}`;
  let el;
  if (kind === 'new') {
    $('newTask').hidden = true;
    const view = $('taskView');
    view.hidden = false;
    view.innerHTML = `<div class="task-head"><h2>${esc(prompt.split('\n')[0])}</h2></div><div class="task-meta">${esc(spec.agent)} · ${spec.folder ? `reads ${esc(spec.folder)}` : 'in a folder of its own'}</div>`;
    el = liveTurnEl(prompt);
    view.appendChild(el);
  } else {
    el = liveTurnEl(prompt);
    $('turns').appendChild(el);
    $('continueBox').hidden = true;
  }
  el.scrollIntoView({ block: 'end' });
  running = { requestId, el };
  el.querySelector('[data-act="stop"]').addEventListener('click', () => {
    invoke('cancel_request', { requestId });
    setStatus('Stopping…', 'busy');
  });
  setStatus(`${spec?.agent || current?.agent} is working…`, 'busy');
  const ch = new Channel();
  ch.onmessage = (raw) => { try { onEvent(el, JSON.parse(raw)); } catch { /* not ours */ } };
  try {
    const task = kind === 'new'
      ? await invoke('task_run', { spec, onEvent: ch, requestId })
      : await invoke('task_continue', { id, prompt, onEvent: ch, requestId });
    running = null;
    if (kind === 'new') $('prompt').value = '';
    showTask(task);
    const last = task.turns[task.turns.length - 1];
    setStatus(last.status === 'done' ? `${task.agent} finished turn ${last.n}.` : `${task.agent}'s turn ${last.n} failed: ${last.error}`, last.status === 'done' ? 'success' : 'error');
  } catch (err) {
    running = null;
    const msg = String(err);
    if (msg === 'stopped') {
      setStatus("Stopped: that turn wasn't kept.", 'warn');
      if (current) showTask(current); else showNew();
    } else {
      setStatus(msg, 'error');
      el.querySelector('.live-state').textContent = msg;
      el.querySelector('[data-act="stop"]').remove();
    }
  }
  loadRecent();
}

// --- a task -------------------------------------------------------------------
function folderText(f) {
  if (!f) return '';
  if (f.kind === 'read') return `reads ${f.path}`;
  if (f.kind === 'copy') return `in a copy of ${f.path}`;
  return 'in a folder of its own';
}
function turnFoot(t) {
  const parts = [];
  if (t.stats && t.stats.total_ms != null) parts.push(`${(t.stats.total_ms / 1000).toFixed(1)} s`);
  if ((t.steps || []).length) parts.push(`${t.steps.length} step${t.steps.length === 1 ? '' : 's'}`);
  if (typeof t.cost_usd === 'number') parts.push(`~$${t.cost_usd.toFixed(2)}`);
  if (t.model) parts.push(t.model);
  parts.push(t.billing && t.billing !== 'signin' ? `billed to ${t.billing}` : 'its sign-in');
  return parts.join(' · ');
}
function timelineHtml(t) {
  const items = t.timeline || (t.steps || []).map((label) => ({ label, status: 'completed' }));
  return items.map((e) => e.refused
    ? `<li class="refused"><span class="icon">⛔</span>Refused: ${esc(e.label)} <span class="muted">(${esc(e.refused)})</span></li>`
    : `<li class="${esc(e.status || '')}"><span class="icon">${{ completed: '✓', failed: '✗' }[e.status] || '›'}</span>${esc(e.label)}</li>`).join('');
}
function turnHtml(task, t) {
  const files = (t.files || []).map((f, i) => (f.type === 'image'
    ? `<figure><img data-file="${esc(f.path)}" alt="${esc(f.name)}"><figcaption>${esc(f.name)}</figcaption></figure>`
    : `<div class="file-row">📎 ${esc(f.name)} · ${esc(f.size)} bytes</div>`)).join('');
  const body = t.status === 'done' ? `<div class="answer">${md(t.text)}</div>` : `<div class="error">${esc(t.error || t.status)}</div>${t.text ? `<div class="answer">${md(t.text)}</div>` : ''}`;
  const warnings = (t.warnings || []).map((w) => `<div class="warn-text" style="font-size:0.82rem;">⚠ ${esc(w)}</div>`).join('');
  return `<div class="turn"><div class="prompt">${esc(t.prompt)}</div><details ${t.status === 'done' ? '' : 'open'}><summary class="muted" style="font-size:0.85rem;cursor:pointer;">What it did</summary><ul class="timeline">${timelineHtml(t)}</ul></details>${body}${files ? `<div class="files">${files}</div>` : ''}${warnings}<div class="turn-foot">Turn ${esc(t.n)} · ${esc(turnFoot(t))}</div></div>`;
}

function showTask(task) {
  current = task;
  $('newTask').hidden = true;
  const view = $('taskView');
  view.hidden = false;
  view.innerHTML = `<div class="task-head"><h2>${esc(task.title)}</h2>
      <button type="button" class="btn btn-danger" id="rmBtn" data-cmd="task-rm" data-tip="Delete this task and what it made">Delete</button></div>
    <div class="task-meta">${esc(task.agent)} · ${esc(folderText(task.folder))} · ${esc(task.id)}</div>
    <div id="turns">${task.turns.map((t) => turnHtml(task, t)).join('')}</div>
    <div class="continue card" id="continueBox">
      <textarea id="more" placeholder="Go on: what next? (it picks up its own conversation)"></textarea>
      <div class="row"><button type="button" class="btn btn-primary" id="moreBtn" data-cmd="task-continue" data-tip="Another turn of this task: the agent picks up where it left off">Continue</button></div>
    </div>`;
  view.querySelectorAll('img[data-file]').forEach(async (img) => {
    try { img.src = (await api('POST', '/api/tasks/file', { id: task.id, path: img.dataset.file })).data_url; } catch (err) { img.alt = `Not shown: ${err}`; }
  });
  $('moreBtn').addEventListener('click', () => {
    const prompt = $('more').value.trim();
    if (!prompt) { setStatus('Write what it should do next.', 'error'); return; }
    if (running) return;
    startRun({ kind: 'continue', id: task.id, prompt });
  });
  $('more').addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) $('moreBtn').click(); });
  $('rmBtn').addEventListener('click', async () => {
    if (!await confirmDialog('Delete this task?', `"${task.title}" and the files it made are deleted.`, 'Delete', true)) return;
    try { await api('POST', '/api/tasks/rm', { ids: [task.id] }); setStatus('Deleted the task.', 'success'); showNew(); loadRecent(); } catch (err) { setStatus(String(err), 'error'); }
  });
  markActive();
}

// --- recent tasks -------------------------------------------------------------
let RECENT = [];
function markActive() {
  document.querySelectorAll('.recent .item').forEach((b) => b.classList.toggle('active', !!current && b.dataset.id === current.id));
}
async function loadRecent(runningId) {
  try { RECENT = await api('GET', '/api/tasks'); } catch (err) { $('recent').innerHTML = `<div class="error" style="padding:8px;">${esc(err)}</div>`; return; }
  $('recent').innerHTML = RECENT.length ? RECENT.map((t) => {
    const state = t.id === runningId ? 'running' : t.status || '';
    return `<button type="button" class="item" data-id="${esc(t.id)}"><span class="title"><span class="dot ${esc(state)}"></span>${esc(t.title)}</span><span class="meta">${esc(t.agent)} · ${esc(t.turns)} turn${t.turns === 1 ? '' : 's'} · ${esc(String(t.updated || '').slice(0, 16).replace('T', ' '))}</span></button>`;
  }).join('') : '<div class="muted" style="padding:8px;font-size:0.9rem;">No tasks yet.</div>';
  markActive();
}
$('recent').addEventListener('click', async (e) => {
  const b = e.target.closest('.item');
  if (!b || running) return;
  try { showTask(await api('POST', '/api/tasks/get', { id: b.dataset.id })); } catch (err) { setStatus(String(err), 'error'); }
});

// --- start ------------------------------------------------------------------
(async () => {
  loadRecent();
  try {
    await loadAgents();
    fillAgentPicker();
  } catch (err) {
    setStatus(`Couldn't check the agents: ${err}`, 'error');
  }
})();
