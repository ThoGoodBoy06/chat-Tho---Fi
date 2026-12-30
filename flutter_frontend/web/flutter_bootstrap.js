{{flutter_js}}
{{flutter_build_config}}

for (const build of _flutter.buildConfig.builds) {
  if (build.mainJsPath) build.mainJsPath += '?v=__APP_BUILD_VERSION__';
}
const _bootConfig = {renderer: 'canvaskit', canvasKitBaseUrl: 'canvaskit/', useColorEmoji: true};
_flutter.loader.load({
  config: _bootConfig,
  serviceWorkerSettings: null,
  onEntrypointLoaded: async function (engineInitializer) {
    if (document.readyState === 'loading') {
      await new Promise(function (resolve) {
        document.addEventListener('DOMContentLoaded', resolve, {once: true});
      });
    }
    const appRunner = await engineInitializer.initializeEngine(_bootConfig);
    // Full-page Flutter creates its viewport when the first view attaches.
    const restoreViewport = () => {
      const viewport = document.querySelector('meta[flt-viewport]');
      if (!viewport) return false;
      if (!viewport.content.includes('viewport-fit=')) viewport.content += ', viewport-fit=cover';
      return true;
    };
    if (!restoreViewport()) {
      const observer = new MutationObserver(() => {
        if (restoreViewport()) observer.disconnect();
      });
      observer.observe(document.head, {childList: true});
      setTimeout(() => observer.disconnect(), 10000);
    }
    await appRunner.runApp();
  }
});
