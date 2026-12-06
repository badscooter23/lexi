# Lexi Documentation

## End-User Guides

- [Getting Started](getting-started.md) — Install, configure, and send your first prompt
- [CLI Reference](cli-reference.md) — Complete command reference (auto-generated)
- [API Definitions](api-definitions.md) — How Lexi's config-driven API abstraction works

## Developer Guides

- [Architecture](architecture.md) — System design, config resolution, and key internals
- [API key storage](key-storage-design.md) — Where keys are read from and saved (OS stores, `command:` sources); accepted, steps 1–3 implemented; named keys (several accounts per provider) proposed
- [Prompts: inputs and options](prompt-design.md) — what a saved prompt can hold (images, documents, audio, video) and how one option name reaches each API (`x-option`); accepted, not implemented
- [Efforts: several agents on one change, with git](efforts-design.md) — Lexi's value for coding: for a change big enough, a shared design discussion, competing implementations on their own branches and worktrees, checks, cross-review and a judge, then pick or synthesize, and ship one PR; triage sizes each change (solo vs compete); your repository is the project; rollout E1–E5; proposed
- [A change's whole lifecycle](change-lifecycle-design.md) — plain words (change, draft, submit, revision, review, merge) and the lifecycle through review and merge, finished locally (any git repository, no GitHub needed) or as a pull request; rollout L0–L4; proposed
- [Lexi Code: a desktop app for coding agents](coding-app-design.md) — a second app beside the Studio: projects, tasks with live steps, changes and Apply, comparisons with a judge, agent setup; rollout C1–C5; proposed
- [Agents: a layer of their own](agent-abstraction.md) — coding-agent CLIs (Claude Code, Codex, Antigravity, Gemini CLI) driven through one task interface (ACP, or headless command lines) with their own configuration, beside providers rather than inside them; proposed
- [Agents as session participants](agent-design.md) — the earlier direction (A1–A3.5 built), replaced by the above
- [Chat sessions, judging and synthesis](session-design.md) — multi-model conversations with a shared thread, a judge and a synthesizer (automatic or on request), per-reply stats and a scoreboard; accepted, not implemented
