fn main() {
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=app.rc");

    #[cfg(target_os = "windows")]
    {
        winresource::WindowsResource::new()
            .set_icon("app.ico")
            .compile()
            .expect("could not compile Windows resources");
    }
}
