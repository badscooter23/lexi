# Lexi Code: a Desktop App for Coding Agents — Design

**Status:** proposed · 2026-12-03
**Builds on:** [agent-abstraction.md](agent-abstraction.md) (§11, rollout
G5): the agents layer (`lexi_host::agents`) that G1–G4 built — agents and
drivers, tasks in their own folder, a folder of yours, or a copy, diffs and
Apply, trusted folders, comparisons with a judge.
**Scope:** a second desktop app, beside Lexi Studio (today's app), for
giving coding agents tasks and working with what they do. What it shows, how
it's built, what it shares with the Studio, what the library still needs,
and in what order.

## 1. Why a separate app

The Studio is for provider APIs: one request, an answer, compare models.
Chat sessions already stretch it. Coding work with agents has a different
shape:

- **A task runs for minutes.** It has a live timeline of steps, refusals and
  a plan, not one streamed reply.
- **It's about a project.** You work in one folder of yours, over many
  tasks; the folder is the anchor, not a conversation.
- **Its results are changes.** A diff per turn and Apply, not text to copy.
- **It's often a comparison.** Several agents on the same task, side by
  side, then a judge.

Putting this into the Studio is what overloaded the Chat tab (A1–A3.5). A
separate app keeps each one simple. The shared library (`lexi-host`) keeps
them consistent, and the CLI and Python already have everything.

## 2. Goals and non-goals

**Goals**
- Everything G1–G4 offers, without the command line:
  - setting agents up;
  - a task in a folder of yours or a copy;
  - its live steps and answer;
  - its changes and Apply;
  - continuing it;
  - comparing agents, with a judge;
  - history.
- Projects (your trusted folders) as the way in.
- The same look, themes and conventions as the Studio:
  - the status area, hover help on every control, ">_" with the CLI command
    for an action;
  - no `window.confirm`;
  - in-process backend calls.
- Safe by the same rules: trust per folder, permissions answered by
  access, nothing applied without you.

**Non-goals (here)**
- **An editor.** Files open in your editor (`code`, `$EDITOR`, the OS
  default); Lexi Code shows diffs and doesn't edit.
- **A terminal.** Agents run commands only in copies, per G3/G4; there's no
  interactive shell.
- **Chat with provider models.** That's the Studio.
- **Approving permissions one by one.** §8 proposes it as a later step; the
  first version answers by access, as the CLI does.

## 3. What it shows

```
┌───────────────┬───────────────────────────────────────────────────────────┐
│ Projects      │  my-app · ~/projects/my-app                       ⚙ Agents│
│  ▸ my-app     │ ┌─────────────────────────────────────────────────────────┐│
│    lexi       │ │ Make the upload retry work on Windows                   ││
│  + Add…       │ │ Agents: [claude-code ✓] [codex ✓] [+]   Folder: ◉ Copy  ││
│               │ │ Judge: anthropic · claude-…        ○ Read  ○ Own  [Run] ││
│ Recent        │ └─────────────────────────────────────────────────────────┘│
│  ● Fix retry  │  claude-code ▸ running 0:42 · ~$0.08    codex ✓ 1:10       │
│  ○ Why flaky  │  ┌ Steps ─────────────────┐  ┌ Steps ─────────────────┐    │
│  ◐ Compare…   │  │ › Read src/upload.rs   │  │ › Ran cargo test       │    │
│               │  │ › Edit src/upload.rs   │  │ › Changed upload.rs    │    │
│               │  │ ✗ Refused: rm -rf …    │  └────────────────────────┘    │
│               │  └────────────────────────┘  Answer · Changes (2, +9 −3)  │
│               │                              [Apply…] [Continue…] [Open]   │
│               │  Judged by claude-…: best codex (9/10) — …                 │
└───────────────┴───────────────────────────────────────────────────────────┘
```

- **Projects rail.** Your trusted folders (`trusted_folders`), named by
  folder, plus **Add…** (pick a folder; the trust question is a dialog that
  explains read or copy). Under them, **Recent**: that project's tasks and
  comparisons, newest first, with status dots (running, done, failed,
  applied). "No project" (own-folder tasks) is a project too.
- **The task box.**
  - The prompt.
  - The agents: one runs a task, several a comparison. They're chips like
    the Studio's picks, with installed and signed-in marks.
  - The folder: **Copy** (the default for a git project), **Read** (it reads
    your folder), or **Own** (an empty folder of its own, for a question that
    isn't about the project).
  - A judge (when several agents are picked), a model and settings per
    agent (⚙), and **Run**.
- **A run.** One column per agent:
  - **Header:** status, time, cost, and how it's billed.
  - **Steps:** the timeline as they come — refusals marked, the plan when
    the agent sends one.
  - **Answer:** rendered Markdown, with images and files from its own
    folder shown as in the Studio.
  - **Changes:** a file list and a coloured diff per file, per turn or for
    the whole task.
  - **Actions:** Apply… (a dry run first, naming the files), Continue… (the
    next turn), Open (the copy in your editor, or reveal it in Finder), and
    Stop.
- **A comparison** adds the judge's verdict under the columns: ranking,
  scores and reasons, with the best one marked. There's **Judge again**
  (another model), and Apply works on any column.
- **Agents (⚙).** The list:
  - installed, signed in and version;
  - billing (its sign-in, or a provider key);
  - model and settings;
  - **Set up…** (install and sign-in steps with the command to copy) and
    **Check again**;
  - drivers (exec or ACP), and adding an agent on a driver.

  This is the panel proposed in A4, in its right home.
- **Settings:** `agents_parallel`, task retention (`agent_tasks_keep`), how
  much a judge reads (`agent_diff_chars`), trusted folders (remove), theme
  (the Studio's `themes.json` and `theme`).

## 4. How it's built

- **A second Tauri crate, `lexi-code`,** in the workspace:
  - its own window, icon and bundle id (`com.lexi.code`), on the same
    `lexi-host`;
  - like the Studio, no Node and no localhost server: the webview calls Tauri
    commands served in-process.
- **Backend** (`lexi-code/src/backend.rs`): thin, over `lexi_host::agents`.
  - **Calls:** `api(method, path, body)` for the plain calls —
    `/api/agents`, `/api/agents/set|add|rm`, `/api/drivers`, `/api/tasks`,
    `/api/tasks/get|rm|apply`, `/api/comparisons`, `/api/trusted`,
    `/api/trust`, `/api/config`.
  - **Streams:** `task_run`, `task_continue` and `compare_run`, streamed
    through a Tauri `Channel` as `{event: step|delta|done|judged, agent,
    …}`, as the Studio's `session_send` streams.
  - **Stop:** `cancel_request` (dropping the future ends the agent's
    process group; §7 adds ACP's `session/cancel` first).
- **Frontend** (`lexi-code/frontend/`). It shouldn't be one 9,700-line file.
  It should be:
  - **`index.html`** and a few plain ES modules (`app.js`, `task.js`,
    `compare.js`, `agents.js`), no build step;
  - **a shared module**, `ui-common/` at the workspace root, copied into
    both apps' `frontendDist` by `build.rs`. It holds what both apps use:
    - `openDialog` / `confirmDialog`, `setStatus` and the message list;
    - `DataTable`;
    - Markdown rendering (marked + DOMPurify, vendored);
    - themes (the `:root` tokens, `themes.json`, `scheme: auto`);
    - the `data-tip` hover help and the ">_" command help (`CLI_COMMANDS`,
      per app);
    - `ICONS`.
  - **The Studio moves to `ui-common` piece by piece** (§9, C5), not first:
    Lexi Code starts by copying what it needs, and the copies are folded
    together once both apps use them.
- **Tests:**
  - **Desktop guard tests, as in the Studio:** every `<button data-tip>` has
    a `data-cmd`, and every `CLI_COMMANDS` key names real commands.
  - **Backend unit tests over the fake agents:** `fake_claude.py`,
    `fake_codex.py` and `fake_acp.py` as agents' `command`s.
  - **Layout checks:** headless Chrome against a stubbed `window.__TAURI__`,
    as the Studio does.
- **Releases:**
  - Both apps are built by `release.yml` from the same tag, as separate
    installers (`Lexi-x.y.z.dmg`, `Lexi-Code-x.y.z.dmg`).
  - The Studio's About and the CLI's `lexi version` mention Lexi Code when
    it's installed.
  - One CHANGELOG, with a "Lexi Code" section.

## 5. What the library still needs

These are small additions to `lexi_host::agents`. Each is reachable from
the CLI and Python, per the surface principle.

1. **Events that say which turn and task they belong to.**
   - `run_task` / `compare_agents` report a `Started {task}` event first, so
     the UI can show the task (and its folder) before the first step.
   - Events gain `ToolStatus {id, status}` (G3 reads it but doesn't pass it
     on), so a step can turn ✓ or ✗.
2. **Steps with more than a label** (`{label, kind, status, refused?}`),
   kept in the turn for the timeline after a restart. The CLI keeps
   printing labels.
3. **The plan** passed on as an event, not only kept in metadata.
4. **Continuing a comparison:** `continue_comparison(id, prompt)` (one more
   turn of each task, then judge again).
5. **Per-file diffs:** `task_diff(id, turn?)` → `[{path, status, insertions,
   deletions, patch}]`, for the whole task (base..last) or one turn; it
   includes what Apply would put in and what's already applied.
6. **Stop over ACP:** send `session/cancel` and wait briefly for
   `stopReason: cancelled` before ending the process group, so the turn is
   saved as cancelled with its steps.
7. **Opening a task's folder:** the worktree, its own folder, or a file in
   your editor or file manager. The Studio has `images_reveal`; this
   generalizes it.
8. **Task titles and notes:** rename a task, and (later) pin it like a
   session.

## 6. What stays out of the Studio

- The Studio has no agents UI.
- Its CLI tab still runs `lexi agents …` in-process, so everything stays
  reachable there, with Stop.
- A "Lexi Code" item in the Studio's header menu opens Lexi Code when it's
  installed (`open -b com.lexi.code`), and says how to get it otherwise.

## 7. Safety, as in the library

- **Trust** is asked in a dialog when a project is added or a task first
  uses a folder. It's remembered in `trusted_folders`, and **Settings** can
  remove a folder.
- **Permissions** are answered by access, never by a person in the first
  version. Refusals show in the timeline with their reason.
- **Apply** always does a dry run first and names the files. Nothing is
  committed.
- **Keys** stay in the key store. An agent's billing names a provider key,
  never its value.

## 8. Later: approving permissions as they come

ACP agents ask for every permission (`session/request_permission`). A
"Ask me" access (for a folder of yours or a copy) would show each request in
the run's column — the tool, its kind and locations, the agent's options —
and wait for you, with the access rules as the default and a time limit.
The library would get a `PermissionAsk` event and an answer call. Exec
drivers can't ask (their modes are fixed per run), so this is ACP only.

## 9. Rollout

| Step | What |
|---|---|
| **C1** | The `lexi-code` crate, window and backend skeleton; Agents ⚙ (list, set up, check, set); a single task — Own or Read — with live steps and the answer, Stop, Continue; Recent. Library: §5.1–5.3 |
| **C2** (built) | Repositories and efforts ([efforts-design.md](efforts-design.md) §8 replaces this step's projects): **Open…** a repository (the trust dialog the first time), remembered in the rail (`code_repos` in config.json) with your working copy's branch and changes (read-only) and its open efforts; a new effort (size it first, solo, solo + review, compete; base, budget); the effort's view — a stepper (Triage → Design → Implement → Compare → Converge → Ship), the triage's verdict and recommendation (**Go with it**, or another shape), one column per attempt (live steps, its answer, what it changed, its check, Continue, **Pick**), cost and budget, **Prepare the pull request** (a dry run: title, description, branch, squash, draft) then **Push and open PR** (asks), Close, Delete. Stop stops the agents. |
| **C3** (built) | The rest of the effort view: Design (the thread beside the doc, Approve), Compare (Check, cross-reviews, the judge's ranking, Judge again, a per-file diff viewer, attempt against attempt), Converge (Synthesize, use my branch), review rounds (Next round, with the PR's comments); copy tasks' Changes, Apply and Open (§5.5, §5.7). As built: the diff viewer is a dialog (files on the left, the coloured patch on the right; "against the base" or "against ATTEMPT", or a task's turn) over `efforts::effort_diff` / `agents::task_diff` (`git::file_diffs`: per-file `{path, status, insertions, deletions, binary, patch, cut}`); Check asks for the command (prefilled from `check_attempts`' dry run); the judge is named in a field (`PROVIDER[:MODEL]`, prefilled with the last one); **Open** uses `code_editor` from config.json (a command; default VS Code), **Reveal** the file manager, both only for paths in an opened repository, a trusted folder or a task's folder; the new-task form gains "Changing a copy of one (git)". Not yet: the doc's history, a branch's ahead/behind. |
| **C4** (built) | Settings; release packaging (two installers from one tag); the Studio's "Lexi Code" item. As built: **Settings** (`GET/POST /api/settings`: `agents_parallel`, `agent_tasks_keep`, `agent_diff_chars`, `effort_check_timeout` (now checked by `set_config` and listed by `lexi config list`), `code_editor`, `theme`; empty puts one back to its default) with the trusted folders (Remove: `/api/untrust`) and the theme cards; the themes are the Studio's — its theme code moved to `lexi-desktop/src/themes.rs`, which Lexi Code includes by `#[path]` — and `theme` in config.json is shared. `release.yml` builds `lexi-desktop` and `lexi-code` on each platform (a matrix of app × OS) into the same draft release; a test keeps the two versions equal. The Studio's header has a **Lexi Code** button (`/api/lexi-code`, `/api/lexi-code/open`): it opens the app found in /Applications or ~/Applications (macOS), `%LOCALAPPDATA%`/`%ProgramFiles%\Lexi Code` (Windows) or on the PATH, else says what it is and links to the releases. Not done: the Studio's About and `lexi version` naming Lexi Code. |
| **C5** (built) | `ui-common`: fold the shared pieces of both apps together. As built: `ui-common/web` (`lexi-ui.js` defines `window.LexiUI` — a classic script, since the Studio's page is one inline script and Lexi Code's an ES module — with `lexi-ui.css` and the vendored marked/DOMPurify) is copied into each app's `frontend/common/` by its `build.rs` (`ui-common/copy.rs`; gitignored, written only when changed); it holds the dialogs, the message area with its recent-messages list, the hover help with ">_" (each app passes its own `commands(el)`; the Studio adds Python and ▶ CLI), Markdown with web links sent to the browser, and the theme helpers. `ui-common/themes.json` + `themes.rs` and `links.rs` are Rust both apps include by `#[path]`. Lexi Code gains the Studio's message list, copyable ">_" commands, and links in answers that open in the browser (before, a link took over its window). `DataTable` and `ICONS` stay in the Studio until Lexi Code needs them. |
| **later** | Approving permissions as they come (§8); images and files in prompts; MCP servers for agents |

Each step is its own PR with green CI, as usual.

## 10. Open questions

1. **The name.** *Lexi Code* (proposed), or *Lexi Agents*?
2. **One installer or two?** *Proposed:* two, from the same release.
   Someone who wants only the API studio shouldn't get an agents app. A
   combined macOS bundle could come later if wanted.
3. **The default folder for a task in a git project.** *Proposed:* Copy,
   since it's what makes agents useful for code. Read is one click away.
4. **Shared UI first, or copy and then share?** *Proposed:* copy, then
   share (C5), so C1 doesn't start with a refactor of the Studio.
5. **Where Recent lives.** Per project (proposed), or one list for all, with
   a project filter?
