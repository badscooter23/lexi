// Lexi Code (docs/coding-app-design.md, step C1): tasks for coding agents —
// one agent, in a folder of its own or reading one of yours — with live
// steps, the answer, Stop and Continue; the agents and their setup.
// C2 (docs/efforts-design.md §8): repositories, and efforts in them — one
// change, made by one agent or several, shipped as one pull request.
// C3: the rest of the effort view — the design (thread beside the doc,
// Approve), compare (check, reviews, the judge, a per-file diff viewer),
// converge (synthesize, your branch), review rounds — and copy tasks'
// Changes, Apply and Open.

const { invoke, Channel } = window.__TAURI__.core;
const api = (method, path, body) => invoke('api', { method, path, body: body ?? null });
const $ = (id) => document.getElementById(id);
// The UI both apps share (ui-common/web/lexi-ui.js): escaping, Markdown
// (web links open in the browser), the message area, hover help, dialogs,
// themes.
const { esc, setStatus, openDialog, themeValue } = window.LexiUI;
// Lexi Code's confirmations are plain unless they say they're dangerous.
const confirmDialog = (title, text, okLabel, danger = false) => window.LexiUI.confirmDialog(title, text, okLabel, danger);
const md = (text) => window.LexiUI.markdownHtml(text);
const shq = (s) => (/^[\w./~#:@=-]+$/.test(s) ? s : `'${String(s).replace(/'/g, `'\\''`)}'`);

// --- the command line for each action (the ">_" in a button's hover help) --
const CLI_COMMANDS = {
  'agents-list': () => 'lexi agents list',
  'agent-set': (el) => `lexi agents set ${el?.dataset.agent || 'NAME'} --model MODEL --set NAME=VALUE`,
  'agent-setup': (el) => `lexi agents show ${el?.dataset.agent || 'NAME'}`,
  'task-run': () => {
    const where = document.querySelector('input[name="where"]:checked')?.value;
    const folder = $('folder').value.trim();
    return `lexi agents run ${$('agent').value || 'AGENT'} ${shq($('prompt').value.trim() || 'PROMPT')}${where === 'read' || where === 'copy' ? ` --folder ${shq(folder || 'PATH')}${where === 'copy' ? ' --copy' : ''}` : ''}`;
  },
  'task-continue': () => `lexi agents tasks continue --task ${current?.id || 'ID'} ${shq($('more')?.value.trim() || 'PROMPT')}`,
  'task-rm': () => `lexi agents tasks rm ${current?.id || 'ID'}`,
  'task-diff': (el) => `lexi agents tasks diff ${current?.id || 'ID'}${el?.dataset.turn ? ` --turn ${el.dataset.turn}` : ''}`,
  'task-apply': () => `lexi agents tasks apply ${current?.id || 'ID'}`,
  'trust': () => `lexi agents trust ${shq($('folder').value.trim() || 'PATH')}`,
  'settings': () => 'lexi config list',
  'settings-save': () => 'lexi config set agents_parallel N   (agent_tasks_keep, agent_diff_chars, effort_check_timeout, code_editor; lexi config rm NAME for the default)',
  'untrust': (el) => `lexi agents untrust ${shq(el?.dataset.path || 'PATH')}`,
  'theme': (el) => `lexi config set theme ${el?.dataset.theme || 'ID'}`,
  'repo-open': () => 'lexi effort list --repo PATH',
  'effort-start': () => {
    const shape = $('shape').value;
    const pick = (id) => document.getElementById(id)?.value || 'AGENT';
    const how = shape === 'solo' ? ` --agent ${pick('soloAgent')}`
      : shape === 'solo_review' ? ` --agent ${pick('soloAgent')} --review-by ${pick('reviewerAgent')}`
        : shape === 'compete' ? ` --compete ${[...document.querySelectorAll('[data-compete]:checked')].map((c) => c.value).join(',') || 'A,B'}` : '';
    const budget = $('budget').value.trim();
    const base = $('base').value.trim();
    return `lexi effort start ${shq($('goal').value.trim() || 'GOAL')}${how}${base ? ` --base ${shq(base)}` : ''}${budget ? ` --budget ${budget}` : ''}${repoArg()}`;
  },
  'effort-triage': () => `lexi effort triage${effortArgs()}`,
  'effort-shape': () => `lexi effort implement --solo AGENT | --review-by AGENT | --compete A,B${effortArgs()}`,
  'effort-take': () => `lexi effort implement${effortArgs()}`,
  'effort-implement': () => `lexi effort implement${effortArgs()}`,
  'effort-continue': (el) => `lexi effort continue ${shq('PROMPT')}${el?.dataset.attempt ? ` --agent ${el.dataset.attempt}` : ''}${effortArgs()}`,
  'effort-pick': (el) => `lexi effort pick ${el?.dataset.attempt || 'AGENT'}${effortArgs()}`,
  'effort-preview': () => `lexi effort ship --dry-run${effortArgs()}`,
  'effort-ship': () => `lexi effort ship --yes${effortArgs()}`,
  'effort-budget': () => `lexi effort budget USD${effortArgs()}`,
  'effort-close': () => `lexi effort close${effortArgs()}`,
  'effort-rm': () => `lexi effort rm ${EFFORT?.name || 'NAME'}${repoArg()}`,
  'effort-design': () => `lexi effort design ${shq($('designMsg')?.value.trim() || 'MESSAGE')}${effortArgs()}`,
  'effort-design-start': () => `lexi effort design${effortArgs()}`,
  'effort-approve': () => `lexi effort design --approve${effortArgs()}`,
  'effort-diff': (el) => `lexi effort diff ${el?.dataset.attempt || 'ATTEMPT'}${effortArgs()}`,
  'effort-check': () => `lexi effort check${effortArgs()}`,
  'effort-review': () => `lexi effort review${$('rvAddress')?.checked ? ' --address' : ''}${effortArgs()}`,
  'effort-judge': () => `lexi effort judge${$('judgeModel')?.value.trim() ? ` --judge ${shq($('judgeModel').value.trim())}` : ''}${effortArgs()}`,
  'effort-synthesize': () => `lexi effort synthesize${$('synBy')?.value ? ` --by ${$('synBy').value}` : ''}${$('synFrom')?.value ? ` --from ${$('synFrom').value}` : ''}${effortArgs()}`,
  'effort-use-branch': () => `lexi effort pick --branch BRANCH${effortArgs()}`,
  'effort-round': () => `lexi effort round ${shq($('roundMsg')?.value.trim() || 'PROMPT')}${$('roundCompete')?.checked ? ' --compete' : ''}${$('roundComments') && !$('roundComments').checked ? ' --no-comments' : ''}${effortArgs()}`,
};
const repoArg = () => (REPO ? ` --repo ${shq(REPO.path)}` : '');
const effortArgs = () => `${EFFORT ? ` -e ${EFFORT.name}` : ''}${repoArg()}`;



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
  const dlg = openDialog({ title: 'Agents', body, okLabel: 'Check again', cancelLabel: 'Close', className: 'medium', onOk: async () => {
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
  $('folder').hidden = document.querySelector('input[name="where"]:checked').value === 'own';
}));
$('newBtn').addEventListener('click', () => showNew());
$('prompt').addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) $('runBtn').click(); });

