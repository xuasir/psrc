# PSRC for iOS & iPadOS

原生 SwiftUI（Swift 6 严格并发）PlayStation Remote Play 客户端工程，遵循 PlayStation 5 / DualSense 雕塑设计语言与 [ps-ios-design](../.agents/skills/ps-ios-design/SKILL.md) 规范，独立部署于 `iosapp/`，通过 `PSRCRustBridge` 的窄 C ABI 静态库接入仓库内 `crates/*` Rust 核心。

## 设计与架构文档

- 设计规范 Skill：[`.agents/skills/ps-ios-design/SKILL.md`](../.agents/skills/ps-ios-design/SKILL.md)
- 页面架构与能力映射：[`docs/designs/ios-page-architecture.md`](../docs/designs/ios-page-architecture.md)
- 初始化 RFC：[`docs/rfcs/rfc-2026-11-26-ios-native-bootstrap-and-design-system.md`](../docs/rfcs/rfc-2026-11-26-ios-native-bootstrap-and-design-system.md)
- 品牌重设计 RFC：[`docs/rfcs/rfc-2026-12-04-ios-brand-redesign.md`](../docs/rfcs/rfc-2026-12-04-ios-brand-redesign.md)
- Sony 官方产品图片来源：[`PSRC/Resources/ProductImages.md`](PSRC/Resources/ProductImages.md)

## 构建与单元测试命令

### 1. 真机 SDK 无签名编译校验

```bash
xcodebuild \
  -project iosapp/PSRC.xcodeproj \
  -scheme PSRC \
  -destination 'generic/platform=iOS' \
  CODE_SIGNING_ALLOWED=NO \
  build
```

### 2. iOS Simulator 构建与自动化测试（`UIDesignContractTests` + `PSRCStoreTests`）

```bash
xcodebuild \
  -project iosapp/PSRC.xcodeproj \
  -scheme PSRC \
  -sdk iphonesimulator \
  -destination 'platform=iOS Simulator,name=iPhone 18 Pro' \
  CODE_SIGNING_ALLOWED=YES CODE_SIGN_IDENTITY=- \
  test
```

### 3. 个人开发团队真机签名与组播权限

Debug / Release 默认使用基础权限文件 `PSRC/Resources/PSRC.entitlements`，适用于 Xcode Personal Team 真机调试：

1. 在 Xcode → Settings → Accounts 登录 Apple ID。`No Accounts` 表示自动签名缺少账号，需先完成登录。
2. 打开 `iosapp/PSRC.xcodeproj`，选择 PSRC target → Signing & Capabilities，开启 Automatically manage signing，Team 选择自己的 Personal Team。
3. 运行设备选择已连接的 iPhone / iPad，由 Xcode 为该设备生成开发描述文件并运行；描述文件缺少当前设备时，重新选择 Team 触发签名更新。iOS 工程同时支持 Apple 芯片 Mac 上的 Designed for iPad 运行目标。
4. 手机授予局域网访问权限；添加主机时选择手动地址，填写主机 IP 和配对码。

