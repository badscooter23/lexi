# A Change's Whole Lifecycle: Plain Words, Review and Merge, With or Without GitHub — Design

**Status:** proposed · 2026-12-06
**Builds on:** [efforts-design.md](efforts-design.md) (E1–E5, built) and [coding-app-design.md](coding-app-design.md) (Lexi Code, C1–C5, built).
**Prompted by:** using Lexi Code on a real repository.
- Its words (effort, attempt, ship, round) were hard to follow.
- It stops once a pull request is open: you can't see the review or merge from it.
- It can't finish a change at all in a repository with no GitHub remote.

## 1. What changes

1. **Plain words**, the same in Lexi Code, the CLI and Python (§2).
2. **The whole lifecycle**, from the first draft to the merge and the clean-up, in one place (§3).
3. **Two ways to finish:**
   - **Local** works for any git repository, including one with no remote: you review and merge it on your machine (§4).
   - **Pull request** is for a repository on GitHub, as today, plus the review's status and the merge (§5).

   A change picks one when it's submitted, and you can switch.

Nothing here changes how agents work (worktrees, branches, a commit per turn), how drafts are compared (check, reviews, judge, synthesis), or the design phase.

## 2. Words

| Now | New | What it is |
|---|---|---|
| effort | **change** | One change to a repository, which ends as one merged commit (or series) on its base branch. |
| attempt | **draft** | One agent's version of the change, on its own branch (`lexi/<change>/<agent>`) in its own worktree. A change has one draft, or several competing. |
| pick | **choose** (a draft) | The draft that goes forward. |
| ship | **submit** / **update** | Put the chosen draft up for review: locally, or as a pull request. Submitting again after a revision updates it. |
| round | **revision** | Another pass after review: the reviewer's comments go to the chosen draft's agent, or to every agent again, competing. |
| — | **review** | Where the submitted change is judged: your own review (local), or the pull request's reviews and checks (GitHub). |
| — | **merge** | Into the base branch: locally, or the pull request's merge. |
| close | **discard** (before merge) / *automatic* (after) | Remove its worktrees and draft branches. |

- **Lexi Code:** the stepper becomes **Plan → Draft → Compare → Submit → Review → Merge**.
  - **Plan** is today's triage and design.
  - **Compare** shows only when there are several drafts, or a reviewer.
- **CLI:** `lexi change start|continue|check|compare|choose|submit|status|revise|merge|discard|list|show|rm`. `lexi effort …` and its old verbs (`implement`, `pick`, `ship`, `round`, `close`) stay as aliases, so scripts keep working.
- **Python:** `lexi.changes`, with `lexi.efforts` as an alias.
- **Storage keeps its names** (`.git/lexi/efforts/`, the `effort` field in a task): internal names don't need a migration.

## 3. The lifecycle

```
           ┌────────── revision (review comments → the chosen draft's agent) ─────────┐
           ▼                                                                          │
Plan ─▶ Draft(s) ─▶ Compare ─▶ choose ─▶ Submit ─▶ Review ── changes requested ─────┘
                                           │          │
                                           │          └─ approved ─▶ Merge ─▶ clean up
                                           └─ local, or a pull request
```

A change's **state** is shown in the rail and at the top of its view:
- **drafting** — agents are working; nothing is chosen yet;
- **ready** — a draft is chosen, not submitted;
- **in review** — submitted, waiting on review;
- **changes requested** — a reviewer asked for more; a revision is next;
- **approved** — it can be merged;
- **merged** — on the base branch; worktrees and draft branches are gone;
- **discarded** — closed without merging.

Each state says what's next ("Choose a draft", "Submit for review", "Merge"). That's the main button in Lexi Code, and the `next:` line in the CLI.

## 4. Finishing locally (any git repository)

The default when the repository has no remote on GitHub, or when you choose it.

- **Submit:** Lexi makes (or updates) the **review branch** `<change>` in your repository from the chosen draft. That's one commit by you, with the agent as co-author (the squash ship does today), or the draft's commits. Nothing is pushed. The state becomes *in review*.
- **Review** happens in Lexi Code's Review step: the review branch's diff against the base (the per-file diff viewer), its check, whether it still merges cleanly, and what the agents' reviews and the judge said. Then you decide:
  - **Request changes:** your notes become the revision's prompt. The revised draft is submitted again, adding a commit to the review branch.
  - **Approve:** it can be merged.

  `lexi change review --approve | --request-changes "…"` does the same from the CLI.
- **Merge** into the base branch, on your machine, after asking. You choose how:
  - **squash** (the default: one commit), **merge commit**, or **fast-forward** when possible.
  - **The base branch checked out in your working copy:** Lexi merges there, but only if the working copy is clean. Otherwise it stops: "commit or stash your changes in `master` first". It never stashes for you.
  - **The base branch not checked out:** the merge is made without a working copy (`git merge-tree` → `commit-tree` → `update-ref`, with the old value).
  - **Conflicts:** nothing changes, the files are listed, and you're offered **Revise to resolve**. The chosen draft's agent merges the base into its draft and fixes the conflicts, then you submit again.
