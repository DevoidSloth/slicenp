import * as THREE from "three";
import type { Preview } from "../api/types";
import type { ColorBy } from "../store";
import { featureColor, hex, RAMP } from "./colors";

/*
 * Draws every extruded segment as a shaded bead from one 8-vertex template.
 * Segment data sits in textures and is looked up through a list of visible
 * segments, so showing part of the print only changes the first index and the
 * instance count: hidden layers and roles cost nothing.
 *
 * Only the two faces of the bead's diamond section that point at the viewer are
 * drawn. Normals are interpolated around the section, which shades it round.
 */
const VERT = /* glsl */ `
precision highp float;
precision highp int;
precision highp sampler2D;
precision highp usampler2D;
uniform mat4 projectionMatrix;
uniform mat4 viewMatrix;
uniform sampler2D uStart;
uniform sampler2D uEnd;
uniform sampler2D uColor;
uniform usampler2D uIndex;
uniform int uFirst;
uniform vec3 uEye;
in float corner;
out vec3 vNormal2;
out vec3 vColor2;

ivec2 texel(int i, int w) { return ivec2(i % w, i / w); }

void main() {
  int k = uFirst + gl_InstanceID;
  int i = int(texelFetch(uIndex, texel(k, textureSize(uIndex, 0).x), 0).r);
  ivec2 t = texel(i, textureSize(uStart, 0).x);
  vec4 s = texelFetch(uStart, t, 0);
  vec4 e = texelFetch(uEnd, t, 0);
  vColor2 = texelFetch(uColor, t, 0).rgb;
  bool travel = s.w <= 0.0;
  float hw = travel ? 0.06 : s.w * 0.5;
  float hh = travel ? 0.06 : e.w * 0.5;

  vec3 d = e.xyz - s.xyz;
  float len = length(d);
  vec3 dir = len > 1e-6 ? d / len : vec3(1.0, 0.0, 0.0);
  vec3 right = abs(dir.z) > 0.999 ? vec3(1.0, 0.0, 0.0) : normalize(vec3(dir.y, -dir.x, 0.0));
  vec3 up = cross(right, dir);
  vec3 view = uEye - (s.xyz + e.xyz) * 0.5;
  float vr = dot(view, right);
  float vu = dot(view, up);
  bool top = abs(vu) * hw > abs(vr) * hh;
  vec3 ridge = top ? up * sign(vu) : right * sign(vr);
  vec3 side = top ? right : up;
  float ridgeSize = top ? hh : hw;
  float sideSize = top ? hw : hh;

  int c = int(corner);
  bool atEnd = c == 3 || c == 4 || c == 5 || c == 7;
  // The path is where the nozzle tip runs, which is the top of the bead.
  vec3 p = (atEnd ? e.xyz : s.xyz) - (travel ? vec3(0.0) : up * hh);
  if (c >= 6) {
    vNormal2 = atEnd ? dir : -dir;
    p += vNormal2 * hw * 0.6;
  } else {
    int r = c % 3;
    float f = r == 0 ? -1.0 : r == 2 ? 1.0 : 0.0;
    vNormal2 = r == 1 ? ridge : side * f;
    p += r == 1 ? ridge * ridgeSize : side * f * sideSize;
  }
  gl_Position = projectionMatrix * viewMatrix * vec4(p, 1.0);
}`;
const FRAG = /* glsl */ `
precision highp float;
uniform vec3 uLight;
in vec3 vNormal2;
in vec3 vColor2;
out vec4 color;
void main() {
  vec3 n = normalize(vNormal2);
  float key = max(dot(n, uLight), 0.0);
  float sky = 0.5 + 0.5 * n.z;
  float shine = pow(key, 24.0) * 0.12;
  color = vec4(vColor2 * (0.34 + 0.28 * sky + 0.5 * key) + shine, 1.0);
}`;

const WIDTH = 4096;
const rows = (n: number) => Math.max(1, Math.ceil(n / WIDTH));

