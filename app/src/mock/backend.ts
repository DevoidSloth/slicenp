// Development-only stand-in for the Rust session. Never reaches production builds: transport.ts
// imports it behind import.meta.env.DEV. catalog.json is a dump of the real built-in catalog.
import { Euler, Matrix4, Vector3 } from "three";
import { STLLoader } from "three/examples/jsm/loaders/STLLoader.js";
import { bytes, encode } from "../api/b64";
import type { Transport } from "../api/transport";
import type { Defs, LineZone, LoadCase, Model, PresetRef, PrinterRef, Progress, Project, RawPreview, StrengthReport, Summary, SweepRow, Transform, Values } from "../api/types";
import raw from "./catalog.json";
import { bracket, inside, knob, meshOf, type Part } from "./parts";
import { generate, summarize } from "./toolpaths";

const catalog = raw as unknown as {
  defs: Defs;
  printers: PrinterRef[];
  filaments: PresetRef[];
  processes: PresetRef[];
  printerValues: Record<string, Values>;
  filamentValues: Record<string, Values>;
  processValues: Record<string, Record<string, Values>>;
};
const query = new URLSearchParams(location.search);
const GENERIC = "native/Generic/Marlin 220 0.4";
const X1 = "native/Bambu Lab/X1 Carbon 0.4";
const defaults = (k: "process" | "filament" | "printer"): Values => Object.fromEntries(catalog.defs[k].map((d) => [d.key, d.default]));

interface Item {
  model: Model;
  part: Part;
  local: Float32Array;
  paint: Uint8Array;
}
let items: Item[] = [];
let nextId = 1;
let progress: Progress = { stage: "", fraction: 1 };
let cancelled = false;
let result: { summary: Summary; preview: RawPreview } | null = null;
const project: Omit<Project, "resolved" | "objects"> = {
  printer: X1,
  process: "native/process/Balanced",
  filaments: ["native/filament/PLA"],
  overrides: { printer: {}, process: {}, filaments: [{}] },
  changes: [],
  calibrating: false,
};
let aside: Item[] = [];

function resolved() {
  const o = project.overrides;
  const pv = catalog.processValues[project.printer] ?? catalog.processValues[GENERIC];
  return {
    printer: { ...defaults("printer"), ...catalog.printerValues[project.printer], ...o.printer },
    process: { ...defaults("process"), ...pv[project.process], ...o.process },
    filaments: project.filaments.map((f, i) => ({ ...defaults("filament"), ...catalog.filamentValues[f], ...o.filaments[i] })),
  };
}
const snapshot = (): Project => structuredClone({ ...project, resolved: resolved(), objects: items.map((i) => i.model) });

function placed(it: Item): Float32Array {
  const t = it.model.transform;
  const r = t.rotate.map((d) => (d * Math.PI) / 180);
  const m = new Matrix4().makeRotationFromEuler(new Euler(r[0], r[1], r[2], "ZYX")).scale(new Vector3(...t.scale));
  const out = new Float32Array(it.local.length);
  const v = new Vector3();
  let low = Infinity;
  for (let i = 0; i < out.length; i += 3) {
    v.fromArray(it.local, i).applyMatrix4(m).toArray(out, i);
    low = Math.min(low, v.z);
  }
  for (let i = 0; i < out.length; i += 3) {
    out[i] += t.translate[0];
    out[i + 1] += t.translate[1];
    out[i + 2] -= low;
  }
  return out;
}
function measure(it: Item) {
  const p = placed(it);
  const [min, max] = [[Infinity, Infinity, Infinity], [-Infinity, -Infinity, -Infinity]];
  let vol = 0;
  for (let i = 0; i < p.length; i += 9) {
    for (let k = 0; k < 9; k++) {
      min[k % 3] = Math.min(min[k % 3], p[i + k]);
      max[k % 3] = Math.max(max[k % 3], p[i + k]);
    }
    const [a, b, c, d, e, f, g, h, j] = p.subarray(i, i + 9);
    vol += (a * (e * j - f * h) - b * (d * j - f * g) + c * (d * h - e * g)) / 6;
  }
  it.model.info = {
    triangles: p.length / 9,
    size: max.map((x, k) => x - min[k]) as [number, number, number],
    min: min as [number, number, number],
    max: max as [number, number, number],
    volume_mm3: Math.abs(vol),
    watertight: true,
    open_edges: 0,
    nonmanifold_edges: 0,
  };
}
function add(name: string, part: Part, local: Float32Array, translate: [number, number], slot = 1): Item {
  const it: Item = {
    model: { id: nextId++, name, slot, info: null as never, transform: { translate, rotate: [0, 0, 0], scale: [1, 1, 1] }, settings: {}, modifiers: [], lines: [] },
    part,
    local,
    paint: new Uint8Array(local.length / 9),
  };
  measure(it);
  items.push(it);
  return it;
}
const item = (id: unknown) => {
  const it = items.find((i) => i.model.id === id);
  if (!it) throw new Error("That model is no longer on the plate.");
  return it;
};

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
async function work(stages: string[], ms = 420) {
  cancelled = false;
  const speed = Number(query.get("speed") ?? 1);
  for (let i = 0; i < stages.length; i++)
    for (let k = 0; k < 6; k++) {
      progress = { stage: stages[i], fraction: (i + k / 6) / stages.length };
      await wait(ms / 6 / speed);
      if (cancelled) throw new Error("Cancelled.");
    }
  progress = { stage: "", fraction: 1 };
}

