import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const source = readFileSync(new URL('./src/wasmJsMain/resources/sw.js', import.meta.url), 'utf8');

function worker() {
  const listeners = {};
  const self = {
    location: { origin: 'https://node.test' },
    addEventListener: (type, fn) => { listeners[type] = fn; },
  };
  vm.runInNewContext(source, { self, URL, Request: class {}, caches: { open: async () => ({ match: async () => undefined, put: async () => {} }) }, fetch: () => Promise.reject(new Error('offline')) });
  return (url, headers = {}) => {
    let answered = false;
    listeners.fetch({
      request: { url, method: 'GET', mode: 'cors', headers: new Headers(headers) },
      respondWith: (response) => {
        answered = true;
        response.catch(() => {});
      },
    });
    return answered;
  };
}

test('the warm herd is served from the cache', () => {
  assert.equal(worker()('https://node.test/api/node'), true);
});

test('a clock reading always goes to the network, because a cached Date header is that old', () => {
  assert.equal(worker()('https://node.test/api/node', { 'x-kampr-clock': '1' }), false);
});

function shade({ reply = null, maxActions = 2 } = {}) {
  const listeners = {};
  const shown = [];
  const opened = [];
  const fetched = [];
  const self = {
    location: { origin: 'https://node.test' },
    addEventListener: (type, fn) => { listeners[type] = fn; },
    Notification: { maxActions },
    registration: {
      showNotification: async (title, options) => { shown.push({ title, options }); },
      getNotifications: async ({ tag } = {}) => shown.filter((s) => !tag || s.options.tag === tag),
    },
    clients: {
      matchAll: async () => [],
      openWindow: async (url) => { opened.push(url); },
    },
  };
  const fetch = (url, init = {}) => {
    fetched.push({ url, method: init.method || 'GET', body: init.body && JSON.parse(init.body) });
    if (reply && init.method === 'POST') return Promise.resolve(reply);
    return Promise.reject(new Error('offline'));
  };
  const caches = { open: async () => ({ match: async () => undefined, put: async () => {} }) };
  vm.runInNewContext(source, { self, URL, Request: class {}, caches, fetch });
  const settle = async (event) => {
    let waited;
    listeners[event.type]({ ...event, waitUntil: (p) => { waited = p; } });
    await waited;
  };
  return {
    shown,
    opened,
    fetched,
    push: (note) => settle({ type: 'push', data: { json: () => note } }),
    click: (data, action = '') => settle({ type: 'notificationclick', action, notification: { data, close: () => {} } }),
  };
}

// The worker runs in its own realm, so its arrays are not this realm's to deep-compare.
const plain = (value) => JSON.parse(JSON.stringify(value));

const ONE = { kind: 'approval', tag: 'kampr.approval', title: 'Claude on dev asks', body: 'cargo test', count: 1, alert: true, approval: '01A', panes: [{ pane: '01A', agent: 'Claude on dev', node: 'hub', detail: 'cargo test' }] };

test('a single approval is shown under its own tag with Allow and Deny', async () => {
  const sw = shade();
  await sw.push(ONE);
  const { options } = sw.shown.at(-1);
  assert.equal(options.tag, 'kampr.approval');
  assert.deepEqual(plain(options.actions).map((a) => a.action), ['allow', 'deny']);
});

test('the first approval sounds and the ones after it, while it is still showing, update it quietly', async () => {
  const sw = shade();
  await sw.push(ONE);
  assert.equal(sw.shown.at(-1).options.silent, false);
  await sw.push({ ...ONE, approval: undefined, count: 2 });
  assert.equal(sw.shown.at(-1).options.silent, true);
  assert.equal(sw.shown.at(-1).options.renotify, false);
});

test('an action opens the app with the decision, and the body opens it without one', async () => {
  const sw = shade();
  await sw.push(ONE);
  const { data } = sw.shown.at(-1).options;
  await sw.click(data, 'allow');
  await sw.click(data, 'deny');
  await sw.click(data);
  assert.deepEqual(sw.opened, ['/?approval=01A&decision=allow', '/?approval=01A&decision=deny', '/?approval=01A']);
});

test('several approvals carry no answer and open the Agents screen', async () => {
  const sw = shade();
  await sw.push({ ...ONE, approval: undefined, count: 2 });
  const { options } = sw.shown.at(-1);
  assert.deepEqual(plain(options.actions), []);
  await sw.click(options.data, 'allow');
  assert.deepEqual(sw.opened, ['/?screen=agents']);
});

test('an approval that says how it can be answered is answered without opening the app', async () => {
  const sw = shade({ reply: { ok: true } });
  await sw.push({ ...ONE, answer: { id: '01A', options: [{ key: 'allow', label: 'Allow' }, { key: 'deny', label: 'Deny' }] } });
  await sw.click(sw.shown.at(-1).options.data, 'press:deny');
  assert.deepEqual(sw.fetched.filter((f) => f.method === 'POST'), [{ url: '/api/approve', method: 'POST', body: { id: '01A', decision: 'deny' } }]);
  assert.deepEqual(sw.opened, []);
});

const ASKED = { kind: 'blocked', tag: 'kampr.blocked', title: 'claude needs you', body: 'Fruit: Which fruit?', count: 1, pane: 'n/w1:p1', panes: [{ pane: 'n/w1:p1' }], answer: { id: 'q7', options: [{ key: '1', label: 'Apple' }, { key: '2', label: 'Pear' }, { key: '3', label: 'Fig' }, { key: '4', label: 'Type something', text: true }] } };

test('a question is answered by its id, with as many of its answers as the browser draws', async () => {
  const sw = shade({ reply: { ok: true }, maxActions: 3 });
  await sw.push(ASKED);
  const { options } = sw.shown.at(-1);
  assert.deepEqual(plain(options.actions), [{ action: 'press:1', title: 'Apple' }, { action: 'press:2', title: 'Pear' }, { action: 'press:3', title: 'Fig' }]);
  await sw.click(options.data, 'press:2');
  assert.deepEqual(sw.fetched.at(-1), { url: '/api/answer', method: 'POST', body: { pane: 'n/w1:p1', id: 'q7', key: '2' } });
  assert.deepEqual(sw.opened, []);
  await sw.click(options.data);
  assert.deepEqual(sw.opened, ['/?pane=n%2Fw1%3Ap1&view=conversation']);
});

test('an answer that was not taken says why, beside whatever is asked now', async () => {
  for (const [reply, why] of [
    [{ ok: false, status: 409, json: async () => ({ error: 'that question has already been answered' }) }, /already been answered/],
    [null, /could not be reached/],
  ]) {
    const sw = shade({ reply });
    await sw.push(ASKED);
    await sw.click(sw.shown.at(-1).options.data, 'press:1');
    const failed = sw.shown.at(-1);
    assert.match(failed.title, /^Not answered/);
    assert.match(failed.options.body, why);
    assert.equal(failed.options.tag, 'kampr.blocked.failed');
  }
});

test('a blocked pane still opens in its conversation view', async () => {
  const sw = shade();
  await sw.push({ kind: 'blocked', tag: 'kampr.blocked', title: 't', count: 1, pane: 'n/w1:p1', panes: [{ pane: 'n/w1:p1' }] });
  const { options } = sw.shown.at(-1);
  assert.deepEqual(plain(options.actions), []);
  await sw.click(options.data);
  assert.deepEqual(sw.opened, ['/?pane=n%2Fw1%3Ap1&view=conversation']);
});
