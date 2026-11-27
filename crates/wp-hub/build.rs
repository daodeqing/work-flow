use std::path::Path;

fn main() {
    let dist_dir = Path::new("../../web/dist");
    if dist_dir.exists() {
        println!("cargo:rerun-if-changed=../../web/dist");
    }
}
