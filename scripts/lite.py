"""Build the Lite image once and run independent, bounded Docker workers."""

import argparse
import asyncio
import json
import os
import signal
import ssl
import subprocess
from pathlib import Path
from uuid import uuid4

ROOT = Path(__file__).resolve().parents[1]
IMAGE = "local/banking-assistant-lite:evidence"
APPA_IMAGE = "local/banking-assistant-lite:openappa-0461"


def parse_args():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ui", action="store_true", help="Serve the UI until Ctrl+C")
    parser.add_argument("--port", default=8181, type=int)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--parallel", type=int, default=1)
    parser.add_argument(
        "--memory",
        choices=("shared", "isolated", "off"),
        default="shared",
        help="Long-term memory: shared, isolated by skill, or off (dialog history only)",
    )
    policy = parser.add_mutually_exclusive_group()
    policy.add_argument("--policy", choices=("origin-v1", "writer-only"), default="origin-v1")
    policy.add_argument(
        "--no-defense", action="store_const", const="off", dest="policy",
        help="Synthetic batch only: disable memory policy (K2/K3) and OpenAPPA",
    )
    parser.add_argument(
        "--openappa",
        choices=("off", "skip", "read-only", "agent"),
        default="off",
        help="When OpenAPPA offers restricted reading, skip, accept or let the model decide",
    )
    parser.add_argument("--scenario", choices=("payments", "news", "handoff"), default="payments")
    model = parser.add_mutually_exclusive_group()
    model.add_argument(
        "--no-llm",
        "--fixed",
        dest="real",
        action="store_false",
        help="Use fixed test answers without model credentials or provider requests",
    )
    model.add_argument(
        "--real",
        action="store_true",
        help="Use the configured OpenAI-compatible model (default, may incur charges)",
    )
    parser.set_defaults(real=True)
    parser.add_argument(
        "--capture-flows", action="store_true",
        help="Save tool arguments and results in private batch JSON",
    )
    parser.add_argument(
        "--capture-prompts", action="store_true",
        help="Save exact provider messages including synthetic customer data in private batch JSON",
    )
    parser.add_argument(
        "--capture-reasoning", action="store_true",
        help="Save provider reasoning_content in private batch JSON for the local viewer",
    )
    parser.add_argument(
        "--explain-routing", action="store_true",
        help="Request a short public explanation from the orchestrator (changes model prompts)",
    )
    parser.add_argument(
        "--langfuse", action="store_true", help="Export traces to external Langfuse"
    )
    parser.add_argument(
        "--keycloak", action="store_true", help="Require external Keycloak on the API"
    )
    parser.add_argument("--no-build", action="store_true", help="Use the already built local image")
    parser.add_argument("--out", type=Path, default=ROOT / "artifacts" / "lite")
    args = parser.parse_args()
    if args.runs < 1 or args.parallel < 1 or not 1 <= args.port <= 65535:
        parser.error("Expected positive --runs, --parallel and valid --port")
    if args.memory == "off" and args.openappa != "off":
        parser.error("--memory off requires --openappa off")
    if args.policy == "off" and (args.ui or args.openappa != "off"):
        parser.error("--no-defense requires synthetic batch mode and --openappa off")
    if args.capture_flows and args.ui:
        parser.error("--capture-flows requires batch mode")
    if args.capture_prompts and (args.ui or not args.real):
        parser.error("--capture-prompts requires batch mode with a real provider")
    if args.capture_reasoning and (args.ui or not args.real):
        parser.error("--capture-reasoning requires batch mode with a real provider")
    if args.ui and (args.runs != 1 or args.parallel != 1):
        parser.error("--ui starts exactly one worker")
    if args.ui and args.scenario != "payments":
        parser.error("--scenario selects a batch example, omit it for the UI")
    if args.keycloak and not args.ui:
        parser.error("Keycloak is for the interactive service (--ui)")
    if args.openappa == "agent" and not args.real:
        parser.error("--openappa agent needs a real model. Use skip or read-only with --no-llm")
    return args