function showNew() {
  current = null;
  REPO = null;
  EFFORT = null;
  $('newTask').hidden = false;
  $('taskView').hidden = true;
  $('effortForm').hidden = true;
  $('effortView').hidden = true;
  markActive();
  markRepos();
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
  if (where === 'read' || where === 'copy') {
    const folder = $('folder').value.trim();
    if (!folder) { setStatus(where === 'copy' ? 'Give the folder (in a git repository) it should work on.' : 'Give the folder it should read.', 'error'); return; }
    let trusted;
    try { trusted = (await api('POST', '/api/trusted/check', { path: folder })).trusted; } catch (err) { setStatus(String(err), 'error'); return; }
    if (!trusted) {
      const ok = await confirmDialog('Let agents work in this folder?', where === 'copy'
        ? `Agents will read ${folder}, and change files and run commands in a copy of it (a git worktree, never your working copy), and send what they read to their own accounts. You're asked once for each folder.`
        : `Agents will read ${folder} and run read-only commands there, and send what they read to their own accounts. You're asked once for each folder.`, 'Allow');
      if (!ok) { setStatus(`Not allowed: agents won't work in ${folder}.`, 'warn'); return; }
      spec.trust = true;
    }
    spec.folder = folder;
    if (where === 'copy') spec.access = 'copy';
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
    if (!current && !EFFORT) loadRecent(ev.task);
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
    view.innerHTML = `<div class="task-head"><h2>${esc(prompt.split('\n')[0])}</h2></div><div class="task-meta">${esc(spec.agent)} · ${spec.folder ? `${spec.access === 'copy' ? 'in a copy of' : 'reads'} ${esc(spec.folder)}` : 'in a folder of its own'}</div>`;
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
// An action the agent was denied (a turn's `denied`: Claude Code's
// permission_denials) — its tool and what it was for.
function deniedLabel(d) {
  const i = d.tool_input || {};
  return `${d.tool_name || 'an action'} ${i.file_path || i.notebook_path || i.path || i.command || i.pattern || i.url || ''}`.trim();
}
function deniedHtml(t) {
  return (t.denied || []).map((d) => `<li class="refused"><span class="icon">⛔</span>Denied: ${esc(deniedLabel(d))} <span class="muted">(not allowed; nothing was asked)</span></li>`).join('');
}
function timelineHtml(t) {
  const items = t.timeline || (t.steps || []).map((label) => ({ label, status: 'completed' }));
  return items.map((e) => e.refused
    ? `<li class="refused"><span class="icon">⛔</span>Refused: ${esc(e.label)} <span class="muted">(${esc(e.refused)})</span></li>`
    : `<li class="${esc(e.status || '')}"><span class="icon">${{ completed: '✓', failed: '✗' }[e.status] || '›'}</span>${esc(e.label)}</li>`).join('') + deniedHtml(t);
}
function turnHtml(task, t) {
  const files = (t.files || []).map((f, i) => (f.type === 'image'
    ? `<figure><img data-file="${esc(f.path)}" alt="${esc(f.name)}"><figcaption>${esc(f.name)}</figcaption></figure>`
    : `<div class="file-row">📎 ${esc(f.name)} · ${esc(f.size)} bytes</div>`)).join('');
  const body = t.status === 'done' ? `<div class="answer">${md(t.text)}</div>` : `<div class="error">${esc(t.error || t.status)}</div>${t.text ? `<div class="answer">${md(t.text)}</div>` : ''}`;
  const warnings = (t.warnings || []).map((w) => `<div class="warn-text" style="font-size:0.82rem;">⚠ ${esc(w)}</div>`).join('');
  const changed = t.diff && t.diff.commit
    ? `<div class="turn-changes">Changed ${esc(t.diff.files)} file(s) +${esc(t.diff.insertions)} −${esc(t.diff.deletions)} <button type="button" class="link-btn" data-act="turn-diff" data-turn="${esc(t.n)}" data-cmd="task-diff" data-tip="What this turn changed, file by file">Changes</button></div>` : '';
  return `<div class="turn"><div class="prompt">${esc(t.prompt)}</div><details ${t.status === 'done' ? '' : 'open'}><summary class="muted" style="font-size:0.85rem;cursor:pointer;">What it did</summary><ul class="timeline">${timelineHtml(t)}</ul></details>${body}${files ? `<div class="files">${files}</div>` : ''}${changed}${warnings}<div class="turn-foot">Turn ${esc(t.n)} · ${esc(turnFoot(t))}</div></div>`;
}

function showTask(task) {
  current = task;
  REPO = null;
  EFFORT = null;
  $('effortForm').hidden = true;
  $('effortView').hidden = true;
  markRepos();
  $('newTask').hidden = true;
  const view = $('taskView');
  view.hidden = false;
  const copy = task.folder && task.folder.kind === 'copy';
  const anyChange = copy && task.turns.some((t) => t.diff && t.diff.commit);
  const applied = task.applied ? ` · applied through turn ${task.applied.turn}` : '';
  view.innerHTML = `<div class="task-head"><h2>${esc(task.title)}</h2>
      ${anyChange ? `<button type="button" class="btn" data-act="task-diff" data-cmd="task-diff" data-tip="Everything it changed in its copy, file by file">Changes</button>
      <button type="button" class="btn" data-act="task-apply" data-cmd="task-apply" data-tip="Put its changes into your folder, uncommitted (you see which files first; nothing changes if they don't apply cleanly)">Apply…</button>` : ''}
      ${copy ? `<button type="button" class="btn" data-act="open-editor" data-cmd="none" data-tip="Open its copy (a git worktree) in your editor (code_editor in config.json; VS Code by default)">Open</button>
      <button type="button" class="btn" data-act="open-files" data-cmd="none" data-tip="Show its copy in your file manager">Reveal</button>` : ''}
      <button type="button" class="btn btn-danger" id="rmBtn" data-cmd="task-rm" data-tip="Delete this task and what it made">Delete</button></div>
    <div class="task-meta">${esc(task.agent)} · ${esc(folderText(task.folder))} · ${esc(task.id)}${esc(applied)}</div>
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
  view.querySelector('.task-head').addEventListener('click', (e) => taskAction(task, e));
  $('turns').addEventListener('click', (e) => taskAction(task, e));
  $('rmBtn').addEventListener('click', async () => {
    if (!await confirmDialog('Delete this task?', `"${task.title}" and the files it made are deleted.`, 'Delete', true)) return;
    try { await api('POST', '/api/tasks/rm', { ids: [task.id] }); setStatus('Deleted the task.', 'success'); showNew(); loadRecent(); } catch (err) { setStatus(String(err), 'error'); }
  });
  markActive();
}

// A copy task's Changes, Apply and Open.
async function taskAction(task, e) {
  const b = e.target.closest('button[data-act]');
  if (!b) return;
  try {
    switch (b.dataset.act) {
      case 'task-diff': case 'turn-diff': {
        const n = task.turns.filter((t) => t.diff && t.diff.commit).map((t) => t.n);
        const choices = [{ value: '', label: 'every turn' }, ...n.map((x) => ({ value: String(x), label: `turn ${x}` }))];
        await showDiff({
          title: `${task.agent}'s changes`,
          choices,
          choice: b.dataset.turn || '',
          load: (turn) => api('POST', '/api/tasks/diff', { id: task.id, turn: turn ? Number(turn) : null }),
        });
        break;
      }
      case 'task-apply': await applyTask(task); break;
      case 'open-editor': case 'open-files':
        await openPath(task.folder.worktree, b.dataset.act === 'open-editor');
        break;
      default: break;
    }
  } catch (err) { setStatus(String(err), 'error'); }
}

async function applyTask(task) {
  const plan = await api('POST', '/api/tasks/apply', { id: task.id, dry_run: true });
  const files = (plan.paths || []).map((p) => `<li><code>${esc(p)}</code></li>`).join('');
  const ok = await openDialog({
    title: 'Apply these changes?',
    body: `<p>${esc(plan.agent)}'s changes through turn ${esc(plan.turn)} (${esc(plan.files)} file(s) +${esc(plan.insertions)} −${esc(plan.deletions)}) go into <code>${esc(plan.folder)}</code>, left uncommitted:</p><ul>${files}</ul><p class="hint">They apply cleanly. Nothing is committed: review them there with your own tools.</p>`,
    okLabel: 'Apply',
  });
  if (!ok) return;
  const r = await api('POST', '/api/tasks/apply', { id: task.id });
  setStatus(`Applied ${r.files} file(s) to ${r.folder}: not committed.`, 'success');
  showTask(await api('POST', '/api/tasks/get', { id: task.id }));
}

async function openPath(path, editor) {
  if (!path) { setStatus('There is no folder to open.', 'error'); return; }
  await api('POST', '/api/open', { path, with: editor ? 'editor' : 'files' });
  setStatus(editor ? `Opened ${path} in your editor.` : `Showed ${path}.`, 'success');
}

// --- a diff viewer: a file list, and each file's patch ---------------------
function patchHtml(text) {
  return text.split('\n').map((l) => {
    const cls = l.startsWith('@@') ? 'hunk'
      : /^(diff --git|index |--- |\+\+\+ |new file|deleted file|old mode|new mode|similarity|Binary files)/.test(l) ? 'meta'
        : l.startsWith('+') ? 'add' : l.startsWith('-') ? 'del' : '';
    return `<span class="${cls}">${esc(l) || ' '}</span>`;
  }).join('\n');
}

