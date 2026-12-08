// Node 25 and later define their own `localStorage` and `sessionStorage`.
// Without `--localstorage-file` they are undefined and hide the jsdom storage.
// Put the jsdom storage back so that tests run on every Node version.
const dom = (globalThis as { jsdom?: { window: Window } }).jsdom;
for (const key of ['localStorage', 'sessionStorage'] as const) {
  if (dom && !globalThis[key]) {
    Object.defineProperty(globalThis, key, {
      value: dom.window[key],
      configurable: true,
      writable: true,
    });
  }
}
