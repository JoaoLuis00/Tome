use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
        } else if path.is_file()
            && let Ok(rel) = path.strip_prefix(root)
        {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            out.push((rel_str, path));
        }
    }
}

fn mime_for_path(path: &str) -> &'static str {
    match path
        .rsplit('.')
        .next()
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("json" | "webmanifest") => "application/json",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let dist_dir = manifest_dir.join("web/dist");
    println!("cargo:rerun-if-changed=web/dist");

    let mut files = Vec::new();
    if dist_dir.is_dir() {
        collect_files(&dist_dir, &dist_dir, &mut files);
        files.sort_by(|a, b| a.0.cmp(&b.0));
    }

    let code = if files.is_empty() {
        String::from(
            "pub(crate) fn get_web_asset(_path: &str) -> Option<(&'static str, &'static [u8])> {\n    None\n}\n",
        )
    } else {
        let mut code = String::from(
            "pub(crate) fn get_web_asset(path: &str) -> Option<(&'static str, &'static [u8])> {\n    match path {\n",
        );
        for (rel, abs) in &files {
            println!("cargo:rerun-if-changed={}", abs.display());
            let mime = mime_for_path(rel);
            let abs_str = abs.to_string_lossy().replace('\\', "/");
            code.push_str(&format!(
                "        {rel:?} => Some(({mime:?}, include_bytes!({abs_str:?}))),\n"
            ));
        }
        code.push_str("        _ => None,\n    }\n}\n");
        code
    };

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("web_assets.rs");
    fs::write(out_path, code).unwrap();
}
