fn main() {
    slint_build::compile("ui/app-window.slint").expect("failed to compile the Slint UI");

    // A real icon and name in Explorer, the taskbar and the installer.
    #[cfg(windows)]
    {
        let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("app.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon(icon.to_string_lossy().as_ref());
        resource.set("FileDescription", "NH Downloader");
        resource.set("ProductName", "NH Downloader");
        resource.set("OriginalFilename", "nh-downloader.exe");
        resource.set("FileVersion", env!("CARGO_PKG_VERSION"));
        resource.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        resource
            .compile()
            .expect("failed to compile the Windows resources");
    }
}
