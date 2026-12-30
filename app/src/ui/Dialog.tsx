import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
import { IconButton } from "./controls";

export function Dialog({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => ref.current?.showModal(), []);
  return (
    <dialog ref={ref} className="dialog" onClose={onClose} onPointerDown={(e) => e.target === ref.current && ref.current.close()} aria-labelledby={id}>
      <div className="section-head">
        <h2 id={id}>{title}</h2>
        <IconButton label="Close" onClick={() => ref.current?.close()}>
          <X size={16} />
        </IconButton>
      </div>
      {children}
    </dialog>
  );
}
