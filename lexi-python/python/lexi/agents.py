"""Coding agents (``lexi agents``; ``docs/agent-abstraction.md``).

An agent is a coding-agent CLI you've installed (Claude Code, Codex), signed
in the way you signed in to it. Lexi drives it through a *driver*, and you
give it *tasks*: a prompt, worked on in a folder of its own (an empty one,
whose files come back) or in one of yours that it reads::

    task = lexi.agents.run("claude-code", "Why does the build fail?", folder=".")
    print(task["turns"][-1]["text"])
    lexi.agents.continue_task("And how would you fix it?")
"""

from __future__ import annotations

from typing import Any, Dict, Iterable, List, Mapping, Optional

from ._admin import call


def list() -> List[Dict[str, Any]]:
    """The agents: ``[{name, driver, title, kind, shipped, command, model,
    billing, settings, models, keys, setup, installed, version,
    signed_in}]``. Runs each CLI's own version and sign-in checks (free;
    nothing is changed)."""
    return call("agents.list")


def show(name: str) -> Dict[str, Any]:
    """One agent, as :func:`list` shows it."""
    return call("agents.show", name=name)


def drivers() -> List[Dict[str, Any]]:
    """The drivers: how Lexi talks to each kind of agent CLI."""
    return call("agents.drivers")


def _patch(
    driver: Optional[str],
    command: Any,
    model: Any,
    billing: Optional[str],
    settings: Optional[Mapping[str, Any]],
) -> Dict[str, Any]:
    patch: Dict[str, Any] = {}
    if driver is not None:
        patch["driver"] = driver
    if command is not None:
        patch["command"] = None if command == "none" else [str(c) for c in command]
    if model is not None:
        patch["model"] = None if model == "none" else model
    if billing is not None:
        patch["billing"] = billing
    if settings is not None:
        patch["settings"] = dict(settings)
    return patch


def set(
    name: str,
    *,
    driver: Optional[str] = None,
    command: Optional[Iterable[str]] = None,
    model: Optional[str] = None,
    billing: Optional[str] = None,
    settings: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Change an agent: its ``driver``, ``command`` (a list; ``"none"``: the
    driver's), ``model`` (``"none"``: the CLI's default), ``billing``
    (``"signin"``, or a provider key to bill: ``"anthropic#work"``), or
    ``settings`` (``{"effort": "high", "max_turns": None}``; ``None`` removes
    one)."""
    return call("agents.set", name=name, patch=_patch(driver, command, model, billing, settings))


def add(
    name: str,
    driver: str,
    *,
    command: Optional[Iterable[str]] = None,
    model: Optional[str] = None,
    billing: Optional[str] = None,
    settings: Optional[Mapping[str, Any]] = None,
) -> Dict[str, Any]:
    """Add an agent of your own on ``driver``
    (``lexi.agents.add("claude-opus", "claude-code", model="opus")``)."""
    return call(
        "agents.add", name=name, driver=driver, patch=_patch(None, command, model, billing, settings)
    )


def remove(name: str) -> Dict[str, Any]:
    """Remove an agent of yours, or put a shipped one back to its defaults:
    ``{agent, removed, reset}``."""
    return call("agents.remove", name=name)


def run(
    agent: str,
    prompt: str,
    *,
    folder: Optional[str] = None,
    model: Optional[str] = None,
    key: Optional[str] = None,
    settings: Optional[Mapping[str, Any]] = None,
    system: Optional[str] = None,
    timeout: Optional[int] = None,
) -> Dict[str, Any]:
    """Give ``agent`` a task and wait for its first turn. Without ``folder``
    it works in an empty folder of its own, and the files it makes there come
    back (``turns[-1]["files"]``); with one, it reads that folder. ``key``
    bills a provider key (``"anthropic#work"``) instead of the agent's
    billing; ``timeout`` is the longest it may go without printing anything
    (seconds). Returns the task, ``{id, agent, folder, turns: [{n, prompt,
    status, text, error?, steps, files, thread, billing, cost_usd?, usage,
    stats}]}``; a turn that failed is kept with its ``error``."""
    spec: Dict[str, Any] = {"agent": agent, "prompt": prompt}
    for k, v in (("folder", folder), ("model", model), ("key", key), ("system", system)):
        if v is not None:
            spec[k] = v
    if settings is not None:
        spec["settings"] = dict(settings)
    return call("agents.run", spec=spec, timeout=timeout)


def tasks() -> List[Dict[str, Any]]:
    """Every task, most recently used first: ``[{id, agent, title, created,
    updated, turns, folder, status, size}]``."""
    return call("agents.tasks.list")


def task(id: Optional[str] = None) -> Dict[str, Any]:
    """A task (default: the latest)."""
    return call("agents.tasks.get", id=id)


def continue_task(prompt: str, id: Optional[str] = None, *, timeout: Optional[int] = None) -> Dict[str, Any]:
    """Another turn of task ``id`` (default: the latest): the agent picks up
    its own conversation. Returns the task."""
    return call("agents.tasks.continue", id=id, prompt=prompt, timeout=timeout)


def remove_tasks(
    ids: Iterable[str] = (), *, older_than: Optional[str] = None, dry_run: bool = False
) -> Dict[str, Any]:
    """Delete tasks: the ones named, and every one last used before
    ``older_than`` (``"30d"`` or a UTC date). ``{removed, freed, dry_run}``."""
    return call("agents.tasks.remove", ids=[str(i) for i in ids], older_than=older_than, dry_run=dry_run)
