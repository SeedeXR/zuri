// The plugin in an app on a device (CI's emulator): the runtime its Android part packages
// (libzuri.so) opens and draws.
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:zuri/zuri.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();

  testWidgets('the packaged runtime plays the button', (tester) async {
    final data = await rootBundle.load('assets/button.zur');
    final button = ZuriInstance(await ZuriFile.load(data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes)));
    expect(button.stateMachines, ['Button']);
    button.advance(0);
    final px = button.render(320, 160)!;
    final at = (80 * 320 + 100) * 4;
    expect(px.sublist(at, at + 4), [0x4f, 0x7c, 0xff, 0xff]);
    expect(button.pointer(ZuriPointer.down, 160, 80) && button.pointer(ZuriPointer.up, 160, 80), isTrue);
    button.advance(1 / 60);
    expect(button.pollEvents(), ['clicked']);
  });
}
