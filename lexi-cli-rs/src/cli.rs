//! The `lexi` command tree (clap).
//!
//! Grammar follows the Python CLI (`docs/cli-reference.md`): plural nouns with
//! verb subcommands (`prompts list`, `models alias set`, …). Commands are added
//! slice by slice as they become fully functional — see
//! `docs/cli-consolidation-plan.md` and `docs/surface-matrix.md`.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "lexi",
    version,
    about = "Lexi — work with multiple LLM providers side by side",
    propagate_version = true,
    disable_help_subcommand = true,
    after_help = "Run `lexi` with no command for the interactive shell. \
                  Topics: `lexi help general | ai | shortcuts`."
)]
pub struct Cli {
    /// Machine-readable output: one JSON value per result (NDJSON events when
    /// streaming); errors as {"error": ...} on stderr.
    #[arg(long, global = true)]
    pub json: bool,

    /// The command; none starts the interactive shell.
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Debug, Subcommand)]
pub enum Cmd {
    /// Send a prompt to a provider; get back text, images, or both.
    ///
    /// respond <provider> [TEXT…|-] [--prompt NAME] [--model M] [--output KIND]
    /// [--out DIR] [--role R] [--stream] [--background [--detach]]
    /// [--image URL|PATH]... [<schema flags>] [--set path=value]...
    /// [--unset path]... [--tool preset[,preset]]... [--params FILE] [--cite]
    /// [--raw|-r] [--verbose|-v] [--no-validate] [--timeout SECS] [--key KEY]
    ///
    /// The words are the prompt (`-` reads stdin); with none, the saved prompt
    /// --prompt NAME, else the active one. The model's tags pick the API;
    /// --output image picks the provider's image API and default image model.
    /// Images are saved to --out (default: here; in the app's CLI tab, your
    /// images folder), never overwriting a file.
    ///
    /// Schema flags (e.g. --temperature, --size) come from the selected API's
    /// definition: see `lexi api show <api>` (the cli= entries).
    ///
    /// --thread FILE sends a conversation instead of one prompt: JSON or YAML
    /// `{system?, messages: [{role: user|assistant, content}…]}`, ending with
    /// a user message (words given too become that last message). --system
    /// sets its system prompt.
    ///
    /// --timeout SECS sets this request's time limit (0 = none) instead of
    /// request_timeout in config.json: the whole wait, or with --stream the
    /// longest silence.
    ///
    /// --key KEY (or PROVIDER#KEY) uses one of the provider's named keys
    /// (`providers keys list`): another account's.
    Respond {
        /// Provider name, as in providers-config.yaml (PROVIDER#KEY for a named key).
        provider: String,
        /// Prompt name and options (see above).
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "ARGS"
        )]
        args: Vec<String>,
    },
    /// Generate image(s) and save them: shortcut for `respond <provider> TEXT --output image`.
    Generate {
        /// Provider name.
        provider: String,
        /// The image prompt.
        prompt: String,
        /// Override the provider's default model.
        #[arg(long)]
        model: Option<String>,
        /// Directory to write images into (default: here; in the app's CLI
        /// tab, your images folder).
        #[arg(long)]
        out: Option<String>,
        /// This request's time limit in seconds (0 = none), instead of
        /// request_timeout in config.json.
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
        /// Use this named key of the provider (or write PROVIDER#KEY).
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
    /// Embed texts as vectors (one per text) with a provider's embedding model.
    ///
    /// embed <provider> TEXT... [--file FILE] [-] [--model M] [<schema flags>]
    /// [--set path=value]... [--unset path]... [--no-validate] [--timeout SECS]
    /// [--key KEY]
    ///
    /// Each argument is one text; --file adds one text per line, `-` reads
    /// lines from stdin. Schema flags (e.g. --dimensions, --input-type) come
    /// from the embedding API's definition. Use --json for the vectors.
    /// --timeout SECS sets this request's time limit (0 = none).
    #[command(verbatim_doc_comment)]
    Embed {
        /// Provider name, as in providers-config.yaml.
        provider: String,
        /// Texts and options (see above).
        #[arg(
            trailing_var_arg = true,
            allow_hyphen_values = true,
            value_name = "ARGS"
        )]
        args: Vec<String>,
    },
    /// Upload a file to a provider's Files API; prints the file id.
    Upload {
        /// Provider name.
        provider: String,
        /// Path to the file to upload.
        file: PathBuf,
        /// Upload with this named key of the provider (or write
        /// PROVIDER#KEY); a file belongs to that key's account.
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
    /// Check or wait for a background job (`respond --background --detach`).
    Jobs {
        #[command(subcommand)]
        cmd: JobsCmd,
    },
    /// Show the model tag vocabulary (namespaces, kinds and what they imply).
    Tags,
    /// Common options: one name per meaning across APIs (`--max-tokens`,
    /// `--reasoning`, `--system`, …), each sent as the field the API calls it.
    Options {
        #[command(subcommand)]
        cmd: OptionsCmd,
    },
    /// Show the CLI version.
    Version,
    /// Show help for a command (`help models alias`) or a topic
    /// (`general`, `ai`, `shortcuts`).
    Help { topic: Vec<String> },
    /// Manage command aliases (`aliases.json`).
    Alias {
        #[command(subcommand)]
        cmd: Option<AliasCmd>,
    },
    /// Show or clear command history.
    History {
        /// Show the last N entries (negative: the first N).
        #[arg(short = 'n', long = "number", allow_negative_numbers = true)]
        count: Option<i64>,
        /// Clear the history.
        #[arg(long, visible_alias = "reset")]
        clear: bool,
    },
    /// Run a shell command (also `!command` in the interactive shell).
    Sh {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Leave the interactive shell.
    #[command(visible_alias = "quit")]
    Exit,
    /// View or update CLI settings (config.json).
    Config {
        #[command(subcommand)]
        cmd: ConfigCmd,
    },
    /// Chat sessions: conversations with several models at once, each turn
    /// sent to every participant, kept in your Lexi home.
    Session {
        #[command(subcommand)]
        cmd: SessionCmd,
    },
    /// Coding agents (Claude Code, Codex): configure them, and give them
    /// tasks — a prompt and a folder (docs/agent-abstraction.md).
    Agents {
        #[command(subcommand)]
        cmd: AgentsCmd,
    },
    /// Efforts: one change in a git repository of yours, made by a coding
    /// agent in its own worktree and shipped as one pull request
    /// (docs/efforts-design.md).
    Effort {
        /// The repository: a folder in it (default: the current folder).
        #[arg(long, global = true, value_name = "PATH")]
        repo: Option<String>,
        #[command(subcommand)]
        cmd: EffortCmd,
    },
    /// Manage saved prompts.
    Prompts {
        #[command(subcommand)]
        cmd: PromptsCmd,
    },
    /// Manage providers.
    Providers {
        #[command(subcommand)]
        cmd: ProvidersCmd,
    },
    /// Manage a provider's models.
    Models {
        #[command(subcommand)]
        cmd: ModelsCmd,
    },
    /// Manage API definitions.
    Api {
        #[command(subcommand)]
        cmd: ApiCmd,
    },
}

/// An agent's settings, for `agents set` / `agents add`.
#[derive(Debug, clap::Args)]
pub struct AgentFlags {
    /// The driver it runs (`lexi agents drivers`).
    #[arg(long)]
    pub driver: Option<String>,
    /// Another command line for its CLI (a path, a wrapper), as one
    /// string; `none` goes back to the driver's.
    #[arg(long, value_name = "COMMAND")]
    pub command: Option<String>,
    /// Its default model (the CLI's names); `none` leaves it to the CLI.
    #[arg(long)]
    pub model: Option<String>,
    /// How its runs are paid for: `signin` (its own sign-in, the default)
    /// or a provider key it bills instead (`anthropic#work`).
    #[arg(long, value_name = "signin|PROVIDER#KEY")]
    pub billing: Option<String>,
    /// A setting (`--set effort=high`), as the driver names them.
    #[arg(long = "set", value_name = "NAME=VALUE")]
    pub set: Vec<String>,
    /// Remove a setting.
    #[arg(long = "unset", value_name = "NAME")]
    pub unset: Vec<String>,
}

/// `lexi effort …`.
#[derive(Debug, Subcommand)]
pub enum EffortCmd {
    /// Start an effort. Without --agent or --compete, an agent first sizes
    /// the change and recommends a shape (solo, solo + review, or compete);
    /// then the agents work, each in a worktree of its own on its own
    /// branch (lexi/NAME/AGENT). Your working copy isn't touched.
    Start {
        /// The change you want (`-` reads it from stdin).
        #[arg(value_name = "GOAL", required = true)]
        text: Vec<String>,
        /// The branch it starts from, and the pull request goes into
        /// (default: the remote's default branch, else main or master).
        #[arg(long)]
        base: Option<String>,
        /// The agent (default: the first in .lexi.yaml's agents, else
        /// claude-code).
        #[arg(long, conflicts_with = "compete")]
        agent: Option<String>,
        /// Agents that compete, each in its own worktree and branch
        /// (`claude-code,codex`; alone: the agents in .lexi.yaml).
        #[arg(long, value_name = "A,B", num_args = 0..=1, default_missing_value = "")]
        compete: Option<String>,
        /// Solo + review: this agent reviews the attempt (lexi effort review).
        #[arg(long, value_name = "AGENT", conflicts_with = "compete")]
        review_by: Option<String>,
        /// Don't size it first: one agent (the default one) makes it.
        #[arg(long, conflicts_with_all = ["agent", "compete", "review_by"])]
        no_triage: bool,
        /// A budget in dollars: a step that would pass it is refused until
        /// it's raised (lexi effort budget).
        #[arg(long, value_name = "USD")]
        budget: Option<f64>,
        /// The model, instead of the agent's.
        #[arg(long)]
        model: Option<String>,
        /// A provider key to bill instead of the agent's billing
        /// (`anthropic#work`).
        #[arg(long, value_name = "PROVIDER#KEY")]
        key: Option<String>,
        /// A setting for the agent (`--set effort=high`).
        #[arg(long = "set", value_name = "NAME=VALUE")]
        set: Vec<String>,
        /// Instructions added to the agent's own.
        #[arg(long)]
        system: Option<String>,
        /// Let agents work in the repository without asking (once; it's
        /// remembered: lexi agents trusted), and take the triage's
        /// recommendation.
        #[arg(long, short = 'y')]
        yes: bool,
        /// Only make the effort: run it later with `effort implement`.
        #[arg(long)]
        no_run: bool,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Run an effort's attempts that haven't started; an effort with no
    /// shape yet gets the one named here, else the triage's recommendation.
    Implement {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// One agent (default: the recommended one).
        #[arg(long, value_name = "AGENT", num_args = 0..=1, default_missing_value = "", conflicts_with = "compete")]
        solo: Option<String>,
        /// Solo + review: this agent reviews it.
        #[arg(long, value_name = "AGENT", conflicts_with = "compete")]
        review_by: Option<String>,
        /// Agents that compete (`a,b`; alone: the recommended ones).
        #[arg(long, value_name = "A,B", num_args = 0..=1, default_missing_value = "")]
        compete: Option<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Give an effort's agents more to do (all of this round's, or
    /// --agent's): each picks up its own conversation, in its worktree.
    Continue {
        /// What to do next (`-` reads it from stdin).
        #[arg(value_name = "PROMPT", required = true)]
        text: Vec<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// The attempt's agent (default: all of this round's).
        #[arg(long)]
        agent: Option<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Run the repository's check (its tests or build) in each attempt's
    /// worktree, and see whether each merges cleanly into the base.
    Check {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// How to check it (`cargo test`), remembered for next time
        /// (default: .lexi.yaml's check, else the one remembered, else one
        /// found from the repository's files).
        #[arg(long)]
        command: Option<String>,
        /// Only this agent's attempt.
        #[arg(long)]
        agent: Option<String>,
        /// Only say which command it would run.
        #[arg(long)]
        dry_run: bool,
        /// Don't ask before running a check found from the repository's
        /// files.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Size the change: an agent reads the code (only reading) and
    /// recommends a shape — solo, solo + review, or compete — with reasons
    /// and a rough cost.
    Triage {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// Who sizes it (default: .lexi.yaml's triage, else its first
        /// agent, else claude-code).
        #[arg(long)]
        agent: Option<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// The design discussion, before anything's implemented: your message
    /// (if any) to the agents, who each reply in turn (reading the code and
    /// the doc); then the editor updates the design doc on the effort's
    /// design branch. --approve makes it what the attempts start from.
    Design {
        /// Your message (`-` reads it from stdin).
        #[arg(value_name = "MESSAGE")]
        text: Vec<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// Who discusses it (`a,b`; default: the effort's agents).
        #[arg(long, value_name = "A,B")]
        agents: Option<String>,
        /// Who writes the doc (default: the first of them).
        #[arg(long, value_name = "AGENT")]
        editor: Option<String>,
        /// Discuss only; leave the doc as it is.
        #[arg(long)]
        no_edit: bool,
        /// Approve the doc: the attempts start from it, and the pull
        /// request carries it.
        #[arg(long, conflicts_with_all = ["text", "no_edit", "show"])]
        approve: bool,
        /// Print the doc as it is.
        #[arg(long, conflicts_with = "text")]
        show: bool,
        /// The longest an agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// What an effort has cost so far (the agents' own reports), and its
    /// budget; with a number, set it (`none` clears it).
    Budget {
        /// Dollars, or `none`.
        usd: Option<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
    },
    /// Have a model rank this round's attempts, blind, from their changes,
    /// last messages and checks.
    Judge {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// The judge: a model, PROVIDER[#KEY][:MODEL] (default: .lexi.yaml's
        /// judge, else the last one).
        #[arg(long)]
        judge: Option<String>,
    },
    /// Have this round's agents review each other's attempts (reading only),
    /// or a reviewer review the one attempt (solo + review); the judge and a
    /// synthesis read the reviews.
    Review {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// Only these reviewers (`a,b`; default: every attempt's agent).
        #[arg(long, value_name = "A,B")]
        agents: Option<String>,
        /// Who reviews a round's one attempt (default: the effort's
        /// reviewer).
        #[arg(long, value_name = "AGENT")]
        reviewer: Option<String>,
        /// Then each attempt's agent acts on the reviews of its work.
        #[arg(long)]
        address: bool,
        /// The longest an agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// A synthesis: an agent starts from the best attempt and folds in
    /// what's better in the others (an attempt like the rest, `synth`).
    Synthesize {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// Who writes it (default: the best attempt's agent).
        #[arg(long, value_name = "AGENT")]
        by: Option<String>,
        /// The attempt it starts from (default: the judge's best, else the
        /// one picked).
        #[arg(long, value_name = "ATTEMPT")]
        from: Option<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Pick the attempt that becomes the pull request (an agent, or
    /// `synth`), or a branch of yours.
    Pick {
        /// The attempt: its agent, or `synth`.
        #[arg(required_unless_present = "branch")]
        agent: Option<String>,
        /// Use a branch of yours instead (you combined the attempts by
        /// hand); Lexi never changes or deletes it.
        #[arg(long, conflicts_with = "agent")]
        branch: Option<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
    },
    /// What an attempt changed, file by file, as a patch: against the
    /// effort's base, or against another attempt (--against).
    Diff {
        /// The attempt: its agent, `synth` or `yours` (default: the one
        /// picked, or the only one).
        attempt: Option<String>,
        /// Show what ATTEMPT does differently from this attempt.
        #[arg(long)]
        against: Option<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
    },
    /// The next round, from the result: the pull request's new review
    /// comments and/or your prompt, for the result's agent (or, with
    /// --compete, for every agent again, each on a new branch).
    Round {
        /// What this round should do (`-` reads it from stdin; default:
        /// address the review comments).
        #[arg(value_name = "PROMPT")]
        text: Vec<String>,
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// Compete again: the last round's agents, or these (`a,b`).
        #[arg(long, value_name = "A,B", num_args = 0..=1, default_missing_value = "")]
        compete: Option<String>,
        /// Leave out the pull request's review comments.
        #[arg(long)]
        no_comments: bool,
        /// The longest an agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// The repository's efforts, most recently used first.
    List,
    /// An effort: its goal, base, attempt (branch, commits, changes) and
    /// what's been shipped.
    Show {
        /// The effort (default: the most recently used open one).
        name: Option<String>,
    },
    /// Push the effort's result as a pull request's branch and open the
    /// pull request (asks first; shipping again adds commits, never
    /// forced).
    Ship {
        /// The effort (default: the most recently used open one).
        #[arg(long, short = 'e')]
        effort: Option<String>,
        /// The attempt's agent (default: the one picked, or the only one).
        #[arg(long)]
        agent: Option<String>,
        /// Keep the attempt's commits as they are, instead of one commit by
        /// you with the agent as co-author.
        #[arg(long)]
        keep_commits: bool,
        /// The pull request's title (default: the goal's first line).
        #[arg(long)]
        title: Option<String>,
        /// The pull request's description (default: the goal, and how it
        /// was made).
        #[arg(long)]
        body: Option<String>,
        /// The pull request's branch, the first time (default: the
        /// effort's name).
        #[arg(long)]
        branch: Option<String>,
        /// Where to push (default: origin).
        #[arg(long)]
        remote: Option<String>,
        /// Push only: don't open a pull request.
        #[arg(long)]
        no_pr: bool,
        /// Open the pull request as a draft.
        #[arg(long)]
        draft: bool,
        /// Only say what it would do.
        #[arg(long)]
        dry_run: bool,
        /// Don't ask first.
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Close an effort: remove its worktrees and its lexi/… branches (the
    /// pull request's branch stays, and so does the record).
    Close {
        /// The effort (default: the most recently used open one).
        name: Option<String>,
        /// Keep this branch of the effort's.
        #[arg(long, value_name = "BRANCH")]
        keep: Vec<String>,
        /// Don't ask first (when nothing of it has been shipped).
        #[arg(long, short = 'y')]
        yes: bool,
    },
    /// Delete efforts' records and their agents' tasks (closing them first).
    Rm {
        /// The efforts.
        #[arg(required = true)]
        names: Vec<String>,
    },
}

/// `lexi agents …`.
#[derive(Debug, Subcommand)]
pub enum AgentsCmd {
    /// The agents, whether each is installed and signed in, and how it's
    /// billed (runs each CLI's own free checks).
    List,
    /// One agent.
    Show {
        /// The agent.
        name: String,
    },
    /// The drivers: how Lexi talks to each kind of agent CLI.
    Drivers,
    /// Change an agent (a shipped one keeps only what you change).
    Set {
        /// The agent.
        name: String,
        #[command(flatten)]
        flags: AgentFlags,
    },
    /// Add an agent of your own on a driver (`lexi agents add claude-opus
    /// --driver claude-code --model opus`).
    Add {
        /// Its name.
        name: String,
        #[command(flatten)]
        flags: AgentFlags,
    },
    /// Remove an agent of yours, or put a shipped one back to its defaults.
    Rm {
        /// The agent.
        name: String,
    },
    /// Give an agent a task: a prompt, worked on in a folder of its own (an
    /// empty one, whose files come back) or in one of yours that it reads
    /// (--folder). Its steps print as it works; then its answer.
    Run {
        /// The agent.
        agent: String,
        /// The prompt (`-` reads it from stdin).
        #[arg(value_name = "PROMPT")]
        text: Vec<String>,
        /// A folder of yours it reads (and runs read-only commands in).
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
        /// Work in a copy of --folder (a git worktree of its repository):
        /// it may change files and run commands there; `agents tasks apply`
        /// puts its changes in your folder.
        #[arg(long, requires = "folder")]
        copy: bool,
        /// Let agents work in --folder without asking (once; it's
        /// remembered: lexi agents trusted).
        #[arg(long, short = 'y')]
        yes: bool,
        /// The model, instead of the agent's.
        #[arg(long)]
        model: Option<String>,
        /// A provider key to bill instead of the agent's billing
        /// (`anthropic#work`).
        #[arg(long, value_name = "PROVIDER#KEY")]
        key: Option<String>,
        /// A setting for this task (`--set effort=high`).
        #[arg(long = "set", value_name = "NAME=VALUE")]
        set: Vec<String>,
        /// Instructions added to the agent's own.
        #[arg(long)]
        system: Option<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit), instead of request_timeout.
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// The tasks you've given agents.
    Tasks {
        #[command(subcommand)]
        cmd: TasksCmd,
    },
    /// Give the same task to several agents at once (each in its own
    /// folder, or its own copy of yours), and have a model judge them.
    Compare {
        /// The agents, separated by commas: claude-code,codex.
        agents: String,
        /// The prompt (`-` reads it from stdin).
        #[arg(value_name = "PROMPT")]
        text: Vec<String>,
        /// A folder of yours they read.
        #[arg(long, value_name = "PATH")]
        folder: Option<String>,
        /// Each works in its own copy of --folder (a git worktree).
        #[arg(long, requires = "folder")]
        copy: bool,
        /// A model to judge them: PROVIDER[#KEY][:MODEL].
        #[arg(long, value_name = "MODEL")]
        judge: Option<String>,
        /// Let agents work in --folder without asking.
        #[arg(long, short = 'y')]
        yes: bool,
        /// The longest an agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Judge a comparison (default: the latest), or judge it again.
    Judge {
        /// The comparison.
        id: Option<String>,
        /// The model: PROVIDER[#KEY][:MODEL] (default: the one it had).
        #[arg(long, value_name = "MODEL")]
        judge: Option<String>,
    },
    /// Your comparisons.
    Comparisons {
        #[command(subcommand)]
        cmd: ComparisonsCmd,
    },
    /// Let agents work in a folder of yours (and the folders in it).
    Trust {
        /// The folder.
        path: String,
    },
    /// Stop letting agents work in a folder.
    Untrust {
        /// The folder, as it was trusted.
        path: String,
    },
    /// The folders agents may work in.
    Trusted,
}

/// `lexi agents comparisons …`.
#[derive(Debug, Subcommand)]
pub enum ComparisonsCmd {
    /// Every comparison, newest first.
    List,
    /// A comparison: each agent's result, and the judgement (default: the
    /// latest).
    Show {
        /// The comparison.
        id: Option<String>,
    },
    /// Delete comparisons, and their tasks.
    Rm {
        /// The comparisons.
        #[arg(required = true)]
        ids: Vec<String>,
    },
}

/// `lexi agents tasks …`.
#[derive(Debug, Subcommand)]
pub enum TasksCmd {
    /// Every task, most recently used first.
    List,
    /// A task's turns (default: the latest task).
    Show {
        /// The task.
        id: Option<String>,
    },
    /// Another turn of a task (default: the latest): the agent picks up
    /// its own conversation.
    Continue {
        /// The task.
        #[arg(long)]
        task: Option<String>,
        /// The prompt (`-` reads it from stdin).
        #[arg(value_name = "PROMPT", required = true)]
        text: Vec<String>,
        /// The longest the agent may go without printing anything, in
        /// seconds (0 = no limit).
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
    },
    /// Put a copy task's changes into your folder (left uncommitted):
    /// everything it changed up to --turn (default: its last) that isn't
    /// there yet.
    Apply {
        /// The task (default: the latest).
        id: Option<String>,
        /// Up to this turn.
        #[arg(long)]
        turn: Option<usize>,
        /// Only check that they'd apply cleanly.
        #[arg(long)]
        dry_run: bool,
    },
    /// What a copy task changed, file by file (the whole task, or one
    /// --turn), as a patch.
    Diff {
        /// The task (default: the latest).
        id: Option<String>,
        /// Only this turn's changes.
        #[arg(long)]
        turn: Option<usize>,
    },
    /// Delete tasks: the ones named, and/or every one last used before
    /// --older-than.
    Rm {
        /// The tasks.
        ids: Vec<String>,
        /// Also every task last used before this: a number of days (30d)
        /// or a UTC date (2026-11-01).
        #[arg(long, value_name = "AGE")]
        older_than: Option<String>,
        /// Only say what would be deleted.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum JobsCmd {
    /// Check a job once; prints its result if it has finished.
    Status {
        provider: String,
        id: String,
        /// The named key the job was started with (or write PROVIDER#KEY).
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
    /// Wait for a job to finish and print its result.
    Wait {
        provider: String,
        id: String,
        /// Seconds between polls.
        #[arg(long, default_value_t = 2)]
        interval: u64,
        /// Give up after this many seconds.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// The named key the job was started with (or write PROVIDER#KEY).
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum AliasCmd {
    /// List aliases (optionally only those for the given commands/aliases).
    #[command(visible_alias = "ls")]
    List { names: Vec<String> },
    /// Create or update an alias: `alias add pl providers list`.
    #[command(visible_alias = "set")]
    Add {
        name: String,
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        expansion: Vec<String>,
    },
    /// Remove an alias.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { name: String },
    /// Reset aliases to the shipped defaults.
    Reset,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCmd {
    /// Show config values (all, or a single key).
    #[command(visible_alias = "ls")]
    List {
        /// Show only this key.
        key: Option<String>,
        /// Print the raw config file.
        #[arg(short, long)]
        raw: bool,
        /// With a key: print only its value.
        #[arg(short, long)]
        value: bool,
    },
    /// Set a config value (the rest of the line is the value).
    Set {
        key: String,
        #[arg(required = true, num_args = 1..)]
        value: Vec<String>,
    },
    /// Remove a config value.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { key: String },
}

#[derive(Debug, Subcommand)]
pub enum SessionCmd {
    /// Start a session; it becomes the latest one. With --from, a new
    /// session from a summary of another (its participants and settings).
    New {
        /// A participant: PROVIDER[#KEY][:MODEL] (repeatable). Their ids are
        /// p1, p2, … in this order.
        #[arg(
            long = "with",
            value_name = "PROVIDER[#KEY][:MODEL]",
            required_unless_present = "from"
        )]
        with: Vec<String>,
        /// Start from a summary of this session: a model (--summarizer, else
        /// its synthesizer, judge or first participant) summarizes it, and
        /// the new session sends the summary before its first message.
        #[arg(long, value_name = "ID", conflicts_with_all = ["with", "set", "judge", "synthesizer", "auto_judge", "auto_synthesize", "keep", "tools", "system"])]
        from: Option<String>,
        /// With --from: the model that writes the summary.
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]", requires = "from")]
        summarizer: Option<String>,
        /// The session's title (default: its first message).
        #[arg(long)]
        title: Option<String>,
        /// The system prompt every participant gets.
        #[arg(long)]
        system: Option<String>,
        /// A participant's setting, in its API's own field names:
        /// P:path=value, P a participant id (p1) or provider (repeatable).
        #[arg(long = "set", value_name = "P:PATH=VALUE")]
        set: Vec<String>,
        /// The model that judges replies: PROVIDER[#KEY][:MODEL].
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]")]
        judge: Option<String>,
        /// The model that writes one answer from the replies (default: the judge).
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]")]
        synthesizer: Option<String>,
        /// Judge every turn once its replies are in.
        #[arg(long)]
        auto_judge: bool,
        /// Synthesize every turn once its replies are in (after judging).
        #[arg(long)]
        auto_synthesize: bool,
        /// Keep every reply (all), or only the carried one once a turn is
        /// judged or synthesized (carried); dropped replies keep their stats.
        #[arg(long, value_name = "all|carried")]
        keep: Option<String>,
        /// A tool every participant uses where its API has it, e.g.
        /// web_search (repeatable; `api show API` lists an API's tools).
        #[arg(long = "tool", value_name = "NAME")]
        tools: Vec<String>,
    },
    /// Have the judge rank a turn's replies (default: the last turn).
    Judge {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// The turn (1, 2, …).
        #[arg(long)]
        turn: Option<usize>,
    },
    /// Have the synthesizer write one answer from a turn's replies.
    Synthesize {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// The turn (1, 2, …).
        #[arg(long)]
        turn: Option<usize>,
    },
    /// Send a message to every participant; each reply prints as it finishes.
    Send {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// Send a saved prompt's text.
        #[arg(long)]
        prompt: Option<String>,
        /// The message (`-` reads stdin).
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        text: Vec<String>,
    },
    /// List the sessions, the most recently used first, with each one's
    /// size on disk and the total.
    #[command(visible_alias = "ls")]
    List {
        /// The order: recent (the most recently used first) or size (the
        /// largest first).
        #[arg(long, value_name = "recent|size", default_value = "recent")]
        sort: String,
    },
    /// Show or change the session limits: how many unpinned sessions to
    /// keep and how much disk space all of them may use (starting a session
    /// past either removes the oldest unpinned ones), and the share of each
    /// at which the Chat tab offers its cleanup tools.
    Limits {
        /// How many unpinned sessions to keep (0 = all; default 100).
        #[arg(long, value_name = "N")]
        keep: Option<String>,
        /// The disk space all sessions may use: 500MB, 2GB, … (0 = no
        /// limit; default 1GB).
        #[arg(long, value_name = "SIZE")]
        max_size: Option<String>,
        /// Percent of --keep at which the cleanup tools show (default 80).
        #[arg(long, value_name = "PCT")]
        keep_threshold: Option<String>,
        /// Percent of --max-size at which the cleanup tools show (default 80).
        #[arg(long, value_name = "PCT")]
        size_threshold: Option<String>,
    },
    /// Pin a session: it's never removed to stay within the limits
    /// (`session limits`) or by `session rm --older-than`.
    Pin {
        /// The session (default: the latest).
        id: Option<String>,
    },
    /// Unpin a session.
    Unpin {
        /// The session (default: the latest).
        id: Option<String>,
    },
    /// Show a session's transcript (default: the latest).
    Show {
        id: Option<String>,
        /// Only this turn.
        #[arg(long)]
        turn: Option<usize>,
    },
    /// Change a session: title, system prompt, participants, settings.
    Edit {
        /// The session (default: the latest).
        id: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// The system prompt ("" removes it).
        #[arg(long)]
        system: Option<String>,
        /// Add a participant: PROVIDER[#KEY][:MODEL] (repeatable).
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]")]
        add: Vec<String>,
        /// Remove a participant: its id (p2) or label (repeatable).
        #[arg(long, value_name = "P")]
        remove: Vec<String>,
        /// Set a participant's setting: P:path=value (repeatable).
        #[arg(long = "set", value_name = "P:PATH=VALUE")]
        set: Vec<String>,
        /// Remove a participant's setting: P:path (repeatable).
        #[arg(long = "unset", value_name = "P:PATH")]
        unset: Vec<String>,
        /// The judge: PROVIDER[#KEY][:MODEL], or `none`.
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]|none")]
        judge: Option<String>,
        /// The synthesizer: PROVIDER[#KEY][:MODEL], or `none` (the judge).
        #[arg(long, value_name = "PROVIDER[#KEY][:MODEL]|none")]
        synthesizer: Option<String>,
        /// Judge every turn: on or off.
        #[arg(long, value_name = "on|off")]
        auto_judge: Option<String>,
        /// Synthesize every turn: on or off.
        #[arg(long, value_name = "on|off")]
        auto_synthesize: Option<String>,
        /// Keep all replies, or only the carried one: all or carried.
        #[arg(long, value_name = "all|carried")]
        keep: Option<String>,
        /// The session's tools, replacing them: NAME (repeatable), or `none`.
        #[arg(long = "tool", value_name = "NAME|none")]
        tools: Vec<String>,
        /// One participant's tools, overriding the session's:
        /// P:NAME[,NAME…], P:none, or P:session (follow the session's).
        #[arg(long = "participant-tools", value_name = "P:NAMES")]
        participant_tools: Vec<String>,
    },
    /// Choose the reply a turn carries into the conversation (what every
    /// participant sees next); without --with, clear the choice.
    Continue {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// The turn (1, 2, …).
        #[arg(long)]
        turn: usize,
        /// The participant whose reply to carry: its id (p1) or label, or
        /// `synthesis`.
        #[arg(long = "with", value_name = "P")]
        with: Option<String>,
    },
    /// How close each participant's next request is to its model's context
    /// window (the session warns past 80%).
    Usage {
        /// The session (default: the latest).
        id: Option<String>,
        /// Count this message in too.
        #[arg(long)]
        message: Option<String>,
    },
    /// Summarize the oldest turns: the summary is sent instead of them from
    /// now on (they stay in the transcript, marked summarized).
    Compress {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// How many of the oldest turns to summarize (default: all but the
        /// last two).
        #[arg(long)]
        turns: Option<usize>,
        /// The model that writes the summary (default: the synthesizer, else
        /// the judge, else the first participant).
        #[arg(long = "with", value_name = "PROVIDER[#KEY][:MODEL]")]
        with: Option<String>,
        /// Stop sending the summary: the turns it covered are sent again.
        #[arg(long, conflicts_with_all = ["turns", "with"])]
        clear: bool,
    },
    /// Leave the oldest turns out of what's sent (they stay in the
    /// transcript, marked not sent); --turns 0 sends every turn again.
    Prune {
        /// The session (default: the latest).
        #[arg(long, short)]
        session: Option<String>,
        /// How many of the oldest turns to leave out.
        #[arg(long)]
        turns: usize,
    },
    /// Delete sessions and their files: the ones named (pinned or not),
    /// and with --older-than every unpinned one last used before then.
    #[command(visible_aliases = ["del", "delete"])]
    Rm {
        #[arg(required_unless_present = "older_than")]
        ids: Vec<String>,
        /// Also every unpinned session last used before this: a number of
        /// days (30d) or a UTC date (2026-11-01).
        #[arg(long, value_name = "30d|DATE")]
        older_than: Option<String>,
        /// Only say what would be deleted.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum OptionsCmd {
    /// List the common options and the field each API sends each one as
    /// (an API that doesn't carry one ignores it).
    #[command(visible_alias = "ls")]
    List {
        /// Only this API definition.
        #[arg(long)]
        api: Option<String>,
        /// Render as a table: one column per API (those that carry any option).
        #[arg(short, long)]
        table: bool,
    },
    /// What each option is for a provider's model — the field it's sent as,
    /// its default and range, and where they come from — or, with `--api`,
    /// for an API definition alone (no provider, model or catalog limit).
    Show {
        /// Provider name (or give --api instead).
        #[arg(required_unless_present = "api")]
        provider: Option<String>,
        /// An API definition instead of a provider (`messages`, `responses`, …).
        #[arg(long, conflicts_with_all = ["provider", "model", "output"])]
        api: Option<String>,
        /// The model (default: the provider's default for --output).
        #[arg(long)]
        model: Option<String>,
        /// The output kind whose default model to use (text, image, …).
        #[arg(long)]
        output: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum PromptsCmd {
    /// List prompts (or show one). The active prompt is marked `*`.
    #[command(visible_alias = "ls")]
    List {
        /// Show only this prompt.
        name: Option<String>,
        /// Print the prompt JSON.
        #[arg(short, long)]
        raw: bool,
        /// Include the prompt's options.
        #[arg(short, long)]
        detailed: bool,
        /// Render as a table.
        #[arg(short, long)]
        table: bool,
    },
    /// Save or update a prompt: `prompts set [name] [text…] [--prompt TEXT]
    /// [common options: -m|--max-tokens N, -t|--temperature T, --reasoning R,
    /// --system S, …] [-r|--role ROLE] [--set path=value] [--unset path]`
    /// (`--set` edits the prompt file by path, e.g.
    /// `by_api.responses.store=false`). With one bare word and no name, it is the
    /// text of the active prompt. Text `\n` becomes a newline.
    #[command(visible_alias = "save")]
    Set {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Remove a saved prompt.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { name: String },
    /// Make a saved prompt the active one (copies it into `$$`).
    #[command(visible_alias = "use")]
    Activate { name: String },
    /// Print an ad-hoc prompt (text and options) without saving it.
    #[command(external_subcommand)]
    Text(Vec<String>),
}

#[derive(Debug, Subcommand)]
pub enum ProvidersCmd {
    /// List configured providers.
    #[command(visible_alias = "ls")]
    List {
        /// Print the raw providers-config.yaml.
        #[arg(short, long)]
        raw: bool,
        /// Render as a table.
        #[arg(short, long)]
        table: bool,
    },
    /// Check a provider's API keys (a live call to its models endpoint; nothing is generated or billed): with a key named (PROVIDER#KEY), that key; without, every key and the provider's variable, and what a request that names no key would use.
    Status {
        name: String,
        /// Print the result as JSON.
        #[arg(short, long)]
        raw: bool,
        /// Check this key (or write PROVIDER#KEY).
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
    /// Add a provider.
    Add {
        name: String,
        /// Base URL, e.g. https://api.example.com/v1.
        #[arg(long)]
        url: String,
        /// The model used when none is given.
        #[arg(long = "default_model", visible_alias = "default-model")]
        default_model: String,
        /// API key (saved in the OS key store — macOS Keychain, Windows Credential Manager, desktop keyring — else an owner-only key file; never the config), as the key --key-name names.
        #[arg(long = "api_key", visible_alias = "api-key", requires = "key_name")]
        api_key: Option<String>,
        /// The name of the key --api-key saves (keys have names: PROVIDER#NAME).
        #[arg(
            long = "key_name",
            visible_alias = "key-name",
            value_name = "NAME",
            requires = "api_key"
        )]
        key_name: Option<String>,
        /// API definition the provider speaks.
        #[arg(long, default_value = "chat-completions")]
        api: String,
        /// Path of the provider's models endpoint.
        #[arg(
            long = "hosted_models",
            visible_alias = "hosted-models",
            default_value = "/models"
        )]
        hosted_models: String,
    },
    /// Manage a provider's API keys, each named PROVIDER#NAME (PROVIDER# is a key saved before keys had names): the key Lexi saves, and the other places it's looked for first (api_key in providers-config.yaml: environment variables, your files, commands). Commands that change a key must name it; show and source list without a name cover every key.
    #[command(name = "api-key")]
    ApiKey {
        #[command(subcommand)]
        cmd: ApiKeyCmd,
    },
    /// A provider's keys (per project or per account): list, add, rename,
    /// remove, and choose the default. A request picks one with PROVIDER#KEY
    /// (or --key KEY); one that names none uses the provider's variable when
    /// it's set, else the default key.
    Keys {
        #[command(subcommand)]
        cmd: KeysCmd,
    },
    /// Manage the APIs a provider offers (its bindings).
    Api {
        #[command(subcommand)]
        cmd: ProviderApiCmd,
    },
    /// Convert providers to the shipped templates, keeping your changes.
    ///
    /// Shows what would change; --yes applies it (backing up
    /// providers-config.yaml). Values still at the old shipped defaults are
    /// dropped (the template supplies current ones); values you changed stay.
    Upgrade {
        /// Providers to upgrade (default: all that have a shipped template).
        names: Vec<String>,
        /// The template to use (default: the provider's name).
        #[arg(long)]
        template: Option<String>,
        /// Apply the change (otherwise just show it).
        #[arg(short, long)]
        yes: bool,
    },
    /// Rename a provider.
    Rename { old: String, new: String },
    /// Remove a provider and its models, aliases and saved key.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { name: String },
}

#[derive(Debug, Subcommand)]
pub enum ProviderApiCmd {
    /// List a provider's APIs: which models each serves, its default model,
    /// and whether it comes from the template or your config.
    #[command(visible_alias = "ls")]
    List { name: String },
    /// Add an API to a provider (or update one), e.g.
    /// `providers api add openai embeddings --for kind:embedding --default-model text-embedding-3-small`.
    Add {
        name: String,
        /// API definition name (see `api list`).
        api: String,
        /// Tags a model needs to use this API (repeatable); none = the catch-all.
        #[arg(long = "for", value_name = "TAG")]
        for_tags: Vec<String>,
        /// The model used when a request asks for this API's output without naming one.
        #[arg(long = "default-model", visible_alias = "default_model")]
        default_model: Option<String>,
        /// A base URL for this API, if it differs from the provider's.
        #[arg(long)]
        url: Option<String>,
    },
    /// Remove an API from a provider (a template's API is turned off).
    #[command(visible_aliases = ["del", "delete"])]
    Rm { name: String, api: String },
}

#[derive(Debug, Subcommand)]
pub enum KeysCmd {
    /// List the provider's keys with where each comes from, which is the
    /// default (★), the provider's variable, and what a request that names
    /// no key uses.
    #[command(visible_alias = "ls")]
    List { name: String },
    /// Add a key without a value (PROVIDER#KEY, or PROVIDER KEY): save its
    /// value with `providers api-key set PROVIDER#KEY` (which also adds a new
    /// key), or give it sources with `providers api-key source add
    /// PROVIDER#KEY …`.
    Add { name: String, key: Option<String> },
    /// Rename a key — PROVIDER#OLD NEW, or PROVIDER OLD NEW (PROVIDER# is a
    /// key saved before keys had names) — its sources and saved key go along,
    /// and it stays the default if it was.
    Rename {
        name: String,
        old: String,
        new: Option<String>,
    },
    /// Remove a key and its saved key (PROVIDER#KEY, or PROVIDER KEY). Any
    /// key can go: without the default, a request has to name a key until you
    /// choose another default.
    #[command(visible_aliases = ["del", "remove"])]
    Rm { name: String, key: Option<String> },
    /// Show the key requests use when they name none, or choose it
    /// (PROVIDER#KEY, or PROVIDER KEY).
    Default { name: String, key: Option<String> },
}

#[derive(Debug, Subcommand)]
pub enum ApiKeyCmd {
    /// Save a key's value as its saved key (in the OS key store — macOS Keychain, Windows Credential Manager, Linux desktop keyring — else an owner-only file; key_store in config picks), looked in after the sources its api_key lists. Name the key: PROVIDER#KEY (a new name adds the key), PROVIDER# for one saved before keys had names. Prompted for, or read from stdin, without --value.
    Set {
        name: String,
        #[arg(short, long)]
        value: Option<String>,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
    /// Show where a key is looked for, in order (the saved key among them), and the key, masked unless --reveal — every key, and the provider's variable, when none is named. Commands are run only with --reveal.
    Show {
        name: String,
        #[arg(short, long)]
        reveal: bool,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
    /// Delete a key's saved value (PROVIDER#KEY). The key, its sources and the config stay; to remove the key itself, use `providers keys rm`.
    Remove {
        name: String,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
    /// The places a key is looked for: list, add or remove them.
    Source {
        #[command(subcommand)]
        cmd: KeySourceCmd,
    },
}

#[derive(Debug, Subcommand)]
pub enum KeySourceCmd {
    /// List where a key is looked for, in order (the saved key is last unless api_key places it) — every key's, when none is named.
    #[command(visible_alias = "ls")]
    List {
        name: String,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
    /// Add a place to look for a key (PROVIDER#KEY): at the end of its api_key, or first with --first (one already listed moves there). Lexi never writes to it.
    Add {
        name: String,
        #[command(flatten)]
        source: KeySourceArg,
        /// Look here before the other sources.
        #[arg(long)]
        first: bool,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
    /// Stop looking in a place for a key (PROVIDER#KEY; --saved takes out only its place in the list: the saved key is looked in last again).
    #[command(visible_aliases = ["del", "remove"])]
    Rm {
        name: String,
        #[command(flatten)]
        source: KeySourceArg,
        /// The key (or write PROVIDER#KEY).
        #[arg(long = "name", value_name = "KEY")]
        key: Option<String>,
    },
}

/// One place a key can be: exactly one of these.
#[derive(Debug, clap::Args)]
#[group(required = true, multiple = false)]
pub struct KeySourceArg {
    /// An environment variable.
    #[arg(long, value_name = "VAR")]
    pub env: Option<String>,
    /// A file holding the key (relative to the Lexi folder; ~/ for your home folder).
    #[arg(long, value_name = "PATH")]
    pub file: Option<String>,
    /// A program that prints the key, with its arguments, e.g. 'op read op://Private/OpenAI/credential' (run without a shell).
    #[arg(long, value_name = "COMMAND")]
    pub command: Option<String>,
    /// The saved key's place in the list.
    #[arg(long)]
    pub saved: bool,
}

/// Model metadata flags shared by `models add` / `models set`.
#[derive(Debug, clap::Args)]
pub struct ModelMeta {
    /// Display name.
    #[arg(long)]
    pub name: Option<String>,
    #[arg(long)]
    pub description: Option<String>,
    #[arg(long = "max_tokens", visible_alias = "max-tokens")]
    pub max_tokens: Option<u64>,
    #[arg(long = "context_window", visible_alias = "context-window")]
    pub context_window: Option<u64>,
    /// Make this the provider's default model.
    #[arg(long)]
    pub default: bool,
}

#[derive(Debug, Subcommand)]
pub enum ModelsCmd {
    /// List a provider's configured models.
    #[command(visible_alias = "ls")]
    List {
        provider: String,
        /// Print the raw configured-models.yaml.
        #[arg(short, long)]
        raw: bool,
        /// With --raw: also print the raw model-aliases.yaml.
        #[arg(short, long)]
        aliases: bool,
        /// Render as a table.
        #[arg(short, long)]
        table: bool,
        /// Include every metadata field.
        #[arg(short, long)]
        details: bool,
    },
    /// List the models a provider hosts (live call to its models endpoint).
    Hosted {
        provider: String,
        /// Print the models as JSON.
        #[arg(short, long)]
        raw: bool,
        /// Render as a table.
        #[arg(short, long)]
        table: bool,
        /// Only models with this tag (repeatable: all must match), e.g. out:image.
        #[arg(long = "tag", value_name = "TAG")]
        tags: Vec<String>,
        /// Use the last fetched listing instead of calling the provider.
        #[arg(long)]
        cached: bool,
        /// Show how the listing is fetched instead of fetching it: the models
        /// endpoint and the catalog settings (paging, fields, tag and limit
        /// rules), and whether they come from the provider's template or
        /// providers-config.yaml.
        #[arg(long, conflicts_with_all = ["table", "tags", "cached"])]
        schema: bool,
        /// List what this named key's account sees (or write PROVIDER#KEY).
        #[arg(long, value_name = "KEY")]
        key: Option<String>,
    },
    /// Show a provider's default model for each kind, or set one.
    ///
    /// A model becomes the default for its own kind — chat, image-generation,
    /// embedding, … (`models tags` shows a model's kind). Requests that don't
    /// name a model use the default for the kind of output they ask for.
    Default {
        provider: String,
        /// The model to make the default for its kind.
        model: Option<String>,
        /// Only this kind (chat, image-generation, embedding, …); with MODEL,
        /// the model must be of this kind.
        #[arg(long)]
        kind: Option<String>,
        /// Clear your default for --kind, so the provider's default applies.
        #[arg(long, requires = "kind", conflicts_with = "model")]
        clear: bool,
    },
    /// Manage a provider's model aliases.
    Alias {
        #[command(subcommand)]
        cmd: ModelAliasCmd,
    },
    /// Add a model (or update it if it exists).
    Add {
        provider: String,
        model: String,
        #[command(flatten)]
        meta: ModelMeta,
    },
    /// Update a model's metadata (or add it).
    Set {
        provider: String,
        model: String,
        #[command(flatten)]
        meta: ModelMeta,
    },
    /// Remove a model.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { provider: String, model: String },
    /// Add or remove tags on a model id or glob: `+out:image`, `-in:image`.
    ///
    /// Tags describe what a model takes, produces and supports; they decide
    /// which of the provider's APIs serves it. Your tags win over the
    /// provider's tag rules. See `lexi tags` for the vocabulary.
    Tag {
        provider: String,
        /// A model id, or a glob such as "meta/*".
        model: String,
        /// Tag operations: `+tag` (or `tag`) adds, `-tag` removes.
        #[arg(allow_hyphen_values = true, required_unless_present = "clear")]
        ops: Vec<String>,
        /// Remove all of your tags on this model or glob.
        #[arg(long, conflicts_with = "ops")]
        clear: bool,
    },
    /// Show a model's effective tags, where each came from, and its API.
    Tags { provider: String, model: String },
}

#[derive(Debug, Subcommand)]
pub enum ModelAliasCmd {
    /// List a provider's model aliases.
    #[command(visible_alias = "ls")]
    List {
        provider: String,
        /// Print the raw model-aliases.yaml.
        #[arg(short, long)]
        raw: bool,
    },
    /// Point an alias at a model.
    Set {
        provider: String,
        alias: String,
        model: String,
    },
    /// Remove an alias.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { provider: String, alias: String },
}

#[derive(Debug, Subcommand)]
pub enum ApiCmd {
    /// List API definitions (shipped and custom).
    #[command(visible_alias = "ls")]
    List {
        /// Print every definition as JSON.
        #[arg(short, long)]
        raw: bool,
    },
    /// Show an API definition.
    Show {
        name: String,
        /// Print the definition as JSON.
        #[arg(short, long)]
        raw: bool,
    },
    /// Validate an API definition (exit 1 if invalid).
    Validate { name: String },
    /// Create a custom API definition (scaffold, or a copy of --from).
    Create {
        name: String,
        /// Copy this definition (shipped or custom).
        #[arg(long)]
        from: Option<String>,
        /// Request path.
        #[arg(long)]
        path: Option<String>,
        /// Response text path (switches to simple text extraction).
        #[arg(long = "text-path")]
        text_path: Option<String>,
    },
    /// Edit a custom API definition.
    Edit {
        name: String,
        #[arg(long)]
        path: Option<String>,
        #[arg(long = "text-path")]
        text_path: Option<String>,
        /// Add response metadata: KEY:PATH. Repeatable.
        #[arg(long = "set-meta", value_name = "KEY:PATH")]
        set_meta: Vec<String>,
    },
    /// Remove a custom API definition.
    #[command(visible_aliases = ["del", "delete"])]
    Rm { name: String },
    /// Preview a definition: validation, CLI flags, tool presets, and a sample
    /// composed request body (always JSON).
    Preview {
        /// A definition by name (or use --file).
        #[arg(required_unless_present = "file", conflicts_with = "file")]
        name: Option<String>,
        /// Preview a YAML file instead of a saved definition.
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long, default_value = "Sample prompt")]
        prompt: String,
        #[arg(long, default_value = "sample-model")]
        model: String,
        #[arg(long, default_value = "user")]
        role: String,
    },
    /// Save a YAML file as a custom definition (prints validation errors).
    Save { name: String, file: PathBuf },
}
