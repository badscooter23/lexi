# Lexi Surface Matrix

Every user-facing operation lives once, in `lexi-host`, and is exposed on each
surface (see [cli-consolidation-plan.md](cli-consolidation-plan.md) §3). This
file is the checklist — and it is **checked by CI**
(`lexi-cli-rs/tests/surface_matrix.rs`):

- every top-level `pub fn` in `lexi-host/src/*.rs` must appear below, either in an
  **Operations** row or under **Internal**;
- every name listed must exist in `lexi-host`;
- every **CLI** cell must be one or more real `lexi` command paths (comma-separated,
  in backticks), or `planned (Cn)` for a consolidation slice not yet landed;
- every `lexi` command must appear in an Operations row or under **CLI-only**;
- every **Python API** cell must name one or more real functions of the `lexi`
  wheel (`lexi.respond`, `lexi.models.list`, … — defined in
  `lexi-python/python/lexi/`), and every public function there must appear in a cell.

Cells: `—` = not exposed on that surface. **GUI** names the desktop tab (tracked,
not enforced). The wheel's engine functions (`lexi.compose_request_body`, …) wrap
`lexi-core`, not `lexi-host`, so they aren't listed here.

## Operations

| Operation | lexi-host | CLI | Python API | GUI |
|---|---|---|---|---|
| Send a saved / inline prompt with full options (model aliases, schema flags, presets, `--set`, params) | `prepare_chat`, `run_chat`, `compose_chat_body`, `resolve_prompt` | `respond` | `lexi.respond`, `lexi.prepare` | — |
| Send a prompt (buffered) | `respond_text`, `respond_with_effective` | `respond` | `lexi.respond` | Chat |
| Send a prompt (streaming) | `respond_stream_text`, `respond_stream_with_effective` | `respond` | `lexi.stream` | Chat |
| Send a prompt (background job) | `respond_background_text`, `respond_background_with_effective` | `respond` | `lexi.respond` | — |
| Detached background jobs: submit, check, wait | `submit_chat`, `operation_status`, `wait_operation` | `respond`, `jobs status`, `jobs wait` | `lexi.submit`, `lexi.jobs.status`, `lexi.jobs.wait` | — |
| Attach images to a prompt | `resolve_image`, `resolve_images` | `respond` | `lexi.respond` | — |
| Generate images / save a response's artifacts to disk | `generate_images_text`, `generate_images_with_effective`, `save_artifacts` | `respond`, `generate` | `lexi.respond`, `lexi.generate` | — |
| Embed texts as vectors | `embed` | `embed` | `lexi.embed` | — |
| A time limit for one request, over request_timeout (CLI --timeout SECS, Python timeout=) | `with_request_timeout` | `respond`, `generate`, `embed` | `lexi.respond`, `lexi.stream`, `lexi.generate`, `lexi.embed` | — |
| Upload a file | `upload_file`, `upload_file_with_effective` | `upload` | `lexi.upload` | — |
| List providers | `provider_names`, `list_providers`, `load_providers`, `api_key_source`, `provider_summaries` | `providers list` | `lexi.providers.list` | Providers |
| Add / rename / remove a provider | `add_provider`, `rename_provider`, `remove_provider`, `create_provider` | `providers add`, `providers rename`, `providers rm` | `lexi.providers.add`, `lexi.providers.rename`, `lexi.providers.remove` | — |
| Upgrade a provider to its shipped template | `upgrade_provider` | `providers upgrade` | `lexi.providers.upgrade` | — |
| List / add / remove a provider's APIs (bindings) | `provider_apis`, `add_provider_api`, `remove_provider_api` | `providers api list`, `providers api add`, `providers api rm` | `lexi.providers.apis`, `lexi.providers.add_api`, `lexi.providers.remove_api` | — |
| Store / show / remove an API key | `set_api_key`, `remove_api_key`, `api_key_info` | `providers api-key set`, `providers api-key show`, `providers api-key remove` | `lexi.providers.set_key`, `lexi.providers.show_key`, `lexi.providers.remove_key` | Providers (API Key Management, Setup Wizard) |
| List / add / remove where a key is looked for | `key_source_list`, `add_key_source`, `remove_key_source` | `providers api-key source list`, `providers api-key source add`, `providers api-key source rm` | `lexi.providers.key_sources`, `lexi.providers.add_key_source`, `lexi.providers.remove_key_source` | — |
| Check an API key (one, or every key and the variable) | `check_api_key`, `check_provider_keys` | `providers status` | `lexi.providers.status` | Providers |
| List / add / rename / remove a provider's named keys (other accounts'), choose the default | `key_names`, `add_named_key`, `rename_named_key`, `remove_named_key`, `set_default_key` | `providers keys list`, `providers keys add`, `providers keys rename`, `providers keys rm`, `providers keys default` | `lexi.providers.keys`, `lexi.providers.add_key`, `lexi.providers.rename_key`, `lexi.providers.delete_key`, `lexi.providers.set_default_key` | — |
| Use a named key for a request (`--key KEY`, `PROVIDER#KEY`, Python `key=`) | `with_key`, `with_key_sync`, `split_key_arg` | `respond`, `generate`, `embed`, `upload`, `models hosted`, `providers status`, `jobs status`, `jobs wait` | `lexi.respond`, `lexi.stream`, `lexi.submit`, `lexi.prepare`, `lexi.embed`, `lexi.upload`, `lexi.models.hosted`, `lexi.providers.status`, `lexi.jobs.status`, `lexi.jobs.wait` | — |
| List configured models | `load_models`, `model_summaries` | `models list` | `lexi.models.list` | Models |
| List hosted models (the catalog; classified, filterable by tag, cached) | `fetch_hosted_models`, `fetch_hosted_models_with`, `hosted_summaries`, `cached_catalog` | `models hosted` | `lexi.models.hosted` | Models |
| Show how hosted models are fetched (endpoint, catalog settings and where they come from) | `hosted_schema` | `models hosted` | `lexi.models.hosted_schema` | — |
| Get / set / clear the default model for each kind | `defaults`, `default_models`, `set_default`, `clear_default` | `models default` | `lexi.models.default`, `lexi.models.set_default`, `lexi.models.clear_default` | Models (☆/★), Chat and Images (the default pickers) |
| List model aliases | `model_aliases` | `models alias list` | `lexi.models.aliases` | Models |
| Set / remove model aliases | `set_model_alias`, `delete_model_alias` | `models alias set`, `models alias rm` | `lexi.models.set_alias`, `lexi.models.remove_alias` | Models |
| Add / update / remove a model | `upsert_model`, `delete_model` | `models add`, `models set`, `models rm` | `lexi.models.add`, `lexi.models.set`, `lexi.models.remove` | Models |
| Tag models (add / remove / clear your tags) | `tag_model`, `clear_model_tags`, `user_model_tags` | `models tag` | `lexi.models.tag` | — |
| Show a model's tags, kind and API | `classify` | `models tags` | `lexi.models.tags` | — |
| Resolve which model and API a request uses | `resolve_model` | `respond`, `generate` | `lexi.models.resolve` | — |
| Show the tag vocabulary | `tag_vocabulary` | `tags` | `lexi.tags` | — |
| List the common options and the field each API sends each as | `list_options`, `vocabulary`, `option_names` | `options list` | `lexi.options.list` | — |
| What each common option is for a provider's model, or an API definition alone (field, default, range) | `options_for`, `options_for_api` | `options show` | `lexi.options.show` | — |
| Read config | `load_config`, `settings` | `config list` | `lexi.config.list`, `lexi.config.get` | Config |
| Write config | `set_config`, `delete_config` | `config set`, `config rm` | `lexi.config.set`, `lexi.config.remove` | Config |
| Start a chat session (participants: provider, key, model, settings) | `new_session`, `parse_participant` | `session new` | `lexi.sessions.new` | — |
| Send a turn to every participant (each with the shared thread) | `send_turn`, `session_thread` | `session send` | `lexi.sessions.send` | — |
| List / show chat sessions | `list_sessions`, `get_session`, `latest_session_id` | `session list`, `session show` | `lexi.sessions.list`, `lexi.sessions.get` | — |
| Change a session (title, system prompt, participants, settings) | `update_session` | `session edit` | `lexi.sessions.update` | — |
| Pin a session (never removed to keep the last `sessions_keep`) | `update_session` | `session pin`, `session unpin` | `lexi.sessions.pin` | Chat |
| Choose the reply a turn carries into the conversation | `choose_reply`, `carried_reply` | `session continue` | `lexi.sessions.carry` | Chat |
| Judge a turn's replies (blind ranking, reasons, scores) | `judge_turn` | `session judge` | `lexi.sessions.judge` | Chat |
| Synthesize one answer from a turn's replies | `synthesize_turn` | `session synthesize` | `lexi.sessions.synthesize` | Chat |
| How close a session's next turn is to each model's context window | `session_usage` | `session usage` | `lexi.sessions.usage` | Chat |
| Compress a session (summarize its oldest turns; the summary is sent instead) | `compress_session` | `session compress` | `lexi.sessions.compress` | Chat |
| Leave a session's oldest turns out of what's sent | `prune_session` | `session prune` | `lexi.sessions.prune` | Chat |
| Start a new session from a summary of another | `new_session_from_summary` | `session new` (--from ID) | `lexi.sessions.new_from` | Chat |
| Show or change the session limits (how many, how much space, when the tools show) | `sessions_space`, `set_session_limits` | `session limits`, `session list` | `lexi.sessions.limits` | Chat, Configure |
| Delete chat sessions (several, or the unpinned ones older than a date) | `remove_session`, `remove_sessions` | `session rm` | `lexi.sessions.remove` | Chat |
| List the coding agents, whether each is installed and signed in, and how it's billed (`docs/agent-abstraction.md`) | `list_agents`, `show_agent` | `agents list`, `agents show` | `lexi.agents.list`, `lexi.agents.show` | — |
| List the agent drivers (how Lexi talks to each kind of agent CLI) | `list_drivers` | `agents drivers` | `lexi.agents.drivers` | — |
| Change an agent, add one of your own, or remove one (driver, command, model, billing, settings) | `set_agent`, `add_agent`, `remove_agent` | `agents set`, `agents add`, `agents rm` | `lexi.agents.set`, `lexi.agents.add`, `lexi.agents.remove` | — |
| Give an agent a task (a prompt, in a folder of its own or one of yours it reads) | `run_task` | `agents run` | `lexi.agents.run` | — |
| Another turn of a task (the agent resumes its own conversation) | `continue_task` | `agents tasks continue` | `lexi.agents.continue_task` | — |
| List / show agent tasks | `list_tasks`, `get_task`, `latest_task_id` | `agents tasks list`, `agents tasks show` | `lexi.agents.tasks`, `lexi.agents.task` | — |
| Delete agent tasks (named, or older than a date) | `remove_tasks` | `agents tasks rm` | `lexi.agents.remove_tasks` | — |
| Put a copy task's changes into your folder (git apply, uncommitted) | `apply_task` | `agents tasks apply` | `lexi.agents.apply` | — |
| A copy task's changes, file by file (the whole task or one turn) | `task_diff` | `agents tasks diff` | `lexi.agents.diff` | — |
| Give the same task to several agents, and have a model judge them | `compare_agents`, `judge_comparison` | `agents compare`, `agents judge` | `lexi.agents.compare`, `lexi.agents.judge` | — |
| List / show / delete comparisons | `list_comparisons`, `get_comparison`, `latest_comparison_id`, `remove_comparisons` | `agents comparisons list`, `agents comparisons show`, `agents comparisons rm` | `lexi.agents.comparisons`, `lexi.agents.comparison`, `lexi.agents.remove_comparisons` | — |
| The folders of yours agents may work in | `trusted_folders`, `is_trusted`, `trust_folder`, `untrust_folder` | `agents trusted`, `agents trust`, `agents untrust` | `lexi.agents.trusted`, `lexi.agents.is_trusted`, `lexi.agents.trust`, `lexi.agents.untrust` | — |
| Start an effort: one change in a git repository of yours, made by an agent in its own worktree and branch (`docs/efforts-design.md`), and run its attempt | `start_effort`, `implement` | `effort start`, `effort implement` | `lexi.efforts.start`, `lexi.efforts.implement` | — |
| Size an effort first: an agent reads the code and recommends a shape (solo, solo + review, compete); choose it | `triage`, `choose_shape` | `effort triage`, `effort implement` | `lexi.efforts.triage`, `lexi.efforts.shape` | — |
| An effort's design discussion (agents reply in turn; an editor writes the doc on its design branch), and approving the doc | `design_turn`, `approve_design` | `effort design` | `lexi.efforts.design`, `lexi.efforts.approve_design` | — |
| An effort's cost so far, and its budget | `set_budget` | `effort budget` | `lexi.efforts.budget` | — |
| Give an effort's agent more to do (its own conversation, in its worktree) | `continue_attempt` | `effort continue` | `lexi.efforts.continue_attempt` | — |
| List / show a repository's efforts | `list_efforts`, `get_effort` | `effort list`, `effort show` | `lexi.efforts.list`, `lexi.efforts.show` | — |
| Check an effort's attempts: the repository's check in each worktree, and whether each merges cleanly | `check_attempts` | `effort check` | `lexi.efforts.check` | — |
| An attempt's changes, file by file (against the base, or against another attempt) | `effort_diff` | `effort diff` | `lexi.efforts.diff` | — |
| Have an effort's agents review each other's attempts (reading only) | `cross_review` | `effort review` | `lexi.efforts.review` | — |
| A synthesis: an agent starts from the best attempt and folds in what's better in the others | `synthesize` | `effort synthesize` | `lexi.efforts.synthesize` | — |
| Use a branch of yours (combined by hand) as an effort's result | `use_branch` | `effort pick` (with --branch) | `lexi.efforts.pick` | — |
| Have a model rank an effort's competing attempts, blind; pick the result | `judge_effort`, `pick` | `effort judge`, `effort pick` | `lexi.efforts.judge`, `lexi.efforts.pick` | — |
| An effort's next round, from the pull request's review comments (one agent, or competing again) | `next_round` | `effort round` | `lexi.efforts.next_round` | — |
| Ship an effort: push its result as a pull request's branch and open the pull request | `ship` | `effort ship` | `lexi.efforts.ship` | — |
| Close an effort (its worktrees and branches go), or delete its record | `close_effort`, `remove_efforts` | `effort close`, `effort rm` | `lexi.efforts.close`, `lexi.efforts.remove` | — |
| List prompts | `load_prompts`, `prompt_summaries` | `prompts list` | `lexi.prompts.list`, `lexi.prompts.get` | Prompts |
| Save / remove / activate prompts | `save_prompt`, `delete_prompt`, `set_active_prompt`, `update_prompt` | `prompts set`, `prompts rm`, `prompts activate` | `lexi.prompts.save`, `lexi.prompts.remove`, `lexi.prompts.activate` | Prompts |
| List / show API definitions | `list_api_defs`, `load_api_raw`, `embedded_api_names`, `api_summaries` | `api list`, `api show` | `lexi.apis.list`, `lexi.apis.show` | API definitions |
| Validate an API definition | `validate_api_def` | `api validate` | `lexi.apis.validate` | API definitions |
| Create / edit / remove an API definition | `create_api_def`, `edit_api_def`, `delete_api_def` | `api create`, `api edit`, `api rm` | `lexi.apis.create`, `lexi.apis.edit`, `lexi.apis.remove` | API definitions |
| Save an API definition's raw YAML | `save_api_raw` | `api save` | `lexi.apis.save` | API definitions |
| Preview an API definition | `preview_api_def` | `api preview` | `lexi.apis.preview` | API definitions |

## Internal

Building blocks used by the operations above, or run implicitly by every surface
(home seeding fills in missing defaults at CLI/GUI startup); not surfaced on their own.

`ensure_home`, `ensure_home_in`, `take_notices`, `key_label`, `default_aliases`, `lexi_home`, `template_names`, `provider_template`, `binding_config`, `provider_config`, `prompt_defaults`, `prompt_value`, `normalize_prompt`, `set_prompt_text`, `check_prompt`, `load_api_def`, `deep_merge`, `effective_config`, `resolve_api_key`, `build_headers`

## CLI-only

Commands with no `lexi-host` operation behind them (CLI mechanics, not Lexi
functionality). Command aliases and history live in `~/.lexi-cli/` and are
shared with the desktop CLI console.

`version`, `help`, `exit`, `history`, `sh`, `alias list`, `alias add`, `alias rm`, `alias reset`
