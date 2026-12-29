"""Offline RFB tests. No Docker, browser or network access required."""

import asyncio
import base64
import io
import struct
import sys
import tempfile
import unittest
import zlib
from pathlib import Path
from unittest.mock import patch

from PIL import Image

GATEWAY = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(GATEWAY / "src/security/obscura"))
import viewer

SIZE = (12, 8)
FULL = struct.pack(">BB4H", 3, 0, 0, 0, *SIZE)
INCREMENTAL = struct.pack(">BB4H", 3, 1, 0, 0, *SIZE)
PIXELS = struct.pack(">4B3H3B3x", 32, 24, 0, 1, 255, 255, 255, 0, 8, 16)


def png(image):
    stream = io.BytesIO()
    image.save(stream, format="PNG")
    return base64.b64encode(stream.getvalue()).decode()


def mouse(mask, x=3, y=5):
    return struct.pack(">BBHH", 5, mask, x, y)


def key(down, symbol):
    return struct.pack(">BB2xI", 4, down, symbol)


class TestViewer(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        disposable = GATEWAY.parents[1] / ".jait/artifacts/disposable"
        disposable.mkdir(parents=True, exist_ok=True)
        directory = self.enterContext(tempfile.TemporaryDirectory(dir=disposable, prefix="rfb-"))
        self.path = str(Path(directory) / "rfb.sock")
        self.enterContext(patch.object(viewer, "SIZE", SIZE))
        self.image = Image.new("RGB", SIZE, (3, 6, 9))
        self.commands = asyncio.Queue()
        self.server = await viewer.serve_viewer(self.call, self.path)
        await self.enterAsyncContext(self.server)

    async def call(self, method, params):
        self.commands.put_nowait((method, params))
        if method == "Page.captureScreenshot":
            self.assertFalse(params["captureBeyondViewport"])
            return {"data": png(self.image)}
        return {}

    async def connect(self):
        self.reader, self.writer = await asyncio.open_unix_connection(self.path)
        self.addCleanup(self.writer.close)
        self.assertEqual(await self.read(12), b"RFB 003.008\n")
        self.writer.write(b"RFB 003.008\n")
        self.assertEqual(await self.read(2), b"\x01\x01")
        self.writer.write(b"\x01")
        self.assertEqual(await self.read(4), bytes(4))
        self.writer.write(b"\x01")
        self.assertEqual(await self.read(20), struct.pack(">HH", *SIZE) + PIXELS)
        length, = struct.unpack(">I", await self.read(4))
        self.assertEqual(await self.read(length), b"Jait")
        self.writer.write(bytes(4) + PIXELS)

    async def read(self, length):
        return await asyncio.wait_for(self.reader.readexactly(length), 2)

    async def command(self):
        return await asyncio.wait_for(self.commands.get(), 2)

    async def test_rgb_and_incremental_updates(self):
        await self.connect()
        self.assertTrue(self.commands.empty())
        self.writer.write(struct.pack(">BxHii", 2, 2, -223, 0) + FULL)
        self.assertEqual(await self.read(16), struct.pack(">BB5Hi", 0, 0, 1, 0, 0, *SIZE, 0))
        self.assertEqual(await self.read(4 * 12 * 8), b"\x03\x06\x09\xff" * 96)
        self.assertEqual((await self.command())[0], "Page.captureScreenshot")
        # A static incremental update waits for a change and wakes on user input.
        self.writer.write(INCREMENTAL)
        self.assertEqual((await self.command())[0], "Page.captureScreenshot")
        self.image.putpixel((7, 6), (8, 9, 10))
        self.writer.write(mouse(0))
        self.assertEqual(await self.read(16), struct.pack(">BB5Hi", 0, 0, 1, 7, 6, 1, 1, 0))
        self.assertEqual(await self.read(4), b"\x08\x09\x0a\xff")

    async def test_novnc_zlib_stream_and_partial_region(self):
        await self.connect()
        self.writer.write(struct.pack(">BxHiii", 2, 3, 6, 0, -223))
        stream = zlib.decompressobj()
        for value in (71, 72):
            self.image.putpixel((2, 1), (value, 1, 2))
            self.writer.write(struct.pack(">BB4H", 3, 0, 2, 1, 1, 1))
            self.assertEqual(await self.read(16), struct.pack(">BB5Hi", 0, 0, 1, 2, 1, 1, 1, 6))
            length, = struct.unpack(">I", await self.read(4))
            self.assertEqual(stream.decompress(await self.read(length)), bytes((value, 1, 2, 255)))

    async def test_pointer_and_keyboard(self):
        await self.connect()
        self.writer.write(mouse(0) + mouse(1) + mouse(0) + mouse(8) + mouse(0) + mouse(64))
        for kind in ("mouseMoved", "mousePressed", "mouseReleased", "mouseWheel", "mouseWheel"):
            method, params = await self.command()
            self.assertEqual(method, "Input.dispatchMouseEvent")
            self.assertEqual(params["type"], kind)
            self.assertEqual((params["x"], params["y"]), (3, 5))
            if kind == "mousePressed":
                self.assertEqual((params["button"], params["buttons"]), ("left", 1))
            if kind == "mouseWheel":
                self.assertIn((params["deltaX"], params["deltaY"]), [(0, -120), (120, 0)])
        self.writer.write(key(1, 0xFFE3) + key(1, 97) + key(0, 0xFFE3))
        self.writer.write(key(1, 0x0101F5A5) + key(1, 0xFF0D))
        for name, modifiers in [("Control", 2), ("a", 2), ("Control", 0), ("🖥", 0), ("Enter", 0)]:
            method, params = await self.command()
            self.assertEqual(method, "Input.dispatchKeyEvent")
            self.assertEqual((params["key"], params["modifiers"]), (name, modifiers))
            self.assertEqual(params.get("text"), "🖥" if name == "🖥" else None)

    async def test_private_socket_and_shutdown(self):
        self.assertEqual(Path(self.path).stat().st_mode & 0o777, 0o600)
        with self.assertRaises(OSError):
            await viewer.serve_viewer(self.call, self.path)
        await self.connect()
        self.server.close()
        await asyncio.wait_for(self.server.wait_closed(), 2)
        self.assertFalse(Path(self.path).exists())
        self.assertEqual(await asyncio.wait_for(self.reader.read(), 2), b"")

    async def test_private_parent_and_client_limit(self):
        directory = Path(self.path).parent
        directory.chmod(0o755)
        try:
            with self.assertRaises(PermissionError):
                await viewer.serve_viewer(self.call, str(directory / "public.sock"))
        finally:
            directory.chmod(0o700)
        for _ in range(viewer.MAX_CLIENTS):
            await self.connect()
        reader, writer = await asyncio.open_unix_connection(self.path)
        self.addCleanup(writer.close)
        self.assertEqual(await asyncio.wait_for(reader.read(), 2), b"")
        self.assertTrue(self.commands.empty())

    async def test_no_capture_without_request_and_no_clipboard(self):
        await self.connect()
        self.writer.write(struct.pack(">B3xI", 6, 4) + b"test" + mouse(0))
        self.assertEqual((await self.command())[0], "Input.dispatchMouseEvent")
        self.assertTrue(self.commands.empty())

    async def test_reject_large_messages_and_invalid_input(self):
        for invalid in [struct.pack(">BxH", 2, 257), struct.pack(">B3xI", 6, 65537),
                        mouse(1, 15, 2), bytes(20), b"\xff"]:
            await self.connect()
            self.writer.write(invalid)
            self.assertEqual(await asyncio.wait_for(self.reader.read(), 2), b"")
        self.assertTrue(self.commands.empty())

    async def test_reject_bad_frames(self):
        for data in ("invalid!", png(Image.new("RGB", (20, 10))), "A" * (viewer.MAX_IMAGE + 1)):
            with self.assertRaises(ValueError):
                viewer.frame_update(data, None, (0, 0, *SIZE), None)

    async def test_disconnect_cancels_pending_capture(self):
        cancelled = asyncio.Event()

        async def stalled(method, params):
            self.commands.put_nowait((method, params))
            try:
                await asyncio.Future()
            finally:
                cancelled.set()

        self.server.call = stalled
        await self.connect()
        self.writer.write(FULL)
        self.assertEqual((await self.command())[0], "Page.captureScreenshot")
        self.writer.close()
        await asyncio.wait_for(cancelled.wait(), 2)


if __name__ == "__main__":
    unittest.main()
