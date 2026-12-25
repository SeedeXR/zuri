import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart' show GestureDisposition, OneSequenceGestureRecognizer, kPrimaryButton;
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';

import '../zuri.dart';

/// Plays an instance: advanced each frame (a Ticker: muted where the route is not seen), drawn at
/// the screen's pixels; a pointer's press and a mouse's hover go to its state machine; [onEvent]
/// hears its events. In a list that scrolls, a drag is the scene's where the scene scrolls itself,
/// and else the list's: the press is then taken from the scene.
class ZuriWidget extends StatefulWidget {
  const ZuriWidget(this.instance, {super.key, this.fit = ZuriFit.contain, this.alignment = ZuriAlignment.center, this.onEvent});

  final ZuriInstance instance;
  final ZuriFit fit;
  final ZuriAlignment alignment;
  final void Function(String name)? onEvent;

  @override
  State<ZuriWidget> createState() => _ZuriWidgetState();
}

class _ZuriWidgetState extends State<ZuriWidget> with SingleTickerProviderStateMixin {
  late final Ticker _ticker;
  Duration? _last;
  ui.Image? _image;
  Size _size = Size.zero;
  double _ratio = 1;
  bool _dirty = true, _drawing = false;

  /// The pointer of the open press, or null: the scene has one pointer.
  int? _pressing;

  /// Where it went down, and how far it goes before it is a drag, in points.
  Offset _from = Offset.zero;
  double _slop = 10;

  @override
  void initState() {
    super.initState();
    _ticker = createTicker(_tick)..start();
  }

  @override
  void didUpdateWidget(ZuriWidget old) {
    super.didUpdateWidget(old);
    if (old.instance != widget.instance) {
      _leave(old.instance);
      _dirty = true;
    }
    _dirty |= old.fit != widget.fit || old.alignment != widget.alignment;
  }

  @override
  void dispose() {
    _leave(widget.instance);
    _ticker.dispose();
    _image?.dispose();
    super.dispose();
  }

  void _tick(Duration now) {
    // (At most a tenth of a second a frame: a pause does not leap the scene on.)
    final seconds = _last == null ? 0.0 : math.min((now - _last!).inMicroseconds / 1e6, 0.1);
    _last = now;
    _dirty |= widget.instance.advance(seconds);
    // (Polled each frame, heard or not: the runtime keeps what is not polled.)
    for (final name in widget.instance.pollEvents()) {
      widget.onEvent?.call(name);
    }
    _draw();
  }

  /// Its picture at the widget's pixels, made an image (one at a time: decoding is asynchronous).
  void _draw() {
    final width = (_size.width * _ratio).round(), height = (_size.height * _ratio).round();
    if (!_dirty || _drawing || width <= 0 || height <= 0) return;
    final pixels = widget.instance.render(width, height, fit: widget.fit, alignment: widget.alignment);
    if (pixels == null) return;
    _dirty = false;
    _drawing = true;
    ui.decodeImageFromPixels(pixels, width, height, ui.PixelFormat.rgba8888, (image) {
      _drawing = false;
      if (!mounted) {
        image.dispose();
        return;
      }
      setState(() {
        _image?.dispose();
        _image = image;
      });
    });
  }

  // (In pixels of the last render, as the runtime takes them: the widget's points times the ratio.)
  void _pointer(ZuriPointer kind, Offset at) {
    widget.instance.pointer(kind, at.dx * _ratio, at.dy * _ratio);
    _dirty = true;
  }

  /// The pointer leaves: a press still open ends there (the runtime needs an up or a leaving for
  /// every down), and a hover is left. (Said when nothing is there too: the runtime ignores it.)
  void _leave(ZuriInstance instance) {
    instance.pointer(ZuriPointer.exit, 0, 0);
    _pressing = null;
    _dirty = true;
  }

