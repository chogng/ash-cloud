// Exercise real Ash settings, sessions IPC, the desktop bridge, WSS and Ash
// process execution. Only native dialogs and the OS key store are test doubles.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';

const root = resolve(import.meta.dirname, '..');
const ash = resolve(process.env.ASH_SOURCE ?? resolve(root, '../ash'));
const binary = resolve(process.argv[2] || 'target/debug/ash-cloud');
const require = createRequire(resolve(ash, 'package.json'));
function load(name) {
    const source = require('esbuild').buildSync({
        entryPoints: [resolve(ash, 'src/ash', name + '.ts')], platform: 'node',
        format: 'cjs', bundle: true, write: false, loader: { '.css': 'empty' },
    });
    const m = { exports: {} };
    Function('module', 'require', source.outputFiles[0].text)(m, require);
    return m.exports;
}
const { CloudDeviceProcess } = load('platform/cloud/node/cloudDeviceProcess');
const { AppServerAppToolsHost } = load('sessions/services/appTools/browser/appServerAppToolsHost');
const { resolveTestTarget } = load('platform/cloud/node/cloudTest');
const { CloudDeviceService } = load('platform/cloud/electron-main/cloudDeviceService');
const { CloudChannel } = load('platform/cloud/electron-main/cloudChannel');
const { DeviceSettings } = load('sessions/contrib/cloud/electron-browser/deviceSettings');
const { commandArguments } = load('sessions/contrib/cloud/electron-browser/deviceActions');
assert.deepEqual(commandArguments('git "space here" C:\\work ""'), ['git', 'space here', 'C:\\work', '']);
assert.deepEqual(commandArguments('git "unfinished'), []);
async function freePortPair() {
    const listen = (server, port) => new Promise((done, fail) => {
        server.once('error', fail);
        server.listen(port, '127.0.0.1', done);
    });
    for (let port = 30584; port < 30900; port += 2) {
        const first = createServer(), second = createServer();
        try {
            await listen(first, port);
            await listen(second, port + 1);
            return String(port);
        } catch (e) {
            if (e.code !== 'EADDRINUSE') throw e;
        } finally {
            if (first.listening) first.close();
            if (second.listening) second.close();
        }
    }
    throw new Error('No free port pair');
}
const port = await freePortPair();
const tmp = mkdtempSync(resolve(tmpdir(), 'ash-desktop-cloud-'));
// Keep the controller's object ID index inside the simulation as well.
process.env.XDG_DATA_HOME = tmp;
if (process.platform === 'win32') process.env.LOCALAPPDATA = tmp;
// Keep the live server data and credentials outside the simulated checkout.
const project = resolve(tmp, 'project');
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('ASH_')));
const service = (...args) => execFileSync(binary, ['--port', port, '--data-dir', resolve(tmp, 'server'), ...args], { cwd: tmp, env, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
const start = () => service('up', ...(process.argv[3] ? ['--lan', process.argv[3]] : []));
const profiles = new Set();
const tickets = new Set();
function cleanup() {
    for (const p of profiles) p.close();
    for (const path of tickets) rmSync(path, { force: true });
    try { if (existsSync(resolve(tmp, 'server/running.json'))) service('down'); }
    finally { rmSync(tmp, { recursive: true, force: true }); }
}
for (const signal of ['SIGINT', 'SIGTERM']) process.once(signal, () => {
    cleanup();
    process.exit(1);
});
async function until(check, label) {
    for (let i = 0; i < 90; i++) {
        if (await check()) return;
        await sleep(170);
    }
    throw new Error('Timed out waiting for ' + label);
}

function profile(origin) {
    const entries = {}, secrets = new Map();
    const storage = {
        getItems: async () => ({ entries }),
        updateItems: async (_, key, item) => { if (item) entries[key] = item; else delete entries[key]; },
    };
    const encryption = {
        isEncryptionAvailable: async () => true,
        getKeyStorageProvider: async () => 'keychain_access',
        encrypt: async text => { const key = String(secrets.size); secrets.set(key, text); return key; },
        decrypt: async key => secrets.get(key),
    };
    const helper = new CloudDeviceProcess(() => binary);
    const dialogs = {
        allow: async peer => { prompts++; assert.equal(peer.name, counterpart); return allow; },
        project: async () => { pickers++; return project; },
        confirm: async () => ({ confirmed: true }),
    };
    let instance, channel, settings, code, counterpart, prompts = 0, pickers = 0, allow = false;
    const client = req => channel.call('sessions', 'device', req);
    const field = id => settings.fields.find(field => field.id === id);
    async function click(id) {
        const entry = field(id);
        assert.ok(entry?.enabled, id + ' unavailable');
        await entry.run();
        if (field('deviceError')?.text) throw new Error(field('deviceError').text);
    }
    function close() { settings?.dispose(); instance?.dispose(); }
    async function open() {
        close();
        instance = new CloudDeviceService(helper, dialogs, encryption, storage, false);
        channel = new CloudChannel({}, context => context === 'sessions', instance);
        settings = new DeviceSettings({ device: client }, { origin }, dialogs);
        await instance.restore();
        await assert.rejects(channel.call('extension', 'device', { op: 'status' }));
        await client({ op: 'status' }).then(state => { assert.ok(!JSON.stringify(state ?? {}).includes('token')); });
        await settings.refresh();
    }
    const profile = { open, close, client, field, click, pickers: () => pickers, prompts: () => prompts,
        approve: () => { allow = true; },
        async pair(name) {
            counterpart = name === 'sender' ? 'receiver' : 'sender';
            await open();
            code = service('pair', '--account', 'lab', '--name', name).match(/Device code: ([A-Z0-9-]{23}) /u)[1];
            const schema = load('platform/cloud/common/cloud');
            assert.ok(schema.isPairingOrigin(schema.parseCloudServerOrigin(origin)), 'Unexpected test origin ' + origin);
            assert.ok(schema.pairingCode(code), 'Invalid test code');
            field('deviceCode').onEdit(code);
            await click('deviceConnect');
            assert.equal((await client({ op: 'status' })).directory.me.name, name);
            assert.deepEqual(Object.keys(entries), ['ashCloud.execution.v2']);
            assert.equal(entries['ashCloud.execution.v2'].value, '0');
        },
        async run(line, test) {
            field('deviceLine').setValue(line);
            await click(test ? 'deviceTest' : 'deviceExec');
            return field('deviceJobs').rows[0].id;
        },
    };
    profiles.add(profile);
    return profile;
}
// Provide the same host request as the Rust model-service test, through the
// actual app/request registration. No API key, installed app or cloud profile.
async function agentTest(source, target, platform, id, ready) {
    let handler;
    const disposable = { [Symbol.dispose]() {}, dispose() {} };
    const host = new AppServerAppToolsHost({
        registerRequestHandler(method, callback) {
            assert.equal(method.method, 'app/request');
            handler = callback;
            return disposable;
        },
        onStateChange() { return disposable; },
    }, disposable, source.client);
    const invoke = async (operation, signal = new AbortController().signal) => {
        const response = await handler({ sessionId: 'simulation', threadId: 'current-project', turnId: 'test-turn', operation }, { signal });
        assert.ok(!response.json.includes('ash-cloud-test-'));
        return JSON.parse(response.json);
    };
    const launch = async (os, repo = project, includeUntracked = true) => {
        const ticket = 'ash-cloud-test-' + randomBytes(16).toString('hex');
        const path = resolve(tmpdir(), ticket);
        const command = [process.execPath, 'run.cjs', 'one argument'];
        writeFileSync(path, JSON.stringify({ repo, command, os, device: null, includeUntracked }), { flag: 'wx', mode: 0o600 });
        tickets.add(path);
        const result = await invoke({ type: 'cloudTest', ticket });
        assert.ok(!existsSync(path));
        tickets.delete(path);
        await assert.rejects(source.client({ op: 'agentTest', ticket }));
        return result;
    };
    try {
        const directory = (await source.client({ op: 'status' })).directory;
        const peer = directory.peers.find(p => p.id === id);
        const other = { ...peer, id: '3'.repeat(32) };
        const multiple = { ...directory, peers: [peer, other] };
        const request = { os: platform, device: null };
        assert.throws(() => resolveTestTarget(multiple, undefined, request), /which authorized/);
        assert.equal(resolveTestTarget(multiple, peer, request).id, id);
        assert.throws(() => resolveTestTarget(directory, other, request), /unavailable/);
        assert.throws(() => resolveTestTarget({ ...directory, peers: [{ ...peer, account: 'elsewhere' }] }, undefined, request));
        assert.throws(() => resolveTestTarget({ ...directory, peers: [{ ...peer, busy: true }] }, undefined, request), /busy/);
        assert.equal(resolveTestTarget(directory, undefined, request).id, id);
        assert.equal(resolveTestTarget(directory, undefined, { os: null, device: 'receiver' }).id, id);
        await assert.rejects(source.client({ op: 'agentTest', ticket: '../escape', repo: project }));
        const before = (await source.client({ op: 'jobs', target: id })).length;
        const wrongOS = await launch(platform === 'macos' ? 'windows' : 'macos');
        assert.equal(wrongOS.status, 'start_error');
        assert.match(wrongOS.error, /No matching/);
        const nested = resolve(project, 'nested');
        mkdirSync(nested);
        const wrongRoot = await launch(platform, nested);
        assert.equal(wrongRoot.status, 'start_error');
        assert.match(wrongRoot.error, /repository root/);
        assert.equal((await source.client({ op: 'jobs', target: id })).length, before);
        const pickers = source.pickers();
        const index = resolve(project, '.git/index');
        const indexBefore = readFileSync(index);
        writeFileSync(resolve(project, '.gitignore'), 'private.txt\n');
        writeFileSync(resolve(project, 'private.txt'), 'never upload me');
        writeFileSync(resolve(project, 'fixture.bin'), randomBytes(1024 * 1024));
        writeFileSync(resolve(nested, 'new test.cjs'), 'module.exports = "new test passed";');
        // Change the already staged script, without updating its index entry.
        writeFileSync(resolve(project, 'run.cjs'), `
            const assert = require('node:assert/strict');
            const fs = require('node:fs');
            assert.equal(process.argv[2], 'one argument');
            assert.equal(fs.existsSync('private.txt'), false);
            assert.equal(fs.existsSync('stale.js'), false);
            assert.equal(fs.statSync('fixture.bin').size, 1024 * 1024);
            console.log(require('./nested/new test.cjs'));
            if (fs.existsSync('node_modules/demo')) {
                assert.equal(require('demo'), 'installed here');
                assert.equal(fs.readFileSync('target/cache', 'utf8'), process.cwd());
                console.log('warm checkout');
            }
            fs.mkdirSync('node_modules/demo', { recursive: true });
            fs.writeFileSync('node_modules/demo/index.js', 'module.exports = "installed here";');
            fs.mkdirSync('target', { recursive: true });
            fs.writeFileSync('target/cache', process.cwd());
            fs.writeFileSync('private.txt', 'ignored test output');
            fs.writeFileSync('stale.js', 'old output');
            fs.writeFileSync('nested/new test.cjs', 'throw Error("dirty checkout")');
            console.log('unstaged edit reached the test device');
            console.error('sample failure ✓');
            process.exitCode = 37;
        `);
        const failed = await launch(platform);
        assert.equal(failed.status, 'failed', JSON.stringify(failed));
        assert.equal(failed.exit_code, 37);
        assert.match(failed.tree, /^[a-f0-9]{40,64}$/);
        assert.equal(failed.included_untracked, 3);
        assert.equal(failed.sync_mode, 'full');
        assert.ok(failed.uploaded_bytes > 1024 * 1024);
        assert.equal(failed.cache_reused, false);
        assert.equal(failed.skipped_untracked, 0);
        assert.match(failed.log, /new test passed/);
        assert.deepEqual(readFileSync(index), indexBefore);
        assert.equal(failed.device_id, id);
        assert.equal(failed.os, platform);
        assert.match(failed.log, /unstaged edit reached/);
        assert.match(failed.log, /sample failure ✓/);
        const same = await launch(platform);
        assert.equal(same.exit_code, 37, JSON.stringify(same));
        assert.equal(same.sync_mode, 'unchanged');
        assert.equal(same.uploaded_bytes, 0);
        assert.equal(same.cache_reused, true);
        assert.match(same.log, /warm checkout/);
        rmSync(resolve(nested, 'new test.cjs'));
        writeFileSync(resolve(nested, 'replacement.cjs'), 'module.exports = "replacement";');
        writeFileSync(resolve(project, 'run.cjs'), `
            const assert = require('node:assert/strict');
            const fs = require('node:fs');
            assert.equal(fs.existsSync('nested/new test.cjs'), false);
            assert.equal(require('./nested/replacement.cjs'), 'replacement');
            assert.equal(require('demo'), 'installed here');
            assert.equal(fs.readFileSync('target/cache', 'utf8'), process.cwd());
            console.log('start');
            setTimeout(() => console.log('x'.repeat(22000) + 'finished offline ✓'), 3600);
        `);
        const long = await launch(platform);
        assert.equal(long.status, 'running', JSON.stringify(long));
        assert.equal(long.sync_mode, 'incremental');
        assert.ok(long.uploaded_bytes > 0 && long.uploaded_bytes < 4096);
        assert.equal(long.cache_reused, true);
        assert.ok(long.job_id);
        assert.equal(source.pickers(), pickers);
        const result = { type: 'cloudTestResult', jobId: long.job_id, deviceId: long.device_id };
        await assert.rejects(invoke(result, AbortSignal.abort()));
        source.close();
        service('down');
        await sleep(4100);
        start();
        await source.open();
        await ready();
        const done = await invoke(result);
        assert.equal(done.status, 'passed', JSON.stringify(done).slice(-300));
        assert.equal(done.exit_code, 0);
        assert.equal(done.truncated, true);
        assert.match(done.log, /finished offline ✓/);
        assert.equal((await source.client({ op: 'jobs', target: id })).length, before + 3);
        assert.equal(target.prompts(), 2);
        const second = resolve(tmp, 'another', 'project');
        mkdirSync(second, { recursive: true });
        execFileSync('git', ['init', '-q', '--template='], { cwd: second });
        writeFileSync(resolve(second, 'run.cjs'), `
            const assert = require('node:assert/strict');
            for (const path of ['target/cache', 'node_modules/demo', 'fixture.bin']) {
                assert.equal(require('node:fs').existsSync(path), false);
            }
        `);
        const isolated = await launch(platform, second);
        assert.equal(isolated.status, 'passed', JSON.stringify(isolated));
        assert.equal(isolated.sync_mode, 'full');
        assert.equal(isolated.cache_reused, false);
        writeFileSync(resolve(project, 'run.cjs'), `
            const assert = require('node:assert/strict');
            const fs = require('node:fs');
            const warm = !fs.existsSync('package-lock.json');
            assert.equal(fs.existsSync('target/cache'), warm);
            assert.equal(fs.existsSync('node_modules/demo'), warm);
        `);
        const reconnected = await launch(platform);
        assert.equal(reconnected.status, 'passed', JSON.stringify(reconnected));
        assert.equal(reconnected.sync_mode, 'incremental');
        assert.equal(reconnected.cache_reused, true);
        writeFileSync(resolve(project, 'package-lock.json'), '{}');
        const invalidated = await launch(platform);
        assert.equal(invalidated.status, 'passed', JSON.stringify(invalidated));
        assert.equal(invalidated.sync_mode, 'incremental');
        assert.equal(invalidated.cache_reused, false);
        console.log(`Project upload in bytes: full ${failed.uploaded_bytes}, unchanged ${same.uploaded_bytes}, edited ${long.uploaded_bytes}. Dependency and build caches survived reconnect and were cleared on lockfile change.`);
        target.close();
        await until(async () => !(await source.client({ op: 'status' })).directory.peers.find(p => p.id === id)?.os, 'runner exit');
        await target.open();
        await ready();
        const restarted = await launch(platform);
        assert.equal(restarted.status, 'passed', JSON.stringify(restarted));
        assert.equal(restarted.tree, invalidated.tree);
        assert.equal(restarted.sync_mode, 'full');
        assert.equal(restarted.cache_reused, false);
        assert.equal(target.prompts(), 2);
        console.log('Same-named projects stayed isolated. Runner restart restored the grant with a new full checkout.');
        // Tickets from an older desktop must retain the original approval scope.
        writeFileSync(resolve(project, 'run.cjs'), `
            require('node:assert/strict').equal(require('node:fs').existsSync('nested/replacement.cjs'), false);
        `);
        const legacy = await launch(platform, project, false);
        assert.equal(legacy.status, 'passed');
        assert.equal(legacy.included_untracked, 0);
        assert.equal(legacy.skipped_untracked, 4);
        assert.deepEqual(readFileSync(index), indexBefore);
        console.log('App Tool dispatch, OS and root protection, tracked edits, new tests, Git ignores, unchanged index, legacy scope, exit 37 and detached log recovery passed.');
    } finally {
        host.dispose();
    }
}
try {
    const origin = start().match(/LAN +([^\s]+)/u)[1];
    const source = profile(origin), target = profile(origin);
    await source.pair('sender');
    await target.pair('receiver');
    const status = () => source.client({ op: 'status' });
    const peer = async () => (await status()).directory.peers[0];
    const id = (await peer()).id;
    const platform = { darwin: 'macos', linux: 'linux', win32: 'windows' }[process.platform];
    await target.click('deviceGrant');
    assert.equal((await peer()).os, null);
    await assert.rejects(source.client({ op: 'select', id }));
    target.approve();
    await target.click('deviceGrant');
    const ready = () => until(async () => (await peer()).os === platform, 'authorized OS');
    await ready();
    assert.equal(target.prompts(), 2);
    await source.click('deviceIdentity');
    source.field('deviceTarget').setValue(id);
    await until(async () => (await status()).target?.id === id && source.field('deviceTest')?.enabled, 'selected target');
    await assert.rejects(source.client({ op: 'run', target: '0'.repeat(32), test: false, command: ['git'] }));
    // Exit both apps. Restoring from the secure store must not prompt again.
    target.close();
    await until(async () => (await peer()).os === null, 'exit ended grant');
    await target.open();
    await ready();
    await source.open();
    assert.equal(target.prompts(), 2);
    assert.equal(source.field('deviceTarget').value, id);
    const reverse = (await status()).directory.me.id;
    await assert.rejects(target.client({ op: 'select', id: reverse }));
    source.approve();
    await source.click('deviceGrant');
    await until(async () => (await target.client({ op: 'status' })).directory.peers[0].os === platform, 'reverse grant');
    await target.client({ op: 'select', id: reverse });
    const reverseJob = await target.client({ op: 'run', target: reverse, command: ['git', '--version'], test: false });
    await until(async () => (await target.client({ op: 'jobs', target: reverse })).find(job => job.id === reverseJob.id)?.outcome?.exit === 0, 'reverse execution');
    assert.equal(source.prompts(), 1);
    console.log('Both directions work, each with its own explicit device grant.');
    console.log('Desktop enrollment, decline, allow, selection, encrypted restore, IPC isolation and reconnect passed.');
    mkdirSync(project);
    execFileSync('git', ['init', '-q', '--template='], { cwd: project });
    writeFileSync(resolve(project, 'run.cjs'), 'console.log("started"); setTimeout(() => {console.log("after reconnect");process.exit(37)},2600)');
    execFileSync('git', ['add', 'run.cjs'], { cwd: project });
    const job = await source.run('"' + process.execPath + '" run.cjs', true);
    source.close();
    service('down');
    await sleep(3100);
    start();
    await source.open();
    await ready();
    await source.click('deviceIdentity');
    const row = source.field('deviceJobs').rows[0];
    assert.equal(row.id, job);
    assert.match(row.description, /37/u);
    assert.ok(!row.description.includes('1970'));
    await row.actions[0].run();
    assert.deepEqual(source.field('deviceOutput').blocks[0].text.trim().split(/\r?\n/u), ['started', 'after reconnect']);
    assert.equal(target.prompts(), 2);
    await agentTest(source, target, platform, id, ready);
    await source.click('deviceIdentity');
    const slow = await source.run('"' + process.execPath + '" -e "setTimeout(()=>{},30000)"', false);
    await source.field('deviceJobs').rows[0].actions[1].run();
    await until(async () => (await source.client({ op: 'jobs', target: id })).find(j => j.id === slow)?.outcome === 'cancelled', 'cancel');
    await target.click('deviceGrant');
    await until(async () => !(await peer()).os, 'local revocation');
    await target.open();
    assert.equal((await target.client({ op: 'status' })).controller, undefined);
    await assert.rejects(source.client({ op: 'jobs', target: id }));
    service('admin', 'revoke', reverse);
    assert.equal(await status(), undefined);
    await source.open();
    assert.equal(await status(), undefined);
    console.log('A revoked desktop credential was cleared, including its stored grant.');
    console.log('Desktop project snapshot, offline finish, log and exit 37, cancellation and persistent revocation passed on ' + platform + '.');
} finally {
    cleanup();
}
