"""Run host and optional iPhone UI tests against normal disposable Noise servers."""

import contextlib
import hashlib
import http.client
import json
import os
import re
import secrets
import select
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path
from typing import TYPE_CHECKING
from uuid import uuid4

from ios_reconnect import FixtureControl, background, reconnect_fixture

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "noise"))

if TYPE_CHECKING:
    from ..noise.noise_fixture import NoiseFixture
else:
    from noise_fixture import NoiseFixture

UI_SUITE = "RothcoldUITests/IOSWorkspaceUITests"
UI_TRANSFER = f"{UI_SUITE}/testVerifiedWorkspaceRestoreAndFilePreview"
UI_REVOCATION = f"{UI_SUITE}/testVerifiedWorkspaceRevocationAndReconnect"
UI_TIMELINE = f"{UI_SUITE}/testThreadTimelineViewport"
UI_CATEGORY = f"{UI_SUITE}/testCategoryDirectoryAndComposer"
UI_HOSTED = f"{UI_SUITE}/testHostedOfficialAccountIntegrationHistoryAndPasswordChange"
UI_KNOWLEDGE = "RothcoldUITests/IOSKnowledgeUITests"
HOSTED_USERNAME = "fixture-owner"
HOSTED_SIGN_IN = " fixture password "  # Accepted only by the disposable loopback fixture.


@contextlib.contextmanager
def server(binary, *, multi_agent=False):
    with tempfile.TemporaryDirectory(prefix="rothcold-ios-noise-") as directory:
        workspace = Path(directory) / "workspace"
        owner, adapter = secrets.token_hex(32), secrets.token_hex(32)
        server_env = {
            "ROTHCOLD_DATA_DIR": str(workspace),
            "ROTHCOLD_NOISE_NATIVE_BIND": "127.0.0.1:0",
            "ROTHCOLD_AGENT_OWNER_TOKEN": owner,
            "ROTHCOLD_AGENT_ADAPTER_TOKEN": adapter,
        }
        if multi_agent:
            server_env.update(ROTHCOLD_MULTI_AGENT="1", ROTHCOLD_MULTI_AGENT_BACKENDS="hermes")
        pin = subprocess.check_output([binary, "noise-pin"], env=server_env, text=True, timeout=5).strip()
        with subprocess.Popen([binary], env=server_env, stdout=subprocess.PIPE) as process:
            try:
                assert process.stdout is not None
                lines = bytearray()
                while lines.count(b"\n") < 2:
                    assert select.select([process.stdout], [], [], 10)[0], "normal server did not start"
                    data = os.read(process.stdout.fileno(), 16384)
                    assert data, "normal server did not start; check that adapter port 8766 is free"
                    lines.extend(data)
                adapter_line, native_line, *_ = lines.decode().splitlines()
                assert adapter_line == "Mimir adapter listening on http://127.0.0.1:8766"
                address = native_line.removeprefix("Mimir native Noise listening on ")
                assert address.startswith("127.0.0.1:")
                yield {"IOS_NOISE_TEST_ADDRESS": address, "IOS_NOISE_TEST_PIN": pin, "IOS_NOISE_TEST_OWNER": owner}, adapter, workspace
            finally:
                stop_process(process)


