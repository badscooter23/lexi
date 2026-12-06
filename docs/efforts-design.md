# Efforts: Several Agents on One Change, with Git — Design

**Status:** accepted · 2026-12-05 · E1–E5 built (§10): `lexi_host::efforts`, `lexi effort …`, `lexi.efforts`
**Next:** [change-lifecycle-design.md](change-lifecycle-design.md) renames these (effort → change, attempt → draft, ship → submit, round → revision) and adds review, merge, and finishing locally without GitHub.
**Builds on:**
- [agent-abstraction.md](agent-abstraction.md): agents, drivers, tasks, git worktree copies, Apply, comparisons with a judge, trust;
- [coding-app-design.md](coding-app-design.md): Lexi Code;
- the Studio's chat sessions (judge, synthesis), for the design discussion.

**Replaces:** an earlier draft of this PR that made "projects" records in Lexi's home. Here, your repository is the project.

## 1. The idea

A coding agent used alone — Claude Code, Codex — already works with git, makes commits and opens PRs. Lexi adds little to a single agent. What Lexi can add is **several agents on the same change**:

- **Different attempts.** Independent attempts explore different approaches.
- **Comparison.** They can be compared on facts (diffs, tests) and judgment (a judge, and the agents reviewing each other).
- **Convergence.** The result is the best attempt, or a synthesis of their strengths, which is better than any one of them.

That's worth its cost only for changes big or open enough to have more than one good answer. So an **effort** is shaped to its change:

- a simple change goes to one agent and straight to a PR;
- a complex one gets a shared design discussion first, then competing implementations, then a converged PR.

**What does the coordinating:** Git's own tools — branches, worktrees, diffs, merges and pull requests — not anything Lexi invents.

## 2. Concepts

- **Repository:** any git repository you open in Lexi Code (or name with `--repo` in the CLI). There's no registration: opening a folder is enough, like an editor. Lexi remembers recent ones as an app setting.
- **Effort:** one change you want, which ends as one PR. It has a goal (a prompt, an issue, or an existing PR to improve), a **base** (a branch, `main` by default, or the PR's branch), a **shape** (§3.0) and **phases**.
- **Attempt:** one agent's work on the effort, on its own branch, in its own worktree: an agent task (G2–G4) in a copy.
- **Round:** one pass of the phases after the first. The next round's prompt is your follow-up, or the PR's review comments.

## 3. Phases

Each phase can be skipped. A small effort is triage, one attempt, then ship.

### 3.0 Triage: how big is this?

Before anything runs, Lexi sizes the change and recommends a shape:

| Shape | When | What runs |
|---|---|---|
| **Solo** | small and clear (a rename, a flag, a local fix) | one agent → PR |
| **Solo + review** | medium | one agent, then a second agent reviews its diff → PR |
| **Compete** | large, risky, or open (several plausible designs; public interfaces, data formats, many modules) | design (optional) → 2–3 agents → compare → converge → PR |

- **Who sizes it.** An agent, read-only on the base, with a short turn limit (§11.5). It reads the goal and the code it would touch, and returns a structured verdict:
  - `{shape, design: needed|optional|no, reasons, areas: [paths], risks, estimate}`;
  - `estimate` is a rough sense of files touched and how open the design is.
- **You decide.** Lexi Code shows the recommendation, with its reasons and a rough cost (agents × expected time). You take it or choose another shape.
- **Skipping triage.** You can name the shape when you start ("just one agent", "compete with claude-code and codex"), and triage is skipped.

### 3.1 Design: a shared workspace

This phase runs for efforts that need a design (triage says so, or you ask).

- **The doc.** One design doc for the effort: `docs/design/<effort>.md`, on the effort's design branch, `lexi/<effort>/design`.
- **The discussion.** A shared thread among you and the agents. Each agent works read-only on the base, plus the design branch, so it can read the code. Each agent's turn sees the thread so far and the current doc:
  - agents propose approaches;
  - they critique each other's proposals and the doc;
  - they answer your questions.

  This is the multi-model chat of the Studio's sessions, with agents as participants. It's the use agents fit: they can read the code they're discussing.
- **One editor.** An agent you pick, or the synthesizer, folds the discussion into the doc, as commits on the design branch. Agents propose; the editor writes. That avoids conflicting edits to one file.
- **Approval.** You approve the doc. Its commit becomes the effort's **design base**: every implementation branch starts from it, and the PR carries it (§11.6).

### 3.2 Implement: one agent, or several competing

- **Solo:** one attempt, `lexi/<effort>/<agent>`, from the base (or the design base).
- **Compete:** each chosen agent gets its own attempt from the same base. They run concurrently, `agents_parallel` at a time. Each works in its own worktree, so they don't touch each other or your working copy.
- **Each turn** ends in a commit on its branch (§4.3). You can give follow-ups to one attempt (Continue) or all of them.

### 3.3 Compare

For each attempt, Lexi gathers:

- **Facts:**
  - its diff against the base (files, size);
  - the repository's **check** (§5.2), run in its worktree: build, tests, lint — pass or fail, and the output;
  - whether it merges cleanly into the current base.
- **Cross-review (optional).** Each agent reviews the others' diffs (read-only, as data) and says what each does well, what's wrong or risky, and what it would take from it. This gives a judge, and you, more than any single attempt shows.
- **A judge:** a provider model (§3 of G4: blind labels, diffs cut at `agent_diff_chars`). It reads the goal, the design, each diff, the checks and the reviews, and ranks the attempts, with reasons and scores.

### 3.4 Converge

- **Pick.** One attempt's branch becomes the effort's result.
- **Synthesize.** A synthesis attempt, `lexi/<effort>/synth`, starts from the best attempt's branch. The agent of your choice (by default the winner's) gets:
  - the other diffs;
  - the reviews and the judge's notes;
  - the instruction to fold in what's better elsewhere, without regressions.

  It's checked like any attempt. You choose between the winner and the synthesis.
