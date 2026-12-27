"""Binding-scoped v2 calls. A task never crosses a connection boundary."""

import re
import threading
import time
import uuid
from collections import deque
from concurrent.futures import ThreadPoolExecutor

import collaboration
import models
from transport import (
    Conflict,
    Invalid,
    Unauthorized,
    Uncertain,
    encode,
    post,
    require,
    runtime_secret,
    text,
)

AGENT_PATH = "/integration/v2/agent"


def pair(profile):
    require(not profile.optional("binding"))
    config, _ = profile.model()
    settings = profile.read("profile")
    server = settings["server"]
    started = post(server, {"backend": config["backend"], "host": settings["host"],
                            "features": models.features(config)}, path="/pair/v2/start")
    secret = runtime_secret(started["device_code"])
    code = text(started["user_code"], 64)
    require(re.fullmatch(r"[A-Za-z0-9-]+", code) and code != secret)
    interval = started["interval"]
    expires = started["expires_in"]
    require(type(interval) is int and type(expires) is int and 1 <= interval < expires <= 3600)
    deadline = time.monotonic() + expires
    print(f"Confirm this pairing code in Mimir: {code}", flush=True)
    while time.monotonic() + interval < deadline:
        time.sleep(interval)
        try:
            result = post(server, {}, path="/pair/v2/poll", bearer=secret)
        except (Uncertain, Invalid):
            raise SystemExit("No confirmed pairing receipt. Start a new pairing.") from None
        if result.get("status") == "pending":
            continue
        if result.get("status") != "approved":
            raise SystemExit("Pairing not approved or already consumed. Start a new pairing.")
        credential = runtime_secret(result.get("integration_token"))
        require(credential != secret)
        profile.save("binding", {"server": server, "token": credential})
        try:
            Session(profile).connect()
        except (Uncertain, Invalid):
            raise SystemExit("Credential saved. Check activation in Mimir; use run to reconnect, not pair.") from None
        return
    raise SystemExit("Pairing expired. Start a new pairing.")


class History:
    def __init__(self, session, chat):
        self.session = session
        self.chat = chat
        self.cursor = None
        self.seen = set()
        self.remaining = []
        self.round_id = None

    def page(self):
        reply = self.session.call("history", "history", chat=self.chat, older=self.cursor)
        self.cursor = reply["older"]
        if self.cursor is not None:
            require(text(self.cursor, 512) not in self.seen)
            self.seen.add(self.cursor)
        items = reply["items"]
        require(isinstance(items, list) and len(items) <= 20)
        return items

    def older(self):
        # Preserve page overlap and attribution, not attachments or private tool state.
        while self.cursor and len(self.remaining) < 20:
            earlier = [item for item in self.page() if item["round"] != self.round_id]
            self.remaining = earlier + self.remaining
        entries = []
        while self.remaining and len(entries) < 20:
            item = self.remaining[-1]
            entry = {k: item[k] for k in ("origin", "author", "text")}
            if len(encode([entry, *entries])) > 24576:
                if entries:
                    break
                # Retain the prefix for the next authorized window instead of
                # silently discarding most of a long reply. Split on characters.
                value = entry["text"]
                size = len(value)
                while len(encode([entry])) > 24576:
                    size //= 2
                    require(size > 0)
                    entry["text"] = "…" + value[-size:]
                self.remaining[-1] = {**item, "text": value[:-size] + "…"}
                return encode([entry]).decode()
            entries.insert(0, entry)
            self.remaining.pop()
        return encode(entries).decode()

    def before(self, round_id, parent=None):
        # A delegated round starts at an earlier reply. Text is not a unique anchor.
        if parent is not None:
            text(parent, 512)
        while True:
            items = self.page()
            for index, entry in enumerate(items):
                if parent is not None:
                    source = entry["origin"] == "reply" and entry["id"] == parent
                else:
                    source = entry["round"] == round_id and entry.get("origin") in ("owner", "handoff_summary")
                if source:
                    self.round_id = round_id
                    self.remaining = items[:index]
                    return self.older()
            if not self.cursor:
                return "[]"


