# Chat Sessions, Judging and Synthesis — Design

**Status:** proposed · 2026-11-28
**Scope:** multi-turn, multi-model chat sessions: the session record, what
each model sees, judging and synthesizing replies, per-reply stats and a
scoreboard — in the runtime (`lexi-host`), the CLI, the Python library and
the desktop app.
**Changes:** the desktop Chat tab (one prompt at a time) becomes a session
view. Prompts stay as named text (and later attachments) without parameters;
per-model settings move to the session's participants (§11).

## 1. Goal

Lexi already sends one prompt to several models side by side. The goal is a
chat client that does that over a **conversation**:

- every turn goes to several models at once, and their replies come back side
  by side, each with how fast and how large it was;
- a **judge** model can read the whole thread and the replies and say which is
  best and why, and a model can **synthesize** one answer from them — each
  automatically after every turn, or when you ask;
- a session is kept: you can start new ones, see the list of old ones, and go
  back to any of them and carry on;
- over time, a **scoreboard** shows which models do best for you, how fast and
  how often they fail.

A session's transcript just accumulates and scrolls.

**Non-goals (for now):** tool use inside sessions; sharing sessions between
machines; pricing data (cost is shown only where Lexi knows the price);
provider-side conversation state (§3.3).

## 2. Concepts

| Term | Meaning |
|---|---|
| **Session** | A saved conversation: its participants, its settings, and its turns, in order |
| **Participant** | One model answering in the session: a provider and key (`openai#work`), a model, and that API's own settings (temperature, reasoning, …, from the API definition) |
| **Turn** | One round: your message (text and, later, attachments), each participant's reply, and optionally a judgement and a synthesis |
| **Reply** | One participant's answer to a turn, with its stats (§6) and status (done, error, cancelled) |
| **Judgement** | A judge model's verdict on a turn's replies: a ranking, a short reason for each, and the best one |
| **Synthesis** | One answer a model writes from a turn's replies |
| **Carried reply** | The answer that continues the conversation: what every participant sees as the assistant's last turn next time (§3) |

## 3. What each model sees

### 3.1 One shared thread

Every participant sees the same conversation: your messages, and for each
earlier turn **one** assistant answer — that turn's carried reply. This keeps
the participants talking about the same thing, and makes judging a later turn
a comparison of answers to the same conversation.

The carried reply of a turn is, in order:

1. the one you chose (any reply or the synthesis: "Continue with this");
2. else the synthesis, if there is one;
3. else the judge's best reply, if it was judged;
4. else — nothing was chosen — **each participant's own reply** for that
   turn (so a session with no judging and no synthesis is N parallel
   conversations that share your messages).

The other replies are kept, shown, and can be picked later (which changes
what later turns see from then on; earlier turns aren't re-run).

### 3.2 The system prompt

A session has one optional system prompt (instructions), sent to every
participant in its API's own form (`system`, `instructions`, a first system
message). This is structural, like the user's text: the message format
carries it and each API definition says how to send it (§9).

### 3.3 Lexi keeps the thread

Lexi sends the whole thread with each turn, rather than relying on a
provider's own conversation features (OpenAI's `previous_response_id`,
Anthropic's message threads): that works the same on every API and keeps
the session readable and portable. Long threads cost more input tokens;
prompt caching (where the API has it) offsets much of that, and a session can
be trimmed or summarized later (§13).

## 4. Judging

- **When:** a session setting **Auto-judge** (after every turn, once all
  replies are in), and a **Judge** button on any turn. Judging a turn again
  replaces its judgement.
- **Who:** the session's judge model — any provider and model you have,
  chosen per session (default: the last one you used). It can be one of the
  participants; the judge doesn't see which model wrote which reply (below),
  but a model may still recognise its own style.
- **What it sees:** the system prompt, the thread up to this turn (with the
  carried replies), your message, and the replies labelled **A, B, C…** in a
  random order — no provider or model names, so it can't favour a name, and
  the order changes so it can't favour a position.