  /// Whether the open press is a drag that scrolls the scene, and no list around it.
  // ponytail: wherever on the scene, and whichever way it goes; by the Layout and its axis, if a
  // scene that scrolls down is wanted in pages that turn sideways (the C ABI would have to say it).
  bool _claims(PointerEvent event) => event.pointer == _pressing && (event.position - _from).distance > _slop && widget.instance.canScroll;

  @override
  Widget build(BuildContext context) {
    final ratio = MediaQuery.devicePixelRatioOf(context);
    // (No further than a list around it lets a finger go: at the same move, it is asked first.)
    final slop = math.min(10.0, MediaQuery.maybeGestureSettingsOf(context)?.touchSlop ?? 10.0);
    return LayoutBuilder(builder: (context, constraints) {
      // (Unbounded, in a scroll view say: the artboard's own size, as far as it may be.)
      final size = constraints.hasBoundedWidth && constraints.hasBoundedHeight ? constraints.biggest : constraints.constrain(widget.instance.size);
      if (size != _size || ratio != _ratio) {
        _size = size;
        _ratio = ratio;
        _dirty = true;
      }
      final scene = Listener(
        onPointerDown: (event) {
          // (A mouse's other buttons are not the scene's.)
          if (_pressing != null || event.buttons & kPrimaryButton == 0) return;
          _pressing = event.pointer;
          // (A finger wanders more than a mouse, before it scrolls.)
          _from = event.position;
          _slop = event.kind == ui.PointerDeviceKind.mouse ? 4 : slop;
          widget.instance.setDragThreshold(_slop * _ratio);
          _pointer(ZuriPointer.down, event.localPosition);
        },
        onPointerMove: (event) {
          if (event.pointer == _pressing) _pointer(ZuriPointer.move, event.localPosition);
        },
        onPointerUp: (event) {
          if (event.pointer != _pressing) return;
          _pressing = null;
          _pointer(ZuriPointer.up, event.localPosition);
          // (A finger does not hover: gone when it lifts, the scene's hovers left; so is a mouse
          // let go outside.)
          if (event.kind != ui.PointerDeviceKind.mouse || !_size.contains(event.localPosition)) _pointer(ZuriPointer.exit, event.localPosition);
        },
        onPointerCancel: (event) {
          if (event.pointer == _pressing) _leave(widget.instance);
        },
        onPointerHover: (event) => _pointer(ZuriPointer.move, event.localPosition),
        child: MouseRegion(
          // (A mouse that is pressed drags on outside, as a finger does.)
          onExit: (event) {
            if (_pressing == null) _leave(widget.instance);
          },
          child: RawImage(image: _image, width: size.width, height: size.height, fit: BoxFit.fill),
        ),
      );
      return RawGestureDetector(
        excludeFromSemantics: true,
        gestures: {
          _Drag: GestureRecognizerFactoryWithHandlers<_Drag>(
            () => _Drag(_claims, (pointer) {
              if (pointer == _pressing) _leave(widget.instance);
            }),
            (_) {},
          ),
        },
        child: scene,
      );
    });
  }
}

/// The scene's part in who a press belongs to (Flutter's gesture arena): it takes one that
/// [claims] says is its own, and hears of one that another took. A tap it leaves to who is
/// around it, who hears it with the scene.
class _Drag extends OneSequenceGestureRecognizer {
  _Drag(this.claims, this.lost);

  final bool Function(PointerEvent event) claims;
  final void Function(int pointer) lost;

  @override
  void handleEvent(PointerEvent event) {
    // (Of that pointer alone: another finger's is another press.)
    if (event is PointerMoveEvent && claims(event)) resolvePointer(event.pointer, GestureDisposition.accepted);
    if (event is PointerUpEvent || event is PointerCancelEvent) resolvePointer(event.pointer, GestureDisposition.rejected);
    stopTrackingIfPointerNoLongerDown(event);
  }

  @override
  void rejectGesture(int pointer) => lost(pointer);

  @override
  void didStopTrackingLastPointer(int pointer) {}

  @override
  String get debugDescription => 'zuri drag';
}
