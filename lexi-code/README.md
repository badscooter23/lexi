# Lexi Code

A desktop app for coding agents (`docs/coding-app-design.md`): give Claude
Code, Codex, Gemini CLI or Antigravity a task — in a folder of its own, or
reading a folder of yours — and watch its steps, read its answer, and go on
with it. Set agents up (install, sign-in, model, settings, billing) under
⚙ Agents. It's the same Lexi underneath (`lexi_host::agents`), so every
action has a `lexi agents …` command (hover a button for its ">_").

**Repositories and efforts** (`docs/efforts-design.md` §8): **Open…** a git
repository of yours (browse to it, or pick one it found in the usual
places), and start an effort in it — one change, which ends as
one pull request. An agent can size it first and recommend a shape (one
agent, one and a reviewer, or several competing); each agent works in a
worktree of its own, on its own branch, so your working copy isn't touched.
Follow the attempts live and continue them; discuss a design with the
agents and approve it; check the attempts, have them review each other,
have a model judge them, and read any attempt's changes file by file (or
one against another); pick one, synthesize them, or use a branch of your
own; then **Prepare the pull request** and **Push and open PR**, and
after review, start the next round. Each step has its `lexi effort …`
command. A task can also change a copy of a folder of yours: see its
changes, **Apply…** them, or **Open** the copy in your editor
(`code_editor` in config.json, default VS Code).

**Settings** has how many agents run at once, how many tasks are kept, how
much of each attempt a judge reads, the check's time limit, your editor,
the folders agents may work in (remove one), and the theme — the Lexi
app's themes (`themes.json`), shared with it. Installers are built with
each release, beside the Lexi app's; the Lexi app's header has a **Lexi
Code** button that opens it.

```bash
cargo install tauri-cli --version '^2'   # once
cd lexi-code && cargo tauri dev          # run with devtools
cd lexi-code && cargo tauri build        # an installer
```

Like the Studio (`lexi-desktop`), its backend is served in-process
(`src/backend.rs`); the frontend is `frontend/index.html` and
`frontend/app.js`, with no build step.
