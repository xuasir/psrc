# PSRC iOS JSONL 契约（schema v3）

## 字段与关联键

每个完整行都是一个 JSON 对象。顶层字段为 `schemaVersion`、`seq`、`tsMs`、`traceMode`、`traceProfile`、`dimension`、`importance`、`category`、`domain`、`event`、`sessionId` 和对象型 `payload`。`schemaVersion` 为整数 3，`traceMode` 与 `traceProfile` 均记录有效档位。领域、事件和原因使用稳定的机器可读值。[字段定义](../../../../iosapp/PSRC/Shared/Diagnostics/PSTraceEnvelope.swift)

| 要回答的问题 | 读取方式 |
| --- | --- |
| 哪次启动、什么顺序 | `sessionId` 区分应用启动。`seq` 是本次启动的写入顺序。`tsMs` 是事件源 Unix 毫秒时间。`payload.sourceMonotonicMs` 是单调时钟，`writerQueueDelayMs` 是等待写线程的时间。按次归档只含有关行，序号可以跳跃。 |
| 哪个请求失败 | 同一 `sessionId` 内，以 `payload.operationId` 匹配 `requestStarted` 与 `requestCompleted`、`requestFailed` 或 `requestCancelled`。同一请求可附带 `nativeDiagnostic` 或 `nativeRequestFailed`。`requestPairs.startOnly/endOnly` 反映所选文件中能看到的边界。 |
| 哪次连接或恢复 | `payload.attemptId` 标识一次串流尝试，`generation` 标识该尝试的媒体代次。连接从 `streamRequested` 开始，经阶段与切代事件，到 `streamEnded` 或 `streamFailed` 结束。恢复后首帧可查 `displayFirstPresent`。 |
| 停在哪个环节 | 用 `sessionId + attemptId + generation + sampleId` 关联 `networkHealthSnapshot`、`mediaHealthSnapshot`、`displayHealthSnapshot`。依次看 `receivedDelta`、`decodedDelta`、`submitDelta` 和 `presentDelta`，按实际 `windowMs` 解释。首窗、切代和计数回退时相应差值为 `null`。未测得的 `rttMs` 也是 `null`。模拟器的 `gpuCompleted` 表示 GPU 完成，设备的 `drawablePresented` 表示呈现回调。 |

## 帧生成与上屏

`displayHealthSnapshot` 的 `presented` / `presentDelta` 延续原帧口径，`generatedPresented` / `generatedDelta` 单列生成帧。设备按同一窗口的实际呈现计算 `fps`（原帧）与 `genFPS`（激活后的总帧率）。`frameLatencyMs` 是本窗口原帧首包至实际上屏的均值。切换呈现代次后的首窗、缺少接收时间的延迟、模拟器的物理上屏指标取 `null`。

偏好、实际尺寸和模式见 `generationPreference`、`generationWorkWidth/Height`、`generationMode`。结合 `flowGPUP95Ms`、`sceneCut`、`generationExpired`、`sourceGap`、`phaseAheadReanchor`、`phaseBehindReanchor`、`generationLastSkip`、`generatedMetalFXReduced` 定位插帧损失。`thermalState` 采用系统的 0 至 3 档热状态。分析器的 `streams[].frameGeneration` 按模式汇总有完整基线的真机显示窗口。

## 档位、容量与证据范围

| 设置 | 实际行为 |
| --- | --- |
| 生产 `production` | 发布默认。常态写 `essential`、`key`，滚动上限 4 × 8 MiB。健康窗口约 1 秒。 |
| 开发 `dev` | 调试默认，允许 `debug`、`raw`，滚动上限 6 × 32 MiB。详细健康窗口约 250 ms。 |
| 轻量与手动录制 | 轻量是独立开关，记录在 `payload.lightweight`。视频帧详情保留首帧及每 60 帧，健康窗口约 1 秒。手动录制临时启用开发档的详细采样，单次至多 5 分钟或 32 MiB。`off` 关闭常态写入。 |

入口最多 4,096 行，给关键程度最高的 `essential` 预留 128 行，`debug/raw` 到达 2,048 行即开始丢弃，单行编码上限 64 KiB。调查缺行时结合 `traceBudgetNotice`、`traceStorageRecovered` 及串流边界的 `launchQueueDropped`、`launchStorageDropped`、`launchStorageFailures`。[采样预算](../../../../iosapp/PSRC/Shared/Diagnostics/PSTracePolicy.swift) · [写入器](../../../../iosapp/PSRC/Shared/Diagnostics/PSTraceWriter.swift)

`runtime-trace-ios-*.jsonl` 是原始滚动文件。`PSRC-iOS-Trace-*.jsonl` 是分享副本，全部日志可跨文件或启动。串流历史与手动/自动诊断记录各保留最近 3 份，期限 7 天。手动录制之外，失败、断网、中断、画面停滞或持续丢包可触发自动问题快照。同一尝试中的同类问题按 60 秒去重。长串流保留首段和最近三段。按记录导出时首行的 `payload.archive` 提供 `kind`、`active`、`ended`、`partialStart`、`trimmedParts`，可据此判断所覆盖的时间段。[会话归档](../../../../iosapp/PSRC/Shared/Diagnostics/PSTraceSessions.swift)

## 采集与隐私

协议和媒体产生的计数、枚举、阶段、HTTP 状态及安全服务码可作为结构化证据。账号与主机身份、主机地址、令牌、PIN、授权回调、键盘输入和原始媒体数据留在业务通道。各档位共用嵌套字段与文本脱敏规则。保留请求和尝试的随机标识即可关联证据。[脱敏入口](../../../../iosapp/PSRC/Shared/Diagnostics/PSTrace.swift) · [串流窗口](../../../../iosapp/PSRC/Shared/Diagnostics/PSStreamTrace.swift) · [移动 Rust 诊断](../../../../crates/psrc-mobile/src/logging.rs)
