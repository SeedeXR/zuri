// The JNI shim over the runtime's C ABI (zuri.h) for com.seedexr.zuri.Native: each native method
// one call, handles as Java longs, strings as UTF-8 byte arrays (Java makes and reads the
// Strings: JNI's "modified UTF-8" is not UTF-8). Built by the Android library's CMake and, for the
// host tests, by scripts/verify-android.sh.
#include <jni.h>
#include <stdlib.h>

#include "zuri.h"

#define FN(name) Java_com_seedexr_zuri_Native_##name
#define FILE_OF(h) ((ZuriFile *)(intptr_t)(h))
#define INST(h) ((ZuriInstance *)(intptr_t)(h))

// A name or string the ABI writes out (measured, then read), as Java bytes.
typedef size_t (*Reader)(const void *handle, uint32_t index, char *buf, size_t cap);

static jbyteArray bytes_of(JNIEnv *env, const char *at, size_t len) {
    jbyteArray out = (*env)->NewByteArray(env, (jsize)len);
    if (out && len) (*env)->SetByteArrayRegion(env, out, 0, (jsize)len, (const jbyte *)at);
    return out;
}

static jbyteArray read_text(JNIEnv *env, Reader read, const void *handle, uint32_t index) {
    size_t len = read(handle, index, NULL, 0);
    char *buf = len ? malloc(len) : NULL;
    if (len && !buf) return NULL;
    if (len) read(handle, index, buf, len);
    jbyteArray out = bytes_of(env, buf, len);
    free(buf);
    return out;
}

// (Each ABI reader as a Reader: their handles differ only in type.)
static size_t artboard_name(const void *h, uint32_t i, char *b, size_t c) { return zuri_file_artboard_name(h, i, b, c); }
static size_t animation_name(const void *h, uint32_t i, char *b, size_t c) { return zuri_instance_animation_name(h, i, b, c); }
static size_t state_machine_name(const void *h, uint32_t i, char *b, size_t c) { return zuri_instance_state_machine_name(h, i, b, c); }
static size_t event_name(const void *h, uint32_t i, char *b, size_t c) { return zuri_instance_event_name(h, i, b, c); }
static size_t last_error(const void *h, uint32_t i, char *b, size_t c) { (void)h; (void)i; return zuri_last_error(b, c); }

JNIEXPORT jbyteArray JNICALL FN(lastError)(JNIEnv *env, jclass c) { (void)c; return read_text(env, last_error, NULL, 0); }

JNIEXPORT jlong JNICALL FN(fileLoad)(JNIEnv *env, jclass c, jbyteArray data) {
    (void)c;
    jsize len = (*env)->GetArrayLength(env, data);
    jbyte *bytes = (*env)->GetByteArrayElements(env, data, NULL);
    ZuriFile *file = bytes ? zuri_file_load((const uint8_t *)bytes, (size_t)len) : NULL;
    if (bytes) (*env)->ReleaseByteArrayElements(env, data, bytes, JNI_ABORT);
    return (jlong)(intptr_t)file;
}

JNIEXPORT void JNICALL FN(fileFree)(JNIEnv *env, jclass c, jlong file) { (void)env; (void)c; zuri_file_free(FILE_OF(file)); }
JNIEXPORT jint JNICALL FN(artboardCount)(JNIEnv *env, jclass c, jlong file) { (void)env; (void)c; return (jint)zuri_file_artboard_count(FILE_OF(file)); }
JNIEXPORT jbyteArray JNICALL FN(artboardName)(JNIEnv *env, jclass c, jlong file, jint i) { (void)c; return read_text(env, artboard_name, FILE_OF(file), (uint32_t)i); }
JNIEXPORT jint JNICALL FN(imageCount)(JNIEnv *env, jclass c, jlong file) { (void)env; (void)c; return (jint)zuri_file_image_count(FILE_OF(file)); }
JNIEXPORT jint JNICALL FN(imageId)(JNIEnv *env, jclass c, jlong file, jint i) { (void)env; (void)c; return (jint)zuri_file_image_id(FILE_OF(file), (uint32_t)i); }

