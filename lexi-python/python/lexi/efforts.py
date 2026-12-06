"""Efforts (``lexi effort``; ``docs/efforts-design.md``): one change in a git
repository of yours, made by one coding agent or several competing, each in a
worktree of its own on its own branch (``lexi/<effort>/<agent>``), and
shipped as one pull request::

    e = lexi.efforts.start("Retry uploads that time out", repo="~/src/app", trust=True)
    lexi.efforts.continue_attempt("Add a test for it", repo="~/src/app")
    lexi.efforts.ship(repo="~/src/app", dry_run=True)   # what it would do
    pr = lexi.efforts.ship(repo="~/src/app")             # push, open the PR
    lexi.efforts.close(repo="~/src/app")

Competing::

    lexi.efforts.start("…", repo=r, compete=["claude-code", "codex"], trust=True)
    lexi.efforts.check(repo=r, command="cargo test")
    lexi.efforts.review(repo=r)                          # they review each other
    best = lexi.efforts.judge(repo=r, judge="anthropic")["best"]
    lexi.efforts.synthesize(repo=r)                      # best + what's better elsewhere
    lexi.efforts.pick("synth", repo=r)                   # or best, or branch="mine"
    lexi.efforts.ship(repo=r)
    lexi.efforts.next_round(repo=r)                      # the PR's review comments

``repo`` is a folder in the repository (default: the current one); ``name``
an effort (default: the most recently used open one). The record is kept in
the repository's ``.git/lexi/``, never committed; your working copy isn't
touched.
"""

from __future__ import annotations

from typing import Any, Dict, Iterable, List, Mapping, Optional

from ._admin import call


