use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=assets/layers.ico");
    println!("cargo:rerun-if-changed=assets/app.rc");
    println!("cargo:rerun-if-changed=Cargo.toml");
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    let sdk = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
    let rc = fs::read_dir(sdk)
        .into_iter()
        .flatten()
        .flatten()
        .map(|x| x.path().join("x64/rc.exe"))
        .filter(|x| x.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into());
    // Version resource follows Cargo.toml automatically: app.rc is a
    // template, so FileVersion can never drift from the package again
    // (it sat at 0.4.8 through v0.4.12).
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let file_version = format!("{},{},{},0", parts.next().unwrap_or(0),
        parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = root.join("assets/layers.ico");
    let template = fs::read_to_string(root.join("assets/app.rc")).unwrap();
    let generated = template
        .replace("__FILEVERSION__", &file_version)
        .replace("__VERSION__", &version)
        .replace("assets/layers.ico",
                 &icon.to_string_lossy().replace('\\', "\\\\"));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc_file = out_dir.join("app_gen.rc");
    fs::write(&rc_file, generated).unwrap();
    let out = out_dir.join("app.res");
    assert!(Command::new(rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg(&rc_file)
        .status()
        .expect("Windows SDK resource compiler required")
        .success());
    println!("cargo:rustc-link-arg-bin=CopyEverything={}", out.display());
}
