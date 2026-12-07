# PSRC iOS Design System — Layout, Loading & PlayStation UX Rules

Information architecture, single-loading governance, and capability calibration derived from `example/` (`chiaki-ng` GUI & Android) and unified under `ps-ios-design`.

---

## 1. MULTI-LOADING GOVERNANCE (SINGLE LOADING OWNER)

| Scenario | Required Pattern | Forbidden Pattern |
| :--- | :--- | :--- |
| Full cold load (no console snapshot yet) | Geometry-matched skeleton (`PSHostHeroSkeleton`, `PSListRowsSkeleton`, `PSMetricGridSkeleton`) with `silentLoading: true` | Bare `"正在载入…"` text line or mismatched skeleton causing CLS |
| Incremental refresh (pull / toolbar / background DDP scan) | Zero inline rows inserted into scroll flow (`hasSnapshot == true` suppresses inline loading); `.refreshable` or `44×44` `PSRefreshButton` owns feedback | Inserting `"正在更新…"` row above console cards |
| Multi-source concurrent failure (LAN DDP + PSN Remote) | `AppGroupedRequestState` surfaces each failed source with independent retry while keeping reachable consoles usable | Swallowing partial errors or stacking 2+ spinners |
| Registration / Connection flow | Explicit staged progress banner (`Prepare -> Awaiting PIN -> Credentials -> Finalize`) + structured rejection advice (`retry` vs `restart`) | Opaque text toast hiding retry/recovery actions |

---

## 2. PLAYSTATION 4-TAB INFORMATION ARCHITECTURE

PSRC iOS exposes **4 genuine, non-overlapping tabs** (never padding with fake Xbox-only tabs):

### Tab 1: 主机 (`Hosts` — `HostListView`)
- **Primary CTA:** Filled `PSThemePalette.brand` (`#00439C`) + `onBrand` (`#FFFFFF`) button adapted to real host state:
  - Online + Registered → **"开始串流"**
  - Rest Mode (`待机`) + Registered → **"唤醒并连接"**
  - Unregistered → **"注册此主机"**
- **Console Overview Hero (`psBrandHeroSurface`):** PS5 / PS4 model glyph, nickname, status pill (`在线` / `待机` / `未注册` / `离线`), Running App & Title ID (when reported by DDP), Host IP / Route (`局域网 DDP` / `手动主机` / `PSN 远程` / `发现+手动`), protocol & confidence metadata.
- **Secondary Controls:** Wake Up (`唤醒主机`), Console Login PIN (`更新登录 PIN`), Host Management menu (Hide / Delete with confirmation).
- **Console Switcher & Discovery:** Horizontal/adaptive cards with `minHeight: 68` (never fixed `height` — safe for Accessibility Dynamic Type), plus **LAN Discovery toggle**, **+ 手动添加主机 (`ManualHostSheet`)**, and **注册新主机 (`RegisterConsoleSheet`)**.
- **Registration Wizard (`RegisterConsoleSheet`):** Console firmware tier (`PS5`, `PS4 >= 8.0`, `PS4 7.0–7.9`, `PS4 < 7.0`), Host IP, PSN Account-ID (Base64) + Online-ID lookup / PSN Login sheet, 8-digit Remote Play PIN, optional 4-digit Console Login PIN, live phase tracker, and structured rejection recovery (`retryFinalize` / `restartRegistration`).

### Tab 2: 远程 (`Remote` / PSN — `RemoteAccessView`)
Absorbs `PSNLoginDialog.qml`, `PSNTokenDialog.qml`, `PsnView.qml`, `RemindDialog.qml`, and `SettingsDialog > Remote`:
- **PSN Account & Token Hero:** Account binding state, Online ID / Account ID (respects Streamer Mode masking), Token validity & one-tap Refresh / Sign In (`PSNAuthSheet` OAuth redirect flow) / Clear Token (destructive confirmation).
- **Capabilities Checklist:** Automatic Registration & Out-of-Home Remote Play without manual port forwarding.
- **NAT Traversal & Hole Punching:** Force STUN Port Guessing toggle, Port Guess Count (`75` default), Port Guess Socket Count (`250` default), current network route summary.
- **Quick Entry:** Jump to Registered & Hidden Consoles management.

