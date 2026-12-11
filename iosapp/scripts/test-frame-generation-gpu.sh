#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
probe_dir="$(mktemp -d -t psrc-frame-gpu)"
trap 'rm -rf "$probe_dir"' EXIT
metal_bin="$(dirname "$(xcrun -sdk macosx --find metal)")"
for installed in /var/run/com.apple.security.cryptexd/mnt/com.apple.MobileAsset.MetalToolchain-*/Metal.xctoolchain/usr/bin; do
    if [ -x "$installed/metallib" ]; then metal_bin="$installed"; fi
done
sdk_path="$(xcrun -sdk macosx --show-sdk-path)"
for src in native/apple/PSVideo.metal iosapp/PSRC/Platform/Streaming/PSFrameGeneration.metal; do
    name="$(basename "$src" .metal)"
    "$metal_bin/metal" -isysroot "$sdk_path" -target air64-apple-macos13.0 -Wall -c "$src" -o "$probe_dir/$name.air"
done
"$metal_bin/metallib" "$probe_dir/PSVideo.air" "$probe_dir/PSFrameGeneration.air" -o "$probe_dir/probe.metallib"
xcrun -sdk macosx swiftc -O -swift-version 6 -strict-concurrency=complete -parse-as-library \
    -DPSRC_FRAME_GENERATION_PROBE -module-cache-path "$probe_dir/modules" \
    -import-objc-header native/include/PSRCMedia.h \
    native/apple/PSMediaTypes.swift native/apple/PSVideoConfiguration.swift native/apple/PSVideoColor.swift \
    native/apple/PSMetalRenderer.swift iosapp/PSRC/Platform/Streaming/PSOpticalFlowFrameProcessor.swift \
    iosapp/PSRCTests/PSFrameGenerationGPUProbe.swift -o "$probe_dir/probe"
"$probe_dir/probe" "$probe_dir/probe.metallib"
