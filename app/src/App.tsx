import { useCallback, useEffect, useRef, useState } from "react";
import { CircleHelp, FlaskConical, FolderOpen, Moon, Redo2, Save, SunMedium, SunMoon, Undo2, X } from "lucide-react";
import type { Level, Vec3 } from "./api/types";
import { onFiles, pickModels, pickProject, pickSaveProject } from "./api/files";
import { arrange, cancel, dismiss, duplicate, editLoads, loadModels, openProject, orient, redo, remove, saveProject, select, setMode, setTab, setTheme, setTool, setTransform, slice, start, undo, useStore, type Tab, type Theme } from "./store";
import type { Range } from "./three/Beads";
import type { Viewport } from "./three/Viewport";
import { CalibrationDialog } from "./ui/Calibration";
import { IconButton, Segmented } from "./ui/controls";
import { Dialog } from "./ui/Dialog";
import { LayerRail } from "./ui/LayerRail";
import { LeftPanel } from "./ui/LeftPanel";
import { PlatePanel } from "./ui/PlatePanel";
import { PlateView } from "./ui/PlateView";
import { ResultPanel } from "./ui/ResultPanel";
import { StrengthPanel } from "./ui/StrengthPanel";

const mac = /mac/i.test(navigator.platform);
const CTRL = mac ? "⌘" : "Ctrl+";
const openModels = async () => loadModels(await pickModels());
const openSaved = async () => {
  const p = await pickProject();
  if (p) await openProject(p);
};
const saveAs = async () => {
  const p = await pickSaveProject();
  if (p) await saveProject(p);
};

export function Mark() {
  return (
    <svg className="mark" viewBox="0 0 24 24" aria-hidden="true">
      {[5.5, 10.5, 15.5, 20.5].map((y, i) => (
        <path key={y} d={`M2.5 ${y} C 8 ${y}, 9 ${y - 4.6 + i * 1.1}, 14 ${y - 4.6 + i * 1.1} S 19 ${y}, 21.5 ${y}`} data-top={i ? undefined : ""} />
      ))}
    </svg>
  );
}

const TABS: [Tab, string][] = [
  ["prepare", "Prepare"],
  ["preview", "Preview"],
  ["strength", "Strength"],
];
const THEMES: Record<Theme, [Theme, typeof Moon, string]> = {
  system: ["light", SunMoon, "Theme follows the system"],
  light: ["dark", SunMedium, "Light theme"],
  dark: ["system", Moon, "Dark theme"],
};

function TopBar({ onHelp, onCalibrate }: { onHelp: () => void; onCalibrate: () => void }) {
  const { tab, mode, theme, undo: u, redo: r, busy } = useStore();
  const testing = useStore((s) => s.project.calibrating);
  const [next, Icon, name] = THEMES[theme];
  return (
    <header className="top">
      <div className="top-left">
        <Mark />
        <button type="button" className="button" disabled={!!busy} onClick={() => void openModels()}>
          Open model
        </button>
        <IconButton label="Open project" disabled={!!busy} onClick={() => void openSaved()}>
          <FolderOpen size={16} />
        </IconButton>
        <IconButton label={testing ? "Go back to your project to save it" : "Save project"} keys={testing ? undefined : CTRL + "S"} disabled={!!busy || testing} onClick={() => void saveAs()}>
          <Save size={16} />
        </IconButton>
        <IconButton label="Undo" keys={CTRL + "Z"} disabled={!u.length || !!busy} onClick={() => void undo()}>
          <Undo2 size={16} />
        </IconButton>
        <IconButton label="Redo" keys={mac ? "⇧⌘Z" : "Ctrl+Y"} disabled={!r.length || !!busy} onClick={() => void redo()}>
          <Redo2 size={16} />
        </IconButton>
        {mode !== "simple" && (
          <IconButton label="Calibration prints" disabled={!!busy} onClick={onCalibrate}>
            <FlaskConical size={16} />
          </IconButton>
        )}
      </div>
      <nav className="tabs" aria-label="Workspace">
        {TABS.map(([t, n]) => (
          <button key={t} type="button" aria-current={tab === t ? "page" : undefined} onClick={() => setTab(t)}>
            {n}
          </button>
        ))}
      </nav>
      <div className="top-right">
        <Segmented
          label="How many settings to show"
          value={mode}
          options={(["simple", "advanced", "expert"] as Level[]).map((v) => ({ value: v, label: v[0].toUpperCase() + v.slice(1) }))}
          onChange={setMode}
        />
        <IconButton label={name} onClick={() => setTheme(next)}>
          <Icon size={16} />
        </IconButton>
        <IconButton label="Keyboard shortcuts" keys="?" onClick={onHelp}>
          <CircleHelp size={16} />
        </IconButton>
      </div>
    </header>
  );
}

