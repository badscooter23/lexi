# Agents as Session Participants — Design

**Status:** accepted · 2026-11-29 · §14 answered as proposed · A1 (Claude Code, read-only) and A2 (Codex) implemented
**Scope:** coding agents (Claude Code, Codex, later others) as participants in
a chat session, beside plain models: how Lexi runs them, where they work,
what they see, what comes back, and how they're judged, in the runtime
(`lexi-host`), the CLI, Python and the desktop app.
**Builds on:** [session-design.md](session-design.md) (sessions, the carried
reply, judging and synthesis, retention) and
[provider-model-design.md](provider-model-design.md) (providers, bindings,
templates, API definitions).

## 1. Goal

A session sends one message to several **models** and compares their
answers. A plain model answers from what it was sent; it can't read your
code, run your tests or try three approaches before answering. A question
that needs that work ("why does this test fail on Windows?", "add retries to
the upload path") gets a better answer from a coding **agent**: Claude Code
or Codex, which plan, read files, run commands, edit, check and only then
answer, choosing the tools and calls each step needs.

The goal: an agent can be a session participant like any model. You pose
the question once; each agent works on it with everything it can do; their
answers (and the changes they made) come back side by side, and the judge
compares them. **Best of N agents, with a referee.** Models and agents can
be in the same session.

Lexi doesn't build an agent itself. It runs the vendors' agents headless,
signed in the way you already sign in to them, and keeps doing what it's
for: one question to many, side by side, judged.

**Non-goals (for now):** agents working on *different* tasks and messaging
each other (that's an orchestrator's job); a long-running agent process
between turns (each turn is one run, §3.4); agents as the judge or
synthesizer (§8); Lexi running tools for a plain model (client-side tool
use).

## 2. Concepts

| Term | Meaning |
|---|---|
| **Agent** | A coding agent Lexi runs as a child process: its own CLI (`claude`, `codex`), signed in with that CLI's own login |
| **Agent provider** | A provider whose binding is an agent API (`claude-code`, `codex`): a template like any other, with `transport: process` instead of a URL (§3.1) |
| **Run** | One agent turn: Lexi starts the CLI with the message, reads its events until it finishes, and saves the reply |
| **Agent session** | The agent's own conversation (Claude Code's `session_id`, Codex's thread): its memory between turns, which Lexi resumes (§5) |
| **Workspace** | The folder an agent works in: the session's folder, read-only, or a git worktree of its own (§4) |
| **Access** | What an agent may do there: `read` (look, run read-only commands) or `write` (edit, run commands that change files) |
| **Changes** | What a `write` agent did to its worktree in a turn: a diff, saved with its reply (§4.3) |

## 3. How an agent runs

### 3.1 A process transport, in the API definition

Today an API definition says how to call an HTTP API: auth, request body,
response paths, stream events. An agent API says the same things about a
command:

```yaml
# lexi-core/apis/claude-code.yaml (sketch)
name: claude-code
description: "Claude Code, headless (claude -p)"
transport: process
command: [claude, -p, --output-format, stream-json, --verbose]
args:                       # added when the value is there
  - { flag: --model, from: model }
  - { flag: --resume, from: agent_session }
  - { flag: --permission-mode, from: access, map: { read: plan, write: acceptEdits } }
  - { flag: --append-system-prompt, from: system }
  - { flag: --max-budget-usd, from: options.max_budget_usd }
prompt: { as: last_arg }
workdir: workspace
env:
  remove_unless_keyed: [ANTHROPIC_API_KEY, ANTHROPIC_AUTH_TOKEN]   # §6
  key_as: ANTHROPIC_API_KEY
events:                     # JSON Lines on stdout
  session_id: { match: { type: system, subtype: init }, path: session_id }
  delta:      { match: { type: stream_event }, path: event.delta.text }
  activity:
    match: { type: assistant }
    items_path: message.content
    item_filter: { type: tool_use }
    label: "{name} {input.file_path|input.command|input.pattern|input.url}"
  final:
    match: { type: result }
    text: result
    error: { if: is_error, text: errors }
    metadata:
      total_ms: duration_ms
      cost_usd: total_cost_usd
      turns: num_turns
      input_tokens: usage.input_tokens
      output_tokens: usage.output_tokens
      denied: permission_denials
```

Provider knowledge stays in YAML, as the project's rule asks. A new agent
(Muse, Gemini's CLI, a local one) is a definition and a template, not code.
The engine (`lexi-core`) gets a pure piece that turns a definition and a
request into an argv, an environment and a working directory, and another
that maps one event line to deltas, activity or the final reply. Both are
pinned by conformance cases (recorded JSONL in, expected reply out), like
the HTTP APIs. `lexi-host` gets the I/O: spawning, reading lines, time limits
and stopping.

A provider template names the binding, as with HTTP providers:

```yaml
# lexi-core/providers/claude-code.yaml (sketch)
apis: [{ api: claude-code }]
default_model: null           # the CLI's own default
tag_rules: { "*": [kind:agent, in:text, out:text, feature:tools] }
detect: { command: [claude, --version] }
setup: { … how to install and sign in … }
```

### 3.2 Claude Code

Verified against the CLI's `--help` (2.1.332) and its docs:

- **Run:** `claude -p "<message>" --output-format stream-json --verbose` in
  the workspace. Events are JSON Lines:
  - `system`/`init` carries `session_id`, `model`, `cwd`, `tools` and
    `permissionMode`.
  - `assistant` messages carry text and `tool_use` blocks.
  - `user` messages carry tool results.
  - `stream_event` partial text, with `--include-partial-messages`.
  - The final `result`: `subtype` (`success`, `error_max_turns`,
    `error_during_execution`, `error_max_budget_usd`, …), plus `result` (the
    answer), `is_error`, `duration_ms`, `num_turns`, `total_cost_usd`,
    `usage` and `permission_denials`. A failed run has `errors` instead of
    `result`.
  - The docs say to find `result` by `type`, since a notification can follow
    it.
- **Next turn:** `--resume <session_id>` continues the same session (the same
  id, unless `--fork-session`). Its `total_cost_usd` includes earlier turns'
  spend, so Lexi records the difference.
- **Access:**
  - `read` → `--permission-mode plan`: it reads and runs read-only tools,
    and edits stay blocked.
  - `write` → `acceptEdits`: edits and simple file commands run.
  - Anything that would ask for approval is denied (`--permission-prompts
    none`), and listed in `permission_denials`, which Lexi shows.
  - Lexi never uses `bypassPermissions`.
- **Limits:** `--max-budget-usd` and `--max-turns` (print mode) end a run
  with an error subtype. `total_cost_usd` is the CLI's estimate, not a bill.
- **Exit:** 0 on success. In-run failures, such as not being signed in,
  arrive as the `result`. SIGTERM ends a run (exit 143).

### 3.3 Codex

Verified against `codex exec --help` (codex-cli 0.147.0) and its
non-interactive docs:

- **Run:** `codex exec --json -C <workspace> "<message>"`. Events are JSON
  Lines:
  - `thread.started` carries `thread_id`.
  - `turn.started`.
  - `item.started` and `item.completed`, with an `item` that has an `id` and
    a `type`: `agent_message` (`text`), `command_execution` (`command`,
    `status`), file changes, MCP tool calls, web searches, plan updates and
    reasoning.
  - `turn.completed` carries `usage`: `input_tokens`,
    `cached_input_tokens`, `output_tokens` and `reasoning_output_tokens`.
  - `turn.failed` and `error`.
  - The answer is the last `agent_message`.
- **Next turn:** `codex exec resume <SESSION_ID> "<message>"`. It keeps the
  session's working directory and sandbox; `-C`, `--sandbox` and
  `--add-dir` go before `resume` to change them. *To verify in the first
  Codex step:* that `thread_id` is the id `resume` takes.
- **Access:**
  - `read` → `--sandbox read-only`, which is the default.
  - `write` → `--sandbox workspace-write`.
  - Never `danger-full-access` or `--dangerously-bypass-approvals-and-sandbox`.
- **Outside git:** `--skip-git-repo-check` when the workspace isn't a
  repository.
- **No system-prompt flag:** Lexi puts the session's system prompt before
  the first message.
- **Images:** `-i FILE` attaches images to the prompt (§5.3).

### 3.4 One run per turn

Each turn starts the CLI, sends the message, reads to the end and exits; the
next turn resumes the agent's session. That's the documented, stable
interface of both CLIs, and it fits Lexi's turn model (`send_turn` runs every
participant at once, then saves the turn). Long-lived modes exist:
- Claude Code's `--input-format stream-json`;
- Codex's experimental `app-server` and `mcp-server`.

They could later save start-up time or allow answering an agent's
questions mid-run (§14), but they're not needed to start.

## 4. Where an agent works

### 4.1 The session's folder

A session that has agents has a **workspace folder**: the project you're
asking about, chosen when you add the first agent (CLI `--workspace PATH`;
the app's folder picker), and kept in the session. Plain models ignore it.
For `read` agents, every agent works in that folder directly: they only
look, so they can share it.

### 4.2 A worktree per agent, to write

Agents that edit can't share a folder: their changes would collide, and you
couldn't compare them. With `write` access, Lexi gives each agent its own
**git worktree** of the workspace:

```
git -C <workspace> worktree add <worktrees>/<session>/<participant> -b lexi/<session>/<participant> HEAD
```

The worktree starts from what the workspace's HEAD was when the session
began, and stays the agent's across turns, so turn 2 builds on its own
turn 1. `write` needs the workspace to be a git repository. A plain folder
can only be read (§14).

### 4.3 Changes

After each `write` run, Lexi commits what the agent changed in its worktree
(`lexi: turn N`) and saves the turn's diff as a reply artifact:
`{type: diff, path, files, insertions, deletions}`, the diff file in the
session's `files/`. Then:
- each reply shows its changes;
- the judge can compare them (§8);
- **Apply** puts one agent's changes into your workspace. That's `git
  apply` of the diff, or merging its branch, and is refused if the
  workspace has uncommitted changes in those files.

Nothing reaches your workspace unless you apply it.

### 4.4 Cleaning up

Deleting a session removes its worktrees (`git worktree remove --force`) and
branches. Retention (keep N, the space limit) counts a session's worktrees in
its size, since they're its disk use; pinning keeps them.

## 5. What an agent sees

### 5.1 Each turn: the new message

A model participant is sent the whole shared thread every turn. An agent
keeps its own conversation (§3.2, §3.3), so Lexi sends only the new message
and resumes its session. The agent's memory includes its own tool calls and
results, which Lexi doesn't have and shouldn't resend.

### 5.2 The carried reply

When the turn's carried reply is the agent's own, there's nothing to add.
When the conversation continued from another participant (you chose it, or
the synthesis or the judge's pick), the agent's next message starts with it:

```
[The conversation continued from another answer to your last turn — Codex's:]
<that answer's text, and its diffstat if it made changes>

[The message]
<your message>
```

The agent sees what everyone else will build on, without being told to
switch to it. In a `write` session, the carried agent's changes aren't
copied into the others' worktrees; each keeps its own line of work (§14).

### 5.3 The system prompt and images

- **System prompt:** Claude Code gets it with `--append-system-prompt`, as an
  addition to its own. Codex gets it before the first message.
- **Images:** a carried image reply is saved into the agent's workspace under
  `.lexi/` (ignored by git) and named in the message. Codex also gets it with
  `-i`. Attachments in turns (session step 8) work the same way.

### 5.4 Context limits

Agents manage their own context (Claude Code compacts on its own). Lexi's
near-the-limit notice, compress and prune (session §3.6) don't apply to
them: `session usage` lists an agent as "managed by the agent".

## 6. Signing in and paying

An agent uses **its CLI's own sign-in**: a Claude subscription (Pro, Max,
Team) for Claude Code, a ChatGPT sign-in for Codex, or whatever account the
CLI is set up with. Lexi never reads or stores those credentials. This also
covers using a subscription rather than an API key, the idea we set aside
in #75.

The trap is the environment:
- Claude Code in `-p` mode always uses `ANTHROPIC_API_KEY` when it's set,
  ahead of the subscription.
- Codex uses `CODEX_API_KEY`.
- Lexi's own environment may have those set (they're the variables the
  `anthropic` and `openai` providers read).

So an agent run's environment is Lexi's minus those variables
(`env.remove_unless_keyed`), and the agent uses its sign-in.

To bill an API key instead, give the agent provider a Lexi key
(`claude-code#work`). Lexi then passes that key as the variable the
definition names (`env.key_as`), and the run is charged to it. The
participant's label says which it is: `claude-code` (sign-in) or
`claude-code#work` (key).

Each reply records the CLI's cost estimate when it gives one (Claude Code's
`total_cost_usd`; Codex reports tokens only). The judge, synthesizer,
compress and new-from-summary stay plain models, with their usual keys.

