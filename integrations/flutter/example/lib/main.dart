import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:zuri/zuri.dart';

/// The button example, playing: tap it. (Widgets alone: no design system needed.)
void main() => runApp(const Directionality(textDirection: TextDirection.ltr, child: Center(child: ButtonExample())));

class ButtonExample extends StatefulWidget {
  const ButtonExample({super.key});

  @override
  State<ButtonExample> createState() => _ButtonExampleState();
}

class _ButtonExampleState extends State<ButtonExample> {
  // (Made once and kept: an instance made again on a rebuild would start over.)
  ZuriInstance? _button;

  @override
  void initState() {
    super.initState();
    rootBundle.load('assets/button.zur').then((data) async {
      final button = ZuriInstance(await ZuriFile.load(data.buffer.asUint8List(data.offsetInBytes, data.lengthInBytes)));
      if (mounted) setState(() => _button = button);
    });
  }

  @override
  Widget build(BuildContext context) {
    final button = _button;
    return SizedBox(
      width: 320,
      height: 160,
      child: button == null ? null : ZuriWidget(button, onEvent: (name) => debugPrint('event: $name')),
    );
  }
}