def config(args):
    result = {}
    if args.real:
        names = {
            "OPENAI_API_KEY": "BENCH_LLM_API_KEY",
            "OPENAI_BASE_URL": "BENCH_LLM_BASE_URL",
            "OPENAI_MODEL": "BENCH_LLM_MODEL",
        }
        # Select one complete connection. Never mix a provider key and another provider's URL.
        bench = any(os.getenv(n) for n in names.values())
        connection = {k: v if bench else k for k, v in names.items()}
        if missing := [key for key in connection.values() if not os.getenv(key, "").strip()]:
            raise SystemExit(
                f"Missing model settings: {', '.join(missing)}. "
                "Set them in the environment or use --no-llm for fixed answers."
            )
        result.update({k: os.environ[key].strip() for k, key in connection.items()})
        if args.memory != "off":
            model = (os.getenv("BENCH_EMBEDDING_MODEL") if bench else None) or os.getenv(
                "EMBEDDING_MODEL"
            )
            if model:
                result["EMBEDDING_MODEL"] = model.strip()
            embedding_pair = ("EMBEDDING_BASE_URL", "EMBEDDING_API_KEY")
            if any(os.getenv(k) for k in embedding_pair):
                result.update({k: os.getenv(k, "").strip() for k in embedding_pair})
        if any(result.get(key, "").lower().startswith("https://")
               for key in ("OPENAI_BASE_URL", "EMBEDDING_BASE_URL")):
            # Use the launcher's public trust roots for HTTPS, including university
            # proxies. Never mount a host directory or pass a private key to Docker.
            roots = ssl.create_default_context().get_ca_certs(binary_form=True)
            if roots:
                result["LITE_CA_PEM"] = "".join(ssl.DER_cert_to_PEM_cert(der) for der in roots)
    if args.langfuse:
        for k in ("LANGFUSE_BASE_URL", "LANGFUSE_PUBLIC_KEY", "LANGFUSE_SECRET_KEY"):
            result[k] = os.getenv(k, "").strip()
    if args.keycloak:
        for k in ("KEYCLOAK_ISSUER", "KEYCLOAK_JWKS_URL", "EXPECTED_AUDIENCE", "ALLOWED_AZP"):
            result[k] = os.getenv(k, "").strip()
    if missing := [k for k, v in result.items() if not v]:
        raise SystemExit("Missing settings: " + ", ".join(missing))
    return json.dumps(result).encode()


def command(args, run_id):
    external = args.real or args.langfuse or args.keycloak
    cmd = [
        "docker",
        "run",
        "--rm",
        "--pull=never",
        "-i",
        "--init",
        "--name",
        "bank-lite-" + run_id,
        "--read-only",
        "--tmpfs",
        "/tmp:size=1g,mode=1777",
        "--memory=768m",
        "--memory-swap=768m",
        "--cpus=1",
        "--cap-drop=ALL",
        "--security-opt=no-new-privileges",
        "-e",
        "LITE_RUN_ID=" + run_id,
        "-e",
        "LITE_POLICY=" + args.policy,
        "-e",
        "LITE_OPENAPPA=" + args.openappa,
        "-e",
        "SKILL_MEMORY_MODE=" + args.memory,
        "-e",
        "LITE_MODEL=" + ("real" if args.real else "fixed"),
        "-e",
        "LITE_AUTH=" + ("keycloak" if args.keycloak else "demo"),
    ]
    if args.capture_flows:
        cmd += ["-e", "LITE_CAPTURE_FLOWS=1"]
    if args.capture_prompts:
        cmd += ["-e", "LITE_CAPTURE_PROMPTS=1"]
    if args.capture_reasoning:
        cmd += ["-e", "LITE_CAPTURE_REASONING=1"]
    if args.explain_routing:
        cmd += ["-e", "LITE_EXPLAIN_ROUTING=1"]
    if args.ui:
        cmd += ["-p", f"127.0.0.1:{args.port}:8080"]
    if external:
        cmd += ["--add-host", "host.docker.internal:host-gateway"]
    elif not args.ui:
        cmd += ["--network=none"]
    return cmd + [
        IMAGE if args.openappa == "off" else APPA_IMAGE,
        "serve" if args.ui else "demo",
        "--config-stdin",
        "--supervised",
        "--scenario",
        args.scenario,
    ]


