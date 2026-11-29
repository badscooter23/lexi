"""Saved prompts (``prompts/*.json``; the active prompt is named ``$$``) (``lexi prompts``)."""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from ._admin import call

ACTIVE = "$$"
"""The name the active prompt is saved under."""


def list() -> List[Dict[str, Any]]:
    """Every saved prompt: ``[{name, active, version, prompt, messages,
    options?, by_api?, …}]``, the active prompt first. A prompt saved before
    version 2 keeps only its text."""
    return call("prompts.list")


def get(name: str) -> Dict[str, Any]:
    """One saved prompt (raises :class:`lexi.LexiError` if there is none)."""
    return call("prompts.get", name=name)


def save(
    name: str,
    text: Optional[str] = None,
    *,
    options: Optional[Dict[str, Any]] = None,
    by_api: Optional[Dict[str, Dict[str, Any]]] = None,
    role: Optional[str] = None,
    **fields: Any,
) -> Dict[str, Any]:
    """Create or update a saved prompt (``name=lexi.prompts.ACTIVE`` for the
    active one). Anything not given keeps its saved value.

    * ``options`` — common options (``{"max_output_tokens": 500, "reasoning":
      "high"}``; see :func:`lexi.options.list`), merged into the saved ones;
      ``None`` as a value removes one. Checked when saved.
    * ``by_api`` — an API's own fields, applied only when that API is used
      (``{"responses": {"store": False}}``), merged by API.
    * ``role`` — the first message's role (default ``user``).

    Returns the saved prompt."""
    for k, v in (("prompt", text), ("options", options), ("by_api", by_api), ("role", role)):
        if v is not None:
            fields[k] = v
    return call("prompts.save", name=name, fields=fields)


def remove(name: str) -> Dict[str, Any]:
    """Delete a saved prompt."""
    return call("prompts.remove", name=name)


def activate(name: str) -> Dict[str, Any]:
    """Make a saved prompt the active one (copies it to ``$$``)."""
    return call("prompts.activate", name=name)
