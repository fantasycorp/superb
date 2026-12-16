//! With feature `hermes`: compiles the small C++ shim over Hermes's JSI
//! (src/hermes/shim.cpp) and links libhermesvm and libjsi from a Hermes
//! build. HERMES_SRC is a facebook/hermes checkout, HERMES_BUILD its CMake
//! build tree (`cmake -G Ninja -DCMAKE_BUILD_TYPE=Release && ninja hermesvm`).

fn main() {
    #[cfg(feature = "hermes")]
    hermes();
}

#[cfg(feature = "hermes")]
fn hermes() {
    println!("cargo:rerun-if-env-changed=HERMES_SRC");
    println!("cargo:rerun-if-env-changed=HERMES_BUILD");
    println!("cargo:rerun-if-changed=src/hermes/shim.cpp");
    let src = std::env::var("HERMES_SRC")
        .expect("feature hermes needs HERMES_SRC (a facebook/hermes checkout)");
    let build = std::env::var("HERMES_BUILD")
        .expect("feature hermes needs HERMES_BUILD (its CMake build tree)");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .file("src/hermes/shim.cpp")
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
    println!("cargo:rustc-link-lib=dylib=hermesvm");
    println!("cargo:rustc-link-lib=dylib=jsi");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-lib=dylib=c++");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
    }
}
