import { useState } from "react";
import type { HostKind, PrinterHost } from "../api/types";
import { call } from "../api/transport";
import { loadHost, saveHost, toast, useStore } from "../store";
import { Dialog } from "./Dialog";

const HOSTS: Record<HostKind, { name: string; url: string; key: string }> = {
  moonraker: { name: "Klipper (Moonraker)", url: "http://192.168.1.50:7125", key: "Only if Moonraker asks for one" },
  octoprint: { name: "OctoPrint", url: "http://octopi.local", key: "Settings, API, Application keys" },
  prusalink: { name: "PrusaLink", url: "http://192.168.1.50", key: "Settings on the printer, Network" },
};

/** Upload to a printer on the network. A print starts only if asked for each time. */
export function SendDialog({ onClose, thumbnail }: { onClose: () => void; thumbnail: () => string | undefined }) {
  const printer = useStore((s) => s.project.printer);
  const [host, setHost] = useState<PrinterHost>(() => loadHost(printer) ?? { kind: "moonraker", url: "", api_key: "" });
  const [start, setStart] = useState(false);
  const [working, setWorking] = useState<"" | "test" | "send">("");
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const about = HOSTS[host.kind];
  const edit = (p: Partial<PrinterHost>) => (setHost({ ...host, ...p }), setNote(null));
  const target = () => ({ kind: host.kind, url: host.url.trim(), ...(host.api_key ? { api_key: host.api_key } : {}) });
  const run = async (what: "test" | "send") => {
    setWorking(what);
    setNote(null);
    try {
      saveHost(printer, { ...host, url: host.url.trim() });
      if (what === "test") {
        const r = await call<{ ok: boolean; info: unknown }>("printer.test", target());
        const info = typeof r.info === "string" ? r.info : "";
        setNote({ ok: r.ok, text: info || (r.ok ? "Connected." : "The printer did not accept the connection.") });
      } else {
        const r = await call<{ ok: boolean; name: string }>("printer.send", { ...target(), start, thumbnail: thumbnail() });
        if (!r.ok) throw new Error("The printer did not accept the file.");
        toast(start ? `Sent ${r.name} and started printing.` : `Uploaded ${r.name}. Start it from the printer.`);
        onClose();
      }
    } catch (e) {
      setNote({ ok: false, text: e instanceof Error ? e.message : String(e) });
    } finally {
      setWorking("");
    }
  };
  return (
    <Dialog title="Send to printer" onClose={onClose}>
      <form className="form" onSubmit={(e) => (e.preventDefault(), void run("send"))}>
        <label className="stack">
          Connection
          <select value={host.kind} onChange={(e) => edit({ kind: e.target.value as HostKind })}>
            {Object.entries(HOSTS).map(([k, h]) => (
              <option key={k} value={k}>
                {h.name}
              </option>
            ))}
          </select>
        </label>
        <label className="stack">
          Address
          <input className="text" type="url" required placeholder={about.url} value={host.url} spellCheck={false} onChange={(e) => edit({ url: e.target.value })} />
        </label>
        <label className="stack">
          API key
          <input className="text" type="password" autoComplete="off" placeholder={about.key} value={host.api_key} onChange={(e) => edit({ api_key: e.target.value })} />
        </label>
        <p className="hint">The address and key are stored unencrypted in this app's settings on this computer. They are never written to project files.</p>
        <label className="check">
          <input type="checkbox" checked={start} onChange={(e) => setStart(e.target.checked)} /> Start printing after the upload
        </label>
        {start && <p className="notice" data-kind="warn">Check that the plate is clear and someone is near the printer.</p>}
        {note && (
          <p className="notice" data-kind={note.ok ? undefined : "bad"} role="status">
            {note.text}
          </p>
        )}
        <div className="form-foot">
          <button type="button" className="button" disabled={!!working || !host.url.trim()} onClick={() => void run("test")}>
            {working === "test" ? "Testing" : "Test connection"}
          </button>
          <button type="submit" className="button strong" disabled={!!working}>
            {working === "send" ? "Uploading" : start ? "Upload and start" : "Upload"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
