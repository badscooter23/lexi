# Projects and Git in Lexi Code — Design

**Status:** proposed · 2026-12-05 · the answers in §8 are proposals
**Builds on:**
- [coding-app-design.md](coding-app-design.md): Lexi Code, steps C1–C5;
- [agent-abstraction.md](agent-abstraction.md): tasks, copies (git worktrees), Apply, trusted folders, comparisons.

**Scope:**
- what a project is, and what it keeps;
- how agents' work relates to your git repository: where it lives, how it comes back, what Lexi may and may not do to your branches;
- the library, CLI and Python surfaces, and how Lexi Code shows projects.

## 1. Why

Today a task stands alone:
- it names a folder each time;
- its settings are the agent's;
- nothing ties it to the other tasks about the same code.

The coding-app design made a "project" just a trusted folder in the rail. That's too little, because coding with agents is ongoing work on one codebase. A project should remember:
- which agents and settings suit it, and what they should know about it;
- what they've done there: tasks, comparisons, what was applied, what's still waiting.

Most code is in git, and agents already work in git worktrees (G4). So the second half of a project is a clear model of where agents' work lives in your repository, and how it gets back into your work.

## 2. A project

A project is a named record in `~/.lexi-cli/projects/<name>/project.yaml`:

```yaml
version: 1
name: my-app                     # letters, digits, - and _; the folder's name by default
title: My app
folder: /Users/me/projects/my-app   # real path; trusted when the project is made
created: 2026-12-05T10:00:00Z
defaults:                        # what a new task starts with (each can be changed per task)
  agents: [claude-code]          # one runs a task; several, a comparison
  access: copy                   # copy | read | own — copy when the folder is in git
  judge: anthropic               # for comparisons: PROVIDER[#KEY][:MODEL]
  agent_settings:                # per agent, over the agent's own (agents.yaml)
    claude-code: { model: opus, settings: { effort: high } }
instructions: |                  # added to every task's instructions (system prompt)
  Run `cargo test` before you finish. Don't touch the release workflow.
git:
  base: HEAD                     # where copies start: HEAD (your current commit) or a branch
  branch_prefix: lexi/           # every branch Lexi makes starts with it
```

- **Tasks and comparisons belong to a project.** `task.json` and the comparison file get a `project` field. Listing tasks and comparisons can filter by project. A task without one is a "loose" task, as today.
- **What the project knows:**
  - its tasks' state: running, done or failed, changes waiting, applied;
  - a short **log**: a task started, its changes applied or kept as a branch, a comparison judged;
  - the time of each.

  Lexi Code's project view is built from that.
- **The repository's own instructions** (`AGENTS.md`, `CLAUDE.md`) stay where they are. Agents read them themselves, and a copy has them too. The project's `instructions` are only what you want added for Lexi's tasks.
- **Trust:** making a project trusts its folder (`trusted_folders`, G4). Removing the project removes Lexi's records and branches (§4.6), never your folder, and leaves the trust (`lexi agents untrust` removes it).
- **Not a git folder:** fine. Its tasks are Read or Own (a copy needs git), and Lexi Code says so where you'd pick Copy. Lexi doesn't offer `git init`; it's your repository to make.

## 3. Where agents' work lives

A **copy** task (G4) works in a git worktree of your repository, under `~/.lexi-cli/agents/tasks/<id>/work`. Each turn ends with a commit there (`lexi: turn N (agent)`).

This design keeps that, and makes the task's **branch** the unit of work:

- **The branch** is `lexi/<project>/<task-slug>`, for example `lexi/my-app/fix-upload-retry`. The slug comes from the prompt's first words, made unique, instead of today's `lexi/task/<id>`. It's visible in `git branch` and in your git tools. Loose tasks keep `lexi/task/<id>`.
- **It starts** from the project's `git.base`: your current commit by default, or a branch you name.
- **Your uncommitted changes aren't in the copy.** When your folder has them at the start of a task, Lexi Code says so, and offers **Include my uncommitted changes**: `git diff HEAD` applied in the new worktree, then committed there as the task's turn 0.
- **Commits on the task's branch** are Lexi's:
  - author `Lexi <lexi@localhost>`, unsigned, hooks off (as now);
  - the message is `turn N: <the prompt's first line>`;
  - trailers record the source: `Lexi-Task: <id>`, `Lexi-Agent: claude-code`, `Lexi-Model: opus`.

  These commits are a record of what the agent did, not your history.

## 4. How work comes back

### 4.1 Apply (as now)

Apply puts the task's changes into your working folder, uncommitted, for you to review and commit yourself:
- it runs `git apply --check`, then `git apply`, at the repository's top;
- it applies only what's new since the last Apply;
- nothing is touched if the patch doesn't apply cleanly.

It stays the default because it's the least surprising: your branch, your commit, your message.

### 4.2 Keep as branch

**Keep as branch** marks the task's branch to stay:
- deleting the task (by hand, or by retention) removes its worktree but not the branch;
- you can rename it (`lexi/my-app/fix-upload-retry` → `fix-upload-retry`);
- you then merge, rebase or cherry-pick it with your own tools.

The kept branch has the agent's per-turn commits. **Squash** (optional) replaces them with one commit with the task's prompt as its message.

### 4.3 Commit to my branch (later)

This makes one commit on your current branch from the task's changes:
- **message:** the prompt's first line, editable before it's made;
- **author:** your git identity (`user.name`, `user.email`, as `git commit` would use);
- **trailer:** `Co-authored-by: Claude Code (via Lexi) <lexi@localhost>`;
- **hooks:** your repository's hooks run, because it's your branch.

