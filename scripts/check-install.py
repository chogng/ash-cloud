"""Run both bootstrap paths against the actual archives without publishing them."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from smoke import free_port_pair


def check(dist, root, systemd, check_release):
    windows = os.name == "nt"
    env = {k: v for k, v in os.environ.items() if not k.startswith("ASH_")}
    source = root / "assets"
    source.mkdir()
    for item in dist.iterdir():
        if item.is_file():
            shutil.copy2(item, source)
    version = (source / "version.txt").read_text().strip()
    directory = root / "test bin"
    binary = directory / ("ash-cloud.exe" if windows else "ash-cloud")
    env.update(ASH_CLOUD_BIN_DIR=str(directory), ASH_TEST_ASSETS=str(source),
               ASH_CLOUD_DATA=str(root / "private data"))
    if windows:
        # Let each engine find its own modules instead of inheriting pwsh's paths.
        env.pop("PSMODULEPATH", None)
        bootstrap = r"""
$ErrorActionPreference = 'Stop'
function Invoke-WebRequest {
    param([switch]$UseBasicParsing, [string]$Uri, [string]$OutFile)
    $name = $Uri.Split('/')[-1]
    Copy-Item -LiteralPath (Join-Path $env:ASH_TEST_ASSETS $name) -Destination $OutFile
}
& (Join-Path $env:ASH_TEST_ASSETS 'install.ps1')
"""
        commands = [[shell, "-NoProfile", "-NonInteractive", "-Command", bootstrap]
                    for shell in ("powershell.exe", "pwsh.exe")]
    else:
        fetch = root / "curl"
        fetch.write_text("""#!/bin/sh
set -eu
while [ "$1" != -o ]; do shift; done
cp "$ASH_TEST_ASSETS/${3##*/}" "$2"
""")
        fetch.chmod(0o755)
        env["PATH"] = str(root) + os.pathsep + env["PATH"]
        commands = [["sh", str(source / "install.sh")]]

    def run(*args, fail=False):
        process = subprocess.run(args, env=env, capture_output=True, text=True, timeout=100)
        if (process.returncode == 0) == fail:
            raise RuntimeError((args, process.stdout, process.stderr))
        return process.stdout

    for command in commands:
        binary.unlink(missing_ok=True)
        (source / "SHA256SUMS").write_text("0" * 64 + "  missing\n")
        run(*command, fail=True)
        assert not binary.exists()
        shutil.copyfile(dist / "SHA256SUMS", source / "SHA256SUMS")
        run(*command)
        run(*command, fail=True)
        assert run(binary, "--version").strip() == f"ash-cloud {version}"
        print(f"Passed {command[0]} install, checksum failure and duplicate install")
    run(binary, "update", "--check", "--version", version)
    if check_release:
        # A pinned version skips the HTTPS request. Exercise the shipped TLS
        # client with GitHub's real redirect and certificate chain as well.
        result = run(binary, "update", "--check")
        assert f"Current: {version}  Release: " in result, result
        print("Passed online update check against GitHub Releases")
    run(binary, "update", "--version", "0.0.0", fail=True)
    if systemd:
        assert sys.platform == "linux"
        try:
            run(binary, "service", "install", "--local", "--port", str(free_port_pair()))
            run(binary, "service", "status")
            run(binary, "status")
            run(binary, "uninstall", "--yes", fail=True)
            run(binary, "service", "restart")
            run(binary, "service", "stop")
            run(binary, "status", fail=True)
            run(binary, "service", "start")
        finally:
            run(binary, "service", "uninstall")
        run(binary, "status", fail=True)
    print("Passed installer, bad checksum, reinstall, version and downgrade checks")
    for options in ([], ["--auto"]):
        print("Testing LAN mode" if options else "Testing loopback and removal", flush=True)
        subprocess.run([sys.executable, Path(__file__).with_name("smoke.py"), binary, *options],
                       check=True, env=env, timeout=180)
    print("Testing execution devices", flush=True)
    subprocess.run([sys.executable, Path(__file__).with_name("device_smoke.py"), binary],
                   check=True, env=env, timeout=180)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dist", type=Path)
    parser.add_argument("--systemd", action="store_true", help="Only on a disposable Linux runner")
    parser.add_argument("--check-release", action="store_true", help="Query the live stable release")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as temp:
        check(args.dist.resolve(), Path(temp).resolve(), args.systemd, args.check_release)
