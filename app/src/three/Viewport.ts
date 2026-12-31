import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { TransformControls } from "three/examples/jsm/controls/TransformControls.js";
import { MeshBVH } from "three-mesh-bvh";
import { f32 } from "../api/b64";
import type { LineZone, Model, Transform, Values, Vec3 } from "../api/types";
import { addPick, editLoads, facetsOf, linePlan, orient, paint, paintPurpose, PURPOSES, select, setTransform, cutPlane, useStore, type MeshData, type ModelId, type PaintKind } from "../store";
import { Beads, type Range } from "./Beads";
import { OVER, RAMP } from "./colors";
import { contours, spaceContours, updateContours, wearContours, type Contours } from "./layerShape";
import { Regions } from "./regions";
import { rotation } from "./rotation";

type S = ReturnType<typeof useStore.getState>;
const Z = new THREE.Vector3(0, 0, 1);
const rad = THREE.MathUtils.degToRad;

interface Part {
  mesh: THREE.Mesh<THREE.BufferGeometry, THREE.MeshStandardMaterial>;
  bvh: MeshBVH;
  box: THREE.Box3;
  regions: Regions | null;
  data: MeshData;
  contours: Contours;
  colorKey: string;
  shapeKey: string;
}

export class Viewport {
  private renderer: THREE.WebGLRenderer;
  private scene = new THREE.Scene();
  private camera = new THREE.PerspectiveCamera(38, 1, 1, 6000);
  private orbit: OrbitControls;
  private gizmo: TransformControls;
  private pivot = new THREE.Object3D();
  private pivotStart = new THREE.Matrix4();
  private bed = new THREE.Group();
  private parts = new Map<ModelId, Part>();
  private partGroup = new THREE.Group();
  private brackets = new THREE.LineSegments(new THREE.BufferGeometry(), new THREE.LineBasicMaterial());
  private beads: Beads | null = null;
  private nozzle: THREE.Mesh;
  private marks = new THREE.Group();
  /** Regions of the selected object that have their own settings. */
  private mods = new THREE.Group();
  private arrows = new THREE.Group();
  private cloud: THREE.InstancedMesh | null = null;
  private highlight = new THREE.Mesh(new THREE.BufferGeometry(), new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.55, depthTest: true, polygonOffset: true, polygonOffsetFactor: -2 }));
  private brush = new THREE.Mesh(new THREE.SphereGeometry(1, 24, 16), new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.25, depthWrite: false }));
  private cut = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.22, side: THREE.DoubleSide, depthWrite: false }));
  private ray = new THREE.Raycaster();
  private pointed: number | null = null;
  private queued = false;
  private stopWatching: () => void;
  private resize: ResizeObserver;
  private down: { x: number; y: number; id: ModelId | null; from: THREE.Vector3; at: [number, number]; moved: boolean } | null = null;
  private stroke: { id: ModelId; hit: Set<number>; slot: number } | null = null;
  private pull: { load: number; tip: THREE.Vector3; plane: THREE.Plane } | null = null;
  private last: S;
  private bedKey = "";
  private range: Range | null = null;
  private forceScale = 0.4;
  /** Time spent drawing the most recent frames, for the performance readout in development. */
  frames: number[] = [];
  onRange: (r: Range | null) => void = () => {};

  constructor(private host: HTMLElement) {
    this.renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, powerPreference: "high-performance" });
    this.renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    host.appendChild(this.renderer.domElement);
    this.camera.up.copy(Z);
    this.camera.position.set(60, -330, 260);
    this.orbit = new OrbitControls(this.camera, this.renderer.domElement);
    this.orbit.zoomToCursor = true;
    this.orbit.maxDistance = 3000;
    this.orbit.minDistance = 4;
    this.orbit.addEventListener("change", () => this.draw());

    this.scene.add(new THREE.HemisphereLight(0xffffff, 0xb4bcc6, 1.9), this.camera);
    const key = new THREE.DirectionalLight(0xffffff, 1.6);
    key.position.set(-60, 90, 60);
    this.camera.add(key);
    this.gizmo = new TransformControls(this.camera, this.renderer.domElement);
    this.gizmo.setSize(0.85);
    this.gizmo.setColors(0xd8504a, 0x4f9e52, 0x3f7fd0, 0xffffff);
    this.gizmo.addEventListener("change", () => this.dragging());
    this.gizmo.addEventListener("dragging-changed", (e) => {
      this.orbit.enabled = !e.value;
      if (e.value) {
        this.pivot.updateMatrix();
        this.pivotStart.copy(this.pivot.matrix);
      } else this.commit();
    });
    this.nozzle = new THREE.Mesh(new THREE.ConeGeometry(2.4, 6, 32).rotateX(-Math.PI / 2).translate(0, 0, 3), new THREE.MeshStandardMaterial({ color: 0x2a3039, metalness: 0, roughness: 0.45 }));
    this.nozzle.visible = this.highlight.visible = this.brush.visible = this.cut.visible = false;
    this.brackets.frustumCulled = false;
    this.scene.add(this.bed, this.partGroup, this.brackets, this.pivot, this.gizmo.getHelper(), this.nozzle, this.marks, this.mods, this.arrows, this.highlight, this.brush, this.cut);

    const el = this.renderer.domElement;
    el.addEventListener("pointerdown", this.onDown, { capture: true });
    el.addEventListener("pointermove", this.onMove);
    el.addEventListener("pointerup", this.onUp);
    el.addEventListener("pointercancel", this.onUp);
    el.addEventListener("pointerleave", () => this.hover(null));
    this.resize = new ResizeObserver(() => this.fit());
    this.resize.observe(host);
    this.last = useStore.getState();
    this.theme();
    this.sync(this.last, null);
    this.fit();
    this.frame();
    this.stopWatching = useStore.subscribe((s, prev) => this.sync(s, prev));
  }

  dispose() {
    this.stopWatching();
    this.resize.disconnect();
    this.orbit.dispose();
    this.gizmo.dispose();
    this.beads?.dispose();
    this.renderer.dispose();
    this.renderer.domElement.remove();
  }

  draw() {
    if (this.queued) return;
    this.queued = true;
    requestAnimationFrame((t) => {
      this.queued = false;
      const layer = Number(this.last.project.resolved.process.layer_height) || 0.2;
      const scale = this.host.clientHeight / 2 / Math.tan(rad(this.camera.fov / 2));
      for (const p of this.parts.values()) spaceContours(p.contours, layer, p.box.max.z, scale / this.camera.position.distanceTo(p.mesh.getWorldPosition(new THREE.Vector3()).add(p.box.getCenter(new THREE.Vector3()))));
      this.renderer.render(this.scene, this.camera);
      if (import.meta.env.DEV) this.frames = [...this.frames.slice(-120), t];
    });
  }

  private fit() {
    const { clientWidth: w, clientHeight: h } = this.host;
    if (!w || !h) return;
    this.renderer.setSize(w, h);
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.draw();
  }

  /** Colors follow the interface theme. */
  theme() {
    const css = getComputedStyle(document.documentElement);
    const c = (n: string) => new THREE.Color(css.getPropertyValue(n).trim() || "#888");
    this.scene.background = c("--chamber");
    this.brackets.material.color = c("--accent");
    this.highlight.material.color = c("--ink");
    this.cut.material.color = c("--accent");
    this.bedKey = "";
    this.buildBed(this.last.project.resolved.printer);
    this.draw();
  }

  /** Points the camera at the selection, or at everything on the plate. */
  frame(view: "home" | "top" | "front" | "right" = "home", only?: ModelId | null) {
    const box = new THREE.Box3();
    for (const [id, p] of this.parts) if (only === undefined || only === null || id === only) box.union(this.boxOf(p));
    const { bed_x = 220, bed_y = 220, bed_origin_x: ox = 0, bed_origin_y: oy = 0 } = this.last.project.resolved.printer as Record<string, number>;
    const bed = new THREE.Box3(new THREE.Vector3(ox, oy, 0), new THREE.Vector3(ox + bed_x, oy + bed_y, 1));
    if (box.isEmpty()) box.copy(bed);
    const close = this.last.tab !== "prepare" || only != null;
    const c = (close ? box : bed).getCenter(new THREE.Vector3());
    const r = close ? Math.max(8, box.getBoundingSphere(new THREE.Sphere()).radius) * 1.12 : Math.hypot(bed_x, bed_y) * 0.47;
    const dir = { home: [0.42, -1, 0.72], top: [0, -0.001, 1], front: [0, -1, 0], right: [1, 0, 0] }[view];
    const fov = rad(this.camera.fov / 2);
    const dist = r / Math.sin(Math.min(fov, Math.atan(Math.tan(fov) * this.camera.aspect)));
    this.orbit.target.copy(c);
    this.camera.position.copy(c).addScaledVector(new THREE.Vector3(...dir).normalize(), dist);
    this.orbit.update();
    this.draw();
  }
  lookAt(p: Vec3) {
    const to = new THREE.Vector3(...p);
    const off = this.camera.position.clone().sub(this.orbit.target).setLength(70);
    this.orbit.target.copy(to);
    this.camera.position.copy(to).add(off);
    this.orbit.update();
    this.draw();
  }
  /** A plane at the height being pointed at on the layer rail. */
  showHeight(z: number | null) {
    this.pointed = z;
    this.placeCut(this.last);
    this.draw();
  }
  /** The cut tool's plane, or a level plane over the whole bed for the layer rail. */
  private placeCut(s: S) {
    const o = s.tab === "prepare" && s.tool === "cut" && !s.busy ? s.project.objects.find((x) => x.id === s.selected) : undefined;
    this.cut.visible = !!o || this.pointed !== null;
    this.cut.material.opacity = o && this.pointed === null ? 0.45 : 0.22;
    if (this.pointed !== null) {
      const p = s.project.resolved.printer;
      this.cut.position.set(Number(p.bed_origin_x) + Number(p.bed_x) / 2, Number(p.bed_origin_y) + Number(p.bed_y) / 2, this.pointed);
      this.cut.scale.set(Number(p.bed_x), Number(p.bed_y), 1);
      this.cut.quaternion.identity();
    } else if (o) {
      const { point, normal } = cutPlane(o, s.cut, s.mode);
      const [w, d, h] = o.info.size;
      const flat = normal[2] === 1;
      const long = Math.hypot(w, d, h) + 16;
      this.cut.position.set(...point);
      this.cut.scale.set(flat ? w + 16 : long, flat ? d + 16 : long, 1);
      this.cut.quaternion.setFromUnitVectors(Z, new THREE.Vector3(...normal));
    }
  }

  private sync(s: S, prev: S | null) {
    this.last = s;
    const changed = (...k: (keyof S)[]) => !prev || k.some((x) => s[x] !== prev[x]);
    if (changed("theme") && prev) requestAnimationFrame(() => this.theme());
    if (changed("project")) this.buildBed(s.project.resolved.printer);
    if (changed("project", "meshes", "selected", "tab", "tool", "target", "report", "picking", "paintKind")) this.syncParts(s);
    if (changed("preview")) {
      if (this.beads) {
        this.scene.remove(this.beads.mesh);
        this.beads.dispose();
      }
      this.beads = s.preview ? new Beads(s.preview) : null;
      if (this.beads) this.scene.add(this.beads.mesh);
    }
    if (this.beads) {
      const fresh = changed("preview");
      if (fresh || changed("hidden")) this.beads.setHidden(s.hidden);
      const slots = s.project.resolved.filaments.map((f) => String(f.filament_colour));
      if (fresh || changed("colorBy") || (s.colorBy === "slot" && changed("project"))) this.onRange((this.range = this.beads.setColors(s.colorBy, slots)));
      if (fresh || changed("hidden", "layers", "move")) {
        const moves = this.beads.setRange(s.layers[0], s.layers[1], s.move);
        if (moves !== s.moves) queueMicrotask(() => useStore.setState({ moves }));
      }
    }
    const showBeads = s.tab === "preview" && !!this.beads;
    if (this.beads) this.beads.mesh.visible = showBeads && this.beads.mesh.geometry.instanceCount > 0;
    const partial = Number.isFinite(s.move) || (!!s.preview && s.layers[1] < s.preview.layerZ.length - 1);
    this.nozzle.visible = showBeads && partial && !!this.beads!.tip(this.nozzle.position);
    if (changed("project", "selected", "tab", "activeModifier")) this.buildMods(s);
    if (changed("summary", "tab")) this.buildMarks(s);
    if (changed("report", "deform", "clip", "tab", "lineZone", "optimized", "applied")) this.buildCloud(s);
    if (changed("loads", "fixtures", "tab", "activeLoad", "report")) this.buildArrows(s);
    if (changed("tab", "tool", "picking")) this.hover(null);
    if (changed("project", "selected", "tab", "tool", "cut", "mode", "busy")) this.placeCut(s);
    // Panels appear with the tab, so the view is framed once the layout has settled.
    if (prev && prev.tab !== s.tab && s.tab !== "prepare")
      requestAnimationFrame(() => {
        this.fit();
        this.frame("home", s.tab === "strength" ? (s.target ?? s.project.objects[0]?.id) : undefined);
      });
    this.draw();
  }

  get currentRange() {
    return this.range;
  }

  // ---- Build plate ----

  private buildBed(p: Values) {
    const key = JSON.stringify([p.bed_x, p.bed_y, p.bed_origin_x, p.bed_origin_y, p.bed_round, p.printable_height, p.bed_exclude_area, p.printer_model]);
    if (key === this.bedKey || !p.bed_x) return;
    const moved = this.bedKey !== "" || !this.parts.size;
    this.bedKey = key;
    this.bed.clear();
    const css = getComputedStyle(document.documentElement);
    const c = (n: string) => new THREE.Color(css.getPropertyValue(n).trim() || "#888");
    const [w, d, ox, oy, h] = [p.bed_x, p.bed_y, p.bed_origin_x, p.bed_origin_y, p.printable_height].map(Number);
    const round = !!p.bed_round;
    const mid = new THREE.Vector3(ox + w / 2, oy + d / 2, 0);
    const plate = new THREE.Mesh(round ? new THREE.CircleGeometry(w / 2, 96) : roundedRect(w, d, 4), new THREE.MeshBasicMaterial({ color: c("--pei"), side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: 2, polygonOffsetUnits: 2 }));
    plate.position.copy(mid);
    this.bed.add(plate);
    for (const [step, name] of [[10, "--pei-line"], [50, "--pei-line-strong"]] as const) {
      const v: number[] = [];
      const run = (n: number, other: number, put: (a: number, b0: number, b1: number) => void) => {
        for (let a = step; a < n - 0.01; a += step) {
          const half = round ? Math.sqrt(Math.max(0, (n / 2) ** 2 - (a - n / 2) ** 2)) : other / 2;
          put(a, other / 2 - half, other / 2 + half);
        }
      };
      run(w, d, (a, b0, b1) => v.push(ox + a, oy + b0, 0, ox + a, oy + b1, 0));
      run(d, w, (a, b0, b1) => v.push(ox + b0, oy + a, 0, ox + b1, oy + a, 0));
      this.bed.add(lines(v, c(name)));
    }
    const edge: number[] = [];
    if (round) {
      for (const z of [0, h])
        for (let i = 0; i < 96; i++) for (const k of [i, i + 1]) edge.push(mid.x + (w / 2) * Math.cos((k / 48) * Math.PI), mid.y + (w / 2) * Math.sin((k / 48) * Math.PI), z);
    } else {
      const ring = [[0, 0], [1, 0], [1, 1], [0, 1]].map(([x, y]) => [ox + x * w, oy + y * d]);
      ring.forEach(([x, y], i) => edge.push(x, y, 0, x, y, h, x, y, h, ...ring[(i + 1) % 4], h));
    }
    this.bed.add(lines(edge, c("--volume")));
    for (const poly of polygons(String(p.bed_exclude_area))) {
      const m = new THREE.Mesh(new THREE.ShapeGeometry(new THREE.Shape(poly)), new THREE.MeshBasicMaterial({ color: c("--heat"), transparent: true, opacity: 0.16, side: THREE.DoubleSide, depthWrite: false }));
      m.position.z = 0.05;
      this.bed.add(m);
    }
    this.bed.add(label(String(p.printer_model), c("--pei-text"), round ? mid.x : ox + 6, round ? oy + 14 : oy + 5, Math.min(w * 0.5, 90), round));
    if (moved) this.frame();
  }

  // ---- Parts ----

  private syncParts(s: S) {
    for (const [id, p] of this.parts)
      if (!s.meshes[id]) {
        this.partGroup.remove(p.mesh);
        p.mesh.geometry.dispose();
        p.mesh.material.dispose();
        this.parts.delete(id);
      }
    const first = this.parts.size === 0;
    const solo = s.tab === "strength" ? (s.target ?? null) : null;
    const outside: Record<ModelId, string> = {};
    for (const o of s.project.objects) {
      const data = s.meshes[o.id];
      if (!data) continue;
      let p = this.parts.get(o.id);
      if (!p || p.data.geometryRev !== data.geometryRev) p = this.buildPart(o, data, p);
      p.mesh.position.set(o.transform.translate[0] - data.at[0], o.transform.translate[1] - data.at[1], 0);
      p.mesh.quaternion.identity();
      p.mesh.scale.set(1, 1, 1);
      p.mesh.updateMatrixWorld();
      this.paintPart(p, o, data, s);
      const shape = s.project.resolved.process;
      const shapeKey = JSON.stringify([data.geometryRev, ...["np_mode", "np_angle", "np_azimuth", "np_wave_amplitude", "np_wave_length", "np_poly", "np_max_angle", "np_shell_layers", "layer_height"].map((k) => shape[k])]);
      if (p.shapeKey !== shapeKey) {
        p.shapeKey = shapeKey;
        updateContours(p.contours, shape, p.bvh, p.box);
      }
      const problem = this.placement(p, s.project.resolved.printer);
      if (problem) outside[o.id] = problem;
      p.mesh.material.emissive.set(problem && s.tab === "prepare" ? 0x7a1512 : 0x000000);
      p.contours.uLines.value = s.tab === "prepare" ? 0.9 : 0.4;
      p.mesh.visible = s.tab === "prepare" || (s.tab === "strength" && (solo === null || solo === o.id) && !(s.report && !s.picking));
    }
    if (JSON.stringify(outside) !== JSON.stringify(s.outside)) queueMicrotask(() => useStore.setState({ outside }));
    if (first && this.parts.size) this.frame();
    this.placeGizmo(s);
  }

  private buildPart(o: Model, data: MeshData, old?: Part): Part {
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(data.positions, 3));
    g.setAttribute("color", new THREE.BufferAttribute(new Uint8Array(data.positions.length), 3, true));
    // Flat shading comes from screen-space derivatives, so no normals are stored.
    const bvh = new MeshBVH(g, { indirect: true });
    const box = new THREE.Box3().setFromBufferAttribute(g.attributes.position as THREE.BufferAttribute);
    g.boundingBox = box;
    g.computeBoundingSphere();
    if (old) {
      old.mesh.geometry.dispose();
      old.mesh.geometry = g;
      return Object.assign(old, { bvh, box, data, regions: null, colorKey: "", shapeKey: "" });
    }
    const shape = contours();
    const m = new THREE.MeshStandardMaterial({ vertexColors: true, flatShading: true, roughness: 0.62, metalness: 0 });
    wearContours(m, shape);
    const mesh = new THREE.Mesh(g, m);
    mesh.userData.id = o.id;
    const p: Part = { mesh, bvh, box, regions: null, data, contours: shape, colorKey: "", shapeKey: "" };
    this.parts.set(o.id, p);
    this.partGroup.add(mesh);
    return p;
  }

  private paintPart(p: Part, o: Model, data: MeshData, s: S) {
    p.data = data;
    const colors = s.project.resolved.filaments.map((f) => String(f.filament_colour ?? "#888888"));
    const kind = this.painting(s);
    const facets = kind === "color" ? null : [facetsOf(o, `${kind}_enforcer`), facetsOf(o, `${kind}_blocker`)];
    const key = JSON.stringify([colors, o.slot, data.paintRev, data.geometryRev, kind, facets]);
    if (key === p.colorKey) return;
    p.colorKey = key;
    if (!facets) return this.recolor(p, o.slot, data.paint);
    const by = new Uint8Array(data.paint.length);
    facets.forEach((list, i) => list.forEach((t) => (by[t] = i + 1)));
    this.recolor(p, o.slot, by);
  }
  /** What the paint tool is showing on the parts. */
  private painting = (s: S): PaintKind => (s.tab === "prepare" && s.tool === "paint" ? s.paintKind : "color");
  private recolor(p: Part, slot: number, by: Uint8Array, only?: Iterable<number>, as?: number) {
    const filaments = this.last.project.resolved.filaments;
    const names = this.painting(this.last) === "color" ? [slot, ...filaments.map((_, i) => i + 1)].map((n) => String(filaments[n - 1]?.filament_colour ?? "#888888")) : ["#aab2b6", PURPOSES.support_enforcer.color, PURPOSES.support_blocker.color];
    const table = names.map((n) => new THREE.Color(n));
    const rgb = table.map((c) => [c.r * 255, c.g * 255, c.b * 255]);
    const attr = p.mesh.geometry.attributes.color as THREE.BufferAttribute;
    const a = attr.array as Uint8Array;
    const put = (t: number, n: number) => {
      const c = rgb[n] ?? rgb[0];
      for (let k = 0; k < 9; k++) a[t * 9 + k] = c[k % 3];
    };
    if (only) for (const t of only) put(t, as!);
    else for (let t = 0; t < by.length; t++) put(t, by[t]);
    attr.needsUpdate = true;
  }

  private boxOf = (p: Part) => p.box.clone().applyMatrix4(p.mesh.matrixWorld);

  /** Why a part cannot be printed where it is, or an empty string. */
  private placement(p: Part, pr: Values): string {
    const b = this.boxOf(p);
    const [x0, y0, w, d, h] = [pr.bed_origin_x, pr.bed_origin_y, pr.bed_x, pr.bed_y, pr.printable_height].map(Number);
    if (b.max.z > h + 0.01) return "taller than the build volume";
    const e = 0.01;
    const inBox = b.min.x >= x0 - e && b.min.y >= y0 - e && b.max.x <= x0 + w + e && b.max.y <= y0 + d + e;
    if (!inBox) return "outside the plate";
    if (pr.bed_round) {
      const [cx, cy, r2] = [x0 + w / 2 - p.mesh.position.x, y0 + d / 2 - p.mesh.position.y, (w / 2 + e) ** 2];
      const q = p.data.positions;
      for (let i = 0; i < q.length; i += 3) if ((q[i] - cx) ** 2 + (q[i + 1] - cy) ** 2 > r2) return "outside the plate";
    }
    for (const poly of polygons(String(pr.bed_exclude_area ?? ""))) {
      const e2 = new THREE.Box2().setFromPoints(poly);
      if (e2.intersectsBox(new THREE.Box2(new THREE.Vector2(b.min.x, b.min.y), new THREE.Vector2(b.max.x, b.max.y)))) return "over the excluded corner of the plate";
    }
    return "";
  }

  // ---- Gizmo ----

  private placeGizmo(s: S) {
    const p = s.selected === null ? undefined : this.parts.get(s.selected);
    const on = !!p && s.tab === "prepare" && !s.busy;
    if (on) {
      const b = this.boxOf(p);
      const c = b.getCenter(new THREE.Vector3());
      if (!this.gizmo.dragging) {
        this.pivot.position.set(c.x, c.y, s.tool === "move" ? b.min.z : c.z);
        this.pivot.quaternion.identity();
        this.pivot.scale.set(1, 1, 1);
        this.pivot.updateMatrixWorld();
      }
      this.brackets.geometry.dispose();
      this.brackets.geometry = corners(b);
    }
    this.brackets.visible = on;
    const mode = on && (s.tool === "move" ? "translate" : s.tool === "rotate" ? "rotate" : s.tool === "scale" ? "scale" : null);
    if (mode) {
      this.gizmo.setMode(mode);
      this.gizmo.showZ = mode !== "translate";
      this.gizmo.setRotationSnap(rad(1));
      this.gizmo.attach(this.pivot);
    } else this.gizmo.detach();
  }

  private delta(): THREE.Matrix4 {
    this.pivot.updateMatrix();
    return this.pivot.matrix.clone().multiply(this.pivotStart.clone().invert());
  }
  private selectedModel(): [Model, Part] | null {
    const o = this.last.project.objects.find((x) => x.id === this.last.selected);
    const p = o && this.parts.get(o.id);
    return o && p ? [o, p] : null;
  }
  private base(o: Model, p: Part) {
    return new THREE.Matrix4().makeTranslation(o.transform.translate[0] - p.data.at[0], o.transform.translate[1] - p.data.at[1], 0);
  }
  private dragging() {
    const sel = this.gizmo.dragging && this.selectedModel();
    if (sel) {
      const [o, p] = sel;
      this.delta().multiply(this.base(o, p)).decompose(p.mesh.position, p.mesh.quaternion, p.mesh.scale);
      p.mesh.updateMatrixWorld();
      if (this.gizmo.mode === "translate") this.mods.position.set(p.mesh.position.x + p.data.at[0], p.mesh.position.y + p.data.at[1], 0);
      this.brackets.geometry.dispose();
      this.brackets.geometry = corners(new THREE.Box3().setFromObject(p.mesh, this.gizmo.mode === "rotate" && p.data.positions.length < 9e5));
    }
    this.draw();
  }
  private commit() {
    const sel = this.selectedModel();
    if (!sel) return;
    const [o, p] = sel;
    const t: Transform = structuredClone(o.transform);
    if (this.gizmo.mode === "translate") {
      t.translate = [p.mesh.position.x + p.data.at[0], p.mesh.position.y + p.data.at[1]];
    } else if (this.gizmo.mode === "rotate") {
      const m = new THREE.Matrix4().makeRotationFromQuaternion(this.pivot.quaternion).multiply(rotation(t.rotate));
      const e = new THREE.Euler().setFromRotationMatrix(m, "ZYX");
      t.rotate = [e.x, e.y, e.z].map((v) => +THREE.MathUtils.radToDeg(v).toFixed(3)) as Vec3;
    } else {
      // Plate axes map onto the part's own axes through its rotation.
      const r = rotation(t.rotate).elements;
      const s = this.pivot.scale.toArray();
      t.scale = t.scale.map((v, i) => {
        const w = [0, 1, 2].map((k) => r[i * 4 + k] ** 2);
        return Math.max(0.001, +(Math.abs(v * (w[0] * s[0] + w[1] * s[1] + w[2] * s[2]))).toFixed(5));
      }) as Vec3;
    }
    if (JSON.stringify(t) !== JSON.stringify(o.transform)) void setTransform(o.id, t);
    else this.syncParts(this.last);
  }

  // ---- Pointer ----

  private aim(e: PointerEvent | MouseEvent) {
    const r = this.renderer.domElement.getBoundingClientRect();
    this.ray.setFromCamera(new THREE.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, 1 - ((e.clientY - r.top) / r.height) * 2), this.camera);
    return this.ray.ray;
  }
  private hit(e: PointerEvent): { id: ModelId; part: Part; triangle: number; point: THREE.Vector3; distance: number } | null {
    const ray = this.aim(e);
    let best: ReturnType<Viewport["hit"]> = null;
    for (const [id, part] of this.parts) {
      if (!part.mesh.visible) continue;
      const inv = part.mesh.matrixWorld.clone().invert();
      const h = part.bvh.raycastFirst(ray.clone().applyMatrix4(inv), THREE.DoubleSide);
      if (!h) continue;
      const point = h.point.clone().applyMatrix4(part.mesh.matrixWorld);
      const distance = point.distanceTo(ray.origin);
      if (!best || distance < best.distance) best = { id, part, triangle: h.faceIndex!, point, distance };
    }
    return best;
  }
  private regionsOf = (p: Part) => (p.regions ??= new Regions(p.data.positions));

  private onDown = (e: PointerEvent) => {
    const s = this.last;
    if (e.button !== 0 || s.busy || this.gizmo.axis) return;
    if (s.tab === "strength" && this.grabArrow(e)) return;
    const h = this.hit(e);
    if (s.tab === "prepare" && s.tool === "paint" && h) {
      this.stroke = { id: h.id, hit: new Set(), slot: e.shiftKey ? 0 : s.paintSlot };
      if (s.selected !== h.id) select(h.id);
      this.hold(e);
      this.dab(h);
      return;
    }
    this.down = { x: e.clientX, y: e.clientY, id: h?.id ?? null, from: h?.point ?? new THREE.Vector3(), at: [0, 0], moved: false };
    // With the move tool, a part can be dragged across the plate directly.
    if (h && s.tab === "prepare" && s.tool === "move" && s.selected === h.id) {
      this.down.at = [h.part.mesh.position.x, h.part.mesh.position.y];
      this.hold(e);
    }
  };
  private hold(e: PointerEvent) {
    this.orbit.enabled = false;
    this.renderer.domElement.setPointerCapture(e.pointerId);
    e.stopPropagation();
  }

  private onMove = (e: PointerEvent) => {
    if (this.pull) return this.pullArrow(e);
    if (this.stroke) {
      const h = this.hit(e);
      if (h?.id === this.stroke.id) this.dab(h);
      this.showBrush(h?.point ?? null);
      return;
    }
    if (this.down && Math.hypot(e.clientX - this.down.x, e.clientY - this.down.y) > 4) this.down.moved = true;
    if (this.down?.moved && !this.orbit.enabled && this.down.id !== null) {
      const p = this.parts.get(this.down.id);
      const at = this.aim(e).intersectPlane(new THREE.Plane(Z, -this.down.from.z), new THREE.Vector3());
      if (p && at) {
        p.mesh.position.set(this.down.at[0] + at.x - this.down.from.x, this.down.at[1] + at.y - this.down.from.y, 0);
        p.mesh.updateMatrixWorld();
        this.mods.position.set(p.mesh.position.x + p.data.at[0], p.mesh.position.y + p.data.at[1], 0);
        this.brackets.geometry.dispose();
        this.brackets.geometry = corners(this.boxOf(p));
        this.draw();
      }
      return;
    }
    if (e.buttons) return;
    const s = this.last;
    if (s.tab === "prepare" && s.tool === "paint") this.showBrush(this.hit(e)?.point ?? null);
    else if ((s.tab === "prepare" && s.tool === "face") || (s.tab === "strength" && s.picking)) this.hover(this.hit(e));
    else if (s.tab === "strength") this.renderer.domElement.style.cursor = this.arrowAt(e) ? "grab" : "";
  };

  private onUp = (e: PointerEvent) => {
    const s = this.last;
    if (this.pull) {
      this.pull = null;
      this.orbit.enabled = true;
      return;
    }
    if (this.stroke) {
      const { id, hit, slot } = this.stroke;
      this.stroke = null;
      this.orbit.enabled = true;
      const kind = this.last.paintKind;
      if (kind === "color") void paint(id, [...hit], slot);
      else paintPurpose(id, [...hit], kind, slot);
      return;
    }
    const d = this.down;
    this.down = null;
    if (!d) return;
    const dragged = !this.orbit.enabled;
    if (dragged) this.orbit.enabled = true;
    if (d.moved) {
      const o = dragged && s.project.objects.find((x) => x.id === d.id);
      const p = o && this.parts.get(o.id);
      if (o && p) void setTransform(o.id, { ...o.transform, translate: [p.mesh.position.x + p.data.at[0], p.mesh.position.y + p.data.at[1]] });
      return;
    }
    const h = this.hit(e);
    if (s.tab === "prepare") {
      if (s.tool === "face" && h) {
        select(h.id);
        void orient(h.id, h.triangle);
        useStore.setState({ tool: "select" });
      } else select(h?.id ?? null);
    } else if (s.tab === "strength" && s.picking && h) {
      const r = this.regionsOf(h.part);
      const tris = r.grow(h.triangle, s.pickCurved);
      const got = r.pick(tris, s.pickCurved);
      const move = h.part.mesh.position;
      const shift = (v: Vec3): Vec3 => [v[0] + move.x, v[1] + move.y, v[2]];
      const surface = this.cutOut(h.part, tris);
      for (let i = 0; i < surface.length; i += 3) surface.set(shift([surface[i], surface[i + 1], surface[i + 2]]), i);
      addPick(h.id, { pick: got.pick, label: got.label, surface }, shift(got.anchor));
    }
  };

  private cutOut(p: Part, tris: number[]): Float32Array<ArrayBuffer> {
    const v = new Float32Array(tris.length * 9);
    tris.forEach((t, i) => v.set(p.data.positions.subarray(t * 9, t * 9 + 9), i * 9));
    return v;
  }
  private hover(h: ReturnType<Viewport["hit"]>) {
    this.brush.visible = false;
    this.highlight.visible = !!h;
    if (h) {
      const curved = this.last.tab === "strength" && this.last.pickCurved;
      const tris = this.regionsOf(h.part).grow(h.triangle, curved);
      const v = this.cutOut(h.part, tris);
      this.highlight.geometry.dispose();
      this.highlight.geometry = new THREE.BufferGeometry().setAttribute("position", new THREE.BufferAttribute(v, 3));
      this.highlight.position.copy(h.part.mesh.position);
    }
    this.draw();
  }

  private showBrush(at: THREE.Vector3 | null) {
    this.brush.visible = !!at;
    if (at) {
      this.brush.position.copy(at);
      this.brush.scale.setScalar(this.last.brush);
      const { paintKind, paintSlot, project } = this.last;
      const color = paintKind === "color" ? project.resolved.filaments[paintSlot - 1]?.filament_colour : paintSlot && PURPOSES[paintSlot === 1 ? "support_enforcer" : "support_blocker"].color;
      this.brush.material.color.set(String(color || "#fff"));
    }
    this.draw();
  }
  private dab(h: NonNullable<ReturnType<Viewport["hit"]>>) {
    const stroke = this.stroke!;
    const ball = new THREE.Sphere(h.point.clone().sub(h.part.mesh.position), this.last.brush);
    const hit: number[] = [];
    h.part.bvh.shapecast({
      intersectsBounds: (b) => ball.intersectsBox(b),
      intersectsTriangle: (tri, i) => {
        if (tri.intersectsSphere(ball) && !stroke.hit.has(i)) hit.push(i);
        return false;
      },
    });
    if (!hit.includes(h.triangle) && !stroke.hit.has(h.triangle)) hit.push(h.triangle);
    hit.forEach((t) => stroke.hit.add(t));
    const o = this.last.project.objects.find((x) => x.id === stroke.id)!;
    this.recolor(h.part, o.slot, h.part.data.paint, hit, stroke.slot);
    this.draw();
  }

  // ---- Modifiers ----

  private buildMods(s: S) {
    for (const m of this.mods.children as THREE.Mesh[]) {
      m.geometry.dispose();
      (m.material as THREE.Material).dispose();
    }
    this.mods.clear();
    const o = s.tab === "prepare" && s.project.objects.find((x) => x.id === s.selected);
    if (!o) return;
    this.mods.position.set(...o.transform.translate, 0);
    o.modifiers.forEach((m, i) => {
      const v = m.volume;
      let g: THREE.BufferGeometry;
      const at = new THREE.Vector3();
      if ("box" in v) {
        const [a, b] = [new THREE.Vector3(...v.box.min), new THREE.Vector3(...v.box.max)];
        g = new THREE.BoxGeometry(...b.clone().sub(a).toArray());
        at.addVectors(a, b).multiplyScalar(0.5);
      } else if ("cylinder" in v) {
        g = new THREE.CylinderGeometry(v.cylinder.radius, v.cylinder.radius, v.cylinder.height, 64).rotateX(Math.PI / 2);
        at.set(...v.cylinder.center).z += v.cylinder.height / 2;
      } else if ("sphere" in v) {
        g = new THREE.SphereGeometry(v.sphere.radius, 48, 32);
        at.set(...v.sphere.center);
      } else if ("height" in v) {
        g = new THREE.BoxGeometry(o.info.size[0] + 4, o.info.size[1] + 4, Math.max(0.05, v.height.to - v.height.from));
        at.set(0, 0, (v.height.from + v.height.to) / 2);
      } else return;
      const on = s.activeModifier === i;
      const color = PURPOSES[m.purpose].color;
      const body = new THREE.Mesh(g, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: on ? 0.38 : 0.2, depthWrite: false }));
      // Drawn through the part as well, or a region inside it could not be seen.
      const edge = new THREE.LineSegments(new THREE.EdgesGeometry(g, 30), new THREE.LineBasicMaterial({ color, transparent: true, opacity: on ? 1 : 0.6, depthTest: false }));
      const ghost = new THREE.Mesh(g, new THREE.MeshBasicMaterial({ color, transparent: true, opacity: on ? 0.2 : 0.08, depthWrite: false, depthTest: false }));
      for (const x of [body, ghost, edge]) {
        x.position.copy(at);
        x.renderOrder = 2;
        this.mods.add(x);
      }
    });
  }

  /** Picture of the parts on a clear background, for printer screens. Base64 PNG. */
  thumbnail(size: number): string | undefined {
    if (!this.parts.size) return undefined;
    const box = new THREE.Box3();
    const was = [...this.parts.values()].map((p) => ({ p, visible: p.mesh.visible, lines: p.contours.uLines.value }));
    for (const { p } of was) {
      p.mesh.visible = true;
      p.contours.uLines.value = 0;
      box.union(this.boxOf(p));
    }
    const shown = this.scene.children.map((c) => [c, c.visible] as const);
    for (const [c] of shown) c.visible = c === this.partGroup || c === this.camera || (c as THREE.Light).isLight === true;
    const { background } = this.scene;
    this.scene.background = null;
    const [at, turn, ratio, aspect] = [this.camera.position.clone(), this.camera.quaternion.clone(), this.renderer.getPixelRatio(), this.camera.aspect];
    const ball = box.getBoundingSphere(new THREE.Sphere());
    this.camera.position.copy(ball.center).addScaledVector(new THREE.Vector3(0.42, -1, 0.72).normalize(), (ball.radius * 1.02) / Math.sin(rad(this.camera.fov / 2)));
    this.camera.lookAt(ball.center);
    this.camera.aspect = 1;
    this.camera.updateProjectionMatrix();
    this.renderer.setPixelRatio(1);
    this.renderer.setSize(size, size, false);
    this.renderer.setClearColor(0, 0);
    this.renderer.render(this.scene, this.camera);
    const png = this.renderer.domElement.toDataURL("image/png").split(",")[1];
    this.camera.position.copy(at);
    this.camera.quaternion.copy(turn);
    this.camera.aspect = aspect;
    this.renderer.setPixelRatio(ratio);
    this.scene.background = background;
    for (const [c, v] of shown) c.visible = v;
    for (const { p, visible, lines } of was) {
      p.mesh.visible = visible;
      p.contours.uLines.value = lines;
    }
    this.fit();
    // The canvas was just used for the picture, so repaint it before the next frame is shown.
    this.renderer.render(this.scene, this.camera);
    return png;
  }

  // ---- Collisions ----

  private buildMarks(s: S) {
    this.marks.clear();
    const list = s.tab === "preview" ? (s.summary?.collisions ?? []) : [];
    if (!list.length) return;
    const show = list.slice(0, 2000);
    for (const [r, opacity, depthTest] of [[1.1, 0.95, true], [2.2, 0.35, false]] as const) {
      const m = new THREE.InstancedMesh(new THREE.SphereGeometry(r, 16, 12), new THREE.MeshBasicMaterial({ color: 0xff2f3f, transparent: true, opacity, depthTest }), show.length);
      show.forEach((c, i) => m.setMatrixAt(i, new THREE.Matrix4().makeTranslation(c.x, c.y, c.z)));
      m.renderOrder = 3;
      this.marks.add(m);
    }
  }

  // ---- Strength ----

  private buildCloud(s: S) {
    if (this.cloud) {
      this.scene.remove(this.cloud);
      this.cloud.dispose();
      this.cloud = null;
    }
    if (s.tab !== "strength" || !s.report) return;
    const { cloud: c, voxel } = s.report;
    const [pos, util, disp] = [f32(c.positions), f32(c.utilization), f32(c.displacement)];
    const m = new THREE.InstancedMesh(new THREE.BoxGeometry(voxel, voxel, voxel), new THREE.MeshLambertMaterial(), c.count);
    const colors = new Float32Array(c.count * 3);
    let [lo, hi] = [Infinity, -Infinity];
    for (let i = 1; i < pos.length; i += 3) [lo, hi] = [Math.min(lo, pos[i]), Math.max(hi, pos[i])];
    // The section plane moves through the part from the front, which is the side facing the camera at first.
    const cut = lo + (hi - lo) * (1 - s.clip) - 1e-3;
    // A zone of the line plan is laid open by taking off what lies above it.
    const zone = s.lineZone === null ? undefined : linePlan(s)?.lines[s.lineZone];
    const roof = zone ? zone.z[1] - voxel * 0.25 : Infinity;
    const top = new Map<string, number>();
    const color = new THREE.Color();
    const mat = new THREE.Matrix4();
    let n = 0;
    for (let i = 0; i < c.count; i++) {
      if (pos[i * 3 + 1] < cut || pos[i * 3 + 2] > roof) continue;
      if (zone && pos[i * 3 + 2] > zone.z[0]) {
        const key = `${Math.round(pos[i * 3] / voxel)},${Math.round(pos[i * 3 + 1] / voxel)}`;
        const was = top.get(key);
        if (was === undefined || pos[was * 3 + 2] < pos[i * 3 + 2]) top.set(key, i);
      }
      const u = util[i];
      const k = Math.min(255, Math.max(0, Math.round(u * 255))) * 3;
      const q = u >= 1 ? OVER : [RAMP[k], RAMP[k + 1], RAMP[k + 2]];
      color.setRGB(q[0] / 255, q[1] / 255, q[2] / 255, THREE.SRGBColorSpace).toArray(colors, n * 3);
      m.setMatrixAt(n++, mat.makeTranslation(pos[i * 3] + disp[i * 3] * s.deform, pos[i * 3 + 1] + disp[i * 3 + 1] * s.deform, pos[i * 3 + 2] + disp[i * 3 + 2] * s.deform));
    }
    m.count = n;
    // Exaggerated bending can push the part through the plate, which would hide it.
    let low = 0;
    for (let i = 2; i < pos.length; i += 3) low = Math.min(low, pos[i] + disp[i] * s.deform - voxel / 2);
    m.position.z = -low;
    m.instanceColor = new THREE.InstancedBufferAttribute(colors, 3);
    m.frustumCulled = false;
    this.cloud = m;
    this.scene.add(m);
    if (zone) m.add(this.strokes(zone, [...top.values()], pos, disp, voxel, s.deform));
  }

  /** Strokes along the solid lines of a zone: long for the main direction, short for lines that cross it. */
  private strokes(zone: LineZone, cells: number[], pos: Float32Array, disp: Float32Array, voxel: number, deform: number): THREE.Object3D {
    const at = (i: number) => new THREE.Vector3(...[0, 1, 2].map((k) => pos[i * 3 + k] + disp[i * 3 + k] * deform));
    const inside = (i: number) => !zone.area || (pos[i * 3] > zone.area[0] && pos[i * 3] < zone.area[2] && pos[i * 3 + 1] > zone.area[1] && pos[i * 3 + 1] < zone.area[3]);
    const list = cells.filter(inside);
    const pitch = Math.max(3 * voxel, Math.sqrt((list.length * voxel * voxel) / 130));
    const key = (x: number, y: number) => `${Math.round(x / voxel)},${Math.round(y / voxel)}`;
    const solid = new Set(list.map((i) => key(pos[i * 3], pos[i * 3 + 1])));
    const marks: { p: THREE.Vector3; a: number; long: number; wide: number }[] = [];
    if (zone.outline) {
      // Along the edge itself: strokes on every side of a cell that faces out.
      for (const i of list)
        for (const [dx, dy] of [[1, 0], [-1, 0], [0, 1], [0, -1]])
          if (!solid.has(key(pos[i * 3] + dx * voxel, pos[i * 3 + 1] + dy * voxel))) {
            const p = at(i);
            marks.push({ p: p.add(new THREE.Vector3(-dx, -dy, 0).multiplyScalar(voxel * 0.6)), a: dx ? Math.PI / 2 : 0, long: voxel * 1.05, wide: 0.16 });
          }
    } else {
      const [main, ...rest] = zone.angles ?? [0];
      const count = new Map<number, number>();
      for (const a of [main, ...rest]) count.set(a, (count.get(a) ?? 0) + 1);
      const most = Math.max(...count.values());
      const grid = new Map<string, number>();
      for (const i of list) {
        const [gx, gy] = [Math.floor(pos[i * 3] / pitch), Math.floor(pos[i * 3 + 1] / pitch)];
        const off = (i: number) => Math.hypot(pos[i * 3] - (gx + 0.5) * pitch, pos[i * 3 + 1] - (gy + 0.5) * pitch);
        const k = `${gx},${gy}`;
        const was = grid.get(k);
        if (was === undefined || off(i) < off(was)) grid.set(k, i);
      }
      for (const i of grid.values()) for (const [a, n] of count) marks.push({ p: at(i), a: rad(a), long: pitch * (n === most ? 0.86 : 0.34), wide: 0.13 });
    }
    const m = new THREE.InstancedMesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial({ color: 0x12202b }), marks.length);
    const turn = new THREE.Quaternion();
    marks.forEach(({ p, a, long, wide }, i) => {
      p.z += voxel * 0.5 + 0.08;
      const w = Math.min(0.55, wide * pitch);
      m.setMatrixAt(i, new THREE.Matrix4().compose(p, turn.setFromAxisAngle(new THREE.Vector3(0, 0, 1), a), new THREE.Vector3(long, w, 0.12)));
    });
    m.frustumCulled = false;
    return m;
  }

  private buildArrows(s: S) {
    this.arrows.clear();
    if (s.tab !== "strength") return;
    if (!this.pull) {
      const max = Math.max(1, ...s.loads.map((l) => Math.hypot(...l.force)));
      this.forceScale = 34 / max;
    }
    const css = getComputedStyle(document.documentElement);
    const ink = new THREE.Color(css.getPropertyValue("--ink").trim());
    for (const l of s.loads) {
      const f = new THREE.Vector3(...l.force);
      const len = Math.max(6, f.length() * this.forceScale);
      const dir = f.lengthSq() ? f.clone().normalize() : new THREE.Vector3(0, 0, -1);
      const active = l.id === s.activeLoad;
      const mat = new THREE.MeshBasicMaterial({ color: active ? 0xff8a3c : ink, depthTest: false, transparent: true, opacity: active ? 1 : 0.75 });
      const g = new THREE.Group();
      const shaft = new THREE.Mesh(new THREE.CylinderGeometry(0.7, 0.7, len - 5, 12).translate(0, (len - 5) / 2, 0), mat);
      const head = new THREE.Mesh(new THREE.ConeGeometry(2.1, 6, 20).translate(0, len - 3, 0), mat);
      g.add(shaft, head);
      g.children.forEach((c) => (c.renderOrder = 5));
      g.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir);
      g.position.set(...l.anchor);
      g.userData = { load: l.id, tip: new THREE.Vector3(...l.anchor).addScaledVector(dir, len) };
      this.arrows.add(g);
    }
    for (const f of [...s.fixtures, ...s.loads]) {
      if (s.report) continue;
      const g = new THREE.BufferGeometry().setAttribute("position", new THREE.BufferAttribute(f.surface, 3));
      this.arrows.add(new THREE.Mesh(g, new THREE.MeshBasicMaterial({ color: "force" in f ? 0xff8a3c : ink, transparent: true, opacity: 0.6, polygonOffset: true, polygonOffsetFactor: -2, side: THREE.DoubleSide })));
    }
  }
  private arrowAt(e: PointerEvent): { load: number; tip: THREE.Vector3 } | null {
    const r = this.renderer.domElement.getBoundingClientRect();
    for (const g of this.arrows.children) {
      if (!g.userData.tip) continue;
      const v = (g.userData.tip as THREE.Vector3).clone().project(this.camera);
      if (Math.hypot(((v.x + 1) / 2) * r.width + r.left - e.clientX, ((1 - v.y) / 2) * r.height + r.top - e.clientY) < 18) return { load: g.userData.load, tip: g.userData.tip };
    }
    return null;
  }
  private grabArrow(e: PointerEvent): boolean {
    const a = this.arrowAt(e);
    if (!a) return false;
    const n = this.camera.getWorldDirection(new THREE.Vector3());
    this.pull = { ...a, plane: new THREE.Plane().setFromNormalAndCoplanarPoint(n, a.tip) };
    editLoads({ activeLoad: a.load });
    this.hold(e);
    return true;
  }
  private pullArrow(e: PointerEvent) {
    const p = this.pull!;
    const at = this.aim(e).intersectPlane(p.plane, new THREE.Vector3());
    const l = this.last.loads.find((x) => x.id === p.load);
    if (!at || !l) return;
    const f = at.sub(new THREE.Vector3(...l.anchor)).divideScalar(this.forceScale);
    // Shift keeps the force on the nearest axis.
    if (e.shiftKey) {
      const k = [f.x, f.y, f.z].map(Math.abs);
      const main = k.indexOf(Math.max(...k));
      f.set(main === 0 ? f.x : 0, main === 1 ? f.y : 0, main === 2 ? f.z : 0);
    }
    const force = f.toArray().map((v) => Math.round(v)) as Vec3;
    editLoads({ loads: this.last.loads.map((x) => (x.id === p.load ? { ...x, force } : x)) });
  }
}

