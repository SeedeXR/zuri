// The Flutter package on the host (`flutter test` with ZURI_LIBRARY, the runtime built for it):
// the Swift and Android libraries' tests again, and the widget. Fixtures by
// scripts/build-engine-scenes.sh.
import 'dart:async';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart' show DeviceGestureSettings, kPrimaryButton, kSecondaryButton;
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:zuri/zuri.dart';

Future<ZuriInstance> instance(String name) async => ZuriInstance(await ZuriFile.load(File('test/fixtures/$name.zur').readAsBytesSync()));

List<int> pixel(Uint8List rgba, int width, int x, int y) => rgba.sublist((y * width + x) * 4, (y * width + x) * 4 + 4);

const blue = [0x4f, 0x7c, 0xff, 0xff];

void main() {
  // (dart:ui decodes the images, in plain tests too.)
  TestWidgetsFlutterBinding.ensureInitialized();

  test('a file lists what it has', () async {
    final button = await instance('button');
    expect(button.file.artboards, ['Button']);
    expect(button.size, const ui.Size(320, 160));
    expect(button.animations, ['idle', 'hover', 'press', 'tick', 'untick']);
    expect(button.stateMachines, ['Button']);
  });

  test('a bad file says why', () async {
    await expectLater(ZuriFile.load(Uint8List.fromList('not a zur'.codeUnits)),
        throwsA(isA<ZuriException>().having((e) => e.message, 'message', allOf(startsWith('cannot load the file: '), hasLength(greaterThan(22))))));
  });

  test('it renders the pixels the CPU draws', () async {
    final button = await instance('button');
    button.advance(0);
    final px = button.render(320, 160)!;
    expect(pixel(px, 320, 100, 80), blue, reason: "the button's body");
    expect(pixel(px, 320, 2, 2), [0x0f, 0x12, 0x20, 0xff], reason: "the artboard's own fill");
    final corner = button.render(640, 320, fit: ZuriFit.none, alignment: ZuriAlignment.bottomRight)!;
    expect(pixel(corner, 640, 100, 80)[3], 0);
    expect(pixel(corner, 640, 420, 240), blue);
  });

  test('images are decoded the right way up, and premultiplied once', () async {
    final image = await instance('image');
    image.advance(0);
    final px = image.render(64, 64)!;
    expect(pixel(px, 64, 32, 8), [255, 0, 0, 255]);
    expect(pixel(px, 64, 32, 56), [0, 0, 255, 255]);
    // Red at half alpha: (128, 0, 0, 128) premultiplied once; twice it would be (64, 0, 0, 128).
    final translucent = await instance('translucent');
    translucent.advance(0);
    final red = pixel(translucent.render(16, 16)!, 16, 8, 8);
    expect(red[3], 128);
    expect((red[0] - 128).abs(), lessThanOrEqualTo(1), reason: '$red');
  });

  test('a click fires its event and counts', () async {
    final button = await instance('button');
    button.advance(0);
    button.render(320, 160);
    expect(button.pointer(ZuriPointer.move, 160, 80) && button.pointer(ZuriPointer.down, 160, 80) && button.pointer(ZuriPointer.up, 160, 80), isTrue);
    button.advance(1 / 60);
    expect(button.pollEvents(), ['clicked']);
    expect(button.number('clicks'), 1);
    expect(button.pollEvents(), isEmpty);
  });

  test('a property set changes the picture', () async {
    final button = await instance('button');
    expect(button.setColor('accent', 0xffff3366), isTrue);
    expect(button.setNumber('accent', 1) || button.setNumber('nothing', 1), isFalse);
    expect(button.number('nothing'), isNull);
    button.advance(0);
    expect(pixel(button.render(320, 160)!, 320, 100, 80), [0xff, 0x33, 0x66, 0xff]);
    expect(button.playAnimation('tick') && !button.playAnimation('nothing'), isTrue);
  });

  test('Flutter takes the render as premultiplied, as the widget gives it', () async {
    // (decodeImageFromPixels' rgba8888: read back straight, half-alpha red must be red again.)
    final translucent = await instance('translucent');
    translucent.advance(0);
    final pixels = translucent.render(16, 16)!;
    final made = Completer<ui.Image>();
    ui.decodeImageFromPixels(pixels, 16, 16, ui.PixelFormat.rgba8888, made.complete);
    final image = await made.future;
    final straight = (await image.toByteData(format: ui.ImageByteFormat.rawStraightRgba))!.buffer.asUint8List();
    final red = pixel(straight, 16, 8, 8);
    expect(red[3], 128);
    expect((red[0] - 255).abs(), lessThanOrEqualTo(2), reason: '$red');
  });

  testWidgets('the widget draws, and a tap fires its event', (tester) async {
    final heard = <String>[];
    late ZuriInstance button;
    await tester.runAsync(() async => button = await instance('button'));
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const ui.Size(320, 160);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(Directionality(textDirection: TextDirection.ltr, child: ZuriWidget(button, onEvent: heard.add)));
    // (The first frame ticks before the layout gives a size: the next one draws, and the picture
    // is decoded off the frame, in real time; then the frame after shows it.)
    await tester.pump(const Duration(milliseconds: 16));
    await tester.runAsync(() => Future<void>.delayed(const Duration(milliseconds: 200)));
    await tester.pump();
    expect(tester.widget<RawImage>(find.byType(RawImage)).image, isNotNull);
    await tester.tapAt(const Offset(160, 80));
    await tester.pump(const Duration(milliseconds: 16));
    expect(heard, ['clicked']);
    expect(button.number('clicks'), 1);
  });

  testWidgets('a finger wanders further than a mouse before it scrolls, a mouse drags on outside', (tester) async {
    late ZuriInstance list;
    await tester.runAsync(() async => list = await instance('scroll'));
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const ui.Size(80, 120);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(Directionality(textDirection: TextDirection.ltr, child: ZuriWidget(list)));
    await tester.pump(const Duration(milliseconds: 16));
    await tester.pump(const Duration(milliseconds: 16));
    Future<double?> drag(ui.PointerDeviceKind kind, double to, {int buttons = kPrimaryButton}) async {
      final gesture = await tester.startGesture(const Offset(40, 40), kind: kind, buttons: buttons);
      await gesture.moveTo(Offset(40, to));
      await tester.pump(const Duration(milliseconds: 16));
      await gesture.up();
      await tester.pump(const Duration(milliseconds: 16));
      return list.number('scrolled');
    }

    expect(await drag(ui.PointerDeviceKind.touch, 33), 0, reason: '7 of a finger\'s 10');
    expect(await drag(ui.PointerDeviceKind.mouse, 33, buttons: kSecondaryButton), 0, reason: 'not the primary button');
    expect(await drag(ui.PointerDeviceKind.mouse, 33), 3, reason: 'past a mouse\'s 4');
    expect(await drag(ui.PointerDeviceKind.mouse, -10), 49, reason: '46 more, let go outside');
  });

  testWidgets('in a list, a drag is the scene\'s where it scrolls, and else the list\'s', (tester) async {
    final heard = <String>[];
    var taps = 0;
    late ZuriInstance button, list;
    await tester.runAsync(() async => button = await instance('button'));
    await tester.runAsync(() async => list = await instance('scroll'));
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const ui.Size(320, 300);
    addTearDown(tester.view.reset);
    final around = ScrollController();
    addTearDown(around.dispose);
    await tester.pumpWidget(Directionality(
      textDirection: TextDirection.ltr,
      // (An Android phone's: 8, where Flutter's own is 18.)
      child: MediaQuery(
        data: const MediaQueryData(gestureSettings: DeviceGestureSettings(touchSlop: 8)),
        child: ListView(controller: around, children: [
          GestureDetector(onTap: () => taps++, child: SizedBox(height: 160, child: ZuriWidget(button, onEvent: heard.add))),
          SizedBox(height: 120, child: ZuriWidget(list)),
          const SizedBox(height: 1000),
        ]),
      ),
    ));
    Future<void> frames() async {
      await tester.pump(const Duration(milliseconds: 16));
      await tester.pump(const Duration(milliseconds: 16));
    }

    Future<void> drag(Offset from, double by) async {
      final gesture = await tester.startGesture(from);
      // (Slowly: a point a move.)
      for (var step = 0; step < by.abs(); step++) {
        await gesture.moveBy(Offset(0, by.sign));
        await tester.pump(const Duration(milliseconds: 16));
      }
      await gesture.up();
      await frames();
    }

    await frames();
    // A tap is the scene's, and of who is around it too.
    await tester.tapAt(const Offset(160, 80));
    await frames();
    expect((heard.length, taps), (1, 1));
    // Another finger's tap beside it takes nothing from a press. (Counted by the scene: its button
    // is a check box, which says `clicked` where it is turned on, each other time.)
    final press = await tester.startGesture(const Offset(160, 80));
    await tester.tapAt(const Offset(200, 80));
    await press.up();
    await frames();
    expect(button.number('clicks'), 2);
    taps = 0;
    // A Layout that scrolls takes the drag: the list stays. (In a scene 80 wide, in the middle, whose
    // Layout is from 10 to 60 down it.)
    await drag(const Offset(160, 215), -40);
    expect(list.number('scrolled'), greaterThan(20));
    expect(around.offset, 0);
    // A button's is the list's, and no click where it is let go (over the button still).
    await drag(const Offset(160, 80), -40);
    expect(around.offset, greaterThan(10));
    expect((button.number('clicks'), taps), (2, 0));
  });
}
