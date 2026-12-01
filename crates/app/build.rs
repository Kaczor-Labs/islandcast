fn main() {
    println!("cargo:rerun-if-changed=src/capture/Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = std::env::var("CARGO_MANIFEST_DIR").expect("Cargo provides the package path");
        println!(
            "cargo:rustc-link-arg-bin=islandcast=-Wl,-sectcreate,__TEXT,__info_plist,{source}/src/capture/Info.plist"
        );
    }
}
