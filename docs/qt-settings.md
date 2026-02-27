# Qt 前端设置项清单

本文汇总 chiaki-ng Qt/QML 前端的“设置配置”项，包含：键路径、类型/取值、默认值、作用说明，并标注配置在“生效层”（lib 或 GUI）以及归属“主机支持/代码支持”。

说明：
- 生效层
  - lib：影响 Chiaki 库的会话/协商/协议行为
  - GUI：影响前端渲染/设备/UI/输入等客户端行为
- 支持类型
  - 主机支持：取值或效果受主机/协议能力约束（协商/注册所需等）
  - 代码支持：纯客户端实现或仅与本地环境相关

## General

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 断线动作 | settings/disconnect_action | ask/nothing/sleep | ask | GUI | 代码支持 | 串流断线后的动作策略 |
| 挂起动作 | settings/suspend_action | nothing/sleep | nothing | GUI | 代码支持 | 系统挂起时动作 |
| SteamDeck Haptics | settings/steamdeck_haptics | bool | false | GUI | 代码支持 | 原生 Steam Deck 触觉（构建可见） |
| SteamDeck 垂直模式 | settings/gyro_inverted | bool | false | GUI | 代码支持 | 纵向握持时体感轴适配 |
| 音/视频开关 | settings/audio_video_disabled | 0..3 | 0 | GUI | 代码支持 | 0 启用音视频；1 关音；2 关视频；3 全关 |
| Streamer 模式 | settings/streamer_mode | bool | false | GUI | 代码支持 | 隐去敏感/身份信息 |
| 显示串流统计 | settings/show_stream_stats | bool | false | GUI | 代码支持 | 屏幕叠加显示统计 |
| Stream 菜单启用 | settings/stream_menu_enabled | bool | true | GUI | 代码支持 | 启用串流内菜单 |
| Stream 菜单组合1 | settings/stream_menu_shortcut1 | 按钮索引 | 9 | GUI | 代码支持 | 与 2/3/4 组合触发菜单 |
| Stream 菜单组合2 | settings/stream_menu_shortcut2 | 按钮索引 | 10 | GUI | 代码支持 | 同上 |
| Stream 菜单组合3 | settings/stream_menu_shortcut3 | 按钮索引 | 11 | GUI | 代码支持 | 同上 |
| Stream 菜单组合4 | settings/stream_menu_shortcut4 | 按钮索引 | 12 | GUI | 代码支持 | 同上 |
| 日志级别-Verbose | settings/log_verbose | bool | false | GUI | 代码支持 | 控制是否包含 VERBOSE |

## Video

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 硬件解码器 | settings/hw_decoder | 字符串/auto | auto | GUI | 代码支持 | 选择平台可用的硬解；auto 自适应 |
| 窗口类型 | settings/window_type | 6 选一 | Stream Resolution | GUI | 代码支持 | 全屏/拉伸/缩放/自定义等 |
| 自定义宽 | settings/custom_resolution_width | uint | 1920 | GUI | 代码支持 | 窗口类型=Custom 时有效 |
| 自定义高 | settings/custom_resolution_length | uint | 1080 | GUI | 代码支持 | 同上 |
| 双击全屏 | settings/fullscreen_doubleclick | bool | false | GUI | 代码支持 | 窗口双击切换全屏 |
| 隐藏鼠标 | settings/hide_cursor | bool | true | GUI | 代码支持 | 串流时隐藏系统光标 |
| 渲染预设 | settings/placebo_preset | fast/default/high_quality/custom | high_quality | GUI | 代码支持 | 画质/性能预设 |
| Display 目标对照度 | settings/display_target_contrast | int | 0 | GUI | 代码支持 | 显示器目标参数 |
| Display 峰值亮度 | settings/display_target_peak | int | 0 | GUI | 代码支持 | 同上 |
| Display 传输特性 | settings/display_target_trc | int | 0 | GUI | 代码支持 | 同上 |
| Display 原色 | settings/display_target_prim | int | 0 | GUI | 代码支持 | 同上 |

