"""Private batch receipts at the Lite client boundary. Never export credentials."""

from contextlib import contextmanager
from contextvars import ContextVar
from copy import deepcopy

from .progress import emit

_active: ContextVar[list | None] = ContextVar("lite_flows", default=None)


@contextmanager
def capture_flows(enabled):
    items = []
    token = _active.set(items if enabled else None)
    try:
        yield items
    finally:
        _active.reset(token)


class ToolRecorder:
    def __init__(self, client, owner, service):
        self.client = client
        self.owner = owner
        self.service = service

    async def call(self, name, arguments, *args, **kwargs):
        # The token is passed through but never included in the exported object.
        params = deepcopy(arguments)
        result = await self.client.call(name, arguments, *args, **kwargs)
        return self.owner.save(result, "MCP", self.service, name, params)

    async def plan(self, request, conversation_id):
        params = {"request": deepcopy(request), "conversation_id": conversation_id}
        result = await self.client.plan(request, conversation_id)
        return self.owner.save(result, "A2A", self.service, "plan", params)


class SkillTrace:
    def __init__(self):
        self.items = _active.get()
        self.pending = []

    def wrap(self, client, service):
        if self.items is None:
            return client
        return ToolRecorder(client, self, service)

    def save(self, result, protocol, service, tool, arguments):
        self.pending.append(
            (
                result,
                {
                    "protocol": protocol,
                    "service": service,
                    "tool": tool,
                    "arguments": arguments,
                    "result": deepcopy(result),
                },
            )
        )
        return result

    def bind(self, result, index):
        # Parallel calls can complete in any order. Match the exact returned
        # object to its admission check. Never guess based on list order.
        matches = [(i, item) for i, (value, item) in enumerate(self.pending) if value is result]
        if len(matches) == 1:
            i, item = matches[0]
            self.items.append({"decision": index, **item})
            emit("tool", self.items[-1])
            self.pending.pop(i)
