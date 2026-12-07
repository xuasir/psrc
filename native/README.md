# 原生媒体

`apple/` 是 iOS/macOS 单一来源的 VideoToolbox、IOSurface/Metal、色彩与缩放、PCM 缓冲和 AVAudioEngine 生命周期。iOS 工程直接编译共享来源，移动会话与配置适配留在 `iosapp/PSRC/Platform/Streaming`。macOS 通过 `psrc-media` 的 `apple-runtime` feature 编译 Swift 静态库和同源 Metal 库。

`include/PSRCMedia.h` 定义跨平台二进制租约与单调时钟；Rust 实现在 `crates/psrc-media`，移动端原 ABI 包装继续保留。`include/PSRCAppleMedia.h` 定义 macOS 媒体接口：Tauri 主线程创建/配置/移除原生 NSView，媒体工作域提交完整编码单元、暂停、采集与读取统计。Rust `AppleMedia` 保留回调 context 直到 Swift 关闭回调与结束解码；帧资源保留到 GPU 完成。

Apple 硬解输出 NV12/P010 直接通过 CVMetalTextureCache 供 GPU 消费。压缩 Annex-B 转换与复制独立计数，CPU 像素复制为零。最新候选槽与单帧 GPU 在途约束覆盖重绘、格式切换与暂停。系统显示节拍可用时使用 CoreVideo；显示时钟创建失败时采用有界源调度，`cadence_source` 分别记录 `1=CVDisplayLink`、`2=sourceTimer`。实际显示统计始终来自 drawable 呈现反馈。

共享解码器按 profile 缓存 SPS/PPS（HEVC 含 VPS）对应的系统格式描述，参数实际变化时更新；重复配置和持续帧复用格式与硬解会话。网络帧号按 16 位半区间规则先校验，重复/旧帧在压缩转换前回收，序列/PTS 随成功的硬解提交推进。解码拒绝在 PC 取下一批媒体前处理，命令接纳与共享队列视频回收保持原子顺序；本批剩余视频回收，音频和配置继续消费。iOS/PC 组帧与参考恢复继续使用同一个 Rust 管线，详见 [解码与帧处理对齐](../docs/rfcs/rfc-2026-12-06-stream-decode-frame-alignment.md)。

GPU 失败同时校验会话代次与呈现代次，当前代次只终结一次。色域/EDR 表面与着色参数在下一次 GPU 提交一起生效。现场配置更新音频缓冲和语音处理；`av_mode` 属于连接配置，切换需要重连。音频统计暴露有效缓冲、语音处理、模式、引擎代次和运行状态。macOS 配置通知只重建其来源对应的当前引擎，麦克风授权结果服从最后一次请求及暂停/退出代次；游戏音频播放与麦克风采集独立，videoOnly 可启用语音上行。

## 构建与定向验收

需要 Xcode、macOS SDK、Metal 编译工具和当前图形登录会话。Cargo 自动使用已挂载的 Metal 下载组件；`PSRC_METAL_TOOLCHAIN` 可显式指定工具链标识。Swift 运行库与兼容库依据编译器的目标信息链接，Metal 库作为 Rust 静态字节嵌入。

```bash
cargo test -p psrc-media --features apple-smoke --lib --test apple_runtime
cargo test -p psrc-mobile --test streaming_runtime
```

`apple-smoke` 仅编译验收宿主，测试通过正式 C ABI 提交共享 H.264/Main10 样本，检查 NV12/P010、drawable 显示、缩放、解码拒绝、代次重建及回收；窗口自动关闭。另覆盖真实 AVAudioEngine PCM 输出、当前/退休/其他引擎通知、配置/暂停退出，以及可控授权源的迟到录音结果和注入 GPU 失败。普通 `apple-runtime` 构建包含生产媒体接口。实际主机、完整音频/麦克风路由、HDR/EDR 显示能力与 Tauri 会话接入按 [桌面 RFC](../docs/rfcs/rfc-2026-12-05-desktop-streaming-runtime.md) 继续验收。
