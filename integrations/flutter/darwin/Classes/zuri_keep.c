// iOS and macOS: the runtime is a static library (ZuriC.xcframework, scripts/build-apple.sh),
// which a linker takes only the parts of that something refers to; dart:ffi looks the functions
// up by name at run time (DynamicLibrary.process()), which refers to none. So each one the
// package looks up (lib/src/bindings.dart, lib/zuri.dart) is referred to here, kept (`used`).
// scripts/verify-flutter.sh fails if this list and the lookups differ.
#define KEEP(f) extern void f(void); __attribute__((used)) static void (*const keep_##f)(void) = f;

KEEP(zuri_file_artboard_count)
KEEP(zuri_file_artboard_name)
KEEP(zuri_file_free)
KEEP(zuri_file_image_bytes)
KEEP(zuri_file_image_count)
KEEP(zuri_file_image_id)
KEEP(zuri_file_load)
KEEP(zuri_file_set_image)
KEEP(zuri_instance_advance)
KEEP(zuri_instance_animation_count)
KEEP(zuri_instance_animation_name)
KEEP(zuri_instance_autoplay)
KEEP(zuri_instance_event_name)
KEEP(zuri_instance_fire)
KEEP(zuri_instance_free)
KEEP(zuri_instance_get_number)
KEEP(zuri_instance_get_string)
KEEP(zuri_instance_height)
KEEP(zuri_instance_new)
KEEP(zuri_instance_play_animation)
KEEP(zuri_instance_play_state_machine)
KEEP(zuri_instance_pointer)
KEEP(zuri_instance_poll_events)
KEEP(zuri_instance_render)
KEEP(zuri_instance_set_color)
KEEP(zuri_instance_set_number)
KEEP(zuri_instance_set_string)
KEEP(zuri_instance_state_machine_count)
KEEP(zuri_instance_state_machine_name)
KEEP(zuri_instance_width)
KEEP(zuri_last_error)
