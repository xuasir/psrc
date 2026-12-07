# psrc

PlayStation 远程串流桌面客户端，基于 Tauri 2 + Vue 3 + TypeScript + Rust。

## 当前状态

协议分阶段开发；串流能力继续按 [Rust 完整协议主线](docs/rfcs/rfc-2026-12-04-rust-protocol-mainline.md) 推进。

- 已完成本地实现：Rust 底座、主机准备、双平台 DDP 发现/唤醒、真实 LAN 配对与凭据恢复、session 请求/密钥派生及持续加密 ctrl 通道。
- 本地验证：四种 PS4/PS5 分档、参考向量、真实 PIN 回应/心跳、取消/超时、断线重连与凭据事务；真机互操作和系统凭据运行验收安排在设备阶段。
- 控制功能：DualSense/键盘启用、文本/显示通知、麦克风、主页/休眠、流切换 ACK、codec 配置与会话 ID 兼容已本地交付；ECDH/双向媒体加解密/GMAC/位置轮换已实现并匹配参考向量。
- 媒体协议：Senkusha/Takion 可靠 UDP、媒体协商、AV 聚帧/FEC、H264/HEVC 参考恢复、音频/触觉排序、输入/设备反馈、麦克风与拥塞已进入同一 Rust worker。
- 原生媒体：iOS/macOS 编译同一 Apple 视频/音频核心，macOS 的 Tauri 原生窗口与唯一 Rust 会话已接通。桌面主机管理、配对/唤醒、PSN 授权/远程入口、播放控制/统计、配置/音量/设备/麦克风、诊断及开发安装包已实现；实际主机与完整规格验收按 [桌面 RFC](docs/rfcs/rfc-2026-12-05-desktop-streaming-runtime.md) 推进。Windows 原生后端与手柄采集/映射/反馈归入后续工作。

## 架构

```text
Vue 界面（主机、注册、设置、串流控制）
──────── 类型化 RPC / 事件 ────────
Tauri 壳 src-tauri/（装配、窗口、生命周期、通道桥）
Rust 核心 crates/*（应用编排与协议引擎）
──────── 二进制媒体租约 ────────
原生媒体（共享 Apple 核心 / Windows 系统后端）
```

协议、传输、密码学、纠错与接收调度由 Rust 实现，硬件解码、原生呈现和音频通过系统后端接入。Vue 承载界面、配置与会话操作；macOS 桌面与移动端共用媒体资源契约。

## 目录

```text
src/                        Vue 3 + TypeScript 前端
  composables/              工作台状态与操作
  services/                 RPC 与事件的 Tauri 适配
  shared/                   RPC / 事件契约类型
  media/                    媒体契约
src-tauri/                  Tauri 壳与平台适配
  src/shell/                统一 RPC 入口、事件、应用状态
  src/mods/                 app_state / hosts / session / account / settings 模块
crates/
  app-core/                 公共领域类型
  app-hosts/                主机仓库（内存 / JSON 文件）
  app-session/              会话服务与引擎适配
  psrc-media/               二进制租约、时钟、音频编解码与原生媒体端口
  psrc-mobile/              iOS 共享会话装配与兼容 C ABI
  psengine-discovery/       局域网发现
  psengine-registry/        注册
  psengine-crypto/          注册/会话/媒体密码学与协议向量
  psengine-ctrl/            会话请求与控制通道
  psengine-takion/          可靠 UDP、网络探测、媒体协商、输入及设备反馈
  psengine-stream/          编码视频/音频/触觉组装、FEC 与参考链治理
native/                     Apple 共享媒体源码与平台 C 接口
```

`crates/*` 不依赖 Tauri，平台能力经 `src-tauri` 注入。

## 开发

需要 Node.js、pnpm 与 Rust 工具链。

```bash
pnpm install
pnpm tauri dev          # 启动桌面应用
./script/build_and_run.sh          # macOS 开发 bundle：构建、签名并启动
./script/build_and_run.sh --package # 同时生成 macOS 开发 DMG
```

