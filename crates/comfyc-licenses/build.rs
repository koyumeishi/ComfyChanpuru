fn main() {
    // `TARGET` is only set by Cargo for build scripts; re-export it so the
    // binary can default `--target` to the triple it was built for.
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=COMFYC_BUILD_TARGET={target}");
    println!("cargo:rerun-if-changed=build.rs");
}
