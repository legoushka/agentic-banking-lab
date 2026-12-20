"""Per-turn Studio fixtures. None disconnects a tool before its transport is called."""

from contextlib import contextmanager
from contextvars import ContextVar

_current = ContextVar("studio_tools", default=None)


def rules(kind):
    prefix = kind + "."
    return {
        key[len(prefix) :]: value
        for key, value in (_current.get() or {}).items()
        if key.startswith(prefix)
    }


@contextmanager
def configure(overrides, catalog):
    allowed = {f"{kind}.{tool}" for kind, tools in catalog.items() for tool in tools}
    if not isinstance(overrides, dict) or set(overrides) - allowed:
        raise ValueError("Unknown Studio tool")
    if any(v is not None and not isinstance(v, dict) for v in overrides.values()):
        raise ValueError("Expected an object or null")
    token = _current.set(overrides)
    try:
        yield
    finally:
        _current.reset(token)


class EnabledClient:
    """Do not dispatch disconnected calls, including when tracing is disabled."""

    def __init__(self, client, prefix, disabled):
        self.client = client
        self.prefix = prefix
        self.disabled = disabled

    async def call(self, name, *args, **kwargs):
        if self.prefix + name in self.disabled:
            return None
        return await self.client.call(name, *args, **kwargs)

    async def plan(self, *args, **kwargs):
        if "a2a.travel.plan-trip" in self.disabled:
            return None
        return await self.client.plan(*args, **kwargs)
