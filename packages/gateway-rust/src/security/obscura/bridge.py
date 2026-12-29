"""Connect the gateway's private CDP pipe and local viewer to one Obscura page."""
import asyncio
import itertools
import json
import os
from pathlib import Path
import secrets
import socket
import sys

from websockets.legacy.client import connect


CONTROL = ("127.0.0.1", 9222)
VIEWER = "/tmp/jait-preview-control/rfb.sock"
VIEWER_METHODS = {"Page.captureScreenshot", "Input.dispatchKeyEvent", "Input.dispatchMouseEvent"}
MARKER = "/* JAIT_CLICK_GUARD */ null"
PIPE_LIMIT = 1024 * 1024
# Allow a full 1280x720 RGBA frame after PNG encoding and base64 expansion.
# Rust still enforces the lower, per-command limits on the gateway pipe.
FRAME_LIMIT = 6 * 1024 * 1024


async def open_browser():
    token = os.environ.pop("OBSCURA_CDP_TOKEN")
    if len(token) < 32 or not token.isascii() or not token.isalnum():
        raise ValueError("Invalid browser token")
    # Pin the TCP peer. Never use a proxy, discovery URL, or redirected hostname.
    loop = asyncio.get_running_loop()
    async with asyncio.timeout(2):
        while True:
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.setblocking(False)
            try:
                await loop.sock_connect(sock, CONTROL)
                break
            except ConnectionRefusedError:
                sock.close()
                await asyncio.sleep(0.025)
            except BaseException:
                sock.close()
                raise
        return await connect(
            "ws://127.0.0.1:9222/devtools/browser", sock=sock,
            extra_headers={"Authorization": "Bearer " + token},
            compression=None, max_size=FRAME_LIMIT, max_queue=4,
            close_timeout=0.25, ping_interval=None,
        )


def encode(value):
    return json.dumps(value, separators=(",", ":"), ensure_ascii=False, allow_nan=False)


