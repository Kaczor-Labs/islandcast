fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || std::env::var("CARGO_FEATURE_GTK").is_err()
    {
        return;
    }
    println!(
        "cargo:rustc-link-arg-bins=-Wl,--push-state,--no-as-needed,-lgtk4-layer-shell,--pop-state"
    );
    println!(
        "cargo:rustc-link-arg-examples=-Wl,--push-state,--no-as-needed,-lgtk4-layer-shell,--pop-state"
    );
}
