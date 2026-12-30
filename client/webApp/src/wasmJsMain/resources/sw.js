// Kampr's service worker.
//
// Four jobs, and no others. It shows a push. It opens the right pane when one is tapped. It warms
// a small cache on the way to both, so the tap lands on data rather than on a load. And it serves
// exactly those two warm URLs back to the page.
//
// It deliberately does **not** proxy the app's own fetches. The wasm bundle is served immutable
// and the browser already caches it; a caching fetch handler in front of that would be a second,
// worse cache, and a way to serve a stale bundle after a node upgrade.

const CACHE = 'kampr-warm-v1';
const DB = 'kampr';
const STORE = 'auth';

// What this worker can read, said with every subscription; the same as Kotlin's
// `PUSH_PAYLOAD_VERSION`.
const PAYLOAD_VERSION = 7;

// Notifications are tagged per kind — `kampr.blocked`, `kampr.done`, `kampr.adoption` and
// `kampr.approval`, matching
// `kampr_push::note::Kind::tag`, and a rule's each have one of their own (docs/38) — so the newest of a kind replaces the last of that kind rather
// than stacking a column of stale prompts on a phone that was away, while leaving the other
// kind's slot alone. The tag arrives in the payload; this is only what a payload too broken to
// carry one falls back to, and a node that sends no tag at all is one that only ever sent
// questions.
//
// One tag per kind is also why the payload has to be that kind's whole outstanding set rather
// than the pane that just changed: whatever arrives last under a tag is the only thing on the
// screen for it, so a payload that names less than everything silently unsays the rest.
const TAG = 'kampr.blocked';

// The only two URLs this worker caches or serves. Anything else goes straight to the network.
const WARM = ['/api/node', '/api/warm'];
const CLOCK = 'x-kampr-clock';

// The one page it does hold: what an installed icon opens when the node is asleep. The bundle
// itself is still never cached here — it is served `immutable` and the browser's own cache is the
// offline shell, and a caching fetch handler in front of that is how you serve a stale bundle
// after a node upgrade. This is a dinosaur replaced by a sentence, not a second cache.
const OFFLINE = '/offline.html';

self.addEventListener('install', (event) => {
  // A new worker takes over at once. The alternative is a node upgrade whose new push payload is
  // handled by the old worker until every tab happens to close.
  event.waitUntil((async () => {
    try {
      const cache = await caches.open(CACHE);
      await cache.add(new Request(OFFLINE, { cache: 'reload' }));
    } catch (_) {
    }
    await self.skipWaiting();
  })());
});

self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    const names = await caches.keys();
    await Promise.all(names.filter((n) => n !== CACHE).map((n) => caches.delete(n)));
    await self.clients.claim();
  })());
});

// --- the device token -------------------------------------------------------------------------
//
// A service worker cannot read localStorage, and it outlives every page, so the token is handed
// over by the page and kept in IndexedDB. A cookie would have done it in fewer lines and would
// have added a CSRF surface to a node that currently has none.

function idb() {
  return new Promise((resolve, reject) => {
    const open = indexedDB.open(DB, 1);
    open.onupgradeneeded = () => open.result.createObjectStore(STORE);
    open.onsuccess = () => resolve(open.result);
    open.onerror = () => reject(open.error);
  });
}

async function withStore(mode, run) {
  const db = await idb();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(STORE, mode);
    const request = run(tx.objectStore(STORE));
    tx.oncomplete = () => resolve(request ? request.result : undefined);
    tx.onerror = () => reject(tx.error);
  });
}

const token = {
  get: () => withStore('readonly', (s) => s.get('token')).catch(() => undefined),
  set: (value) => withStore('readwrite', (s) =>
    value ? s.put(value, 'token') : s.delete('token')).catch(() => undefined),
};

self.addEventListener('message', (event) => {
  const message = event.data || {};
  if (message.type === 'kampr-token') {
    event.waitUntil(token.set(message.token || null));
  }
});

async function authorized(url) {
  const bearer = await token.get();
  return fetch(url, {
    credentials: 'same-origin',
    headers: bearer ? { Authorization: 'Bearer ' + bearer } : {},
  });
}

// --- push -------------------------------------------------------------------------------------

self.addEventListener('push', (event) => {
  event.waitUntil(handlePush(event.data));
});

