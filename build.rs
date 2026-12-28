fn main() {
    #[cfg(windows)]
    {
        if std::path::Path::new("assets/agy_meter.ico").exists() {
            println!("cargo:rerun-if-changed=assets/agy_meter.ico");
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/agy_meter.ico");
            if let Err(err) = res.compile() {
                println!("cargo:warning=Failed to embed icon resource: {err}");
            }
        }
    }
}
