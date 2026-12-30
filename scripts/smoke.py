#!/usr/bin/env python3
"""Run the packaged CLI against disposable data on macOS, Linux or Windows."""
import argparse
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import tempfile
import urllib.request


def free_port_pair():
    for port in range(29830, 30900, 2):
        with socket.socket() as first, socket.socket() as second:
            try:
                first.bind(("127.0.0.1", port))
                second.bind(("127.0.0.1", port + 1))
                return port
            except OSError:
                continue
    raise RuntimeError("No free port pair")


def check_discovery(lan, port):
    nonce = secrets.token_hex(16)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as query:
        query.bind((lan, 0))
        query.settimeout(1)
        query.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton(lan))
        query.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 1)
        for _ in range(3):
            query.sendto(f"ASH-CLOUD/1 DISCOVER {nonce}".encode(), ("239.255.77.76", 48876))
            try:
                message, peer = query.recvfrom(128)
                if peer[0] == lan and message == f"ASH-CLOUD/1 {nonce} {port}".encode():
                    print("LAN discovery passed", lan, port)
                    return
            except socket.timeout:
                continue
    raise RuntimeError("No matching discovery reply. Check UDP 48876 and multicast.")


def smoke(exe, root, lan, discovery):
    data = root / "private data"
    port = free_port_pair()
    env = dict(os.environ, ASH_CLOUD_DATA=str(data))
    env.pop("ASH_CLOUD_LAN", None)
    start = ["up"] + (["--lan", lan] if lan else [])

    def cli(*command, fail=False):
        output = subprocess.run(
            [exe, "--port", str(port), *command], env=env, cwd=root,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60,
        )
        if (output.returncode == 0) == fail:
            raise RuntimeError(f"{command[0]} failed smoke check: {output.stderr!r}")
        return output.stdout

    def fetch(url):
        with http.open(url, timeout=8) as response:
            return response.read()

    cli("status", fail=True)
    cli(*start)
    try:
        ca = data / "ash-cloud-ca.crt"
        original_ca = ca.read_bytes() if lan else None
        context = ssl.create_default_context(cafile=str(ca)) if lan else ssl.create_default_context()
        http = urllib.request.build_opener(urllib.request.ProxyHandler({}), urllib.request.HTTPSHandler(context=context))
        origin = f"https://{lan}:{port}" if lan else f"http://127.0.0.1:{port}"
        assert origin.encode() in cli("status")
        assert fetch(origin + "/health") == b""
        if discovery:
            check_discovery(lan, port)
        cli(*start, fail=True)
        token = cli("token").strip()
        assert len(token) == 64 and token not in cli("status")
        dist = root / "test site"
        (dist / "assets").mkdir(parents=True)
        (dist / "index.html").write_bytes(b"<h1>Ash</h1>")
        (dist / "assets" / "demo.js").write_bytes(b"console.log(1)")
        (root / "file.txt").write_bytes(b"hello")
        site = json.loads(cli("publish", "demo", dist.name))
        assert fetch(site["url"] + "assets/demo.js") == b"console.log(1)"
        link = json.loads(cli("share", "file.txt"))["url"]
        assert b"hello" in fetch(link)
        file_url = json.loads(cli("upload", "file.txt", "--share"))["url"]
        assert fetch(file_url) == b"hello"
        cli("down")
        cli("status", fail=True)
        cli(*start)
        assert cli("token").strip() == token
        assert not lan or ca.read_bytes() == original_ca
        assert fetch(site["url"]) == b"<h1>Ash</h1>"
        assert fetch(file_url) == b"hello"
        assert b"hello" in fetch(link)
    finally:
        if (data / "running.json").exists():
            cli("down")
    cli("status", fail=True)
    print("Passed background lifecycle, restart, Share, Sites and Files", origin)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("executable", type=Path)
    parser.add_argument("--lan", help="Assigned private IPv4 for the optional TLS test")
    parser.add_argument("--discovery", action="store_true", help="Check multicast on an isolated host with UDP 48876 available")
    args = parser.parse_args()
    if args.discovery and not args.lan:
        parser.error("--discovery requires --lan")
    with tempfile.TemporaryDirectory(prefix="ash cloud ") as work:
        smoke(args.executable.resolve(), Path(work), args.lan, args.discovery)
