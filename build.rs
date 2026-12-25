use std::{env, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for path in ["app.rc", "sun.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed=assets/{path}");
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("app.res");
    let status = Command::new("rc.exe")
        .current_dir("assets")
        .arg("/nologo")
        .arg("/fo")
        .arg(&output)
        .arg("app.rc")
        .status()
        .expect("rc.exe requires an x64 Visual Studio Developer Command Prompt");
    assert!(status.success(), "could not compile Windows resources");
    println!(
        "cargo:rustc-link-arg-bin=TrayBrightness={}",
        output.display()
    );
    println!("cargo:rustc-link-arg-bin=TrayBrightness=/MANIFEST:NO");
}
