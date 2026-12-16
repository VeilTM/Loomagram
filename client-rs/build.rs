// Вшивает приглашение и адрес сервера (build/client.json, он в .gitignore) в программу.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-env-changed=LOOMAGRAM_CLIENT_CONFIG");
    let source = env::var("LOOMAGRAM_CLIENT_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("../build/client.json"));
    println!("cargo:rerun-if-changed={}", source.display());
    let text = fs::read_to_string(&source).unwrap_or_else(|_| "{}".to_string());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("client.json");
    fs::write(out, text).unwrap();
    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winres::WindowsResource::new();
        res.set_icon("icon.ico");
        res.set("ProductName", "Loomagram");
        res.set("FileDescription", "Loomagram");
        if let Err(e) = res.compile() {
            println!("cargo:warning=значок не встроен: {e}");
        }
    }
}
