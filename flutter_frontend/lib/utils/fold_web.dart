import 'dart:js_interop';

@JS('flashFold')
external JSString? _fold(JSString value);

String? rustFold(String input) {
  try {
    return _fold(input.toJS)?.toDart;
  } catch (_) {
    return null;
  }
}
