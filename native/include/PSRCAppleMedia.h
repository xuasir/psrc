#ifndef PSRC_APPLE_MEDIA_H
#define PSRC_APPLE_MEDIA_H
#include "PSRCMedia.h"

typedef struct {
    uint32_t aspect;
    uint32_t preset;
    uint32_t display_p3;
    uint32_t tone_mapping;
    double sharpening;
    uint32_t audio_buffer_ms;
    uint32_t voice_processing;
    uint32_t av_mode;
} PSRCAppleMediaSettings;

typedef struct {
    uint64_t generation;
    uint64_t decoded;
    uint64_t submitted;
    uint64_t presented;
    uint64_t rejected;
    uint64_t stale;
    uint64_t replaced;
    uint64_t compressed_copies;
    uint64_t cpu_pixel_copies;
    uint64_t gpu_passes;
    uint64_t audio_played_frames;
    uint64_t audio_underruns;
    uint64_t audio_dropped_frames;
    double decode_p95_ms;
    double receive_submit_p95_ms;
    double submit_present_p95_ms;
    double fps;
    double audio_queued_ms;
    uint32_t width;
    uint32_t height;
    uint32_t pixel_format;
    uint32_t decode_queue;
    uint32_t gpu_in_flight;
    uint64_t display_ticks;
    uint32_t cadence_source;
    uint64_t drawable_unavailable;
    uint64_t audio_epoch;
    uint32_t audio_buffer_ms;
    uint32_t voice_processing;
    uint32_t av_mode;
    uint32_t audio_running;
} PSRCAppleMediaStatistics;

/* 1 首帧，2 解码拒绝，3 警告，4 终结失败，5 麦克风状态。字符串在回调内有效。 */
typedef void (*PSRCAppleMediaCallback)(void *, uint32_t, uint64_t, uint16_t, const char *);
typedef int32_t (*PSRCAppleMicrophoneCallback)(void *, const float *, size_t);

/* create/configure/detach 由 Tauri 主线程调用；push/暂停/统计/销毁可在媒体执行域调用。 */
int32_t psrc_apple_media_create(void *ns_window, const uint8_t *metal_library, size_t length,
    const PSRCAppleMediaSettings *, PSRCAppleMediaCallback, PSRCAppleMicrophoneCallback,
    void *context, void **output, char *error, size_t error_capacity);
void psrc_apple_media_push(void *, const PSRCMediaPacket *);
int32_t psrc_apple_media_configure(void *, const PSRCAppleMediaSettings *);
void psrc_apple_media_pause(void *, int32_t paused);
void psrc_apple_media_display(void *, int32_t prohibited);
void psrc_apple_media_microphone(void *, int32_t muted);
void psrc_apple_media_statistics(void *, PSRCAppleMediaStatistics *);
void psrc_apple_media_detach(void *);
void psrc_apple_media_destroy(void *);
/* 音频选项与设备查询属于桌面扩展，既有移动和视频结构保持 ABI。 */
int32_t psrc_apple_audio_devices(char *, size_t capacity);
int32_t psrc_apple_media_audio(void *, double volume, int32_t muted, const char *output_uid, const char *input_uid);

#endif
