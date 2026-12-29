"""RFB 3.8 for the gateway's authenticated noVNC relay inside the isolated container."""

import asyncio
import base64
import io
import os
import socket
import stat
import struct
import zlib
from pathlib import Path

from PIL import Image, ImageChops

SIZE = (1280, 720)
VERSION = b"RFB 003.008\n"
# The bundled noVNC client requests 24-bit true color, RGBX on the wire.
PIXELS = struct.pack(">4B3H3B3x", 32, 24, 0, 1, 255, 255, 255, 0, 8, 16)
MAX_CLIENTS = 2
MAX_IMAGE = 8 * 1024 * 1024
MIN_INTERVAL = 0.1
MAX_INTERVAL = 1.0

# X11 keysym to DOM key, Windows virtual key code.
SPECIAL = {
    0xFF08: ("Backspace", 8), 0xFF09: ("Tab", 9), 0xFF0D: ("Enter", 13),
    0xFF1B: ("Escape", 27), 0xFF50: ("Home", 36), 0xFF51: ("ArrowLeft", 37),
    0xFF52: ("ArrowUp", 38), 0xFF53: ("ArrowRight", 39), 0xFF54: ("ArrowDown", 40),
    0xFF55: ("PageUp", 33), 0xFF56: ("PageDown", 34), 0xFF57: ("End", 35),
    0xFF63: ("Insert", 45), 0xFF8D: ("Enter", 13), 0xFFFF: ("Delete", 46),
}
# Modifier bits in Chrome DevTools Protocol input events.
MODIFIERS = {
    0xFFE1: ("Shift", 16, 8), 0xFFE3: ("Control", 17, 2),
    0xFFE7: ("Meta", 91, 4), 0xFFE9: ("Alt", 18, 1), 0xFFEB: ("Meta", 91, 4),
}


def key_info(symbol):
    if symbol in SPECIAL:
        key, vk = SPECIAL[symbol]
        return key, "NumpadEnter" if symbol == 0xFF8D else key, vk
    if 0xFFBE <= symbol <= 0xFFD5:
        key = f"F{symbol - 0xFFBD}"
        return key, key, symbol - 0xFFBE + 112
    if 0xFFB0 <= symbol <= 0xFFB9:
        digit = symbol - 0xFFB0
        return str(digit), f"Numpad{digit}", 96 + digit
    if 0x01000000 <= symbol <= 0x0110FFFF:
        symbol -= 0x01000000
    elif symbol > 255:
        return None  # Unknown control key, not a Unicode code point.
    key = chr(symbol)
    if not key.isprintable():
        return None
    if key.isascii() and key.isalpha():
        return key, "Key" + key.upper(), ord(key.upper())
    if key.isascii() and key.isdigit():
        return key, "Digit" + key, symbol
    return key, "Space" if key == " " else "", 32 if key == " " else 0


def frame_update(data, previous, area, compressor):
    """Decode only a viewport PNG and encode just the changed rectangle."""
    if not isinstance(data, str) or len(data) > MAX_IMAGE:
        raise ValueError("Invalid screenshot size")
    with Image.open(io.BytesIO(base64.b64decode(data, validate=True)), formats=["PNG"]) as source:
        if source.size != SIZE:
            raise ValueError("Unexpected viewer dimensions")
        image = source.convert("RGB")
    if previous is not None:
        delta = ImageChops.difference(image, previous)
        changed = delta.crop(area).getbbox()
        if changed is None:
            return previous, None
        x, y = area[:2]
        area = (x + changed[0], y + changed[1], x + changed[2], y + changed[3])
    x, y, right, bottom = area
    raw = image.crop(area).tobytes("raw", "RGBX")
    encoding = 0
    if compressor is not None:
        encoding = 6
        payload = compressor.compress(raw) + compressor.flush(zlib.Z_SYNC_FLUSH)
        raw = struct.pack(">I", len(payload)) + payload
    header = struct.pack(">BB5Hi", 0, 0, 1, x, y, right - x, bottom - y, encoding)
    return image, header + raw


