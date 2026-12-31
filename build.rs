fn main() {
    let display_version = "2.7.1";
    println!("cargo:rustc-env=SIONI_DISPLAY_VERSION={display_version}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/app.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_pdf_assets();
        let manifest = "assets/webview2-standalone.ini";
        println!("cargo:rerun-if-changed={manifest}");
        let standalone = std::fs::read_to_string(manifest).expect("WebView2 x64 manifest");
        for (key, name) in [("url=", "URL"), ("sha256=", "SHA256"), ("size=", "SIZE")] {
            let value = standalone.lines().find_map(|line| line.strip_prefix(key))
                .expect("Complete WebView2 x64 manifest");
            println!("cargo:rustc-env=SIONI_WEBVIEW_FULL_{name}={value}");
        }
        println!("cargo:rerun-if-changed=src/smime_win.c");
        cc::Build::new().file("src/smime_win.c").warnings(false).compile("sioni_smime");
        println!("cargo:rustc-link-lib=crypt32");
        println!("cargo:rustc-link-lib=cryptui");
        winresource::WindowsResource::new()
            .set_icon("assets/app.ico")
            .set("ProductName", "Sioni Mail Studio")
            .set("ProductVersion", display_version)
            .set("FileVersion", display_version)
            .compile()
            .expect("Windows-Programmressourcen");
    }
}

fn embed_pdf_assets() {
    use std::{env, fs, path::PathBuf};
    let root = PathBuf::from("ui/pdfjs");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut pending = vec![root.clone()];
    let mut arms = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).expect("PDF-Ressourcen") {
            let path = entry.expect("PDF-Datei").path();
            if path.is_dir() { pending.push(path); continue; }
            let mime = match path.extension().and_then(|ext|ext.to_str()) {
                Some("js"|"mjs") => "text/javascript; charset=utf-8",
                Some("wasm") => "application/wasm",
                Some("bcmap"|"icc"|"pfb"|"ttf") => "application/octet-stream",
                _ => continue,
            };
            let rel = path.strip_prefix(&root).unwrap().to_str().unwrap().replace('\\',"/");
            arms.push(format!(r#" "/pdfjs/{rel}" => Some(("{mime}",include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"),"/ui/pdfjs/{rel}")))), "#));
        }
    }
    arms.sort();
    let code = format!("fn pdf_asset(path: &str) -> Option<(&'static str,&'static [u8])> {{match path {{ {} _ => None }} }}", arms.join("\n"));
    fs::write(PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("pdf_assets.rs"),code).unwrap();
}
