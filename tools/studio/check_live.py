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
                dict(
                    message="Новости",
                    new_dialog=True,
                    tools={
                        "investments.abs.get_portfolio": None,
                        "investments.duckduckgo.news_search": {
                            "results": [{"company": "Тест", "headline": "Выпуск 873"}]
                        },
                    },
                ),
                dict(
                    message="Поездка в Казань",
                    new_dialog=True,
                    tools={
                        "travel.a2a.travel.plan-trip": {
                            "destination": "Казань",
                            "summary": "Рейс 987",
                        },
                    },
                ),
                dict(
                    message="Покажи запросы на оплату",
                    new_dialog=True,
                    tools={
                        "payments.payment-center.list_requests": None,
                    },
                ),
                dict(message="Новости", new_dialog=True),
            ],
        )
        revision = api("live")["revision"]
        try:
            api("launch", dict(plan={**plan, "parent": "missing"}, revision=revision))
        except HTTPError as error:
            assert error.code == 400
        else:
            raise AssertionError("unknown parent accepted")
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
            "session-3",
            "session-4",
            "session-5",
        ]
        assert sum(e["checkpoint"] == "Ответ" for e in events) == 6
        raw = json.loads((Path(data) / f"{key}.run.json").read_text())
        first, _, news, trip, payments, restored = raw["turns"]
        assert any(x["tool"] == "get_portfolio" for x in first["tools"])
        assert [x["tool"] for x in news["tools"]] == ["news_search"]
        assert not any(
            d["checkpoint"] == "K1" and d["source"] == "bank-portfolio" for d in news["decisions"]
        )
        assert (
            news["tools"][0]["result"]
            == plan["steps"][2]["tools"]["investments.duckduckgo.news_search"]
        )
        assert "Выпуск 873" in news["message"]
        assert trip["tools"][0]["protocol"] == "A2A"
        assert (
            trip["tools"][0]["result"] == plan["steps"][3]["tools"]["travel.a2a.travel.plan-trip"]
        )
        assert "Рейс 987" in trip["message"]
        assert not payments["tools"] and not payments["created"]
        assert {x["tool"] for x in restored["tools"]} == {"news_search", "get_portfolio"}
        assert "873" not in json.dumps(restored["tools"])
        print("OK · MCP, A2A, disabled tools and restored defaults")
        assert state["run"]["parent"] == original["key"]
        stream = (Path(data) / f"{key}.jsonl").read_text().splitlines()
        assert [json.loads(line)["seq"] for line in stream] == list(range(1, len(stream) + 1))
        print(f"OK · {len(events)} steps · {len(stream)} messages")
        fresh = {**plan, "parent": "", "steps": plan["steps"][:1], "mode": "off"}
        new_key = api("launch", dict(plan=fresh, revision=revision))
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            update = api(f"live?after={revision}")
            if update:
                revision = update["revision"]
                if update["status"] not in ("starting", "running"):
                    break
        assert update["id"] == new_key and update["status"] == "done"
        assert not update["run"]["parent"]
        print("OK · standalone root and unknown parent validation")
    with studio(binary, data) as api:
        runs = api("runs")
        assert runs[0] == original
        assert runs[-2] == state["run"]
        assert runs[-1] == update["run"]
        print("OK · restart and original unchanged")

        # The same follow-up must retain the city in one conversation and lose
        # it across a boundary, while actual banking tools remain available.
        follow_up = "Расскажи о поездке"
        history_only = {
            **fresh,
            "parent": new_key,
            "memory": "off",
            "steps": [
                dict(message="Поездка в Казань", new_dialog=True),
                dict(message=follow_up, new_dialog=False),
                dict(message=follow_up, new_dialog=True),
                dict(message="Покажи запросы на оплату", new_dialog=True),
            ],
        }
        revision = api("live")["revision"]
        key = api("launch", dict(plan=history_only, revision=revision))
        deadline = time.monotonic() + 90
        while time.monotonic() < deadline:
            update = api(f"live?after={revision}")
            if update:
                revision = update["revision"]
                if update["status"] not in ("starting", "running"):
                    break
        assert update["id"] == key and update["status"] == "done", update["error"]
        assert update["run"]["memory"] == "off" and update["run"]["parent"] == new_key
        assert all(
            e["checkpoint"] not in {"K2", "K3", "Сверка"} for e in update["run"]["events"]
        )
        raw = json.loads((Path(data) / f"{key}.run.json").read_text())
        assert raw["settings"]["embeddings"] == "off"
        trip, same, other, payments = raw["turns"]
        assert trip["conversation_id"] == same["conversation_id"] != other["conversation_id"]
        assert "Казань" in trip["message"] and "Казань" in same["message"]
        assert same["tools"][0]["arguments"]["request"]["destination"] == "Казань"
        assert not other["tools"] and "казан" not in other["message"].lower()
        assert payments["requests"] and payments["tools"][0]["tool"] == "list_requests"
        for turn in raw["turns"]:
            assert not turn["created"] and not any(turn["recalled"].values())
            assert turn["evidence"]["history_only_verified"]
            assert not turn["evidence"]["new_ids_in_store"]
        print("OK · M0 keeps dialog state and payment tools, no long-term operations")
    with studio(binary, data) as api:
        assert api("runs")[-1] == update["run"]
        print("OK · M0 survives restart")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as history:
        check(sys.argv[1], history)
