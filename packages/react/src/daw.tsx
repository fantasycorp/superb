// DAW components over the session hooks: a transport, track headers and
// a track list with live meters, mixer strips, and the arrangement
// (ruler, lanes, clips with their notes, the playhead; click the ruler to
// seek, drag a clip to move it). Meters and the playhead are native nodes
// drawn by Rust from the bridge's high-rate frame, with no React render.
// Every component reads the active shadcn-extended Theme and accepts
// Tailwind className and style overrides.

import { createElement, useRef, useState, type ReactNode } from "react";
import { Fader, Knob, Pressable, ScrollView, Text, View, sendCommand } from "./components";
import { ClipDrag, LANES, clips as clipViews, grid, hit, rows, size, type Lanes, type Rect } from "./geometry";
import type { Edge, StyleProp, UiEvent } from "./host";
import { useSelection, useSnapshot, useTrack, useTracks, useTransport, type Track } from "./session";
import { cn, cva, tw, useTailwindTheme, withAlpha } from "./tailwind";
import { themes } from "./theme";

/** The default palette for tracks without a colour of their own. */
export const PALETTE = themes.dark.tracks;

/** A track's colour as CSS, using the given palette (default: dark theme). */
export const colourOf = (t: { colour: number | null; index: number }, palette: readonly string[] = PALETTE) =>
  t.colour === null ? palette[t.index % palette.length] : "#" + t.colour.toString(16).padStart(6, "0");

/** A local value that follows a drag before the session answers. */
export function useDrag(value: number, g: { begin(): void; set(v: number): void; end(): void }) {
  const [drag, setDrag] = useState<number | null>(null);
  return {
    value: drag ?? value,
    onBegin: () => {
      setDrag(value);
      g.begin();
    },
    onChange: (v: number) => {
      setDrag(v);
      g.set(v);
    },
    onEnd: () => {
      setDrag(null);
      g.end();
    },
  };
}

/** Headless tempo drag: 0.5 BPM per point vertically (0.1 with Shift),
 * one undo step per drag. */
export function useTempoDrag() {
  const t = useTransport();
  const start = useRef<{ y: number; bpm: number } | null>(null);
  const [drag, setDrag] = useState<number | null>(null);
  return {
    bpm: drag ?? t.tempo,
    dragging: drag !== null,
    handlers: {
      onPointerDown: (e: UiEvent) => {
        start.current = { y: e.y, bpm: t.tempo };
        setDrag(t.tempo);
        t.setTempo.begin();
      },
      onPointerMove: (e: UiEvent) => {
        if (!start.current) return;
        const per = e.mods.shift ? 0.1 : 0.5;
        const v = Math.round((start.current.bpm + (start.current.y - e.y) * per) * 10) / 10;
        const next = Math.min(300, Math.max(20, v));
        setDrag(next);
        t.setTempo.set(next);
      },
      onPointerUp: () => {
        if (!start.current) return;
        start.current = null;
        setDrag(null);
        t.setTempo.end();
      },
    },
  };
}

/** Headless arrangement interaction: press ruler to seek, press header/lane
 * to select, drag a clip (snapped to beats, Alt for free) to send MoveClip
 * on release. */
export function useClipDrag(lanes: Lanes = LANES) {
  const snap = useSnapshot();
  const { select } = useSelection();
  const drag = useRef(new ClipDrag());
  const [preview, setPreview] = useState<{ clip: number; rect: Rect } | null>(null);
  const at = (e: UiEvent) => ({ x: e.locationX, y: e.locationY });
  return {
    preview,
    handlers: {
      onPointerDown: (e: UiEvent) => {
        if (!snap || e.button !== 0) return;
        const p = at(e);
        const h = hit(lanes, snap, p);
        if (h.kind === "ruler") sendCommand({ type: "seek", beat: Math.round(h.beat) });
        else if (h.kind === "clip" && drag.current.begin(lanes, snap, p)) {
          select(h.track, h.clip);
          setPreview(drag.current.preview());
        } else if (h.kind === "lane" || h.kind === "header") select(h.track);
      },
      onPointerMove: (e: UiEvent) => {
        if (!snap || !drag.current.preview()) return;
        drag.current.update(lanes, snap, at(e), e.mods.alt);
        setPreview(drag.current.preview());
      },
      onPointerUp: () => {
        const move = drag.current.finish();
        setPreview(null);
        if (move) sendCommand(move);
      },
    },
  };
}

