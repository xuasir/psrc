#!/usr/bin/env bash
set -euo pipefail

PSRC_MODE="${1:-run}"
case "$PSRC_MODE" in run|--verify|--build-only|--run-built) ;; *) echo "usage: $0 [--verify|--build-only|--run-built]" >&2; exit 2 ;; esac
PSRC_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PSRC_DESTINATION="${PSRC_MY_MAC_DESTINATION:-platform=macOS,arch=arm64}"
PSRC_TEMP="$(mktemp -d /private/tmp/psrc-my-mac.XXXXXX)"
trap 'rm -rf "$PSRC_TEMP"' EXIT
PSRC_PREVIOUS_PIDS="$(pgrep -x PSRC | tr '\n' ' ' || true)"
PSRC_XCODE=(-project "$PSRC_ROOT/iosapp/PSRC.xcodeproj" -scheme PSRC -configuration Debug -destination "$PSRC_DESTINATION")
if [ "$PSRC_MODE" != --run-built ]; then
    if ! xcodebuild "${PSRC_XCODE[@]}" build > "$PSRC_TEMP/build.log" 2>&1; then
        tail -n 80 "$PSRC_TEMP/build.log" >&2
        exit 1
    fi
    echo "My Mac 构建成功"
fi
if [ "$PSRC_MODE" = --build-only ]; then exit 0; fi
# Xcode 正式安装/启动满足 iPad 应用的 AMFI 约束，并沿用已有开发签名。
/usr/bin/open -a Xcode "$PSRC_ROOT/iosapp/PSRC.xcodeproj"
cat > "$PSRC_TEMP/launch.applescript" <<'APPLESCRIPT'
on run psrcArguments
    set psrcProject to POSIX file (item 1 of psrcArguments) as alias
    set psrcDestination to item 2 of psrcArguments
    tell application "Xcode"
        set psrcDocument to missing value
        repeat 50 times
            repeat with psrcCandidate in workspace documents
                set psrcFile to (file of psrcCandidate) as alias
                if psrcFile is psrcProject and loaded of psrcCandidate then set psrcDocument to psrcCandidate
            end repeat
            if psrcDocument is not missing value then exit repeat
            delay 0.2
        end repeat
        if psrcDocument is missing value then error "Xcode 工程加载超时"
        try
            if status of last scheme action result of psrcDocument is running then
                stop psrcDocument
                repeat 50 times
                    if completed of last scheme action result of psrcDocument then exit repeat
                    delay 0.1
                end repeat
            end if
        end try
        set psrcEnvironment to {}
        repeat with psrcName in {"http_proxy", "https_proxy", "all_proxy", "no_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"}
            set psrcValue to system attribute psrcName
            if psrcValue is not "" then set end of psrcEnvironment to {variable name:psrcName as text, variable value:psrcValue}
        end repeat
        set psrcAction to debug psrcDocument scheme "PSRC" run destination specifier psrcDestination skip building true environment variables psrcEnvironment
        return id of psrcAction
    end tell
end run
APPLESCRIPT
/usr/bin/osascript "$PSRC_TEMP/launch.applescript" "$PSRC_ROOT/iosapp/PSRC.xcodeproj" "$PSRC_DESTINATION"
if [ "$PSRC_MODE" = --verify ] || [ "$PSRC_MODE" = --run-built ]; then
    for PSRC_ATTEMPT in 1 2 3 4 5 6 7 8 9 10; do
        for PSRC_PID in $(pgrep -x PSRC || true); do
            case " $PSRC_PREVIOUS_PIDS " in *" $PSRC_PID "*) continue ;; esac
            PSRC_PROCESS="$(ps -p "$PSRC_PID" -o command= || true)"
            case "$PSRC_PROCESS" in */Wrapper/PSRC.app/PSRC*|*/Debug-iphoneos/PSRC.app/PSRC*) echo "My Mac 已启动，PID=$PSRC_PID"; exit 0 ;; esac
        done
        sleep 1
    done
    echo "My Mac 启动后进程已退出" >&2; exit 1
fi
