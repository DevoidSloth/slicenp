import { useEffect, useState } from "react";
import { Crosshair, Eye, EyeOff, TriangleAlert } from "lucide-react";
import type { Vec3 } from "../api/types";
import { pickExport } from "../api/files";
import { duration, plural, roleName, trim } from "../format";
import { loadTested, useTested } from "../tested";
import { exportTo, setTab, slotColor, useStore, type ColorBy, native, openInBambuConnect } from "../store";
import { SendDialog } from "./SendDialog";
import { featureColor, RAMP_CSS } from "../three/colors";
import type { Range } from "../three/Beads";
import { Swatch, Tip } from "./controls";

const BY: [ColorBy, string][] = [
  ["feature", "Feature"],
  ["speed", "Speed"],
  ["height", "Height"],
  ["slot", "Filament"],
  ["thickness", "Layer thickness"],
];

function Legend({ range }: { range: Range | null }) {
  const { colorBy, preview, summary, hidden, project } = useStore();
  const toggle = (r: string) => useStore.setState({ hidden: hidden.includes(r) ? hidden.filter((x) => x !== r) : [...hidden, r] });
  const unit = colorBy === "speed" ? "mm/s" : "mm";
  const digits = colorBy === "thickness" ? 3 : colorBy === "speed" ? 0 : 1;
  const total = Object.values(summary!.time_by_role).reduce((a, b) => a + b, 0) || 1;
  return (
    <section>
      <div className="section-head">
        <h3 id="color-by">Color by</h3>
        <select aria-labelledby="color-by" value={colorBy} onChange={(e) => useStore.setState({ colorBy: e.target.value as ColorBy })}>
          {BY.map(([v, n]) => (
            <option key={v} value={v}>
              {n}
            </option>
          ))}
        </select>
      </div>
      {range && (
        <div className="ramp">
          <div style={{ background: RAMP_CSS }} />
          <span>
            {[0, 0.5, 1].map((t) => (
              <span key={t}>{trim(range.min + (range.max - range.min) * t, digits)}</span>
            ))}
          </span>
          <small>{unit}</small>
        </div>
      )}
      {colorBy === "slot" && (
        <ul className="legend">
          {project.filaments.map((_, i) => (
            <li key={i}>
              <Swatch color={slotColor(i + 1)} n={i + 1} />
              {String(project.resolved.filaments[i]?.filament_type)}
            </li>
          ))}
        </ul>
      )}
      <ul className="legend">
        {preview!.roles.map((r) => {
          const t = summary!.time_by_role[r];
          if (t === undefined && r !== "travel") return null;
          const off = hidden.includes(r);
          return (
            <li key={r}>
              <button type="button" aria-pressed={!off} onClick={() => toggle(r)}>
                {colorBy === "feature" && <i style={{ background: featureColor(r) }} />}
                <span>{roleName(r)}</span>
                {t !== undefined && <small>{Math.round((t / total) * 100)}%</small>}
                {off ? <EyeOff size={13} /> : <Eye size={13} />}
              </button>
            </li>
          );
        })}
        {Object.entries(summary!.time_by_role)
          .filter(([r]) => !preview!.roles.includes(r))
          .map(([r, t]) => (
            <li key={r} className="plain-row">
              {colorBy === "feature" && <i />}
              <span>{roleName(r)}</span>
              <small>{Math.round((t / total) * 100)}%</small>
            </li>
          ))}
      </ul>
    </section>
  );
}

