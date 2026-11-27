fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon_32.rgba");

    #[cfg(windows)]
    {
        if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico");
            res.set("ProductName", "Work Flow");
            res.set("FileDescription", "Work Flow — Local Multi-Agent Workbench");
            if let Err(err) = res.compile() {
                panic!("failed to compile Windows icon resource: {err}");
            }
        }
    }
}
