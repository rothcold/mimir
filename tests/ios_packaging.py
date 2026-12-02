"""Regression and cold-launch proof for the user-facing ios-build entry point."""

import argparse
import hashlib
import ipaddress
import json
import os
import plistlib
import select
import subprocess
import tempfile
import time
from contextlib import redirect_stdout, suppress
from pathlib import Path

TARGET = Path("mobile/core/target").resolve()
CONFIG_ENV = "ROTHCOLD_IOS_OFFICIAL_CONFIG"
APP_ID = "org.rothcold.agent.ios"
# Use an allowlist for simctl, especially launch: no SIMCTL_CHILD, XCTest or Debug overrides.
SIM_ENV = {key: os.environ[key] for key in ("PATH", "HOME", "TMPDIR", "DEVELOPER_DIR", "LANG") if key in os.environ}


def simctl(*args, **kwargs):
    return subprocess.run(["xcrun", "simctl", *args], env=SIM_ENV, check=True, text=True, timeout=120, **kwargs)


def check_rejected(scratch, build_env):
    invalid = scratch / "invalid.json"
    zero_pin = "0" * 64
    cases = [
        ("missing", None, None, CONFIG_ENV),
        ("empty", "", None, CONFIG_ENV),
        ("unreadable", str(scratch / "absent.json"), None, "readable UTF-8 JSON"),
        ("malformed JSON", str(invalid), '{"endpoint": "do-not-echo"', "readable UTF-8 JSON"),
        ("partial pair", str(invalid), '{"endpoint": "host.example:8768"}', "requires endpoint and pin"),
        ("duplicate key", str(invalid), '{"endpoint": "a", "endpoint": "b", "pin": "c"}', "readable UTF-8 JSON"),
    ]
    for endpoint in ("$(UNRESOLVED)", "https://host.example:8768", "host.example:0", "host.example:65536",
                     "[fe80::1%lo0]:8768", "[::]", "[::ffff:224.0.0.1]", "224.0.0.1",
                     str(ipaddress.IPv4Address(0)), "255.255.255.255"):
        cases.append((f"invalid endpoint {endpoint}", str(invalid), json.dumps({"endpoint": endpoint, "pin": zero_pin}),
                      "Invalid official iOS endpoint"))
    # Accepted endpoints reach pin validation without invoking a build for each endpoint form.
    for endpoint in ("Host.example", "Host.example:8768", "127.0.0.1:1", "[::1]", "[::1]:8768", "2001:db8::1"):
        cases.append((f"endpoint form {endpoint}; bogus pin rejected", str(invalid),
                      json.dumps({"endpoint": endpoint, "pin": zero_pin}), "Invalid official iOS pin"))
    for host in (None, "", "https://site.example/", "site.example:443", "site.example/path", "a.*.example"):
        cases.append(("invalid callback host", str(invalid), json.dumps({"endpoint": "host.example", "pin": zero_pin,
                      "github_callback_host": host}), "Invalid GitHub HTTPS callback host"))
    for pin in ("$(UNRESOLVED)", "not-a-public-pin", "g" * 64, "f" * 64):
        cases.append(("invalid pin", str(invalid), json.dumps({"endpoint": "host.example", "pin": pin}),
                      "Invalid official iOS pin"))

    output = TARGET / "ios-build"
    before = set(output.glob("*"))
    for label, path, content, expected in cases:
        if content is not None:
            invalid.write_text(content, encoding="utf-8")
        env = build_env if path is None else {**build_env, CONFIG_ENV: path}
        result = subprocess.run(["script/ios-build"], env=env, capture_output=True, text=True, timeout=10)
        assert result.returncode == 2 and expected in result.stderr, f"{label}: expected a configuration failure"
        assert not result.stdout and "do-not-echo" not in result.stderr and "$(UNRESOLVED)" not in result.stderr, label
    assert set(output.glob("*")) == before, "configuration error published or started a build"
    print(f"PASS: {len(cases)} early configuration checks; no build output or input data echoed", flush=True)


def build_app(config, variant, values, env, evidence):
    command = ["script/ios-build"] + (["--self-hosted"] if variant == "self-hosted" else [])
    log_path = evidence / f"{variant}-build.log"
    with log_path.open("w", encoding="utf-8") as log:
        result = subprocess.run(command, env={**env, CONFIG_ENV: str(config)}, stdout=log, stderr=subprocess.STDOUT,
                                timeout=900)
    assert result.returncode == 0, f"{variant} build failed; see {log_path}"
    output = log_path.read_text(encoding="utf-8", errors="replace").splitlines()
    apps = {}
    for label, sdk in (("Device app: ", "iphoneos"), ("Simulator app: ", "iphonesimulator")):
        matches = [Path(line.removeprefix(label)) for line in output if line.startswith(label)]
        assert len(matches) == 1, f"missing or ambiguous {variant} {sdk} output; see {log_path}"
        app = matches[0]
        build = app.parents[3]
        assert build.parent == TARGET / "ios-build" and build.name.startswith(f"{variant}-")
        assert app.relative_to(build) == Path(f"Build/Products/Release-{sdk}/Rothcold.app")
        assert not (app / "embedded.mobileprovision").exists(), f"unexpected profile in {sdk} app"
        signature = subprocess.run(["codesign", "-dv", "--verbose=4", app], capture_output=True, text=True, timeout=15)
        if sdk == "iphonesimulator":
            assert signature.returncode == 0 and (app / "_CodeSignature/CodeResources").is_file()
            assert "Signature=adhoc" in signature.stderr and "TeamIdentifier=not set" in signature.stderr
            assert not any(line.startswith("Authority=") for line in signature.stderr.splitlines())
            subprocess.run(["codesign", "--verify", "--strict", app], check=True, timeout=15)
            print(f"PASS: {variant} simulator app has a valid local ad-hoc signature with no signing team or profile")
        else:
            assert not (app / "_CodeSignature").exists()
            assert signature.returncode != 0 and "code object is not signed at all" in signature.stderr
            print(f"PASS: {variant} device app is unsigned, with no signing team or profile")
        data = (app / "Info.plist").read_bytes()
        info = plistlib.loads(data)
        assert (info.get("RothcoldOfficialEndpoint"), info.get("RothcoldOfficialPin")) == values
        assert info.get("RothcoldGitHubCallbackHost") == ("site.example.test" if variant == "official" else "")
        print(f"PASS: {variant} {sdk} plist values {'matched source exactly' if values[0] else 'were both blank'}")
        print(f"  app: {app}")
        print(f"  Info.plist sha256: {hashlib.sha256(data).hexdigest()}")
        apps[sdk] = app
    return apps["iphonesimulator"]


