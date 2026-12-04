#ifndef ISLANDCAST_CORE_H
#define ISLANDCAST_CORE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IC_ABI_VERSION 14
#define IC_NATIVE_SCHEMA_VERSION 5
#define IC_MAX_FRAME_BYTES 65536
#define IC_MAX_PENDING_EFFECTS 32

#define IC_OK 0
#define IC_PANIC (-1)
#define IC_POISONED (-2)
#define IC_INVALID_ARGUMENT (-3)
#define IC_FRAME_TOO_LARGE (-4)
#define IC_INVALID_UTF8 (-5)
#define IC_INVALID_ENVELOPE (-6)
#define IC_UNSUPPORTED_VERSION (-7)
#define IC_QUEUE_FULL (-8)
#define IC_INTERNAL (-9)
#define IC_WORKER_CLOSED (-10)
#define IC_WORKER_DESTINATION_EXISTS (-11)
#define IC_WORKER_ACCESS_DENIED (-12)
#define IC_WORKER_CANCELLED (-13)
#define IC_WORKER_ARCHIVE_CANCEL_SECONDS 30

#define IC_MOD_COMMAND 1
#define IC_MOD_OPTION 2
#define IC_MOD_CONTROL 4
#define IC_MOD_SHIFT 8
#define IC_MOD_FUNCTION 16

#define IC_CHORD_IGNORE 0
#define IC_CHORD_CANCEL 1
#define IC_CHORD_CLEAR 2
#define IC_CHORD_BIND 3

#define IC_GESTURE_PLAIN 0
#define IC_GESTURE_MIDDLE 1
#define IC_GESTURE_BOUNCE 2

#define IC_WORKER_INDEX 1
#define IC_WORKER_SPEECH 2
#define IC_WORKER_WEB 3
#define IC_WORKER_MEDIA 4
#define IC_WORKER_TOOLS 5

#define IC_WORKER_HELLO 1
#define IC_WORKER_PROGRESS 3
#define IC_WORKER_QUESTION 4
#define IC_WORKER_ANSWER 5
#define IC_WORKER_CANCEL 6
#define IC_WORKER_DONE 7
#define IC_WORKER_ERROR 8

typedef struct ic_core ic_core;
typedef struct ic_worker ic_worker;

typedef struct ic_buf {
    uint8_t *data;
    uint32_t len;
} ic_buf;

/*
 * Each palette has one serial owner. Calls on its handle, including close, must
 * never overlap or re-enter. Handles can move between threads with the owner.
 * IC_PANIC makes the handle unusable. Later calls return IC_POISONED, except
 * close, which still releases it. Invalid non-null pointers are caller errors.
 *
 * Inputs are borrowed until the function returns. Outputs are writable,
 * aligned and disjoint from all other inputs and outputs. A zero-length
 * input may use NULL. Lengths count bytes and exclude any terminator.
 */
int32_t ic_abi_version(uint32_t *out_version);

/*
 * The data directory is an absolute Unix path in filesystem bytes, with no
 * embedded NUL. The empty path disables disk inspection. Open copies the path.
 * It returns a handle on success and writes NULL to out_core on failure.
 */
int32_t ic_core_open(const uint8_t *path, uint32_t path_len, ic_core **out_core);
int32_t ic_core_close(ic_core *core);

/*
 * Accept one versioned UTF-8 JSON request and queue its effect. Run storage
 * calls on the host's serial storage executor, off the UI thread.
 * out_wake is 1 only when a successful call changes the queue from empty to
 * nonempty. The host schedules a drain on that edge. There are no callbacks.
 */
int32_t ic_call(ic_core *core, const uint8_t *json, uint32_t json_len, uint8_t *out_wake);

/*
 * Take all queued effects as one UTF-8 JSON frame, in revision order.
 * An empty drain or an error writes {NULL, 0}. out_buf must hold no live buffer.
 * Free a nonempty result exactly once, with both fields unchanged, even if the
 * handle was closed first. A {NULL, 0} buffer can be freed as a no-op.
 */
int32_t ic_drain(ic_core *core, ic_buf *out_buf);
int32_t ic_buf_free(ic_buf buf);

/* Chord decisions use the shortcut recorder's platform key code and IC_MOD_* bits. */
int32_t ic_chord_decide(ic_core *core, uint16_t key_code, uint8_t modifiers, uint8_t *out_decision);

/*
 * Gesture times are finite seconds. The two flags are 0 or 1. since_last_middle
 * is ignored if has_last_middle is 0. Both decisions write their output on success.
 */
int32_t ic_gesture_decide(ic_core *core, uint8_t three_down, double frame_age, double settled_for,
                         uint8_t has_last_middle, double since_last_middle, uint8_t *out_decision);

typedef struct ic_rect {
    double x, y, width, height;
} ic_rect;