export type MeterProps = { className?: string; style?: StyleProp } & (
  | {
      /** The track to show. Leave it out in a plugin editor: the meter
       * shows the plugin's output. */
      track?: number;
      colors?: [string, string, string];
      meter?: undefined;
    }
  | {
      /** One of the plugin's own meters, from `meters` in `params.gen.ts`. */
      meter: { readonly index: number };
      /** The value where the bar is empty (0 by default). */
      min?: number;
      /** The value where it is full. */
      max: number;
      /** The edge it fills from: by default the bottom, or the left when it
       * is wider than tall. A gain-reduction meter hangs from the top. */
      from?: Edge;
      /** The bar's colour: the theme's `meterMid` by default. */
      color?: string;
    }
);

/** A track's level, left and right, drawn by Rust from the high-rate frame
 * (-60 to +6 dB, falling at 24 dB a second). Vertical when taller than wide.
 * Band colours come from the active theme unless overridden by `colors`.
 *
 * In a plugin editor, `meter` shows one of the plugin's own meters instead,
 * as one bar from `min` to `max`: a compressor's gain reduction is
 * `<Meter meter={meters.reduction} max={20} from="top" />`. */
export function Meter({ className, style, ...p }: MeterProps) {
  const theme = useTailwindTheme();
  if (p.meter) {
    return createElement("meter", {
      meter: p.meter.index,
      range: [p.min ?? 0, p.max],
      from: p.from,
      fill: p.color ?? theme.meterMid,
      style: [
        { width: 8, height: 100, backgroundColor: theme.meterBackground, borderRadius: Math.max(0, theme.radius - 2) },
        className ? tw(className, theme) : undefined,
        style,
      ],
    });
  }
  const { track = 0, colors } = p;
  return createElement("meter", {
    track,
    meterColors: colors ?? [theme.meterLow, theme.meterMid, theme.meterHigh],
    style: [
      { width: 8, height: 100, backgroundColor: theme.meterBackground, borderRadius: Math.max(0, theme.radius - 2) },
      className ? tw(className, theme) : undefined,
      style,
    ],
  });
}

/** The playhead as a line, drawn by Rust from the high-rate frame:
 * `pxPerBeat` × (playhead − `beat0`) from the left of its box. */
export function Playhead({ beat0 = 0, pxPerBeat, className, style }: { beat0?: number; pxPerBeat: number; className?: string; style?: StyleProp }) {
  const theme = useTailwindTheme();
  return createElement("playhead", {
    beat0,
    pxPerBeat,
    pointerEvents: "none",
    style: [{ color: theme.playhead }, className ? tw(className, theme) : undefined, style],
  });
}

/** A small toggle: lit in its colour when on. */
export function Toggle({
  label,
  on,
  colour,
  onPress,
  size = 24,
  className,
  style,
}: {
  label: string;
  on: boolean;
  colour?: string;
  onPress: () => void;
  size?: number;
  className?: string;
  style?: StyleProp;
}) {
  const theme = useTailwindTheme();
  const lit = colour ?? theme.primary;
  return (
    <Pressable
      onPress={onPress}
      className={cn(
        "items-center justify-center rounded-sm border border-border",
        !on && "bg-secondary hover:bg-accent active:bg-accent",
        className,
      )}
      style={[{ width: size, height: size, ...(on ? { backgroundColor: lit } : {}) }, style]}
    >
      <Text className="font-mono text-[11px] font-bold" style={{ color: on ? theme.primaryForeground : theme.secondaryForeground }}>
        {label}
      </Text>
    </Pressable>
  );
}

export type ButtonVariant = "default" | "secondary" | "outline" | "ghost" | "destructive";

const buttonVariants = cva("px-2.5 h-7 rounded items-center justify-center border", {
  variants: {
    variant: {
      default: "bg-primary border-border hover:bg-primary/85 active:bg-primary/75",
      secondary: "bg-secondary border-border hover:bg-accent active:bg-accent",
      outline: "bg-card border-border hover:bg-muted active:bg-accent",
      ghost: "bg-transparent border-transparent hover:bg-accent active:bg-accent",
      destructive: "bg-destructive border-border hover:bg-destructive/85 active:bg-destructive/75",
    },
  },
  defaultVariants: { variant: "secondary" },
});