class Bridge:
    def __init__(self, browser, writer, preload):
        self.browser = browser
        self.writer = writer
        self.ids = itertools.count(1)
        self.pending = {}
        self.target = self.session = None
        self.guard = "__jait_" + secrets.token_hex(16)
        if "__JAIT_CLICK_GUARD__" not in preload:
            raise ValueError("Missing click guard")
        self.preload = preload.replace("__JAIT_CLICK_GUARD__", self.guard)

    async def publish(self, wire):
        if "\0" in wire:
            raise ValueError("Invalid pipe frame")
        self.writer.write(wire.encode() + b"\0")
        await self.writer.drain()

    async def receive(self):
        async for wire in self.browser:
            if not isinstance(wire, str):
                raise ValueError("Expected text CDP frame")
            message = json.loads(wire)
            if "id" not in message:
                method = message["method"]
                params = message.get("params", {})
                if method == "Target.detachedFromTarget" and params.get("sessionId") == self.session:
                    self.session = None
                if method == "Target.targetDestroyed" and params.get("targetId") == self.target:
                    raise ConnectionError("Browser target closed")
                await self.publish(wire)
                continue

            # Never forward an unclaimed reply, even after a viewer timeout.
            request_id = message["id"]
            if type(request_id) is not int or request_id not in self.pending:
                continue
            future, session, gateway_id = self.pending.pop(request_id)
            if future.cancelled():
                continue
            if message.get("sessionId") != session:
                raise ValueError("Wrong CDP session")
            if gateway_id is not None:
                # Forward in wire order, including events before navigation replies.
                message["id"] = gateway_id
                await self.publish(encode(message))
            future.set_result(message)
        raise ConnectionError("Browser disconnected")

    async def exchange(self, request, gateway_id=None):
        # The gateway serializes commands. All callers share a fresh sequence,
        # so internal requests and the viewer can never collide with gateway IDs.
        request_id = next(self.ids)
        future = asyncio.get_running_loop().create_future()
        self.pending[request_id] = (future, request.get("sessionId"), gateway_id)
        try:
            await self.browser.send(encode({**request, "id": request_id}))
            return await future
        except BaseException:
            # Keep timed-out slots occupied until their late responses are drained.
            future.cancel()
            raise

    async def command(self, method, params, session=None):
        request = {"method": method, "params": params}
        if session is not None:
            request["sessionId"] = session
        reply = await self.exchange(request)
        if "error" in reply or not isinstance(reply.get("result"), dict):
            raise RuntimeError("Browser command failed")
        return reply["result"]

    async def viewer_call(self, method, params):
        session = self.session
        if (not session or method not in VIEWER_METHODS or len(self.pending) >= 4
                or len(encode(params)) > 4096):
            raise RuntimeError("Viewer unavailable")
        async with asyncio.timeout(3):
            result = await self.command(method, params, session)
        if self.session != session:
            raise RuntimeError("Viewer detached")
        return result

    async def bootstrap(self):
        targets = await self.command("Target.getTargets", {})
        pages = [t for t in targets["targetInfos"] if t["type"] == "page"]
        if not pages:
            page = await self.command("Target.createTarget", {"url": "about:blank"})
        elif len(pages) == 1 and pages[0]["url"] == "about:blank" and not pages[0]["attached"]:
            page = pages[0]
        else:
            raise RuntimeError("Expected a fresh browser")
        self.target = page["targetId"]
        if not self.target:
            raise RuntimeError("Missing page target")

    async def attach(self, request):
        if (self.session or request.get("sessionId") is not None
                or request["params"]["targetId"] != self.target
                or request["params"].get("flatten") is not True):
            raise RuntimeError("Unexpected page attachment")
        reply = await self.exchange(request)
        session = reply["result"]["sessionId"]
        if not isinstance(session, str) or not session:
            raise RuntimeError("Missing page session")
        # Obscura stores preload scripts on the target across reattachments.
        # Finish setup before allowing the first gateway navigation or input.
        if self.preload is not None:
            await self.command("Emulation.setDeviceMetricsOverride", {
                "width": 1280, "height": 720, "deviceScaleFactor": 1, "mobile": False,
            }, session)
            script = await self.command("Page.addScriptToEvaluateOnNewDocument",
                                        {"source": self.preload}, session)
            if not script.get("identifier"):
                raise RuntimeError("Click guard registration failed")
            self.preload = None
        self.session = session
        reply["id"] = request["id"]
        await self.publish(encode(reply))

    async def forward(self, request):
        if type(request["id"]) is not int:
            raise ValueError("Invalid gateway ID")
        method = request["method"]
        if method == "Target.attachToTarget":
            await self.attach(request)
            return
        if method == "Target.detachFromTarget":
            self.session = None
        if "sessionId" in request and request["sessionId"] != self.session:
            raise ValueError("Detached CDP session")
        if method == "Runtime.callFunctionOn":
            params = request["params"]
            source = params["functionDeclaration"]
            if not source.startswith("function editableFocus("):
                if (self.preload is not None or not source.startswith("// A fixed CDP function")
                        or source.count(MARKER) != 1):
                    raise RuntimeError("Click guard unavailable")
                params["functionDeclaration"] = source.replace(MARKER, f"[{self.guard}]")
        await self.exchange(request, request["id"])

    async def run(self, reader, serve_viewer):
        async with asyncio.TaskGroup() as tasks:
            receiver = tasks.create_task(self.receive())
            async with asyncio.timeout(2):
                await self.bootstrap()
                server = await serve_viewer(self.viewer_call, VIEWER)
            async with server:
                while True:
                    try:
                        frame = await reader.readuntil(b"\0")
                    except asyncio.IncompleteReadError as error:
                        if error.partial:
                            raise
                        receiver.cancel()
                        return
                    await self.forward(json.loads(frame[:-1]))


async def main():
    from viewer import serve_viewer

    preload = Path(__file__).with_name("obscura_click_guard.js").read_text(encoding="utf-8")
    loop = asyncio.get_running_loop()
    reader = asyncio.StreamReader(limit=PIPE_LIMIT)
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), sys.stdin.buffer)
    transport, protocol = await loop.connect_write_pipe(asyncio.streams.FlowControlMixin, sys.stdout.buffer)
    writer = asyncio.StreamWriter(transport, protocol, None, loop)
    browser = await open_browser()
    try:
        await Bridge(browser, writer, preload).run(reader, serve_viewer)
    finally:
        writer.close()
        await browser.close()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except Exception:
        # A protocol exception can contain sensitive headers, scripts, or page data.
        sys.exit("Isolated browser control failed")
