#ifndef TTORYEOT_H
#define TTORYEOT_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TTORYEOT_ABI_VERSION 1u

typedef struct {
    const uint8_t *ptr;
    size_t len;
} TtoryeotBytes;

typedef struct TtoryeotResult TtoryeotResult;

uint32_t ttoryeot_abi_version(void);

/* Align each pointer for its pointee type. The caller owns all input bytes
   and the fonts array and must keep them readable and unchanged during the call.
   NULL inputs require a zero length or count.
   Writable storage for *out must not overlap any input, including the array.
   NULL password.ptr means no password. Non-NULL with len 0 means an empty
   UTF-8 password. Fonts are raw TTF/OTF/TTC bytes.
   0 transfers the result to the caller, including conversion failures reported
   in metadata. Free it exactly once with ttoryeot_result_free.
   -1 indicates invalid arguments and sets *out to NULL if out is non-NULL. */
int32_t ttoryeot_render(TtoryeotBytes document, TtoryeotBytes password,
                        const TtoryeotBytes *fonts, size_t font_count,
                        TtoryeotResult **out);

/* PDF and UTF-8 JSON metadata bytes are borrowed until the result is freed.
   Do not modify or free these bytes separately. */
TtoryeotBytes ttoryeot_result_pdf(const TtoryeotResult *result);
TtoryeotBytes ttoryeot_result_metadata(const TtoryeotResult *result);
void ttoryeot_result_free(TtoryeotResult *result);

#ifdef __cplusplus
}
#endif
#endif
