// Sample parts for the mock backend: outlines with holes, extruded under a curved top surface.
import { ShapeUtils, Vector2 } from "three";

export type P = [number, number];
export interface Part {
  name: string;
  outline: P[];
  holes: P[][];
  top: (x: number, y: number) => number;
}

const arc = (cx: number, cy: number, r: number, a0: number, a1: number, n: number): P[] =>
  Array.from({ length: n + 1 }, (_, i) => {
    const a = a0 + ((a1 - a0) * i) / n;
    return [cx + r * Math.cos(a), cy + r * Math.sin(a)];
  });
const circle = (cx: number, cy: number, r: number, n = 40) => arc(cx, cy, r, 0, 2 * Math.PI, n).slice(0, -1);
const { PI } = Math;

export const bracket: Part = {
  name: "Suspension arm",
  outline: [...arc(38, 0, 15, -PI / 2, PI / 2, 24), ...arc(-34, 0, 21, PI / 2, (3 * PI) / 2, 32)],
  holes: [circle(38, 0, 6), circle(-34, 0, 9), ...[-8, 12].map((x) => circle(x, 0, 6.5, 6))],
  top: (x, y) => 8 + 9 * Math.exp(-(((x + 8) / 34) ** 2)) - 0.006 * y * y,
};
export const knob: Part = {
  name: "Domed knob",
  outline: Array.from({ length: 120 }, (_, i) => {
    const a = (i / 120) * 2 * PI;
    const r = 17 + 1.6 * Math.cos(a * 8);
    return [r * Math.cos(a), r * Math.sin(a)] as P;
  }),
  holes: [],
  top: (x, y) => 6 + Math.sqrt(Math.max(0, 23 * 23 - x * x - y * y)) - 9,
};

/** Non-indexed triangle corners. Triangles are split evenly, which keeps shared edges matched. */
export function meshOf(p: Part, splits = 3): Float32Array {
  const v = (q: P) => new Vector2(q[0], q[1]);
  const all = [p.outline, ...p.holes].flat();
  let tris = ShapeUtils.triangulateShape(p.outline.map(v), p.holes.map((h) => h.map(v))).map((t) => t.map((i) => all[i]) as [P, P, P]);
  const mid = (a: P, b: P): P => [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
  for (let s = 0; s < splits; s++)
    tris = tris.flatMap(([a, b, c]) => {
      const [ab, bc, ca] = [mid(a, b), mid(b, c), mid(c, a)];
      return [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] as [P, P, P][];
    });
  const out: number[] = [];
  for (const [a, b, c] of tris) {
    const ccw = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0;
    const [q, r] = ccw ? [b, c] : [c, b];
    for (const k of [a, q, r]) out.push(k[0], k[1], p.top(k[0], k[1]));
    for (const k of [a, r, q]) out.push(k[0], k[1], 0);
  }
  const n = 2 ** splits;
  for (const [i, ring] of [p.outline, ...p.holes].entries()) {
    const ccw = ShapeUtils.area(ring.map(v)) > 0;
    const pts = ccw === (i === 0) ? ring : [...ring].reverse();
    pts.forEach((a, j) => {
      const b = pts[(j + 1) % pts.length];
      for (let k = 0; k < n; k++) {
        const at = (t: number): P => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        const [s, e] = [at(k / n), at((k + 1) / n)];
        const [zs, ze] = [p.top(...s), p.top(...e)];
        out.push(...s, 0, ...e, 0, ...e, ze, ...s, 0, ...e, ze, ...s, zs);
      }
    });
  }
  return new Float32Array(out);
}

export function inside(ring: P[], x: number, y: number): boolean {
  let c = false;
  for (let i = 0, j = ring.length - 1; i < ring.length; j = i++) {
    const [a, b] = [ring[i], ring[j]];
    if (a[1] > y !== b[1] > y && x < ((b[0] - a[0]) * (y - a[1])) / (b[1] - a[1]) + a[0]) c = !c;
  }
  return c;
}

/** Moves a ring along its vertex normals; positive shrinks an outline. Good enough for sample data. */
export function offset(ring: P[], d: number): P[] {
  const n = ring.length;
  const s = Math.sign(ShapeUtils.area(ring.map(([x, y]) => new Vector2(x, y))));
  return ring.map((p, i) => {
    const [a, b] = [ring[(i + n - 1) % n], ring[(i + 1) % n]];
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const l = Math.hypot(dx, dy) || 1;
    return [p[0] - (dy / l) * d * s, p[1] + (dx / l) * d * s];
  });
}
