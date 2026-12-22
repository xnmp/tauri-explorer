fn main() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=upstream");
    let mut native = cmake::Config::new("native");
    native
        .profile("Release")
        .define("CMAKE_POSITION_INDEPENDENT_CODE", "ON");
    // CMake picks the DLL runtime on MSVC whatever Rust links, and the two do
    // not link together.
    let features = std::env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    if features.split(',').any(|feature| feature == "crt-static") {
        native.define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreaded");
    }
    let output = native.build();
    println!("cargo:rustc-link-search=native={}/lib", output.display());
    println!("cargo:rustc-link-lib=static=explorer_avif_bridge");
    println!("cargo:rustc-link-lib=static=avif");
    if std::env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("unix") {
        println!("cargo:rustc-link-lib=m");
        println!("cargo:rustc-link-lib=pthread");
    }
}