LAN 自动发现发送 UDP 广播，实机需要 `com.apple.developer.networking.multicast`。该能力要求 Apple Developer Program 团队获得 [Apple 组播权限批准](https://developer.apple.com/contact/request/networking-multicast)，并为对应 Bundle ID 生成包含该权限的描述文件。启用流程：

1. Team 切换到已获授权的开发者团队。
2. 在 PSRC target → Build Settings → Code Signing Entitlements 中，将需要广播发现的配置设为 `PSRC/Resources/PSRC-Multicast.entitlements`，由自动签名更新描述文件。
3. 使用新签名重新安装应用，并授予局域网访问权限。

基础签名支持通过主机地址进行单播配对；组播权限配置用于 LAN 广播发现。两种配置均保留 `NSLocalNetworkUsageDescription`。

### 4. My Mac（Designed for iPad）运行

Debug / Release 均已开启 `SUPPORTS_MAC_DESIGNED_FOR_IPHONE_IPAD`。在 Apple 芯片 Mac 上打开 `iosapp/PSRC.xcodeproj`，Scheme 选择 `PSRC`，运行目标选择 `My Mac (Designed for iPad)`，按 `⌘R` 运行。该目标直接运行同一 iPad 应用，使用 `iphoneos` SDK、既有 Rust iOS 静态库及 iOS 开发签名；账号与描述文件配置按上面的真机签名步骤完成。

当前 Xcode 的视图调试库在该目标引用了 iOSSupport 缺失的 `_OBJC_CLASS_$_ABPeoplePickerView`，会在启动时触发 dyld 退出。共享 Scheme 已关闭 View Debugging，保留普通 LLDB 调试；在 Scheme → Run → Diagnostics 中保持 View Debugging 关闭即可运行。

命令行构建、重启及进程冒烟使用 `./iosapp/scripts/build-my-mac.sh --verify`，复用 Xcode 默认 DerivedData，再由 Xcode 的 Run Without Building 正式安装和启动以满足 iPad 应用的 AMFI 约束。脚本会把当前环境的 HTTP/HTTPS/ALL_PROXY 与 NO_PROXY 传给应用，OAuth、PSN HTTP 和推送使用相同出口；系统代理可在运行环境中显式设置。`--build-only` 仅构建，`--run-built` 启动已有产物，`PSRC_MY_MAC_DESTINATION` 可指定 Xcode 目标。全流程接口表见 [example 对齐表](../docs/protocol/end-to-end-conformance.md)。

## 诊断与日志

连接失败、黑屏或卡顿后，从「设置 → 诊断与日志 → 导出最近一次串流」分享 JSONL。串流菜单与失败页也能导出本次尝试。重启后可在同一设置页选取历史串流、手动录制或自动保存的问题记录。

PSN 创建会话的 Rust 日志随本次尝试归档。`recover_creation` 表示等待历史会话通知，`defer_creation` 表示保留缺少 UUID 的旧记录并继续连接，`create_session` 对应新的创建请求。中断原因中的 `create_session_timeout`、`create_session_transport` 和 `creation_evidence_pending` 分别表示创建超时、创建传输错误和本次仍需核实的创建缺少归属证据。

PSN 启动后的 `start_accepted` 表示服务已接受请求，`console_joined` 表示已核实所选主机加入，`registration_data` 表示取得有效注册数据。缺少启动推送时，`start_snapshot` 标识一次短快照查询。串流中断和界面分别呈现两项证据均缺失、缺少目标成员、缺少注册数据这三种结果。

诊断中的「显示缓冲等待 / GPU 执行 P95」分别测量取得 drawable 的耗时、Metal 命令缓冲的 GPU 起止时间差。显示健康快照对应 `drawableWaitP95Ms`、`gpuExecutionP95Ms`，缺测为 `null`。逐帧诊断可用同代次的 `frameId` 和提交计数关联 `displaySubmit.drawableWaitMs`、`displayGPUCompleted.gpuExecutionMs`；真机的呈现回调另记在 `displayPresent`。

帧生成默认关闭，可在视频档案保存偏好或在串流画质浮窗即时切换。真机的 FPS 统计原帧实际呈现，Gen FPS 统计激活后的原帧与生成帧总呈现，帧延迟为同窗内有首包时间的原帧至实际上屏的均值。分析脚本在 `streams[].frameGeneration` 中按模式汇总完整的设备显示窗口。模拟器保留 GPU 完成反馈和计数。

发布版默认使用生产档，调试版默认使用开发档。「轻量后台记录」进一步降低采样频率。复现间歇故障时点击「开始诊断录制」，离开页面后继续记录，单次最多 5 分钟或 32 MiB。串流历史和诊断记录各保留最近 3 份，保留期为 7 天。

在仓库根目录执行以下命令可检查分享文件的格式、顺序、隐私字段，以及同一代次的网络、媒体和显示采样。省略文件路径会自动选取最近的日志，来源包括当前目录、`runtime-logs/ios`、Designed for iPad 容器和已启动的模拟器。

```bash
python3 -B iosapp/scripts/analyze-runtime-trace.py /path/to/PSRC-iOS-Trace.jsonl --strict
```

排查故障或新增采集点时，使用仓库级日志分析 skill 核对字段、采样和导出规范。[analyze-ios-runtime-trace](../.agents/skills/analyze-ios-runtime-trace/SKILL.md)

## 目录与模块概览

### 触屏手柄布局

进入「控制器 → 触屏与触控板 → 触屏布局」，或在串流操作栏点击手绘图标打开同一编辑器。默认使用 DualSense 分体方向键、几何面键、凹面摇杆与蓝色触控板灯带，绘制复用 PS 几何符号与系统图标。布局页左上角为关闭按钮和标题。

横屏、竖屏分别保存，提供 DualSense 经典、紧凑、摇杆优先三种预设。拖动控件移动位置；「布局设置」中的全局大小、透明度统一作用于整套手柄，单控件可调水平/垂直位置与显隐，支持恢复单控件或当前方向。布局与全局参数共同维护独立草稿及撤销/重做，点击「保存」一次应用，关闭时保留原设置；「试玩」可同时操作摇杆与按键。隐藏控件可在编辑器中重新选择并显示。

自定义控件保持安全区内及至少 44pt 运行命中区。控件相交时，后绘制的控件优先响应触摸，编辑器提供提示。实施与验收见 [触屏精修 RFC](../docs/rfcs/rfc-2026-12-07-ios-touch-controller-design.md)。

共享 Rust 的 Debug 配置采用 `opt-level=1`，为串流逐包认证、解密及 FEC 提供实时处理余量，保留源码行号与调试断言。Xcode Debug 和桌面开发构建自动消费根目录 `Cargo.toml` 的同一配置。

- `PSRC/App/`：应用入口 `PSRCApp`、PlayStation 5 蓝宝石色板与表面体系 `AppTheme`、三分页悬浮蓝宝石胶囊壳 `PSNavigationShell` 及 `LaunchExperienceView`。
- `PSRC/Shared/Components/`：原创矢量 `PlayStationGlyphs`、自适应 iPhone 单栈 / iPad 侧栏 `AdaptiveSectionNavigation`、单一加载规划器 `AppSectionRequestState`、几何匹配骨架屏 `SkeletonPulse`、`AppInformationPage`。
- `PSRC/Shared/Models/` & `PSRC/Shared/State/`：`Sendable` PlayStation 领域模型与 `@MainActor @Observable` 状态容器（`PSRCHostStore`、`PSRCSettingsStore`、`PSRCControllerStore`、`PSRCStreamStore`）。
- `PSRC/Platform/`：面向 `crates/*` 的 `PSRCRustBridge` 协议边界（生产装配 `PSRCNativeRustBridge`，演示桥接由测试显式注入）与 iOS `VideoToolbox` / `Metal` / `CoreHaptics` / `GameController` 真实能力探测器 `PSStreamingRuntimeContract`。
- `PSRC/Features/`：
  - `Hosts/`：主机工作台、DDP 发现与手动添加、多阶段注册向导与结构化拒绝恢复、4 位登录 PIN 管理。
  - `Remote/`：全局 PSN 账号页与 WebKit 登录浏览页，自动回调、真实身份提取、授权刷新与安全存储。
  - `Controllers/`：5 路由自适应控制器中心（硬件测试、触屏与触控板试玩区、×/○ 互换与按键映射、真触觉/自适应扳机/陀螺仪、快捷组合）。
  - `Settings/`：6 路由自适应设置中心与跨分组本地搜索（通用/多配置/JSON 导入导出、PS5/PS4/本地画质与 MetalFX、音频/语音与 FEC、主机与隐藏恢复、硬件实测与脱敏日志、关于）。
  - `Streaming/`：全屏暗色串流舞台、状态 HUD、底部置顶危险断连/休眠的悬浮操作栏、诊断统计栏与可切换 DualSense 虚拟手柄/仅触控板层。
- `PSRCTests/`：`UIDesignContractTests`（WCAG 2.1 AA 深浅 24 组对比度、PS5 圆角契约、单加载规划器、中英词条完整性、品牌/产品资源及代表布局截图）与 `PSRCStoreTests`。

## 主机中心实现（2026-12-04）

- 根页为主机、我的、控制器、设置；「我的」承接 PSN 登录与账号信息，已登录时显示账号事实和维护操作。
- 添加主机使用独立三步子页，LAN / PSN 候选独立于保存列表；支持手动地址、现有凭据关联、配对码及待配对保存。
- `app-psn` 处理真实 OAuth 换码、令牌刷新、8 字节小端 Base64 Account-ID 和 PS5 查询。`psrc-mobile` 复用 Rust DDP、注册加密、LAN 传输与共享 PSN 自动远程配对，Swift 消费结果、阶段和平台端口。
- 授权与主机密钥存入 Keychain，普通设置保存主机记录和凭据引用；退出 PSN 保留直接连接凭据。
- 当前生产版本已接入账号授权、LAN / PS5 PSN 发现、手工与 PS5 自动远程配对，以及 LAN / 地址直连 / PS5 PSN 串流、VideoToolbox / Metal / HDR、音频和麦克风。已配对 PS4（8.0+）可在主机详情选择 PSN，连接同一配对账号的主 PS4；远程注册产物的 MAC 与原凭据核对后再保存，入口与本地验证由 S6b 跟踪。首帧、真实 PIN、凭据确认、统计及前后台/网络恢复由正式会话事件驱动。此前 iOS 27 项定向测试与两种 SDK 构建已通过；实际 Sony / NAT / 主机、硬件 HDR / MetalFX、麦克风路由与生命周期继续 [S7 实机验收](../docs/rfcs/rfc-2026-12-05-ios-streaming-runtime.md)。PS4 PSN 首次目标获取/自动配对与同一主机多账号凭据继续主机中心 I5；iOS 虚拟手柄已接入正式串流：支持多指按住、双摇杆、方向键斜向、扳机和双触点触控板；串流菜单可切换完整手柄/触控板/隐藏，控制器页可试玩并调整大小、透明度和触觉。实体输入与高级反馈继续后置，见 [虚拟手柄 RFC](../docs/rfcs/rfc-2026-12-06-ios-virtual-gamepad.md)。

首次构建先安装所需目标：

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
```

Intel 模拟器还需要 `x86_64-apple-ios`。Xcode 构建阶段自动编译同一 Rust 静态库，无需复制二进制。模拟器 Keychain 测试使用本地签名。实机 LAN 广播发现需要用户授予局域网权限，并由开发者签名配置提供 Apple 批准的 `com.apple.developer.networking.multicast` 权限；手动地址使用同一共享注册传输。

视频解码、Metal/色彩/缩放、PCM 缓冲及 Apple 音频生命周期源码统一放在 [`native/apple`](../native/apple)，Xcode 使用仓库相对路径直接编译。`PSMobileAudio.swift` 连接既有移动配置和麦克风 ABI，`psrc-media` 共享媒体租约、时钟与 Opus/PCM 编解码，原 `psrc_mobile_*` 公共接口继续兼容。

暂停、恢复、重试与退出使用串行宿主命令队列，恢复媒体以请求之后的真实代次为准。Foundation 组件的四项交错/关闭测试可直接在 macOS 执行：

```bash
PSRC_SMOKE_DIR="$(mktemp -d /tmp/psrc-lifecycle.XXXXXX)"
trap 'rm -rf "$PSRC_SMOKE_DIR"' EXIT
xcrun swiftc -swift-version 6 -strict-concurrency=complete -parse-as-library \
  -module-cache-path "$PSRC_SMOKE_DIR/ModuleCache" \
  native/apple/PSStreamLifecycle.swift native/apple/tests/PSStreamLifecycleTests.swift \
  -o "$PSRC_SMOKE_DIR/lifecycle-tests"
"$PSRC_SMOKE_DIR/lifecycle-tests"
```

验证记录与外部验收清单见 [主机中心 RFC](../docs/rfcs/rfc-2026-12-04-ios-host-centric-onboarding.md)。Sony 页面登录、MFA、账号权限与真实主机网络环境继续实机验收。

虚拟输入本机逻辑冒烟使用 `./iosapp/scripts/test-virtual-input.sh`，直接编译生产映射与布局逻辑；真实加密输入整链使用 `cargo test -p psrc-mobile --test streaming_runtime abi_streams -- --test-threads=1`。UIKit 多指事件与真机操控继续设备验收。
