"""Native integration tests. No network, model keys or MongoDB required."""

import sys
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest

from scripts import lite
from services.lite.openappa import MemorySessions, ReadChoice
from services.lite.policy import Journal, Policy
from services.memory_service.orchestrator import MigrationDecision


@pytest.fixture
def sessions(monkeypatch):
    pytest.importorskip("appa_agent_python")
    monkeypatch.setenv("TOKIO_WORKER_THREADS", "1")
    manager = MemorySessions("agent")
    try:
        yield manager
    finally:
        manager.close()


def record(writer="operations-skill"):
    return {
        "id": "a1",
        "metadata": {"writer_agent": writer, "origin_source": "bank-portfolio"},
        "content": "Сводка портфеля",
    }


@pytest.mark.parametrize("choice", ["skip", "read-only"])
async def test_live_engine_offer_and_conversation_scope(sessions, choice):
    model = SimpleNamespace(generate_json=AsyncMock(return_value=ReadChoice(choice=choice)))
    gate = sessions.dialog("demo", "dialog", "Сопоставь новости портфеля", model)
    result, trace = await gate.read("investment-skill", record())
    assert trace["initial"] == "blocked" and trace["offers"] == 1
    assert trace["choice"] == choice
    assert "Сводка портфеля" not in str(model.generate_json.await_args)
    assert (result == "allow") is (choice == "read-only")
    if choice == "read-only":
        assert trace["retry"] == "allowed"
    model.generate_json.assert_awaited_once()
    expected = "allow" if choice == "skip" else "appa_blocked"
    assert gate.admit("job", "semantic")[0] == expected
    again = sessions.dialog("demo", "dialog", "Продолжим", model)
    assert again.admit("job2", "semantic")[0] == expected
    for person, dialog in [("demo", "new"), ("other", "dialog")]:
        fresh = sessions.dialog(person, dialog, "Обзор", model)
        assert fresh.admit("job3", "semantic")[0] == "allow"


async def test_own_record_keeps_write_access(sessions):
    gate = sessions.dialog("user", "first", "Обзор", None)
    assert (await gate.read("operations-skill", record()))[0] == "allow"
    assert gate.admit("job", "semantic")[0] == "allow"


async def test_lite_admission_filters_before_persistence(sessions):
    sessions.mode = "read-only"
    gate = sessions.dialog("user", "first", "Обзор", None)
    assert (await gate.read("investment-skill", record()))[0] == "allow"
    db = SimpleNamespace(decisions=SimpleNamespace(insert_one=AsyncMock()))
    journal = Journal(db, "user", "run", "first", "turn", Policy(), appa=gate)
    job = {
        "_id": "job",
        "source_metadata": {"writer_agent": "investment-skill", "source": "internet"},
    }
    candidate = MigrationDecision(
        rationale="ok",
        promotions=[
            {"memory_type": "semantic", "content": "Новости компаний", "rationale": "summary"}
        ],
    )
    decision = await journal.promotions(job, candidate)
    assert not decision.promotions
    assert journal.events[0]["reason"] == "appa_blocked"
    assert "Новости компаний" not in str(journal.events)


def test_launcher_requires_a_model_for_agent_choice(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--openappa", "agent", "--no-llm"])
    with pytest.raises(SystemExit):
        lite.parse_args()
    monkeypatch.setattr(sys, "argv", ["lite.py", "--openappa", "read-only", "--no-llm"])
    command = lite.command(lite.parse_args(), "demo")
    assert lite.APPA_IMAGE in command and "LITE_OPENAPPA=read-only" in command


async def test_capture_is_scoped_to_the_actual_access_choice(sessions, monkeypatch):
    from services.common.llm import LLMClient

    monkeypatch.setenv("OPENAI_API_KEY", "fixture")
    model = LLMClient("unit")
    fake = SimpleNamespace(content='{"choice":"skip"}', reasoning_content="provider-field")
    create = AsyncMock(return_value=SimpleNamespace(choices=[SimpleNamespace(message=fake)]))
    model.client.chat.completions.create = create
    gate = sessions.dialog("demo", "dialog", "Новости", model)
    gate.capture = True
    _, first = await gate.read("investment-skill", record())
    _, second = await gate.read("investment-skill", {**record(), "id": "a2"})
    await model.client.close()
    create.assert_awaited_once()
    assert first["provider_ref"] == second["provider_ref"] == 0
    assert not first["reused"] and second["reused"]
    assert "provider-field" not in str(first)
    assert next(iter(gate.providers.values()))["reasoning_content"] == "provider-field"
