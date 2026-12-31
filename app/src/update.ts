import { create } from "zustand";
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { check, type Update } from "@tauri-apps/plugin-updater";

type Phase = "idle" | "checking" | "current" | "available" | "downloading" | "installing" | "failed";

interface State {
  phase: Phase;
  /** Version that is running. */
  version: string;
  update: Update | null;
  /** Share downloaded, or null while the size is unknown. */
  fraction: number | null;
  error: string;
  automatic: boolean;
  /** Version the user does not want to be reminded of. */
  skipped: string | null;
}

const KEY = "slicenp.updates";
const SKIP = "slicenp.updates.skip";
export const useUpdate = create<State>(() => ({ phase: "idle", version: "", update: null, fraction: null, error: "", automatic: localStorage.getItem(KEY) !== "off", skipped: localStorage.getItem(SKIP) }));
const { setState: set, getState: get } = useUpdate;

export function setAutomatic(automatic: boolean) {
  localStorage.setItem(KEY, automatic ? "on" : "off");
  set({ automatic });
}

/** Stops the reminders for this version. A newer one is announced again. */
export function skipUpdate() {
  const v = get().update?.version;
  if (!v) return;
  localStorage.setItem(SKIP, v);
  set({ skipped: v });
}

const working = () => ["checking", "downloading", "installing"].includes(get().phase);

export async function checkForUpdate() {
  if (working()) return;
  set({ phase: "checking", error: "" });
  try {
    const update = await check({ timeout: 15_000 });
    set({ update, phase: update ? "available" : "current" });
  } catch (e) {
    set({ phase: "failed", error: `Could not check for updates. Check the internet connection and try again. (${e})` });
  }
}

/**
 * Runs once at launch and says whether to announce an update. Being offline then is normal,
 * so only a manual check reports it.
 */
export async function startUpdates(): Promise<boolean> {
  if (!isTauri() || get().version) return false;
  set({ version: await getVersion() });
  if (!get().automatic) return false;
  await checkForUpdate();
  if (get().phase === "failed") set({ phase: "idle", error: "" });
  const { update, skipped } = get();
  return !!update && update.version !== skipped;
}

/** "Check for Updates" in the macOS menu bar. Returns a function that stops listening. */
export function onUpdateMenu(open: () => void): () => void {
  if (!isTauri()) return () => {};
  const sub = listen("check-updates", open);
  return () => void sub.then((off) => off());
}

let dismissed = false;
/** Closing the dialog during the download means "not now", so work that goes on is never interrupted by a restart. */
export function dismissUpdate() {
  dismissed = true;
}

/** Downloads, checks the signature, installs and restarts. Windows closes the app during the install. */
export async function installUpdate() {
  const { update } = get();
  if (!update || working()) return;
  dismissed = false;
  set({ phase: "downloading", fraction: null, error: "" });
  let size = 0;
  let got = 0;
  try {
    await update.download((e) => {
      if (e.event === "Started") size = e.data.contentLength ?? 0;
      else if (e.event === "Progress") got += e.data.chunkLength;
      if (size) set({ fraction: Math.min(1, got / size) });
    });
    if (dismissed) return set({ phase: "available" });
    set({ phase: "installing" });
    await update.install();
    await invoke("restart");
  } catch (e) {
    set({ phase: "available", error: `The update was not installed. SliceNP ${get().version} still works. (${e})` });
  }
}