const KEYS: [string, string][] = [
  [CTRL + "O", "Open model"],
  [CTRL + "S", "Save project"],
  [CTRL + "Enter", "Slice"],
  [CTRL + "F", "Search settings"],
  ["1, 2, 3", "Prepare, Preview, Strength"],
  [CTRL + "Z", "Undo"],
  [mac ? "⇧⌘Z" : "Ctrl+Y", "Redo"],
  ["V, M, R, S", "Select, move, rotate, scale"],
  ["F", "Lay a face on the plate"],
  ["P", "Paint colors, supports and seams"],
  ["A", "Arrange all parts"],
  ["O", "Auto orient the selected part"],
  [CTRL + "D", "Duplicate"],
  ["Delete", "Delete the selected part"],
  ["Arrow keys", "Nudge 1 mm, with Shift 10 mm"],
  ["0, 7, 8", "Fit, top view, front view"],
  ["Up, Down in preview", "Step through layers"],
  ["Esc", "Cancel, or clear the selection"],
];
function Shortcuts({ onClose }: { onClose: () => void }) {
  return (
    <Dialog title="Keyboard shortcuts" onClose={onClose}>
      <dl>
        {KEYS.map(([k, what]) => (
          <div key={k}>
            <dt>{what}</dt>
            <dd>{k}</dd>
          </div>
        ))}
      </dl>
    </Dialog>
  );
}

function useShortcuts(view: React.RefObject<Viewport | null>, help: () => void) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const s = useStore.getState();
      const t = e.target as HTMLElement;
      if (s.boot !== "ready" || document.querySelector("dialog[open], .popover")) return;
      const typing = t.matches("textarea, select, input:not([type=checkbox]):not([type=range])");
      const mod = mac ? e.metaKey : e.ctrlKey;
      const k = e.key.toLowerCase();
      const run = (f: () => unknown) => {
        e.preventDefault();
        void f();
      };
      if (mod) {
        if (k === "enter") return run(() => s.project.objects.length && slice());
        if (k === "s") return run(() => !s.project.calibrating && saveAs());
        if (k === "o") return run(openModels);
        if (k === "f") return run(() => document.getElementById("settings-search")?.focus());
        if (typing || s.busy) return;
        if (k === "z") return run(e.shiftKey ? redo : undo);
        if (k === "y") return run(redo);
        if (k === "d" && s.selected !== null) return run(() => duplicate(s.selected!));
        return;
      }
      if (typing || e.altKey) return;
      if (k === "escape") {
        if (s.busy && s.busy.kind !== "load") return run(cancel);
        if (s.picking) return run(() => editLoads({ picking: null }));
        return run(() => (s.tool !== "select" ? setTool("select") : select(null)));
      }
      if (k === "?") return run(help);
      if ("123".includes(k)) return run(() => setTab(TABS[+k - 1][0]));
      if (k === "0") return run(() => view.current?.frame("home", s.tab === "prepare" ? s.selected : undefined));
      if (k === "7") return run(() => view.current?.frame("top"));
      if (k === "8") return run(() => view.current?.frame("front"));
      const arrow = { arrowup: [0, 1], arrowdown: [0, -1], arrowleft: [-1, 0], arrowright: [1, 0] }[k];
      const inControl = t.closest("[role=radiogroup], [role=slider], input");
      if (s.tab === "preview" && s.preview && arrow && !inControl) {
        const last = s.preview.layerZ.length - 1;
        if (arrow[1]) return run(() => useStore.setState({ layers: [Math.min(s.layers[0], s.layers[1]), Math.max(s.layers[0], Math.min(last, s.layers[1] + arrow[1] * (e.shiftKey ? 10 : 1)))], move: Infinity }));
        return run(() => useStore.setState({ move: Math.max(1, Math.min(s.move, s.moves) + arrow[0] * (e.shiftKey ? 20 : 1)) }));
      }
      if (s.tab !== "prepare" || s.busy) return;
      const tool = ({ v: "select", m: "move", r: "rotate", s: "scale", f: "face", p: "paint" } as const)[k];
      if (tool && s.project.objects.length) return run(() => setTool(tool));
      if (k === "a" && s.project.objects.length) return run(arrange);
      const o = s.project.objects.find((x) => x.id === s.selected);
      if (!o) return;
      if (k === "o") return run(() => orient(o.id));
      if (k === "delete" || k === "backspace") return run(() => remove(o.id));
      if (arrow && !inControl) {
        const d = e.shiftKey ? 10 : 1;
        return run(() => setTransform(o.id, { ...o.transform, translate: [o.transform.translate[0] + arrow[0] * d, o.transform.translate[1] + arrow[1] * d] }));
      }
    };
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, [view, help]);
}

