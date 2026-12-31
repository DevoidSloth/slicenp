// Calm blue to red through pale yellow. No green next to red, so it reads with the common forms of color blindness.
const STOPS = [0x5b8fbe, 0x7fb3cf, 0xb5d3cf, 0xf0e3ae, 0xf6bd6b, 0xee8a45, 0xd9532f];
export type RGB = [number, number, number];
/** Marks material past its limit. Deliberately outside the ramp. */
export const OVER: RGB = [163, 18, 63];

export const RAMP = new Uint8Array(256 * 3);
for (let i = 0; i < 256; i++) {
  const t = (i / 255) * (STOPS.length - 1);
  const k = Math.min(STOPS.length - 2, Math.floor(t));
  for (let c = 0; c < 3; c++) {
    const at = (h: number) => (h >> (16 - 8 * c)) & 255;
    RAMP[i * 3 + c] = at(STOPS[k]) + (at(STOPS[k + 1]) - at(STOPS[k])) * (t - k);
  }
}
export const RAMP_CSS = `linear-gradient(to right, ${STOPS.map((h) => "#" + h.toString(16).padStart(6, "0")).join(", ")})`;

export function hex(h: string): RGB {
  const n = parseInt(h.replace("#", "").slice(0, 6).padEnd(6, "0"), 16) || 0;
  return [n >> 16, (n >> 8) & 255, n & 255];
}

const FEATURES: [RegExp, string][] = [
  [/travel/, "#8b95a1"],
  [/overhang/, "#d3557f"],
  [/outer.*wall|external.*perim/, "#2f6fd6"],
  [/gap/, "#dfe4ea"],
  [/wall|perim/, "#7eabea"],
  [/iron/, "#8ad3cb"],
  [/top/, "#17a398"],
  [/bottom/, "#5c7f95"],
  [/bridge/, "#e2685f"],
  [/sparse|^infill|internal infill/, "#f2a65a"],
  [/interface/, "#4a9a72"],
  [/support/, "#93cbaa"],
  [/solid/, "#a994dd"],
  [/skirt|brim|raft/, "#a9b2bc"],
  [/tower|prime|wipe|purge/, "#c3ab8c"],
];
export const featureColor = (role: string) => FEATURES.find(([r]) => r.test(role.toLowerCase().replaceAll("_", " ")))?.[1] ?? "#8a949b";