JNIEXPORT jbyteArray JNICALL FN(imageBytes)(JNIEnv *env, jclass c, jlong file, jint id) {
    (void)c;
    size_t len = 0;
    const uint8_t *at = zuri_file_image_bytes(FILE_OF(file), (uint32_t)id, &len);
    return at ? bytes_of(env, (const char *)at, len) : NULL;
}

JNIEXPORT jboolean JNICALL FN(setImage)(JNIEnv *env, jclass c, jlong file, jint id, jint w, jint h, jbyteArray rgba) {
    (void)c;
    // (Sizes from Java are signed: a negative one, or a product past an int, would pass a 32-bit check.)
    if (w <= 0 || h <= 0 || (int64_t)(*env)->GetArrayLength(env, rgba) != (int64_t)w * h * 4) return JNI_FALSE;
    jbyte *px = (*env)->GetByteArrayElements(env, rgba, NULL);
    if (!px) return JNI_FALSE;
    bool ok = zuri_file_set_image(FILE_OF(file), (uint32_t)id, (uint32_t)w, (uint32_t)h, (const uint8_t *)px);
    (*env)->ReleaseByteArrayElements(env, rgba, px, JNI_ABORT);
    return ok;
}

JNIEXPORT jlong JNICALL FN(instanceNew)(JNIEnv *env, jclass c, jlong file, jint artboard) {
    (void)env; (void)c;
    ZuriInstance *inst = zuri_instance_new(FILE_OF(file), (uint32_t)artboard);
    if (inst) zuri_instance_autoplay(inst);
    return (jlong)(intptr_t)inst;
}

JNIEXPORT void JNICALL FN(instanceFree)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; zuri_instance_free(INST(inst)); }
JNIEXPORT jfloat JNICALL FN(width)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return zuri_instance_width(INST(inst)); }
JNIEXPORT jfloat JNICALL FN(height)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return zuri_instance_height(INST(inst)); }
JNIEXPORT jint JNICALL FN(animationCount)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return (jint)zuri_instance_animation_count(INST(inst)); }
JNIEXPORT jbyteArray JNICALL FN(animationName)(JNIEnv *env, jclass c, jlong inst, jint i) { (void)c; return read_text(env, animation_name, INST(inst), (uint32_t)i); }
JNIEXPORT jint JNICALL FN(stateMachineCount)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return (jint)zuri_instance_state_machine_count(INST(inst)); }
JNIEXPORT jbyteArray JNICALL FN(stateMachineName)(JNIEnv *env, jclass c, jlong inst, jint i) { (void)c; return read_text(env, state_machine_name, INST(inst), (uint32_t)i); }
JNIEXPORT jboolean JNICALL FN(playAnimation)(JNIEnv *env, jclass c, jlong inst, jint i) { (void)env; (void)c; return zuri_instance_play_animation(INST(inst), (uint32_t)i); }
JNIEXPORT jboolean JNICALL FN(playStateMachine)(JNIEnv *env, jclass c, jlong inst, jint i) { (void)env; (void)c; return zuri_instance_play_state_machine(INST(inst), (uint32_t)i); }
JNIEXPORT jboolean JNICALL FN(advance)(JNIEnv *env, jclass c, jlong inst, jfloat dt) { (void)env; (void)c; return zuri_instance_advance(INST(inst), dt); }

// A name or path in, as UTF-8 bytes: the body runs with `n` and `nl`.
#define WITH_NAME(env, name, body)                                          \
    jsize nl = (*env)->GetArrayLength(env, name);                           \
    jbyte *n = (*env)->GetByteArrayElements(env, name, NULL);               \
    if (!n) return 0;                                                       \
    body;                                                                   \
    (*env)->ReleaseByteArrayElements(env, name, n, JNI_ABORT);

JNIEXPORT jboolean JNICALL FN(setNumber)(JNIEnv *env, jclass c, jlong inst, jbyteArray name, jfloat v) {
    (void)c; bool ok;
    WITH_NAME(env, name, ok = zuri_instance_set_number(INST(inst), (const char *)n, (size_t)nl, v));
    return ok;
}

JNIEXPORT jboolean JNICALL FN(setColor)(JNIEnv *env, jclass c, jlong inst, jbyteArray name, jint argb) {
    (void)c; bool ok;
    WITH_NAME(env, name, ok = zuri_instance_set_color(INST(inst), (const char *)n, (size_t)nl, (uint32_t)argb));
    return ok;
}

