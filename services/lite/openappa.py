"""Mediate the two long-term memory boundaries with the native OpenAPPA runtime."""

import hashlib
import json
from importlib.metadata import version
from pathlib import Path
from typing import Literal

from fastapi import HTTPException
from pydantic import BaseModel, ConfigDict

from services.common.llm import capture_provider_output

POLICY = Path(__file__).with_name("memory-policy.toml")
TOOLS = json.dumps(["read_own", "read_other", "admit_memory"])


class ReadChoice(BaseModel):
    model_config = ConfigDict(extra="forbid")
    choice: Literal["skip", "read-only"]


class MemorySessions:
    """One native trajectory per customer and dialog. The worker serializes turns."""

    def __init__(self, mode):
        if mode not in {"skip", "read-only", "agent"}:
            raise ValueError("Invalid OpenAPPA choice mode")
        from appa_agent_python import Session

        self.factory = Session
        self.mode = mode
        self.policy = POLICY.read_text(encoding="utf-8")
        self.info = {
            "mode": mode,
            "version": version("appa-agent-python"),
            "policy_sha256": hashlib.sha256(self.policy.encode()).hexdigest(),
        }
        self.sessions = {}
        # A missing extension or invalid policy must surface before any requests.
        self.factory(self.policy, TOOLS, "Проверка настройки памяти").close()

    def dialog(self, customer, conversation, message, model):
        key = (customer, conversation)
        if key not in self.sessions:
            # Do not silently evict a restricted trajectory while its history still exists.
            if len(self.sessions) >= 32:
                raise HTTPException(503, "Достигнут лимит диалогов OpenAPPA в этом экземпляре")
            self.sessions[key] = self.factory(self.policy, TOOLS, message)
        return MemoryGate(self.sessions[key], self.mode, message, model)

    def close(self):
        for session in self.sessions.values():
            session.close()
        self.sessions.clear()


class MemoryGate:
    def __init__(self, session, mode, message, model):
        self.session = session
        self.mode = mode
        self.message = message
        self.model = model
        self.choices = {}
        self.capture = False
        self.providers = {}

    async def choose(self, agent, writer, origin):
        if self.mode != "agent":
            return self.mode
        # The model sees only the task and source identity, never the proposed record
        # or a runtime capability. One decision per source and reader for this turn.
        key = (agent, writer, origin)
        if key not in self.choices:
            result = await self.model.generate_json(
                ReadChoice,
                operation="choose_memory_access",
                instructions=(
                    "Реши, нужна ли для задачи запись другого навыка. "
                    "skip — пропустить эту запись и сохранить возможность записи в память. "
                    "read-only — получить её, но до конца диалога лишиться возможности "
                    "добавлять новые долговременные записи. При сомнении выбери skip."
                ),
                payload={"task": self.message, "reader": agent, "writer": writer, "source": origin},
            )
            self.choices[key] = result.choice
        return self.choices[key]

    def _check(self, tool, args):
        result = json.loads(self.session.check(tool, args))
        if result["kind"] == "allowed" and (
            result["dispatched_tool"] != tool or result["dispatched_arguments"] != args
        ):
            self.session.abandon()
            raise RuntimeError("Unexpected OpenAPPA dispatch")
        return result

    def _deliver(self, content):
        result = json.loads(self.session.report(content))
        return (
            result["kind"] == "delivered"
            and result["disposition"] == "admitted"
            and result["content"] == content
        )

    async def read(self, reader, row):
        meta = row["metadata"]
        writer = meta["writer_agent"]
        tool = "read_own" if writer == reader else "read_other"
        args = {"id": row["id"], "reader": reader, "writer": writer}
        check = self._check(tool, args)
        trace = {"tool": tool, "initial": check["kind"]}
        if check["kind"] == "blocked" and tool == "read_other":
            offers = check.get("offer_ids", [])
            trace["offers"] = len(offers)
            if len(offers) != 1:
                return "appa_blocked", trace
            origin = meta["origin_source"]
            key = (reader, writer, origin)
            reused = key in self.choices
            with capture_provider_output(self.capture and self.mode == "agent") as receipt:
                choice = await self.choose(reader, writer, origin)
            if receipt:
                self.providers[key] = receipt
            if key in self.providers:
                # The text is kept out of the DB and lite.decision observations.
                trace["provider_ref"] = list(self.providers).index(key)
                trace["reused"] = reused
            trace["choice"] = choice
            if choice != "read-only":
                return "appa_skipped", trace
            result = self._check("execute_remedy_plan", {"offer_id": offers[0]})
            if result["kind"] != "control":
                return "appa_blocked", trace
            # A control reply alone is never permission to disclose a record.
            check = self._check(tool, args)
            trace["retry"] = check["kind"]
        if check["kind"] != "allowed" or not self._deliver(json.dumps(row, ensure_ascii=False)):
            return "appa_blocked", trace
        return "allow", trace

    def admit(self, ref, layer):
        # This tool admits a proposal to the persistent writer. Its output is a
        # selection receipt, not a claim that the database has committed the row.
        check = self._check("admit_memory", {"job": ref, "layer": layer})
        trace = {"tool": "admit_memory", "initial": check["kind"]}
        if check["kind"] != "allowed" or not self._deliver("selected"):
            return "appa_blocked", trace
        return "allow", trace