- **After merge:** the change is *merged*. Its worktrees and draft branches go, and so does the review branch, which is now part of the base. The record stays.
- **Pushing your base branch** afterwards stays yours (`git push`): local mode never pushes.

This widens what Lexi does to your repository (efforts-design §4.5). With your confirmation each time, it **commits to your base branch** (the merge), and in that one case **updates your working copy** (only when it's clean and has the base branch checked out). Every other rule stands.

## 5. Finishing with a pull request (GitHub)

The default when `origin` is on GitHub and `gh` is installed and signed in. It's what `ship` does today, plus the rest.

- **Submit:**
  - push the review branch and open the pull request, **as a draft by default**, while you're still iterating;
  - **Ready for review** (`gh pr ready`) marks the candidate;
  - submitting again pushes the revision's commit to the same pull request (never forced).
- **Review status**, read from GitHub (`gh pr view --json …`) when the change is opened and on **Refresh**:
  - open / draft / merged / closed;
  - review decision: approved, changes requested, or waiting, with the reviewers;
  - checks: passing, failing or pending, each with its link;
  - mergeable, or what blocks it (conflicts, required reviews, required checks);
  - new review comments since the last submit, which feed **Revise**.
- **Merge** (`gh pr merge --squash|--merge|--rebase`, after asking): only offered when GitHub says it can merge. If it can't, the blockers are shown, with **Revise** for a conflict and links for checks and reviews.
- **After merge:**
  - fetch;
  - fast-forward your local base branch if it's checked out and clean, or not checked out (asks);
  - delete the pull request's branch on GitHub, as the repository's settings or a checkbox say;
  - clean up as in §4.

A pull request merged or closed on GitHub itself is noticed on the next refresh. The change becomes *merged* or *discarded*, and clean-up is offered.

## 6. The library and its surfaces

New and renamed `lexi_host::efforts` operations. Each is on the CLI and in Python, per the surface principle.

| Operation | What | CLI |
|---|---|---|
| `submit` (today's `ship`, widened) | `{target: local \| pr, draft?, squash?, title?, body?}` | `change submit [--local \| --pr] [--draft]` |
| `mark_ready` | a draft PR → ready for review | `change submit --ready` |
| `review_status` | local: `{state, diff, check, merges}`; PR: GitHub's state, reviews, checks, mergeable, new comments | `change status` |
| `review` | local: approve, or request changes with notes | `change review --approve \| --request-changes "…"` |
| `revise` (today's `next_round`) | the review's comments and/or your prompt → the chosen draft (or all, competing) | `change revise ["…"] [--compete]` |
| `merge_change` | local: squash / merge / ff into the base, refusing a dirty or conflicting one; PR: `gh pr merge`; then clean up | `change merge [--squash \| --merge \| --ff]` |
| `discard` (today's `close`) | before merge | `change discard` |

A change's record gains `target` (`local` | `pr`), `review: {state, notes, approved_at}`, and `merged: {commit, at, method}`.

## 7. Rollout

| Step | What |
|---|---|
| **L0** | Worktrees out of `.git`, and denied actions shown (#142): agents can write. |
| **L1** | The words: Lexi Code's labels and stepper, `lexi change …` (old verbs as aliases), `lexi.changes`, the docs. No behaviour change. |
| **L2** | Finishing locally: `submit --local`, the Review step (approve / request changes), `merge_change` locally with its safety rules, clean-up after merge, change states in the rail. |
| **L3** | Pull requests, the rest: draft by default, Ready for review, `review_status` from GitHub, Refresh, state from GitHub. |
| **L4** | Merging a pull request: `gh pr merge`, the blockers, fetch and fast-forward afterwards, clean-up. |

Each step is its own PR with green CI.

## 8. Decisions (proposed)

1. **Words:** change / draft / choose / submit / revision / review / merge (§2). *Agreed 2026-12-06.*
2. **Local-only repositories get the whole lifecycle** (§4). *Agreed 2026-12-06.*
3. **Local merge default: squash,** like the squash ship today. Merge commit and fast-forward are a choice per merge.
4. **Local merge touches your base branch, and your working copy only when it's clean and on that branch;** it always asks, and never stashes.
5. **PR mode submits as a draft by default.** "Ready for review" is the moment you decide it's the candidate.
6. **Storage keeps its internal names** (`efforts/`), so nothing is migrated.
7. **Later:** line-by-line review comments in the local review (L2 keeps notes for the whole change); other forges (GitLab's `glab`) through the same `gh_command`-style setting.
