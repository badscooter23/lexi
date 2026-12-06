# Lexi Code

A desktop app for coding agents (`docs/coding-app-design.md`): give Claude
Code, Codex, Gemini CLI or Antigravity a task — in a folder of its own, or
reading a folder of yours — and watch its steps, read its answer, and go on
with it. Set agents up (install, sign-in, model, settings, billing) under
⚙ Agents. It's the same Lexi underneath (`lexi_host::agents`), so every
action has a `lexi agents …` command (hover a button for its ">_").

**Repositories and efforts** (`docs/efforts-design.md` §8): **Open…** a git
repository of yours, and start an effort in it — one change, which ends as
one pull request. An agent can size it first and recommend a shape (one
agent, one and a reviewer, or several competing); each agent works in a
worktree of its own, on its own branch, so your working copy isn't touched.
Follow the attempts live, continue them, pick one, then **Prepare the pull
request** and **Push and open PR**. Each step has its `lexi effort …`
command; checks, reviews, the judge, synthesis and the design discussion
are in the CLI for now.

```bash
cargo install tauri-cli --version '^2'   # once
cd lexi-code && cargo tauri dev          # run with devtools
cd lexi-code && cargo tauri build        # an installer
```

Like the Studio (`lexi-desktop`), its backend is served in-process
(`src/backend.rs`); the frontend is `frontend/index.html` and
`frontend/app.js`, with no build step.
