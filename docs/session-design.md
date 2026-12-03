# Chat Sessions, Judging and Synthesis — Design

**Status:** accepted · 2026-11-28 · decisions settled (§13) · steps 1 (the thread format), 2 (sessions in the runtime, CLI and Python) 3 (the desktop Chat tab), 4 (judging and synthesis), tools (§3.7), 5 (image replies, and the near-the-limit notice with compress and prune) and 6 (retention and space) implemented
**Scope:** multi-turn, multi-model chat sessions: the session record, what
each model sees, judging and synthesizing replies, per-reply stats and a
scoreboard — in the runtime (`lexi-host`), the CLI, the Python library and
the desktop app.
**Changes:** the desktop's **Chat** tab becomes the session chat, multimodal
(text and image replies). Today's Chat tab — one prompt, text answers side by
side — is renamed **Text**, beside **Images** (one prompt, images). Prompts
stay as named text (and later attachments) without parameters; per-model
settings move to the session's participants (§11).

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
  how often they fail;
- it's **multimodal**: a reply can be text, images or both, and a message can
  carry images (and later other files).

A session's transcript just accumulates and scrolls.

**Non-goals (for now):** tool use inside sessions; sharing sessions between
machines; pricing data (cost is shown only where Lexi knows the price);
provider-side conversation state (§3.5).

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

### 3.2 Keeping replies

A session keeps **every reply** by default. Its **Keep** setting can instead
keep **only the carried reply** once a turn has one from the judge or the
synthesis: the other replies' text and files are dropped (saving room), but
their stats stay, so the scoreboard still counts them, and the turn says how
many were dropped. A turn nobody chose an answer for keeps all its replies.
Switching Keep back to all applies to turns from then on.

### 3.3 Image replies

