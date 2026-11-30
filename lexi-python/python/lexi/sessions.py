"""Chat sessions: conversations with several models at once (``lexi session``).

Each turn goes to every participant; every participant sees one shared
thread — for each earlier turn, the reply you chose with :func:`carry`, else
the synthesis, else the judge's pick, else its own. A judge model can rank a
turn's replies (:func:`judge`) and a synthesizer write one answer from them
(:func:`synthesize`), on request or after every turn (``auto_judge``,
``auto_synthesize``). Sessions are kept in your Lexi home (``sessions/``); API keys are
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


def _review(judge, synthesizer, auto_judge, auto_synthesize, keep) -> Dict[str, Any]:
    out: Dict[str, Any] = {}
    for k, v in (("judge", judge), ("synthesizer", synthesizer)):
        if v is not None:
            out[k] = None if v in ("", "none") else _participant(v)
    for k, v in (("auto_judge", auto_judge), ("auto_synthesize", auto_synthesize), ("keep", keep)):
        if v is not None:
            out[k] = v
    return out


def new(
    participants: Iterable[Participant],
    *,
    title: Optional[str] = None,
    system: Optional[str] = None,
    judge: Optional[Participant] = None,
    synthesizer: Optional[Participant] = None,
    auto_judge: bool = False,
    auto_synthesize: bool = False,
    keep: str = "all",
    tools: Iterable[str] = (),
    workspace: Optional[str] = None,
    access: Optional[str] = None,
) -> Dict[str, Any]:
    """Start a session. ``participants`` are ``"PROVIDER[#KEY][:MODEL]"``
    strings or ``{provider, key?, model?, settings?}`` (``settings``: that
    API's own fields, ``{"temperature": 0.2}``). Their ids are ``p1``, ``p2``,
    … in order. ``judge`` and ``synthesizer`` are participants too (the
    synthesizer defaults to the judge); ``auto_judge`` / ``auto_synthesize``
    run them after every turn; ``keep="carried"`` keeps only the carried reply
    of a judged or synthesized turn. ``tools`` (``["web_search"]``) are used by
    every participant whose API has them; a participant's own ``tools``
    overrides that. Each reply lists the ``sources`` it cited. A coding agent
    (``"claude-code"``, see :mod:`lexi.agents`) is a participant too: it
    works in ``workspace`` (a folder it reads, and runs read-only commands
    in), and its reply lists its ``steps``. With ``access="write"`` (the
    folder must be in a git repository) each agent changes its own git
    worktree of it instead, its reply has the turn's diff in ``artifacts``,
    and :func:`apply` puts one's changes into the folder. Returns the
    session."""
    spec = {"participants": [_participant(p) for p in participants], "title": title, "system": system}
    spec.update(_review(judge, synthesizer, auto_judge, auto_synthesize, keep))
    spec["tools"] = [*tools]
    if workspace is not None:
        spec["workspace"] = {"path": workspace, "access": access or "read"}
    elif access is not None:
        raise ValueError("access needs a workspace")
    return call("sessions.new", spec=spec)


def list() -> List[Dict[str, Any]]:
    """Every session's summary (``{id, title, created, updated, turns,
    participants, pinned, size}``; ``size`` in bytes, its files included),
    the most recently used first."""
    return call("sessions.list")


def limits(
    *,
    keep: Optional[int] = None,
    max_size: Union[int, str, None] = None,
    keep_threshold: Optional[int] = None,
    size_threshold: Optional[int] = None,
) -> Dict[str, Any]:
    """Show or change the session limits. ``keep``: how many unpinned
    sessions to keep (0 = all; default 100); ``max_size``: the disk space all
    sessions may use (``"2 GB"`` or bytes; 0 = no limit; default 1 GB);
    starting a session past either removes the least recently used unpinned
    ones. ``keep_threshold`` / ``size_threshold``: the percent of each limit
    at which the Chat tab offers its cleanup tools (default 80). Returns how
    full the store is: ``{count, pinned, unpinned, size, keep, max_size,
    keep_percent, size_percent, keep_threshold, size_threshold, near_keep,
    near_size, near}`` (sizes in bytes; ``*_percent`` how much of each limit
    is used, ``None`` without one)."""
    given = {"keep": keep, "max_size": max_size, "keep_threshold": keep_threshold, "size_threshold": size_threshold}
    return call("sessions.limits", limits={k: v for k, v in given.items() if v is not None})


def pin(id: Optional[str] = None, pinned: bool = True) -> Dict[str, Any]:
    """Pin session ``id`` (default: the latest), or unpin it with
    ``pinned=False``. A pinned session is never removed to stay within the
    limits (see ``limits()``) or by ``remove(older_than=)``.
    Pinning doesn't move it up the list. Returns the session."""
    return call("sessions.update", id=id, patch={"pinned": bool(pinned)})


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
    judge: Optional[Participant] = None,
    synthesizer: Optional[Participant] = None,
    auto_judge: Optional[bool] = None,
    auto_synthesize: Optional[bool] = None,
    keep: Optional[str] = None,
    tools: Optional[Iterable[str]] = None,
    participant_tools: Optional[Mapping[str, Optional[Iterable[str]]]] = None,
    workspace: Optional[str] = None,
    access: Optional[str] = None,
) -> Dict[str, Any]:
    """Change a session: its title or system prompt (``""`` removes it), add
    or remove participants (by id or label), or change their settings
    (``{"p1": {"temperature": 0.2, "top_p": None}}``; ``None`` removes one),
    the judge or synthesizer (``"none"`` removes it), the auto switches,
    ``keep``, the session's ``tools`` (``[]`` none), or one participant's
    (``{"p2": []}`` none, ``{"p2": None}`` follow the session's), or the
    ``workspace`` agents work in (``""`` removes it) or their ``access``
    (``"read"`` or ``"write"``). Later turns
    use the changes. Returns the session."""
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
    patch.update(_review(judge, synthesizer, auto_judge, auto_synthesize, keep))
    if tools is not None:
        patch["tools"] = [*tools]
    if participant_tools:
        patch["participant_tools"] = {k: (None if v is None else [*v]) for k, v in participant_tools.items()}
    if workspace == "":
        patch["workspace"] = None
    elif workspace is not None:
        patch["workspace"] = {"path": workspace, **({"access": access} if access else {})}
    elif access is not None:
        # The access alone: the folder stays.
        patch["workspace"] = {"access": access}
    return call("sessions.update", id=id, patch=patch)


