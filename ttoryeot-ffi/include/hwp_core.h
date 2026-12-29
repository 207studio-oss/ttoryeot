#ifndef HWP_CORE_H
#define HWP_CORE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define HWP_CORE_ABI_VERSION 2u

typedef struct {
    uint8_t *ptr;
    size_t len;
} HwpCoreBuf;

uint32_t hwp_core_abi_version(void);

/* Align each pointer for its pointee type. The caller owns bytes and must keep
   all len bytes readable and unchanged during the call (NULL only if len == 0).
   Writable storage for *out must not overlap the input.
   0 transfers the frame (success or Fatal) to the caller. Pass the original
   {ptr, len} to hwp_core_buf_free exactly once, even if the handle was copied.
   -1 indicates invalid arguments and clears *out to {NULL, 0} if out is non-NULL. */
int32_t hwp_core_parse(const uint8_t *bytes, size_t len, HwpCoreBuf *out);
void hwp_core_buf_free(HwpCoreBuf buf);

#ifdef __cplusplus
}
#endif

#endif