- **What it returns:** structured output — `{ranking: ["B", "A", "C"], best:
  "B", reasons: {A: "…", B: "…"}, scores: {A: 7, B: 9}}` (scores 1–10) — asked
  for as JSON with the criteria in the judge prompt (correct, complete,
  follows the instructions, clear; length isn't a merit). Lexi maps the
  letters back to participants.
- **Shown:** a ★ on the best reply, the ranking and reasons under the turn.
- **Cost:** one extra request per judged turn, with the whole thread and every
  reply as input. Auto-judge is off by default.

The judge's instructions are a shipped template
(`lexi-core/sessions/judge.md`) that you can override in your Lexi home, so
the criteria can change without code.

## 5. Synthesis

- **When:** **Auto-synthesize** (after every turn; after judging, when that's
  on too), and a **Synthesize** button on any turn.
- **Who:** the session's synthesizer model (default: the judge's).
- **What it sees:** the same as the judge (blind labels), plus the judgement
  when there is one, asked to write the single best answer to your message —
  keeping what's right in each reply, dropping what's wrong, and saying where
  the replies disagree when it can't tell.
- **Shown:** as its own reply under the turn ("Synthesis"), with its stats. It
  becomes the carried reply unless you chose another (§3.1).
- **Cost:** one extra request per synthesized turn. Off by default.

## 6. Stats

Each reply records, from the request's own timing and the response's
metadata:

| Stat | Meaning |
|---|---|
| `started`, `finished` | wall-clock times |
| `first_token_ms` | time to the first streamed text (streamed requests) |
| `total_ms` | time to the full reply |
| `input_tokens`, `output_tokens` | from the provider's usage (as `response.metadata` reads it) |
| `tokens_per_sec` | output tokens ÷ (total − first token), when streamed; else ÷ total |
| `status` | `done`, `error` (with the provider's message), `cancelled` |
| `cost` | when Lexi knows the model's price (not in the first version) |

Judging and synthesis record the same stats for their own requests.

### 6.1 Scoreboard

Per provider and model, over all sessions (or a range of dates): turns
answered, judged turns won (best), average judge score, average time to first
token and total time, average tokens per second, and errors. It's computed
from the session files (with a small cached index so it's quick), not kept
separately, so deleting a session removes it from the scores too. Judgements
from different judge models are counted together, and the board says which
judges they came from.

## 7. Storage

- `~/.lexi-cli/sessions/<id>/session.json` — one session (`id` is the
  creation time plus a short random suffix); files a turn attaches or a reply
  produces (images) sit beside it. `sessions/index.json` caches the list
  (title, dates, participants, turn count).
- The **title** is the first message's first line until you rename it (or ask
  a model to title it, later).
- What's stored: your messages and attachments, every reply and its stats,
  judgements and syntheses, the participants and their settings, and the
  exact request body sent for each reply (for provenance and debugging).
  **API keys are never stored** — only the key's name (`openai#work`).
- Sessions are on by default — they are the chat — and can be deleted one by
  one or all at once; `sessions_keep_days` in `config.json` can expire old
  ones (default: keep).

## 8. Participants and settings

- A session's participants are the picks you already make in Chat today
  (provider, key, model), plus each one's **settings: that API's own fields**,
  from its definition (`x-cli` flags and schema: type, range, allowed values,
  description). There is no translation between APIs: Anthropic's settings are
  Anthropic's fields.
- Only settings you set are sent, plus the API's required fields (for
  example Anthropic's `max_tokens`, with the definition's default). Lexi
  doesn't send a default for an optional field: current models refuse some of
  them (temperature on recent Claude models), and an unsent field takes the
  provider's own default.
- Changing participants or settings mid-session applies to later turns; each
  reply records the settings it was sent with.
- A model that refuses a setting gets the provider's error shown on its reply;
  the other replies are unaffected.

## 9. The message format

The message format (`docs/spec/message-ir-v0.md`) carries one message today,
and the API definitions render `messages: [{role, content}]` from it. Sessions
need a list: a system prompt, then user and assistant turns, each of typed
parts. That's v0.3 of the format:

- `messages: [Message…]` with `role` `system` | `user` | `assistant`;
- each API definition's `content_mapping` already lowers one message's parts;
  a new `messages_mapping` says how the list goes into the body (Anthropic and
  Responses take the system prompt apart from the list; Chat Completions puts
  it first in the list);
- pinned by new conformance cases (`conformance/cases/request/*-thread-*`).

## 10. Surfaces

### 10.1 Desktop

The Chat tab becomes **Sessions**:

- **Left: the session list** — newest first, with title, date and turn count,
  a filter, and icon buttons to rename and delete; **+ New Session** at the
  top. Clicking a session opens it. A draggable divider (`makeSplit`) shares
  the room, as on the Prompts tab.
