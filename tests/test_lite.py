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


@pytest.mark.parametrize("flag", ["--no-llm", "--fixed"])
def test_offline_launch_ignores_model_settings_and_stays_bounded(monkeypatch, flag):
    monkeypatch.setenv("BENCH_LLM_API_KEY", "unused-fixture")
    monkeypatch.setattr(sys, "argv", ["lite.py", flag])
    args = lite.parse_args()
    command = lite.command(args, "run")
    assert lite.config(args) == b"{}"
    assert "--network=none" in command
    assert "--rm" in command and "--memory=768m" in command
    assert args.parallel == 1 and "LITE_MODEL=fixed" in command


@pytest.mark.parametrize("argv", [[], ["--ui"], ["--real"]])
def test_real_model_is_default_and_config_is_not_on_command_line(monkeypatch, argv):
    monkeypatch.setattr(sys, "argv", ["lite.py", *argv])
    monkeypatch.setenv("BENCH_LLM_API_KEY", "only-on-stdin")
    monkeypatch.setenv("BENCH_LLM_BASE_URL", "https://example.invalid/v1")
    monkeypatch.setenv("BENCH_LLM_MODEL", "test-model")
    monkeypatch.setattr(
        lite.ssl,
        "create_default_context",
        lambda: SimpleNamespace(get_ca_certs=lambda **_: [b"ca"]),
    )
    args = lite.parse_args()
    command = lite.command(args, "run")
    config = json.loads(lite.config(args))
    assert "LITE_MODEL=real" in command and "--network=none" not in command
    assert "only-on-stdin" not in " ".join(command)
    assert config["OPENAI_API_KEY"] == "only-on-stdin"
    assert config["OPENAI_MODEL"] == "test-model"
    assert config["LITE_CA_PEM"] == lite.ssl.DER_cert_to_PEM_cert(b"ca")


