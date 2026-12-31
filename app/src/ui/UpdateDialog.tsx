import { useStore } from "../store";
import { checkForUpdate, installUpdate, setAutomatic, skipUpdate, useUpdate } from "../update";
import { Switch } from "./controls";
import { Dialog } from "./Dialog";

export function UpdateDialog({ onClose, onSave }: { onClose: () => void; onSave: () => void }) {
  const { phase, version, update, fraction, error, automatic, skipped } = useUpdate();
  const parts = useStore((s) => s.project.objects.length);
  const busy = useStore((s) => !!s.busy);
  const moving = phase === "downloading" || phase === "installing";
  const offer = !!update && phase !== "checking";
  return (
    <Dialog title={offer ? `SliceNP ${update.version} is available` : "Updates"} onClose={onClose}>
      <div className="form">
        <p>You have SliceNP {version}.{phase === "current" && " This is the latest version."}</p>
        {offer && update.body && <p className="update-notes">{update.body}</p>}
        {offer && parts > 0 && !moving && <p className="hint">SliceNP restarts to finish the update, which clears the plate. Save the project first if you want to keep it.</p>}
        {moving && (
          <div className="update-progress" role="status">
            <span>{phase === "installing" ? "Installing" : fraction === null ? "Downloading" : `Downloading, ${Math.round(fraction * 100)}%`}</span>
            <progress value={phase === "installing" ? undefined : (fraction ?? undefined)} max={1} aria-label="Update progress" />
          </div>
        )}
        {error && <p className="notice" data-kind="warn" role="alert">{error}</p>}
        <div className="update-auto">
          <label htmlFor="update-auto">Check when SliceNP starts</label>
          <Switch id="update-auto" checked={automatic} onChange={setAutomatic} />
        </div>
        <div className="form-foot">
          {offer ? (
            <>
              <button type="button" className="button" disabled={moving || (busy && parts > 0)} onClick={parts ? onSave : onClose}>
                {parts ? "Save project" : "Not now"}
              </button>
              <button type="button" className="button strong" disabled={moving || busy} onClick={() => void installUpdate()}>
                Update and restart
              </button>
            </>
          ) : (
            <>
              <button type="button" className="button" onClick={onClose}>
                Close
              </button>
              <button type="button" className="button strong" disabled={phase === "checking"} onClick={() => void checkForUpdate()}>
                {phase === "checking" ? "Checking" : "Check for updates"}
              </button>
            </>
          )}
        </div>
        {offer && !moving && update.version !== skipped && (
          <button
            type="button"
            className="update-skip"
            onClick={() => {
              skipUpdate();
              onClose();
            }}
          >
            Don't remind me about this version
          </button>
        )}
      </div>
    </Dialog>
  );
}
