fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");

    // Embed the Windows .exe application icon and PE version metadata when building
    // on a Windows host (native Windows builds & GitHub Actions `windows-latest`),
    // while keeping Linux cross-target `cargo check --target x86_64-pc-windows-msvc`
    // working cleanly without requiring `rc.exe` on Linux.
    #[cfg(target_os = "windows")]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/icon.ico")
                .set("ProductName", "System Budgeter")
                .set(
                    "FileDescription",
                    "System Budgeter — Windows Game CPU & RAM Resource Budgeter",
                );
            res.compile()
                .expect("failed to compile Windows icon & version resource");
        }
    }
}
