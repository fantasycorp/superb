//! The whole spike end to end, without a window: a Superb session behind
//! superb::daw::bridge, the React app from packages/react bundled for Hermes
//! (transport, arrangement, mixer, device panels), the reconciler's ops
//! applied to the tree, taffy and parley layout, real pointer events from
//! the screen's hit test, a high-rate frame for the meters and playhead,
//! vello paint, a PNG.
//!
//! cd packages/react && bun run bundle:hermes
//! cargo run --features ui,bridge,devices,geometry \
//!   --example react -- /tmp/superb-react/app.js /tmp/superb-react.png

#[path = "live/mod.rs"]
mod live;

use live::{apply, centre, click, find_text, Live};
use superb::ui::{offscreen, HighRate, Screen};

fn main() -> std::result::Result<(), String> {
    let mut args = std::env::args().skip(1);
    let bundle = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-react/app.js".into());
    let out = args
        .next()
        .unwrap_or_else(|| "/tmp/superb-react.png".into());
    let (w, h, scale) = (1100.0, 720.0, 2.0);

    let t0 = std::time::Instant::now();
    // No audio device: the example stays silent (and the transport does
    // not run, so the playhead and meters below come from a made-up frame).
    let (mut live, first) = Live::new(&bundle, false)?;
    let started = t0.elapsed();
    let mut screen = Screen::default();
    screen.resize(w, h, scale);
    apply(&mut screen, &first)?;

    // Seek by pressing the ruler at bar 3 (beat 8), where the hit test
    // finds the arrangement.
    let ruler = find_text(&screen, "3").ok_or("no bar 3 on the ruler")?;
    let (x, y) = centre(&mut screen, ruler).ok_or("ruler not laid out")?;
    let o = live.events(&click(&mut screen, x, y));
    apply(&mut screen, &o)?;
    println!("ruler press sent {:?}", live.sent.last());

    let snap = live
        .link
        .snapshot(&mut live.set)
        .map_err(|e| e.to_string())?;
    for d in &snap.devices {
        for dev in &d.devices {
            println!(
                "track {} device {:?} (insert {:?}): {} controls: {}",
                d.track,
                dev.name,
                dev.insert,
                dev.controls.len(),
                dev.controls
                    .iter()
                    .map(|c| c.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    // A frame as the audio thread would report it while playing.
    let meters = snap
        .tracks
        .iter()
        .zip([0.7, 0.35, 0.12])
        .map(|(t, p)| (t.id, p, p * 0.8))
        .collect();
    screen.high_rate(
        &HighRate {
            playing: true,
            beats: 8.0,
            meters,
            ..HighRate::default()
        },
        0.016,
    );
    let scene = screen.scene(w, h, scale);
    let (pw, ph) = ((w * scale as f32) as u32, (h * scale as f32) as u32);
    let rgba = offscreen::render(&scene, pw, ph)?;
    offscreen::save_png(out.as_ref(), &rgba, pw, ph)?;
    println!(
        "{out}: {} nodes; bundle and first snapshot in {started:?}",
        screen.tree.len()
    );
    Ok(())
}
