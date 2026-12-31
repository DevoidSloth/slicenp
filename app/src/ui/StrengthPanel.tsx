import { useState } from "react";
import { Lock, MousePointerClick, MoveDown, Trash2, TriangleAlert } from "lucide-react";
import type { Face, LineZone, Optimized, Vec3 } from "../api/types";
import { count, optionName, show, trim } from "../format";
import { analyze, applyOptimized, clearLines, editLoads, fieldValues, linePlan, optimize, showLines, sweep, turnUp, useStore } from "../store";
import { RAMP_CSS } from "../three/colors";
import { IconButton, NumberInput, Segmented } from "./controls";
import { SweepChart } from "./SweepChart";

const AXES = [
  ["Right", "X"],
  ["Back", "Y"],
  ["Up", "Z"],
];

function PickButton({ kind, children }: { kind: "fixture" | "load"; children: string }) {
  const { picking, pickCurved } = useStore();
  return (
    <>
      <button type="button" className="button" aria-pressed={picking === kind} onClick={() => editLoads({ picking: picking === kind ? null : kind })}>
        <MousePointerClick size={14} /> {picking === kind ? "Click a face on the part" : children}
      </button>
      {picking === kind && (
        <Segmented
          label="What a click selects"
          value={pickCurved ? "curved" : "flat"}
          options={[
            { value: "flat", label: "Flat face" },
            { value: "curved", label: "Whole curved face" },
          ]}
          onChange={(v) => useStore.setState({ pickCurved: v === "curved" })}
        />
      )}
    </>
  );
}