## Stream（PS4/PS5、本地/远程）

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 分辨率（PS4 本地） | settings/resolution_local_ps4 | 360p/540p/720p/1080p | 720p | lib | 主机支持 | 协商画质 |
| 分辨率（PS4 远程） | settings/resolution_remote_ps4 | 同上 | 720p | lib | 主机支持 | |
| 分辨率（PS5 本地） | settings/resolution_local_ps5 | 360p..1080p | 1080p | lib | 主机支持 | |
| 分辨率（PS5 远程） | settings/resolution_remote_ps5 | 360p..1080p | 720p | lib | 主机支持 | |
| FPS（PS4 本地） | settings/fps_local_ps4 | 30/60 | 60 | lib | 主机支持 | |
| FPS（PS4 远程） | settings/fps_remote_ps4 | 30/60 | 60 | lib | 主机支持 | |
| FPS（PS5 本地） | settings/fps_local_ps5 | 30/60 | 60 | lib | 主机支持 | |
| FPS（PS5 远程） | settings/fps_remote_ps5 | 30/60 | 60 | lib | 主机支持 | |
| 码率（PS4 本地） | settings/bitrate_local_ps4 | kbps（0=自动） | 0 | lib | 主机支持 | 协商/上限受主机与网络 |
| 码率（PS4 远程） | settings/bitrate_remote_ps4 | kbps | 0 | lib | 主机支持 | |
| 码率（PS5 本地） | settings/bitrate_local_ps5 | kbps | 0 | lib | 主机支持 | |
| 码率（PS5 远程） | settings/bitrate_remote_ps5 | kbps | 0 | lib | 主机支持 | |
| 编码（PS4） | settings/codec_ps4 | h264 | h264 | lib | 主机支持 | |
| 编码（PS5 本地） | settings/codec_local_ps5 | h264/h265/h265_hdr | h265 | lib | 主机支持 | |
| 编码（PS5 远程） | settings/codec_remote_ps5 | h264/h265/h265_hdr | h265 | lib | 主机支持 | |

## Audio / Wi‑Fi

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 输出设备 | settings/audio_out_device | 字符串/空=Auto | 空 | GUI | 代码支持 | 系统音频输出 |
| 输入设备 | settings/audio_in_device | 字符串/空=Auto | 空 | GUI | 代码支持 | 麦克风输入 |
| 音频缓冲 | settings/audio_buffer_size | 帧数 | 0 | GUI | 代码支持 | 0 表示默认 9600（≈50ms） |
| 音量 | settings/audio_volume | 0–128 | 128 | GUI | 代码支持 | SDL 音量刻度 |
| 开始时麦克风开 | settings/start_mic_unmuted | bool | false | GUI | 代码支持 | 初始是否静音 |
| 语音处理启用 | settings/enable_speech_processing | bool | false | GUI | 代码支持 | 降噪/回声（构建可见） |
| 降噪强度 | settings/noise_suppress_level | dB | 6 | GUI | 代码支持 | 语音处理开启时可调 |
| 回声抑制 | settings/echo_suppress_level | dB | 30 | GUI | 代码支持 | 同上 |
| 弱 Wi‑Fi 告警 | settings/wifi_dropped_notif_percent | % | 3 | GUI | 代码支持 | 丢包比例阈值提示 |
| 丢包报告上限 | settings/packet_loss_max | 0–1.0 | 0.05 | GUI | 代码支持 | 报告时的最大丢包比 |

## Controllers

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 后台接收手柄事件 | settings/allow_joystick_background_events | bool | true | GUI | 代码支持 | 后台仍处理手柄输入 |
| D‑Pad 触控仿真 | settings/dpad_touch_enabled | bool | true | GUI | 代码支持 | 无触摸板手柄用十字键模拟触控 |
| 触控步进 | settings/dpad_touch_increment | 像素 | 30 | GUI | 代码支持 | 触控移动增量（~0.3mm） |
| D‑Pad 模式组合1 | settings/dpad_touch_shortcut1 | 按钮索引 | 9 | GUI | 代码支持 | 切换普通/触控模式 |
| D‑Pad 模式组合2 | settings/dpad_touch_shortcut2 | 按钮索引 | 10 | GUI | 代码支持 | 同上 |
| D‑Pad 模式组合3 | settings/dpad_touch_shortcut3 | 按钮索引 | 7 | GUI | 代码支持 | 同上 |
| D‑Pad 模式组合4 | settings/dpad_touch_shortcut4 | 按钮索引 | 0 | GUI | 代码支持 | 同上 |
| 位置优先按键 | settings/buttons_by_pos | bool | false | GUI | 代码支持 | 以物理位置而非符号匹配 |
| 震动强度 | settings/rumble_haptics_intensity | Off..VeryStrong | Normal | GUI | 代码支持 | 主机震动映射强度 |
| True Haptics 强度 | settings/haptic_override | float 0–2 | 1.0 | GUI | 代码支持 | 相对主机设定的覆盖倍率 |

