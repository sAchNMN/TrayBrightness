use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for path in ["app.rc", "sun.ico", "app.manifest"] {
        println!("cargo:rerun-if-changed=assets/{path}");
    }
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let output = out_dir.join("app.res");
    fs::write(
        out_dir.join("version.h"),
        format!(
            "#define APP_VERSION {},{},{},0\n#define APP_VERSION_TEXT \"{}\"\n",
            env!("CARGO_PKG_VERSION_MAJOR"),
            env!("CARGO_PKG_VERSION_MINOR"),
            env!("CARGO_PKG_VERSION_PATCH"),
            env!("CARGO_PKG_VERSION"),
        ),
    )
    .expect("could not write Windows resource version");
    let status = Command::new("rc.exe")
        .current_dir("assets")
        .arg("/nologo")
        .arg("/i")
        .arg(&out_dir)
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
