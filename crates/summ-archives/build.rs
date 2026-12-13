fn main() {
    // unrar_sys uses registry and CryptoAPI functions on Windows but does not link advapi32.
    if std::env::var("CARGO_FEATURE_RAR").is_ok()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        println!("cargo:rustc-link-lib=advapi32");
    }
}