/// `load(choice)` gives `{files: [{path, status, insertions, deletions,
/// patch, cut}], insertions, deletions}`; `choices` (`[{value, label}]`)
/// is what to compare with, or which turn.
async function showDiff({ title, load, choices = [], choice = '' }) {
  const body = document.createElement('div');
  body.className = 'diffview';
  body.innerHTML = `${choices.length > 1 ? `<div class="row" style="margin-top:0;"><label for="diffChoice">Show</label><select id="diffChoice">${choices.map((c) => `<option value="${esc(c.value)}" ${c.value === choice ? 'selected' : ''}>${esc(c.label)}</option>`).join('')}</select><span class="muted d-total"></span></div>` : '<div class="muted d-total"></div>'}
    <div class="d-split"><div class="d-files"></div><pre class="d-patch"></pre></div>`;
  let files = [];
  const show = (i) => {
    body.querySelectorAll('.d-files button').forEach((b, j) => b.classList.toggle('active', i === j));
    const f = files[i];
    body.querySelector('.d-patch').innerHTML = !f ? '<span class="muted">No changes.</span>'
      : f.binary ? `<span class="muted">${esc(f.path)} is a binary file: its contents aren't shown.</span>`
        : `${patchHtml(f.patch)}${f.cut ? '\n<span class="muted">… cut: the rest of this file\'s patch isn\'t shown</span>' : ''}`;
  };
  const render = async (value) => {
    body.querySelector('.d-files').innerHTML = '<span class="muted">Loading…</span>';
    body.querySelector('.d-patch').textContent = '';
    try {
      const d = await load(value);
      files = d.files || [];
      body.querySelector('.d-total').textContent = `${files.length} file(s) +${d.insertions} −${d.deletions}`;
      body.querySelector('.d-files').innerHTML = files.length ? files.map((f, i) => `<button type="button" class="d-file" data-i="${i}"><span class="st st-${esc(f.status)}">${{ added: 'A', deleted: 'D' }[f.status] || 'M'}</span><span class="p">${esc(f.path)}</span><span class="n">${f.binary ? '<span class="muted">binary</span>' : `<span class="check-pass">+${esc(f.insertions)}</span> <span class="check-fail">−${esc(f.deletions)}</span>`}</span></button>`).join('') : '<span class="muted">No changes.</span>';
      show(0);
    } catch (err) {
      body.querySelector('.d-files').innerHTML = `<span class="error">${esc(err)}</span>`;
    }
  };
  body.addEventListener('click', (e) => { const b = e.target.closest('.d-file'); if (b) show(Number(b.dataset.i)); });
  body.querySelector('#diffChoice')?.addEventListener('change', (e) => render(e.target.value));
  render(choice);
  await openDialog({ title, body, okLabel: 'Close', cancel: false, className: 'wide' });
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

// --- repositories and efforts (C2) ----------------------------------------
let REPOS = [];
let REPO = null; // the repository whose efforts are shown
let EFFORT = null; // the effort shown
let effortRunning = null; // {requestId}
const SHAPES = { solo: 'Solo', solo_review: 'Solo + review', compete: 'Compete', triage: 'Shape not chosen yet' };

function markRepos() {
  document.querySelectorAll('.repos .item').forEach((b) => {
    const on = b.dataset.effort
      ? !!EFFORT && b.dataset.effort === EFFORT.name && b.dataset.repo === REPO?.path
      : !EFFORT && !!REPO && b.dataset.repo === REPO.path;
    b.classList.toggle('active', on);
  });
}

function effortDot(e) {
  if (e.status === 'closed') return '';
  if (e.status === 'shipped') return 'done';
  return 'running';
}

async function loadRepos() {
  try { REPOS = await api('GET', '/api/repos'); } catch (err) { $('repos').innerHTML = `<div class="error" style="padding:8px;">${esc(err)}</div>`; return; }
  $('repos').innerHTML = REPOS.length ? REPOS.map((r) => `<div class="repo">
      <div class="repo-head">
        <button type="button" class="item" data-repo="${esc(r.path)}"><span class="title">📁 ${esc(r.name)}</span><span class="meta">${r.error ? `<span class="warn-text">${esc(r.error)}</span>` : `${esc(r.branch || 'detached')}${r.changes ? ` · ${r.changes} changed` : ''}`}</span></button>
        <button type="button" class="x-btn" data-forget="${esc(r.path)}" data-cmd="none" data-tip="Take it off this list (nothing in it is changed)">✕</button>
      </div>
      <div class="efforts">${(r.efforts || []).filter((e) => e.status !== 'closed').map((e) => `<button type="button" class="item" data-repo="${esc(r.path)}" data-effort="${esc(e.name)}"><span class="title"><span class="dot ${effortDot(e)}"></span>${esc(e.goal || e.name)}</span><span class="meta">${esc(SHAPES[e.shape] || e.shape || 'Solo')} · ${esc(e.status)}${e.pr && e.pr.number ? ` · #${e.pr.number}` : ''}</span></button>`).join('')}</div>
    </div>`).join('') : '<div class="muted" style="padding:8px;font-size:0.9rem;">Open a git repository to start an effort in it.</div>';
  markRepos();
}

$('repos').addEventListener('click', async (e) => {
  const forget = e.target.closest('[data-forget]');
  if (forget) {
    try { await api('POST', '/api/repos/forget', { path: forget.dataset.forget }); } catch (err) { setStatus(String(err), 'error'); }
    if (REPO && REPO.path === forget.dataset.forget) showNew();
    loadRepos();
    return;
  }
  const b = e.target.closest('.item');
  if (!b || effortRunning || running) return;
  const repo = REPOS.find((r) => r.path === b.dataset.repo);
  if (!repo) return;
  if (b.dataset.effort) {
    try { showEffort(repo, await api('POST', '/api/efforts/get', { repo: repo.path, name: b.dataset.effort })); } catch (err) { setStatus(String(err), 'error'); }
  } else {
    showEffortForm(repo);
  }
});

// The Open dialog: a path, a folder browser (git repositories marked) and
// the repositories found in the usual places. Click a repository to choose
// it, double-click (or Open) to open it; click a folder to go into it.
$('openRepoBtn').addEventListener('click', async () => {
  const body = document.createElement('div');
  body.innerHTML = `<label for="repoPath">A folder in a git repository</label><input type="text" id="repoPath" placeholder="~/src/my-app" spellcheck="false" style="width:100%;">
    <div class="browser">
      <div class="b-head">
        <button type="button" class="btn b-nav" data-nav="home" data-cmd="none" data-tip="Your home folder">⌂</button>
        <button type="button" class="btn b-nav" data-nav="up" data-cmd="none" data-tip="The folder above">↑</button>
        <span class="b-path"></span>
        <label class="b-hidden"><input type="checkbox" id="bHidden"> hidden folders</label>
      </div>
      <div class="b-list"><div class="muted">Loading…</div></div>
    </div>
    <label>Repositories found on this computer</label>
    <div class="found-list"><div class="muted">Looking…</div></div>
    <p class="hint">Agents work in worktrees of it (inside its .git folder), on their own branches. Your working copy and your branches aren't touched.</p>`;
  const input = body.querySelector('#repoPath');
  let here = null;
  const choose = (path) => {
    input.value = path;
    body.querySelectorAll('.b-row, .f-row').forEach((r) => r.classList.toggle('chosen', r.dataset.path === path));
  };
  const rowHtml = (e, cls) => `<button type="button" class="${cls}${e.repo || cls === 'f-row' ? ' is-repo' : ''}" data-path="${esc(e.path)}" data-repo="${e.repo || cls === 'f-row' ? '1' : ''}">
      <span class="b-icon">${e.repo || cls === 'f-row' ? '⎇' : '📁'}</span><span class="b-name">${esc(e.name)}</span>
      ${cls === 'f-row' ? `<span class="b-where muted">${esc(e.path)}</span>` : ''}
      ${e.repo && cls === 'b-row' ? '<span class="pill">git</span>' : ''}${e.opened ? '<span class="pill">opened</span>' : ''}</button>`;
  const browse = async (path) => {
    const list = body.querySelector('.b-list');
    try {
      const d = await api('POST', '/api/folders', { path: path ?? null, hidden: body.querySelector('#bHidden').checked });
      here = d;
      body.querySelector('.b-path').textContent = d.home && d.path.startsWith(d.home) ? `~${d.path.slice(d.home.length)}` : d.path;
      body.querySelector('[data-nav="up"]').disabled = !d.parent;
      list.innerHTML = (d.repo ? `<div class="b-here">This folder is a git repository. <button type="button" class="link-btn" data-choose="${esc(d.path)}" data-cmd="none" data-tip="Open this repository">Open it</button></div>` : '')
        + (d.entries.length ? d.entries.map((e) => rowHtml(e, 'b-row')).join('') : '<div class="muted">No folders here.</div>')
        + (d.truncated ? '<div class="muted">Only the first 1000 folders are shown.</div>' : '');
      if (d.repo) choose(d.path);
    } catch (err) {
      list.innerHTML = `<div class="error">${esc(err)}</div>`;
    }
  };
  body.addEventListener('click', (e) => {
    const nav = e.target.closest('[data-nav]');
    if (nav) { browse(nav.dataset.nav === 'up' ? here?.parent : null); return; }
    const pick = e.target.closest('[data-choose]');
    if (pick) { choose(pick.dataset.choose); body.closest('form').requestSubmit(); return; }
    const row = e.target.closest('.b-row, .f-row');
    if (!row) return;
    if (row.dataset.repo) choose(row.dataset.path); else browse(row.dataset.path);
  });
  body.addEventListener('dblclick', (e) => {
    const row = e.target.closest('.b-row[data-repo="1"], .f-row');
    if (row) { choose(row.dataset.path); body.closest('form').requestSubmit(); }
  });
  body.querySelector('#bHidden').addEventListener('change', () => browse(here?.path));
  const repo = await openDialog({
    title: 'Open a repository', body, okLabel: 'Open', className: 'medium',
    onOpen: () => {
      input.focus();
      browse(null);
      api('GET', '/api/repos/found').then((list) => {
        body.querySelector('.found-list').innerHTML = list.length
          ? list.map((r) => rowHtml(r, 'f-row')).join('')
          : '<div class="muted">None in the usual places (~/src, ~/code, ~/projects, ~/Developer…): browse to one above.</div>';
      }).catch((err) => { body.querySelector('.found-list').innerHTML = `<div class="error">${esc(err)}</div>`; });
    },
    onOk: async () => {
      const path = input.value.trim();
      if (!path) throw new Error('Choose a repository, or give its folder.');
      return api('POST', '/api/repos/open', { path });
    },
  });
  if (!repo) return;
  if (!repo.trusted && !await trustRepo(repo)) { await loadRepos(); return; }
  await loadRepos();
  showEffortForm(REPOS.find((r) => r.path === repo.path) || repo);
  setStatus(`Opened ${repo.name}.`, 'success');
});

async function trustRepo(repo) {
  const ok = await confirmDialog('Let agents work in this repository?', `Agents will read ${repo.path}, change files and run commands in worktrees of it (never your working copy), and send what they read to their own accounts. You're asked once.`, 'Allow');
  if (!ok) { setStatus(`Not allowed: agents won't work in ${repo.name}.`, 'warn'); return false; }
  try { await api('POST', '/api/trust', { path: repo.path }); repo.trusted = true; return true; } catch (err) { setStatus(String(err), 'error'); return false; }
}

function agentOptions(selected, onlyReady = false) {
  return (AGENTS || []).filter((a) => !onlyReady || ready(a)).map((a) => `<option value="${esc(a.name)}" ${a.name === selected ? 'selected' : ''}>${esc(a.name)}${ready(a) ? '' : ' (not ready)'}</option>`).join('');
}

function shapeAgentsHtml(shape, prefix = '') {
  const readyOnes = (AGENTS || []).filter(ready).map((a) => a.name);
  const first = readyOnes[0] || (AGENTS || [])[0]?.name;
  const second = readyOnes.find((n) => n !== first) || (AGENTS || []).find((a) => a.name !== first)?.name;
  if (shape === 'solo') return `<select id="${prefix}soloAgent">${agentOptions(first)}</select>`;
  if (shape === 'solo_review') return `<select id="${prefix}soloAgent">${agentOptions(first)}</select> <span class="muted">reviewed by</span> <select id="${prefix}reviewerAgent">${agentOptions(second)}</select>`;
  if (shape === 'compete') {
    return (AGENTS || []).map((a) => `<label style="font-size:0.88rem;"><input type="checkbox" data-compete value="${esc(a.name)}" ${a.name === first || a.name === second ? 'checked' : ''}> ${esc(a.name)}</label>`).join(' ');
  }
  return '';
}
$('shape').addEventListener('change', () => { $('shapeAgents').innerHTML = shapeAgentsHtml($('shape').value); });

function showEffortForm(repo) {
  REPO = repo;
  EFFORT = null;
  current = null;
  $('newTask').hidden = true;
  $('taskView').hidden = true;
  $('effortView').hidden = true;
  $('effortForm').hidden = false;
  $('effortFormTitle').textContent = `New effort in ${repo.name}`;
  $('shapeAgents').innerHTML = shapeAgentsHtml($('shape').value);
  $('repoNote').textContent = `${repo.path}${repo.branch ? ` · you're on ${repo.branch}` : ''}${repo.changes ? ` with ${repo.changes} changed file(s) — they stay yours` : ''}`;
  markActive();
  markRepos();
  $('goal').focus();
}

$('goal').addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) $('startEffortBtn').click(); });

