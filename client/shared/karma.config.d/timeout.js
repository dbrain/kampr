// The same two-second default that made `:terminal:wasmJsBrowserTest` fail on whichever tests
// happened to be running when the machine was busy (#444). This module's browser tests drive real
// DOM work — a keyboard and a paste through the page — so they are the other ones with something
// to spend two seconds on.
//
// Thirty seconds hides no defect. A test that genuinely hangs still fails, and #432 is what tells
// a hang from a slow test: `waitForIdle()` blocks the browser's main thread outright, and no
// timeout of any length rescues that.
config.set({
    client: Object.assign({}, config.client, { mocha: { timeout: 30000 } }),
});
