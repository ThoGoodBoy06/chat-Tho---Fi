// Optional accelerator. Flutter can start and search while this downloads.
window.flashFold = () => null;
window.addEventListener('load', () => {
  const load = async () => {
    try {
      const response = await fetch('/flash_search.wasm');
      if (!response.ok) return;
      const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());
      const { memory, buffer, normalize } = instance.exports;
      const ptr = buffer();
      window.flashFold = text => {
        if (text.length > 4096) return null;
        const view = new Uint16Array(memory.buffer, ptr, text.length);
        for (let i = 0; i < text.length; i++) view[i] = text.charCodeAt(i);
        return String.fromCharCode(...view.subarray(0, normalize(text.length)));
      };
    } catch (_) { /* Dart fallback for older browsers and offline startup. */ }
  };
  if ('requestIdleCallback' in window) window.requestIdleCallback(load);
  else setTimeout(load, 0);
}, {once:true});
