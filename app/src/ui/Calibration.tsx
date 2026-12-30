import { useState } from "react";
import type { CalibrationKind } from "../api/types";
import { calibrate, useStore } from "../store";
import { Dialog } from "./Dialog";

const KINDS: { kind: CalibrationKind; name: string; about: string; unit: string }[] = [
  { kind: "temperature_tower", name: "Temperature tower", about: "Prints one section per nozzle temperature. Pick the cleanest one.", unit: "°C" },
  { kind: "flow", name: "Flow", about: "Prints patches with different flow. Pick the smoothest top.", unit: "ratio" },
  { kind: "pressure_advance", name: "Pressure advance", about: "Changes pressure advance along the print. Pick the height with the sharpest corners.", unit: "s" },
  { kind: "max_flow", name: "Maximum flow", about: "Speeds up until the hotend cannot keep up.", unit: "mm³/s" },
  { kind: "retraction", name: "Retraction", about: "Changes retraction with height. Pick the shortest length without strings.", unit: "mm" },
];

export function CalibrationDialog({ onClose }: { onClose: () => void }) {
  const parts = useStore((s) => s.project.objects.length);
  const [kind, setKind] = useState<CalibrationKind>("temperature_tower");
  const [range, setRange] = useState({ from: "", to: "", step: "" });
  const [working, setWorking] = useState(false);
  const now = KINDS.find((k) => k.kind === kind)!;
  const num = (v: string) => (v.trim() ? Number(v.replace(",", ".")) : undefined);
  const bad = Object.values(range).some((v) => v.trim() && !Number.isFinite(num(v)));
  return (
    <Dialog title="Calibration print" onClose={onClose}>
      <form
        className="form"
        onSubmit={async (e) => {
          e.preventDefault();
          setWorking(true);
          const ok = await calibrate({ kind, from: num(range.from), to: num(range.to), step: num(range.step) });
          setWorking(false);
          if (ok) onClose();
        }}
      >
        <div className="choices" role="radiogroup" aria-label="Test print">
          {KINDS.map((k) => (
            <label key={k.kind}>
              <input type="radio" name="kind" checked={k.kind === kind} onChange={() => (setKind(k.kind), setRange({ from: "", to: "", step: "" }))} />
              <span>
                {k.name}
                <small>{k.about}</small>
              </span>
            </label>
          ))}
        </div>
        <div className="triple">
          {(["from", "to", "step"] as const).map((k) => (
            <label key={k} className="stack">
              {`${k[0].toUpperCase()}${k.slice(1)} (${now.unit})`}
              <input className="text" inputMode="decimal" placeholder="Automatic" value={range[k]} onChange={(e) => setRange({ ...range, [k]: e.target.value })} />
            </label>
          ))}
        </div>
        {parts > 0 && <p className="notice">This removes everything on the plate. Save the project first if you need it.</p>}
        <button type="submit" className="button strong" disabled={working || bad}>
          {working ? "Creating" : parts ? "Replace plate with test print" : "Create test print"}
        </button>
      </form>
    </Dialog>
  );
}
