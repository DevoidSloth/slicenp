import { memo, useId, useMemo, useRef, useState } from "react";
import { RotateCcw, Search, X } from "lucide-react";
import type { Def, Level, Scope, Value, Values } from "../api/types";
import { optionName } from "../format";
import { LEVELS, setValues, useStore } from "../store";
import { ColorInput, NumberInput, Swatch, Switch, TextInput, Tip } from "./controls";
import { LayerSection } from "./shapes";

const isColor = (d: Def) => d.key.endsWith("colour") || d.key.endsWith("color");
const isLong = (d: Def) => d.key.endsWith("gcode") && d.kind === "string";
/** Integer settings that name a filament slot, where 0 means the part's own. */
const isSlot = (d: Def) => d.kind === "int" && /_filament$/.test(d.key);

export function Control({ d, value, id, set }: { d: Def; value: Value; id: string; set: (v: Value) => void }) {
  const filaments = useStore((s) => s.project.resolved.filaments);
  if (d.kind === "bool") return <Switch id={id} checked={!!value} onChange={set} />;
  if (d.kind === "enum")
    return (
      <select id={id} value={String(value)} onChange={(e) => set(e.target.value)}>
        {d.options.map((o) => (
          <option key={o} value={o}>
            {optionName(o)}
          </option>
        ))}
      </select>
    );
  if (isSlot(d))
    return (
      <select id={id} value={Number(value)} onChange={(e) => set(Number(e.target.value))}>
        <option value={0}>Same as part</option>
        {filaments.map((f, i) => (
          <option key={i} value={i + 1}>
            {i + 1}: {String(f.filament_type)}
          </option>
        ))}
        {Number(value) > filaments.length && <option value={Number(value)}>{String(value)}: missing</option>}
      </select>
    );
  if (d.kind === "string") return isColor(d) ? <ColorInput id={id} label={d.label} value={String(value)} onCommit={set} /> : <TextInput id={id} value={String(value)} long={isLong(d)} onCommit={set} />;
  return <NumberInput id={id} value={Number(value)} min={d.min} max={d.max} int={d.kind === "int"} unit={d.unit} onCommit={set} />;
}

const Row = memo(function Row({ d, value, changed, scope, slot, note }: { d: Def; value: Value; changed: boolean; scope: Scope; slot: number; note?: string }) {
  const id = useId();
  const set = (v: Value | undefined) => void setValues(scope, slot, { [d.key]: v });
  const range = d.min !== null && d.max !== null ? `Range ${d.min} to ${d.max}${d.unit ? ` ${d.unit}` : ""}.` : "";
  return (
    <div className="row" data-changed={changed ? "" : undefined} data-long={isLong(d) ? "" : undefined} data-key={d.key}>
      <span className="row-label">
        <Tip text={[d.tip, range].filter(Boolean).join(" ") || undefined}>
          <label htmlFor={id}>{d.label}</label>
        </Tip>
        {note && <small>{note}</small>}
      </span>
      <span className="row-reset">
        {changed && (
          <Tip text="Changed from the preset. Click to reset.">
            <button type="button" className="reset" aria-label={`Reset ${d.label} to the preset`} onClick={() => set(undefined)}>
              <RotateCcw size={12} />
            </button>
          </Tip>
        )}
      </span>
      <Control d={d} value={value} id={id} set={set} />
    </div>
  );
});

function LayerShape({ d, value, set }: { d: Def; value: string; set: (v: string) => void }) {
  const simple = useStore((s) => s.mode === "simple");
  // Freeform needs coefficients, which only the optimizer writes.
  const options = simple ? d.options.filter((o) => o !== "freeform" || value === o) : d.options;
  return (
    <div className="shape-picker" role="radiogroup" aria-label={d.label}>
      {options.map((o) => (
        <button key={o} type="button" role="radio" aria-checked={o === value} onClick={() => set(o)}>
          <LayerSection mode={o} />
          <span>{optionName(o)}</span>
        </button>
      ))}
    </div>
  );
}
export function LayerShapePicker() {
  const d = useStore((s) => s.defs.process.find((x) => x.key === "np_mode"));
  const value = useStore((s) => String(s.project.resolved.process.np_mode));
  return d ? <LayerShape d={d} value={value} set={(v) => void setValues("process", 0, { np_mode: v })} /> : null;
}

/** Which slot the filament page is editing. */
export function SlotTabs({ slot, onSlot }: { slot: number; onSlot: (n: number) => void }) {
  const filaments = useStore((s) => s.project.resolved.filaments);
  if (filaments.length < 2) return null;
  return (
    <div className="slot-tabs" role="tablist" aria-label="Filament to edit">
      {filaments.map((f, i) => (
        <button key={i} type="button" role="tab" aria-selected={slot === i + 1} onClick={() => onSlot(i + 1)}>
          <Swatch color={String(f.filament_colour)} n={i + 1} />
          {String(f.filament_type)}
        </button>
      ))}
    </div>
  );
}

