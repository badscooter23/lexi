# Lexi Documentation

## End-User Guides

- [Getting Started](getting-started.md) — Install, configure, and send your first prompt
- [CLI Reference](cli-reference.md) — Complete command reference (auto-generated)
- [API Definitions](api-definitions.md) — How Lexi's config-driven API abstraction works

## Developer Guides

- [Architecture](architecture.md) — System design, config resolution, and key internals
- [API key storage](key-storage-design.md) — Where keys are read from and saved (OS stores, `command:` sources); accepted, steps 1–3 implemented; named keys (several accounts per provider) proposed
- [Prompts: inputs and options](prompt-design.md) — what a saved prompt can hold (images, documents, audio, video) and how one option name reaches each API (`x-option`); accepted, not implemented
- [Chat sessions, judging and synthesis](session-design.md) — multi-model conversations with a shared thread, a judge and a synthesizer (automatic or on request), per-reply stats and a scoreboard; accepted, not implemented
