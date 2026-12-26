"""Private, operator-owned instance and per-agent state on POSIX hosts."""

import contextlib
import fcntl
import os
import re
import stat
import tempfile
from pathlib import Path

import models
from transport import (
    Invalid,
    decode,
    encode,
    endpoint,
    require,
    runtime_secret,
    text,
    token,
)


def private(path: Path):
    info = path.lstat()
    require(stat.S_ISDIR(info.st_mode) and info.st_uid == os.getuid() and not info.st_mode & 0o077)
    return path


def name(value):
    require(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}", text(value, 64)))
    return value


class Profile:
    def __init__(self, root: Path, alias: str, create=False):
        self.alias = name(alias)
        self.path = private(root) / self.alias
        if create:
            self.path.mkdir(mode=0o700)
        private(self.path)

    def save(self, entry, value):
        with tempfile.NamedTemporaryFile(dir=self.path, delete=False) as tmp:
            try:
                tmp.write(encode(value))
                tmp.flush()
                os.fsync(tmp.fileno())
                os.replace(tmp.name, self.path / entry)
            finally:
                Path(tmp.name).unlink(missing_ok=True)
        fd = os.open(self.path, os.O_DIRECTORY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)

    def read(self, entry):
        fd = os.open(self.path / entry, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as file:
            info = os.fstat(fd)
            require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1)
            require(not info.st_mode & 0o077 and info.st_size <= 65536)
            return decode(file.read(65537))

    def optional(self, entry):
        try:
            return self.read(entry)
        except FileNotFoundError:
            return {}

    @contextlib.contextmanager
    def lock(self):
        fd = os.open(self.path / "lock", os.O_NOFOLLOW | os.O_CREAT | os.O_RDWR, 0o600)
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
            yield
        finally:
            os.close(fd)

    def initialize(self, server, host):
        endpoint(server)
        self.save("profile", {"server": server, "host": name(host)})

    def configure(self, config):
        require(not self.optional("binding"))
        models.validate(config)
        # A change of authority or executable must never inherit a previous secret.
        (self.path / "key").unlink(missing_ok=True)
        self.save("model", {"config": config, "verified": False})

    def set_key(self, key):
        require(not self.optional("binding"))
        model = self.read("model")
        model["verified"] = False
        self.save("model", model)
        self.save("key", {"key": token(key)})

    def model(self, *, verified=True):
        model = self.read("model")
        if verified:
            require(model["verified"] is True)
        return models.validate(model["config"]), self.optional("key").get("key")

    def verify(self):
        require(not self.optional("binding"))
        config, key = self.model(verified=False)
        self.save("model", {"config": config, "verified": False})
        models.probe(config, key)
        self.save("model", {"config": config, "verified": True})

    def unbind(self):
        (self.path / "binding").unlink(missing_ok=True)

    def status(self):
        model = self.optional("model")
        binding = self.optional("binding")
        config = model.get("config", {})
        result = {"profile": self.alias, "backend": config.get("backend"),
                  "verified": model.get("verified", False), "bound": bool(binding),
                  "agent": binding.get("agent"), "generation": binding.get("generation"),
                  "features": models.features(config) if model.get("verified") else [],
                  "state": "stopped"}
        try:
            with self.lock():
                return result
        except BlockingIOError:
            result["state"] = self.optional("service").get("state", "busy")
            return result

    def require_binding(self):
        binding = self.optional("binding")
        if not binding or binding.get("server") != self.read("profile")["server"]:
            raise Invalid()
        runtime_secret(binding["token"])
        return binding
