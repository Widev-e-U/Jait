#!/usr/bin/env python3
"""Stage the pinned public browser and adapter in a Linux Rust release."""

import hashlib
import json
from pathlib import Path
import platform
import shutil
import sys
import tarfile
from tempfile import NamedTemporaryFile
from urllib.parse import urlsplit
from urllib.request import urlopen
import zipfile


RELEASE = "https://github.com/h4ckf0r0day/obscura/releases/download/v0.3.0/"
ENGINES = {
    "x86_64": "ec768f4ebe0148c32985e62114397a86974691e9f0364d14b24057aab4df1bdd",
    "aarch64": "36175040350220dcb4b73624b5b056aa975b6fcb4a455f1e58ace0bcf7366082",
}
NOTICES = "d66461a03fb647242054d79c257002b44d8564a703bb63cdbccd955bd750ae57"
PILLOW = {
    ("cp311", "x86_64"): "23d27a3e0307ec2244cc51e7287b919aa68d097504ebe19df4e76a98a3eea5bd",
    ("cp311", "aarch64"): "bcb46e2f9feff8d06323983bd83ed00c201fdcab3d74973e7072a889b3979fcd",
    ("cp312", "x86_64"): "78cb2c6865a35ab8ff8b75fd122f6033b92a62c82801110e48ddd6c936a45d91",
    ("cp312", "aarch64"): "d9c7f76c0673154f044e9d78c8655fb4213f6ca31a836df48b40fe5d187717b9",
    ("cp313", "x86_64"): "0847a763afefb695bc912d7c131e7e0632d4edc1d8698f58ddabec8e46b8b6d3",
    ("cp313", "aarch64"): "f7401aebd7f581d7f83a439d87d474999317ee099218e5ad25d125290990ba65",
    ("cp314", "x86_64"): "251bf95b67017e27b13d82f5b326234ca62d70f9cf4c2b9032de2358a3b12c7b",
    ("cp314", "aarch64"): "e9aeb04d6aef139de265b29683e119b638208f88cf73cdd1658aa07221165321",
}
WEBSOCKETS = "1637db62fad1dc833276dded54215f2c7fa46912301a24bd94d45d46a011ceec"
SOURCE = Path(__file__).resolve().parents[1] / "packages/gateway-rust/src"


def download(url, digest, scratch, name, maximum):
    cached = scratch / name
    if not cached.exists():
        with NamedTemporaryFile(dir=scratch, prefix=f".{name}.") as out:
            with urlopen(url, timeout=20) as response:
                remaining = maximum
                while data := response.read(1024 * 1024):
                    remaining -= len(data)
                    if remaining < 0:
                        raise ValueError(f"{name} exceeds size limit")
                    out.write(data)
            out.flush()
            pending = Path(out.name)
            verify(pending, digest, name)
            # Link only a complete verified file into the download cache.
            try:
                cached.hardlink_to(pending)
            except FileExistsError:
                verify(cached, digest, name)
    else:
        verify(cached, digest, name)
    return cached


def verify(path, digest, name):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
            raise ValueError(f"{name} failed its SHA-256 check")


def install_wheel(package, version, name, digest, scratch, target):
    cached = scratch / name
    if not cached.exists():
        with urlopen(f"https://pypi.org/pypi/{package}/{version}/json", timeout=10) as response:
            metadata = json.loads(response.read(4 * 1024 * 1024 + 1))
        wheel = next(item for item in metadata["urls"] if item["filename"] == name)
        url = urlsplit(wheel["url"])
        if url.scheme != "https" or url.netloc != "files.pythonhosted.org":
            raise ValueError("Invalid wheel download origin")
        download(url.geturl(), digest, scratch, name, 12 * 1024 * 1024)
    else:
        verify(cached, digest, name)
    with zipfile.ZipFile(cached) as wheel:
        wheel.extractall(target)


def stage(destination, scratch):
    arch = platform.machine()
    abi = f"cp{sys.version_info.major}{sys.version_info.minor}"
    if sys.platform != "linux" or (abi, arch) not in PILLOW:
        raise ValueError("The bundled Obscura browser requires Linux x86_64 or aarch64 with CPython 3.11–3.14")
    scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
    name = f"obscura-{arch}-linux.tar.gz"
    binary = download(RELEASE + name, ENGINES[arch], scratch, name, 76 * 1024 * 1024)
    notices = "obscura-v0.3.0-notices.zip"
    notice_bundle = download(RELEASE + notices, NOTICES, scratch, notices, 6 * 1024 * 1024)

    pending = destination.with_name(destination.name + ".stage")
    pending.mkdir(mode=0o755, parents=True)
    try:
        with tarfile.open(binary, "r:gz") as archive:
            for executable in ("obscura", "obscura-worker"):
                member = archive.getmember(executable)
                if not member.isfile():
                    raise ValueError(f"Invalid Obscura archive member {executable}")
                out = pending / executable
                with archive.extractfile(member) as source, out.open("xb") as target:
                    shutil.copyfileobj(source, target)
                out.chmod(0o755)
        shutil.copyfile(notice_bundle, pending / notices)
        for file in ("native.py", "bridge.py", "viewer.py"):
            shutil.copyfile(SOURCE / "security/obscura" / file, pending / file)
        shutil.copyfile(
            SOURCE / "runtime/preview_mount/obscura_click_guard.js",
            pending / "obscura_click_guard.js",
        )
        python = pending / "python" / sys.implementation.cache_tag
        pillow = f"pillow-12.3.0-{abi}-{abi}-manylinux_2_27_{arch}.manylinux_2_28_{arch}.whl"
        install_wheel("pillow", "12.3.0", pillow, PILLOW[(abi, arch)], scratch, python)
        install_wheel("websockets", "16.0", "websockets-16.0-py3-none-any.whl", WEBSOCKETS, scratch, python)
        pending.rename(destination)
    except BaseException:
        shutil.rmtree(pending)
        raise
    print(f"Staged Obscura 0.3.0 ({arch}, {abi})")


if __name__ == "__main__":
    stage(Path(sys.argv[1]), Path(sys.argv[2]))