$('startEffortBtn').addEventListener('click', async () => {
  if (!REPO || effortRunning) return;
  const goal = $('goal').value.trim();
  if (!goal) { setStatus('Say what change you want.', 'error'); return; }
  const shape = $('shape').value;
  const spec = { repo: REPO.path, goal };
  const base = $('base').value.trim();
  if (base) spec.base = base;
  const budget = $('budget').value.trim();
  if (budget) spec.budget_usd = Number(budget);
  if (shape === 'triage') spec.triage = true;
  if (shape === 'solo' || shape === 'solo_review') spec.agent = $('soloAgent').value;
  if (shape === 'solo_review') spec.review_by = $('reviewerAgent').value;
  if (shape === 'compete') {
    spec.agents = [...document.querySelectorAll('[data-compete]:checked')].map((c) => c.value);
    if (spec.agents.length < 2) { setStatus('Pick two agents or more to compete.', 'error'); return; }
  }
  if (!REPO.trusted) {
    if (!await trustRepo(REPO)) return;
    spec.trust = true;
  }
  let e;
  try { e = await api('POST', '/api/efforts/start', spec); } catch (err) { setStatus(String(err), 'error'); return; }
  $('goal').value = '';
  showEffort(REPO, e);
  loadRepos();
  await runEffort(shape === 'triage' ? 'triage' : 'implement');
});

// --- an effort ------------------------------------------------------------
const roundOf = (x) => x.round || 1;
const nowAttempts = (e) => (e.attempts || []).filter((a) => roundOf(a) === roundOf(e));

function stepClass(e) {
  const now = nowAttempts(e);
  const started = (e.attempts || []).some((a) => a.task);
  const allRan = now.length && now.every((a) => a.task || a.by_hand);
  const compete = now.length > 1;
  const reviewed = (e.reviews || []).some((r) => roundOf(r) === roundOf(e));
  const judged = e.judgement && roundOf(e.judgement) === roundOf(e) && e.judgement.status === 'done';
  const shippedNow = (e.shipped || []).some((x) => (x.round || 1) >= roundOf(e));
  const designWanted = e.triage && e.triage.verdict && e.triage.verdict.design === 'needed';
  return {
    Triage: e.triage ? 'done' : (e.shape === 'triage' ? 'current' : 'skip'),
    Design: e.design ? (e.design.approved ? 'done' : 'current') : (designWanted && !started ? '' : 'skip'),
    Implement: !now.length || (e.design && !e.design.approved) ? '' : allRan ? 'done' : 'current',
    Compare: compete || e.reviewer ? (e.result || judged || (!compete && reviewed) ? 'done' : allRan ? 'current' : '') : 'skip',
    Converge: compete ? (e.result ? 'done' : judged ? 'current' : '') : 'skip',
    Ship: shippedNow ? 'done' : allRan && (!compete || e.result) ? 'current' : '',
  };
}

function costHtml(e) {
  const c = e.cost || {};
  const spent = typeof c.usd === 'number' ? `~$${c.usd.toFixed(2)}` : '—';
  const unrep = c.unreported ? ` (${c.unreported} turn(s) without a cost)` : '';
  return `${spent}${unrep}${typeof e.budget_usd === 'number' ? ` of $${e.budget_usd.toFixed(2)}` : ''}`;
}

function attemptHtml(e, a, several) {
  const picked = e.result && e.result.branch === a.branch;
  const state = a.error ? 'error' : a.status || (a.task ? '' : '');
  const meta = a.task || a.by_hand
    ? `${esc(a.branch)} · ${a.turns ?? 0} turn(s) · ${a.commits ?? 0} commit(s) · ${a.files ?? 0} file(s) +${a.insertions ?? 0} −${a.deletions ?? 0}${typeof a.cost_usd === 'number' ? ` · ~$${a.cost_usd.toFixed(2)}` : ''}`
    : `${esc(a.branch)} · not started`;
  const ck = a.check;
  const check = ck ? `<details class="check"><summary class="${ck.status === 'pass' ? 'check-pass' : 'check-fail'}">check ${ck.status === 'pass' ? 'passed' : ck.status === 'fail' ? `failed${ck.exit_code != null ? ` (exit ${esc(ck.exit_code)})` : ''}` : "couldn't run"}${typeof ck.ms === 'number' ? ` in ${(ck.ms / 1000).toFixed(1)} s` : ''}${ck.merges === false ? ' · <span class="warn-text">doesn\'t merge cleanly</span>' : ck.merges === true ? ' · merges cleanly' : ''}${ck.head && a.head && ck.head !== a.head ? ' · <span class="warn-text">older than its last commit</span>' : ''}</summary><div class="muted" style="font-size:0.78rem;">${esc(ck.command)}</div><pre class="tail">${esc(ck.tail || '')}</pre></details>` : '';
  const paths = (a.paths || []).length ? `<details><summary class="muted" style="font-size:0.82rem;cursor:pointer;">What it changed</summary><ul class="paths">${a.paths.map((p) => `<li>${esc(p)}</li>`).join('')}</ul></details>` : '';
  const id = a.id || a.agent;
  return `<div class="card attempt${picked ? ' picked' : ''}" data-attempt="${esc(id)}">
    <div class="a-head"><span class="dot ${esc(state)}"></span><strong>${esc(id)}</strong>${a.model ? `<span class="pill">${esc(a.model)}</span>` : ''}${picked ? '<span class="pill">★ picked</span>' : ''}</div>
    <div class="a-meta">${meta}</div>
    ${a.error ? `<div class="error" style="font-size:0.85rem;">${esc(a.error)}</div>` : ''}
    ${a.task && a.status === 'done' && !a.commits ? '<div class="warn-text" style="font-size:0.82rem;">It hasn\'t changed anything yet.</div>' : ''}
    ${check}
    <div class="a-live" hidden></div>
    <div class="a-answer"></div>
    ${paths}
    <div class="row" style="margin-top:2px;">
      ${a.head ? `<button type="button" class="btn" data-act="diff" data-attempt="${esc(id)}" data-cmd="effort-diff" data-tip="What it changed, file by file — against the base, or against another attempt">Changes</button>` : ''}
      ${a.worktree && !a.by_hand && e.status !== 'closed' ? `<button type="button" class="btn" data-act="open-wt" data-path="${esc(a.worktree)}" data-cmd="none" data-tip="Open its worktree in your editor (code_editor in config.json; VS Code by default)">Open</button>` : ''}
      ${several && !picked && (a.task || a.by_hand) ? `<button type="button" class="btn" data-act="pick" data-attempt="${esc(id)}" data-cmd="effort-pick" data-tip="Make this attempt the one that becomes the pull request">Pick</button>` : ''}
    </div>
    ${a.task && e.status !== 'closed' ? `<textarea data-more="${esc(id)}" placeholder="More for ${esc(id)} (it picks up its own conversation)"></textarea>
    <div><button type="button" class="btn" data-act="continue" data-attempt="${esc(id)}" data-cmd="effort-continue" data-tip="Another turn of this attempt, in its own worktree">Continue</button></div>` : ''}
  </div>`;
}

function triageHtml(e) {
  const t = e.triage;
  const none = !(e.attempts || []).length;
  if (!t) {
    return none ? `<div class="section"><h3>Triage</h3><p class="muted">Nothing's been sized or chosen yet.</p>
      <button type="button" class="btn btn-primary" data-act="triage" data-cmd="effort-triage" data-tip="An agent reads the code it would touch (only reading) and recommends a shape">Size it</button>${shapeChooserHtml()}</div>` : '';
  }
  if (t.status !== 'done') {
    return `<div class="section"><h3>Triage</h3><p class="error">${esc(t.error || 'no verdict')}</p>${none ? `<button type="button" class="btn" data-act="triage" data-cmd="effort-triage" data-tip="Size it again">Size it again</button>${shapeChooserHtml()}` : ''}</div>`;
  }
  const v = t.verdict || {};
  const rec = t.recommendation || {};
  const recText = rec.shape === 'compete' ? `Compete: ${(rec.agents || []).join(', ')}` : rec.shape === 'solo_review' ? `Solo + review: ${(rec.agents || []).join(', ')}, reviewed by ${rec.reviewer}` : `Solo: ${(rec.agents || []).join(', ')}`;
  const cost = t.costs && t.costs[rec.shape] ? `${t.costs[rec.shape].runs}${typeof t.costs[rec.shape].usd === 'number' ? ` — about $${t.costs[rec.shape].usd.toFixed(2)}` : ''}` : '';
  return `<div class="section verdict"><h3>Triage <span class="muted" style="font-weight:normal;">by ${esc(t.agent)}</span></h3>
    <p><strong>${esc(SHAPES[v.shape] || v.shape)}</strong> · design ${esc(v.design || '?')} · about ${esc(v.files ?? '?')} file(s) · open: ${esc(v.open || '?')}</p>
    <p>${esc(v.reasons || '')}</p>
    ${(v.areas || []).length ? `<p class="muted" style="font-size:0.85rem;">Areas: ${esc(v.areas.join('; '))}</p>` : ''}
    ${(v.risks || []).length ? `<p class="muted" style="font-size:0.85rem;">Risks: ${esc(v.risks.join('; '))}</p>` : ''}
    <p>Recommended: <strong>${esc(recText)}</strong>${cost ? ` <span class="muted">(${esc(cost)})</span>` : ''}${rec.note ? ` <span class="warn-text">${esc(rec.note)}</span>` : ''}</p>
    ${none ? `<div class="row"><button type="button" class="btn btn-primary" data-act="take" data-cmd="effort-take" data-tip="Go with the recommendation: the agents start">Go with it</button></div>${shapeChooserHtml()}` : ''}
  </div>`;
}

