# PSRC 应用图标

`icon-source.svg` 是唯一可编辑源文件。构图沿用 xbxrc 的深色圆角底板与 Rust 齿轮轮廓，中央使用原创的开放曲线，保留竖向 P 与横向 S 的 PlayStation 意象。主体缩小并留出明显间距，线条采用圆润端点。色板采用 PlayStation 蓝 `#00439C` / `#0070D1` 和冷白、冰蓝渐变，与现有 PSRC iOS 品牌色一致。

在仓库根目录运行 `pnpm icons:generate`，通过已有 Tauri CLI 生成桌面 PNG / ICO / ICNS、网页 Logo / favicon 和 iOS 默认 / 深色 / 着色图标。iOS 使用全幅不透明 RGB 背景，圆角交由系统裁切；RGB 转换使用 Node 内置模块，保持像素原值。导出临时文件会自动清理。

齿轮轮廓参考本地 xbxrc 的 `src-tauri/icons/icon-source.svg`。中央 PS 意象由本项目绘制，后续调整统一在源文件中完成。