async function handlePush(data) {
  let note = null;
  try {
    note = data ? data.json() : null;
  } catch (_) {
    note = null;
  }
  if (!note || !note.title) {
    // A push with no readable payload still means something wants you. Saying so beats swallowing
    // it — and a browser may revoke the permission of a worker that shows nothing at all.
    note = { title: 'An agent needs you', body: 'Open Kampr to see which', panes: [] };
  }

  // A payload with no `alert` is a v1 node's, and v1 only ever sent news.
  const alert = note.alert !== false;
  const tag = note.tag || TAG;

  // Nothing outstanding: the node is saying the prompt on this screen has been answered somewhere
  // else. That is the whole point of the resync, and there is nothing to warm for it.
  if (note.count === 0) {
    await quench(note, tag);
    return;
  }

  // A resync corrects a prompt; it never conjures one. Somebody who swiped the notification away
  // has already dealt with it, and re-posting a quieter copy of what they dismissed is the app
  // arguing with them.
  if (!alert && (await self.registration.getNotifications({ tag })).length === 0) {
    await quench(note, tag);
    return;
  }

  // Warm first, then show. The phone is about to be tapped, and these are a few kilobytes against
  // a notification the user has not finished reading.
  await warm(note);

  // An agent asks in bursts: the first ask sounds, and the ones after it, while it is still in the
  // shade, update it quietly.
  const sounds = alert && !(note.kind === 'approval' && (await self.registration.getNotifications({ tag })).length > 0);

  // `answer` is on a note only where the agent itself said what it asks and the body holds all of
  // it (docs/16). An approval from a node that sends none opens the app with the decision.
  const approval = note.kind === 'approval' ? note.approval || null : null;
  const answer = answerable(note.answer && { id: note.answer.id, choices: note.answer.options });
  const act = answerable(note.act);
  const buttons = act || answer;
  await self.registration.showNotification(note.title, {
    body: note.body || '',
    tag,
    actions: buttons
      ? buttons.choices.map((o) => ({ action: PRESS + o.key, title: o.label }))
      : approval
        ? [{ action: 'allow', title: 'Allow' }, { action: 'deny', title: 'Deny' }]
        : [],
    // Both off for a resync: a phone that buzzes to report *less* waiting is a phone that gets
    // muted, and that is the failure this whole feature is trying not to cause.
    renotify: sounds,
    silent: !sounds,
    icon: '/icons/kampr-192.png',
    badge: '/icons/kampr-192.png',
    timestamp: Date.now(),
    data: {
      kind: note.kind || null,
      approval,
      answer,
      act,
      tag,
      title: note.title,
      pane: note.pane || null,
      url: note.url || null,
      screen: note.screen || null,
      count: note.count || (note.panes || []).length || 1,
    },
  });
}

const PRESS = 'press:';

// What this browser can offer of a question or a rule that asks: no browser takes typed words in a notification, and
// each draws only so many buttons. The body still opens the rest.
function answerable(asked) {
  if (!asked || !asked.id) return null;
  const most = (self.Notification && self.Notification.maxActions) || 2;
  const choices = (asked.choices || []).filter((o) => !o.text).slice(0, most);
  return choices.length ? { id: asked.id, choices } : null;
}

function answering(data, key) {
  if (data.act) return ['/api/act', { id: data.act.id, key }];
  if (data.approval) return ['/api/approve', { id: data.answer.id, decision: key }];
  return ['/api/answer', { pane: data.pane, id: data.answer.id, key }];
}

// Answers the question the notification was about, by its id: a press on a stale one is refused by
// the node, and the operator is told rather than left thinking it was answered.
async function press(data, key) {
  const [url, body] = answering(data, key);
  let why = 'The node could not be reached. Tap to open Kampr.';
  try {
    const bearer = await token.get();
    const response = await fetch(url, {
      method: 'POST',
      credentials: 'same-origin',
      headers: Object.assign(
        { 'Content-Type': 'application/json' },
        bearer ? { Authorization: 'Bearer ' + bearer } : {},
      ),
      body: JSON.stringify(body),
    });
    if (response.ok) return;
    const said = await response.json().catch(() => ({}));
    why = said.error || 'The node refused it (' + response.status + ').';
  } catch (_) {
  }
  await self.registration.showNotification((data.act ? 'Not done: ' : 'Not answered: ') + data.title, {
    body: why,
    // A slot of its own: the question may have been replaced by the next one meanwhile.
    tag: data.tag + '.failed',
    icon: '/icons/kampr-192.png',
    badge: '/icons/kampr-192.png',
    data: { kind: data.kind, approval: data.approval, pane: data.pane, url: data.url, screen: data.screen },
  });
}

// Takes the prompt down.
//
// It shows one before closing it, and that is deliberate: a browser is entitled to post its own
// "this site has been updated in the background" when a push displays nothing, and that notice is
// worse than the one it replaces because nobody here wrote it. Showing under the same tag replaces
// whatever is there, so the close that follows removes one entry rather than two — and if the
// close ever loses its race, what is left standing is the node's own current summary.
async function quench(note, tag) {
  try {
    await self.registration.showNotification(note.title, {
      body: note.body || '',
      tag,
      silent: true,
    });
  } catch (_) {
  }
  const showing = await self.registration.getNotifications({ tag });
  showing.forEach((shown) => shown.close());
}