function Loads() {
  const { fixtures, loads, activeLoad } = useStore();
  const cases = [...new Set(loads.map((l) => l.case))].sort((a, b) => a - b);
  const how = cases.length === 1 ? "together" : cases.length === loads.length ? "separate" : "mixed";
  const setForce = (id: number, force: Vec3) => editLoads({ loads: loads.map((l) => (l.id === id ? { ...l, force } : l)) });
  return (
    <>
      <section>
        <h3>Fixed faces</h3>
        <ul className="picks">
          {fixtures.map((f) => (
            <li key={f.id}>
              <Lock size={13} />
              <span>{f.label}</span>
              <IconButton label={`Remove fixed face: ${f.label}`} onClick={() => editLoads({ fixtures: fixtures.filter((x) => x.id !== f.id) })}>
                <Trash2 size={13} />
              </IconButton>
            </li>
          ))}
        </ul>
        {!fixtures.length && <p className="hint">Where the part is bolted, glued or held.</p>}
        <PickButton kind="fixture">Add fixed face</PickButton>
      </section>
      <section>
        <h3>Loads</h3>
        <ul className="picks">
          {loads.map((l) => {
            const size = Math.hypot(...l.force);
            return (
              <li key={l.id} data-open={l.id === activeLoad ? "" : undefined}>
                <MoveDown size={13} />
                <button type="button" className="part" aria-expanded={l.id === activeLoad} onClick={() => editLoads({ activeLoad: l.id === activeLoad ? null : l.id })}>
                  <span>{l.label}</span>
                  <small>
                    {trim(size, 0)} N{how === "mixed" ? `, case ${cases.indexOf(l.case) + 1}` : ""}
                  </small>
                </button>
                <IconButton label={`Remove load: ${l.label}`} onClick={() => editLoads({ loads: loads.filter((x) => x.id !== l.id) })}>
                  <Trash2 size={13} />
                </IconButton>
                {l.id === activeLoad && (
                  <div className="force">
                    {AXES.map(([name, axis], i) => (
                      <label key={axis}>
                        <span>
                          {axis} <small>{name.toLowerCase()}</small>
                        </span>
                        <NumberInput label={`Force ${axis}`} value={l.force[i]} unit="N" step={10} onCommit={(v) => setForce(l.id, l.force.map((x, k) => (k === i ? v : x)) as Vec3)} />
                      </label>
                    ))}
                    <label>
                      Total
                      <NumberInput label="Total force" value={+size.toFixed(1)} min={0} unit="N" step={10} onCommit={(v) => setForce(l.id, (size ? l.force.map((x) => +((x * v) / size).toFixed(2)) : [0, 0, -v]) as Vec3)} />
                    </label>
                    {loads.length > 2 && (
                      <label>
                        Load case
                        <select value={l.case} onChange={(e) => editLoads({ loads: loads.map((x) => (x.id === l.id ? { ...x, case: +e.target.value } : x)) })}>
                          {cases.map((c, i) => (
                            <option key={c} value={c}>
                              Case {i + 1}
                            </option>
                          ))}
                          {cases.length < loads.length && <option value={Math.max(...cases) + 1}>New case</option>}
                        </select>
                      </label>
                    )}
                    <p className="hint">About {trim(size / 9.81, 1)} kg of weight. Drag the arrow head to turn the force; hold Shift to stay on an axis.</p>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
        {!loads.length && <p className="hint">Where something pushes or pulls on the part.</p>}
        <PickButton kind="load">Add load</PickButton>
        {loads.length > 1 && (
          <>
            <Segmented
              label="When the loads act"
              value={how}
              options={[
                { value: "together", label: "All at once" },
                { value: "separate", label: "One at a time" },
                ...(how === "mixed" ? [{ value: "mixed" as const, label: "Mixed" }] : []),
              ]}
              onChange={(v) => v !== "mixed" && editLoads({ loads: loads.map((l, i) => ({ ...l, case: v === "together" ? 1 : i + 1 })) })}
            />
            <p className="hint">{how === "together" ? "All loads push at the same moment, so opposite ones cancel out." : "The part must survive each load case on its own. The worst one sets the result."}</p>
          </>
        )}
      </section>
    </>
  );
}

/** 45 and 45 and 45 and 135 reads as: 45°, every 4th layer 135°. */
function describe(z: LineZone) {
  if (z.outline || !z.angles?.length) return "along the outline";
  const a = z.angles.map((x) => `${trim(((x % 180) + 180) % 180, 1)}°`);
  const main = a.filter((x) => x === a[0]).length;
  const rest = [...new Set(a.slice(1).filter((x) => x !== a[0]))];
  if (!rest.length) return a[0];
  return main === a.length - 1 && a.length > 2 ? `${a[0]}, every ${a.length}th layer ${rest[0]}` : [a[0], ...rest].join(" and ");
}

/** The line plan of the part, or the one the optimizer suggests, with a look at each height. */
function Lines() {
  const s = useStore();
  const plan = linePlan(s);
  if (!plan?.lines.length) return null;
  return (
    <section>
      <h3>{plan.suggested ? "Suggested line directions" : "Line directions"}</h3>
      <ul className="picks">
        {plan.lines.map((z, i) => (
          <li key={i} data-open={s.lineZone === i ? "" : undefined}>
            <button type="button" className="part" aria-pressed={s.lineZone === i} onClick={() => void showLines(s.lineZone === i ? null : i)}>
              <span>{describe(z)}</span>
              <small>
                {trim(z.z[0], 1)} to {trim(z.z[1], 1)} mm
              </small>
            </button>
          </li>
        ))}
      </ul>
      <p className="hint">Pick a height to see its lines on the part. Angles count from the X axis. Other solid areas keep the pattern from the print settings.</p>
      {!plan.suggested && (
        <button type="button" className="button" onClick={() => void clearLines(plan.id)}>
          Remove line directions
        </button>
      )}
    </section>
  );
}

const verdict = (sf: number) => (sf < 1 ? ["bad", "Predicted to break under this load."] : sf < 2 ? ["warn", "Little margin. Aim for 2 or more."] : ["good", "Holds with margin."]) as [string, string];

function Report({ onLook }: { onLook: (p: Vec3) => void }) {
  const { report: r, deform, clip } = useStore();
  if (!r) return null;
  const [kind, text] = verdict(r.safety_factor);
  return (
    <section>
      <h3>Predicted safety factor</h3>
      <p className="big" data-kind={kind}>
        {trim(r.safety_factor, 2)}
      </p>
      <p className="verdict">{text}</p>
      {r.cases.length > 1 && (
        <table className="mini">
          <thead>
            <tr>
              <th>Load case</th>
              <th>Factor</th>
              <th>Fails by</th>
            </tr>
          </thead>
          <tbody>
            {r.cases.map((c, i) => (
              <tr key={c.case} data-main={c.case === r.case ? "" : undefined}>
                <td>
                  {i + 1}
                  {c.case === r.case ? ", worst" : ""}
                </td>
                <td>{trim(c.safety_factor, 2)}</td>
                <td>{optionName(c.failure_mode)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <dl className="facts">
        <dt>Fails by</dt>
        <dd>{optionName(r.failure_mode)}</dd>
        <dt>Weakest point</dt>
        <dd>
          <button type="button" className="link" onClick={() => onLook(r.critical_point)}>
            Show
          </button>
        </dd>
        <dt>Largest movement</dt>
        <dd>{trim(r.max_displacement, 2)} mm</dd>
        <dt>Peak stress</dt>
        <dd>{trim(r.max_von_mises, 1)} MPa</dd>
        <dt>Mass</dt>
        <dd>{trim(r.mass_g, 1)} g</dd>
      </dl>
      {r.hint && <p className="hint">{r.hint}</p>}
      {r.warnings.map((w) => (
        <p key={w} className="notice" data-kind="warn">
          <TriangleAlert size={14} /> {w}
        </p>
      ))}
      {!r.converged && (
        <p className="notice" data-kind="warn">
          <TriangleAlert size={14} /> The solver stopped before it settled. Treat this result with caution, or try a different detail level.
        </p>
      )}
      <div className="ramp">
        <div style={{ background: RAMP_CSS }} />
        <span>
          <span>0%</span>
          <span>50%</span>
          <span>100% of strength</span>
        </span>
        <small>
          <i className="over" /> over
        </small>
      </div>
      <label className="slider-row">
        Section
        <input type="range" min={0.05} max={1} step={0.01} value={clip} onChange={(e) => useStore.setState({ clip: +e.target.value })} />
      </label>
      <label className="slider-row">
        Exaggerate bending
        <input type="range" min={0} max={50} step={1} value={deform} onChange={(e) => useStore.setState({ deform: +e.target.value })} />
        <output>{deform}×</output>
      </label>
      <p className="hint">
        {count(r.elements)} cells of {trim(r.voxel, 2)} mm.
      </p>
    </section>
  );
}

function SweepSection() {
  const { sweep: s, busy } = useStore();
  const [dirs, setDirs] = useState(4);
  const [max, setMax] = useState(30);
  const ready = useStore((x) => x.fixtures.length > 0 && x.loads.length > 0);
  const run = () => {
    const step = max / 3;
    const angles = [-3, -2, -1, 0, 1, 2, 3].map((k) => +(k * step).toFixed(1));
    // A negative tilt already covers the opposite direction.
    void sweep(angles, Array.from({ length: dirs }, (_, i) => (i * 180) / dirs));
  };
  return (
    <section>
      <h3>Layer angle</h3>
      <p className="hint">Compares tilted, coned and waved layers. Expect small gains: tilts under 20° usually add only a few percent. Turning the whole part often helps more.</p>
      <div className="inline-fields">
        <label>
          Up to
          <select value={max} onChange={(e) => setMax(+e.target.value)}>
            {[15, 30, 45, 60].map((v) => (
              <option key={v} value={v}>
                {v}°
              </option>
            ))}
          </select>
        </label>
        <label>
          Directions
          <select value={dirs} onChange={(e) => setDirs(+e.target.value)}>
            {[1, 2, 4, 8].map((v) => (
              <option key={v} value={v}>
                {v}
              </option>
            ))}
          </select>
        </label>
        <button type="button" className="button" disabled={!ready || !!busy} onClick={run}>
          Compare angles
        </button>
      </div>
      {s && <SweepChart key={JSON.stringify(s.best)} sweep={s} />}
    </section>
  );
}

const SIDES: Record<Face, string> = { "+x": "Right side", "-x": "Left side", "+y": "Back side", "-y": "Front side", "+z": "Top, as it is now", "-z": "Bottom" };

/** Turning the part usually changes strength more than any layer shape can. */
function Orientations({ o }: { o: Optimized }) {
  const { project, target } = useStore();
  const id = target ?? project.objects[0]?.id;
  if (!o.orientations?.length || id === undefined) return null;
  const now = o.orientations.find((x) => x.up === "+z")?.safety_factor ?? o.baseline.safety_factor;
  const best = o.orientations.reduce((m, x) => (x.safety_factor > m.safety_factor ? x : m));
  return (
    <details open={best.up !== "+z" && best.safety_factor > Math.max(now, o.best.safety_factor) * 1.05}>
      <summary>Which side faces up</summary>
      <table className="mini">
        <tbody>
          {[...o.orientations]
            .sort((a, b) => b.safety_factor - a.safety_factor)
            .map((x) => (
              <tr key={x.up}>
                <td>{SIDES[x.up]}</td>
                <td>{trim(x.safety_factor, 2)}</td>
                <td>
                  {x.up !== "+z" && (
                    <button type="button" className="link" onClick={() => turnUp(id, x.up)}>
                      Turn part
                    </button>
                  )}
                </td>
              </tr>
            ))}
        </tbody>
      </table>
      <p className="hint">Quick estimates for comparing sides with each other, not with the results above. Turning the part clears its faces and loads.</p>
    </details>
  );
}

function OptimizeResult({ o }: { o: Optimized }) {
  const { applied, defs, before: start } = useStore();
  const linesBefore = o.baseline.lines.length > 0;
  const before = o.baseline.safety_factor;
  const after = o.best.safety_factor;
  const max = Math.max(before, after, 1);
  const values = { ...fieldValues(o.best.field), ...o.best.settings };
  const mode = String(values.np_mode);
  const relevant = (k: string) => !k.startsWith("np_") || k === "np_mode" || (k === "np_angle" && /tilt|cone/.test(mode)) || (k === "np_azimuth" && mode === "tilt") || (/wave/.test(k) && mode === "wave");
  const rows = defs.process.filter((d) => d.key in values && relevant(d.key));
  const others = [...o.candidates].sort((a, b) => b.safety_factor - a.safety_factor).slice(0, 8);
  return (
    <>
      <p className="hint">Predicted safety factor</p>
      <div className="compare" role="img" aria-label={`Predicted safety factor ${trim(before, 2)} before, ${trim(after, 2)} after`}>
        {([["Before", before], ["After", after]] as const).map(([n, v]) => (
          <div key={n} data-after={n === "After" ? "" : undefined}>
            <span>{n}</span>
            <i style={{ width: `${(v / max) * 100}%` }} />
            <b>{trim(v, 2)}</b>
          </div>
        ))}
      </div>
      {after > before * 1.01 ? (
        <>
          <table className="mini">
            <thead>
              <tr>
                <th>Setting</th>
                <th>Before</th>
                <th>Suggested</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((d) => (
                <tr key={d.key}>
                  <td>{d.label}</td>
                  <td>{show(d, start[d.key] ?? d.default)}</td>
                  <td>{show(d, values[d.key])}</td>
                </tr>
              ))}
              {o.best.lines && (
                <tr>
                  <td>Line directions</td>
                  <td>{linesBefore ? "Own plan" : "As set"}</td>
                  <td>{o.best.lines.length ? "Along the load" : "As set"}</td>
                </tr>
              )}
            </tbody>
          </table>
          <button type="button" className="button strong" disabled={applied} onClick={() => void applyOptimized()}>
            {applied ? "Applied" : "Apply to print settings"}
          </button>
        </>
      ) : (
        <p className="hint">The current settings are already the strongest found.</p>
      )}
      <Orientations o={o} />
      {o.notes.map((n) => (
        <p key={n} className="hint">
          {n}
        </p>
      ))}
      {others.length > 1 && (
        <details>
          <summary>Other options tried</summary>
          <table className="mini">
            <thead>
              <tr>
                <th>Settings</th>
                <th>Factor</th>
                <th>Mass</th>
              </tr>
            </thead>
            <tbody>
              {others.map((c, i) => (
                <tr key={i}>
                  <td>{c.label}</td>
                  <td>{trim(c.safety_factor, 2)}</td>
                  <td>{trim(c.mass_g, 0)} g</td>
                </tr>
              ))}
            </tbody>
          </table>
        </details>
      )}
    </>
  );
}

export function StrengthPanel({ onLook }: { onLook: (p: Vec3) => void }) {
  const { project, target, fixtures, loads, voxel, busy, optimized, report } = useStore();
  const missing = !project.objects.length ? "Add a model first." : !fixtures.length ? "Add a fixed face first." : !loads.length ? "Add a load first." : "";
  return (
    <aside className="right wide" aria-label="Strength">
      <fieldset disabled={!!busy}>
        <p className="notice" data-kind="info">
          Results are predictions from typical material data. Real parts vary with filament, moisture and temperature, so test anything that matters.
        </p>
        {project.objects.length > 1 && (
          <section>
            <label className="inline-label">
              Part
              <select value={target ?? project.objects[0].id} onChange={(e) => editLoads({ target: +e.target.value, fixtures: [], loads: [] })}>
                {project.objects.map((o) => (
                  <option key={o.id} value={o.id}>
                    {o.name}
                  </option>
                ))}
              </select>
            </label>
          </section>
        )}
        <Loads />
        <section>
          <label className="inline-label">
            Detail
            <select value={voxel ?? ""} onChange={(e) => editLoads({ voxel: e.target.value ? +e.target.value : null })}>
              <option value="">Automatic</option>
              <option value={2.5}>Coarse, 2.5 mm</option>
              <option value={1.5}>Medium, 1.5 mm</option>
              <option value={1}>Fine, 1 mm</option>
              <option value={0.6}>Very fine, 0.6 mm</option>
            </select>
          </label>
          <button type="button" className="button strong" disabled={!!missing} onClick={() => void analyze()}>
            {report ? "Analyze again" : "Analyze"}
          </button>
          {missing && <p className="hint">{missing}</p>}
        </section>
        <Report onLook={onLook} />
        <SweepSection />
        <section>
          <h3>Optimize</h3>
          <p className="hint">Turns the lines along your loads and searches layer shapes, walls and infill for the strongest result the toolhead can reach.</p>
          <button type="button" className="button" disabled={!!missing} onClick={() => void optimize()}>
            {optimized ? "Search again" : "Find stronger settings"}
          </button>
          {optimized && <OptimizeResult o={optimized} />}
        </section>
        <Lines />
      </fieldset>
    </aside>
  );
}
