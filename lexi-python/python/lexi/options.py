"""Common options: one name per meaning across APIs (``lexi options``).

``max_output_tokens``, ``temperature``, ``reasoning``, ``system``, … are the
same names for every provider; each API definition says which of its fields
carries each one (Anthropic's ``max_tokens``, OpenAI's ``max_output_tokens``).
Pass them as ``options=`` to :func:`lexi.respond` (and ``stream``, ``submit``,
``prepare``), or save them with a prompt (:func:`lexi.prompts.save`).
"""

from __future__ import annotations

from typing import Any, Dict, List, Optional

from ._admin import call


def list(api: Optional[str] = None) -> List[Dict[str, Any]]:
    """Every common option: ``[{name, type, description, flag, …, apis: {api:
    field or None}}]`` — the field each API definition (or just ``api``) sends
    it as; ``None`` means that API ignores it."""
    return call("options.list", api=api)


def show(
    provider: Optional[str] = None,
    model: Optional[str] = None,
    output: Optional[str] = None,
    *,
    api: Optional[str] = None,
) -> Dict[str, Any]:
    """What each option is for ``provider``'s ``model`` (else its default for
    ``output``): ``{provider, model, api, options: [{name, sent_as, minimum?,
    maximum?, default?, enum?, from}]}`` — ``sent_as`` is the field, or ``None``
    when this API doesn't carry the option. With ``api=`` instead of a
    provider, for that API definition alone (no provider, model or catalog
    limit): ``{api, options}``."""
    if api is not None:
        if provider is not None or model is not None or output is not None:
            raise ValueError("give a provider (with model/output), or api=, not both")
        return call("options.show_api", api=api)
    if provider is None:
        raise ValueError("give a provider, or api=")
    return call("options.show", provider=provider, model=model, output=output)
