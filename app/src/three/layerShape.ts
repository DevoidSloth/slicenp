// The layer shape an unsliced part would get, for the contour lines drawn on it. Mirrors the formulas in
// crates/core/src/field.rs, except for the toolhead clearance limit that only slicing can work out.
import * as THREE from "three";
import type { MeshBVH } from "three-mesh-bvh";
import type { Values } from "../api/types";

const N = 128;
const rad = Math.PI / 180;

export type ShapeFn = (x: number, y: number) => number;

/** Offset of a layer from flat at a point relative to the part centre, for shapes given by a formula. */
export function shapeFn(s: Values, radius: number): ShapeFn | null {
  const t = Math.tan(Math.min(Math.abs(Number(s.np_angle)), Number(s.np_max_angle)) * rad) * Math.sign(Number(s.np_angle));
  switch (s.np_mode) {
    case "tilt": {
      const a = Number(s.np_azimuth) * rad;
      return (x, y) => t * (x * Math.cos(a) + y * Math.sin(a));
    }
    case "cone":
      return (x, y) => t * Math.hypot(x, y);
    case "wave": {
      const k = (2 * Math.PI) / Math.max(1, Number(s.np_wave_length));
      const amp = Number(s.np_wave_amplitude);
      return (x, y) => amp * Math.sin(x * k) * Math.sin(y * k);
    }
    case "freeform": {
      const c = String(s.np_poly).split(",").map(Number).filter(Number.isFinite);
      return (x0, y0) => {
        const [x, y] = [x0 / radius, y0 / radius];
        const m = [x, y, x * x, x * y, y * y, x * x * x, x * x * y, x * y * y, y * y * y];
        return m.reduce((sum, v, i) => sum + v * (c[i] ?? 0), 0);
      };
    }
    default:
      return null;
  }
}

/** Highest surface under each grid node, with its slope limited and centred on the highest point. */
function topGrid(bvh: MeshBVH, box: THREE.Box3, maxAngle: number): { h: Float32Array; max: number } {
  const h = new Float32Array(N * N).fill(-Infinity);
  const ray = new THREE.Ray(new THREE.Vector3(), new THREE.Vector3(0, 0, -1));
  const size = box.getSize(new THREE.Vector3());
  const cell = [size.x / (N - 1), size.y / (N - 1)];
  for (let j = 0; j < N; j++)
    for (let i = 0; i < N; i++) {
      ray.origin.set(box.min.x + (i + 1e-3) * cell[0], box.min.y + (j + 1e-3) * cell[1], box.max.z + 1);
      const hit = bvh.raycastFirst(ray, THREE.DoubleSide);
      if (hit) h[j * N + i] = hit.point.z;
    }
  // Outside the part and over through-holes there is no surface: carry the nearest one outwards.
  for (let grown = true; grown; ) {
    grown = false;
    const now = h.slice();
    for (let k = 0; k < h.length; k++) {
      if (Number.isFinite(now[k])) continue;
      const i = k % N;
      const near = [i > 0 ? now[k - 1] : NaN, i < N - 1 ? now[k + 1] : NaN, now[k - N] ?? NaN, now[k + N] ?? NaN].filter(Number.isFinite);
      if (!near.length) continue;
      h[k] = near.reduce((a, b) => a + b, 0) / near.length;
      grown = true;
    }
  }
  const slope = Math.tan(maxAngle * rad);
  const relax = (at: number, from: number, d: number) => {
    if (h[from] - slope * d > h[at]) h[at] = h[from] - slope * d;
  };
  const diag = Math.hypot(cell[0], cell[1]);
  for (let pass = 0; pass < 2; pass++) {
    for (let j = 0; j < N; j++)
      for (let i = 0; i < N; i++) {
        const k = j * N + i;
        if (i) relax(k, k - 1, cell[0]);
        if (j) relax(k, k - N, cell[1]);
        if (i && j) relax(k, k - N - 1, diag);
        if (i < N - 1 && j) relax(k, k - N + 1, diag);
      }
    for (let j = N - 1; j >= 0; j--)
      for (let i = N - 1; i >= 0; i--) {
        const k = j * N + i;
        if (i < N - 1) relax(k, k + 1, cell[0]);
        if (j < N - 1) relax(k, k + N, cell[1]);
        if (i < N - 1 && j < N - 1) relax(k, k + N + 1, diag);
        if (i && j < N - 1) relax(k, k + N - 1, diag);
      }
  }
  let max = -Infinity;
  for (const v of h) max = Math.max(max, v);
  for (let k = 0; k < h.length; k++) h[k] = Number.isFinite(h[k]) ? h[k] - max : 0;
  return { h, max: Number.isFinite(max) ? max : 0 };
}

