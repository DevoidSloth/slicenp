import type { Pick3, Vec3 } from "../api/types";

/** Which triangles share edges, built on first use because it needs every vertex welded. */
export class Regions {
  private near: Int32Array;
  readonly normals: Float32Array;
  readonly areas: Float32Array;

  constructor(readonly p: Float32Array) {
    const n = p.length / 9;
    this.normals = new Float32Array(n * 3);
    this.areas = new Float32Array(n);
    const ids = new Uint32Array(n * 3);
    const verts = new Map<string, number>();
    for (let i = 0; i < n * 3; i++) {
      const k = `${Math.round(p[i * 3] * 1e3)},${Math.round(p[i * 3 + 1] * 1e3)},${Math.round(p[i * 3 + 2] * 1e3)}`;
      let v = verts.get(k);
      if (v === undefined) verts.set(k, (v = verts.size));
      ids[i] = v;
    }
    this.near = new Int32Array(n * 3).fill(-1);
    const edges = new Map<number, number>();
    const N = verts.size;
    for (let t = 0; t < n; t++) {
      const o = t * 9;
      const [ax, ay, az] = [p[o + 3] - p[o], p[o + 4] - p[o + 1], p[o + 5] - p[o + 2]];
      const [bx, by, bz] = [p[o + 6] - p[o], p[o + 7] - p[o + 1], p[o + 8] - p[o + 2]];
      const [x, y, z] = [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx];
      const l = Math.hypot(x, y, z);
      this.areas[t] = l / 2;
      if (l > 0) this.normals.set([x / l, y / l, z / l], t * 3);
      for (let e = 0; e < 3; e++) {
        const [a, b] = [ids[t * 3 + e], ids[t * 3 + ((e + 1) % 3)]];
        const key = Math.min(a, b) * N + Math.max(a, b);
        const other = edges.get(key);
        if (other === undefined) edges.set(key, t * 3 + e);
        else {
          this.near[t * 3 + e] = Math.floor(other / 3);
          this.near[other] = t;
          edges.delete(key);
        }
      }
    }
  }

  private dot(a: number, b: number) {
    const n = this.normals;
    return n[a * 3] * n[b * 3] + n[a * 3 + 1] * n[b * 3 + 1] + n[a * 3 + 2] * n[b * 3 + 2];
  }

  /** The flat face around a triangle, or with `curved` everything reachable without crossing a sharp edge. */
  grow(seed: number, curved: boolean): number[] {
    const seen = new Set([seed]);
    const out = [seed];
    for (let i = 0; i < out.length; i++)
      for (let e = 0; e < 3; e++) {
        const t = this.near[out[i] * 3 + e];
        if (t < 0 || seen.has(t)) continue;
        if (curved ? this.dot(out[i], t) > 0.86 : this.dot(seed, t) > 0.9995) {
          seen.add(t);
          out.push(t);
        }
      }
    return out;
  }

  /** Turns a region into the backend's terms: a whole side of the part if it is one, otherwise its box. */
  pick(tris: number[], voxel: number): { pick: Pick3; label: string; anchor: Vec3 } {
    const { p, areas, normals } = this;
    const min: Vec3 = [Infinity, Infinity, Infinity];
    const max: Vec3 = [-Infinity, -Infinity, -Infinity];
    const c: Vec3 = [0, 0, 0];
    const mean: Vec3 = [0, 0, 0];
    let area = 0;
    for (const t of tris) {
      area += areas[t];
      for (let k = 0; k < 9; k++) {
        const v = p[t * 9 + k];
        min[k % 3] = Math.min(min[k % 3], v);
        max[k % 3] = Math.max(max[k % 3], v);
        c[k % 3] += (v * areas[t]) / 3;
      }
      for (let k = 0; k < 3; k++) mean[k] += normals[t * 3 + k] * areas[t];
    }
    const anchor = c.map((x) => x / (area || 1)) as Vec3;
    for (let axis = 0; axis < 3; axis++) {
      const s = Math.sign(mean[axis]);
      if (Math.abs(mean[axis]) < 0.9995 * area) continue;
      let [edge, side] = [-Infinity, 0];
      for (let i = axis; i < p.length; i += 3) edge = Math.max(edge, p[i] * s);
      for (let t = 0; t < areas.length; t++) if (normals[t * 3 + axis] * s > 0.9995 && p[t * 9 + axis] * s > edge - 1e-3) side += areas[t];
      if (Math.max(max[axis] * s, min[axis] * s) > edge - 1e-3 && area > side * 0.99)
        return {
          pick: { face: ((s > 0 ? "+" : "-") + "xyz"[axis]) as "+x" },
          label: [["Right side", "Left side"], ["Back side", "Front side"], ["Top", "Bottom"]][axis][s > 0 ? 0 : 1],
          anchor,
        };
    }
    // Voxel centres sit up to one voxel away from the true surface.
    const pad = voxel * 0.6;
    const size = max.map((x, i) => (x - min[i]).toFixed(0)).join(" × ");
    const flat = Math.hypot(...mean) > 0.999 * area;
    return {
      pick: { box: { min: min.map((x) => x - pad) as Vec3, max: max.map((x) => x + pad) as Vec3 } },
      label: `${flat ? "Flat face" : "Curved face"}, ${size} mm`,
      anchor,
    };
  }
}
