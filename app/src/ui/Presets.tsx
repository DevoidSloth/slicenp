import { useEffect, useRef, useState } from "react";
import { Download, Save, Trash2, TriangleAlert } from "lucide-react";
import type { ImportReport, PresetSource, Scope, UserPreset } from "../api/types";
import { call } from "../api/transport";
import { pickPresetExport, pickPresets } from "../api/files";
import { plural } from "../format";
import { deletePreset, exportPreset, importPresets, savePreset, useStore } from "../store";
import { IconButton, Popover } from "./controls";
import { Dialog } from "./Dialog";

const KIND: Record<Scope, string> = { printer: "printer", filament: "filament", process: "quality" };
const ownName = (id: string) => (id.startsWith("user/") ? id.split("/").slice(2).join("/") : "");

/** Stores changed values as a preset of the user's own. Only there when something was changed. */
export function SavePreset({ kind, slot = 1 }: { kind: Scope; slot?: number }) {
  const { project } = useStore();
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const over = (kind === "filament" ? project.overrides.filaments[slot - 1] : project.overrides[kind]) ?? {};
  // Color belongs to the slot, so it is not part of a filament preset.
  const changed = Object.keys(over).some((k) => kind !== "filament" || k !== "filament_colour");
  // Values changed for a calibration print are not the user's.
  if ((!changed && !anchor) || project.calibrating) return null;
  return (
    <>
      <IconButton label={`Save as ${KIND[kind]} preset`} onClick={(e) => setAnchor(e.currentTarget.getBoundingClientRect())}>
        <Save size={14} />
      </IconButton>
      {anchor && (
        <Popover anchor={anchor} label={`Save as ${KIND[kind]} preset`} onClose={() => setAnchor(null)}>
          <SaveForm kind={kind} slot={slot} onDone={() => setAnchor(null)} />
        </Popover>
      )}
    </>
  );
}

function SaveForm({ kind, slot, onDone }: { kind: Scope; slot: number; onDone: () => void }) {
  const { project } = useStore();
  const [name, setName] = useState(() => ownName(kind === "filament" ? project.filaments[slot - 1] : project[kind]));
  const [taken, setTaken] = useState<string[]>([]);
  const [asked, setAsked] = useState(false);
  const [working, setWorking] = useState(false);
  useEffect(() => void call<UserPreset[]>("preset.list").then((l) => setTaken(l.filter((u) => u.kind === kind).map((u) => u.name.toLowerCase()))).catch(() => {}), [kind]);
  const exists = taken.includes(name.trim().toLowerCase());
  return (
    <form
      className="form save-preset"
      onSubmit={async (e) => {
        e.preventDefault();
        if (!name.trim()) return;
        if (exists && !asked) return setAsked(true);
        setWorking(true);
        const ok = await savePreset(kind, name.trim(), slot, exists && asked);
        setWorking(false);
        if (ok) onDone();
      }}
    >
      <label className="stack">
        Preset name
        <input className="text" autoFocus maxLength={80} value={name} onChange={(e) => (setName(e.target.value), setAsked(false))} />
      </label>
      {asked && (
        <p className="notice" data-kind="warn" role="alert">
          You already have a {KIND[kind]} preset with this name. Its values will be replaced.
        </p>
      )}
      <button type="submit" className="button strong" disabled={!name.trim() || working}>
        {asked ? "Replace preset" : "Save preset"}
      </button>
    </form>
  );
}

const reasonOf = (r: string) => r.charAt(0).toUpperCase() + r.slice(1);

