#!/usr/bin/python3
"""Model a pinned local Docker engine for the composed profile lifecycle."""
import json
import os
from pathlib import Path
import re
import sys

config, directory, host, endpoint, verb, *args = sys.argv[1:]
assert config == "--config" and Path(directory) == Path.cwd()
assert host == "--host" and endpoint == "unix:///run/jait-profiles-fixture.sock"
assert not {"DOCKER_CONTEXT", "DOCKER_CONFIG", "HOME", "HTTP_PROXY", "JWT_SECRET"} & os.environ.keys()
assert "JAIT_SIGN_IN_URL" not in os.environ, "settings and store profiles must not receive a login URL"
root = Path.cwd().parent
mode = (root / "scenario").read_text()
identity = "a" * 64
if verb != "create":
    assert "JAIT_VIEWER_TOKEN" not in os.environ
with (root / "operations").open("a") as log:
    print(verb, file=log)

if verb == "info":
    assert args == ["--format", "{{.ServerVersion}}"]
    print("27.0")
elif verb == "ps":
    if args[:1] == ["--all"]:
        assert args == ["--all", "--no-trunc", "--quiet", "--filter", "id=" + identity]
        if mode == "daemon-unavailable":
            sys.exit(1)
        lease = json.loads((root / "lease").read_text())
        if lease["id"] == identity:
            print(identity)
    else:
        assert args == ["--filter", "name=jait-browser-sb-", "--format", "{{.Names}}"]
        if mode == "full":
            print("jait-browser-sb-already-in-use")
elif verb == "image":
    assert args == ["inspect", "--format", "{{.Id}}", "jait/sandbox-browser:stagehand-v4"]
    print("sha256:" + "f" * 64)
elif verb == "create":
    assert args[:3] == ["--rm", "--pull=never", "--name"]
    name = args[3]
    assert re.fullmatch("jait-browser-sb-[a-f0-9]{64}", name)
    key = name.removeprefix("jait-browser-sb-")
    assert args[4:7] == ["--label", "jait.kind=browser-sandbox", "--label"]
    assert re.fullmatch(r"jait.createdAt=\d+", args[7])
    assert args[8] == "--label" and re.fullmatch(r"dev.jait.preview-attempt=[a-f0-9]{32}", args[9])
    attempt = args[9].split("=")[1]
    setup = "store" if mode == "store" else "settings"
    assert args[10:-1] == [
        "--mount", f"type=volume,source=jait-browser-{key},target=/profile",
        "--env", "JAIT_BROWSER_MODE=" + setup, "--env", "JAIT_VIEWER_TOKEN",
        "--env", "JAIT_SIGN_IN_URL", "--publish", "127.0.0.1::6080/tcp",
        "jait/sandbox-browser:stagehand-v4", "bash", "-c",
    ]
    token = os.environ["JAIT_VIEWER_TOKEN"]
    assert re.fullmatch("[a-f0-9]{64}", token)
    assert all(token not in arg for arg in args)
    assert "--remote-debugging" not in args[-1] and "--token-plugin TokenFile" in args[-1]
    assert "-localhost" in args[-1] and "--user-data-dir=/profile" in args[-1]
    assert "RestoreOnStartupURLs" in args[-1] and "chrome://extensions/" in args[-1]
    (root / "lease").write_text(json.dumps({
        "name": "/" + name, "id": identity, "running": False, "ports": None,
        "attempt": "foreign" if mode == "collision" else attempt,
    }))
    if mode in ("collision", "lost"):
        sys.exit(1)
    print(identity)
elif verb == "inspect":
    lease = json.loads((root / "lease").read_text())
    assert args[:3] == ["--type", "container", "--format"]
    assert "dev.jait.preview-attempt" in args[3] and args[4] == lease["name"][1:]
    print(json.dumps(lease))
elif verb == "start":
    assert args == [identity]
    lease = json.loads((root / "lease").read_text())
    address = "0.0.0.0" if mode == "public" else "127.0.0.1"
    binding = [{"HostIp": address, "HostPort": (root / "port").read_text()}]
    lease.update(running=True, ports={"6080/tcp": binding, "5900/tcp": None, "9223/tcp": None})
    if mode == "debugger":
        lease["ports"]["9223/tcp"] = binding
    (root / "lease").write_text(json.dumps(lease))
    print(identity)
elif verb == "stop":
    assert args == ["--time", "8", identity]
    if mode in ("stop-failed", "daemon-unavailable", "reused-name"):
        if mode == "reused-name":
            lease = json.loads((root / "lease").read_text())
            lease.update(id="b" * 64, attempt="replacement")
            (root / "lease").write_text(json.dumps(lease))
        print("No such container: " + identity, file=sys.stderr)
        sys.exit(1)
    (root / "lease").unlink()
elif verb == "rm":
    assert args == ["-f", identity]
    assert mode in ("public", "debugger", "lost")
    (root / "lease").unlink()
else:
    raise AssertionError(verb)
