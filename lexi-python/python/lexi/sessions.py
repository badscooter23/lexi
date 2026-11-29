"""Chat sessions: conversations with several models at once (``lexi session``).

Each turn goes to every participant; every participant sees one shared
thread — for each earlier turn, the reply you chose with :func:`carry`, else
its own. Sessions are kept in your Lexi home (``sessions/``); API keys are
never stored, only a key's name.

    s = lexi.sessions.new(["anthropic", "openai#work:gpt-4o"], system="Be brief.")
    turn = lexi.sessions.send("What's a good name for a cat?")
    for r in turn["replies"]:
        print(r["label"], r["stats"], r.get("text") or r.get("error"))
"""

from __future__ import annotations

from typing import Any, Dict, Iterable, List, Mapping, Optional, Union

from . import _lexi
from ._admin import call

Participant = Union[str, Mapping[str, Any]]


def _participant(p: Participant) -> Dict[str, Any]:
    if isinstance(p, str):
        return call("sessions.participant", spec=p)
    return dict(p)


def new(
    participants: Iterable[Participant],
    *,
    title: Optional[str] = None,
    system: Optional[str] = None,
) -> Dict[str, Any]:
    """Start a session. ``participants`` are ``"PROVIDER[#KEY][:MODEL]"``
    strings or ``{provider, key?, model?, settings?}`` (``settings``: that
    API's own fields, ``{"temperature": 0.2}``). Their ids are ``p1``, ``p2``,
    … in order. Returns the session."""
    spec = {"participants": [_participant(p) for p in participants], "title": title, "system": system}
    return call("sessions.new", spec=spec)


def list() -> List[Dict[str, Any]]:
    """Every session's summary (``{id, title, created, updated, turns,
    participants}``), the most recently used first."""
    return call("sessions.list")


def get(id: Optional[str] = None) -> Dict[str, Any]:
    """A session as saved (default: the latest)."""
    return call("sessions.get", id=id)


def send(message: Any, id: Optional[str] = None) -> Dict[str, Any]:
    """Send a turn to every participant of session ``id`` (default: the
    latest) and wait for every reply. ``message`` is text or a list of parts.
    Returns the turn: ``{n, message, replies: [{participant, label, model,
    status, text?, error?, artifacts?, stats: {first_token_ms?, total_ms,
    input_tokens?, output_tokens?, tokens_per_sec?}}…], carried}``; a reply
    that failed is kept with its ``error``."""
    return _lexi._session_send(id, {"role": "user", "content": message})


def update(
    id: Optional[str] = None,
    *,
    title: Optional[str] = None,
    system: Optional[str] = None,
    add: Iterable[Participant] = (),
    remove: Iterable[str] = (),
    settings: Optional[Mapping[str, Mapping[str, Any]]] = None,
) -> Dict[str, Any]:
    """Change a session: its title or system prompt (``""`` removes it), add
    or remove participants (by id or label), or change their settings
    (``{"p1": {"temperature": 0.2, "top_p": None}}``; ``None`` removes one).
    Later turns use the changes. Returns the session."""
    patch: Dict[str, Any] = {}
    if title is not None:
        patch["title"] = title
    if system is not None:
        patch["system"] = system or None
    adds = [_participant(p) for p in add]
    if adds:
        patch["add"] = adds
    removes = [*remove]
    if removes:
        patch["remove"] = removes
    if settings:
        patch["settings"] = {k: dict(v) for k, v in settings.items()}
    return call("sessions.update", id=id, patch=patch)


def carry(turn: int, participant: Optional[str], id: Optional[str] = None) -> Dict[str, Any]:
    """Choose the reply turn ``turn`` (1, 2, …) carries into the conversation —
    a participant's id or label — or ``None`` to clear the choice. Returns
    the session."""
    return call("sessions.carry", id=id, turn=turn, participant=participant)


def remove(id: str) -> Dict[str, Any]:
    """Delete a session and its files."""
    return call("sessions.remove", id=id)
