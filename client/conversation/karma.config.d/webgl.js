// Compose draws through WebGL, and from Chrome 159 a headless browser with no GPU has none unless
// software rendering is asked for by name.
config.set({
    customLaunchers: { ChromeSoftwareGl: { base: "ChromeHeadless", flags: ["--enable-unsafe-swiftshader"] } },
    browsers: ["ChromeSoftwareGl"],
});
