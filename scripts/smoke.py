#!/usr/bin/env python3
"""Run the packaged CLI against disposable data on macOS, Linux or Windows."""
import argparse
import hashlib
import hmac
import json
import re
import os
from pathlib import Path
import secrets
import shutil
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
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


def check_uninstall(source, root):
    # Exercise executable removal only on a separate copy of the artifact.
    binary = root / ("disposable cloud" + source.suffix)
    data = root / "uninstall test"
    port = free_port_pair()
    env = {k: v for k, v in os.environ.items() if not k.startswith("ASH_")}

    def run(*args, fail=False, directory=None):
        result = subprocess.run(
            [binary, "--data-dir", directory or data, "--port", str(port), *args],
            env=env, cwd=root, capture_output=True, timeout=45,
        )
        assert (result.returncode != 0) == fail, result.stderr
        return result.stdout

    def removed():
        # Windows finishes removing an executable after process exit.
        for _ in range(100):
            if not binary.exists():
                return
            time.sleep(0.05)
        raise AssertionError("Disposable executable still exists")

    shutil.copy2(source, binary)
    data.mkdir()
    extra = data / "unrelated.txt"
    extra.write_text("keep")
    run("uninstall", "--purge", "--yes", fail=True)
    try:
        run("up", "--local")
        token = (data / "admin.token").read_bytes()
        assert b"Preview only" in run("uninstall", "--purge")
        run("status")
        run("uninstall", "--yes")
        removed()
        assert not (data / "running.json").exists()
        assert (data / "admin.token").read_bytes() == token

        shutil.copy2(source, binary)
        run("admin", "check")
        run("up", "--local")
        backup = data / "web-backups" / "snapshot"
        run("admin", "backup", backup)
        run("uninstall", "--purge", "--yes", directory=backup, fail=True)
        media = data / "livekit"
        if os.name != "nt":
            alias = root / "linked directory"
            alias.symlink_to(data, target_is_directory=True)
            run("uninstall", "--purge", "--yes", directory=str(alias) + os.sep, fail=True)
            media.symlink_to(root, target_is_directory=True)
            run("uninstall", "--purge", "--yes", fail=True)
            run("status")
            media.unlink()
        media.mkdir()
        (media / "api.secret").write_text("disposable")
        run("uninstall", "--purge", "--keep-binary", "--yes")
        run("admin", "verify-backup", backup)
        assert extra.read_text() == "keep" and not media.exists()
        assert sorted(p.name for p in data.iterdir()) == ["unrelated.txt", "web-backups"]
        data = root / "clean uninstall"
        run("up", "--local")
        run("uninstall", "--purge", "--yes")
        removed()
        assert not data.exists()
        print("Passed uninstall preview, stop, data retention, purge and backup protection")
    finally:
        if (data / "running.json").exists():
            subprocess.run([source, "--data-dir", data, "down"], env=env, check=True)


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


