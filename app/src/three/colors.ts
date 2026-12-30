// Viridis: perceptually even and readable with every common form of color blindness.
const STOPS = [0x440154, 0x482878, 0x3e4a89, 0x31688e, 0x26838f, 0x1f9d8a, 0x35b779, 0x6cce59, 0xb4de2c, 0xfde725];
export type RGB = [number, number, number];
/** Marks material past its limit. Deliberately outside the ramp. */
export const OVER: RGB = [255, 77, 94];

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
  [/travel/, "#6f8fa3"],
  [/overhang/, "#5a6fd8"],
  [/outer.*wall|external.*perim/, "#f0a030"],
  [/gap/, "#dfe3e6"],
  [/wall|perim/, "#3f9b57"],
  [/iron/, "#f2b8c6"],
  [/top/, "#d6453d"],
  [/bottom/, "#8c6bc9"],
  [/bridge/, "#4aa3df"],
  [/sparse|^infill|internal infill/, "#a8384f"],
  [/interface/, "#2f8f83"],
  [/support/, "#52c7b0"],
  [/solid/, "#c06ab8"],
  [/skirt|brim|raft/, "#9aa83a"],
  [/tower|prime|wipe|purge/, "#b08d57"],
];
export const featureColor = (role: string) => FEATURES.find(([r]) => r.test(role.toLowerCase().replaceAll("_", " ")))?.[1] ?? "#8a949b";
