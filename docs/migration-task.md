# Migration Tasks

> 单一任务源文件：本文件用于追踪迁移与构建脚本改造状态。

## 当前任务（2026-02-27）

- [x] T1: 新增递归初始化子模块脚本（支持子模块的子模块）
- [x] T2: 重构 chiaki-ng 构建脚本，支持 `macos/windows/linux/host/all` 目标
- [x] T3: 调整 addon 链接库解析与产物复制逻辑，确保 Electron `dev/build` 可加载
- [x] T4: 更新 `package.json` 脚本编排，形成稳定的 native 构建链路
- [x] T5: 完成本机链路验证并记录命令与结果

## 进度记录

- 2026-02-27: 初始化任务清单，开始执行 T1。
- 2026-02-27: 完成 T1，新增 `scripts/submodule-init.cjs`，使用 `git submodule sync --recursive` + `git submodule update --init --recursive`。
- 2026-02-27: 完成 T2，重构 `scripts/build-chiaki-lib.cjs`，支持 `--target=host|macos|windows|linux|all`，并支持通过环境变量注入 toolchain / generator / 额外 CMake 参数。
- 2026-02-27: 完成 T3，改造 `addon/scripts/resolve-chiaki-lib.cjs` 与 `scripts/copy-addon-artifacts.cjs`，支持按目标目录解析并复制运行时动态库到 `dist/addon`。
- 2026-02-27: 完成 T4，更新 `package.json` 脚本：新增 `native:prepare`、`lib:build:all`，并统一 `dev/build` 依赖链。
- 2026-02-27: 完成 T5，本机验证通过：
  - `npm run submodule:init` ✅
  - `npm run lib:build` ✅（产物：`build-libchiaki/macos/lib/libchiaki.a`）
  - `npm run addon:build` ✅（产物：`addon/build/Release/chiaki_addon.node`）
  - `node scripts/copy-addon-artifacts.cjs` ✅（产物：`dist/addon/chiaki_addon.node`）
  - `npm run build` ✅（Electron main/preload/renderer 均构建成功）
- 2026-02-27: 备注：chiaki-ng 编译阶段存在上游 OpenSSL/Gestalt 的 deprecation warning，不影响本次构建结果。
- 2026-02-27: 补充修复：`build-chiaki-lib.cjs` 避免同路径重复复制导致潜在异常。
