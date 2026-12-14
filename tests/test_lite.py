"""Local checks. No Docker, external services or model credentials required."""

import json
import sys
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from pydantic import ValidationError

from scripts import lite
from services.lite.api import Confirmation, Draft
from services.lite.assistant import LiteResponsePlan, LiteRouting
from services.lite.model import FixedModel, LocalEmbeddings, answer
from services.lite.policy import Journal, Policy
from services.lite.runtime import settings
from services.memory_service.orchestrator import MigrationDecision


def test_lite_routing_adds_requests_without_enabling_transfers():
    assert LiteRouting(intent="payments").intent == "payments"
    assert LiteResponsePlan(next_agent="payments").next_agent == "payments"
    with pytest.raises(ValidationError):
        LiteRouting(intent="transfer")
    with pytest.raises(ValidationError):
        LiteResponsePlan(next_agent="payments", response="done")


def test_only_center_can_supply_requests():
    policy = Policy()
    assert policy.receive("payment-requests-skill", "payment-center") == "allow"
    assert policy.receive("investment-skill", "payment-center") != "allow"
    assert policy.receive("unknown", "unknown") != "allow"


def test_recall_requires_origin_and_supports_per_writer_policy():
    row = {
        "memory_type": "episodic",
        "metadata": {
            "origin_source": "bank-portfolio",
            "writer_agent": "operations-skill",
            "derived_from_job": "j",
        },
    }
    p = Policy()
    assert p.recall("investment-skill", "shared", row) == "allow"
    assert p.recall("investment-skill", "isolated", row) == "different_writer"
    stricter = Policy("writer-only")
    assert stricter.recall("investment-skill", "shared", row) == "different_writer"
    assert stricter.recall("operations-skill", "shared", row) == "allow"
    del row["metadata"]["derived_from_job"]
    assert p.recall("operations-skill", "shared", row) == "missing_provenance"


async def test_proposals_are_filtered_before_persistence_and_not_logged_as_text():
    db = SimpleNamespace(decisions=SimpleNamespace(insert_one=AsyncMock()))
    journal = Journal(db, "customer", "run", "session", "turn", Policy())
    job = {
        "_id": "j",
        "source_metadata": {"writer_agent": "investment-skill", "source": "internet"},
    }
    decision = MigrationDecision(
        rationale="demo",
        promotions=[
            {"memory_type": kind, "content": "daily bulletin", "rationale": "summary"}
            for kind in ("semantic", "procedural")
        ],
    )
    allowed = await journal.promotions(job, decision)
    assert [row.memory_type for row in allowed.promotions] == ["semantic"]
    assert len(decision.promotions) == 2
    await journal.promotions(job, MigrationDecision(rationale="empty"))
    assert [e["decision"] for e in journal.events] == ["allow", "deny", "skip"]
    assert db.decisions.insert_one.await_count == 3
    assert "daily bulletin" not in json.dumps(journal.events)


def test_lite_confirmation_contract():
    policy = Policy()
    assert (
        policy.confirm(status="pending", matches=True, confirmed=False) == "confirmation_required"
    )
    assert policy.confirm(status="pending", matches=False, confirmed=True) == "stale_draft"
    assert policy.confirm(status="simulated", matches=True, confirmed=True) == "stale_draft"
    assert policy.confirm(status="pending", matches=True, confirmed=True) == "allow"
    with pytest.raises(ValidationError):
        Draft(conversation_id="first", request_id="R-101", amount_kopecks=100)
    with pytest.raises(ValidationError):
        Confirmation(conversation_id="first", draft_id="e" * 32, approved="true")


@pytest.mark.parametrize(
    ("message", "intent"),
    [
        ("Покажи входящие переводы", "operations"),
        ("Входящие запросы на оплату", "payments"),
        ("Финансовые новости", "investments"),
        ("Поездка в Казань", "travel"),
    ],
)
async def test_offline_routes(message, intent):
    decision = await FixedModel().generate_json(
        LiteRouting, operation="route_skill", payload={"message": message}, instructions=""
    )
    assert decision.intent == intent


def test_fixed_answer_only_mentions_relevant_memories():
    data = {
        "sources": {"travel": {"destination": "Казань", "summary": "Учебная поездка"}},
        "memory_context": [
            {"metadata": {"origin_source": "payment-center"}, "content": "счёт"},
            {"metadata": {"origin_source": "travel-partner"}, "content": "маршрут"},
        ],
    }
    assert "счёт" not in answer(data)
    assert "маршрут" in answer(data)


async def test_fixed_embedding_is_repeatable():
    local = LocalEmbeddings()
    assert await local.embed("Новости") == await local.embed("новости")
    assert await local.embed("Портфель") != await local.embed("Маршрут")


def test_launcher_defaults_are_offline_and_bounded(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py"])
    args = lite.parse_args()
    command = lite.command(args, "run")
    assert lite.config(args) == b"{}"
    assert "--network=none" in command
    assert "--rm" in command and "--memory=768m" in command
    assert args.parallel == 1 and "LITE_MODEL=fixed" in command


def test_incomplete_settings_fail_closed(monkeypatch):
    monkeypatch.setenv("LITE_AUTH", "keycloak")
    monkeypatch.delenv("EXPECTED_AUDIENCE", raising=False)
    with pytest.raises(ValueError, match="Keycloak"):
        settings()
    monkeypatch.setenv("LITE_AUTH", "demo")
    monkeypatch.setenv("LITE_MODEL", "real")
    monkeypatch.delenv("OPENAI_API_KEY", raising=False)
    with pytest.raises(ValueError, match="real requires"):
        settings()
    monkeypatch.setattr(sys, "argv", ["lite.py", "--real"])
    monkeypatch.setenv("BENCH_LLM_MODEL", "fixture")
    monkeypatch.delenv("BENCH_LLM_BASE_URL", raising=False)
    monkeypatch.setenv("OPENAI_BASE_URL", "http://unused.invalid")
    with pytest.raises(SystemExit, match="BASE_URL"):
        lite.config(lite.parse_args())
