//! `superb dev examples/plugins/compressor`: the editor in a window of its
//! own, a test tone running through the compressor behind it, reloading
//! whenever `ui/dist/editor.js` is rebuilt.

fn main() {
    superb::plugin::react::dev::<compressor::BusCompressorPlugin>(compressor::editor);
}
