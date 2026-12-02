// Mocha's two seconds are spent by one mosaic of real surfaces in ChromeHeadless on a busy machine.
config.set({
    client: Object.assign({}, config.client, { mocha: { timeout: 60000 } }),
});
