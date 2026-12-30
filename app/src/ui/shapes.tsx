import { useId } from "react";

/** Layer offset across a section, x in 0..1, y up in 0..1 of the drawing height. Used by the picker and the layer rail. */
export function curve(mode: string, x: number): number {
  const u = x * 2 - 1;
  switch (mode) {
    case "wave":
      return 0.055 * Math.sin(x * Math.PI * 5);
    case "tilt":
      return 0.2 * u;
    case "cone":
      return 0.24 * (Math.abs(u) - 0.5);
    case "conformal":
      return -0.3 * u * u + 0.1;
    case "freeform":
      return 0.16 * u * u * u - 0.12 * u * u + 0.04;
    default:
      return 0;
  }
}
const path = (f: (x: number) => number, w: number, n = 24) => Array.from({ length: n + 1 }, (_, i) => `${i ? "L" : "M"}${((i / n) * w).toFixed(1)} ${f(i / n).toFixed(1)}`).join("");

/** Cross-section of a domed part, cut into layers of the given shape. */
export function LayerSection({ mode, w = 60, h = 34 }: { mode: string; w?: number; h?: number }) {
  const id = useId();
  const top = (x: number) => 3 + 0.36 * h * (2 * x - 1) ** 2;
  const lines = [];
  const gap = h / 7;
  if (mode === "top_surface") {
    for (let y = h - gap; y > 0; y -= gap) lines.push(path((x) => Math.max(y, top(x) + gap * 2.1), w));
    for (const k of [0.7, 1.4]) lines.push(path((x) => top(x) + gap * k, w));
  } else for (let y = h * 1.5; y > -h * 0.5; y -= gap) lines.push(path((x) => y - curve(mode, x) * h, w));
  return (
    <svg width={w} height={h} viewBox={`0 0 ${w} ${h}`} aria-hidden="true" className="section">
      <clipPath id={id}>
        <path d={`${path(top, w)} L${w} ${h} L0 ${h}Z`} />
      </clipPath>
      <g clipPath={`url(#${id})`}>
        <rect width={w} height={h} className="section-body" />
        {lines.map((d, i) => (
          <path key={i} d={d} className="section-line" />
        ))}
      </g>
      <path d={`${path(top, w)} L${w} ${h} L0 ${h}Z`} className="section-edge" />
    </svg>
  );
}

export function railLine(mode: string, y: number, w: number, amp: number) {
  return path((x) => y - curve(mode === "top_surface" ? "planar" : mode, x) * amp, w, 12);
}
