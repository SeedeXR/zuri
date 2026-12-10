/* Drives the C API the way an engine plugin does. Built and run by tests/abi.rs. */
#include "zuri.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define CHECK(cond) do { if (!(cond)) { fprintf(stderr, "FAILED line %d: %s\n", __LINE__, #cond); return 1; } } while (0)
#define S(lit) lit, (sizeof(lit) - 1)

int main(int argc, char **argv) {
    CHECK(argc == 2);
    FILE *f = fopen(argv[1], "rb");
    CHECK(f);
    fseek(f, 0, SEEK_END);
    long len = ftell(f);
    fseek(f, 0, SEEK_SET);
    uint8_t *bytes = malloc((size_t)len);
    CHECK(fread(bytes, 1, (size_t)len, f) == (size_t)len);
    fclose(f);

    CHECK(zuri_abi_version() == 3);

    /* Errors are values, not crashes. */
    char err[256] = {0};
    CHECK(zuri_file_load((const uint8_t *)"nope", 4) == NULL);
    CHECK(zuri_last_error(err, sizeof err - 1) > 0 && strstr(err, "ZURI"));
    CHECK(zuri_instance_new(NULL, 0) == NULL);
    CHECK(!zuri_instance_advance(NULL, 0.1f));
    zuri_instance_free(NULL);
    zuri_file_free(NULL);

    ZuriFile *file = zuri_file_load(bytes, (size_t)len);
    CHECK(file);
    free(bytes);
    /* Its shader assets (none): the first id past the last. */
    CHECK(zuri_file_shader_count(file) == 0 && zuri_file_shader_id(file, 0) == UINT32_MAX && zuri_file_shader_count(NULL) == 0);
    /* An image not decoded (none here): no pixels. */
    CHECK(zuri_file_image_pixels(file, 12345, NULL, NULL) == NULL && zuri_file_image_pixels(NULL, 0, NULL, NULL) == NULL);
    /* Which scripts run (this file has none): the three choices, and no other; a key, and no NULL. */
    static const uint8_t key[32] = {7};
    CHECK(zuri_file_set_scripts(file, ZURI_SCRIPTS_SIGNED) && zuri_file_set_scripts(file, ZURI_SCRIPTS_OFF) && !zuri_file_set_scripts(file, 3));
    CHECK(zuri_file_set_scripts(file, ZURI_SCRIPTS_SOURCE) && zuri_file_trust_script_key(file, key) && !zuri_file_trust_script_key(file, NULL));
    CHECK(!zuri_file_set_scripts(NULL, ZURI_SCRIPTS_OFF) && !zuri_file_trust_script_key(NULL, key));
    CHECK(zuri_file_set_script_limits(file, 50, 4, 32) && !zuri_file_set_script_limits(file, 0, 4, 32) && !zuri_file_set_script_limits(file, 50, 4, 0));
    CHECK(zuri_file_set_script_limits(file, 200, 0, 64) && !zuri_file_set_script_limits(NULL, 200, 0, 64));
    CHECK(zuri_file_artboard_count(file) == 1);
    char name[64] = {0};
    CHECK(zuri_file_artboard_name(file, 0, name, sizeof name) == 6 && !strcmp(name, "Button"));
    CHECK(zuri_file_artboard_name(file, 0, NULL, 0) == 6); /* measuring */
    CHECK(zuri_instance_new(file, 7) == NULL);
    size_t image_len = 1; /* an id that is not an image asset has no bytes: NULL, length 0 */
    CHECK(zuri_file_image_bytes(file, ZURI_NONE, &image_len) == NULL && image_len == 0);

    ZuriInstance *inst = zuri_instance_new(file, 0);
    CHECK(inst);
    /* Sounds are read from the file, like images (and a sound is not an image). */
    size_t sound_len = 0;
    uint32_t sound = zuri_file_sound_id(file, 0);
    const uint8_t *encoded = zuri_file_sound_bytes(file, sound, &sound_len);
    CHECK(zuri_file_sound_count(file) == 1 && sound != UINT32_MAX && sound_len == 4 && !memcmp(encoded, "RIFF", 4));
    CHECK(zuri_file_image_bytes(file, sound, &sound_len) == NULL && sound_len == 0 && zuri_file_sound_id(file, 1) == UINT32_MAX);
    zuri_file_free(file); /* an instance keeps its file alive */
    CHECK(zuri_instance_width(inst) == 320.0f && zuri_instance_height(inst) == 160.0f);
    CHECK(zuri_instance_animation_count(inst) == 5 && zuri_instance_state_machine_count(inst) == 1);
    char fourth[16] = {0};
    CHECK(zuri_instance_property_count(inst, "", 0) == 5 && zuri_instance_property_name(inst, "", 0, 3, fourth, sizeof fourth) == 6 && !strcmp(fourth, "accent"));
    CHECK(zuri_instance_property_count(inst, "nobody", 6) == 0 && zuri_instance_property_name(inst, "nobody", 6, 0, NULL, 0) == 0);
    /* The type of each, by its place in the list. */
    CHECK(zuri_instance_property_type(inst, "", 0, 3) == ZURI_COLOR && zuri_instance_property_type(inst, "", 0, 5) == ZURI_NONE && zuri_instance_property_type(inst, "nobody", 6, 0) == ZURI_NONE);
    /* A path that is not UTF-8 is not the empty one, which is the instance's own artboard. */
    CHECK(zuri_instance_property_count(inst, "\xe9", 1) == 0 && zuri_instance_property_name(inst, "\xe9", 1, 0, NULL, 0) == 0);
    /* By name (or by a path into a nested artboard, of which this scene has none). */
    CHECK(zuri_instance_property_type_of(inst, "accent", 6) == ZURI_COLOR && zuri_instance_property_type_of(inst, "nobody/accent", 13) == ZURI_NONE);
    /* Only an enum has Options (examples/button.json has none): the calls are safe on any property. */
    CHECK(zuri_instance_property_option_count(inst, "accent", 6) == 0 && zuri_instance_property_option_name(inst, "accent", 6, 0, NULL, 0) == 0);
    CHECK(zuri_instance_play_state_machine(inst, 0) && !zuri_instance_play_state_machine(inst, 3));

    enum { W = 320, H = 160 };
    uint8_t *px = malloc(W * H * 4);
    CHECK(zuri_instance_advance(inst, 0.0f));
    CHECK(zuri_instance_render(inst, px, W, H, ZURI_FIT_CONTAIN, 0, false));
    const uint8_t *centre = px + (80 * W + 100) * 4;
    CHECK(centre[0] == 0x4f && centre[1] == 0x7c && centre[2] == 0xff && centre[3] == 0xff);

    /* Settles when idle. */
    bool active = true;
    for (int i = 0; i < 30; i++) active = zuri_instance_advance(inst, 1.0f / 60.0f);
    CHECK(!active);

    /* Data binding in, pointer in, events out. */
    CHECK(zuri_instance_set_color(inst, S("accent"), 0xffff3366u));
    CHECK(!zuri_instance_set_color(inst, S("missing"), 0));
    /* The error describes this failure, not an earlier one. */
    memset(err, 0, sizeof err);
    CHECK(zuri_last_error(err, sizeof err - 1) > 0 && strstr(err, "missing") && !strstr(err, "ZURI"));
    CHECK(zuri_abi_version() == ZURI_ABI_VERSION);
    uint32_t color = 0;
    CHECK(zuri_instance_get_color(inst, S("accent"), &color) && color == 0xffff3366u);
    /* The drag threshold is for Layouts that scroll (examples/button.json has none): safe on any scene, with any number. */
    zuri_instance_set_drag_threshold(inst, 4.0f);
    zuri_instance_set_drag_threshold(NULL, 4.0f);
    /* So is the wheel: with nothing there that scrolls, it is the host's own. */
    CHECK(!zuri_instance_wheel(inst, 160.0f, 80.0f, 0.0f, 10.0f) && !zuri_instance_wheel(NULL, 0.0f, 0.0f, 0.0f, 10.0f));
    CHECK(!zuri_instance_can_scroll(inst) && !zuri_instance_can_scroll(NULL));
    /* A second pointer and another button beside a press are not the scene's; the pointer that pressed, leaving, is. */
    CHECK(zuri_instance_pointer(inst, ZURI_POINTER_DOWN, 5, 5, 7, 0) && !zuri_instance_pointer(inst, ZURI_POINTER_DOWN, 160, 80, 8, 0));
    CHECK(!zuri_instance_pointer(inst, ZURI_POINTER_DOWN, 160, 80, 7, 2) && zuri_instance_pointer(inst, ZURI_POINTER_EXIT, 0, 0, 7, 0));
    CHECK(!zuri_instance_pointer(NULL, ZURI_POINTER_MOVE, 0, 0, 0, 0));
    zuri_instance_pointer(inst, ZURI_POINTER_MOVE, 160, 80, 0, 0);
    zuri_instance_pointer(inst, ZURI_POINTER_DOWN, 160, 80, 0, 0);
    zuri_instance_pointer(inst, ZURI_POINTER_UP, 160, 80, 0, 0);
    float clicks = 0;
    CHECK(zuri_instance_get_number(inst, S("clicks"), &clicks) && clicks == 1.0f);
    CHECK(zuri_instance_advance(inst, 1.0f / 60.0f));
    CHECK(zuri_instance_poll_events(inst) == 1);
    memset(name, 0, sizeof name);
    CHECK(zuri_instance_event_name(inst, 0, name, sizeof name) == 7 && !strcmp(name, "clicked"));
    /* It is the instance's own artboard that reported it, which has no path; and an event that was not polled has none. */
    CHECK(zuri_instance_event_from(inst, 0, NULL, 0) == 0 && zuri_instance_event_from(inst, 9, NULL, 0) == 0);
    /* (So a path made of it, "/" and a name is the name: the artboard's own property.) */
    CHECK(zuri_instance_get_number(inst, S("/clicks"), &clicks) && clicks == 1.0f);
    /* The event has a sound: the host is told which audio asset, and how loud. */
    float volume = 0;
    CHECK(zuri_instance_event_sound(inst, 0, &volume) == sound && volume == 0.5f);
    CHECK(zuri_instance_event_sound(inst, 0, NULL) == sound && zuri_instance_event_sound(inst, 1, &volume) == UINT32_MAX);
    /* Played once, at its own speed (it says no more); an event past those polled, the same. */
    float pitch = 0;
    CHECK(zuri_instance_event_sound_how(inst, 0, &pitch) == 0 && pitch == 1.0f);
    CHECK(zuri_instance_event_sound_how(inst, 9, NULL) == 0);
    /* And an address to open, in the same tab: the host is told, and opens it or not. */
    char url[32] = {0};
    uint32_t where = 9;
    CHECK(zuri_instance_event_url(inst, 0, url, sizeof url, &where) == 21 && !strcmp(url, "https://example.org/a") && where == 1);
    CHECK(zuri_instance_event_url(inst, 0, NULL, 0, NULL) == 21 && zuri_instance_event_url(inst, 1, url, sizeof url, &where) == 0 && where == 1);
    CHECK(zuri_instance_poll_events(inst) == 0);
    CHECK(zuri_instance_event_sound(inst, 0, &volume) == UINT32_MAX);
    /* No script has said anything (the file has none): nothing to read. */
    CHECK(zuri_instance_poll_script_messages(inst) == 0 && zuri_instance_script_message(inst, 0, url, sizeof url) == 0);

    CHECK(zuri_instance_render(inst, px, W, H, ZURI_FIT_CONTAIN, 0xff000000u, true));
    CHECK(centre[0] == 0xff && centre[1] == 0x33 && centre[2] == 0x66);
    CHECK(px[3] == 0xff); /* the background was applied */
    /* A key no Listener of the scene names: reported, and nothing reacts. */
    CHECK(!zuri_instance_key(inst, "q", 1, true) && !zuri_instance_key(NULL, "Enter", 5, true));
    CHECK(!zuri_instance_key(inst, "\xff", 1, true) && !zuri_instance_key(inst, NULL, 0, true)); /* not text, no name */
    /* No Focus in this scene: Tab finds nothing, nothing has focus; a NULL name clears it. */
    CHECK(!zuri_instance_focus_next(inst, false) && !zuri_instance_focus(inst, "a", 1) && zuri_instance_focus(inst, NULL, 0));
    CHECK(zuri_instance_focused(inst, NULL, 0) == 0 && !zuri_instance_focus_next(NULL, true) && zuri_instance_focused(NULL, NULL, 0) == 0);
    CHECK(!zuri_instance_focus_toward(inst, 1.0f, 0.0f) && !zuri_instance_focus_toward(NULL, 0.0f, 1.0f));
    /* A gamepad: one that never came is refused; one that came, and a change it has not, too;
     * no Listener here hears the one it has (false). */
    {
        float buttons[2] = {0}, axes[1] = {0}, value = 1.0f;
        bool axis = false;
        uint32_t at = 0, past = 5;
        CHECK(!zuri_instance_gamepad_update(inst, 7, &axis, &at, &value, 1));
        zuri_instance_gamepad_connected(inst, 7, true, buttons, 2, axes, 1);
        CHECK(!zuri_instance_gamepad_update(inst, 7, &axis, &at, &value, 1) && !zuri_instance_gamepad_update(inst, 7, &axis, &past, &value, 1));
        zuri_instance_gamepad_disconnected(inst, 7);
        CHECK(!zuri_instance_gamepad_update(inst, 7, &axis, &at, &value, 1));
    }
    /* No TextInput here: nothing is typed into, no key is taken, nothing is selected, no caret. */
    CHECK(!zuri_instance_typing(inst) && !zuri_instance_type_text(inst, "x", 1) && zuri_instance_selected_text(inst, NULL, 0) == 0);
    CHECK(!zuri_instance_edit_key(inst, "ArrowLeft", 9, 1, 8) && !zuri_instance_typing(NULL) && !zuri_instance_type_text(NULL, "x", 1));
    CHECK(!zuri_instance_caret(inst, NULL, NULL, NULL) && !zuri_instance_caret(NULL, NULL, NULL, NULL));
    /* Fit and alignment travel in one argument; values this runtime does not know fall back. */
    CHECK(zuri_instance_render(inst, px, W, H, ZURI_FIT_SCALE_DOWN | ZURI_ALIGN_BOTTOM_RIGHT, 0, false));
    CHECK(zuri_instance_render(inst, px, W, H, 0xffffu, 0, false));
    CHECK(!zuri_instance_render(inst, NULL, W, H, 0, 0, false));
    CHECK(!zuri_instance_render(inst, px, 0, H, 0, 0, false));

    /* A frame as a stream: its header is the frame's size, then how many fills, stops and runs
     * (each fill 28 words, each stop 2, each run 4), all within the bytes; none for a frame of
     * no size. */
    size_t stream_len = 0;
    const uint8_t *stream = zuri_instance_record(inst, W, H, ZURI_FIT_CONTAIN, &stream_len);
    uint32_t head[7];
    CHECK(stream != NULL && stream_len >= sizeof head);
    memcpy(head, stream, sizeof head);
    CHECK(head[0] == W && head[1] == H && head[2] > 0 && head[4] > 0 && 28 + ((size_t)head[2] * 28 + (size_t)head[3] * 2 + (size_t)head[4] * 4) * 4 <= stream_len);
    CHECK(zuri_instance_record(inst, 0, H, 0, &stream_len) == NULL && zuri_instance_record(inst, W, H, 0, NULL) == NULL);
    /* A shader paint the host draws on the GPU: said so for a size, not for none. */
    CHECK(zuri_instance_set_shader_drawn(inst, 0, 4, 4) && !zuri_instance_set_shader_drawn(inst, 0, 0, 4) && !zuri_instance_set_shader_drawn(NULL, 0, 4, 4));
    /* Models on the GPU (this file has none): no request, no corners. */
    ZuriModelRequest model;
    CHECK(zuri_instance_set_models_drawn(inst, true) && !zuri_instance_set_models_drawn(NULL, true));
    CHECK(zuri_instance_model_request_count(inst) == 0 && !zuri_instance_model_request(inst, 0, &model) && zuri_instance_model_corners(inst, 0) == NULL);
    CHECK(zuri_instance_set_models_drawn(inst, false));

    float view[6] = {2, 0, 0, 2, 0, 0}, box[4];
    CHECK(zuri_instance_render_view(inst, px, W, H, view, 0, false));
    uint32_t hit = zuri_instance_hit_test(inst, 320, 160); /* artboard (160, 80) at 2x */
    CHECK(hit != ZURI_NONE && zuri_instance_bounds(inst, hit, box) && box[0] < 160 && box[2] > 160);
    CHECK(zuri_instance_hit_test(inst, 2, 2) == ZURI_NONE);

    char declared[32] = {0};
    CHECK(zuri_instance_declared_event_count(inst) == 1 && zuri_instance_declared_event_name(inst, 0, declared, sizeof declared) == 7);
    CHECK(strcmp(declared, "clicked") == 0 && zuri_instance_declared_event_name(inst, 1, declared, sizeof declared) == 0);

    /* Read-back: property key 3 is "x"; the hit shape sits at the artboard's centre. */
    float x = 0;
    uint32_t argb = 0;
    CHECK(zuri_instance_get_property(inst, hit, 3, &x) && !zuri_instance_get_property(inst, ZURI_NONE, 3, &x));
    CHECK(!zuri_instance_get_property_color(inst, hit, 3, &argb)); /* x is not a color */
    CHECK(!zuri_instance_get_property(inst, hit, 65536 + 3, &x)); /* an out-of-range key is not key 3 */
    /* A state machine is playing: each layer reports its state, and there is nothing to seek. */
    CHECK(zuri_instance_layer_count(inst) > 0 && zuri_instance_layer_state(inst, 0) != ZURI_NONE);
    CHECK(zuri_instance_layer_state(inst, 99) == ZURI_NONE && !zuri_instance_seek(inst, 1.0f));
    CHECK(zuri_instance_play_animation(inst, 0) && zuri_instance_seek(inst, 0.5f) && zuri_instance_layer_count(inst) == 0);

    free(px);
    zuri_instance_free(inst);
    puts("OK");
    return 0;
}
