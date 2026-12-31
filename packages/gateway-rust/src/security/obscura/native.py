"""Start the Obscura adapter inside Jait's native Linux browser sandbox."""

import asyncio
import os
from pathlib import Path
import resource
import secrets
import sys


ROOT = Path(__file__).parent
ORIGIN = "/run/jait-preview-origin.sock"


async def copy(source, destination):
    while data := await source.read(32 * 1024):
        destination.write(data)
        await destination.drain()
    destination.write_eof()


async def proxy(browser_in, browser_out):
    try:
        relay_in, relay_out = await asyncio.open_unix_connection(ORIGIN)
        try:
            async with asyncio.TaskGroup() as transfers:
                transfers.create_task(copy(browser_in, relay_out))
                transfers.create_task(copy(relay_in, browser_out))
        finally:
            relay_out.close()
    except* OSError:
        pass
    finally:
        browser_out.close()


async def main():
    # Ignore ambient Python packages and startup hooks. The bundle includes
    # the adapter's pinned packages for the system Python ABI.
    sys.path[0:0] = [str(ROOT), str(ROOT / "python" / sys.implementation.cache_tag)]
    from bridge import main as bridge

    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    os.environ["OBSCURA_CDP_TOKEN"] = secrets.token_hex(32)
    async with await asyncio.start_server(proxy, "127.0.0.1", 1080):
        engine = await asyncio.create_subprocess_exec(
            str(ROOT / "obscura"), "serve", "--host", "127.0.0.1", "--port", "9222",
            "--max-connections", "1", "--workers", "1", "--proxy",
            "socks5h://127.0.0.1:1080", "--font-dir", "/usr/share/fonts/truetype",
            stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.DEVNULL,
            stderr=asyncio.subprocess.DEVNULL,
        )
        try:
            await bridge()
        finally:
            if engine.returncode is None:
                engine.kill()
            await engine.wait()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except Exception:
        sys.exit("Isolated browser control failed")
