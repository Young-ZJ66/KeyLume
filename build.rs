fn main() {
    let _ = embed_resource::compile("assets/keylume.rc", embed_resource::NONE);
    println!("cargo:rerun-if-changed=assets/keylume.rc");
}