class Viewer:
    def __init__(self, call):
        self.call = call
        self.buttons = 0
        self.held = {}
        self.compressor = zlib.compressobj(1)
        self.zlib_enabled = False
        self.request = None
        self.wake = asyncio.Event()

    def modifiers(self):
        value = 0
        for bit in self.held.values():
            value |= bit
        return value

    async def key(self, down, symbol):
        modifier = MODIFIERS.get(symbol if symbol % 2 else symbol - 1)
        if modifier:
            key, vk, bit = modifier
            code = key + ("Left" if symbol % 2 else "Right")
            if down:
                self.held[symbol] = bit
            else:
                self.held.pop(symbol, None)
        else:
            info = key_info(symbol)
            if info is None:
                return
            key, code, vk = info
        modifiers = self.modifiers()
        params = dict(type="keyDown" if down else "keyUp", key=key, code=code,
                      modifiers=modifiers, windowsVirtualKeyCode=vk)
        if down and len(key) == 1 and not (modifiers & 7):
            params["text"] = key
        await self.call("Input.dispatchKeyEvent", params)

    async def pointer(self, mask, x, y):
        if x >= SIZE[0] or y >= SIZE[1]:
            raise ValueError("Pointer outside viewport")
        changed = mask ^ self.buttons
        event = dict(x=x, y=y, modifiers=self.modifiers())
        # RFB and CDP swap the middle and right button bits.
        state = self.buttons
        for bit, name in ((1, "left"), (2, "middle"), (4, "right")):
            if changed & bit:
                state ^= bit
                buttons = (state & 1) | ((state & 2) << 1) | ((state & 4) >> 1)
                await self.call("Input.dispatchMouseEvent", dict(
                    event, type="mousePressed" if state & bit else "mouseReleased",
                    button=name, buttons=buttons, clickCount=1))
        wheel = changed & mask & 0x78
        if wheel:
            dx = int(bool(wheel & 64)) - int(bool(wheel & 32))
            dy = int(bool(wheel & 16)) - int(bool(wheel & 8))
            await self.call("Input.dispatchMouseEvent", dict(
                event, type="mouseWheel", deltaX=dx * 120, deltaY=dy * 120))
        elif not changed:
            buttons = (mask & 1) | ((mask & 2) << 1) | ((mask & 4) >> 1)
            await self.call("Input.dispatchMouseEvent", dict(
                event, type="mouseMoved", button="none", buttons=buttons))
        self.buttons = mask

    async def read_messages(self, reader):
        read = reader.readexactly
        while True:
            kind = (await read(1))[0]
            async with asyncio.timeout(10):
                if kind == 0:  # SetPixelFormat
                    if (await read(19))[3:] != PIXELS:
                        raise ValueError("Unsupported pixel format")
                elif kind == 2:  # SetEncodings
                    count, = struct.unpack(">xH", await read(3))
                    if count > 256:
                        raise ValueError("Too many encodings")
                    self.zlib_enabled = 6 in struct.unpack(f">{count}i", await read(4 * count))
                elif kind == 3:  # FramebufferUpdateRequest
                    incremental, x, y, w, h = struct.unpack(">B4H", await read(9))
                    if not w or not h or x + w > SIZE[0] or y + h > SIZE[1]:
                        raise ValueError("Invalid update region")
                    # Coalesce requests, never discard an outstanding full refresh.
                    if self.request is None or not incremental:
                        self.request = ((x, y, x + w, y + h), incremental)
                    self.wake.set()
                elif kind == 4:
                    await self.key(*struct.unpack(">B2xI", await read(7)))
                    self.wake.set()
                elif kind == 5:
                    await self.pointer(*struct.unpack(">BHH", await read(5)))
                    self.wake.set()
                elif kind == 6:  # Do not expose a system or browser clipboard.
                    length, = struct.unpack(">3xI", await read(7))
                    if length > 65536:
                        raise ValueError("Clipboard message too large")
                    await read(length)
                else:
                    raise ValueError("Unsupported RFB client message")

    async def send_frames(self, writer):
        previous = previous_area = None
        interval = MIN_INTERVAL
        loop = asyncio.get_running_loop()
        next_frame = 0
        while True:
            if self.request is None:
                await self.wake.wait()
                self.wake.clear()
                if self.request is None:
                    continue
            # Bound capture rate even if a client floods requests or inputs.
            await asyncio.sleep(max(0, next_frame - loop.time()))
            self.wake.clear()
            request = self.request
            area, incremental = request
            next_frame = loop.time() + MIN_INTERVAL
            result = await self.call("Page.captureScreenshot", {
                "format": "png", "captureBeyondViewport": False, "optimizeForSpeed": True,
            })
            previous, frame = await asyncio.to_thread(
                frame_update, result.get("data"),
                previous if incremental and area == previous_area else None,
                area, self.compressor if self.zlib_enabled else None,
            )
            previous_area = area
            if frame is not None:
                writer.write(frame)
                async with asyncio.timeout(5):
                    await writer.drain()
                if self.request is request:
                    self.request = None
                interval = MIN_INTERVAL
            else:
                # A pending incremental request can wait for page changes.
                try:
                    await asyncio.wait_for(self.wake.wait(), interval)
                    interval = MIN_INTERVAL
                except TimeoutError:
                    interval = min(interval * 2, MAX_INTERVAL)

    async def run(self, reader, writer):
        read = reader.readexactly
        async with asyncio.timeout(10):
            writer.write(VERSION)
            if await read(12) != VERSION:
                return
            writer.write(b"\x01\x01")  # None, only over this private Unix socket.
            if await read(1) != b"\x01":
                return
            writer.write(bytes(4))
            await read(1)  # ClientInit. A client cannot evict other viewers.
            name = b"Jait"
            writer.write(struct.pack(">HH", *SIZE) + PIXELS + struct.pack(">I", len(name)) + name)
            await writer.drain()
        tasks = [asyncio.create_task(self.read_messages(reader)),
                 asyncio.create_task(self.send_frames(writer))]
        try:
            await asyncio.wait(tasks, return_when=asyncio.FIRST_COMPLETED)
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)


