"""Coding agents as session participants (``lexi agents``;
``docs/agent-design.md``).

An agent — Claude Code — runs as its own command, signed in the way you
signed in to it (``claude auth login``), and works on a session's message in
the session's workspace folder: ``lexi.sessions.new(["claude-code",
"anthropic"], workspace=".")``.
"""

from __future__ import annotations

from typing import Any, Dict, List

from ._admin import call


def list() -> List[Dict[str, Any]]:
    """The coding agents Lexi can run: ``[{name, title, installed, version,
    signed_in, providers, setup}]`` — whether each is installed and signed in
    (from its own version and sign-in checks; nothing is paid for), and the
    providers that use it."""
    return call("agents.list")
