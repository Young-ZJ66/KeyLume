use std::path::PathBuf;

fn main() {
    let _ = embed_resource::compile("assets/keylume.rc", embed_resource::NONE);

    // Ship the optional Win2D composition effect runtime next to the binary.
    // OUT_DIR lives under target/<profile>/build/<pkg>-<hash>/out, so walk up
    // until the profile directory (debug/release) is reached.
    if let Ok(out_dir) = std::env::var("OUT_DIR") {
        let mut dir = PathBuf::from(out_dir);
        loop {
            if dir.ends_with("debug") || dir.ends_with("release") {
                break;
            }
            if !dir.pop() {
                return;
            }
        }
        let src = PathBuf::from("assets/win2d");
        if let Ok(entries) = std::fs::read_dir(&src) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("dll") {
                    if let Some(name) = path.file_name() {
                        let _ = std::fs::copy(&path, dir.join(name));
                    }
                }
            }
        }
    }
    println!("cargo:rerun-if-changed=assets/win2d");
    println!("cargo:rerun-if-changed=assets/keylume.rc");
}
