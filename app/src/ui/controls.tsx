import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Check, ChevronDown, Search } from "lucide-react";

export function Tip({ text, children }: { text?: string; children: ReactNode }) {
  const [at, setAt] = useState<DOMRect | null>(null);
  const ref = useRef<HTMLSpanElement>(null);
  const box = useRef<HTMLSpanElement>(null);
  const timer = useRef(0);
  const id = useId();
  const show = (ms: number) => {
    clearTimeout(timer.current);
    timer.current = window.setTimeout(() => ref.current && setAt(ref.current.getBoundingClientRect()), ms);
  };
  const hide = () => {
    clearTimeout(timer.current);
    setAt(null);
  };
  useEffect(() => () => clearTimeout(timer.current), []);
  useLayoutEffect(() => {
    const b = box.current;
    if (!at || !b) return;
    const [w, h] = [b.offsetWidth, b.offsetHeight];
    b.style.left = `${Math.max(8, Math.min(at.left, innerWidth - w - 8))}px`;
    b.style.top = `${at.bottom + 6 + h > innerHeight ? at.top - h - 6 : at.bottom + 6}px`;
  }, [at]);
  if (!text) return <>{children}</>;
  return (
    <span className="tip-host" ref={ref} aria-describedby={at ? id : undefined} onPointerEnter={() => show(350)} onPointerLeave={hide} onPointerDown={hide} onFocus={(e) => e.target.matches(":focus-visible") && show(0)} onBlur={hide}>
      {children}
      {at && createPortal(<span role="tooltip" id={id} className="tip" ref={box}>{text}</span>, document.body)}
    </span>
  );
}

export function IconButton({ label, keys, active, children, ...rest }: { label: string; keys?: string; active?: boolean; children: ReactNode } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <Tip text={keys ? `${label} (${keys})` : label}>
      <button type="button" className="icon-button" aria-label={label} aria-pressed={active} {...rest}>
        {children}
      </button>
    </Tip>
  );
}

