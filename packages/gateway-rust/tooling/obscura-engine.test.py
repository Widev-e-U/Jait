"""Offline test of the packaged adapter. No website, chat or external network."""
import asyncio
import json
from pathlib import Path
import socket
import tempfile
from statistics import median
from time import perf_counter

ROOT = Path(__file__).resolve().parents[3]
SOURCE = ROOT / "packages/gateway-rust/src"
IMAGE = "jait/sandbox-browser:obscura-0.3.0-v1"
DOCKER = ("/usr/bin/docker", "--host", "unix:///var/run/docker.sock")


async def check_viewer(container_id):
    """Use the same socket transport as the gateway. No frame or input requests."""
    assert len(container_id) == 64 and all(c in "0123456789abcdef" for c in container_id)
    viewer = await asyncio.create_subprocess_exec(
        *DOCKER, "exec", "--interactive", "--user", "65534:65534", container_id,
        "/usr/bin/socat", "-t", "1", "STDIO", "UNIX-CONNECT:/tmp/jait-preview-control/rfb.sock",
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
    )
    try:
        version = b"RFB 003.008\n"
        assert await viewer.stdout.readexactly(12) == version
        viewer.stdin.write(version)
        assert await viewer.stdout.readexactly(2) == b"\x01\x01"
        viewer.stdin.write(b"\x01\x01")
        assert await viewer.stdout.readexactly(4) == bytes(4)
        header = await viewer.stdout.readexactly(24)
        assert int.from_bytes(header[:2], "big") == 1280
        assert int.from_bytes(header[2:4], "big") == 720
    finally:
        viewer.stdin.close()
        await viewer.wait()
    assert viewer.returncode == 0


async def test_pipe(relay):
    cid = relay.parent / "container-id"
    startup = (SOURCE / "security/obscura/start.sh").read_text()
    started = perf_counter()
    process = await asyncio.create_subprocess_exec(
        *DOCKER, "run", "--rm", "--cidfile", str(cid), "--pull=never", "--interactive", "--init",
        "--network=none", "--ipc=private", "--cap-drop=ALL", "--security-opt=no-new-privileges",
        "--read-only", "--tmpfs", "/tmp:rw,nosuid,nodev,size=128m,mode=1777",
        "--memory=384m", "--pids-limit=180", "--user", "65534:65534",
        "--mount", f"type=bind,source={relay},target=/run/jait-preview-origin.sock,readonly",
        "--entrypoint", "/bin/bash", IMAGE, "-c", startup, "managed-preview", "public-socks", "1080",
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, limit=1024 * 1024,
    )
    sequence = 0

    async def command(method, args=None, session=None):
        nonlocal sequence
        sequence += 1
        request = {"method": method, "params": args or {}, "id": sequence}
        if session:
            request["sessionId"] = session
        process.stdin.write(json.dumps(request).encode() + b"\0")
        await process.stdin.drain()
        while True:
            message = json.loads((await process.stdout.readuntil(b"\0"))[:-1])
            if "id" not in message:
                continue
            assert message["id"] == sequence and message.get("sessionId") == session
            assert "result" in message, (method, message.get("error", {}).get("message"))
            return message["result"]

    try:
        async with asyncio.timeout(12):
            version = await command("Browser.getVersion")
            assert version["protocolVersion"]
            startup_ms = (perf_counter() - started) * 1000
            pages = (await command("Target.getTargets"))["targetInfos"]
            assert len(pages) == 1 and pages[0]["url"] == "about:blank", pages
            session = (await command("Target.attachToTarget", {
                "targetId": pages[0]["targetId"], "flatten": True,
            }))["sessionId"]
            for method, params in [
                ("Page.enable", {}),
                ("Page.setLifecycleEventsEnabled", {"enabled": True}),
                ("Network.enable", {"maxTotalBufferSize": 104857600, "maxResourceBufferSize": 20971520}),
                ("Runtime.enable", {}),
            ]:
                await command(method, params, session)
            # Mirror the five protocol exchanges of a warm snapshot, excluding
            # the gateway's database and chat. Never open a URL or a user profile.
            inspect = (SOURCE / "runtime/preview_inspect.js").read_text()
            timings = []
            for iteration in range(21):
                before = perf_counter()
                targets = (await command("Target.getTargets"))["targetInfos"]
                assert len(targets) == 1 and targets[0]["targetId"] == pages[0]["targetId"]
                frame = (await command("Page.getFrameTree", {}, session))["frameTree"]["frame"]
                assert frame["id"] and frame["loaderId"] and frame["url"] == "about:blank"
                world = await command("Page.createIsolatedWorld", {
                    "frameId": frame["id"], "worldName": "jait-preview-inspection",
                }, session)
                assert world["executionContextId"] > 0
                result = await command("Runtime.callFunctionOn", {
                    "executionContextId": world["executionContextId"],
                    "functionDeclaration": inspect,
                    "arguments": [{"value": "about:blank"}, {"value": None}, {"value": None}],
                    "returnByValue": True,
                }, session)
                assert result["result"].get("value", {}).get("page", {}).get("url") == "about:blank"
                assert (await command("Page.getFrameTree", {}, session))["frameTree"]["frame"] == frame
                if iteration:
                    timings.append((perf_counter() - before) * 1000)
            print(f"Container start to version reply: {startup_ms:.0f} ms. "
                  f"20 warm blank-page snapshots: median {median(timings):.1f} ms, "
                  f"p95 {sorted(timings)[18]:.1f} ms.")
            # Check this engine exposes the native DOM primitives used by the
            # preload. The empty startup document predates preload registration.
            guard = (SOURCE / "runtime/preview_mount/obscura_click_guard.js").read_text()
            result = await command("Runtime.evaluate", {
                "expression": "(() => {\n" + guard + "\nreturn __JAIT_CLICK_GUARD__.version;\n})()",
                "returnByValue": True,
            }, session)
            assert result["result"].get("value") == 1, str(result)[:500]
            await check_viewer(cid.read_text().strip())
            print("Obscura startup, pipe, attachment, snapshot, guard and private viewer passed.")
    finally:
        process.stdin.close()
        try:
            async with asyncio.timeout(6):
                await process.wait()
        except TimeoutError:
            process.terminate()
            raise
    assert process.returncode == 0, process.returncode


if __name__ == "__main__":
    base = ROOT / ".jait/artifacts/disposable"
    base.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(prefix="obscura-", dir=base) as directory:
        path = Path(directory) / "relay"
        with socket.socket(socket.AF_UNIX) as relay:
            relay.bind(str(path))
            path.chmod(0o666)
            # This socket cannot resolve or forward traffic. It only satisfies
            # the launcher's mount check for the empty startup document.
            asyncio.run(test_pipe(path))
