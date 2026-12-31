import { create } from "zustand";
import { call, connect, type TransportKind } from "./api/transport";
import { bytes, f32, u32 } from "./api/b64";
import { isTauri } from "@tauri-apps/api/core";
import { Euler, MathUtils, Matrix4, Quaternion, Vector3 } from "three";
import { rotation } from "./three/rotation";
import { bambuOpen, bambuTemp, openPacksDir, type Source } from "./api/files";
import type {
  CalibrationKind, Change, ImportReport, Defs, Face, LineZone, LoadCase, Model, Optimized, PackRef, PresetRef, Preview, PrinterRef, Progress, Project, ProjectPatch,
  RawPreview, Scope, StrengthReport, Summary, Sweep, Transform, Value, Values, Vec3, Level, Pick3, Modifier, PrinterHost, Purpose,
} from "./api/types";

export type Tab = "prepare" | "preview" | "strength";
export type Tool = "select" | "move" | "rotate" | "scale" | "face" | "cut" | "paint";
export type Theme = "system" | "light" | "dark";
export type ColorBy = "feature" | "speed" | "height" | "slot" | "thickness";
export type ModelId = Model["id"];

export interface MeshData {
  positions: Float32Array;
  paint: Uint8Array;
  /** Plate position the mesh was fetched at. Pure moves shift the mesh instead of loading it again. */
  at: [number, number];
  geometryRev: number;
  paintRev: number;
}
export interface Fixture {
  id: number;
  pick: Pick3;
  label: string;
  /** Triangle corners of the clicked face, for drawing it. */
  surface: Float32Array<ArrayBuffer>;
}
export interface Load extends Fixture {
  anchor: Vec3;
  force: Vec3;
  /** Loads with the same number act together. Counted from 1. */
  case: number;
}
/** The plane of the cut tool. */
export interface Cut {
  /** Height as a fraction of the part, so it fits whichever part is selected. */
  at: number;
  /** Where a tilted plane passes through, from the middle of the part. */
  offset: [number, number];
  tilt: number;
  turn: number;
  keep: "both" | "lower" | "upper";
}
const CUT: Cut = { at: 0.5, offset: [0, 0], tilt: 0, turn: 0, keep: "both" };
interface Busy {
  kind: "slice" | "analyze" | "sweep" | "optimize" | "load";
  title: string;
  stage: string;
  fraction: number;
  cancelling: boolean;
}
export interface Toast {
  id: number;
  kind: "error" | "info";
  text: string;
}
type ObjectPatch = Partial<Pick<Model, "settings" | "modifiers" | "lines">>;
export type PaintKind = "color" | "support" | "seam";
/** What each kind of modifier does, and its color in the list and on the part. */
export const PURPOSES: Record<Purpose, { name: string; color: string }> = {
  settings: { name: "Change settings", color: "#8b7fd6" },
  support_enforcer: { name: "Force supports", color: "#2f9e8f" },
  support_blocker: { name: "Block supports", color: "#d1495b" },
  seam_enforcer: { name: "Seam here", color: "#2f9e8f" },
  seam_blocker: { name: "Avoid seam", color: "#d1495b" },
};
type Step =
  | { kind: "transform"; before: [ModelId, Transform][]; after: [ModelId, Transform][] }
  | { kind: "object"; id: ModelId; before: ObjectPatch; after: ObjectPatch }
  | { kind: "paint"; id: ModelId; before: [number, number[]][]; after: [number, number[]][] };

export const SLOT_COLORS = ["#2AA7DE", "#E8663C", "#F2F0E8", "#3B3F46", "#7DB548", "#E3B341", "#B0457B", "#5B6FC4"];

const saved = <T extends string>(k: string, ok: readonly T[], or: T): T => {
  const v = localStorage.getItem("slicenp." + k) as T | null;
  return v && ok.includes(v) ? v : or;
};
const keep = (k: string, v: string) => localStorage.setItem("slicenp." + k, v);
export const LEVELS: readonly Level[] = ["simple", "advanced", "expert"];

