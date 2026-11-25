fn main() {
    // The progress-geometry test reads element ids through the testing backend,
    // which needs compiler debug info. Keep it out of release builds so the
    // shipped binary stays small.
    let debug_info = std::env::var("PROFILE").as_deref() == Ok("debug");
    let config = slint_build::CompilerConfiguration::new().with_debug_info(debug_info);
    slint_build::compile_with_config("ui/app-window.slint", config)
        .expect("failed to compile the Slint UI");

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
        resource.set("FileDescription", "NH Downloader Alpha");
        resource.set("ProductName", "NH Downloader Alpha");
        resource.set("OriginalFilename", "nh-downloader.exe");
        resource.set("FileVersion", env!("CARGO_PKG_VERSION"));
        resource.set("ProductVersion", env!("CARGO_PKG_VERSION"));
        resource
            .compile()
            .expect("failed to compile the Windows resources");
    }
}
