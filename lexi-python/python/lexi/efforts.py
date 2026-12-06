"""Efforts (``lexi effort``; ``docs/efforts-design.md``): one change in a git
repository of yours, made by a coding agent in a worktree of its own, on its
own branch (``lexi/<effort>/<agent>``), and shipped as one pull request::

    e = lexi.efforts.start("Retry uploads that time out", repo="~/src/app", trust=True)
    lexi.efforts.continue_attempt("Add a test for it", repo="~/src/app")
    lexi.efforts.ship(repo="~/src/app", dry_run=True)   # what it would do
    pr = lexi.efforts.ship(repo="~/src/app")             # push, open the PR
    lexi.efforts.close(repo="~/src/app")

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
    ``.lexi.yaml``'s ``agents``, else claude-code. ``trust=True`` lets agents
    work in the repository (remembered). Returns the effort, as
    :func:`show` gives it. Running an agent uses its account."""
    spec: Dict[str, Any] = {"repo": repo, "goal": goal, "trust": trust}
    for k, v in (("base", base), ("agent", agent), ("model", model), ("key", key), ("system", system)):
        if v is not None:
            spec[k] = v
    if settings is not None:
        spec["settings"] = dict(settings)
    return call("efforts.start", spec=spec, run=run, timeout=timeout)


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
    """Give an effort's agent more to do: it picks up its own conversation,
    in its worktree. Returns the effort."""
    return call("efforts.continue", repo=repo, name=name, agent=agent, prompt=prompt, timeout=timeout)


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
