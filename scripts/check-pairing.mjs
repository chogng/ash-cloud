// Opt-in integration with the adjacent Ash checkout. No scanner input is stored.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';

const root = resolve(import.meta.dirname, '..');
const ash = resolve(process.env.ASH_SOURCE ?? resolve(root, '../ash'));
const fromAsh = createRequire(resolve(ash, 'package.json'));
const decode = fromAsh('jsqr');
const platform = existsSync(resolve(ash, 'src/ash/platform/cloud/common/cloud.ts')) ? 'cloud' : 'ashCloud';

async function loadSource(file) {
    const output = fromAsh('esbuild').buildSync({
        entryPoints: [resolve(ash, 'src/ash/platform', platform, file)],
        bundle: true, platform: 'node', format: 'esm', write: false,
    }).outputFiles[0];
    return import('data:text/javascript;base64,' + Buffer.from(output.contents).toString('base64'));
}

const { parsePairingInvite } = await loadSource(`common/${platform}.ts`);
const pairing = await loadSource('node/pairing.ts');
const pairAshCloud = pairing.pairCloud ?? pairing.pairAshCloud;

// Rasterize the actual Unicode CLI output, including the four-module quiet zone.
function scan(text) {
    const rows = text.split(/\r?\n/u).filter(row => /^[ ▄▀█]{30,}$/u.test(row));
    assert.ok(rows.length > 0);
    const scale = 8;
    const width = rows[0].length * scale;
    const height = rows.length * 2 * scale;
    const rgba = new Uint8ClampedArray(width * height * 4).fill(255);
    for (let y = 0; y < height; y++) {
        const line = rows[Math.floor(y / scale / 2)];
        const dark = Math.floor(y / scale) % 2 ? '▄█' : '▀█';
        for (let x = 0; x < width; x++) {
            const offset = 4 * (y * width + x);
            if (dark.includes(line[Math.floor(x / scale)])) rgba.fill(0, offset, offset + 3);
        }
    }
    const result = decode(rgba, width, height);
    assert.ok(result, 'QR decoding failed');
    const invite = parsePairingInvite(result.data);
    assert.ok(invite, 'Unexpected payload');
    assert.ok(text.includes('LAN      ' + invite.origin + '/'));
    const printed = /Pairing code: ([A-Z0-9-]+)/u.exec(text);
    assert.ok(printed && printed[1].replaceAll('-', '') === invite.code);
    return invite;
}

const exe = resolve(process.argv[2] ?? resolve(root, 'target/release/ash-cloud'));
const data = mkdtempSync(resolve(tmpdir(), 'ash-cloud-qr-'));
const env = { ...process.env };
delete env.ASH_CLOUD_BACKUP_DIR;
const cli = (...args) => execFileSync(exe, ['--data-dir', data, ...args], { env, encoding: 'utf8', timeout: 60000 });
try {
    const old = scan(cli('up', '--port', process.env.ASH_TEST_PORT ?? '31716', '--qr'));
    const current = scan(cli('pair', '--qr'));
    await assert.rejects(pairAshCloud(old.origin, old.code));
    const paired = await pairAshCloud(current.origin, current.code);
    assert.ok(paired.ca && paired.token && paired.token !== cli('token').trim());
    await assert.rejects(pairAshCloud(current.origin, current.code));
    const endpoint = 'http://127.0.0.1:' + new URL(current.origin).port + '/v1/admin/invite';
    const request = (token, method) => fetch(endpoint, {
        method, redirect: 'error', headers: { Authorization: 'Bearer ' + token },
    });
    const admin = cli('token').trim();
    assert.equal((await request(paired.token, 'POST')).status, 401);
    const { modules, ttl } = await (await request(admin, 'POST')).json();
    assert.equal(ttl, 300);
    const side = Math.sqrt(modules.length);
    const width = (side + 8) * 6;
    const pixels = new Uint8ClampedArray(width * width * 4).fill(255);
    for (let y = 0; y < side * 6; y++) {
        for (let x = 0; x < side * 6; x++) {
            if (modules[Math.floor(y / 6) * side + Math.floor(x / 6)] === '1') {
                const offset = ((y + 24) * width + 24 + x) * 4;
                pixels.fill(0, offset, offset + 3);
            }
        }
    }
    const web = parsePairingInvite(decode(pixels, width, width).data);
    assert.ok(web && web.origin === current.origin);
    assert.ok((await pairAshCloud(web.origin, web.code)).token);
    assert.equal((await (await request(admin, 'GET')).json()).pending, false);
    const device = cli('pair', '--account', 'studio', '--name', 'win');
    const code = /Device code: ([A-Z0-9-]+)/u.exec(device)[1].replaceAll('-', '');
    await assert.rejects(pairAshCloud(current.origin, code));
    assert.equal((await (await request(admin, 'GET')).json()).pending, true);
    console.log('Ash redeemed CLI and web QR codes. Replaced, reused and execution codes were rejected.');
} finally {
    if (existsSync(resolve(data, 'running.json'))) cli('down');
    rmSync(data, { recursive: true, force: true });
}
