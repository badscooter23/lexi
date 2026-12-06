# Release notes

Every release has a section here, newest first. The desktop app shows the
sections a user hasn't seen yet on its startup screen, so write for people who
use Lexi rather than for its developers. Changes merged since the last release
go under **Unreleased**; at release time that heading becomes the version
(`## 0.3.0 — YYYY-MM-DD`) and a new empty Unreleased section starts.

## Unreleased


### Coding agents
- **Lexi Code, a desktop app for coding agents (first version).** It sits beside the Lexi app; run it with `cd lexi-code && cargo tauri dev`. You give an agent a task, in a folder of its own or reading a folder of yours (Lexi asks once before agents work in a folder). Its steps show as it works: refusals are marked, and each step ticks off as it finishes. Then comes its answer, with any pictures or files it made, and Continue picks up the same conversation. Stop ends a run. Recent tasks are listed on the left. ⚙ Agents shows whether each agent is installed and signed in, with setup steps, and lets you change its model, settings and billing. Installers come later.
- **Give coding agents tasks: Claude Code and Codex.** `lexi agents run claude-code "Why does the build fail?" --folder .` hands the prompt to the coding agent you've installed. It works in your folder, reading it and running read-only commands, and its steps print as it goes, then its answer. Without `--folder` it works in an empty folder of its own, and the files it makes there (a chart, a script) come back with the answer. `lexi agents tasks continue "…"` picks up the same conversation, and `lexi agents tasks list|show|rm` manage your tasks.
- **Agents are configured on their own,** not as providers: `lexi agents list` shows whether each is installed and signed in. `lexi agents set claude-code --model opus --set effort=high` changes one, and `lexi agents add NAME --driver claude-code` adds another, all kept in `agents/agents.yaml`.
- **Billing:** each agent uses its own sign-in (your Claude subscription, ChatGPT) and never Lexi's keys, unless you tell it to bill one of them: `--billing anthropic#work` for the agent, or `--key` for one task. At most two agents run at once (`agents_parallel`).
- **Agents over ACP, including Gemini CLI and Antigravity.** Lexi also speaks the Agent Client Protocol, the standard editors use to drive coding agents. New agents use it: `gemini` (Gemini CLI), `agy` (Antigravity CLI), and `claude-code-acp` / `codex-acp` (Claude Code and Codex through their ACP adapters). Over ACP, Lexi answers each permission request as it comes. Reading is fine. Changing files is allowed only inside the task's own folder, never in a folder of yours. Commands are refused, and each refusal is listed with the reason. `lexi agents list` shows which are installed.
- **Agents that change your code, in a copy, and comparing agents.**
  - `lexi agents run codex "Make the upload retry work on Windows" --folder . --copy` has the agent work in its own copy of your project, a git worktree starting from your last commit. There it can change files and run your tests. You see each turn's changes, and `lexi agents tasks apply` puts them in your folder, uncommitted, refusing if they don't apply cleanly.
  - `lexi agents compare claude-code,codex "…" --folder . --copy --judge anthropic` gives the same task to several agents at once, each in its own copy, then has a model rank them blind on their answers and changes.
  - The first time agents work in a folder of yours, Lexi asks once (`--yes`, or `lexi agents trust PATH`).
  - Python: `lexi.agents.run(..., copy=True)`, `lexi.agents.apply()`, `lexi.agents.compare([...], ..., judge=...)`, `lexi.agents.trust(...)`.
- Python: `lexi.agents.run("claude-code", "…", folder=".")`, `lexi.agents.continue_task(…)`, `lexi.agents.list()`. See `docs/agent-abstraction.md`.
- **Efforts: a change in your repository, made by an agent, shipped as a pull request.** `lexi effort start "Retry uploads that time out" --yes` in a git repository of yours has an agent (Claude Code by default; `--agent codex`) make the change on its own branch, `lexi/<effort>/<agent>`, in a worktree kept in the repository's `.git/lexi/`. Your working copy and branches aren't touched. Each turn is a commit there, and the agent is told not to push. `lexi effort continue "Add a test"` gives it more to do. `lexi effort ship` shows what it would push and asks. Then it pushes the work as one commit by you, with the agent as co-author (`--keep-commits` keeps its commits), and opens the pull request with GitHub's CLI (`gh`). Shipping again, after review, adds a commit to the same pull request; it never force-pushes. `lexi effort close` removes the worktree and Lexi's branches; `effort list`, `show` and `rm` manage efforts. Python: `lexi.efforts`. Over ACP, an agent's `git push` or `gh pr create` is now refused, even in a copy: only Lexi pushes. See `docs/efforts-design.md`.
- **Efforts with several agents competing.** `lexi effort start "…" --compete claude-code,codex` has each agent make the change at once, each on its own branch and worktree.
  - `lexi effort check` runs your project's check in each attempt (your tests or build): `.lexi.yaml`'s `check:`, a command you give once (`--command "cargo test"`), or one found from your files after you say yes. It also says whether each attempt still merges cleanly.
  - `lexi effort judge --judge anthropic` has a model rank the attempts blind, from their changes, last messages and checks.
  - `lexi effort pick codex` chooses one, and `ship` makes it the pull request. The pull request's description says which agents competed, how their checks went, and the judge's scores.
  - **Review rounds:** after a review, `lexi effort round` reads the pull request's new review comments (with `gh`) and has the picked agent address them; `--compete` has every agent try again from the result, each on a new branch. `ship` adds the round to the same pull request.
  - Python: `lexi.efforts.start(..., compete=[...])`, `check`, `judge`, `pick`, `next_round`.
