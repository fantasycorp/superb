// Pixel geometry for the arrangement, in TypeScript over a bridge Snapshot:
// the same maths as superb::state::geometry (feature `geometry`) for Rust
// UIs, with the same defaults, so both draw a session the same way.
// Pixels are relative to the arrangement's content (scrolling is the
// renderer's): the left `headerWidth` pixels are track headers, the top
// `rulerHeight` the ruler, and beat 0 is at x = headerWidth.

import type { Command } from "../../generated/Command";
import type { ClipState } from "../../generated/ClipState";
import type { Snapshot } from "../../generated/Snapshot";
import type { TrackState } from "../../generated/TrackState";

export type Lanes = {
  /** Pixels a beat. */
  pxPerBeat: number;
  /** Height of a track's row. */
  rowHeight: number;
  /** Width of the track headers on the left. */
  headerWidth: number;
  /** Height of the ruler on top. */
  rulerHeight: number;
  /** Empty beats shown after the last clip. */
  tailBeats: number;
  /** Beats shown at least. */
  minBeats: number;
};

/** superb::state::geometry::Arrangement::default(). */
export const LANES: Lanes = { pxPerBeat: 28, rowHeight: 58, headerWidth: 170, rulerHeight: 22, tailBeats: 16, minBeats: 64 };

export type Point = { x: number; y: number };
export type Rect = { x: number; y: number; w: number; h: number };
export type Row = { track: TrackState; header: Rect; lane: Rect };
export type ClipView = { clip: ClipState; track: TrackState; rect: Rect; notes: Rect[] };
export type GridLine = { x: number; beat: number; bar: number | null };
export type Hit =
  | { kind: "ruler"; beat: number }
  | { kind: "header"; track: number }
  | { kind: "clip"; clip: number; track: number }
  | { kind: "lane"; track: number; beat: number }
  | { kind: "nothing" };

export const contains = (r: Rect, p: Point) => p.x >= r.x && p.x < r.x + r.w && p.y >= r.y && p.y < r.y + r.h;

/** The x of a beat. */
export const xOf = (l: Lanes, beat: number) => l.headerWidth + beat * l.pxPerBeat;

/** The beat at an x (zero left of the lanes). */
export const beatAt = (l: Lanes, x: number) => Math.max(0, (x - l.headerWidth) / l.pxPerBeat);

/** The last clip's end. */
export const end = (s: Snapshot) => s.clips.reduce((e, c) => Math.max(e, c.end), 0);

/** Beats shown: the last clip's end plus tailBeats, at least minBeats. */
export const beats = (l: Lanes, s: Snapshot) => Math.max(end(s) + l.tailBeats, l.minBeats);

/** The content's width and height. */
export const size = (l: Lanes, s: Snapshot): [number, number] => [
  xOf(l, beats(l, s)),
  l.rulerHeight + Math.max(1, s.tracks.length) * l.rowHeight,
];

const rowTop = (l: Lanes, row: number) => l.rulerHeight + row * l.rowHeight;

const clipRect = (l: Lanes, row: number, start: number, stop: number): Rect => {
  const x = xOf(l, start);
  return { x, y: rowTop(l, row) + 3, w: xOf(l, stop) - x, h: l.rowHeight - 7 };
};

/** A line at every beat; lines that start a bar carry its number. */
export function grid(l: Lanes, s: Snapshot): GridLine[] {
  const perBar = s.transport.meter[0] || 4;
  const n = Math.floor(beats(l, s));
  return Array.from({ length: n }, (_, beat) => ({
    x: xOf(l, beat),
    beat,
    bar: beat % perBar === 0 ? beat / perBar + 1 : null,
  }));
}

/** The rows, top to bottom. */
export function rows(l: Lanes, s: Snapshot): Row[] {
  const [w] = size(l, s);
  return s.tracks.map((track, row) => {
    const top = rowTop(l, row);
    return {
      track,
      header: { x: 0, y: top, w: l.headerWidth, h: l.rowHeight - 1 },
      lane: { x: l.headerWidth, y: top, w: w - l.headerWidth, h: l.rowHeight - 1 },
    };
  });
}