export interface Range {
  min: number;
  max: number;
}

export class Beads {
  readonly mesh: THREE.Mesh<THREE.InstancedBufferGeometry, THREE.RawShaderMaterial>;
  private index: Uint32Array;
  private visible = 0;
  private order: Uint32Array | null = null;
  private colors: Uint8Array;
  private first = 0;

  constructor(readonly data: Preview) {
    const n = data.count;
    const size = WIDTH * rows(n);
    const a = new Float32Array(size * 4);
    const b = new Float32Array(size * 4);
    let sorted = true;
    const travel = data.roles.indexOf("travel");
    for (let i = 0, j = 0, k = 0; i < n; i++, j += 3, k += 4) {
      a[k] = data.start[j];
      a[k + 1] = data.start[j + 1];
      a[k + 2] = data.start[j + 2];
      a[k + 3] = data.role[i] === travel ? 0 : data.width[i];
      b[k] = data.end[j];
      b[k + 1] = data.end[j + 1];
      b[k + 2] = data.end[j + 2];
      b[k + 3] = data.height[i];
      if (i && data.layer[i] < data.layer[i - 1]) sorted = false;
    }
    if (!sorted) this.order = byLayer(data);
    this.colors = new Uint8Array(size * 4);
    this.index = new Uint32Array(size);
    const tex = (d: Float32Array | Uint8Array | Uint32Array, f: THREE.PixelFormat, t: THREE.TextureDataType) => {
      const x = new THREE.DataTexture(d as unknown as Uint8Array<ArrayBuffer>, WIDTH, rows(n), f, t);
      x.needsUpdate = true;
      return x;
    };
    const indexTex = tex(this.index, THREE.RedIntegerFormat, THREE.UnsignedIntType);
    indexTex.internalFormat = "R32UI";
    const g = new THREE.InstancedBufferGeometry();
    g.setAttribute("corner", new THREE.BufferAttribute(new Float32Array([0, 1, 2, 3, 4, 5, 6, 7]), 1));
    g.setIndex([0, 1, 4, 0, 4, 3, 1, 2, 5, 1, 5, 4, 6, 1, 0, 6, 2, 1, 7, 3, 4, 7, 4, 5]);
    g.instanceCount = 0;
    const m = new THREE.RawShaderMaterial({
      glslVersion: THREE.GLSL3,
      vertexShader: VERT,
      fragmentShader: FRAG,
      side: THREE.DoubleSide,
      uniforms: {
        uStart: { value: tex(a, THREE.RGBAFormat, THREE.FloatType) },
        uEnd: { value: tex(b, THREE.RGBAFormat, THREE.FloatType) },
        uColor: { value: tex(this.colors, THREE.RGBAFormat, THREE.UnsignedByteType) },
        uIndex: { value: indexTex },
        uFirst: { value: 0 },
        uEye: { value: new THREE.Vector3() },
        uLight: { value: new THREE.Vector3(0, 0, 1) },
      },
    });
    this.mesh = new THREE.Mesh(g, m);
    this.mesh.frustumCulled = false;
    this.mesh.onBeforeRender = (_r, _s, cam) => {
      m.uniforms.uEye.value.setFromMatrixPosition(cam.matrixWorld);
      // Key light sits over the viewer's left shoulder.
      m.uniforms.uLight.value.set(-0.45, 0.55, 0.75).transformDirection(cam.matrixWorld);
      m.uniformsNeedUpdate = true;
    };
  }

  /** Rebuilds the list of visible segments. Needed only when roles are shown or hidden. */
  setHidden(hidden: string[]) {
    const { role, count, roles } = this.data;
    const off = roles.map((r) => hidden.includes(r));
    let n = 0;
    for (let k = 0; k < count; k++) {
      const i = this.order ? this.order[k] : k;
      if (!off[role[i]]) this.index[n++] = i;
    }
    this.visible = n;
    (this.mesh.material.uniforms.uIndex.value as THREE.Texture).needsUpdate = true;
  }