function shapeChooserHtml() {
  return `<details style="margin-top:10px;"><summary class="muted" style="cursor:pointer;font-size:0.88rem;">Or choose another shape</summary>
    <div class="row"><select id="eShape"><option value="solo">Solo</option><option value="solo_review">Solo + review</option><option value="compete">Compete</option></select><span id="eShapeAgents">${shapeAgentsHtml('solo', 'e')}</span>
    <button type="button" class="btn" data-act="shape" data-cmd="effort-shape" data-tip="Start with this shape instead">Start</button></div></details>`;
}

// The design: the thread beside the doc, and Approve.
function designHtml(e) {
  const d = e.design;
  const started = (e.attempts || []).some((a) => a.task);
  if (!d) {
    if (started || e.status !== 'open') return '';
    const wanted = e.triage && e.triage.verdict && e.triage.verdict.design;
    if (!wanted || wanted === 'no') return '';
    return `<div class="section"><h3>Design</h3><p class="muted" style="font-size:0.88rem;">The triage says a design is ${esc(wanted)}: the agents discuss it with you, reading the code, and an editor writes it up as a doc on its own branch.</p>
      <button type="button" class="btn" data-act="design-start" data-cmd="effort-design-start" data-tip="Start the design discussion: each agent proposes an approach, reading the code (only reading); the editor writes the doc">Discuss a design first</button></div>`;
  }
  const thread = (d.thread || []).map((m) => `<div class="msg msg-${esc(m.kind)}${m.from === 'you' ? ' mine' : ''}"><div class="from">${esc(m.from)}${m.kind === 'edit' ? ' · edited the doc' : m.kind === 'error' ? ' · failed' : ''}</div><div class="answer">${md(m.text)}</div></div>`).join('') || '<p class="muted">No messages yet.</p>';
  const approved = d.approved;
  const warn = (d.warnings || []).map((w) => `<div class="warn-text" style="font-size:0.82rem;">⚠ ${esc(w)}</div>`).join('');
  return `<div class="section"><h3>Design <span class="muted" style="font-weight:normal;">${esc(d.doc || '')} on ${esc(d.branch || '')}${approved ? ` · approved${approved.commit ? ` at ${esc(String(approved.commit).slice(0, 9))}` : ''}` : ''}</span></h3>
    <div class="design">
      <div class="d-thread"><div class="msgs">${thread}</div>
        ${approved || started || e.status !== 'open' ? '' : `<textarea id="designMsg" placeholder="Your message: a question, a constraint, a choice between their proposals…"></textarea>
        <div class="row"><button type="button" class="btn btn-primary" data-act="design" data-cmd="effort-design" data-tip="Each agent replies in turn (reading the code, only reading), then the editor updates the doc">Send</button>
          <label style="font-size:0.85rem;"><input type="checkbox" id="designEdit" checked> then update the doc</label></div>`}
      </div>
      <div class="d-doc">${d.text ? `<div class="answer">${md(d.text)}</div>` : '<p class="muted">The doc isn\'t written yet.</p>'}
        ${warn}
        ${!approved && d.written && !started && e.status === 'open' ? `<div class="row"><button type="button" class="btn btn-primary" data-act="approve" data-cmd="effort-approve" data-tip="Approve the doc: the attempts start from its commit, follow it, and the pull request carries it">Approve</button></div>` : ''}
      </div>
    </div></div>`;
}

// Compare: check, reviews, the judge.
function compareHtml(e, now) {
  const ran = now.filter((a) => a.task || a.by_hand);
  if (!ran.length || e.status !== 'open') return '';
  const several = ran.length > 1;
  const round = roundOf(e);
  const letters = (e.letters || {})[String(round)] || {};
  const legend = Object.keys(letters).length ? `<p class="muted" style="font-size:0.82rem;">Letters this round: ${Object.entries(letters).map(([l, id]) => `${esc(l)} = ${esc(id)}`).join(', ')}</p>` : '';
  const reviews = (e.reviews || []).filter((r) => roundOf(r) === round).map((r) => `<details class="review" ${r.status === 'done' ? '' : 'open'}><summary><strong>${esc(r.reviewer)}</strong>'s review${r.letter ? ` <span class="muted">(its own attempt is ${esc(r.letter)})</span>` : ''}${r.addressed ? ' · <span class="check-pass">addressed</span>' : ''}</summary>${r.status === 'done' ? `<div class="answer">${md(r.text)}</div>` : `<div class="error">${esc(r.error || r.status)}</div>`}</details>`).join('');
  const j = e.judgement && roundOf(e.judgement) === round ? e.judgement : null;
  const judged = !j ? '' : j.status !== 'done' ? `<div class="error">The judge failed: ${esc(j.error || '')}</div>`
    : `<ol class="ranking">${(j.ranking || []).map((id) => `<li${id === j.best ? ' class="best"' : ''}><strong>${esc(id)}</strong>${j.scores && j.scores[id] != null ? ` <span class="pill">${esc(j.scores[id])}/10</span>` : ''}${id === j.best ? ' <span class="pill">best</span>' : ''}<div class="answer" style="font-size:0.88rem;">${md((j.reasons || {})[id] || '')}</div></li>`).join('')}</ol><p class="muted" style="font-size:0.8rem;">Judged by ${esc(j.judge || j.model || '')}${j.at ? ` · ${esc(String(j.at).slice(0, 16).replace('T', ' '))}` : ''}</p>`;
  const reviewer = several ? '' : `${e.reviewer ? '' : `<select id="rvWho">${agentOptions((AGENTS || []).find((a) => ready(a) && a.name !== ran[0].agent)?.name, true)}</select>`}`;
  return `<div class="section"><h3>Compare</h3>
    <div class="row" style="margin-top:0;">
      <button type="button" class="btn" data-act="check" data-cmd="effort-check" data-tip="Run the repository's check (build, tests) in each attempt's worktree, and see whether each merges cleanly — it runs the agents' code on your machine">Check</button>
      <span class="sep"></span>
      <button type="button" class="btn" data-act="review" data-cmd="effort-review" data-tip="${several ? 'Each agent reviews the others\' attempts (reading only): what each does well, what\'s wrong, what it would take' : 'Another agent reviews this attempt (reading only)'}">${several ? 'Cross-review' : e.reviewer ? `Review by ${esc(e.reviewer)}` : 'Review by'}</button>${reviewer}
      <label style="font-size:0.85rem;"><input type="checkbox" id="rvAddress"> then each addresses its review</label>
      ${several ? `<span class="sep"></span><input type="text" id="judgeModel" placeholder="judge: anthropic, openai:gpt-5…" value="${esc(e.judge || (j && j.judge) || '')}" spellcheck="false" style="width:220px;">
      <button type="button" class="btn" data-act="judge" data-cmd="effort-judge" data-tip="A model ranks the attempts, blind: from the goal, each one's changes, check and the reviews">${j ? 'Judge again' : 'Judge'}</button>` : ''}
    </div>
    ${legend}${reviews}${judged}</div>`;
}

// Converge: synthesize, or your own branch (Pick is on each attempt).
function convergeHtml(e, now) {
  const ran = now.filter((a) => a.task || a.by_hand);
  if (ran.length < 2 || e.status !== 'open' || (e.result && (e.shipped || []).length)) return '';
  const j = e.judgement && roundOf(e.judgement) === roundOf(e) && e.judgement.status === 'done' ? e.judgement : null;
  const best = (j && j.best) || (e.result && e.result.agent) || '';
  const bestAgent = (ran.find((a) => (a.id || a.agent) === best) || {}).agent;
  const hasSynth = ran.some((a) => a.id === 'synth');
  return `<div class="section"><h3>Converge</h3>
    <p class="muted" style="font-size:0.85rem;margin-top:0;">Pick an attempt above, or combine them: a synthesis starts from one and folds in what's better in the others (it's another attempt, checked and judged like them); or combine them yourself on a branch of yours.</p>
    <div class="row">
      ${hasSynth ? '' : `<label for="synFrom">Synthesize from</label><select id="synFrom">${ran.map((a) => `<option value="${esc(a.id || a.agent)}" ${(a.id || a.agent) === best ? 'selected' : ''}>${esc(a.id || a.agent)}</option>`).join('')}</select>
      <label for="synBy">by</label><select id="synBy">${agentOptions(bestAgent || ran[0].agent)}</select>
      <button type="button" class="btn" data-act="synthesize" data-cmd="effort-synthesize" data-tip="A new attempt, synth: the agent starts from that attempt and folds in what's better in the others, with the reviews and the judge's notes">Synthesize</button>
      <span class="sep"></span>`}
      <button type="button" class="btn" data-act="use-branch" data-cmd="effort-use-branch" data-tip="You combined the attempts yourself (cherry-picks, edits) on a branch of yours: it becomes the result. Lexi never changes or deletes it">Use my branch…</button>
    </div></div>`;
}

