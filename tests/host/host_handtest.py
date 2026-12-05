"""Offline checks of the manual handoff guardrails; no service or database is started."""

import copy
import json
import runpy
import socket
import ssl
import tempfile
import unittest
from pathlib import Path

HARNESS = runpy.run_path(str(Path(__file__).resolve().parents[2] / "script/host-handtest"))


def handshake(client_context, server_context, host):
    client_in, client_out, server_in, server_out = (ssl.MemoryBIO() for _ in range(4))
    client = client_context.wrap_bio(client_in, client_out, server_hostname=host)
    server = server_context.wrap_bio(server_in, server_out, server_side=True)
    pending = [(client, client_out, server_in), (server, server_out, client_in)]
    for _ in range(12):
        remaining = []
        for side, output, peer in pending:
            try:
                side.do_handshake()
            except ssl.SSLWantReadError:
                remaining.append((side, output, peer))
            if output.pending:
                peer.write(output.read())
        if not remaining:
            return
        pending = remaining
    raise AssertionError("in-memory handshake did not finish")


class HostHandtest(unittest.TestCase):
    def test_generated_tls_is_strict_and_ip_scoped(self):
        with tempfile.TemporaryDirectory(prefix="handtest-tls-") as scratch:
            root = Path(scratch)
            (root / "tls").mkdir(mode=0o700)
            ca, cert, key = HARNESS["make_tls"](root)
            self.assertFalse((root / "tls/ca.key").exists())
            cfg = {"ca": str(ca), "cert": str(cert), "key": str(key)}
            server = HARNESS["tls_server"](cfg)
            client = HARNESS["tls_client"](cfg)
            self.assertTrue(client.check_hostname)
            handshake(client, server, "127.0.0.1")
            with self.assertRaises(ssl.SSLCertVerificationError):
                handshake(client, server, "127.0.0.2")
            with self.assertRaises(ssl.SSLCertVerificationError):
                handshake(ssl.create_default_context(), server, "127.0.0.1")

    def test_stage_hashes_detect_content_changes_and_symlinks(self):
        with tempfile.TemporaryDirectory(prefix="handtest-stage-") as scratch:
            root = Path(scratch)
            for name in {*HARNESS["STAGE_REQUIRED"], "adapter/hermes_rothcold_agent-0.0.0-py3-none-any.whl"}:
                path = root / name
                path.parent.mkdir(exist_ok=True, parents=True)
                path.write_bytes(b"public stage test fixture")
            stage = HARNESS["stage_files"]
            before = copy.copy(stage(root))
            (root / "web/dist/app.js").write_text("changed")
            self.assertNotEqual(stage(root), before)
            (root / "web/dist/extra").symlink_to(root / "web/dist/app.js")
            with self.assertRaisesRegex(HARNESS["HandtestError"], "symlink"):
                stage(root)

    def test_start_refuses_conflicting_listener_without_touching_it(self):
        cfg = {"ingress": "127.0.0.1", "ports": HARNESS["choose_ports"]("127.0.0.1")}
        with socket.socket() as unrelated:
            unrelated.bind(("127.0.0.1", cfg["ports"]["integration_tls"]))
            unrelated.listen()
            with self.assertRaisesRegex(HARNESS["HandtestError"], "integration_tls is unavailable"):
                HARNESS["check_ports_free"](cfg)
            with socket.create_connection(unrelated.getsockname(), timeout=1):
                pass

    def test_pid_identity_does_not_match_foreign_process_or_empty_record(self):
        with tempfile.TemporaryDirectory(prefix="handtest-pid-") as scratch:
            root = Path(scratch)
            (root / "logs").mkdir()
            (root / "logs/host.pid").write_text(json.dumps([1, "unexpected-start-ticks"]))
            self.assertIsNone(HARNESS["active"](root, "host"))
            self.assertIsNone(HARNESS["active"](root, "web"))


if __name__ == "__main__":
    unittest.main()