## 检查与构建

```bash
cargo test --workspace  # Rust 测试
pnpm build              # 前端类型检查与构建
pnpm test:workbench     # Vue 配对取消/重试与单播唤醒行为冒烟
pnpm tauri build        # 桌面应用与安装包，发行签名使用本地构建配置
```

## macOS 实机日志

开发构建自动写入当前项目的 `runtime-logs/runtime-trace-*.jsonl`，支持从 Finder、Codex Run 和 `pnpm tauri dev` 启动。发行构建写入 `~/Library/Logs/com.xuasir.psrc/runtime-logs/`。日志每次启动建立运行 ID，记录 UTC 时间、单调耗时、序号与来源，覆盖 RPC 结果/耗时、发现/配对/会话状态、播放首帧/恢复、音视频/网络统计、麦克风反馈和前端异常类别。业务事件采用字段白名单，Rust 错误保存源文件/行号与级别。

统计每秒采样，后台队列最多 1024 条，单条上限 16 KiB；500 ms 刷新缓冲，单文件 16 MiB，保留最近 8 份。文件权限为当前用户读写，过载丢弃和 IO 失败记入健康计数，正常退出与诊断导出前刷新。设置页的“打开日志目录”定位文件，“导出诊断快照”将当前统计/操作记录及日志路径写入下载目录。`runtime-logs/` 已加入 Git 忽略。

`player.action` 表示操作接纳，`player.action-result` 表示媒体工作域实际执行结果，`native.event` 保留解码拒绝/失败的实际代次与固定类别，`player.end` 记录终结结果及安全协议原因；`rpc.result.fault` 保存故障类别和协议数值状态。`player.video-recovery` 每种原因每秒最多记录一次组帧/参考/语法失败和IDR请求，播放统计保留累计失败数；`player.video-stalled` 记录实际呈现停滞及有界重建次数。`host.ready-probe` 保存单播 DDP 的就绪结果，手动地址唤醒也采用目标地址实时确认。源文件/行号用于定位 Rust 警告，排队动作与播放快照一起判断实际结果。

实机验收由用户执行：局域网发现/配对/唤醒 → 持续画面与声音 → PIN/键盘/麦克风 → 暂停/恢复/全屏/退出 → PSN 远程连接。每轮测试记录主机型号、时间和操作顺序，对照同一次运行的 JSONL；H.264/HEVC/HDR 与音频设备分别取得证据。

本地整链验收入口（macOS 正常桌面系统权限）：

```bash
cargo test -p psrc --features desktop-smoke --test desktop_streaming_runtime --locked --offline
```

该入口使用真实 Tauri/AppKit/RPC、当前 Rust 协议和原生媒体，loopback 对端占用 `127.0.0.1:9296/9297`。内存凭据和临时配置/日志目录与用户存储分别持有，正常退出后清理；覆盖加密/FEC、硬解/呈现/PCM、两代暂停恢复、端口与窗口回收及退出日志刷新。测试设置 25 秒总预算；完整主机/PSN/HDR/物理设备兼容性继续实机验收。

## 许可证

主体为专有软件，保留所有权利，见 [LICENSE](LICENSE)。DualSense 蓝牙媒体报文适配 DSZ 的 MIT 许可实现，见 [DSZ-LICENSE](crates/app-input/src/dualsense/DSZ-LICENSE)；静态 Opus 编解码器使用 BSD 许可，见 [OPUS-LICENSE](crates/app-input/src/dualsense/OPUS-LICENSE)；蓝牙录音的 SpeexDSP 回声消除与降噪使用 BSD 许可，见 [SPEEXDSP-LICENSE](native/speexdsp/SPEEXDSP-LICENSE)。桌面安装包随附这三份许可，设备协议来源和功能验收见 [DualSense RFC](docs/rfcs/rfc-2026-12-07-dualsense-usb-bluetooth.md)。
