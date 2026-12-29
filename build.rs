fn main() {
    let _ = embed_resource::compile("assets/keylume.rc", embed_resource::NONE);
    println!("cargo:rerun-if-changed=assets/keylume.rc");
    println!("cargo:rerun-if-changed=assets/keylume.ico");
    println!("cargo:rerun-if-changed=assets/keylume-paused.ico");
    println!("cargo:rerun-if-changed=assets/keylume.manifest");
}
