#!/bin/sh
set -eu
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
PSRC_REPO_ROOT="$(cd "$SRCROOT/.." && pwd)"
export CARGO_TARGET_DIR="$DERIVED_FILE_DIR/rust-target"
export OPUS_NO_PKG=1
export OPUS_STATIC=1
export CMAKE_POLICY_VERSION_MINIMUM=3.5
for PSRC_ARCH in $ARCHS; do
    case "$PLATFORM_NAME:$PSRC_ARCH" in
        iphoneos:arm64) PSRC_RUST_TARGET=aarch64-apple-ios ;;
        iphonesimulator:arm64) PSRC_RUST_TARGET=aarch64-apple-ios-sim ;;
        iphonesimulator:x86_64) PSRC_RUST_TARGET=x86_64-apple-ios ;;
        *) echo "Unsupported iOS Rust architecture: $PLATFORM_NAME:$PSRC_ARCH" >&2; exit 1 ;;
    esac
    # Opus 的 CMake 编译与 Rust 使用相同 SDK、架构及部署版本。
    PSRC_TOOLCHAIN="$DERIVED_FILE_DIR/opus-$PSRC_RUST_TARGET.cmake"
    mkdir -p "$DERIVED_FILE_DIR"
    cat > "$PSRC_TOOLCHAIN" <<EOF
set(CMAKE_SYSTEM_NAME iOS)
set(CMAKE_OSX_SYSROOT "$SDKROOT" CACHE STRING "" FORCE)
set(CMAKE_OSX_ARCHITECTURES "$PSRC_ARCH" CACHE STRING "" FORCE)
set(CMAKE_OSX_DEPLOYMENT_TARGET "$IPHONEOS_DEPLOYMENT_TARGET" CACHE STRING "" FORCE)
set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)
set(CMAKE_POLICY_VERSION_MINIMUM 3.5 CACHE STRING "" FORCE)
set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(OPUS_BUILD_TESTING OFF CACHE BOOL "" FORCE)
set(OPUS_BUILD_PROGRAMS OFF CACHE BOOL "" FORCE)
EOF
    export CMAKE_TOOLCHAIN_FILE="$PSRC_TOOLCHAIN"
    if [ "$CONFIGURATION" = Release ]; then
        cargo build --manifest-path "$PSRC_REPO_ROOT/Cargo.toml" -p psrc-mobile --target "$PSRC_RUST_TARGET" --release
        PSRC_PROFILE=release
    else
        cargo build --manifest-path "$PSRC_REPO_ROOT/Cargo.toml" -p psrc-mobile --target "$PSRC_RUST_TARGET"
        PSRC_PROFILE=debug
    fi
done
# 将各架构库作为独立参数交给 lipo，兼容含空格的 DerivedData 路径。
set --
for PSRC_ARCH in $ARCHS; do
    case "$PLATFORM_NAME:$PSRC_ARCH" in
        iphoneos:arm64) PSRC_RUST_TARGET=aarch64-apple-ios ;;
        iphonesimulator:arm64) PSRC_RUST_TARGET=aarch64-apple-ios-sim ;;
        iphonesimulator:x86_64) PSRC_RUST_TARGET=x86_64-apple-ios ;;
    esac
    set -- "$@" "$CARGO_TARGET_DIR/$PSRC_RUST_TARGET/$PSRC_PROFILE/libpsrc_mobile.a"
done
xcrun lipo -create "$@" -output "$DERIVED_FILE_DIR/libpsrc_mobile.a"