def launch(simulator, app, variant, required, forbidden, ocr, evidence):
    simctl("install", simulator, str(app))
    simctl("launch", simulator, APP_ID)
    screenshot = evidence / f"{variant}-cold-launch.png"
    for _ in range(15):
        simctl("io", simulator, "screenshot", str(screenshot), capture_output=True)
        text = subprocess.check_output([ocr, screenshot], text=True, timeout=15)
        (evidence / f"{variant}-cold-launch.txt").write_text(text, encoding="utf-8")
        words = " ".join(text.lower().split())
        if all(label in words for label in required) and not any(label in words for label in forbidden):
            print(f"PASS: {variant} cold launch with no launch environment overrides: {', '.join(required)}")
            return
        time.sleep(1)
    raise AssertionError(f"{variant} did not show the expected UI; see {screenshot}")


def main():
    argparse.ArgumentParser(description=__doc__).parse_args()
    TARGET.mkdir(parents=True, exist_ok=True)
    evidence = Path(tempfile.mkdtemp(prefix="ios-packaging-evidence-", dir=TARGET))
    print(f"Packaging evidence: {evidence}", flush=True)
    build_env = {key: value for key, value in os.environ.items() if key not in {CONFIG_ENV, "XCODE_XCCONFIG_FILE"}
                 and not key.startswith(("SIMCTL_CHILD_", "TEST_RUNNER_", "ROTHCOLD_IOS_TEST_OFFICIAL_"))}
    with tempfile.TemporaryDirectory(prefix="rothcold-ios-packaging-") as directory, \
            (evidence / "checks.log").open("w", encoding="utf-8", buffering=1) as summary, redirect_stdout(summary):
        scratch = Path(directory)
        check_rejected(scratch, build_env)
        subprocess.run(["cargo", "build", "--locked", "--manifest-path", "mobile/core/Cargo.toml", "--target-dir", TARGET,
                        "--example", "hosted-ios-fixture"], env=build_env, check=True, timeout=300)
        ocr = scratch / "ocr"
        subprocess.run(["xcrun", "swiftc", "-warnings-as-errors", "mobile/ios/Tests/Support/ios_packaging_ocr.swift", "-o", ocr], check=True)
        with subprocess.Popen([TARGET / "debug/examples/hosted-ios-fixture"], env=build_env,
                              stdout=subprocess.PIPE, text=True) as peer:
            try:
                assert peer.stdout is not None and select.select([peer.stdout], [], [], 5)[0], "hosted fixture did not start"
                startup = json.loads(peer.stdout.readline())
                endpoint, pin = startup["address"], startup["pin"].upper()
                assert endpoint.startswith("127.0.0.1:"), "fixture must be loopback only"
                config = scratch / "official.json"
                config.write_text(json.dumps({"endpoint": endpoint, "pin": pin, "github_callback_host": "site.example.test"}), encoding="utf-8")
                official = build_app(config, "official", (endpoint, pin), build_env, evidence)
                self_hosted = build_app(config, "self-hosted", ("", ""), build_env, evidence)
                simulator = simctl("create", "Rothcold Packaging Disposable", "com.apple.CoreSimulator.SimDeviceType.iPhone-17e",
                                   "com.apple.CoreSimulator.SimRuntime.iOS-27-2", capture_output=True).stdout.strip()
                try:
                    print(f"Created disposable iPhone 17e ({simulator})")
                    simctl("boot", simulator, capture_output=True)
                    simctl("bootstatus", simulator, "-b", stdout=subprocess.DEVNULL)
                    launch(simulator, official, "official", ("sign in", "username", "password", "use self-hosted server"),
                           ("server address", "trusted server pin", "verify and connect"), ocr, evidence)
                    simctl("uninstall", simulator, APP_ID)
                    launch(simulator, self_hosted, "self-hosted", ("connect to a server", "server address", "trusted server pin"),
                           ("username", "password", "open official workspace"), ocr, evidence)
                finally:
                    with suppress(subprocess.CalledProcessError):
                        simctl("shutdown", simulator, capture_output=True)
                    simctl("delete", simulator)
                    print("Deleted disposable simulator")
            finally:
                peer.terminate()
                peer.wait(timeout=5)
                print("Stopped disposable hosted fixture")
    print("PASS: iOS packaging and both cold launches (synthetic localhost fixture, not a production build)")


if __name__ == "__main__":
    main()
