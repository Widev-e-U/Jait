// Offline compatibility check between the isolated viewer and the shipped Jait client.
// Only synthetic pixels travel over the subprocess pipe. No browser or socket is opened.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { test } from 'node:test';
import RawDecoder from '../../../apps/web/public/noVNC/core/decoders/raw.js';
import ZlibDecoder from '../../../apps/web/public/noVNC/core/decoders/zlib.js';

const encoder = `
import base64, io, sys, zlib
from PIL import Image
from viewer import SIZE, frame_update
image = Image.new("RGB", SIZE, (15, 69, 135))
stream = zlib.compressobj(1) if sys.argv[1] == "6" else None
previous = None
for position in [None, (123, 245), (1279, 719)]:
    if position:
        image.putpixel(position, (252, 175, 64))
    png = io.BytesIO()
    image.save(png, format="PNG")
    previous, update = frame_update(base64.b64encode(png.getvalue()).decode(),
                                    previous, (0, 0, *SIZE), stream)
    sys.stdout.buffer.write(update)
`;

for (const [encoding, Decoder] of [[6, ZlibDecoder], [0, RawDecoder]]) {
  test(`Jait noVNC decodes a full viewer frame and two updates (encoding ${encoding})`, () => {
    const bytes = execFileSync('python3', ['-B', '-c', encoder, String(encoding)], {
      cwd: new URL('../src/security/obscura/', import.meta.url),
      maxBuffer: 5 * 1024 * 1024,
      timeout: 15_000,
    });
    let cursor = 0;
    const take = count => {
      assert.ok(cursor + count <= bytes.length, 'truncated viewer message');
      const start = cursor;
      cursor += count;
      return bytes.subarray(start, cursor);
    };
    const sock = {
      rQwait: (_, length) => bytes.length - cursor < length,
      rQshift32: () => take(4).readUInt32BE(),
      rQshiftBytes: count => take(count),
    };
    // One decoder per connection, including the continuous zlib stream.
    const decoder = new Decoder();
    for (const [x, y, width, height] of [[0, 0, 1280, 720], [123, 245, 1, 1], [1279, 719, 1, 1]]) {
      const header = take(16);
      assert.equal(header.readUInt32BE(0), 1); // FramebufferUpdate, one rectangle
      assert.deepEqual([4, 6, 8, 10].map(i => header.readUInt16BE(i)), [x, y, width, height]);
      assert.equal(header.readInt32BE(12), encoding);
      const rgba = width === 1 ? [252, 175, 64, 255] : [15, 69, 135, 255];
      let rows = 0;
      const display = {
        blitImage(left, top, w, h, pixels, offset) {
          assert.deepEqual([left, top, w], [x, y + rows, width]);
          const size = w * h * 4;
          assert.deepEqual([...pixels.subarray(offset, offset + 4)], rgba);
          assert.deepEqual([...pixels.subarray(offset + size - 4, offset + size)], rgba);
          rows += h;
        },
      };
      assert.equal(decoder.decodeRect(x, y, width, height, sock, display, 24), true);
      assert.equal(rows, height);
    }
    assert.equal(cursor, bytes.length);
  });
}
