import { useEffect, useRef, useState, type RefObject } from "react";
import { ArrowDownToLine, Brush, CopyPlus, Expand, Move, MousePointer2, RotateCw, Scaling, Slice, Trash2, TriangleAlert, WandSparkles } from "lucide-react";
import type { Model, Transform, Vec3 } from "../api/types";
import { pickModels } from "../api/files";
import { trim } from "../format";
import { cancel, cutPart, duplicate, endCalibration, loadModels, orient, remove, setTool, setTransform, slotColor, staysPut, useStore, PURPOSES, type Tool } from "../store";
import { Viewport } from "../three/Viewport";
import type { Range } from "../three/Beads";
import { IconButton, NumberInput, Segmented, Swatch } from "./controls";
import { SlotSelect } from "./PlatePanel";

const TOOLS: [Tool, string, string, typeof Move][] = [
  ["select", "Select", "V", MousePointer2],
  ["move", "Move", "M", Move],
  ["rotate", "Rotate", "R", RotateCw],
  ["scale", "Scale", "S", Scaling],
  ["face", "Lay a face on the plate", "F", ArrowDownToLine],
  ["cut", "Cut in two", "C", Slice],
  ["paint", "Paint colors, supports and seams", "P", Brush],
];

function Vector({ value, unit, onCommit, step, labels = ["X", "Y", "Z"], min }: { value: number[]; unit: string; onCommit: (v: number[]) => void; step?: number; labels?: string[]; min?: number }) {
  return (
    <div className="vector">
      {value.map((v, i) => (
        <label key={i}>
          {labels[i]}
          <NumberInput label={`${labels[i]} (${unit})`} value={+v.toFixed(3)} unit={unit} step={step} min={min} onCommit={(n) => onCommit(value.map((x, k) => (k === i ? n : x)))} />
        </label>
      ))}
    </div>
  );
}

function Cube({ face }: { face: "top" | "front" }) {
  return (
    <svg width="17" height="17" viewBox="0 0 17 17" fill="none" stroke="currentColor" strokeWidth="1.2" strokeLinejoin="round" aria-hidden="true">
      <path d="M1.5 6 L5.5 2 H15.5 L11.5 6 Z" fill={face === "top" ? "currentColor" : "none"} />
      <path d="M1.5 6 H11.5 V15.5 H1.5 Z" fill={face === "front" ? "currentColor" : "none"} />
      <path d="M11.5 15.5 L15.5 11.5 V2" />
    </svg>
  );
}

function CutPanel({ o }: { o: Model }) {
  const { cut, mode } = useStore();
  const set = (p: Partial<typeof cut>) => useStore.setState({ cut: { ...cut, ...p } });
  const { min, max } = o.info;
  const h = max[2] - min[2];
  const mid = [0, 1].map((i) => (min[i] + max[i]) / 2);
  const toHeight = (z: number) => set({ at: Math.min(1, Math.max(0, z / h)) });
  const z = +(h * cut.at).toFixed(2);
  return (
    <div className="tool-panel">
      <strong title={o.name}>Cut {o.name}</strong>
      <label className="cut-height">
        Height
        <input type="range" min={0} max={h} step={Math.min(0.1, h / 100)} value={h * cut.at} onChange={(e) => toHeight(+e.target.value)} />
      </label>
      <NumberInput label="Cut height (mm)" value={z} unit="mm" min={0} max={+h.toFixed(2)} step={0.2} onCommit={toHeight} />
      {mode !== "simple" && (
        <>
          <div className="cut-angle">
            <span>Tilt</span>
            <NumberInput label="Tilt of the cut (degrees)" value={cut.tilt} unit="°" min={0} max={90} step={5} onCommit={(tilt) => set({ tilt })} />
            {cut.tilt > 0 && (
              <>
                <span>Direction</span>
                <NumberInput label="Tilt direction (degrees)" value={cut.turn} unit="°" min={-360} max={360} step={15} onCommit={(turn) => set({ turn })} />
                <span>Through X</span>
                <NumberInput label="Plane passes through X (mm)" value={+(mid[0] + cut.offset[0]).toFixed(2)} unit="mm" step={1} onCommit={(x) => set({ offset: [x - mid[0], cut.offset[1]] })} />
                <span>Through Y</span>
                <NumberInput label="Plane passes through Y (mm)" value={+(mid[1] + cut.offset[1]).toFixed(2)} unit="mm" step={1} onCommit={(y) => set({ offset: [cut.offset[0], y - mid[1]] })} />
              </>
            )}
          </div>
        </>
      )}
      <Segmented
        label="Which half to keep"
        value={cut.keep}
        options={[
          { value: "both", label: "Both" },
          { value: "lower", label: "Lower" },
          { value: "upper", label: "Upper" },
        ]}
        onChange={(keep) => set({ keep })}
      />
      <p className="hint">{cut.keep === "both" ? "Both halves are placed on the plate and all parts are arranged." : `Only the ${cut.keep} half stays.`} This cannot be undone.</p>
      <button type="button" className="button strong" onClick={() => void cutPart(o.id)}>
        Cut
      </button>
    </div>
  );
}

