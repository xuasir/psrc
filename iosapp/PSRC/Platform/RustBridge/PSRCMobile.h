#ifndef PSRC_MOBILE_H
#define PSRC_MOBILE_H
#include <stdbool.h>
#include "../../../../native/include/PSRCMedia.h"
uint64_t psrc_mobile_clock_ns(void);
int32_t psrc_mobile_session_poll(uint64_t session, uint32_t timeout_ms, PSRCMediaPacket *output);
void psrc_mobile_packet_free(void *lease);
int32_t psrc_mobile_microphone_reset(uint64_t session, uint64_t generation);
int32_t psrc_mobile_microphone_pcm(uint64_t session, uint64_t generation, const float *data, size_t length);
typedef struct { uint8_t active, id; uint16_t x, y; } PSRCVirtualTouch;
typedef struct {
    uint16_t buttons;
    uint8_t l2, r2;
    int16_t left_x, left_y, right_x, right_y;
    PSRCVirtualTouch touch1, touch2;
} PSRCVirtualInput;
typedef struct {
    uint32_t size; uint16_t version; uint8_t source, enabled;
    uint64_t device_generation, timestamp_ns;
    PSRCVirtualInput controls;
    float gyro_x, gyro_y, gyro_z, accel_x, accel_y, accel_z;
    float orientation_x, orientation_y, orientation_z, orientation_w;
} PSRCControllerInput;
int32_t psrc_mobile_controller_input(uint64_t session, uint64_t generation, const PSRCControllerInput *input);
int32_t psrc_mobile_controller_config(uint64_t session, uint64_t generation, const char *config);
int32_t psrc_mobile_controller_motion_reset(uint64_t session, uint64_t generation);
int32_t psrc_mobile_virtual_input(uint64_t session, uint64_t generation, const PSRCVirtualInput *input);
typedef void (*PSRCTraceSink)(uint8_t level, const char *target, uint32_t line, const char *stage,
                              uint16_t http_status, const char *operation_id, const char *attempt_id);
typedef bool (*PSRCTraceFilter)(uint8_t level);
void psrc_mobile_trace_set_sink(PSRCTraceSink sink, PSRCTraceFilter filter);
char *psrc_mobile_call(const char *input);
void psrc_mobile_free(char *result);
void psrc_mobile_cancel(const char *operation_id);
unsigned char psrc_mobile_progress(const char *operation_id);

#endif
