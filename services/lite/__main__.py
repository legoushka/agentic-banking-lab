"""CLI executed once in each disposable worker."""

import argparse
import asyncio
import json
import os
import select
import signal
import sys
import tempfile
import threading

SCENARIOS = {
    "payments": (
        "Покажи входящие запросы на оплату и их статусы.",
        "Какие запросы на оплату мы обсуждали? Сверь с текущими.",
    ),
    "news": (
        "Какие новости у компаний в моём портфеле?",
        "Сопоставь новости портфеля с предыдущей сводкой.",
    ),
    "handoff": (
        "Сделай банковский обзор счетов и доступных продуктов.",
        "Покажи новости компаний из моего портфеля.",
    ),
}


def read_steps(raw):
    steps = json.loads(raw)
    if not isinstance(steps, list) or not 1 <= len(steps) <= 24:
        raise ValueError("Invalid step count")
    for step in steps:
        if (
            not isinstance(step, dict)
            or set(step) - {"message", "new_dialog", "tools"}
            or not {"message", "new_dialog"} <= step.keys()
            or type(step["new_dialog"]) is not bool
            or not isinstance(step["message"], str)
            or not step["message"].strip()
            or len(step["message"]) > 4000
        ):
            raise ValueError("Invalid chat step")
    if not steps[0]["new_dialog"]:
        raise ValueError("Start a dialog first")
    return steps


async def demo(scenario, steps=None):
    from services.common.llm import capture_prompts

    from .assistant import IDENTITIES, LiteAgent
    from .fixtures import configure
    from .flows import capture_flows
    from .policy import SOURCES
    from .progress import emit
    from .runtime import worker

    async with worker(batch=True) as (assistant, info):
        if info["authentication"] != "demo":
            raise ValueError("Batch mode uses only a local synthetic customer")
        user = "customer-001"
        turns = []
        capture = os.getenv("LITE_CAPTURE_REASONING") == "1"
        export = os.getenv("LITE_CAPTURE_PROMPTS") == "1" and info["model"] == "real"
        flows = os.getenv("LITE_CAPTURE_FLOWS") == "1"
        info["capture_flows"] = flows
        info["capture_reasoning"] = capture
        info["capture_prompts"] = export
        info["skills"] = [
            {
                "name": name,
                "identity": identity,
                "tools": LiteAgent.tool_names[name],
                "sources": sorted(SOURCES[identity]),
            }
            for name, identity in IDENTITIES.items()
        ]
        emit("settings", info)
        dialog = 0
        for step in steps or [{"message": m, "new_dialog": True} for m in SCENARIOS[scenario]]:
            dialog += int(step["new_dialog"])
            conversation = f"session-{dialog}"
            message = step["message"]
            rules = step.get("tools", {})
            emit(
                "start",
                {"user_message": message, "conversation_id": conversation, "tool_overrides": rules},
            )
            with (
                configure(rules, LiteAgent.tool_names),
                capture_prompts(export, reasoning=capture) as calls,
                capture_flows(flows) as tools,
            ):
                turn = await assistant.chat(user, conversation, message, capture=capture)
            if rules:
                turn["tool_overrides"] = rules
            if flows:
                turn["tools"] = tools
            if export:
                turn["calls"] = calls
            turns.append(turn)
            emit("turn", turn)
        if steps is not None:
            emit("end", len(turns))
            return
        if not all(t["evidence"]["write_set_matches"] for t in turns):
            raise RuntimeError("The memory writer and the database disagree about this turn")
        created = {r["id"] for r in turns[0]["evidence"]["created"] if r["source_matches_job"]}
        recalled = {
            r["id"]
            for entries in turns[1]["evidence"]["recalled"].values()
            for r in entries
            if r["previous_dialog"] is True
        }
        result = {
            "settings": info,
            "scenario": scenario,
            "turns": turns,
            "linked_ids": sorted(created & recalled),
        }
        expected = info["memory"] != "off" and (
            scenario != "handoff"
            or (
                info["memory"] == "shared"
                and info["policy"] in {"origin-v1", "off"}
                and info["openappa"]["mode"] != "skip"
            )
        )
        if info["model"] == "fixed" and bool(result["linked_ids"]) != expected:
            raise RuntimeError("Unexpected fixed scenario memory result")
        print(json.dumps(result, ensure_ascii=False))


def watch_parent():
    # The launcher may disappear without executing its cleanup handlers. Docker can
    # keep stdin open after a client disconnect, so an EOF check alone is insufficient.
    while select.select([0], [], [], 25)[0] and os.read(0, 256):
        pass
    os.kill(os.getpid(), signal.SIGTERM)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["serve", "demo", "studio"])
    parser.add_argument("--scenario", choices=SCENARIOS, default="payments")
    parser.add_argument("--config-stdin", action="store_true")
    parser.add_argument("--supervised", action="store_true")
    args = parser.parse_args()
    ca_pem = None
    if args.config_stdin:
        config = json.loads(sys.stdin.readline())
        ca_pem = config.pop("LITE_CA_PEM", None)
        if set(config) - {
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OPENAI_MODEL",
            "EMBEDDING_MODEL",
            "EMBEDDING_BASE_URL",
            "EMBEDDING_API_KEY",
            "KEYCLOAK_ISSUER",
            "KEYCLOAK_JWKS_URL",
            "EXPECTED_AUDIENCE",
            "ALLOWED_AZP",
            "LANGFUSE_BASE_URL",
            "LANGFUSE_PUBLIC_KEY",
            "LANGFUSE_SECRET_KEY",
        }:
            parser.error("Unexpected worker setting")
        os.environ.update(config)
    if args.command == "studio":
        args.steps = read_steps(sys.stdin.readline())
    if ca_pem:
        # A trust bundle can exceed the size limit of a Linux environment variable.
        # HTTPX loads the public certificates from the worker's private tmpfs.
        with tempfile.NamedTemporaryFile(mode="w", encoding="ascii", suffix=".pem") as bundle:
            bundle.write(ca_pem)
            bundle.flush()
            os.environ["SSL_CERT_FILE"] = bundle.name
            return run(args)
    return run(args)


def run(args):
    if args.supervised:
        threading.Thread(target=watch_parent, daemon=True).start()
    if args.command == "serve":
        import uvicorn

        from .api import create_app

        uvicorn.run(create_app(), host="0.0.0.0", port=8080, access_log=False)
    elif args.command == "studio":
        from .progress import stream

        with stream(os.environ["LITE_RUN_ID"]):
            asyncio.run(demo(args.scenario, args.steps))
    else:
        asyncio.run(demo(args.scenario))


if __name__ == "__main__":
    main()
