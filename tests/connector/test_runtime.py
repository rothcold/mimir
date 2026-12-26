"""Synthetic protocol, permission, generation and uncertain-receipt checks."""

import importlib
import json
import os
import ssl
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "connector"))

models = importlib.import_module("models")
runtime = importlib.import_module("runtime")
transport = importlib.import_module("transport")
Profile = importlib.import_module("profiles").Profile
Invalid, Uncertain = transport.Invalid, transport.Uncertain

VECTORS = json.loads((ROOT / "server/noise-protocol/vectors/multi-agent-v1.json").read_bytes())["runtime"]
CONNECTED = next(r for r in VECTORS["answers"] if r["op"] == "connected")
TASK = next(r for r in VECTORS["answers"] if r["op"] == "task" and r["task"]["mode"] == "direct")
APPROVED = next(r for r in VECTORS["polls"] if r["status"] == "approved")
API = {"backend": "open_ai_compatible", "url": "https://model.invalid/v1/chat/completions", "model": "demo"}
ACP = {"backend": "acp", "argv": [sys.executable, "-I", "-B", str(Path(__file__).with_name("acp_peer.py")),
                                   "literal ; $HOME *"], "auth_method": "env"}


def answer(content):
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": content}}]}


def tool(name="read_older_history", arguments="{}"):
    call = {"id": "call_1", "type": "function", "function": {"name": name, "arguments": arguments}}
    return {"choices": [{"finish_reason": "tool_calls", "message": {"role": "assistant", "tool_calls": [call]}}]}


class ModelTest(unittest.TestCase):
    def test_acp_stdio_approval_once_or_cancel(self):
        permit = Mock(return_value=True)
        with patch.dict(os.environ, MIMIR_TEST_CANARY="never-inherit"):
            for enabled, allow, selected in ((True, True, "allow_once"), (True, False, "reject_once"),
                                             (False, True, "cancelled")):
                permit.return_value = allow
                turn = models.Turn("permission", threading.Event(), permit=permit)
                result = models.generate({**ACP, "approval": enabled}, "test-key", turn)
                self.assertEqual(result, {"kind": "reply", "text": selected, "delegation": None})
        self.assertEqual(permit.call_count, 2)
        self.assertIn("$(untrusted)", permit.call_args.args[0])

    def test_acp_configuration_rejects_shell_and_secret_arguments(self):
        for argv in (["/bin/sh", "-c", "not run"], [sys.executable, "--api-key=secret"], ["relative"]):
            with self.assertRaises(Invalid):
                models.validate({"backend": "acp", "argv": argv})

    def test_acp_session_isolation_and_interruption(self):
        models.probe(ACP, "test-key")
        with self.assertRaises(Invalid):
            models.generate(ACP, "test-key", models.Turn("stale", threading.Event()))
        with self.assertRaises(Uncertain):
            models.generate(ACP, "test-key", models.Turn("drop", threading.Event()))
        stop = threading.Event()
        threading.Timer(0.3, stop.set).start()
        with self.assertRaises(Uncertain):
            models.generate(ACP, "test-key", models.Turn("hang", stop))

    def test_decide_requires_explicit_structured_decline(self):
        for value in ("", "no", '{"kind":"declined"}', '{"kind":"declined","text":"no"}',
                      '{"kind":"declined","text":"","agents":["b"]}',
                      '{"kind":"reply","kind":"declined","text":""}'):
            with self.assertRaises(Invalid):
                models.completion(value, True)
        value = '{"kind":"declined","text":""}'
        self.assertEqual(models.completion(value, True), {"kind": "declined"})
        self.assertEqual(models.completion(value, False)["kind"], "reply")
        with self.assertRaises(Invalid):
            models.validate({**ACP, "decide": True})

    def test_tool_denial_unknown_tool_and_injected_arguments(self):
        older = Mock(return_value="[]")
        permit = Mock(return_value=False)
        config = {**API, "approval": True}
        turn = models.Turn("read", threading.Event(), permit=permit, older=older)
        with patch.object(models, "post", side_effect=[tool(), answer("No read.")]) as request:
            models.generate(config, None, turn)
            self.assertNotIn("tools", request.call_args.args[1])
        for message in (tool("shell"), tool(arguments='{"chat":"other"}'), tool(arguments='{"Authorization":"x"}')):
            with patch.object(models, "post", return_value=message), self.assertRaises(Invalid):
                models.generate(config, None, turn)
        with patch.object(models, "post", return_value=tool()), self.assertRaises(Invalid):
            models.generate(API, None, turn)
        permit.assert_called_once()
        older.assert_not_called()


class RuntimeTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.profile = Profile(Path(directory.name), "demo", create=True)
        self.profile.initialize("https://mimir.invalid", "demo")
        self.profile.save("model", {"config": API, "verified": True})
        self.profile.save("binding", {"server": "https://mimir.invalid", "token": "synthetic"})
        self.task = TASK["task"]
        self.history = {"op": "history", "older": None, "items": []}
        self.session = runtime.Session(self.profile)
        with patch.object(runtime, "post", return_value=CONNECTED):
            self.session.connect()

    def test_require_exact_generation_and_agent(self):
        for change in ({"agent": "fresh"}, {"generation": "3"}):
            with patch.object(runtime, "post", return_value={**CONNECTED, **change}), self.assertRaises(Invalid):
                runtime.Session(self.profile).connect()
        self.assertEqual(self.profile.require_binding()["generation"], "2")

    def test_disconnect_no_retry_no_false_failed(self):
        for model_reply, finish_count in [(Uncertain(), 0), (answer("Done"), 1)]:
            with (patch.object(runtime, "post", side_effect=[{"op": "ok"}, self.history, Uncertain()]) as server,
                  patch.object(models, "post", side_effect=[model_reply]) as provider, self.assertRaises(Uncertain)):
                self.session.deliver(self.task)
            provider.assert_called_once()
            self.assertEqual([call.args[1]["op"] for call in server.call_args_list],
                             ["admit", "history"] + ["finish"] * finish_count)
            for call in server.call_args_list:
                self.assertEqual(call.kwargs["connection"], "connection1")

    def test_reconnect_after_unknown_does_not_replay(self):
        stop = threading.Event()
        calls = []

        def service(_url, body, **kwargs):
            op = body["op"]
            calls.append(op)
            if op == "connect":
                if calls.count("connect") == 2:
                    stop.set()
                return CONNECTED
            if op == "claim":
                return TASK if calls.count("claim") == 1 else {"op": "idle"}
            if op == "admit":
                return {"op": "ok"}
            if op == "history":
                return self.history
            self.fail("Uncertain delivery must not finish")

        guard = threading.Timer(8, stop.set)
        guard.start()
        self.addCleanup(guard.cancel)
        with (patch.object(runtime, "post", side_effect=service),
              patch.object(models, "post", side_effect=Uncertain()) as provider):
            runtime.serve(self.profile, stop)
        provider.assert_called_once()
        self.assertEqual(calls.count("connect"), 2)
        self.assertEqual(calls.count("admit"), 1)
        self.assertNotIn("finish", calls)

    def test_unsupported_task_failed_without_calling_provider(self):
        for change in ({"mode": "decide"}, {"mode": "handoff"}, {"attachments": [{}]}):
            with (patch.object(runtime, "post", side_effect=[{"op": "ok"}, {"op": "finished"}]) as server,
                  patch.object(models, "post") as provider):
                self.session.deliver({**self.task, **change})
            provider.assert_not_called()
            self.assertEqual(server.call_args.args[1]["result"], {"kind": "failed"})

    def test_approval_bound_to_claim_and_current_options(self):
        self.session.config["approval"] = True
        receipt = {"delivery": self.task["delivery"], "claim": self.task["claim"]}
        with (patch.object(runtime, "post", return_value={"op": "decision", "choice": "session"}) as call,
              self.assertRaises(Invalid)):
            self.session.approve(receipt, "Allow?")
        request = call.call_args.args[1]
        self.assertEqual(request["claim"], receipt["claim"])
        self.assertEqual(request["request"]["choices"], ["once", "deny"])
        self.assertEqual(call.call_args.kwargs["timeout"], 95)

    def test_pair_lost_poll_requires_new_code_lost_connect_keeps_credential(self):
        self.profile.unbind()
        for replies, saved in [([Uncertain()], False), ([APPROVED, Uncertain()], True)]:
            with (patch.object(runtime.time, "sleep"), patch("builtins.print"), self.assertRaises(SystemExit),
                  patch.object(runtime, "post", side_effect=[VECTORS["started"], *replies]) as call):
                runtime.pair(self.profile)
            self.assertEqual(call.call_count, 1 + len(replies))
            self.assertEqual(bool(self.profile.optional("binding")), saved)

    def test_scoped_history_to_beginning_without_future_inputs(self):
        def page(start, end, older):
            return {"op": "history", "older": older, "items": [{"round": str(i), "text": str(i),
                    "origin": "owner", "author": None} for i in range(start, end)]}
        pages = [page(40, 55, "40"), page(20, 40, "20"), page(0, 20, None)]
        with patch.object(runtime, "post", side_effect=pages) as server:
            history = runtime.History(self.session, "chat")
            result = json.loads(history.before("20"))
        self.assertEqual([item["text"] for item in result], list(map(str, range(20))))
        self.assertEqual([call.args[1]["older"] for call in server.call_args_list], [None, "40", "20"])
        self.assertTrue(all(call.args[1]["chat"] == "chat" for call in server.call_args_list))
        with patch.object(runtime, "post", side_effect=pages):
            history = runtime.History(self.session, "chat")
            newest = json.loads(history.before("25"))
            earlier = json.loads(history.older())
        self.assertEqual([item["text"] for item in earlier + newest], list(map(str, range(25))))


class TrustTest(unittest.TestCase):
    def test_urls_and_no_environment_keylog_or_proxy(self):
        for url in ("http://localhost:8766", "http://127.0.0.1:8766/", "http://127.0.0.1:8767",
                    "https://user:password@test.invalid", "https://test.invalid?key=x", "https://test.invalid\n"):
            with self.assertRaises(Invalid):
                transport.endpoint(url)
        with self.assertRaises(Invalid):
            transport.endpoint("http://private.invalid/v1/chat/completions", model=True)
        with tempfile.TemporaryDirectory() as tmp:
            leak = Path(tmp) / "keylog"
            with patch.dict(os.environ, SSLKEYLOGFILE=str(leak), SSL_CERT_FILE=str(leak)):
                context = transport.system_tls()
                self.assertTrue(context.check_hostname)
                self.assertEqual(context.verify_mode, ssl.CERT_REQUIRED)
            self.assertFalse(leak.exists())

    def test_hosted_exact_headers_no_redirect(self):
        with patch.object(transport.http.client, "HTTPSConnection") as https:
            client = https.return_value
            client.getresponse.return_value.__enter__.return_value.status = 307
            with self.assertRaises(Uncertain):
                transport.post("https://test.invalid", {}, path=runtime.AGENT_PATH, bearer="key")
        client.request.assert_called_once()
        self.assertNotIn("Origin", client.request.call_args.args[3])
        self.assertEqual(client.request.call_args.args[3]["Authorization"], "Bearer key")
