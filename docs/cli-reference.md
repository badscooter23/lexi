# CLI Reference

Complete command reference for `lexi`, the Rust CLI.
This file is generated from the command definitions — regenerate with
`LEXI_UPDATE_DOCS=1 cargo test -p lexi-cli-rs --test cli_reference`.

Run `lexi` with no command for the interactive shell. Every command accepts
the global `--json` flag (machine-readable output; see
[spec/cli-machine-v1.md](spec/cli-machine-v1.md)).

---

## `respond`

#### `respond`

Send a prompt to a provider; get back text, images, or both.

respond <provider> [TEXT…|-] [--prompt NAME] [--model M] [--output KIND] [--out DIR] [--role R] [--stream] [--background [--detach]] [--image URL|PATH]... [<schema flags>] [--set path=value]... [--unset path]... [--tool preset[,preset]]... [--params FILE] [--cite] [--raw|-r] [--verbose|-v] [--no-validate] [--timeout SECS] [--key KEY]

The words are the prompt (`-` reads stdin); with none, the saved prompt --prompt NAME, else the active one. The model's tags pick the API; --output image picks the provider's image API and default image model. Images are saved to --out (default: here; in the app's CLI tab, your images folder), never overwriting a file.

Schema flags (e.g. --temperature, --size) come from the selected API's definition: see `lexi api show <api>` (the cli= entries).

--thread FILE sends a conversation instead of one prompt: JSON or YAML `{system?, messages: [{role: user|assistant, content}…]}`, ending with a user message (words given too become that last message). --system sets its system prompt.

--timeout SECS sets this request's time limit (0 = none) instead of request_timeout in config.json: the whole wait, or with --stream the longest silence.

--key KEY (or PROVIDER#KEY) uses one of the provider's named keys (`providers keys list`): another account's.

```
lexi respond <PROVIDER> [ARGS]...
```

- `<PROVIDER>` — Provider name, as in providers-config.yaml (PROVIDER#KEY for a named key)
- `<ARGS>` — Prompt name and options (see above)

## `generate`

#### `generate`

Generate image(s) and save them: shortcut for `respond <provider> TEXT --output image`

```
lexi generate [OPTIONS] <PROVIDER> <PROMPT>
```

- `<PROVIDER>` — Provider name
- `<PROMPT>` — The image prompt
- `--model` — Override the provider's default model
- `--out` — Directory to write images into (default: here; in the app's CLI tab, your images folder)
- `--timeout` — This request's time limit in seconds (0 = none), instead of request_timeout in config.json
- `--key` — Use this named key of the provider (or write PROVIDER#KEY)

## `embed`

#### `embed`

Embed texts as vectors (one per text) with a provider's embedding model.

embed <provider> TEXT... [--file FILE] [-] [--model M] [<schema flags>]
[--set path=value]... [--unset path]... [--no-validate] [--timeout SECS]
[--key KEY]

Each argument is one text; --file adds one text per line, `-` reads
lines from stdin. Schema flags (e.g. --dimensions, --input-type) come
from the embedding API's definition. Use --json for the vectors.
--timeout SECS sets this request's time limit (0 = none).

```
lexi embed <PROVIDER> [ARGS]...
```

- `<PROVIDER>` — Provider name, as in providers-config.yaml
- `<ARGS>` — Texts and options (see above)

## `upload`

#### `upload`

Upload a file to a provider's Files API; prints the file id

```
lexi upload [OPTIONS] <PROVIDER> <FILE>
```

- `<PROVIDER>` — Provider name
- `<FILE>` — Path to the file to upload
- `--key` — Upload with this named key of the provider (or write PROVIDER#KEY); a file belongs to that key's account

## `jobs`

Check or wait for a background job (`respond --background --detach`)

#### `jobs status`

Check a job once; prints its result if it has finished

```
lexi jobs status [OPTIONS] <PROVIDER> <ID>
```

- `<PROVIDER>`
- `<ID>`
- `--key` — The named key the job was started with (or write PROVIDER#KEY)

#### `jobs wait`

Wait for a job to finish and print its result

```
lexi jobs wait [OPTIONS] <PROVIDER> <ID>
```

- `<PROVIDER>`
- `<ID>`
- `--interval` — Seconds between polls
- `--timeout` — Give up after this many seconds
- `--key` — The named key the job was started with (or write PROVIDER#KEY)

## `tags`

#### `tags`

Show the model tag vocabulary (namespaces, kinds and what they imply)

```
lexi tags
```

## `options`

Common options: one name per meaning across APIs (`--max-tokens`, `--reasoning`, `--system`, …), each sent as the field the API calls it

#### `options list`

Aliases: `ls`

List the common options and the field each API sends each one as (an API that doesn't carry one ignores it)

```
lexi options list [OPTIONS]
```

- `--api` — Only this API definition
- `-t, --table` — Render as a table: one column per API (those that carry any option)

#### `options show`

What each option is for a provider's model — the field it's sent as, its default and range, and where they come from — or, with `--api`, for an API definition alone (no provider, model or catalog limit)

```
lexi options show [OPTIONS] [PROVIDER]
```

- `<PROVIDER>` — Provider name (or give --api instead)
- `--api` — An API definition instead of a provider (`messages`, `responses`, …)
- `--model` — The model (default: the provider's default for --output)
- `--output` — The output kind whose default model to use (text, image, …)

## `version`

#### `version`

Show the CLI version

```
lexi version
```

## `alias`

Manage command aliases (`aliases.json`)

#### `alias list`

Aliases: `ls`

List aliases (optionally only those for the given commands/aliases)

```
lexi alias list [NAMES]...
```

- `<NAMES>`

#### `alias add`

Aliases: `set`

Create or update an alias: `alias add pl providers list`

```
lexi alias add <NAME> <EXPANSION>...
```

- `<NAME>`
- `<EXPANSION>`

#### `alias rm`

Aliases: `del`, `delete`

Remove an alias

```
lexi alias rm <NAME>
```

- `<NAME>`

#### `alias reset`

Reset aliases to the shipped defaults

```
lexi alias reset
```

## `history`

#### `history`

Show or clear command history

```
lexi history [OPTIONS]
```

- `-n, --number` — Show the last N entries (negative: the first N)
- `--clear` — Clear the history

## `sh`

#### `sh`

Run a shell command (also `!command` in the interactive shell)

```
lexi sh <COMMAND>...
```

- `<COMMAND>`

## `exit`

#### `exit`

Aliases: `quit`

Leave the interactive shell

```
lexi exit
```

## `config`

View or update CLI settings (config.json)

#### `config list`

Aliases: `ls`

Show config values (all, or a single key)

```
lexi config list [OPTIONS] [KEY]
```

- `<KEY>` — Show only this key
- `-r, --raw` — Print the raw config file
- `-v, --value` — With a key: print only its value

#### `config set`

Set a config value (the rest of the line is the value)

```
lexi config set <KEY> <VALUE>...
```

- `<KEY>`
- `<VALUE>`

#### `config rm`

Aliases: `del`, `delete`

Remove a config value

```
lexi config rm <KEY>
```

- `<KEY>`

## `session`

Chat sessions: conversations with several models at once, each turn sent to every participant, kept in your Lexi home

#### `session new`

Start a session; it becomes the latest one. With --from, a new session from a summary of another (its participants and settings)

```
lexi session new [OPTIONS]
```

- `--with` — A participant: PROVIDER[#KEY][:MODEL] (repeatable). Their ids are p1, p2, … in this order
- `--from` — Start from a summary of this session: a model (--summarizer, else its synthesizer, judge or first participant) summarizes it, and the new session sends the summary before its first message
- `--summarizer` — With --from: the model that writes the summary
- `--title` — The session's title (default: its first message)
- `--system` — The system prompt every participant gets
- `--set` — A participant's setting, in its API's own field names: P:path=value, P a participant id (p1) or provider (repeatable)
- `--judge` — The model that judges replies: PROVIDER[#KEY][:MODEL]
- `--synthesizer` — The model that writes one answer from the replies (default: the judge)
- `--auto-judge` — Judge every turn once its replies are in
- `--auto-synthesize` — Synthesize every turn once its replies are in (after judging)
- `--keep` — Keep every reply (all), or only the carried one once a turn is judged or synthesized (carried); dropped replies keep their stats
- `--tool` — A tool every participant uses where its API has it, e.g. web_search (repeatable; `api show API` lists an API's tools)

#### `session judge`

Have the judge rank a turn's replies (default: the last turn)

```
lexi session judge [OPTIONS]
```

- `-s, --session` — The session (default: the latest)
- `--turn` — The turn (1, 2, …)

#### `session synthesize`

Have the synthesizer write one answer from a turn's replies

```
lexi session synthesize [OPTIONS]
```

- `-s, --session` — The session (default: the latest)
- `--turn` — The turn (1, 2, …)

#### `session send`

Send a message to every participant; each reply prints as it finishes

```
lexi session send [OPTIONS] [TEXT]...
```

- `-s, --session` — The session (default: the latest)
- `--prompt` — Send a saved prompt's text
- `<TEXT>` — The message (`-` reads stdin)

#### `session list`

Aliases: `ls`

List the sessions, the most recently used first, with each one's size on disk and the total

```
lexi session list [OPTIONS]
```

- `--sort` — The order: recent (the most recently used first) or size (the largest first)

#### `session limits`

Show or change the session limits: how many unpinned sessions to keep and how much disk space all of them may use (starting a session past either removes the oldest unpinned ones), and the share of each at which the Chat tab offers its cleanup tools

```
lexi session limits [OPTIONS]
```

- `--keep` — How many unpinned sessions to keep (0 = all; default 100)
- `--max-size` — The disk space all sessions may use: 500MB, 2GB, … (0 = no limit; default 1GB)
- `--keep-threshold` — Percent of --keep at which the cleanup tools show (default 80)
- `--size-threshold` — Percent of --max-size at which the cleanup tools show (default 80)

#### `session pin`

Pin a session: it's never removed to stay within the limits (`session limits`) or by `session rm --older-than`

```
lexi session pin [ID]
```

- `<ID>` — The session (default: the latest)

#### `session unpin`

Unpin a session

```
lexi session unpin [ID]
```

- `<ID>` — The session (default: the latest)

#### `session show`

Show a session's transcript (default: the latest)

```
lexi session show [OPTIONS] [ID]
```

- `<ID>`
- `--turn` — Only this turn

#### `session edit`

Change a session: title, system prompt, participants, settings

```
lexi session edit [OPTIONS] [ID]
```

- `<ID>` — The session (default: the latest)
- `--title`
- `--system` — The system prompt ("" removes it)
- `--add` — Add a participant: PROVIDER[#KEY][:MODEL] (repeatable)
- `--remove` — Remove a participant: its id (p2) or label (repeatable)
- `--set` — Set a participant's setting: P:path=value (repeatable)
- `--unset` — Remove a participant's setting: P:path (repeatable)
- `--judge` — The judge: PROVIDER[#KEY][:MODEL], or `none`
- `--synthesizer` — The synthesizer: PROVIDER[#KEY][:MODEL], or `none` (the judge)
- `--auto-judge` — Judge every turn: on or off
- `--auto-synthesize` — Synthesize every turn: on or off
- `--keep` — Keep all replies, or only the carried one: all or carried
- `--tool` — The session's tools, replacing them: NAME (repeatable), or `none`
- `--participant-tools` — One participant's tools, overriding the session's: P:NAME[,NAME…], P:none, or P:session (follow the session's)

#### `session continue`

Choose the reply a turn carries into the conversation (what every participant sees next); without --with, clear the choice

```
lexi session continue [OPTIONS] --turn <TURN>
```

- `-s, --session` — The session (default: the latest)
- `--turn` — The turn (1, 2, …)
- `--with` — The participant whose reply to carry: its id (p1) or label, or `synthesis`

#### `session usage`

How close each participant's next request is to its model's context window (the session warns past 80%)

```
lexi session usage [OPTIONS] [ID]
```

- `<ID>` — The session (default: the latest)
- `--message` — Count this message in too

#### `session compress`

Summarize the oldest turns: the summary is sent instead of them from now on (they stay in the transcript, marked summarized)

```
lexi session compress [OPTIONS]
```

- `-s, --session` — The session (default: the latest)
- `--turns` — How many of the oldest turns to summarize (default: all but the last two)
- `--with` — The model that writes the summary (default: the synthesizer, else the judge, else the first participant)
- `--clear` — Stop sending the summary: the turns it covered are sent again

#### `session prune`

Leave the oldest turns out of what's sent (they stay in the transcript, marked not sent); --turns 0 sends every turn again

```
lexi session prune [OPTIONS] --turns <TURNS>
```

- `-s, --session` — The session (default: the latest)
- `--turns` — How many of the oldest turns to leave out

#### `session rm`

Aliases: `del`, `delete`

Delete sessions and their files: the ones named (pinned or not), and with --older-than every unpinned one last used before then

```
lexi session rm [OPTIONS] [IDS]...
```

- `<IDS>`
- `--older-than` — Also every unpinned session last used before this: a number of days (30d) or a UTC date (2026-11-01)
- `--dry-run` — Only say what would be deleted

## `agents`

Coding agents (Claude Code, Codex): configure them, and give them tasks — a prompt and a folder (docs/agent-abstraction.md)

#### `agents list`

The agents, whether each is installed and signed in, and how it's billed (runs each CLI's own free checks)

```
lexi agents list
```

#### `agents show`

One agent

```
lexi agents show <NAME>
```

- `<NAME>` — The agent

#### `agents drivers`

The drivers: how Lexi talks to each kind of agent CLI

```
lexi agents drivers
```

#### `agents set`

Change an agent (a shipped one keeps only what you change)

```
lexi agents set [OPTIONS] <NAME>
```

- `<NAME>` — The agent
- `--driver` — The driver it runs (`lexi agents drivers`)
- `--command` — Another command line for its CLI (a path, a wrapper), as one string; `none` goes back to the driver's
- `--model` — Its default model (the CLI's names); `none` leaves it to the CLI
- `--billing` — How its runs are paid for: `signin` (its own sign-in, the default) or a provider key it bills instead (`anthropic#work`)
- `--set` — A setting (`--set effort=high`), as the driver names them
- `--unset` — Remove a setting

#### `agents add`

Add an agent of your own on a driver (`lexi agents add claude-opus --driver claude-code --model opus`)

```
lexi agents add [OPTIONS] <NAME>
```

- `<NAME>` — Its name
- `--driver` — The driver it runs (`lexi agents drivers`)
- `--command` — Another command line for its CLI (a path, a wrapper), as one string; `none` goes back to the driver's
- `--model` — Its default model (the CLI's names); `none` leaves it to the CLI
- `--billing` — How its runs are paid for: `signin` (its own sign-in, the default) or a provider key it bills instead (`anthropic#work`)
- `--set` — A setting (`--set effort=high`), as the driver names them
- `--unset` — Remove a setting

#### `agents rm`

Remove an agent of yours, or put a shipped one back to its defaults

```
lexi agents rm <NAME>
```

- `<NAME>` — The agent

#### `agents run`

Give an agent a task: a prompt, worked on in a folder of its own (an empty one, whose files come back) or in one of yours that it reads (--folder). Its steps print as it works; then its answer

```
lexi agents run [OPTIONS] <AGENT> [PROMPT]...
```

- `<AGENT>` — The agent
- `<TEXT>` — The prompt (`-` reads it from stdin)
- `--folder` — A folder of yours it reads (and runs read-only commands in)
- `--copy` — Work in a copy of --folder (a git worktree of its repository): it may change files and run commands there; `agents tasks apply` puts its changes in your folder
- `-y, --yes` — Let agents work in --folder without asking (once; it's remembered: lexi agents trusted)
- `--model` — The model, instead of the agent's
- `--key` — A provider key to bill instead of the agent's billing (`anthropic#work`)
- `--set` — A setting for this task (`--set effort=high`)
- `--system` — Instructions added to the agent's own
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit), instead of request_timeout

#### `agents tasks list`

Every task, most recently used first

```
lexi agents tasks list
```

#### `agents tasks show`

A task's turns (default: the latest task)

```
lexi agents tasks show [ID]
```

- `<ID>` — The task

#### `agents tasks continue`

Another turn of a task (default: the latest): the agent picks up its own conversation

```
lexi agents tasks continue [OPTIONS] <PROMPT>...
```

- `--task` — The task
- `<TEXT>` — The prompt (`-` reads it from stdin)
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `agents tasks apply`

Put a copy task's changes into your folder (left uncommitted): everything it changed up to --turn (default: its last) that isn't there yet

```
lexi agents tasks apply [OPTIONS] [ID]
```

- `<ID>` — The task (default: the latest)
- `--turn` — Up to this turn
- `--dry-run` — Only check that they'd apply cleanly

#### `agents tasks diff`

What a copy task changed, file by file (the whole task, or one --turn), as a patch

```
lexi agents tasks diff [OPTIONS] [ID]
```

- `<ID>` — The task (default: the latest)
- `--turn` — Only this turn's changes

#### `agents tasks rm`

Delete tasks: the ones named, and/or every one last used before --older-than

```
lexi agents tasks rm [OPTIONS] [IDS]...
```

- `<IDS>` — The tasks
- `--older-than` — Also every task last used before this: a number of days (30d) or a UTC date (2026-11-01)
- `--dry-run` — Only say what would be deleted

#### `agents compare`

Give the same task to several agents at once (each in its own folder, or its own copy of yours), and have a model judge them

```
lexi agents compare [OPTIONS] <AGENTS> [PROMPT]...
```

- `<AGENTS>` — The agents, separated by commas: claude-code,codex
- `<TEXT>` — The prompt (`-` reads it from stdin)
- `--folder` — A folder of yours they read
- `--copy` — Each works in its own copy of --folder (a git worktree)
- `--judge` — A model to judge them: PROVIDER[#KEY][:MODEL]
- `-y, --yes` — Let agents work in --folder without asking
- `--timeout` — The longest an agent may go without printing anything, in seconds (0 = no limit)

#### `agents judge`

Judge a comparison (default: the latest), or judge it again

```
lexi agents judge [OPTIONS] [ID]
```

- `<ID>` — The comparison
- `--judge` — The model: PROVIDER[#KEY][:MODEL] (default: the one it had)

#### `agents comparisons list`

Every comparison, newest first

```
lexi agents comparisons list
```

#### `agents comparisons show`

A comparison: each agent's result, and the judgement (default: the latest)

```
lexi agents comparisons show [ID]
```

- `<ID>` — The comparison

#### `agents comparisons rm`

Delete comparisons, and their tasks

```
lexi agents comparisons rm <IDS>...
```

- `<IDS>` — The comparisons

#### `agents trust`

Let agents work in a folder of yours (and the folders in it)

```
lexi agents trust <PATH>
```

- `<PATH>` — The folder

#### `agents untrust`

Stop letting agents work in a folder

```
lexi agents untrust <PATH>
```

- `<PATH>` — The folder, as it was trusted

#### `agents trusted`

The folders agents may work in

```
lexi agents trusted
```

## `effort`

Efforts: one change in a git repository of yours, made by a coding agent in its own worktree and shipped as one pull request (docs/efforts-design.md)

#### `effort start`

Start an effort. Without --agent or --compete, an agent first sizes the change and recommends a shape (solo, solo + review, or compete); then the agents work, each in a worktree of its own on its own branch (lexi/NAME/AGENT). Your working copy isn't touched

```
lexi effort start [OPTIONS] <GOAL>...
```

- `<TEXT>` — The change you want (`-` reads it from stdin)
- `--base` — The branch it starts from, and the pull request goes into (default: the remote's default branch, else main or master)
- `--agent` — The agent (default: the first in .lexi.yaml's agents, else claude-code)
- `--compete` — Agents that compete, each in its own worktree and branch (`claude-code,codex`; alone: the agents in .lexi.yaml)
- `--review-by` — Solo + review: this agent reviews the attempt (lexi effort review)
- `--no-triage` — Don't size it first: one agent (the default one) makes it
- `--budget` — A budget in dollars: a step that would pass it is refused until it's raised (lexi effort budget)
- `--model` — The model, instead of the agent's
- `--key` — A provider key to bill instead of the agent's billing (`anthropic#work`)
- `--set` — A setting for the agent (`--set effort=high`)
- `--system` — Instructions added to the agent's own
- `-y, --yes` — Let agents work in the repository without asking (once; it's remembered: lexi agents trusted), and take the triage's recommendation
- `--no-run` — Only make the effort: run it later with `effort implement`
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `effort implement`

Run an effort's attempts that haven't started; an effort with no shape yet gets the one named here, else the triage's recommendation

```
lexi effort implement [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--solo` — One agent (default: the recommended one)
- `--review-by` — Solo + review: this agent reviews it
- `--compete` — Agents that compete (`a,b`; alone: the recommended ones)
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `effort continue`

Give an effort's agents more to do (all of this round's, or --agent's): each picks up its own conversation, in its worktree

```
lexi effort continue [OPTIONS] <PROMPT>...
```

- `<TEXT>` — What to do next (`-` reads it from stdin)
- `-e, --effort` — The effort (default: the most recently used open one)
- `--agent` — The attempt's agent (default: all of this round's)
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `effort check`

Run the repository's check (its tests or build) in each attempt's worktree, and see whether each merges cleanly into the base

```
lexi effort check [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--command` — How to check it (`cargo test`), remembered for next time (default: .lexi.yaml's check, else the one remembered, else one found from the repository's files)
- `--agent` — Only this agent's attempt
- `--dry-run` — Only say which command it would run
- `-y, --yes` — Don't ask before running a check found from the repository's files

#### `effort triage`

Size the change: an agent reads the code (only reading) and recommends a shape — solo, solo + review, or compete — with reasons and a rough cost

```
lexi effort triage [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--agent` — Who sizes it (default: .lexi.yaml's triage, else its first agent, else claude-code)
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `effort design`

The design discussion, before anything's implemented: your message (if any) to the agents, who each reply in turn (reading the code and the doc); then the editor updates the design doc on the effort's design branch. --approve makes it what the attempts start from

```
lexi effort design [OPTIONS] [MESSAGE]...
```

- `<TEXT>` — Your message (`-` reads it from stdin)
- `-e, --effort` — The effort (default: the most recently used open one)
- `--agents` — Who discusses it (`a,b`; default: the effort's agents)
- `--editor` — Who writes the doc (default: the first of them)
- `--no-edit` — Discuss only; leave the doc as it is
- `--approve` — Approve the doc: the attempts start from it, and the pull request carries it
- `--show` — Print the doc as it is
- `--timeout` — The longest an agent may go without printing anything, in seconds (0 = no limit)

#### `effort budget`

What an effort has cost so far (the agents' own reports), and its budget; with a number, set it (`none` clears it)

```
lexi effort budget [OPTIONS] [USD]
```

- `<USD>` — Dollars, or `none`
- `-e, --effort` — The effort (default: the most recently used open one)

#### `effort judge`

Have a model rank this round's attempts, blind, from their changes, last messages and checks

```
lexi effort judge [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--judge` — The judge: a model, PROVIDER[#KEY][:MODEL] (default: .lexi.yaml's judge, else the last one)

#### `effort review`

Have this round's agents review each other's attempts (reading only), or a reviewer review the one attempt (solo + review); the judge and a synthesis read the reviews

```
lexi effort review [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--agents` — Only these reviewers (`a,b`; default: every attempt's agent)
- `--reviewer` — Who reviews a round's one attempt (default: the effort's reviewer)
- `--address` — Then each attempt's agent acts on the reviews of its work
- `--timeout` — The longest an agent may go without printing anything, in seconds (0 = no limit)

#### `effort synthesize`

A synthesis: an agent starts from the best attempt and folds in what's better in the others (an attempt like the rest, `synth`)

```
lexi effort synthesize [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--by` — Who writes it (default: the best attempt's agent)
- `--from` — The attempt it starts from (default: the judge's best, else the one picked)
- `--timeout` — The longest the agent may go without printing anything, in seconds (0 = no limit)

#### `effort pick`

Pick the attempt that becomes the pull request (an agent, or `synth`), or a branch of yours

```
lexi effort pick [OPTIONS] [AGENT]
```

- `<AGENT>` — The attempt: its agent, or `synth`
- `--branch` — Use a branch of yours instead (you combined the attempts by hand); Lexi never changes or deletes it
- `-e, --effort` — The effort (default: the most recently used open one)

#### `effort diff`

What an attempt changed, file by file, as a patch: against the effort's base, or against another attempt (--against)

```
lexi effort diff [OPTIONS] [ATTEMPT]
```

- `<ATTEMPT>` — The attempt: its agent, `synth` or `yours` (default: the one picked, or the only one)
- `--against` — Show what ATTEMPT does differently from this attempt
- `-e, --effort` — The effort (default: the most recently used open one)

#### `effort round`

The next round, from the result: the pull request's new review comments and/or your prompt, for the result's agent (or, with --compete, for every agent again, each on a new branch)

```
lexi effort round [OPTIONS] [PROMPT]...
```

- `<TEXT>` — What this round should do (`-` reads it from stdin; default: address the review comments)
- `-e, --effort` — The effort (default: the most recently used open one)
- `--compete` — Compete again: the last round's agents, or these (`a,b`)
- `--no-comments` — Leave out the pull request's review comments
- `--timeout` — The longest an agent may go without printing anything, in seconds (0 = no limit)

#### `effort list`

The repository's efforts, most recently used first

```
lexi effort list
```

#### `effort show`

An effort: its goal, base, attempt (branch, commits, changes) and what's been shipped

```
lexi effort show [NAME]
```

- `<NAME>` — The effort (default: the most recently used open one)

#### `effort ship`

Push the effort's result as a pull request's branch and open the pull request (asks first; shipping again adds commits, never forced)

```
lexi effort ship [OPTIONS]
```

- `-e, --effort` — The effort (default: the most recently used open one)
- `--agent` — The attempt's agent (default: the one picked, or the only one)
- `--keep-commits` — Keep the attempt's commits as they are, instead of one commit by you with the agent as co-author
- `--title` — The pull request's title (default: the goal's first line)
- `--body` — The pull request's description (default: the goal, and how it was made)
- `--branch` — The pull request's branch, the first time (default: the effort's name)
- `--remote` — Where to push (default: origin)
- `--no-pr` — Push only: don't open a pull request
- `--draft` — Open the pull request as a draft
- `--dry-run` — Only say what it would do
- `-y, --yes` — Don't ask first

#### `effort close`

Close an effort: remove its worktrees and its lexi/… branches (the pull request's branch stays, and so does the record)

```
lexi effort close [OPTIONS] [NAME]
```

- `<NAME>` — The effort (default: the most recently used open one)
- `--keep` — Keep this branch of the effort's
- `-y, --yes` — Don't ask first (when nothing of it has been shipped)

#### `effort rm`

Delete efforts' records and their agents' tasks (closing them first)

```
lexi effort rm <NAMES>...
```

- `<NAMES>` — The efforts

## `prompts`

Manage saved prompts

#### `prompts list`

Aliases: `ls`

List prompts (or show one). The active prompt is marked `*`

```
lexi prompts list [OPTIONS] [NAME]
```

- `<NAME>` — Show only this prompt
- `-r, --raw` — Print the prompt JSON
- `-d, --detailed` — Include the prompt's options
- `-t, --table` — Render as a table

#### `prompts set`

Aliases: `save`

Save or update a prompt: `prompts set [name] [text…] [--prompt TEXT] [common options: -m|--max-tokens N, -t|--temperature T, --reasoning R, --system S, …] [-r|--role ROLE] [--set path=value] [--unset path]` (`--set` edits the prompt file by path, e.g. `by_api.responses.store=false`). With one bare word and no name, it is the text of the active prompt. Text `\n` becomes a newline

```
lexi prompts set [ARGS]...
```

- `<ARGS>`

#### `prompts rm`

Aliases: `del`, `delete`

Remove a saved prompt

```
lexi prompts rm <NAME>
```

- `<NAME>`

#### `prompts activate`

Aliases: `use`

Make a saved prompt the active one (copies it into `$$`)

```
lexi prompts activate <NAME>
```

- `<NAME>`

## `providers`

Manage providers

#### `providers list`

Aliases: `ls`

List configured providers

```
lexi providers list [OPTIONS]
```

- `-r, --raw` — Print the raw providers-config.yaml
- `-t, --table` — Render as a table

#### `providers status`

Check a provider's API keys (a live call to its models endpoint; nothing is generated or billed): with a key named (PROVIDER#KEY), that key; without, every key and the provider's variable, and what a request that names no key would use

```
lexi providers status [OPTIONS] <NAME>
```

- `<NAME>`
- `-r, --raw` — Print the result as JSON
- `--key` — Check this key (or write PROVIDER#KEY)

#### `providers add`

Add a provider

```
lexi providers add [OPTIONS] --url <URL> --default_model <DEFAULT_MODEL> <NAME>
```

- `<NAME>`
- `--url` — Base URL, e.g. https://api.example.com/v1
- `--default_model` — The model used when none is given
- `--api_key` — API key (saved in the OS key store — macOS Keychain, Windows Credential Manager, desktop keyring — else an owner-only key file; never the config), as the key --key-name names
- `--key_name` — The name of the key --api-key saves (keys have names: PROVIDER#NAME)
- `--api` — API definition the provider speaks
- `--hosted_models` — Path of the provider's models endpoint

#### `providers api-key set`

Save a key's value as its saved key (in the OS key store — macOS Keychain, Windows Credential Manager, Linux desktop keyring — else an owner-only file; key_store in config picks), looked in after the sources its api_key lists. Name the key: PROVIDER#KEY (a new name adds the key), PROVIDER# for one saved before keys had names. Prompted for, or read from stdin, without --value

```
lexi providers api-key set [OPTIONS] <NAME>
```

- `<NAME>`
- `-v, --value`
- `--name` — The key (or write PROVIDER#KEY)

#### `providers api-key show`

Show where a key is looked for, in order (the saved key among them), and the key, masked unless --reveal — every key, and the provider's variable, when none is named. Commands are run only with --reveal

```
lexi providers api-key show [OPTIONS] <NAME>
```

- `<NAME>`
- `-r, --reveal`
- `--name` — The key (or write PROVIDER#KEY)

#### `providers api-key remove`

Delete a key's saved value (PROVIDER#KEY). The key, its sources and the config stay; to remove the key itself, use `providers keys rm`

```
lexi providers api-key remove [OPTIONS] <NAME>
```

- `<NAME>`
- `--name` — The key (or write PROVIDER#KEY)

#### `providers api-key source list`

Aliases: `ls`

List where a key is looked for, in order (the saved key is last unless api_key places it) — every key's, when none is named

```
lexi providers api-key source list [OPTIONS] <NAME>
```

- `<NAME>`
- `--name` — The key (or write PROVIDER#KEY)

#### `providers api-key source add`

Add a place to look for a key (PROVIDER#KEY): at the end of its api_key, or first with --first (one already listed moves there). Lexi never writes to it

```
lexi providers api-key source add [OPTIONS] <--env <VAR>|--file <PATH>|--command <COMMAND>|--saved> <NAME>
```

- `<NAME>`
- `--env` — An environment variable
- `--file` — A file holding the key (relative to the Lexi folder; ~/ for your home folder)
- `--command` — A program that prints the key, with its arguments, e.g. 'op read op://Private/OpenAI/credential' (run without a shell)
- `--saved` — The saved key's place in the list
- `--first` — Look here before the other sources
- `--name` — The key (or write PROVIDER#KEY)

#### `providers api-key source rm`

Aliases: `del`, `remove`

Stop looking in a place for a key (PROVIDER#KEY; --saved takes out only its place in the list: the saved key is looked in last again)

```
lexi providers api-key source rm [OPTIONS] <--env <VAR>|--file <PATH>|--command <COMMAND>|--saved> <NAME>
```

- `<NAME>`
- `--env` — An environment variable
- `--file` — A file holding the key (relative to the Lexi folder; ~/ for your home folder)
- `--command` — A program that prints the key, with its arguments, e.g. 'op read op://Private/OpenAI/credential' (run without a shell)
- `--saved` — The saved key's place in the list
- `--name` — The key (or write PROVIDER#KEY)

#### `providers keys list`

Aliases: `ls`

List the provider's keys with where each comes from, which is the default (★), the provider's variable, and what a request that names no key uses

```
lexi providers keys list <NAME>
```

- `<NAME>`

#### `providers keys add`

Add a key without a value (PROVIDER#KEY, or PROVIDER KEY): save its value with `providers api-key set PROVIDER#KEY` (which also adds a new key), or give it sources with `providers api-key source add PROVIDER#KEY …`

```
lexi providers keys add <NAME> [KEY]
```

- `<NAME>`
- `<KEY>`

#### `providers keys rename`

Rename a key — PROVIDER#OLD NEW, or PROVIDER OLD NEW (PROVIDER# is a key saved before keys had names) — its sources and saved key go along, and it stays the default if it was

```
lexi providers keys rename <NAME> <OLD> [NEW]
```

- `<NAME>`
- `<OLD>`
- `<NEW>`

#### `providers keys rm`

Aliases: `del`, `remove`

Remove a key and its saved key (PROVIDER#KEY, or PROVIDER KEY). Any key can go: without the default, a request has to name a key until you choose another default

```
lexi providers keys rm <NAME> [KEY]
```

- `<NAME>`
- `<KEY>`

#### `providers keys default`

Show the key requests use when they name none, or choose it (PROVIDER#KEY, or PROVIDER KEY)

```
lexi providers keys default <NAME> [KEY]
```

- `<NAME>`
- `<KEY>`

#### `providers api list`

Aliases: `ls`

List a provider's APIs: which models each serves, its default model, and whether it comes from the template or your config

```
lexi providers api list <NAME>
```

- `<NAME>`

#### `providers api add`

Add an API to a provider (or update one), e.g. `providers api add openai embeddings --for kind:embedding --default-model text-embedding-3-small`

```
lexi providers api add [OPTIONS] <NAME> <API>
```

- `<NAME>`
- `<API>` — API definition name (see `api list`)
- `--for` — Tags a model needs to use this API (repeatable); none = the catch-all
- `--default-model` — The model used when a request asks for this API's output without naming one
- `--url` — A base URL for this API, if it differs from the provider's

#### `providers api rm`

Aliases: `del`, `delete`

Remove an API from a provider (a template's API is turned off)

```
lexi providers api rm <NAME> <API>
```

- `<NAME>`
- `<API>`

#### `providers upgrade`

Convert providers to the shipped templates, keeping your changes.

Shows what would change; --yes applies it (backing up providers-config.yaml). Values still at the old shipped defaults are dropped (the template supplies current ones); values you changed stay.

```
lexi providers upgrade [OPTIONS] [NAMES]...
```

- `<NAMES>` — Providers to upgrade (default: all that have a shipped template)
- `--template` — The template to use (default: the provider's name)
- `-y, --yes` — Apply the change (otherwise just show it)

#### `providers rename`

Rename a provider

```
lexi providers rename <OLD> <NEW>
```

- `<OLD>`
- `<NEW>`

#### `providers rm`

Aliases: `del`, `delete`

Remove a provider and its models, aliases and saved key

```
lexi providers rm <NAME>
```

- `<NAME>`

## `models`

Manage a provider's models

#### `models list`

Aliases: `ls`

List a provider's configured models

```
lexi models list [OPTIONS] <PROVIDER>
```

- `<PROVIDER>`
- `-r, --raw` — Print the raw configured-models.yaml
- `-a, --aliases` — With --raw: also print the raw model-aliases.yaml
- `-t, --table` — Render as a table
- `-d, --details` — Include every metadata field

#### `models hosted`

List the models a provider hosts (live call to its models endpoint)

```
lexi models hosted [OPTIONS] <PROVIDER>
```

- `<PROVIDER>`
- `-r, --raw` — Print the models as JSON
- `-t, --table` — Render as a table
- `--tag` — Only models with this tag (repeatable: all must match), e.g. out:image
- `--cached` — Use the last fetched listing instead of calling the provider
- `--schema` — Show how the listing is fetched instead of fetching it: the models endpoint and the catalog settings (paging, fields, tag and limit rules), and whether they come from the provider's template or providers-config.yaml
- `--key` — List what this named key's account sees (or write PROVIDER#KEY)

#### `models default`

Show a provider's default model for each kind, or set one.

A model becomes the default for its own kind — chat, image-generation, embedding, … (`models tags` shows a model's kind). Requests that don't name a model use the default for the kind of output they ask for.

```
lexi models default [OPTIONS] <PROVIDER> [MODEL]
```

- `<PROVIDER>`
- `<MODEL>` — The model to make the default for its kind
- `--kind` — Only this kind (chat, image-generation, embedding, …); with MODEL, the model must be of this kind
- `--clear` — Clear your default for --kind, so the provider's default applies

#### `models alias list`

Aliases: `ls`

List a provider's model aliases

```
lexi models alias list [OPTIONS] <PROVIDER>
```

- `<PROVIDER>`
- `-r, --raw` — Print the raw model-aliases.yaml

#### `models alias set`

Point an alias at a model

```
lexi models alias set <PROVIDER> <ALIAS> <MODEL>
```

- `<PROVIDER>`
- `<ALIAS>`
- `<MODEL>`

#### `models alias rm`

Aliases: `del`, `delete`

Remove an alias

```
lexi models alias rm <PROVIDER> <ALIAS>
```

- `<PROVIDER>`
- `<ALIAS>`

#### `models add`

Add a model (or update it if it exists)

```
lexi models add [OPTIONS] <PROVIDER> <MODEL>
```

- `<PROVIDER>`
- `<MODEL>`
- `--name` — Display name
- `--description`
- `--max_tokens`
- `--context_window`
- `--default` — Make this the provider's default model

#### `models set`

Update a model's metadata (or add it)

```
lexi models set [OPTIONS] <PROVIDER> <MODEL>
```

- `<PROVIDER>`
- `<MODEL>`
- `--name` — Display name
- `--description`
- `--max_tokens`
- `--context_window`
- `--default` — Make this the provider's default model

#### `models rm`

Aliases: `del`, `delete`

Remove a model

```
lexi models rm <PROVIDER> <MODEL>
```

- `<PROVIDER>`
- `<MODEL>`

#### `models tag`

Add or remove tags on a model id or glob: `+out:image`, `-in:image`.

Tags describe what a model takes, produces and supports; they decide which of the provider's APIs serves it. Your tags win over the provider's tag rules. See `lexi tags` for the vocabulary.

```
lexi models tag [OPTIONS] <PROVIDER> <MODEL> [OPS]...
```

- `<PROVIDER>`
- `<MODEL>` — A model id, or a glob such as "meta/*"
- `<OPS>` — Tag operations: `+tag` (or `tag`) adds, `-tag` removes
- `--clear` — Remove all of your tags on this model or glob

#### `models tags`

Show a model's effective tags, where each came from, and its API

```
lexi models tags <PROVIDER> <MODEL>
```

- `<PROVIDER>`
- `<MODEL>`

## `api`

Manage API definitions

#### `api list`

Aliases: `ls`

List API definitions (shipped and custom)

```
lexi api list [OPTIONS]
```

- `-r, --raw` — Print every definition as JSON

#### `api show`

Show an API definition

```
lexi api show [OPTIONS] <NAME>
```

- `<NAME>`
- `-r, --raw` — Print the definition as JSON

#### `api validate`

Validate an API definition (exit 1 if invalid)

```
lexi api validate <NAME>
```

- `<NAME>`

#### `api create`

Create a custom API definition (scaffold, or a copy of --from)

```
lexi api create [OPTIONS] <NAME>
```

- `<NAME>`
- `--from` — Copy this definition (shipped or custom)
- `--path` — Request path
- `--text-path` — Response text path (switches to simple text extraction)

#### `api edit`

Edit a custom API definition

```
lexi api edit [OPTIONS] <NAME>
```

- `<NAME>`
- `--path`
- `--text-path`
- `--set-meta` — Add response metadata: KEY:PATH. Repeatable

#### `api rm`

Aliases: `del`, `delete`

Remove a custom API definition

```
lexi api rm <NAME>
```

- `<NAME>`

#### `api preview`

Preview a definition: validation, CLI flags, tool presets, and a sample composed request body (always JSON)

```
lexi api preview [OPTIONS] [NAME]
```

- `<NAME>` — A definition by name (or use --file)
- `--file` — Preview a YAML file instead of a saved definition
- `--prompt`
- `--model`
- `--role`

#### `api save`

Save a YAML file as a custom definition (prints validation errors)

```
lexi api save <NAME> <FILE>
```

- `<NAME>`
- `<FILE>`

## Shortcuts (interactive shell)

| Shortcut | Description |
|---|---|
| `?` | Shortcut for `help`. |
| `!<command>` | Run a shell command. |
| `#<N>` | Re-run history entry N (`#-1` is the last). |
| `↑ / ↓` | Navigate command history. |
