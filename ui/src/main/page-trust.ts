// Which page the window may load, and which pages may use the daemon bridge.
//
// The preload hands the page an authenticated bridge to the daemon (pair a
// machine, send a file) inside the app macOS granted Accessibility to. Until
// 2026-10-03 the packaged app loaded any URL named in VITE_DEV_SERVER_URL, so
// any program running as the user could launch it on its own page and borrow
// both (docs/security/pre-production-plan.md, H1). Pure, and free of Node
// built-ins (the renderer plugin's polyfills break them under vitest); tested.

/** The page to load: the dev server only in an unpackaged (development) run. */
export function pageToLoad(
  isPackaged: boolean,
  devServerUrl: string | undefined,
  builtIndex: string,
): { kind: 'url' | 'file'; target: string } {
  if (!isPackaged && devServerUrl) return { kind: 'url', target: devServerUrl };
  return { kind: 'file', target: builtIndex };
}

/** Whether a page at `url` is the app's own page, the only one trusted with the bridge. */
export function isAppPage(url: string | undefined, page: { kind: 'url' | 'file'; target: string }): boolean {
  if (!url) return false;
  let actual: URL;
  try {
    actual = new URL(url);
  } catch {
    return false;
  }
  if (page.kind === 'file') {
    if (actual.protocol !== 'file:') return false;
    try {
      return decodeURIComponent(actual.pathname) === filePathAsUrlPath(page.target);
    } catch {
      return false; // malformed %-escape
    }
  }
  try {
    return actual.origin === new URL(page.target).origin;
  } catch {
    return false;
  }
}

/** A file path as a file: URL's pathname: forward slashes, a leading slash
 *  (`C:\\app\\index.html` → `/C:/app/index.html`). */
function filePathAsUrlPath(filePath: string): string {
  const forward = filePath.replace(/\\/g, '/');
  return forward.startsWith('/') ? forward : `/${forward}`;
}
