/// Zuri for Flutter: play `.zur` files (state machines, data binding, pointer input, events) over
/// the runtime's C ABI, and show them with [ZuriWidget].
library;

import 'dart:convert';
import 'dart:ffi';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:ffi/ffi.dart';

import 'src/bindings.dart' as c;

export 'src/widget.dart';

/// How the artboard is scaled into the picture (`ZURI_FIT_*`, in order).
enum ZuriFit { contain, cover, fill, none, width, height, scaleDown }

/// Where the artboard sits in the room left over (`ZURI_ALIGN_*`, in order).
enum ZuriAlignment { center, topLeft, topCenter, topRight, centerLeft, centerRight, bottomLeft, bottomCenter, bottomRight }

/// A pointer's event (`ZURI_POINTER_*`, in order).
enum ZuriPointer { move, down, up, exit }

/// What the runtime said went wrong (`zuri_last_error`).
class ZuriException implements Exception {
  ZuriException(String what) : message = '$what: ${_text(c.lastError)}';
  final String message;
  @override
  String toString() => message;
}

/// A string the C ABI writes out: measured (cap 0), then read; no terminator.
String _text(int Function(Pointer<Uint8>, int) read) {
  final count = read(nullptr, 0);
  if (count == 0) return '';
  final buffer = calloc<Uint8>(count);
  try {
    read(buffer, count);
    return utf8.decode(buffer.asTypedList(count));
  } finally {
    calloc.free(buffer);
  }
}

/// Bytes passed in, for the call alone.
T _withBytes<T>(List<int> bytes, T Function(Pointer<Uint8>, int) body) {
  final buffer = calloc<Uint8>(math.max(bytes.length, 1));
  try {
    buffer.asTypedList(bytes.length).setAll(0, bytes);
    return body(buffer, bytes.length);
  } finally {
    calloc.free(buffer);
  }
}

T _withName<T>(String name, T Function(Pointer<Uint8>, int) body) => _withBytes(utf8.encode(name), body);

final _freeFile = NativeFinalizer(c.library.lookup('zuri_file_free'));
final _freeInstance = NativeFinalizer(c.library.lookup('zuri_instance_free'));

/// A loaded `.zur` file, its images decoded by Flutter. Freed when it is no longer reachable (an
/// instance keeps its file), or at [dispose].
class ZuriFile implements Finalizable {
  ZuriFile._(this._handle) {
    _freeFile.attach(this, _handle, detach: this);
  }

  Pointer<Void> _handle;

  /// Loads a `.zur` file's bytes and decodes its images (one that does not decode stays undrawn).
  static Future<ZuriFile> load(Uint8List bytes) async {
    final handle = _withBytes(bytes, c.fileLoad);
    if (handle == nullptr) throw ZuriException('cannot load the file');
    final file = ZuriFile._(handle);
    for (var index = 0; index < c.imageCount(handle); index++) {
      await file._decode(c.imageId(handle, index));
    }
    return file;
  }

  // (Handed back straight, as the runtime takes them: it premultiplies.)
  Future<void> _decode(int id) async {
    final length = calloc<Size>();
    final at = c.imageBytes(_handle, id, length);
    final bytes = at == nullptr ? null : Uint8List.fromList(at.asTypedList(length.value));
    calloc.free(length);
    if (bytes == null) return;
    try {
      final codec = await ui.instantiateImageCodec(bytes);
      final image = (await codec.getNextFrame()).image;
      final rgba = await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba);
      if (rgba != null) {
        _withBytes(rgba.buffer.asUint8List(), (pixels, _) => c.setImage(_handle, id, image.width, image.height, pixels));
      }
      image.dispose();
      codec.dispose();
    } on Exception {
      // (Not an image Flutter decodes: left undrawn.)
    }
  }

  /// Its artboards' names, in order.
  List<String> get artboards => [for (var i = 0; i < c.artboardCount(_handle); i++) _text((b, n) => c.artboardName(_handle, i, b, n))];

  /// Frees it now; its instances must be disposed first.
  void dispose() {
    _freeFile.detach(this);
    c.fileFree(_handle);
    _handle = nullptr;
  }
}

