"""Offline bridge tests using an in-memory pipe and a local socket pair."""
import asyncio
import json
import os
from pathlib import Path
import socket
import sys
import unittest
from unittest.mock import AsyncMock, Mock, patch

from websockets.legacy.server import WebSocketServer, WebSocketServerProtocol

SOURCE = Path(__file__).resolve().parents[1] / "src"
sys.path.insert(0, str(SOURCE / "security/obscura"))
import bridge

GUARD = (SOURCE / "runtime/preview_mount/obscura_click_guard.js").read_text()
INSPECT = (SOURCE / "runtime/preview_inspect.js").read_text()
PAGE = {"type": "page", "targetId": "p", "url": "about:blank", "attached": False}


class Engine:
    def __init__(self):
        self.commands = asyncio.Queue()
        self.frames = asyncio.Queue()

    async def send(self, wire):
        self.commands.put_nowait(json.loads(wire))

    def __aiter__(self):
        return self

    async def __anext__(self):
        return await self.frames.get()

    def reply(self, request, **result):
        message = {"id": request["id"], "result": result}
        if "sessionId" in request:
            message["sessionId"] = request["sessionId"]
        self.frames.put_nowait(json.dumps(message))


class TestBridge(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        self.browser = Engine()
        self.reader = asyncio.StreamReader(limit=bridge.PIPE_LIMIT)
        self.output = asyncio.StreamReader(limit=bridge.FRAME_LIMIT)
        writer = Mock(write=self.output.feed_data, drain=AsyncMock())
        self.bridge = bridge.Bridge(self.browser, writer, GUARD)
        self.viewer = AsyncMock()
        self.task = asyncio.create_task(self.bridge.run(self.reader, self.viewer))

    async def asyncTearDown(self):
        self.reader.feed_eof()
        if not self.task.done():
            await asyncio.wait_for(self.task, 2)

    def send(self, seq, method, params=None, session=None):
        request = {"id": seq, "method": method, "params": params or {}}
        if session:
            request["sessionId"] = session
        self.reader.feed_data(json.dumps(request).encode() + b"\0")

    async def read(self):
        frame = await asyncio.wait_for(self.output.readuntil(b"\0"), 2)
        return json.loads(frame[:-1])

    async def command(self, method, session=None):
        request = await asyncio.wait_for(self.browser.commands.get(), 2)
        self.assertEqual(request["method"], method)
        self.assertEqual(request.get("sessionId"), session)
        return request

    async def attach(self, *, registered=True):
        self.browser.reply(await self.command("Target.getTargets"), targetInfos=[PAGE])
        self.send(10, "Target.attachToTarget", {"targetId": "p", "flatten": True})
        self.browser.reply(await self.command("Target.attachToTarget"), sessionId="s")
        size = await self.command("Emulation.setDeviceMetricsOverride", "s")
        self.assertEqual(size["params"], dict(width=1280, height=720, deviceScaleFactor=1, mobile=False))
        self.browser.reply(size)
        guard = await self.command("Page.addScriptToEvaluateOnNewDocument", "s")
        self.assertIn(self.bridge.guard, guard["params"]["source"])
        self.assertNotIn("__JAIT_CLICK_GUARD__", guard["params"]["source"])
        self.assertFalse(self.output._buffer)
        self.browser.reply(guard, **({"identifier": "1"} if registered else {}))
        if registered:
            self.assertEqual(await self.read(), {"id": 10, "result": {"sessionId": "s"}})

    async def test_probe_follows_blank_target_bootstrap(self):
        self.send(1, "Browser.getVersion")
        self.browser.reply(await self.command("Target.getTargets"), targetInfos=[])
        create = await self.command("Target.createTarget")
        self.assertEqual(create["params"], {"url": "about:blank"})
        self.browser.reply(create, targetId="p")
        self.browser.reply(await self.command("Browser.getVersion"), protocolVersion="1.3")
        self.assertEqual(await self.read(), {"id": 1, "result": {"protocolVersion": "1.3"}})
        self.viewer.assert_awaited_once_with(self.bridge.viewer_call, bridge.VIEWER)
        with self.assertRaises(RuntimeError):
            await self.bridge.viewer_call("Page.captureScreenshot", {})

    async def test_rejects_existing_session(self):
        page = {**PAGE, "url": "https://example.test"}
        self.browser.reply(await self.command("Target.getTargets"), targetInfos=[page])
        with self.assertRaises(ExceptionGroup) as error:
            await self.task
        self.assertIn("fresh browser", str(error.exception.exceptions[0]))
        self.viewer.assert_not_awaited()

    async def test_failed_registration_cannot_expose_an_attachment(self):
        await self.attach(registered=False)
        with self.assertRaises(ExceptionGroup) as error:
            await self.task
        self.assertIn("registration failed", str(error.exception.exceptions[0]))
        self.assertFalse(self.output._buffer)
        self.assertIsNone(self.bridge.session)

    async def test_distinct_viewer_ids_and_ordered_gateway_events(self):
        await self.attach()
        viewer = asyncio.create_task(self.bridge.viewer_call("Page.captureScreenshot", {}))
        image = await self.command("Page.captureScreenshot", "s")
        self.send(image["id"], "Page.navigate", {"url": "https://example.test"}, "s")
        navigation = await self.command("Page.navigate", "s")
        self.assertNotEqual(image["id"], navigation["id"])
        event = {"sessionId": "s", "method": "Page.lifecycleEvent", "params": {
            "frameId": "main", "loaderId": "doc", "name": "DOMContentLoaded",
        }}
        self.browser.frames.put_nowait(json.dumps(event))
        self.browser.reply(navigation, frameId="main", loaderId="doc")
        self.browser.reply(image, data="private")
        self.assertEqual(await viewer, {"data": "private"})
        self.assertEqual(await self.read(), event)
        self.assertEqual(await self.read(), {"id": image["id"], "sessionId": "s",
                                             "result": {"frameId": "main", "loaderId": "doc"}})
        self.assertFalse(self.output._buffer)

    async def test_cancelled_viewer_reply_is_discarded(self):
        await self.attach()
        with self.assertRaises(RuntimeError):
            await self.bridge.viewer_call("Runtime.evaluate", {})
        viewer = asyncio.create_task(self.bridge.viewer_call("Page.captureScreenshot", {}))
        image = await self.command("Page.captureScreenshot", "s")
        viewer.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await viewer
        self.browser.reply(image, data="private")
        self.send(3, "Runtime.callFunctionOn", {
            "functionDeclaration": INSPECT, "arguments": [{"value": bridge.MARKER}],
        }, "s")
        inspect = await self.command("Runtime.callFunctionOn", "s")
        self.assertIn(f"[{self.bridge.guard}]", inspect["params"]["functionDeclaration"])
        self.assertEqual(inspect["params"]["arguments"], [{"value": bridge.MARKER}])
        self.browser.reply(inspect, result={"value": "ok"})
        self.assertEqual((await self.read())["id"], 3)
        self.assertFalse(self.output._buffer)

    async def test_missing_marker_fails_before_sending(self):
        await self.attach()
        for source in (INSPECT.replace(bridge.MARKER, "null"), "function unreviewed() {}"):
            with self.assertRaises(RuntimeError):
                await self.bridge.forward({
                    "id": 8, "method": "Runtime.callFunctionOn", "sessionId": "s",
                    "params": {"functionDeclaration": source},
                })
        self.assertTrue(self.browser.commands.empty())

    async def test_viewer_backpressure_reserves_space_for_the_gateway(self):
        await self.attach()
        requests = []
        for _ in range(4):
            task = asyncio.create_task(self.bridge.viewer_call("Page.captureScreenshot", {}))
            requests.append(await self.command("Page.captureScreenshot", "s"))
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task
        with self.assertRaises(RuntimeError):
            await self.bridge.viewer_call("Page.captureScreenshot", {})
        self.send(40, "Page.getFrameTree", session="s")
        query = await self.command("Page.getFrameTree", "s")
        for request in requests:
            self.browser.reply(request, data="private")
        self.browser.reply(query, frameTree={"frame": {"id": "main"}})
        self.assertEqual((await self.read())["id"], 40)
        self.assertFalse(self.bridge.pending)

    async def test_private_input_cannot_follow_detachment(self):
        await self.attach()
        event = {"method": "Target.detachedFromTarget", "params": {"sessionId": "s"}}
        self.browser.frames.put_nowait(json.dumps(event))
        self.assertEqual(await self.read(), event)
        with self.assertRaises(RuntimeError):
            await self.bridge.viewer_call("Input.dispatchKeyEvent", {})
        self.assertTrue(self.browser.commands.empty())


class TestTransport(unittest.IsolatedAsyncioTestCase):
    async def test_authenticated_socket_and_bounded_frames(self):
        # No network listener. Use a connected Unix pair for the actual handshake.
        client, peer = socket.socketpair()
        self.addCleanup(client.close)
        self.addCleanup(peer.close)
        loop = asyncio.get_running_loop()
        ready = loop.create_future()

        async def handler(ws):
            ready.set_result((ws.path, ws.request_headers["Authorization"]))
            await ws.wait_closed()

        server = WebSocketServer()
        server.server = Mock(is_serving=lambda: True)
        await loop.create_connection(lambda: WebSocketServerProtocol(handler, server), sock=peer)
        token = "b" * 64
        with (patch.dict(os.environ, OBSCURA_CDP_TOKEN=token),
              patch.object(socket, "socket", return_value=client),
              patch.object(loop, "sock_connect", new_callable=AsyncMock) as dial):
            ws = await bridge.open_browser()
            self.addAsyncCleanup(ws.close)
            dial.assert_awaited_once_with(client, ("127.0.0.1", 9222))
            self.assertNotIn("OBSCURA_CDP_TOKEN", os.environ)
            self.assertEqual(await ready, ("/devtools/browser", "Bearer " + token))
            self.assertEqual(ws.max_size, bridge.FRAME_LIMIT)
            self.assertEqual(ws.max_queue, 4)

    async def test_invalid_token_fails_before_dial(self):
        with patch.dict(os.environ, OBSCURA_CDP_TOKEN="bad"), self.assertRaises(ValueError):
            await bridge.open_browser()


if __name__ == "__main__":
    unittest.main()
