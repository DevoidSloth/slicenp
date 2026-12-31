import { create } from "zustand";
import bundled from "../../TESTED_PRINTERS.md?raw";

const URL = "https://raw.githubusercontent.com/DevoidSloth/slicenp/main/TESTED_PRINTERS.md";
const CACHE = "slicenp.tested";

/** Names behind a checked box, lower case. */
export const checked = (text: string) => new Set([...text.matchAll(/^\s*[-*] \[x\] +(.+?)\s*$/gim)].map((m) => m[1].toLowerCase()));

const useList = create(() => ({ names: checked(localStorage.getItem(CACHE) ?? bundled) }));

let asked = false;
/** Reads the current list once per run. Offline, the last one read or the one shipped with the app applies. */
export async function loadTested() {
  if (asked) return;
  asked = true;
  try {
    const r = await fetch(URL, { signal: AbortSignal.timeout(10_000), cache: "no-cache" });
    const text = await r.text();
    if (!r.ok || !/^# Tested printers/.test(text)) return;
    localStorage.setItem(CACHE, text);
    useList.setState({ names: checked(text) });
  } catch {
    asked = false;
  }
}

export const useTested = (printer: string) => useList((s) => s.names.has(printer.trim().toLowerCase()));
