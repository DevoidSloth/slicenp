import { useState } from "react";
import { CopyPlus, LayoutGrid, Trash2, TriangleAlert } from "lucide-react";
import { count, trim } from "../format";
import { arrange, duplicate, remove, rename, select, setSlot, useStore } from "../store";
import { IconButton, Swatch } from "./controls";
import { ColorsPanel } from "./ColorsPanel";
import { ObjectPanel } from "./ObjectPanel";

export function SlotSelect({ id, slot }: { id: number; slot: number }) {
  const filaments = useStore((s) => s.project.resolved.filaments);
  return (
    <span className="slot-select">
      <Swatch color={String(filaments[slot - 1]?.filament_colour ?? "#888888")} n={slot} />
      <select aria-label="Filament for this part" value={slot} onChange={(e) => void setSlot(id, +e.target.value)}>
        {filaments.map((f, i) => (
          <option key={i} value={i + 1}>
            {i + 1}: {String(f.filament_type)}
          </option>
        ))}
      </select>
    </span>
  );
}

export function PlatePanel() {
  const { project, selected, outside, busy } = useStore();
  const [naming, setNaming] = useState<number | null>(null);
  const o = project.objects.find((x) => x.id === selected);
  return (
    <aside className="right" aria-label="Plate contents">
      <fieldset disabled={!!busy}>
        <section>
          <div className="section-head">
            <h3>Parts</h3>
            <IconButton label="Arrange parts on the plate" keys="A" disabled={!project.objects.length} onClick={() => void arrange()}>
              <LayoutGrid size={15} />
            </IconButton>
          </div>
          {!project.objects.length && <p className="hint">No parts yet. Drop an STL, OBJ or 3MF file on the plate.</p>}
          <ul className="parts">
            {project.objects.map((p) => (
              <li key={p.id} data-selected={p.id === selected ? "" : undefined}>
                {naming === p.id ? (
                  <input
                    className="text"
                    autoFocus
                    defaultValue={p.name}
                    aria-label="Part name"
                    onFocus={(e) => e.target.select()}
                    onKeyDown={(e) => (e.key === "Enter" ? e.currentTarget.blur() : e.key === "Escape" && setNaming(null))}
                    onBlur={(e) => {
                      const v = e.target.value.trim();
                      if (v && v !== p.name) void rename(p.id, v);
                      setNaming(null);
                    }}
                  />
                ) : (
                  <button type="button" className="part" aria-pressed={p.id === selected} title="Double-click to rename" onClick={() => select(p.id)} onDoubleClick={() => setNaming(p.id)}>
                    <span>{p.name}</span>
                    {outside[p.id] && <TriangleAlert size={13} aria-label={outside[p.id]} />}
                  </button>
                )}
                {project.filaments.length > 1 && <SlotSelect id={p.id} slot={p.slot} />}
                <IconButton label={`Duplicate ${p.name}`} onClick={() => void duplicate(p.id)}>
                  <CopyPlus size={14} />
                </IconButton>
                <IconButton label={`Delete ${p.name}`} onClick={() => void remove(p.id)}>
                  <Trash2 size={14} />
                </IconButton>
              </li>
            ))}
          </ul>
        </section>
        {o && (
          <section>
            <h3>Selected part</h3>
            <dl className="facts">
              <dt>Size</dt>
              <dd>{o.info.size.map((v) => trim(v, 1)).join(" × ")} mm</dd>
              <dt>Volume</dt>
              <dd>{trim(o.info.volume_mm3 / 1000, 1)} cm³</dd>
              <dt>Triangles</dt>
              <dd>{count(o.info.triangles)}</dd>
            </dl>
            {outside[o.id] && (
              <p className="notice" data-kind="bad">
                <TriangleAlert size={14} /> This part is {outside[o.id]}. Move it before slicing.
              </p>
            )}
            {!o.info.watertight && (
              <p className="notice" data-kind="warn">
                <TriangleAlert size={14} /> The mesh is not closed: {count(o.info.open_edges)} open edges, {count(o.info.nonmanifold_edges)} shared by more than two faces. It may slice with gaps.
              </p>
            )}
          </section>
        )}
        {o && <ObjectPanel key={o.id} o={o} />}
        <ColorsPanel />
      </fieldset>
    </aside>
  );
}
