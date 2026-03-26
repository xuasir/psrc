# psrc

基于 Tauri 2 + Vue 3 的初始化工程。

## 说明

- 当前已废弃原 Electron + chiaki addon 代码。
- 工程结构参考 `xbxrc` 的初始化模式，仅保留最小可运行骨架，便于后续增量开发。

## 目录

```text
src/            # Vue 前端入口
src-tauri/      # Tauri Rust 入口
docs/           # 迁移任务追踪
```

## 开发

```bash
pnpm install
pnpm dev
pnpm tauri dev
```

## 构建

```bash
pnpm build
pnpm tauri build
```
