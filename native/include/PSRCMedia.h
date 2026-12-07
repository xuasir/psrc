#ifndef PSRC_MEDIA_H
#define PSRC_MEDIA_H
#include <stdint.h>
#include <stddef.h>

/* 指针随 lease 存活；消费结束后只调用一次 packet_free。 */
typedef struct {
    uint32_t kind;
    uint64_t generation;
    const char *metadata;
    const uint8_t *data;
    size_t length;
    void *lease;
} PSRCMediaPacket;
uint64_t psrc_media_clock_ns(void);
void psrc_media_packet_free(void *lease);

#endif