- **By hand.** You cherry-pick commits or files across attempt branches with your git tools, onto a branch of your own, and tell Lexi which branch is the result.

### 3.5 Ship, and review rounds

- **Ship.** Lexi pushes the result as the PR branch (`<effort>`, or the existing PR's branch) and opens the PR, or updates the one the effort started from, with `gh`.
  - The PR's title and body come from the goal, the design doc (linked) and a short summary of how the result was chosen. That summary covers the attempts, the checks and the judge's verdict.
  - Pushing is the one action that leaves your machine. Lexi asks every time (§4.5).
- **A review round.** The PR's review comments (or your follow-up) become the next round's prompt:
  - **one agent:** the result's own attempt continues on the PR branch;
  - **compete again:** each agent continues from the result, on new attempt branches (`lexi/<effort>/r2/<agent>`).

  Then compare, converge and ship again, as new commits on the PR branch.

## 4. The git model

### 4.1 Branches

Every branch Lexi makes starts with a prefix (`lexi/` by default):

- `lexi/<effort>/design`: the design doc;
- `lexi/<effort>/<agent>`: an attempt (round 1);
- `lexi/<effort>/r<N>/<agent>`: an attempt in round N;
- `lexi/<effort>/synth`, `lexi/<effort>/r<N>/synth`: a synthesis;
- the PR branch: `<effort>` (no prefix: it's yours once shipped), or the existing PR's branch.

`<effort>` is a slug of the goal, made unique (`fix-upload-retry`). The branches are ordinary branches: `git log`, `git diff`, `git checkout`, your editor and `gh` all see them.

### 4.2 Worktrees

- **Where:** each attempt's worktree is in Lexi's home, `~/.lexi-cli/worktrees/<repo>-<id>/<effort>/<agent>` (`<id>`: a short hash of the repository's git folder). It's out of `git status` and out of your working copy.
  - *As first built (E1–E5) they were in `<repo>/.git/lexi/worktrees/…`, but agents won't write there:* Claude Code treats anything under `.git` as a sensitive place that needs a person's approval (denied in `-p` mode), and Codex's sandbox keeps `.git` read-only. Worktrees made there are moved to the new place (`git worktree move`) at the effort's next step, and their tasks start a fresh conversation with a recap of the turns so far, since an agent may not find its conversation from the new folder. Lexi's worktrees folder counts as trusted (it only holds worktrees of repositories you trusted).
- **Lifetime:** they're made when an attempt starts. They're removed when the effort is closed, or when you remove an attempt; its branch stays until the effort is cleaned up (§4.6).
- **Your working copy** is never used for an attempt: you can keep working, even on the base branch.

### 4.3 Commits

- **On attempt branches:** an agent may commit as it works; agents do. At the end of each turn, Lexi commits what's left.
  - Lexi's commits are by `Lexi <lexi@localhost>`, unsigned, with your hooks off.
  - The message is `turn N: <the prompt's first line>`.
  - Trailers record the source: `Lexi-Effort`, `Lexi-Agent`, `Lexi-Model`, `Lexi-Round`.
- **On the PR branch,** at ship time, you choose how it looks (§11.3, proposed: squash):
  - the result's commits as they are;
  - or squashed into one commit authored by you, with `Co-authored-by:` trailers naming the agents whose work is in it (a driver's `co_author`, e.g. Claude Code's `Claude <noreply@anthropic.com>`), and `Lexi-Effort` / `Lexi-Agent` trailers.

  The squashed commit is made with `git commit-tree` (the result's tree on the PR branch's last commit), as you: your name and address, with no checkout. Your commit hooks don't run on it; your pre-push hook does, when Lexi pushes. Shipping again adds one commit per ship, for what changed since the last one.

### 4.4 What agents may do

- **Agents work only in their own worktree,** on their own branch. Commits there are fine.
- **They must not push or open PRs.** N agents would race to update the same PR, and only the converged result should be published.
  - Lexi tells them so in the task's instructions.
  - On ACP agents, Lexi refuses `execute` requests whose command publishes (`git push`, and `gh pr|release|repo|issue` commands other than `view`, `list`, `diff`, `status`, `checks` and `download`; `gh api` with a method or fields), in any copy.
  - On exec drivers, it relies on their sandbox: Codex's `workspace-write` has no network by default, and Claude Code's `acceptEdits` refuses commands.
- **Reading the rest of the repository** (other branches, history) is fine.

### 4.5 What Lexi will and won't do to your repository

Lexi **does**:
- make branches under its prefix, and worktrees under `.git/lexi/`;
- commit on its own branches;
- fetch, so it can start from or update a PR;
- push the result branch and open or update the PR, when you confirm it (`gh pr create`; `gh_command` in config.json names another command).

Before it moves the PR branch, Lexi checks that the branch is where it left it, and that no worktree (your working copy included) has it checked out. A branch of yours with the effort's name is never used: the effort gets another name, or the ship another branch (`--branch`).

Lexi **never**:
- commits to, rebases, resets or deletes a branch of yours (the base, `main`, or a branch you made), except the PR branch it shipped, and then only by adding commits;
- changes your git config;
- runs your hooks on its own branches;
- touches your working copy (no checkout, stash or apply in it, unless you ask for Apply, §4.7).

### 4.6 Cleaning up

**Close effort** removes its worktrees, and deletes its `lexi/<effort>/…` branches (the attempts, design and synthesis). It keeps the PR branch, and keeps any branch you mark **Keep**. A closed effort's record stays (§5.1) until you delete it.

### 4.7 Apply, as before

Apply puts an attempt's changes into your working copy, uncommitted, for when you'd rather finish the change yourself than ship a PR. It's G4's Apply: `git apply --check`, then `git apply`.

### 4.8 Starting from an existing PR

The base is the PR's head (`refs/pull/N/head`, fetched). The goal is the PR's description, plus your prompt. Shipping adds commits to the PR's branch: Lexi fast-forwards it, and never force-pushes. This needs push access to the branch, otherwise Lexi opens a new PR against it.

## 5. Where state lives

### 5.1 In the repository's `.git/lexi/` (local to the clone, never committed)

```
.git/lexi/
  efforts/<effort>/effort.json      # goal, base, shape, triage verdict, phases, rounds,
                                    # attempts (agent, branch, task ids, checks, cost),
                                    # reviews, judgements, the result, the PR
  efforts/<effort>/design-thread.json  # the design discussion
  worktrees/<effort>/<branch>/      # attempts' worktrees
```

Agents' turn records (steps, answers, costs) stay the agent tasks they already are (G2), referenced by id from `effort.json`.

### 5.2 Optional, checked in: `.lexi.yaml` at the repository's top

```yaml
agents: [claude-code, codex]   # who competes by default
judge: anthropic               # PROVIDER[#KEY][:MODEL]
check: cargo test --workspace  # how an attempt is checked (§3.3)
design_dir: docs/design        # where design docs go
branch_prefix: lexi/
```

A team can share these. Without the file, Lexi detects a check (`Cargo.toml` → `cargo test`, `package.json` → `npm test`, `pyproject.toml` → `pytest`), and the app asks you to confirm it once (§11.4).

### 5.3 In Lexi's home, as now

Agents and drivers (`agents/agents.yaml`), provider keys, trusted folders, `agents_parallel`, and the list of recently opened repositories. Nothing about a repository's efforts.

## 6. What's reused

| Piece | From |
|---|---|
| Agents, drivers (exec, ACP), billing, sign-in checks | G2, G3 |
| An attempt = an agent task in a copy: worktree, per-turn commit, diff, Continue | G2, G4 (worktree location and branch names change) |
| Running agents concurrently, `agents_parallel` | G2, G4 |
| A judge: blind labels, verdict parsing, `agent_diff_chars` | G4 (`compare_agents`), sessions (`ask_model`) |
| The design discussion: a shared thread, a synthesizer that writes | the Studio's sessions (judge, synthesis), with agents as participants |
| Trust before agents work in a folder | G4 (opening a repository trusts it, with the dialog) |
| Lexi Code: live steps, timelines, refusals, Stop | C1 |

## 7. Library, CLI and Python

A new module, `lexi_host::efforts`, over `agents`. Every function is reachable from the CLI and Python:

| | Library | CLI (`lexi effort …`, in the repository or with `--repo PATH`) |
|---|---|---|
| start | `start_effort(repo, {goal \| pr, base?, shape?, agents?})` | `effort start "goal" [--pr N] [--base B] [--solo \| --compete A,B]` |
| triage | `triage(effort)` | `effort triage` |
| design | `design_turn(effort, message)`, `approve_design(effort)` | `effort design "…"`, `effort design --approve` |
| implement | `implement(effort, {agents})`, `continue_attempt` | `effort implement`, `effort continue AGENT "…"` |
| compare | `check_attempts`, `cross_review`, `judge_effort` | `effort check`, `effort review`, `effort judge [--judge M]` |
| converge | `pick(effort, attempt)`, `synthesize(effort, by?)` | `effort pick AGENT`, `effort synthesize [--by AGENT]` |
| ship | `ship(effort, {squash?})`, `next_round(effort, prompt?)` | `effort ship [--squash]`, `effort round ["…"]` (PR comments by default) |
| look | `list_efforts(repo)`, `get_effort` | `effort list`, `effort show [NAME]` |
| close | `close_effort(effort, keep?)` | `effort close [--keep BRANCH]` |

**Python:** `lexi.efforts.*`, the same operations.

**Events:** each phase streams the agent events Lexi Code already shows (C1), tagged with the attempt, plus phase events (`triaged`, `checked`, `judged`, `shipped`).

## 8. Lexi Code

This replaces the coding-app design's projects (its C2).

- **Repositories**, not projects:
  - **Open…** a folder that's a git repository; the trust dialog appears the first time;
  - recent ones in the rail;
  - under each, its efforts, with their phase.
- **An effort's view** is a **phase stepper**: Triage → Design → Implement → Compare → Converge → Ship. Each step is shown or skipped by the shape.
  - **Triage:** the verdict, reasons and cost; choose the shape and agents.
  - **Design:** the thread (you and the agents) beside the doc (rendered, with its history), and **Approve**.
  - **Implement:** one column per attempt (live steps, answer, branch, Continue), as C1's task view.
  - **Compare:** per attempt, the diffstat, check (pass/fail, output), cross-reviews and the judge's ranking; a per-file diff viewer; attempt against attempt.
  - **Converge:** Pick, Synthesize (by whom), or "use my branch".
  - **Ship:** the PR's title and body (editable), squash or not, and **Push and open PR**. Then the PR's link, and **Next round** (with its comments).
- **Git, kept thin:** the base, each branch with its ahead/behind, and your working copy's branch and status (read-only). No staging, committing or pushing UI beyond §3.5 and §4.7.

## 9. Costs and limits

- **The estimate.** Triage's estimate and the shape set a rough cost. Compete with three agents is about three times Solo, plus reviews and a judge. Lexi Code shows it before you start, and the running total (agents' own cost reports, plus the judge's tokens).
- **A budget.** An effort can have one (`budget_usd`): a phase that would pass it asks first.
- **Concurrency:** `agents_parallel`, as now.

## 10. Rollout

| Step | What |
|---|---|
| **E1** | Efforts in the library, CLI and Python:<br>• the git model (§4): branches, worktrees in `.git/lexi/`, commits and trailers, no pushing by agents<br>• Solo: start, implement, ship (push and open a PR, confirmed), close<br>• `effort.json` |
| **E2** | Compete:<br>• several attempts<br>• checks (`.lexi.yaml`, detection)<br>• the judge<br>• Pick<br>• rounds from PR comments |
| **E3** | Converge further: cross-review, synthesis |
| **E4** | Triage (the verdict, the recommendation, the budget) |
| **E5** | The design phase: the shared thread, the editor, the doc, Approve |
| **C2–C4** | Lexi Code, alongside E1–E5: repositories, the effort view and its steps, as each step lands |

E1 alone is already a usable "one agent → PR" flow. Each later step adds to it.

**E1 as built:** `effort start` (goal, `--base`, `--agent`, `--model`, `--key`, `--set`, `--system`; it runs the attempt unless `--no-run`), `implement`, `continue`, `show`, `list`, `ship` (`--dry-run`, `--keep-commits`, `--title`, `--body`, `--branch`, `--remote`, `--no-pr`, `--draft`; asks unless `--yes`), `close` (`--keep BRANCH`; asks when nothing was shipped), `rm`. Starting from an existing PR (§4.8), `.lexi.yaml`'s `check` and `judge`, and fetching before starting come with E2. An attempt is an agent task (`agents tasks show`), kept as long as its effort: `agent_tasks_keep` doesn't count it, and `agents tasks rm` refuses it.

**E2 as built:**
- **Compete:** `effort start --compete A,B` (alone: `.lexi.yaml`'s `agents`) makes one attempt per agent; `implement` and `continue` run them at once, `agents_parallel` at a time.
- **Check** (`effort check`): `--command` (remembered in `.git/lexi/settings.json`), else `.lexi.yaml`'s `check`, else the remembered one, else one detected from `Cargo.toml`, `package.json`, `pyproject.toml`/`setup.py`/`pytest.ini`, `go.mod` or a Makefile's `test:` target. A detected check needs your yes (`--yes`) the first time, and is remembered once run.
  - Checks run one attempt after another, through the shell, in each worktree, within `effort_check_timeout` seconds (default 1800).
  - Each is kept as the attempt's `check`: `{status: pass|fail|error, exit_code, ms, merges, tail, log}`. `merges` comes from `git merge-tree --write-tree` against the base branch as it is now; it's null on git before 2.38.
- **Judge** (`effort judge`): `--judge`, else `.lexi.yaml`'s `judge`, else the last one. It reads, blind, the goal (and the round's prompt) and each attempt's last message, diff (cut at `agent_diff_chars`) and check.
  - Its instructions are `lexi-core/efforts/judge.md`, overridable as `agents/effort-judge.md` in Lexi's home.
  - The verdict is kept as `judgement`, with its round.
- **Pick** (`effort pick AGENT`) sets `result`. With several attempts, `ship` refuses until one is picked. The pull request's description lists the attempts, checks and scores.
- **Rounds** (`effort round ["…"] [--compete [A,B]] [--no-comments]`): the prompt is yours, plus the pull request's review comments since the last ship, read with `gh pr view --json comments,reviews` and `gh api …/pulls/N/comments`.
  - **Alone:** the result's agent continues its own conversation, with `Lexi-Round: N` on its commits.
  - **Competing:** each agent gets a new attempt on `lexi/<effort>/r<N>/<agent>`, starting from the result's commit. The goal is quoted in its prompt, and a new pick is needed.
  - Each round is recorded in `rounds`.

**E3 as built:**
- **Ids and letters.** Every attempt has an `id`: its agent's name, `synth`, or `yours`. Each round's attempts get letters (`letters: {round: {A: id}}`), assigned in a shuffled order the first time they're needed. The reviews and the judge use the same letters, so a review's "B" is the judge's "B"; the judge still sees the answers in a shuffled order.
- **Cross-review** (`effort review [--agents a,b]`): each attempt's agent reads, in its own worktree (read access: Claude Code's plan mode, Codex's read-only sandbox), the others' last messages and diffs under their letters. It's told its own letter, and it writes `## <letter>` sections: what's good, what's wrong or risky, what it would take.
  - The reviews run at once, as agent tasks tagged with the effort, kept and forgotten with it.
  - Each is kept in `reviews: [{round, reviewer, letter, task, status, text}]`; a reviewer's earlier review in the round is replaced.
  - The judge gets the reviews as `<review by="B">` blocks. Its instructions say to weigh them by what the diffs show.
- **Synthesis** (`effort synthesize [--by AGENT] [--from ATTEMPT]`): one per round, the attempt `synth`, on `lexi/<effort>/synth` (`…/r<N>/synth`). It starts from the judge's best this round (else the picked attempt, else `--from`), and it's written by that attempt's agent unless `--by` names another.
  - The prompt holds the goal (quoted), the other attempts' messages and diffs, the reviews and the judge's ranking with reasons.
  - It's checked, judged and picked like any attempt. Picked, its commit's co-authors are every agent of the round.
- **By hand** (`effort pick --branch BRANCH`, `use_branch`): a branch of yours that carries on from where shipping starts (the base, or the last ship) joins the round as `yours` and is picked. Lexi never changes or deletes it (`close` leaves it). Its co-authors are the round's agents. A round from it must compete, since it has no agent to carry on.

**E4 as built:**
- **Triage** (`triage`, `effort triage [--agent A]`). The CLI's `effort start` triages unless `--agent`, `--compete`, `--review-by` or `--no-triage` is given. The library's `start_effort` triages only with `triage: true`, which makes no attempts (shape `triage`).
  - **The agent:** `--agent`, else `.lexi.yaml`'s `triage`, else its first agent, else claude-code.
  - **How it runs:** with read access in a detached worktree at the base (`worktrees/<repo>-<id>/<effort>/triage` in Lexi's home, removed afterwards), and `max_turns: 20` where the driver has that setting. Its task is tagged with the effort.
  - **The verdict:** the JSON object at the end of its answer, `{shape, design, reasons, areas, risks, files, open}`. The shape is normalized (`solo + review` → `solo_review`).
  - **The recommendation:** `{shape, agents, reviewer?}`, drawn from `.lexi.yaml`'s agents (else claude-code and codex), keeping those configured. Compete with fewer than two falls back to solo, with a note.
  - **Costs:** the average first-turn cost of attempts in this repository's efforts, times 1, 1.5 or 3 by shape.
  - The CLI asks "Go with …?" (`--yes` takes it). Unanswered, the effort waits.
- **Choosing a shape** (`choose_shape`, `effort implement [--solo [A]] [--review-by B] [--compete [A,B]]`): only for an effort with no attempts yet. It defaults to the recommendation, and the start's model, key, settings and system (`defaults`) carry over.
- **Solo + review** (`shape: solo_review`, `reviewer`). With one attempt in the round, `cross_review` runs the reviewer (`--reviewer` or the effort's), read-only in the attempt's worktree. Its review has no letter.
  - `address: true` (`effort review --address`) then continues each reviewed attempt with the reviews of its work: its `## <letter>` section (`review_section`), or the whole review when there are at most two.
  - The pull request's description says "Reviewed by …".
- **Cost and budget.**
  - `cost: {usd, turns, unreported}` is the sum of the agents' reported `cost_usd` over the effort's attempts, reviews and triage.
  - `budget_usd`, from `start --budget` or `set_budget` / `effort budget USD|none`, is checked before each step that runs agents: implement, continue, review and address, synthesize, round, and triage. The estimate is the average reported turn so far, times the turns to come.
  - When over, the refusal says how to raise the budget. The judge's provider tokens aren't counted yet.

**E5 as built:**
- **The discussion** (`design_turn`, `effort design ["…"] [--agents a,b] [--editor A] [--no-edit]`): only before any attempt has run.
  - The first turn makes the design branch `lexi/<effort>/design` at the base, a worktree for it (`worktrees/<repo>-<id>/<effort>/design` in Lexi's home), and the doc path `<design_dir>/<effort>.md`; `design_dir` comes from `.lexi.yaml`, default `docs/design`.
  - **Who takes part:** `--agents`, else the last turn's, else the effort's attempts' agents, else the triage's recommendation (with its reviewer), else two from the pool.
  - Your message (or, on a first turn without one, "How should we make this change?") joins the thread, kept in `efforts/<effort>/design-thread.json` as `[{n, at, from, kind: message|reply|edit, text, task}]`.
  - **Turns are in order, not at once,** so each agent sees the replies before its own. Each reads the code and the doc in the design worktree, with read access. Each keeps its own conversation across turns, and is sent what's been said since it last spoke.
- **The editor** (default: the first participant) runs with copy access in the design worktree: an effort task whose turns are commits on the design branch, with the usual trailers. It's sent the thread since its last edit, and told to change only the doc. Changing anything else is reported in `design.warnings`.
- **Approval** (`approve_design`, `effort design --approve`) needs the doc committed on the design branch. Its commit (`design.approved.commit`) becomes every unstarted attempt's `base`, and `choose_shape` uses it later.
  - `implement` refuses while a design is unapproved, and tells each agent to follow the doc.
  - Attempts' diffs are against the design commit, so they're the code alone. A ship starts from the effort's base, so the PR carries the doc.
  - The design worktree is removed on approval; the branch goes when the effort is closed.
- **From triage:** a verdict of `design: needed`, taken with `start --yes`, chooses the shape and runs a first design turn, which leaves approval to you.
- **Not built:** `design: local` (keeping the doc out of the PR), and the Studio-style synthesizer as the editor.

## 11. Decisions (proposed answers)

1. **Pushing and PRs: agents, or Lexi?** *Proposed:* only Lexi, only the converged result, and only when you confirm. Agents commit on their own branches (§4.4).
2. **Where worktrees and records live.** *Proposed:* `<repo>/.git/lexi/`. It's local to the clone, invisible to `git status`, and deleted with the repository.
   - *Alternative:* worktrees beside the repository (`../<repo>.lexi/…`), where editors find them more easily.
   - Either way, Lexi Code's **Open** opens an attempt's worktree in your editor.
3. **What the PR's history looks like.** *Proposed:* squash into one commit authored by you, with `Co-authored-by:` trailers for the agents. You can choose "keep the commits" per ship.
4. **The check.** *Proposed:* `.lexi.yaml`'s `check` when there is one, else detected from the repository and confirmed by you once (remembered in `.git/lexi/`).
5. **Who triages.** *Proposed:* an agent, read-only, with a short turn limit. It sizes better than a model working from a file listing, because it can read the code. Triage can be skipped by naming the shape.
6. **Where the design doc lives.** *Proposed:* committed in the PR (`docs/design/<effort>.md`), so reviewers see the reasoning, with `design_dir` (or `design: local`) in `.lexi.yaml` to change or keep it out.
7. **The default number of competing agents.** *Proposed:* two, the installed and signed-in ones you've used most. Three when you choose.
8. **Loose tasks** (G2–G4, outside any effort) stay. They're useful for questions and one-off work, in a folder of their own or reading yours.
