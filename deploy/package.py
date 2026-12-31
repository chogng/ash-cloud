#!/usr/bin/env python3
"""Package binaries from deploy/build-target.sh. No runtime data is included."""
import argparse
import hashlib
import json
import re
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
PLATFORMS = json.loads((ROOT / "deploy" / "targets.json").read_text(encoding="utf-8"))


def pack(platform, stage, out, windows_toolchain, ci):
    windows = platform.startswith("windows")
    program = "ash-cloud.exe" if windows else "ash-cloud"
    triples = PLATFORMS[platform]
    if windows and windows_toolchain == "msvc":
        triples = ("x86_64-pc-windows-msvc",)
    if ci:
        names = ("macos-arm", "macos-intel") if platform == "macos-universal" else (platform,)
        binaries = [TARGET / "binaries" / f"binary-{name}" / program for name in names]
    else:
        binaries = [TARGET / triple / "release" / program for triple in triples]
    binary = stage / program
    if platform == "macos-universal":
        subprocess.run(["lipo", "-create", *binaries, "-output", binary], check=True)
        architectures = subprocess.check_output(["lipo", "-archs", binary], text=True).split()
        if set(architectures) != {"arm64", "x86_64"}:
            raise RuntimeError(f"Unexpected macOS architectures: {architectures}")
        subprocess.run(["codesign", "--force", "--sign", "-", binary], check=True)
        subprocess.run(["codesign", "--verify", "--all-architectures", binary], check=True)
    else:
        shutil.copyfile(binaries[0], binary)
    binary.chmod(0o755)
    entries = [binary, ROOT / "README.md", ROOT / "QUICKSTART.zh-CN.md"]
    entries += sorted((ROOT / "docs").glob("*.md"))

    def archive_name(path):
        return "docs/" + path.name if path.parent == ROOT / "docs" else path.name

    archive = out / ("ash-cloud-" + platform + (".zip" if windows else ".tar.gz"))
    if windows:
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as package:
            for path in entries:
                package.write(path, arcname=archive_name(path))
    else:
        with tarfile.open(archive, "w:gz", format=tarfile.USTAR_FORMAT) as package:
            for path in entries:
                info = package.gettarinfo(str(path), arcname=archive_name(path))
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                with path.open("rb") as source:
                    package.addfile(info, source)
    return archive


def finalize(out, archives):
    version = re.search(r'^version = "(\d+\.\d+\.\d+)"$', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    (out / "version.txt").write_bytes((version + "\n").encode("ascii"))
    files = list(archives) + [out / "version.txt"]
    for script in ("install.sh", "install.ps1"):
        files.append(Path(shutil.copy2(ROOT / "deploy" / script, out)))
    checksums = [f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n" for path in files]
    (out / "SHA256SUMS").write_bytes("".join(checksums).encode("ascii"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--platform", choices=PLATFORMS, action="append")
    parser.add_argument("--assemble", action="store_true", help="Combine archives built by native runners")
    parser.add_argument("--stage-ci", action="store_true", help="Read downloaded workflow binaries")
    parser.add_argument("--windows-toolchain", choices=["gnu", "msvc"], default="gnu")
    parser.add_argument("--output", type=Path, default=TARGET / "dist")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    if args.assemble:
        archives = [args.output / ("ash-cloud-" + p + (".zip" if p.startswith("windows") else ".tar.gz")) for p in PLATFORMS]
        finalize(args.output, archives)
        return
    archives = []
    for platform in args.platform or PLATFORMS:
        with tempfile.TemporaryDirectory() as temp:
            path = pack(platform, Path(temp), args.output, args.windows_toolchain, args.stage_ci)
        archives.append(path)
        print(path)
    finalize(args.output, archives)


if __name__ == "__main__":
    main()