export function ResultPanel({ range, onLook, thumbnail }: { range: Range | null; onLook: (p: Vec3) => void; thumbnail: () => string | undefined }) {
  const { summary: s, preview, stale, project, busy } = useStore();
  const [sending, setSending] = useState(false);
  const model = String(project.resolved.printer.printer_model);
  const tested = useTested(model);
  const sliced = !!s;
  useEffect(() => {
    if (sliced) void loadTested();
  }, [sliced]);
  if (!s || !preview)
    return (
      <aside className="right" aria-label="Slicing result">
        <section>
          <h3>Nothing sliced yet</h3>
          <p className="hint">Slice the plate to see toolpaths, print time and filament use here.</p>
          <button type="button" className="button" onClick={() => setTab("prepare")}>
            Back to the plate
          </button>
        </section>
      </aside>
    );
  const bambu = project.resolved.printer.gcode_flavor === "bambu";
  const curved = s.field.mode !== "planar";
  const blocked = busy ? "Wait for the current job to finish." : stale ? "Settings changed since this slice. Slice again to export." : !s.can_export ? (s.collisions.length ? "The toolhead would hit the part. Fix the collisions first." : (s.warnings[0] ?? "This result cannot be printed.")) : "";
  const name = (project.objects[0]?.name ?? "plate").replace(/\.(stl|obj|3mf)$/i, "");
  const save = async () => {
    const path = await pickExport(name, bambu);
    if (path) await exportTo(path, thumbnail());
  };
  return (
    <aside className="right" aria-label="Slicing result">
      <div className="right-scroll">
        <section>
          <p className="big">{duration(s.time_s)}</p>
          <dl className="facts">
            <dt>Filament</dt>
            <dd>{trim(s.filament.reduce((a, f) => a + f.g, 0), 1)} g</dd>
            <dt>Cost</dt>
            <dd>{s.cost.toFixed(2)}</dd>
            <dt>Layers</dt>
            <dd>{s.layers}</dd>
            {curved && (
              <>
                <dt>Steepest layer</dt>
                <dd>{s.field.max_slope_deg.toFixed(1)}°</dd>
              </>
            )}
            {s.changes > 0 && (
              <>
                <dt>Filament changes</dt>
                <dd>{s.changes}</dd>
              </>
            )}
            {s.manual_pauses > 0 && (
              <>
                <dt>Stops for you</dt>
                <dd>{s.manual_pauses}</dd>
              </>
            )}
          </dl>
          {s.filament.length > 1 && (
            <table className="mini">
              <thead>
                <tr>
                  <th>Filament</th>
                  <th>m</th>
                  <th>g</th>
                  <th>Cost</th>
                </tr>
              </thead>
              <tbody>
                {s.filament.map((f) => (
                  <tr key={f.slot}>
                    <td>
                      <Swatch color={slotColor(f.slot)} n={f.slot} />
                    </td>
                    <td>{(f.mm / 1000).toFixed(2)}</td>
                    <td>{f.g.toFixed(1)}</td>
                    <td>{f.cost.toFixed(2)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {stale && <p className="notice" data-kind="warn"><TriangleAlert size={14} /> Settings changed since this slice.</p>}
          {s.warnings.map((w) => (
            <p key={w} className="notice" data-kind={s.can_export ? "warn" : "bad"}>
              <TriangleAlert size={14} /> {w}
            </p>
          ))}
        </section>
        {s.collisions.length > 0 && (
          <section>
            <h3>{plural(s.collisions.length, "collision")}</h3>
            <ul className="collisions">
              {s.collisions.slice(0, 50).map((c, i) => (
                <li key={i}>
                  <button
                    type="button"
                    onClick={() => {
                      useStore.setState({ layers: [0, Math.min(c.layer, preview.layerZ.length - 1)], move: Infinity });
                      onLook([c.x, c.y, c.z]);
                    }}
                  >
                    <Crosshair size={13} />
                    <span>Layer {c.layer + 1}</span>
                    <small>{c.depth.toFixed(2)} mm deep</small>
                  </button>
                </li>
              ))}
            </ul>
            {s.collisions.length > 50 && <p className="hint">The first 50 are listed. All are marked on the part.</p>}
          </section>
        )}
        <Legend range={range} />
      </div>
      <div className="right-foot">
        {!tested && <p className="hint">SliceNP is not yet tested on the {model}. Stay with the printer for the first print.</p>}
        <Tip text={blocked || undefined}>
          <button type="button" className="button strong" disabled={!!blocked} onClick={() => void save()}>
            Export {bambu ? "print file" : "G-code"}
          </button>
        </Tip>
        {bambu ? (
          <Tip text={blocked || (native ? "Bambu Connect sends the file to the printer" : "Available in the desktop app")}>
            <button type="button" className="button" disabled={!!blocked || !native} onClick={() => void openInBambuConnect(name, thumbnail())}>
              Open in Bambu Connect
            </button>
          </Tip>
        ) : (
          <button type="button" className="button" disabled={!!blocked} onClick={() => setSending(true)}>
            Send to printer
          </button>
        )}
        {blocked && <p className="hint">{blocked}</p>}
        {sending && <SendDialog onClose={() => setSending(false)} />}
      </div>
    </aside>
  );
}