A participant can be a model that makes images — an image model (through its
provider's image API) or a chat model that makes images as well as text. A
reply is text, images or both; images are saved in the session's folder and
shown in the reply.

- An image API takes no conversation: it gets the turn's message alone, not
  the thread. A participant that names no model, on a provider whose APIs only
  make images, uses that provider's image model.
- A chat model makes images too when its API has an image tool (OpenAI's
  Responses API, `image_generation`): turn it on for the participant (its
  `tools`, the desktop's ⚙ **Makes images too**).
- When an image reply is the carried reply, later turns send it to each model
  that takes images (`in:image`) as image parts at the **start of the next
  user message**, with a note in the reply's text (`[image: <the revised
  prompt, or "an image">] (attached to the next message)`): most APIs don't
  accept images in an assistant message. A model that doesn't take images gets
  the note alone (`[image: …]`). An image whose file is gone (a dropped reply)
  is left out.
- Judging or synthesizing a turn with image replies sends the images to the
  judge (or synthesizer) inside their answers, and is refused when that model
  doesn't take images (`in:image`), saying so.

### 3.4 The system prompt

A session has one optional system prompt (instructions), sent to every
participant in its API's own form (`system`, `instructions`, a first system
message). This is structural, like the user's text: the message format
carries it and each API definition says how to send it (§9).

### 3.5 Lexi keeps the thread

Lexi sends the whole thread with each turn, rather than relying on a
provider's own conversation features (OpenAI's `previous_response_id`,
Anthropic's message threads): that works the same on every API and keeps
the session readable and portable. Long threads cost more input tokens;
prompt caching (where the API has it) offsets much of that.

### 3.6 Nearing a model's limit

Lexi never trims a thread on its own. Before each turn it estimates what each
participant would be sent (the last reply's reported input tokens, plus the
new message) against that model's context window (from its catalog entry or
configured model, when known). When the thread passes 80% of the smallest
window among the participants, the session shows a notice —
"This session is near claude-x's limit: about 165k of 200k tokens" — with
choices:

- **Compress:** a model (the synthesizer's, by default) summarizes the oldest
  turns into one summary turn; the summary is what's sent from then on, and
  the original turns stay in the transcript, marked "summarized".
- **Prune:** leave out the oldest turns from what's sent (pick how many); they
  stay in the transcript, marked "not sent".
- **New session from a summary:** start a fresh session whose first turn is a
  summary of this one.
- **Continue anyway:** send as it is (the provider may refuse it; its error is
  shown on that reply).

A participant whose limit Lexi doesn't know isn't counted, and the notice
says which ones those are.

As built (`session_usage`, `compress_session`, `prune_session`,
`new_session_from_summary`):

- **The estimate** is per participant: its last reply's reported
  `input_tokens`, plus that turn's carried reply and the new message at four
  characters a token (1,600 for an image) — `from: "reported"`; else, or right
  after a compress or prune, or when the last reply used tools (a search's
  results count as input), the whole thread at four characters a token
  (`from: "estimate"`). The notice shows past 80% of a participant's window
  (the worst one named). The window is the model's `context_window`: from its
  catalog entry (Anthropic, NVIDIA), or `limits: {context_window: N}` on a
  configured model (`configured-models.yaml`; it wins over the catalog's). An
  image API takes no conversation and isn't counted.
- **Compress** summarizes turns 1–N (default: all but the last two) with the
  instructions in `lexi-core/sessions/compress.md` (overridable in
  `session-templates/compress.md`), by the synthesizer, else the judge, else
  the first participant (or one you name). It's saved as `summary: {through:
  N, text, by, model, at, stats}`; the summary is sent as a text part leading
  the first message sent after it. Compressing again summarizes the summary
  and the turns after it. `summary: null` (`session compress --clear`) stops
  sending it.
- **Prune** saves `pruned: N`: turns 1–N aren't sent, and a summary of turns
  up to N or fewer isn't either. `0` undoes it.
- **A new session from a summary** has the same participants, settings,
  judge, synthesizer and switches, the title "<title> (continued)", and
  `summary: {through: 0, from: <id>, …}`, sent before its first message.
- The judge and synthesizer see the conversation as the participants do: the
  summary (when it covers only earlier turns) and the turns sent after it.

### 3.7 Tools (web search)

A session has **tools**: tool presets from the API definitions, such as
`web_search` (OpenAI's Responses API: its web search tool; Anthropic: its
web search server tool). They are chosen for the whole session, and a
participant can override them (its own list, `[]` for none; null follows
the session's).

- Each participant is sent the session's tools that its API has; a tool its
  API lacks is left out and noted on the reply (`tools_missing`). NVIDIA's
  Chat Completions servers don't run tools, so they answer without.
- Each reply keeps the **sources** it cited (`response.annotations`) and what
  the provider did (`activity`); while it runs, progress events (`🔍
  searching the web`) are shown where the API streams them.
- An API whose stream has no final response event (Anthropic's) loses the
  citations when streamed, so with tools on its requests are sent buffered
  (without a time to the first token).
- The judge and the synthesizer get each answer's sources with it, and no
  tools of their own.
- Providers charge per search, besides the tokens the results add; the
  switch says so.

## 4. Judging

- **When:** a session setting **Auto-judge** (after every turn, once all
  replies are in), and a **Judge** button on any turn. Judging a turn again
  replaces its judgement.
- **Who:** the session's judge — any provider, key and model you have, picked
  in the session (default: the last one you picked). It can be one of the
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
(`lexi-core/sessions/judge.md`) that you can override with
`session-templates/judge.md` in your Lexi home (and the synthesizer's with
`session-templates/synthesize.md`), so the criteria can change without code.
The verdict is read from the first `{` to the last `}` of the judge's reply,
so a code fence or a sentence around it doesn't matter; a reply without one
is saved as a failed judgement with its text.

## 5. Synthesis

- **When:** **Auto-synthesize** (after every turn; after judging, when that's
  on too), and a **Synthesize** button on any turn.
- **Who:** the session's synthesizer, picked like the judge (default: the
  judge).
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

Token counts come from the response's usage. A streamed reply has them when
its API reports them in the stream: OpenAI's Responses API does in its final
event, Anthropic's in `message_start` and `message_delta` (the definition's
`stream.collect`). Chat Completions streams report usage only when asked
(`stream_options.include_usage`), which not every server accepts, so those
replies have times but no token counts for now.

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
- **Retention:** the last **N** sessions are kept (`sessions_keep` in
  `config.json`, default 100; 0 keeps all). Starting a session past N removes
  the oldest, never one you've pinned and never the open one.
- **Space:** the index records each session's size on disk (its JSON and
  files). The session list shows each size and the total, and can sort by
  size.
- **Deleting:** one at a time, or several: tick sessions in the list and
  delete them, or delete those older than a date; pinned ones are skipped
  unless ticked.

**As built (step 6).** The index (`sessions/index.json`, `{version: 1,
sessions: {id: {mtime, len, summary}}}`) is only a cache: an entry is used
while its `session.json` has the same modification time and length, else
the file is read again, so nothing that writes a session has to update it.
A summary is `{id, title, created, updated, turns, participants, pinned,
size}`; `size` counts every file in the session's folder (a reply's files
are written with the session, so the file changes with them). Pinned
sessions don't count toward `sessions_keep`: it's the last N *unpinned*
ones that are kept, by `updated`, and the one just started is never
removed. A second limit, `sessions_max_size` (default 1 GB; `500 MB`,
`2GB` or bytes; powers of 1000), covers all sessions' space: past it,
the oldest unpinned ones are removed until they fit (pinned ones count
toward the space but are never removed). `set_session_limits({keep?, max_size?, keep_threshold?,
size_threshold?})` saves them (config.json; CLI `session limits`, Python
`lexi.sessions.limits()`, the Configure tab's **Chat sessions**, the
status line's dialog) and, like `sessions_space()`, says how full
the store is (`{count, pinned, unpinned, size, keep, max_size,
keep_percent, size_percent, keep_threshold, size_threshold, near_keep,
near_size, near}`; the status line shows each share: "2 of 100 sessions
(2%) · 157 KB of 1.0 GB (0.02%)"); `near_*` is
at or past `sessions_keep_threshold` / `sessions_size_threshold` (a percent
of the limit, default 80; 0 for a limit is none, and never near); `new_session` (and `new_session_from_summary`) return the ids
removed as `removed_sessions` (not saved), which the CLI and the app say.
Pinning is `update_session {pinned}` and leaves `updated` alone, so it
doesn't move the session up the list. `updated` and `created` are written
to the millisecond, so sessions used in the same second still sort by when
(older files have whole seconds). `remove_sessions(ids, older_than,
dry_run)` deletes the named ones, pinned or not, and the unpinned ones last
used before `older_than` (`30d`, or a UTC date or time, compared with
`updated`), returning `{removed, freed, kept_pinned, dry_run}`. CLI: `session
list [--sort size]` (a Size column and the total), `session pin|unpin`,
`session rm [ID…] [--older-than 30d|DATE] [--dry-run]`, `config set
sessions_keep N`. `session list` ends with the same line
("10 of 100 sessions (+2 pinned) · 34 MB of 1.0 GB."), and what to do when
near. Desktop: each row's size, a pin button and a pin mark; under the
list's divider, one status line (sessions and space against the limits,
the near one in the warning colour; a click opens **Session limits**: the
two limits and their thresholds, and deleting the unpinned sessions not
used for some days, previewed with a dry run). The list, and so the line,
is reloaded on opening the Chat tab and when the window comes back into
focus, so limits changed elsewhere show. Only when either is near
do the tools show below it: **Recent/Largest**, **Select** (tick rows,
**Delete N**) and **Clean up…**.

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

The **Chat** tab is the session chat. (Today's Chat tab — one prompt, text
answers side by side — is renamed **Text**; **Images** stays as it is.)

- **Left: the session list** — newest first, with title, date, turn count and
  size, a filter, and icon buttons to pin, rename and delete; tick boxes to
  delete several; the total space used; **+ New Session** at the top. Clicking a session opens it. A draggable divider (`makeSplit`) shares
  the room, as on the Prompts tab.
- **Right: the transcript**, which scrolls and grows:
  - your message (with its attachments);
  - the replies in **tabbed panels**, one tab per participant (and one for
    the synthesis), the judge's winner marked ★; each panel shows the reply
    (text and images), a stats line (`1.2 s to first token · 8.4 s · 640
    tokens · 76 tok/s`), its status, and **Continue with this**. The carried
    reply's tab is the one shown;
  - the judgement (★ best, ranking, reasons) and the synthesis, when there are
    any, with **Judge** and **Synthesize** buttons on every turn.
- **Bottom: the composer** — the text box, attach (later), the participant
  chips (today's picks, each with its settings behind a click), the
  **Auto-judge** and **Auto-synthesize** switches with the judge and
  synthesizer pickers, the **Keep** setting (all replies, or only the
  carried one), and Send. Replies stream in as they arrive; judging and
  synthesis start when the last reply is in.
- **The limit notice** (§3.6) appears above the composer when a thread nears a
  model's limit.
- **Scoreboard** — a panel or tab: the table of §6.1, sortable.

### 10.2 CLI

```
lexi session new [--title T] [--with PROVIDER[#KEY][:MODEL]]… [--judge P[:M]]
                 [--auto-judge] [--auto-synthesize] [--system TEXT]
lexi session send [ID] TEXT…            # a turn (default: the latest session)
lexi session list [--size] | show ID | rename ID TITLE | pin|unpin ID
lexi session rm ID… | rm --older-than DATE
lexi session usage [ID] [--message TEXT]   # each model's next request against its window
lexi session compress [-s ID] [--turns N] [--with P[:M]] | compress --clear
lexi session prune [-s ID] --turns N       # 0 sends every turn again
lexi session new --from ID [--summarizer P[:M]]   # a new session from a summary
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
5. **Image replies** (§3.3), and the near-the-limit notice with compress and
   prune (§3.6).
6. **Retention and space** (§7): keep N, pin, delete several, sizes.
7. **The scoreboard.**
8. **Attachments in turns** (with prompt-design step 2).
9. **Rename the old Chat tab to Text** (at step 3, when the new Chat tab
   lands).

Coding agents (Claude Code, Codex) were participants for a while
([agent-design.md](agent-design.md)); they now have a layer of their own and
don't take part in sessions ([agent-abstraction.md](agent-abstraction.md)).

## 13. Decisions

Settled 2026-11-28:

1. **One shared thread** (§3.1), with the carried reply: your choice, else the
   synthesis, else the judge's pick, else each model's own.
2. **Every reply is kept by default;** a session can keep only the carried
   reply once the judge or the synthesis gives one (§3.2), keeping the
   dropped replies' stats.
3. **You pick the judge** (any provider, key and model) per session; the
   synthesizer is picked the same way and defaults to the judge (§4, §5).
4. **Replies in tabbed panels**, one tab per participant plus the synthesis
   (§10.1).
5. **Near a model's limit, you're told and choose:** compress, prune, start a
   new session from a summary, or continue (§3.6). Lexi never trims on its own.
6. **Keep the last N sessions** (configurable), delete them selectively, and
   show the space they use (§7).
7. **The session chat replaces the Chat tab;** today's Chat tab becomes
   **Text** (one prompt → text), beside **Images** (one prompt → images).
8. **Sessions are multimodal:** text and image replies, and images in
   messages (§3.3).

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
