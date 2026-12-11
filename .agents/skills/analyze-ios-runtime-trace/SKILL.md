---
name: analyze-ios-runtime-trace
description: 分析 PSRC iOS 和 iPadOS 的 schema v3 JSONL，定位登录、配对、连接、黑屏、卡顿和恢复问题。新增或评审 PSRC iOS 采集点、采样档位和日志导出时，使用同一份日志规范。
---

# PSRC iOS 运行日志

## 取证与分析

连接或画面故障优先取「设置 → 诊断与日志 → 导出最近一次串流」，旧故障可从历史记录按时间选取。独立的登录、发现和配对问题可取自动问题记录或全部滚动日志。检查物理文件预算时使用原始滚动目录。

从 PSRC 仓库根目录运行[现有分析器](../../../iosapp/scripts/analyze-runtime-trace.py)。有指定文件或目录时传入其路径，省略路径会按修改时间从当前目录、`runtime-logs/ios`、Designed for iPad 容器和已启动的模拟器选取最近数据。

```bash
python3 -B iosapp/scripts/analyze-runtime-trace.py /path/to/PSRC-iOS-Trace-example.jsonl --strict
python3 -B iosapp/scripts/analyze-runtime-trace.py --strict
```

- 看 `files`、`validRows`、`invalid` 和 `profiles` 确认文件及质量。严格检查遇到空文件、读取错误或结构、隐私、顺序、预算违规时返回 2。请求起止和采样覆盖单列在 `requestPairs`、`streams` 中，需结合故障判断。
- 登录、配对或建链失败时，在同一启动内按 `payload.operationId` 回读请求开始、终态和关联的 Rust 阶段。用 `event`、`seq`、HTTP 状态、服务码和耗时说明故障位置。
- 卡顿或黑屏时，用 `streams[].lastIssueSeq` 找到对应启动中的异常行，再按尝试、代次和采样编号核对收包、解码、提交和呈现的增量。给出能定位问题的序号与阶段，注明裁剪、掉行或缺少基线的窗口。发现敏感字段时只报告文件、行号和字段名。

## 新增或评审采集点

业务事件使用 `PSTrace.record`，串流内事件和健康快照复用 `PSStreamTrace` 的尝试、代次及采样编号。媒体回调先按已有策略采样，传递类型化字段，由日志线程统一脱敏、编码与写盘。Rust 协议诊断沿用移动 C ABI 的受限字段，业务输入和自由文本保留在原业务通道。

变更字段、采样或留存时，对照实现更新受影响的分析规则和契约。字段名、模式预算、隐私边界及对应源码见[日志契约](references/ios-trace-contract.md)。