// The next round, once something's shipped.
function roundHtml(e) {
  if (!(e.shipped || []).length || e.status !== 'open') return '';
  const several = new Set((e.attempts || []).map((a) => a.agent)).size > 1;
  return `<div class="section"><h3>Next round</h3>
    <textarea id="roundMsg" placeholder="What this round should do (optional with review comments): the result's agent carries on, in its own conversation"></textarea>
    <div class="row">
      <label style="font-size:0.85rem;"><input type="checkbox" id="roundComments" checked> with the pull request's new review comments</label>
      ${several ? '<label style="font-size:0.85rem;"><input type="checkbox" id="roundCompete"> compete again (each agent, from the result)</label>' : ''}
      <button type="button" class="btn btn-primary" data-act="round" data-cmd="effort-round" data-tip="Start the next round from the result: the review comments and your prompt go to its agent (or every agent, competing)">Start round ${roundOf(e) + 1}</button>
    </div></div>`;
}

function shipHtml(e) {
  const shipped = (e.shipped || []).map((s) => `<li>${esc(s.branch)} → ${esc(s.remote)} · ${esc(s.files)} file(s) +${esc(s.insertions)} −${esc(s.deletions)}${s.squash ? ' · squashed' : ''}${s.pr && s.pr.url ? ` · <code>${esc(s.pr.url)}</code> <button type="button" class="link-btn" data-copy="${esc(s.pr.url)}" data-cmd="none" data-tip="Copy the pull request's link">Copy</button>` : ''}</li>`).join('');
  const now = (e.attempts || []).filter((a) => (a.round || 1) === (e.round || 1));
  const ready = now.some((a) => (a.commits || 0) > 0) && (now.length < 2 || e.result);
  return `<div class="section"><h3>Ship</h3>
    ${shipped ? `<ul style="padding-left:18px;margin:0 0 8px;">${shipped}</ul>` : ''}
    ${ready ? `<button type="button" class="btn btn-primary" data-act="preview" data-cmd="effort-preview" data-tip="See what would be pushed, and the pull request's title and description, before anything leaves your machine">${shipped ? 'Ship what\'s new…' : 'Prepare the pull request…'}</button>` : `<p class="muted" style="font-size:0.88rem;">${now.length > 1 && !e.result ? 'Pick an attempt first.' : 'Nothing to ship yet.'}</p>`}
    <div id="shipForm"></div></div>`;
}

function showEffort(repo, e) {
  REPO = repo;
  EFFORT = e;
  current = null;
  $('newTask').hidden = true;
  $('taskView').hidden = true;
  $('effortForm').hidden = true;
  const view = $('effortView');
  view.hidden = false;
  const steps = stepClass(e);
  const now = (e.attempts || []).filter((a) => (a.round || 1) === (e.round || 1));
  const several = now.length > 1;
  const unstarted = now.some((a) => !a.task && !a.by_hand);
  const closed = e.status === 'closed';
  view.innerHTML = `<div class="task-head"><h2>${esc((e.goal || '').split('\n')[0])}</h2>
      ${closed ? '' : `<button type="button" class="btn" data-act="budget" data-cmd="effort-budget" data-tip="What it's cost so far (the agents' own reports), and a budget: a step that would pass it is refused">Budget…</button>
      <button type="button" class="btn" data-act="close" data-cmd="effort-close" data-tip="Remove its worktrees and its lexi/… branches (the pull request's branch stays)">Close</button>`}
      <button type="button" class="btn btn-danger" data-act="rm" data-cmd="effort-rm" data-tip="Delete the effort's record and its agents' tasks (closing it first)">Delete</button></div>
    <div class="task-meta">${esc(e.name)} · ${esc(repo.name)}, from ${esc(e.base.branch)} · ${esc(SHAPES[e.shape] || e.shape)}${e.reviewer ? `, reviewed by ${esc(e.reviewer)}` : ''} · round ${e.round || 1} · ${esc(e.status)} · cost ${costHtml(e)}</div>
    <ol class="stepper">${Object.entries(steps).map(([k, c]) => `<li class="${esc(c)}">${k}</li>`).join('')}</ol>
    <div id="effortLive" class="section" hidden></div>
    ${triageHtml(e)}
    ${designHtml(e)}
    ${now.length ? `<div class="section"><h3>${several ? 'Attempts' : 'The attempt'}</h3>
      ${unstarted && !closed && (!e.design || e.design.approved) ? `<p><button type="button" class="btn btn-primary" data-act="implement" data-cmd="effort-implement" data-tip="Run the attempts that haven't started">Start the agents</button></p>` : ''}
      ${unstarted && e.design && !e.design.approved ? '<p class="muted" style="font-size:0.88rem;">The agents start once you approve the design.</p>' : ''}
      <div class="attempts">${now.map((a) => attemptHtml(e, a, several)).join('')}</div>
    </div>` : ''}
    ${compareHtml(e, now)}
    ${convergeHtml(e, now)}
    ${now.length && !closed ? shipHtml(e) : ''}
    ${roundHtml(e)}`;
  // Each attempt's last answer, from its task.
  now.forEach(async (a) => {
    if (!a.task) return;
    try {
      const t = await api('POST', '/api/tasks/get', { id: a.task });
      const last = t.turns[t.turns.length - 1];
      const col = view.querySelector(`.attempt[data-attempt="${CSS.escape(a.id || a.agent)}"] .a-answer`);
      if (!col || !last) return;
      const denied = (last.denied || []).length
        ? `<div class="denied"><strong>⛔ The agent wasn't allowed to:</strong><ul class="timeline">${deniedHtml(last)}</ul></div>` : '';
      col.innerHTML = denied + (last.status === 'done' ? `<div class="answer">${md(last.text)}</div>` : `<div class="error">${esc(last.error || last.status)}</div>`);
    } catch { /* gone */ }
  });
  view.querySelector('#eShape')?.addEventListener('change', (ev) => { view.querySelector('#eShapeAgents').innerHTML = shapeAgentsHtml(ev.target.value, 'e'); });
  markRepos();
}

$('effortView').addEventListener('click', async (ev) => {
  const copy = ev.target.closest('[data-copy]');
  if (copy) { await navigator.clipboard.writeText(copy.dataset.copy); setStatus('Copied the link.', 'success'); return; }
  const b = ev.target.closest('button[data-act]');
  if (!b || !EFFORT || effortRunning) return;
  const repo = REPO.path;
  const name = EFFORT.name;
  const refresh = async (e) => { showEffort(REPO, e || await api('POST', '/api/efforts/get', { repo, name })); loadRepos(); };
  try {
    switch (b.dataset.act) {
      case 'triage': await runEffort('triage'); break;
      case 'take': {
        const e = await api('POST', '/api/efforts/shape', { repo, name, spec: {} });
        await refresh(e);
        await implementOrDesign(e);
        break;
      }
      case 'shape': {
        const shape = $('eShape').value;
        const spec = { shape };
        if (shape === 'compete') spec.agents = [...$('effortView').querySelectorAll('[data-compete]:checked')].map((c) => c.value);
        else spec.agents = [$('esoloAgent').value];
        if (shape === 'solo_review') spec.reviewer = $('ereviewerAgent').value;
        const e = await api('POST', '/api/efforts/shape', { repo, name, spec });
        await refresh(e);
        await implementOrDesign(e);
        break;
      }
      case 'implement': await runEffort('implement'); break;
      case 'continue': {
        const box = $('effortView').querySelector(`[data-more="${CSS.escape(b.dataset.attempt)}"]`);
        const prompt = box?.value.trim();
        if (!prompt) { setStatus('Write what it should do next.', 'error'); return; }
        await runEffort('continue', { prompt, agent: b.dataset.attempt });
        break;
      }
      case 'pick':
        await refresh(await api('POST', '/api/efforts/pick', { repo, name, attempt: b.dataset.attempt }));
        setStatus(`Picked ${b.dataset.attempt}.`, 'success');
        break;
      case 'diff': {
        const others = nowAttempts(EFFORT).filter((a) => a.head && (a.id || a.agent) !== b.dataset.attempt);
        const id = b.dataset.attempt;
        await showDiff({
          title: `${id}'s changes`,
          choices: [{ value: '', label: `against ${EFFORT.base.branch}` }, ...others.map((a) => ({ value: a.id || a.agent, label: `against ${a.id || a.agent}` }))],
          load: (against) => api('POST', '/api/efforts/diff', { repo, name, attempt: id, against: against || null }),
        });
        break;
      }
      case 'open-wt': await openPath(b.dataset.path, true); break;
      case 'design-start': await runEffort('design', { spec: {} }); break;
      case 'design': {
        const message = $('designMsg').value.trim();
        if (!message) { setStatus('Write your message to the agents.', 'error'); return; }
        await runEffort('design', { spec: { message, edit: $('designEdit').checked } });
        break;
      }
      case 'approve':
        await refresh(await api('POST', '/api/efforts/approve', { repo, name }));
        setStatus('Approved the design: the attempts start from it.', 'success');
        break;
      case 'check': await runCheck(); break;
      case 'review': {
        const spec = { address: $('rvAddress').checked };
        if ($('rvWho')) spec.reviewer = $('rvWho').value;
        await runEffort('review', { spec });
        break;
      }
      case 'judge': await runEffort('judge', { spec: { judge: $('judgeModel').value.trim() } }); break;
      case 'synthesize': await runEffort('synthesize', { spec: { from: $('synFrom').value, by: $('synBy').value } }); break;
      case 'use-branch': {
        const body = `<label for="ubBranch">Your branch</label><input type="text" id="ubBranch" spellcheck="false" style="width:100%;" placeholder="my-combined-fix">
          <p class="hint">A branch in ${esc(REPO.name)} where you combined the attempts (cherry-picks, edits) on top of ${esc(EFFORT.base.branch)}${(EFFORT.shipped || []).length ? ', or of what was shipped' : ''}. It joins this round as "yours" and is picked; Lexi never changes or deletes it.</p>`;
        const e = await openDialog({
          title: 'Use your branch', body, okLabel: 'Use it',
          onOpen: (dlg) => dlg.querySelector('#ubBranch').focus(),
          onOk: async (dlg) => {
            const branch = dlg.querySelector('#ubBranch').value.trim();
            if (!branch) throw new Error('Name the branch.');
            return api('POST', '/api/efforts/use-branch', { repo, name, branch });
          },
        });
        if (e) { await refresh(e); setStatus('Your branch is the result.', 'success'); }
        break;
      }
      case 'round': {
        const spec = { prompt: $('roundMsg').value.trim() || null, comments: $('roundComments').checked, compete: !!$('roundCompete')?.checked };
        await runEffort('round', { spec });
        break;
      }
      case 'preview': await previewShip(); break;
      case 'ship': await doShip(); break;
      case 'budget': await editBudget(); break;
      case 'close': {
        const unshipped = !(EFFORT.shipped || []).length;
        const ok = await confirmDialog('Close this effort?', unshipped
          ? "Nothing of it has been shipped: its worktrees and its lexi/… branches are deleted, with the agents' work on them."
          : "Its worktrees and lexi/… branches are deleted; the pull request's branch stays.", 'Close', unshipped);
        if (!ok) return;
        await refresh(await api('POST', '/api/efforts/close', { repo, name }));
        setStatus(`Closed ${name}.`, 'success');
        break;
      }
      case 'rm': {
        if (!await confirmDialog('Delete this effort?', `${name}'s record and its agents' tasks are deleted (its worktrees and lexi/… branches too, if it isn't closed).`, 'Delete', true)) return;
        await api('POST', '/api/efforts/rm', { repo, name });
        setStatus(`Deleted ${name}.`, 'success');
        await loadRepos();
        showEffortForm(REPOS.find((r) => r.path === repo) || REPO);
        break;
      }
      default: break;
    }
  } catch (err) {
    setStatus(String(err), 'error');
  }
});

