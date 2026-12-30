// Binary arrays travel as base64, little endian. Every supported platform is little endian too.

type NativeB64 = typeof Uint8Array & { fromBase64?: (s: string) => Uint8Array };

export function bytes(b64: string): Uint8Array<ArrayBuffer> {
  const native = (Uint8Array as NativeB64).fromBase64;
  if (native) return native(b64) as Uint8Array<ArrayBuffer>;
  const s = atob(b64);
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}
export const f32 = (b64: string) => new Float32Array(bytes(b64).buffer);
export const u32 = (b64: string) => new Uint32Array(bytes(b64).buffer);

export function encode(view: ArrayBufferView): string {
  const u = new Uint8Array(view.buffer, view.byteOffset, view.byteLength);
  const parts: string[] = [];
  for (let i = 0; i < u.length; i += 0x8000) parts.push(String.fromCharCode(...u.subarray(i, i + 0x8000)));
  return btoa(parts.join(""));
}