### Tab 3: 控制器 (`Controller` — `ControllerView`)
Adaptive stack/sidebar (`>= 900pt`) absorbing `ControllerMappingDialog.qml`, `SettingsDialog > Controllers`, and Android `touchcontrols/`:
1. **连接与测试 (`connection`):** Live DualSense / DualShock 4 / MFi `GCController` status, battery & capability badges, interactive button/D-pad/stick/L2-R2/touchpad visualizer; idle polling throttles when no hardware gamepad is connected.
2. **触屏与触控板 (`touch`):** Touch overlay mode (`完整触屏手柄` / `仅触控板` / `关闭`), opacity & scale sliders, button touch haptics, DualSense touchpad tap/swipe behavior, interactive Touchpad preview area.
3. **按键与映射 (`mapping`):** Swap Cross (`×`) / Circle (`○`), Buttons by Position vs Label, full DualSense button capture & remapping list.
4. **触觉与陀螺仪 (`haptics`):** Rumble intensity (`关闭` / `极弱` / `弱` / `标准` / `强` / `极强`), DualSense True Haptics & Adaptive Trigger intensity (`%` / 跟随主机设置), Motion / Gyroscope toggle.
5. **快捷组合 (`shortcuts`):** Stream Menu shortcut toggle & PlayStation button combo editor (default `L1 + R1 + L3 + R3`), D-Pad Touchpad Emulation & toggle combo (`L1 + R1 + ↑`).

### Tab 4: 设置 (`Settings` — `SettingsRootView`)
Adaptive stack/sidebar (`>= 900pt`) + **Cross-Section Local Search (`SettingsSearchCatalog`)**, absorbing all iOS-relevant tabs from `SettingsDialog.qml`, `DisplaySettingsDialog.qml`, `PlaceboSettingsDialog.qml`, `ProfileDialog.qml`, and Android `preferences.xml`:
1. **通用 (`general`):** Appearance, Language, Startup Tab, Interaction Haptics, Keep Screen Awake, Streamer Mode (hides IP & Account ID), Action on Disconnect (`无操作` / `进入待机` / `每次询问`), Action on Suspend, User Profiles & Export/Import Settings JSON.
2. **视频与画质 (`video`):** Per-target profile (`PS5` / `PS4` / `本地`), Resolution (`360p` / `540p` / `720p` / `1080p`), FPS (`30` / `60`), Bitrate preset pills + fine Mbps slider, Codec (`H.264` / `H.265` / `H.265 HDR`), Aspect/Scaling (`适应` / `无黑边` / `拉伸` / `缩放`), Metal Render Preset (`快速` / `默认` / `高质量` / `高质量 + MetalFX`), HDR/Color Gamut & Sharpening.
3. **音频与网络 (`audioNetwork`):** Audio/Video mode, Audio Buffer Size (`ms`), Start Mic Unmuted, Speech Processing (Noise Suppression dB / Echo Cancellation dB), Weak Wi-Fi Warning threshold (`%`), Max Reported Packet Loss (`%`), Request IDR on FEC Failure, Show Stream Stats Overlay.
4. **主机与凭据 (`consoles`):** Registered Consoles (Auto-Connect toggle, Update PIN, Delete), Hidden Consoles (Unhide), Local LAN Discovery toggle.
5. **诊断与日志 (`diagnostics`):** Verbose Logging, Sanitize Logs, Session Log Viewer & Export, Hardware/Runtime Capability Facts (VideoToolbox, Metal, CoreHaptics, GameController, Local Network).
6. **关于 (`about`):** Version, Proprietary License & Clean-Room Protocol Statement.

### Fullscreen Streaming Shell (`StreamingSessionView`)
Absorbs `StreamView.qml`, `StreamMenuWindow.qml`, `ConsolePinDialog.qml`, and Android touch controls:
- Dark landscape-first viewport with status HUD (`PS5 · 1080p 60fps · H.265 HDR · RTT · Loss`).
- Left floating **Operation Rail** (Touch mode switch, Mic toggle, Video/Aspect quick picker, PS / Touchpad / Options quick buttons, hairline divider + pinned bottom **Disconnect** & **Sleep & Disconnect**).
- Right floating **Diagnostics Rail** (FPS, Bitrate, RTT, Packet Loss, Dropped/Lost Frames, Queue Depth, Pending Frame Age).
- Interactive **Virtual DualSense / Touchpad-Only Overlay** + **Disconnect Sleep Confirmation** + **4-Digit Console Login PIN Modal**.
