fn main() {
    for path in ["app.rc", "app.manifest", "LayoutFlag.ico"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let version = env!("CARGO_PKG_VERSION");
    let display = version
        .strip_suffix(".0")
        .filter(|_| {
            env!("CARGO_PKG_VERSION_PATCH") == "0" && env!("CARGO_PKG_VERSION_PRE").is_empty()
        })
        .unwrap_or(version);
    let numeric = format!(
        "{}.{}.{}.0",
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH")
    );
    println!("cargo:rustc-env=LAYOUTFLAG_VERSION={display}");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let manifest = include_str!("app.manifest").replace("@NUMERIC@", &numeric);
    std::fs::write(out.join("app.manifest"), manifest).unwrap();
    std::fs::copy("LayoutFlag.ico", out.join("LayoutFlag.ico")).unwrap();
    let edition = match (
        cfg!(feature = "gui"),
        cfg!(feature = "flags"),
        cfg!(feature = "words"),
    ) {
        (true, _, _) => "LayoutFlag",
        (false, true, true) => "LayoutFlag-Full",
        (false, true, false) => "LayoutFlag-Flags",
        (false, false, true) => "LayoutFlag-Words",
        _ => panic!("Select flags or words"),
    };
    println!("cargo:rustc-env=EDITION={edition}");
    let mut rc = include_str!("app.rc")
        .replace("LayoutFlag.exe", &format!("{edition}.exe"))
        .replace("LayoutFlag v", &format!("{edition} v"))
        .replace("@VERSION@", display)
        .replace("@NUMERIC@", &numeric.replace('.', ","))
        .replace(
            "\"app.manifest\"",
            &format!(
                "\"{}/app.manifest\"",
                out.to_string_lossy().replace('\\', "/")
            ),
        );
    if !cfg!(feature = "gui") {
        rc.truncate(rc.find("100 DIALOGEX").unwrap());
    }
    let path = out.join("versioned.rc");
    std::fs::write(&path, rc).unwrap();
    embed_resource::compile(path, embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
