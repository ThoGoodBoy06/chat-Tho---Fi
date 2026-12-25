import 'package:flutter_test/flutter_test.dart';
import 'package:flutter_frontend/utils/conversation_search.dart';

void main(){
  test('Vietnamese names, combining marks and reordered terms',(){
    final s=ConversationSearch();
    expect(s.matcher('huong dang')('Đặng Thị HƯƠNG'),isTrue);
    expect(s.matcher('Lan')('La\u0301n'),isTrue);
    expect(s.matcher('mai')('Minh Anh'),isFalse);
    expect(s.matcher('🚀')('Dự án 🚀'),isTrue);
  });
}
