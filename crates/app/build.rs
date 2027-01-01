fn main() {
    let style = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", style).expect("the screens do not compile");

    // Icon, version details and manifest. Only Windows has the tool for it.
    if cfg!(windows) {
        println!("cargo:rerun-if-changed=app.manifest");
        winresource::WindowsResource::new()
            .set_icon("../../assets/app_icon.ico")
            .set_manifest_file("app.manifest")
            .set("ProductName", "Master Sentinal")
            .set("FileDescription", "Master Sentinal")
            .compile()
            .expect("the exe's resources do not compile");
    }
}
