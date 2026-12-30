#!/usr/bin/env python3
"""Exercise real LiveKit on loopback. All databases, keys and ports are disposable."""
import argparse
import array
import asyncio
import base64
import json
import math
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

from smoke import free_port_pair


def port(kind=socket.SOCK_STREAM):
    with socket.socket(type=kind) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def listening(number):
    with socket.socket() as sock:
        sock.settimeout(0.25)
        return sock.connect_ex(("127.0.0.1", number)) == 0


def wait_for(process, number):
    for _ in range(200):
        assert process.poll() is None
        if listening(number):
            return
        time.sleep(0.05)
    raise TimeoutError("Test service did not start")


def request(number, path, key, body=None, expected=200):
    req = urllib.request.Request(
        f"http://127.0.0.1:{number}/v1/{path}",
        json.dumps(body).encode() if body is not None else None,
        {"Authorization": f"Bearer {key}", "Content-Type": "application/json"},
    )
    try:
        response = urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=20)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        assert response.status == expected, (path, response.status)
        return json.load(response)


def check_grants(join, sources):
    # Inspect the wire format of our own test tickets. LiveKit validates them on join.
    payload = join["participantToken"].split(".")[1]
    claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
    assert claims["sub"] == join["participantId"]
    video = claims["video"]
    assert video["room"] == join["call"]["mediaRoom"]
    assert video["roomJoin"] is True and video["canSubscribe"] is True
    # An omitted grant can inherit a permissive SDK default.
    assert video["canPublish"] is bool(sources)
    assert set(video.get("canPublishSources", [])) == sources
    assert video["canPublishData"] is False
    assert video["canUpdateOwnMetadata"] is False


async def audio(first, second):
    from livekit import rtc

    sender, receiver = rtc.Room(), rtc.Room()
    heard = asyncio.Event()
    tasks = []

    async def receive(track):
        async for frame in rtc.AudioStream(track):
            if max(frame.frame.data) > 100:
                heard.set()
                return

    @receiver.on("track_subscribed")
    def subscribed(track, *_):
        tasks.append(asyncio.create_task(receive(track)))

    try:
        for room, join in [(sender, first), (receiver, second)]:
            await asyncio.wait_for(room.connect(join["serverUrl"], join["participantToken"]), 15)
        source = rtc.AudioSource(48000, 1)
        track = rtc.LocalAudioTrack.create_audio_track("probe", source)
        options = rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE)
        await sender.local_participant.publish_track(track, options)
        samples = array.array("h", [int(5000 * math.sin(i * math.pi / 24)) for i in range(480)])
        for _ in range(500):
            await source.capture_frame(rtc.AudioFrame(samples.tobytes(), 48000, 1, 480))
            if heard.is_set():
                break
        assert heard.is_set(), "No audio received"
    finally:
        await asyncio.gather(sender.disconnect(), receiver.disconnect())
        for task in tasks:
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)