function ToolPanel({ o }: { o: Model | undefined }) {
  const { tool, brush, paintSlot, paintKind, project, mode, outside } = useStore();
  const [uniform, setUniform] = useState(true);
  if (tool === "paint") {
    const n = project.filaments.length;
    return (
      <div className="tool-panel">
        {mode === "simple" ? (
          <strong>Paint colors</strong>
        ) : (
          <Segmented
            label="What to paint"
            value={paintKind}
            options={[
              { value: "color", label: "Color" },
              { value: "support", label: "Support" },
              { value: "seam", label: "Seam" },
            ]}
            onChange={(k) => useStore.setState({ paintKind: k, paintSlot: 1 })}
          />
        )}
        <div className="change-slots" role="group" aria-label={paintKind === "color" ? "Color to paint" : "Brush"}>
          {paintKind !== "color" &&
            ([1, 2] as const).map((v) => (
              <button key={v} type="button" aria-pressed={paintSlot === v} onClick={() => useStore.setState({ paintSlot: v })}>
                <span className="paint-choice">
                  <i style={{ background: PURPOSES[v === 1 ? "support_enforcer" : "support_blocker"].color }} />
                  {paintKind === "support" ? (v === 1 ? "Force" : "Block") : v === 1 ? "Here" : "Avoid"}
                </span>
              </button>
            ))}
          {paintKind === "color" && project.filaments.map((_, i) => (
            <button key={i} type="button" aria-pressed={paintSlot === i + 1} aria-label={`Paint with filament ${i + 1}`} onClick={() => useStore.setState({ paintSlot: i + 1 })}>
              <Swatch color={slotColor(i + 1)} n={i + 1} />
            </button>
          ))}
          <button type="button" aria-pressed={paintSlot === 0} onClick={() => useStore.setState({ paintSlot: 0 })}>
            Erase
          </button>
        </div>
        <label className="slider-row">
          Brush
          <input type="range" min={0.5} max={20} step={0.5} value={brush} onChange={(e) => useStore.setState({ brush: +e.target.value })} />
          <output>{brush} mm</output>
        </label>
        <p className="hint">{paintKind === "color" && n < 2 ? "Add a second filament to paint with." : "Drag over a part. Hold Shift to erase."}</p>
      </div>
    );
  }
  if (tool === "face")
    return (
      <div className="tool-panel">
        <strong>Lay a face on the plate</strong>
        <p className="hint">Click the flat face that should rest on the plate.</p>
      </div>
    );
  if (!o) return tool === "select" ? null : <div className="tool-panel"><p className="hint">Select a part first.</p></div>;
  if (tool === "cut") return <CutPanel o={o} />;
  const t = o.transform;
  const set = (p: Partial<Transform>) => void setTransform(o.id, { ...t, ...p });
  const scaleTo = (s: number[], i: number) => set({ scale: uniform ? (t.scale.map((v) => (v * s[i]) / t.scale[i]) as Vec3) : (s as Vec3) });
  const which = (a: number[], b: number[]) => Math.max(0, a.findIndex((v, i) => v !== b[i]));
  return (
    <div className="tool-panel">
      <strong title={o.name}>{o.name}</strong>
      {tool === "move" && <Vector value={t.translate} unit="mm" step={1} onCommit={(v) => set({ translate: v as [number, number] })} />}
      {tool === "rotate" && (
        <>
          <Vector value={t.rotate} unit="°" step={15} onCommit={(v) => set({ rotate: v as Vec3 })} />
          <div className="tool-actions">
            {["X", "Y", "Z"].map((a, i) => (
              <button key={a} type="button" className="button" onClick={() => set({ rotate: t.rotate.map((v, k) => (k === i ? ((v + 90 + 180) % 360) - 180 : v)) as Vec3 })}>
                {a} +90°
              </button>
            ))}
          </div>
        </>
      )}
      {tool === "scale" && (
        <>
          <Vector
            value={t.scale.map((v) => v * 100)}
            unit="%"
            step={5}
            min={0.1}
            onCommit={(v) => {
              const s = v.map((x) => x / 100);
              scaleTo(s, which(v.map((x) => +x.toFixed(3)), t.scale.map((x) => +(x * 100).toFixed(3))));
            }}
          />
          <label className="check">
            <input type="checkbox" checked={uniform} onChange={(e) => setUniform(e.target.checked)} /> Keep proportions
          </label>
        </>
      )}
      {(tool === "rotate" || tool === "scale") && staysPut(o) && <p className="hint">The modifiers of this part stay where they are when you {tool} it.</p>}
      {tool === "select" && (
        <>
          <span className="quiet">{o.info.size.map((v) => trim(v, 1)).join(" × ")} mm</span>
          {project.filaments.length > 1 && <SlotSelect id={o.id} slot={o.slot} />}
          {mode === "simple" && outside[o.id] && (
            <p className="notice" data-kind="bad">
              <TriangleAlert size={14} /> This part is {outside[o.id]}.
            </p>
          )}
        </>
      )}
      <div className="tool-actions">
        {(tool === "move" || tool === "rotate" || tool === "scale") && (
          <button type="button" className="button" onClick={() => set(tool === "move" ? { translate: bedCenter() } : tool === "rotate" ? { rotate: [0, 0, 0] } : { scale: [1, 1, 1] })}>
            {tool === "move" ? "Center" : "Reset"}
          </button>
        )}
        {(tool === "select" || tool === "rotate") && (
          <button type="button" className="button" onClick={() => void orient(o.id)}>
            <WandSparkles size={13} /> Auto orient
          </button>
        )}
        {tool === "select" && (
          <>
            <IconButton label="Duplicate" keys="Ctrl+D" onClick={() => void duplicate(o.id)}>
              <CopyPlus size={15} />
            </IconButton>
            <IconButton label="Delete" keys="Del" onClick={() => void remove(o.id)}>
              <Trash2 size={15} />
            </IconButton>
          </>
        )}
      </div>
    </div>
  );
}
function bedCenter(): [number, number] {
  const p = useStore.getState().project.resolved.printer;
  return [Number(p.bed_origin_x) + Number(p.bed_x) / 2, Number(p.bed_origin_y) + Number(p.bed_y) / 2];
}