- **Agents review each other, and a synthesis.**
  - `lexi effort review` has each competing agent read the others' work, only reading, and say what each does well, what's wrong or risky, and what it would take. The judge reads the reviews too.
  - `lexi effort synthesize` starts a new attempt from the best one, the judge's pick or `--from AGENT`. Its agent (`--by AGENT`) gets the others' changes, the reviews and the judge's notes, and folds in what's better without regressions. The synthesis is an attempt like the others: check it, judge it, `lexi effort pick synth`.
  - Combined the attempts yourself? `lexi effort pick --branch mine` ships your branch; Lexi never changes or deletes it.
  - Python: `lexi.efforts.review`, `synthesize`, `pick(branch=…)`.
- **Lexi sizes a change first.** `lexi effort start "…"` without `--agent` or `--compete` now has an agent read the code it would touch, only reading, with a short turn limit. It recommends a shape, with its reasons, the areas and risks, and a rough cost from what runs in this repository have cost:
  - **Solo** (one agent);
  - **Solo + review** (one agent, and another reviews it);
  - **Compete** (two agents, then a judge or a synthesis).

  `--yes` takes the recommendation. Otherwise you're asked, or `lexi effort implement` takes it later, and `--solo`, `--review-by AGENT` or `--compete A,B` choose another. `--no-triage` skips the sizing.
  - **Solo + review:** `--review-by codex` has a second agent review the attempt (`lexi effort review`), and `lexi effort review --address` has the attempt's agent act on the review. Competing agents can act on each other's reviews the same way.
  - **Costs and a budget:** `lexi effort budget` shows what an effort has cost so far, from the agents' own reports (Codex reports none). `lexi effort budget 5` (or `start --budget 5`) refuses a step that would go past it until you raise it.
  - Python: `lexi.efforts.start(..., triage=True, review_by=…, budget=…)`, `triage`, `shape`, `budget`, `review(address=True)`.
- **Design a change with the agents before anyone writes code.** `lexi effort design "How should errors be reported?"` adds your message to a design discussion. Each agent in turn reads the code and the doc so far, without changing anything, and replies: proposing, questioning, answering. Each sees the replies before its own. Then an editor agent (`--editor`, else the first one) folds the discussion into the design doc, `docs/design/<effort>.md` (`design_dir` in `.lexi.yaml` changes the folder), committed on the effort's own design branch.
  - Discuss as long as you like. `--show` prints the doc, and `--approve` approves it: then `lexi effort implement` starts every attempt from it, each agent is told to follow it, and the pull request carries it.
  - When triage says a change needs a design, `lexi effort start … --yes` starts the discussion instead of the implementation.
  - Python: `lexi.efforts.design(…)`, `approve_design()`.
- **Efforts in Lexi Code.** **Open…** a git repository of yours: it's listed with its efforts, and you're asked once whether agents may work in it. Start an effort with a goal, and either let an agent size it first or choose one agent, one and a reviewer, or several competing. Then:
  - follow the attempts live, side by side, with each one's answer, what it changed, its check and its cost;
  - Continue any of them, Pick one, set a budget;
  - **Prepare the pull request** shows exactly what would be pushed, with an editable title and description; **Push and open PR** asks before it pushes.