const SCOPES: [Scope, string][] = [
  ["process", "Print"],
  ["filament", "Filament"],
  ["printer", "Printer"],
];

export function SettingsForm({ scope, onScope, slot, onSlot }: { scope: Scope; onScope: (s: Scope) => void; slot: number; onSlot: (n: number) => void }) {
  const { defs, mode, project } = useStore();
  const [q, setQ] = useState("");
  const [onlyChanged, setOnlyChanged] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const n = Math.min(slot, project.filaments.length || 1);
  const pick = (s: Scope, from: "resolved" | "overrides"): Values => (s === "filament" ? project[from].filaments[n - 1] : project[from][s]) ?? {};
  const allowed = (l: Level) => LEVELS.indexOf(l) <= LEVELS.indexOf(mode);
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const wide = words.length > 0 || onlyChanged;

  const rows = useMemo(() => {
    const src = wide ? SCOPES.map((s) => s[0]) : [scope];
    return src.flatMap((s) =>
      defs[s]
        .filter((d) => {
          if (onlyChanged && !(d.key in pick(s, "overrides"))) return false;
          if (!wide) return allowed(d.level);
          const hay = `${d.label} ${d.key.replaceAll("_", " ")} ${d.key} ${d.group} ${d.category} ${d.tip}`.toLowerCase();
          return words.every((w) => hay.includes(w));
        })
        .map((d) => ({ s, d })),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [defs, scope, mode, q, onlyChanged, project, n]);

  // Print settings have many categories. Filament and printer have one, so their groups become the index.
  const single = new Set(rows.map((r) => r.d.category)).size === 1;
  const index = wide ? [] : [...new Set(rows.map((r) => (single ? r.d.group : r.d.category)))];
  const changedCount = SCOPES.reduce((c, [s]) => c + Object.keys(pick(s, "overrides")).length, 0);

  return (
    <div className="settings">
      <div className="settings-bar">
        <div className="scope-tabs" role="tablist" aria-label="Settings to edit">
          {SCOPES.map(([s, name]) => (
            <button key={s} type="button" role="tab" aria-selected={!wide && scope === s} onClick={() => (onScope(s), setQ(""), setOnlyChanged(false))}>
              {name}
              {Object.keys(pick(s, "overrides")).length > 0 && <i className="dot" aria-label="has changes" />}
            </button>
          ))}
        </div>
        <Tip text="Show only settings changed from their preset">
          <button type="button" className="chip" aria-pressed={onlyChanged} disabled={!changedCount && !onlyChanged} onClick={() => setOnlyChanged(!onlyChanged)}>
            {changedCount} changed
          </button>
        </Tip>
      </div>
      <label className="search">
        <Search size={14} />
        <input id="settings-search" placeholder="Search all settings" aria-label="Search all settings" value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === "Escape" && setQ("")} />
        {q && (
          <button type="button" aria-label="Clear search" onClick={() => setQ("")}>
            <X size={13} />
          </button>
        )}
      </label>
      {!wide && scope === "filament" && <SlotTabs slot={n} onSlot={onSlot} />}
      <div className="settings-body">
        {index.length > 1 && (
          <nav aria-label="Categories">
            {index.map((c) => (
              <button key={c} type="button" onClick={() => list.current?.querySelector(`[data-anchor="${CSS.escape(c)}"]`)?.scrollIntoView({ block: "start", behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth" })}>
                {c}
              </button>
            ))}
          </nav>
        )}
        <div className="rows" ref={list}>
          {rows.map(({ s, d }, i) => {
            const prev = rows[i - 1]?.d;
            const newCategory = !prev || prev.category !== d.category || rows[i - 1].s !== s;
            const newGroup = newCategory || prev.group !== d.group;
            const anchor = single ? newGroup && d.group : newCategory && d.category;
            const value = pick(s, "resolved")[d.key] ?? d.default;
            const changed = d.key in pick(s, "overrides");
            return (
              <div key={s + d.key} data-anchor={anchor || undefined} className="row-wrap">
                {newCategory && (!single || wide) && <h3>{s === "filament" && wide && project.filaments.length > 1 ? `${d.category} ${n}` : d.category}</h3>}
                {newGroup && (d.group !== d.category || single) && <h4>{d.group}</h4>}
                {d.key === "np_mode" && !wide ? (
                  <LayerShape d={d} value={String(value)} set={(v) => void setValues(s, n, { np_mode: v })} />
                ) : (
                  <Row d={d} value={value} changed={changed} scope={s} slot={n} note={wide && !allowed(d.level) ? `${optionName(d.level)} setting` : undefined} />
                )}
              </div>
            );
          })}
          {!rows.length && <p className="empty">{q ? `No setting matches “${q}”.` : "Every setting matches its preset."}</p>}
        </div>
      </div>
    </div>
  );
}
