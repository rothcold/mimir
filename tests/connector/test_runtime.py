"""Synthetic protocol, permission, generation and uncertain-receipt checks."""

import importlib
import json
import os
import ssl
import sys
import tempfile
import threading
import time
import unittest
from collections import deque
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
# The illustrative vector secrets are abbreviations, not valid bridge credentials.
GRANT, HANDLE, DEVICE = (c * 42 + "A" for c in "GHD")
CONNECTED = {**next(r for r in VECTORS["answers"] if r["op"] == "connected"), "connection": HANDLE}
TASK = next(r for r in VECTORS["answers"] if r["op"] == "task" and r["task"]["mode"] == "direct")
STARTED = {**VECTORS["started"], "device_code": DEVICE}
APPROVED = {**next(r for r in VECTORS["polls"] if r["status"] == "approved"), "integration_token": GRANT}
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

    def test_acp_rejects_ambiguous_auth_and_permission(self):
        with self.assertRaises(Invalid):
            models.generate({**ACP, "auth_method": "missing"}, "test-key", models.Turn("test", threading.Event()))
        rpc = Mock(turn=models.Turn("test", threading.Event(), permit=Mock(return_value=True)), permissions=0)
        for raw, options in [(None, ["once"]), ({}, ["one", "two"])]:
            params = {"toolCall": {"title": "Compare", "toolCallId": "1", "rawInput": raw},
                      "options": [{"optionId": name, "kind": "allow_once"} for name in options]}
            self.assertEqual(models.acp.RPC.permission(rpc, params), {"outcome": "cancelled"})
        rpc.turn.permit.assert_not_called()

    def test_no_approval_advertisement_if_provider_ignores_tool(self):
        with tempfile.TemporaryDirectory() as root:
            profile = Profile(Path(root), "demo", create=True)
            profile.configure({**API, "approval": True})
            with (patch.object(models.secrets, "token_hex", return_value="marker"),
                  patch.object(models, "post", side_effect=[answer("marker"), answer("FRESH"), answer("marker")]),
                  self.assertRaises(Invalid)):
                profile.verify()
            self.assertEqual(profile.status()["features"], [])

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
        self.profile.save("binding", {"server": "https://mimir.invalid", "token": GRANT})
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

    def test_activation_loss_stops_until_operator_reconnects(self):
        self.profile.save("binding", {"server": "https://mimir.invalid", "token": GRANT})
        with (patch.object(runtime, "post", side_effect=[Uncertain(), AssertionError("activation replay")]) as post,
              self.assertRaises(Uncertain)):
            runtime.serve(self.profile, threading.Event())
        post.assert_called_once()
        self.assertEqual(self.profile.require_binding()["token"], GRANT)

    def test_summary_and_delegation_are_not_owner_instructions(self):
        for change, label in [({"handoff_summary": True}, "handoff summary"),
                              ({"author": "peer-agent"}, "another agent")]:
            with patch.object(runtime, "post", return_value=self.history):
                turn = self.session.turn({**self.task, **change}, self.task)
            self.assertIn(label, turn.context())
            self.assertIn(CONNECTED["agent"], turn.context())
            self.assertNotIn(self.task["claim"], turn.context())
            self.assertNotIn(HANDLE, turn.context())

    def test_no_finish_after_scope_or_delivery_removed(self):
        for failure in (transport.Unauthorized, transport.Conflict):
            with (patch.object(runtime, "post", side_effect=[{"op": "ok"}, failure()]) as server,
                  patch.object(models, "post") as provider, self.assertRaises(failure)):
                self.session.deliver(self.task)
            self.assertEqual([call.args[1]["op"] for call in server.call_args_list], ["admit", "history"])
            provider.assert_not_called()

    def test_disconnect_no_retry_no_false_failed(self):
        for model_reply, finish_count in [(Uncertain(), 0), (answer("Done"), 1)]:
            with (patch.object(runtime, "post", side_effect=[{"op": "ok"}, self.history, Uncertain()]) as server,
                  patch.object(models, "post", side_effect=[model_reply]) as provider, self.assertRaises(Uncertain)):
                self.session.deliver(self.task)
            provider.assert_called_once()
            self.assertEqual([call.args[1]["op"] for call in server.call_args_list],
                             ["admit", "history"] + ["finish"] * finish_count)
            for call in server.call_args_list:
                self.assertEqual(call.kwargs["connection"], HANDLE)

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

    def test_uncertain_claim_poll_still_finishes_accepted_work(self):
        calls = []

        def service(_url, body, **kwargs):
            op = body["op"]
            calls.append(op)
            if op == "claim":
                if calls.count("claim") == 1:
                    return TASK
                raise Uncertain()
            if op == "admit":
                return {"op": "ok"}
            if op == "history":
                return self.history
            if op == "finish":
                return {"op": "finished"}
            self.fail(op)

        def model(*_args, **_kwargs):
            time.sleep(0.3)
            return answer("Done")

        with (patch.object(runtime, "post", side_effect=service),
              patch.object(models, "post", side_effect=model), self.assertRaises(Uncertain)):
            self.session.poll(threading.Event(), deque())
        self.assertEqual(calls.count("finish"), 1)
        self.assertEqual(calls.count("claim"), 2)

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
                  patch.object(runtime, "post", side_effect=[STARTED, *replies]) as call):
                runtime.pair(self.profile)
            self.assertEqual(call.call_count, 1 + len(replies))
            self.assertEqual(bool(self.profile.optional("binding")), saved)

    def test_delegation_anchors_on_the_original_reply_across_pages(self):
        reply = {"id": "original", "round": "first", "origin": "reply", "author": "peer", "text": "Review"}
        owner = {"id": "user", "round": "first", "origin": "owner", "author": None, "text": "Earlier"}
        newer = {**reply, "id": "later", "round": "next"}
        pages = [{**self.history, "older": "2:8", "items": [newer]},
                 {**self.history, "items": [owner, reply]}]
        with patch.object(runtime, "post", side_effect=pages):
            task = {**self.task, "author": "peer", "parent": "original", "text": "Review"}
            turn = self.session.turn(task, {"claim": "receipt"})
        self.assertEqual(json.loads(turn.history), [{"origin": "owner", "author": None, "text": "Earlier"}])

    def test_long_reply_remains_pageable_to_its_beginning(self):
        original = "first" + "🥑" * 31990 + "last"
        prior = {"round": "previous", "origin": "reply", "author": "peer", "text": original}
        history = runtime.History(self.session, "chat")
        with patch.object(runtime, "post", return_value={**self.history, "items": [prior, {"round": "current", "origin": "owner"}]}):
            window = history.before("current")
        pieces = []
        while window != "[]":
            self.assertLessEqual(len(window.encode()), 24576)
            item, = json.loads(window)
            self.assertEqual(item["author"], "peer")
            pieces.insert(0, item["text"].strip("…"))
            window = history.older()
        self.assertEqual("".join(pieces), original)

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

    def test_runtime_credentials_are_not_provider_keys(self):
        with patch.object(transport.http.client, "HTTPSConnection") as client:
            for fields in ({"bearer": "model-key"}, {"bearer": GRANT, "connection": "x" * 42 + "/"}):
                with self.assertRaises(Invalid):
                    transport.post("https://test.invalid", {}, path=runtime.AGENT_PATH, **fields)
            client.assert_not_called()

    def test_runtime_rate_limit_conflict_and_revocation(self):
        for status, error in [(429, Uncertain), (409, transport.Conflict), (401, transport.Unauthorized)]:
            with patch.object(transport.http.client, "HTTPConnection") as http:
                client = http.return_value
                client.getresponse.return_value.__enter__.return_value.status = status
                with self.assertRaises(error):
                    transport.post(transport.LOOPBACK, {}, path=runtime.AGENT_PATH, bearer=GRANT)
                client.request.assert_called_once()

    def test_hosted_exact_headers_no_redirect(self):
        with patch.object(transport.http.client, "HTTPSConnection") as https:
            client = https.return_value
            client.getresponse.return_value.__enter__.return_value.status = 307
            with self.assertRaises(Uncertain):
                transport.post("https://test.invalid:443", {}, path=runtime.AGENT_PATH, bearer=GRANT)
        client.request.assert_called_once()
        self.assertNotIn("Origin", client.request.call_args.args[3])
        self.assertEqual(client.request.call_args.args[3]["Authorization"], "Bearer " + GRANT)
        self.assertEqual(client.request.call_args.args[3]["Host"], "test.invalid:443")
