# Agents: a Layer of Their Own — Design

**Status:** accepted · 2026-12-02 · G1 (agents out of providers and sessions), G2 (the agents layer, exec drivers), G3 (ACP) and G4 (copies, trust, comparisons) built (§14)
**Replaces:** the direction of [agent-design.md](agent-design.md), which
made coding agents session participants. What was built for it (A1–A3.5, on
`main` but unreleased) is reused here, moved under the new layer, or
removed (§10).
**Scope:** how Lexi configures and drives coding-agent CLIs (Claude Code,
Codex, Antigravity's `agy`, Gemini CLI, and others), as a library layer
beside providers, with its CLI and Python surfaces. A desktop app for coding
comes later (§11).

## 1. Why a separate layer

Lexi's provider layer abstracts **API endpoints**: a provider is a URL, keys
and models, and a request is stateless — text or images in, text or images
out, described by API definitions in YAML. That abstraction works well, and
the desktop app is a good studio for it.

A coding agent is a different thing:

| | Provider API | Coding agent |
|---|---|---|
| What it is | an HTTP endpoint | a program you installed (`claude`, `codex`, `agy`) |
| A call | one request, one response | a run: minutes of steps, tools and commands |
| State | none (the caller sends the thread) | its own conversation, resumed by id |
| Where it works | nowhere | in a folder: it reads, writes and runs things there |
| What comes back | text, images | an answer, plus files, changes, steps, denials |
| Signing in | Lexi's keys | its own sign-in (a subscription), or a key |
| Cost | tokens, from the response | its own estimate, if any |
| Safety | none needed | permissions: what it may change and run |

A1–A4 made agents providers (`transport: process` API definitions, agent
provider templates, a `kind:agent` tag) and chat participants (workspaces,
worktrees and Apply inside a chat session). Each step needed special cases
in both: keys that "use the sign-in", status badges without URLs, chat
replies with diffs. Trying it showed the fit is poor both ways. An agent
asked an everyday chat question works on files it doesn't need. A chat
session asked to hold coding work grows a second application inside it.

So agents get their own layer, with their own configuration, beside
providers (they can borrow a provider's key, §5). They aren't participants
in chat sessions.

## 2. Goals and non-goals

**Goals**
- One interface for driving any agent CLI: give it a **task** (a prompt and
  a folder), get its steps as they happen, and an answer, files and changes
  at the end. Continue it later.
- New agents are added as data (a driver definition), not code, wherever the
  CLI allows it. ACP (§6.1) makes most of them one implementation.
- Configuration through Lexi's common configuration API: files under
  `~/.lexi-cli/`, the same `list / show / set` shape, CLI and Python, like
  providers and prompts.
- Safe by default: an agent reads unless told it may write, writes only
  where it's allowed, and never runs with "skip permissions".
- Everything reachable from the CLI and Python (the surface principle).

**Non-goals (here)**
- Agents in chat sessions. Chat stays a provider feature.
- A coding UI. It's a separate app, designed later (§11).
- Running agents in the cloud. Lexi drives the CLIs installed on your
  machine.

## 3. Concepts

- **Driver**: how Lexi talks to one kind of agent CLI. It's a shipped
  definition (`lexi-core/agents/<name>.yaml`, embedded), of one of two
  kinds: `acp` (§6.1) or `exec` (§6.2).
- **Agent**: a configured agent, a name in `agents.yaml` (§4). It says which
  driver, which command, the default model and settings, and how it's
  billed. `claude-code`, `codex` and `agy` are there by default, from their
  drivers.
- **Task**: one piece of work given to one agent. It has a prompt, a
  **folder** (§7), an access level, and optionally a model and settings. A
  task has **turns**: the first prompt, then follow-ups that resume the
  agent's own conversation (its **thread**).
- **Run**: one turn of a task, one execution of the CLI (or one
  `session/prompt` over ACP). It produces **events** (text, steps,
  permission decisions, a plan) and a **result**.
- **Folder**: where a task's agent works:
  - `own`: an empty folder of the task's own, the default;
  - `read`: one of your folders, which it reads but doesn't change;
  - `copy`: a git worktree of your repository, which it changes, with a diff
    per turn and **Apply** to bring changes into your folder.

## 4. Configuration

`~/.lexi-cli/agents/agents.yaml` (seeded with the shipped agents, never
overwritten, like providers-config.yaml):

```yaml
agents:
  claude-code:
    driver: claude-code-acp     # or claude-code (exec)
    # command: [~/bin/claude-agent-acp]   # another path or a wrapper
    model: sonnet               # default model (the CLI's names)
    billing: signin             # or { key: anthropic#work } (§5)
    settings: { max_budget_usd: 2, effort: high }
  codex:
    driver: codex-acp
    billing: signin
  agy:
    driver: agy-acp
```

- **Drivers** are shipped and embedded (`lexi-core/agents/`), like API
  definitions. A custom driver can go in `~/.lexi-cli/agents/drivers/`. A
  shipped one always wins, as with `apis/`.
- **Settings** are what the driver declares (`settings:` with types and
  descriptions, as the A1 definitions have). They're checked on save.
- **Global settings** in `config.json`: `agents_parallel` (how many agents
  run at once, default 2) and `agent_tasks_keep` / `agent_tasks_max_size`
  (retention, §8).
- **Operations** (`lexi_host::agents`, admin-style like providers):
  - `list_agents`: each agent with its driver, whether it's installed and
    signed in (the driver's free checks, as A1 does), and how it's billed;
  - `agent_info(name)`;
  - `set_agent(name, patch)`, which merges, `null` removes;
  - `add_agent(name, driver)` and `remove_agent(name)`;
  - `list_drivers()`.
- **CLI:** `lexi agents list|show|set|add|rm|drivers`, with `--json`.
- **Python:** `lexi.agents.list()`, `.show()`, `.set()`, `.add()`, `.remove()`.

## 5. Signing in and billing

- **`billing: signin`** is the default. The CLI uses its own sign-in (a
  Claude subscription, ChatGPT, a Google account). Lexi never reads or
  stores those credentials. The run's environment never has Lexi's own key
  variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `CODEX_API_KEY`,
  `GEMINI_API_KEY`…); each driver lists what to remove.
- **`billing: {key: anthropic#work}`** makes the agent bill one of a
  provider's keys instead. Agents don't have keys of their own. The driver
  says which providers' keys it takes and in which variable (`keys:
  {anthropic: ANTHROPIC_API_KEY}`). Lexi resolves the key the usual way
  (key store, sources, `config::with_key`) and sets only that variable.
- **Per task**, `--key anthropic#work` overrides the agent's billing for one
  task.
- **Where a key appears:** never in a command line, a task record or a log.

## 6. Drivers

### 6.1 `acp`: the Agent Client Protocol

[ACP](https://agentclientprotocol.com) is JSON-RPC 2.0 over the agent's
standard input and output, made for editors to drive coding agents. It's
the main driver:

- Gemini CLI speaks it natively (`gemini --acp`).
- Antigravity's CLI has `agy acp`.
- Claude Code and Codex have maintained adapters (`claude-agent-acp`,
  `codex-acp`), which you install. Lexi doesn't install anything.

One implementation in `lexi-host` drives them all:

- **Start:** spawn the command, `initialize`, then `session/new` (with the
  folder as `cwd`) or `session/load` to resume a thread.
- **A turn:** `session/prompt`, then read `session/update` notifications
  until the prompt's response arrives:
  - message chunks become Lexi text events;
  - tool calls and their updates become steps;
  - plans are recorded.
- **Permissions:** the agent asks (`session/request_permission`), and Lexi
  answers from the task's access (§7.1). Nothing waits for a person. A
  refusal is recorded and shown.
- **Files:** Lexi offers or withholds the client file capabilities
  (`fs/read_text_file`, `fs/write_text_file`) by access, so writes can be
  confined to the task's folder.
- **Stop:** `session/cancel`, then the process group is ended (as A1 does).

ACP covers what A1–A3 needed per CLI: streaming, steps, resume and
permissions, through one documented protocol rather than one event parser
per CLI. It also turns a blanket permission mode into per-request
decisions.

A driver definition for ACP is small:

```yaml
name: claude-code-acp
title: Claude Code (ACP)
kind: acp
command: [claude-agent-acp]
detect:
  version: [claude, --version]
  signed_in: [claude, auth, status]
env:
  remove: [ANTHROPIC_API_KEY, ANTHROPIC_AUTH_TOKEN]
keys: { anthropic: ANTHROPIC_API_KEY }
models: [fable, opus, sonnet, haiku]
settings:
  effort: { type: string, enum: [low, medium, high, xhigh, max] }
setup:
  steps: ["Install Claude Code…", "Install the ACP adapter: npm i -g @agentclientprotocol/claude-agent-acp", "Sign in: claude auth login"]
```

### 6.2 `exec`: headless command lines

This is what A1–A2 built: `claude -p --output-format stream-json`,
`codex exec --json`, each with an `events:` map from its JSON Lines to Lexi
events (`lexi_core::agent_invocation`, `agent_events`, conformance-tested).
It stays as the fallback for an agent without ACP, or when its adapter isn't
installed. The definitions move from `lexi-core/apis/` to
`lexi-core/agents/` with `kind: exec`, and lose what made them look like API
definitions.

### 6.3 Choosing

An agent's `driver` names one. When the default (ACP) driver's command
isn't installed but the exec one's is, `list_agents` says so and suggests
the other driver. Lexi doesn't switch on its own.

## 7. Tasks and folders

### 7.1 Folders and access

| Folder | What the agent may do | Permissions answered |
|---|---|---|
| `own` (default) | anything inside its own empty folder, kept across turns | edits and commands there: allow; outside: deny |
| `read` PATH | read the folder, run read-only commands | edits: deny; commands: allow only what the agent marks read-only, else deny |
| `copy` PATH | change a git worktree of PATH's repository | edits inside the worktree: allow; outside: deny |

- **`own`** (A3.5's folder of its own): new or changed files there come
  back with the result. Pictures are shown, and other files are listed.
- **`copy`** (A3's worktree): each turn's changes are committed in the
  worktree and saved as a diff. **Apply** puts them in your folder,
  uncommitted, after `git apply --check`.
- **Trust:** the first task in a folder of yours asks once whether agents
  may work there ("Let agents work in ~/proj?"), remembered in
  `config.json`. The CLI asks through `Io::input`; `--yes` skips it.

### 7.2 The interface

```rust
// lexi_host::agents
pub async fn run_task(spec: &Value, on_event: impl FnMut(AgentEvent)) -> Result<Value, HostError>;
pub async fn continue_task(id: &str, prompt: &str, on_event: …) -> Result<Value, HostError>;
pub fn get_task(id) / list_tasks() / remove_tasks(ids, older_than) / apply_changes(id, turn?, dry_run)
```

- **The spec:** `{agent, prompt, folder: {kind: own|read|copy, path?}, model?,
  settings?, key?, timeout?}`.
- **Events:** `Text(delta)`, `Step{label, kind}`, `Permission{asked,
  decided}`, `Plan(entries)`.
- **A turn's result:** `{text, steps, denied, files, diff?, thread, cost_usd?,
  usage?, error?}`.
- **Results use the CLI's `--json` shapes**, built once in `lexi-host`.

### 7.3 Several agents, one task

A later step: `run_tasks` gives the same prompt and folder kind to several
agents at once (`agents_parallel`), each in its own folder or worktree.
Then a provider model, not an agent, compares them as a judge, from
`judge.md` adapted to read diffs. This is where A3's comparison of coding
agents belongs. It's the basis for the coding app.

## 8. Records and retention

- **Where tasks live:** each task is in `~/.lexi-cli/agents/tasks/<id>/`:
  `task.json` (the spec, turns, results, thread ids), `files/` (attached
  files and diffs), `own/` (its folder) and `work/` (its worktree).
- **Retention:** like sessions (`agent_tasks_keep`, default 50, and
  `agent_tasks_max_size`). Removing a task removes its worktree and branch.
- **What's never kept:** keys, and the agent CLI's own transcripts (those
  stay where the CLI keeps them).

## 9. Surfaces

- **CLI:**
  - `lexi agents run AGENT "prompt" [--folder PATH] [--access read|copy]
    [--model M] [--key PROVIDER#KEY] [--set k=v]` prints steps on stderr as
    they happen and the answer on stdout.
  - Then `lexi agents tasks list|show|continue|apply|rm`.
- **Python:** `lexi.agents.run(...)` (blocking, with `on_event=`), and
  `lexi.agents.tasks.*`.
- **Desktop (Lexi Studio):** none at first. Agents aren't in Chat, Providers
  or the pick dialogs. The CLI tab runs `lexi agents …` like any command.
- **Coding app:** §11.
- **Surface matrix:** every new `lexi_host::agents` function gets a row.

## 10. What happens to A1–A4

**Removed from `main`** (unreleased, so there's no migration for releases):
- Agents as session participants:
  - `kind: agent` participants;
  - `workspace` / `access` on sessions;
  - `prepare_worktrees` and the own-folder handling in `send_turn`;
  - `agent_message`, `agent_resume`;
  - steps, diffs and files in `review_input`;
  - `session apply`;
  - `--workspace` / `--access`;
  - `lexi.sessions.apply`;
  - the Chat tab's 🤖 parts: the workspace line, steps, Changes, Apply.
- Agents as providers:
  - the `claude-code` and `codex` provider templates;
  - `transport: process` in API definitions;
  - `kind:agent`;
  - `is_agent_entry` special cases in keys and providers;
  - `lexi agents`, redone in §4.
- CHANGELOG's Unreleased agent entries, rewritten for what ships.
- **Cleanup:** `ensure_home` takes out `providers-config.yaml` entries that
  are exactly `{template: claude-code}` or `{template: codex}` (with
  optional `command`), with a notice. Session files with agent participants
  still open; those participants are skipped with a warning.

**Moved under `lexi_host::agents`:**
- the process runner (process group, silence limit, environment
  scrubbing);
- `lexi_core::agent_invocation` / `agent_events` and `conformance/cases/agent/`
  (the exec driver);
- `lexi_host::git` (worktrees, commits, diffs, `git apply`);
- the own-folder snapshot and attachments;
- the fake CLIs and tests.

**PR #122 (A4), not merged:** its key billing becomes §5 (as provider-key
references), `agents_parallel` stays, and its setup panel becomes part of
the coding app.

## 11. Desktop apps

- **Lexi Studio** (today's desktop app) stays the studio for API access:
  Text, Images, Chat (multi-model, judged), Prompts, Providers, Models, CLI,
  Configure. Chat stays because it's built on provider APIs. Removing
  agents brings it back to that.
- **A coding app** (working name *Lexi Code*) comes later. It's a separate
  Tauri app in the same Rust workspace, on `lexi_host::agents`: tasks, live
  steps, folders and worktrees, diffs, Apply, several agents on one task,
  and a judge. It shares the frontend pieces that fit (DataTable, dialogs,
  the status area, themes) as a common module.
- **Why separate:** one window holding a studio, a chat client and a coding
  environment is what made the Chat tab overloaded. Separate apps keep each
  simple, and the shared library keeps them consistent.

## 12. Rollout

| Step | What |
|---|---|
| **G0** | This document |
| **G1** | Remove agents from sessions, providers and the GUI (§10); the providers-config cleanup; CHANGELOG |
| **G2** | `lexi_host::agents`: `agents.yaml`, drivers in `lexi-core/agents/` (the exec drivers moved), tasks with `own` and `read` folders, billing (§5), `agents_parallel`; CLI `lexi agents …`, Python `lexi.agents` |
| **G3** | The ACP driver with permission answers by access, and ACP definitions for Claude Code, Codex, `agy` and Gemini CLI. Tests use a fake ACP agent |
| **G4** | `copy` folders (worktrees, diffs, Apply), the trust prompt, several agents on one task with a judge |
| **G5** | Design the coding app: [coding-app-design.md](coding-app-design.md) |

## 13. Open questions

1. **ACP or exec by default for Claude Code and Codex?** ACP needs an
   adapter installed. *Proposed:* ACP is the default driver. `list_agents`
   points to the exec driver when the adapter is missing and the CLI isn't.
2. **Command approval in `read`.** ACP tells Lexi a tool call's kind
   (`read`, `edit`, `execute`, …), not whether a command is safe.
   *Proposed:* in `read`, allow `read`, `search` and `fetch` kinds, and deny
   `edit`, `delete`, `move` and `execute`. Running tests needs `copy`.
   In a copy, commands that publish (`git push`, `gh pr create`…) are
   refused too: only Lexi pushes (`docs/efforts-design.md` §4.4).
3. **Where tasks live.** Under `agents/tasks/` (proposed), or beside
   sessions under `sessions/`?
4. **Studio and agents.** Should the Studio show agent status anywhere?
   *Proposed:* no, until the coding app exists. The CLI tab covers it.

## 14. As built

### 14.1 G1

The four agent merges (#116, #118, #119, #121) were reverted (#124). Two
things were kept: the CLI's 16 MB stack, and `agent-design.md`'s history.
`ensure_home` takes out the `claude-code` / `codex` provider entries that
earlier builds added (`config::drop_agent_providers`, after a backup, with a
notice). A session participant with `kind: agent` gets an error reply
saying agents no longer take part.

### 14.2 G2

- **Drivers** (`lexi-core/agents/claude-code.yaml`, `codex.yaml`, `kind:
  exec`):
  - Each is the A1/A2 definition plus what its provider template had:
    `title`, `detect`, `models`, `setup`.
  - New: `keys: {provider: VARIABLE}`, for billing (§5).
  - Request fields are `folder` and `thread` (were `workspace` and
    `agent_session`).
  - `lexi_core::agent_invocation`, `agent_events` and `validate_driver` are
    the engine. `conformance/cases/agent/` (with `driver:`) pins them in Rust
    and in the wheel (`lexi.agent_invocation`, `agent_events`,
    `validate_driver`).
  - Your own drivers go in `agents/drivers/<name>.yaml`; a shipped name
    always wins.
- **Agents** (`lexi_host::agents`):
  - **Defaults:** every shipped driver is an agent of the same name with the
    driver's defaults, unless `agents/agents.yaml` changes it. Nothing is
    seeded (a change from §4), so a new shipped driver shows up by itself.
    `agents.yaml` can add agents on any driver.
  - **Changes** (`set_agent`, `add_agent`): an entry is `{driver?, command?,
    model?, billing?, settings?}`, checked against the driver (settings by
    type and enum, billing by the driver's `keys`). A shipped agent's entry
    keeps only what differs.
  - **Removing** (`remove_agent`) deletes an agent of yours, or puts a
    shipped one back to its defaults.
  - **Listings** (`list_agents`, `show_agent`) run each CLI's free version
    and sign-in checks.
- **Billing:**
  - `billing: signin` (the default), or `{key: "anthropic#work"}`
    (`anthropic` alone is that provider's default key).
  - Per task, `key` overrides it.
  - The value is resolved like any provider key and set only as the driver's
    variable, after its `env.remove`.
  - Never kept: the turn records which key (`billing: anthropic#work`), not
    its value.
- **Tasks** (`run_task`, `continue_task`, `get_task`, `list_tasks`,
  `latest_task_id`, `remove_tasks`):
  - **Where they live:** `agents/tasks/<id>/task.json`, with `files/` and
    `own/`.
  - **Folders:** `own` by default, its real path (macOS `/private/var/…`,
    which is what the CLI reports); `read` with a folder of yours. `copy` is
    G4.
  - **Turns:** each resumes the last turn's `thread`. A turn is `{n, at,
    prompt, model, billing, status, text, error?, steps, denied?, files?,
    thread, cost_usd?, cost_total?, usage, stats, request: {argv, workdir},
    warnings?}`.
  - **Failures are kept:** a turn that fails, or can't start, is saved with
    its `error`.
  - **Own folder:** the first turn is told the folder is empty and its
    files come back. New or changed files are copied to
    `files/t<N>-<name>` (A3.5's rules: at most 20, 20 MB each).
- **Limits:**
  - `agents_parallel` (default 2, at least 1) caps runs at once across the
    process, with a "Waiting: …" step.
  - `agent_tasks_keep` (default 50, 0 = all) is applied when a task starts.
    The size limit (`agent_tasks_max_size`) isn't built yet.
- **CLI:** `lexi agents list|show|drivers|set|add|rm`, `agents run AGENT
  PROMPT [--folder PATH] [--model] [--key] [--set k=v] [--system]
  [--timeout]`, and `agents tasks list|show|continue|rm`.
  - `run` prints steps on stderr (`› Read README.md`), the answer on stdout
    as it comes, `[saved image: PATH]` for files, and a footer (task, turn,
    time, steps, cost, billing).
  - It exits 1 when the turn failed.
- **Python:**
  - Configuration: `lexi.agents.list`, `show`, `drivers`, `set`, `add`,
    `remove`.
  - Tasks: `run`, `continue_task`, `tasks`, `task`, `remove_tasks`. Task
    functions are top level (not `lexi.agents.tasks.*`), so the
    surface-matrix guard sees them.
  - `run` blocks and returns the task.
- **Surface guard:** `surface_matrix.rs` reads `lexi-host/src` recursively
  now, so modules in folders (`agents/`) are checked.
- **Desktop:** nothing. The CLI tab runs `lexi agents …` like any command;
  Stop ends the agent's process group.
- **Tests:** `agents.rs` uses fake CLIs (their log writes are locked, and
  they log the key variables they see). It covers:
  - configuration and its checks;
  - an own-folder task with files, its next turn, and Codex;
  - a task in a folder of yours;
  - billing a provider key, and a key that can't be used or isn't there;
  - failures, retention and deletion.

  There's also a Python test.

### 14.3 G3

- **Drivers** (`kind: acp`): `claude-code-acp` (the `claude-agent-acp`
  adapter), `codex-acp` (the `codex-acp` adapter), `gemini` (`gemini
  --acp`) and `agy` (`agy acp`). Each is also an agent of that name, so
  `claude-code` and `codex` stay the exec drivers (a change from §13 Q1:
  the adapters are extra installs, so ACP isn't made the default).
  `agents set claude-code --driver claude-code-acp` switches one.
  - A driver can have `modes: {read: plan, write: acceptEdits}` (the
    session mode for each access) and settings with `config: CATEGORY|ID` (a
    config option to set).
  - `gemini` and `agy` take no Lexi key (Lexi has no Google provider) and
    remove nothing from the environment.
  - None of the four has been run for real: they're built from the ACP v1
    spec and a fake agent.
- **Installed** means the agent's command is found (on the PATH, with
  PATHEXT on Windows) and its version check passes. An ACP command isn't
  run to check, since it would wait for messages.
- **The engine** (`lexi_core::acp`), pinned by `conformance/cases/acp/` in
  Rust and the wheel (`lexi.acp_permission`, `lexi.acp_update`):
  - `acp_permission` answers a permission request by the task's access:
    - reading, searching, fetching and thinking are allowed;
    - edits, deletes and moves are allowed only with write access, and only
      when every location is inside the task's folder;
    - running commands and anything else is refused.

    It picks the first `allow_*` or `reject_*` option, else `cancelled`.
  - `acp_update` turns `session/update` into deltas (with `messageId`),
    steps (title, else kind and location, the folder taken off), tool
    statuses, usage (USD cost) and the plan. Thoughts, replays, commands and
    modes mean nothing to Lexi.
- **The client** (`lexi_host::agents`, `acp.rs`): JSON-RPC 2.0, a message
  per line, one run per turn.
  - **`initialize`:** protocol 1, `fs.readTextFile`, `fs.writeTextFile` only
    for write access, and `terminal: false`. Another protocol version is an
    error.
  - **Opening the session:** `session/new` with the folder as `cwd`, no MCP
    servers, and `systemPrompt` when the agent offers it (else the system
    text leads the prompt as `[Instructions]`).
  - **Going on with the thread:** `session/resume` when offered, else
    `session/load`, whose replayed history is taken in but not shown, else a
    new session with a warning.
  - **Mode, model and settings:** the mode is a config option (category
    `mode`), else `session/set_mode` when the mode is offered, else a
    warning. The model and settings are config options; one the agent
    doesn't offer is a warning.
  - **The turn:** `session/prompt` with the message as one text block. The
    agent's requests are answered as they come:
    - permissions as above; refusals are recorded in the turn's `denied`
      and shown as a step "Refused: … (why)";
    - `fs/read_text_file` (with `line` / `limit`);
    - `fs/write_text_file`, only where an edit would be allowed;
    - anything else is -32601.
  - **The answer** is the agent's last message (text after its last tool
    call); all text streams.
  - **Stop reasons:** `end_turn` is done; `refusal`, `cancelled` and the
    rest are the turn's error.
  - **Signing in:** -32000 becomes "needs signing in: run `…`".
  - **Cost** is `usage_update`'s USD cost, the session's total, so a turn's
    cost is the difference.
  - **Like exec:** the silence limit, environment scrubbing, billed keys and
    the process group.
- **CLI:** a step line ends the agent's text, and its next text starts
  without blank lines.
- **Tests:** `fixtures/fake_acp.py` is a fake ACP agent (as
  `claude-code-acp`'s command). The tests cover:
  - permissions in its own folder (an edit inside, an edit outside, a
    command);
  - writes through `fs/write_text_file`;
  - the mode;
  - loading its session with the replay hidden;
  - a folder of yours (plan mode, no write capability, an unasked write
    refused, a read);
  - the model as a config option;
  - resume, or neither (a new session);
  - sign-in, refusal and a crash.

  The conformance cases pin the permission answers and the updates.
- **Not yet:** terminals (`terminal: false`); `copy` folders, which might
  allow commands in a worktree (G4); real-agent checks; MCP servers; images
  in prompts.

### 14.4 G4

- **Copies** (`--copy`, `access: copy`, with `--folder`):
  - **The worktree:** the task's folder is `{kind: copy, path, repo,
    prefix, base, worktree, branch}`. Its worktree is
    `agents/tasks/<id>/work`, on branch `lexi/task/<id>`, made at the first
    turn from the commit your folder was at (`lexi_host::git`, brought back
    from A3: hooks off, no `GIT_*` variables).
  - **Where the agent works:** in the worktree's folder that matches yours.
    Exec drivers get `copy` in their access maps (`acceptEdits`,
    `workspace-write`); ACP gets the `copy` access.
  - **Commands:** `acp_permission` allows them in a copy as well as changes
    inside it, which is what a copy is for (running the tests). That's
    pinned by new conformance cases. In its own folder or a folder of yours
    it still refuses them.
- **Diffs:** after each turn in a copy (a failed one too), everything is
  committed in the worktree (`lexi: turn N (agent)`). The diff goes to
  `files/t<N>.diff`, and the turn gets `diff: {path, files, insertions,
  deletions, paths, commit, parent}`.
- **Apply** (`apply_task`, `agents tasks apply [ID] [--turn N]
  [--dry-run]`, `lexi.agents.apply`) is A3's: from the task's
  `applied.commit` (else the first diff's parent) to the last diff at or
  before the turn.
  - It runs `git apply --check`, then `git apply`, at the repository's top,
    and leaves the result uncommitted.
  - It's refused with "already in your folder" when there's nothing new, and
    changes nothing when the patch doesn't apply cleanly.
- **Trust** (§12): agents work in a folder of yours (read or copy) only
  once it's trusted.
  - **Where it's kept:** `trusted_folders` in config.json, as real paths; a
    folder inside a trusted one is trusted too.
  - **Before a task:** `run_task` refuses an untrusted folder unless the
    spec has `trust: true`, which trusts it.
  - **The CLI asks:** "Let agents work in PATH? They read it … [y/N]". It
    reads one line at a terminal, or uses the desktop CLI tab's input box.
    Without either it refuses, pointing to `--yes` or `lexi agents trust`.
  - **Commands:** `lexi agents trust|untrust|trusted`; Python `trust`,
    `untrust`, `trusted`, `is_trusted`.
- **Comparisons** (`compare_agents`, `judge_comparison`; `lexi agents
  compare A,B PROMPT [--folder PATH] [--copy] [--judge MODEL] [--yes]`,
  `lexi agents judge [ID] [--judge MODEL]`, `lexi agents comparisons
  list|show|rm`; Python `compare`, `judge`, `comparisons`, `comparison`,
  `remove_comparisons`):
  - **Running:** each agent gets its own task (its own folder or copy),
    all at once, at most `agents_parallel` at a time.
  - **The record:** `agents/comparisons/<id>.json`, `{id, created, prompt,
    folder?, agents, tasks: [{agent, task, status, error?}], judge?,
    judgement?}`. The CLI prints steps as `› [agent] …`, then each agent's
    answer, changes and files, then the verdict.
  - **The judge** is a provider model (`sessions::ask_model`: a participant
    spec, the review call and `parse_judgement`), with the instructions in
    `lexi-core/agents/judge.md` (yours: `agents/judge.md`).
  - **What it reads:** each task's last turn — its answer or failure, up to
    40 steps, and its diff or files (text cut at `agent_diff_chars`, default
    20,000) — under shuffled labels, never names.
  - **The judgement:** `{status, judge, model, at, labels, agents: {task:
    agent}, ranking, best, reasons, scores, stats}`.
  - **Deleting** a comparison deletes its tasks, worktrees and branches.
- **Removing tasks:** deleting a task (by hand, by retention, or with its
  comparison) removes its worktree and branch.
- **Tests:** `agents.rs` covers:
  - trust (refused without it, `--yes`, remembered, subfolders, untrust);
  - a copy (outside git refused, the diff, your folder untouched, a dry
    run, Apply, "already", a later turn's Apply, cleanup);
  - an ACP agent running a command and changing files in a copy;
  - a judged comparison of Claude Code and Codex in copies (both diffs in
    the blind input, the verdict mapped to agents, re-judging, listing,
    deleting).

  There's also a Python test for trust, copy and Apply.
- **Not yet:**
  - The desktop app has no agents UI; that's the coding app (G5).
  - A comparison has one turn; it can't continue.
  - There's no size limit for tasks.
