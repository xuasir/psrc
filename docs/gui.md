**范围与分层（Qt 专用）**
- GUI 框架：Qt/QML 前端位于 gui/，核心桥接在 QmlBackend，具体业务以 C++ 管理（Settings、DiscoveryManager、StreamSession、ControllerManager），界面以 QML 组织（Main.qml、MainView.qml、RegistDialog.qml、StreamView.qml 等）。
- lib 角色：提供发现/注册/会话/收包与事件接口（discovery/regist/session/streamconnection/bitstream/ffmpegdecoder 等）；Qt 前端按需组装参数与处理事件。

**主机发现**
- 业务对象
  - 发现服务管理：[DiscoveryManager](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/discoverymanager.h) 封装 lib 的 discoveryservice，维护 hosts 列表，发出 HostsUpdated 信号，支持唤醒。
  - QML 数据源：QmlBackend 聚合发现、手动与 PSN 远端条目，提供 hosts() 给视图使用，[qmlbackend.cpp:hosts](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L468-L564)。
- 界面联动
  - 入口与视图：主界面 [Main.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/Main.qml) 组合 MainView、注册与设置对话框；[MainView.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/MainView.qml) 展示 host 卡片、注册/连接入口。
  - 唤醒路径：QmlBackend::wakeUpHost 调用 sendWakeup → [DiscoveryManager::SendWakeup](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1449-L1476)。

**手动注册（PIN/PSN）**
- 业务对象
  - QML 对话框：收集 host、PSN Online-ID（PS4<7）或 Account-ID（PS5/PS4≥7）、PIN/Console PIN，[RegistDialog.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/RegistDialog.qml)。
  - 后端驱动：QmlBackend::registerHost 组装 ChiakiRegistInfo 并启动 QmlRegist（封装 lib 注册线程与日志回调），成功后写入 RegisteredHost／更新手动主机，[registerHost](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1014-L1060)；QmlRegist 实现 lib 回调桥接与日志转发，[qmlbackend.cpp:QmlRegist](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L70-L106)。
  - PSN Account-ID 获取：内置登录/公共查询对话框 [PSNLoginDialog.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/PSNLoginDialog.qml)；Settings 持久化账号 ID，[settings.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/settings.h#L431-L437)。
- 界面联动
  - Main.qml 中 showRegistDialog 调出注册窗，[Main.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/Main.qml#L156-L168)。
  - 自动注册（PSN 远端连接）入口由 QmlBackend::autoRegister 驱动（带 DUID 的流程），同文件中可见状态机切换。

**设置配置**
- 业务对象
  - Settings 负责所有持久化（主机、注册信息、渲染/解码/音频/热键/控制器映射等），对外暴露大量 get/set，[settings.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/settings.h)。
  - QML 包装：QmlSettings 暴露到 QML；QmlBackend 监听设置变更并广播 hosts/hiddenHosts/profile 等信号，[qmlbackend.cpp 构造与绑定](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L120-L151)。
- 典型使用
  - PSN Account-ID、Profile、隐藏主机、手动主机的增删改查接口集中于 Settings（如 GetManualHosts/SetManualHost/RemoveManualHost、AddHiddenHost/RemoveHiddenHost）。

**手柄映射**
- 业务对象
  - 控制器管理：SDL 接入与状态采集、DS4/DS5/HID/SteamDeck 特性、LED/触觉/传感器，核心在 [controllermanager.cpp](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/controllermanager.cpp)，接口在 [controllermanager.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/controllermanager.h)。
  - 映射管理：QmlBackend 管理当前控制器映射的读取/应用/重置，基于 SDL GameController mapping 动态更新，[qmlbackend.cpp:controller mapping 段](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1656-L1879)。
- 界面联动
  - QML 对话框：ControllerMappingDialog（在 Main.qml 中组件引用），用于修改映射；QmlBackend::controllerMapping... 方法与 ControllerManager 协作完成实时更新。

**串流主流程**
- 业务对象
  - 会话包装：StreamSession 封装 lib ChiakiSession 与音视频/触觉/麦克风通路，负责创建连接信息、选择解码器（FFmpeg/硬解/HDR）、事件桥接、输入上报，[streamsession.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/streamsession.h)、[streamsession.cpp](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/streamsession.cpp)。
  - QML 桥接：StreamView 处理加载态/菜单/PIN 输入/错误提示；连接 QmlBackend 与会话信号，[StreamView.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/StreamView.qml)。
  - 后端调度：QmlBackend 创建/销毁会话、维护连接状态（PSN/本地）、响应 Wakeup 就绪、转发错误与 PIN 请求，[qmlbackend.cpp 会话相关](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L290-L335)。
- 输入与事件
  - 控制器/键鼠输入由 ControllerManager 汇总后写入 ChiakiControllerState，交由 StreamSession 上报给 lib。
  - 会话事件（登录 PIN 请求、无法显示、断线、键盘输入等）由 lib 回调到 StreamSession，再经 QmlBackend 转为 QML 交互，如 PIN 弹窗/停止确认等。

**典型调用链（发现→注册→连接）**
- 发现
  - 启动应用 → QmlBackend 构造时 setDiscoveryEnabled(true) → DiscoveryManager 周期收集 → QmlBackend::hosts() 聚合 → MainView 展示列表与标签。
- 手动注册
  - MainView 选择主机 → Main.qml showRegistDialog → RegistDialog 收集表单 → QmlBackend::registerHost 组装 ChiakiRegistInfo → QmlRegist 启动 lib 注册 → success 回写 Settings 并同步手动主机条目。
- 串流
  - 选择已注册主机连接 → QmlBackend 依据 host/target/regist_key/morning/duid 拼接 StreamSessionConnectInfo → 创建 StreamSession 并 start → StreamView 监听会话事件、视频就绪与菜单 → 停止/待机/麦克风/触觉由 QML 操作回到 QmlBackend/StreamSession。

**关键文件导航**
- 发现
  - [DiscoveryManager.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/discoverymanager.h)
  - [qmlbackend.cpp: updateDiscoveryHosts/hosts](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1888-L1976)
  - [MainView.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/MainView.qml)
- 注册
  - [RegistDialog.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/RegistDialog.qml)
  - [QmlBackend::registerHost](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1014-L1060)
  - [PSNLoginDialog.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/PSNLoginDialog.qml)
- 设置
  - [Settings.h](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/settings.h)
  - [qmlbackend.cpp 构造与绑定](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L120-L151)
- 手柄映射
  - [ControllerManager](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/controllermanager.cpp)
  - [QmlBackend 映射管理](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L1656-L1879)
- 串流
  - [StreamSession.h/cpp](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/include/streamsession.h)
  - [StreamView.qml](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qml/StreamView.qml)
  - [QmlBackend 会话创建/状态](file:///Users/guo.xu/Documents/code/games/chiaki-ng/gui/src/qmlbackend.cpp#L290-L335)

需要我把上述 Qt 调用链画成更细的“函数级别流程图”，或对某一块（例如注册或控制器映射）进一步标出关键信号/槽与数据结构字段名吗？
