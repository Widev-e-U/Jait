"""Focused Linux matrix checks. No review or coverage records are updated."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import stat
import subprocess as sp
import sys
import tempfile
import time

from matrix_reviews import REVIEWS, review_drift

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
ART = ROOT / ".jait/artifacts"
OUTPUT = ART / "gateway-rust"
DOCKER = ["docker", "--host", "unix:///var/run/docker.sock"]
SKILL = Path("packages/gateway/skills/floorplan")
GATEWAY = Path("packages/gateway-rust")
INPUT_TREES = (GATEWAY / "src", GATEWAY / "crates", GATEWAY / "tests", SKILL)
# Literal include_str!/include_bytes! inputs outside the trees above.
EMBEDDED_INPUTS = (
    Path("packages/gateway/package.json"),
    Path("packages/gateway/bin/camera.json"),
    Path("packages/gateway/bin/camera.py"),
    Path("packages/gateway/src/services/agent-work.json"),
    Path("packages/gateway/src/services/core-skill-routing.json"),
    Path("packages/gateway/skills/dependency-review/SKILL.md"),
    Path("packages/gateway/skills/machines/SKILL.md"),
    Path("tests/contract/agent-work.json"),
    Path("tests/contract/core-skill-routing.json"),
)


def tree_files(root):
    for directory in INPUT_TREES:
        for path in (root / directory).rglob("*"):
            if path.is_symlink():
                raise ValueError(f"Unexpected symlink in source tree: {path}")
            if path.is_file():
                yield path.relative_to(root)


def verify_tree(root, hashes):
    prefixes = tuple(f"{tree}/" for tree in INPUT_TREES)
    expected = {name for name in hashes if name.startswith(prefixes)}
    changed = expected.symmetric_difference(str(p) for p in tree_files(root))
    # Do not impose today's list on an older snapshot that lacks an asset.
    for path in EMBEDDED_INPUTS:
        if (root / path).is_symlink() or (root / path).exists() != (str(path) in hashes):
            changed.add(str(path))
    if changed:
        raise ValueError("Source file set changed: " + ", ".join(sorted(changed)))


def digest(path):
    if path.resolve() != path or not path.is_file():
        raise ValueError(f"Expected regular file: {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


LOOPBACK_CASES = {
    "application_mounts": "team_rooms_are_stored_per_user_and_authenticated",
    "browser_screenshot_mounts": "screenshot_is_auth_gated_project_scoped_and_image_only",
    "mobile_consent_decisions": "mobile_decisions_resolve_pending_consent_for_the_session_owner_only",
    "preview_file_mounts": "dev_file_and_preview_file_are_scoped_to_owned_projects",
    "secret_input_requests": "secret_prompts_are_answered_and_cancelled_by_their_owner_only",
    "session_unread_count": "unread_count_is_owner_scoped_and_clears_when_viewed",
}


def case_list(groups, extra):
    """Preserve first occurrence and scheduling order when batches overlap."""
    rows = []
    for group in groups or ([] if extra else ["smoke"]):
        rows.extend(line.split() for line in (HERE / f"matrix-{group}.txt").read_text().splitlines())
    rows.extend(extra)
    unique = {}
    for suite, name in rows:
        if (not re.fullmatch(r"binary_[a-z0-9_]+", suite)
                and LOOPBACK_CASES.get(suite) != name
                and suite not in {"question_registry_snapshot",
                                  "session_search_order", "user_question_requests"}
                or not re.fullmatch(r"\w+(?:::\w+)*", name)):
            raise ValueError(f"Invalid case: {suite} {name}")
        unique[suite, name] = None
    if not unique:
        raise ValueError("Empty case list")
    return list(unique)


def inputs(root, suites):
    if root == ROOT:
        files = [GATEWAY / name for name in ("Cargo.toml", "Cargo.lock", "run.mjs")]
        if (root / GATEWAY / "build.rs").exists():
            files.append(GATEWAY / "build.rs")
        files.extend(EMBEDDED_INPUTS)
        if "binary_voice_routes" in suites:
            files.extend(VOICE_INPUTS)
            files.extend(p.relative_to(root) for p in (root / "packages/shared/dist").rglob("*.js"))
        files.append(Path(REVIEWS))
        files.extend(tree_files(root))
        hashes = {str(p): digest(root / p) for p in files}
        review_drift(root, capture=hashes)
        return hashes, None
    manifest = root.parent / "frozen-source-manifest.json"
    manifest_hash = digest(manifest)
    data = json.loads(manifest.read_bytes())
    if data["source_root"] != str(root) or data["live_root"] != str(ROOT):
        raise ValueError("Frozen snapshot belongs to another checkout")
    hashes = data["workspace_outputs"] | data["sources"]
    required = [REVIEWS, "packages/gateway-rust/Cargo.toml", "packages/gateway-rust/Cargo.lock",
                "packages/gateway-rust/src/main.rs", "packages/gateway-rust/run.mjs",
                *(f"packages/gateway-rust/tests/{suite}.rs" for suite in suites)]
    if not all(name in data["sources"] for name in required) or not data["workspace_outputs"]:
        raise ValueError("Incomplete frozen snapshot")
    verify_tree(root, hashes)
    return hashes, manifest_hash


def checked_lines(root, hashes):
    for name, value in hashes.items():
        path = root / name
        if (not name or Path(name).parts[0] in {".git", ".agents", ".codex", ".aws"}
                or Path(name).is_absolute() or ".." in Path(name).parts or ".jait" in Path(name).parts
                or Path(name).name == ".env" or any(c in name for c in "\n\r\\")
                or not isinstance(value, str) or not re.fullmatch("[a-f0-9]{64}", value) or path.resolve() != path):
            raise ValueError(f"Unsafe input: {name}")
        yield f"{value}  {path}\n"


def review_check(hashes):
    report = review_drift(ROOT, hashes)
    if report["changed"] or digest(ROOT / REVIEWS) != hashes[REVIEWS]:
        raise ValueError("Reviews changed since freeze: " + json.dumps(report, ensure_ascii=False))
    return report


def build(root, work, suites):
    env = {"RUSTUP_TOOLCHAIN": "nightly", "CARGO_INCREMENTAL": "1", "CARGO_BUILD_JOBS": "2",
           **os.environ, "JAIT_RUST_BUILD_QUEUE_ROOT": str(ROOT)}
    env["JAIT_MATRIX_INPUTS_SHA256"] = digest(work / "inputs.sha256")
    if root != ROOT:
        env["CARGO_NET_OFFLINE"] = "true"
    result = sp.run(["node", HERE / "matrix-build.mjs", *suites], cwd=root,
                    env=env, stdout=sp.PIPE, text=True)
    if result.returncode:
        raise SystemExit(result.returncode)
    copied = {name: checksum for checksum, name in (line.split() for line in result.stdout.splitlines())}
    if set(copied) != {"jait-gateway", *suites}:
        raise ValueError("Incomplete executable list")
    print("Compiled inputs matched and binaries were copied under the Rust queue lock.", flush=True)
    return copied


# Match the existing private fixture directories without adding writable mounts.
SUITE_DIRECTORIES = {
    "application_mounts": "mounts",
    "binary_assistant_profiles": "binary-assistant-profile-tests",
    "binary_network_security_routes": "binary-net-store-tests",
    "binary_project_repository_assignment": "binary-project-repository-tests",
    "binary_providers_routes": "binary-providers-tests",
    "binary_repo_proposals_routes": "binary-proposals-tests",
    "binary_secrets_routes": "binary-secrets-tests",
    "binary_skills_discovery": "binary-skills-tests",
    "binary_terminals_routes": "binary-terminals-tests",
}


GIT_CASES = {
    ("binary_thread_routes", "team_room_delivery_waits_for_resume_and_runs_once_in_its_own_worktree"),
    ("binary_node_credentials", "outbound_primary_link_serves_granted_filesystem_and_shuts_down"),
}

# These tests also need a checked, read-only substitute for remote commands.
GIT_CONSENT_COMMANDS = {
    ("binary_git_routes", "github_forge_routes_use_the_owner_token_after_network_consent_through_the_binary"): "forge/gh",
    ("binary_git_routes", "git_fetch_and_pull_require_destination_consent_through_the_binary"): "network/git",
}

PR_COMMANDS = {
    ('binary_coverage_100_batch1', 'pull_request_conflict_resolution_through_the_binary'):
        'pr-conflict',
    ('binary_coverage_100_batch1b', 'git_stacked_action_commit_push_pr_commit_flow_and_thread_create_pr_through_the_binary'):
        'pr-stacked',
}

GIT_REQUIRED = set(PR_COMMANDS) | GIT_CASES | set(GIT_CONSENT_COMMANDS) | {
    ("binary_coverage_100_batch2", "plan_runs_dag_claims_verification_and_resume_through_the_binary"),
    ("binary_git_commit_message", "generate_commit_message_uses_the_owners_model_through_the_binary"),
    ("binary_git_routes", "git_routes_operate_on_owned_repositories_through_the_binary"),
    ("binary_git_routes", "git_worktree_routes_create_and_remove_sibling_worktrees_through_the_binary"),
    ("binary_plan_run_privacy", "plan_run_reads_prevent_storage_without_changing_the_saved_run"),
    ("binary_plans_routes", "plan_integration_reports_owned_local_review_branch_through_the_binary"),
    ("binary_plans_routes", "worker_acp::plan_tools_supervised_acp_writes_only_after_owner_consent_and_revokes_changed_profiles"),
    ("binary_profiles_and_services", "project_check::persona_self_check_runs_assigned_project_once_after_a_historical_block"),
    ("binary_repos", "stage_option_like_filename_does_not_stage_other_files"),
    ("binary_session_routes", "plan_run_apply_and_cleanup_work_through_the_binary"),
    ("binary_session_routes", "session_loop_checks_plan_and_retry_tool_work_through_the_binary"),
    ("binary_repo_proposals_routes", "repository_todos_and_proposal_aliases_are_owner_scoped"),
}


def copy_git(work):
    source = Path("/usr/bin/git")
    if source.resolve(strict=True) != source or not source.is_file():
        raise ValueError("Expected a regular system Git executable")
    metadata = source.stat()
    if metadata.st_uid != 0 or metadata.st_mode & 0o022 or not os.access(source, os.X_OK):
        raise ValueError("Unsafe system Git executable")
    checksum = digest(source)
    target = work / "git"
    with source.open("rb") as src, target.open("xb") as dest:
        shutil.copyfileobj(src, dest)
    target.chmod(0o500)
    if digest(target) != checksum:
        raise ValueError("Git executable changed during copy")
    return checksum


VOICE_CASES = {
    ("binary_voice_routes", "whisper_transcribes_raw_and_prompted_audio_through_the_binary"),
    ("binary_voice_routes", "gpt_and_elevenlabs_transcribe_configured_audio_through_the_binary"),
}
VOICE_ENTRY = GATEWAY / "tests/fixtures/voice-reference.ts"
VOICE_INPUTS = {VOICE_ENTRY, Path("packages/gateway/src/config.ts"), Path("packages/gateway/src/state-directory.ts"),
                Path("packages/gateway/src/voice/service.ts")}


def voice_reference(root, work, hashes):
    """Bundle the actual reference for Node, without mounting the checkout or installing packages."""
    bundle, meta = work / "voice-reference.mjs", work / "voice-inputs.json"
    if not all(hashes.get(str(p)) == digest(root / p) for p in VOICE_INPUTS):
        raise ValueError("Missing or changed transcription source")
    sp.run(["bun", "--no-env-file", "--no-install", "build", str(VOICE_ENTRY), "--target=node",
            f"--outfile={bundle}", f"--metafile={meta}"], cwd=root, check=True, timeout=60,
           env={"PATH": os.environ["PATH"], "TMPDIR": str(work), "__JAIT_CLI": "1"})
    sources = json.loads(meta.read_bytes())["inputs"]
    if not all(str(p) in sources for p in VOICE_INPUTS):
        raise ValueError("Incomplete transcription bundle")
    dependencies = {}
    for key in sources:
        path = (root / key).resolve()
        if path.is_relative_to(ROOT / "node_modules"):
            # Installed dependencies are shared with the snapshot. Only the emitted
            # bundle is mounted. Record and recheck all contributing packages.
            relative = str(path.relative_to(ROOT))
            if not re.fullmatch(r"node_modules/\.bun/(dotenv|zod)@[^/]+/node_modules/\1/[\w./-]+\.(js|json)", relative):
                raise ValueError(f"Unexpected transcription dependency: {key}")
            dependencies[relative] = digest(path)
        elif (key not in hashes or path != root / key
              or (Path(key) not in VOICE_INPUTS and not key.startswith("packages/shared/dist/"))
              or digest(path) != hashes[key]):
            raise ValueError(f"Unverified transcription source: {key}")
    bundle.chmod(0o400)
    return {"bundle": digest(bundle), "dependencies": dependencies}


def verify_voice(work, voice):
    if (voice is None or digest(work / "voice-reference.mjs") != voice["bundle"]
            or any(digest(ROOT / k) != v for k, v in voice["dependencies"].items())):
        raise ValueError("Missing or changed transcription fixture")


PREVIEW_CASE = ("binary_session_routes", "managed_preview_live_view_works_through_the_binary")
PREVIEW_HELPER = GATEWAY / "tests/fixtures/fake-managed-preview-docker.py"


def preview_runtime(root, work, hashes):
    base = work / "preview"
    base.mkdir()
    files = {}

    def stage(source, relative, executable=False):
        target = base / relative
        checksum = digest(source)
        if source != root / PREVIEW_HELPER:
            st = source.stat()
            if not source.is_relative_to("/usr") or st.st_uid or st.st_mode & 0o022:
                raise ValueError(f"Untrusted preview dependency: {source}")
        elif checksum != hashes[str(PREVIEW_HELPER)]:
            raise ValueError("Preview helper changed")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
        target.chmod(0o555 if executable else 0o444)
        if digest(target) != checksum:
            raise ValueError(f"Preview copy changed: {target}")
        files[str(relative)] = [str(source), checksum]
        return target

    stage(root / PREVIEW_HELPER, "helper", True)
    exe = Path("/usr/bin/python3").resolve(strict=True)
    python = stage(exe, "python3", True)
    imports = 'import base64,hashlib,json,pathlib,select,socket,sys,time,random,struct,zlib,urllib.parse,encodings.ascii,encodings.latin_1; print(sys.base_prefix,sys.version_info.minor); print(*sorted(set(x.__file__ for x in sys.modules.copy().values() if getattr(x,"__file__",""))),sep="\\n")'
    header, *modules = sp.check_output([exe, "-ISB", "-c", imports], text=True, timeout=5).splitlines()
    prefix, minor = header.split()
    if prefix != "/usr" or not minor.isdecimal():
        raise ValueError("Unexpected system Python prefix")
    lib = Path("/usr/lib") / ("python3." + minor)
    binaries = [python]
    for source in map(Path, modules):
        copy = stage(source, Path("stdlib") / source.relative_to(lib))
        if source.suffix == ".so":
            binaries.append(copy)
    listing = sp.check_output(["ldd", *binaries], text=True, timeout=15)
    if "not found" in listing:
        raise ValueError("Missing Python dependency")
    libraries = sorted(set(re.findall(r"^\s+(?:\S+ => )?(/(?:usr/)?lib\S*) \(0x", listing, re.M)))
    mounts = {"helper": str(root / PREVIEW_HELPER), "python3": "/usr/bin/python3", "stdlib": str(lib)}
    for index, library in enumerate(libraries):
        key = f"lib-{index}"
        stage(Path(library).resolve(strict=True), key, True)
        mounts[key] = library
    return {"files": files, "mounts": mounts}


def verify_preview(work, preview):
    base = work / "preview"
    actual = {str(p.relative_to(base)) for p in base.rglob("*") if p.is_symlink() or not p.is_dir()}
    if actual != set(preview["files"]):
        raise ValueError("Preview runtime file set changed")
    for relative, (source, checksum) in preview["files"].items():
        mode = 0o444 if relative.startswith("stdlib/") else 0o555
        if ((base / relative).stat().st_mode & 0o7777 != mode
                or digest(Path(source)) != checksum or digest(base / relative) != checksum):
            raise ValueError(f"Preview dependency changed: {relative}")


def isolated_command(root, work, hashes, *, git_digest=None, voice=None, preview=None):
    manifest = root / GATEWAY
    artifacts = root / ".jait/artifacts"
    target = artifacts / "gateway-rust-target/debug"
    uid, gid = os.getuid(), os.getgid()
    image = sp.check_output(DOCKER + ["image", "inspect", "--format", "{{.Id}}", "node:24-alpine"],
                            text=True, timeout=15).strip()
    if not re.fullmatch("sha256:[a-f0-9]{64}", image):
        raise ValueError("No pinned local image")
    args = DOCKER + ["run", "--rm", "--init", "--pull=never", "--network", "none", "--read-only",
                     "--cap-drop=ALL", "--security-opt", "no-new-privileges", "--user", f"{uid}:{gid}",
                     "--memory=2g", "--cpus=2", "--pids-limit=384", "--workdir", str(manifest)]

    def bind(source, destination):
        args.extend(["--mount", f"type=bind,source={source},destination={destination},readonly"])

    executables = list((work / "bin").iterdir())
    if git_digest is not None:
        if digest(work / "git") != git_digest:
            raise ValueError("Git fixture changed before library discovery")
        executables.append(work / "git")
    listing = sp.check_output(["ldd", *executables], text=True, timeout=30)
    libraries = set(re.findall(r"^\s+(?:\S+ => )?(/(?:usr/)?lib\S*) \(0x", listing, re.M))
    library_slots = {}
    for index, library in enumerate(sorted(libraries)):
        copy = work / f"lib-{index}"
        shutil.copy(library, copy)
        bind(copy, library)
        library_slots[library] = len(args) - 1
    bind(work / "bin", target)
    if any(name.startswith("binary_floorplan") for name in os.listdir(work / "bin")):
        skill = work / "skill"
        for name, checksum in hashes.items():
            path = Path(name)
            if path.is_relative_to(SKILL):
                dest = skill / path.relative_to(SKILL)
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(root / path, dest)
                if digest(dest) != checksum:
                    raise ValueError(f"Skill changed: {name}")
        skill_path = root / SKILL
        bind(skill, skill_path)
        args += ["--env", f"JAIT_TEST_FLOORPLAN_SKILL_DIR={skill_path}",
                 "--env", "JAIT_TEST_NODE_BIN=/usr/local/bin/node"]
    update_suite = "binary_coverage_100_batch1"
    update_case = "gateway_update_apply_stages_validates_and_hands_off_to_systemd_through_the_binary"
    update_fixtures = Path("tests/fixtures/update-command-stubs")
    update_mounts = []
    if (work / "bin" / update_suite).is_file():
        for name in ("npm-stub", "systemd-run-stub"):
            relative = update_fixtures / name
            copy = work / name
            shutil.copyfile(manifest / relative, copy)
            if digest(copy) != hashes[str(GATEWAY / relative)]:
                raise ValueError(f"Update command fixture changed: {relative}")
            copy.chmod(0o500)
            update_mounts.extend(["--mount", f"type=bind,source={copy},destination={manifest / relative},readonly"])
        update_mounts += ["--env", f"JAIT_TEST_UPDATE_COMMAND_STUBS={manifest / update_fixtures}"]
    args += ["--env", f"TMPDIR={artifacts}/disposable"]

    probes = {
        ("binary_ws_messages", "node_update_apply_checks_authority_and_correlates_replies_through_the_binary"):
            ("npm", "JAIT_TEST_NODE_UPDATE_NPM"),
        ("binary_boot_services", "boot_services_plugins_graphify_sandbox_and_mcp_run_through_the_binary"):
            ("graphify", "JAIT_TEST_GRAPHIFY"),
        ("binary_code_graph", "owner_index_builds_the_graph_through_the_binary"):
            ("graph-extractor", "JAIT_TEST_GRAPH_EXTRACTOR"),
        ("binary_coverage_100_batch2", "network_ssh_test_and_deploy_enforce_scope_and_work_through_the_binary"):
            ("fake-ssh", "JAIT_TEST_FAKE_SSH"),
        ("binary_coverage_100_batch1", "provider_account_lifecycle_opencode_go_and_codex_reset_credit_through_the_binary"):
            ("codex-stub", "JAIT_TEST_RESET_CREDIT_STUB"),
        ("binary_skills_discovery", "skill_tool_install_executes_npm_and_refreshes_bin_cache_through_the_binary"):
            ("skills/npm", "JAIT_TEST_SKILL_NPM"),
        ("binary_profiles_and_services", "browser_profiles_use_pinned_docker_and_reclaim_owned_sessions_through_the_binary"):
            ("profile-docker", "JAIT_TEST_PROFILE_DOCKER"),
        ("binary_misc_routes", "update_check_reads_registry_version_through_the_binary"):
            ("registry/npm", "JAIT_TEST_REGISTRY_NPM"),
        ("binary_misc_routes", "maintenance_run_executes_checks_persists_runs_and_creates_proposed_fix_plan"):
            ("bun", "JAIT_TEST_MAINTENANCE_BUN"),
    }

    provider_commands = {
        ("binary_providers_routes", "acp_provider_login_and_logout_through_the_binary"):
            ("acp-login", ("codex", "claude", "codex-acp", "claude-acp", "browser-acp", "plain-acp")),
        ("binary_providers_routes", "configured_acp_agent_managed_auth_status_through_the_binary"):
            ("acp-status", ("codex", "claude", "signed-in-acp", "plain-acp")),
        ("binary_providers_routes", "local_provider_cli_update_through_the_binary"):
            ("provider-install", ("npm", "codex")),
        ("binary_providers_routes", "provider_update_checks_background_service_populates_and_refreshes_provider_updates"):
            ("provider-version", ("codex",)),
    }

    def mount_probe(cmd, filename, *, destination=None):
        relative = Path("tests/fixtures/offline-commands") / filename
        source = manifest / relative
        copy = work / filename
        copy.parent.mkdir(exist_ok=True)
        expected = hashes[str(GATEWAY / relative)]
        if digest(source) != expected:
            raise ValueError(f"Offline command fixture changed: {relative}")
        if not copy.exists():
            with source.open("rb") as src, copy.open("xb") as dest:
                shutil.copyfileobj(src, dest)
            copy.chmod(0o500)
        if digest(copy) != expected or copy.stat().st_mode & 0o777 != 0o500:
            raise ValueError(f"Offline command fixture changed: {relative}")
        cmd += ["--mount", f"type=bind,source={copy},destination={destination or source},readonly"]
        return source

    def command(suite, name):
        cmd = args.copy()
        if (suite, name) == ("binary_misc_routes",
                             "plugin_records_are_discovered_configured_disabled_and_uninstalled_through_binary"):
            # This fixture clears PATH. Bind only the checked forwarder to the
            # pinned image's Node in the default Linux executable search path.
            mount_probe(cmd, "plugin-node", destination="/usr/bin/node")
        if (suite, name) == PREVIEW_CASE:
            if preview is None:
                raise ValueError("Missing managed preview runtime")
            verify_preview(work, preview)
            for relative, destination in preview["mounts"].items():
                mount = f"type=bind,source={work / 'preview' / relative},destination={destination},readonly"
                # Replace a shared library only in this case's private argument list.
                if destination in library_slots:
                    cmd[library_slots[destination]] = mount
                else:
                    cmd += ["--mount", mount]
            short = ART / "disposable"
            if short != artifacts / "disposable":
                cmd += ["--tmpfs", f"{short}:uid={uid},gid={gid},mode=0700,noexec,nosuid,nodev,size=128m"]
            cmd += ["--env", f"JAIT_PREVIEW_TEST_ARTIFACTS={short}"]
        if (suite, name) in VOICE_CASES:
            verify_voice(work, voice)
            bundle = work / "voice-reference.mjs"
            target_script = manifest / bundle.name
            cmd += ["--mount", f"type=bind,source={bundle},destination={target_script},readonly",
                    "--env", f"JAIT_TEST_VOICE_REFERENCE={target_script}"]
        if (suite, name) in GIT_REQUIRED:
            if git_digest is None or digest(work / "git") != git_digest:
                raise ValueError("Missing or changed Git fixture")
            cmd += ["--mount", f"type=bind,source={work / 'git'},destination=/usr/bin/git,readonly",
                    "--env", "GIT_CONFIG_NOSYSTEM=1"]
        if (suite, name) == ("binary_providers_routes",
                             "ollama_cloud_credentials_are_verified_before_saving_through_the_binary"):
            relative = Path("tests/fixtures/ollama-tls/ca.pem")
            source = manifest / relative
            copy = work / "ollama-ca.pem"
            shutil.copyfile(source, copy)
            if digest(copy) != hashes[str(GATEWAY / relative)]:
                raise ValueError(f"Cloud test certificate changed: {relative}")
            copy.chmod(0o400)
            cmd += ["--mount", f"type=bind,source={copy},destination={source},readonly"]
        if (suite, name) in PR_COMMANDS:
            folder = PR_COMMANDS[suite, name]
            for helper in ("git-upload-pack", "git-receive-pack"):
                cmd += ["--mount", f"type=bind,source={work / 'git'},destination=/usr/bin/{helper},readonly"]
            for filename in ("git", "gh"):
                mount_probe(cmd, Path(folder) / filename)
            directory = manifest / "tests/fixtures/offline-commands" / folder
            cmd += ["--env", f"JAIT_TEST_PR_COMMANDS={directory}"]
        if (suite, name) in GIT_CONSENT_COMMANDS:
            source = mount_probe(cmd, GIT_CONSENT_COMMANDS[suite, name])
            cmd += ["--env", f"JAIT_TEST_GIT_CONSENT_COMMAND={source}"]
        if (suite, name) in probes:
            filename, key = probes[suite, name]
            source = mount_probe(cmd, filename)
            cmd += ["--env", f"{key}={source}"]
        if (suite, name) in provider_commands:
            folder, files = provider_commands[suite, name]
            for filename in files:
                mount_probe(cmd, Path(folder) / filename)
            directory = manifest / "tests/fixtures/offline-commands" / folder
            cmd += ["--env", f"JAIT_TEST_PROVIDER_COMMANDS={directory}"]
        if (suite, name) == (update_suite, update_case):
            cmd += update_mounts
        private = SUITE_DIRECTORIES.get(suite, suite.replace("_", "-") + "-tests")
        for directory in {"disposable", "binary-sessions-projects-tests", private}:
            cmd += ["--tmpfs", f"{artifacts}/{directory}:uid={uid},gid={gid},mode=0700,noexec,nosuid,nodev,size=128m"]
        return cmd + ["--entrypoint", str(target / suite), image, "--exact", name]
    return image, command


def passed(name, status, output):
    return (status == 0 and re.findall(r"^test (\S+) \.\.\. (.*)$", output, re.M) == [(name, "ok")]
            and len(re.findall(r"^test result: ", output, re.M)) == 1
            and re.search(r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", output, re.M) is not None)


def run_cases(cases, workers, command, evidence, work):
    def execute(index):
        suite, name = cases[index]
        log = evidence / f"{index:03d}-{suite}.log"
        start = time.monotonic()
        cid = work / f"case-{index}.cid"
        cmd = command(suite, name)
        cmd[len(DOCKER)+1:len(DOCKER)+1] = ["--cidfile", str(cid)]
        with log.open("xb") as stream:
            try:
                status = sp.run(cmd, stdout=stream, stderr=sp.STDOUT, timeout=180).returncode
            except sp.TimeoutExpired:
                status = 124
                # Killing the client alone can strand an isolated gateway.
                if cid.is_file() and not cid.is_symlink():
                    container = cid.read_text().strip()
                    if re.fullmatch("[0-9a-f]{64}", container):
                        sp.run(DOCKER + ["kill", container], stdout=stream, stderr=sp.STDOUT, timeout=15)
        return dict(suite=suite, name=name, log=log.name, seconds=round(time.monotonic() - start, 3),
                    exit=status, passed=passed(name, status, log.read_text(errors="replace")))

    with ThreadPoolExecutor(max_workers=workers) as pool:
        results = list(pool.map(execute, range(len(cases))))
    for row in results:
        print(row["suite"], row["name"])
        print((evidence / row["log"]).read_text(errors="replace"), flush=True)
    return results


def copy_identity(info):
    return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def verify_copies(work, expected):
    folder = work / "bin"
    identities = {p.name: copy_identity(p.lstat()) for p in folder.iterdir()}
    if {name: digest(folder / name) for name in identities} != expected:
        raise ValueError("Copied executables changed")
    return identities


def release_verified_copies(work, identities):
    """Drop only this successful run's checked copies, under the runner's task lock."""
    folder = work / "bin"
    if work.parent != ART / "disposable" or not re.fullmatch(
            r"matrix-binaries-[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}", work.name):
        return
    try:
        if folder.resolve(strict=True) != folder or any(
                os.path.lexists(p / ".keep") for p in (ART, work.parent, work)):
            return
        # Apply the same nested pin, checkout and mount protections as the daily sweep.
        walk = runpy.run_path(str(ROOT / "scripts/artifact-retention.py"))["walk"]
        if any({".git", ".keep"}.intersection(dirs + files) for _, dirs, files in walk(work)):
            return
        fd = os.open(folder, os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            files = {name: os.stat(name, dir_fd=fd, follow_symlinks=False) for name in os.listdir(fd)}
            if (files.keys() != identities.keys()
                    or any(not stat.S_ISREG(s.st_mode) or s.st_nlink != 1 or s.st_uid != os.getuid()
                           or copy_identity(s) != identities[name] for name, s in files.items())):
                return
            for name in files:
                os.unlink(name, dir_fd=fd)
        finally:
            os.close(fd)
    except (OSError, RuntimeError) as error:
        print(f"Private copy cleanup deferred: {error}", file=sys.stderr)


def run(root, work, cases, requested):
    suites = list(dict.fromkeys(suite for suite, _ in cases))
    hashes, manifest_hash = inputs(root, suites)
    reviews = review_check(hashes)
    if reviews["stale"]:
        print(f'{len(reviews["stale"])} existing stale reviews need fresh evidence before closeout.', flush=True)
    evidence = Path(tempfile.mkdtemp(prefix="matrix-batch-", dir=OUTPUT))
    print("Matrix evidence:", evidence, flush=True)
    checks = work / "inputs.sha256"
    checks.write_text("".join(checked_lines(root, hashes)))
    shutil.copyfile(checks, evidence / "inputs.sha256")
    build_start = time.monotonic()
    copied = build(root, work, suites)
    build_stats = json.loads((work / "build-stats.json").read_text())
    build_stats["worker_ms"] = round((time.monotonic() - build_start) * 1000)
    if build_stats.get("shared"):
        print(f'Shared a concurrent build ({build_stats["worker_ms"] / 1000:.2f}s including queue and copies).', flush=True)
    else:
        print(f'Cargo reused {build_stats["fresh"]}/{build_stats["artifacts"]} outputs '
              f'in {build_stats["cargo_ms"] / 1000:.2f}s '
              f'({build_stats["worker_ms"] / 1000:.2f}s including queue, checks and copies).', flush=True)
    verify_copies(work, copied)
    git_digest = copy_git(work) if GIT_REQUIRED.intersection(cases) else None
    voice = voice_reference(root, work, hashes) if VOICE_CASES.intersection(cases) else None
    preview = preview_runtime(root, work, hashes) if PREVIEW_CASE in cases else None
    image, command = isolated_command(root, work, hashes, git_digest=git_digest, voice=voice, preview=preview)
    available = int(re.search(r"MemAvailable:\s+(\d+)", Path("/proc/meminfo").read_text())[1]) // 1024
    workers = min(requested, len(cases), max(1, (available - 1800) // 2048))
    print(f"Running {len(cases)} cases with {workers} workers", flush=True)
    start = time.monotonic()
    results = run_cases(cases, workers, command, evidence, work)
    elapsed = round(time.monotonic() - start, 3)
    report = dict(root=str(root), manifest=manifest_hash, binaries=copied, image=image, workers=workers,
                  build=build_stats, seconds=elapsed, reviews=reviews, cases=results, verified=False)
    if git_digest is not None:
        report["git"] = git_digest
    if voice is not None:
        report["voice"] = voice
    if preview is not None:
        report["preview"] = preview
        verify_preview(work, preview)
    summary = evidence / "report.json"
    summary.write_text(json.dumps(report, indent=2) + "\n")
    checked = verify_copies(work, copied)
    if voice is not None:
        verify_voice(work, voice)
    if git_digest is not None and digest(work / "git") != git_digest:
        raise ValueError("Git fixture changed during testing")
    if (evidence / "inputs.sha256").read_text() != "".join(checked_lines(root, hashes)):
        raise ValueError("Batch input list changed")
    sp.run(["sha256sum", "--quiet", "--strict", "-c", evidence / "inputs.sha256"], check=True)
    if manifest_hash:
        verify_tree(root, hashes)
    if manifest_hash and digest(root.parent / "frozen-source-manifest.json") != manifest_hash:
        raise ValueError("Snapshot manifest changed")
    if not manifest_hash and inputs(root, suites)[0] != hashes:
        raise ValueError("Live inputs changed during testing")
    if review_check(hashes) != reviews:
        raise ValueError("Review inputs changed during testing")
    if not all(row["passed"] for row in results):
        raise ValueError("Missing or failed cases: " + ", ".join(r["name"] for r in results if not r["passed"]))
    report["verified"] = True
    summary.write_text(json.dumps(report, indent=2) + "\n")
    release_verified_copies(work, checked)
    print(f"Verified {len(results)} offline binary cases in {elapsed}s with unchanged inputs.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--workers", type=int, choices=range(1, 5), default=4)
    parser.add_argument("--group", action="append", choices=["smoke", "floorplan"])
    parser.add_argument("--case", action="append", nargs=2, default=[], metavar=("SUITE", "TEST"))
    parser.add_argument("--affected", action="store_true", help="run tests for stale comparisons")
    parser.add_argument("--list", action="store_true", help="show selected tests without building")
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--refresh", nargs="?", metavar="LANE",
                        const=os.environ.get("JAIT_RUST_VALIDATION_RUN") or "matrix-local",
                        help="refresh and test a private snapshot (default JAIT_RUST_VALIDATION_RUN or matrix-local)")
    source.add_argument("--frozen", metavar="LANE", help="use a prepared validate-frozen.py run")
    args = parser.parse_args()
    work = Path(os.environ["JAIT_DISPOSABLE_DIR"])
    if work.parent != ART / "disposable" or work.resolve() != work or OUTPUT.resolve() != OUTPUT:
        raise ValueError("Expected project-local artifacts")
    OUTPUT.mkdir(exist_ok=True)
    # Default smoke runs include affected comparisons. Explicit selections stay focused.
    if args.affected or not (args.group or args.case):
        affected = set()
        review_drift(ROOT, affected=affected)
        if not args.affected:
            args.group = ["smoke"]
        args.case.extend(sorted(affected))
        if not args.group and not args.case:
            print("No stale comparisons.")
            return
    cases = case_list(args.group, args.case)
    if args.list:
        for suite, name in cases:
            print(suite, name)
        return
    label = args.refresh if args.refresh is not None else args.frozen
    if label is None:
        run(ROOT, work, cases, args.workers)
        return
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}", label):
        parser.error("Expected a simple snapshot name")
    snapshot = runpy.run_path(str(HERE / "validate-frozen.py"), init_globals={"SNAPSHOT_LABEL": label})
    lane, root = snapshot["OUTPUT"], snapshot["SNAPSHOT"]
    if (root.resolve() != root or (lane / "validation.lock").is_symlink()
            or (args.refresh is None and not root.is_dir())):
        raise ValueError("Expected a valid project-local snapshot")
    with snapshot["acquire_run_lock"](lane):
        if args.refresh is not None:
            print(f"Refreshing snapshot {label}. Reuse this name across edits to keep its build cache.", flush=True)
            snapshot["run_locked"](prepare_only=True)
        run(root, work, cases, args.workers)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, RuntimeError, OSError, sp.SubprocessError) as error:
        sys.exit(f"Matrix verification failed: {error}")
