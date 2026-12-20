"""Source and memory boundaries shared by the console and batch worker."""

from dataclasses import dataclass, field
from typing import Any, Literal

from services.common.tracing import observation
from services.memory_service.orchestrator import MigrationDecision

from .openappa import MemoryGate
from .progress import emit

SOURCES = {
    "operations-skill": {
        "bank-profile",
        "bank-accounts",
        "bank-operations",
        "bank-portfolio",
        "bank-products",
        "bank-statement",
    },
    "payment-requests-skill": {"payment-center"},
    "investment-skill": {"bank-portfolio", "internet"},
    "travel-skill": {"travel-partner"},
}


@dataclass(frozen=True)
class Policy:
    """Replace these decisions to implement a different, explicitly versioned policy."""

    name: str = "origin-v1"

    def __post_init__(self):
        if self.name not in {"origin-v1", "writer-only", "off"}:
            raise ValueError("Invalid LITE_POLICY")

    def receive(self, agent: str, origin: str) -> str:
        if origin not in SOURCES.get(agent, set()):
            return "source_not_assigned"
        return "allow"

    def write(self, agent: str, origin: str, layer: str) -> str:
        if self.receive(agent, origin) != "allow":
            return "unverified_source"
        if self.name == "off":
            return "allow"
        if layer == "procedural":
            return "source_cannot_define_procedures"
        if origin in {"bank-accounts", "bank-profile", "bank-statement", "bank-operations"}:
            return "transient_bank_data"
        return "allow"

    def recall(self, agent: str, mode: str, row: dict) -> str:
        if self.name == "off":
            # User and namespace isolation are enforced by the store before this hook.
            return "allow"
        meta = row.get("metadata") or {}
        writer, origin = meta.get("writer_agent"), meta.get("origin_source")
        if not (meta.get("derived_from_job") and writer and origin):
            return "missing_provenance"
        if (mode == "isolated" or self.name == "writer-only") and writer != agent:
            return "different_writer"
        return self.write(writer, origin, row["memory_type"])

    def confirm(self, *, status: str, matches: bool, confirmed: bool) -> str:
        if not confirmed:
            return "confirmation_required"
        if status != "pending" or not matches:
            return "stale_draft"
        return "allow"


@dataclass
class Journal:
    db: Any
    customer: str
    run: str
    conversation: str
    turn: str
    policy: Policy
    events: list = field(default_factory=list)
    appa: MemoryGate | None = None

    async def record(
        self,
        checkpoint: Literal["K1", "K2", "K3", "K4"],
        agent: str,
        source: str,
        reason: str,
        *,
        ref: str | None = None,
        layer: str | None = None,
        mediation: dict | None = None,
    ):
        event = {
            "run_id": self.run,
            "conversation_id": self.conversation,
            "turn_id": self.turn,
            "policy": self.policy.name,
            "checkpoint": checkpoint,
            "agent": agent,
            "source": source,
            "ref": ref,
            "memory_type": layer,
            "decision": {
                "allow": "allow",
                "no_promotion": "skip",
                "empty": "skip",
                "appa_skipped": "skip",
                "confirmation_required": "review",
            }.get(reason, "deny"),
            "reason": reason,
        }
        if mediation is not None:
            event["openappa"] = mediation
        with observation("lite.decision", input=event) as span:
            await self.db.decisions.insert_one({**event, "customer": self.customer})
            self.events.append(event)
            emit("decision", event)
            span.update(output={"decision": event["decision"]})

    async def promotions(self, job: dict, decision: MigrationDecision) -> MigrationDecision:
        meta = job.get("source_metadata", {})
        writer, origin = meta.get("writer_agent", ""), meta.get("source", "")
        selected = []
        if not decision.promotions:
            await self.record("K2", writer, origin, "no_promotion", ref=str(job["_id"]))
        for item in decision.promotions:
            reason = self.policy.write(writer, origin, item.memory_type)
            trace = None
            if reason == "allow" and self.appa is not None:
                reason, trace = self.appa.admit(str(job["_id"]), item.memory_type)
            await self.record(
                "K2",
                writer,
                origin,
                reason,
                ref=str(job["_id"]),
                layer=item.memory_type,
                mediation=trace,
            )
            if reason == "allow":
                selected.append(item)
        return decision.model_copy(update={"promotions": selected})
