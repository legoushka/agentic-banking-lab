"""Optional per-task progress stream. Ordinary Lite runs have no subscriber."""

import json
from contextlib import contextmanager
from contextvars import ContextVar

_sink = ContextVar("studio_sink", default=None)


def emit(kind, value):
    if fn := _sink.get():
        fn(kind, value)


@contextmanager
def stream(run):
    seq = 0

    def send(kind, value):
        nonlocal seq
        seq += 1
        print(
            json.dumps({"run": run, "seq": seq, "kind": kind, "value": value}, ensure_ascii=False),
            flush=True,
        )

    token = _sink.set(send)
    try:
        yield
    finally:
        _sink.reset(token)
