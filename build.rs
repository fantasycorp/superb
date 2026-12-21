//! With feature `ui`: compiles the small C++ shim over Hermes's JSI
//! (src/ui/hermes/shim.cpp) and links libhermesvm and libjsi from a Hermes
//! build. By default HERMES_SRC is `~/.superb/hermes/src` and HERMES_BUILD is
//! `~/.superb/hermes/build`, which `superb setup` fills with a pinned
//! Hermes revision. Setting either environment variable overrides it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    #[cfg(feature = "ui")]
    hermes();
}

#[cfg(feature = "ui")]
fn hermes() {
    println!("cargo:rerun-if-env-changed=HERMES_SRC");
    println!("cargo:rerun-if-env-changed=HERMES_BUILD");
    println!("cargo:rerun-if-changed=src/ui/hermes/shim.cpp");
    let home = std::env::var("HOME").unwrap_or_default();
    let src = std::env::var("HERMES_SRC").unwrap_or_else(|_| format!("{home}/.superb/hermes/src"));
    let build =
        std::env::var("HERMES_BUILD").unwrap_or_else(|_| format!("{home}/.superb/hermes/build"));
    if !std::path::Path::new(&build).join("lib").is_dir() {
        panic!(
            "feature ui: no Hermes build at {build}. Run `superb setup` (cargo install superb-cli), or point HERMES_SRC and HERMES_BUILD at a Hermes checkout and its CMake build tree"
        );
    }
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .file("src/ui/hermes/shim.cpp")
        .include(format!("{src}/API"))
        .include(format!("{src}/API/jsi"))
        .include(format!("{src}/public"))
        .include(format!("{build}/public"))
        .warnings(false)
        .compile("superb_hermes_shim");
    for dir in ["lib", "jsi"] {
        println!("cargo:rustc-link-search=native={build}/{dir}");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{build}/{dir}");
    }
    // For tests that compile JavaScript with this build's hermesc.
    println!("cargo:rustc-env=SUPERB_HERMES_BUILD={build}");
    println!("cargo:rustc-link-lib=dylib=hermesvm");
    println!("cargo:rustc-link-lib=dylib=jsi");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=dylib=c++");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
    }
}
