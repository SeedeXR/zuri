// The runtime's C ABI (crates/zuri-ffi/include/zuri.h), the functions the package uses, by
// dart:ffi. Handles are opaque pointers; strings go in as UTF-8 and a length, come out measured
// (cap 0) then read, with no terminator.
import 'dart:ffi';
import 'dart:io';

typedef Handle = Pointer<Void>;

/// Where the runtime is: ZURI_LIBRARY if set (tests on a desktop); on iOS and macOS linked into
/// the app (darwin/zuri.podspec keeps what is looked up); else the plugin's libzuri.so.
final _path = Platform.environment['ZURI_LIBRARY'];
final DynamicLibrary library = _path != null
    ? DynamicLibrary.open(_path!)
    : Platform.isIOS || Platform.isMacOS
        ? DynamicLibrary.process()
        : DynamicLibrary.open('libzuri.so');

final lastError = library.lookupFunction<Size Function(Pointer<Uint8>, Size), int Function(Pointer<Uint8>, int)>('zuri_last_error');

final fileLoad = library.lookupFunction<Handle Function(Pointer<Uint8>, Size), Handle Function(Pointer<Uint8>, int)>('zuri_file_load');
final fileFree = library.lookupFunction<Void Function(Handle), void Function(Handle)>('zuri_file_free');
final artboardCount = library.lookupFunction<Uint32 Function(Handle), int Function(Handle)>('zuri_file_artboard_count');
final artboardName = library.lookupFunction<Size Function(Handle, Uint32, Pointer<Uint8>, Size), int Function(Handle, int, Pointer<Uint8>, int)>('zuri_file_artboard_name');
final imageCount = library.lookupFunction<Uint32 Function(Handle), int Function(Handle)>('zuri_file_image_count');
final imageId = library.lookupFunction<Uint32 Function(Handle, Uint32), int Function(Handle, int)>('zuri_file_image_id');
final imageBytes = library.lookupFunction<Pointer<Uint8> Function(Handle, Uint32, Pointer<Size>), Pointer<Uint8> Function(Handle, int, Pointer<Size>)>('zuri_file_image_bytes');
final setImage = library.lookupFunction<Bool Function(Handle, Uint32, Uint32, Uint32, Pointer<Uint8>), bool Function(Handle, int, int, int, Pointer<Uint8>)>('zuri_file_set_image');

final instanceNew = library.lookupFunction<Handle Function(Handle, Uint32), Handle Function(Handle, int)>('zuri_instance_new');
final instanceFree = library.lookupFunction<Void Function(Handle), void Function(Handle)>('zuri_instance_free');
final autoplay = library.lookupFunction<Void Function(Handle), void Function(Handle)>('zuri_instance_autoplay');
final width = library.lookupFunction<Float Function(Handle), double Function(Handle)>('zuri_instance_width');
final height = library.lookupFunction<Float Function(Handle), double Function(Handle)>('zuri_instance_height');
final animationCount = library.lookupFunction<Uint32 Function(Handle), int Function(Handle)>('zuri_instance_animation_count');
final animationName = library.lookupFunction<Size Function(Handle, Uint32, Pointer<Uint8>, Size), int Function(Handle, int, Pointer<Uint8>, int)>('zuri_instance_animation_name');
final stateMachineCount = library.lookupFunction<Uint32 Function(Handle), int Function(Handle)>('zuri_instance_state_machine_count');
final stateMachineName = library.lookupFunction<Size Function(Handle, Uint32, Pointer<Uint8>, Size), int Function(Handle, int, Pointer<Uint8>, int)>('zuri_instance_state_machine_name');
final playAnimation = library.lookupFunction<Bool Function(Handle, Uint32), bool Function(Handle, int)>('zuri_instance_play_animation');
final playStateMachine = library.lookupFunction<Bool Function(Handle, Uint32), bool Function(Handle, int)>('zuri_instance_play_state_machine');
final advance = library.lookupFunction<Bool Function(Handle, Float), bool Function(Handle, double)>('zuri_instance_advance');
final setNumber = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Size, Float), bool Function(Handle, Pointer<Uint8>, int, double)>('zuri_instance_set_number');
final getNumber = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Size, Pointer<Float>), bool Function(Handle, Pointer<Uint8>, int, Pointer<Float>)>('zuri_instance_get_number');
final setColor = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Size, Uint32), bool Function(Handle, Pointer<Uint8>, int, int)>('zuri_instance_set_color');
final setString = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Size, Pointer<Uint8>, Size), bool Function(Handle, Pointer<Uint8>, int, Pointer<Uint8>, int)>('zuri_instance_set_string');
final getString = library.lookupFunction<Size Function(Handle, Pointer<Uint8>, Size, Pointer<Uint8>, Size), int Function(Handle, Pointer<Uint8>, int, Pointer<Uint8>, int)>('zuri_instance_get_string');
final fire = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Size), bool Function(Handle, Pointer<Uint8>, int)>('zuri_instance_fire');
final pointer = library.lookupFunction<Bool Function(Handle, Uint32, Float, Float, Uint32, Uint32), bool Function(Handle, int, double, double, int, int)>('zuri_instance_pointer');
final setDragThreshold = library.lookupFunction<Void Function(Handle, Float), void Function(Handle, double)>('zuri_instance_set_drag_threshold');
final canScroll = library.lookupFunction<Bool Function(Handle), bool Function(Handle)>('zuri_instance_can_scroll');
final pollEvents = library.lookupFunction<Uint32 Function(Handle), int Function(Handle)>('zuri_instance_poll_events');
final eventName = library.lookupFunction<Size Function(Handle, Uint32, Pointer<Uint8>, Size), int Function(Handle, int, Pointer<Uint8>, int)>('zuri_instance_event_name');
final render = library.lookupFunction<Bool Function(Handle, Pointer<Uint8>, Uint32, Uint32, Uint32, Uint32, Bool), bool Function(Handle, Pointer<Uint8>, int, int, int, int, bool)>('zuri_instance_render');
