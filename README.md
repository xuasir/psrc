# Electron GUI (Vue3) + Chiaki Addon

这个目录提供一个独立的 Electron GUI 工程，目标是通过 Node addon 直接链接 `chiaki-ng/lib` 层能力。

## 目录结构

```text
electron/
  addon/                  # N-API 原生模块，编译期直接链接 libchiaki
  src/main/               # Electron 主进程（IPC + addon 调用）
  src/preload/            # 安全桥（contextBridge）
  src/renderer/           # Vue3 渲染层
```

## 前置条件

1. Node.js 18+（建议 20+）
2. Python + C/C++ 编译工具链（用于 `node-gyp`）
3. 已在仓库根目录完成 `libchiaki` 构建，得到可链接库文件：
   - macOS: `build/libchiaki.dylib` / `build/lib/libchiaki.dylib`（也支持 `.a`）
   - Linux: `build/libchiaki.so` / `build/lib/libchiaki.so`（也支持 `.a`）
   - Windows: `build/Release/chiaki.lib`（配套 `chiaki.dll`）

如果库文件不在默认位置，请设置环境变量：

```bash
export CHIAKI_LIB_FILE=/absolute/path/to/libchiaki.dylib
```

## 开发运行

```bash
cd electron
npm install
npm run dev
```

`npm run dev` 会先执行 `npm run addon:build` 编译 addon，再启动 Electron + Vue3 开发环境。

## 已桥接 API

当前 addon 已按 GUI 侧能力做模块化桥接（句柄化）：

1. `core`:
   `libInit/errorString/rpVersionString/rpApplicationReasonString/quitReasonString/quitReasonIsError/targetIsPs5/timeNowMonotonicUs/timeNowMonotonicMs/connectVideoProfilePreset/discoveryHostStateString/logLevelChar`
2. `log`:
   `logCreate/logSetLevel/logDestroy/logPoll`
3. `discovery`:
   `discoveryServiceCreate/discoveryServiceDestroy/discoveryServicePollHosts/discoveryWakeup`
4. `holepunch`:
   `holepunchGenerateClientDeviceUid/holepunchListDevices/holepunchSessionCreate/...`
5. `controller + orientation`:
   `controller*`、`orientationTracker*`、`accelZero*`
6. `regist`:
   `registCreate/registStart/registPollEvents/registStop/registDestroy`
7. `session`:
   `sessionCreate/sessionStart/sessionStop/sessionJoin/sessionDestroy/sessionSetControllerState/sessionPollEvents/...`

调用链路如下：

`Renderer(Vue3)` -> `Preload` -> `Main(IPC)` -> `Addon(.node)` -> `libchiaki`

说明：当前不再提供运行时 `loadLibrary()`，而是在 `npm run addon:build` 时直接链接到 lib。

## Electron 侧调用方式

preload 已封装为模块化 TS API，渲染层按模块调用：

```ts
const logId = await window.chiakiApi.log.logCreate(0x1f);
const discoveryId = await window.chiakiApi.discovery.discoveryServiceCreate(logId, {
  hostsMax: 16,
  pingMs: 500,
});
const hosts = await window.chiakiApi.discovery.discoveryServicePollHosts(discoveryId);
```

说明：旧版 `getTargets/libInit/rpVersionString` 兼容入口已移除，不再维护。

## GUI 迁移进度

已在 Vue 侧落地阶段化迁移页面：

- 系统检查
- 主机发现
- 主机管理（手动主机 + 隐藏主机 + 合并视图首版）
- 注册流程（regist 生命周期 + 事件轮询 + 本地注册结果缓存）
- 会话生命周期（session create/start/poll/stop/join 首版）
- 设置中心（轮询参数 + 会话默认参数，TS store 持久化）
- 控制器映射（controller patch/touch + 注入 session 首版）
- 姿态跟踪（orientation tracker + accel zero + 注入 controller/session 首版）
- 映射配置导入导出（controller JSON v1 首版）

详细阶段划分见：

- `docs/gui-migration-plan.md`

## 后续扩展建议

1. 在 addon 中继续封装 `session/regist/discovery` 相关 API。
2. 将长耗时逻辑迁移到异步 worker，避免阻塞主进程。
3. 为每个导出 API 补充参数校验与单测。