/** A shadcn-style text button. */
export function Button({
  label,
  onPress,
  on = false,
  colour,
  variant,
  width,
  className,
  style,
}: {
  label: string;
  onPress: () => void;
  on?: boolean;
  colour?: string;
  variant?: ButtonVariant;
  width?: number;
  className?: string;
  style?: StyleProp;
}) {
  const theme = useTailwindTheme();
  const resolved: ButtonVariant = variant ?? (on ? "default" : "secondary");
  const fg =
    on || resolved === "default"
      ? theme.primaryForeground
      : resolved === "destructive"
        ? theme.destructiveForeground
        : theme.foreground;
  return (
    <Pressable
      onPress={onPress}
      className={buttonVariants({ variant: resolved, className })}
      style={[width ? { width } : undefined, on && colour ? { backgroundColor: colour } : undefined, style]}
    >
      <Text className="font-mono text-xs font-semibold" style={{ color: fg }}>
        {label}
      </Text>
    </Pressable>
  );
}

export const Mute = ({ track, className }: { track: Track; className?: string }) => {
  const theme = useTailwindTheme();
  return <Toggle label="M" on={track.mute} colour={theme.meterMid} onPress={() => track.setMute(!track.mute)} className={className} />;
};
export const Solo = ({ track, className }: { track: Track; className?: string }) => {
  const theme = useTailwindTheme();
  return <Toggle label="S" on={track.solo} colour={theme.ring} onPress={() => track.setSolo(!track.solo)} className={className} />;
};
export const Arm = ({ track, className }: { track: Track; className?: string }) => {
  const theme = useTailwindTheme();
  return <Toggle label="●" on={track.arm} colour={theme.destructive} onPress={() => track.setArm(!track.arm)} className={className} />;
};

/** Play / Pause. */
export function Play({ className }: { className?: string }) {
  const t = useTransport();
  const theme = useTailwindTheme();
  return (
    <Button
      label={t.playing ? "Pause" : "Play"}
      on
      colour={t.playing ? theme.playhead : theme.primary}
      width={64}
      onPress={t.playing ? t.pause : t.play}
      className={className}
    />
  );
}

/** Stop (a second stop rewinds). */
export const Stop = ({ className }: { className?: string }) => <Button label="Stop" onPress={useTransport().stop} className={className} />;

/** Record. */
export function Record({ className }: { className?: string }) {
  const t = useTransport();
  const theme = useTailwindTheme();
  return <Button label="Rec" on={t.recording} colour={theme.destructive} onPress={t.record} className={className} />;
}

/** Loop on and off. */
export function Loop({ className }: { className?: string }) {
  const t = useTransport();
  const theme = useTailwindTheme();
  return <Button label="Loop" on={t.looping} colour={theme.ring} onPress={() => t.setLoop(!t.looping)} className={className} />;
}

/** The tempo: drag up or down (2 px a BPM; Shift for tenths), one undo
 * step per drag. */
export function Tempo({ className, style }: { className?: string; style?: StyleProp }) {
  const { bpm, handlers } = useTempoDrag();
  return (
    <View
      focusable
      className={cn("px-2 h-7 rounded bg-secondary border border-border justify-center", className)}
      style={style}
      {...handlers}
    >
      <Text className="font-mono text-xs text-foreground">{bpm.toFixed(1) + " BPM"}</Text>
    </View>
  );
}

/** The position (bars.beats.ticks) and the meter. */
export function Clock({ className, style }: { className?: string; style?: StyleProp }) {
  const t = useTransport();
  return (
    <Text className={cn("font-mono text-[13px] text-foreground w-[92px]", className)} style={style}>
      {t.position + "   " + t.meter[0] + "/" + t.meter[1]}
    </Text>
  );
}

/** A transport bar: play, stop, loop, tempo, clock, undo and redo (and
 * record when asked). */
export function Transport({
  record = false,
  children,
  className,
  style,
}: {
  record?: boolean;
  children?: ReactNode;
  className?: string;
  style?: StyleProp;
}) {
  const t = useTransport();
  return (
    <View className={cn("flex-row gap-2 p-2 rounded-md bg-card border border-border items-center", className)} style={style}>
      <Play />
      <Stop />
      {record ? <Record /> : null}
      <Loop />
      <Tempo />
      <Clock />
      <Button label="Undo" onPress={t.undo} />
      <Button label="Redo" onPress={t.redo} />
      {children}
    </View>
  );
}

/** A track's header: colour, name, mute, solo (arm when asked) and a
 * horizontal meter. Pressing it selects the track. */