interface State {
  boot: "loading" | "ready" | "error";
  bootError: string;
  transport: TransportKind | null;
  mode: Level;
  theme: Theme;
  tab: Tab;
  defs: Defs;
  printers: PrinterRef[];
  filaments: PresetRef[];
  processes: PresetRef[];
  packs: PackRef[];
  project: Project;
  meshes: Record<ModelId, MeshData>;
  selected: ModelId | null;
  tool: Tool;
  /** Filament slot to paint. For supports and seams: 1 adds, 2 blocks. 0 erases. */
  paintSlot: number;
  paintKind: PaintKind;
  activeModifier: number | null;
  /** How to read the calibration print on the plate. */
  guide: string;
  managingPresets: boolean;
  cut: Cut;
  brush: number;
  undo: Step[];
  redo: Step[];
  busy: Busy | null;
  toasts: Toast[];
  summary: Summary | null;
  preview: Preview | null;
  stale: boolean;
  outside: Record<ModelId, string>;
  colorBy: ColorBy;
  layers: [number, number];
  /** Moves shown in the top layer; Infinity shows all of them. */
  move: number;
  moves: number;
  hidden: string[];
  fixtures: Fixture[];
  loads: Load[];
  target: ModelId | null;
  picking: "fixture" | "load" | null;
  pickCurved: boolean;
  activeLoad: number | null;
  /** Cell size in mm; null lets the solver choose. */
  voxel: number | null;
  /** Loads of the last strength job. The engine reuses them for "Optimize for strength". */
  solved: string | null;
  report: StrengthReport | null;
  sweep: Sweep | null;
  optimized: Optimized | null;
  /** Print settings the optimizer started from. */
  before: Values;
  applied: boolean;
  deform: number;
  clip: number;
  /** Zone of the line plan that is drawn on the stress map. */
  lineZone: number | null;
}

const empty: Project = {
  printer: "", process: "", filaments: [], changes: [], objects: [], calibrating: false,
  overrides: { printer: {}, process: {}, filaments: [] },
  resolved: { printer: {}, process: {}, filaments: [] },
};

export const useStore = create<State>(() => ({
  boot: "loading",
  bootError: "",
  transport: null,
  mode: saved("mode", LEVELS, "simple"),
  theme: saved("theme", ["system", "light", "dark"], "system"),
  tab: "prepare",
  defs: { local: [], process: [], filament: [], printer: [] },
  printers: [],
  filaments: [],
  processes: [],
  packs: [],
  project: empty,
  meshes: {},
  selected: null,
  tool: "select",
  paintSlot: 1,
  paintKind: "color",
  activeModifier: null,
  guide: "",
  managingPresets: false,
  cut: CUT,
  brush: 3,
  undo: [],
  redo: [],
  busy: null,
  toasts: [],
  summary: null,
  preview: null,
  stale: false,
  outside: {},
  colorBy: "feature",
  layers: [0, 0],
  move: Infinity,
  moves: 0,
  hidden: ["travel"],
  fixtures: [],
  loads: [],
  target: null,
  picking: null,
  pickCurved: false,
  activeLoad: null,
  voxel: null,
  solved: null,
  report: null,
  sweep: null,
  optimized: null,
  before: {},
  applied: false,
  deform: 0,
  clip: 1,
  lineZone: null,
}));
const { getState: get, setState: set } = useStore;
if (import.meta.env.DEV) (window as unknown as { store: unknown }).store = useStore;

let serial = 1;
export function toast(text: string, kind: Toast["kind"] = "info") {
  const id = serial++;
  set((s) => ({ toasts: [...s.toasts.filter((t) => t.text !== text), { id, kind, text }] }));
  if (kind === "info") setTimeout(() => dismiss(id), 5000);
}
export const dismiss = (id: number) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));
const fail = (e: unknown) => toast(e instanceof Error ? e.message : String(e), "error");
/** Runs an action and reports its failure instead of dropping it. */
async function guard(f: () => Promise<void>) {
  try {
    await f();
  } catch (e) {
    fail(e);
  }
}

export const setMode = (mode: Level) => {
  keep("mode", mode);
  set({ mode });
};
export function setTheme(theme: Theme) {
  keep("theme", theme);
  set({ theme });
}
export function setTab(tab: Tab) {
  set({ tab, picking: null });
}
export const setTool = (tool: Tool) => set((s) => ({ tool, cut: tool === "cut" && s.tool !== "cut" ? CUT : s.cut }));
export const select = (id: ModelId | null) => set((s) => ({ selected: id, activeModifier: id === s.selected ? s.activeModifier : null, cut: id === s.selected ? s.cut : { ...s.cut, offset: [0, 0] } }));

export async function start() {
  set({ boot: "loading", bootError: "" });
  try {
    const transport = await connect();
    const [defs, printers, packs] = await Promise.all([
      call<Defs>("settings.defs"),
      call<PrinterRef[]>("catalog.printers"),
      call<PackRef[]>("catalog.packs"),
    ]);
    set({ transport, defs, printers, packs });
    await adopt(await call<Project>("project.get"));
    set({ boot: "ready" });
  } catch (e) {
    set({ boot: "error", bootError: e instanceof Error ? e.message : String(e) });
  }
}

let catalogFor = "";
/** Takes a project from the backend and loads whatever it now refers to. */
async function adopt(project: Project) {
  set({ project });
  if (project.printer !== catalogFor) {
    const [filaments, processes] = await Promise.all([
      call<PresetRef[]>("catalog.filaments", { printer: project.printer }),
      call<PresetRef[]>("catalog.processes", { printer: project.printer }),
    ]);
    catalogFor = project.printer;
    set({ filaments, processes });
  }
  await syncObjects(project.objects);
}

