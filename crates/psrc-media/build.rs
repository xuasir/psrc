use std::{env, fs, path::PathBuf, process::Command};

fn run(command: &mut Command) -> std::process::Output {
    let output = command.output().expect("执行 Apple 媒体构建工具");
    if !output.status.success() {
        panic!("{command:?}\n{}", String::from_utf8_lossy(&output.stderr));
    }
    output
}

fn main() {
    build_voice_dsp();
    println!("cargo:rerun-if-env-changed=PSRC_METAL_TOOLCHAIN");
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    println!("cargo:rerun-if-env-changed=DEVELOPER_DIR");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos")
        || env::var_os("CARGO_FEATURE_APPLE_RUNTIME").is_none()
    {
        return;
    }
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let apple = root.join("native/apple");
    let include = root.join("native/include");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        value => panic!("Apple 媒体架构：{value}"),
    };
    let version = env::var("MACOSX_DEPLOYMENT_TARGET").unwrap_or_else(|_| "13.0".into());
    let target = format!("{arch}-apple-macosx{version}");
    let sdk = run(Command::new("xcrun").args(["--sdk", "macosx", "--show-sdk-path"]));
    let sdk = String::from_utf8(sdk.stdout).unwrap();
    let mut compiler = Command::new("xcrun");
    compiler
        .args([
            "--sdk",
            "macosx",
            "swiftc",
            "-emit-library",
            "-static",
            "-parse-as-library",
            "-swift-version",
            "6",
            "-O",
            "-module-name",
            "PSRCAppleMedia",
            "-target",
            &target,
            "-sdk",
            sdk.trim(),
            "-module-cache-path",
        ])
        .arg(out.join("swift-modules"))
        .arg("-import-objc-header")
        .arg(include.join("PSRCAppleMedia.h"))
        .arg("-o")
        .arg(out.join("libpsrc_apple_media.a"));
    for file in [
        "PSMediaTypes.swift",
        "PSVideoConfiguration.swift",
        "PSVideoDecoder.swift",
        "PSVideoColor.swift",
        "PSMetalRenderer.swift",
        "PSAudioRing.swift",
        "PSNativeAudio.swift",
        "macos/PSAppleViewport.swift",
        "macos/PSAppleMedia.swift",
        "macos/PSAudioDevices.swift",
    ] {
        let path = apple.join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        compiler.arg(path);
    }
    if env::var_os("CARGO_FEATURE_APPLE_SMOKE").is_some() {
        let host = apple.join("tests/PSAppleSmokeHost.swift");
        println!("cargo:rerun-if-changed={}", host.display());
        compiler.arg(host);
    }
    for file in ["PSRCMedia.h", "PSRCAppleMedia.h"] {
        println!("cargo:rerun-if-changed={}", include.join(file).display());
    }
    run(&mut compiler);

    let metal_toolchain = env::var("PSRC_METAL_TOOLCHAIN").ok();
    // 新版 Xcode 把 Metal 下载组件挂载为 cryptex，自动使用已安装的编译工具。
    let downloaded_metal = if metal_toolchain.is_none() {
        fs::read_dir("/var/run/com.apple.security.cryptexd/mnt")
            .ok()
            .and_then(|entries| {
                let mut tools: Vec<_> = entries
                    .filter_map(Result::ok)
                    .filter(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with("com.apple.MobileAsset.MetalToolchain-")
                    })
                    .map(|entry| entry.path().join("Metal.xctoolchain/usr/bin"))
                    .filter(|path| path.join("metal").is_file() && path.join("metallib").is_file())
                    .collect();
                tools.sort_by_key(|path| fs::metadata(path).and_then(|m| m.modified()).ok());
                tools.pop()
            })
    } else {
        None
    };
    let metal_command = |tool: &str| {
        if let Some(directory) = &downloaded_metal {
            return Command::new(directory.join(tool));
        }
        let mut command = Command::new("xcrun");
        if let Some(toolchain) = &metal_toolchain {
            command.args(["--toolchain", toolchain]);
        }
        // Metal 下载工具链由 xcrun 的 toolchain 选择；SDK 通过编译参数显式传入。
        command.arg(tool);
        command
    };
    let shader = apple.join("PSVideo.metal");
    println!("cargo:rerun-if-changed={}", shader.display());
    run(metal_command("metal")
        .arg("-c")
        .arg(shader)
        .arg("-isysroot")
        .arg(sdk.trim())
        .arg(format!("-mmacosx-version-min={version}"))
        .arg("-o")
        .arg(out.join("PSVideo.air")));
    run(metal_command("metallib")
        .arg(out.join("PSVideo.air"))
        .arg("-o")
        .arg(out.join("PSVideo.metallib")));

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=psrc_apple_media");
    let info =
        run(Command::new("xcrun").args(["swiftc", "-print-target-info", "-target", &target]));
    let info: serde_json::Value = serde_json::from_slice(&info.stdout).unwrap();
    for path in info["paths"]["runtimeLibraryPaths"].as_array().unwrap() {
        println!("cargo:rustc-link-search=native={}", path.as_str().unwrap());
    }
    let imports = info["paths"]["runtimeLibraryImportPaths"]
        .as_array()
        .unwrap();
    for path in imports {
        let path = PathBuf::from(path.as_str().unwrap());
        if let Some(parent) = path.parent() {
            let compatibility = parent.with_file_name("swift_static").join("macosx");
            if compatibility.is_dir() {
                println!("cargo:rustc-link-search=native={}", compatibility.display());
            }
        }
    }
    println!(
        "cargo:rustc-link-search=native={}/usr/lib/swift",
        sdk.trim()
    );
    // Darwin 链接器读取对象中的自动链接指令；兼容库按 Swift 目标信息显式补齐。
    for library in info["target"]["compatibilityLibraries"].as_array().unwrap() {
        let name = library["libraryName"].as_str().unwrap();
        println!("cargo:rustc-link-lib=static={name}");
    }
    println!("cargo:rustc-link-arg=-Wl,-rpath,/usr/lib/swift");
}

fn build_voice_dsp() {
    println!("cargo:rerun-if-env-changed=PSRC_SPEEX_LIB_DIR");
    if !matches!(
        env::var("CARGO_CFG_TARGET_OS").as_deref(),
        Ok("macos" | "windows" | "ios" | "linux")
    ) {
        return;
    }
    if let Some(path) = env::var_os("PSRC_SPEEX_LIB_DIR") {
        println!(
            "cargo:rustc-link-search=native={}",
            PathBuf::from(path).display()
        );
        println!("cargo:rustc-link-lib=static=psrc_speexdsp");
        return;
    }
    let root =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../native/speexdsp");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut build = cc::Build::new();
    build
        .include(root.join("include"))
        .include(root.join("src"))
        .define("FLOATING_POINT", None)
        .define("USE_SMALLFT", None)
        .define("EXPORT", "")
        .warnings(false);
    for file in [
        "mdf.c",
        "preprocess.c",
        "fftwrap.c",
        "filterbank.c",
        "smallft.c",
    ] {
        build.file(root.join("src").join(file));
    }
    build.compile("psrc_speexdsp");
}