JNIEXPORT jboolean JNICALL FN(setString)(JNIEnv *env, jclass c, jlong inst, jbyteArray name, jbyteArray value) {
    (void)c; bool ok = false;
    WITH_NAME(env, name, {
        jsize vl = (*env)->GetArrayLength(env, value);
        jbyte *v = (*env)->GetByteArrayElements(env, value, NULL);
        if (v) {
            ok = zuri_instance_set_string(INST(inst), (const char *)n, (size_t)nl, (const char *)v, (size_t)vl);
            (*env)->ReleaseByteArrayElements(env, value, v, JNI_ABORT);
        }
    });
    return ok;
}

JNIEXPORT jboolean JNICALL FN(fire)(JNIEnv *env, jclass c, jlong inst, jbyteArray name) {
    (void)c; bool ok;
    WITH_NAME(env, name, ok = zuri_instance_fire(INST(inst), (const char *)n, (size_t)nl));
    return ok;
}

// A number's value in out[0]; false where there is none.
JNIEXPORT jboolean JNICALL FN(getNumber)(JNIEnv *env, jclass c, jlong inst, jbyteArray name, jfloatArray out) {
    (void)c; bool ok; float v = 0;
    WITH_NAME(env, name, ok = zuri_instance_get_number(INST(inst), (const char *)n, (size_t)nl, &v));
    if (ok) (*env)->SetFloatArrayRegion(env, out, 0, 1, &v);
    return ok;
}

JNIEXPORT jbyteArray JNICALL FN(getString)(JNIEnv *env, jclass c, jlong inst, jbyteArray name) {
    (void)c; jbyteArray out = NULL;
    WITH_NAME(env, name, {
        size_t len = zuri_instance_get_string(INST(inst), (const char *)n, (size_t)nl, NULL, 0);
        char *buf = len ? malloc(len) : NULL;
        if (len && buf) zuri_instance_get_string(INST(inst), (const char *)n, (size_t)nl, buf, len);
        out = bytes_of(env, buf, buf ? len : 0);
        free(buf);
    });
    return out;
}

JNIEXPORT jboolean JNICALL FN(pointer)(JNIEnv *env, jclass c, jlong inst, jint kind, jfloat x, jfloat y) {
    (void)env; (void)c;
    return zuri_instance_pointer(INST(inst), (uint32_t)kind, x, y, 0, 0);
}

JNIEXPORT void JNICALL FN(setDragThreshold)(JNIEnv *env, jclass c, jlong inst, jfloat pixels) {
    (void)env; (void)c;
    zuri_instance_set_drag_threshold(INST(inst), pixels);
}

JNIEXPORT jboolean JNICALL FN(canScroll)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return zuri_instance_can_scroll(INST(inst)); }

JNIEXPORT jint JNICALL FN(pollEvents)(JNIEnv *env, jclass c, jlong inst) { (void)env; (void)c; return (jint)zuri_instance_poll_events(INST(inst)); }
JNIEXPORT jbyteArray JNICALL FN(eventName)(JNIEnv *env, jclass c, jlong inst, jint i) { (void)c; return read_text(env, event_name, INST(inst), (uint32_t)i); }

// Its picture into `rgba` (width * height * 4 bytes, rows from the top), premultiplied: what an
// Android Bitmap of ARGB_8888 holds, byte for byte. (Drawn straight into the Java array, held
// "critical": no copy of the frame each way; the runtime calls back into nothing meanwhile.)
JNIEXPORT jboolean JNICALL FN(render)(JNIEnv *env, jclass c, jlong inst, jbyteArray rgba, jint w, jint h, jint fit) {
    (void)c;
    if (w <= 0 || h <= 0 || (*env)->GetArrayLength(env, rgba) != (jsize)w * h * 4) return JNI_FALSE;
    jbyte *px = (*env)->GetPrimitiveArrayCritical(env, rgba, NULL);
    if (!px) return JNI_FALSE;
    bool ok = zuri_instance_render(INST(inst), (uint8_t *)px, (uint32_t)w, (uint32_t)h, (uint32_t)fit, 0, true);
    (*env)->ReleasePrimitiveArrayCritical(env, rgba, px, 0);
    return ok;
}
