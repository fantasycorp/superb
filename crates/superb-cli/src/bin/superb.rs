//! `superb`: the Superb command.

fn main() -> std::process::ExitCode {
    superb_cli::main(superb_cli::Invoked::Direct)
}