typedef struct ic_capture_editor ic_capture_editor;
typedef struct ic_capture_crop_rect {
    uint32_t x, y, width, height;
} ic_capture_crop_rect;
typedef void (*ic_capture_image_visit)(void *context, const uint8_t *rgba,
    uint32_t width, uint32_t height, double scale);
/* A NULL rgba pointer requests measurement. Otherwise write straight sRGB RGBA. */
typedef int32_t (*ic_capture_text_raster)(const uint8_t *text, uint32_t len, double size,
    double red, double green, double blue, uint8_t *rgba, uint32_t width, uint32_t height,
    double *measured_width, double *measured_height);

/* A tap returns a zero crop. A drag is clipped to its starting display. */
int32_t ic_capture_crop(ic_rect display, uint32_t width, uint32_t height,
    double start_x, double start_y, double end_x, double end_y, ic_capture_crop_rect *out);
/* Initialize *editor to NULL. Close releases it and sets it back to NULL.
 * The callbacks are synchronous. Their buffers cannot escape the call.
 */
int32_t ic_capture_edit(ic_capture_editor **editor, const uint8_t *json, uint32_t len,
    ic_capture_text_raster raster, ic_capture_image_visit visit, void *context, ic_buf *out);

/* Read capture preferences, or set the recording switch before reading them.
 * Pass -1 to read, 0 to disable or 1 to enable. Run off the UI thread.
 */
int32_t ic_capture_settings(const uint8_t *path, uint32_t len, int8_t recording, ic_buf *out);

/* Apply one JSON operation to the capture store in the data directory and read
 * its preferences, commands and recent colors. "op" is read, preferences,
 * alias, shown, shortcut or color. A color from a disabled picker comes back
 * null and leaves history alone. Run off the UI thread.
 */
int32_t ic_capture_store(const uint8_t *path, uint32_t path_len, const uint8_t *json,
    uint32_t len, ic_buf *out);

/* Text capture rules. {"op":"languages"} keeps the supported language hints in
 * preference order. {"op":"order"} joins observations, whose bounds have a
 * top-left origin, in reading order. Input and output may reach 1 MiB.
 */
int32_t ic_capture_text(const uint8_t *json, uint32_t len, ic_buf *out);

/* Read the export stem and orphan status for a pending recording. */
int32_t ic_capture_recording_info(const uint8_t *json, uint32_t len, ic_buf *out);

typedef struct ic_display {
    ic_rect frame;
    double menu_bar_height;
    uint8_t built_in;
} ic_display;

/* Calculate the default resting pill. On success out_visible is 0 or 1.
 * out_frame is zeroed if there is no eligible display. Display geometry must
 * be finite and built_in must be 0 or 1. */
int32_t ic_pill_frame(const ic_display *displays, uint32_t count, ic_rect *out_frame,
                      uint8_t *out_visible);

/* Encode the UTF-8 argument bytes after "push", each followed by a NUL. The
 * result is the separate one-line v1 socket frame. IC_INVALID_UTF8,
 * IC_INVALID_ENVELOPE and IC_INTERNAL may return a UTF-8 diagnostic instead.
 * out_buf must hold no live buffer. Release either output with ic_buf_free. */
int32_t ic_push_frame(const uint8_t *args, uint32_t len, ic_buf *out_buf);

/* Update one native shell feature using a UTF-8 JSON object with "version"
 * (IC_NATIVE_SCHEMA_VERSION) and "kind". A missing or malformed version
 * returns IC_INVALID_ENVELOPE. An unsupported version returns
 * IC_UNSUPPORTED_VERSION. The request version also selects the snapshot
 * schema. Changing either JSON shape raises both version constants.
 * The input limit is 9 MiB. Output ownership and serial access are as for
 * ic_call and ic_drain. On macOS, starting system adapters binds native
 * updates and close for that handle to the main thread until the adapters stop. */
int32_t ic_native_update(ic_core *core, const uint8_t *json, uint32_t json_len, ic_buf *out_buf);

/*
 * Open duplicates a connected private Unix stream socket and sends Start.
 * The caller still owns fd and can close it when open returns. The nonzero job
 * ID identifies the conversation. Start data is smaller than IC_MAX_FRAME_BYTES.
 * Run open off the main thread. The Start write can wait for the worker.
 * Open clears out_worker on failure.
 *
 * One reader and one sender may overlap on a live handle. Answer names the
 * question sequence and reserves eight payload bytes for that sequence. Cancel
 * takes sequence 0 and no data. Close only after all calls have returned.
 *
 * Read returns IC_WORKER_CLOSED after the terminal reply. Premature EOF is an
 * error. Release each returned buffer with ic_buf_free, including empty buffers.
 */
int32_t ic_worker_open(int32_t fd, uint64_t job, uint8_t kind, const uint8_t *data,
                       uint32_t len, ic_worker **out_worker);
int32_t ic_worker_read(const ic_worker *worker, uint8_t *out_message, uint64_t *out_sequence,
                       ic_buf *out_buf);