const sameShape = (a: Transform, b: Transform) => String([a.rotate, a.scale]) === String([b.rotate, b.scale]);
const fetching = new Map<ModelId, number>();

async function syncObjects(objects: Model[]) {
  const old = get();
  const ids = new Set(objects.map((o) => o.id));
  const known = new Map(old.project.objects.map((o) => [o.id, o]));
  const lost = (id: ModelId | null) => id !== null && !ids.has(id);
  set((s) => ({
    project: { ...s.project, objects },
    meshes: Object.fromEntries(Object.entries(s.meshes).filter(([id]) => objects.some((o) => String(o.id) === id))),
    selected: lost(s.selected) ? null : s.selected,
    ...(lost(s.target) ? { target: null, fixtures: [], loads: [], report: null, sweep: null, optimized: null } : {}),
  }));
  await Promise.all(
    objects.map((o) => {
      const k = known.get(o.id);
      return !get().meshes[o.id] || !k || !sameShape(k.transform, o.transform) ? fetchMesh(o) : undefined;
    }),
  );
}

async function fetchMesh(o: Model) {
  const token = (fetching.get(o.id) ?? 0) + 1;
  fetching.set(o.id, token);
  const r = await call<{ positions: string; paint: string }>("model.mesh", { id: o.id });
  if (fetching.get(o.id) !== token) return;
  set((s) => ({
    meshes: {
      ...s.meshes,
      [o.id]: {
        positions: f32(r.positions),
        paint: bytes(r.paint),
        at: [...o.transform.translate],
        geometryRev: (s.meshes[o.id]?.geometryRev ?? 0) + 1,
        paintRev: (s.meshes[o.id]?.paintRev ?? 0) + 1,
      },
    },
  }));
}

/** Results stay on screen but are marked out of date. */
function touch() {
  set((s) => ({ stale: !!s.summary }));
}
function forgetStrength() {
  set({ report: null, sweep: null, optimized: null, applied: false, lineZone: null });
}

// Edits are sent one at a time, so answers cannot arrive out of order.
let chain: Promise<unknown> = Promise.resolve();
let pending = 0;
function enqueue<T>(f: () => Promise<T>): Promise<T> {
  pending++;
  const r = chain.then(f);
  chain = r.catch(() => {}).then(() => pending--);
  return r;
}

export const patchProject = (patch: ProjectPatch) =>
  guard(async () => {
    const before = get().project;
    set({ project: { ...before, ...patch } });
    touch();
    try {
      await enqueue(async () => {
        const p = await call<Project>("project.set", patch);
        // Newer edits are still queued: their answer will carry the full state.
        if (pending <= 1) await adopt({ ...p, objects: get().project.objects });
      });
    } catch (e) {
      const p = await call<Project>("project.get").catch(() => before);
      await adopt(p);
      throw e;
    }
  });

export function setPrinter(printer: string) {
  const o = get().project.overrides;
  void patchProject({ printer, overrides: { ...o, printer: {} } });
}
export const setProcess = (process: string) => {
  const o = get().project.overrides;
  // Filament swap mode belongs to the job, not to a quality preset.
  const keepKeys = Object.fromEntries(Object.entries(o.process).filter(([k]) => k === "color_change_mode" || k === "enable_support"));
  return patchProject({ process, overrides: { ...o, process: keepKeys } });
};
export function setFilament(slot: number, id: string) {
  const { filaments, overrides } = get().project;
  const color = overrides.filaments[slot - 1]?.filament_colour;
  void patchProject({
    filaments: filaments.map((f, i) => (i === slot - 1 ? id : f)),
    overrides: { ...overrides, filaments: filaments.map((_, i) => (i === slot - 1 ? (color ? { filament_colour: color } : {}) : (overrides.filaments[i] ?? {}))) },
  });
}
export function addFilament() {
  const { filaments, overrides } = get().project;
  void patchProject({
    filaments: [...filaments, filaments[filaments.length - 1]],
    overrides: { ...overrides, filaments: [...filaments.map((_, i) => overrides.filaments[i] ?? {}), {}] },
  });
}
export const removeFilament = (slot: number) =>
  guard(async () => {
    const { project, meshes } = get();
    const painted = project.objects.find((o) => meshes[o.id]?.paint.some((p) => p >= slot));
    if (painted) throw new Error(`${painted.name} has painted areas that use filament ${slot} or a later one. Repaint them first.`);
    const shift = (s: number) => (s === slot ? 1 : s > slot ? s - 1 : s);
    const { filaments, overrides, changes } = project;
    for (const o of project.objects) if (shift(o.slot) !== o.slot) await call("model.update", { id: o.id, slot: shift(o.slot) });
    set({ project: { ...project, objects: project.objects.map((o) => ({ ...o, slot: shift(o.slot) })) }, paintSlot: 1 });
    await patchProject({
      filaments: filaments.filter((_, i) => i !== slot - 1),
      overrides: { ...overrides, filaments: filaments.map((_, i) => ({ ...overrides.filaments[i], ...(i >= slot ? { filament_colour: slotColor(i + 1) } : {}) })).filter((_, i) => i !== slot - 1) },
      // Slot colors follow their position unless set, so the shifted ones are pinned above.
      changes: changes.map((c) => (c.slot ? { ...c, slot: shift(c.slot) } : c)),
    });
  });