It's refused when your branch has moved in a way the patch doesn't apply to, or when your working folder has changes in the same files. It's a convenience over Apply plus your own commit, so it comes after the rest works.

### 4.4 A pull request (later, per project)

The project needs a remote and `gh` (or a token). This would:
- push the task's (kept) branch;
- open a PR with the prompt as its title and the agent's answer as its body.

This is the only action that leaves your machine, so it's opt-in per project (`git.pull_requests: true`) and asks every time.

### 4.5 Staying current (later)

**Update from my branch** rebases the task's branch onto your current commit, in its worktree:
- on a conflict it stops, puts the branch back as it was, and lists the conflicting files;
- the next Continue can ask the agent to resolve them, in its copy.

### 4.6 What Lexi will and won't do to your repository

- **Lexi makes branches only under `git.branch_prefix`** (`lexi/`), and worktrees only under its own folder.
- **It deletes only its own branches:** a task's branch when the task is deleted (unless kept), and a removed project's.
- **It never:**
  - commits to, rebases or resets a branch of yours (§4.3 is your explicit action, one commit);
  - pushes without §4.4;
  - changes your git config;
  - runs your hooks in its own worktrees.
- **Apply writes only to your working folder,** and only after you confirm the dry run.

## 5. Library, CLI and Python

A new module, `lexi_host::projects`, with each function reachable from the CLI and Python per the surface principle:

| | Library | CLI | Python |
|---|---|---|---|
| list / show | `list_projects`, `get_project` (with its tasks' state and log) | `lexi projects list`, `show NAME` | `lexi.projects.list`, `get` |
| make / change / remove | `add_project(name, folder, …)`, `set_project`, `remove_project` | `lexi projects add NAME PATH`, `set`, `rm` | `add`, `set`, `remove` |
| a task in a project | `run_task` / `compare_agents` take `project` (its defaults fill what the spec leaves out) | `lexi agents run AGENT "…" --project NAME`, `agents compare … --project NAME` | `project=` |
| keep a branch | `keep_branch(task, name?, squash)` | `lexi agents tasks keep [ID] [--as NAME] [--squash]` | `lexi.agents.keep` |
| uncommitted changes in | a spec's `include_changes: true` | `--include-changes` | `include_changes=` |

- **What changes in tasks:**
  - the branch name (§3);
  - turn 0 for included changes;
  - the commit message and trailers;
  - `kept` on a task;
  - a task's deletion leaving a kept branch.
- **The project's log** is appended by tasks (started, finished), Apply, Keep and judging.

## 6. In Lexi Code

This is step C2 of the coding-app design, extended:
- **Projects rail:** your projects, plus Add… (a folder; the name and title from it; the trust dialog) and "No project" for loose tasks.
- **Project view:**
  - its folder and, for git, the current branch and whether there are uncommitted changes;
  - a **Waiting** list of tasks whose changes aren't applied or kept yet;
  - Recent tasks and comparisons;
  - the log;
  - ⚙ the project's defaults, instructions and git settings.
- **The task box** starts from the project's defaults.
- **A copy task:**
  - its branch (with ahead/behind your branch);
  - Changes, as per-file diffs;
  - **Apply…** and **Keep as branch…**;
  - **Open**, which opens the worktree in your editor;
  - a note when your folder had uncommitted changes that weren't included.

## 7. Rollout

| Step | What |
|---|---|
| **P1** | `lexi_host::projects` (make, change, remove, list, the log); tasks and comparisons in a project, with its defaults; CLI `lexi projects …` and `--project`; Python `lexi.projects` |
| **P2** | Git: branch names from the project and the prompt, commit messages and trailers, Keep as branch (rename, squash), including uncommitted changes, the dirty-folder note |
| **C2** | Lexi Code: projects rail and view, the task box's defaults, copy tasks with Changes, Apply, Keep, Open |
| **later** | Commit to my branch (§4.3); Update from my branch (§4.5); pull requests (§4.4) |

## 8. Decisions (proposed answers)

1. **Where a project lives.** In Lexi's home (`projects/<name>/`, proposed), or a `.lexi/` folder in the repository?
   - *Proposed:* Lexi's home. Nothing is written into your repository, and the same repository can have Lexi projects on different machines.
   - A checked-in project file could come later if you want to share settings.
2. **How work comes back.** *Proposed:* Apply stays the default, Keep as branch comes next, and Commit to my branch and pull requests come later.
3. **Who commits.** *Proposed:*
   - on the task's branch, Lexi, with trailers naming the agent and model;
   - on your branch (§4.3), you as author, with the agent as co-author.
4. **Branch names.** *Proposed:* `lexi/<project>/<prompt-slug>`, renameable when kept. The alternative, `lexi/task/<id>`, is stable but unreadable.
5. **Uncommitted changes.** *Proposed:* say so, and offer to include them (as turn 0); not included by default.
6. **How much git Lexi Code shows.** *Proposed:* thin:
   - your current branch and dirty state;
   - per task: its branch, ahead/behind, applied or kept, and its diff;
   - no staging, committing or pushing UI beyond §4's actions (use your own tools for the rest).
7. **Non-git folders.** *Proposed:* allowed, for Read and Own tasks; no `git init` from Lexi.
8. **A task in several projects, or a project with several folders (a monorepo's parts)?** *Proposed:* one folder per project; a subfolder of a repository is fine (copies map to the same subfolder, as G4 does).