// Findings §3.11: a reconnect costs exactly one full frame and a full grid is ~4 KB, so
// prefetching the herd and the blocked pane's own state is cheap enough to do on every push.
// It fails quietly — a warm cache is an optimisation, and a cold open still works.
async function warm(note) {
  const panes = (note.panes || []).map((p) => p.pane).filter(Boolean);
  const targets = ['/api/node'].concat(
    panes.slice(0, 4).map((p) => '/api/warm?pane=' + encodeURIComponent(p)),
  );
  if (panes.length === 0) targets.push('/api/warm');
  try {
    const cache = await caches.open(CACHE);
    await Promise.all(targets.map(async (url) => {
      try {
        const response = await authorized(url);
        if (response.ok) await cache.put(url, response.clone());
      } catch (_) {
        // Offline, or the tunnel is not up yet — which on Android is exactly when a tap arrives
        // before the socket does, and exactly why the notification body carries the question.
      }
    }));
  } catch (_) {
  }
}

// --- serving the warm cache back --------------------------------------------------------------

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (event.request.method !== 'GET' || url.origin !== self.location.origin) return;
  // The page reads the node's clock off this response's Date header, and a cached copy's is as
  // old as the cache: every age on the page came out short by that much.
  if (WARM.includes(url.pathname) && !event.request.headers.has(CLOCK)) {
    event.respondWith(warmFirst(event.request));
    return;
  }
  // Network first and always: the page is never served from cache. The fallback is reached only
  // when the network has already failed, which is the case the dinosaur was covering.
  if (event.request.mode === 'navigate') {
    event.respondWith(
      fetch(event.request).catch(async () => (await caches.match(OFFLINE)) || Response.error()),
    );
  }
});

// Cache first, network behind it. The cached copy is at most a notification old and the page
// replaces it from the live socket within a second either way, so serving it instantly is the
// whole point — a spinner in front of data we already hold is the thing being removed.
async function warmFirst(request) {
  const cache = await caches.open(CACHE);
  const key = new URL(request.url).pathname + new URL(request.url).search;
  const hit = await cache.match(key);
  const live = fetch(request).then(async (response) => {
    if (response.ok) await cache.put(key, response.clone());
    return response;
  });
  if (hit) {
    live.catch(() => {});
    return hit;
  }
  return live;
}

// --- the deep link ----------------------------------------------------------------------------

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const data = event.notification.data || {};
  const pressed = (event.action || '').startsWith(PRESS) && (data.act || data.answer);
  event.waitUntil(pressed ? press(data, event.action.slice(PRESS.length)) : open(target(data, event.action)));
});

// One blocked pane opens that pane in its conversation view — the view an answer can be given
// from without leasing a terminal. A batch opens the triage list, because picking one of three
// for the user would be picking wrong two times in three. An approval opens with its answer when
// an action was pressed, and on the Agents screen when there is more than one to read.
function target(data, action) {
  if (data.approval) {
    const decision = action === 'allow' || action === 'deny' ? '&decision=' + action : '';
    return '/?approval=' + encodeURIComponent(data.approval) + decision;
  }
  if (data.kind === 'approval') return '/?screen=agents';
  if (data.kind === 'rule') return ruled(data);
  return data.pane
    ? '/?pane=' + encodeURIComponent(data.pane) + '&view=conversation'
    : '/?screen=herd';
}

function ruled(data) {
  if (data.pane) return '/?pane=' + encodeURIComponent(data.pane);
  if (outside(data.url)) return data.url;
  return '/?screen=' + encodeURIComponent(data.screen || 'herd');
}

function outside(url) {
  try {
    return new URL(url).protocol === 'https:';
  } catch (_) {
    return false;
  }
}

async function open(url) {
  if (outside(url)) return self.clients.openWindow(url);
  const clients = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  for (const client of clients) {
    if ('focus' in client) {
      // A live tab is navigated rather than replaced: it already holds a warm grid and an open
      // socket, and reloading would throw both away to show the same thing.
      if ('navigate' in client) {
        try {
          await client.navigate(url);
        } catch (_) {
        }
      }
      return client.focus();
    }
  }
  return self.clients.openWindow(url);
}

// A browser may rotate a subscription with no page open. Without this the device simply goes
// quiet and nothing says why.
self.addEventListener('pushsubscriptionchange', (event) => {
  event.waitUntil((async () => {
    const subscription = event.newSubscription
      || (event.oldSubscription
        ? await self.registration.pushManager.subscribe(event.oldSubscription.options)
        : null);
    if (!subscription) return;
    const bearer = await token.get();
    try {
      await fetch('/api/push/subscribe', {
        method: 'POST',
        credentials: 'same-origin',
        headers: Object.assign(
          { 'Content-Type': 'application/json' },
          bearer ? { Authorization: 'Bearer ' + bearer } : {},
        ),
        body: JSON.stringify(Object.assign(subscription.toJSON(), { v: PAYLOAD_VERSION })),
      });
    } catch (_) {
    }
  })());
});
