// Run on the Serve host. Only --audio creates a call. Resolve this node through
// Tailscale for this test process while retaining normal DNS-name TLS validation.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { request } from 'node:https';
import { createRequire } from 'node:module';
import { homedir } from 'node:os';
import { resolve } from 'node:path';
import { parseArgs } from 'node:util';

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: { audio: { type: 'boolean' } },
});
assert.ok(positionals.length <= 1, 'Expected at most one data directory');
const data = resolve(
  positionals[0] ??
    process.env.ASH_CLOUD_DATA ??
    resolve(process.env.XDG_DATA_HOME || resolve(homedir(), '.local/share'), 'ash-cloud'),
);
const { proxy, livekit } = JSON.parse(readFileSync(resolve(data, 'collaboration.json'), 'utf8'));
const self = JSON.parse(execFileSync('tailscale', ['status', '--json'])).Self;
const name = self.DNSName.replace(/\.$/, '');
const ip = self.TailscaleIPs.find((address) => !address.includes(':'));
assert.ok(ip && self.Online);
assert.equal(new URL(proxy.origin).hostname, name);
assert.equal(new URL(proxy.origin).protocol, 'https:');
assert.equal(new URL(livekit.serverUrl).hostname, name);
assert.equal(new URL(livekit.serverUrl).protocol, 'wss:');

function api(path, expected, token, body) {
  const url = new URL(path, proxy.origin);
  const headers = {};
  if (token) headers.authorization = 'Bearer ' + token;
  if (body) headers['content-type'] = 'application/json';
  return new Promise((accept, reject) => {
    const req = request(
      url,
      {
        agent: false,
        family: 4,
        servername: name,
        lookup: (_, options, done) => done(null, ip, 4),
        headers,
        method: body ? 'POST' : 'GET',
        timeout: 20000,
      },
      (response) => {
        const chunks = [];
        response.on('data', (c) => chunks.push(c));
        response.on('error', reject);
        response.on('end', () => {
          try {
            assert.equal(response.statusCode, expected, path + ' returned ' + response.statusCode);
            accept(expected === 200 ? JSON.parse(Buffer.concat(chunks)) : undefined);
          } catch (error) {
            reject(error);
          }
        });
      },
    );
    req.on('timeout', () => req.destroy(new Error('Timed out reaching ' + path)));
    req.on('error', reject);
    req.end(body && JSON.stringify(body));
  });
}

async function verifyAudio(tickets) {
  const ash = resolve(process.env.ASH_SOURCE ?? resolve(import.meta.dirname, '../../ash'));
  const { chromium } = createRequire(resolve(ash, 'package.json'))('playwright-core');
  const browser = await chromium.launch({
    executablePath: chromium.executablePath(),
    args: ['--host-resolver-rules=MAP ' + name + ' ' + ip, '--autoplay-policy=no-user-gesture-required'],
  });
  try {
    const page = await browser.newPage();
    await page.context().grantPermissions(['local-network-access'], { origin: 'http://127.0.0.1' });
    // A secure, in-memory page without any application scripts or microphone access.
    await page.route('http://127.0.0.1/', (route) =>
      route.fulfill({ contentType: 'text/html', body: '<title>Audio check</title>' }),
    );
    await page.goto('http://127.0.0.1/');
    await page.addScriptTag({ path: resolve(ash, 'node_modules/livekit-client/dist/livekit-client.umd.js') });
    const received = await page.evaluate(async (joins) => {
      const { Room, RoomEvent, Track } = window.LivekitClient;
      const rooms = [new Room(), new Room()];
      const audio = new AudioContext();
      let input;
      const silent = audio.createGain();
      silent.gain.value = 0;
      silent.connect(audio.destination);
      const meter = audio.createAnalyser();
      const samples = new Float32Array(meter.fftSize);
      rooms[1].on(RoomEvent.TrackSubscribed, (track) => {
        if (track.kind !== Track.Kind.Audio) return;
        const player = track.attach();
        player.muted = true;
        document.body.append(player);
        void player.play();
        input = audio.createMediaStreamSource(new MediaStream([track.mediaStreamTrack]));
        input.connect(meter);
        meter.connect(silent);
      });
      try {
        await audio.resume();
        await Promise.all(
          rooms.map((room, i) => room.connect(joins[i].serverUrl, joins[i].participantToken)),
        );
        const sink = audio.createMediaStreamDestination();
        const probe = audio.createOscillator();
        probe.connect(sink);
        probe.start();
        await rooms[0].localParticipant.publishTrack(sink.stream.getAudioTracks()[0], {
          source: Track.Source.Microphone,
          name: 'loopback-check',
        });
        for (let n = 0; n < 120; n++) {
          await new Promise((done) => setTimeout(done, 100));
          meter.getFloatTimeDomainData(samples);
          if (input && samples.some((v) => Math.abs(v) > 0.01)) return true;
        }
        return false;
      } finally {
        await Promise.all(rooms.map((room) => room.disconnect()));
        await audio.close();
      }
    }, tickets);
    assert.equal(received, true, 'No audio arrived at the second participant');
  } finally {
    await browser.close();
  }
}

await api('/v1/channels/read', 401);
await api('/v1/document-collaboration/rooms/open', 401);
await api('/v1/calls/read', 401);
for (const path of ['/', '/v1/info', '/v1/admin/status', '/v1/pair', '/v1/files']) await api(path, 404);
console.log('Verified Tailscale TLS, collaboration authentication and proxy isolation at', proxy.origin);
if (values.audio) {
  const bootstrap = readFileSync(resolve(data, 'collaboration.token'), 'utf8').trim();
  const owner = randomBytes(32).toString('hex');
  const guest = randomBytes(32).toString('hex');
  const call = await api('/v1/calls/create', 200, bootstrap, {
    operationId: 'create',
    ownerCredential: owner,
  });
  try {
    await api('/v1/calls/invite', 200, owner, {
      operationId: 'invite',
      revision: call.revision,
      memberCredential: guest,
      role: 'speaker',
    });
    const tickets = await Promise.all(
      [owner, guest].map(async (credential) => {
        const ticket = await api('/v1/calls/join', 200, credential, { deviceId: 'test' });
        assert.equal(ticket.serverUrl, livekit.serverUrl);
        return { serverUrl: ticket.serverUrl, participantToken: ticket.participantToken };
      }),
    );
    await verifyAudio(tickets);
    console.log('Verified two-client audio through', livekit.serverUrl);
  } finally {
    const latest = await api('/v1/calls/read', 200, owner);
    const ended = await api('/v1/calls/end', 200, owner, { operationId: 'end', revision: latest.revision });
    assert.equal(ended.mediaState.state, 'closed');
    console.log('Closed test call');
  }
}