/** Sets values on top of the presets; undefined goes back to the preset. */
export function setValues(scope: Scope, slot: number, values: Record<string, Value | undefined>) {
  const { overrides, resolved, filaments } = get().project;
  const edit = (m: Values): Values => {
    const out: Record<string, Value | undefined> = { ...m, ...values };
    return Object.fromEntries(Object.entries(out).filter((e): e is [string, Value] => e[1] !== undefined));
  };
  const next =
    scope === "filament"
      ? { ...overrides, filaments: filaments.map((_, i) => (i === slot - 1 ? edit(overrides.filaments[i] ?? {}) : (overrides.filaments[i] ?? {}))) }
      : { ...overrides, [scope]: edit(overrides[scope]) };
  const preview =
    scope === "filament"
      ? { ...resolved, filaments: resolved.filaments.map((f, i) => (i === slot - 1 ? edit(f) : f)) }
      : { ...resolved, [scope]: edit(resolved[scope]) };
  set((s) => ({ project: { ...s.project, resolved: preview } }));
  // Strength results describe the old settings. A sweep covers every tilt, so changing only the layer shape keeps it.
  if (scope !== "printer") set((s) => ({ report: null, optimized: null, sweep: Object.keys(values).every((k) => k.startsWith("np_")) ? s.sweep : null }));
  return patchProject({ overrides: next });
}
export const setChanges = (changes: Change[]) => patchProject({ changes: [...changes].sort((a, b) => a.z - b.z) });

export const slotColor = (slot: number) => String(get().project.resolved.filaments[slot - 1]?.filament_colour ?? SLOT_COLORS[(slot - 1) % SLOT_COLORS.length]);

// ---- Models ----

export const loadModels = (files: Source[]) =>
  guard(async () => {
    if (get().busy || !files.length) return;
    set({ busy: { kind: "load", title: "Loading model", stage: "", fraction: 0, cancelling: false }, tab: "prepare" });
    try {
      const before = new Set(get().project.objects.map((o) => o.id));
      for (const f of files) await call("model.load", f);
      const p = await call<Project>("project.get");
      const fresh = p.objects.filter((o) => !before.has(o.id));
      // Loading a model during a calibration print brings the user's own project back.
      if (get().project.calibrating && !p.calibrating) await replaced();
      else await syncObjects(p.objects);
      touch();
      if (fresh.length) set({ selected: fresh[0].id });
    } finally {
      set({ busy: null });
    }
  });

function record(step: Step) {
  set((s) => ({ undo: [...s.undo.slice(-99), step], redo: [] }));
}
async function refresh() {
  await syncObjects((await call<Project>("project.get")).objects);
  touch();
  forgetStrength();
}
const transforms = () => get().project.objects.map((o): [ModelId, Transform] => [o.id, structuredClone(o.transform)]);

/** Picked faces are in plate coordinates: they move with their part, but a turned or resized part needs new ones. */
function followTarget(from: Transform, to: Transform) {
  const { fixtures, loads } = get();
  if (!fixtures.length && !loads.length) return;
  if (!sameShape(from, to)) {
    set({ fixtures: [], loads: [], activeLoad: null });
    return toast("The part was turned or resized, so its fixed faces and loads were cleared.");
  }
  const [dx, dy] = [to.translate[0] - from.translate[0], to.translate[1] - from.translate[1]];
  const shift = (v: Vec3): Vec3 => [v[0] + dx, v[1] + dy, v[2]];
  const move = <T extends Fixture>(f: T): T => ({
    ...f,
    surface: f.surface.map((v, i) => v + [dx, dy, 0][i % 3]),
  });
  set({ fixtures: fixtures.map(move), loads: loads.map((l) => ({ ...move(l), anchor: shift(l.anchor) })) });
}

/** Modifier shapes are placed on the plate, so turning or resizing a part leaves them behind. */
export const staysPut = (o: Model) => o.modifiers.some((m) => "box" in m.volume || "cylinder" in m.volume || "sphere" in m.volume);

async function recorded(f: () => Promise<void>) {
  const before = transforms();
  await f();
  const now = new Map(transforms().map(([id, t]) => [String(id), t]));
  const moved = before.filter(([id, t]) => now.has(String(id)) && JSON.stringify(now.get(String(id))) !== JSON.stringify(t));
  const target = moved.find(([id]) => id === get().target);
  if (target) followTarget(target[1], now.get(String(target[0]))!);
  const left = get().project.objects.find((o) => staysPut(o) && moved.some(([id, t]) => id === o.id && !sameShape(t, o.transform)));
  if (left) toast(`The modifiers of ${left.name} stayed where they are. Check that they still cover the right places.`);
  if (moved.length) record({ kind: "transform", before: moved, after: moved.map(([id]) => [id, now.get(String(id))!]) });
}

