import { useEffect, useMemo, useState } from "react";
import { Plus, SlidersHorizontal, X } from "lucide-react";
import type { Scope, Value } from "../api/types";
import { packsDir } from "../api/files";
import { addFilament, native, openPacks, removeFilament, setFilament, setPrinter, setProcess, setTab, setValues, slice, useLoadsKnown, useStore } from "../store";
import { ColorInput, IconButton, Picker, Switch, Tip, type Choice } from "./controls";
import { LayerShapePicker, SettingsForm } from "./SettingsForm";
import { ColorsPanel } from "./ColorsPanel";
import { SavePreset } from "./Presets";

// Each step is a set of values on top of the quality preset. Walls come first: they add the most strength per gram.
const STRENGTH: { name: string; detail: string; values: Record<string, Value> | null }[] = [
  { name: "Light", detail: "2 walls, 10% infill. For display pieces.", values: { wall_loops: 2, sparse_infill_density: 10 } },
  { name: "Standard", detail: "As the quality preset sets it.", values: null },
  { name: "Strong", detail: "5 walls, 25% cubic infill. For brackets and clips.", values: { wall_loops: 5, sparse_infill_density: 25, sparse_infill_pattern: "cubic" } },
  { name: "Maximum", detail: "8 walls, 50% cubic infill. Slow and heavy.", values: { wall_loops: 8, sparse_infill_density: 50, sparse_infill_pattern: "cubic" } },
];

function StrengthSteps() {
  const { overrides, resolved } = useStore((s) => s.project);
  const own = ["wall_loops", "sparse_infill_density", "sparse_infill_pattern"].filter((k) => k in overrides.process);
  const at = own.length ? STRENGTH.findIndex((x) => x.values && Object.entries(x.values).every(([k, v]) => resolved.process[k] === v)) : 1;
  const step = STRENGTH[at];
  return (
    <div className="field">
      <label htmlFor="strength">Strength</label>
      <input
        id="strength"
        type="range"
        min={0}
        max={3}
        step={1}
        value={at < 0 ? 1 : at}
        data-custom={at < 0 ? "" : undefined}
        aria-valuetext={step?.name ?? "Custom"}
        onChange={(e) => void setValues("process", 0, { wall_loops: undefined, sparse_infill_density: undefined, sparse_infill_pattern: undefined, ...STRENGTH[+e.target.value].values })}
      />
      <div className="steps" aria-hidden="true">
        {STRENGTH.map((x, i) => (
          <span key={x.name} data-on={i === at ? "" : undefined}>
            {x.name}
          </span>
        ))}
      </div>
      <p className="hint">{step ? step.detail : `Custom: ${resolved.process.wall_loops} walls, ${resolved.process.sparse_infill_density}% ${resolved.process.sparse_infill_pattern} infill.`}</p>
    </div>
  );
}

export function Filaments({ onEdit }: { onEdit?: (slot: number) => void }) {
  const { filaments, project } = useStore();
  const choices = useMemo<Choice[]>(() => filaments.map((f) => ({ id: f.id, name: f.name, detail: f.note, tag: f.source === "Built-in" ? undefined : f.source, group: f.kind })).sort((a, b) => a.group!.localeCompare(b.group!)), [filaments]);
  return (
    <div className="field">
      <div className="field-head">
        <span id="filament-label">{!onEdit && project.filaments.length > 1 ? "Filaments" : "Filament"}</span>
        <IconButton label="Add a filament" onClick={addFilament}>
          <Plus size={14} />
        </IconButton>
      </div>
      {project.filaments.map((f, i) => (
        <div className="slot" key={i}>
          {project.filaments.length > 1 && <span className="slot-n">{i + 1}</span>}
          <ColorInput label={`Color of filament ${i + 1}`} value={String(project.resolved.filaments[i]?.filament_colour ?? "#888888")} onCommit={(v) => void setValues("filament", i + 1, { filament_colour: v })} />
          <Picker label={`Filament ${i + 1}`} value={f} choices={choices} onPick={(id) => setFilament(i + 1, id)} footer={<Manage />} />
          <SavePreset kind="filament" slot={i + 1} />
          {onEdit && (
            <IconButton label={`Edit filament ${i + 1}`} onClick={() => onEdit(i + 1)}>
              <SlidersHorizontal size={14} />
            </IconButton>
          )}
          {project.filaments.length > 1 && (
            <IconButton label={`Remove filament ${i + 1}`} onClick={() => void removeFilament(i + 1)}>
              <X size={14} />
            </IconButton>
          )}
        </div>
      ))}
    </div>
  );
}

const Manage = () => (
  <button type="button" className="link" onClick={() => useStore.setState({ managingPresets: true })}>
    Manage and import presets
  </button>
);

/** Only built-in printers are shipped. Says so, and where a pack goes. */
function PackNote() {
  const [dir, setDir] = useState("");
  useEffect(() => void packsDir().then(setDir), []);
  return (
    <>
      <p>
        Only built-in printers are installed. An optional profile pack adds more: put the .npack file in <code>{dir}</code> and restart SliceNP.
      </p>
      {native && (
        <button type="button" className="link" onClick={() => void openPacks()}>
          Open the packs folder
        </button>
      )}
    </>
  );
}

