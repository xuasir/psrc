#!/usr/bin/env bash
set -euo pipefail

PSRC_MODE="${1:-run}"
PSRC_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PSRC_BUNDLE="$PSRC_ROOT/target/debug/bundle/macos/psrc.app"
case "$PSRC_MODE" in run|--verify|--debug|--logs|--telemetry|--package) ;; *) echo "usage: $0 [--verify|--debug|--logs|--telemetry|--package]" >&2; exit 2 ;; esac
cd "$PSRC_ROOT"

# 根据实际加载的可执行文件识别当前 checkout，兼容相对 argv 与旧 bundle。
PSRC_STOPPED_PIDS=()
for PSRC_PID in $(pgrep -x psrc || true); do
  PSRC_PROCESS="$(/usr/sbin/lsof -a -p "$PSRC_PID" -d txt -Fn 2>/dev/null | \
    awk -v root="$PSRC_ROOT/" '/^n/ && /\/psrc$/ { path=substr($0,2); if (index(path,root)==1) { print path; exit } }' || true)"
  case "$PSRC_PROCESS" in "$PSRC_ROOT"/target/*|"$PSRC_ROOT"/src-tauri/target/*)
    kill "$PSRC_PID" 2>/dev/null || true
    PSRC_STOPPED_PIDS+=("$PSRC_PID")
    ;;
  esac
done
# 等待旧写入者退出后开始构建；退出受阻时保留当前进程供用户处理。
# macOS Bash 3.2 的 nounset 模式需要显式处理空数组。
for PSRC_PID in "${PSRC_STOPPED_PIDS[@]:-}"; do
  [ -n "$PSRC_PID" ] || continue
  for PSRC_ATTEMPT in {1..50}; do
    if ! kill -0 "$PSRC_PID" 2>/dev/null; then break; fi
    sleep 0.1
  done
  if kill -0 "$PSRC_PID" 2>/dev/null; then
    echo "PSRC 旧实例尚未退出，请关闭当前应用后重试：$PSRC_PID" >&2
    exit 1
  fi
done
PSRC_TARGETS=app
if [ "$PSRC_MODE" = "--package" ]; then PSRC_TARGETS=app,dmg; fi
# 开发产物使用 ad-hoc bundle 签名；发行身份由正式构建配置提供。
pnpm tauri build --debug --bundles "$PSRC_TARGETS" --config '{"bundle":{"macOS":{"signingIdentity":"-"}}}'
if [ ! -d "$PSRC_BUNDLE" ]; then echo "macOS 应用产物缺失：$PSRC_BUNDLE" >&2; exit 1; fi
/usr/bin/codesign --verify --strict "$PSRC_BUNDLE"

PSRC_LAUNCH_AT="$(/bin/date +%s)"
/usr/bin/open "$PSRC_BUNDLE"
case "$PSRC_MODE" in
  --verify)
    # 钥匙串授权可阻塞初始化；以当前 bundle 本次启动的 ready 日志验收。
    for PSRC_ATTEMPT in {1..30}; do
      for PSRC_PID in $(pgrep -x psrc || true); do
        PSRC_PROCESS="$(/usr/sbin/lsof -a -p "$PSRC_PID" -d txt -Fn 2>/dev/null | \
          awk -v executable="$PSRC_BUNDLE/Contents/MacOS/psrc" '$0 == "n" executable { print executable; exit }' || true)"
        [ "$PSRC_PROCESS" = "$PSRC_BUNDLE/Contents/MacOS/psrc" ] || continue
        for PSRC_TRACE in "$PSRC_ROOT"/runtime-logs/runtime-trace-*"-$PSRC_PID-"*.jsonl; do
          [ -f "$PSRC_TRACE" ] || continue
          PSRC_TRACE_AT="$(/usr/bin/stat -f %m "$PSRC_TRACE")"
          [ "$PSRC_TRACE_AT" -ge "$PSRC_LAUNCH_AT" ] || continue
          if awk '/"event":"app.ready"/ { found=1; exit } END { exit !found }' "$PSRC_TRACE"; then
            echo "PSRC macOS 应用已完成初始化：$PSRC_BUNDLE，PID=$PSRC_PID"
            exit 0
          fi
        done
      done
      sleep 1
    done
    echo "PSRC 启动验收未取得 app.ready，请检查 runtime-logs 和系统授权提示" >&2; exit 1
    ;;
  --debug) lldb -n psrc ;;
  --logs|--telemetry)
    PSRC_TRACE="$(ls -t "$PSRC_ROOT"/runtime-logs/runtime-trace-*.jsonl 2>/dev/null | head -n 1)"
    echo "运行日志目录：$PSRC_ROOT/runtime-logs"
    [ -n "$PSRC_TRACE" ] && tail -F "$PSRC_TRACE"
    ;;
esac
