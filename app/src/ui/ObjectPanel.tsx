import { useState } from "react";
import { Brush, MoveVertical, Plus, RotateCcw, Trash2 } from "lucide-react";
import type { Model, Modifier, Purpose, Values, Vec3, Volume } from "../api/types";
import { count } from "../format";
import { PURPOSES, setObject, useStore } from "../store";
import { IconButton, NumberInput, Picker, TextInput, Tip } from "./controls";
import { Control } from "./SettingsForm";

const SHAPES: [string, (o: Model) => Volume][] = [
  ["Box", (o) => ({ box: { min: round([-o.info.size[0] / 4, -o.info.size[1] / 4, 0]), max: round([o.info.size[0] / 4, o.info.size[1] / 4, o.info.size[2] / 2]) } })],
  ["Cylinder", (o) => ({ cylinder: { center: [0, 0, 0], radius: r1(Math.min(o.info.size[0], o.info.size[1]) / 4), height: r1(o.info.size[2]) } })],
  ["Sphere", (o) => ({ sphere: { center: round([0, 0, o.info.size[2] / 2]), radius: r1(Math.min(...o.info.size) / 3) } })],
  ["Height range", (o) => ({ height: { from: 0, to: r1(o.info.size[2] / 3) } })],
];
const r1 = (v: number) => +v.toFixed(1);
const round = (v: number[]) => v.map(r1) as Vec3;

/** Settings that differ from the print, with a way to add more. Only keys the engine allows locally. */
function LocalSettings({ values, onChange, object, idle }: { values: Values; onChange: (v: Values) => void; object: boolean; idle: string }) {
  const { defs, project } = useStore();
  const keys = new Set(defs.local.filter((k) => object || k !== "enable_support"));
  const allowed = defs.process.filter((d) => keys.has(d.key));
  const rest = allowed.filter((d) => !(d.key in values));
  const without = (k: string) => Object.fromEntries(Object.entries(values).filter(([x]) => x !== k));
  return (
    <div className="local">
      {allowed
        .filter((d) => d.key in values)
        .map((d) => (
          <div className="row" key={d.key}>
            <span className="row-label">
              <Tip text={d.tip || undefined}>
                <label htmlFor={`local-${d.key}`}>{d.label}</label>
              </Tip>
            </span>
            <span className="row-reset">
              <Tip text="Use the print setting again">
                <button type="button" className="reset" aria-label={`Use the print setting for ${d.label}`} onClick={() => onChange(without(d.key))}>
                  <RotateCcw size={12} />
                </button>
              </Tip>
            </span>
            <Control d={d} id={`local-${d.key}`} value={values[d.key]} set={(v) => onChange({ ...values, [d.key]: v })} />
          </div>
        ))}
      {!Object.keys(values).length && <p className="hint">{idle}</p>}
      <Picker label="Add a setting" value="" placeholder="Add a setting" choices={rest.map((d) => ({ id: d.key, name: d.label, group: d.category, words: d.key.replaceAll("_", " ") }))} onPick={(k) => onChange({ ...values, [k]: project.resolved.process[k] })} />
    </div>
  );
}

function Coords({ label, value, onCommit }: { label: string; value: Vec3; onCommit: (v: Vec3) => void }) {
  return (
    <div className="coords" role="group" aria-label={label}>
      <span>{label}</span>
      {value.map((v, i) => (
        <NumberInput key={i} label={`${label} ${"XYZ"[i]} (mm)`} value={v} step={1} onCommit={(n) => onCommit(value.map((x, k) => (k === i ? n : x)) as Vec3)} />
      ))}
    </div>
  );
}
function Length({ label, value, min, onCommit }: { label: string; value: number; min: number; onCommit: (v: number) => void }) {
  return (
    <div className="coords" data-one="">
      <span>{label}</span>
      <NumberInput label={`${label} (mm)`} value={value} min={min} unit="mm" onCommit={onCommit} />
    </div>
  );
}

function Shape({ v, onChange }: { v: Volume; onChange: (v: Volume) => void }) {
  if ("box" in v) {
    // A box stays the right way round whichever corner is edited.
    const put = (min: Vec3, max: Vec3) => onChange({ box: { min: min.map((x, i) => Math.min(x, max[i])) as Vec3, max: min.map((x, i) => Math.max(x, max[i])) as Vec3 } });
    return (
      <>
        <Coords label="From" value={v.box.min} onCommit={(m) => put(m, v.box.max)} />
        <Coords label="To" value={v.box.max} onCommit={(m) => put(v.box.min, m)} />
      </>
    );
  }
  if ("cylinder" in v)
    return (
      <>
        <Coords label="Base" value={v.cylinder.center} onCommit={(center) => onChange({ cylinder: { ...v.cylinder, center } })} />
        <Length label="Radius" min={0.1} value={v.cylinder.radius} onCommit={(radius) => onChange({ cylinder: { ...v.cylinder, radius } })} />
        <Length label="Height" min={0.1} value={v.cylinder.height} onCommit={(height) => onChange({ cylinder: { ...v.cylinder, height } })} />
      </>
    );
  if ("sphere" in v)
    return (
      <>
        <Coords label="Center" value={v.sphere.center} onCommit={(center) => onChange({ sphere: { ...v.sphere, center } })} />
        <Length label="Radius" min={0.1} value={v.sphere.radius} onCommit={(radius) => onChange({ sphere: { ...v.sphere, radius } })} />
      </>
    );
  if ("height" in v)
    return (
      <>
        <Length label="From" min={0} value={v.height.from} onCommit={(from) => onChange({ height: { from, to: Math.max(from, v.height.to) } })} />
        <Length label="To" min={0} value={v.height.to} onCommit={(to) => onChange({ height: { from: Math.min(to, v.height.from), to } })} />
      </>
    );
  return <p className="hint">{count(v.facets.triangles.length)} painted triangles. Use the paint tool to change them.</p>;
}