class Session:
    def __init__(self, profile):
        self.profile = profile
        self.config, self.key = profile.model()
        self.binding = profile.require_binding()
        self.connection = None
        self.cancel = threading.Event()

    def call(self, op, expected, **fields):
        if self.cancel.is_set():
            raise Uncertain()
        require((op == "connect") == (self.connection is None))
        result = post(self.binding["server"], {"op": op, **fields}, path=AGENT_PATH,
                      connection=self.connection, bearer=self.binding["token"],
                      timeout=95 if op == "approve" else 12, cancel=self.cancel)
        if result.get("op") not in ((expected,) if isinstance(expected, str) else expected):
            raise Uncertain()
        return result

    def connect(self):
        reply = self.call("connect", "connected", features=models.features(self.config))
        connection = runtime_secret(reply["connection"])
        require(connection != self.binding["token"])
        identity = {field: text(reply[field], 256) for field in ("agent", "generation")}
        if "agent" in self.binding:
            require(all(self.binding[field] == value for field, value in identity.items()))
        else:
            self.binding.update(identity)
            self.profile.save("binding", self.binding)
        self.connection = connection

    def approve(self, receipt, question):
        require(self.config.get("approval") and (not self.key or self.key not in question))
        request = {"id": str(uuid.uuid4()), "choices": ["once", "deny"], "text": text(question, 4000)}
        reply = self.call("approve", "decision", **receipt, request=request)
        require(reply.get("choice") in request["choices"])
        return reply["choice"] == "once"

    def turn(self, task, receipt):
        mode = task["mode"]
        require(mode == "direct" or (mode in ("decide", "handoff") and self.config.get(mode)))
        require(task["attachments"] == [])
        summary = task.get("handoff_summary", False)
        require(type(summary) is bool and (not summary or mode == "direct"))
        history = History(self, text(task["chat"], 512))
        context = history.before(text(task["round"], 512), task.get("parent"))
        peers = None
        if mode == "handoff":
            # The server already retains the source and the selected invitees.
            peers = collaboration.directory(self) if self.config.get("invite") else []
        elif self.config.get("delegate"):
            peers = collaboration.directory(self)
        author = task.get("author")
        if author is not None:
            author = collaboration.identifier(author)

        def safe_context(value):
            for secret in (self.key, self.binding["token"], self.connection, receipt["claim"]):
                require(not secret or secret not in value)
            return value

        turn = models.Turn(text(task["text"]), self.cancel, context, decide=mode == "decide",
                           permit=lambda q: self.approve(receipt, q),
                           older=(lambda: safe_context(history.older())) if history.cursor or history.remaining else None,
                           handoff=mode == "handoff", peers=peers, author=author,
                           handoff_summary=summary, agent=self.binding["agent"])
        safe_context(turn.context())
        safe_context(turn.prompt)
        return turn

    def deliver(self, task):
        receipt = {field: text(task[field], 512) for field in ("delivery", "claim")}
        self.call("admit", "ok", **receipt)
        try:
            turn = self.turn(task, receipt)
            result = models.generate(self.config, self.key, turn)
            require(not self.key or self.key.encode() not in encode(result))
        except (Conflict, Unauthorized):
            # The owner can release or revoke while a decision is pending.
            raise
        except Invalid:
            result = {"kind": "failed"}
        # Exactly one attempt. A transport error above or here leaves resolution to Mimir.
        self.call("finish", "finished", **receipt, result=result)

    def bio(self, job):
        require(self.config.get("bio"))
        turn = models.Turn("Write a short, public bio describing your role as a Mimir conversation "
                           "participant. Plain text only, no private information, under 1200 characters.",
                           self.cancel)
        try:
            result = models.generate(self.config, self.key, turn)
            about = text(result["text"], 1200)
            require(not self.key or self.key not in about)
        except Invalid:
            # Bio jobs have no failed-completion verb. Never substitute a fabricated bio.
            return
        self.call("bio", "ok", job=job, about=about)

    def poll(self, stop, recent):
        # Server owns chat FIFO. Keep polling while independent tasks await a tool or approval.
        pending = set()
        reconnect = False
        with ThreadPoolExecutor(max_workers=8) as pool:
            try:
                while not stop.is_set():
                    for future in list(pending):
                        if future.done():
                            pending.remove(future)
                            try:
                                future.result()
                            except Conflict:
                                # A released claim or stale bio must not stop other chats.
                                continue
                            except Uncertain:
                                # Let independent claims finish on their original connection.
                                reconnect = True
                    if reconnect and not pending:
                        raise Uncertain()
                    if reconnect or len(pending) >= 8:
                        stop.wait(0.2)
                        continue
                    try:
                        reply = self.call("claim", ("idle", "task", "bio"))
                    except Uncertain:
                        # Drain accepted work on this connection before reconnecting.
                        reconnect = True
                        continue
                    if reply["op"] == "idle":
                        stop.wait(1)
                    elif reply["op"] == "bio":
                        job = text(reply["job"], 512)
                        require(("bio", job) not in recent)
                        recent.append(("bio", job))
                        pending.add(pool.submit(self.bio, job))
                    else:
                        task = reply["task"]
                        delivery = text(task["delivery"], 512)
                        require(("task", delivery) not in recent)
                        recent.append(("task", delivery))
                        pending.add(pool.submit(self.deliver, task))
            finally:
                self.cancel.set()


def serve(profile, stop):
    recent = deque(maxlen=1024)
    delay = 1
    while not stop.is_set():
        session = Session(profile)
        connected = time.monotonic()
        try:
            profile.save("service", {"state": "connecting"})
            session.connect()
            profile.save("service", {"state": "polling"})
            session.poll(stop, recent)
        except Uncertain:
            if "agent" not in session.binding:
                # A candidate's first connect activates or replaces an agent.
                # Only an operator may retry an unconfirmed activation.
                raise
            if session.connection and time.monotonic() - connected >= 30:
                delay = 1
            profile.save("service", {"state": "reconnecting"})
            stop.wait(delay)
            delay = min(delay * 2, 30)
