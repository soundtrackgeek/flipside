// Fails when package.json, package-lock.json, Cargo.toml and tauri.conf.json disagree on the version,
// or when README.md or CHANGELOG.md does not match it.
import { readFileSync } from "node:fs";
const pkg = JSON.parse(readFileSync("package.json", "utf8")).version;
const lockFile = JSON.parse(readFileSync("package-lock.json", "utf8"));
const lock = lockFile.version;
const lockRoot = lockFile.packages?.[""]?.version;
const conf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8")).version;
const cargo = /^version\s*=\s*"([^"]+)"/m.exec(readFileSync("src-tauri/Cargo.toml", "utf8"))?.[1];
if ([lock, lockRoot, conf, cargo].some((found) => found !== pkg)) {
  console.error(`Version mismatch: package.json=${pkg} package-lock.json=${lock}/${lockRoot} tauri.conf.json=${conf} Cargo.toml=${cargo}`);
  process.exit(1);
}
// The README and changelog are written by hand, so they are the easiest to forget.
const version = pkg;
const readRootFile = (name) => readFileSync(new URL(`../${name}`, import.meta.url), "utf8");
const documented = new Map([
  ["README.md (Current version line)", readRootFile("README.md").match(/^Current version: \*\*([^*]+)\*\*/m)?.[1]],
  ["CHANGELOG.md (latest release)", readRootFile("CHANGELOG.md").match(/^## \[(\d[^\]]*)\]/m)?.[1]],
]);
const outdated = [...documented].filter(([, found]) => found !== version);
if (outdated.length > 0) {
  console.error(`Documentation does not match version ${version}:`);
  for (const [file, found] of outdated) console.error(`- ${file}: ${found ?? "missing"}`);
  process.exit(1);
}

console.log(`Versions agree: ${pkg}`);
