use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Harvest the tracked distribution inputs plus the freshly built rcl.exe into
/// OUT_DIR, then generate a Rust source file embedding every byte. The final
/// setup.exe therefore needs no companion files at install time.
fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let payload = out_dir.join("payload");
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("installer crate must live under rcl/")
        .to_path_buf();

    if payload.exists() {
        fs::remove_dir_all(&payload).expect("clean payload");
    }
    fs::create_dir_all(&payload).expect("create payload");

    // Compiler binary: prefer release, fall back to debug.
    let exe = [root.join("target/release/rcl.exe"), root.join("target/debug/rcl.exe")]
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| panic!("build rcl.exe first: cargo build --release"));
    fs::copy(&exe, payload.join("rcl.exe")).expect("copy rcl.exe");
    println!("cargo:rerun-if-changed={}", exe.display());

    for doc in ["README.md", "ROADMAP.md"] {
        let src = root.join(doc);
        if src.exists() {
            fs::copy(&src, payload.join(doc)).unwrap_or_else(|e| panic!("copy {doc}: {e}"));
            println!("cargo:rerun-if-changed={}", src.display());
        }
    }

    copy_dir(&root.join(".vscode"), &payload.join(".vscode"), None);
    copy_dir(&root.join("include"), &payload.join("include"), None);
    copy_dir(&root.join("examples"), &payload.join("examples"), Some(&["c", "cpp"]));

    for d in ["include", "examples", ".vscode"] {
        println!("cargo:rerun-if-changed={}", root.join(d).display());
    }

    let mut files = Vec::new();
    collect(&payload, &mut files);
    files.sort();

    let mut src = String::from("static PAYLOAD: &[(&'static str, &'static [u8])] = &[\n");
    for file in files {
        let rel = file
            .strip_prefix(&payload)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let abs = file.to_string_lossy().replace('\\', "/");
        src.push_str(&format!("    (\"{rel}\", include_bytes!(\"{abs}\")),\n"));
    }
    src.push_str("];\n");
    fs::write(out_dir.join("payload.rs"), src).expect("write payload.rs");
}

fn copy_dir(src: &Path, dst: &Path, exts: Option<&[&str]>) {
    if !src.exists() {
        return;
    }
    fs::create_dir_all(dst).expect("create dst");
    for entry in fs::read_dir(src).expect("read src") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &dst.join(entry.file_name()), exts);
            continue;
        }
        if !path.is_file() {
            continue;
        }
        if let Some(exts) = exts {
            let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("");
            if !exts.contains(&ext) {
                continue;
            }
        }
        fs::copy(&path, dst.join(entry.file_name())).unwrap_or_else(|e| panic!("copy {path:?}: {e}"));
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            collect(&path, out);
        } else {
            out.push(path);
        }
    }
}
