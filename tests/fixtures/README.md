# Test fixtures

`stereo_sine_44k1.flac` — 0.2 s, 44.1 kHz, stereo, 16-bit FLAC (13 KB).
Left channel: 440 Hz sine, right channel: 880 Hz sine, both peaking at 0.5.
Generated once with ffmpeg (not needed at test time):

```
ffmpeg -f lavfi -i "sine=frequency=440:sample_rate=44100:duration=0.2" \
       -f lavfi -i "sine=frequency=880:sample_rate=44100:duration=0.2" \
       -filter_complex "[0:a][1:a]join=inputs=2:channel_layout=stereo,volume=4[a]" \
       -map "[a]" -sample_fmt s16 -c:a flac -compression_level 8 -bitexact stereo_sine_44k1.flac
```

WAV fixtures are written at test time with `superb::primitives::io::wav::write`.

`vst3-test-plugin/` — a VST3 effect written for Superb's tests (stereo gain,
one parameter whose plain value is twice its normalised one, 32 frames of
reported latency, 12 bytes of state, a separate controller class), using
the `vst3` crate. It is a crate of its own (its own `[workspace]` and
`Cargo.lock`). The `vst3`-feature tests build it with
`cargo build --manifest-path tests/fixtures/vst3-test-plugin/Cargo.toml`
into `target/vst3-test-plugin` and lay it out as a `.vst3` bundle there
(`src/primitives/plugins/vst3/test_bundle.rs`); nothing is downloaded
beyond the crate itself.