- **The whole effort in Lexi Code.**
  - **Design:** when a change needs one, the agents discuss it with you, beside the doc the editor writes. **Approve** it, and the attempts start from it.
  - **Compare:** **Check** runs your project's check in each attempt; you see the command first, and a detected one is yours to correct. **Cross-review** has the agents review each other, or a reviewer review a single attempt, and each can then address its review. **Judge** ranks the attempts with scores and reasons.
  - **Changes** shows any attempt's diff, file by file, against the base or against another attempt.
  - **Converge:** Pick one, **Synthesize** (from which attempt, by which agent), or **Use my branch…**. **Open** opens an attempt's worktree in your editor (`code_editor` in config.json; VS Code by default).
  - After shipping, **Start round 2** sends the pull request's new review comments and your prompt to the result's agent, or has the agents compete again.
- **Tasks that change a copy of your folder, in Lexi Code:** **Changes** (the whole task or one turn, file by file), **Apply…** (lists the files first; nothing is committed), and **Open** / **Reveal** for its copy.
- **Lexi Code settings and themes.** **Settings** covers how many agents run at once, how many tasks are kept, how much of each attempt a judge reads, the check's time limit and your editor. It also lists the folders agents may work in, each with **Remove**. Themes are the Lexi app's own (`themes.json`), and choosing one in either app changes both. The check's time limit can also be set with `lexi config set effort_check_timeout 600`.
- **Lexi Code installers.** Each release now builds Lexi Code's installers next to the Lexi app's (macOS, Windows, Linux).
- **Lexi Code from the Lexi app.** The Lexi app's header has a **Lexi Code** button. It opens Lexi Code when it's installed; otherwise it says what Lexi Code is and where to get it.
- **Find a repository to open in Lexi Code.** **Open…** now has a folder browser (Home, Up, hidden folders) that marks which folders are git repositories, and lists the repositories it finds in the usual places: your home folder, `~/src`, `~/code`, `~/projects`, `~/Developer` and the like, one level into an organisation's folder. Click one to choose it; double-click to open it.
- **Lexi Code shares the Lexi app's dialogs, message area and hover help.** Click its message at the top right for the recent ones, and a button's hover help has a **>_** with its `lexi` command, ready to copy (hold ⌥ to see it at once). A link in an agent's answer now opens in your browser instead of taking over the window.
- **Diffs from the command line:** `lexi effort diff codex --against claude-code` and `lexi agents tasks diff --turn 2` print the patch; with `--json`, each file's path, status, line counts and patch. Python: `lexi.efforts.diff(...)`, `lexi.agents.diff(...)`.
### Conversations
- **Send a conversation, not just one prompt.** `lexi respond anthropic "Name a colour." --thread thread.yaml` sends the earlier turns in the file (a system prompt and user and assistant messages, JSON or YAML) with your new message, each provider getting it in its API's own shape. Python: `lexi.respond("openai", "And now?", messages=[…], system="Be brief.")`. This is the groundwork for chat sessions, coming to the desktop's Chat tab.
- **Chat sessions, from the command line and Python.** `lexi session new --with anthropic --with openai` starts a conversation with several models; `lexi session send "…"` sends each message to all of them at once, printing each reply as it finishes with its time to the first token, total time, tokens and tokens per second. Everyone sees the same conversation; `lexi session continue --turn 1 --with p2` chooses which reply carries on. `session list`, `show`, `edit` and `rm` manage them; Python: `lexi.sessions`. Sessions are kept in your Lexi home, without your keys.
- **A judge, and one answer from all of them.** Pick a judge model for a session and it ranks a turn's replies, saying why and scoring each 1–10; it reads them under shuffled letters, without the models' names. A synthesizer (the judge, unless you pick another) writes one answer from the replies, keeping what's right in each and noting where they disagree. Run either after every turn, or on any turn when you ask: `lexi session judge`, `lexi session synthesize`, `--auto-judge`, `--auto-synthesize` (Python: `lexi.sessions.judge()`, `synthesize()`). The conversation continues from the reply you chose, else the synthesis, else the judge's pick. A session can keep only that reply (`--keep carried`): the others' text is dropped, their stats stay. The judge's and synthesizer's instructions can be changed: put your own in `session-templates/judge.md` or `synthesize.md` in your Lexi home.
- **Web search in sessions.** Switch on **🔎 Web search** for a session and every participant searches the web where its API can (OpenAI's Responses API and Anthropic); each reply lists the sources it cited, and shows "🔍 searching the web" while it looks. A participant's ⚙ can turn it on or off for that participant alone. A provider whose API has no web search (NVIDIA's) answers without it and says so. Providers charge per search. CLI: `session new|edit --tool web_search`, `session edit --participant-tools p2:none`; Python: `tools=`, `participant_tools=`. The judge and synthesizer see each answer's sources.
- **Images in sessions.** An image model can join a session (`lexi session new --with openai:gpt-image-2.5-flare`, or pick one in the Chat tab), and so can a chat model that draws (its ⚙ **Makes images too**, OpenAI's Responses API). Its images show in its reply; click one to see it larger. When the conversation carries an image reply on, the models that take images see the image in the next turn, and the others a note of what it showed. The judge and synthesizer see the images too, and need a model that takes them.
- **When a conversation gets long.** Before a model's context window fills up (80%), the Chat tab says so — "This session is near claude-x's limit: about 165k of 200k tokens" — and offers to **compress** it (a model summarizes the oldest turns, and the summary is sent instead of them), **prune** it (leave the oldest turns out), start a **new session from a summary**, or continue anyway. The button beside the session's title shows how much of each model's window the conversation uses, at any time. Lexi never trims a conversation on its own. CLI: `session usage`, `session compress`, `session prune`, `session new --from ID` (`session send` warns); Python: `lexi.sessions.usage()`, `compress()`, `prune()`, `new_from()`. A model whose window Lexi doesn't know can be given one: `limits: {context_window: 200000}` in its `configured-models.yaml`.
- **Keeping sessions tidy.** Starting a session keeps the last 100 you've used, within 1 GB of disk space, and removes the oldest past either limit; it says which. **Pin** a session (📌 in the Chat tab's list, or `lexi session pin`) and it's kept until you delete it, without counting toward the 100. Each session in the list shows its size, and a line under the list shows how many you have and the space they use against the limits ("10 of 100 sessions (10%) · 34 MB of 1.0 GB (3.4%)"); click it, or use the Configure tab's new **Chat sessions** page, to change the limits (0 is none). Past 80% of either limit the list offers its tools: sort by size, **Select** several to delete, and **Clean up…**, which deletes the unpinned sessions you haven't used for some days, saying first how many and how much space. CLI: `session list --sort size`, `session pin`, `session unpin`, `session rm ID ID…`, `session rm --older-than 30d --dry-run`, `session limits --keep 50 --max-size 2GB --keep-threshold 90 --size-threshold 90` (alone, it shows them and how close you are); Python: `lexi.sessions.limits()`, `pin()`, `remove(*ids, older_than="30d")`.
- Sessions started or used in the same second now list in the right order.
- The Configure tab is split into pages, **Appearance**, **Requests**, **Chat sessions** and **Lexi CLI**, so each fits without scrolling; it reopens on the page you used last.
- **Anthropic web search** is a tool preset now: `lexi respond anthropic "…" --tool web_search --cite`.
- Streamed replies from Anthropic now report their token counts too.

### Prompts and options
- **One set of options for every provider.** `--max-tokens`, `--temperature`, `--top-p`, `--stop`, `--seed`, `--reasoning` (`none`, `low`, `medium`, `high`) and `--system` work with every provider, and each is sent as the field that provider's API calls it: a token cap is `max_tokens` for Anthropic and `max_output_tokens` for OpenAI, `--system` is Anthropic's `system`, OpenAI's `instructions` or a first system message. A provider whose API has no such setting ignores it (`respond -v` says which); a saved prompt's temperature and top-p aren't sent to Anthropic, whose current models refuse them. Python: `lexi.respond(…, options={"max_output_tokens": 500, "reasoning": "high"})`.
- **See what an option means for a provider.** `lexi options list` shows the options and the field each API uses; `lexi options show anthropic` shows, for that provider's model, the field, its default and its range, and `lexi options show --api messages` shows the same for an API on its own. Python: `lexi.options.list()`, `lexi.options.show()`.
- **Saved prompts keep their options, and they now reach OpenAI.** A saved prompt's token cap used to be ignored by OpenAI's default API, whose field has a different name. Options saved with a prompt (`lexi prompts set review "…" --max-tokens 800 --reasoning low`, or the Prompts tab) now apply on every provider. A provider's own setting can be saved too, used only by that API: `--set by_api.responses.store=false` (OpenAI: don't keep the response on OpenAI's servers).
- **No more 256-token default.** New prompts no longer get `max_tokens: 256` and `temperature: 0.7`: each provider's own defaults apply until you set an option. Prompts saved by earlier versions keep only their text, since their `max_tokens`, `temperature` and `role` were nearly always those defaults. To keep a cap, set it again: `lexi prompts set NAME --max-tokens 256`.
- A value outside an API's range (a temperature above OpenAI's 2, say) is refused for that provider, with the range. A saved prompt's token cap above a model's limit is lowered to the limit, as before.
- In the desktop app, the Prompts tab's fields are now **Max output tokens**, **Temperature**, **Reasoning** and **System instructions**.

### API keys
- **"No credit" said plainly.** When a provider refuses a request because the key's account has no credit or quota left (Anthropic's "credit balance is too low", OpenAI's `insufficient_quota`), Lexi says which key and what to do — "anthropic#work: the account for this key has no credit left. Add credit in Anthropic's Plans & Billing…" — and the key list marks that key **No credit** until it's tested again. A key's passed test now reads **Key accepted**: the test lists the provider's models, which is free, so it shows the key is valid but not that the account can pay.
- **On macOS, saved keys go in your Keychain.** A key you save (with the Setup Wizard or `lexi providers api-key set`) is kept in the macOS Keychain, encrypted with your login, instead of a plain file. There's no password prompt: Lexi saves it through Apple's own `security` tool. Keys you saved before are moved into the Keychain the first time the new version runs (it tells you once). If the Keychain is locked, as it is over SSH, Lexi says how to unlock it. To keep saved keys in files instead, run `lexi config set key_store file`.
- **On Windows and Linux, saved keys go in the system's key store too:** Windows Credential Manager, or your desktop keyring on Linux (GNOME Keyring or KWallet), encrypted with your login. Keys saved before are moved in the same way. A Linux machine without a desktop keyring (a server, a container) keeps using the file.
- **Going back to 0.3.0** after this release won't find keys that were moved into the key store. Run `lexi providers api-key show <provider> --reveal` first, or save the key again in the older version.
- **Keys from a password manager.** A provider's `api_key` can list a command that prints the key, such as 1Password's `op read op://Private/OpenAI/credential`, `sops -d` or `age -d`. It runs only when a request needs the key (listing providers or opening the app doesn't set off a Touch ID prompt), and once per command or Python session.
- **Change where a key is looked for from the command line.** `lexi providers api-key source list`, `add` and `rm` (Python: `lexi.providers.key_sources`, `add_key_source`, `remove_key_source`) list the places in order, add an environment variable, a file, a command or the saved key's place, and take them out.
- **Saving a key no longer edits providers-config.yaml.** The key Lexi saves is always looked in after the places you list (put `saved` in the list to look in it earlier), and saving never writes to a file you listed. Your config is tidied once: Lexi's own key file comes out of the list, and the same key keeps being used.
- **Show Key / Hide Key.** In the desktop app's key panel, the button now says what a click does, and a label under the key says whether it's redacted or shown in clear text.

- **Several keys per provider, each with a name.** One per project or per account, each with its own usage and billing. Save one with `lexi providers api-key set openai#work` (a new name adds the key), and use it with `lexi respond openai#work "…"` or `--key work` (Python: `key="work"`).
  - `lexi providers keys list|add|rename|rm|default` manage them. The default key (★) is the one a request that names no key uses: the only key, or the one you choose. Any key can be renamed or removed, the default and the only one included.
  - Background jobs and uploaded files belong to the account that made them, so check or attach them with the same key.
- **The provider's environment variable wins when it's set.** `$OPENAI_API_KEY` (and `$ANTHROPIC_API_KEY`, `$NVIDIA_API_KEY`) isn't one of the provider's keys any more: it's a key for this shell or script, with nothing stored. When it's set, a request that names no key uses it ahead of the default key. Before, a saved key came first. A request that names a key still uses that key.
- **Commands that change a key must name it.** `lexi providers api-key set`, `remove` and `source add|rm` need the key, e.g. `openai#work`, and say which keys there are when you leave it out. `lexi providers api-key set openai` from earlier versions now asks you to name the key. `api-key show`, `source list` and `providers status` cover every key when you name none, and `providers status` says what a request that names no key would use.
- **Keys from before names keep working.** A key you saved with 0.3.0 or earlier has no name: it stays where it is, is the default while it's the only key, and you write it with nothing after the `#` (`openai#`). Rename it whenever you like: `lexi providers keys rename openai# personal`.
- **No more separate keys for one API or model.** A key covers every API of the provider (chat, images, embeddings). An API's or a model's own key, if you had one, becomes one of the provider's named keys (`#image-generations`), used when a request names it. Lexi says so once. `--api` is gone from the key commands, and `providers add --api-key` now takes `--key-name`.
- Lexi 0.3.0 ignores named keys and reads only a key saved before names existed.

### Desktop app
- **Each app has its own icon.** Both keep Lexi: the Lexi app's icon adds a chat-bubble badge, for providers, APIs and chat, and Lexi Code's adds a `</>` badge, for coding agents.
- **A new Chat tab: conversations with several models at once.** Each message goes to every participant, and their replies come back in tabs under it, filling in as they arrive, each with its time to the first token, total time, tokens and tokens per second. Every participant sees the same conversation: its own earlier replies, or the one you pick with **Continue with this**. Sessions are kept: the list on the left (newest first) reopens any of them, and you can rename or delete them. Add or remove participants with the chips above the conversation (⚙ holds each one's settings, in its API's own field names), and set a system prompt for the session. A divider shares the room between the list and the conversation.
- **Judge and synthesize in the Chat tab.** Above the message box: pick the judge and the synthesizer, switch on Auto-judge and Auto-synthesize, and choose whether to keep every reply or only the carried one. Each turn has **Judge** and **Synthesize** buttons; the verdict shows under the replies (★ the best, each with its score and reason), and the synthesis appears as its own tab, filling in as it's written. ↪ marks the reply the conversation continues from.
- **The old Chat tab is now Text:** one prompt, text answers from several providers side by side, as before. Images is unchanged.
- **A new Prompts tab.** Your prompts are a list on the left: each row shows the name (★ for the active one), a line of the text and its options in short (`800 tok`, `reasoning low`, `system`, …; hover for all of them), with buttons to edit, load it into Chat, make it active and delete. The pane on the right shows the prompt you pick: its name, its text, and only the options it has, common ones and settings for one API alike. Change any of them there, or click **+** to add another; **Save** appears once something has changed (⌘S works too), with **Discard** beside it. **+ New Prompt** is at the top of that pane. Drag the divider between the panes to share the room; the split is remembered. Changing a prompt's name renames it, and Lexi asks before dropping unsaved changes.
- **Dragging works.** Drag a tab to reorder the tabs, and drag a provider chip in Chat or Images to reorder the providers (their responses and results follow). Both are remembered. A click is still a click: a drag starts once the pointer moves.
- **Plainer names for where keys are kept:** messages and screens now say "macOS Keychain", "Windows Credential Manager" and "desktop keyring" (no "the" or "your").
- **The environment variable in the key list.** When `$OPENAI_API_KEY` (or the provider's own) is set, it's the first row of API Keys, marked **▶ Used**: a request that names no key uses it, ahead of the ★ default, whose badge says "(after $OPENAI_API_KEY)". You can show, copy and test it there like a key; it has no default, edit or delete, since Lexi doesn't own it.
- **Key and provider status say how far you've got.** A key is **Found** (Lexi can read it), **Tested ✓** (the provider accepted it), **Rejected** (it refused it) or **Failed** (the test got no answer), with when; a test is remembered until the key changes, and `lexi providers keys list` shows it too. On the Providers tab, a provider is **Verified** (one of its keys passed a test), **Ready** (set up: a request that names no key has a key, and the provider has its URL and a default model), or **Not ready** with what's needed, such as "Add an API key" or "Choose a default key".
- **The message area keeps up.** Switching tabs clears it (the recent-messages list, on click, keeps everything), reloads Lexi does on its own no longer cover what you just did with "Loaded 12 saved prompts", and each new message flashes as it arrives, so a repeated one is seen to be new. Clearing the Images results now says so too.
- **Hide and reorder the tabs.** Right-click a tab to hide it or move it, or drag it to a new place; **+** at the end of the tabs shows a hidden one again (its hover help lists them). Lexi remembers your layout. The APIs tab (API definitions, for adding a provider Lexi doesn't ship) is hidden until you show it. Each tab's hover help says what it's for.
- **One tab per key.** On the Providers tab, API Key Management has a tab for each of a provider's keys, labelled the way you write them after the provider: `#work`, and `#` for a key saved before keys had names. ★ marks the default. **+ Add Key** adds a key with a name (and saves it, if you paste it); every key can be renamed, deleted, or made the default. Above the tabs, the panel says whether the provider's variable (`$OPENAI_API_KEY`) is set, which wins for a request that names no key.
- **Edit where a key is looked for.** Each key lists the places Lexi looks for it, in order. **Add Source…** adds an environment variable, a file or a command (a password manager, say), first or last, and **Remove** takes one out of the list. Nothing is deleted from it.
- **A list of keys.** On the Providers tab, API Keys lists a provider's keys, written the way you write them after the provider (`#work`, and `#` for a key saved before keys had names), with each key's value (redacted, or in clear text with the eye), where it comes from and ★ on the default. Each row has icon buttons, each with hover help: show / hide, copy (to the clipboard, without showing it), make default, test, edit and delete. **Edit…** opens a pop-up for the key's value (show, test, or paste a new one), its name and where Lexi looks for it; **+ Add Key** opens one for a new key's name and value. Above the list, the panel says whether the provider's variable (`$OPENAI_API_KEY`) is set, which wins for a request that names no key.
- **Edit where a key is looked for.** In a key's **Edit…** pop-up, Lexi lists the places it looks, in order. **Add Source…** adds an environment variable, a file or a command (a password manager, say), first or last, and **Remove** takes one out of the list. Nothing is deleted from it.
- **Choose who Chat and Images send to.** Instead of a column for every provider and key, each tab has your picks: chips such as `openai#work · gpt-4o`. **+** adds one — a provider, and optionally a key and a model if you don't want its defaults — so the same provider can go side by side with two keys or two models. Click a chip to leave it out for now, × to remove it. Your picks are remembered between tabs and runs, and checked whenever the tab opens: one whose provider, key or model is gone, or that isn't ready, is marked with why and isn't sent. The **>_** help writes the same `openai#work`.
- **The Setup Wizard names the key it saves,** filled in with the provider's default key (or empty for a new provider). Its "use the environment variable" choice explains the variable and saves nothing.
- **Opened from Finder?** Apps opened from Finder or the Dock don't see variables set in `~/.zshrc`. When the provider's variable isn't set and Lexi was opened from Finder, the key panel and the Setup Wizard say so and suggest saving a key instead.

### Models
- **See how a provider's model list is fetched.** `lexi models hosted <provider> --schema` (Python: `lexi.models.hosted_schema`) shows the address Lexi asks and the catalog settings it uses: paging, the fields shown, and the rules that turn the listing into tags and limits. It also says whether they come from the provider's template or your providers-config.yaml. Nothing is fetched.

### Fixes
- Python: `lexi.respond()` and `lexi.stream()` mixed up `key=`, `options=`, `messages=` and `system=` (each went to another's place): `key="work"` failed, and `options=` were taken as the conversation. Each now goes where it should.
- **Images from the CLI tab go to your images folder.** `respond --output image` and `generate` typed in the app's CLI tab used to save into whatever folder the app was started from (for an app opened from Finder, the top of the disk); now they save to the images folder (Configure → Images, default `~/Pictures/Lexi`). A relative `--out` is inside that folder, and `--out ~/Desktop` is your Desktop. The `lexi` command in a terminal still saves to the current folder.

## 0.3.0 — 2026-11-25

Lexi 0.3.0 brings an Images tab and a CLI tab to the desktop app, shows the command behind every button, keeps your API keys in files only you can read, and gives each provider a default model for each kind.

### Desktop app
- **Startup screen.** When Lexi opens, it checks which providers have API keys. It shows a welcome screen the first time you run a new version (with these notes), or when no provider has a key yet.
- **Setup wizard.** For each provider, the wizard explains how to get a key and saves it for you. It can also test the key.
- **Images tab.** Generate images from several providers at once. Each provider has its own model and settings, and images are saved to a folder you choose.
- **CLI tab.** Run `lexi` commands right in the app, just as in a terminal: output appears as it's written, ↑ / ↓ go through your command history (shared with the terminal), and Ctrl-C or Stop cancels a long command. Paste commands from a tooltip's **>_** panel (several at once run in order), or click its **▶ CLI** to put one in the prompt, ready to run. A command that needs your API key asks for it in a hidden field; the key never appears on screen or in the history.
- **See the command for any action.** Hover over a button and click **>_** in its help (or hold ⌥ while hovering) to see the `lexi` command and the Python that do the same thing, filled in with what's on screen, with a Copy button for each. Chat and Images show one command per ticked provider. This replaces the old "Show CLI Commands" panel.
- **Stop really stops.** In Chat, Stop cancels the requests still waiting (a provider that never answers no longer leaves Chat stuck), and each provider's answer shows as soon as it arrives instead of waiting for the slowest.
- **Chat's model lists stay current.** Models you add or remove on the Models tab show up in Chat's pickers when you go back to it.
- **Chat and Images list only the right models.** Chat lists only chat models, and Images lists only image models. Providers with no suitable model are hidden.
- **Prompt editing.** Chat and Images share one way of handling prompts:
  - *Load* lights up when you pick a saved prompt.
  - *Save* lights up when you change the text.
  - If you switch prompts with unsaved changes, Lexi asks whether to save them.
- **Messages.** Every action reports what it did in the message area at the top right. Click it to see recent messages.
- **Themes.** The new themes are System (it follows your macOS accent colour and Light/Dark setting), NVIDIA Dark and NVIDIA Light. Your choice is remembered, and every theme's colours can be edited in `~/.lexi-cli/themes.json`.
- **Models tab.** Tables can be sorted and filtered, edits open in dialogs, and every control has hover help.
- **New Lexi logo** for the app icon and the header.


### API keys
- **You choose where each key comes from.** A provider's `api_key` in providers-config.yaml is now a list of places tried in order: an environment variable or a file at any path. Only a missing key moves on to the next place; a file that can't be read stops with an error instead of quietly using a different key. The API Key panel shows each place and which one is in use.
- **Saved keys stay in a file only you can read.** A key you save goes in the provider's key file in `~/.lexi-cli`, never in providers-config.yaml, and the config lists where it is. A key file saved by an earlier version keeps working. The CLI and Python library read the same places.
- **A key per API or model.** An API (say, OpenAI's image generation) or a model can have its own `api_key`, for example to bill images to a different project.

### Models and requests (CLI, Python and the app)
- **A default model for each kind.** Each provider can have its own default for chat, for images and for embeddings. On the Models tab, ☆ makes a model the default for its kind (an image model becomes the default image model; chat keeps its own), and ★ on a default you chose clears it, so the provider's default applies again. Chat's and Images' model pickers show which default they'll use. From the command line: `lexi models default openai gpt-image-2` sets the image default; `lexi models default openai` lists them all; `--clear --kind image-generation` clears one. In Python: `lexi.models.default`, `set_default` and `clear_default`.
- **A time limit for slow providers.** Lexi gives up on a provider that hasn't answered within 5 minutes and says so, instead of waiting forever. When streaming, the limit is on silence, so a long answer that keeps coming is never cut off. Change it on the Configure tab (Requests), or with `lexi config set request_timeout <seconds>` (0 = no limit).
- **A time limit for one request.** `lexi respond`, `generate` and `embed` take `--timeout SECS` (Python: `timeout=`), which sets that request's own time limit instead of the saved `request_timeout`, for example more time for a slow reasoning model or a quick check that a provider answers at all. 0 means no limit.

### Fixes
- **Chat shows formatted answers.** Headings, lists, tables, code blocks and links now display formatted instead of as plain Markdown text (the formatting libraries had been left out of the app). Links in answers open in your browser.
- The **Show CLI Commands** panel at the bottom of the app is gone. It had shown nothing since the app stopped running the CLI behind the scenes.
- The Providers tab's API key panel can save, show and remove keys again.
- The Providers tab's **Show** button opens `providers-config.yaml` again.
- A provider whose key comes from an unset environment variable no longer shows as having a key.

## 0.2.0 — 2026-11-16

Lexi 0.2.0 has three headline changes: one Rust CLI, a full Python library, and providers that offer several kinds of model.

### One CLI, in Rust
- `lexi` is now a single native binary with the full command set: prompts, providers, models, aliases, API definitions, config, the interactive shell and history. The Python CLI is gone.
- Every command has `--json`, a stable machine interface.
- Background jobs can be detached and checked later: start one with `respond --background --detach`, then use `jobs status` or `jobs wait`.
- First run fills in missing defaults and never overwrites your files.

### One `respond` for text, images, or both
- `respond` works for text, for images (`--output image`) and for both together (an image tool).
- Images are saved as `<prompt-words>-<n>.png` and never overwrite a file.
- `generate` is a shortcut for `respond --output image`.
- The new `embed` command creates embeddings (OpenAI, NVIDIA).

### Providers with several APIs, and model tags
- A provider can offer several APIs. OpenAI ships with chat, images and embeddings.
- **Tags** describe what each model accepts, produces and supports, and decide which API serves it.
- `lexi models hosted` lists and filters what a provider serves. Listed models work without configuring them.
- Requests are checked before they're sent: image input, token limits, and a warning for deprecated models.
- Provider templates ship with Lexi, so updates reach existing installs. `lexi providers upgrade` moves an older config onto them.

### Python library
- `import lexi` now covers sending, streaming, background jobs, images, embeddings, uploads and config management.
- It shares `~/.lexi-cli` with the CLI.

### Desktop
- The Models tab shows each model's kind, API and tags.

## 0.1.0 — 2026-11-15

- First release: the Python wheel and the desktop app installers.