export const setTransform = (id: ModelId, t: Transform) =>
  guard(() =>
    enqueue(() =>
      recorded(async () => {
        const o = await call<Model>("model.update", { id, transform: t });
        await syncObjects(get().project.objects.map((x) => (x.id === id ? o : x)));
        touch();
        forgetStrength();
      }),
    ),
  );
export const setSlot = (id: ModelId, slot: number) =>
  guard(async () => {
    const o = await call<Model>("model.update", { id, slot });
    set((s) => ({ project: { ...s.project, objects: s.project.objects.map((x) => (x.id === id ? o : x)) } }));
    touch();
  });
export const rename = (id: ModelId, name: string) =>
  guard(async () => {
    const o = await call<Model>("model.update", { id, name });
    set((s) => ({ project: { ...s.project, objects: s.project.objects.map((x) => (x.id === id ? o : x)) } }));
  });
export const duplicate = (id: ModelId) =>
  guard(async () => {
    const before = new Set(get().project.objects.map((o) => o.id));
    await call("model.duplicate", { id });
    await refresh();
    set({ selected: get().project.objects.find((o) => !before.has(o.id))?.id ?? id });
  });
export const remove = (id: ModelId) =>
  guard(async () => {
    await call("model.remove", { id });
    await refresh();
  });
export const arrange = () => guard(() => enqueue(() => recorded(async () => void (await call("model.arrange"), await refresh()))));
export const orient = (id: ModelId, triangle?: number) =>
  guard(() => enqueue(() => recorded(async () => void (await call("model.orient", triangle === undefined ? { id } : { id, triangle }), await refresh()))));

/** The cutting plane on the plate. A simple cut always lies flat. */
export function cutPlane(o: Model, c: Cut, mode: Level): { point: Vec3; normal: Vec3 } {
  const { min, max } = o.info;
  const [x, y] = [(min[0] + max[0]) / 2, (min[1] + max[1]) / 2];
  const z = min[2] + (max[2] - min[2]) * c.at;
  if (mode === "simple" || !c.tilt) return { point: [x, y, z], normal: [0, 0, 1] };
  const [a, b] = [MathUtils.degToRad(c.tilt), MathUtils.degToRad(c.turn)];
  return { point: [x + c.offset[0], y + c.offset[1], z], normal: [Math.sin(a) * Math.cos(b), Math.sin(a) * Math.sin(b), Math.cos(a)] };
}
export const cutPart = (id: ModelId) =>
  guard(async () => {
    if (get().busy) return;
    set({ busy: { kind: "load", title: "Cutting", stage: "", fraction: 0, cancelling: false } });
    try {
      await enqueue(async () => {
        const { project, cut, mode, target } = get();
        const o = project.objects.find((x) => x.id === id);
        if (!o) return;
        const old = new Set(project.objects.map((x) => x.id));
        const { point, normal } = cutPlane(o, cut, mode);
        await call("model.cut", { id, ...(normal[2] === 1 ? { z: point[2] } : { point, normal }), keep: cut.keep });
        await refresh();
        // Keeping both halves arranges the plate, which can move the part under test.
        const [was, now] = [project, get().project].map((p) => p.objects.find((x) => x.id === target)?.transform);
        if (was && now) followTarget(was, now);
        // Earlier positions would put parts on top of the new halves.
        set((s) => ({ undo: s.undo.filter((u) => u.kind !== "transform"), redo: [], cut: CUT, tool: "select", selected: s.project.objects.find((x) => !old.has(x.id))?.id ?? null }));
      });
    } finally {
      set({ busy: null });
    }
  });

