#!/usr/bin/env python3
"""Simulate independent devices on this machine. The 'win' label never changes its real OS."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

from smoke import free_port_pair


def check(exe, root, lan=None, cargo=False):
    port = str(free_port_pair())
    env = {k: v for k, v in os.environ.items() if not k.startswith("ASH_")}

    def command(profile, *args):
        return [exe, "--data-dir", root / profile, "--port", port, *args]

    def run(profile, *args, code=0, stdin=None):
        result = subprocess.run(command(profile, *args), input=stdin, capture_output=True,
                                cwd=root, env=env, timeout=35)
        if result.returncode != code:
            raise AssertionError((profile, args[:2], result.returncode, result.stderr))
        return result

    def enroll(name, account="studio", alias=None):
        output = run("cloud", "pair", "--account", account, "--name", alias or name)
        invite = re.search(rb"Device code: ([A-Z0-9-]{23}) ", output.stdout)[1]
        run(name, "device", "connect", origin, stdin=invite + b"\n")
        info = directory(name)
        assert info["me"]["account"] == account and info["me"]["name"] == (alias or name)
        return info["me"]["id"]

    def directory(name):
        return json.loads(run(name, "device", "list").stdout)

    def ready(busy=False):
        for _ in range(60):
            if worker.poll() is not None:
                raise AssertionError(worker.stderr.read())
            peers = directory("mac")["peers"]
            if any(p["id"] == target and p["os"] and p["busy"] == busy for p in peers):
                return
            time.sleep(0.15)
        raise AssertionError("Runner status did not converge")

    def launch():
        return subprocess.Popen(command("win", "device", "serve", "--allow", "mac", "--timeout", "8"),
                                cwd=root, env={**env, "DEVICE_TEST_ORIGIN": "runner"},
                                stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    def jobs():
        return json.loads(run("mac", "device", "jobs", "win").stdout)

    def wait_for(path, process):
        for _ in range(120):
            if path.exists():
                return
            if process.poll() is not None:
                raise AssertionError(process.stderr.read())
            time.sleep(0.1)
        raise AssertionError("Timed out waiting for " + path.name)

    start = ["up", "--lan", lan] if lan else ["up"]
    worker = pending = None
    try:
        startup = run("cloud", *start)
        origin = re.search(rb"LAN +([^\s]+)", startup.stdout)[1].decode()
        controller = enroll("mac")
        target = enroll("win")
        enroll("other")
        enroll("outsider", "separate", "mac")
        assert not directory("outsider")["peers"]
        assert len(directory("mac")["peers"]) == 2
        run("mac", "device", "exec", "win", "--", "git", "version", code=1)
        worker = launch()
        ready()
        run("outsider", "device", "exec", target, "--", "git", "version", code=1)
        run("other", "device", "exec", target, "--", "git", "version", code=1)
        run("mac", "device", "exec", "win", "--os", "wrong", "--", "git", "version", code=1)
        actual_os = {"darwin": "macos", "win32": "windows", "linux": "linux"}[sys.platform]
        mismatch = "windows" if actual_os != "windows" else "macos"
        assert next(p for p in directory("mac")["peers"] if p["id"] == target)["os"] == actual_os
        run("mac", "device", "exec", "win", "--os", mismatch, "--", "git", "version", code=1)
        assert not jobs()
        arg = "literal & $test with spaces"
        program = "import sys; print(sys.argv[1]); print('test-err', file=sys.stderr); sys.exit(27)"
        output = run("mac", "device", "exec", "win", "--", sys.executable, "-c", program, arg, code=27)
        assert output.stdout.strip() == arg.encode() and b"test-err" in output.stderr

        repo = root / "project"
        repo.mkdir()
        (repo / ".gitignore").write_text(".env\n")
        (repo / ".env").write_text("ignored")
        (repo / "tracked").write_bytes(b"old")
        for args in [["init", "--quiet", "--template="], ["add", "."]]:
            subprocess.run(["git", *args], check=True, cwd=repo)
        (repo / "tracked").write_bytes(b"changed")
        data = os.urandom(1350000)
        (repo / "extra").write_bytes(data)
        script = ("from pathlib import Path; import sys; "
                  "assert Path('tracked').read_bytes() == b'changed' and not Path('.env').exists(); "
                  "sys.stdout.buffer.write(Path('extra').read_bytes())")
        output = run("mac", "device", "test", "win", "--repo", repo, "--include-untracked",
                     "--", sys.executable, "-c", script)
        assert output.stdout == data
        assert b"Sync: full," in output.stderr
        assert "bases" not in next(p for p in directory("other")["peers"] if p["id"] == target)
        print("Passed account isolation, authorization, argv, streams, exit codes and Git snapshot", flush=True)

        if cargo:
            crate = root / "crate"
            (crate / "src").mkdir(parents=True)
            (crate / "Cargo.toml").write_text('[package]\nname="cache_check"\nversion="0.1.0"\nedition="2021"\n')
            (crate / "src/lib.rs").write_text("#[test] fn smoke() { assert_eq!(1 + 1, 2); }\n")
            subprocess.run(["git", "init", "-q", "--template="], check=True, cwd=crate)

            def build(mode, fresh):
                result = run("mac", "device", "test", "win", "--repo", crate, "--include-untracked",
                             "--", "cargo", "test", "--offline", "--lib", "--target-dir", "target",
                             "--message-format=json")
                assert mode in result.stderr, result.stderr
                artifacts = [json.loads(line) for line in result.stdout.splitlines() if line.startswith(b"{")]
                assert [a["fresh"] for a in artifacts if a["reason"] == "compiler-artifact"] == [fresh], result.stdout
                assert b"1 passed" in result.stdout

            build(b"Sync: full,", False)
            build(b"Sync: unchanged, 0 bytes", True)
            (crate / "notes.txt").write_text("non-source edit")
            build(b"Sync: incremental,", True)
            (crate / "src/lib.rs").write_text("#[test] fn changed() { assert_eq!(2 + 2, 4); }\n")
            build(b"Sync: incremental,", False)
            assert not (crate / "target").exists()
            print("Passed real offline Cargo test, warm cache, non-source edit and source rebuild", flush=True)

        # Simulate closing the laptop even when it also hosts Cloud. The target
        # must finish offline, without a controller or an available relay.
        marker = root / "starts"
        finished = root / "finished"
        detached = ("import os,sys,time; from pathlib import Path; "
                    "assert os.getenv('DEVICE_TEST_ORIGIN') == 'runner'; "
                    "assert Path('tracked').read_bytes() == b'changed'; "
                    "print('before',flush=True); "
                    "open(sys.argv[1],'ab').write(b'1'); time.sleep(2); "
                    "sys.stderr.buffer.write('离线'.encode()); "
                    "sys.stdout.buffer.write(Path('extra').read_bytes()); "
                    "Path(sys.argv[2]).touch(); sys.exit(37)")
        pending = subprocess.Popen(command("mac", "device", "test", "win", "--os", actual_os, "--repo", repo,
                                           "--include-untracked", "--", sys.executable, "-c",
                                           detached, marker, finished), cwd=root, env=env,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        wait_for(marker, pending)
        assert pending.stdout.readline().strip() == b"before"
        pending.kill()
        pending.wait(timeout=10)
        record = jobs()[0]
        assert record["kind"] == "test" and record["outcome"] is None
        job_id = record["id"]
        run("other", "device", "resume", "win", job_id, code=1)
        run("outsider", "device", "jobs", target, code=1)
        run("other", "device", "cancel", "win", job_id, code=1)
        run("cloud", "down")
        wait_for(finished, worker)
        run("cloud", *start)
        ready()
        assert jobs()[0]["outcome"] == {"exit": 37}
        replay = run("mac", "device", "resume", "win", job_id, code=37)
        prefix = b"before" + os.linesep.encode()
        assert replay.stdout == prefix + data and "离线".encode() in replay.stderr
        tail = run("mac", "device", "resume", "win", job_id, "--from", str(len(prefix)), code=37)
        assert tail.stdout == data and marker.read_bytes() == b"1"
        assert run("mac", "device", "resume", "win", job_id, "--from", "99999999", code=1).stdout == b""
        print("Passed lost controller, offline completion, log replay, cursor, exit 37 and no replayed start", flush=True)

        # A surviving observer reconnects and reads only the missing suffix.
        stream = ("import time; print('first',flush=True); time.sleep(2); "
                  "print('last',flush=True)")
        pending = subprocess.Popen(command("mac", "device", "exec", "win", "--", sys.executable, "-c",
                                           stream), cwd=root, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        assert pending.stdout.readline().strip() == b"first"
        run("cloud", "down")
        run("cloud", *start)
        out, err = pending.communicate(timeout=30)
        assert pending.returncode == 0 and out.splitlines() == [b"last"], (out, err)
        assert b"Resuming job" in err

        slow = "import time; from pathlib import Path; time.sleep(4); Path('cancelled').touch()"
        cancel_id = run("mac", "device", "exec", "win", "--detach", "--", sys.executable, "-c", slow).stdout.decode().strip()
        assert jobs()[0]["id"] == cancel_id
        run("mac", "device", "cancel", "win", cancel_id)
        stopped = run("mac", "device", "resume", "win", cancel_id, code=1)
        assert b"Job cancelled" in stopped.stderr
        print("Passed automatic follow after relay restart, detach and cancellation", flush=True)

        delayed = "import time; from pathlib import Path; time.sleep(10); Path('timed-out').touch()"
        expired = run("mac", "device", "exec", "win", "--", sys.executable, "-c", delayed, code=1)
        assert b"Time limit exceeded" in expired.stderr
        ready()
        run("cloud", "down")
        run("cloud", *start)
        ready()
        run("mac", "device", "exec", "win", "--", "git", "version")
        slow = "import time; from pathlib import Path; time.sleep(4); Path('orphan').touch()"
        pending = subprocess.Popen(command("mac", "device", "exec", "win", "--", sys.executable, "-c", slow),
                                   cwd=root, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        ready(busy=True)
        run("mac", "device", "exec", "win", "--", "git", "version", code=1)
        run("cloud", "admin", "revoke", controller)
        assert pending.wait(timeout=8) != 0
        run("mac", "device", "list", code=1)
        run("mac", "device", "disconnect")
        assert enroll("mac") != controller
        assert worker.wait(timeout=10) != 0
        run("mac", "device", "exec", "win", "--", "git", "version", code=1)
        worker = launch()
        ready()
        assert jobs() == []
        run("mac", "device", "resume", "win", job_id, code=1)
        run("win", "device", "disconnect")
        assert worker.wait(timeout=10) != 0
        run("win", "device", "list", code=1)
        time.sleep(4)
        assert not (root / "orphan").exists()
        assert not (root / "timed-out").exists()
        assert not (root / "cancelled").exists()
        print("Passed timeout, reconnect, busy rejection, live revocation and device name reuse")
    finally:
        for child in (pending, worker):
            if child is not None and child.poll() is None:
                child.kill()
                child.wait(timeout=10)
        if (root / "cloud" / "running.json").exists():
            run("cloud", "down")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--lan")
    parser.add_argument("--cargo", action="store_true", help="Check real Cargo artifact reuse offline")
    options = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        check(options.binary.resolve(), Path(tmp), options.lan, options.cargo)