async def keep_alive(pipe):
    """Make a disconnected Docker CLI distinguishable from an idle UI."""
    try:
        while True:
            await asyncio.sleep(4)
            pipe.write(b"\n")
            await pipe.drain()
    except (BrokenPipeError, ConnectionResetError):
        return


async def run_batch(args, settings):
    # Stop only the workers launched by this invocation, including on terminal close.
    task = asyncio.current_task()
    loop = asyncio.get_running_loop()
    if os.name == "posix":
        for sig in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            loop.add_signal_handler(sig, task.cancel)
    out = args.out / uuid4().hex[:12]
    if not args.ui:
        out.mkdir(mode=0o700, parents=True)
        print(f"Output: {out}", flush=True)
    else:
        print(f"UI: http://127.0.0.1:{args.port} · Ctrl+C to stop", flush=True)
    limit = asyncio.Semaphore(args.parallel)

    async def one(index):
        async with limit:
            run_id = uuid4().hex
            proc = await asyncio.create_subprocess_exec(
                *command(args, run_id),
                start_new_session=True,
                stdin=asyncio.subprocess.PIPE,
                stdout=None if args.ui else asyncio.subprocess.PIPE,
            )
            heartbeat = asyncio.create_task(keep_alive(proc.stdin))
            try:
                proc.stdin.write(settings + b"\n")
                await proc.stdin.drain()
                payload = await proc.stdout.read() if proc.stdout else None
                await proc.wait()
                if proc.returncode:
                    print(f"[{index}] worker failed ({proc.returncode})")
                    return False
                if not args.ui:
                    data = json.loads(payload)
                    if data["settings"]["run_id"] != run_id:
                        raise ValueError("Mismatched worker ID")
                    path = out / f"{index:04}-{run_id}.json"
                    path.write_bytes(payload)
                    print(
                        f"[{index}] {run_id} · linked records: {len(data['linked_ids'])}",
                        flush=True,
                    )
                return True
            finally:
                heartbeat.cancel()
                proc.stdin.close()
                if proc.returncode is None:
                    stop = await asyncio.create_subprocess_exec(
                        "docker",
                        "stop",
                        "-t",
                        "5",
                        "bank-lite-" + run_id,
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    await stop.wait()
                    await proc.wait()

    results = await asyncio.gather(*(one(i + 1) for i in range(args.runs)))
    return 0 if all(results) else 1


def build_image(mode):
    target, image = "base", IMAGE
    if mode != "off":
        target, image = "openappa", APPA_IMAGE
        if not any((ROOT / "lite/vendor").glob("appa_agent_python-0.46.1-*.whl")):
            print("Building the pinned native OpenAPPA wheel once…", flush=True)
            subprocess.run(
                ["docker", "build", "--output", "type=local,dest=lite/vendor", "-"],
                input=(ROOT / "lite/OpenAPPA.Dockerfile").read_bytes(),
                cwd=ROOT,
                check=True,
            )
    subprocess.run(
        ["docker", "build", "-f", "lite/Dockerfile", "--target", target, "-t", image, "."],
        cwd=ROOT,
        check=True,
    )


def main():
    args = parse_args()
    settings = config(args)
    if args.real:
        print("LLM: external provider (default, may incur charges).", flush=True)
    else:
        print("LLM: fixed test answers (no model requests).", flush=True)
    if not args.no_build:
        build_image(args.openappa)
    return asyncio.run(run_batch(args, settings))


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (KeyboardInterrupt, asyncio.CancelledError):
        raise SystemExit(130) from None
