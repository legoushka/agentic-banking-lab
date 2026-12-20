"""End-to-end check with local Docker, no provider and a temporary history."""

import json
import os
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener


@contextmanager
def studio(binary, data):
    env = {**os.environ, "STUDIO_PORT": "0", "STUDIO_DATA": data}
    process = subprocess.Popen([binary], env=env, stdout=subprocess.PIPE, text=True)
    try:
        url = process.stdout.readline().strip().split()[-1]
        local = build_opener(ProxyHandler({}))

        def api(endpoint, body=None):
            request = Request(url + "/api/" + endpoint)
            if body is not None:
                request.add_header("Origin", url)
                request.add_header("X-Studio", token)
                request.add_header("Content-Type", "application/json")
                request.data = json.dumps(body).encode()
            with local.open(request, timeout=20) as response:
                return None if response.status == 204 else json.load(response)

        token = api("session")["token"]
        yield api
    finally:
        process.terminate()
        process.wait(timeout=10)


def check(binary, data):
    with studio(binary, data) as api:
        original = api("runs")[0]
        plan = dict(
            name="Смена диалога",
            parent=original["key"],
            model="fixed",
            memory="shared",
            policy="origin-v1",
            mode="read-only",
            steps=[
                dict(message="Сделай обзор", new_dialog=True),
                dict(message="Счета", new_dialog=False),
                dict(message="Новости", new_dialog=True),
            ],
        )
        revision = api("live")["revision"]
        for cancel in (True, False):
            request = dict(plan=plan, revision=revision)
            key = api("launch", request)
            if cancel:
                try:
                    api("launch", request)
                except HTTPError as error:
                    assert error.code == 409
                else:
                    raise AssertionError("duplicate launch accepted")
                assert api("cancel/" + key, {})
            deadline = time.monotonic() + 90
            while time.monotonic() < deadline:
                state = api(f"live?after={revision}")
                if not state:
                    continue
                assert state["id"] == key and state["revision"] > revision
                revision = state["revision"]
                if state["status"] not in ("starting", "running"):
                    break
            assert state["status"] == ("cancelled" if cancel else "done"), state["error"]

        events = state["run"]["events"]
        assert [e["dialog"] for e in events if e["checkpoint"] == "Запрос"] == [
            "session-1",
            "session-1",
            "session-2",
        ]
        assert sum(e["checkpoint"] == "Ответ" for e in events) == 3
        assert state["run"]["parent"] == original["key"]
        stream = (Path(data) / f"{key}.jsonl").read_text().splitlines()
        assert [json.loads(line)["seq"] for line in stream] == list(range(1, len(stream) + 1))
        print(f"OK · {len(events)} steps · {len(stream)} messages")
    with studio(binary, data) as api:
        runs = api("runs")
        assert runs[0] == original
        assert runs[-1] == state["run"]
        print("OK · restart and original unchanged")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as history:
        check(sys.argv[1], history)
