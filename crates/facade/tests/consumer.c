#include "islandcast_core.h"

#include <assert.h>
#include <stddef.h>
#include <string.h>

#define STRINGIFY_INNER(value) #value
#define STRINGIFY(value) STRINGIFY_INNER(value)

static int32_t call(ic_core *core, const char *json, uint8_t *wake) {
    return ic_call(core, (const uint8_t *)json, (uint32_t)strlen(json), wake);
}

static const uint8_t *find_text(ic_buf buf, const char *text) {
    size_t len = strlen(text);
    for (size_t i = 0; i + len <= buf.len; ++i) {
        if (memcmp(buf.data + i, text, len) == 0) {
            return buf.data + i;
        }
    }
    return NULL;
}

int main(void) {
    _Static_assert(offsetof(ic_buf, data) == 0, "data offset");
    _Static_assert(offsetof(ic_buf, len) == sizeof(uint8_t *), "length offset");
    _Static_assert(sizeof(((ic_buf *)0)->len) == sizeof(uint32_t), "length width");

    uint32_t version;
    assert(ic_abi_version(&version) == IC_OK && version == IC_ABI_VERSION);

    ic_core *core;
    assert(ic_core_open(NULL, 0, &core) == IC_OK && core != NULL);
    ic_buf out;
    assert(ic_drain(core, &out) == IC_OK && out.data == NULL && out.len == 0);
    assert(ic_buf_free(out) == IC_OK);

    uint8_t wake;
    assert(ic_call(core, NULL, IC_MAX_FRAME_BYTES + 1, &wake) == IC_FRAME_TOO_LARGE);
    const uint8_t invalid_utf8[] = {0xff};
    assert(ic_call(core, invalid_utf8, sizeof invalid_utf8, &wake) == IC_INVALID_UTF8);
    assert(call(core, "{\"version\":2,\"kind\":\"future\"}", &wake) == IC_UNSUPPORTED_VERSION);
    assert(call(core, "{\"version\":1,\"request_id\":1,\"generation_id\":4,"
                      "\"kind\":\"future\"}", &wake) == IC_INVALID_ENVELOPE);
    assert(call(core, "[1,7,4,\"store_health\"]", &wake) == IC_INVALID_ENVELOPE);
    assert(wake == 0);

    const char *first = "{\"version\":1,\"request_id\":7,\"generation_id\":4,"
                        "\"kind\":\"store_health\"}";
    const char *second = "{\"version\":1,\"request_id\":8,\"generation_id\":5,"
                         "\"kind\":\"store_health\"}";
    assert(call(core, first, &wake) == IC_OK && wake == 1);
    assert(call(core, second, &wake) == IC_OK && wake == 0);
    assert(ic_drain(core, &out) == IC_OK && out.data != NULL);
    const uint8_t *one = find_text(out, "\"revision\":1,\"request_id\":7,\"generation_id\":4");
    const uint8_t *two = find_text(out, "\"revision\":2,\"request_id\":8,\"generation_id\":5");
    assert(one != NULL && two != NULL && one < two);
    assert(find_text(out, "\"indexed\":false") != NULL);
    assert(ic_buf_free(out) == IC_OK);

    for (uint32_t i = 0; i < IC_MAX_PENDING_EFFECTS; ++i) {
        assert(call(core, first, &wake) == IC_OK && wake == (i == 0));
    }
    assert(call(core, first, &wake) == IC_QUEUE_FULL && wake == 0);
    assert(ic_drain(core, &out) == IC_OK && out.data != NULL);

    uint8_t decision;
    assert(ic_chord_decide(core, 53, 0, &decision) == IC_OK && decision == IC_CHORD_CANCEL);
    assert(ic_chord_decide(core, 0, IC_MOD_COMMAND, &decision) == IC_OK &&
           decision == IC_CHORD_BIND);
    assert(ic_gesture_decide(core, 1, 0.05, 0.05, 0, 0, &decision) == IC_OK &&
           decision == IC_GESTURE_MIDDLE);
    assert(ic_gesture_decide(core, 1, 0.05, 0.05, 1, 0.1, &decision) == IC_OK &&
           decision == IC_GESTURE_BOUNCE);

    ic_display display = {{0, 0, 1200, 800}, 30, 0};
    ic_rect rect;
    uint8_t visible;
    assert(ic_pill_frame(&display, 1, &rect, &visible) == IC_OK && visible == 1 &&
           rect.width > 0);
    display.frame.width = 0;
    assert(ic_pill_frame(&display, 1, &rect, &visible) == IC_INVALID_ARGUMENT);

    ic_buf native;
    const char *preference = "{\"version\":" STRINGIFY(IC_NATIVE_SCHEMA_VERSION)
                             ",\"kind\":\"clipboard_preference\"}";
    assert(ic_native_update(core, (const uint8_t *)preference, (uint32_t)strlen(preference),
                            &native) == IC_OK);
    assert(native.len == 5 && find_text(native, "false") != NULL);
    assert(ic_buf_free(native) == IC_OK);
    assert(ic_native_update(core, (const uint8_t *)"[1]", 3, &native) == IC_INVALID_ENVELOPE);
    assert(ic_buf_free(native) == IC_OK);

    const char *languages =
        "{\"op\":\"languages\",\"preferred\":[\"en-GB\"],\"supported\":[\"en-US\"]}";
    assert(ic_capture_text((const uint8_t *)languages, (uint32_t)strlen(languages), &native) ==
           IC_OK);
    assert(find_text(native, "en-US") != NULL);
    assert(ic_buf_free(native) == IC_OK);
    assert(ic_capture_store(NULL, 0, (const uint8_t *)"{}", 2, &native) == IC_INVALID_ARGUMENT);

    assert(ic_core_close(core) == IC_OK);
    assert(ic_buf_free(out) == IC_OK);
    return 0;
}
