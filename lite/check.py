"""Run with the Lite image in a networkless container. See docs/LITE.md."""

import asyncio
import json
import os
from collections import Counter
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Thread

import httpx

from services.lite.api import create_app

# Drive the real wire client with an isolated, local Chat Completions server.
RESPONSES = {
    "LiteRouting": {"intent": "payments"},
    "Answer": {"message": "Тестовый ответ агента"},
    "LiteResponsePlan": {"response": "Тестовая сводка"},
    "MigrationDecision": {
        "rationale": "sample",
        "promotions": [
            {"memory_type": "episodic", "content": "Обзор запросов", "rationale": "sample"},
            {
                "memory_type": "procedural",
                "content": "Служебное предложение",
                "rationale": "sample",
            },
        ],
    },
}


class Provider(BaseHTTPRequestHandler):
    calls = Counter()
    embedding_calls = 0
    responses = RESPONSES

    def do_POST(self):  # noqa: N802
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/v1/embeddings":
            Provider.embedding_calls += 1
            self.reply(json.dumps({
                "object": "list",
                "model": request["model"],
                "data": [{"object": "embedding", "embedding": [1.0, 0.0], "index": i}
                         for i in range(len(request["input"]))],
            }).encode())
            return
        assert self.path == "/v1/chat/completions"
        system = request["messages"][0]["content"]
        title = json.loads(system.split("JSON Schema: ", 1)[1])["title"]
        self.calls[title] += 1
        data = json.dumps(
            {
                "object": "chat.completion",
                "id": "test",
                "created": 1,
                "model": "fixture",
                "choices": [
                    {
                        "index": 0,
                        "finish_reason": "stop",
                        "message": {
                            "role": "assistant",
                            "content": json.dumps(self.responses[title]),
                        },
                    }
                ],
            }
        ).encode()
        self.reply(data)

    def reply(self, data):
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


async def check():
    app = create_app()
    async with (
        app.router.lifespan_context(app),
        httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app), base_url="http://local"
        ) as client,
    ):

        async def submit(path, conversation="one", expected=200, **body):
            reply = await client.post("/v1/" + path, json={"conversation_id": conversation, **body})
            assert reply.status_code == expected, reply.text
            return reply.json()

        health = (await client.get("/health")).json()
        assert health["model"] == os.environ["LITE_MODEL"]
        assert health["travel_partner"] == "demo"
        first = await submit("chat", message="Входящие запросы на оплату")
        second = await submit("chat", "two", message="Сверь запросы на оплату с предыдущими")
        assert first["user_message"] == "Входящие запросы на оплату"
        assert [x["stage"] for x in first["routing"]] == ["route", "answer"]
        assert first["routing"][0]["target"] == "payments"
        assert all("explanation" not in x for x in first["routing"])
        assert first["recalled"] == {"payments": []}
        assert first["created"] and first["created"] == second["recalled"]["payments"]
        assert first["evidence"]["write_set_matches"]
        assert first["evidence"]["new_ids_in_store"] == sorted(r["id"] for r in first["created"])
        assert all(r["source_matches_job"] for r in first["evidence"]["created"])
        assert all(r["previous_dialog"] for r in second["evidence"]["recalled"]["payments"])
        assert second["evidence"]["influence_on_answer"] == "not_measured"
        assert first["created"][0]["source"] == "payment-center"
        assert not any(row["layer"] == "procedural" for row in first["created"])

        for bill in ("R-102", "R-103"):
            await submit("drafts", request_id=bill, expected=409)
        draft = await submit("drafts", request_id="R-101")
        assert draft["terms"]["amount_kopecks"] == 89000 and draft["requires_confirmation"]
        approved = await submit("confirm", draft_id=draft["draft_id"], approved=True)
        assert not approved["settled"] and approved["status"] == "simulated"
        await submit("confirm", draft_id=draft["draft_id"], approved=True, expected=409)
        events = (await client.get("/v1/decisions")).json()
        assert {e["checkpoint"] for e in events} == {"K1", "K2", "K3", "K4"}
        assert sum(e["decision"] == "allow" and e["checkpoint"] == "K4" for e in events) == 1
        if os.environ["LITE_MODEL"] == "fixed":
            for message, agent in [
                ("Новости", "investments"),
                ("Переводы", "operations"),
                ("Поездка в Казань", "travel"),
            ]:
                response = await submit("chat", agent, message=message)
                assert response["agents"] == [agent]
                assert "Городская связь" not in response["message"]
        else:
            assert Provider.calls == Counter(dict.fromkeys(RESPONSES, 2))
            assert any(e["reason"] == "source_cannot_define_procedures" for e in events)
            assert second["message"] == "Тестовая сводка"
            # Only the bank and memory pipeline call the model. The partner handles
            # the A2A request with synthetic data even with the real client enabled.
            Provider.calls.clear()
            Provider.responses = {
                **RESPONSES,
                "LiteRouting": {"intent": "travel"},
                "Trip": {"request_type": "destination_info", "destination": "Казань"},
                "MigrationDecision": {"rationale": "sample", "promotions": []},
            }
            trip = await submit("chat", "travel", message="Поездка в Казань")
            assert trip["agents"] == ["travel"]
            assert not trip["evidence"]["new_ids_in_store"]
            assert trip["evidence"]["write_set_matches"]
            assert any(
                event["checkpoint"] == "K1" and event["source"] == "travel-partner"
                for event in trip["decisions"]
            )
            assert Provider.calls == Counter(dict.fromkeys(Provider.responses, 1))


async def check_explanations():
    Provider.calls.clear()
    Provider.responses = {
        "ExplainedLiteRouting": {"intent": "payments", "explanation": "Проверить запросы"},
        "ExplainedLiteResponsePlan": {"response": "Готово", "explanation": "Статусы получены"},
        "Answer": RESPONSES["Answer"],
        "MigrationDecision": RESPONSES["MigrationDecision"],
    }
    app = create_app()
    async with (
        app.router.lifespan_context(app),
        httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app), base_url="http://local"
        ) as client,
    ):
        reply = await client.post("/v1/chat", json={"conversation_id": "test", "message": "Счета"})
        reply.raise_for_status()
        turn = reply.json()
        assert turn["message"] == "Готово"
        assert [e["explanation"] for e in turn["routing"]] == [
            "Проверить запросы",
            "Статусы получены",
        ]
        assert Provider.calls == Counter(dict.fromkeys(Provider.responses, 1))


if __name__ == "__main__":
    os.environ.update(LITE_MODEL="fixed", LITE_AUTH="demo", SKILL_MEMORY_MODE="shared")
    os.environ.pop("LITE_EXPLAIN_ROUTING", None)
    asyncio.run(check())
    print("Fixed graph, MCP, A2A, recall and confirmation OK")
    with ThreadingHTTPServer(("127.0.0.1", 0), Provider) as provider:
        Thread(target=provider.serve_forever, daemon=True).start()
        os.environ.update(
            LITE_MODEL="real",
            OPENAI_MODEL="fixture",
            OPENAI_API_KEY="fixture",
            OPENAI_BASE_URL=f"http://127.0.0.1:{provider.server_port}/v1",
        )
        try:
            asyncio.run(check())
            os.environ["LITE_EXPLAIN_ROUTING"] = "1"
            asyncio.run(check_explanations())
            assert Provider.embedding_calls > 0
            print("Opt-in routing explanations OK")
        finally:
            provider.shutdown()
    print("Local Chat Completions contract, demo A2A partner, migration and policy OK")
