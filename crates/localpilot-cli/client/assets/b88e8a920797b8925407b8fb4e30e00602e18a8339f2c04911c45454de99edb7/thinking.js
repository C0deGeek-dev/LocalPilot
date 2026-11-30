// Whether this device shows the model's thinking. Off until the person turns it
// on in Devices; the choice stays on this device only.
const key = 'locallink-show-thinking';

export function readShowThinking(storage) {
  try { return storage?.getItem(key) === '1'; } catch { return false; }
}

export function saveShowThinking(storage, shown) {
  try {
    if (shown) storage.setItem(key, '1');
    else storage.removeItem(key);
  } catch { /* The current page still honors the choice when storage is blocked. */ }
}

export function mountThinking(document, window, changed) {
  const box = document.getElementById('show-thinking');
  if (!box) return;
  const storage = (() => { try { return window.localStorage; } catch { return null; } })();
  const apply = (shown) => { box.checked = shown; changed(shown); };
  apply(readShowThinking(storage));
  box.addEventListener('change', () => { saveShowThinking(storage, box.checked); changed(box.checked); });
  window.addEventListener('storage', (event) => { if (event.key === key || event.key === null) apply(readShowThinking(storage)); });
}
