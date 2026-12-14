use std::{env, path::PathBuf, process::Command};
fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("ambient_res.o");
        let ok = Command::new("x86_64-w64-mingw32-windres").args(["ambient.rc", "-O", "coff", "-o"]).arg(&out).status().map(|s| s.success()).unwrap_or(false);
        if ok { println!("cargo:rustc-link-arg-bins={}", out.display()); }
    }
    println!("cargo:rerun-if-changed=ambient.rc");
}
