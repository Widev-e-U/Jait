import struct
import zlib


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def frame(root, req):
    # Read only our own virtual framebuffer. Never use DISPLAY, an X11
    # socket, a screen capture API, an arbitrary image path or a physical screen.
    job = req["job"]
    path = job_path(root, job)
    if not marked(path, job):
        raise ValueError("unmarked job")
    raw = read_regular(directory(path, "screen") / "Xvfb_screen0", 4 * MIB)
    headers = struct.unpack(">25I", raw[:100])
    if (headers[1:6] != (7, 2, 24, 1280, 720) or headers[7] != 0
            or headers[11:13] != (32, 5120) or headers[14:17] != (0xff0000, 0xff00, 0xff)):
        raise ValueError("unexpected framebuffer")
    start = headers[0] + headers[19] * 12
    if not (100 <= start <= 65536) or start + 720 * 5120 > len(raw):
        raise ValueError("frame size")
    for step in (2, 4):
        width, height = 1280 // step, 720 // step
        lines = bytearray()
        for y in range(0, 720, step):
            row = raw[start + y * 5120:start + (y + 1) * 5120]
            line = bytearray(3 * width)
            line[0::3] = row[2::4 * step]
            line[1::3] = row[1::4 * step]
            line[2::3] = row[0::4 * step]
            lines.append(0)
            lines.extend(line)
        header = struct.pack(">2I5B", width, height, 8, 2, 0, 0, 0)
        png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
               + chunk(b"IDAT", zlib.compress(lines, 3)) + chunk(b"IEND", b""))
        if len(png) <= 192 * 1024:
            return {"png": base64.b64encode(png).decode("ascii")}
    return {"error": "frame"}


main(frame)
