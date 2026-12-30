import { Code, Pause, Trash2, TriangleAlert } from "lucide-react";
import type { Change } from "../api/types";
import { plural } from "../format";
import { setChanges, setValues, slotColor, useStore } from "../store";
import { IconButton, NumberInput, Segmented, Swatch, TextInput } from "./controls";

/** Swaps implied by the change list alone. Parts that share layers in different colors need the slicer to count. */
function useSwaps() {
  const { project, summary, stale, meshes } = useStore();
  if (summary && !stale) return { n: summary.manual_pauses, exact: true };
  const slots = new Set(project.objects.map((o) => o.slot));
  const mixed = slots.size > 1 || project.objects.some((o) => meshes[o.id]?.paint.some((p) => p > 0));
  const manual = project.resolved.process.color_change_mode === "manual";
  let now = project.objects[0]?.slot ?? 1;
  let n = 0;
  for (const c of project.changes) {
    const swap = !!c.slot && c.slot !== now;
    if (c.slot) now = c.slot;
    if ((swap && manual) || c.pause) n++;
  }
  return { n, exact: !(mixed && manual) };
}

export function ChangeEditor({ change, onChange, onRemove, max }: { change: Change; onChange: (c: Change) => void; onRemove: () => void; max: number }) {
  const filaments = useStore((s) => s.project.resolved.filaments);
  const mode = useStore((s) => s.mode);
  return (
    <div className="change-editor">
      <div className="row">
        <label className="row-label" htmlFor="change-z">From height</label>
        <NumberInput id="change-z" value={change.z} min={0} max={+max.toFixed(2)} step={0.2} unit="mm" onCommit={(z) => onChange({ ...change, z })} />
      </div>
      <div className="change-slots" role="group" aria-label="Filament from this height">
        {filaments.map((f, i) => (
          <button key={i} type="button" aria-pressed={change.slot === i + 1} aria-label={`Change to filament ${i + 1}`} onClick={() => onChange({ ...change, slot: i + 1 })}>
            <Swatch color={String(f.filament_colour)} n={i + 1} />
          </button>
        ))}
        <button type="button" aria-pressed={!change.slot} onClick={() => onChange({ ...change, slot: undefined, pause: change.gcode ? change.pause : true })}>
          Same filament
        </button>
      </div>
      {filaments.length < 2 && <p className="hint">Add a second filament to change color here.</p>}
      <label className="check">
        <input type="checkbox" checked={!!change.pause} disabled={!change.slot && !change.gcode} onChange={(e) => onChange({ ...change, pause: e.target.checked || undefined })} />
        Pause the print here
      </label>
      <label className="stack">
        Message on the printer
        <input className="text" defaultValue={change.message ?? ""} placeholder="Optional" onBlur={(e) => e.target.value !== (change.message ?? "") && onChange({ ...change, message: e.target.value || undefined })} />
      </label>
      {(mode === "expert" || change.gcode) && (
        <label className="stack">
          G-code at this height
          <TextInput long value={change.gcode ?? ""} onCommit={(v) => onChange({ ...change, gcode: v.trim() ? v : undefined, pause: change.pause || (!change.slot && !v.trim()) || undefined })} />
        </label>
      )}
      <button type="button" className="plain" onClick={onRemove}>
        <Trash2 size={13} /> Remove
      </button>
    </div>
  );
}

export function ColorsPanel() {
  const { project } = useStore();
  const swaps = useSwaps();
  const { process, printer } = project.resolved;
  const manual = process.color_change_mode === "manual";
  const auto = Number(printer.filament_slots ?? 1);
  const used = project.filaments.length;
  const tooMany = !manual && used > auto;
  return (
    <section className="colors">
      <h3>Color changes and pauses</h3>
      <Segmented
        label="How filament is changed"
        value={manual ? "manual" : "auto"}
        options={[
          { value: "auto", label: "Automatic" },
          { value: "manual", label: "Manual swap" },
        ]}
        onChange={(v) => void setValues("process", 0, { color_change_mode: v })}
      />
      <p className="hint">{manual ? "The printer parks, stops and waits while you swap the spool." : `An AMS, MMU or tool changer swaps filament. This printer holds ${auto}.`}</p>
      {tooMany && (
        <p className="notice" data-kind="warn">
          <TriangleAlert size={14} /> {used} filaments are set up, but this printer can load {plural(auto, "filament")} by itself. Use manual swap.
        </p>
      )}
      <ul className="changes">
        {project.changes.map((c, i) => (
          <li key={i}>
            {c.slot ? <Swatch color={slotColor(c.slot)} n={c.slot} /> : c.pause ? <Pause size={14} /> : <Code size={14} />}
            <NumberInput label="Height of change" value={c.z} min={0} step={0.2} unit="mm" onCommit={(z) => void setChanges(project.changes.map((x, k) => (k === i ? { ...x, z } : x)))} />
            <span className="change-text">{c.message || (c.slot ? (c.pause ? "Change and pause" : "Change") : c.pause ? "Pause" : (c.gcode?.split("\n")[0] ?? (c.retraction !== undefined ? `Retraction ${+c.retraction.toFixed(2)} mm` : "")))}</span>
            <IconButton label={`Remove change at ${c.z} mm`} onClick={() => void setChanges(project.changes.filter((_, k) => k !== i))}>
              <Trash2 size={13} />
            </IconButton>
          </li>
        ))}
      </ul>
      {!project.changes.length && <p className="hint">Point at the layer rail on the right and press the plus button to change filament or pause at that height.</p>}
      {!swaps.exact && process.manual_change_scope === "layer" && (
        <div className="notice" data-kind="warn">
          <TriangleAlert size={14} />
          <span>
            Some layers need more than one filament, and swaps are only allowed between layers.
            <button type="button" className="link" onClick={() => void setValues("process", 0, { manual_change_scope: "any" })}>
              Allow swaps inside layers
            </button>{" "}
            This can mean hundreds of stops.
          </span>
        </div>
      )}
      {(swaps.exact ? swaps.n > 0 : process.manual_change_scope !== "layer") && (
        <p className="swaps">
          {swaps.exact ? `The printer will stop ${plural(swaps.n, "time")} and wait for you.` : "Parts share layers in different colors. Slice to count the swaps."}
        </p>
      )}
    </section>
  );
}