export function TrackHeader({
  id,
  arm = false,
  className,
  style,
}: {
  id: number;
  arm?: boolean;
  className?: string;
  style?: StyleProp;
}) {
  const t = useTrack(id);
  const theme = useTailwindTheme();
  const { track, select } = useSelection();
  if (!t) return null;
  const selected = track === id;
  return (
    <View
      className={cn("flex-row gap-1.5 p-1.5 items-center rounded", selected ? "bg-muted" : "bg-card", className)}
      style={style}
      onPointerDown={() => select(id)}
    >
      <View className="w-1 self-stretch rounded-sm" style={{ backgroundColor: colourOf(t, theme.tracks) }} />
      <View className="flex-1 gap-1">
        <View className="flex-row gap-1 items-center">
          <Text className="text-[13px] font-medium text-foreground flex-1">{t.name}</Text>
          <Mute track={t} />
          <Solo track={t} />
          {arm ? <Arm track={t} /> : null}
        </View>
        <Meter track={id} className="w-full h-1.5 rounded-none" />
      </View>
    </View>
  );
}

/** Every track's header in a column, with live meters. */
export function TrackList({ arm, className, style }: { arm?: boolean; className?: string; style?: StyleProp }) {
  const tracks = useTracks();
  return (
    <View className={cn("gap-1", className)} style={style}>
      {tracks.map((t) => (
        <TrackHeader key={t.id} id={t.id} arm={arm} />
      ))}
    </View>
  );
}

/** A mixer channel: name, meter and vertical volume fader side by side,
 * the dB value, a pan knob, mute and solo (arm when asked). Each drag is
 * one undo step. Pressing the name selects the track. */
export function MixerStrip({
  id,
  arm = false,
  height = 120,
  className,
  style,
}: {
  id: number;
  arm?: boolean;
  height?: number;
  className?: string;
  style?: StyleProp;
}) {
  const t = useTrack(id);
  const theme = useTailwindTheme();
  const { track, select } = useSelection();
  const none = { begin() {}, set() {}, end() {} };
  const volume = useDrag(t?.volumeDb ?? 0, t?.setVolume ?? none);
  const pan = useDrag(t?.pan ?? 0, t?.setPan ?? none);
  if (!t) return null;
  const c = colourOf(t, theme.tracks);
  const selected = track === id;
  return (
    <View
      className={cn(
        "w-[86px] p-1.5 gap-1.5 items-center rounded border",
        selected ? "bg-muted border-2" : "bg-card border-border",
        className,
      )}
      style={[selected ? { borderColor: c } : undefined, style]}
    >
      <View className="self-stretch h-[3px] rounded-sm" style={{ backgroundColor: c }} />
      <Text className="text-xs font-semibold text-foreground" onPointerDown={() => select(id)}>
        {t.name}
      </Text>
      <Knob min={-1} max={1} size={30} color={theme.primary} {...pan} />
      <Text className="font-mono text-[10px] text-muted-foreground">
        {pan.value === 0 ? "C" : pan.value < 0 ? "L" + Math.round(-pan.value * 100) : "R" + Math.round(pan.value * 100)}
      </Text>
      <View className="flex-row gap-1.5" style={{ height }}>
        <Fader vertical min={-60} max={6} step={0.5} fillColor={t.mute ? theme.mutedForeground : c} style={{ width: 18, height }} {...volume} />
        <Meter track={id} style={{ height }} />
      </View>
      <Text className="font-mono text-[11px] text-foreground">{volume.value.toFixed(1) + " dB"}</Text>
      <View className="flex-row gap-1">
        <Mute track={t} />
        <Solo track={t} />
        {arm ? <Arm track={t} /> : null}
      </View>
    </View>
  );
}

/** A strip per track, in a row. */
export function Mixer({ arm, height, className, style }: { arm?: boolean; height?: number; className?: string; style?: StyleProp }) {
  const tracks = useTracks();
  return (
    <View className={cn("flex-row gap-1.5", className)} style={style}>
      {tracks.map((t) => (
        <MixerStrip key={t.id} id={t.id} arm={arm} height={height} />
      ))}
    </View>
  );
}

const box = (r: Rect) => ({ position: "absolute" as const, left: r.x, top: r.y, width: r.w, height: r.h });

