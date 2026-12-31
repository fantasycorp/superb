import { describe, expect, test } from "bun:test";
import { ClipDrag, LANES, beatAt, clips, grid, hit, rows, size, xOf } from "../src/daw/geometry";
import { snapshot } from "./fixture";

// The same numbers as superb::state::geometry's tests and docs (28 px a
// beat, 58 px rows, 170 px headers, 22 px ruler); the Rust test
// tests/react_bundle.rs also checks the rendered clips against the Rust
// Arrangement on a real session.
describe("geometry", () => {
  const s = snapshot();

  test("beats to pixels and back", () => {
    expect(xOf(LANES, 4)).toBe(282);
    expect(beatAt(LANES, 282)).toBe(4);
    expect(beatAt(LANES, 10)).toBe(0);
    expect(size(LANES, s)).toEqual([170 + 64 * 28, 22 + 2 * 58]);
    expect(size(LANES, { ...s, clips: [{ ...s.clips[1], end: 60 }] })[0]).toBe(170 + 76 * 28);
  });

  test("rows, clips and their notes", () => {
    const r = rows(LANES, s);
    expect(r.map((r) => r.header)).toEqual([
      { x: 0, y: 22, w: 170, h: 57 },
      { x: 0, y: 80, w: 170, h: 57 },
    ]);
    const c = clips(LANES, s);
    expect(c.map((c) => c.rect)).toEqual([
      { x: 170, y: 25, w: 112, h: 51 },
      { x: 170 + 8 * 28, y: 83, w: 8 * 28, h: 51 },
    ]);
    // Notes: the lowest at the bottom, a 12-semitone span at least.
    expect(c[0].notes[0]).toEqual({ x: 170, y: 25 + 51 - 4 - 1.5, w: 13, h: 3 });
    expect(c[0].notes[1].y).toBe(25 + 16 - 1.5);
  });

  test("a line a beat, bar numbers every four", () => {
    const g = grid(LANES, s);
    expect(g.length).toBe(64);
    expect(g.slice(0, 5).map((l) => l.bar)).toEqual([1, null, null, null, 2]);
  });

  test("what a point hits", () => {
    expect(hit(LANES, s, { x: xOf(LANES, 4), y: 10 })).toEqual({ kind: "ruler", beat: 4 });
    expect(hit(LANES, s, { x: 50, y: 10 })).toEqual({ kind: "nothing" });
    expect(hit(LANES, s, { x: 50, y: 30 })).toEqual({ kind: "header", track: 2 });
    expect(hit(LANES, s, { x: 200, y: 40 })).toEqual({ kind: "clip", clip: 10, track: 2 });
    expect(hit(LANES, s, { x: xOf(LANES, 6), y: 40 })).toEqual({ kind: "lane", track: 2, beat: 6 });
    expect(hit(LANES, s, { x: 300, y: 500 })).toEqual({ kind: "nothing" });
  });

  test("a clip drag snaps to beats, follows rows and is one MoveClip", () => {
    const d = new ClipDrag();
    expect(d.begin(LANES, s, { x: xOf(LANES, 7), y: 40 })).toBe(false);
    // Grab the Bass clip one beat in, drop it 5.4 beats right on Keys.
    expect(d.begin(LANES, s, { x: xOf(LANES, 1), y: 40 })).toBe(true);
    d.update(LANES, s, { x: xOf(LANES, 6.4), y: 100 });
    expect(d.preview()).toEqual({ clip: 10, rect: { x: xOf(LANES, 5), y: 83, w: 112, h: 51 } });
    d.update(LANES, s, { x: xOf(LANES, 6.4), y: 100 }, true);
    expect(d.preview()?.rect.x).toBeCloseTo(xOf(LANES, 5.4));
    d.update(LANES, s, { x: xOf(LANES, 6.4), y: 100 });
    expect(d.finish()).toEqual({ type: "moveClip", clip: 10, track: 5, beat: 5 });
    expect(d.preview()).toBeNull();
    // Dropped where it was: nothing to do. Dragged left of zero: beat 0.
    d.begin(LANES, s, { x: xOf(LANES, 1), y: 40 });
    expect(d.finish()).toBeNull();
    d.begin(LANES, s, { x: xOf(LANES, 9), y: 100 });
    d.update(LANES, s, { x: 0, y: 100 });
    expect(d.finish()).toEqual({ type: "moveClip", clip: 11, track: 5, beat: 0 });
  });
});
