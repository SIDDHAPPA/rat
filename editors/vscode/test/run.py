"""Installs the packaged extension in a VS Code with its own settings folder and tests it there.

    python3 test/run.py

RAT is the rat program to use (default: target/release/rat), and CODE is VS Code's `code` command.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.dont_write_bytecode = True
import package  # noqa: E402

MAC = "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"
CODE = os.environ.get("CODE") or shutil.which("code") or MAC
RAT = os.path.abspath(os.environ.get("RAT", os.path.join(HERE, "../../../target/release/rat" + (".exe" if os.name == "nt" else ""))))


def main() -> int:
    vsix = package.main()
    # The path has to be short: VS Code makes a socket in it.
    with tempfile.TemporaryDirectory(prefix="ratvs", dir=os.environ.get("TEST_DIR", None if os.name == "nt" else "/tmp"),
                                     ignore_cleanup_errors=True) as base:
        folders = ["--user-data-dir", f"{base}/u", "--extensions-dir", f"{base}/e"]
        os.makedirs(f"{base}/u/User")
        with open(f"{base}/u/User/settings.json", "w") as f:
            json.dump({"rat.path": RAT, "telemetry.telemetryLevel": "off", "update.mode": "none",
                       "workbench.startupEditor": "none", "security.workspace.trust.enabled": False}, f)
        subprocess.run([CODE, *folders, "--install-extension", vsix], check=True, stdout=subprocess.DEVNULL)
        shutil.copytree(os.path.join(HERE, "files"), f"{base}/files")
        # VS Code only runs tests for an extension under development, so an empty one holds them.
        os.makedirs(f"{base}/holder")
        with open(f"{base}/holder/package.json", "w") as f:
            json.dump({"name": "holder", "publisher": "test", "version": "0.0.1", "engines": {"vscode": "*"}}, f)
        out = f"{base}/result.txt"
        subprocess.run([CODE, "--wait", "--new-window", *folders, "--disable-gpu", "--skip-welcome",
                        "--extensionDevelopmentPath=" + f"{base}/holder",
                        "--extensionTestsPath=" + os.path.join(HERE, "suite.js"), f"{base}/files"],
                       env={**os.environ, "RAT_TEST_RESULT": out}, timeout=110,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if not os.path.exists(out):
            print("VS Code ended without running the tests")
            return 1
        with open(out) as f:
            result = f.read()
        print(result)
        return 0 if result.rstrip().endswith("0 failed") else 1


sys.exit(main())
