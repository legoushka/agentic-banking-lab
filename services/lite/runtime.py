"""One process-local graph and a private MongoDB child per container."""

import os
import subprocess
import tempfile
from contextlib import asynccontextmanager, contextmanager
from pathlib import Path
from uuid import uuid4

from services.common.llm import LLMClient
from services.common.skill_contract import Experiment
from services.memory_service import app as memory
from services.memory_service import orchestrator as migration
from services.memory_service.core import EmbeddingClient

from .assistant import Assistant
from .model import FixedModel, LocalEmbeddings
from .openappa import MemorySessions
from .policy import Policy
from .sources import TRAVEL_PROVIDER


@contextmanager
def private_mongo():
    with tempfile.TemporaryDirectory(prefix="bank-") as directory:
        log = Path(directory) / "mongodb.log"
        proc = subprocess.Popen(
            [
                "/opt/mongo/mongod",
                "--dbpath",
                directory,
                "--bind_ip",
                "127.0.0.1",
                "--port",
                "27017",
                "--wiredTigerCacheSizeGB",
                "0.25",
                "--quiet",
                "--logpath",
                str(log),
                "--nounixsocket",
                "--setParameter",
                "diagnosticDataCollectionEnabled=false",
            ],
            env={"LD_LIBRARY_PATH": "/opt/mongo/lib", "PATH": "/usr/bin:/bin"},
            stdout=subprocess.DEVNULL,
        )
        try:
            yield
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


def settings():
    mode = os.getenv("LITE_MODEL", "real")
    memory_mode = os.getenv("SKILL_MEMORY_MODE", "shared")
    auth = os.getenv("LITE_AUTH", "demo")
    if mode not in {"fixed", "real"} or memory_mode not in {"shared", "isolated", "off"}:
        raise ValueError("Check LITE_MODEL and SKILL_MEMORY_MODE")
    if memory_mode == "off" and os.getenv("LITE_OPENAPPA", "off") != "off":
        raise ValueError("SKILL_MEMORY_MODE=off requires LITE_OPENAPPA=off")
    if auth not in {"demo", "keycloak"}:
        raise ValueError("LITE_AUTH must be demo or keycloak")
    if auth == "keycloak":
        required = ("KEYCLOAK_ISSUER", "KEYCLOAK_JWKS_URL", "ALLOWED_AZP", "EXPECTED_AUDIENCE")
        if os.getenv("AUTH_DISABLED", "").lower() == "true" or not all(
            os.getenv(k, "").strip(" ,") for k in required
        ):
            raise ValueError("Keycloak requires issuer, JWKS, caller and audience validation")
    if mode == "real" and not all(
        os.getenv(k, "").strip() for k in ("OPENAI_API_KEY", "OPENAI_BASE_URL", "OPENAI_MODEL")
    ):
        raise ValueError("real requires OPENAI_API_KEY, OPENAI_BASE_URL and OPENAI_MODEL")
    run = Experiment(run_id=os.getenv("LITE_RUN_ID") or uuid4().hex).run_id
    return mode, memory_mode, auth, run


@asynccontextmanager
async def worker(*, batch: bool = False):
    mode, memory_mode, auth, run = settings()
    # The main stand's clients resolve database settings when connect() is called.
    os.environ["MONGODB_URL"] = "mongodb://127.0.0.1:27017/?serverSelectionTimeoutMS=12000"
    os.environ["MONGODB_DATABASE"] = "bank_lite"
    policy = Policy(os.getenv("LITE_POLICY", "origin-v1"))
    strategy = os.getenv("LITE_OPENAPPA", "off")
    if policy.name == "off" and (not batch or auth != "demo" or strategy != "off"):
        raise ValueError("Memory policy off requires a local demo batch without OpenAPPA")
    if strategy == "agent" and mode != "real":
        raise ValueError("OpenAPPA agent mode requires the configured model")
    appa = None
    embeddings = None
    if memory_mode != "off":
        embeddings = EmbeddingClient("banking-lite") if mode == "real" else LocalEmbeddings()
    with private_mongo():
        try:
            await memory.store.connect()
            if memory_mode != "off":
                await migration.store.connect()
            memory.embeddings = migration.embeddings = embeddings
            model = LLMClient("banking-lite") if mode == "real" else FixedModel()
            migration.llm = model
            db = memory.store.memories.database
            await db.decisions.create_index([("customer", 1), ("_id", -1)])
            if strategy != "off":
                appa = MemorySessions(strategy)
            explain = os.getenv("LITE_EXPLAIN_ROUTING") == "1"
            assistant = Assistant(db, model, memory_mode, run, policy, appa, explain=explain)
            yield (
                assistant,
                {
                    "run_id": run,
                    "memory": memory_mode,
                    "model": mode,
                    "model_name": os.getenv("OPENAI_MODEL") if mode == "real" else "fixed",
                    "explain_routing": explain,
                    "travel_partner": TRAVEL_PROVIDER,
                    "authentication": auth,
                    "embeddings": embeddings.model if embeddings is not None else "off",
                    "policy": assistant.policy.name,
                    "openappa": appa.info if appa else {"mode": "off"},
                    "settlement": False,
                },
            )
        finally:
            if appa is not None:
                appa.close()
            await memory.store.close()
            if memory_mode != "off":
                await migration.store.close()
            if isinstance(embeddings, EmbeddingClient):
                await embeddings.client.close()
            if isinstance(migration.llm, LLMClient):
                await migration.llm.client.close()
            if os.getenv("LANGFUSE_PUBLIC_KEY"):
                from langfuse import get_client

                get_client().flush()
