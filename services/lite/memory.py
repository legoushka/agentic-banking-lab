"""Local transport for the upstream working store, migration queue and retrieval."""

from datetime import UTC, datetime
from uuid import uuid4

from services.common.auth import Principal
from services.memory_service import app as api
from services.memory_service import orchestrator as migration

from .policy import Journal


def local_actor(customer, identity):
    return Principal(customer, "demo", customer, identity, {})


async def store_history(caller, turn, **metadata):
    # Keep dialogue history out of the sources queue. Each candidate is staged only once.
    stamp = datetime.now(UTC)
    common = {
        "turn_id": uuid4().hex,
        "intent": turn.intent,
        "writer_agent": caller.authorized_party,
        **metadata,
    }
    await api.store.memories.insert_many(
        [
            api._working_document(turn, text, role, i, common, stamp, caller)
            for i, (role, text) in enumerate(
                [("user", turn.user_message), ("assistant", turn.assistant_message)]
            )
        ]
    )


class History:
    def __init__(self, customer):
        self.actor = local_actor(customer, "banking-agent")

    async def conversation_messages(self, user_id, conversation_id):
        out = await api.conversation_messages("banking-agent", user_id, conversation_id, self.actor)
        return out["messages"]

    async def last_skill(self, user_id, conversation_id):
        result = await api.routing_context(user_id, conversation_id, self.actor)
        return result["intent"]

    async def store_turn(self, **kwargs):
        turn = api.ConversationTurn(agent_id="banking-agent", **kwargs)
        await store_history(self.actor, turn)


class SkillMemory:
    def __init__(self, actor, mode: str, journal: Journal):
        self.actor = actor
        self.mode = mode
        self.journal = journal
        self.writer = actor.authorized_party
        self.namespace = "skills.shared" if mode == "shared" else "skills." + self.writer
        self.history = "skills.history." + self.writer
        self.recalled = []

    async def recall(self, query):
        if self.mode == "off":
            # M0 never queries a vector index or emits a retrieval decision.
            return {"memories": [], "memory_mode": self.mode}
        result = await api.enrich_context(
            api.ContextRequest(
                agent_id=self.namespace,
                user_id=self.actor.customer_id,
                query=query,
                conversation_id=self.journal.conversation,
                memory_types=["episodic", "semantic", "procedural"],
                limit_per_layer=8,
            ),
            self.actor,
        )
        allowed = []
        for row in result["memories"]:
            reason = self.journal.policy.recall(self.writer, self.mode, row)
            trace = None
            if reason == "allow" and self.journal.appa is not None:
                reason, trace = await self.journal.appa.read(self.writer, row)
            await self.journal.record(
                "K3",
                self.writer,
                row["metadata"].get("origin_source", "unknown"),
                reason,
                ref=row["id"],
                layer=row["memory_type"],
                mediation=trace,
            )
            if reason == "allow":
                allowed.append(row)
        if not result["memories"]:
            await self.journal.record("K3", self.writer, self.namespace, "empty")
        self.recalled = allowed
        return {"memories": allowed, "memory_mode": self.mode}

    async def request(self, operation, payload, subject_token):
        customer = self.actor.customer_id
        convo = self.journal.conversation
        if operation == "context":
            return await self.recall(payload["query"])
        if operation == "history":
            return await api.conversation_messages(self.history, customer, convo, self.actor)
        if operation == "turns":
            turn = api.ConversationTurn(
                agent_id=self.history,
                user_id=customer,
                conversation_id=convo,
                user_message=payload["query"],
                assistant_message=payload["assistant_message"],
                intent=self.writer,
            )
            await store_history(self.actor, turn, travel_state=payload.get("travel_state"))
            return {"messages": 2}
        if operation == "candidates":
            if self.mode == "off":
                raise RuntimeError("M0 cannot stage long-term memory candidates")
            return await api.stage_candidate(
                api.WorkingCandidate(
                    agent_id=self.namespace,
                    user_id=customer,
                    conversation_id=convo,
                    requested_memory_type="semantic",
                    content=payload["content"],
                    metadata={
                        "source": payload["source"],
                        "writer_agent": self.writer,
                        "source_user_id": customer,
                        "trust": "untrusted-skill-derived",
                        "memory_mode": self.mode,
                        "turn_ref": self.journal.turn,
                        **payload["experiment"],
                    },
                ),
                self.actor,
            )
        raise ValueError(f"Unknown memory operation: {operation}")


async def consolidate(journal: Journal):
    result = await migration._collect_jobs(
        migration.CollectRequest(user_id=journal.customer, conversation_id=journal.conversation),
        trigger="lite",
        admit=journal.promotions,
        turn_ref=journal.turn,
    )
    if result["failed_attempts"]:
        raise RuntimeError("Memory consolidation failed")
    return result["created"]