export function PresetsDialog({ onClose }: { onClose: () => void }) {
  const calibrating = useStore((s) => s.project.calibrating);
  const [list, setList] = useState<UserPreset[] | null>(null);
  const [sources, setSources] = useState<PresetSource[]>([]);
  const [asking, setAsking] = useState<string | null>(null);
  const [replace, setReplace] = useState(false);
  const [working, setWorking] = useState(false);
  const [report, setReport] = useState<ImportReport | null>(null);
  const [error, setError] = useState("");
  const result = useRef<HTMLDivElement>(null);
  const load = () => call<UserPreset[]>("preset.list").then(setList);
  useEffect(() => {
    const failed = (e: unknown) => setError(e instanceof Error ? e.message : String(e));
    void load().catch(failed);
    void call<PresetSource[]>("preset.sources").then((s) => setSources(s.filter((x) => x.files > 0))).catch(failed);
  }, []);
  const attempt = async (f: () => Promise<unknown>) => {
    setWorking(true);
    setError("");
    try {
      await f();
      await load();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setWorking(false);
    }
  };
  const bring = (path: string | null) =>
    path &&
    attempt(async () => {
      setReport(null);
      setReport(await importPresets(path, replace));
      requestAnimationFrame(() => result.current?.scrollIntoView({ block: "nearest" }));
    });
  return (
    <Dialog title="Your presets" onClose={onClose}>
      <div className="form presets-dialog">
        {error && (
          <p className="notice" data-kind="bad" role="alert">
            {error}
          </p>
        )}
        {list && !list.length && <p className="hint">You have none yet. Change a setting, then use the save button next to the printer, filament or quality.</p>}
        {(["printer", "filament", "process"] as Scope[]).map((k) => {
          const own = list?.filter((u) => u.kind === k) ?? [];
          return own.length ? (
            <section key={k}>
              <h3>{k === "process" ? "Quality" : `${KIND[k][0].toUpperCase()}${KIND[k].slice(1)}s`}</h3>
              <ul>
                {own.map((u) => (
                  <li key={u.id}>
                    <span title={u.name}>{u.name}</span>
                    <IconButton label={`Export ${u.name}`} disabled={working} onClick={() => void attempt(async () => { const p = await pickPresetExport(u.name); if (p) await exportPreset(u.id, p); })}>
                      <Download size={14} />
                    </IconButton>
                    <IconButton label={`Delete ${u.name}`} disabled={working} onClick={() => setAsking(asking === u.id ? null : u.id)}>
                      <Trash2 size={14} />
                    </IconButton>
                    {asking === u.id && (
                      <div className="notice" data-kind="warn" role="alert">
                        <span>Delete this preset? The open project keeps its values.</span>
                        <button type="button" className="button" disabled={working} onClick={() => void attempt(() => deletePreset(u.id)).then(() => setAsking(null))}>
                          Delete
                        </button>
                        <button type="button" className="plain" onClick={() => setAsking(null)}>
                          Keep
                        </button>
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            </section>
          ) : null;
        })}
        <section>
          <h3>Import presets</h3>
          <p className="hint">Reads presets saved by SliceNP, Bambu Studio and OrcaSlicer.</p>
          {sources.map((s) => (
            <button key={s.path} type="button" className="button" title={s.path} disabled={working} onClick={() => void bring(s.path)}>
              From {s.name} ({plural(s.files, "file")})
            </button>
          ))}
          <div className="form-foot">
            <button type="button" className="button" disabled={working} onClick={async () => void bring(await pickPresets(false))}>
              Choose a file
            </button>
            <button type="button" className="button" disabled={working} onClick={async () => void bring(await pickPresets(true))}>
              Choose a folder
            </button>
          </div>
          <label className="check">
            <input type="checkbox" checked={replace} onChange={(e) => setReplace(e.target.checked)} /> Replace presets that have the same name
          </label>
          <div ref={result} role="status">
            {working && <p className="hint">Working</p>}
            {report && (
              <>
                <p className="notice">
                  {report.imported.length ? `Imported ${plural(report.imported.length, "preset")}.` : "Nothing was imported."}
                  {report.skipped.length ? ` Skipped ${plural(report.skipped.length, "file")}:` : ""}
                </p>
                {report.notes.length > 0 && (
                  <div className="notice" data-kind="warn">
                    <TriangleAlert size={14} />
                    <ul>
                      {report.notes.map((n) => (
                        <li key={n}>{n}</li>
                      ))}
                    </ul>
                  </div>
                )}
                {report.skipped.length > 0 && (
                  <ul className="skipped">
                    {report.skipped.map((s) => (
                      <li key={s.file} title={s.file}>
                        <span>{s.file.split(/[\\/]/).pop()}</span>
                        <small>{reasonOf(s.reason)}</small>
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )}
          </div>
        </section>
        {calibrating && <p className="hint">A calibration print is on the plate. Saving presets is available again when you go back to your project.</p>}
      </div>
    </Dialog>
  );
}