export function ObjectPanel({ o }: { o: Model }) {
  const { project, activeModifier } = useStore();
  const [adding, setAdding] = useState(false);
  const open = (i: number | null) => useStore.setState({ activeModifier: i });
  const put = (i: number, p: Partial<Modifier>) => void setObject(o.id, { modifiers: o.modifiers.map((m, k) => (k === i ? { ...m, ...p } : m)) });
  return (
    <>
      <section>
        <h3>Settings for this object</h3>
        <LocalSettings key={o.id} object values={o.settings} idle="Prints with the same settings as the rest of the plate." onChange={(settings) => void setObject(o.id, { settings })} />
      </section>
      <section>
        <div className="section-head">
          <h3>Modifiers</h3>
          <IconButton label="Add a modifier" active={adding} onClick={() => setAdding(!adding)}>
            <Plus size={14} />
          </IconButton>
        </div>
        {adding && (
          <div className="shapes-add">
            {SHAPES.map(([name, make]) => (
              <button
                key={name}
                type="button"
                className="button"
                onClick={() => {
                  setAdding(false);
                  open(o.modifiers.length);
                  void setObject(o.id, { modifiers: [...o.modifiers, { name, purpose: "settings", volume: make(o), settings: {} }] });
                }}
              >
                {name}
              </button>
            ))}
          </div>
        )}
        {!o.modifiers.length && !adding && <p className="hint">A modifier gives one region its own settings, filament, supports or seam.</p>}
        <ul className="modifiers">
          {o.modifiers.map((m, i) => {
            const on = activeModifier === i;
            const painted = "facets" in m.volume;
            return (
              <li key={i} data-open={on ? "" : undefined}>
                <div className="modifier-head">
                  <i style={{ background: PURPOSES[m.purpose].color }} />
                  <button type="button" aria-expanded={on} onClick={() => open(on ? null : i)}>
                    <span>{m.name || PURPOSES[m.purpose].name}</span>
                    <small>{PURPOSES[m.purpose].name}</small>
                  </button>
                  {painted && <Brush size={13} aria-label="Painted" />}
                  {"height" in m.volume && <MoveVertical size={13} aria-label="Height range" />}
                  <IconButton
                    label={`Delete ${m.name || PURPOSES[m.purpose].name}`}
                    onClick={() => {
                      open(null);
                      void setObject(o.id, { modifiers: o.modifiers.filter((_, k) => k !== i) });
                    }}
                  >
                    <Trash2 size={13} />
                  </IconButton>
                </div>
                {on && (
                  <div className="modifier">
                    {!painted && (
                      <>
                        <TextInput label="Modifier name" value={m.name} onCommit={(name) => put(i, { name })} />
                        <select aria-label="What this modifier does" value={m.purpose} onChange={(e) => put(i, { purpose: e.target.value as Purpose, ...(e.target.value === "settings" ? {} : { settings: {}, slot: null }) })}>
                          {Object.entries(PURPOSES).map(([k, p]) => (
                            <option key={k} value={k}>
                              {p.name}
                            </option>
                          ))}
                        </select>
                      </>
                    )}
                    <Shape v={m.volume} onChange={(volume) => put(i, { volume })} />
                    {!painted && !("height" in m.volume) && <p className="hint">Millimeters from the middle of the object, height from the plate. Does not turn with the object.</p>}
                    {m.purpose === "settings" && (
                      <>
                        <label className="inline-label">
                          Filament
                          <select value={m.slot ?? 0} onChange={(e) => put(i, { slot: +e.target.value || null })}>
                            <option value={0}>Same as object</option>
                            {project.resolved.filaments.map((f, k) => (
                              <option key={k} value={k + 1}>
                                {k + 1}: {String(f.filament_type)}
                              </option>
                            ))}
                          </select>
                        </label>
                        <LocalSettings object={false} values={m.settings} idle="No settings changed in this region yet." onChange={(settings) => put(i, { settings })} />
                      </>
                    )}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      </section>
    </>
  );
}
