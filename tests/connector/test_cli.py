"""Exercise the installed entry point against disposable v2 and model HTTP peers."""

import json
import os
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
import zipapp
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = "http://127.0.0.1:8766"
SECRETS = ("model-secret", "D" * 42 + "A", "G" * 42 + "A", "H" * 42 + "A")


class Handler(BaseHTTPRequestHandler):
    fixture: "ConnectorCLI"

    def log_message(self, format, *args):
        return

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        fixture = self.fixture
        try:
            if self.path == "/v1/chat/completions":
                answer = fixture.model(self.headers, body)
            else:
                answer = fixture.mimir(self.path, self.headers, body)
            data = json.dumps(answer).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        except Exception as error:
            fixture.errors.put(error)
            self.send_error(400)


class ConnectorCLI(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        self.executable = root / "mimir.pyz"
        self.model_port = self.listen(0)
        server_port = self.listen(0)
        # Keep the shipped origin/Host checks, but never connect to another test's or
        # an operator's :8766. Only this disposable zipapp remaps the socket address.
        source = shutil.copytree(ROOT / "connector", root / "fixture")
        entry = source / "__main__.py"
        shim = f'''import socket
_dial = socket.create_connection

def _fixture(address, *args, **kwargs):
    if address == ("127.0.0.1", 8766):
        address = ("127.0.0.1", {server_port})
    elif address != ("127.0.0.1", {self.model_port}):
        raise ValueError("non-fixture address")
    return _dial(address, *args, **kwargs)

socket.create_connection = _fixture
'''
        entry.write_text(shim + entry.read_text())
        zipapp.create_archive(source, self.executable)
        self.home = root / "private"
        self.errors = queue.SimpleQueue()
        self.features = ["chat", "history", "approval", "bio", "decide"]
        self.paired = threading.Event()
        self.replied = threading.Event()
        self.silent = threading.Event()
        self.bio_done = threading.Event()
        self.tasks = queue.SimpleQueue()
        self.completions = {}
        self.model_calls = 0
        self.activations = 0

    def listen(self, port):
        class FixtureHandler(Handler):
            fixture = self

        server = ThreadingHTTPServer(("127.0.0.1", port), FixtureHandler)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        return server.server_port

    def cli(self, *args, data="", ok: bool | None = True):
        env = {"HOME": str(self.home.parent), "PATH": os.defpath,
               "http_proxy": "http://127.0.0.1:1", "HTTPS_PROXY": "http://127.0.0.1:1"}
        process = subprocess.run([sys.executable, "-I", "-B", "-S", str(self.executable), "--home", str(self.home), *args],
                                 input=data, text=True, capture_output=True, env=env, timeout=40)
        for secret in SECRETS:
            self.assertNotIn(secret, process.stdout + process.stderr + " ".join(process.args))
        if not self.errors.empty():
            raise self.errors.get()
        if ok is not None:
            self.assertEqual(process.returncode == 0, ok, process.stderr)
        return process.stdout

    def init(self, alias):
        self.cli("init", alias, "--host", "private-fixture", "--server", SERVER)

    def test_profile_permissions_key_separation_and_no_implicit_probe(self):
        self.init("a")
        self.init("b")
        config = {"backend": "open_ai_compatible", "url": "https://model.invalid/v1/chat/completions",
                  "model": "internal-model-name"}
        self.cli("config", "a", data=json.dumps(config))
        self.cli("key", "a", data=SECRETS[0] + "\n")
        self.cli("probe", "a", ok=False)
        self.cli("pair", "a", ok=False)
        self.cli("status", "../a", ok=False)
        self.assertEqual(len(self.cli("list").splitlines()), 2)
        self.assertNotIn("internal-model-name", self.cli("profile", "a"))
        self.assertIn('"local_checks": "ok"', self.cli("diagnose", "a"))
        key = self.home / "a" / "key"
        self.assertEqual(key.stat().st_mode & 0o777, 0o600)
        self.assertEqual(key.parent.stat().st_mode & 0o777, 0o700)
        self.assertFalse((self.home / "b" / "key").exists())
        key.chmod(0o644)
        self.cli("diagnose", "a", ok=False)
        self.cli("config", "a", data=json.dumps(config))
        self.assertFalse(key.exists())
        key.symlink_to(self.home / "a" / "profile")
        self.cli("diagnose", "a", ok=False)

    def model(self, headers, body):
        self.assertEqual(headers.get("Authorization"), "Bearer model-secret")
        self.assertIsNone(headers.get("Origin"))
        self.assertIsNone(headers.get("X-Rothcold-Connection"))
        self.assertEqual(body["model"], "demo")
        for secret in SECRETS:
            self.assertNotIn(secret, json.dumps(body))
        self.model_calls += 1
        latest = body["messages"][-1]
        prompt = latest["content"]
        reason = "stop"
        message: dict = {"role": "assistant"}
        if prompt.startswith("Reply with exactly"):
            message["content"] = prompt.split()[3]
        elif "prior secret marker" in prompt:
            message["content"] = '{"kind":"reply","text":"FRESH"}'
        elif prompt.startswith("Explicitly decline") or prompt == "group prompt":
            self.assertTrue(body["response_format"]["json_schema"]["strict"])
            self.assertNotIn("local to chat-a", json.dumps(body))
            message["content"] = '{"kind":"declined","text":""}'
        elif prompt.startswith("Write a short, public bio"):
            self.assertNotIn("tools", body)
            message["content"] = "A fixture."
        elif prompt.startswith("Call read_older_history once"):
            self.assertEqual(body["tools"][0]["function"]["name"], "read_older_history")
            reason = "tool_calls"
            message["tool_calls"] = [{"id": "probe", "type": "function",
                                      "function": {"name": "read_older_history", "arguments": "{}"}}]
        elif latest.get("tool_call_id") == "probe":
            self.assertFalse(self.paired.is_set())
            message["content"] = json.loads(prompt)[0]["text"]
        elif latest["role"] == "tool":
            self.assertIn("oldest page", prompt)
            message["content"] = "Finished. @all is text."
        else:
            self.assertEqual(prompt, "direct prompt")
            self.assertIn("local to chat-a", json.dumps(body))
            self.assertNotIn("future input", json.dumps(body))
            self.assertEqual(body["tools"][0]["function"]["name"], "read_older_history")
            reason = "tool_calls"
            message["tool_calls"] = [{"id": "tool1", "type": "function",
                                      "function": {"name": "read_older_history", "arguments": "{}"}}]
        return {"choices": [{"message": message, "finish_reason": reason}]}

    def mimir(self, path, headers, body):
        self.assertEqual(headers.get("Host"), "127.0.0.1:8766")
        self.assertEqual(headers.get("Origin"), SERVER)
        if path == "/pair/v2/start":
            self.assertIsNone(headers.get("Authorization"))
            self.assertEqual(body, {"host": "private-fixture", "backend": "open_ai_compatible",
                                    "features": self.features})
            return {"device_code": SECRETS[1], "user_code": "PAIR-CODE", "interval": 1, "expires_in": 60}
        if path == "/pair/v2/poll":
            self.assertEqual(headers.get("Authorization"), "Bearer " + SECRETS[1])
            self.assertEqual(body, {})
            self.paired.set()
            return {"status": "approved", "integration_token": SECRETS[2]}
        self.assertEqual(path, "/integration/v2/agent")
        self.assertEqual(headers.get("Authorization"), "Bearer " + SECRETS[2])
        if body["op"] == "connect":
            self.assertTrue(self.paired.is_set())
            self.assertEqual(body["features"], self.features)
            self.assertIsNone(headers.get("X-Rothcold-Connection"))
            self.assertTrue((self.home / "a" / "binding").exists())
            self.activations += 1
            return {"op": "connected", "agent": "a1", "generation": "2", "connection": SECRETS[3]}
        self.assertEqual(headers.get("X-Rothcold-Connection"), SECRETS[3])
        match body["op"]:
            case "claim":
                return self.tasks.get_nowait() if not self.tasks.empty() else {"op": "idle"}
            case "admit":
                self.assertEqual(body["claim"], "claim-" + body["delivery"])
                return {"op": "ok"}
            case "history":
                return self.history(body)
            case "approve":
                self.assertEqual(body["delivery"], "a")
                self.assertEqual(body["claim"], "claim-a")
                self.assertEqual(body["request"]["choices"], ["once", "deny"])
                self.assertTrue(self.silent.wait(15), "another chat blocked by approval")
                return {"op": "decision", "choice": "once"}
            case "finish":
                delivery = body["delivery"]
                self.assertNotIn(delivery, self.completions)
                self.completions[delivery] = body["result"]
                (self.replied if delivery == "a" else self.silent).set()
                return {"op": "finished", "fresh": True, "delegated": False}
            case "bio":
                self.assertEqual(body, {"op": "bio", "job": "job", "about": "A fixture."})
                self.bio_done.set()
                return {"op": "ok"}
            case _:
                self.fail("Unexpected operation")

    def history(self, body):
        if body["chat"] == "chat-b":
            return {"op": "history", "items": [], "older": None}
        self.assertEqual(body["chat"], "chat-a")
        entry = {"origin": "owner", "author": None, "text": "local to chat-a", "round": "prior"}
        if body["older"] is None:
            return {"op": "history", "older": "p1", "items": [entry, {"round": "r", "origin": "owner"},
                                                             {**entry, "round": "later", "text": "future input"}]}
        if body["older"] == "p1":
            return {"op": "history", "older": "p2", "items": [entry] * 19}
        self.assertEqual(body["older"], "p2")
        return {"op": "history", "older": None, "items": [{**entry, "text": "oldest page"}]}

    def test_pair_start_poll_concurrent_approval_stop_restart(self):
        self.init("a")
        self.cli("config", "a", data=json.dumps({"backend": "open_ai_compatible", "model": "demo",
                 "url": f"http://127.0.0.1:{self.model_port}/v1/chat/completions", "approval": True, "decide": True, "bio": True}))
        self.cli("key", "a", data=SECRETS[0])
        self.cli("probe", "a", "--allow-model")
        self.assertIn("PAIR-CODE", self.cli("pair", "a"))
        for name, mode, prompt in (("a", "direct", "direct prompt"), ("b", "decide", "group prompt")):
            self.tasks.put({"op": "task", "task": {"delivery": name, "claim": "claim-" + name, "chat": "chat-" + name,
                            "round": "r", "author": None, "text": prompt, "mode": mode, "attachments": []}})
        self.tasks.put({"op": "bio", "job": "job"})
        self.addCleanup(self.cli, "stop", "a", ok=None)
        self.cli("start", "a")
        self.assertTrue(self.replied.wait(20) and self.bio_done.wait(10))
        self.assertEqual(json.loads(self.cli("status", "a"))["state"], "polling")
        self.cli("unbind", "a", ok=False)
        self.cli("stop", "a")
        self.assertEqual(self.completions["a"], {"kind": "reply", "text": "Finished. @all is text.", "delegation": None})
        self.assertEqual(self.completions["b"], {"kind": "declined"})
        self.assertEqual(self.model_calls, 9)
        self.cli("start", "a")
        self.cli("stop", "a")
        self.assertEqual(self.activations, 3)
        self.assertEqual(json.loads(self.cli("status", "a"))["state"], "stopped")
        self.cli("unbind", "a")
        self.assertFalse((self.home / "a" / "binding").exists())
        self.cli("start", "a", ok=False)
