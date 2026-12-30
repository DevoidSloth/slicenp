import { useRef, useState } from "react";
import type { Sweep, SweepRow, Values } from "../api/types";
import { optionName, trim } from "../format";
import { setValues, useStore } from "../store";

const [W, H, L, R, T, B] = [308, 190, 30, 10, 12, 30];
const direction = (a: number) => ({ 0: "right", 90: "back", 180: "left", 270: "front" })[((a % 360) + 360) % 360];
const lineName = (a: number) => (direction(a) ? `${a}° (rises to the ${direction(a)})` : `${a}°`);

function niceTop(v: number) {
  const p = 10 ** Math.floor(Math.log10(v));
  return p * [1, 1.5, 2, 3, 4, 5, 8, 10].find((k) => k * p >= v)!;
}

/** The tilt the toolhead can really print for a requested one. */
const reach = (r: SweepRow) => (r.printable ? r.angle : Math.sign(r.angle) * Math.min(Math.abs(r.angle), r.limited_angle));
const naming = (r: SweepRow) => {
  const a = `${trim(reach(r), 1)}°`;
  if (r.mode === "tilt") return `${trim(Math.abs(reach(r)), 1)}° tilt towards ${(r.azimuth + (r.angle < 0 ? 180 : 0)) % 360}°`;
  if (r.mode === "cone") return `${a} cone`;
  return r.mode === "wave" ? `Waves up to ${a}` : "Flat layers";
};
const percent = (r: SweepRow, flat: number) => {
  const p = Math.round((r.safety_factor / flat - 1) * 100);
  return p ? `${p > 0 ? "+" : ""}${p}%` : "no change";
};

function use(r: SweepRow) {
  const v: Values = { np_mode: r.mode };
  if (r.mode === "tilt" || r.mode === "cone") v.np_angle = +reach(r).toFixed(2);
  if (r.mode === "tilt") v.np_azimuth = r.azimuth;
  if (r.mode === "wave") {
    // The engine sweeps waves by their steepest slope at the current wavelength.
    const length = Number(useStore.getState().project.resolved.process.np_wave_length);
    v.np_wave_amplitude = +((Math.tan((Math.abs(reach(r)) * Math.PI) / 180) * length) / (2 * Math.PI)).toFixed(3);
  }
  void setValues("process", 0, v);
}

/** Safety factor against layer tilt, one line per tilt direction. Other shapes are listed below it. */
export function SweepChart({ sweep }: { sweep: Sweep }) {
  const best = sweep.best;
  const flat = sweep.rows.find((r) => r.mode === "planar") ?? best;
  const directions = [...new Set(sweep.rows.filter((r) => r.mode === "tilt").map((r) => r.azimuth))];
  // Flat layers are the shared middle point of every direction.
  const rows = [...sweep.rows.filter((r) => r.mode === "tilt"), ...directions.map((azimuth) => ({ ...flat, angle: 0, azimuth }))];
  const others = (["cone", "wave"] as const).flatMap((m) => sweep.rows.filter((r) => r.mode === m).sort((a, b) => b.safety_factor - a.safety_factor).slice(0, 1));
  const [near, setNear] = useState<number | null>(null);
  const [chosen, setChosen] = useState<SweepRow>(best);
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
          Too steep for the toolhead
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
                        {r ? trim(r.safety_factor, 2) + (r.printable ? "" : ` at ${trim(Math.abs(reach(r)), 1)}°`) : ""}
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
            aria-label={`Safety factor for layer tilts from ${lo} to ${hi} degrees. Best found: ${naming(best)}, ${trim(best.safety_factor, 2)}.`}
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
            {(chosen.mode === "tilt" || chosen.mode === "planar") && <circle cx={x(chosen.angle)} cy={y(chosen.safety_factor)} r={7.5} className="chosen" />}
          </svg>
          {near !== null && (
            <div className="sweep-tip" style={{ left: `${(x(near) / W) * 100}%`, transform: `translateX(${x(near) > W / 2 ? "calc(-100% - 10px)" : "10px"})` }}>
              <strong>{near}° tilt</strong>
              {show.map((r) => (
                <span key={r.azimuth}>
                  <i style={{ background: color(r.azimuth) }} />
                  {r.azimuth}°<b>{trim(r.safety_factor, 2)}</b>
                  {!r.printable && <small>at {trim(Math.abs(reach(r)), 1)}°</small>}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
      {others.length > 0 && (
        <table className="mini">
          <tbody>
            {[flat, ...others].map((r) => (
              <tr key={r.mode}>
                <td>
                  <button type="button" className="link" onClick={() => setChosen(r)}>
                    {r === flat ? "Flat layers" : `Best ${optionName(r.mode).toLowerCase()}`}
                  </button>
                </td>
                <td>{trim(r.safety_factor, 2)}</td>
                <td>{r === flat ? "" : percent(r, flat.safety_factor)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <div className="sweep-foot">
        <p>
          <strong>
            {chosen === best ? "Strongest found: " : ""}
            {naming(chosen)}
          </strong>
          <br />
          Predicted safety factor {trim(chosen.safety_factor, 2)}
          {chosen.mode !== "planar" && `, ${percent(chosen, flat.safety_factor)} against flat layers`}
          {!chosen.verified && ". Estimated, not solved in full"}.
        </p>
        <span>
          <button type="button" className="button" onClick={() => use(chosen)}>
            Use this shape
          </button>
          <button type="button" className="plain" onClick={() => setTable(!table)}>
            {table ? "Show chart" : "Show table"}
          </button>
        </span>
        {sweep.notes.map((n) => (
          <p key={n} className="hint">
            {n}
          </p>
        ))}
      </div>
    </div>
  );
}
