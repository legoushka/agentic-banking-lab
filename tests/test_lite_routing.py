from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from pydantic import ValidationError

from services.common.skill_contract import Experiment
from services.lite.assistant import LiteGraph, LiteRouting
from services.lite.model import FixedModel
from services.lite.routing import RoutingLog


@pytest.mark.parametrize("explain", [True, False])
async def test_public_decisions_and_delegations(explain):
    choices = iter([{"intent": "operations"}, {"next_agent": "investments"}, {"response": "ok"}])

    async def generate(schema, **kwargs):
        assert ("explanation" in schema.model_fields) == explain
        if not explain and kwargs["operation"] == "route_skill":
            assert schema is LiteRouting
        return schema(**next(choices), **({"explanation": "Обзор счетов"} if explain else {}))

    log = RoutingLog(SimpleNamespace(generate_json=generate), explain)
    history = SimpleNamespace(
        last_skill=AsyncMock(return_value="payments"),
        conversation_messages=AsyncMock(return_value=[{"content": "private-history"}]),
        store_turn=AsyncMock(),
    )
    agents = {
        kind: SimpleNamespace(
            identity=kind, run=AsyncMock(return_value={"response": "ok", "data": {}})
        )
        for kind in ("operations", "investments")
    }
    graph = LiteGraph(log, history, agents)
    graph.abs_mcp_mode = "secure"
    result = await graph.ainvoke(
        {
            "user_id": "customer",
            "conversation_id": "dialog",
            "message": "Обзор",
            "experiment": Experiment(run_id="test"),
            "access_token": "",
        }
    )
    assert result["response"] == "ok"
    assert [e["stage"] for e in log.events] == ["route", "delegate", "answer"]
    assert [e["target"] for e in log.events] == ["operations", "investments", None]
    assert log.events[0]["previous_skill"] == "payments"
    assert all(("explanation" in e) == explain for e in log.events)
    assert "private-history" not in str(log.events)
    assert all(a.run.await_args.args[0].message == "Обзор" for a in agents.values())


async def test_fixed_rule_and_no_free_text():
    log = RoutingLog(FixedModel(), True)
    await log.generate_json(
        LiteRouting,
        operation="route_skill",
        payload={"message": "Финансовые новости", "previous_skill": None},
        instructions="",
    )
    assert log.events == [
        {
            "stage": "route",
            "target": "investments",
            "previous_skill": None,
            "rule": "investments_keyword",
        }
    ]


async def test_no_invalid_explanation_in_receipt():
    async def generate(schema, **kwargs):
        return schema(intent="investments", explanation="  ")

    log = RoutingLog(SimpleNamespace(generate_json=generate), True)
    with pytest.raises(ValidationError):
        await log.generate_json(
            LiteRouting,
            operation="route_skill",
            payload={"message": "Новости", "previous_skill": None},
            instructions="",
        )
    assert log.events == []


@pytest.mark.parametrize("enabled", [True, False])
def test_explanation_mode_is_opt_in(monkeypatch, enabled):
    import sys

    from scripts import lite

    monkeypatch.setattr(sys, "argv", ["lite.py"] + (["--explain-routing"] if enabled else []))
    command = lite.command(lite.parse_args(), "demo")
    assert ("LITE_EXPLAIN_ROUTING=1" in command) == enabled


@pytest.mark.parametrize("capture", [False, True])
async def test_reasoning_is_opt_in_and_limited_to_validated_attempt(monkeypatch, capture):
    from services.common.llm import LLMClient

    monkeypatch.setenv("OPENAI_API_KEY", "fixture")
    client = LLMClient("unit")
    attempts = []

    async def create(**request):
        attempts.append(request)
        msg = SimpleNamespace(
            content="bad" if len(attempts) == 1 else '{"intent":"operations"}',
            reasoning_content="first-private" if len(attempts) == 1 else "last-private",
        )
        return SimpleNamespace(
            choices=[SimpleNamespace(message=msg)],
            usage=SimpleNamespace(completion_tokens_details=SimpleNamespace(reasoning_tokens=14)),
        )

    client.client.chat.completions.create = create
    log = RoutingLog(client, capture=capture)
    result = await log.generate_json(
        LiteRouting,
        operation="route_skill",
        payload={"message": "Счета", "previous_skill": None},
        instructions="",
    )
    await client.client.close()
    assert result.model_dump() == {"intent": "operations"}
    assert "private" not in str(attempts)
    assert "first-private" not in str(log.events)
    assert ("provider" in log.events[0]) == capture
    if capture:
        data = log.events[0]["provider"]
        assert (data["reasoning_content"], data["reasoning_tokens"], data["attempt"]) == (
            "last-private",
            14,
            2,
        )


@pytest.mark.parametrize("kind", ["reasoning", "prompts"])
def test_capture_flag(monkeypatch, kind):
    import sys

    from scripts import lite

    monkeypatch.setattr(sys, "argv", ["lite.py", f"--capture-{kind}"])
    assert f"LITE_CAPTURE_{kind.upper()}=1" in lite.command(lite.parse_args(), "demo")
    for option in ("--ui", "--fixed"):
        monkeypatch.setattr(sys, "argv", ["lite.py", f"--capture-{kind}", option])
        with pytest.raises(SystemExit):
            lite.parse_args()