// ---- Helpers ----

export function polygons(s: string): THREE.Vector2[][] {
  return s
    .split(";")
    .map((poly) => poly.split(",").map((p) => p.trim().split("x").map(Number)).filter((p) => p.length === 2 && p.every(Number.isFinite)).map(([x, y]) => new THREE.Vector2(x, y)))
    .filter((p) => p.length > 2);
}
function lines(v: number[], color: THREE.Color) {
  const g = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(v, 3));
  return new THREE.LineSegments(g, new THREE.LineBasicMaterial({ color }));
}
function roundedRect(w: number, d: number, r: number) {
  const s = new THREE.Shape();
  const [x, y] = [-w / 2, -d / 2];
  s.moveTo(x + r, y).lineTo(x + w - r, y).quadraticCurveTo(x + w, y, x + w, y + r).lineTo(x + w, y + d - r).quadraticCurveTo(x + w, y + d, x + w - r, y + d);
  s.lineTo(x + r, y + d).quadraticCurveTo(x, y + d, x, y + d - r).lineTo(x, y + r).quadraticCurveTo(x, y, x + r, y);
  return new THREE.ShapeGeometry(s);
}
/** Corner brackets around a box: shows the selection without hiding the part. */
function corners(b: THREE.Box3) {
  const v: number[] = [];
  const size = b.getSize(new THREE.Vector3());
  const l = Math.max(2, Math.min(size.x, size.y, size.z) * 0.28);
  for (let i = 0; i < 8; i++) {
    const at = [0, 1, 2].map((k) => ((i >> k) & 1 ? b.max : b.min).getComponent(k));
    for (let k = 0; k < 3; k++) {
      const to = [...at];
      to[k] += (i >> k) & 1 ? -l : l;
      v.push(...at, ...to);
    }
  }
  return new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(v, 3));
}
/** Printer name on the front edge of the plate, which also shows where the front is. */
function label(text: string, color: THREE.Color, x: number, y: number, width: number, centered: boolean) {
  const c = document.createElement("canvas");
  c.width = 1024;
  c.height = 96;
  const g = c.getContext("2d")!;
  g.font = "600 60px 'Inter Variable', sans-serif";
  g.fillStyle = "#" + color.getHexString();
  g.textBaseline = "middle";
  g.textAlign = centered ? "center" : "left";
  g.fillText(text, centered ? 512 : 0, 48);
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  t.anisotropy = 8;
  const h = (width * 96) / 1024;
  const m = new THREE.Mesh(new THREE.PlaneGeometry(width, h), new THREE.MeshBasicMaterial({ map: t, transparent: true, depthWrite: false }));
  m.position.set(centered ? x : x + width / 2, y + h / 2, 0.06);
  return m;
}
