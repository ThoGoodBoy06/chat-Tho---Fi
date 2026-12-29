import 'dart:html' as html;
import 'dart:js' as js;

void removeLoadingScreen() {
  try {
    final element = html.document.getElementById('loading-screen');
    element?.remove();
  } catch (_) {}
}

void redirectToAdmin() {
  try {
    html.window.location.href = '/admin';
  } catch (_) {}
}

void triggerPwaInstall() {
  try {
    if (js.context.hasProperty('triggerPwaInstall')) {
      js.context.callMethod('triggerPwaInstall');
    }
  } catch (_) {}
}

bool canInstallPwa() {
  try {
    if (js.context.hasProperty('canInstallPwa')) {
      return js.context.callMethod('canInstallPwa') == true;
    }
  } catch (_) {}
  return false;
}

void syncWebThemeColor(bool isDark) {
  try {
    if (js.context.hasProperty('syncAppThemeColor')) {
      js.context.callMethod('syncAppThemeColor', [isDark]);
      return;
    }
    final color = isDark ? '#0F172A' : '#FFFFFF';
    html.document.documentElement?.style.backgroundColor = color;
    html.document.body?.style.backgroundColor = color;
    final meta = html.document.querySelector('meta[name="theme-color"]');
    meta?.setAttribute('content', color);
  } catch (_) {}
}