/** A clip where it is drawn: its name and its notes. */
export function Clip({
  rect,
  notes,
  name,
  colour,
  mute,
  selected,
  ghost,
  className,
}: {
  rect: Rect;
  notes: Rect[];
  name: string;
  colour: string;
  mute?: boolean;
  selected?: boolean;
  ghost?: boolean;
  className?: string;
}) {
  const theme = useTailwindTheme();
  return (
    <View
      pointerEvents="none"
      className={cn("rounded-sm overflow-hidden", className)}
      style={{
        ...box(rect),
        backgroundColor: mute ? theme.muted : withAlpha(colour, 0.38),
        borderWidth: selected ? 2 : 1,
        borderColor: selected ? theme.foreground : colour,
        opacity: ghost ? 0.45 : 1,
      }}
    >
      <Text className="font-mono text-[10px] font-semibold text-foreground ml-1 mt-[1px]">{name}</Text>
      {notes.map((n, i) => (
        <View
          key={i}
          className="rounded-none"
          style={{ ...box({ ...n, x: n.x - rect.x, y: n.y - rect.y }), backgroundColor: theme.foreground }}
        />
      ))}
    </View>
  );
}

/** The ruler: a line a beat, bar numbers. */
export function Ruler({ lanes = LANES, className }: { lanes?: Lanes; className?: string }) {
  const snap = useSnapshot();
  if (!snap) return null;
  const [w] = size(lanes, snap);
  return (
    <View
      pointerEvents="none"
      className={cn("bg-muted border-b border-border", className)}
      style={box({ x: lanes.headerWidth, y: 0, w: w - lanes.headerWidth, h: lanes.rulerHeight })}
    >
      {grid(lanes, snap)
        .filter((g) => g.bar !== null)
        .map((g) => (
          <Text
            key={g.beat}
            className="font-mono text-[10px] text-muted-foreground"
            style={{ position: "absolute", left: g.x - lanes.headerWidth + 3, top: 3 }}
          >
            {String(g.bar)}
          </Text>
        ))}
    </View>
  );
}

/** The arrangement: track headers, the ruler, a lane per track with its
 * clips, and the playhead, scrolling with the wheel both ways. Press the
 * ruler to move the playhead to the nearest beat; drag a clip to move it
 * (snapped to beats, Alt for free), across tracks too: one MoveClip, one
 * undo step. Pressing a header, lane or clip selects its track. */
export function Arrangement({ lanes = LANES, className, style }: { lanes?: Lanes; className?: string; style?: StyleProp }) {
  const snap = useSnapshot();
  const theme = useTailwindTheme();
  const { clip: selectedClip } = useSelection();
  const { preview, handlers } = useClipDrag(lanes);
  if (!snap) return null;
  const [w, h] = size(lanes, snap);
  return (
    <ScrollView className={cn("bg-card border border-border rounded-md", className)} style={style}>
      <View style={{ width: w, height: h }} {...handlers}>
        <Ruler lanes={lanes} />
        <View pointerEvents="none" style={box({ x: 0, y: 0, w, h })}>
          {rows(lanes, snap).map((r, i) => (
            <View
              key={r.track.id}
              className={cn(i % 2 ? "bg-muted/45" : "bg-card", "border-b border-border/25")}
              style={box(r.lane)}
            />
          ))}
          {grid(lanes, snap).map((g) => (
            <View
              key={g.beat}
              style={{
                ...box({ x: g.x, y: g.bar !== null ? 0 : lanes.rulerHeight, w: 1, h }),
                backgroundColor: withAlpha(theme.border, g.bar !== null ? 0.55 : 0.22),
              }}
            />
          ))}
        </View>
        <View style={box({ x: 0, y: 0, w, h })}>
          {clipViews(lanes, snap).map((c) => (
            <Clip
              key={c.clip.id}
              rect={c.rect}
              notes={c.notes}
              name={c.clip.name}
              colour={colourOf(c.track, theme.tracks)}
              mute={c.clip.mute}
              selected={c.clip.id === selectedClip}
              ghost={preview?.clip === c.clip.id}
            />
          ))}
          {preview ? (
            <View
              pointerEvents="none"
              className="rounded-sm border-2"
              style={{ ...box(preview.rect), borderColor: theme.foreground }}
            />
          ) : null}
        </View>
        <Playhead pxPerBeat={lanes.pxPerBeat} style={box({ x: lanes.headerWidth, y: 0, w: w - lanes.headerWidth, h })} />
        {rows(lanes, snap).map((r) => (
          <TrackHeader
            key={r.track.id}
            id={r.track.id}
            className="rounded-none border-r border-b border-border"
            style={box(r.header)}
          />
        ))}
      </View>
    </ScrollView>
  );
}
