// Exercise the console cache without a browser or a live server.
import assert from 'node:assert/strict';

globalThis.sessionStorage = { getItem: () => '' };
const { authenticate, pullCatalog } = await import('../admin/api.js');
authenticate('test');
const pages = [];
globalThis.fetch = async (url, options) => {
  const { since, reply } = pages.shift();
  const { pathname, searchParams } = new URL(url, 'http://localhost');
  assert.equal(pathname, '/v1/sync');
  assert.equal(searchParams.get('limit'), '100');
  assert.equal(searchParams.get('since'), since);
  assert.equal(options.headers.Authorization, 'Bearer test');
  return reply;
};

function page(since, cursor, more, changes = {}) {
  const empty = { shares: [], sites: [], files: [] };
  pages.push({ since, reply: Response.json({ ...empty, deleted: empty, cursor, more, ...changes }) });
}
function failure(since, status) {
  pages.push({ since, reply: Response.json({ error: 'test error' }, { status }) });
}

page(null, 'first', true, { files: [{ id: 'a', createdAt: 1 }] });
page('first', 'ready', false, { files: [{ id: 'b', createdAt: 3 }], sites: [{ name: 'app' }] });
const original = await pullCatalog();
assert.deepEqual(original.data.files.map((f) => f.id), ['b', 'a']);

const changes = {
  deleted: { shares: [], files: ['b'], sites: [] },
  files: [{ id: 'a', createdAt: 1, url: 'link' }],
};
page('ready', 'pending', true, changes);
failure('pending', 500);
await assert.rejects(pullCatalog(original), /test error/);
assert.equal(original.cursor, 'ready');
assert.deepEqual(original.data.files, [{ id: 'b', createdAt: 3 }, { id: 'a', createdAt: 1 }]);

page('ready', 'pending', true, changes);
page('pending', 'complete', false, { sites: [{ name: 'app', active: 2 }] });
const current = await pullCatalog(original);
assert.deepEqual(current.data.files, changes.files);
assert.deepEqual(current.data.sites, [{ name: 'app', active: 2 }]);

page('complete', 'partial', true, { shares: [{ id: 'stale' }] });
failure('partial', 410);
page(null, 'reset', false);
const reset = await pullCatalog(current);
assert.deepEqual(reset.data, { shares: [], files: [], sites: [] });
failure('reset', 410);
failure(null, 410);
await assert.rejects(pullCatalog(reset), /重新刷新/);
assert.equal(pages.length, 0);
console.log('Passed paginated catalog, atomic refresh, deletion and cursor reset');
