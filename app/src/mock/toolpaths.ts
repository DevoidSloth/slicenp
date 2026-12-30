import { encode } from "../api/b64";
import type { Change, Model, RawPreview, Summary, Values } from "../api/types";
import { inside, offset, type P, type Part } from "./parts";

const ROLES = ["travel", "outer_wall", "inner_wall", "top_surface", "bottom_surface", "internal_solid_infill", "sparse_infill"];
const SPEED = [300, 150, 230, 120, 90, 200, 240];
type Role = 0 | 1 | 2 | 3 | 4 | 5 | 6;

/** The layer shape the mock pretends to print, already limited to what a stock toolhead clears. */
export function field(s: Values, part: Part): { g: (x: number, y: number) => number; slope: number; limited: number } {
  const rad = Math.PI / 180;
  const want = Number(s.np_angle);
  const a = Math.max(-9, Math.min(9, want));
  const az = Number(s.np_azimuth) * rad;
  switch (s.np_mode) {
    case "tilt":
      return { g: (x, y) => Math.tan(a * rad) * (x * Math.cos(az) + y * Math.sin(az)), slope: Math.abs(a), limited: want ? a / want : 1 };
    case "cone":
      return { g: (x, y) => Math.tan(a * rad) * Math.hypot(x, y), slope: Math.abs(a), limited: want ? a / want : 1 };
    case "wave": {
      const k = (2 * Math.PI) / Number(s.np_wave_length);
      const amp = Number(s.np_wave_amplitude);
      return { g: (x, y) => amp * Math.sin(x * k) * Math.sin(y * k), slope: Math.atan(amp * k) / rad, limited: 1 };
    }
    case "conformal":
    case "top_surface":
    case "freeform": {
      const m = part.top(-8, 0);
      return { g: (x, y) => part.top(x, y) - m, slope: 14.6, limited: 0.94 };
    }
    default:
      return { g: () => 0, slope: 0, limited: 1 };
  }
}