async function applyObject(id: ModelId, p: ObjectPatch) {
  const o = await call<Model>("model.update", { id, ...p });
  set((s) => ({ project: { ...s.project, objects: s.project.objects.map((x) => (x.id === id ? o : x)) } }));
  touch();
}
/** Settings and modifiers of one object. */
export const setObject = (id: ModelId, p: ObjectPatch) => {
  const swap = (v: ObjectPatch) => set((s) => ({ project: { ...s.project, objects: s.project.objects.map((x) => (x.id === id ? { ...x, ...v } : x)) } }));
  const o = get().project.objects.find((x) => x.id === id);
  if (!o) return Promise.resolve();
  const before = Object.fromEntries(Object.keys(p).map((k) => [k, o[k as keyof ObjectPatch]])) as ObjectPatch;
  swap(p);
  return guard(async () => {
    try {
      await enqueue(() => applyObject(id, p));
      record({ kind: "object", id, before, after: p });
    } catch (e) {
      swap(before);
      throw e;
    }
  });
};
export const facetsOf = (o: Model, purpose: Purpose) => {
  const m = o.modifiers.find((x) => x.purpose === purpose && "facets" in x.volume);
  return m && "facets" in m.volume ? m.volume.facets.triangles : [];
};
/** Supports and seams are painted into one modifier each for adding and blocking. */
export function paintPurpose(id: ModelId, triangles: number[], kind: "support" | "seam", mode: number) {
  const o = get().project.objects.find((x) => x.id === id);
  if (!o || !triangles.length) return;
  const hit = new Set(triangles);
  const both: Purpose[] = [`${kind}_enforcer`, `${kind}_blocker`];
  const made = both.flatMap((purpose, i): Modifier[] => {
    const next = [...facetsOf(o, purpose).filter((t) => !hit.has(t)), ...(mode === i + 1 ? triangles : [])];
    return next.length ? [{ name: `Painted: ${PURPOSES[purpose].name.toLowerCase()}`, purpose, volume: { facets: { triangles: next } }, settings: {} }] : [];
  });
  set({ activeModifier: null });
  void setObject(id, { modifiers: [...o.modifiers.filter((m) => !(both.includes(m.purpose) && "facets" in m.volume)), ...made] });
}

/** Sends one brush stroke. `strokes` lists triangles by the slot they had before. */
export const paint = (id: ModelId, triangles: number[], slot: number) =>
  guard(async () => {
    const mesh = get().meshes[id];
    if (!triangles.length || !mesh) return;
    const was = new Map<number, number[]>();
    for (const t of triangles) was.set(mesh.paint[t], [...(was.get(mesh.paint[t]) ?? []), t]);
    record({ kind: "paint", id, before: [...was], after: [[slot, triangles]] });
    await applyPaint(id, [[slot, triangles]]);
  });
async function applyPaint(id: ModelId, sets: [number, number[]][]) {
  const mesh = get().meshes[id];
  if (!mesh) return;
  for (const [slot, ts] of sets) for (const t of ts) mesh.paint[t] = slot;
  set((s) => ({ meshes: { ...s.meshes, [id]: { ...mesh, paintRev: mesh.paintRev + 1 } } }));
  touch();
  for (const [slot, triangles] of sets) await call("model.paint", { id, triangles, slot });
}

async function replay(from: "undo" | "redo") {
  const step = get()[from].at(-1);
  if (!step || get().busy) return;
  const to = from === "undo" ? "redo" : "undo";
  set((s) => ({ [from]: s[from].slice(0, -1), [to]: [...s[to], step] }) as Partial<State>);
  await guard(() =>
    enqueue(async () => {
      const side = from === "undo" ? step.before : step.after;
      if (step.kind === "object") {
        if (get().project.objects.some((o) => o.id === step.id)) await applyObject(step.id, side as ObjectPatch);
        return;
      }
      if (step.kind === "paint") return applyPaint(step.id, side as [number, number[]][]);
      const alive = new Set(get().project.objects.map((o) => o.id));
      const [was, now] = [from === "undo" ? step.after : step.before, side as [ModelId, Transform][]].map((l) => l.find(([id]) => id === get().target)?.[1]);
      if (was && now) followTarget(was, now);
      for (const [id, transform] of side as [ModelId, Transform][]) if (alive.has(id)) await call("model.update", { id, transform });
      await refresh();
    }),
  );
}
export const undo = () => replay("undo");
export const redo = () => replay("redo");

// ---- Long jobs ----

async function job(kind: Busy["kind"], title: string, run: () => Promise<void>) {
  if (get().busy) return;
  set({ busy: { kind, title, stage: "", fraction: 0, cancelling: false }, picking: null, toasts: get().toasts.filter((t) => t.kind !== "error") });
  let live = true;
  const poll = async () => {
    while (live) {
      await new Promise((r) => setTimeout(r, 180));
      const p = await call<Progress>("progress").catch(() => null);
      if (live && p) set((s) => ({ busy: s.busy && { ...s.busy, stage: p.stage, fraction: p.fraction } }));
    }
  };
  void poll();
  try {
    await chain;
    await run();
  } catch (e) {
    if (get().busy?.cancelling || /cancel/i.test(String(e))) toast(`${title} cancelled.`);
    else fail(e);
  } finally {
    live = false;
    set({ busy: null });
  }
}
export function cancel() {
  set((s) => ({ busy: s.busy && { ...s.busy, cancelling: true } }));
  void call("cancel").catch(fail);
}

export function decodePreview(r: RawPreview): Preview {
  return {
    count: r.count,
    start: f32(r.start),
    end: f32(r.end),
    width: f32(r.width),
    height: f32(r.height),
    speed: f32(r.speed),
    role: bytes(r.role),
    slot: bytes(r.slot),
    layer: u32(r.layer),
    roles: r.roles,
    layerZ: r.layer_z,
  };
}
export const slice = () =>
  job("slice", "Slicing", async () => {
    const summary = await call<Summary>("slice.run");
    set((s) => ({ busy: s.busy && { ...s.busy, stage: "Loading preview", fraction: 1 } }));
    const preview = decodePreview(await call<RawPreview>("slice.preview"));
    // The highest layers of a curved print can be empty; open on the last one with material.
    let last = preview.count - 1;
    while (last > 0 && preview.roles[preview.role[last]] === "travel") last--;
    set({ summary, preview, stale: false, layers: [0, preview.layer[last] ?? 0], move: Infinity, tab: "preview" });
  });