export interface Contours {
  uGrid: { value: THREE.DataTexture };
  /** Grid origin and size in the mesh's own coordinates. */
  uBox: { value: THREE.Vector4 };
  uStep: { value: number };
  /** Puts flat tops midway between two lines, where they stay clean. */
  uPhase: { value: number };
  /** Top of the curved shell and its depth; depth 0 means every layer curves. */
  uShell: { value: THREE.Vector2 };
  uLines: { value: number };
}
export function contours(): Contours {
  const t = new THREE.DataTexture(new Uint16Array(N * N), N, N, THREE.RedFormat, THREE.HalfFloatType);
  t.minFilter = t.magFilter = THREE.LinearFilter;
  t.needsUpdate = true;
  return { uGrid: { value: t }, uBox: { value: new THREE.Vector4(0, 0, 1, 1) }, uStep: { value: 1 }, uPhase: { value: 0 }, uShell: { value: new THREE.Vector2() }, uLines: { value: 1 } };
}

export function updateContours(c: Contours, s: Values, bvh: MeshBVH, box: THREE.Box3) {
  const size = box.getSize(new THREE.Vector3());
  c.uBox.value.set(box.min.x, box.min.y, Math.max(size.x, 1e-3), Math.max(size.y, 1e-3));
  const lh = Number(s.layer_height) || 0.2;
  const out = c.uGrid.value.image.data as unknown as Uint16Array;
  const f = shapeFn(s, Math.max(1, Math.hypot(size.x, size.y) / 2));
  c.uShell.value.set(0, 0);
  if (f) {
    for (let j = 0; j < N; j++) for (let i = 0; i < N; i++) out[j * N + i] = THREE.DataUtils.toHalfFloat(f(size.x * (i / (N - 1) - 0.5), size.y * (j / (N - 1) - 0.5)));
  } else if (s.np_mode === "conformal" || s.np_mode === "top_surface") {
    const g = topGrid(bvh, box, Number(s.np_max_angle));
    for (let k = 0; k < g.h.length; k++) out[k] = THREE.DataUtils.toHalfFloat(g.h[k]);
    if (s.np_mode === "top_surface") {
      const depth = Math.max(lh * Number(s.np_shell_layers), size.z * 0.12);
      c.uShell.value.set(g.max, depth);
    }
  } else out.fill(0);
  c.uGrid.value.needsUpdate = true;
}

/** Real layers are too fine to read from a distance, so every 2nd, 4th, 8th... is drawn. Zooming in reveals them all. */
export function spaceContours(c: Contours, layer: number, top: number, pixelsPerMm: number) {
  const step = layer * 2 ** Math.max(0, Math.ceil(Math.log2(5 / (layer * pixelsPerMm))));
  c.uStep.value = c.uShell.value.y ? Math.min(step, Math.max(layer, c.uShell.value.y / 3)) : step;
  c.uPhase.value = 0.5 - ((top / c.uStep.value) % 1);
}

/** Adds contour lines to a standard material. The mesh must not be scaled or rotated relative to its grid. */
export function wearContours(m: THREE.MeshStandardMaterial, c: Contours) {
  m.onBeforeCompile = (sh) => {
    Object.assign(sh.uniforms, c);
    sh.vertexShader = sh.vertexShader.replace("#include <common>", "#include <common>\nvarying vec3 vAt;").replace("#include <begin_vertex>", "#include <begin_vertex>\nvAt = position;");
    sh.fragmentShader = sh.fragmentShader
      .replace(
        "#include <common>",
        `#include <common>
varying vec3 vAt;
uniform sampler2D uGrid; uniform vec4 uBox; uniform float uStep; uniform float uPhase; uniform vec2 uShell; uniform float uLines;`,
      )
      .replace(
        "#include <color_fragment>",
        `#include <color_fragment>
{
  float g = texture2D(uGrid, (vAt.xy - uBox.xy) / uBox.zw * ${((N - 1) / N).toFixed(6)} + ${(0.5 / N).toFixed(6)}).r;
  bool curved = uShell.y == 0.0 || uShell.x + g - vAt.z < uShell.y;
  float zeta = (vAt.z - (curved ? g : 0.0)) / uStep + uPhase;
  float w = fwidth(zeta);
  float d = abs(fract(zeta - 0.5) - 0.5);
  float line = (1.0 - smoothstep(w * 0.45, w * 1.35, d)) * (1.0 - smoothstep(0.4, 0.9, w));
  float dark = step(0.18, dot(diffuseColor.rgb, vec3(0.2126, 0.7152, 0.0722)));
  diffuseColor.rgb = mix(diffuseColor.rgb, mix(diffuseColor.rgb * 1.0 + 0.16, diffuseColor.rgb * 0.62, dark), line * uLines);
}`,
      );
  };
}
