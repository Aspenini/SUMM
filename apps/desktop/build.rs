fn main() {
    // Fluent on every platform, so the app looks and behaves the same everywhere.
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI failed to compile");
}