export const exportTo = (path: string, thumbnail?: string) =>
  guard(async () => {
    const r = await call<{ path: string; bytes: number }>("slice.export", { path, thumbnail });
    toast(`Exported ${r.path}`);
  });

export const openInBambuConnect = (name: string, thumbnail?: string) =>
  guard(async () => {
    const path = await bambuTemp(name);
    await call("slice.export", { path, thumbnail });
    await bambuOpen(path, name);
  });

// Printer addresses and keys belong to this computer, so they stay out of the project.
const hosts = (): Record<string, PrinterHost> => {
  try {
    return JSON.parse(localStorage.getItem("slicenp.hosts") ?? "{}");
  } catch {
    return {};
  }
};
export const loadHost = (printer: string): PrinterHost | undefined => hosts()[printer];
export const saveHost = (printer: string, h: PrinterHost) => keep("hosts", JSON.stringify({ ...hosts(), [printer]: h }));

export async function calibrate(p: { kind: CalibrationKind; from?: number; to?: number; step?: number }): Promise<boolean> {
  let ok = false;
  await guard(() =>
    enqueue(async () => {
      const { guide } = await call<Project & { guide: string }>("calibration.create", p);
      await replaced(guide);
      ok = true;
    }),
  );
  return ok;
}

export const endCalibration = () =>
  guard(() =>
    enqueue(async () => {
      await call("calibration.end");
      await replaced();
    }),
  );

// ---- Strength ----

export function loadCase(): LoadCase {
  const s = get();
  return {
    fixtures: s.fixtures.map((f) => f.pick),
    loads: s.loads.map((l) => ({ pick: l.pick, force: l.force, case: l.case })),
    ...(s.voxel === null ? {} : { voxel: s.voxel }),
    ...(s.target === null ? {} : { object: s.target }),
  };
}
export const editLoads = (p: Partial<Pick<State, "fixtures" | "loads" | "activeLoad" | "picking" | "voxel" | "target">>) =>
  set({ ...p, ...("fixtures" in p || "loads" in p || "voxel" in p ? { report: null, sweep: null, optimized: null, applied: false, lineZone: null } : {}) });
export function addPick(id: ModelId, face: Omit<Fixture, "id">, anchor: Vec3) {
  const s = get();
  const other = s.target !== null && s.target !== id;
  if (other) toast("Fixed faces and loads now refer to the part you clicked. The earlier ones were cleared.");
  const n = serial++;
  const fixtures = other ? [] : s.fixtures;
  const loads = other ? [] : s.loads;
  if (s.picking === "fixture") editLoads({ target: id, fixtures: [...fixtures, { id: n, ...face }], loads });
  if (s.picking === "load") editLoads({ target: id, fixtures, loads: [...loads, { id: n, ...face, anchor, force: [0, 0, -100], case: nextCase(loads) }], activeLoad: n, picking: null });
}
/** Once loads act one at a time, a new one gets its own turn too. */
const nextCase = (l: Load[]) => (l.length > 1 && l.every((x, i) => l.findIndex((y) => y.case === x.case) === i) ? Math.max(...l.map((x) => x.case)) + 1 : (l[0]?.case ?? 1));
/** The part whose strength is looked at, and the line plan to show on it, in plate coordinates. */
export function linePlan(s: State): { id: ModelId; lines: LineZone[]; suggested: boolean } | null {
  const o = s.project.objects.find((x) => x.id === s.target) ?? s.project.objects[0];
  if (!o) return null;
  if (s.optimized?.best.lines && !s.applied) return { id: o.id, lines: s.optimized.best.lines, suggested: true };
  const [x, y] = o.transform.translate;
  return { id: o.id, lines: o.lines.map((z) => ({ ...z, ...(z.area && { area: [z.area[0] + x, z.area[1] + y, z.area[2] + x, z.area[3] + y] as LineZone["area"] }) })), suggested: false };
}
/** Shows one zone of the line plan on the stress map, which it needs. */
export async function showLines(i: number | null) {
  if (i !== null && !get().report) {
    const o = get().optimized;
    await analyze();
    set({ optimized: o });
  }
  set({ lineZone: i });
}
export const clearLines = (id: ModelId) => {
  set({ lineZone: null, report: null });
  return setObject(id, { lines: [] });
};
export const loadsKey = () => JSON.stringify(loadCase());
/** Whether the engine still has the loads shown in the strength view. */
export const useLoadsKnown = () => useStore((s) => s.solved !== null && s.fixtures.length > 0 && s.loads.length > 0 && s.solved === loadsKey());
export const analyze = () => job("analyze", "Strength analysis", async () => set({ report: await call<StrengthReport>("strength.analyze", loadCase()), solved: loadsKey() }));
export const sweep = (angles: number[], azimuths: number[]) =>
  job("sweep", "Angle sweep", async () => set({ sweep: await call<Sweep>("strength.sweep", { ...loadCase(), angles, azimuths }), solved: loadsKey() }));
