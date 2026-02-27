# GUI 迁移计划（Qt QML -> Electron Vue3）

## 当前状态

- `lib` 层已通过 addon 接入 Node。
- Electron 侧已完成模块化 TS API（`window.chiakiApi.core/log/discovery/...`）。
- 已完成第一阶段页面迁移骨架：
  - `系统检查`：`libInit` / `rpVersionString`
  - `主机发现`：`discoveryServiceCreate` / `discoveryServicePollHosts` / `discoveryWakeup`

## 分阶段迁移

1. 阶段 1（已完成）
- 搭建 Vue 壳层与模块化 API 调用规范。
- 迁移发现主流程最小闭环（启动、轮询、日志、唤醒）。

2. 阶段 2（已完成首版）
- 迁移主机管理能力：手动主机、隐藏/取消隐藏、主机卡片状态归并。（已完成首版）
- 统一 host 数据模型，消除 Qt 侧 `DisplayServer` 组合逻辑差异。（进行中）

3. 阶段 3
- 迁移注册流程（`regist*`）与对话框状态机。（已完成首版）
- 迁移会话生命周期（`session*`）与基础控制器绑定。（已完成首版）

4. 阶段 4
- 迁移设置中心（视频 profile、输入映射、日志等级、远程连接参数）。（已完成首版）
- 拆分为独立 store + schema，支持导入导出和回滚。

5. 阶段 5
- 迁移控制器映射与输入注入（`controller* + sessionSetControllerState`）。（已完成首版）
- 姿态跟踪链路（`orientationTracker* + accelZero*`）已接入首版。
- 手柄映射配置导入导出（JSON v1）已接入首版。
- 下一步：接入真实设备输入事件（gamepad/steamdeck）到姿态与按键注入流水线。

## QML 到 Vue 映射（首版）

- `MainView.qml` -> `DiscoveryPanel.vue` + `hosts store`（进行中）
- `RegistDialog.qml` -> `RegistPanel.vue`（进行中）
- `StreamView.qml` -> `SessionPanel.vue`（进行中）
- `SettingsDialog.qml` -> `SettingsPanel.vue`（进行中）
- `ControllerMappingDialog.qml` -> `ControllerPanel.vue`（进行中）
- `StreamView.qml`（姿态/重力零点相关） -> `OrientationPanel.vue`（进行中）
