// Shapes of the Session API. The contract is the table in docs/architecture.md.

export type Level = "simple" | "advanced" | "expert";
export type Value = string | number | boolean;
export type Values = Record<string, Value>;
export type Vec3 = [number, number, number];

export interface Def {
  key: string;
  kind: "float" | "int" | "bool" | "string" | "enum";
  default: Value;
  level: Level;
  category: string;
  group: string;
  label: string;
  unit: string;
  min: number | null;
  max: number | null;
  options: string[];
  tip: string;
}
export type Scope = "process" | "filament" | "printer";
/** `local` lists the print settings that one object or region may change. */
export type Defs = Record<Scope, Def[]> & { local: string[] };

export interface PrinterRef {
  id: string;
  vendor: string;
  model: string;
  nozzle: number;
  name: string;
  source: string;
}
export interface PresetRef {
  id: string;
  name: string;
  kind: string;
  source: string;
  note: string;
  default: boolean;
}
export interface UserPreset {
  id: string;
  kind: Scope;
  name: string;
  base: string;
  values: Values;
}
export interface PresetSource {
  name: string;
  path: string;
  files: number;
}
export interface ImportReport {
  imported: string[];
  skipped: { file: string; reason: string }[];
  /** Parents that were missing and what stands in for them. */
  notes: string[];
}
export interface PackRef {
  id: string;
  name: string;
  source: string;
  license: string;
  vendors: number;
}

export interface Transform {
  translate: [number, number];
  rotate: Vec3;
  scale: Vec3;
}
export interface ModelInfo {
  triangles: number;
  size: Vec3;
  min: Vec3;
  max: Vec3;
  volume_mm3: number;
  watertight: boolean;
  open_edges: number;
  nonmanifold_edges: number;
}
export interface Model {
  id: number;
  name: string;
  slot: number;
  info: ModelInfo;
  transform: Transform;
  settings: Values;
  modifiers: Modifier[];
  /** Directions of the solid lines, relative to the object's place on the plate. */
  lines: LineZone[];
}
export interface LineZone {
  z: [number, number];
  area?: [number, number, number, number];
  /** Degrees from the x axis, one per layer, repeated upwards. */
  angles?: number[];
  /** Lines follow the outline instead. */
  outline?: boolean;
}
export type Purpose = "settings" | "support_enforcer" | "support_blocker" | "seam_enforcer" | "seam_blocker";
/** Relative to the object's place on the plate, z from the bed. A cylinder's center is its base. */
export type Volume =
  | { height: { from: number; to: number } }
  | { box: { min: Vec3; max: Vec3 } }
  | { cylinder: { center: Vec3; radius: number; height: number } }
  | { sphere: { center: Vec3; radius: number } }
  | { facets: { triangles: number[] } };
export interface Modifier {
  name: string;
  purpose: Purpose;
  volume: Volume;
  settings: Values;
  slot?: number | null;
}
export type CalibrationKind = "temperature_tower" | "flow" | "pressure_advance" | "max_flow" | "retraction";
export type HostKind = "moonraker" | "octoprint" | "prusalink";
export interface PrinterHost {
  kind: HostKind;
  url: string;
  api_key: string;
}
export interface Change {
  z: number;
  slot?: number;
  pause?: boolean;
  message?: string;
  /** Extra G-code sent at this height. */
  gcode?: string;
  /** Retraction length from this height on, used by the retraction test. */
  retraction?: number;
}
export interface Scoped {
  printer: Values;
  process: Values;
  filaments: Values[];
}
export interface Project {
  printer: string;
  process: string;
  filaments: string[];
  overrides: Scoped;
  resolved: Scoped;
  changes: Change[];
  objects: Model[];
  /** A test print is on the plate and the user's own work is set aside. */
  calibrating: boolean;
}
export type ProjectPatch = Partial<Pick<Project, "printer" | "process" | "filaments" | "overrides" | "changes">>;

export interface Summary {
  layers: number;
  time_s: number;
  filament: { slot: number; mm: number; g: number; cost: number }[];
  cost: number;
  changes: number;
  manual_pauses: number;
  warnings: string[];
  field: { mode: string; limited: number; max_slope_deg: number };
  collisions: { x: number; y: number; z: number; depth: number; layer: number }[];
  can_export: boolean;
  time_by_role: Record<string, number>;
}
export interface RawPreview {
  count: number;
  start: string;
  end: string;
  width: string;
  height: string;
  speed: string;
  role: string;
  slot: string;
  layer: string;
  roles: string[];
  layer_z: number[];
}
export interface Preview {
  count: number;
  start: Float32Array;
  end: Float32Array;
  width: Float32Array;
  height: Float32Array;
  speed: Float32Array;
  role: Uint8Array;
  slot: Uint8Array;
  layer: Uint32Array;
  roles: string[];
  layerZ: number[];
}

export type Face = "+x" | "-x" | "+y" | "-y" | "+z" | "-z";
export type Pick3 = { face: Face } | { box: { min: Vec3; max: Vec3 } } | { sphere: { center: Vec3; radius: number } } | { surface: { triangle: number; curved: boolean } };
export interface LoadCase {
  fixtures: Pick3[];
  /** Loads with the same case act together. */
  loads: { pick: Pick3; force: Vec3; case: number }[];
  voxel?: number;
  object?: number;
}
export interface StrengthReport {
  safety_factor: number;
  failure_mode: string;
  /** The load case the rest of the report is about: the one with the lowest safety factor. */
  case: number;
  cases: { case: number; safety_factor: number; failure_mode: string; critical_point: Vec3; max_displacement: number }[];
  critical_point: Vec3;
  max_displacement: number;
  max_von_mises: number;
  mass_g: number;
  voxel: number;
  elements: number;
  iterations: number;
  converged: boolean;
  hint: string;
  warnings: string[];
  cloud: { count: number; positions: string; utilization: string; displacement: string };
}
export interface SweepRow {
  angle: number;
  azimuth: number;
  mode: string;
  /** For shapes that are not printable, this belongs to the reachable angle in `limited_angle`. */
  safety_factor: number;
  printable: boolean;
  limited_angle: number;
  /** Solved in full rather than estimated from the planar stress field. */
  verified: boolean;
}
export interface Sweep {
  rows: SweepRow[];
  best: SweepRow;
  notes: string[];
}
export interface Candidate {
  label: string;
  field: Record<string, unknown>;
  settings: Values;
  /** In plate coordinates. */
  lines: LineZone[];
  safety_factor: number;
  mass_g: number;
  max_slope_deg: number;
}
export interface Optimized {
  baseline: Candidate;
  candidates: Candidate[];
  best: { field: Record<string, unknown>; settings: Values; lines?: LineZone[]; safety_factor: number };
  gain: number;
  /** Safety factor with each side of the part facing up. */
  orientations: { up: Face; safety_factor: number }[];
  notes: string[];
}
export interface Progress {
  stage: string;
  fraction: number;
}
