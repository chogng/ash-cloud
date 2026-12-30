#!/usr/bin/env python3
"""Package binaries from scripts/build-target.sh. No runtime data is included."""
import argparse
import hashlib
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
PLATFORMS = {
    "macos-universal": ("aarch64-apple-darwin", "x86_64-apple-darwin"),
    "linux-x64": ("x86_64-unknown-linux-musl",),
    "linux-arm64": ("aarch64-unknown-linux-musl",),
    "windows-x64": ("x86_64-pc-windows-gnu",),
}


def pack(platform, stage, out, windows_toolchain):
    windows = platform.startswith("windows")
    program = "ash-cloud.exe" if windows else "ash-cloud"
    triples = PLATFORMS[platform]
    if windows and windows_toolchain == "msvc":
        triples = ("x86_64-pc-windows-msvc",)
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
    archive = out / ("ash-cloud-" + platform + (".zip" if windows else ".tar.gz"))
    if windows:
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as package:
            for path in entries:
                package.write(path, arcname=path.name)
    else:
        with tarfile.open(archive, "w:gz", format=tarfile.USTAR_FORMAT) as package:
            for path in entries:
                info = package.gettarinfo(str(path), arcname=path.name)
                info.uid = info.gid = 0
                info.uname = info.gname = ""
                with path.open("rb") as source:
                    package.addfile(info, source)
    return archive


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--platform", choices=PLATFORMS, action="append")
    parser.add_argument("--windows-toolchain", choices=["gnu", "msvc"], default="gnu")
    parser.add_argument("--output", type=Path, default=TARGET / "dist")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    checksums = []
    for platform in args.platform or PLATFORMS:
        with tempfile.TemporaryDirectory() as temp:
            path = pack(platform, Path(temp), args.output, args.windows_toolchain)
        checksums.append(f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.name}\n")
        print(path)
    (args.output / "SHA256SUMS").write_bytes("".join(checksums).encode("ascii"))


if __name__ == "__main__":
    main()