def stop_process(process):
    if process.poll() is None:
        process.terminate()
    try:
        process.wait(5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def adapter_call(token, operation, **fields):
    connection = http.client.HTTPConnection("127.0.0.1", 8766, timeout=5)
    try:
        connection.request("POST", f"/adapter/{operation}", body=json.dumps(fields), headers={
            "Origin": "http://127.0.0.1:8766", "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
        })
        response = connection.getresponse()
        assert response.status == 200, (operation, response.status)
        return json.load(response)
    finally:
        connection.close()


def fixture_client(driver, env, label):
    client = NoiseFixture(driver, env["IOS_NOISE_TEST_ADDRESS"], env["IOS_NOISE_TEST_PIN"])
    try:
        receipt = client.call("login_native", owner_token=env["IOS_NOISE_TEST_OWNER"], name=label)
        assert receipt["type"] == "native_login"
        return client
    except BaseException:
        client.close()
        raise


def check_business(harness, driver, env, adapter, artifacts):
    client = fixture_client(driver, env, "Business fixture seeder")
    try:
        turn, reply = str(uuid4()), str(uuid4())
        _, thread = client.start({"id": turn, "text": "First turn", "attachments": []})
        chat = thread["id"]
        assert adapter_call(adapter, "claim")["id"] == turn
        adapter_call(adapter, "admission", id=turn, accepted=True)
        cards = [{"chat": chat, "id": "approval-a", "choices": ["once"]},
                 {"chat": chat, "id": "approval-b", "choices": ["deny"]}]
        for card in cards:
            adapter_call(adapter, "update", chat=chat, turn=turn, id=card["id"], kind="progress", text=card["id"])
        adapter_call(adapter, "claim", approvals=cards)
        runner_env = {**env, "IOS_NOISE_TEST_ARTIFACTS": str(artifacts)}
        subprocess.run([harness, "approve", chat, turn], env=runner_env, check=True, timeout=5)
        assert adapter_call(adapter, "claim", approvals=cards) == {"approval": "approval-b", "chat": chat, "choice": "deny"}
        adapter_call(adapter, "connect")
        assert client.send(chat, {"id": reply, "text": "Wait behind the unknown", "attachments": []})
        assert adapter_call(adapter, "claim") is None
        adapter_call(adapter, "slash-catalog", catalog={"commands": ["status"], "skills": ["synthetic-skill"]})
        subprocess.run([harness, "recover", chat, turn], env=runner_env, check=True, timeout=5)
        assert adapter_call(adapter, "claim")["id"] == reply
        adapter_call(adapter, "final", chat=chat, id=turn, text="Late final remains on the original turn")
        assert client.history(chat)[0]["answer"] == "Late final remains on the original turn"
        assert client.pages("inbox")[0]["unread"] is True
        adapter_call(adapter, "push", chat=chat, id=str(uuid4()), text="Proactive delivery")
        subprocess.run([harness, "unread", chat, turn], env=runner_env, check=True, timeout=5)
    finally:
        client.call("logout")
        client.close()
    print("Typed slash catalog, two live choices, no decision replay, FIFO unknown/release and late final passed.")


def seed_simulator(driver, env, adapter, artifacts, manifest=None):
    client = fixture_client(driver, env, "Simulator seeder")
    try:
        identities = {}
        fixtures = Path(__file__).resolve().parents[1] / "fixtures"
        for role, name in (("owner", "Mira Fixture"), ("agent", "Kite Fixture")):
            data = (fixtures / f"{role}-avatar.png").read_bytes()
            avatar = client.call("fixture_upload", purpose="avatar", filename=f"fixture-{role}.png", bytes=list(data))["attachment"]
            identities[role] = {"name": name, "avatar": {"type": "set", "id": avatar["id"]}}
        assert identities["owner"]["avatar"]["id"] != identities["agent"]["avatar"]["id"]
        client.call("update_profile", **identities)
        svg = client.upload("download-only.svg", (artifacts / "download-only.svg").read_bytes())
        payload = (artifacts / "ios-cross-client.bin").read_bytes()
        binary = client.upload("ios-cross-client.bin", payload)
        attachments = [svg["id"], binary["id"]]
        if manifest is not None:  # The revocation fixture needs a protected message preview, not a profile modal.
            raster = client.upload("private-preview.png", (fixtures / "owner-avatar.png").read_bytes())
            attachments.append(raster["id"])
        turn = str(uuid4())
        _, thread = client.start({"id": turn, "text": "An attachment from another device", "attachments": attachments})
        client.call("rename_thread", id=thread["id"], title="Received files")
        claim = adapter_call(adapter, "claim")
        assert claim["id"] == turn
        adapter_call(adapter, "admission", id=turn, accepted=True)
        adapter_call(adapter, "update", chat=thread["id"], turn=turn, id="synthetic-progress", kind="progress", text="Fixture progress")
        adapter_call(adapter, "final", chat=thread["id"], id=turn, text="Simulator final reply")
        ((manifest or artifacts) / "simulator-cross-client-file.json").write_text(json.dumps({
            "thread": thread["id"], "attachment": binary["id"], "filename": binary["filename"],
            "size": len(payload), "sha256": hashlib.sha256(payload).hexdigest(),
        }))
        return thread["id"]
    finally:
        client.call("logout")
        client.close()


class ThreadTimelineFixture:
    def __init__(self, authorize, adapter):
        self.authorize, self.adapter = authorize, adapter
        with self.peer() as client:
            notes = self.start(client, "Release notes", "Is the preview ready?")
            self.finish(notes, notes, "The preview is ready for review.")
            client.call("read_reply", chat=notes, id=notes)
            overview = self.start(client, "Timeline overview", "Noise browser fixture message")
            adapter_call(adapter, "update", chat=overview, turn=overview,
                         id="timeline-activity", kind="progress", text="Fixture progress")
            self.finish(overview, overview, "Final via the fixture adapter.")
            self.chat = self.start(client, "Timeline reading", "Earliest timeline message")
            self.finish(self.chat, self.chat, "Earliest final stays unread off-screen.")
            for number in range(1, 9):
                turn = self.queue(client, self.chat, f"Timeline message {number:02}")
                if number == 2:
                    # Its late final will make an older turn the newest notification in this group.
                    self.inbox_target = turn
                    adapter_call(adapter, "connect")
                    client.call("release_turn", chat=self.chat, id=turn)
                    continue
                self.finish(self.chat, turn, f"Earlier final {number:02}\n\nA synthetic reply with enough content to separate the turns. "
                                            "This conversation has several screens of history.")
            self.initial = self.queue(client, self.chat, "Latest timeline question")
            self.finish(self.chat, self.initial, self.long_final("Initial long final"))

    @contextlib.contextmanager
    def peer(self):
        client = self.authorize()
        try:
            yield client
        finally:
            try:
                client.call("logout")
            finally:
                client.close()

    @staticmethod
    def message(text):
        return {"id": str(uuid4()), "text": text, "attachments": []}

    @staticmethod
    def long_final(title):
        notes = ["Review the notes from the previous step.", "The fixture keeps the conversation in order.",
                 "No external backend was contacted.", "The final stays with the turn that requested it."]
        return title + "\n\n" + "\n".join(f"{i + 1}. {notes[i % len(notes)]}" for i in range(32)) + f"\n\nEnd of {title}."

    def admit(self, turn):
        assert adapter_call(self.adapter, "claim")["id"] == turn
        adapter_call(self.adapter, "admission", id=turn, accepted=True)

    def start(self, client, title, text):
        message = self.message(text)
        _, thread = client.start(message)
        assert thread["id"] == message["id"]
        client.call("rename_thread", id=thread["id"], title=title)
        self.admit(thread["id"])
        return thread["id"]

    def queue(self, client, chat, text):
        message = self.message(text)
        assert client.send(chat, message)
        self.admit(message["id"])
        return message["id"]

    def finish(self, chat, turn, text):
        adapter_call(self.adapter, "final", chat=chat, id=turn, text=text)

    def respond(self, action):
        if action == "read-state":
            with self.peer() as client:
                unread = {entry["request"]: entry["unread"] for entry in client.pages("inbox")}
            state = {"earliest": unread[self.chat], "initial": unread[self.initial]}
            if self.inbox_target in unread:
                state["specific"] = unread[self.inbox_target]
            return state
        if action == "append-while-away":
            with self.peer() as client:
                new_turn = self.queue(client, self.chat, "New turn while reading earlier")
            self.finish(self.chat, new_turn, "Appended final while away.")
        elif action == "queue-while-following":
            with self.peer() as client:
                self.growing = self.queue(client, self.chat, "New turn for a following reader")
        elif action == "finish-while-following":
            self.finish(self.chat, self.growing, self.long_final("Growing final"))
        elif action == "late-inbox-final":
            self.finish(self.chat, self.inbox_target, "Specific Inbox destination\n\nThis late final belongs to an earlier turn.")
        elif action == "append-after-inbox-jump":
            with self.peer() as client:
                new_turn = self.queue(client, self.chat, "New turn after an Inbox jump")
            self.finish(self.chat, new_turn, "Later Inbox fixture final.")
        elif action == "publish-commands":
            adapter_call(self.adapter, "slash-catalog", catalog={"commands": ["status", "approve", "deny"], "skills": []})
        else:
            raise ValueError(action)


def check_timeline(binary, driver, simulator, output):
    output.mkdir()
    with server(binary) as (env, adapter, _):
        fixture = ThreadTimelineFixture(lambda: fixture_client(driver, env, "Simulator timeline fixture"), adapter)
        with background(FixtureControl(fixture)) as control:
            simulator_test(simulator, {**env, "IOS_NOISE_TEST_TIMELINE": f"http://127.0.0.1:{control.server_address[1]}"},
                           output, only_testing=UI_TIMELINE)
    print("iPhone UI: newest position, fixed reply composer, earlier reading, Inbox target, and read receipt geometry passed.")


class CategoryDirectoryFixture:
    def __init__(self, client, adapter, payload):
        self.adapter = adapter
        self.category = client.call("create_category", name="Project notes")["id"]
        client.call("create_category", name="Planning")
        self.file = client.upload("category-first-file.bin", payload)
        source = str(uuid4())
        assert client.start({"id": source, "text": "Category file fixture", "attachments": [self.file["id"]]})[0]
        client.call("rename_thread", id=source, title="Category file source")
        assert adapter_call(adapter, "claim")["id"] == source
        adapter_call(adapter, "admission", id=source, accepted=True)
        adapter_call(adapter, "final", chat=source, id=source, text="File ready for local export.")
        self.rows = set()
        for number in range(1, 19):
            turn = str(uuid4())
            assert client.start({"id": turn, "text": f"Fixture note {number}", "attachments": []}, self.category)[0]
            client.call("rename_thread", id=turn, title=f"Project note {number:02}")
            self.rows.add(turn)

    def respond(self, action):
        assert action == "publish-commands"
        return adapter_call(self.adapter, "slash-catalog", catalog={"commands": ["status", "approve", "deny"], "skills": []})

    def check_attachment_only_start(self, client):
        created, = {row["id"] for row in client.threads() if row["channel"] == self.category} - self.rows
        turn, = client.history(created)
        assert turn["state"] == "queued" and turn["text"] == "", "Expected an attachment-only opening turn"
        attachment, = turn["attachments"]
        assert attachment["filename"] == self.file["filename"] and attachment["id"] != self.file["id"]


def check_category(binary, driver, simulator, output, payload):
    output.mkdir()
    with server(binary) as (env, adapter, _):
        client = fixture_client(driver, env, "Simulator category fixture")
        try:
            fixture = CategoryDirectoryFixture(client, adapter, payload)
            client.call("logout")
        finally:
            client.close()
        with background(FixtureControl(fixture)) as control:
            simulator_test(simulator, {**env, "IOS_NOISE_TEST_CATEGORY": f"http://127.0.0.1:{control.server_address[1]}"},
                           output, only_testing=UI_CATEGORY)
        client = fixture_client(driver, env, "Simulator category assertions")
        try:
            fixture.check_attachment_only_start(client)
            client.call("logout")
        finally:
            client.close()
    print("iPhone UI: scrollable category, fixed keyboard-aware composer, scoped drafts, archive and attachment-only start passed.")


def check_hosted(harness, driver, simulator, output, suite=UI_HOSTED):
    output.mkdir()
    fixture = Path(harness).parent / "debug" / "examples" / "host-ios-fixture"
    with subprocess.Popen([fixture], stdout=subprocess.PIPE, text=True) as process:
        try:
            assert process.stdout is not None and select.select([process.stdout], [], [], 5)[0], "hosted fixture did not start"
            startup = json.loads(process.stdout.readline())
            address, pin, control = (startup[key] for key in ("address", "pin", "control"))
            assert address.startswith("127.0.0.1:") and control.startswith("127.0.0.1:")
            peer = NoiseFixture(driver, address, pin)
            try:
                receipt = peer.call("login_native_password", pin=list(bytes.fromhex(pin)), username=HOSTED_USERNAME,
                                    password=HOSTED_SIGN_IN, name="Fixture peer")
                assert receipt["type"] == "native_login"
                device = receipt["device"]["id"]
            finally:
                peer.close()
            simulator_test(simulator, {
                "ROTHCOLD_IOS_TEST_OFFICIAL_ENDPOINT": address,
                "ROTHCOLD_IOS_TEST_OFFICIAL_PIN": pin,
                "IOS_HOSTED_TEST_CONTROL": f"http://{control}",
                "IOS_HOSTED_TEST_USERNAME": HOSTED_USERNAME,
                "IOS_HOSTED_TEST_PASSWORD": HOSTED_SIGN_IN,
                "IOS_HOSTED_TEST_NEW_PASSWORD": secrets.token_hex(12),
                "IOS_HOSTED_TEST_FINAL_PASSWORD": secrets.token_hex(12),
                "IOS_HOSTED_TEST_PEER": device,
            }, output, only_testing=suite)
        finally:
            stop_process(process)
    print(f"iPhone hosted UI fixture: {suite} passed.")


def simulator_test(simulator, env, output, only_testing=None):
    simulator_data = json.loads(subprocess.check_output(["xcrun", "simctl", "list", "devices", "-j"]))
    dedicated = {
        "com.apple.CoreSimulator.SimRuntime.iOS-26-2": "Rothcold Noise Disposable 26.2",
        "com.apple.CoreSimulator.SimRuntime.iOS-27-2": "Rothcold Noise Disposable 27.2",
    }
    matches = [device for runtime, devices in simulator_data["devices"].items() for device in devices
               if runtime in dedicated and device["udid"] == simulator and device["name"] == dedicated[runtime]]
    if len(matches) != 1:
        raise ValueError("Supply a dedicated Rothcold Noise Disposable 26.2 or 27.2 on the matching runtime")
    if matches[0]["state"] != "Booted":
        raise ValueError("Boot the dedicated simulator first")
    subprocess.run(["xcrun", "simctl", "uninstall", simulator, "org.rothcold.agent.ios"],
                   capture_output=True, check=False)
    if only_testing in (UI_HOSTED, UI_KNOWLEDGE):
        subprocess.run(["xcrun", "simctl", "ui", simulator, "appearance", "light"], check=True)
    marker = seed_knowledge_files(simulator) if only_testing == UI_KNOWLEDGE else None
    derived = output / "xcode"
    base = ["xcodebuild", "-project", "mobile/ios/Rothcold.xcodeproj", "-scheme", "Rothcold", "-configuration", "Debug",
            "-destination", f"platform=iOS Simulator,id={simulator}", "-derivedDataPath", str(derived),
            "-parallel-testing-enabled", "NO", "CODE_SIGNING_ALLOWED=YES", "CODE_SIGN_IDENTITY=-",
            "CODE_SIGN_STYLE=Manual", "DEVELOPMENT_TEAM=", "PROVISIONING_PROFILE_SPECIFIER=",
            "ROTHCOLD_OFFICIAL_ENDPOINT=", "ROTHCOLD_OFFICIAL_PIN=", "ROTHCOLD_GITHUB_CALLBACK_HOST="]
    selection = [f"-only-testing:{only_testing}"] if only_testing else []
    runner_env = {f"TEST_RUNNER_{name}": value for name, value in env.items()}
    with tempfile.TemporaryDirectory(prefix="ui-", dir=output) as scratch:
        scratch = Path(scratch)
        xcresult, raw_log = scratch / "ios-ui.xcresult", scratch / "log"
        # Knowledge runs both appearances, each with a cold launch offline and a real backoff cycle.
        timeout = 540 if only_testing == UI_KNOWLEDGE else 360
        with raw_log.open("w") as log:
            result = subprocess.run([*base, *selection, "-resultBundlePath", str(xcresult), "test"],
                                    env={**os.environ, **runner_env}, stdout=log, stderr=subprocess.STDOUT, timeout=timeout, check=False)
        log_text = raw_log.read_text(errors="replace")
        if marker and marker in log_text:
            raise AssertionError("Synthetic key marker in XCTest log")
        for name in ("IOS_NOISE_TEST_OWNER", "IOS_HOSTED_TEST_PASSWORD", "IOS_HOSTED_TEST_NEW_PASSWORD",
                     "IOS_HOSTED_TEST_FINAL_PASSWORD"):
            credential = env.get(name, "")
            variants = [credential]
            if credential.strip() != credential:
                variants.append(credential.strip())
            for text in variants:
                for size in range(len(text), 7, -1):
                    log_text = log_text.replace(text[:size], "[synthetic credential redacted]")
        (output / "ios-ui.log").write_text(log_text)
        if xcresult.exists():
            export_screenshots(xcresult, scratch, output)
    assert result.returncode == 0, f"iPhone XCTest failed; see {output / 'ios-ui.log'}"
    if marker:
        check_knowledge_privacy(simulator, output, marker)


def seed_knowledge_files(simulator):
    # This runs only after simulator_test has checked the dedicated name, runtime and UDID.
    groups = subprocess.check_output(["xcrun", "simctl", "get_app_container", simulator, "com.apple.DocumentsApp", "groups"], text=True)
    local, = [line.split("\t", 1)[1] for line in groups.splitlines() if line.startswith("group.com.apple.FileProvider.LocalStorage\t")]
    files = Path(local) / "File Provider Storage"
    files.mkdir(exist_ok=True)
    marker = "MIMIRTEST" + secrets.token_hex(8).upper()
    (files / "mimir-key.txt").write_text(f"openssh-key-v1\n{marker}\n")
    (files / "mimir-note.txt").write_text("Synthetic attachment")
    with zipfile.ZipFile(files / "mimir-notes.zip", "w") as archive:
        archive.writestr("note.md", "synthetic attachment")
        archive.writestr("archive/note.md", "old note")
        archive.writestr("photo.bin", b"\0\xff")
    return marker


def check_knowledge_privacy(simulator, output, marker):
    logs = subprocess.check_output(["xcrun", "simctl", "spawn", simulator, "log", "show", "--style", "compact", "--info", "--debug",
                                    "--predicate", 'process == "Rothcold"'])
    container = subprocess.check_output(["xcrun", "simctl", "get_app_container", simulator, "org.rothcold.agent.ios", "data"], text=True)
    assert b"Rothcold" in logs, "No application log evidence"
    data_root = Path(container.strip())
    assert data_root.is_absolute() and simulator in data_root.parts and (data_root / "Library").is_dir()
    needles = [marker.encode(encoding) for encoding in ("utf-8", "utf-16le", "utf-16be")]
    if any(needle in logs for needle in needles):
        raise AssertionError("Synthetic key marker in app log")
    for path in data_root.rglob("*"):
        if path.is_file() and not path.is_symlink():
            data = path.read_bytes()
            if any(needle in data for needle in needles):
                raise AssertionError("Synthetic key marker in app container")
    shots = list((output / "screenshots").glob("*.png"))
    for prefix in ("7", "8"):
        for scene in ("save-limit", "search-rate", "search-timeout", "rebuilding", "links", "attachment-limit", "import-limit",
                      "keys-full", "git-keys", "knowledge-pages", "knowledge-reader", "knowledge-history", "offline-editor",
                      "offline-reader", "newer-version"):
            assert any(p.name.startswith(prefix) and p.stem.endswith("-" + scene) for p in shots), f"Missing knowledge screenshot: {prefix} {scene}"
    with tempfile.TemporaryDirectory(dir=output) as scratch:
        ocr = Path(scratch) / "ocr"
        subprocess.run(["xcrun", "swiftc", "mobile/ios/Tests/Support/ios_packaging_ocr.swift", "-o", ocr], check=True)
        for shot in shots:
            text = subprocess.check_output([ocr, shot], text=True)
            assert text.strip(), f"OCR produced no evidence: {shot.name}"
            if marker in text or "MIMIRTEST" in text.upper() or "openssh-key-v1" in text.lower():
                raise AssertionError("Synthetic key marker in screenshot")
    print(f"Knowledge: checked XCTest log, app log, app data and {len(shots)} screenshots for synthetic key markers.")


def export_screenshots(result, scratch, output):
    temporary = scratch / "exported"
    subprocess.run(["xcrun", "xcresulttool", "export", "attachments", "--path", str(result),
                    "--output-path", str(temporary)], stdout=subprocess.DEVNULL, check=True)
    screenshots = output / "screenshots"
    screenshots.mkdir()
    for test in json.loads((temporary / "manifest.json").read_text()):
        for item in test["attachments"]:
            name = item.get("suggestedHumanReadableName", "").split("_", 1)[0]
            if re.fullmatch(r"[0-9]{2}[a-z]?-[a-z-]+", name) and item["exportedFileName"].endswith(".png"):
                shutil.copyfile(temporary / item["exportedFileName"], screenshots / f"{name}.png")


def main(binary, harness, driver, artifacts, simulator=None):
    artifacts = Path(artifacts).resolve()
    artifacts.mkdir(parents=True, mode=0o700)
    with server(binary) as (env, _, workspace):
        subprocess.run([harness], env={**env, "IOS_NOISE_TEST_ARTIFACTS": str(artifacts)}, check=True, timeout=90)
        assert not list((workspace / "attachments").glob(".noise-upload-*")), "canceled upload still staged"
    with server(binary) as (env, adapter, _):
        check_business(harness, driver, env, adapter, artifacts)
    if simulator:
        with server(binary) as (env, adapter, _):
            thread = seed_simulator(driver, env, adapter, artifacts)
            simulator_test(simulator, env, artifacts, only_testing=UI_TRANSFER)
            client = fixture_client(driver, env, "Simulator assertions")
            try:
                turns = client.history(thread)
                assert turns[0]["answer"] == "Simulator final reply"
                assert turns[1]["text"] == "Queued from iPhone simulator" and turns[1]["state"] == "queued"
                assert any(turn["text"] == "New iPhone simulator thread" for chat in client.threads()
                           if chat["id"] != thread for turn in client.history(chat["id"]))
                saved = json.loads((artifacts / "simulator-cross-client-file.json").read_text())
                uploaded, = turns[1]["attachments"]
                assert uploaded["id"] != saved["attachment"]
                observed = subprocess.check_output([harness, "download", uploaded["id"]],
                                                   env={**env, "IOS_NOISE_TEST_ARTIFACTS": str(artifacts)},
                                                   timeout=10, text=True).strip()
                assert observed == f"{saved['size']} {saved['sha256']}"
                (artifacts / "simulator-verified-transfer.json").write_text(json.dumps({
                    **saved, "simulator_reuploaded_attachment": uploaded["id"], "native_read_back": observed,
                }))
                devices = client.pages("devices")
                assert not any(device["name"] == "Simulator Flow" for device in devices), "logout did not revoke device"
                assert all(not item["unread"] for item in client.pages("inbox")), "foreground final should have been marked seen"
                profile = client.call("profile")["profile"]
                assert profile["owner"]["name"] == "Mira Fixture" and profile["owner"]["avatar"] is None
                assert profile["agent"]["name"] == "Kite Renamed" and profile["agent"]["avatar"] is not None
            finally:
                client.call("logout")
                client.close()
            print("iPhone UI: Keychain relaunch, final/read receipt, local Files export/re-import, four-record upload/download, new thread, avatar and logout passed.")
        authorization = artifacts / "authorization"
        authorization.mkdir()
        with reconnect_fixture(lambda: server(binary), lambda env, label: fixture_client(driver, env, label),
                               lambda env, adapter, art: seed_simulator(driver, env, adapter, art, manifest=authorization),
                               artifacts, simulator) as env:
            simulator_test(simulator, env, authorization, only_testing=UI_REVOCATION)
        print("iPhone UI: live revocation, protected preview dismissal, cold sign-in, swapped pin/endpoint scope, and explicit receipt recovery passed.")
        check_timeline(binary, driver, simulator, artifacts / "timeline")
        check_category(binary, driver, simulator, artifacts / "category", (artifacts / "ios-cross-client.bin").read_bytes())
        check_hosted(harness, driver, simulator, artifacts / "hosted")
        if os.environ.get("SCREENSHOTS") == "1":
            check_hosted(harness, driver, simulator, artifacts / "knowledge", UI_KNOWLEDGE)
    print(f"Evidence: {artifacts}")


if __name__ == "__main__":
    assert len(sys.argv) in (5, 6)
    main(*map(os.path.abspath, sys.argv[1:5]), *sys.argv[5:])
