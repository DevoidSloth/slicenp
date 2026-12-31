// Publishes one finished CI run as a release that installed copies can update to.
//
//   node scripts/release.mjs <run id> <notes.md> [--publish]
//
// Collects the signed installers of the run, writes checksums and latest.json into
// dist-release/<version>, and stops there. --publish also creates the GitHub release and
// then commits updates/latest.json, which installed copies read. That comes last, so no copy
// is offered files that are not up yet.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const repo = "DevoidSloth/slicenp";
const [run, notesFile, flag] = process.argv.slice(2);
if (!run || !notesFile) throw new Error("Usage: node scripts/release.mjs <run id> <notes.md> [--publish]");
const gh = (...a) => execFileSync("gh", a, { encoding: "utf8", maxBuffer: 1e8 });
const { version } = JSON.parse(readFileSync("app/src-tauri/tauri.conf.json", "utf8"));
const { conclusion, headSha } = JSON.parse(gh("run", "view", run, "--json", "conclusion,headSha"));
if (conclusion !== "success") throw new Error(`Run ${run} did not pass (${conclusion}).`);
const built = JSON.parse(execFileSync("git", ["show", `${headSha}:app/src-tauri/tauri.conf.json`], { encoding: "utf8" })).version;
if (built !== version) throw new Error(`Run ${run} built ${built}, but this checkout is ${version}.`);

const out = resolve("dist-release", version);
const raw = join(out, "run-" + run);
if (!existsSync(raw)) {
  mkdirSync(raw, { recursive: true });
  gh("run", "download", run, "-D", raw);
}
const files = readdirSync(raw, { recursive: true, withFileTypes: true }).filter((f) => f.isFile()).map((f) => join(f.parentPath, f.name));
const find = (end) => {
  const f = files.filter((p) => p.endsWith(end));
  if (f.length !== 1) throw new Error(`Expected one ${end} in run ${run}, found ${f.length}.`);
  return f[0];
};
const assets = join(out, "assets");
mkdirSync(assets, { recursive: true });
const put = (from, name) => (copyFileSync(from, join(assets, name)), name);
const exe = put(find("-setup.exe"), `SliceNP_${version}_x64-setup.exe`);
const msi = put(find(".msi"), `SliceNP_${version}_x64_en-US.msi`);
put(find(".dmg"), `SliceNP_${version}_universal.dmg`);
const app = put(find(".app.tar.gz"), `SliceNP_${version}_universal.app.tar.gz`);
// Python keeps the executable bit of the macOS binary, which tar on Windows drops.
const pack = `import sys,tarfile,zipfile
w,m,wo,mo=sys.argv[1:]
with zipfile.ZipFile(wo,"w",zipfile.ZIP_DEFLATED) as z: z.write(w,"slicenp.exe")
def x(t): t.mode=0o755; t.uid=t.gid=0; t.uname=t.gname=""; return t
with tarfile.open(mo,"w:gz") as t: t.add(m,"slicenp",filter=x)`;
execFileSync("python", ["-I", "-c", pack, find("slicenp.exe"), files.find((f) => /slicenp-cli-macOS[\\/]slicenp$/.test(f)), join(assets, `slicenp-cli_${version}_windows_x64.zip`), join(assets, `slicenp-cli_${version}_macos_universal.tar.gz`)]);

const notes = readFileSync(notesFile, "utf8").trim();
const at = (name, sig) => ({ url: `https://github.com/${repo}/releases/download/v${version}/${name}`, signature: readFileSync(find(sig), "utf8").trim() });
const nsis = at(exe, "-setup.exe.sig");
const mac = at(app, ".app.tar.gz.sig");
const latest = {
  version,
  notes,
  pub_date: new Date().toISOString(),
  platforms: { "windows-x86_64": nsis, "windows-x86_64-nsis": nsis, "windows-x86_64-msi": at(msi, ".msi.sig"), "darwin-aarch64": mac, "darwin-x86_64": mac },
};
writeFileSync(join(out, "latest.json"), JSON.stringify(latest, null, 2) + "\n");
const names = readdirSync(assets).filter((f) => f !== "SHA256SUMS.txt").sort();
writeFileSync(join(assets, "SHA256SUMS.txt"), names.map((f) => `${createHash("sha256").update(readFileSync(join(assets, f))).digest("hex")}  ${f}\n`).join(""));
console.log(`Prepared ${out}`);

if (flag === "--publish") {
  gh("release", "create", `v${version}`, "-R", repo, "--latest", "--target", headSha, "--title", `SliceNP ${version}`, "--notes-file", notesFile, ...readdirSync(assets).map((f) => join(assets, f)));
  const path = `repos/${repo}/contents/updates/latest.json`;
  // Without these, GitHub signs the commit with the account's profile name and email.
  const git = (k) => execFileSync("git", ["config", k], { encoding: "utf8" }).trim();
  const who = ["author", "committer"].flatMap((r) => ["-f", `${r}[name]=${git("user.name")}`, "-f", `${r}[email]=${git("user.email")}`]);
  let sha = [];
  try {
    sha = ["-f", `sha=${gh("api", path, "--jq", ".sha").trim()}`];
  } catch {
    // The first release creates the file.
  }
  gh("api", "-X", "PUT", path, "-f", `message=Offer SliceNP ${version} to installed copies [skip ci]\n\nCo-Authored-By: Sloth-Void <205326157+Sloth-Void@users.noreply.github.com>`, "-f", `content=${readFileSync(join(out, "latest.json")).toString("base64")}`, ...who, ...sha);
  console.log(`Published v${version} on ${repo}`);
}