## 7. Events, replies and stats

| From the run | Becomes |
|---|---|
| start | `SessionEvent::Started` |
| partial text | `Delta` (live text in the reply tab) |
| a tool call / command / file change | `Activity`: "Read src/upload.rs", "Ran cargo test", "Edited 3 files" |
| a denied action | `Activity` (⚠) and the reply's `denied` list |
| the final event | `Done`, with the reply |

An agent reply has the usual fields and stats (`total_ms`, tokens where
reported) plus:
- `agent`: `{session_id, workspace, access, turns, cost_usd}`;
- `steps`: the activity list, kept so the app can show what it did;
- `changes`: the diff artifact (§4.3).

`first_token_ms` is the time to the first text, as for models. The
session's participant keeps `agent_session` (the id to resume).

**Stop** kills the run's whole process group (on Windows, a job object), and
the turn isn't saved, as for models. The agent's own session may have
recorded part of the run; the next turn resumes from there.

**Time limits:**
- `request_timeout` is the longest an agent may go without sending an event.
  Agents emit events as they work, so a long, busy run isn't cut off.
- A participant's `max_turns` and `max_budget_usd` (where the CLI has them)
  bound a run.

Several agents running at once are heavy (CPU, memory, build caches), so
the session sends to at most `agents_parallel` agents at a time (default 2).
Models aren't limited.