/// A playing artboard: animations or state machines, view-model properties, pointer input,
/// events, and its picture. Use it from one isolate.
class ZuriInstance implements Finalizable {
  /// An instance of the artboard at [artboard], playing what the file says plays first.
  ZuriInstance(this.file, {int artboard = 0}) : _handle = c.instanceNew(file._handle, artboard) {
    if (_handle == nullptr) throw ZuriException('cannot make artboard $artboard');
    _freeInstance.attach(this, _handle, detach: this);
    c.autoplay(_handle);
  }

  /// The file it plays (kept: the instance reads it).
  final ZuriFile file;
  Pointer<Void> _handle;

  ui.Size get size => ui.Size(c.width(_handle), c.height(_handle));

  List<String> get animations => [for (var i = 0; i < c.animationCount(_handle); i++) _text((b, n) => c.animationName(_handle, i, b, n))];

  List<String> get stateMachines => [for (var i = 0; i < c.stateMachineCount(_handle); i++) _text((b, n) => c.stateMachineName(_handle, i, b, n))];

  /// Plays the animation or state machine of that name instead; false where there is none.
  bool playAnimation(String name) {
    final at = animations.indexOf(name);
    return at >= 0 && c.playAnimation(_handle, at);
  }

  bool playStateMachine(String name) {
    final at = stateMachines.indexOf(name);
    return at >= 0 && c.playStateMachine(_handle, at);
  }

  /// Moves it on by [seconds]; whether the picture changed.
  bool advance(double seconds) => c.advance(_handle, seconds);

  // View-model properties, by name or path ("card/title"): false where there is none of that type.
  bool setNumber(String name, double value) => _withName(name, (n, l) => c.setNumber(_handle, n, l, value));
  bool setBool(String name, bool value) => setNumber(name, value ? 1 : 0);
  bool setString(String name, String value) => _withName(name, (n, l) => _withBytes(utf8.encode(value), (v, vl) => c.setString(_handle, n, l, v, vl)));

  /// A color as 0xAARRGGBB (a Flutter `Color.value`).
  bool setColor(String name, int argb) => _withName(name, (n, l) => c.setColor(_handle, n, l, argb));
  bool fire(String name) => _withName(name, (n, l) => c.fire(_handle, n, l));

  /// A number's (or a bool's, 0 or 1) value; null where there is none.
  double? number(String name) {
    final out = calloc<Float>();
    try {
      return _withName(name, (n, l) => c.getNumber(_handle, n, l, out)) ? out.value : null;
    } finally {
      calloc.free(out);
    }
  }

  String string(String name) => _withName(name, (n, l) => _text((b, cap) => c.getString(_handle, n, l, b, cap)));

  /// A pointer's event at ([x], [y]), in pixels of the last render, y down; whether it was the scene's.
  bool pointer(ZuriPointer kind, double x, double y) => c.pointer(_handle, kind.index, x, y, 0, 0);

  /// How far, in pixels of the last render, a press goes before it scrolls a Layout and is no tap: 8 until set.
  void setDragThreshold(double pixels) => c.setDragThreshold(_handle, pixels);

  /// Whether it has a Layout that scrolls, in it or nested in it.
  bool get canScroll => c.canScroll(_handle);

  /// The events fired since the last poll, by name.
  List<String> pollEvents() {
    final count = c.pollEvents(_handle);
    return [for (var i = 0; i < count; i++) _text((b, n) => c.eventName(_handle, i, b, n))];
  }

  /// Its picture at [width] by [height] pixels, drawn on the CPU: RGBA, premultiplied, rows from
  /// the top (a copy); null where it cannot be drawn.
  // ponytail: the CPU's picture each frame, as the engines began; a GPU compositor when a profile asks.
  Uint8List? render(int width, int height, {ZuriFit fit = ZuriFit.contain, ZuriAlignment alignment = ZuriAlignment.center}) {
    if (width <= 0 || height <= 0) return null;
    // (Native memory for the call alone: a picture outlives it in Dart's.)
    final bytes = width * height * 4;
    final pixels = malloc<Uint8>(bytes);
    try {
      final drawn = c.render(_handle, pixels, width, height, fit.index | alignment.index << 8, 0, true);
      return drawn ? Uint8List.fromList(pixels.asTypedList(bytes)) : null;
    } finally {
      malloc.free(pixels);
    }
  }

  /// Frees it now.
  void dispose() {
    _freeInstance.detach(this);
    c.instanceFree(_handle);
    _handle = nullptr;
  }
}
