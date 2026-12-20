//! `cargo-superb`: the same program as `superb`, which Cargo runs as
//! `cargo superb`.

fn main() -> std::process::ExitCode {
    superb_cli::main(superb_cli::Invoked::Cargo)
}