## 8. Judging and synthesis

The judge and synthesizer are unchanged: plain models reading the turn. For
an agent's reply they get:
- its final answer;
- a short "what it did" from its steps (files read, commands run);
- when it made changes, the diffstat and the diff, cut to a size limit
  (`agent_diff_chars`, default 20,000, "…" past it).

The judge's instructions get a line about weighing changes ("a working,
minimal change beats a long explanation"). An agent as judge, one that could
run the tests on each candidate, is a later idea (§14).

## 9. The session record

What's added to `session.json` (version 1, still; new fields are optional):

```jsonc
{
  "workspace": { "path": "/Users/me/proj", "access": "read" },   // per session
  "participants": [
    { "id": "p2", "provider": "claude-code", "kind": "agent",
      "model": null, "agent_session": "5f0c…", "worktree": null,
      "settings": { "max_budget_usd": 2 } }
  ],
  "turns": [{ "replies": [{
    "participant": "p2", "status": "done", "text": "…",
    "agent": { "session_id": "5f0c…", "turns": 14, "cost_usd": 0.41 },
    "steps": [{ "kind": "read", "label": "Read src/upload.rs" }, …],
    "denied": [],
    "artifacts": [{ "type": "diff", "path": "files/t2-p2.diff",
                    "files": 3, "insertions": 41, "deletions": 7 }]
  }]}]
}
```