function safety(angle: number, azimuth: number, force: number) {
  const a = (angle * Math.PI) / 180;
  const dir = Math.cos(((azimuth - 20) * Math.PI) / 180);
  return (190 / Math.max(force, 1)) * (0.74 + 0.12 * dir * Math.sin(2 * a));
}
const totalForce = (lc: LoadCase) => lc.loads.reduce((s, l) => s + Math.hypot(...l.force), 0);

function analyze(lc: LoadCase): StrengthReport {
  const it = lc.object === undefined ? items[0] : item(lc.object);
  const h = lc.voxel ?? 1.5;
  const { min, max } = it.model.info;
  const [cx, cy] = it.model.transform.translate;
  const pos: number[] = [];
  const util: number[] = [];
  const disp: number[] = [];
  const s = resolved().process;
  const sf = safety(s.np_mode === "tilt" ? Number(s.np_angle) : 0, Number(s.np_azimuth), totalForce(lc));
  const span = max[0] - min[0];
  for (let x = min[0] + h / 2; x < max[0]; x += h)
    for (let y = min[1] + h / 2; y < max[1]; y += h) {
      const [lx, ly] = [x - cx, y - cy];
      if (!inside(it.part.outline, lx, ly) || it.part.holes.some((o) => inside(o, lx, ly))) continue;
      const top = it.part.top(lx, ly);
      const hole = Math.min(...[...it.part.holes.map((o) => Math.min(...o.map((p) => Math.hypot(p[0] - lx, p[1] - ly)))), 30]);
      for (let z = h / 2; z < top; z += h) {
        const u = (x - min[0]) / span;
        const bend = (1 - u) * Math.abs(z / top - 0.5) * 2 * (12 / top) ** 1.4;
        util.push((0.1 + 0.72 * bend + 0.35 * Math.exp(-hole / 2.2) * (0.4 + bend)) / sf);
        pos.push(x, y, z);
        disp.push(0, 0, -0.42 * u * u * (3 - u) * 0.5 * (totalForce(lc) / 120));
      }
    }
  const peak = util.reduce((m, v, i) => (v > util[m] ? i : m), 0);
  // The same number the sweep and the optimizer report.
  const scale = 1 / (util[peak] * sf);
  util.forEach((v, i) => (util[i] = v * scale));
  const factor = sf;
  return {
    safety_factor: factor,
    failure_mode: "tension across layers",
    case: lc.loads[0]?.case ?? 0,
    cases: [...new Set(lc.loads.map((l) => l.case))].map((c, i) => ({ case: c, safety_factor: factor * (1 + i * 0.7), failure_mode: "tension across layers", critical_point: pos.slice(peak * 3, peak * 3 + 3) as [number, number, number], max_displacement: 0.42 * (totalForce(lc) / 120) })),
    critical_point: pos.slice(peak * 3, peak * 3 + 3) as [number, number, number],
    max_displacement: 0.42 * (totalForce(lc) / 120),
    max_von_mises: 26 / factor,
    mass_g: (it.model.info.volume_mm3 / 1000) * 1.24 * 0.46,
    voxel: h,
    elements: util.length,
    iterations: 184,
    converged: true,
    warnings: [],
    hint: "The part pulls apart between layers near the large hole. More walls or turning the part on its side would help most.",
    cloud: { count: util.length, positions: encode(new Float32Array(pos)), utilization: encode(new Float32Array(util)), displacement: encode(new Float32Array(disp)) },
  };
}
function need(lc: LoadCase) {
  if (!lc.fixtures.length) throw new Error("Add at least one fixed face.");
  if (!lc.loads.length) throw new Error("Add at least one load.");
}

