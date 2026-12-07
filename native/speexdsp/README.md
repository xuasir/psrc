# SpeexDSP 1.2.1

来源：[Xiph SpeexDSP-1.2.1](https://github.com/xiph/speexdsp/tree/SpeexDSP-1.2.1)。
源归档 SHA-256：`d17ca363654556a4ff1d02cc13d9eb1fc5a8642c90b40bd54ce266c3807b91a7`。

保留 AEC、降噪与 smallft FFT 所需源码，原文件保持原样；`speexdsp_config_types.h` 根据上游模板替换 stdint 类型。BSD 根许可与额外 Epic Games / OggVorbis 源文件声明一并保存在 `SPEEXDSP-LICENSE`，随桌面安装包附带。

`psrc-media/build.rs` 通过 cc 编译为同一媒体 crate 的静态 DSP 库，Rust 持有状态、10ms PCM 帧和释放。`PSRC_SPEEX_LIB_DIR` 可指定目标平台预编译 `psrc_speexdsp` 静态库。
