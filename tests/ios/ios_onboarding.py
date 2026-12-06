"""Exercise the shipping Swift client with the Rust test-only providers and private PostgreSQL."""

import json
import os
import subprocess
import tempfile
import time
from pathlib import Path


def check_simulator(root):
    from ios_ingress import export_screenshots

    peer = json.loads((root / "ready.json").read_text())
    output = Path(tempfile.mkdtemp(prefix="ios-m3-ui-", dir="mobile/core/target")).resolve()
    simulator = subprocess.check_output(["xcrun", "simctl", "create", "Rothcold M3 Disposable",
        "com.apple.CoreSimulator.SimDeviceType.iPhone-17e", "com.apple.CoreSimulator.SimRuntime.iOS-27-2"], text=True).strip()
    try:
        subprocess.run(["xcrun", "simctl", "boot", simulator], check=True)
        subprocess.run(["xcrun", "simctl", "bootstatus", simulator, "-b"], check=True, stdout=subprocess.DEVNULL)
        result = root / "ui.xcresult"
        command = ["xcodebuild", "-project", "mobile/ios/Rothcold.xcodeproj", "-scheme", "Rothcold", "-configuration", "Release",
                   "-destination", f"platform=iOS Simulator,id={simulator}", "-derivedDataPath", root / "xcode",
                   "-parallel-testing-enabled", "NO", "CODE_SIGN_IDENTITY=-", "CODE_SIGN_STYLE=Manual", "DEVELOPMENT_TEAM=",
                   f"ROTHCOLD_OFFICIAL_ENDPOINT={peer['noise_native_addr']}", f"ROTHCOLD_OFFICIAL_PIN={bytes(peer['pin']).hex()}",
                   "ROTHCOLD_GITHUB_CALLBACK_HOST=official.example.test"]
        for action, flags, limit in [("build-for-testing", [], 90), ("test-without-building", ["-resultBundlePath", result,
                "-only-testing:RothcoldUITests/IOSOnboardingUITests/testHostedOnboardingEntryPoints"], 155)]:
            started = time.monotonic()
            with (root / "ui.log").open("w") as log:
                try:
                    rc = subprocess.run([*command, *flags, action], stdout=log, stderr=subprocess.STDOUT,
                        env={**os.environ, "TEST_RUNNER_IOS_M3_FIXTURE": "1"}, timeout=limit).returncode
                except subprocess.TimeoutExpired:
                    lines = (root / "ui.log").read_text(errors="replace").splitlines()
                    checkpoints = [line.strip() for line in lines if line.startswith("M3 UI checkpoint: ")]
                    last = checkpoints[-1] if checkpoints else "no UI checkpoint reached"
                    raise SystemExit(f"M3 UI {action} timed out after {limit}s ({last})") from None
            print(f"M3 UI {action}: exit {rc} in {time.monotonic() - started:.1f}s", flush=True)
            if rc:
                errors = [line.strip() for line in (root / "ui.log").read_text(errors="replace").splitlines() if "error:" in line or "failed -" in line]
                raise SystemExit("M3 UI test failed: " + "\n".join(errors[-3:]))
        export_screenshots(result, root, output)
        print(f"M3 simulator screenshots: {output / 'screenshots'}")
    finally:
        subprocess.run(["xcrun", "simctl", "shutdown", simulator], check=False, capture_output=True)
        subprocess.run(["xcrun", "simctl", "delete", simulator], check=True)


def main():
    version = subprocess.check_output(["initdb", "--version"], text=True)
    if not version.split()[-1].startswith("17."):
        raise SystemExit("Add PostgreSQL 17 initdb and pg_ctl to PATH.")
    build = subprocess.check_output(["cargo", "test", "--locked", "--offline", "--manifest-path", "server/Cargo.toml",
                                     "--bin", "rothcold-agent", "--no-run", "--message-format=json"], text=True)
    [server] = [row["executable"] for row in map(json.loads, build.splitlines()) if row.get("executable")]
    with tempfile.TemporaryDirectory(prefix="ios-m3-", dir="/tmp") as directory:
        root = Path(directory).resolve()
        socket = root / "socket"
        socket.mkdir(mode=0o700)
        workspace = root / "workspace"
        workspace.mkdir(mode=0o700)
        env = {"PATH": os.environ["PATH"], "HOME": str(root), "LC_ALL": "C", "TZ": "UTC"}
        cluster = root / "pg"
        subprocess.run(["initdb", "-D", cluster, "-U", "fixture", "-A", "trust", "-E", "UTF8", "--no-locale"],
                       env=env, check=True, stdout=subprocess.DEVNULL)
        subprocess.run(["pg_ctl", "-D", cluster, "-l", root / "pg.log", "-o", f"-h '' -k {socket}", "-w", "start"],
                       env=env, check=True, stdout=subprocess.DEVNULL)
        try:
            env.update(ROTHCOLD_ONBOARDING_FIXTURE_DIR=str(root), ROTHCOLD_HOST_DATA_DIR=str(workspace),
                       ROTHCOLD_HOST_DATABASE_URL=f"host={socket} dbname=postgres user=fixture",
                       ROTHCOLD_NOISE_NATIVE_BIND="127.0.0.1:0", ROTHCOLD_NOISE_WS_BIND="127.0.0.1:0",
                       ROTHCOLD_NOISE_WS_HOST="official.example.test", ROTHCOLD_NOISE_WS_ORIGIN="https://official.example.test")
            test = "host_onboarding::providers::tests::joined::serve_disposable_host_onboarding"
            with (root / "peer.log").open("w") as log, subprocess.Popen([server, "--ignored", "--exact", test],
                    env=env, stdout=log, stderr=log) as peer:
                try:
                    for _ in range(150):
                        if (root / "ready.json").is_file():
                            break
                        if peer.poll() is not None:
                            raise SystemExit("Disposable M3 peer failed to start")
                        time.sleep(0.1)
                    else:
                        raise SystemExit("Disposable M3 peer startup timed out")
                    subprocess.run(["mobile/core/target/ios-native-tests", "--onboarding", root], env=env,
                                   check=True, timeout=90)
                    if os.environ.get("SCREENSHOTS") == "1":
                        check_simulator(root)
                finally:
                    peer.terminate()
        finally:
            subprocess.run(["pg_ctl", "-D", cluster, "-m", "immediate", "-w", "stop"], env=env, check=True,
                           stdout=subprocess.DEVNULL)


if __name__ == "__main__":
    main()
