import { describe, expect, it } from 'vitest';
import { isAppPage, pageToLoad } from './page-trust';

const built = '/Applications/OpenKB-KVM.app/Contents/Resources/app.asar/dist/index.html';
const fileUrl = (p: string) => new URL(`file://${p}`).href;

describe('page trust (H1)', () => {
  it('the packaged app ignores VITE_DEV_SERVER_URL', () => {
    expect(pageToLoad(true, 'http://attacker.example/', built)).toEqual({ kind: 'file', target: built });
  });

  it('a development run uses the dev server', () => {
    expect(pageToLoad(false, 'http://localhost:5173', built)).toEqual({ kind: 'url', target: 'http://localhost:5173' });
    expect(pageToLoad(false, undefined, built)).toEqual({ kind: 'file', target: built });
  });

  it('only the bundled page is trusted with the daemon bridge', () => {
    const page = pageToLoad(true, undefined, built);
    expect(isAppPage(fileUrl(built), page)).toBe(true);
    expect(isAppPage(fileUrl(built) + '#/settings', page)).toBe(true);
    expect(isAppPage('http://attacker.example/', page)).toBe(false);
    expect(isAppPage('file:///tmp/evil.html', page)).toBe(false);
    expect(isAppPage(undefined, page)).toBe(false);
    expect(isAppPage('not a url', page)).toBe(false);
    expect(isAppPage('file:///Applications/%E0%A4%A', page)).toBe(false);
  });

  it('matches Windows paths and percent-encoded URLs', () => {
    const win = pageToLoad(true, undefined, 'C:\\Program Files\\OpenKB-KVM\\resources\\app.asar\\dist\\index.html');
    expect(isAppPage('file:///C:/Program%20Files/OpenKB-KVM/resources/app.asar/dist/index.html', win)).toBe(true);
    expect(isAppPage('file:///C:/evil/index.html', win)).toBe(false);
  });

  it('in development, only the dev server origin is trusted', () => {
    const page = pageToLoad(false, 'http://localhost:5173', built);
    expect(isAppPage('http://localhost:5173/src/main.tsx', page)).toBe(true);
    expect(isAppPage('http://localhost:5174/', page)).toBe(false);
    expect(isAppPage(fileUrl(built), page)).toBe(false);
  });
});