function MoveBar() {
  const { layers, move, moves, preview, hidden } = useStore();
  if (!preview) return null;
  const at = Math.min(move, moves);
  const travel = !hidden.includes("travel");
  return (
    <div className="move-bar">
      <label>
        Moves in layer {layers[1] + 1}
        <input type="range" min={1} max={Math.max(1, moves)} value={at} onChange={(e) => useStore.setState({ move: +e.target.value >= moves ? Infinity : +e.target.value })} />
      </label>
      <output>
        {at} of {moves}
      </output>
      <label className="check">
        <input type="checkbox" checked={travel} onChange={() => useStore.setState({ hidden: travel ? [...hidden, "travel"] : hidden.filter((h) => h !== "travel") })} /> Travel
      </label>
    </div>
  );
}

function BusyBar() {
  const busy = useStore((s) => s.busy);
  if (!busy) return null;
  return (
    <div className="busy" role="status">
      <div>
        <strong>{busy.cancelling ? "Stopping" : busy.title}</strong>
        <span>{busy.stage}</span>
      </div>
      <progress value={busy.kind === "load" ? undefined : busy.fraction} max={1} aria-label={busy.title} />
      {busy.kind !== "load" && (
        <button type="button" className="button" disabled={busy.cancelling} onClick={cancel}>
          Cancel
        </button>
      )}
    </div>
  );
}

