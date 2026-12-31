import { useEffect, useRef, useState } from "react";
import { Code, Pause, Plus } from "lucide-react";
import type { Change } from "../api/types";
import { setChanges, slotColor, useStore } from "../store";
import { ChangeEditor } from "./ColorsPanel";
import { Popover } from "./controls";
import { railLine } from "./shapes";

const W = 14;

/** Height of the print, drawn as a section through its layers. Holds the layer range and the changes. */
export function LayerRail({ onHover }: { onHover: (z: number | null) => void }) {
  const { tab, project, preview, layers, summary, stale, busy } = useStore();
  const track = useRef<HTMLDivElement>(null);
  const [h, setH] = useState(400);
  const [over, setOver] = useState<number | null>(null);
  const [edit, setEdit] = useState<{ index: number; anchor: DOMRect } | null>(null);
  const empty = !project.objects.length;
  useEffect(() => {
    if (empty) return;
    const o = new ResizeObserver(() => track.current && setH(track.current.clientHeight));
    o.observe(track.current!);
    return () => o.disconnect();
  }, [empty]);
  const showing = tab === "preview" && !!preview;
  const lz = preview?.layerZ ?? [];
  const top = showing ? (lz.at(-1) ?? 1) : Math.max(0, ...project.objects.map((o) => o.info.max[2]));
  const mode = String(project.resolved.process.np_mode ?? "planar");
  const lh = Number(project.resolved.process.layer_height) || 0.2;
  const y = (z: number) => h - (z / (top || 1)) * h;
  const zAt = (clientY: number) => {
    const r = track.current!.getBoundingClientRect();
    return Math.max(0, Math.min(top, ((r.bottom - clientY) / r.height) * top));
  };
  const layerAt = (z: number) => {
    let [a, b] = [0, lz.length - 1];
    while (a < b) {
      const m = (a + b) >> 1;
      if (lz[m] < z - 1e-6) a = m + 1;
      else b = m;
    }
    return a > 0 && z - lz[a - 1] < lz[a] - z ? a - 1 : a;
  };
  const snap = (z: number) => (showing ? lz[layerAt(z)] : Math.round(z / lh) * lh);
  const setRange = (which: 0 | 1, layer: number) => {
    const v = Math.max(0, Math.min(lz.length - 1, layer));
    const [lo, hi] = useStore.getState().layers;
    useStore.setState({ layers: which ? [Math.min(lo, v), v] : [v, Math.max(hi, v)], move: Infinity });
  };
  const drag = (which: 0 | 1) => (e: React.PointerEvent) => {
    e.preventDefault();
    (e.currentTarget as HTMLElement).focus();
    const move = (m: PointerEvent) => setRange(which, layerAt(zAt(m.clientY)));
    const stop = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", stop);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", stop);
  };
  const keys = (which: 0 | 1) => (e: React.KeyboardEvent) => {
    const d = { ArrowUp: 1, ArrowRight: 1, ArrowDown: -1, ArrowLeft: -1, PageUp: 10, PageDown: -10, Home: -1e9, End: 1e9 }[e.key];
    if (d === undefined) return;
    e.preventDefault();
    e.stopPropagation();
    setRange(which, layers[which] + d * (e.shiftKey ? 5 : 1));
  };
  const add = (z: number, anchor: DOMRect) => {
    const n = project.filaments.length;
    const before = project.changes.filter((c) => c.slot && c.z <= z).at(-1)?.slot ?? project.objects[0]?.slot ?? 1;
    const c: Change = n > 1 ? { z: +z.toFixed(2), slot: (before % n) + 1 } : { z: +z.toFixed(2), pause: true };
    const next = [...project.changes, c].sort((a, b) => a.z - b.z);
    void setChanges(next);
    setEdit({ index: next.indexOf(c), anchor });
  };
  const update = (c: Change) => {
    const next = project.changes.map((x, i) => (i === edit!.index ? c : x)).sort((a, b) => a.z - b.z);
    setEdit({ ...edit!, index: next.indexOf(c) });
    void setChanges(next);
  };

  const bands: { from: number; to: number; slot: number }[] = [];
  let slot = project.objects[0]?.slot ?? 1;
  let from = 0;
  for (const c of [...project.changes.filter((c) => c.slot && c.z <= top), { z: top, slot: 0 }]) {
    bands.push({ from, to: c.z, slot });
    from = c.z;
    slot = c.slot!;
  }
  const spacing = Math.max(7, h / Math.max(1, top / lh));
  const lines: number[] = [];
  // Straight lines say nothing; only a curved shape is worth drawing.
  if (mode !== "planar" && mode !== "top_surface") for (let v = h; v > -8; v -= spacing * 1.6) lines.push(v);
  const [zLo, zHi] = showing ? [layers[0] ? lz[layers[0] - 1] : 0, lz[layers[1]] ?? top] : [0, top];
  const near = over !== null && project.changes.some((c) => Math.abs(y(c.z) - y(over)) < 12);

  if (empty) return <div className="rail" aria-hidden="true" />;
  return (
    <div className="rail" aria-label="Layers">
      <div className="rail-top">{top.toFixed(1)} mm</div>
      <div
        className="rail-track"
        ref={track}
        onPointerMove={(e) => {
          const z = snap(zAt(e.clientY));
          setOver(z);
          onHover(z);
        }}
        onPointerLeave={() => (setOver(null), onHover(null))}
      >
        <svg width={W} height={h} aria-hidden="true" onPointerDown={(e) => showing && setRange(1, layerAt(zAt(e.clientY)))}>
          <clipPath id="rail-clip">
            <rect width={W} height={h} rx={7} />
          </clipPath>
          <g clipPath="url(#rail-clip)">
            {bands.map((b, i) => (
              <rect key={i} width={W} y={y(b.to)} height={Math.max(0, y(b.from) - y(b.to))} fill={slotColor(b.slot)} />
            ))}
            {lines.map((v) => (
              <path key={v} d={railLine(mode, v, W, 8)} className="rail-line" />
            ))}
            <rect width={W} height={Math.max(0, y(zHi))} className="rail-off" />
            <rect width={W} y={y(zLo)} height={Math.max(0, h - y(zLo))} className="rail-off" />
          </g>
        </svg>
        {showing &&
          ([1, 0] as const).map((w) => (
            <div
              key={w}
              className="rail-handle"
              data-end={w ? "top" : "bottom"}
              role="slider"
              tabIndex={0}
              aria-orientation="vertical"
              aria-label={w ? "Highest layer shown" : "Lowest layer shown"}
              aria-valuemin={1}
              aria-valuemax={lz.length}
              aria-valuenow={layers[w] + 1}
              aria-valuetext={`Layer ${layers[w] + 1}, ${(lz[layers[w]] ?? 0).toFixed(2)} mm`}
              style={{ top: y(w ? zHi : zLo) }}
              onPointerDown={drag(w)}
              onKeyDown={keys(w)}
            >
              <span>
                {(w || layers[0] > 0) && layers[w] + 1}
                {!!w && <small>{(lz[layers[1]] ?? 0).toFixed(2)} mm</small>}
              </span>
            </div>
          ))}
        {project.changes.map((c, i) => (
          <button key={i} type="button" className="rail-change" style={{ top: y(Math.min(c.z, top)) }} aria-label={`Edit ${c.slot ? `change to filament ${c.slot}` : c.pause ? "pause" : "G-code"} at ${c.z} mm`} disabled={!!busy} onClick={(e) => setEdit({ index: i, anchor: e.currentTarget.getBoundingClientRect() })}>
            {c.slot ? <i style={{ background: slotColor(c.slot) }} /> : null}
            {c.pause ? <Pause size={11} /> : !c.slot ? <Code size={11} /> : null}
          </button>
        ))}
        {over !== null && !near && !busy && over > 0 && (
          <button type="button" className="rail-add" style={{ top: y(over) }} aria-label={`Add a change at ${over.toFixed(2)} mm`} onClick={(e) => add(over, e.currentTarget.getBoundingClientRect())}>
            <Plus size={12} />
            {!showing || Math.abs(y(over) - y(zHi)) > 24 ? over.toFixed(1) : ""}
          </button>
        )}
      </div>
      {showing && summary && <div className="rail-bottom">{stale ? "Out of date" : `${lz.length} layers`}</div>}
      {edit && project.changes[edit.index] && (
        <Popover anchor={edit.anchor} side="left" onClose={() => setEdit(null)} label="Change at this height">
          <ChangeEditor
            key={edit.index}
            change={project.changes[edit.index]}
            max={top}
            onChange={update}
            onRemove={() => {
              void setChanges(project.changes.filter((_, i) => i !== edit.index));
              setEdit(null);
            }}
          />
        </Popover>
      )}
    </div>
  );
}