- **Right: the transcript**, which scrolls and grows:
  - your message (with its attachments);
  - the replies side by side (one column each, or tabs when the window is
    narrow), each with its model, a stats line (`1.2 s to first token · 8.4 s
    · 640 tokens · 76 tok/s`), its status, and **Continue with this**;
  - the judgement (★ best, ranking, reasons) and the synthesis, when there are
    any, with **Judge** and **Synthesize** buttons on every turn.
- **Bottom: the composer** — the text box, attach (later), the participant
  chips (today's picks, each with its settings behind a click), the
  **Auto-judge** and **Auto-synthesize** switches with the judge and
  synthesizer models, and Send. Replies stream in as they arrive; judging and
  synthesis start when the last reply is in.
- **Scoreboard** — a panel or tab: the table of §6.1, sortable.

### 10.2 CLI

```
lexi session new [--title T] [--with PROVIDER[#KEY][:MODEL]]… [--judge P[:M]]
                 [--auto-judge] [--auto-synthesize] [--system TEXT]
lexi session send [ID] TEXT…            # a turn (default: the latest session)
lexi session list | show ID | rename ID TITLE | rm ID
lexi session judge [ID] [--turn N]      # judge a turn (default: the last)
lexi session synthesize [ID] [--turn N]
lexi session continue [ID] --turn N --with LABEL   # choose the carried reply
lexi session scores [--since DATE]
```

`--json` gives each as data (§ the machine spec gets a section).

### 10.3 Python

`lexi.sessions.new(...)`, `send(id, text)`, `list()`, `get(id)`,
`judge(id, turn=None)`, `synthesize(id, turn=None)`, `carry(id, turn,
label)`, `remove(id)`, `scores(since=None)` — the CLI's `--json` shapes, built
by the same `lexi-host` code.

## 11. What happens to prompts and options

- **Prompts** stay as named text (and, with step 2 of
  `docs/prompt-design.md`, attachments), usable in a session's composer and
  with `respond --prompt`. They don't carry parameters.
- **Common options** (`docs/prompt-design.md` §5, #103) are replaced, for
  sessions, by participants' own API settings (§8). The rest is decided when
  this is built — likely: prompts' `options` and `by_api` go, `respond` keeps
  each API's own flags, and the shared vocabulary shrinks to the structural
  inputs (system prompt, and perhaps the output-token cap) or goes.
- **One-off `respond`** stays as it is: a session is for conversations.

## 12. Rollout

1. **The thread format:** message format v0.3 and `messages_mapping` on the
   shipped chat APIs, with conformance cases; `respond` can send a thread.
2. **Sessions in the runtime:** `lexi_host::sessions` (storage, turns sent to
   every participant in parallel, stats, the carried reply), the CLI and
   Python.
3. **The desktop Sessions tab:** the list, the transcript, the composer.
4. **Judging and synthesis:** the templates, blind labels, structured output,
   the switches and buttons.
5. **The scoreboard.**
6. **Attachments in turns** (with prompt-design step 2).

## 13. Open questions

1. **The carried reply** (§3.1): is "your choice, else synthesis, else the
   judge's pick, else each model's own" right?
2. **Judge and synthesizer defaults:** one model for both, chosen per session
   (default: the last one used)?
3. **Replies side by side** (columns) or **one at a time** (tabs) by default?
4. **Long threads:** trim the oldest turns, or summarize them, when a thread
   nears a model's context limit — or just report the provider's error at
   first?
5. **Retention:** keep sessions until deleted (with an optional
   `sessions_keep_days`)?
6. **The Chat tab:** replace it with Sessions, or keep it beside Sessions for
   one-off prompts?

## 14. Rejected alternatives

- **Independent threads only** (each model always sees its own replies): the
  threads drift apart, and judging a later turn compares answers to different
  conversations. It remains the behaviour when nothing is chosen (§3.1).
- **Provider-side conversation state:** each provider's mechanism differs, some
  expire, and the session would no longer be readable or portable on its own.
- **Naming the models to the judge:** invites bias toward (or against) a name.
- **Common options across APIs for participants:** the parameters differ too
  much by API and by model (`docs/prompt-design.md` §5 and the discussion that
  led here); each participant uses its API's own fields.
