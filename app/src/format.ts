import type { Def, Value } from "./api/types";

export function duration(s: number): string {
  const m = Math.round(s / 60);
  if (s < 60) return `${Math.round(s)} s`;
  const [d, h, min] = [Math.floor(m / 1440), Math.floor((m % 1440) / 60), m % 60];
  return [d && `${d} d`, h && `${h} h`, min && `${min} min`].filter(Boolean).join(" ") || "0 min";
}
export const mm = (x: number, digits = 1) => `${x.toFixed(digits)} mm`;
export const trim = (x: number, digits = 3) => String(+x.toFixed(digits));
export const count = (n: number) => n.toLocaleString("en-US");
export const plural = (n: number, one: string, many = one + "s") => `${count(n)} ${n === 1 ? one : many}`;

const NAMES: Record<string, string> = {
  adaptivecubic: "Adaptive cubic",
  supportcubic: "Support cubic",
  quartercubic: "Quarter cubic",
  alignedrectilinear: "Aligned rectilinear",
  zigzag: "Zigzag",
  "tri-hexagon": "Tri-hexagon",
  "3dhoneycomb": "3D honeycomb",
  tpmsd: "TPMS diamond",
  tpmsp: "TPMS Schwarz P",
  crosshatch: "Cross hatch",
  hilbertcurve: "Hilbert curve",
  archimedeanchords: "Archimedean chords",
  octagramspiral: "Octagram spiral",
  monotonicline: "Monotonic line",
  "normal(auto)": "Normal",
  "tree(auto)": "Tree",
  auto_brim: "Automatic",
  outer_only: "Outer only",
  no_brim: "None",
  allwalls: "All walls",
  auto: "Automatic",
  layer: "Between layers only",
  any: "Anywhere",
  error: "Block export",
  warn: "Warn only",
  marlin: "Marlin (legacy)",
  marlin2: "Marlin 2",
  bambu: "Bambu Lab",
  reprapfirmware: "RepRapFirmware",
  makerware: "MakerWare",
  ultimaker: "UltiMaker",
};
export function optionName(o: string): string {
  if (NAMES[o]) return NAMES[o];
  const s = o.replaceAll("_", " ").replaceAll("/", " / ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}
export const roleName = (r: string) => {
  const s = r.replaceAll("_", " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
};
export function show(d: Def, v: Value): string {
  if (d.kind === "bool") return v ? "On" : "Off";
  if (d.kind === "enum") return optionName(String(v));
  return d.unit ? `${v} ${d.unit}` : String(v);
}
