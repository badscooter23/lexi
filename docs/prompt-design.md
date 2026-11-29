# Prompts: Inputs and Options — Design

**Status:** accepted · 2026-11-28 · decisions settled (§12) · step 1 (options) implemented
**Scope:** what a saved prompt can hold (text, images, documents, audio,
video, other files) and how a prompt's options reach each API: the engine
(`lexi-core`), the runtime (`lexi-host`), the CLI, the Python library and the
desktop app.
**Builds on:** the message format ([spec/message-ir-v0.md](spec/message-ir-v0.md)),
uploads ([spec/uploads-v0.md](spec/uploads-v0.md)), capabilities
([spec/capabilities-v0.md](spec/capabilities-v0.md)) and model tags
([provider-model-design.md](provider-model-design.md)).

## 1. Problem

A saved prompt is a flat JSON file:
`{prompt, max_tokens, temperature, role}` (`prompts/<name>.json`). This causes
five problems:

1. **A prompt holds only text.** The engine already carries more. The message
   format has image parts (by URL, inline data or uploaded file), the tags have
   `in:text|image|audio|video|document`, and the API definitions say how to
   send an image. But images come only from `respond --image` when you send,
   and they're never saved with the prompt. Nothing at all carries documents
   (PDFs, text files), audio or video.
2. **Options are bound by their field name.** A prompt's field reaches a
   request only when the API's body has a property with exactly that name
   (`resolve_property` in `lexi-core/src/compose.rs`). The same intent has a
   different name in each API:

   | Intent | messages (Anthropic) | responses (OpenAI) | chat-completions |
   |---|---|---|---|
   | output-token cap | `max_tokens` | `max_output_tokens` | `max_tokens` / `max_completion_tokens` |
   | system prompt | `system` | `instructions` | a `system` message |
   | reasoning | `output_config.effort` (older models: `thinking: {type, budget_tokens}`) | `reasoning.effort` | `reasoning_effort` |

   So a saved prompt's `max_tokens` is **silently ignored by the Responses
   API**, OpenAI's default. The CLI hides this: `responses.yaml` gives
   `max_output_tokens` the flag `--max-tokens`. But a saved prompt goes through
   the payload, not the flag. The runtime has the same knowledge hard-coded
   (`models::OUTPUT_TOKEN_KEYS`, a list of the three names). That is provider
   knowledge in code, which this project keeps in definitions.
3. **Every prompt gets two chat options it may not want.** New prompts get
   `max_tokens: 256, temperature: 0.7` (`admin::prompt_defaults`). 256 cuts
   Anthropic's 4096 default to a sixteenth. Both are sent to image APIs, where
   they mean nothing, and to reasoning models, some of which refuse
   `temperature`.
4. **Most options can't be saved.** Each API's own flags (`--top-k`, `--size`,
   `--system`, `--reasoning-effort`), `--set path=value`, `--params FILE` and
   `--tool` apply to one send only.
5. **There is no room to grow.** Conversations (several turns), fill-in
   variables, the output wanted (text, an image, both) and tools have nowhere
   to go in the file.

## 2. Goals

- A prompt holds **typed parts**: text, image, document, audio, video, and any
  file whose kind is worked out from its media type.
- **One prompt, many providers.** A prompt sent to several picks at once works
  on each, or says plainly, per pick, why it can't.
- **Options have one name** across APIs where the meaning is the same, and
  each API definition says how to carry them. That is data, not code.
- API-specific options can still be saved, and apply only when that API is
  the one used.
- Adding a modality, an option or an API means editing YAML, with no
  format change and, usually, no code.
- Existing prompts keep working: their text is kept (§9).