// After choosing the shape: the agents start, unless the triage says it
// needs a design — then they discuss one first (as the CLI does).
async function implementOrDesign(e) {
  if (e.triage && e.triage.verdict && e.triage.verdict.design === 'needed' && !e.design) {
    setStatus('It needs a design first: the agents discuss it.', 'busy');
    await runEffort('design', { spec: {} });
  } else {
    await runEffort('implement');
  }
}

// Check: which command runs (a detected one is asked about), then run it.
async function runCheck() {
  const plan = await api('POST', '/api/efforts/check', { repo: REPO.path, name: EFFORT.name }).catch(() => null);
  const from = !plan ? 'none found: say how to check this repository'
    : plan.source === 'given' || plan.source === 'remembered' ? 'the one used last time'
      : plan.source === '.lexi.yaml' ? "the repository's .lexi.yaml" : `${plan.source} — check it's right`;
  const command = await openDialog({
    title: 'Check the attempts',
    body: `<label for="ckCmd">Command</label><input type="text" id="ckCmd" spellcheck="false" style="width:100%;font-family:var(--mono);" value="${esc(plan?.command || '')}" placeholder="cargo test">
      <p class="hint">${esc(from)}. It runs in each attempt's worktree, one after another — the agents' code, on your machine. The command is remembered for this repository.</p>`,
    okLabel: 'Run the check',
    onOpen: (dlg) => dlg.querySelector('#ckCmd').focus(),
    onOk: async (dlg) => {
      const c = dlg.querySelector('#ckCmd').value.trim();
      if (!c) throw new Error('Give the command.');
      return c;
    },
  });
  if (command) await runEffort('check', { spec: { command } });
}

async function editBudget() {
  const e = EFFORT;
  const body = `<p>So far: ${costHtml(e)}. Agents that don't report a cost (Codex) aren't counted.</p>
    <label for="bUsd">Budget in dollars (empty: none)</label><input type="number" id="bUsd" min="0" step="0.5" value="${typeof e.budget_usd === 'number' ? e.budget_usd : ''}">`;
  const saved = await openDialog({
    title: 'Budget', body, okLabel: 'Save',
    onOk: async (dlg) => {
      const raw = dlg.querySelector('#bUsd').value.trim();
      return api('POST', '/api/efforts/budget', { repo: REPO.path, name: e.name, usd: raw === '' ? null : Number(raw) });
    },
  });
  if (saved) { showEffort(REPO, saved); setStatus('Saved the budget.', 'success'); }
}

async function previewShip() {
  let plan;
  try { plan = await api('POST', '/api/efforts/ship', { repo: REPO.path, name: EFFORT.name, spec: { dry_run: true } }); } catch (err) { setStatus(String(err), 'error'); return; }
  const first = !(EFFORT.shipped || []).length;
  $('shipForm').innerHTML = `<div class="card ship-form" style="margin-top:10px;">
    <div class="muted" style="font-size:0.88rem;">${esc(plan.agent)}'s work: ${plan.commits} commit(s), ${plan.files} file(s) +${plan.insertions} −${plan.deletions} → <strong>${esc(plan.branch)}</strong> on ${esc(plan.remote)}, into ${esc(plan.base)}${plan.pr && plan.pr.url ? ` (updates ${esc(plan.pr.url)})` : ''}</div>
    ${first ? `<label for="sTitle">Title</label><input type="text" id="sTitle" value="${esc(plan.title)}">
    <label for="sBody">Description</label><textarea id="sBody">${esc(plan.body)}</textarea>
    <label for="sBranch">The pull request's branch</label><input type="text" id="sBranch" value="${esc(plan.branch)}" spellcheck="false">` : ''}
    <div class="row">
      <label><input type="checkbox" id="sSquash" checked> One commit by you, the agent as co-author</label>
      ${first ? '<label><input type="checkbox" id="sPr" checked> Open the pull request</label><label><input type="checkbox" id="sDraft"> As a draft</label>' : ''}
    </div>
    <div class="row"><button type="button" class="btn btn-primary" data-act="ship" data-cmd="effort-ship" data-tip="Push the branch to your remote and open the pull request (asks first)">${first ? 'Push and open PR' : 'Push'}</button></div>
  </div>`;
}

async function doShip() {
  const first = !(EFFORT.shipped || []).length;
  const spec = { squash: $('sSquash').checked };
  if (first) {
    spec.title = $('sTitle').value.trim();
    spec.body = $('sBody').value;
    spec.branch = $('sBranch').value.trim();
    spec.pr = $('sPr').checked;
    spec.draft = $('sDraft').checked;
  }
  const where = `${spec.branch || 'the pull request\'s branch'}`;
  if (!await confirmDialog('Push it?', `Lexi pushes ${where} to your remote${first && spec.pr ? ' and opens the pull request with GitHub\'s CLI' : ''}. This is the one step that leaves your machine.`, first ? 'Push and open PR' : 'Push')) return;
  setStatus('Pushing…', 'busy');
  const r = await api('POST', '/api/efforts/ship', { repo: REPO.path, name: EFFORT.name, spec });
  (r.warnings || []).forEach((w) => setStatus(w, 'warn'));
  setStatus(r.pr && r.pr.url ? `Pushed ${r.branch}: ${r.pr.url}` : `Pushed ${r.branch}.`, r.warnings && r.warnings.length ? 'warn' : 'success');
  showEffort(REPO, await api('POST', '/api/efforts/get', { repo: REPO.path, name: EFFORT.name }));
  loadRepos();
}

/// The live area for one agent (an attempt's column, else a block in the
/// effort's live panel).
function liveFor(who) {
  const view = $('effortView');
  const col = view.querySelector(`.attempt[data-attempt="${CSS.escape(who)}"] .a-live`);
  const make = (host) => {
    const el = document.createElement('div');
    el.className = 'live-who';
    el.innerHTML = `${host === col ? '' : `<strong>${esc(who)}</strong>`}<div class="plan" hidden></div><ul class="timeline"></ul><div class="answer live-text"></div><span class="muted live-state" style="font-size:0.8rem;">Starting…</span>`;
    host.appendChild(el);
    host.hidden = false;
    return el;
  };
  if (col) return col.querySelector('.live-who') || make(col);
  const panel = $('effortLive');
  return [...panel.querySelectorAll('.live-who')].find((x) => x.dataset.who === who) || (() => { const el = make(panel); el.dataset.who = who; return el; })();
}

const EFFORT_BUSY = {
  triage: 'Sizing it…', implement: 'The agents are working…', continue: 'Working…', design: 'The agents are discussing the design…',
  check: 'Checking the attempts…', review: 'The agents are reviewing…', judge: 'The judge is reading the attempts…',
  synthesize: 'Synthesizing…', round: 'The next round is running…',
};
async function runEffort(what, { prompt, agent, spec } = {}) {
  const repo = REPO.path;
  const name = EFFORT.name;
  const requestId = `effort-${Date.now()}`;
  effortRunning = { requestId };
  const panel = $('effortLive');
  panel.hidden = false;
  panel.innerHTML = `<div class="row" style="margin-top:0;"><button type="button" class="btn btn-danger" id="effortStop" data-cmd="none" data-tip="Stop (the agents' unfinished turns aren't kept)">Stop</button><span class="muted">${esc(what === 'continue' ? `${agent || 'The agents'} working…` : EFFORT_BUSY[what])}</span></div>`;
  $('effortStop').addEventListener('click', () => { invoke('cancel_request', { requestId }); setStatus('Stopping…', 'busy'); });
  setStatus(EFFORT_BUSY[what] || 'Working…', 'busy');
  const ch = new Channel();
  ch.onmessage = (raw) => {
    try {
      const ev = JSON.parse(raw);
      onEvent(liveFor(ev.who || 'agent'), ev);
    } catch { /* not ours */ }
  };
  try {
    const e = await invoke('effort_run', { req: { repo, name, what, prompt, agent, spec }, onEvent: ch, requestId });
    effortRunning = null;
    showEffort(REPO, e);
    const now = (e.attempts || []).filter((a) => (a.round || 1) === (e.round || 1));
    if (what === 'triage') {
      setStatus(e.triage && e.triage.status === 'done' ? 'Sized: see the recommendation.' : `The triage gave no verdict: ${e.triage?.error || ''}`, e.triage?.status === 'done' ? 'success' : 'error');
    } else if (what === 'check') {
      const bad = now.filter((a) => a.check && a.check.status !== 'pass');
      setStatus(bad.length ? `Checked: ${bad.map((a) => a.id || a.agent).join(', ')} didn't pass.` : 'Checked: every attempt passed.', bad.length ? 'warn' : 'success');
    } else if (what === 'judge') {
      const j = e.judgement || {};
      setStatus(j.status === 'done' ? `Judged: ${j.best} is best.` : `The judge failed: ${j.error || ''}`, j.status === 'done' ? 'success' : 'error');
    } else if (what === 'design') {
      const last = (e.design?.thread || []).slice(-1)[0];
      setStatus(last && last.kind === 'error' ? `${last.from}: ${last.text}` : 'The design moved on: read the replies and the doc.', last && last.kind === 'error' ? 'warn' : 'success');
    } else if (what === 'review') {
      const failed = (e.reviews || []).filter((r) => roundOf(r) === roundOf(e) && r.status !== 'done');
      setStatus(failed.length ? `${failed.map((r) => r.reviewer).join(', ')}: the review failed.` : 'Reviewed.', failed.length ? 'warn' : 'success');
    } else {
      const failed = now.filter((a) => a.status && a.status !== 'done');
      setStatus(failed.length ? `${failed.map((a) => a.id || a.agent).join(', ')}: the turn failed.` : 'The agents finished.', failed.length ? 'warn' : 'success');
    }
  } catch (err) {
    effortRunning = null;
    const msg = String(err);
    setStatus(msg === 'stopped' ? "Stopped: the unfinished turns weren't kept." : msg, msg === 'stopped' ? 'warn' : 'error');
    try { showEffort(REPO, await api('POST', '/api/efforts/get', { repo, name })); } catch { /* gone */ }
  }
  loadRepos();
}

