// karma-webpack writes its bundle to a new random directory under `os.tmpdir()` on every run and
// never deletes it, which has filled both a tmpfs /tmp and a home partition. So the temp directory
// is one `gradlew clean` owns, and the bundle goes to a fixed path in it, emptied before the run
// rather than after so that a killed run is cleared too.
//
// The temp directory is shared by the modules to keep it short: Chrome puts a socket in it, and
// `sun_path` is about 104 bytes. Chrome also abandons directories there, some holding a partial
// download, and only the old ones are certain not to belong to a module testing in parallel.
const path = require("path");
const fs = require("fs");
const scratch = path.resolve(__dirname, "..", "karma-tmp");
const bundle = path.join(scratch, path.basename(__dirname));
fs.rmSync(bundle, { recursive: true, force: true });
fs.mkdirSync(scratch, { recursive: true });
for (const entry of fs.readdirSync(scratch).filter((name) => name.startsWith("com.google.Chrome."))) {
    const abandoned = path.join(scratch, entry);
    const stat = fs.statSync(abandoned, { throwIfNoEntry: false });
    if (stat && Date.now() - stat.mtimeMs > 60 * 60 * 1000) fs.rmSync(abandoned, { recursive: true, force: true });
}
process.env.TMPDIR = scratch;
process.env.TMP = scratch;
process.env.TEMP = scratch;
config.webpack.output = Object.assign({}, config.webpack.output, { path: bundle });
