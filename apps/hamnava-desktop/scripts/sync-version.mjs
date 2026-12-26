// Copies package.json's version to the other files that hold it.
// `npm version` runs this; see docs/releasing.md.
import { readFileSync, writeFileSync } from "node:fs";

const app = new URL("../", import.meta.url);
const { version } = JSON.parse(readFileSync(new URL("package.json", app), "utf8"));
// The MSI installer only accepts plain numbers.
if (!/^\d+\.\d+\.\d+$/.test(version)) throw new Error(`"${version}" is not like 1.2.3`);

const files = [
  ["src-tauri/tauri.conf.json", /^(  "version": ")[^"]+/m],
  ["src-tauri/Cargo.toml", /^(name = "hamnava"\r?\nversion = ")[^"]+/m],
  ["../../Cargo.lock", /^(name = "hamnava"\r?\nversion = ")[^"]+/m],
].map(([path, pattern]) => {
  const url = new URL(path, app);
  const text = readFileSync(url, "utf8");
  if (!pattern.test(text)) throw new Error(`no version found in ${path}`);
  return [url, text.replace(pattern, `$1${version}`)];
});
// Written only once every file has matched.
for (const [url, text] of files) writeFileSync(url, text);

console.log(`Version is now ${version}. To release it:
  git commit -am "chore: release v${version}"
  git tag v${version}
  git push origin main v${version}`);