export function generate(objects: { model: Model; part: Part }[], s: Values, changes: Change[], minSegments: number) {
  const lh = Number(s.layer_height);
  const w = 0.45;
  const walls = Number(s.wall_loops);
  const density = Number(s.sparse_infill_density) / 100;
  const cols = { start: [] as number[], end: [] as number[], width: [] as number[], height: [] as number[], speed: [] as number[], role: [] as number[], slot: [] as number[], layer: [] as number[] };
  const layerZ: number[] = [];
  let slope = 0;
  let limited = 1;
  let swaps = 0;
  let last = 0;
  let pos: [number, number, number] = [0, 0, 5];
  const plans = objects.map(({ model, part }) => {
    const f = field(s, part);
    slope = Math.max(slope, f.slope);
    limited = Math.min(limited, f.limited);
    const { translate, scale, rotate } = model.transform;
    const [c, n] = [Math.cos((rotate[2] * Math.PI) / 180), Math.sin((rotate[2] * Math.PI) / 180)];
    const place = (x: number, y: number, z: number): [number, number, number] => [
      translate[0] + c * x * scale[0] - n * y * scale[1],
      translate[1] + n * x * scale[0] + c * y * scale[1],
      z * scale[2],
    ];
    let hi = 0;
    for (const [x, y] of part.outline) hi = Math.max(hi, part.top(x, y) - f.g(x, y));
    for (let x = -60; x <= 60; x += 2) for (let y = -25; y <= 25; y += 2) if (inside(part.outline, x, y)) hi = Math.max(hi, part.top(x, y) - f.g(x, y));
    return { model, part, f, place, hi };
  });
  const top = Math.max(0, ...plans.map((p) => p.hi));
  for (let li = 0, zeta = lh; zeta < top + lh; li++, zeta += lh) {
    layerZ.push(+zeta.toFixed(3));
    for (const { model, part, f, place, hi } of plans) {
      if (zeta > hi + lh / 2) continue;
      const change = changes.filter((c) => c.slot && c.z <= zeta).sort((a, b) => b.z - a.z)[0];
      const slot = change?.slot ?? model.slot;
      if (last && slot !== last) swaps++;
      last = slot;
      const at = (x: number, y: number) => {
        const z = zeta + f.g(x, y);
        const t = part.top(x, y);
        return z < lh * 0.3 || z > t + lh * 0.45 ? null : ([x, y, Math.min(z, t)] as const);
      };
      const push = (a: [number, number, number], b: [number, number, number], role: Role) => {
        cols.start.push(...a);
        cols.end.push(...b);
        cols.width.push(role ? w : 0);
        cols.height.push(role ? Math.min(lh, Math.max(0.06, b[2])) : 0);
        const climb = Math.abs(b[2] - a[2]) / (Math.hypot(b[0] - a[0], b[1] - a[1]) || 1);
        cols.speed.push(li === 0 && role ? 50 : SPEED[role] * (1 - Math.min(0.6, climb * 1.8)));
        cols.role.push(role);
        cols.slot.push(slot);
        cols.layer.push(li);
        pos = b;
      };
      const line = (path: P[], role: Role) => {
        let from: [number, number, number] | null = null;
        for (let i = 0; i + 1 < path.length; i++) {
          const [a, b] = [path[i], path[i + 1]];
          const n = Math.max(1, Math.ceil(Math.hypot(b[0] - a[0], b[1] - a[1]) / 1.5));
          for (let k = i ? 1 : 0; k <= n; k++) {
            const q = at(a[0] + ((b[0] - a[0]) * k) / n, a[1] + ((b[1] - a[1]) * k) / n);
            const p = q && place(...q);
            if (p && from) push(from, p, role);
            else if (p && Math.hypot(p[0] - pos[0], p[1] - pos[1]) > 0.8) {
              const up = Math.max(pos[2], p[2]) + 0.4;
              push(pos, [pos[0], pos[1], up], 0);
              push(pos, [p[0], p[1], up], 0);
              push(pos, p, 0);
            }
            from = p;
          }
        }
      };
      const loop = (r: P[], role: Role) => line([...r, r[0]], role);
      for (let i = walls - 1; i >= 0; i--) {
        loop(offset(part.outline, w * (i + 0.5)), i ? 2 : 1);
        for (const h of part.holes) loop(offset(h, -w * (i + 0.5)), i ? 2 : 1);
      }
      const edge = [offset(part.outline, w * walls), ...part.holes.map((h) => offset(h, -w * walls))];
      const bottom = zeta <= lh * Number(s.bottom_shell_layers) + 1e-6;
      const nearTop = (x: number, y: number) => part.top(x, y) - (zeta + f.g(x, y)) < lh * Number(s.top_shell_layers);
      const solid = bottom || nearTop(part.outline[0][0] * 0.5, 0) || nearTop(0, 0);
      const role: Role = li === 0 ? 4 : solid ? (zeta > hi - lh * 1.5 ? 3 : 5) : 6;
      if (!solid && density <= 0) continue;
      const gap = solid ? w : w / density;
      const angle = ((li % 2 ? -45 : 45) * Math.PI) / 180;
      const [ca, sa] = [Math.cos(angle), Math.sin(angle)];
      const rot = edge.map((r) => r.map(([x, y]) => [x * ca + y * sa, -x * sa + y * ca] as P));
      let flip = false;
      for (let v = -70; v < 70; v += gap) {
        const xs: number[] = [];
        for (const r of rot)
          for (let i = 0, j = r.length - 1; i < r.length; j = i++)
            if (r[i][1] > v !== r[j][1] > v) xs.push(r[i][0] + ((v - r[i][1]) / (r[j][1] - r[i][1])) * (r[j][0] - r[i][0]));
        xs.sort((a, b) => a - b);
        for (let i = 0; i + 1 < xs.length; i += 2) {
          const n = Math.max(1, Math.round((xs[i + 1] - xs[i]) / 1.4));
          const path: P[] = Array.from({ length: n + 1 }, (_, k) => {
            const u = xs[i] + ((xs[i + 1] - xs[i]) * k) / n;
            const o = role === 6 && k > 0 && k < n ? Math.sin(u * 0.9 + zeta * 1.2) * Math.min(1.1, gap * 0.35) : 0;
            return [u * ca - (v + o) * sa, u * sa + (v + o) * ca];
          });
          line(flip ? path.reverse() : path, role);
          flip = !flip;
        }
      }
    }
  }
  // ?segments=2000000 repeats the plate to stress the renderer.
  const base = cols.role.length;
  const copies = base ? Math.max(1, Math.ceil(minSegments / base)) : 1;
  const n = base * copies;
  const wide = Math.ceil(Math.sqrt(copies));
  const tile = (src: number[], k: number) => {
    const out = new Float32Array(n * k);
    for (let c = 0; c < copies; c++) {
      out.set(src, c * base * k);
      if (k === 3 && c) for (let i = 0; i < base; i++) {
        out[(c * base + i) * 3] += (c % wide) * 30;
        out[(c * base + i) * 3 + 1] += Math.floor(c / wide) * 30;
      }
    }
    return encode(out);
  };
  const ints = <T extends Uint8Array | Uint32Array>(out: T, src: number[]) => {
    for (let c = 0; c < copies; c++) out.set(src, c * base);
    return encode(out);
  };
  const preview: RawPreview = {
    count: n,
    start: tile(cols.start, 3),
    end: tile(cols.end, 3),
    width: tile(cols.width, 1),
    height: tile(cols.height, 1),
    speed: tile(cols.speed, 1),
    role: ints(new Uint8Array(n), cols.role),
    slot: ints(new Uint8Array(n), cols.slot),
    layer: ints(new Uint32Array(n), cols.layer),
    roles: ROLES,
    layer_z: layerZ,
  };
  const time: Record<string, number> = {};
  const vol: Record<number, number> = {};
  for (let i = 0; i < base; i++) {
    const l = Math.hypot(cols.end[i * 3] - cols.start[i * 3], cols.end[i * 3 + 1] - cols.start[i * 3 + 1], cols.end[i * 3 + 2] - cols.start[i * 3 + 2]);
    const r = ROLES[cols.role[i]];
    time[r] = (time[r] ?? 0) + l / (cols.speed[i] * 0.7);
    if (cols.role[i]) vol[cols.slot[i]] = (vol[cols.slot[i]] ?? 0) + l * w * lh;
  }
  return { preview, time, vol, slope, limited, swaps, layers: layerZ.length } satisfies Record<string, unknown> & { preview: RawPreview };
}
export type Generated = ReturnType<typeof generate>;

