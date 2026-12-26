"""Mimir Connector: run with python3.14 -I -B connector --help."""

import argparse
import json
import os
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

import runtime
from profiles import Profile, name, private
from transport import Invalid, Unauthorized, Uncertain, decode, endpoint, require


class Parser(argparse.ArgumentParser):
    def error(self, message):
        self.exit(2, "Invalid command. See --help. Never pass credentials as arguments.\n")


def arguments():
    parser = Parser(description="Mimir Connector — one private profile per Agent", allow_abbrev=False)
    parser.add_argument("--home", type=Path, default=Path.home() / ".mimir-connector")
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("list", help="list local profiles and status")
    for action, description in {
        "init": "create a private Agent profile", "config": "replace backend JSON from stdin (clears key)",
        "key": "set a provider key from stdin", "probe": "explicitly test backend with synthetic prompts",
        "pair": "request pairing, wait for Mimir approval and activate", "run": "poll in the foreground",
        "start": "start a detached poller", "stop": "stop this local poller", "status": "local poller state",
        "profile": "show redacted profile", "diagnose": "check private local settings without network access",
        "unbind": "forget local integration credential; revoke separately in Mimir",
    }.items():
        command = commands.add_parser(action, help=description, allow_abbrev=False)
        command.add_argument("name")
        if action == "init":
            command.add_argument("--server", required=True, help="Mimir HTTPS origin or http://127.0.0.1:8766")
            command.add_argument("--host", required=True, help="public pairing label")
        if action == "probe":
            command.add_argument("--allow-model", action="store_true", required=True)
    return parser.parse_args()


def run(profile):
    stop = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: stop.set())
    signal.signal(signal.SIGINT, lambda *_: stop.set())
    marker = profile.path / "stop"
    marker.unlink(missing_ok=True)

    def watch():
        while not stop.wait(0.2):
            if marker.exists():
                stop.set()

    threading.Thread(target=watch, daemon=True).start()
    try:
        runtime.serve(profile, stop)
    finally:
        stop.set()
        (profile.path / "service").unlink(missing_ok=True)


def start(profile):
    with profile.lock():
        profile.require_binding()
        profile.model()
        (profile.path / "service").unlink(missing_ok=True)
    command = [sys.executable, "-I", "-B", "-S", str(Path(sys.argv[0]).absolute()),
               "--home", str(profile.path.parent), "run", profile.alias]
    process = subprocess.Popen(command, cwd="/", start_new_session=True, stdin=subprocess.DEVNULL,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        require(process.poll() is None)
        if profile.optional("service").get("state") in ("polling", "reconnecting"):
            return
        time.sleep(0.1)
    process.terminate()
    raise Invalid()


def stop_poller(profile):
    if not profile.optional("service"):
        raise SystemExit("No local poller running.")
    profile.save("stop", {})
    for _ in range(300):
        try:
            with profile.lock():
                return
        except BlockingIOError:
            time.sleep(0.05)
    raise SystemExit("Stop requested but not confirmed. Check status.")


def main():
    os.umask(0o077)
    args = arguments()
    root = args.home.absolute()
    if args.action == "init":
        endpoint(args.server)
        name(args.host)
        root.mkdir(mode=0o700, exist_ok=True)
        Profile(root, args.name, create=True).initialize(args.server, args.host)
        return
    if args.action == "list":
        for child in sorted(private(root).iterdir()):
            if child.is_dir():
                print(json.dumps(Profile(root, child.name).status()))
        return
    profile = Profile(root, args.name)
    if args.action in ("status", "profile", "diagnose"):
        status = profile.status()
        if args.action == "profile":
            status.update(profile.read("profile"))
        if args.action == "diagnose":
            endpoint(profile.read("profile")["server"])
            profile.model(verified=False)
            if status["bound"]:
                profile.require_binding()
            status["local_checks"] = "ok"
        print(json.dumps(status))
        return
    if args.action == "stop":
        return stop_poller(profile)
    if args.action == "start":
        return start(profile)
    with profile.lock():
        if args.action == "run":
            run(profile)
        elif args.action == "config":
            raw = sys.stdin.buffer.read(32769)
            require(len(raw) <= 32768)
            profile.configure(decode(raw))
        elif args.action == "key":
            require(not sys.stdin.isatty())
            profile.set_key(sys.stdin.buffer.read(8194).decode().removesuffix("\n"))
        elif args.action == "probe":
            profile.verify()
            print("Synthetic chat and isolation probes passed.")
        elif args.action == "pair":
            runtime.pair(profile)
            print("Connected. Use run or start to begin polling.")
        elif args.action == "unbind":
            profile.unbind()
            print("Local binding removed. Revoke the old authorization in Mimir.")


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(130)
    except BlockingIOError:
        sys.exit("Profile busy. Stop the poller before changing settings.")
    except Unauthorized:
        sys.exit("Mimir denied access. Check the binding and connection in Mimir before restarting.")
    except Uncertain:
        sys.exit("Receipt unconfirmed. No request replayed. Check Mimir before continuing.")
    except Exception:
        # External exception messages can contain credentials, paths or model data.
        sys.exit("Connector failed. Check profile permissions, configuration, authorization and endpoint.")