// eslint-disable-next-line @typescript-eslint/no-explicit-any
const methods: Record<string, (p: any) => unknown> = {
  "catalog.printers": () => catalog.printers,
  "catalog.filaments": () => catalog.filaments,
  "catalog.processes": () => catalog.processes,
  "catalog.packs": () => [],
  "settings.defs": () => ({ ...catalog.defs, local: ["enable_support", "wall_loops", "sparse_infill_density", "sparse_infill_pattern", "top_shell_layers", "seam_position", "fuzzy_skin"] }),
  "preset.list": () => [],
  "preset.sources": () => [{ name: "OrcaSlicer", path: "C:/Users/me/AppData/Roaming/OrcaSlicer/user", files: 12 }],
  "calibration.end": () => {
    if (project.calibrating) items = aside;
    project.calibrating = false;
    return snapshot();
  },
  "calibration.create": () => {
    if (!project.calibrating) aside = items;
    project.calibrating = true;
    items = [];
    add("Temperature tower", knob, meshOf(knob), [128, 128]);
    return { ...snapshot(), guide: "Each section is 5 °C cooler than the one below, starting at 230 °C. Use the temperature of the cleanest section." };
  },
  "printer.test": () => ({ ok: true, info: "Klipper is ready." }),
  "printer.send": async () => (await wait(600), { ok: true, name: "arm.gcode" }),
  "project.get": snapshot,
  "project.set": (p) => {
    if (p.printer && p.printer !== project.printer) {
      p = { process: "native/process/Balanced", ...p };
      if (!catalog.printers.some((x) => x.id === p.printer)) throw new Error(`Printer preset '${p.printer}' was not found.`);
    }
    Object.assign(project, structuredClone(p));
    while (project.overrides.filaments.length < project.filaments.length) project.overrides.filaments.push({});
    project.overrides.filaments.length = project.filaments.length;
    result = null;
    return snapshot();
  },
  "project.save": (p) => ({ path: p.path }),
  "project.new": () => {
    items = [];
    project.changes = [];
    project.calibrating = false;
    result = null;
    return snapshot();
  },
  "model.cut": () => {
    throw new Error("Sample data cannot be cut. Run the engine to use this tool.");
  },
  "project.open": snapshot,
  "model.load": (p) => {
    const name = String(p.name ?? p.path).split(/[\\/]/).pop()!;
    if (!p.data) return [add(name, knob, meshOf(knob), [128, 128])].map((i) => i.model);
    if (!/\.stl$/i.test(name)) throw new Error(`${name}: the mock only reads STL files.`);
    const g = new STLLoader().parse(bytes(p.data).buffer);
    g.computeBoundingBox();
    const c = g.boundingBox!.getCenter(new Vector3());
    g.translate(-c.x, -c.y, -g.boundingBox!.min.z);
    return [add(name, knob, new Float32Array(g.toNonIndexed().attributes.position.array), [128, 128])].map((i) => i.model);
  },
  "model.mesh": (p) => ({ positions: encode(placed(item(p.id))), paint: encode(item(p.id).paint) }),
  "model.update": (p) => {
    const it = item(p.id);
    if (p.name) it.model.name = p.name;
    if (p.slot) it.model.slot = p.slot;
    if (p.settings) it.model.settings = structuredClone(p.settings);
    if (p.modifiers) it.model.modifiers = structuredClone(p.modifiers);
    if (p.transform) it.model.transform = structuredClone(p.transform as Transform);
    measure(it);
    result = null;
    return it.model;
  },
  "model.paint": (p) => {
    const it = item(p.id);
    for (const t of p.triangles) it.paint[t] = p.slot;
    result = null;
    return it.model;
  },
  "model.duplicate": (p) => {
    const it = item(p.id);
    const [x, y] = it.model.transform.translate;
    const copy = add(it.model.name, it.part, it.local, [x, y + it.model.info.size[1] + 6], it.model.slot);
    copy.model.transform = { ...structuredClone(it.model.transform), translate: [x, y + it.model.info.size[1] + 6] };
    copy.paint = it.paint.slice();
    measure(copy);
    return items.map((i) => i.model);
  },
  "model.remove": (p) => {
    items = items.filter((i) => i.model.id !== p.id);
    return items.map((i) => i.model);
  },
  "model.arrange": () => {
    const pr = resolved().printer;
    const total = items.reduce((s, i) => s + i.model.info.size[1] + 6, -6);
    let y = Number(pr.bed_origin_y) + Number(pr.bed_y) / 2 - total / 2;
    for (const i of items) {
      i.model.transform.translate = [Number(pr.bed_origin_x) + Number(pr.bed_x) / 2, y + i.model.info.size[1] / 2];
      y += i.model.info.size[1] + 6;
      measure(i);
    }
    return items.map((i) => i.model);
  },
  "model.orient": (p) => {
    const it = item(p.id);
    it.model.transform.rotate = p.triangle === undefined ? [0, 0, it.model.transform.rotate[2]] : [90, 0, 0];
    measure(it);
    return it.model;
  },
  "slice.run": async () => {
    if (!items.length) throw new Error("Add a model before slicing.");
    await work(["Building layer field", "Slicing", "Walls", "Infill", "Planning toolpaths", "Checking collisions"]);
    const r = resolved();
    const g = generate(items, r.process, project.changes, Number(query.get("segments") ?? 0));
    result = { summary: summarize(g, r.process, r.filaments, project.changes, query.has("collide")), preview: g.preview };
    return result.summary;
  },
  "slice.summary": () => result?.summary ?? null,
  "slice.preview": () => {
    if (!result) throw new Error("Slice the plate first.");
    return result.preview;
  },
  "slice.export": (p) => ({ path: p.path, bytes: 1843200 }),
  "strength.analyze": async (lc) => {
    need(lc);
    await work(["Voxelizing", "Assembling", "Solving"]);
    return analyze(lc);
  },
  "strength.sweep": async (lc) => {
    need(lc);
    const angles: number[] = lc.angles ?? [-30, -20, -10, 0, 10, 20, 30];
    const azimuths: number[] = lc.azimuths ?? [0, 90];
    await work(angles.map((a) => `Solving ${a}°`), 260);
    const row = (mode: string, angle: number, azimuth: number, k = 1): SweepRow => {
      const got = Math.sign(angle) * Math.min(14, Math.abs(angle));
      return { angle, azimuth, mode, safety_factor: safety(mode === "tilt" ? got : 0, azimuth, totalForce(lc)) * k, printable: got === angle, limited_angle: Math.abs(got), verified: angle === 0 };
    };
    const rows = [
      row("planar", 0, 0),
      ...angles.filter((a) => a).flatMap((a) => [...azimuths.map((z) => row("tilt", a, z)), row("cone", a, 0, 0.98), row("wave", a, 0, 1 + Math.min(14, Math.abs(a)) / 400)]),
    ];
    return { rows, best: rows.reduce((m, r) => (r.safety_factor > m.safety_factor ? r : m)), notes: ["Unverified rows reuse the planar stress field and are approximate."] };
  },
  "strength.optimize": async (lc) => {
    need(lc);
    await work(["Baseline", "Tilt candidates", "Wave candidates", "Freeform search", "Wall and infill search"], 700);
    const base = safety(0, 0, totalForce(lc));
    const c = (label: string, mode: string, angle: number, k: number, settings: Values = {}) => ({ label, mass_g: 21.8 * (1 + Object.keys(settings).length * 0.12), max_slope_deg: angle, field: { mode, angle, azimuth: 20, wave_amplitude: 0.6, wave_length: 12, poly: [], max_angle: 30 }, settings, lines: [] as LineZone[], safety_factor: base * k });
    const best = c("Tilt with 5 walls", "tilt", 12, 1.62, { wall_loops: 5, sparse_infill_density: 25 });
    best.lines = [{ z: [0, 7], angles: [22.5, 22.5, 22.5, 112.5] }, { z: [7, 30], angles: [45, 135] }];
    return {
      baseline: c("Current settings", "planar", 0, 1),
      candidates: [c("Wave", "wave", 0, 1.03), c("Tilt", "tilt", 12, 1.05), c("Cone", "cone", 8, 1.01), c("5 walls", "planar", 0, 1.55, { wall_loops: 5 }), best],
      best,
      gain: 1.62,
      orientations: (["+z", "-z", "+x", "-x", "+y", "-y"] as const).map((up, i) => ({ up, safety_factor: base * [1, 1, 0.8, 0.8, 1.9, 1.9][i] })),
      notes: ["Two extra walls gave more strength than the same mass of infill."],
    };
  },
  progress: () => progress,
  cancel: () => {
    cancelled = true;
    return null;
  },
};

if (!query.has("empty")) {
  add("Suspension arm.stl", bracket, meshOf(bracket), [126, 112]);
  add("Domed knob.stl", knob, meshOf(knob), [112, 165]);
}
if (query.has("colors")) {
  project.filaments = ["native/filament/PLA", "native/filament/PETG", "native/filament/PLA"];
  project.overrides.filaments = [{}, { filament_colour: "#E8663C" }, { filament_colour: "#F2F0E8" }];
  project.overrides.process = { color_change_mode: "manual", np_mode: "conformal" };
  project.changes = [{ z: 5, slot: 2 }, { z: 9.6, slot: 3 }, { z: 12, pause: true, message: "Insert the bearing" }];
}

export const mockTransport: Transport = async (method, params) => {
  const f = methods[method];
  if (!f) throw new Error(`Unknown method '${method}'.`);
  if (method !== "progress") await wait(12);
  return structuredClone(await f(params ?? {}));
};
