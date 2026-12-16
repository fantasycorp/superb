// Reads the bridge's binary high-rate frame (layout: superb::bridge docs).

export const FRAME_VERSION = 1;
export const FRAME_HEADER = 16;
export const FRAME_TRACK = 16;

export type Frame = {
  playing: boolean;
  recording: boolean;
  beats: number;
  meters: { track: number; left: number; right: number }[];
};

export function decodeFrame(bytes: Uint8Array): Frame | null {
  if (bytes.length < FRAME_HEADER || bytes[0] !== FRAME_VERSION) return null;
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const n = v.getUint16(2, true);
  if (bytes.length < FRAME_HEADER + n * FRAME_TRACK) return null;
  const meters = [];
  for (let i = 0; i < n; i++) {
    const at = FRAME_HEADER + i * FRAME_TRACK;
    meters.push({
      track: Number(v.getBigUint64(at, true)),
      left: v.getFloat32(at + 8, true),
      right: v.getFloat32(at + 12, true),
    });
  }
  return { playing: (bytes[1] & 1) !== 0, recording: (bytes[1] & 2) !== 0, beats: v.getFloat64(8, true), meters };
}
