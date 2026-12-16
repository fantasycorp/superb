//! Opens the demo tree in a baseview window: `cargo run -p superb-native-ui
//! --features window --example window [-- parented] [seconds]`. With
//! `parented` the screen is a child view inside a host window, like a
//! plugin editor in a DAW. Closes itself after `seconds` when given.

use std::time::Duration;
use superb_native_ui::{demo_ops, window, Screen};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parented = args.iter().any(|a| a == "parented");
    let close = args
        .iter()
        .find_map(|a| a.parse::<f64>().ok())
        .map(Duration::from_secs_f64);
    let mut screen = Screen::default();
    screen.commit(&demo_ops())?;
    if parented {
        window::parented("Superb host (parented editor)", 480.0, 220.0, screen, close)
    } else {
        window::standalone("Superb native UI", 480.0, 220.0, screen, close)
    }
}