export function PlateView({ view, onRange, dropping }: { view: RefObject<Viewport | null>; onRange: (r: Range | null) => void; dropping: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const { tab, tool, project, selected, busy, picking, transport, report, fixtures, loads, guide } = useStore();
  const [failed, setFailed] = useState("");
  useEffect(() => {
    try {
      const v = new Viewport(host.current!);
      view.current = v;
      v.onRange = onRange;
      if (v.currentRange) onRange(v.currentRange);
      if (import.meta.env.DEV) (window as unknown as { view: unknown }).view = v;
      return () => {
        v.dispose();
        view.current = null;
      };
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    }
  }, [view, onRange]);
  const o = project.objects.find((x) => x.id === selected);
  const none = !project.objects.length;
  return (
    <main className="plate" aria-label="Build plate">
      <div className="canvas" ref={host} data-tool={tab === "prepare" ? tool : picking ? "pick" : "select"} />
      {failed && (
        <div className="plate-empty">
          <strong>The 3D view could not start</strong>
          <p>{failed}</p>
          <p>Update your graphics driver, then restart SliceNP.</p>
        </div>
      )}
      {tab === "prepare" && (
        <div className="tools">
          <div className="toolbar" role="toolbar" aria-label="Part tools" aria-orientation="vertical">
            {TOOLS.map(([t, label, key, Icon]) => (
              <IconButton key={t} label={label} keys={key} active={tool === t} disabled={none || !!busy} onClick={() => setTool(t)}>
                <Icon size={17} />
              </IconButton>
            ))}
          </div>
          {!busy && !none && <ToolPanel o={o} />}
        </div>
      )}
      <div className="views" role="toolbar" aria-label="Camera">
        <IconButton label="Fit in view" keys="0" onClick={() => view.current?.frame("home", tab === "prepare" ? selected : undefined)}>
          <Expand size={15} />
        </IconButton>
        <IconButton label="Top view" keys="7" onClick={() => view.current?.frame("top")}>
          <Cube face="top" />
        </IconButton>
        <IconButton label="Front view" keys="8" onClick={() => view.current?.frame("front")}>
          <Cube face="front" />
        </IconButton>
      </div>
      {tab === "preview" && <MoveBar />}
      {tab === "strength" && !none && !report && !picking && !(fixtures.length && loads.length) && <p className="plate-note">Fix a face, add a load, then analyze.</p>}
      {picking && <p className="plate-note" data-active="">{picking === "fixture" ? "Click each face that is held in place. Press Esc when done." : "Click the face that carries the load."}</p>}
      {none && !busy && !failed && (
        <div className="plate-empty">
          <strong>Drop a model here</strong>
          <p>STL, OBJ or 3MF</p>
          <button type="button" className="button" onClick={async () => void loadModels(await pickModels())}>
            Open model
          </button>
        </div>
      )}
      {project.calibrating && (
        <div className="guide" role="note">
          <div>
            <strong>Calibration print</strong>
            <p>{guide || "Your own plate and settings are set aside."}</p>
          </div>
          <button type="button" className="button" disabled={!!busy} onClick={() => void endCalibration()}>
            Back to my project
          </button>
        </div>
      )}
      {dropping && <div className="drop">Drop to add to the plate</div>}
      <BusyBar />
      {transport === "mock" && <span className="mock-tag">Sample data</span>}
    </main>
  );
}
