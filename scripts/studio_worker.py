"""Run one Studio plan using the ordinary Lite command and private configuration pipe."""

import asyncio
import json
import os
import signal
import sys
from types import SimpleNamespace

import lite


async def launch(run, plan):
    args = SimpleNamespace(
        real=plan["model"] == "real",
        memory=plan["memory"],
        policy=plan["policy"],
        openappa=plan["mode"],
        capture_flows=True,
        capture_prompts=plan["model"] == "real",
        capture_reasoning=plan["model"] == "real",
        explain_routing=False,
        keycloak=False,
        langfuse=False,
        ui=False,
        scenario="handoff",
    )
    config = lite.config(args)
    command = lite.command(args, run)
    command[command.index("demo")] = "studio"
    # Studio images include the streaming protocol. No host paths in the worker.
    index = command.index(lite.IMAGE if args.openappa == "off" else lite.APPA_IMAGE)
    command[index] = os.environ.get(
        "STUDIO_APPA_IMAGE" if args.openappa != "off" else "STUDIO_IMAGE",
        "local/banking-studio:openappa" if args.openappa != "off" else "local/banking-studio:base",
    )
    process = await asyncio.create_subprocess_exec(
        *command,
        stdin=asyncio.subprocess.PIPE,
        start_new_session=True,
    )
    heartbeat = asyncio.create_task(lite.keep_alive(process.stdin))
    task = asyncio.current_task()
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        loop.add_signal_handler(sig, task.cancel)

    def control():
        if not sys.stdin.buffer.readline().strip():
            loop.remove_reader(sys.stdin)
            task.cancel()

    loop.add_reader(sys.stdin, control)
    try:
        process.stdin.write(config + b"\n" + json.dumps(plan["steps"]).encode() + b"\n")
        await process.stdin.drain()
        async with asyncio.timeout(1800):
            return await process.wait()
    finally:
        loop.remove_reader(sys.stdin)
        heartbeat.cancel()
        process.stdin.close()
        if process.returncode is None:
            stop = await asyncio.create_subprocess_exec(
                "docker",
                "stop",
                "-t",
                "3",
                "bank-lite-" + run,
                stdout=asyncio.subprocess.DEVNULL,
                stderr=asyncio.subprocess.DEVNULL,
            )
            await stop.wait()
            await process.wait()


if __name__ == "__main__":
    try:
        raise SystemExit(asyncio.run(launch(sys.argv[1], json.loads(sys.stdin.buffer.readline()))))
    except asyncio.CancelledError:
        raise SystemExit(130) from None