function PrinterPicker({ onEdit }: { onEdit?: () => void }) {
  const { printers, project, packs } = useStore();
  const choices = useMemo<Choice[]>(() => printers.map((p) => ({ id: p.id, group: p.vendor, name: `${["Generic", "Yours"].includes(p.vendor) ? "" : p.vendor + " "}${p.model}`, detail: `${p.nozzle} mm nozzle`, tag: p.source === "Built-in" ? undefined : p.source })), [printers]);
  const now = printers.find((p) => p.id === project.printer);
  return (
    <div className="field">
      <div className="field-head">
        <span>Printer</span>
        {now && <span className="quiet">{now.nozzle} mm nozzle</span>}
      </div>
      <div className="slot">
        <Picker label="Printer" value={project.printer} choices={choices} onPick={setPrinter} placeholder="Choose a printer" footer={<><Manage />{!packs.length && <PackNote />}</>} />
        <SavePreset kind="printer" />
        {onEdit && (
          <IconButton label="Edit printer" onClick={onEdit}>
            <SlidersHorizontal size={14} />
          </IconButton>
        )}
      </div>
    </div>
  );
}
function ProcessPicker({ onEdit }: { onEdit?: () => void }) {
  const { processes, project } = useStore();
  const now = processes.find((p) => p.id === project.process);
  return (
    <div className="field">
      <div className="field-head">
        <span>Quality</span>
      </div>
      <div className="slot">
        <Picker label="Quality preset" value={project.process} choices={processes.map((p) => ({ id: p.id, name: p.name, detail: p.note, tag: p.source === "Built-in" ? undefined : p.source }))} onPick={(id) => void setProcess(id)} footer={<Manage />} />
        <SavePreset kind="process" />
        {onEdit && (
          <IconButton label="Edit print settings" onClick={onEdit}>
            <SlidersHorizontal size={14} />
          </IconButton>
        )}
      </div>
      {!onEdit && now?.note && <p className="hint">{now.note}</p>}
    </div>
  );
}

/** The engine can only optimize for loads it was given, so the switch leads to the strength view. */
function AutoStrength() {
  const on = useStore((s) => !!s.project.resolved.process.np_auto_strength);
  const known = useLoadsKnown();
  return (
    <div className="field">
      <div className="field inline">
        <label htmlFor="auto-strength">Optimize for strength</label>
        <Switch id="auto-strength" checked={on} onChange={(v) => (void setValues("process", 0, { np_auto_strength: v }), v && !known && setTab("strength"))} />
      </div>
      <p className="hint">{on ? (known ? "Slicing will search for the shape that best carries your loads." : "Show where the part is held and loaded, then analyze it once.") : "Picks line directions, layer shape, walls and infill for loads you set."}</p>
      {on && !known && (
        <button type="button" className="button" onClick={() => setTab("strength")}>
          Set loads
        </button>
      )}
    </div>
  );
}

export function SliceButton() {
  const { busy, project, stale, summary, outside, tab } = useStore();
  const bad = project.objects.find((o) => outside[o.id]);
  const why = !project.objects.length ? "Add a model first." : bad ? `${bad.name} is ${outside[bad.id]}.` : "";
  return (
    <div className="slice-bar">
      <Tip text={why || undefined}>
        <button type="button" className="slice" data-quiet={(summary && !stale) || tab === "strength" ? "" : undefined} disabled={!!busy || !project.objects.length} onClick={() => void slice()}>
          {busy?.kind === "slice" ? "Slicing" : summary && !stale ? "Slice again" : "Slice plate"}
        </button>
      </Tip>
      {why && <p className="hint" data-warn={bad ? "" : undefined}>{why}</p>}
    </div>
  );
}

export function LeftPanel() {
  const { mode, busy, project } = useStore();
  const [scope, setScope] = useState<Scope>("process");
  const [slot, setSlot] = useState(1);
  const p = project.resolved.process;
  const colors = project.filaments.length > 1 || project.changes.length > 0;
  return (
    <aside className="left" data-mode={mode} aria-label="Print setup">
      <fieldset disabled={!!busy}>
        {mode === "simple" ? (
          <div className="simple">
            <PrinterPicker />
            <Filaments />
            <ProcessPicker />
            <StrengthSteps />
            <div className="field inline">
              <label htmlFor="supports">Supports</label>
              <Switch id="supports" checked={!!p.enable_support} onChange={(v) => void setValues("process", 0, { enable_support: v })} />
            </div>
            <div className="field">
              <span>Layer shape</span>
              <LayerShapePicker />
            </div>
            <AutoStrength />
            {colors && <ColorsPanel />}
          </div>
        ) : (
          <>
            <div className="presets">
              <PrinterPicker onEdit={() => setScope("printer")} />
              <Filaments onEdit={(n) => (setSlot(n), setScope("filament"))} />
              <ProcessPicker onEdit={() => setScope("process")} />
            </div>
            <SettingsForm scope={scope} onScope={setScope} slot={slot} onSlot={setSlot} />
          </>
        )}
      </fieldset>
      <SliceButton />
    </aside>
  );
}