**Non-goals:** turning one modality into another (transcribing audio so a
text-only model can take it, rendering a PDF's pages as images). Lexi refuses
with a clear reason instead. Also out of scope: editing media, and storing
outputs in prompts (outputs are artifacts, `generate::save_artifacts`).

## 3. The prompt file (version 2)

```json
{
  "version": 2,
  "description": "Review a contract",
  "output": "text",
  "system": "You are a careful paralegal.",
  "messages": [
    { "role": "user", "content": [
      { "text": "Summarize the risks, focusing on {{focus}}." },
      { "file": "contract.pdf" },
      { "image": "https://example.com/diagram.png" }
    ]}
  ],
  "options": { "max_output_tokens": 2000, "temperature": 0.3, "reasoning": "medium" },
  "by_api": {
    "messages": { "metadata.user_id": "team-a" },
    "responses": { "store": false },
    "image-generations": { "style": "vivid" }
  },
  "variables": { "focus": { "default": "termination clauses" } },
  "tools": ["web_search"]
}
```

Every field except `messages` is optional:

| Field | Meaning |
|---|---|
| `version` | `2`. A file without it is version 1 (§9). |
| `description` | Shown in lists and in the Prompts tab. |
| `output` | `text`, `image`, `audio`, … or a list (`[text, image]`). Picks the API binding, as `respond --output` does. Absent: the model decides, as today. |
| `system` | System instructions. An option (§5) rather than a message, because each API carries it differently. |
| `messages` | The turns: `{role, content}`. `content` is a string (one text part) or a list of parts (§4). |
| `options` | Common options (§5.1). |
| `by_api` | API-specific body fields, keyed by API name: `{api: {path: value}}`, the same paths as `--set` (§5.4). |
| `variables` | `{{name}}` placeholders in text parts, each with an optional `default` and `description` (§7). |
| `tools` | Tool presets, as `--tool` (applied where the API has them; elsewhere ignored). |

**Storage:**
- A prompt with no files stays one file, `prompts/<name>.json`.
- A prompt with attached files is a folder, `prompts/<name>/prompt.json`,
  plus the files. A part's relative `file` path is relative to that folder.
- Both forms are listed, activated and sent alike. Attaching the first file
  turns the file into the folder, and removing the last file turns it back.
- `$$` (the active prompt) can be either form.

## 4. Parts

### 4.1 Shorthand and canonical form

A prompt file uses shorthand. The engine expands it to the message format's
canonical parts:

| Shorthand | Canonical |
|---|---|
| `"some text"` or `{text}` | `{type: text, text}` |
| `{image: SRC}` | `{type: image, source}` |
| `{document: SRC}` | `{type: document, source}` |
| `{audio: SRC}` | `{type: audio, source}` |
| `{video: SRC}` | `{type: video, source}` |
| `{file: SRC}` | the type from the media type (below) |

`SRC` is one of:
- a path (relative to the prompt's folder, absolute, or `~/…`);
- an `http(s)` URL;
- `{data, media_type}` (inline base64, for small things);
- `{file_id, provider, key?}` (a handle a provider's files API returned, which
  works only on that provider and, usually, that key's account).

A part can also carry `name` (shown to the model where the API takes one, as
with Anthropic document titles, and in lists), `media_type` (to override the
guess) and `link: true` (§4.2).

The media type maps to the part type:
- `image/*` is an image, `audio/*` audio, `video/*` video;
- `application/pdf`, `text/*` and the common text formats (`.md`, `.csv`,
  `.json`, source code) are documents;
- anything else is a **file**, which only an API that declares `file` parts
  takes.

The media type comes from the extension, checked against the file's first
bytes. A mismatch is an error naming both.

The modality names are the `in:` tag names, which are already the closed
vocabulary in `lexi_core::models`: `text`, `image`, `audio`, `video`,
`document`. The message format becomes **v0.2**, with the new part types and
the `source` object. Version 0.1's flat image `{url | data | file_id}` still
reads.

### 4.2 Copy or link

Attaching a local file **copies it into the prompt's folder** (by default), so
the prompt keeps working when the original moves and can be zipped up and
shared. The copy is named after the original and never overwrites:
`contract.pdf`, then `contract-2.pdf`. `link: true` refers to the file where it
is instead, which suits a large video or a file that keeps changing. A linked
file that's gone is an error when you send, naming the part.

### 4.3 How a part is sent

At send time, `lexi-host` resolves each part for the API and model the pick
uses:

1. **Read it:** the file's bytes, its media type and size. A URL isn't
   fetched unless step 3 needs its bytes.
2. **Check it:**
   - **the model:** its `in:<type>` tag, as `check_request` does for images
     today;
   - **the API:** the part type must be in `content_mapping.parts`, the media
     type in that part's `accepts`, and the part within its limits
     (`max_bytes`, `max_count`, `max_pages`).

   A failure refuses that pick before anything is sent: "anthropic#work:
   claude-x doesn't take audio (no in:audio tag)", or "responses takes
   documents up to 32 MB; contract.pdf is 40 MB". `--no-validate` skips the
   model check, as today.
3. **Choose how to send it**, from what the API's mapping offers and in this
   order:
   - a `file_id` already known for this provider, key and content hash;
   - inline base64, when the part is under the mapping's `inline_max_bytes`;
   - upload through the API's `files` block, then the `file_id`;
   - the URL, for a URL part when the API takes URLs.

   The first that works wins. When none does, the pick is refused with the
   reason.
4. **Remember uploads** in `providers/<p>/uploads.json`:
   `{sha256: {key, file_id, at, expires?}}`. That way a prompt's PDF goes up
   once per account, not on every send. An expired id, or one the provider
   rejects as unknown, is uploaded again once. Uploads belong to the account
   (design §12: they are tied to the key that made them), so the record is per
   key label.
5. **Lower it** through the part's template in `content_mapping` (§4.4).

**Fallbacks:** a text document (`text/*`) sent to an API with no `document`
part becomes a text part, framed with its name:

    <document name="notes.md">
    …
    </document>

The framing is provider-neutral and lives in `lexi-core`. A definition can
override it (`content_mapping.fallbacks.text_document.template`) or turn it off
(`fallbacks.text_document: refuse`). No other fallback is done (see
Non-goals).

### 4.4 What an API definition declares

`content_mapping.parts` (spec §9) gains an entry per part type. The existing
`by_source` templates stay; `accepts` and the limits are new:

```yaml
content_mapping:
  parts:
    image:
      accepts: [image/png, image/jpeg, image/gif, image/webp]
      max_bytes: 5000000
      inline_max_bytes: 5000000
      by_source: { url: …, base64: …, file: … }      # as today
    document:
      accepts: [application/pdf, text/plain]
      max_bytes: 32000000
      max_pages: 100
      inline_max_bytes: 20000000
      by_source:
        base64:
          template: { type: document, title: "{{name}}",
                      source: { type: base64, media_type: "{{media_type}}", data: "{{data}}" } }
        file:
          template: { type: document, title: "{{name}}",
                      source: { type: file, file_id: "{{file_id}}" } }
    audio:
      accepts: [audio/wav, audio/mpeg]
      by_source:
        base64: { template: { type: input_audio, input_audio: { data: "{{data}}", format: "{{format}}" } } }
```

**Template variables:**
- `{{url}}`, `{{data}}`, `{{media_type}}`, `{{data_uri}}` and `{{file_id}}`,
  as today;
- new: `{{name}}`, `{{format}}` (the media type's subtype, `mp3` for
  `audio/mpeg`, which some APIs want) and `{{text}}` (a text document's
  content, for the fallback).

`capabilities.input` (the API family's baseline) is derived from the part
types the mapping declares, so the two can't disagree. An explicit list still
narrows it.

**Where the limits come from:** the API definition (the family's limits), then
the provider template and the model's `request` override (both deep-merge
over the definition, as today), then the catalog's `limits` when the provider
lists them. The tightest limit wins.

## 5. Options

### 5.1 Common options

Common options are a **closed vocabulary**, like the tags: one name per
meaning, shipped as data in `lexi-core/options.yaml` (embedded). Each entry is
the option's **generic spec**: what the value *is*, independent of any API.

| Field | Meaning |
|---|---|
| `type` | `integer`, `number`, `string`, `boolean`, a list, or a structure (`{width: integer, height: integer}`) |
| `minimum` / `maximum` / `enum` | the bounds that hold for the idea itself (a token cap is at least 1; a temperature isn't negative). Each API narrows them (§5.3) |
| `default` | usually absent, meaning "send nothing, so the provider's own default applies". Set only where Lexi wants the same default everywhere |
| `unit` | `tokens`, `seconds`, `pixels`…, for display |
| `over_maximum` | what happens when a value that came from a default or a saved prompt is above a pick's maximum: `refuse` (the default) or `lower` (lower it to the maximum, with a note). An explicit value is always refused |
| `for` | the kinds of model it applies to (`chat`, `image-generation`, …) |
| `flag`, `alias` | the CLI flag, and other spellings of it |
| `control` | a hint for the desktop: `number`, `slider` (with `step`), `select`, `text`, `textarea` |
| `description` | shown in help, `options list` and hover help |

```yaml
max_output_tokens:
  type: integer
  minimum: 1
  unit: tokens
  over_maximum: lower              # today's behaviour for token caps
  for: [chat]
  flag: --max-tokens
  alias: [-m]
  control: number
  description: "The most tokens the reply may use."
temperature:
  type: number
  minimum: 0
  for: [chat]
  flag: --temperature
  alias: [-t]
  control: { slider: { step: 0.1 } }
  description: "Sampling temperature. The upper end is the API's (Anthropic 1, OpenAI 2)."
reasoning:
  type: string
  enum: [none, low, medium, high]
  for: [chat]
  flag: --reasoning
  description: "How much the model thinks before answering."
system:
  type: string
  for: [chat]
  flag: --system
  description: "Instructions that frame the conversation."
size:
  type: { width: integer, height: integer }
  parse: "{width}x{height}"        # also given as 1024x1024
  for: [image-generation]
  flag: --size
```

**The first list** (shipped in step 1): `max_output_tokens`, `temperature`,
`top_p`, `stop`, `seed`, `reasoning` and `system`. Image, audio and video
options (`n`, `size`, `aspect_ratio`, `quality`, `negative_prompt`, `voice`,
`format`, `duration`) come with the structured-option transforms below
(`format`, sub-fields), which step 1 doesn't ship: step 1 has `values` and
`as: system_message`.

On the messages API, `temperature` and `top_p` aren't marked: current Claude
models refuse sampling parameters, so a prompt's are ignored there. The API's
own `--temperature` flag still sends one, for older models.

A name is added when a second API carries the same meaning. Until then the
option stays API-specific (§5.4).

**Names are neutral and explicit**, not one vendor's. `max_output_tokens`
rather than `max_tokens`, because the latter is easy to confuse with the
context window. Where a well-known name is unambiguous (`temperature`,
`top_p`, `seed`), it is used.

### 5.2 Different names, same meaning: `x-option`

**The answer to "same meaning, different key" is that the API definition says
which of its fields carries each common option.** The common name lives in
Lexi's vocabulary. An API's body property declares
`x-option: <common name>`, next to `x-cli` and `x-bind`:

```yaml
# messages.yaml (Anthropic)
max_tokens:   { type: integer, default: 4096, x-option: max_output_tokens }
system:       { type: [string, array], x-option: system }

# responses.yaml (OpenAI)
max_output_tokens: { type: integer, x-option: max_output_tokens }
instructions:      { type: string,  x-option: system }

# chat-completions.yaml
max_tokens:   { type: integer, x-option: max_output_tokens }
```

Composing a request **folds** each common option into the property marked
with its name: the value is checked against the pick's spec (§5.3), mapped if
the mark says how (below), and written at that property's path. It doesn't matter what the property is called, or how
deep it is (`reasoning.effort` is a nested property with
`x-option: reasoning`). So one prompt option, `max_output_tokens: 2000`,
becomes:
- `max_tokens: 2000` for Anthropic;
- `max_output_tokens: 2000` for OpenAI Responses;
- `max_tokens: 2000` for NVIDIA's Chat Completions.

There is no rename table in code, and `models::OUTPUT_TOKEN_KEYS` goes: the
limit check finds the property marked `x-option: max_output_tokens`.

**When the values differ as well as the name,** `x-option` can map them:

```yaml
# messages.yaml: Anthropic's effort; current models can't turn thinking
# off, so "none" is the lowest effort. (A value can also be an object, e.g.
# older models' { type: enabled, budget_tokens: N }; null leaves it out.)
output_config:
  properties:
    effort:
      type: string
      enum: [low, medium, high, xhigh, max]
      x-option: { name: reasoning, values: { none: low } }

# responses.yaml: same words, but "none" is spelled "minimal"
reasoning:
  properties:
    effort:
      type: string
      enum: [minimal, low, medium, high]
      x-option: { name: reasoning, values: { none: minimal } }   # unlisted values pass through
```

A **structured option** maps to one string or to several fields:

```yaml
# image-generations.yaml: one string
size:   { type: string, x-option: { name: size, format: "{width}x{height}" } }

# nvidia-genai-image.yaml: two fields
width:  { type: integer, x-option: size.width }
height: { type: integer, x-option: size.height }
```

**`system` on Chat Completions** isn't a field but a first message.
`x-option: system` goes on the `messages` property with
`as: system_message`, and the message renderer puts a
`{role: system, content}` turn first.

**The transforms stay a small, closed set:**
- `values` (a table);
- `format` (render into a string);
- a sub-field path (`size.width`);
- `as: system_message`.

Anything that needs arithmetic or logic is not a common option. It stays in
`by_api`.

**When the right field depends on the provider or model.** OpenAI's newer
models want `max_completion_tokens` on Chat Completions. Other providers that
speak that API (NVIDIA) want `max_tokens`. The rule is the one Lexi already
has for everything in a definition: **the provider template and the model's
`request` override deep-merge over it.** So the mark can move:

```yaml
# a model's override in configured-models.yaml (or a template's tag rule)
request:
  body_schema:
    properties:
      max_tokens:            { x-option: null }                # not this one
      max_completion_tokens: { x-option: max_output_tokens }   # this one
```

A model can also **drop** an option it refuses. Some reasoning models reject
`temperature`: their override sets `temperature: { x-option: null }`, and a
prompt's `temperature` is then ignored for that model, rather than sent and
refused.
Because this is a definition override, a tag rule can apply it to every model
with `feature:thinking`.

**Same name, slightly different meaning.** Lexi does **not** rescale or
convert values:
- `temperature` 0.8 is sent as 0.8 to Anthropic (range 0–1) and to OpenAI
  (0–2). Their scales don't line up linearly, and a quiet rescale would be
  worse than a visible one;
- `max_output_tokens` counts reasoning tokens on OpenAI, and includes the
  thinking budget on Anthropic, and the option means "the API's cap".

Values are checked against the target property's schema (minimum, maximum,
enum). A value out of range refuses **that pick only**, naming the API's
range: "anthropic: temperature 1.5 is above messages' maximum (1); set it per
API with by_api.messages.temperature". One option that differs per API goes
in `by_api` (§5.4), which wins over the common one.

**An option the chosen API doesn't carry** (no property marked for it) is
**ignored**: not sent, and not an error, because a prompt sent to three
providers shouldn't fail on the one that lacks a setting. Nothing is printed
when you send. `-v` lists the ignored options per pick, and `options show` and
the desktop's pick chips show which options a pick carries. A name that isn't in the vocabulary *is* an error when you save
the prompt (a typo would otherwise be silently ignored); `by_api` is the
place for anything else.

### 5.3 What an option is for one pick

The generic spec says what an option is. Its default and range **for a given
provider, key and model** come from folding every layer that knows something,
in this order:

| Layer | What it adds | Example |
|---|---|---|
| the vocabulary (`options.yaml`) | type, generic bounds, generic default | `max_output_tokens`: integer ≥ 1 |
| the API definition | the field it's sent as (`x-option`), and that property's own `minimum` / `maximum` / `default` / `enum` (already in the definitions) | messages: field `max_tokens`, default 4096 |
| the provider template | anything it overrides in the definition | NVIDIA: field `max_tokens` |
| the model's `request` override, or a tag rule | its own default, a moved or dropped mark (§5.2) | an OpenAI reasoning model drops `temperature` |
| the catalog's `limits` | the model's real maximum | `max_output_tokens` limit for that model |

The rules:
- **Bounds:** the tightest of all the layers wins.
- **Default:** the most specific layer that has one wins (model, then
  provider, then API, then vocabulary). None at all means the option isn't
  sent.
- **Enum:** an API's enum is read back through `values` into the vocabulary's
  words. So responses' `minimal` shows as `none`, and a vocabulary value the
  API can't take is left out of the pick's choices.

Each value keeps where it came from, so a listing can say why. The engine
function is `lexi_core::option_specs(effective, vocabulary, limits)`. The host
entry point is `options::for_pick(provider, model)`, which resolves the model
as `respond` does. It returns, per option (the numbers are only an illustration):

```json
{ "name": "max_output_tokens", "sent_as": "max_tokens", "type": "integer",
  "minimum": 1, "maximum": 64000, "default": 4096,
  "from": { "maximum": "catalog", "default": "api:messages" } }
```

The same call answers three questions:
- **sending:** check a value, lower or refuse it, fold it;
- **the CLI:** `options show PROVIDER[#KEY] [--model M]`, a table of name,
  sent as, default, range and source;
- **the desktop:** each control is drawn from it, with its range and
  default. With several picks, a common option shows one control. A pick
  whose range or default differs, or that doesn't carry the option, says so
  on its chip.

**A worked example.** `max_output_tokens: 8000` and `temperature: 1.5`, sent
to three picks:

| Pick | `max_output_tokens` | `temperature` |
|---|---|---|
| anthropic (messages) | sent as `max_tokens: 8000`; default would have been 4096 | range 0–1 (messages): refused for this pick, naming the range |
| openai (responses) | sent as `max_output_tokens: 8000` | range 0–2: sent as `temperature: 1.5` |
| nvidia (chat-completions) | sent as `max_tokens: 8000`; if the catalog's limit is 4096, lowered to 4096 with a note (`over_maximum: lower`, since it came from the prompt) | sent, if the model's range allows it |

With `--max-tokens 8000` on the command line instead, the NVIDIA pick is
refused rather than lowered, because an explicit value is never changed.

The current special case for token caps (`OUTPUT_TOKEN_KEYS` and the
lower-or-refuse code in `prepare_chat`) becomes this general rule, driven by
`over_maximum`.

### 5.4 API-specific options: `by_api`

`by_api: {<api>: {<path>: value}}` holds body fields, by the same dotted paths
as `--set`, applied only when a pick uses that API: `metadata.user_id` for messages,
`style` for image-generations, `store` for responses. (A field like
messages' `top_k` can go here too, but current Claude models refuse
sampling settings, so only older models would accept it.) This is how a
new or richer API's settings are used from day one, before (or instead of) a
common name. A `by_api` key that names no known API is an error when you
save.

### 5.5 Precedence

Lowest to highest:

1. the pick's default for the option (§5.3: model, then provider, then API,
   then vocabulary), or the schema's `default` for a field that isn't a
   common option;
2. the prompt's `options`;
3. the prompt's `by_api` for this API;
4. what the command gives: common-option flags, the API's own `x-cli` flags,
   `--params`, tool presets, `--set` and `--unset`. Their order among
   themselves is unchanged.

A common option and a `by_api` value for the same field: `by_api` wins, since
it is the more specific.

A **token cap above the model's limit**: one that came from a prompt or a
default is lowered to the limit, and an explicit one is refused, as today. A
saved prompt's `max_output_tokens` counts as the prompt's, so it is lowered,
not refused.

### 5.6 Flags

The CLI gets each common option's `flag` on `respond`, `prompts set` and
`chat`, for every API:
- one `--max-tokens` that works everywhere;
- `--reasoning` added;
- `--system` on every chat API, not just messages.

An API's `x-cli` flag on a property that is also marked `x-option` is the same
flag, so it isn't listed twice. A definition whose own flag name collides with
a different common option is an error found by the definition check. The
API's remaining flags (`--top-k`, `--style`) stay as they are.

## 6. Output

`output` is saved with the prompt and picks the binding exactly as
`respond --output` does. `[text, image]` asks a model that can produce both,
or is refused per pick. With `output: image`, the image options apply, and
chat options are left out without notes, since they don't apply to that kind.
Each option's `for:` decides this, so a prompt can carry both kinds and be
sent to Chat and Images alike.

## 7. Later additions the format leaves room for

- **Variables:** `{{name}}` in text parts, filled with `--var name=value`, in
  Python with `vars={…}`, and in the desktop with a field per variable, else
  the `default`. A missing variable with no default is an error naming it.
  Variables aren't expanded inside file contents.
- **Conversations:** several `messages` turns, user and assistant. An API
  whose message renderer takes one turn (the image APIs) uses the last user
  turn and notes it.
- **Tools:** `tools: [preset…]`, as `--tool`.

None of these needs a new version. Each is a field the reader ignores until
it is implemented.

## 8. Surfaces

**CLI:**

- `prompts set NAME [TEXT…] [--attach PATH|URL]… [--link PATH]…`
  `[--detach N|NAME]… [--max-tokens N] [--temperature T] [--system S]`
  `[--reasoning R] [--output KIND] [--set path=value]…`
  - `--set` edits the prompt document itself, as it does today, so
    `--set by_api.responses.store=false` works.
- `prompts list NAME --detailed` lists the parts (type, name, size, copied
  or linked) and the options.
- `respond … [--attach PATH|URL]…` attaches for one send. `--image` stays,
  as the same flag. `--var name=value` fills variables.
- `options list [--api API]` shows the vocabulary, and which field of each API
  carries each option (§5.2). `options show PROVIDER[#KEY] [--model M]` shows
  each option's spec for that pick: sent as, default, range, and where each
  came from (§5.3). `api show API` lists its `x-option` marks.

**Python:**
- `lexi.prompts.save(name, text=None, attach=[...], options={...}, by_api={...}, output=None)`;
- `lexi.respond(provider, text, attach=[...], options={...}, vars={...})`;
- `lexi.options.list(api=None)` and `lexi.options.show(provider, model=None)`.

The results use the CLI's `--json` shapes, built in `lexi-host`.

**Desktop:**
- **Prompts tab:** a part list under the text, with files added by **+** or
  by dropping them on the window (Tauri's window file-drop event, since the
  web view doesn't deliver HTML drag-and-drop). Each row shows its type icon, name, size and
  copied/linked state, and has remove and reveal buttons. An **Options**
  panel shows the common options and, collapsed, the `by_api` fields per API.
- **Chat:**
  - an attach button next to the prompt box;
  - a pick that can't take a part says so on its chip before you send, and
    one that doesn't carry an option shows that option as not used (from the same check as §4.3 step 2, through a
    `/api/prompts/check` call);
  - the common options are one row for every pick. The per-pick settings
    stay, as Images has them now.

All three follow the surface rule (`docs/surface-matrix.md`): each new
`lexi-host` function is listed with its CLI command and Python function.

## 9. Migration and compatibility

- **Version-1 prompts keep only their text.** `prompt` becomes one user
  text part. Every other field (`max_tokens`, `temperature`, `role`, and
  anything added by hand) is ignored. Those values were nearly always the
  defaults `prompt_defaults` wrote into every prompt (`max_tokens: 256`,
  `temperature: 0.7`), and they are poor defaults. The file is rewritten as
  version 2 only when it is next saved, and the ignored fields are dropped
  then. There is no notice per prompt; the release notes say it.
- **New prompts get no options.** Each provider's own defaults apply until
  you set one.
- **What this changes:**
  - Anthropic and NVIDIA replies from an old prompt are no longer capped at
    256 tokens (Anthropic's default is 4096), and no longer sent
    `temperature: 0.7`;
  - OpenAI Responses requests stop sending `temperature: 0.7`. They were
    never capped, because of the bug in §1.2.
- **The Responses bug** (§1.2) is fixed by `x-option`. A version-2 prompt's
  `max_output_tokens` reaches every API.
- `models::OUTPUT_TOKEN_KEYS` is replaced by the `x-option` lookup, with the
  same behaviour for the three shipped names.
- Message format v0.1's flat image parts still read. Version 0.1 fixtures stay
  in `conformance/`, and v0.2 adds fixtures.
- An older Lexi reading a version-2 prompt would find no `prompt` text. So
  that it still sends the text, a version-2 file keeps a `prompt` field with
  the first text part, until 1.0.

## 10. Testing

- **Conformance** (`conformance/cases/`):
  - `option/`: each common option to each shipped API's body, including
    `values` maps, `format`, sub-fields, `as: system_message`, `x-option:
    null` overrides, and a value out of range;
  - `option-spec/`: the folded spec (bounds, default and their sources)
    for each shipped API, with provider, model and catalog layers;
  - `message/`: v0.2 parts, shorthand expansion and the media-type
    mapping;
  - `request/*-document-*`, `*-audio-*`: lowering by source.

  The wheel runs the same fixtures.
- **Host** (wiremock):
  - resolution order (known `file_id`, then inline, then upload, then URL);
  - the upload record, including re-upload on an unknown id;
  - per-pick refusals;
  - the text-document fallback;
  - reading a version-1 prompt (only its text kept).
- **CLI:** `prompts set --attach` (copy, unique names, folder form),
  `respond --attach`, `--var`, `options list`, and one `--max-tokens` across
  the three chat APIs.
- **Desktop:** the guard tests (every new button has `data-tip` and
  `data-cmd`), and the backend's check endpoint.

## 11. Rollout

Each step is its own PR, and useful on its own:

1. **Options:**
   - `options.yaml`, `x-option` and the per-pick spec (`option_specs`;
     engine and spec);
   - the marks on the 6 shipped definitions;
   - `by_api`, the precedence and the common flags;
   - `options list` and `options show`;
   - the version-2 reader (a version-1 prompt keeps only its text).

   This fixes problems 2–4 with no new media. **Done.** The desktop's Prompts
   tab edits four of the options (max output tokens, temperature, reasoning,
   system); a common-options row on the Chat tab is left for step 2.
2. **Saved images and files:**
   - the folder form, the `file`/`image` parts, copy or link, and the
     media-type check;
   - `--attach` on `prompts set` and `respond`;
   - the Prompts tab's part list and file drop.
3. **Documents:** Anthropic document blocks, OpenAI `input_file`, the
   inline-or-upload choice, `uploads.json` and the text fallback.
4. **Audio, then video,** as the shipped APIs (or a new provider's) carry
   them. This is YAML, plus fixtures.
5. **Variables, conversations and saved tools.**

## 12. Decisions

Settled 2026-11-28:

1. **Attachments are copied into the prompt** by default, and linked in place
   only with `--link`.
2. **An option the chosen API doesn't carry is ignored**: not sent, and not an
   error (§5.2). A name that isn't in the vocabulary is still an error when
   you save, since it is a typo.
3. **Old prompt files keep only their text** (§9). Their options and role are
   ignored, because they were nearly always Lexi's poor defaults.
4. **Prompt files stay JSON.**
5. **The common names are `max_output_tokens` and `reasoning`**
   (`none|low|medium|high`). The CLI flag stays `--max-tokens` / `-m`.

## 13. Rejected alternatives

- **A rename table in code** (`max_tokens` → `max_output_tokens` for
  responses). This is what `OUTPUT_TOKEN_KEYS` is. It puts provider knowledge
  in code, grows with every API, and can't express value maps or per-model
  differences.
- **One vendor's names as the common names.** That ties the vocabulary to
  that vendor's choices (and renames). Neutral names, with aliases, cost
  nothing.
- **Rescaling values between APIs** (temperature 0–1 to 0–2). Providers'
  scales don't correspond, so it would look portable without being so.
- **Sending every option to every API.** Unknown fields are a 400 on some
  APIs and silently ignored on others. Lexi knowing which it is, and not
  sending, is better.
- **One prompt per provider.** That defeats sending one prompt to several
  picks side by side.
- **Converting modalities** to fit a model (transcribe, rasterize). Useful,
  but it is a separate feature with its own costs and choices. Here Lexi
  refuses with the reason, and a later design can add conversions as
  explicit steps.
