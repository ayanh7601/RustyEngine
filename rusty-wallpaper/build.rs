fn main() {
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=app.rc");

    #[cfg(target_os = "windows")]
    {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap())
            .join("rusty_wallpaper_icon.res");
        let status = std::process::Command::new("rc.exe")
            .arg("/nologo")
            .arg(format!("/fo{}", output.display()))
            .arg("app.rc")
            .current_dir(manifest_dir)
            .status()
            .expect("Windows Resource Compiler (rc.exe) must be available");
        assert!(status.success(), "rc.exe failed to compile app.rc");
        println!(
            "cargo:rustc-link-arg-bin=rusty-wallpaper={}",
            output.display()
        );
    }
}
