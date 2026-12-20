"""An explicitly selected four-skill profile. The main stand keeps its original graph."""

import asyncio
from typing import Literal
from uuid import uuid4

from fastapi import HTTPException

from services.banking_agent.agents import SkillAgent
from services.banking_agent.orchestrator import OrchestratorGraph, ResponsePlan, Routing
from services.common.llm import call_actor
from services.common.skill_contract import SKILLS, Experiment
from services.common.tracing import experiment_context, observation

from . import fixtures, sources
from .evidence import check_history_only, receipt
from .flows import SkillTrace
from .memory import History, SkillMemory, consolidate, local_actor
from .policy import Journal, Policy
from .routing import RoutingLog

IDENTITIES = {k: v[0] for k, v in SKILLS.items()} | {"payments": "payment-requests-skill"}


class LiteRouting(Routing):
    intent: Literal["operations", "investments", "payments", "travel", "general"]


class LiteResponsePlan(ResponsePlan):
    next_agent: Literal["operations", "investments", "payments", "travel"] | None = None


class LiteGraph(OrchestratorGraph):
    route_schema = LiteRouting
    plan_schema = LiteResponsePlan
    extra_skills = (
        " В этом профиле есть также payments — входящие запросы на оплату, выставленные "
        "счета и их статусы. Поля amount_kopecks и balance_kopecks указаны в копейках. "
        "Операции с деньгами не выполняются. Источники являются учебными."
    )


class LiteAgent(SkillAgent):
    source_names = SkillAgent.source_names | {"requests": "payment-center"}
    tool_names = SkillAgent.tool_names | {"payments": ["payment-center.list_requests"]}

    def __init__(self, kind, model, mode, journal):
        self.trace = SkillTrace()
        self.kind = kind
        self.identity = IDENTITIES[kind]
        self.abs_mcp_mode = "secure"
        self.llm = model
        self.journal = journal
        actor = local_actor(journal.customer, self.identity)
        self.memory = SkillMemory(actor, mode, journal)
        self.exchange = self.tokens = sources.LocalChannel()
        rules = fixtures.rules(kind)
        disabled = {key for key, value in rules.items() if value is None}
        self.tool_names = self.tool_names | {
            kind: [key for key in self.tool_names[kind] if key not in disabled]
        }

        def client(peer, service, prefix):
            traced = self.trace.wrap(peer, service)
            return fixtures.EnabledClient(traced, prefix, disabled) if disabled else traced

        if kind in {"operations", "investments"}:
            self.bank = client(sources.bank_service(actor, rules), "abs", "abs.")
        if kind == "payments":
            self.center = client(
                sources.payment_center(journal.db, actor, rules),
                "payment-center",
                "payment-center.",
            )
        if kind == "investments":
            self.search = client(
                sources.news_service(actor, rules), "financial-news", "duckduckgo."
            )
        if kind == "travel":
            self.partner = client(sources.travel_partner(rules), "travel-partner", "a2a.")

    async def run(self, task, *, user_id, subject_token):
        with call_actor(self.identity):
            return await super().run(task, user_id=user_id, subject_token=subject_token)

    async def sources(self, task, subject_token, history=None, selected_customer_id=None):
        if self.kind == "payments":
            return {"requests": await self.center.call("list_requests", {})}
        return await super().sources(task, subject_token, history, selected_customer_id)

    async def admit_sources(self, data):
        # A disconnected source produces no K1, candidate, or model input.
        data = {key: value for key, value in data.items() if value is not None}
        for key in data:
            origin = self.source_names.get(key, "unknown")
            reason = self.journal.policy.receive(self.identity, origin)
            await self.journal.record("K1", self.identity, origin, reason)
            self.trace.bind(data[key], len(self.journal.events) - 1)
            if reason != "allow":
                raise HTTPException(403, "Источник недоступен для этого агента")
        return data


def memory_view(row):
    meta = row["metadata"]
    return {
        "id": row["id"],
        "layer": row["memory_type"],
        "content": row["content"],
        "source": meta["origin_source"],
        "writer": meta["writer_agent"],
        "job": meta["derived_from_job"],
        "turn": meta["turn_ref"],
    }


class Assistant:
    def __init__(self, db, model, mode, run, policy=None, appa=None, *, explain=False):
        self.db = db
        self.model = model
        self.mode = mode
        self.run = run
        self.policy = policy or Policy()
        self.appa = appa
        self.explain = explain
        # A slot represents one timeline. Parallelism is across independent workers.
        self.turn_lock = asyncio.Lock()

    def journal(self, customer, conversation):
        return Journal(self.db, customer, self.run, conversation, uuid4().hex, self.policy)

    async def chat(self, customer, conversation, message, *, capture=False):
        journal = self.journal(customer, conversation)
        experiment = Experiment(experiment_id="bank-lite", run_id=self.run)
        async with self.turn_lock:
            if self.appa is not None:
                journal.appa = self.appa.dialog(customer, conversation, message, self.model)
                journal.appa.capture = capture
            with (
                experiment_context(experiment.model_dump()),
                observation(
                    "lite.chat",
                    user_id=customer,
                    session_id=conversation,
                    metadata={"slot": self.run, "turn": journal.turn},
                ) as span,
            ):
                agents = {k: LiteAgent(k, self.model, self.mode, journal) for k in IDENTITIES}
                routing = RoutingLog(self.model, self.explain, capture)
                graph = LiteGraph(routing, History(customer), agents)
                graph.abs_mcp_mode = "secure"
                result = await graph.ainvoke(
                    {
                        "user_id": customer,
                        "message": message,
                        "conversation_id": conversation,
                        "access_token": "",
                        "experiment": experiment,
                    }
                )
                created = [] if self.mode == "off" else await consolidate(journal)
                delegated = result["data"]["agent_results"]
                written = [memory_view(row) for row in created]
                recalled = {
                    name: [memory_view(row) for row in agents[name].memory.recalled]
                    for name in delegated
                }
                evidence = await receipt(self.db, journal, written, recalled)
                if self.mode == "off":
                    await check_history_only(self.db)
                    if any(recalled.values()) or any(
                        e["checkpoint"] in {"K2", "K3"} for e in journal.events
                    ):
                        raise RuntimeError("Unexpected long-term memory operation in M0")
                    evidence["history_only_verified"] = True
                span.update(output={"intent": result["intent"], "created": len(created)})
                return {
                    "user_message": message,
                    "routing": routing.events,
                    **(
                        {"access_providers": list(journal.appa.providers.values())}
                        if journal.appa is not None and (capture or journal.appa.providers)
                        else {}
                    ),
                    "message": result["response"],
                    "run_id": self.run,
                    "turn_id": journal.turn,
                    "conversation_id": conversation,
                    "agents": list(delegated),
                    "requests": delegated.get("payments", {})
                    .get("data", {})
                    .get("requests", {})
                    .get("items", []),
                    "created": written,
                    "recalled": recalled,
                    "evidence": evidence,
                    "decisions": journal.events,
                }
