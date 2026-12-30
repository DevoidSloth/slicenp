// Builds packs/orca.npack from OrcaSlicer's printer profiles (AGPL-3.0).
// The pack is optional, stays on this machine and is ignored by git.
//
//   node scripts/fetch-orca-profiles.mjs

import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const REPO = "https://github.com/OrcaSlicer/OrcaSlicer.git";
const TAG = "v2.5.5";
const COMMIT = "3c88cf761ea11187b6b7fb48b2e0dd85ddf8a49a";
const root = dirname(dirname(fileURLToPath(import.meta.url)));

function run(cmd, args, opts = {}) {
  const r = spawnSync(cmd, args, { stdio: ["ignore", opts.capture ? "pipe" : "inherit", "inherit"], encoding: "utf8", cwd: opts.cwd });
  if (r.error?.code === "ENOENT") throw new Error(`${cmd} was not found. Install it and try again.`);
  if (r.error) throw r.error;
  if (r.status !== 0) throw new Error(`${cmd} ${args[0]} failed with exit code ${r.status}.`);
  return r.stdout?.trim();
}

const tmp = mkdtempSync(join(tmpdir(), "slicenp-orca-"));
try {
  const git = (...a) => run("git", ["-C", tmp, ...a]);
  console.log(`Downloading OrcaSlicer ${TAG} profiles`);
  run("git", ["clone", "--quiet", "--depth", "1", "--branch", TAG, "--filter=blob:none", "--no-checkout", "-c", "advice.detachedHead=false", "-c", "core.longpaths=true", "-c", "core.symlinks=false", REPO, tmp]);
  const head = run("git", ["-C", tmp, "rev-parse", "HEAD"], { capture: true });
  if (head !== COMMIT) throw new Error(`Tag ${TAG} points at ${head}, expected ${COMMIT}. Refusing to continue.`);
  git("sparse-checkout", "set", "--no-cone", "/resources/profiles/**/*.json");
  git("checkout", "--quiet");
  run(
    "cargo",
    ["run", "-p", "slicenp", "--release", "--", "packs", "build", "--from", join(tmp, "resources", "profiles"), "--name", "OrcaSlicer", "--license", "AGPL-3.0", "--source", `${REPO} ${TAG}`, "--out", join("packs", "orca.npack")],
    { cwd: root },
  );
} catch (e) {
  console.error(e.message);
  process.exitCode = 1;
} finally {
  rmSync(tmp, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
}