export function summarize(g: Generated, s: Values, filaments: Values[], changes: Change[], collide: boolean): Summary {
  const filament = Object.entries(g.vol).map(([slot, v]) => {
    const f = filaments[+slot - 1] ?? {};
    const grams = (v / 1000) * Number(f.filament_density ?? 1.24);
    return { slot: +slot, mm: v / 2.405, g: grams, cost: (grams / 1000) * Number(f.filament_cost ?? 20) };
  });
  const manual = s.color_change_mode === "manual";
  const collisions = collide ? [{ x: 128, y: 131, z: 14.2, depth: 0.41, layer: 70 }, { x: 121, y: 126, z: 15.6, depth: 0.18, layer: 77 }] : [];
  const warnings = [];
  if (g.limited < 1) warnings.push(`Layer slope was reduced to ${g.slope.toFixed(1)}° so the toolhead clears the part.`);
  if (collisions.length) warnings.push("The toolhead touches the part. Lower the slope, or measure nozzle protrusion in the printer settings.");
  return {
    layers: g.layers,
    time_s: Object.values(g.time).reduce((a, b) => a + b, 0) + 240,
    filament,
    cost: filament.reduce((a, b) => a + b.cost, 0),
    changes: g.swaps,
    manual_pauses: (manual ? g.swaps : 0) + changes.filter((c) => c.pause && !(manual && c.slot)).length,
    warnings,
    field: { mode: String(s.np_mode), limited: g.limited, max_slope_deg: g.slope },
    collisions,
    can_export: !collisions.length || s.np_collision_policy === "warn",
    time_by_role: g.time,
  };
}
