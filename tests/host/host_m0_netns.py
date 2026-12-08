"""Exercise the same Rust Noise harness at two configured addresses with no egress."""

import os
import signal
import subprocess
import sys
import time
from pathlib import Path


def run(*args):
    subprocess.run(args, check=True, timeout=10)


def test_command(binary, role):
    return [binary, "--ignored", "--exact", f"noise::host_m0::hosted_endpoint_{role}"]


def exercise(binary, scratch, bind, advertised, peer=None):
    ready = scratch / f"public-pin-{bind}"
    env = {"PATH": os.environ["PATH"], "TEST_HOST_READY": str(ready)}
    with subprocess.Popen(
        test_command(binary, "listener"),
        env={**env, "ROTHCOLD_NOISE_NATIVE_BIND": f"{bind}:8768"},
    ) as listener:
        try:
            deadline = time.monotonic() + 5
            while not ready.with_suffix(ready.suffix + ".published").exists():
                if listener.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(f"listener did not start for {bind}")
                time.sleep(0.02)
            client = test_command(binary, "client")
            client_env = {**env, "TEST_HOST_ENDPOINT": f"{advertised}:8768"}
            if peer is None:
                subprocess.run(client, env=client_env, check=True, timeout=10)
            else:
                run_in_peer_namespace(client, client_env, peer)
            if listener.wait(timeout=10) != 0:
                raise RuntimeError(f"listener did not complete for {bind}")
            print(f"{advertised}: verified v1 Status; listener observed zero bytes after wrong-pin handshake", flush=True)
        finally:
            if listener.poll() is None:
                listener.kill()


def run_in_peer_namespace(client, env, peer):
    # Pause after unshare creates the peer namespace so the parent can move the veth into it.
    with subprocess.Popen(
        ["unshare", "--net", "sh", "-ec",
         'kill -STOP $$; ip link set lo up; ip addr add "$1" dev client; '
         'ip link set client up; shift; exec "$@"', "peer", peer, *client],
        env=env,
    ) as process:
        try:
            _, status = os.waitpid(process.pid, os.WUNTRACED)
            if not os.WIFSTOPPED(status):
                process.returncode = os.waitstatus_to_exitcode(status)
                raise RuntimeError("could not create the peer network namespace")
            run("ip", "link", "set", "client", "netns", str(process.pid))
            process.send_signal(signal.SIGCONT)
            if process.wait(timeout=10) != 0:
                raise RuntimeError("peer Noise client failed")
        finally:
            if process.poll() is None:
                process.kill()


def main(binary, scratch):
    run("ip", "link", "set", "lo", "up")
    exercise(binary, scratch, "127.0.0.1", "127.0.0.1")

    # RFC 5737 TEST-NET-1 intentionally falls outside RFC1918. No default route or DNS server.
    run("ip", "link", "add", "host", "type", "veth", "peer", "name", "client")
    run("ip", "addr", "add", "192.0.2.10/24", "dev", "host")
    run("ip", "link", "set", "host", "up")
    hosts = scratch / "hosts"
    hosts.write_text("127.0.0.1 localhost\n192.0.2.10 host.fixture.invalid\n", encoding="ascii")
    nsswitch = scratch / "nsswitch.conf"
    nsswitch.write_text("hosts: files\n", encoding="ascii")
    run("mount", "--bind", str(hosts), "/etc/hosts")
    run("mount", "--bind", str(nsswitch), "/etc/nsswitch.conf")
    exercise(binary, scratch, "192.0.2.10", "host.fixture.invalid", peer="192.0.2.11/24")


if __name__ == "__main__":
    main(sys.argv[1], Path(sys.argv[2]))
