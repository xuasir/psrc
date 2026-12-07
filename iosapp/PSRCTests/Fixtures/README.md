# 原生媒体验收样本

FFmpeg 本地产生的 128×72、30 fps、单帧 testsrc2 图案。H.264 使用 libx264/yuv420p；HEVC 使用 libx265/yuv420p10le，BT.2020 primaries、PQ transfer、BT.2020 non-constant 矩阵。两个样本保留 Annex-B 参数集及独立帧，用于 VideoToolbox IOSurface 输出和实际 Metal drawable 呈现测试。

测试素材随工程保存；测试期间的构建缓存和日志在验收后清理。