// --- themes (themes.json in the Lexi home, shared with the Studio) -------
let THEMES = {};
let THEME_ORDER = [];
let THEME_VARS = [];
let currentTheme = '';
window.LexiUI.onSchemeChange(() => THEMES[currentTheme]);
function applyTheme(id) {
  const t = THEMES[id];
  if (!t) return;
  currentTheme = id;
  window.LexiUI.applyThemeVars(id, t, THEME_VARS);
}
async function loadThemes() {
  try {
    const data = await api('GET', '/api/themes');
    THEMES = {};
    THEME_ORDER = [];
    (data.themes || []).forEach((t) => { if (t && typeof t.id === 'string' && t.vars) { THEMES[t.id] = t; THEME_ORDER.push(t.id); } });
    THEME_VARS = [...new Set(Object.values(THEMES).flatMap((t) => Object.keys(t.vars)))];
    if (data.selected) applyTheme(data.selected);
    if (data.warning) setStatus(data.warning, 'warn');
  } catch (err) {
    setStatus(`Couldn't load the themes: ${err}`, 'error');
  }
}

// --- settings -------------------------------------------------------------
const NUMBER_SETTINGS = [
  ['agents_parallel', 'Agents at once', 'how many agents run at the same time (an effort\'s attempts, reviews); from 1', 1],
  ['agent_tasks_keep', 'Tasks kept', 'the most recent tasks kept (an effort\'s are kept with it); 0 keeps them all', 0],
  ['agent_diff_chars', 'Diff a judge reads', 'how much of each attempt\'s changes a judge or reviewer reads, in characters', 0],
  ['effort_check_timeout', 'Check time limit', 'seconds a check may run in each attempt; 0 = no limit', 0],
];
async function showSettings() {
  let data;
  try { data = await api('GET', '/api/settings'); } catch (err) { setStatus(String(err), 'error'); return; }
  const s = data.settings;
  const d = data.defaults || {};
  const body = document.createElement('div');
  const editor = Array.isArray(s.code_editor) ? s.code_editor.join(' ') : (s.code_editor || '');
  const trustedHtml = (list) => (list.length
    ? `<ul class="trusted-list">${list.map((p) => `<li><span title="${esc(p)}">${esc(p)}</span><button type="button" class="link-btn" data-untrust="${esc(p)}" data-path="${esc(p)}" data-cmd="untrust" data-tip="Agents may no longer work in this folder (you're asked again next time)">Remove</button></li>`).join('')}</ul>`
    : '<p class="hint">None yet: you\'re asked the first time agents work in a folder.</p>');
  body.innerHTML = `<div class="settings-grid">${NUMBER_SETTINGS.map(([k, label, hint, min]) => `<label for="set-${k}">${esc(label)}</label><input type="number" id="set-${k}" data-setting="${k}" min="${min}" step="1" value="${esc(s[k] ?? '')}" placeholder="${esc(d[k] ?? '')}"><p class="hint">${esc(hint)}${d[k] != null ? ` (default ${esc(d[k])})` : ''}</p>`).join('')}
      <label for="set-code_editor">Your editor</label><input type="text" id="set-code_editor" data-setting="code_editor" value="${esc(editor)}" placeholder="VS Code" spellcheck="false"><p class="hint">the command Open uses (the folder goes last): <code>cursor</code>, <code>zed</code>, <code>open -a Xcode</code>; empty: VS Code</p>
    </div>
    <label>Theme <span class="muted">— shared with the Lexi app (themes.json in your Lexi folder)</span></label>
    <div class="theme-grid">${THEME_ORDER.map((id) => `<button type="button" class="theme-card${id === currentTheme ? ' selected' : ''}" data-theme="${esc(id)}" data-cmd="theme" data-tip="Use the ${esc(THEMES[id].name || id)} theme"><div class="theme-swatch" style="background:${esc(themeValue(THEMES[id].swatch, 'background') || themeValue(THEMES[id].vars['--accent']))}"></div><div class="theme-label">${esc(THEMES[id].name || id)}</div></button>`).join('')}</div>
    <label>Folders agents may work in</label><div id="trustedBox">${trustedHtml(data.trusted || [])}</div>`;
  let theme = currentTheme;
  const before = currentTheme;
  body.addEventListener('click', async (e) => {
    const card = e.target.closest('.theme-card');
    if (card) {
      theme = card.dataset.theme;
      applyTheme(theme);
      body.querySelectorAll('.theme-card').forEach((c) => c.classList.toggle('selected', c === card));
      return;
    }
    const un = e.target.closest('[data-untrust]');
    if (un) {
      try {
        const left = await api('POST', '/api/untrust', { path: un.dataset.untrust });
        body.querySelector('#trustedBox').innerHTML = trustedHtml(left);
        setStatus(`Agents may no longer work in ${un.dataset.untrust}.`, 'success');
        loadRepos();
      } catch (err) { setStatus(String(err), 'error'); }
    }
  });
  const saved = await openDialog({
    title: 'Settings', body, okLabel: 'Save', className: 'medium',
    onOk: async (dlg) => {
      const patch = {};
      dlg.querySelectorAll('[data-setting]').forEach((el) => {
        const k = el.dataset.setting;
        const raw = el.value.trim();
        const was = k === 'code_editor' ? editor : String(s[k] ?? '');
        if (raw === was) return;
        patch[k] = raw === '' ? null : k === 'code_editor' ? raw : Number(raw);
      });
      if (theme !== before) patch.theme = theme;
      if (!Object.keys(patch).length) return true;
      await api('POST', '/api/settings', { patch });
      return true;
    },
  });
  if (saved) setStatus('Saved the settings.', 'success');
  else if (currentTheme !== before) applyTheme(before);
}
$('settingsBtn').addEventListener('click', showSettings);

// --- start ------------------------------------------------------------------
window.LexiUI.initStatus();
window.LexiUI.initExternalLinks((url) => api('POST', '/api/open-url', { url })
  .then(() => setStatus(`Opened ${new URL(url).host} in your browser.`, 'muted'))
  .catch((err) => setStatus(String(err), 'error')));
// Hover help; a `data-cmd` action's ">_" is its `lexi` command line.
window.LexiUI.initHoverHelp({
  commands: (el) => {
    const make = el.dataset.cmd && el.dataset.cmd !== 'none' && CLI_COMMANDS[el.dataset.cmd];
    if (!make) return null;
    const v = make(el);
    return typeof v === 'string' ? { cli: [v] } : v;
  },
});

(async () => {
  loadThemes();
  loadRepos();
  loadRecent();
  try {
    await loadAgents();
    fillAgentPicker();
  } catch (err) {
    setStatus(`Couldn't check the agents: ${err}`, 'error');
  }
})();