def apply(
    participant: str,
    turn: Optional[int] = None,
    id: Optional[str] = None,
    *,
    dry_run: bool = False,
) -> Dict[str, Any]:
    """Put agent ``participant``'s (id or label) changes into the session's
    workspace: everything it changed up to turn ``turn`` (default: the last)
    that isn't in yet, left uncommitted. Raises, changing nothing, when they
    don't apply cleanly. ``dry_run`` only checks. Returns ``{participant,
    label, turn, workspace, files, insertions, deletions, paths, applied,
    dry_run}``."""
    return call("sessions.apply", id=id, participant=participant, turn=turn, dry_run=dry_run)


def judge(turn: Optional[int] = None, id: Optional[str] = None) -> Dict[str, Any]:
    """Have the session's judge rank turn ``turn``'s replies (default: the
    last turn), blind: ``{status, judge, ranking: [participant…], best,
    reasons: {participant: text}, scores: {participant: 1–10}, labels,
    stats}`` (``status: "error"`` with ``error`` when it failed). Saved on
    the turn."""
    return _lexi._session_review(id, "judge", turn)


def synthesize(turn: Optional[int] = None, id: Optional[str] = None) -> Dict[str, Any]:
    """Have the session's synthesizer (else its judge) write one answer from
    turn ``turn``'s replies (default: the last turn): reply-shaped, with
    ``participant: "synthesis"``. Saved on the turn; it's what the turn
    carries unless you chose another."""
    return _lexi._session_review(id, "synthesize", turn)


def carry(turn: int, participant: Optional[str], id: Optional[str] = None) -> Dict[str, Any]:
    """Choose the reply turn ``turn`` (1, 2, …) carries into the conversation —
    a participant's id or label, or ``"synthesis"`` — or ``None`` to clear
    the choice. Returns the session."""
    return call("sessions.carry", id=id, turn=turn, participant=participant)


def usage(id: Optional[str] = None, message: Optional[str] = None) -> Dict[str, Any]:
    """How close each participant's next request is to its model's context
    window (with ``message`` counted in): ``{participants: [{participant,
    label, model, tokens, window?, share?, from}], unknown: [label…], near,
    worst?, threshold}``. ``near`` is true past ``threshold`` (0.8) of a
    window; ``from`` is ``"reported"`` (the last reply's input tokens plus
    what was added since) or ``"estimate"`` (four characters a token). A
    model whose window isn't known (its catalog entry, or ``limits:
    {context_window: N}`` on a configured model) is in ``unknown``."""
    return call("sessions.usage", id=id, message=message)


def compress(
    turns: Optional[int] = None,
    id: Optional[str] = None,
    *,
    summarizer: Optional[Participant] = None,
    clear: bool = False,
) -> Dict[str, Any]:
    """Summarize the oldest ``turns`` turns (default: all but the last two)
    with ``summarizer`` (default: the synthesizer, else the judge, else the
    first participant): the summary is sent instead of them from then on, and
    they stay in the transcript. ``clear=True`` stops sending the summary.
    Returns the session (its ``summary``: ``{through, text, by, model}``)."""
    if clear:
        return call("sessions.update", id=id, patch={"summary": None})
    who = None if summarizer is None else _participant(summarizer)
    return _lexi._session_summarize(id, "compress", turns, who)


def prune(turns: int, id: Optional[str] = None) -> Dict[str, Any]:
    """Leave the oldest ``turns`` turns out of what's sent (``0`` sends every
    turn again); they stay in the transcript. Returns the session."""
    return call("sessions.prune", id=id, turns=turns)


def new_from(id: Optional[str] = None, *, summarizer: Optional[Participant] = None) -> Dict[str, Any]:
    """Start a new session from a summary of session ``id`` (default: the
    latest): the same participants and settings, and the summary sent before
    its first message. Returns the new session."""
    who = None if summarizer is None else _participant(summarizer)
    return _lexi._session_summarize(id, "new", None, who)


def remove(*ids: str, older_than: Optional[str] = None, dry_run: bool = False) -> Dict[str, Any]:
    """Delete sessions and their files: the ones named (pinned or not), and
    with ``older_than`` every unpinned one last used before then (``"30d"``,
    or a UTC date like ``"2026-11-01"``). ``dry_run`` only says what would
    go. Returns ``{removed: [id…], freed: bytes, kept_pinned: [id…],
    dry_run}``."""
    if not ids and older_than is None:
        raise ValueError("name the sessions to remove, or give older_than")
    return call("sessions.remove", ids=[*ids], older_than=older_than, dry_run=dry_run)
