fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let root = std::path::Path::new("../../native/input");
        let file = root.join("PSRCControllers.m");
        println!("cargo:rerun-if-changed={}", file.display());
        cc::Build::new()
            .file(file)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wno-unused-parameter")
            .flag("-mmacosx-version-min=13.0")
            .compile("psrc_controllers");
        for framework in [
            "Foundation",
            "GameController",
            "IOKit",
            "CoreFoundation",
            "CoreHaptics",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
    }
}