export function App() {
  const { boot, bootError, tab, mode, theme, toasts } = useStore();
  const view = useRef<Viewport | null>(null);
  const [range, setRange] = useState<Range | null>(null);
  const [help, setHelp] = useState(false);
  const [calibrating, setCalibrating] = useState(false);
  const [dropping, setDropping] = useState(false);
  const openHelp = useCallback(() => setHelp(true), []);
  const look = useCallback((p: Vec3) => view.current?.lookAt(p), []);
  const thumbnail = useCallback(() => view.current?.thumbnail(512), []);
  const showHeight = useCallback((z: number | null) => view.current?.showHeight(useStore.getState().tab === "prepare" ? z : null), []);
  useShortcuts(view, openHelp);

  useEffect(() => {
    if (useStore.getState().transport === null) void start();
  }, []);
  useEffect(() => {
    const system = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = theme === "system" ? (system.matches ? "dark" : "light") : theme;
      view.current?.theme();
    };
    apply();
    system.addEventListener("change", apply);
    return () => system.removeEventListener("change", apply);
  }, [theme]);
  useEffect(() => {
    if (boot !== "ready") return;
    return onFiles((models, projects) => void (projects.length ? openProject(projects[0]).then(() => loadModels(models)) : loadModels(models)), setDropping);
  }, [boot]);

  if (boot !== "ready")
    return (
      <div className="boot" role={boot === "error" ? "alert" : "status"}>
        <Mark />
        {boot === "error" ? (
          <>
            <h1>The slicing engine did not start</h1>
            <p>{bootError}</p>
            <button type="button" className="button strong" onClick={() => void start()}>
              Try again
            </button>
          </>
        ) : (
          <p>Loading printers and materials</p>
        )}
      </div>
    );
  return (
    <div className="app" data-tab={tab} data-mode={mode}>
      <TopBar onHelp={openHelp} onCalibrate={() => setCalibrating(true)} />
      <LeftPanel />
      <PlateView view={view} onRange={setRange} dropping={dropping} />
      {tab === "prepare" && mode !== "simple" && <PlatePanel />}
      {tab === "preview" && <ResultPanel range={range} onLook={look} thumbnail={thumbnail} />}
      {tab === "strength" && <StrengthPanel onLook={look} />}
      {(tab === "preview" || (tab === "prepare" && mode !== "simple")) && <LayerRail onHover={showHeight} />}
      <div className="toasts" aria-live="polite">
        {toasts.map((t) => (
          <div key={t.id} className="toast" data-kind={t.kind} role={t.kind === "error" ? "alert" : undefined}>
            <span>{t.text}</span>
            <button type="button" aria-label="Dismiss" onClick={() => dismiss(t.id)}>
              <X size={14} />
            </button>
          </div>
        ))}
      </div>
      {calibrating && <CalibrationDialog onClose={() => setCalibrating(false)} />}
      {help && <Shortcuts onClose={() => setHelp(false)} />}
    </div>
  );
}
