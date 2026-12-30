import { invoke, isTauri } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { encode } from "./b64";

export const MODEL_EXT = ["stl", "obj", "3mf"];
export const PROJECT_EXT = "slicenp";
export const isModel = (name: string) => MODEL_EXT.some((e) => name.toLowerCase().endsWith("." + e));
export const isProject = (name: string) => name.toLowerCase().endsWith("." + PROJECT_EXT);

export type Source = { path: string } | { name: string; data: string };

export async function readFile(f: File): Promise<Source> {
  return { name: f.name, data: encode(new Uint8Array(await f.arrayBuffer())) };
}

function browse(accept: string): Promise<File[]> {
  return new Promise((done) => {
    const i = document.createElement("input");
    i.type = "file";
    i.accept = accept;
    i.multiple = true;
    i.onchange = () => done([...(i.files ?? [])]);
    i.oncancel = () => done([]);
    i.click();
  });
}

export async function pickModels(): Promise<Source[]> {
  if (!isTauri()) return Promise.all((await browse(MODEL_EXT.map((e) => "." + e).join(","))).map(readFile));
  const r = await open({ multiple: true, title: "Open models", filters: [{ name: "3D models", extensions: MODEL_EXT }] });
  return (r ?? []).map((path) => ({ path }));
}

// A browser cannot hand out paths, so development sessions type one the server can reach.
export async function pickProject(): Promise<string | null> {
  if (!isTauri()) return prompt("Path of the project on the machine running the server");
  return open({ title: "Open project", filters: [{ name: "SliceNP project", extensions: [PROJECT_EXT] }] });
}
export async function pickSaveProject(): Promise<string | null> {
  if (!isTauri()) return prompt("Save project as (path on the machine running the server)", `project.${PROJECT_EXT}`);
  return save({ title: "Save project", defaultPath: `project.${PROJECT_EXT}`, filters: [{ name: "SliceNP project", extensions: [PROJECT_EXT] }] });
}
export async function pickExport(name: string, bambu: boolean): Promise<string | null> {
  const plain = { name: "G-code", extensions: ["gcode"] };
  const packed = { name: "Bambu print file", extensions: ["gcode.3mf"] };
  const file = name + (bambu ? ".gcode.3mf" : ".gcode");
  if (!isTauri()) return prompt("Export to (path on the machine running the server)", file);
  const p = await save({ title: "Export print file", defaultPath: file, filters: bambu ? [packed, plain] : [plain, packed] });
  // macOS and Windows may keep only the last part of a double extension.
  return p && bambu && /\.3mf$/i.test(p) && !/\.gcode\.3mf$/i.test(p) ? p.replace(/\.3mf$/i, ".gcode.3mf") : p;
}

export async function pickPresets(folder: boolean): Promise<string | null> {
  if (!isTauri()) return prompt(`Path of the preset ${folder ? "folder" : "file"} on the machine running the server`);
  return folder ? open({ directory: true, title: "Import presets from a folder" }) : open({ title: "Import a preset", filters: [{ name: "Preset", extensions: ["json"] }] });
}
export async function pickPresetExport(name: string): Promise<string | null> {
  const file = `${name.replace(/[\\/:*?"<>|]/g, "_")}.json`;
  if (!isTauri()) return prompt("Export to (path on the machine running the server)", file);
  return save({ title: "Export preset", defaultPath: file, filters: [{ name: "Preset", extensions: ["json"] }] });
}

/** A place for the file handed to Bambu Connect. */
export const bambuTemp = (name: string) => invoke<string>("bambu_temp", { name });
/** Asks the system to open the file in Bambu Connect. */
export const bambuOpen = (path: string, name: string) => invoke<void>("bambu_open", { path, name });

/** Folder the engine reads the user's profile packs from. */
export const packsDir = async () => (isTauri() ? invoke<string>("packs_dir") : /mac/i.test(navigator.platform) ? "~/Library/Application Support/com.slicenp.app/packs" : "%APPDATA%\\com.slicenp.app\\packs");
export const openPacksDir = () => invoke<void>("open_packs_dir");

/** Files dropped on the window or opened through the system. Returns a function that stops listening. */
export function onFiles(open: (files: Source[], projects: string[]) => void, hover: (over: boolean) => void): () => void {
  if (isTauri()) {
    const route = (paths: string[]) => {
      const models = paths.filter(isModel).map((path) => ({ path }));
      const projects = paths.filter(isProject);
      if (models.length || projects.length) open(models, projects);
    };
    const subs = [
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        hover(payload.type === "enter" || payload.type === "over");
        if (payload.type === "drop") route(payload.paths);
      }),
      // The shell queues paths until they are taken, so nothing is lost while the page loads.
      listen("open-files", () => void invoke<string[]>("take_opened_files").then(route)),
    ];
    void invoke<string[]>("take_opened_files").then(route);
    return () => subs.forEach((s) => void s.then((off) => off()));
  }
  const over = (e: DragEvent) => {
    if (!e.dataTransfer?.types.includes("Files")) return;
    e.preventDefault();
    hover(true);
  };
  const leave = (e: DragEvent) => {
    if (!e.relatedTarget) hover(false);
  };
  const drop = async (e: DragEvent) => {
    if (!e.dataTransfer?.files.length) return;
    e.preventDefault();
    hover(false);
    const files = [...e.dataTransfer.files].filter((f) => isModel(f.name));
    if (files.length) open(await Promise.all(files.map(readFile)), []);
  };
  addEventListener("dragover", over);
  addEventListener("dragleave", leave);
  addEventListener("drop", drop);
  return () => {
    removeEventListener("dragover", over);
    removeEventListener("dragleave", leave);
    removeEventListener("drop", drop);
  };
}