int32_t ic_worker_send(const ic_worker *worker, uint8_t message, uint64_t question,
                       const uint8_t *data, uint32_t len);
int32_t ic_worker_close(ic_worker *worker);

/* Serve one inherited socket synchronously in a headless worker. Keep fd live
 * and close-on-exec throughout. A set tool-group flag asks the entry point to
 * terminate any remaining members of its own dedicated process group on exit. */
int32_t ic_worker_run(int32_t fd, uint8_t *out_tool_group);

/* Movie codec receives borrowed, NUL-terminated filesystem paths. Zero end means the whole movie. */
typedef int32_t (*ic_movie_codec)(const char *source, const char *output, double start, double end);
int32_t ic_worker_run_media(int32_t fd, uint8_t *out_tool_group, ic_movie_codec codec);

/* Stage a bounded completed result beside the absolute destination and publish
 * it atomically at that path. IC_WORKER_DESTINATION_EXISTS leaves an existing
 * file intact. A directory sync error can occur after the completed file is visible. */
int32_t ic_worker_publish(const uint8_t *path, uint32_t path_len,
                          const uint8_t *data, uint32_t len);

/* After a successful, reaped job, publish a synchronized regular file from
 * a host-owned staging directory on the destination volume. Returns
 * IC_WORKER_DESTINATION_EXISTS without overwriting an existing file.
 * A directory sync error can occur after the completed file is visible. */
int32_t ic_worker_publish_file(const uint8_t *stage, uint32_t stage_len,
                              const uint8_t *destination, uint32_t destination_len);

/* The JSON request is the Index Start data, including ICJ1 and newline.
 * Crawl synchronously in the authorized app process only after a worker access
 * denial. The optional cancel callback can run concurrently on crawl threads.
 * Its context stays live until the call returns. A nonzero callback result stops
 * the crawl with IC_WORKER_CANCELLED.
 *
 * Commit only after a successful worker or app crawl. The staged file and
 * destination must be siblings. The parent directory is synchronized after
 * rename. A sync error can occur after the replacement is visible.
 * Other platforms return IC_INTERNAL. */
typedef uint8_t (*ic_worker_index_cancel_fn)(void *context);
int32_t ic_worker_index_crawl(const uint8_t *request, uint32_t len,
                             ic_worker_index_cancel_fn cancelled, void *context);
int32_t ic_worker_index_commit(const uint8_t *request, uint32_t len,
                              const uint8_t *destination, uint32_t destination_len);

#ifdef __APPLE__
#define IC_SPEECH_BUSY (-14)
#define IC_DICTATION_PASTE 1
#define IC_DICTATION_COPY 2
#define IC_DICTATION_PASTE_AND_COPY 3

typedef struct ic_speech ic_speech;
typedef struct ic_dictation_target ic_dictation_target;

/* The app owns one speech handle. Open recovers Dictation volume and applies
 * the saved sharing preference. The paths are absolute filesystem bytes.
 * Close only after concurrent calls return. */
int32_t ic_speech_open(const uint8_t *data, uint32_t data_len,
                      const uint8_t *model, uint32_t model_len, ic_speech **out_speech);
int32_t ic_speech_close(ic_speech *speech);
/* Zero disables sharing. Enabling or changing the port binds IPv4 loopback.
 * The caller owns persistence of a new preference. */
int32_t ic_speech_listen(const ic_speech *speech, uint16_t port);
int32_t ic_speech_rotate_token(const ic_speech *speech);
/* Call off the main thread. The response is plain UTF-8, up to 1 MiB.
 * An empty successful result has null data and length zero. Release with ic_buf_free. */
int32_t ic_speech_download(const ic_speech *speech, const uint8_t *path, uint32_t len,
                           ic_buf *out_text);

/* Begin and deliver on the main thread. Begin reserves speech and captures the
 * paste target. The microphone caller must already have its app privacy grant.
 * PCM is mono 16 kHz Float32. A call may supply up to (IC_MAX_FRAME_BYTES - 8)/4
 * samples. out_capped becomes 1 on the block that reaches the capture limit.
 * Finish waits for the speech worker, so call off the main thread.
 * Cancel may overlap Finish. Deliver rechecks the session and target, and
 * consumes the target on success, including after Cancel. out_delivered has
 * bit 0 for paste and bit 1 for copy. Zero means no delivery. */
int32_t ic_dictation_begin(const ic_speech *speech, uint8_t destination, uint64_t *out_token,
                            ic_dictation_target **out_target);
int32_t ic_dictation_pcm(const ic_speech *speech, uint64_t token, const float *samples,
                          uint32_t count, uint8_t *out_capped);
int32_t ic_dictation_finish(const ic_speech *speech, uint64_t token);
int32_t ic_dictation_cancel(const ic_speech *speech, uint64_t token);
int32_t ic_dictation_deliver(const ic_speech *speech, ic_dictation_target *target,
                             uint8_t *out_delivered);
#endif

#ifdef __cplusplus
}
#endif

#endif
