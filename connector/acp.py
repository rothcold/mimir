"""ACP protocol v1 over a new trusted stdio subprocess per delivery."""

import contextlib
import os
import select
import signal
import subprocess
import tempfile
import time

from transport import Invalid, Uncertain, decode, encode, require, text


class RPC:
    def __init__(self, reader, writer, turn):
        self.reader = reader
        self.writer = writer
        self.turn = turn
        self.session = None
        self.deadline = time.monotonic() + 180
        self.pending = bytearray()
        self.answer = ""
        self.permissions = 0
        self.sequence = 0
        os.set_blocking(reader, False)
        os.set_blocking(writer, False)

    def check(self):
        if self.turn.cancel.is_set() or time.monotonic() >= self.deadline:
            raise Uncertain()

    def send(self, **fields):
        data = memoryview(encode({"jsonrpc": "2.0", **fields}) + b"\n")
        require(len(data) <= 262144)
        while data:
            self.check()
            if select.select([], [self.writer], [], 0.2)[1]:
                data = data[os.write(self.writer, data):]

    def receive(self):
        self.check()
        while b"\n" not in self.pending:
            self.check()
            if select.select([self.reader], [], [], 0.2)[0]:
                block = os.read(self.reader, 16384)
                if not block or len(self.pending) + len(block) > 524288:
                    raise Uncertain()
                self.pending.extend(block)
        line, _, self.pending = self.pending.partition(b"\n")
        return decode(line)

    def permission(self, params):
        # No persistent grants. A missing tool input cannot be meaningfully approved.
        cancelled = {"outcome": "cancelled"}
        tool = params.get("toolCall")
        options = params.get("options")
        permit = self.turn.permit
        self.permissions += 1
        if (not permit or self.permissions > 4 or not isinstance(tool, dict)
                or not isinstance(options, list) or tool.get("rawInput") is None):
            return cancelled
        once = {}
        seen = set()
        for option in options:
            require(isinstance(option, dict))
            identifier = text(option.get("optionId"), 256)
            require(identifier not in seen)
            seen.add(identifier)
            if option.get("kind") in ("allow_once", "reject_once"):
                if option["kind"] in once:
                    return cancelled
                once[option["kind"]] = identifier
        if "allow_once" not in once:
            return cancelled
        description = encode({"id": text(tool.get("toolCallId"), 128),
                              "title": text(tool.get("title"), 256), "input": tool["rawInput"]}).decode()
        question = "Allow this ACP tool once? Untrusted agent request:\n" + description
        if len(question) > 4000:
            return cancelled
        choice = "allow_once" if permit(question) else "reject_once"
        self.check()
        if choice not in once:
            return cancelled
        return {"outcome": "selected", "optionId": once[choice]}

    def event(self, message):
        params = message.get("params", {})
        method = message["method"]
        if method not in ("session/update", "session/request_permission"):
            if "id" in message:
                self.send(id=message["id"], error={"code": -32601, "message": "Unsupported method"})
            return
        require(isinstance(params, dict) and self.session and params.get("sessionId") == self.session)
        if method == "session/request_permission":
            require("id" in message)
            self.send(id=message["id"], result={"outcome": self.permission(params)})
            return
        update = params.get("update", {})
        require(isinstance(update, dict))
        if update.get("sessionUpdate") == "agent_message_chunk":
            part = update.get("content", {})
            require(isinstance(part, dict) and part.get("type") == "text")
            chunk = part.get("text", "")
            require(isinstance(chunk, str) and len(self.answer) + len(chunk) <= 32000)
            self.answer += chunk

    def call(self, method, **params):
        self.sequence += 1
        self.send(id=self.sequence, method=method, params=params)
        while True:
            message = self.receive()
            require(message.get("jsonrpc") == "2.0")
            if "method" in message:
                self.event(message)
                continue
            require(type(message.get("id")) is int and message["id"] == self.sequence)
            if "error" in message:
                raise Invalid()
            result = message.get("result")
            require(isinstance(result, dict))
            return result

    def chat(self, cwd, auth):
        hello = self.call("initialize", protocolVersion=1, clientCapabilities={},
                          clientInfo={"name": "mimir-connector", "version": "0.6"})
        require(type(hello.get("protocolVersion")) is int and hello["protocolVersion"] == 1)
        if auth:
            methods = hello.get("authMethods")
            require(isinstance(methods, list) and all(isinstance(method, dict) for method in methods))
            require(sum(method.get("id") == auth for method in methods) == 1)
            self.call("authenticate", methodId=auth)
        session = self.call("session/new", cwd=cwd, mcpServers=[])
        self.session = text(session.get("sessionId"), 512)
        blocks = [{"type": "text", "text": self.turn.context()},
                  {"type": "text", "text": "\nCurrent request:\n" + self.turn.prompt}]
        try:
            result = self.call("session/prompt", sessionId=self.session, prompt=blocks)
        except BaseException:
            # Best effort only: never wait on a stuck writer or reuse this session.
            cancel = {"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": self.session}}
            with contextlib.suppress(OSError):
                os.write(self.writer, encode(cancel) + b"\n")
                # Allow the peer to consume cancellation before terminating its group.
                select.select([self.reader], [], [], 0.25)
            raise
        require(result.get("stopReason") == "end_turn")
        return text(self.answer)


def prompt(config, key, turn):
    with tempfile.TemporaryDirectory(prefix="mimir-acp-") as cwd:
        env = {"HOME": cwd, "TMPDIR": cwd, "PATH": os.defpath, "LANG": "C.UTF-8"}
        if key:
            env["OPENAI_API_KEY"] = key
        with subprocess.Popen(config["argv"], cwd=cwd, env=env, start_new_session=True,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as proc:
            try:
                if proc.stdout is None or proc.stdin is None:
                    raise Invalid()
                return RPC(proc.stdout.fileno(), proc.stdin.fileno(), turn).chat(cwd, config.get("auth_method"))
            except OSError:
                raise Uncertain() from None
            finally:
                # Signal the group before reaping its leader; macOS can report EPERM for a zombie.
                with contextlib.suppress(ProcessLookupError, PermissionError):
                    os.killpg(proc.pid, signal.SIGTERM)
                with contextlib.suppress(ProcessLookupError, PermissionError):
                    os.killpg(proc.pid, signal.SIGKILL)
                proc.kill()
