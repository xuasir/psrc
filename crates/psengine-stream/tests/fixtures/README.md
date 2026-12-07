# H264 非 IDR I 图片

`h264-non-idr-intra.h264` 为 FFmpeg/libx264 本地生成的 128×72、60fps、yuv420p open-GOP 样本第 4 个编码单元（按 AUD 分割）。保留 AUD/SPS/PPS/恢复点 SEI/完整 I slice，NAL type=1、slice_type=7、frame_num=2、滑动参考标记；用于证明完整普通 I 图片能够从空历史启动，编码字节保持原样。样本包含 testsrc2 测试图案。

生成命令：

```sh
ffmpeg -f lavfi -i testsrc2=size=128x72:rate=60 -frames:v 4 \
  -c:v libx264 -pix_fmt yuv420p \
  -x264-params 'open-gop=1:keyint=3:min-keyint=3:scenecut=0:bframes=1:aud=1:repeat-headers=1' \
  -f h264 open-gop.h264
```

使用 `ffmpeg -i open-gop.h264 -c:v copy -bsf:v trace_headers -f null -` 核对字段，按 Annex-B NAL type=9 的 AUD 起点提取第 4 个编码单元。测试直接读取固定样本。
