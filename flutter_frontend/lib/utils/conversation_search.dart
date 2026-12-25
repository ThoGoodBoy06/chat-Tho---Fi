import 'fold_stub.dart' if (dart.library.js_interop) 'fold_web.dart';

const _groups = ["aàáảãạăằắẳẵặâầấẩẫậ","eèéẻẽẹêềếểễệ","iìíỉĩị","oòóỏõọôồốổỗộơờớởỡợ","uùúủũụưừứửữự","yỳýỷỹỵ","dđ"];
final _map = {
  for (final group in _groups)
    for (final code in group.codeUnits) code: group.codeUnitAt(0)
};

String normalized(String value) {
  final lower = value.toLowerCase();
  return rustFold(lower) ?? String.fromCharCodes([
    for (final c in lower.codeUnits)
      if (c < 0x300 || c > 0x36f) _map[c] ?? c
  ]);
}

class ConversationSearch {
  final _index = <String, String>{};
  String key(String name) {
    if (_index.length >= 8192 && !_index.containsKey(name)) _index.clear();
    return _index.putIfAbsent(name, () => normalized(name));
  }

  bool Function(String) matcher(String query) {
    final terms = normalized(query.trim()).split(RegExp(r'\s+'));
    return (name) {
      final label = key(name);
      return terms.every(label.contains);
    };
  }
}