## Keys（键盘/鼠标映射）

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 启用键盘映射 | settings/keyboard_enabled | bool | true | GUI | 代码支持 | 键盘→手柄按钮映射总开关 |
| 启用鼠标触控板 | settings/mouse_touch_enabled | bool | true | GUI | 代码支持 | 鼠标映射触控板手势 |
| 每键位映射 | keymap/<button_name> | Qt::Key 字符串 | 见默认表 | GUI | 代码支持 | 单键映射，可重置/修改 |

默认键盘映射见代码实现（Settings::GetControllerMapping/ClearKeyMapping）。

## Consoles / Config（账户与导入导出）

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 自动连接主机 | settings/auto_connect_mac | 6B MAC | 空 | GUI | 代码支持 | 指定默认自动连接的注册主机 |
| 当前配置档 | default_settings/settings/current_profile | 字符串 | 空 | GUI | 代码支持 | 使用 profile 隔离配置 |
| PSN Refresh Token | settings/psn_refresh_token | 字符串 | 空 | GUI | 主机支持 | PSN 远程连接用（平台侧约束） |
| PSN Access Token | settings/psn_auth_token | 字符串 | 空 | GUI | 主机支持 | 同上 |
| PSN Token 过期 | settings/psn_auth_token_expiry | 字符串 | 空 | GUI | 主机支持 | 同上 |
| PSN Account‑ID | settings/psn_account_id | base64 | 空 | lib | 主机支持 | 注册握手所需（PS5/PS4≥7） |
| 导出设置 | — | 文件 | — | GUI | 代码支持 | 导出当前设置为 ini |
| 导入设置 | — | 文件 | — | GUI | 代码支持 | 从 ini 导入设置 |

> 备注：注册/远程连接流程在 GUI 侧组织参数，注册期的 Account‑ID/Online‑ID 会传入 lib 执行协议握手。

## Placebo 自定义渲染（高级）

全部存储于 group `placebo_settings/*`。以下仅列核心类目，详细键与默认值请见实现。

| 类目 | 关键键示例 | 默认 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|
| Upscaler | upscaler/plane_upscaler | ewa_lanczossharp / none | GUI | 代码支持 | 放大滤镜 |
| Downscaler | downscaler/plane_downscaler | hermite / none | GUI | 代码支持 | 缩小滤镜 |
| FrameMixer | frame_mixer | oversample | GUI | 代码支持 | 帧混合 |
| Deband | deband、deband_* | yes、阈值/迭代等 | GUI | 代码支持 | 去色带 |
| Sigmoid | sigmoid、sigmoid_* | yes、参数 | GUI | 代码支持 | 对比度提升 |
| ColorAdjustment | color_adjustment、brightness... | yes/参数 | GUI | 代码支持 | 颜色调整 |
| PeakDetection | peak_detect、peak_* | yes/参数 | GUI | 代码支持 | 峰值检测 |
| ColorMapping | color_map、gamut_mapping... | yes/参数 | GUI | 代码支持 | 色域/映射 |
| ToneMapping | tone_mapping、knee_* 等 | spline/参数 | GUI | 代码支持 | 色调映射 |
| LUT/扩展 | lut3d_*、gamut_expansion | 见实现 | GUI | 代码支持 | LUT 尺寸、插值 |
| Display 目标 | display_target_* | 0 | GUI | 代码支持 | 目标显示特性 |

## 其他

| 配置项 | 键路径 | 类型/取值 | 默认值 | 生效层 | 支持类型 | 说明 |
|---|---|---|---|---|---|---|
| 自动发现主机 | settings/auto_discovery | bool | true | GUI | 代码支持 | 启停局域网发现 |
| 自动连接流程 | settings/automatic_connect | bool | false | GUI | 代码支持 | 连接流程自动化 |
| 主窗口几何 | settings/geometry | QRect | — | GUI | 代码支持 | 主窗口位置与尺寸 |
| 串流窗口几何 | settings/stream_geometry | QRect | — | GUI | 代码支持 | 播放窗口位置与尺寸 |
| Zoom 因子 | settings/zoom_factor | float | -1 | GUI | 代码支持 | Zoom 模式缩放（-1 未设） |

---

维护提示：上表依据 [gui/include/settings.h](../gui/include/settings.h) 与 [gui/src/settings.cpp](../gui/src/settings.cpp)、[gui/src/qml/SettingsDialog.qml](../gui/src/qml/SettingsDialog.qml) 梳理而成；新增/调整设置时，请同步更新。*** End Patch
