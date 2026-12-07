# 原生媒体冒烟

Windows 10/11 开发机安装 Rust、Visual Studio C++ 构建工具及 CMake，使用支持 H.264/HEVC Main10 的 GPU 驱动和系统 HEVC 解码扩展。准备可用的默认麦克风，并在系统隐私设置允许桌面应用访问麦克风。在仓库根目录执行一次：

```powershell
cargo test -p psrc-media --features windows-smoke --test windows_runtime
```

该入口打开真实 HWND，经正式后台执行域验证 H.264/HEVC/Main10 解码纹理、DXGI 实际呈现、HDR 自动输出与强制 SDR 切换、WASAPI 输出/真实采集、固定 40 字节麦克风 Opus 帧、静音/暂停/输入失效恢复、代次隔离和同步退出。窗口及线程由验收宿主清理。生产桌面启动继续使用 `pnpm tauri dev`。

Windows USB DualSense 的最小现场复测：游戏音频输出保持系统默认；在“手柄 → 音频与麦克风”选择 Wireless Controller / DualSense 麦克风并保存，串流中开启麦克风，说话后确认 PS5 语音接收与禁音键/灯同步。Windows 隐私设置同时开启麦克风访问和桌面应用访问。主机专用手柄音效下行继续协议取证；新版实际媒体配置日志 `player.audio-negotiation` 记录扩展类型、格式及 rawPcm，可从“设置 → 诊断”导出。

T121 在同一入口增加 GPU removed、播放/采集端 invalidated 故障注入，并通过正式 IMMNotificationClient 的默认设备变化与设备移除回调触发恢复；重新呈现/播放使用真实 MFT/DXGI/WASAPI 资源验证。本轮注入保留可用的物理设备，真实拔插和驱动重置继续目标机手动验收。恢复重试为 100/200/400ms，GPU 耗尽发布失败，音频耗尽等待相关设备变化/配置，麦克风权限拒绝或重试耗尽确认静音；用户重新开启后申请采集。

默认播放端跟随系统 eConsole，默认麦克风跟随 eCommunications；指定设备按端点 ID 绑定，重插恢复该设备，设备格式/扬声器布局变化重新初始化。回调在 50ms 窗口合并，退出注销监听。Windows 目标机可在串流中切换默认设备并拔插所选音频设备，观察音频 epoch 与累计已播放计数、实际声音及麦克风状态。

电源样本申请并释放系统/显示 Power Request；正式 Tauri 播放器受“保持屏幕唤醒”设置控制。在 Windows 执行 `powercfg /requests` 核对播放期间的 PSRC 请求，再暂停/停止确认释放；真实系统休眠和显示状态以目标机验收为准。

HDR 显示器开启 Windows HDR / Advanced Color 后，Main10 样本使用 10 位 HDR10 交换链；SDR 显示器使用 GPU 色调映射。窗口拖动到不同显示器时随持续视频帧重新选择输出。系统语音效果采用 communications 采集类别，AEC 效果按设备 APO/驱动验收；显式关闭处理时优先 RAW，驱动提供标准模式时提示实际采集方式。

`hevc-sdr.hevc` 是本地 FFmpeg/libx265 生成的 128×72、30 fps、单帧 testsrc2、yuv420p/BT.709 Annex-B 样本；参数集和独立帧在验收时分别提交。生成命令：

```sh
ffmpeg -f lavfi -i testsrc2=size=128x72:rate=30 -frames:v 1 -c:v libx265 \
  -pix_fmt yuv420p -color_primaries bt709 -color_trc bt709 -colorspace bt709 \
  -x265-params log-level=error:pools=none:frame-threads=1 -f hevc hevc-sdr.hevc
```

H.264 与 HDR Main10 样本复用 `iosapp/PSRCTests/Fixtures/`。HDR 色彩参考和采集重采样边界可在当前宿主通过 `cargo test -p psrc-media --lib` 冒烟。专用增强缩放继续独立平台能力。
