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
        return json.load(response) if response.headers.get_content_type() == "application/json" else None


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


async def meeting(port, bootstrap):
    """Use live presence, real subscribe-only credentials and two separate microphone tracks."""
    from livekit import rtc

    def rpc(path, token, body, status=200):
        return request(port, path, token, body, status)

    alice, bob, guest, lease = (secrets.token_hex(32) for _ in range(4))
    space = rpc("channels/create", bootstrap, dict(credential=alice, name="Meeting", memberName="Alice"))
    space = rpc("channels/edit", alice, dict(spaceId=space["id"], revision=space["revision"],
                                            change=dict(type="create", name="Meeting")))
    for name, credential in [("Bob", bob), ("Guest", guest)]:
        space = rpc("channels/invite", alice, dict(credential=credential, params=dict(
            spaceId=space["id"], revision=space["revision"], name=name, role="editor")))
    ref = dict(spaceId=space["id"], channelId=space["channels"][0]["id"])
    keys = [rpc("channels/call", key, ref)["credential"] for key in (alice, bob, guest)]
    joins = [rpc("calls/join", key, dict(deviceId="desktop")) for key in keys]
    rooms = [rtc.Room() for _ in keys]
    recorder = rtc.Room()
    tracks = set()
    unexpected = set()

    @recorder.on("track_subscribed")
    def subscribed(track, publication, participant):
        if publication.source == rtc.TrackSource.SOURCE_MICROPHONE:
            tracks.add(participant.identity)
        else:
            unexpected.add(publication.sid)

    async def join(i):
        grant = joins[i]
        await rooms[i].connect(grant["serverUrl"], grant["participantToken"])
        source = rtc.AudioSource(48000, 1)
        track = rtc.LocalAudioTrack.create_audio_track("mic", source)
        await rooms[i].local_participant.publish_track(
            track, rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE))
        return source

    def control(i, body, status=200):
        return rpc("calls/meeting", keys[i], body, status)

    try:
        sources = [await join(i) for i in (0, 1)]
        screen = rtc.VideoSource(64, 64)
        share = rtc.LocalVideoTrack.create_video_track("screen", screen)
        await rooms[0].local_participant.publish_track(
            share, rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_SCREENSHARE))
        start = dict(type="start", lease=lease, operationId="start", title="Meeting")
        control(1, start, 403)
        first = control(0, start)["meetings"][0]
        assert first["state"] == "waiting" and first["pending"] == 1
        mid = first["id"]
        assert control(0, start)["meetings"][0]["id"] == mid
        control(0, dict(start, operationId="conflict"), 409)
        tick = dict(type="tick", lease=lease, meetingId=mid, generation="", connected=False, segments=[])
        assert control(0, tick)["ticket"] is None
        consent = dict(type="consent", meetingId=mid, accept=True)
        control(2, consent, 403)
        control(1, consent)
        assert control(0, dict(type="pause", meetingId=mid))["meetings"][0]["state"] == "paused"
        control(0, tick, 403)
        next_lease = secrets.token_hex(32)
        control(0, dict(type="resume", meetingId=mid, lease=next_lease))
        control(0, tick, 403)
        tick["lease"] = next_lease
        token = control(0, tick)
        grant = token["ticket"]
        payload = grant["token"].split(".")[1]
        claims = json.loads(base64.urlsafe_b64decode(payload + "=" * (-len(payload) % 4)))
        assert claims["sub"].startswith("meeting-")
        check_grants(dict(call=joins[0]["call"], participantId=claims["sub"], participantToken=grant["token"]), set())
        await recorder.connect(grant["serverUrl"], grant["token"], rtc.RoomOptions(auto_subscribe=False))
        await asyncio.sleep(0.2)
        assert not tracks
        tick.update(generation=token["generation"], connected=True)
        control(1, tick, 403)
        recording = control(0, tick)
        assert recording["recording"] and len(recording["publishers"]) == 2
        samples = array.array("h", [int(5000 * math.sin(i * math.pi / 24)) for i in range(480)])
        for _ in range(100):
            screen.capture_frame(rtc.VideoFrame(64, 64, rtc.VideoBufferType.RGBA, bytes(64 * 64 * 4)))
            for source in sources:
                await source.capture_frame(rtc.AudioFrame(samples.tobytes(), 48000, 1, 480))
            if len(tracks) == 2:
                break
            await asyncio.sleep(0.02)
        assert tracks == {j["participantId"] for j in joins[:2]}, tracks
        assert not unexpected
        track_ids = {who: sid for sid, who in recording["publishers"].items()}
        tick["segments"] = [dict(nonce=str(i), participantId=j["participantId"],
                                 trackId=track_ids.get(j["participantId"], "unknown"),
                                 startMs=0, endMs=1, text="test") for i, j in enumerate(joins)]
        tick["segments"].append(dict(tick["segments"][0], nonce="wrong-track",
                                     trackId=track_ids[joins[1]["participantId"]]))
        control(0, tick)
        control(0, tick)
        read = dict(type="read", meetingId=mid, after=0)
        segments = control(1, read)["segments"]
        assert [s["speaker"] for s in segments] == ["Alice", "Bob"]
        assert control(1, dict(read, after=segments[0]["sequence"]))["segments"] == segments[1:]
        assert not control(2, read)["segments"]
        first_seq, second_seq = [s["sequence"] for s in segments]
        minutes = dict(**ref, meetingId=mid, operationId="minutes-1", expectedVersion=0,
                       fromSequence=first_seq, throughSequence=second_seq, items=[
                           dict(kind="summary", text="Discussed priorities", sources=[first_seq, second_seq]),
                           dict(kind="decision", text="Release on Friday", sources=[first_seq]),
                           dict(kind="action", text="Bob will verify the release", sources=[second_seq])])
        rpc("channels/meeting-minutes", alice, minutes, 409)
        sources.append(await join(2))
        tick["segments"][0]["nonce"] = "stale"
        blocked = control(0, tick)
        assert not blocked["recording"] and blocked["ticket"] is None
        assert control(0, read)["segments"] == segments
        control(1, dict(consent, accept=False))
        for _ in range(100):
            current = request(port, "calls/read", keys[0])
            if current["mediaState"]["state"] == "ready":
                break
            await asyncio.sleep(0.1)
        assert current["mediaEpoch"] > joins[0]["call"]["mediaEpoch"]
        control(0, tick, 403)
        history = dict(**ref, meetingId=mid, after=0, before=0, includeMinutes=True)
        rpc("channels/meetings", guest, history, 403)
        assert rpc("channels/meetings", alice, history)["gaps"][-1]["endMs"] == 0
        # Resume in the rotated room. Its fresh recorder must close the gap in this meeting.
        await asyncio.gather(*(room.disconnect() for room in [*rooms, recorder]))
        rooms = [rtc.Room() for _ in keys]
        joins = [rpc("calls/join", key, dict(deviceId="desktop")) for key in keys]
        sources = [await join(i) for i in range(3)]
        for i in (1, 2):
            control(i, consent)
        resumed_lease = secrets.token_hex(32)
        control(0, dict(type="resume", meetingId=mid, lease=resumed_lease))
        resumed = dict(tick, generation="", connected=False, lease=resumed_lease, segments=[])
        token = control(0, resumed)
        recorder = rtc.Room()
        await recorder.connect(token["ticket"]["serverUrl"], token["ticket"]["token"],
                               rtc.RoomOptions(auto_subscribe=False))
        resumed.update(generation=token["generation"], connected=True)
        assert control(0, resumed)["recording"]
        continued = rpc("channels/meetings", alice, history)
        assert continued["gaps"][-1]["endMs"] > continued["gaps"][-1]["startMs"]
        assert continued["meetings"][0]["state"] == "recording"
        # An abrupt host exit stops heartbeats. Other participants keep their media room.
        await asyncio.gather(rooms[0].disconnect(), recorder.disconnect())
        for _ in range(80):
            await asyncio.sleep(0.25)
            paused = rpc("channels/meetings", bob, history)
            if len(paused["gaps"]) == 2:
                break
        assert paused["meetings"][0]["state"] == "paused" and paused["gaps"][-1]["endMs"] == 0
        assert joins[2]["participantId"] in rooms[1].remote_participants
        assert joins[1]["participantId"] in rooms[2].remote_participants
        current = request(port, "calls/read", keys[1])
        assert current["mediaEpoch"] == joins[1]["call"]["mediaEpoch"] and current["mediaState"]["state"] == "ready"
        control(0, dict(type="stop", meetingId=mid))
        original = rpc("channels/meetings", alice, history)
        assert original["gaps"] and original["gaps"][0]["endMs"] >= original["gaps"][0]["startMs"]
        rpc("channels/meeting-minutes", bob, minutes, 403)
        rpc("channels/meeting-minutes", guest, minutes, 403)
        invalid = dict(minutes, items=[dict(kind="summary", text="Wrong", sources=[second_seq + 1])])
        rpc("channels/meeting-minutes", alice, invalid, 400)
        saved = rpc("channels/meeting-minutes", alice, minutes)
        assert saved["version"] == 1 and saved["items"] == minutes["items"]
        assert rpc("channels/meeting-minutes", alice, minutes) == saved
        rpc("channels/meeting-minutes", alice, dict(minutes, operationId="stale"), 409)
        assert rpc("channels/meetings", bob, history)["minutes"] == saved
        # One shared claim, one private execution ID. Arrival order and retries cannot steal it.
        path = "channels/meeting-assignment"
        detailed = dict(history, includeAssignments=True)
        actor = joins[1]["member"]["id"]
        assert rpc("channels/meetings", bob, detailed)["readerId"] == actor
        claim = dict(**ref, meetingId=mid, version=1, itemIndex=2, memberId=actor,
                     change="claim", claimId=secrets.token_hex(16), operationId=secrets.token_hex(16))
        rpc(path, alice, claim, 403)
        rpc(path, bob, dict(claim, itemIndex=0), 400)
        rpc(path, bob, dict(claim, threadId="never-shared"), 400)
        claimed = rpc(path, bob, claim)
        assert rpc(path, bob, claim) == claimed
        rpc(path, alice, dict(claim, memberId=joins[0]["member"]["id"], claimId=secrets.token_hex(16)), 409)
        assert not rpc(path, bob, dict(claim, change="release"))["assignments"]
        rpc(path, bob, claim, 409)
        claim["claimId"] = secrets.token_hex(16)
        rpc(path, bob, claim)
        start_run = dict(claim, change="start", operationId=secrets.token_hex(16))
        started = rpc(path, bob, start_run)
        assert started["assignments"][0]["started"] and rpc(path, bob, start_run) == started
        rpc(path, bob, dict(start_run, operationId=secrets.token_hex(16)), 409)
        rpc(path, bob, dict(claim, change="release"), 409)
        public = rpc("channels/meetings", alice, detailed)
        assert public["assignments"] == started["assignments"] and start_run["operationId"] not in json.dumps(public)
        assert "assignments" not in rpc("channels/meetings", alice, history)
        partial = dict(minutes, expectedVersion=1, operationId="retry", throughSequence=first_seq,
                       items=[dict(kind="summary", text="Release", sources=[first_seq])])
        version_two = rpc("channels/meeting-minutes", alice, partial)
        rpc(path, bob, start_run, 409)
        assert not rpc("channels/meetings", bob, detailed)["assignments"]
        assert version_two["version"] == 2 and version_two["throughSequence"] == first_seq
        assert rpc("channels/meetings", bob, history)["minutes"] == version_two
        assert "minutes" not in rpc("channels/meetings", bob, dict(history, includeMinutes=False))
        assert rpc("channels/meetings", bob, history)["segments"] == segments
        assert rpc("channels/meetings", guest, history)["minutes"] == version_two
        assert rpc("channels/meetings", alice, dict(history, meetingId=None))["meetings"][0]["state"] == "ended"
        # The owner can start a fresh meeting in the same uninterrupted call.
        rooms[0] = rtc.Room()
        joins[0] = rpc("calls/join", keys[0], dict(deviceId="desktop"))
        sources.append(await join(0))
        another = control(0, dict(start, operationId="same-room", lease=secrets.token_hex(32)))["meetings"][0]
        assert another["id"] != mid and another["pending"] == 2
        fresh = dict(history, meetingId=another["id"])
        empty = rpc("channels/meetings", alice, fresh)
        assert not empty["segments"] and not empty["gaps"] and "minutes" not in empty
        rpc("channels/meetings", bob, fresh, 403)
        control(0, dict(type="stop", meetingId=mid), 409)
        control(0, dict(type="stop", meetingId=another["id"]))
        assert rpc("channels/meetings", alice, history)["minutes"] == version_two
        current = request(port, "calls/read", keys[0])
        assert current["mediaEpoch"] == joins[1]["call"]["mediaEpoch"]
        # Ending and reopening the channel retains the call ID but must not reuse the transcript.
        closed = rpc("calls/end", keys[0], dict(operationId="end-meeting", revision=current["revision"]))
        assert closed["mediaState"]["state"] == "closed"
        assert rpc("channels/meetings", alice, history)["segments"] == segments
        assert request(port, "calls/read", keys[0])["mediaState"]["state"] == "closed"
        await rooms[0].disconnect()
        rooms[0] = rtc.Room()
        keys[0] = rpc("channels/call", alice, ref)["credential"]
        joins[0] = rpc("calls/join", keys[0], dict(deviceId="desktop"))
        sources.append(await join(0))
        second = control(0, dict(start, operationId="second"))["meetings"][0]
        assert second["id"] != mid and not control(0, dict(read, meetingId=second["id"]))["segments"]
        control(0, dict(type="stop", meetingId=mid), 409)
        rpc("calls/end", keys[0], dict(operationId="end-second", revision=joins[0]["call"]["revision"]))
        listed = rpc("channels/meetings", alice, dict(history, meetingId=None))["meetings"]
        other = dict(history, meetingId=second["id"])
        assert "minutes" not in rpc("channels/meetings", alice, other)
        rpc("channels/meeting-minutes", alice, dict(minutes, meetingId=second["id"]), 400)
        assert [(m["id"], m["state"]) for m in listed] == [
            (second["id"], "ended"), (another["id"], "ended"), (mid, "ended")]
        # Reordering an identical action must not unlock it for another run.
        reordered = dict(minutes, expectedVersion=2, operationId="reorder", items=list(reversed(minutes["items"])))
        rpc("channels/meeting-minutes", alice, reordered)
        moved = rpc("channels/meetings", bob, detailed)["assignments"]
        assert moved == [dict(started["assignments"][0], version=3, itemIndex=0)]
        rpc(path, bob, dict(start_run, version=3, itemIndex=0, operationId=secrets.token_hex(16)), 409)
        space = rpc("channels/edit", alice, dict(spaceId=space["id"], revision=space["revision"],
            change=dict(type="setRole", memberId=actor, role="viewer")))
        assert rpc("channels/meetings", bob, detailed)["assignments"] == moved
        rpc(path, bob, dict(start_run, version=3, itemIndex=0), 403)
        rpc("channels/edit", alice, dict(spaceId=space["id"], revision=space["revision"],
            change=dict(type="removeMember", memberId=joins[1]["member"]["id"])))
        rpc("channels/meetings", bob, history, 403)
        rpc(path, bob, start_run, 403)
        print("Passed exclusive action claims, execution replay, private IDs and revocation")
        print("Passed meeting consent, room rotation, host exit, consecutive meetings, history and versioned citations")
    finally:
        await asyncio.gather(*(room.disconnect() for room in [*rooms, recorder]))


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
        master = (data / "admin.token").read_text().strip()
        console = "admin/collaboration/"
        assert request(cloud, console + "media", master)["state"] == "stopped"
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
        calls = request(cloud, console + "calls?filter=open", master)
        assert calls["metrics"]["devices"] >= 2
        row = calls["items"][0]
        assert row["members"] == 2 and row["devices"] == 2 and row["online"] == 0
        assert all(value not in json.dumps(calls) for value in (owner, bob, room["mediaRoom"], "desktop", "laptop"))
        request(cloud, console + "manage", master, {"action": "restart"}, 503)
        request(cloud, console + "manage", master, {
            "action": "end", "number": row["number"], "credential": bob,
            "params": {"operationId": "denied", "revision": row["revision"]}}, 403)
        assert request(cloud, console + "media", master)["state"] == "online"
        for participant in (first, second):
            check_grants(participant, {"microphone", "screen_share"})
        if args.audio:
            asyncio.run(audio(first, second))
            print("Passed two-client audio delivery")
            asyncio.run(meeting(cloud, bootstrap))
            history = request(cloud, console + "meetings?filter=ended", master)
            assert history["metrics"]["minutes"] >= 1
            assert any(row["versions"] >= 3 and row["claims"] == 1 for row in history["items"])
            assert all(value not in json.dumps(history) for value in ("Alice", "Bob", "Release on Friday", "lease_hash"))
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
        request(cloud, console + "manage", master, {"action": "start"}, 204)
        request(cloud, console + "manage", master, {"action": "restart"}, 204)
        request(cloud, console + "manage", master, {"action": "mode", "always": True, "previous": False}, 204)
        assert json.loads(settings.read_text())["livekit"]["mode"] == "always"
        assert request(cloud, console + "media", master)["mode"] == "always"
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
        request(cloud, console + "manage", master, {"action": "restart"}, 400)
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
