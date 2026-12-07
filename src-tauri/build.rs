fn main() {
    tauri_build::build();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        // 依赖库的链接参数只作用于自身产物；最终应用及集成测试显式搜索系统 Swift 运行库。
        println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
    }
}