def smoke(args, root):
    cloud, api, udp = free_port_pair(), port(), port(socket.SOCK_DGRAM)
    bootstrap, secret, alice, bob = (secrets.token_hex(32) for _ in range(4))
    config = root / "livekit.yaml"
    config.write_text(
        f"port: {api}\nbind_addresses: [127.0.0.1]\nrtc:\n  udp_port: {udp}\n"
        "  tcp_port: 0\n  node_ip: 127.0.0.1\n  use_external_ip: false\n"
        f"keys:\n  test: {secret}\nlogging:\n  level: error\n"
    )
    data = root / "cloud"
    env = {k: v for k, v in os.environ.items() if not k.startswith(("ASH_", "LIVEKIT_"))}
    env.update(ASH_COLLABORATION_BEARER_TOKEN=bootstrap)

    def cli(*cmd):
        return subprocess.check_output(
            [args.cloud, "--data-dir", data, "--port", str(cloud), *cmd], env=env, timeout=50
        )

    if args.legacy:
        old = root / "legacy.sqlite3"
        legacy = subprocess.Popen([args.legacy, f"127.0.0.1:{cloud}", old], env=env)
        try:
            wait_for(legacy, cloud)
            space = request(cloud, "channels/create", bootstrap,
                            {"name": "Imported space", "memberName": "Alice", "credential": alice})
        finally:
            legacy.terminate()
            legacy.wait(timeout=10)
        cli("admin", "import-collaboration", old)

    env.update(ASH_LIVEKIT_API_URL=f"http://127.0.0.1:{api}", ASH_LIVEKIT_API_KEY="test",
               ASH_LIVEKIT_SERVER_URL=f"ws://127.0.0.1:{api}", ASH_LIVEKIT_API_SECRET=secret,
               ASH_LIVEKIT_SERVER_PATH=str(args.livekit.resolve()), ASH_LIVEKIT_CONFIG=str(config))
    owner = secrets.token_hex(32)
    create = {"operationId": "create", "ownerCredential": owner}
    try:
        cli("up", "--local")
        if args.legacy:
            assert request(cloud, "channels/read", alice)["id"] == space["id"]
            print("Passed import from standalone collaboration host")
        assert json.loads(cli("admin", "status"))["collaboration"]["media"] == "onDemand"
        request(cloud, "calls/create", bob, create, 403)
        assert not listening(api)
        room = request(cloud, "calls/create", bootstrap, create)
        assert listening(api) and room["mediaState"]["state"] == "ready"
        assert request(cloud, "calls/create", bootstrap, create) == room
        invited = request(cloud, "calls/invite", owner, {
            "operationId": "invite", "revision": room["revision"], "memberCredential": bob, "role": "speaker"
        })
        first = request(cloud, "calls/join", owner, {"deviceId": "desktop"})
        second = request(cloud, "calls/join", bob, {"deviceId": "laptop"})
        assert second["participantToken"] and second["microphone"]
        for participant in (first, second):
            check_grants(participant, {"microphone", "screen_share"})
        if args.audio:
            asyncio.run(audio(first, second))
            print("Passed two-client audio delivery")
        changed = request(cloud, "calls/role", owner, {
            "operationId": "role", "revision": invited["revision"],
            "memberId": second["member"]["id"], "role": "listener"
        })
        assert changed["mediaRoom"] != room["mediaRoom"]
        listener = request(cloud, "calls/join", bob, {"deviceId": "laptop"})
        assert not listener["microphone"]
        check_grants(listener, set())
        ended = request(cloud, "calls/end", owner, {"operationId": "end", "revision": changed["revision"]})
        assert ended["mediaState"]["state"] == "closed"
    finally:
        if (data / "running.json").exists():
            cli("down")
    assert not listening(api)
    print("Passed lazy launch, role change, room retirement and child shutdown")

    # A migrated host has only the local deployment files on subsequent starts.
    # Use the same executable but resolve both private files from the data dir.
    settings = data / "collaboration.json"
    (data / "api.secret").write_text(secret + "\n")
    (data / "livekit.yaml").write_bytes(config.read_bytes())
    settings.write_text(json.dumps({
        "livekit": {
            "serverUrl": env["ASH_LIVEKIT_SERVER_URL"],
            "apiUrl": env["ASH_LIVEKIT_API_URL"],
            "apiKey": "test",
            "secretFile": "api.secret",
            "serverPath": str(args.livekit.resolve()),
            "config": "livekit.yaml",
        }
    }))
    saved_env = env
    env = {k: v for k, v in env.items() if not k.startswith("ASH_")}
    try:
        cli("up", "--local")
        state = json.loads(cli("admin", "status"))["collaboration"]
        assert state["media"] == "onDemand" and state["mediaRunning"] is False
        assert not listening(api)
        owner = secrets.token_hex(32)
        room = request(cloud, "calls/create", bootstrap,
                       {"operationId": "file-create", "ownerCredential": owner})
        assert room["mediaState"]["state"] == "ready" and listening(api)
        assert json.loads(cli("admin", "status"))["collaboration"]["mediaRunning"] is True
        request(cloud, "calls/end", owner, {"operationId": "end", "revision": room["revision"]})
    finally:
        if (data / "running.json").exists():
            cli("down")
    assert not listening(api)
    print("Passed managed LiveKit startup from persisted host settings and credentials")

    # The supervisor must launch without any calls, leave an occupied port alone,
    # and recover once the temporary listener releases it.
    persisted = json.loads(settings.read_text())
    persisted["livekit"]["mode"] = "always"
    settings.write_text(json.dumps(persisted))

    def wait_for_media():
        for _ in range(80):
            if listening(api) and json.loads(cli("admin", "status"))["collaboration"]["mediaRunning"]:
                return
            time.sleep(0.1)
        raise TimeoutError("Managed LiveKit did not become ready")

    try:
        with socket.socket() as other:
            other.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            other.bind(("127.0.0.1", api))
            other.listen()
            cli("up", "--local")
            state = json.loads(cli("admin", "status"))["collaboration"]
            assert state["media"] == "always" and state["mediaRunning"] is False
        wait_for_media()
        cli("down")
        assert not listening(api)
        cli("up", "--local")
        assert json.loads(cli("admin", "status"))["collaboration"]["mediaRunning"] is True
        if os.name == "posix":
            pid = json.loads((data / "running.json").read_text())["pid"]

            def livekit_child():
                # The disposable local server owns only its managed LiveKit process.
                child = int(subprocess.check_output(["pgrep", "-P", str(pid)]))
                name = subprocess.check_output(["ps", "-p", str(child), "-o", "comm="], text=True)
                assert Path(name.strip()).name == args.livekit.name
                return child

            first_child = livekit_child()
            # Simulate a crash, not LiveKit's potentially long graceful drain.
            # Wait for the old PID to be reaped even if the port is reused quickly.
            os.kill(first_child, signal.SIGKILL)
            for _ in range(100):
                try:
                    os.kill(first_child, 0)
                except ProcessLookupError:
                    break
                time.sleep(0.05)
            else:
                raise TimeoutError("Cloud did not reap its exited LiveKit child")
            wait_for_media()
            assert livekit_child() != first_child
    finally:
        if (data / "running.json").exists():
            cli("down")
        env = saved_env
        settings.unlink()
    assert not listening(api)
    print("Passed always-on startup, occupied port recovery, supervision and shutdown")

    # Simulate an outage during creation. Only the background recovery worker can
    # complete it after restart, since watch reads without reconciling the room.
    del env["ASH_LIVEKIT_SERVER_PATH"], env["ASH_LIVEKIT_CONFIG"]
    owner = secrets.token_hex(32)
    try:
        cli("up", "--local")
        assert json.loads(cli("admin", "status"))["collaboration"]["media"] == "external"
        request(cloud, "calls/create", bootstrap,
                {"operationId": "pending", "ownerCredential": owner}, 503)
        assert not listening(api)
    finally:
        if (data / "running.json").exists():
            cli("down")

    external = subprocess.Popen([args.livekit, "--config", config], stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, env={k: v for k, v in env.items()
                                                               if not k.startswith("ASH_")})
    try:
        wait_for(external, api)
        try:
            cli("up", "--local")
            for _ in range(60):
                recovered = request(cloud, "calls/watch?afterRevision=0", owner)
                if recovered["mediaState"]["state"] == "ready":
                    break
                time.sleep(0.1)
            else:
                raise TimeoutError("Pending media did not recover")
            request(cloud, "calls/end", owner, {"operationId": "end", "revision": recovered["revision"]})
            if not args.legacy:
                space = request(cloud, "channels/create", bootstrap,
                                {"name": "Test", "memberName": "Alice", "credential": alice})
            updated = request(cloud, "channels/edit", alice, {
                "spaceId": space["id"], "revision": space["revision"],
                "change": {"type": "create", "name": "Voice"}
            })
            access = request(cloud, "channels/call", alice, {
                "spaceId": space["id"], "channelId": updated["channels"][0]["id"]
            })
            joined = request(cloud, "calls/join", access["credential"], {"deviceId": "desktop"})
            assert joined["microphone"] and joined["call"]["id"] == access["resourceId"]
        finally:
            if (data / "running.json").exists():
                cli("down")
        assert external.poll() is None and listening(api)
        print("Passed external service isolation, recovery across restart and channel call")
    finally:
        external.terminate()
        external.wait(timeout=10)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("cloud", type=Path)
    parser.add_argument("livekit", type=Path)
    parser.add_argument("--legacy", type=Path)
    parser.add_argument("--audio", action="store_true", help="Requires the LiveKit Python RTC client")
    with tempfile.TemporaryDirectory(prefix="ash-collaboration-") as work:
        smoke(parser.parse_args(), Path(work))