/** Every clip, in row order, with its notes as small bars. */
export function clips(l: Lanes, s: Snapshot): ClipView[] {
  const out: ClipView[] = [];
  s.tracks.forEach((track, row) => {
    for (const clip of s.clips.filter((c) => c.track === track.id)) {
      const rect = clipRect(l, row, clip.start, clip.end);
      let notes: Rect[] = [];
      if (clip.notes.length) {
        const low = Math.min(...clip.notes.map((n) => n.pitch));
        const high = Math.max(...clip.notes.map((n) => n.pitch));
        const span = Math.max(high - low, 12);
        const top = rect.y + 16;
        const bottom = rect.y + rect.h - 4;
        notes = clip.notes.map((n) => {
          const x = xOf(l, clip.start + n.beat);
          const w = Math.max(n.length * l.pxPerBeat - 1, 1);
          const y = bottom - ((n.pitch - low) / span) * (bottom - top);
          return { x, y: y - 1.5, w, h: 3 };
        });
      }
      out.push({ clip, track, rect, notes });
    }
  });
  return out;
}

/** The track whose row is at y. */
export function trackAt(l: Lanes, s: Snapshot, y: number): TrackState | undefined {
  if (y < l.rulerHeight) return undefined;
  return s.tracks[Math.floor((y - l.rulerHeight) / l.rowHeight)];
}

/** What a point is on, top-most first. */
export function hit(l: Lanes, s: Snapshot, at: Point): Hit {
  if (at.x < 0 || at.y < 0) return { kind: "nothing" };
  if (at.y < l.rulerHeight) return at.x >= l.headerWidth ? { kind: "ruler", beat: beatAt(l, at.x) } : { kind: "nothing" };
  const c = clips(l, s)
    .reverse()
    .find((c) => contains(c.rect, at));
  if (c) return { kind: "clip", clip: c.clip.id, track: c.track.id };
  const t = trackAt(l, s, at.y);
  if (!t) return { kind: "nothing" };
  return at.x < l.headerWidth ? { kind: "header", track: t.id } : { kind: "lane", track: t.id, beat: beatAt(l, at.x) };
}

/** Moving a clip with the pointer, as superb::state::geometry::ClipDrag:
 * begin on a press, update as it moves (snapped to whole beats unless
 * free), preview to draw where it would land, finish on release for the
 * MoveClip command (null when it did not move): one undo step. */
export class ClipDrag {
  private g: null | {
    clip: number;
    fromTrack: number;
    fromBeat: number;
    offset: number;
    toTrack: number;
    toBeat: number;
    rect: Rect;
  } = null;

  begin(l: Lanes, s: Snapshot, at: Point): boolean {
    const c = clips(l, s)
      .reverse()
      .find((c) => contains(c.rect, at));
    if (!c) {
      this.g = null;
      return false;
    }
    const fromBeat = beatAt(l, c.rect.x);
    this.g = { clip: c.clip.id, fromTrack: c.track.id, fromBeat, offset: beatAt(l, at.x) - fromBeat, toTrack: c.track.id, toBeat: fromBeat, rect: c.rect };
    return true;
  }

  update(l: Lanes, s: Snapshot, at: Point, free = false): void {
    const g = this.g;
    if (!g) return;
    const raw = Math.max(0, (at.x - l.headerWidth) / l.pxPerBeat - g.offset);
    g.toBeat = free ? raw : Math.round(raw);
    g.toTrack = trackAt(l, s, at.y)?.id ?? g.toTrack;
    const row = Math.max(0, s.tracks.findIndex((t) => t.id === g.toTrack));
    g.rect = { ...clipRect(l, row, g.toBeat, g.toBeat), w: g.rect.w };
  }

  /** The clip being moved and where it would land. */
  preview(): { clip: number; rect: Rect } | null {
    return this.g && { clip: this.g.clip, rect: this.g.rect };
  }

  finish(): Command | null {
    const g = this.g;
    this.g = null;
    if (!g || (g.toBeat === g.fromBeat && g.toTrack === g.fromTrack)) return null;
    return { type: "moveClip", clip: g.clip, track: g.toTrack, beat: g.toBeat };
  }

  cancel(): void {
    this.g = null;
  }
}