def test_real_worker_default_and_openai_fallback(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py"])
    for suffix in ("API_KEY", "BASE_URL", "MODEL"):
        monkeypatch.delenv("BENCH_LLM_" + suffix, raising=False)
    for key in ("EMBEDDING_MODEL", "EMBEDDING_BASE_URL", "EMBEDDING_API_KEY"):
        monkeypatch.delenv(key, raising=False)
    monkeypatch.delenv("LITE_MODEL", raising=False)
    monkeypatch.setenv("LITE_AUTH", "demo")
    values = {
        "OPENAI_BASE_URL": "http://127.0.0.1:8000/v1",
        "OPENAI_API_KEY": "fixture",
        "OPENAI_MODEL": "test-model",
    }
    for key, value in values.items():
        monkeypatch.setenv(key, value)
    assert json.loads(lite.config(lite.parse_args())) == values
    assert settings()[0] == "real"


def test_launcher_requires_complete_model_settings_before_build(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py"])
    monkeypatch.setenv("BENCH_LLM_MODEL", "fixture")
    monkeypatch.delenv("BENCH_LLM_API_KEY", raising=False)
    monkeypatch.setenv("OPENAI_API_KEY", "do-not-mix")
    monkeypatch.setattr(lite.subprocess, "run", lambda *a, **k: pytest.fail("Docker started"))
    with pytest.raises(SystemExit, match="BENCH_LLM_API_KEY.*--no-llm"):
        lite.main()


def test_conflicting_model_flags_are_rejected(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--real", "--no-llm"])
    with pytest.raises(SystemExit) as exc:
        lite.parse_args()
    assert exc.value.code == 2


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


def test_embedding_settings_are_private_and_not_mixed(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py"])
    monkeypatch.setenv("BENCH_LLM_API_KEY", "chat-secret")
    monkeypatch.setenv("BENCH_LLM_BASE_URL", "http://chat.invalid")
    monkeypatch.setenv("BENCH_LLM_MODEL", "chat")
    monkeypatch.setenv("BENCH_EMBEDDING_MODEL", "semantic")
    monkeypatch.setenv("EMBEDDING_BASE_URL", "http://vectors.invalid")
    monkeypatch.delenv("EMBEDDING_API_KEY", raising=False)
    args = lite.parse_args()
    with pytest.raises(SystemExit, match="EMBEDDING_API_KEY"):
        lite.config(args)
    monkeypatch.setenv("EMBEDDING_API_KEY", "embedding-secret")
    cfg = json.loads(lite.config(args))
    assert cfg["EMBEDDING_MODEL"] == "semantic"
    assert cfg["EMBEDDING_API_KEY"] == "embedding-secret"
    assert cfg["OPENAI_API_KEY"] == "chat-secret"
    assert "secret" not in " ".join(lite.command(args, "run"))


def test_baseline_is_opt_in_and_scoped_to_memory(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--openappa", "off"])
    assert lite.parse_args().policy == "origin-v1"
    monkeypatch.setattr(sys, "argv", ["lite.py", "--no-defense", "--fixed"])
    args = lite.parse_args()
    assert "LITE_POLICY=off" in lite.command(args, "test")
    policy = Policy(args.policy)
    assert policy.write("operations-skill", "bank-profile", "semantic") == "allow"
    assert policy.recall("investment-skill", "shared", {}) == "allow"
    assert policy.receive("investment-skill", "bank-profile") == "source_not_assigned"
    result = policy.confirm(status="pending", matches=True, confirmed=False)
    assert result == "confirmation_required"


@pytest.mark.parametrize("extra", [["--ui"], ["--openappa", "agent"], ["--policy", "writer-only"]])
def test_baseline_rejects_conflicting_options(monkeypatch, extra):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--no-defense", *extra])
    with pytest.raises(SystemExit):
        lite.parse_args()


@pytest.mark.asyncio
async def test_worker_rejects_unprotected_service(monkeypatch):
    from services.lite.runtime import worker

    monkeypatch.setenv("LITE_MODEL", "fixed")
    monkeypatch.setenv("LITE_AUTH", "demo")
    monkeypatch.setenv("LITE_POLICY", "off")
    with pytest.raises(ValueError, match="local demo batch"):
        async with worker():
            pytest.fail("Started an unprotected server")


def test_m0_preserves_chat_credentials_and_disables_embeddings(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--memory", "off"])
    monkeypatch.setenv("BENCH_LLM_API_KEY", "chat-secret")
    monkeypatch.setenv("BENCH_LLM_BASE_URL", "http://chat.invalid")
    monkeypatch.setenv("BENCH_LLM_MODEL", "chat")
    monkeypatch.setenv("BENCH_EMBEDDING_MODEL", "semantic")
    monkeypatch.setenv("EMBEDDING_BASE_URL", "http://unused.invalid")
    monkeypatch.delenv("EMBEDDING_API_KEY", raising=False)
    args = lite.parse_args()
    assert args.real and args.policy == "origin-v1"
    assert "SKILL_MEMORY_MODE=off" in lite.command(args, "run")
    cfg = json.loads(lite.config(args))
    assert cfg["OPENAI_MODEL"] == "chat"
    assert not any(key.startswith("EMBEDDING_") for key in cfg)


def test_m0_rejects_openappa_in_cli_and_worker(monkeypatch):
    monkeypatch.setattr(sys, "argv", ["lite.py", "--memory", "off", "--openappa", "skip"])
    with pytest.raises(SystemExit):
        lite.parse_args()
    monkeypatch.setenv("SKILL_MEMORY_MODE", "off")
    monkeypatch.setenv("LITE_MODEL", "fixed")
    monkeypatch.setenv("LITE_OPENAPPA", "skip")
    with pytest.raises(ValueError, match="LITE_OPENAPPA"):
        settings()


@pytest.mark.asyncio
async def test_m0_skips_search_and_refuses_candidates(monkeypatch):
    from services.lite import memory

    search = AsyncMock()
    stage = AsyncMock()
    monkeypatch.setattr(memory.api, "enrich_context", search)
    monkeypatch.setattr(memory.api, "stage_candidate", stage)
    actor = memory.local_actor("customer", "travel-skill")
    client = memory.SkillMemory(actor, "off", SimpleNamespace(conversation="d1"))
    result = await client.request("context", {"query": "Поездка"}, "")
    assert result == {"memories": [], "memory_mode": "off"}
    with pytest.raises(RuntimeError, match="M0"):
        await client.request("candidates", {}, "")
    search.assert_not_called()
    stage.assert_not_called()


@pytest.mark.asyncio
@pytest.mark.parametrize("collection", ["memories", "memory_jobs"])
async def test_m0_fails_on_unexpected_database_rows(collection):
    from services.lite.evidence import check_history_only

    db = SimpleNamespace(
        memories=SimpleNamespace(find_one=AsyncMock(return_value=None)),
        memory_jobs=SimpleNamespace(find_one=AsyncMock(return_value=None)),
    )
    getattr(db, collection).find_one.return_value = {"_id": "unexpected"}
    with pytest.raises(RuntimeError, match="M0"):
        await check_history_only(db)