class ViewerServer(asyncio.AbstractServer):
    """Close active viewers with the listener, including on Python 3.11."""

    def __init__(self, call, path):
        self.call = call
        self.path = Path(path)
        self.clients = set()
        self.lock = asyncio.Lock()

    async def dispatch(self, method, params):
        async with asyncio.timeout(8):
            async with self.lock:
                return await self.call(method, params)

    def accept(self, reader, writer):
        if len(self.clients) >= MAX_CLIENTS or not self.is_serving():
            writer.close()
            return
        task = asyncio.create_task(Viewer(self.dispatch).run(reader, writer))
        self.clients.add(task)

        def finish(done):
            self.clients.discard(done)
            writer.close()
            if not done.cancelled():
                done.exception()

        task.add_done_callback(finish)

    def is_serving(self):
        return self.server.is_serving()

    async def start_serving(self):
        await self.server.start_serving()

    async def serve_forever(self):
        try:
            await self.server.serve_forever()
        finally:
            self.close()

    def get_loop(self):
        return self.server.get_loop()

    @property
    def sockets(self):
        return self.server.sockets

    def close(self):
        self.server.close()
        for task in self.clients:
            task.cancel()
        self.unlink()

    def unlink(self):
        try:
            if self.path.lstat().st_ino == self.inode:
                self.path.unlink()
        except FileNotFoundError:
            pass

    async def wait_closed(self):
        await asyncio.gather(*self.clients, return_exceptions=True)
        await self.server.wait_closed()


async def serve_viewer(call, path) -> asyncio.AbstractServer:
    """Bind the owner-only RFB socket in the container's private control directory."""
    viewer = ViewerServer(call, path)
    parent = viewer.path.parent.lstat()
    if not stat.S_ISDIR(parent.st_mode) or parent.st_uid != os.geteuid() or parent.st_mode & 0o077:
        raise PermissionError("Viewer directory must be private")
    # Bind explicitly. asyncio.start_unix_server(path=...) can unlink a live socket.
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        sock.bind(path)
        viewer.inode = viewer.path.lstat().st_ino
        viewer.path.chmod(0o600)
        viewer.server = await asyncio.start_unix_server(
            viewer.accept, sock=sock, limit=65536, backlog=MAX_CLIENTS, start_serving=False)
        await viewer.start_serving()
        return viewer
    except BaseException:
        sock.close()
        if hasattr(viewer, "inode"):
            viewer.unlink()
        raise