export const optimize = () =>
  job("optimize", "Optimization", async () => set({ optimized: await call<Optimized>("strength.optimize", { ...loadCase(), apply: false }), before: get().project.resolved.process, solved: loadsKey(), applied: false }));

export function fieldValues(f: Record<string, unknown>): Values {
  const out: Values = {};
  const map: Record<string, string> = { mode: "np_mode", angle: "np_angle", azimuth: "np_azimuth", wave_amplitude: "np_wave_amplitude", wave_length: "np_wave_length", max_angle: "np_max_angle" };
  for (const [k, key] of Object.entries(map)) if (f[k] !== undefined && f[k] !== null) out[key] = f[k] as Value;
  if (Array.isArray(f.poly)) out.np_poly = f.poly.map((x) => (x as number).toFixed(4)).join(",");
  return out;
}
export async function applyOptimized() {
  const o = get().optimized;
  if (!o) return;
  await setValues("process", 0, { ...fieldValues(o.best.field), ...o.best.settings });
  const part = get().project.objects.find((x) => x.id === get().target) ?? get().project.objects[0];
  if (o.best.lines && part) {
    const [x, y] = part.transform.translate;
    await setObject(part.id, { lines: o.best.lines.map((z) => ({ ...z, ...(z.area && { area: [z.area[0] - x, z.area[1] - y, z.area[2] - x, z.area[3] - y] as LineZone["area"] }) })) });
  }
  set({ optimized: o, applied: true });
}

/** Turns the part so that the given side faces up. */
export function turnUp(id: ModelId, up: Face) {
  const o = get().project.objects.find((x) => x.id === id);
  if (!o) return;
  const from = new Vector3().setComponent("xyz".indexOf(up[1]), up[0] === "+" ? 1 : -1);
  const turn = new Matrix4().makeRotationFromQuaternion(new Quaternion().setFromUnitVectors(from, new Vector3(0, 0, 1)));
  const e = new Euler().setFromRotationMatrix(turn.multiply(rotation(o.transform.rotate)), "ZYX");
  void setTransform(id, { ...o.transform, rotate: [e.x, e.y, e.z].map((v) => +MathUtils.radToDeg(v).toFixed(3)) as Vec3 });
}

// ---- Presets ----

/** Takes a project whose preset lists have changed. */
async function relisted(p: Project) {
  catalogFor = "";
  set({ printers: await call<PrinterRef[]>("catalog.printers") });
  await adopt(p);
}
export async function savePreset(kind: Scope, name: string, slot: number, overwrite: boolean): Promise<boolean> {
  let ok = false;
  await guard(() =>
    enqueue(async () => {
      await relisted(await call<Project>("preset.save", { kind, name, slot, overwrite }));
      toast(`Saved preset ${name}`);
      ok = true;
    }),
  );
  return ok;
}
export const deletePreset = (id: string) => enqueue(async () => relisted(await call<Project>("preset.delete", { id })));
export const importPresets = (path: string, overwrite: boolean) =>
  enqueue(async () => {
    const r = await call<ImportReport>("preset.import", { path, overwrite });
    await relisted(await call<Project>("project.get"));
    // A replaced preset may be the one in use.
    if (overwrite && r.imported.length) touch();
    return r;
  });
export const exportPreset = async (id: string, path: string) => {
  await call("preset.export", { id, path });
  toast(`Exported ${path.split(/[\\/]/).pop()}`);
};

// ---- Projects ----

/** Everything on the plate was exchanged for something else. */
async function replaced(guide = "") {
  set({ guide, meshes: {}, summary: null, preview: null, stale: false, undo: [], redo: [], selected: null, activeModifier: null, fixtures: [], loads: [], solved: null, target: null, tab: "prepare" });
  forgetStrength();
  await adopt(await call<Project>("project.get"));
}
export const newProject = () =>
  guard(() =>
    enqueue(async () => {
      await call("project.new");
      await replaced();
      set({ tool: "select" });
    }),
  );
export const openProject = (path: string) =>
  guard(async () => {
    await call("project.open", { path });
    await replaced();
    toast(`Opened ${path.split(/[\\/]/).pop()}`);
  });
export const saveProject = (path: string) =>
  guard(async () => {
    await call("project.save", { path });
    toast(`Saved ${path.split(/[\\/]/).pop()}`);
  });
export const openPacks = () => guard(openPacksDir);
export const native = isTauri();