export function Segmented<T extends string>({ label, value, options, onChange, disabled }: { label: string; value: T; options: { value: T; label: string; tip?: string }[]; onChange: (v: T) => void; disabled?: boolean }) {
  const move = (d: number) => {
    const i = options.findIndex((o) => o.value === value);
    onChange(options[(i + d + options.length) % options.length].value);
  };
  return (
    <div
      role="radiogroup"
      aria-label={label}
      className="segmented"
      onKeyDown={(e) => {
        const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
        if (!d) return;
        e.preventDefault();
        move(d);
        const all = e.currentTarget.querySelectorAll<HTMLButtonElement>("button");
        const i = options.findIndex((o) => o.value === value);
        all[(i + d + options.length) % options.length].focus();
      }}
    >
      {options.map((o) => (
        <button key={o.value} type="button" role="radio" aria-checked={o.value === value} tabIndex={o.value === value ? 0 : -1} title={o.tip} disabled={disabled} onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function Switch({ checked, onChange, id, label, disabled }: { checked: boolean; onChange: (v: boolean) => void; id?: string; label?: string; disabled?: boolean }) {
  return <button type="button" role="switch" id={id} aria-label={label} aria-checked={checked} disabled={disabled} className="switch" onClick={() => onChange(!checked)} />;
}

/** Number box: commits on Enter or blur, steps with the arrow keys, says when it had to clamp. */
export function NumberInput({ value, onCommit, unit, min, max, step, int, id, label, disabled }: { value: number; onCommit: (v: number) => void; unit?: string; min?: number | null; max?: number | null; step?: number; int?: boolean; id?: string; label?: string; disabled?: boolean }) {
  const [text, setText] = useState<string | null>(null);
  const [note, setNote] = useState("");
  useEffect(() => {
    if (!note) return;
    const t = setTimeout(() => setNote(""), 3500);
    return () => clearTimeout(t);
  }, [note]);
  const shown = text ?? String(+(+value).toFixed(4));
  const limit = (v: number) => Math.min(max ?? Infinity, Math.max(min ?? -Infinity, int ? Math.round(v) : v));
  const commit = (raw: string) => {
    setText(null);
    const v = parseFloat(raw.replace(",", "."));
    if (!Number.isFinite(v)) return raw.trim() ? setNote("Enter a number.") : undefined;
    const ok = limit(v);
    if (ok !== v && !(int && Math.round(v) === ok)) setNote(v > ok ? `Largest value is ${ok}.` : `Smallest value is ${ok}.`);
    if (ok !== value) onCommit(ok);
  };
  const nudge = step ?? (int ? 1 : Math.abs(value) >= 20 ? 5 : Math.abs(value) >= 2 ? 0.5 : (max ?? 10) <= 1 ? 0.05 : 0.1);
  return (
    <span className="number" data-note={note ? "" : undefined}>
      <input
        id={id}
        aria-label={label}
        inputMode="decimal"
        value={shown}
        disabled={disabled}
        onFocus={(e) => e.target.select()}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => text !== null && commit(text)}
        onKeyDown={(e) => {
          if (e.key === "Enter") commit(shown);
          else if (e.key === "Escape" && text !== null) {
            e.stopPropagation();
            setText(null);
          } else if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            const v = limit((parseFloat(shown) || 0) + nudge * (e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1));
            setText(null);
            onCommit(+v.toFixed(4));
          }
        }}
      />
      {unit && <span className="unit">{unit}</span>}
      {note && <span role="alert" className="field-note">{note}</span>}
    </span>
  );
}

export function TextInput({ value, onCommit, long, id, placeholder, label }: { value: string; onCommit: (v: string) => void; long?: boolean; id?: string; placeholder?: string; label?: string }) {
  const [text, setText] = useState<string | null>(null);
  const done = () => {
    if (text !== null && text !== value) onCommit(text);
    setText(null);
  };
  const props = { id, placeholder, "aria-label": label, value: text ?? value, onBlur: done, spellCheck: false };
  return long ? (
    <textarea {...props} rows={5} className="code" onChange={(e) => setText(e.target.value)} />
  ) : (
    <input {...props} className="text" onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Enter" && done()} />
  );
}

/** Color well. The picker fires continuously, so the value is sent once it settles. */
export function ColorInput({ value, onCommit, id, label }: { value: string; onCommit: (v: string) => void; id?: string; label: string }) {
  const [c, setC] = useState<string | null>(null);
  const timer = useRef(0);
  return (
    <span className="well" style={{ background: c ?? value }}>
      <input
        type="color"
        id={id}
        aria-label={label}
        value={(c ?? value).slice(0, 7).toLowerCase()}
        onChange={(e) => {
          const v = e.target.value.toUpperCase();
          setC(v);
          clearTimeout(timer.current);
          timer.current = window.setTimeout(() => {
            setC(null);
            onCommit(v);
          }, 250);
        }}
      />
    </span>
  );
}

/** Floating layer placed next to its trigger and kept on screen. Closes on Escape or an outside press. */
export function Popover({ anchor, onClose, children, className = "", side = "below", label }: { anchor: DOMRect; onClose: () => void; children: ReactNode; className?: string; side?: "below" | "left"; label?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  useLayoutEffect(() => {
    const b = ref.current!;
    const place = () => {
      const [w, h] = [b.offsetWidth, b.offsetHeight];
      const x = side === "left" ? anchor.left - w - 8 : anchor.left;
      const y = side === "left" ? anchor.top - 20 : anchor.bottom + 4 + h > innerHeight - 8 && anchor.top > h ? anchor.top - h - 4 : anchor.bottom + 4;
      b.style.left = `${Math.max(8, Math.min(x, innerWidth - w - 8))}px`;
      b.style.top = `${Math.max(8, Math.min(y, innerHeight - h - 8))}px`;
    };
    place();
    const watch = new ResizeObserver(place);
    watch.observe(b);
    return () => watch.disconnect();
  }, [anchor, side]);
  useEffect(() => {
    const press = (e: PointerEvent) => !ref.current?.contains(e.target as Node) && close.current();
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      close.current();
    };
    const t = setTimeout(() => addEventListener("pointerdown", press, true));
    addEventListener("keydown", key, true);
    return () => {
      clearTimeout(t);
      removeEventListener("pointerdown", press, true);
      removeEventListener("keydown", key, true);
    };
  }, []);
  return createPortal(
    <div ref={ref} className={`popover ${className}`} role="dialog" aria-label={label}>
      {children}
    </div>,
    document.body,
  );
}

export interface Choice {
  id: string;
  name: string;
  group?: string;
  detail?: string;
  tag?: string;
  /** Extra words to find it by. */
  words?: string;
}
/** Searchable picker for preset lists, which can hold thousands of entries. */
export function Picker({ label, value, choices, onPick, placeholder, disabled, footer }: { footer?: ReactNode; label: string; value: string; choices: Choice[]; onPick: (id: string) => void; placeholder?: string; disabled?: boolean }) {
  const [anchor, setAnchor] = useState<DOMRect | null>(null);
  const [q, setQ] = useState("");
  const [at, setAt] = useState(0);
  const button = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const id = useId();
  const current = choices.find((c) => c.id === value);
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const found = anchor ? choices.filter((c) => words.every((w) => `${c.group ?? ""} ${c.name} ${c.tag ?? ""} ${c.detail ?? ""} ${c.words ?? ""}`.toLowerCase().includes(w))) : [];
  const from = Math.max(0, Math.min(at - 100, found.length - 300));
  const shown = found.slice(from, from + 300);
  useEffect(() => {
    list.current?.querySelector("[data-at]")?.scrollIntoView({ block: "nearest" });
  }, [at, anchor]);
  const close = () => {
    setAnchor(null);
    setQ("");
    button.current?.focus();
  };
  const pick = (c?: Choice) => {
    if (c && c.id !== value) onPick(c.id);
    close();
  };
  return (
    <>
      <button
        type="button"
        ref={button}
        className="picker"
        aria-label={`${label}: ${current?.name ?? "none"}`}
        aria-haspopup="listbox"
        aria-expanded={!!anchor}
        disabled={disabled}
        onClick={() => {
          setAt(Math.max(0, choices.findIndex((c) => c.id === value)));
          setAnchor(button.current!.getBoundingClientRect());
        }}
      >
        <span>{current?.name ?? placeholder ?? "Choose"}</span>
        <ChevronDown size={14} />
      </button>
      {anchor && (
        <Popover anchor={anchor} onClose={close} className="picker-pop" label={label}>
          {choices.length > 8 && (
            <label className="search">
              <Search size={14} />
              <input
                autoFocus
                role="combobox"
                aria-expanded
                aria-controls={id}
                aria-label={`Search ${label.toLowerCase()}`}
                placeholder="Search"
                value={q}
                onChange={(e) => {
                  setQ(e.target.value);
                  setAt(0);
                }}
                onKeyDown={(e) => keys(e)}
              />
            </label>
          )}
          <ul role="listbox" id={id} ref={list} aria-label={label} tabIndex={choices.length > 8 ? -1 : 0} onKeyDown={(e) => keys(e)}>
            {shown.map((c, k) => {
              const i = k + from;
              return (
                <li key={c.id} role="presentation">
                  {c.group && c.group !== shown[k - 1]?.group && <div className="picker-group">{c.group}</div>}
                  <button type="button" role="option" tabIndex={choices.length > 8 ? -1 : undefined} autoFocus={choices.length <= 8 && i === at} aria-selected={c.id === value} data-at={i === at ? "" : undefined} onPointerMove={() => setAt(i)} onClick={() => pick(c)}>
                    <span className="picker-name">
                      {c.name}
                      {c.detail && <small>{c.detail}</small>}
                    </span>
                    {c.tag && <small>{c.tag}</small>}
                    {c.id === value && <Check size={14} />}
                  </button>
                </li>
              );
            })}
            {!found.length && <li className="empty">Nothing matches “{q}”.</li>}
          </ul>
          {footer && (
            <div className="picker-foot" onClick={(e) => (e.target as HTMLElement).closest("button") && close()}>
              {footer}
            </div>
          )}
        </Popover>
      )}
    </>
  );
  function keys(e: React.KeyboardEvent) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      setAt((x) => Math.max(0, Math.min(found.length - 1, x + (e.key === "ArrowDown" ? 1 : -1))));
    } else if (e.key === "Enter") {
      e.preventDefault();
      pick(found[at]);
    }
  }
}

export function Swatch({ color, n, title }: { color: string; n?: number; title?: string }) {
  const v = parseInt(color.slice(1, 7), 16) || 0;
  const light = (v >> 16) * 0.3 + ((v >> 8) & 255) * 0.59 + (v & 255) * 0.11 > 140;
  return (
    <span className="swatch" title={title} style={{ background: color, color: light ? "#1d2428" : "#fff" }}>
      {n}
    </span>
  );
}
