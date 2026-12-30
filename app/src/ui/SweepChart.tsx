import { useRef, useState } from "react";
import type { SweepRow } from "../api/types";
import { trim } from "../format";

const [W, H, L, R, T, B] = [308, 190, 30, 10, 12, 30];
const direction = (a: number) => ({ 0: "right", 90: "back", 180: "left", 270: "front" })[((a % 360) + 360) % 360];
const lineName = (a: number) => (direction(a) ? `${a}° (rises to the ${direction(a)})` : `${a}°`);

function niceTop(v: number) {
  const p = 10 ** Math.floor(Math.log10(v));
  return p * [1, 1.5, 2, 3, 4, 5, 8, 10].find((k) => k * p >= v)!;
}

/** Safety factor against layer tilt, one line per tilt direction. */
export function SweepChart({ rows, best, onUse }: { rows: SweepRow[]; best: SweepRow | null; onUse: (r: SweepRow) => void }) {
  const [near, setNear] = useState<number | null>(null);
  const [chosen, setChosen] = useState<SweepRow | null>(best);
  const [table, setTable] = useState(false);
  const svg = useRef<SVGSVGElement>(null);
  const angles = [...new Set(rows.map((r) => r.angle))].sort((a, b) => a - b);
  const azimuths = [...new Set(rows.map((r) => r.azimuth))].sort((a, b) => a - b);
  const [lo, hi] = [angles[0], angles[angles.length - 1]];
  const top = niceTop(Math.max(1.05, ...rows.map((r) => r.safety_factor)));
  const x = (a: number) => L + ((a - lo) / (hi - lo || 1)) * (W - L - R);
  const y = (v: number) => H - B - (v / top) * (H - T - B);
  const color = (az: number) => `var(--series-${(azimuths.indexOf(az) % 8) + 1})`;
  const at = (angle: number) => rows.filter((r) => r.angle === angle).sort((a, b) => b.safety_factor - a.safety_factor);
  const aim = (e: React.PointerEvent) => {
    const r = svg.current!.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * W;
    setNear(angles.reduce((m, a) => (Math.abs(x(a) - px) < Math.abs(x(m) - px) ? a : m)));
    return ((e.clientY - r.top) / r.height) * H;
  };
  const show = near !== null ? at(near) : [];
  return (
    <div className="sweep">
      <ul className="sweep-legend">
        {azimuths.map((a) => (
          <li key={a}>
            <i style={{ background: color(a) }} />
            {lineName(a)}
          </li>
        ))}
        <li>
          <svg width="12" height="12" aria-hidden="true">
            <circle cx="6" cy="6" r="3.5" className="hollow-key" />
          </svg>
          Cannot be printed
        </li>
      </ul>
      {table ? (
        <div className="table-scroll">
          <table className="mini">
            <thead>
              <tr>
                <th>Tilt</th>
                {azimuths.map((a) => (
                  <th key={a}>{a}°</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {angles.map((a) => (
                <tr key={a}>
                  <td>{a}°</td>
                  {azimuths.map((z) => {
                    const r = rows.find((q) => q.angle === a && q.azimuth === z);
                    return (
                      <td key={z} data-off={r && !r.printable ? "" : undefined}>
                        {r ? trim(r.safety_factor, 2) + (r.printable ? "" : " (no)") : ""}
                      </td>
                    );
                  })}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      ) : (
        <div className="sweep-plot">
          <svg
            ref={svg}
            viewBox={`0 0 ${W} ${H}`}
            role="img"
            aria-label={`Safety factor for layer tilts from ${lo} to ${hi} degrees. ${best ? `Best printable: ${best.angle} degrees towards ${best.azimuth}, safety factor ${trim(best.safety_factor, 2)}.` : ""}`}
            onPointerMove={aim}
            onPointerLeave={() => setNear(null)}
            onClick={(e) => {
              const py = aim(e as unknown as React.PointerEvent);
              const a = near ?? angles[0];
              setChosen(at(a).reduce((m, r) => (Math.abs(y(r.safety_factor) - py) < Math.abs(y(m.safety_factor) - py) ? r : m)));
            }}
          >
            {[0, 0.25, 0.5, 0.75, 1].map((t) => (
              <g key={t}>
                <line x1={L} x2={W - R} y1={y(t * top)} y2={y(t * top)} className="grid" />
                <text x={L - 5} y={y(t * top) + 3.5} textAnchor="end">
                  {trim(t * top, 2)}
                </text>
              </g>
            ))}
            <line x1={L} x2={W - R} y1={y(1)} y2={y(1)} className="limit" />
            <text x={W - R} y={y(1) + 11} textAnchor="end" className="limit-text">
              Breaks below 1
            </text>
            {angles.map((a, i) =>
              angles.length > 9 && i % 2 ? null : (
                <text key={a} x={x(a)} y={H - B + 13} textAnchor="middle">
                  {a}
                </text>
              ),
            )}
            <text x={(L + W - R) / 2} y={H - 3} textAnchor="middle">
              Layer tilt in degrees
            </text>
            {near !== null && <line x1={x(near)} x2={x(near)} y1={T} y2={H - B} className="cross" />}
            {azimuths.map((az) => {
              const pts = angles.flatMap((a) => rows.filter((r) => r.angle === a && r.azimuth === az));
              return (
                <g key={az} style={{ stroke: color(az), fill: color(az) }}>
                  {pts.slice(1).map((p, i) => (
                    <line key={i} x1={x(pts[i].angle)} y1={y(pts[i].safety_factor)} x2={x(p.angle)} y2={y(p.safety_factor)} strokeWidth={2} strokeLinecap="round" strokeDasharray={p.printable && pts[i].printable ? undefined : "1 4"} />
                  ))}
                  {pts.map((p) => (
                    <circle key={p.angle} cx={x(p.angle)} cy={y(p.safety_factor)} r={3.5} className={p.printable ? "solid" : "hollow"} />
                  ))}
                </g>
              );
            })}
            {chosen && <circle cx={x(chosen.angle)} cy={y(chosen.safety_factor)} r={7.5} className="chosen" />}
          </svg>
          {near !== null && (
            <div className="sweep-tip" style={{ left: `${(x(near) / W) * 100}%`, transform: `translateX(${x(near) > W / 2 ? "calc(-100% - 10px)" : "10px"})` }}>
              <strong>{near}° tilt</strong>
              {show.map((r) => (
                <span key={r.azimuth}>
                  <i style={{ background: color(r.azimuth) }} />
                  {r.azimuth}°<b>{trim(r.safety_factor, 2)}</b>
                  {!r.printable && <small>{`clears ${trim(r.limited_angle, 1)}°`}</small>}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
      <div className="sweep-foot">
        {chosen && (
          <p>
            {chosen === best ? "Best printable tilt: " : ""}
            {chosen.angle}° towards {chosen.azimuth}°, safety factor {trim(chosen.safety_factor, 2)}
            {!chosen.printable && `. The toolhead only clears ${trim(chosen.limited_angle, 1)}° here.`}
          </p>
        )}
        <span>
          <button type="button" className="button" disabled={!chosen?.printable} onClick={() => chosen && onUse(chosen)}>
            Use this tilt
          </button>
          <button type="button" className="plain" onClick={() => setTable(!table)}>
            {table ? "Show chart" : "Show table"}
          </button>
        </span>
      </div>
    </div>
  );
}
