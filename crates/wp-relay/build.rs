use std::path::Path;

fn main() {
    let dist_dir = Path::new("../../web/dist-relay");
    if dist_dir.exists() {
        println!("cargo:rerun-if-changed=../../web/dist-relay");
    }
}