def smoke(exe, root, lan, discovery, auto):
    data = root / "private data"
    port = free_port_pair()
    env = dict(os.environ, ASH_CLOUD_DATA=str(data))
    env.pop("ASH_CLOUD_LAN", None)
    env.pop("ASH_CLOUD_BACKUP_DIR", None)
    start = ["up"] if auto else ["up", "--lan", lan] if lan else ["up", "--local"]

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

    def rejected(url, status=401, **kwargs):
        try:
            fetch(urllib.request.Request(url, **kwargs))
        except urllib.error.HTTPError as err:
            assert err.code == status
        else:
            raise AssertionError("Unexpected request acceptance")

    def code(output):
        return re.search(rb"Pairing code: ([A-Z0-9-]{23}) ", output)[1].replace(b"-", b"")

    cli("status", fail=True)
    cli("admin", "check", fail=True)
    assert not (data / "cloud.sqlite3").exists()
    startup = cli(*start)
    try:
        if auto:
            detected = re.search(rb"LAN +https://([0-9.]+):", startup)[1].decode()
            assert not lan or lan == detected
            lan = detected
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
        local = f"http://127.0.0.1:{port}"
        master = {"Authorization": "Bearer " + token.decode()}
        status = json.loads(cli("admin", "status"))
        assert status["schemaVersion"] == len(status["migrations"]) == 6
        assert [step["name"] for step in status["migrations"]] == ["001_initial", "002_integrity", "003_storage", "004_audit", "005_sync", "006_device_accounts"]
        assert all(m["appliedAt"] for m in status["migrations"])
        assert json.loads(cli("admin", "devices")) == []
        assert json.loads(fetch(urllib.request.Request(local + "/v1/info", headers=master)))["localAdmin"]
        assert json.loads(cli("admin", "audit")) == {"items": [], "nextBefore": None}
        for endpoint in ("/v1/admin/devices", "/v1/admin/status", "/v1/admin/audit", "/v1/admin/maintenance", "/v1/admin/invite"):
            rejected(local + endpoint)
            if lan:
                rejected(origin + endpoint, 404, headers=master)
        if lan:
            assert b"Pairing code" not in cli("status") and b"Pairing code" not in (data / "service.log").read_bytes()
            rejected(local + "/v1/pair/code", data=b"")
            rejected(origin + "/v1/pair/code", 404, data=b"")
            rejected(local + "/v1/pair", 404)
            qr_output = cli("pair", "--qr")
            assert "█" in qr_output.decode("utf-8") and "█" not in startup.decode("utf-8")
            assert b"Pair a trusted device" not in (data / "service.log").read_bytes()
            first, current = code(startup), code(qr_output)
            assert first != current
            challenge = json.loads(fetch(origin + "/v1/pair"))
            with socket.create_connection((lan, port), timeout=5) as sock:
                with context.wrap_socket(sock, server_hostname=lan) as tls:
                    leaf = hashlib.sha256(tls.getpeercert(binary_form=True)).hexdigest()
            message = "\n".join(["ash-cloud-pair-v1", origin, leaf, challenge["ca"]])
            assert hmac.compare_digest(hmac.new(current, message.encode(), "sha256").hexdigest(), challenge["proof"])
            assert challenge["ca"].encode() == original_ca
            def redeem(value):
                return dict(data=json.dumps({"code":value.decode()}).encode(), headers={"Content-Type":"application/json"})
            rejected(origin + "/v1/pair", **redeem(first))
            first_pair = json.loads(fetch(urllib.request.Request(origin + "/v1/pair", **redeem(current))))
            device, device_id = first_pair["token"], first_pair["deviceId"]
            assert re.fullmatch("[0-9a-f]{32}", device_id)
            assert device.encode() != token and len(device) == 64
            rejected(origin + "/v1/pair", **redeem(current))
            rejected(origin + "/v1/pair")
            auth = {"Authorization":"Bearer " + device}
            rejected(local + "/v1/pair/code", data=b"", headers=auth)
            info = urllib.request.Request(origin + "/v1/info", headers=auth)
            assert json.loads(fetch(info))["origin"] == origin
            assert not json.loads(fetch(urllib.request.Request(local + "/v1/info", headers=auth)))["localAdmin"]
            devices = local + "/v1/admin/devices"
            record = devices + "/" + device_id
            rejected(devices, headers=auth)
            rejected(local + "/v1/admin/status", headers=auth)
            rejected(local + "/v1/admin/audit", headers=auth)
            rejected(record, headers=auth, method="DELETE")
            rejected(record, headers=auth, method="PATCH", data=b"{}")
            item, = json.loads(cli("admin", "devices"))
            assert set(item) == {"id", "label", "createdAt", "lastSeenAt"}
            assert item["id"] == device_id and item["lastSeenAt"] >= item["createdAt"]
            cli("admin", "rename", device_id, "  ", fail=True)
            cli("admin", "rename", device_id, "A" * 65, fail=True)
            cli("admin", "rename", device_id, "Laptop")
            cli("admin", "revoke", device_id[:8], fail=True)
            another = code(cli("pair"))
            second = json.loads(fetch(urllib.request.Request(origin + "/v1/pair", **redeem(another))))
            other_auth = {"Authorization": "Bearer " + second["token"]}
            assert second["deviceId"] != device_id
            invite_url = local + "/v1/admin/invite"
            rejected(invite_url, headers=auth, data=b"")
            invite = json.loads(fetch(urllib.request.Request(invite_url, headers=master, data=b"")))
            assert set(invite["modules"]) == {"0", "1"} and invite["ttl"] == 300
            pending = urllib.request.Request(invite_url, headers=master)
            assert json.loads(fetch(pending)) == {"enabled": True, "pending": True}
            fetch(urllib.request.Request(invite_url, method="DELETE", headers=master))
            assert not json.loads(fetch(pending))["pending"]
            rejected(origin + "/v1/pair", **redeem(invite["code"].replace("-", "").encode()))
            print("Passed TLS proof, one-time pairing, rotation and credential isolation")
        else:
            assert b"Pairing code" not in startup
            cli("pair", fail=True)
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
        headers = auth if lan else master
        sync_url = origin + "/v1/sync"
        with http.open(urllib.request.Request(sync_url, headers=headers), timeout=8) as response:
            revision = response.headers["ETag"]
            cursor = response.headers["X-Ash-Sync-Cursor"]
            catalog = json.load(response)
        assert set(catalog) == {"shares", "sites", "files"}
        for collection in catalog:
            request = urllib.request.Request(origin + "/v1/" + collection, headers=headers)
            assert catalog[collection] == json.loads(fetch(request))
        assert catalog["sites"][0]["url"] == site["url"]
        assert catalog["files"][0]["url"] == file_url
        assert catalog["shares"][0]["url"] == link
        conditional = {**headers, "If-None-Match": revision}
        rejected(sync_url, 304, headers=conditional)
        latest = json.loads(cli("admin", "audit", "--limit", "1"))
        assert latest["items"][0]["action"] == "file.link"
        previous = json.loads(cli("admin", "audit", "--before", str(latest["nextBefore"])))
        assert previous["items"][0]["action"] == "file.upload"
        assert file_url not in json.dumps(latest) and token not in json.dumps(previous).encode()
        cli("admin", "audit", "--device", "bad", fail=True)
        usage = json.loads(cli("admin", "status"))["usage"]
        assert usage["sites"] == usage["files"] == 1
        assert 0 < usage["storedShareBytes"] == usage["logicalShareBytes"] < usage["shareLimitBytes"]
        assert usage["blobBytes"] == len(b"<h1>Ash</h1>console.log(1)hello")
        backup = root / "snapshot"
        restored = root / "restored"
        assert json.loads(cli("admin", "policy", "--keep-versions", "5"))["keepVersions"] == 5
        cli("admin", "vacuum", fail=True)
        cli("admin", "backup", str(backup))
        cli("--data-dir", str(backup), "up", "--local", fail=True)
        cli("admin", "verify-backup", str(backup))
        cli("admin", "restore", str(backup), fail=True)
        cli("--data-dir", str(restored), "admin", "restore", str(backup))
        assert cli("--data-dir", str(restored), "token").strip() == token
        assert json.loads(cli("--data-dir", str(restored), "admin", "check"))["verifiedBlobs"] == 3
        if lan:
            assert (restored / "ash-cloud-ca.crt").read_bytes() == original_ca
            assert (restored / "ca.key").read_bytes() == (data / "ca.key").read_bytes()
        cli("down")
        cli("admin", "vacuum")
        cli("status", fail=True)
        report = json.loads(cli("admin", "check"))
        assert report["ok"] and not report["pending"]
        assert report["schemaVersion"] == report["targetVersion"] == status["schemaVersion"]
        assert report["verifiedShareBodies"] == 1 and report["verifiedBlobs"] == 3
        cli(*start)
        assert cli("token").strip() == token
        assert not lan or ca.read_bytes() == original_ca
        rejected(sync_url, 304, headers=conditional)
        delta = json.loads(fetch(urllib.request.Request(sync_url + "?since=" + cursor, headers=headers)))
        assert not delta["more"] and delta["cursor"] == cursor
        assert all(delta[k] == delta["deleted"][k] == [] for k in catalog)
        if lan:
            assert json.loads(fetch(info))["origin"] == origin
            names = {r["id"]: r["label"] for r in json.loads(cli("admin", "devices"))}
            assert names == {device_id: "Laptop", second["deviceId"]: ""}
            cli("admin", "revoke", device_id)
            log = json.loads(cli("admin", "audit", "--device", device_id))
            assert [item["action"] for item in log["items"]] == ["device.revoke", "device.rename", "device.pair"]
            assert device not in json.dumps(log)
            rejected(record, 404, headers=master, method="DELETE")
            rejected(origin + "/v1/info", headers=auth)
            rejected(origin + "/v1/files", headers=auth)
            rejected(sync_url, headers=conditional)
            rejected(sync_url, 304, headers={**other_auth, "If-None-Match": revision})
            assert json.loads(fetch(urllib.request.Request(origin + "/v1/info", headers=other_auth)))["origin"] == origin
            assert json.loads(cli("admin", "status"))["usage"]["devices"] == 1
            print("Passed local admin isolation, rename and single-device revocation")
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
    parser.add_argument("--auto", action="store_true", help="Auto-select a LAN, optionally checking it against --lan")
    parser.add_argument("--discovery", action="store_true", help="Check multicast on an isolated host with UDP 48876 available")
    args = parser.parse_args()
    if args.discovery and not (args.lan or args.auto):
        parser.error("--discovery requires --lan or --auto")
    with tempfile.TemporaryDirectory(prefix="ash cloud ") as work:
        smoke(args.executable.resolve(), Path(work), args.lan, args.discovery, args.auto)
        if not (args.lan or args.auto):
            check_uninstall(args.executable.resolve(), Path(work))