## 10. Surfaces

**CLI:**
- `lexi session new --with claude-code --with codex --with anthropic
  --workspace . [--access read|write]`;
- `session send` prints each agent's steps as they happen (one line each,
  `-q` to hide them) and its answer and diffstat at the end;
- `session apply --turn N --with p2` applies a reply's changes;
- `session show` lists steps and changes;
- `lexi agents` lists the agent CLIs found, their versions and whether each
  is signed in. It runs `claude auth status`, `codex login status` or the
  template's `detect`, never a paid call.

**Python:** the same through `lexi.sessions` (`workspace=`, `access=`,
`apply()`), and `lexi.agents.list()`.

**Desktop:**
- The **+** pick lists agents found on this machine (🤖, with "not signed
  in" when they aren't).
- A session with agents shows its folder and access above the composer.
- An agent's reply tab shows its live steps (collapsed to "14 steps: read 9
  files, ran 3 commands" when done), its answer, and a **Changes** view
  (files and the diff) with **Apply**.
- Setup: the Providers tab offers to add Claude Code or Codex when their CLI
  is installed, with the template's sign-in help.

## 11. Testing

CI never runs a real agent: that costs quota and needs a sign-in. Tests use
fake CLIs, small scripts on `PATH` that print recorded JSON Lines (taken from
real runs) and honour `--resume`, `-C` and the access flags enough to check
what Lexi passed. The event mapping is pinned by conformance cases
(`conformance/cases/agent/`). Real runs are a manual check before a release,
on the maintainer's own sign-ins.

## 12. Safety

- **Read-only by default.** `write` is chosen per session, and even then an
  agent writes only its own worktree.
- **No unattended approvals.** Anything an agent's permission mode would ask
  about is denied and reported. Lexi never passes a "skip permissions" or
  "no sandbox" flag, and refuses a definition that asks for one.
- **Trust.** Both CLIs skip their "do you trust this folder?" prompt when run
  headless. Lexi asks once per folder instead ("Let agents work in
  ~/proj?"), remembered in `config.json`.
- **Keys.** Lexi's provider keys stay out of an agent's environment unless
  you give the agent one (§6).
- **The judge's input.** Diffs and steps are data in the judge's prompt, like
  answers today. The instructions say so.

## 13. Rollout

| Step | What |
|---|---|
| **A1** | The process transport (engine + host), the Claude Code definition and template, `read` access in the session's folder, steps and answer, resume, Stop, the time limit, sign-in env handling; CLI and Python; the app's agent pick, folder and steps. Fake-CLI tests |
| **A2** | Codex (definition and template only, if A1's transport holds), verifying `thread_id` = the resume id |
| **A3** | `write` access: worktrees, per-turn diffs, Apply, cleanup and retention, the judge reading diffs (§13.3) |
| **A3.5** | Agents in a chat: no workspace needed (a folder of their own), the pictures and files they make attached to their replies (§13.4) |
| **A4** | Lexi keys for agents (§6), `lexi agents`, setup in the Providers tab, `agents_parallel` (§13.5) |

Then the session plan's step 7 (the scoreboard, now counting agents too) and
step 8 (attachments, for models and agents).

### 13.1 As built: A1

- **Engine:** `lexi_core::agent` (`agent_invocation`, `agent_events`,
  `validate_process_definition`); the definition format is in
  `docs/spec/api-definition-v0.md` §11. `kind:agent` joins the tag vocabulary.
- **Claude Code:** `lexi-core/apis/claude-code.yaml` and the
  `lexi-core/providers/claude-code.yaml` template.
  - The message goes on stdin, not as an argument, so a message that
    starts with `-` or is very long is safe.
  - `--include-partial-messages` gives live text.
  - `--permission-prompts none` denies anything that would need approval.
  - `read` maps to `--permission-mode plan`.
  - Settings: `max_budget_usd`, `max_turns`, `effort`.
  - Naming `claude-code` in a session adds its provider (`{template:
    claude-code}`) when there's none.
  - An agent provider is ready without a key (`key_names`: `agent: true`,
    `uses: {signin: true}`).
- **Running it:** `lexi_host::agent`.
  - The run's process group is ended when the turn is stopped or times
    out (on Windows, the process).
  - `request_timeout` limits how long it may go without sending anything.
  - Step labels lose the workspace's path and are cut to 120 characters.
  - `list_agents` runs each CLI's version and sign-in checks (`lexi
    agents`, `lexi.agents.list()`, `GET /api/agents`).
- **Sessions:**
  - A participant's `kind: agent`; the session's `workspace: {path,
    access}` is `read` only for now, and `~/` is expanded.
  - The agent is sent the new message alone, the carried answer first when
    it was someone else's, or the conversation so far on its first run
    (summary included).
  - The reply gets `steps`, `denied`, and `agent: {session_id, workspace,
    access, turns, cost_usd (this turn), cost_total}`.
  - The judge reads up to 40 steps.
  - Agents are left out of `session usage` (`agents: [label]`) and of
    summaries, and can't judge or synthesize.
- **Surfaces:**
  - CLI: `session new|edit --workspace`, steps on stderr while `send`
    runs, `lexi agents`.
  - Python: `workspace=`, `lexi.agents`.
  - App: agents in the pick dialog (🤖, sign-in hint, the CLI's model
    aliases), a workspace line with **Choose…/Change…**, live steps, "What
    it did", denials, the ⚙ agent settings.
- **Tests:**
  - `lexi-cli-rs/tests/agents.rs` and a Python runtime test with a fake
    `claude` (`tests/fixtures/fake_claude.py`), checking the command line,
    the folder, resume, cost per turn, the carried answer, the judge's
    input, failures (a crash, an error result, a denial, silence) and that
    Lexi's key doesn't reach it.
  - Conformance: `conformance/cases/agent/claude-code.json`.
- **Not yet:** images to agents (a warning says so), and killing a Windows
  run's child processes (a job object).

### 13.2 As built: A2

- **Codex** is a definition and a template only (`lexi-core/apis/codex.yaml`,
  `lexi-core/providers/codex.yaml`); the A1 transport held. The command is
  `codex exec --sandbox read-only [resume <thread_id>] --json
  --skip-git-repo-check [--model M] [-c model_reasoning_effort=E] -`, with
  the message on stdin.
  - `--sandbox` goes before `resume`, and the rest after: `exec resume`
    has its own `--json`, `--model` and `--skip-git-repo-check`, but no
    `--sandbox`.
  - The next turn resumes the `thread_id` from `thread.started`.
    `codex exec resume` takes "a conversation/session id (UUID)", and
    thread ids are UUIDs. A real run should confirm it's the same id.
  - Steps: commands, file changes, MCP tool calls and web searches.
  - The answer is the last `agent_message`. Codex sends whole messages,
    which now also go out live.
  - Usage comes from `turn.completed`. `turn.failed` and `error` are the
    failure.
  - `CODEX_API_KEY` and `OPENAI_API_KEY` are removed from its environment,
    so it uses `codex login`.
- **Engine additions**, all in `docs/spec/api-definition-v0.md` §11:
  - an `args` entry with only a `flag` is always passed;
  - `format` shapes a value (`model_reasoning_effort={}`);
  - `prompt.arg` adds `-` for a CLI that reads stdin only when told to.
- **Sign-in hints:** each template's `setup.signin` (`claude auth login`,
  `codex login`) is the hint in `lexi agents` and the app.
- **Tests:** a fake `codex` (`tests/fixtures/fake_codex.py`) beside the fake
  `claude`. It checks the exact command line for a first and a resumed run,
  that Lexi's OpenAI and Codex keys don't reach it, the whole-message
  answer and a failed turn. Conformance: `conformance/cases/agent/codex.json`.

### 13.3 As built: A3

- **Write access:** `workspace: {path, access: write}` (CLI `--access
  write`, Python `access="write"`, the app's **Make changes**). It's
  refused unless the folder is in a git repository with a commit. `{access}`
  alone changes the access of the folder already set.
- **Worktrees** (§4.2; §14.1 as proposed): each agent works in
  `sessions/<id>/work/<pid>` on branch `lexi/<id>/<pid>`, made before its
  first write turn, one at a time.
  - They start from `workspace.base`, the repository's HEAD when the
    session's first worktree is made, kept with `workspace.repo` (the top
    level). Uncommitted changes in your folder aren't in them.
  - A workspace that's a folder inside a repository maps to the same folder
    inside the worktree.
  - Lexi runs `git` itself (`lexi_host::git`): with the repository's hooks
    off (`core.hooksPath` set to a folder that doesn't exist) and without
    the `GIT_*` variables that point at another repository.
- **Changes** (§4.3): after each run, failed runs included, Lexi commits
  everything in the worktree (`lexi: turn N (label)`, by `Lexi
  <lexi@localhost>`, unsigned, `--no-verify`). It saves the diff
  (`--binary`, no rename detection) as `files/t<N>-<pid>.diff`, the reply's
  artifact `{type: diff, path, files, insertions, deletions, paths, commit,
  parent}`. A run that changed nothing has none.
- **Apply** (`apply_changes`; `session apply --with P [--turn N]
  [--dry-run]`, `lexi.sessions.apply`, the reply's **Apply…**):
  - Its scope is everything the agent changed up to that turn that isn't in
    your folder yet: from the participant's `applied.commit`, else its
    first diff's parent, to its last diff's commit at or before the turn.
    So applying turn 1 and then turn 3 adds only turns 2 and 3.
  - It runs `git apply` at the repository's top, after `git apply --check`.
    That check stands in for "refused if the workspace has uncommitted
    changes in those files": it refuses only when the changes don't apply
    cleanly. Your edits elsewhere in the same files don't block it, and the
    earlier Apply's uncommitted changes don't block the next.
  - Nothing is committed: the changes are left for you to review.
  - The app runs a dry run first and names the files in its confirmation.
- **The judge** (§8) reads each diff after the steps, cut to
  `agent_diff_chars` (config.json, default 20,000). The judge's
  instructions weigh changes ("a working, minimal change beats a long
  explanation").
- **The carried reply** (§5.2): when another agent's reply is carried, the
  next message says what it changed in its own copy, and that this
  agent's copy doesn't have those changes (§14.3 as proposed).
- **Cleanup** (§4.4): deleting a session (by hand or by retention) removes
  its worktrees and branches (`git worktree remove --force`, `branch -D`,
  `worktree prune`). Removing an agent removes its own; changing the
  workspace folder removes them all, since they belong to the old
  repository. A worktree is part of the session's size on disk.
  `new --from` takes the folder and the access but not the worktrees.
- **App:** the folder dialog's Read only / Make changes; the workspace
  line says "(each changes its own copy)". A reply's 📝 **Changes** lists
  the files, with the diff, coloured, loaded when opened (`POST
  /api/sessions/file` returns a diff's text). **Apply…** becomes "✓ In
  your folder" once applied.
- **Tests:** the fake `claude` and `codex` write files (`WRITE PATH TEXT`)
  when given write access. `agents.rs` checks:
  - the worktrees, the command lines (`acceptEdits`, `workspace-write`)
    and the diffs;
  - that your folder is untouched;
  - the judge's input;
  - a dry run, Apply, "already applied", a clash refused with nothing
    changed, a later turn applying only what's new, and the carried
    agent's changes named;
  - cleanup on delete, and write refused outside git.

  There's also a Python test.
- **Not yet:** the "Let agents work in ~/proj?" trust prompt (§12), an
  **Open folder** button for a worktree, "everyone continue from this"
  (§14.3), and `agents_parallel` (A4).

### 13.4 As built: A3.5 — agents in a chat

Trying agents on questions that aren't about code ("How tall is the Empire
State Building? Answer with text and a picture, with comparisons") showed
three mismatches:

- They couldn't run without a workspace, so a plain question needed a
  project folder.
- In a read-only folder they can't make anything: Claude Code runs in plan
  mode, and Codex in a read-only sandbox, so a picture was impossible.
- With write access, a picture became a change to **Apply** to your code.

What was built:

- **No workspace, a folder of its own.** In a session without a workspace,
  each agent works in `sessions/<id>/own/<pid>`, which starts empty and is
  kept across turns. It may write there: `access` is `write` for its command
  line (`acceptEdits`, `workspace-write`), without git, worktrees or diffs.
  The reply's `agent` has `folder` and `workspace: null`.
- **What it makes comes with its answer.** Before a run, Lexi notes every
  file in the folder (its length and modification time; hidden files,
  `node_modules` and `__pycache__` are left out). After it, failed runs
  included, each new or changed file is copied to
  `files/t<N>-<pid>-<name>` and attached to the reply:
  - pictures (PNG, JPEG, GIF, WebP, SVG) as `{type: image, path,
    media_type, name}`;
  - anything else as `{type: file, path, name, size}`.

  At most 20 files are attached, each up to 20 MB; a warning names any
  left out. Turn 1's copy stays as it was when turn 2 changes the file.
- **It's told.** The first time it runs in its folder, the message starts
  with a note: it's answering in a chat beside other assistants, its last
  message is the answer, and a picture or a file saved in its folder is
  shown with the answer. Resumed runs don't repeat it.
- **A session belongs to its folder.** An agent resumes its last session
  only when that ran in the same folder (`request.workdir`). After the
  session's folder changes (own folder → a workspace, or one workspace →
  another), it starts afresh and is sent the conversation so far.
- **Judging and carrying:**
  - An SVG drawing and a text file go to the judge and the synthesizer as
    their text ("The picture it drew, as SVG, chart.svg (as data):"), cut
    at `agent_diff_chars`. So a judge without `in:image` can still compare
    them.
  - Raster pictures go as images, as an image model's do.
  - In the conversation, files are notes (`[image: chart.svg]`, `[file:
    heights.csv]`); raster pictures also go to models that take images.
- **Cleanup:** removing an agent removes its folder; deleting the session
  removes everything.
- **App:**
  - The workspace line says "No project: each agent answers in a folder of
    its own…", with **Choose a project…**. Adding an agent no longer asks
    for a folder.
  - In the folder dialog, an empty folder means no project.
  - Pictures show inline in the reply (`/api/sessions/file` serves SVG as
    `image/svg+xml`, drawn by an `<img>`, so its scripts don't run). Other
    files are 📎 rows with **Show** (in Finder).
- **CLI:** the participants line says "agents work in folders of their own
  (no project)"; replies list `[saved image: PATH]` / `[saved file: PATH]`.
  `--workspace none` goes back to no project.
- **Tests:** `agents.rs` checks the folders, both agents' command lines and
  the note; the attached SVG and text file and their copies; the judge
  reading them as data; turn 2 resuming in the same folder and attaching
  only what changed; and removal.
- **Not yet:**
  - A session with a read-only workspace still can't make pictures (plan
    mode can't write anywhere). That needs a separate output folder there
    (Claude Code's `--add-dir` can't write in plan mode).
  - Claude Code with `acceptEdits` can write files but not run commands
    (they'd ask for approval, which is refused). So its charts are drawn
    as SVG, while Codex can run a script in its folder.

### 13.5 As built: A4

- **Keys of Lexi's** (§6):
  - An agent definition names the variable a key goes in: `env.key_as`
    (`ANTHROPIC_API_KEY` for Claude Code, `CODEX_API_KEY` for Codex).
    `validate_process_definition` checks it's a name.
  - A participant named with a key (`claude-code#work`) has its value
    looked up like any provider key (`config::with_key_sync` +
    `resolve_api_key`). It's set in the run's environment after the
    definition's `env.remove`, so that key is billed rather than the CLI's
    sign-in.
  - The key is never in the command line, the reply or the session file.
  - The reply's `key` is the key's name. A key that can't be found fails
    that participant, naming it.
  - A participant without a key still uses the sign-in, even when the
    agent's provider has a ★ default key: `key_names` reports `uses:
    {signin: true}` for every agent provider.
- **`lexi agents add NAME`** (`add_agent`, `lexi.agents.add`, the Providers
  tab's **Add**) adds an agent's provider before a session names it, so it
  can be given keys (`providers api-key set claude-code#work`). A name
  that isn't a shipped agent is refused, listing the ones that are.
  `lexi agents list` is the same as `lexi agents`.
- **`agents_parallel`** (config.json, default 2, at least 1; §14.5 as
  proposed): a turn runs at most that many agents at once (a
  `tokio::sync::Semaphore` in `send_turn`); models aren't limited. An
  agent that has to wait shows the step "Waiting: one agent runs at a
  time (agents_parallel)", and its time is counted from when it starts.
  Configure → Chat sessions has the setting ("Coding agents: run at most
  N at once").
- **Setup in the Providers tab:**
  - A 🤖 **Coding agents** panel lists each agent: installed (and its
    version), signed in, its provider (or **Add**), and what it's billed
    to ("Its sign-in, or `claude-code#work`").
  - **Set up…** shows the install and sign-in steps, with the sign-in
    command to copy. **Check again** reruns the version and sign-in checks
    (free).
  - An agent provider's status badge comes from that: Ready, Not
    installed, or Not signed in, instead of "No URL".
  - Its API Keys list says it uses its own sign-in, and has no Test button
    (an agent's key isn't checked by listing models).
- **Choosing a key:** the Chat tab's + dialog offers an agent's keys
  ("claude-code#work (bills this key)") beside "Its own sign-in".
- **Tests:** `agents.rs` covers the following. The fakes log the key
  variables they see.
  - `agents add` (added, then already there; a non-agent refused).
  - `uses: signin` with a default key.
  - Both agents run with their named keys, and never Lexi's own.
  - A run without a key gets none.
  - No key in session.json.
  - A missing key failing that participant.
  - `agents_parallel` refusing 0, and at 1 making the second agent wait.

  There's also a Python test for `lexi.agents.add`.
- **Not yet:** the "Let agents work in ~/proj?" trust prompt (§12), and
  **Open folder** for a worktree.

## 14. Open questions

1. **Where worktrees live.** Under the session (`sessions/<id>/work/<p>`,
   deleted with it) or beside the repository (`../proj-lexi-<p>`, easier to
   open in an editor)? *Proposed:* under the session, with **Open folder**
   in the app.
2. **Writing outside git.** Refuse `write` for a plain folder, or copy it
   first? *Proposed:* refuse; most code is in git.
3. **Carrying changes.** When you carry agent A's reply in a `write`
   session, should the others' worktrees be reset to A's? It makes turn 2 a
   comparison from the same code, but throws away their work. *Proposed:*
   no; offer "Everyone continue from this" as an explicit action later.
4. **Agents asking questions.** A headless run can't ask you anything
   mid-run; its questions end the run as its answer. Good enough to start?
   *Proposed:* yes; the long-lived modes (§3.4) could add it later.
5. **The default for `agents_parallel`.** 2 is cautious on a laptop.
   *Proposed:* 2, set in Configure → Chat sessions.

## 15. Rejected alternatives

- **Lexi's own agent loop** (client-side tools: read, edit, shell, over each
  provider's tool-calling API). It would work with any model, but means
  building, securing and maintaining what the vendors already ship and keep
  improving, and it couldn't use a subscription.
- **The vendors' agent SDKs** (Claude Agent SDK, Codex SDK). They're
  TypeScript and Python libraries; Lexi's runtime is Rust, and the CLIs give
  the same events, so the CLI is the smaller dependency.
- **A separate "Tasks" tab** for agents. Mixing agents and models in one
  session is the point: compare a model's quick answer with an agent's
  worked one, and judge them together.
- **Sharing one folder between writing agents.** Changes would collide, and
  you couldn't tell whose was whose.