def start(
    goal: str,
    *,
    repo: str = ".",
    base: Optional[str] = None,
    agent: Optional[str] = None,
    compete: Any = None,
    review_by: Optional[str] = None,
    triage: bool = False,
    budget: Optional[float] = None,
    model: Optional[str] = None,
    key: Optional[str] = None,
    settings: Optional[Mapping[str, Any]] = None,
    system: Optional[str] = None,
    trust: bool = False,
    run: bool = True,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """Start an effort and (unless ``run=False``) run its agent on the goal.
    ``base`` is the branch it starts from (default: the remote's default
    branch, else main or master); ``agent`` defaults to the first in
    ``.lexi.yaml``'s ``agents``, else claude-code. ``compete`` is a list of
    agents that each make the change at once (``True``: the ones in
    ``.lexi.yaml``). ``review_by`` makes it solo + review (that agent
    reviews it: :func:`review`). ``triage=True`` names no shape: nothing
    runs; :func:`triage` sizes it, :func:`shape` sets it. ``budget`` is in
    dollars (:func:`budget`). ``trust=True`` lets agents
    work in the repository (remembered). Returns the effort, as
    :func:`show` gives it. Running an agent uses its account."""
    spec: Dict[str, Any] = {"repo": repo, "goal": goal, "trust": trust}
    for k, v in (("base", base), ("agent", agent), ("model", model), ("key", key), ("system", system)):
        if v is not None:
            spec[k] = v
    if settings is not None:
        spec["settings"] = dict(settings)
    if compete is True:
        spec["compete"] = True
    elif compete:
        spec["agents"] = [str(a) for a in compete]
    if review_by is not None:
        spec["review_by"] = review_by
    if budget is not None:
        spec["budget_usd"] = float(budget)
    if triage:
        spec["triage"] = True
    return call("efforts.start", spec=spec, run=run and not triage, timeout=timeout)


def triage(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    agent: Optional[str] = None,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """Size the change: an agent reads the code (only reading) and gives a
    verdict, ``triage: {verdict: {shape, design, reasons, areas, risks,
    files, open}, recommendation: {shape, agents, reviewer?}, costs}``.
    Returns the effort."""
    spec: Dict[str, Any] = {}
    if agent is not None:
        spec["agent"] = agent
    return call("efforts.triage", repo=repo, name=name, spec=spec, timeout=timeout)


def shape(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    shape: Optional[str] = None,
    agents: Optional[Iterable[str]] = None,
    reviewer: Optional[str] = None,
) -> Dict[str, Any]:
    """Choose the shape of an effort that has none yet: ``shape`` is
    ``"solo"``, ``"solo_review"`` or ``"compete"`` (default: the triage's
    recommendation). Makes its attempts; :func:`implement` runs them."""
    spec: Dict[str, Any] = {}
    if shape is not None:
        spec["shape"] = shape
    if agents is not None:
        spec["agents"] = [str(a) for a in agents]
    if reviewer is not None:
        spec["reviewer"] = reviewer
    return call("efforts.shape", repo=repo, name=name, spec=spec)


def design(
    message: Optional[str] = None,
    name: Optional[str] = None,
    *,
    repo: str = ".",
    agents: Optional[Iterable[str]] = None,
    editor: Optional[str] = None,
    edit: bool = True,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """One turn of the design discussion, before anything's implemented:
    ``message`` (yours) joins the thread; each agent in turn reads the code
    and the doc and replies; then ``editor`` (default: the first agent)
    updates the design doc on the effort's design branch (``edit=False``:
    discuss only). Returns the effort; its ``design`` has the ``thread`` and
    the doc's ``text``."""
    spec: Dict[str, Any] = {"edit": edit}
    if message is not None:
        spec["message"] = message
    if agents is not None:
        spec["agents"] = [str(a) for a in agents]
    if editor is not None:
        spec["editor"] = editor
    return call("efforts.design", repo=repo, name=name, spec=spec, timeout=timeout)


def approve_design(name: Optional[str] = None, *, repo: str = ".") -> Dict[str, Any]:
    """Approve the design doc: the attempts start from its commit, and the
    pull request carries it."""
    return call("efforts.approve_design", repo=repo, name=name)


def budget(usd: Optional[float], name: Optional[str] = None, *, repo: str = ".") -> Dict[str, Any]:
    """Set (``usd``: dollars) or clear (``None``) an effort's budget: a step
    that would pass it is refused until it's raised. The effort's ``cost``
    says what it's spent (Codex reports no cost)."""
    return call("efforts.budget", repo=repo, name=name, usd=None if usd is None else float(usd))


def implement(name: Optional[str] = None, *, repo: str = ".", timeout: Optional[int] = None) -> Dict[str, Any]:
    """Run an effort's attempt that hasn't started (after ``start(run=False)``)."""
    return call("efforts.implement", repo=repo, name=name, timeout=timeout)


def continue_attempt(
    prompt: str,
    name: Optional[str] = None,
    *,
    repo: str = ".",
    agent: Optional[str] = None,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """Give an effort's agents more to do (``agent``'s, else all of this
    round's at once): each picks up its own conversation, in its worktree.
    Returns the effort."""
    return call("efforts.continue", repo=repo, name=name, agent=agent, prompt=prompt, timeout=timeout)


def check(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    command: Optional[str] = None,
    agent: Optional[str] = None,
    dry_run: bool = False,
) -> Dict[str, Any]:
    """Run the repository's check in each attempt's worktree (this round's,
    or ``agent``'s), one after another, and see whether each merges cleanly
    into the base. ``command`` is remembered; else ``.lexi.yaml``'s
    ``check``, the remembered one, or one found from the repository's files
    (``cargo test``, ``npm test``, ``pytest``…). It runs the agents' code on
    your machine; ``dry_run=True`` only says which command. Returns
    ``{command, source, checks: [{agent, status: pass|fail|error, exit_code,
    ms, merges, tail, log}]}``."""
    spec: Dict[str, Any] = {"dry_run": dry_run}
    if command is not None:
        spec["command"] = command
    if agent is not None:
        spec["agent"] = agent
    return call("efforts.check", repo=repo, name=name, spec=spec)


def judge(name: Optional[str] = None, *, repo: str = ".", judge: Optional[str] = None) -> Dict[str, Any]:
    """Have a model rank this round's attempts, blind (``judge``:
    ``PROVIDER[#KEY][:MODEL]``, else ``.lexi.yaml``'s, else the last).
    Returns ``{status, ranking: [agent…], best, reasons, scores}``."""
    return call("efforts.judge", repo=repo, name=name, judge=judge)


def pick(
    agent: Optional[str] = None,
    name: Optional[str] = None,
    *,
    repo: str = ".",
    branch: Optional[str] = None,
) -> Dict[str, Any]:
    """Pick what becomes the pull request: this round's attempt ``agent``
    names (an agent, or ``"synth"``), or ``branch``, a branch of yours where
    you combined the attempts by hand (Lexi never changes or deletes it)."""
    if branch is not None:
        return call("efforts.use_branch", repo=repo, name=name, branch=branch)
    if agent is None:
        raise ValueError("name the attempt (an agent, or 'synth'), or branch=")
    return call("efforts.pick", repo=repo, name=name, agent=agent)


def diff(
    attempt: Optional[str] = None,
    name: Optional[str] = None,
    *,
    repo: str = ".",
    against: Optional[str] = None,
) -> Dict[str, Any]:
    """What an attempt changed, file by file: against the effort's base, or,
    with ``against``, against another attempt. ``attempt`` defaults to the
    picked one, or the round's only one. ``{effort, attempt, against, from,
    to, files: [{path, status, insertions, deletions, binary, patch, cut}],
    insertions, deletions}``."""
    return call("efforts.diff", repo=repo, name=name, attempt=attempt, against=against)


def review(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    agents: Optional[Iterable[str]] = None,
    reviewer: Optional[str] = None,
    address: bool = False,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """Have this round's agents review each other's attempts, reading only
    (``agents``: only these reviewers), or ``reviewer`` (default: the
    effort's) review its one attempt. With ``address=True`` each attempt's
    agent then acts on the reviews of its work. The reviews are the effort's
    ``reviews``; the judge and a synthesis read them. Returns the effort."""
    spec: Dict[str, Any] = {"agents": [str(a) for a in agents or []], "address": address}
    if reviewer is not None:
        spec["reviewer"] = reviewer
    return call("efforts.review", repo=repo, name=name, spec=spec, timeout=timeout)


def synthesize(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    by: Optional[str] = None,
    from_: Optional[str] = None,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """A synthesis: an agent (``by``, else the best attempt's) starts from
    the best attempt (``from_``, else the judge's best, else the one picked)
    and folds in what's better in the others, on its own branch. It's the
    attempt ``"synth"``: check, judge or pick it like the others. Returns
    the effort."""
    spec: Dict[str, Any] = {}
    if by is not None:
        spec["by"] = by
    if from_ is not None:
        spec["from"] = from_
    return call("efforts.synthesize", repo=repo, name=name, spec=spec, timeout=timeout)


def next_round(
    prompt: Optional[str] = None,
    name: Optional[str] = None,
    *,
    repo: str = ".",
    comments: bool = True,
    compete: Any = None,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """The next round, from the result: the pull request's new review
    comments (unless ``comments=False``) and ``prompt``. The result's agent
    carries on; with ``compete`` (``True``, or a list of agents) each agent
    tries again from the result, on a new branch. Returns the effort."""
    spec: Dict[str, Any] = {"comments": comments}
    if prompt is not None:
        spec["prompt"] = prompt
    if compete is True:
        spec["compete"] = True
    elif compete:
        spec["agents"] = [str(a) for a in compete]
    return call("efforts.round", repo=repo, name=name, spec=spec, timeout=timeout)


def list(repo: str = ".") -> List[Dict[str, Any]]:
    """The repository's efforts, most recently used first: ``[{name, goal,
    status, base, agents, created, updated, branch, pr}]``."""
    return call("efforts.list", repo=repo)


def show(name: Optional[str] = None, *, repo: str = ".") -> Dict[str, Any]:
    """An effort: ``{name, goal, repo, base: {branch, commit}, shape, status,
    attempts: [{agent, branch, worktree, task, head, commits, files,
    insertions, deletions, paths, turns, status, cost_usd}], result,
    shipped}``."""
    return call("efforts.get", repo=repo, name=name)


def ship(
    name: Optional[str] = None,
    *,
    repo: str = ".",
    agent: Optional[str] = None,
    squash: bool = True,
    title: Optional[str] = None,
    body: Optional[str] = None,
    branch: Optional[str] = None,
    remote: Optional[str] = None,
    pr: bool = True,
    draft: bool = False,
    dry_run: bool = False,
) -> Dict[str, Any]:
    """Push the effort's result as a pull request's branch (squashed into one
    commit by you with the agent as co-author, or with ``squash=False`` its
    commits as they are) and open the pull request with ``gh``. Calling it
    is the confirmation: it pushes (``dry_run=True`` only says what it would
    do). Shipping again adds commits; it never force-pushes. Returns
    ``{effort, agent, branch, base, remote, squash, title, body, files,
    insertions, deletions, paths, commits, commit, pr: {url, number},
    warnings}``."""
    spec: Dict[str, Any] = {"squash": squash, "pr": pr, "draft": draft, "dry_run": dry_run}
    for k, v in (("agent", agent), ("title", title), ("body", body), ("branch", branch), ("remote", remote)):
        if v is not None:
            spec[k] = v
    return call("efforts.ship", repo=repo, name=name, spec=spec)


def close(name: Optional[str] = None, *, repo: str = ".", keep: Optional[Iterable[str]] = None) -> Dict[str, Any]:
    """Close an effort: remove its worktrees and its ``lexi/…`` branches,
    except the ones in ``keep``. The pull request's branch stays, and so
    does the record."""
    return call("efforts.close", repo=repo, name=name, keep=[str(k) for k in keep or []])


def remove(names: Iterable[str], *, repo: str = ".") -> Dict[str, Any]:
    """Delete efforts' records and their agents' tasks (closing them first)."""
    return call("efforts.remove", repo=repo, names=[str(n) for n in names])
