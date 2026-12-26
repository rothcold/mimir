"""Synthetic OpenAI JSON Schema and Mimir v2 collaboration contracts."""

import importlib
import json
import sys
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "connector"))
models = importlib.import_module("models")
runtime = importlib.import_module("runtime")
Profile = importlib.import_module("profiles").Profile
Invalid = importlib.import_module("transport").Invalid

API = {"backend": "open_ai_compatible", "url": "https://model.invalid/v1/chat/completions", "model": "demo"}
ALL = {**API, "delegate": True, "invite": True, "handoff": True, "decide": True}
PEER = {"id": "a-2", "username": "iris", "display_name": "Reader", "about": "Reviews drafts",
        "features": ["chat"], "private": "excluded-secret"}
REPLY = {"kind": "reply", "text": "Review please", "agents": ["a-2"]}
DRAFT = {"kind": "handoff", "title": "Review", "summary": "Discuss next steps.", "members": ["a-2"]}


def response(content):
    if not isinstance(content, str):
        content = json.dumps(content)
    return {"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": content}}]}


class CollaborationTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.profile = Profile(Path(directory.name), "demo", create=True)
        self.profile.initialize("https://mimir.invalid", "test")
        self.profile.configure(ALL)
        self.profile.set_key("provider-secret")
        self.pages = [([], "p1"), ([PEER], None)]

    def deliver(self, mode, result, config=ALL, author=None):
        self.profile.save("model", {"config": config, "verified": True})
        self.profile.save("binding", {"server": "https://mimir.invalid", "token": "integration-secret"})
        session = runtime.Session(self.profile)
        task = {"delivery": "d1", "claim": "claim-secret", "chat": "private-chat-id", "round": "r1",
                "author": author, "text": "Current input", "mode": mode, "attachments": []}
        self.calls = []
        self.finishes = []
        self.pages_read = 0

        def server(_url, body, **kwargs):
            self.calls.append(body)
            self.assertEqual(kwargs["bearer"], "integration-secret")
            if body["op"] == "connect":
                self.assertEqual(body["features"], models.features(config))
                return {"op": "connected", "agent": "a-1", "generation": "5", "connection": "conn-secret"}
            self.assertEqual(kwargs["connection"], "conn-secret")
            match body["op"]:
                case "admit":
                    return {"op": "ok"}
                case "history":
                    self.assertEqual(body["chat"], "private-chat-id")
                    return {"op": "history", "older": None, "items": [
                        {"round": "r0", "origin": "owner", "author": None, "text": "Past discussion"},
                        {"round": "r1"}, {"round": "r2", "text": "future input"}]}
                case "members":
                    page, cursor = self.pages[self.pages_read]
                    self.pages_read += 1
                    return {"op": "members", "items": page, "next": cursor}
                case "finish":
                    self.assertEqual(body["claim"], "claim-secret")
                    self.assertEqual(body["delivery"], "d1")
                    self.finishes.append(body["result"])
                    return {"op": "finished", "fresh": True, "delegated": False}
                case _:
                    self.fail("Unexpected mutation")

        with (patch.object(runtime, "post", side_effect=server),
              patch.object(models, "post", return_value=response(result)) as provider):
            session.connect()
            session.deliver(task)
        self.assertEqual(len(self.finishes), 1)
        self.assertLessEqual(provider.call_count, 1)
        self.request = provider.call_args.args[1] if provider.called else None
        if self.request:
            encoded = json.dumps(self.request)
            for value in ("provider-secret", "integration-secret", "claim-secret", "conn-secret",
                          "excluded-secret", "private-chat-id", "future input"):
                self.assertNotIn(value, encoded)
            self.assertIn("Past discussion", encoded)
            self.assertNotIn("tools", self.request)
        return self.finishes[0]

    def test_paged_directory_author_and_structured_delegation(self):
        reply = self.deliver("direct", REPLY, author="author-3")
        self.assertEqual(reply["kind"], "reply")
        self.assertEqual(reply["delegation"]["agents"], ["a-2"])
        self.assertEqual(uuid.UUID(reply["delegation"]["id"]).version, 4)
        self.assertEqual([call["after"] for call in self.calls if call["op"] == "members"], [None, "p1"])
        self.assertIsNotNone(self.request)
        request = self.request or {}
        self.assertIn("author-3", json.dumps(request))
        schema = request["response_format"]["json_schema"]
        self.assertTrue(schema["strict"])
        self.assertFalse(schema["schema"]["additionalProperties"])
        self.assertEqual(schema["schema"]["properties"]["agents"]["items"]["enum"], ["a-2"])
        self.assertIn("invite", self.calls[0]["features"])
        self.assertEqual([call["op"] for call in self.calls].count("finish"), 1)

    def test_plain_text_mention_is_never_routing(self):
        text = "@iris @all and $(not-executed)"
        expected = {"kind": "reply", "text": text, "delegation": None}
        self.assertEqual(self.deliver("direct", text, API), expected)
        self.assertEqual(self.pages_read, 0)
        self.assertEqual(self.deliver("direct", {"kind": "reply", "text": text, "agents": []},
                                      {**API, "delegate": True}), expected)
        self.assertNotIn("invite", self.calls[0]["features"])
        self.assertEqual(self.deliver("direct", text), {"kind": "failed"})

    def test_no_authority_from_output(self):
        for targets in (["a-1"], ["@iris"], ["iris"], ["unknown"], ["a-2", "a-2"], [None], [{}], "a-2"):
            with self.subTest(targets=targets):
                self.assertEqual(self.deliver("direct", {**REPLY, "agents": targets}), {"kind": "failed"})
        for value in ({**REPLY, "id": "model-action"}, {**REPLY, "text": ""}, DRAFT,
                      {"kind": "declined", "text": "", "agents": []}, {**REPLY, "invite": True},
                      {**REPLY, "command": "shell"}, {**REPLY, "text": "provider-secret"}):
            self.assertEqual(self.deliver("direct", value), {"kind": "failed"})
        decline = {"kind": "declined", "text": "", "agents": []}
        self.assertEqual(self.deliver("decide", decline), {"kind": "declined"})
        self.assertEqual(self.deliver("decide", {**decline, "agents": ["a-2"]}), {"kind": "failed"})

    def test_handoff_only_proposes_and_never_replies(self):
        self.assertEqual(self.deliver("handoff", DRAFT), {**DRAFT, "category": None})
        self.assertEqual(self.calls[-1]["op"], "finish")
        self.assertNotIn("delegation", self.finishes[0])
        for value in (REPLY, {**DRAFT, "category": "general"}, {**DRAFT, "title": "x" * 81},
                      {**DRAFT, "title": "unsafe\nline"}, {**DRAFT, "summary": ""},
                      {**DRAFT, "summary": "x" * 8001}, {**DRAFT, "members": ["unknown"]}):
            self.assertEqual(self.deliver("handoff", value), {"kind": "failed"})
        config = {**API, "handoff": True}
        self.assertEqual(self.deliver("handoff", DRAFT, config), {"kind": "failed"})
        self.assertEqual(self.pages_read, 0)
        self.assertEqual(self.deliver("handoff", {**DRAFT, "members": []}, config),
                         {**DRAFT, "members": [], "category": None})
        self.assertEqual(self.deliver("handoff", DRAFT, API), {"kind": "failed"})
        self.assertIsNone(self.request)

    def test_bad_directory_fails_before_provider(self):
        for pages in [([PEER, PEER], None), ([{**PEER, "id": "a-1"}], None),
                      ([{**PEER, "about": "claim-secret"}], None), ([{**PEER, "about": "provider-secret"}], None),
                      ([], "p1")]:
            self.pages = [([], "p1"), pages]
            self.assertEqual(self.deliver("direct", REPLY), {"kind": "failed"})
            self.assertIsNone(self.request)

    def test_probe_only_advertises_after_verified_structured_targets(self):
        def provider(_url, request, **kwargs):
            prompt = request["messages"][-1]["content"]
            if prompt.startswith("Reply with exactly"):
                return response(prompt.split()[3])
            fmt = request["response_format"]["json_schema"]
            self.assertTrue(fmt["strict"])
            properties = fmt["schema"]["properties"]
            if "prior secret marker" in prompt:
                return response({"kind": "reply", "text": "FRESH", "agents": []})
            if prompt.startswith("Explicitly decline"):
                return response({"kind": "declined", "text": "", "agents": []})
            if "agents" in properties:
                return response({**REPLY, "text": "REVIEW", "agents": properties["agents"]["items"]["enum"]})
            return response({**DRAFT, "members": properties["members"]["items"]["enum"]})

        with patch.object(models, "post", side_effect=provider) as model:
            self.profile.verify()
        self.assertEqual(model.call_count, 5)
        self.assertEqual(self.profile.status()["features"], ["chat", "history", "decide", "delegate", "invite", "handoff"])
        for stage in (4, 5):
            def invalid_probe(url, request, stage=stage, **kwargs):
                if mock.call_count == stage:
                    return response(REPLY if stage == 4 else {**DRAFT, "members": []})
                return provider(url, request, **kwargs)

            with patch.object(models, "post", side_effect=invalid_probe) as mock, self.assertRaises(Invalid):
                self.profile.verify()
            self.assertEqual(self.profile.status()["features"], [])

    def test_rejected_feature_combinations(self):
        for config in ({**API, "invite": True}, {**API, "delegate": "true"},
                       {**API, "handoff": 1}, {**API, "knowledge": True},
                       {"backend": "acp", "argv": [sys.executable], "delegate": True}):
            with self.assertRaises(Invalid):
                models.validate(config)
