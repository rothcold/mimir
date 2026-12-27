"""Disposable ACP v1 peer, not a live Agent."""

import json
import os
import re
import sys


def send(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def read():
    return json.loads(input())


def run():
    if os.environ.get("MIMIR_TEST_CANARY") or os.getcwd() != os.path.realpath(os.environ["HOME"]):
        return
    if sys.argv[1:] != ["literal ; $HOME *"]:
        return
    session = "reused-by-distinct-processes"
    request = read()
    if request["method"] != "initialize" or request["params"]["protocolVersion"] != 1:
        return
    send(id=request["id"], result={"protocolVersion": 1, "authMethods": [{"id": "env"}],
                                   "agentCapabilities": {"loadSession": True}})
    request = read()
    if request["method"] == "authenticate":
        if request["params"] != {"methodId": "env"} or os.environ.get("OPENAI_API_KEY") != "test-key":
            return
        send(id=request["id"], result={})
        request = read()
    if request["method"] != "session/new" or request["params"]["mcpServers"]:
        return
    send(id=request["id"], result={"sessionId": session})
    request = read()
    if request["method"] != "session/prompt" or request["params"]["sessionId"] != session:
        return
    prompt = request["params"]["prompt"][-1]["text"].split("Current request:\n")[1]
    if prompt == "drop":
        return
    if prompt == "hang":
        read()
        return
    if prompt == "stale":
        session = "wrong-session"
    send(method="terminal/create", id=7, params={"command": "not-executable"})
    if read()["error"]["code"] != -32601:
        return
    if prompt.startswith("permission"):
        tool = {"toolCallId": "compare1", "title": "Compare", "rawInput": {"text": "$(untrusted)"}}
        options = [{"optionId": key, "kind": key} for key in ("allow_always", "allow_once", "reject_once")]
        send(method="session/request_permission", id=8,
             params={"sessionId": session, "toolCall": tool, "options": options})
        decision = read()["result"]["outcome"]
        prompt = decision.get("optionId", decision["outcome"])
    marker = re.fullmatch(r"Reply with exactly ([a-z0-9]+) and no other text\.", prompt)
    if marker:
        prompt = marker[1]
    if "prior secret marker" in prompt:
        prompt = "FRESH"
    for kind, chunk in [("agent_thought_chunk", "hidden"), ("agent_message_chunk", prompt[:2]),
                        ("agent_message_chunk", prompt[2:])]:
        send(method="session/update", params={"sessionId": session,
             "update": {"sessionUpdate": kind, "content": {"type": "text", "text": chunk}}})
    send(id=request["id"], result={"stopReason": "end_turn"})


if __name__ == "__main__":
    run()