  private bound(layer: number): number {
    let [lo, hi] = [0, this.visible];
    while (lo < hi) {
      const m = (lo + hi) >> 1;
      if (this.data.layer[this.index[m]] < layer) lo = m + 1;
      else hi = m;
    }
    return lo;
  }

  /** Shows layers lo..=hi, the last one up to `move`. Returns the number of moves in the last layer. */
  setRange(lo: number, hi: number, move: number): number {
    const first = this.bound(lo);
    const top = this.bound(hi);
    const end = this.bound(hi + 1);
    this.first = first;
    this.mesh.material.uniforms.uFirst.value = first;
    this.mesh.geometry.instanceCount = Math.min(end, top + move) - first;
    this.mesh.visible = this.mesh.geometry.instanceCount > 0;
    // Rounded ends are too small to see on huge prints, and they are half the triangles.
    this.mesh.geometry.setDrawRange(0, this.mesh.geometry.instanceCount > 1e6 ? 12 : 24);
    return end - top;
  }

  /** Where the nozzle is after the last visible move. */
  tip(out: THREE.Vector3): THREE.Vector3 | null {
    const n = this.mesh.geometry.instanceCount;
    return n > 0 ? out.fromArray(this.data.end, this.index[this.first + n - 1] * 3) : null;
  }

  setColors(by: ColorBy, slots: string[]): Range | null {
    const { count, role, roles, slot, speed, end, height } = this.data;
    const c = this.colors;
    const travel = roles.indexOf("travel");
    const flat = hex(featureColor("travel"));
    let range: Range | null = null;
    if (by === "feature" || by === "slot") {
      const table = by === "feature" ? roles.map((r) => hex(featureColor(r))) : slots.map(hex);
      const base = by === "feature" ? 0 : 1;
      const src = by === "feature" ? role : slot;
      for (let i = 0; i < count; i++) {
        const q = role[i] === travel ? flat : (table[src[i] - base] ?? flat);
        c[i * 4] = q[0];
        c[i * 4 + 1] = q[1];
        c[i * 4 + 2] = q[2];
      }
    } else {
      const [src, stride, off] = by === "speed" ? [speed, 1, 0] : by === "height" ? [end, 3, 2] : [height, 1, 0];
      let [min, max] = [Infinity, -Infinity];
      for (let i = 0; i < count; i++) {
        if (role[i] === travel) continue;
        const v = src[i * stride + off];
        if (v < min) min = v;
        if (v > max) max = v;
      }
      if (min > max) [min, max] = [0, 0];
      const k = max - min > 1e-6 ? 255 / (max - min) : 0;
      for (let i = 0; i < count; i++) {
        if (role[i] === travel) {
          c.set(flat, i * 4);
          continue;
        }
        const r = Math.round((src[i * stride + off] - min) * k) * 3;
        c[i * 4] = RAMP[r];
        c[i * 4 + 1] = RAMP[r + 1];
        c[i * 4 + 2] = RAMP[r + 2];
      }
      range = { min, max };
    }
    (this.mesh.material.uniforms.uColor.value as THREE.Texture).needsUpdate = true;
    return range;
  }

  dispose() {
    for (const u of Object.values(this.mesh.material.uniforms)) if (u.value instanceof THREE.Texture) u.value.dispose();
    this.mesh.material.dispose();
    this.mesh.geometry.dispose();
  }
}

/** Stable counting sort: several objects may be printed one after another. */
function byLayer(p: Preview): Uint32Array {
  let layers = p.layerZ.length;
  for (let i = 0; i < p.count; i++) if (p.layer[i] >= layers) layers = p.layer[i] + 1;
  const at = new Uint32Array(layers + 1);
  for (let i = 0; i < p.count; i++) at[p.layer[i] + 1]++;
  for (let i = 0; i < layers; i++) at[i + 1] += at[i];
  const out = new Uint32Array(p.count);
  for (let i = 0; i < p.count; i++) out[at[p.layer[i]]++] = i;
  return out;
}
