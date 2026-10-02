// electron-builder afterPack hook: lock the Electron binary down, then give an
// unsigned Mac build an ad-hoc signature. Order matters: flipping fuses edits
// the binary, so it has to happen before anything signs it.
//
// Fuses (ADR 0025). Without them, anyone running as this user can turn our
// signed binary into a script runner — `ELECTRON_RUN_AS_NODE=1
// /Applications/OpenKB-KVM.app/Contents/MacOS/OpenKB-KVM -e …`, NODE_OPTIONS,
// or --inspect — and so act as the app: the one client the daemon trusts.
// electron-builder's own `electronFuses` option flips them only after this
// hook, which would break the ad-hoc signature made here.
//
// Signing. With no certificate electron-builder skips signing altogether, but
// it has edited the bundle (Info.plist, the daemon in Resources/bin), so the
// stock Electron signature no longer matches and Apple Silicon refuses to
// launch it. An ad-hoc signature makes it runnable. When a real identity is
// configured (CSC_LINK, CSC_KEYCHAIN or CSC_NAME), electron-builder signs after this hook
// and replaces it.
const { execFileSync } = require('node:child_process');
const path = require('node:path');
const { flipFuses, FuseVersion, FuseV1Options } = require('@electron/fuses');

function electronBinary(context) {
  const { appOutDir, electronPlatformName, packager } = context;
  const name = packager.appInfo.productFilename;
  if (electronPlatformName === 'darwin' || electronPlatformName === 'mas') return path.join(appOutDir, `${name}.app`);
  if (electronPlatformName === 'win32') return path.join(appOutDir, `${name}.exe`);
  return path.join(appOutDir, packager.executableName);
}

exports.default = async function afterPack(context) {
  const binary = electronBinary(context);
  console.log(`  • flipping Electron fuses  binary=${binary}`);
  await flipFuses(binary, {
    version: FuseVersion.V1,
    [FuseV1Options.RunAsNode]: false,
    [FuseV1Options.EnableNodeOptionsEnvironmentVariable]: false,
    [FuseV1Options.EnableNodeCliInspectArguments]: false,
  });

  // A real identity (a .p12, or the release workflow's signing keychain) is
  // applied by electron-builder after this hook.
  if (context.electronPlatformName !== 'darwin' || process.env.CSC_LINK || process.env.CSC_KEYCHAIN || process.env.CSC_NAME) return;
  console.log(`  • ad-hoc signing (no certificate)  app=${binary}`);
  execFileSync('codesign', ['--force', '--deep', '--sign', '-', binary], { stdio: 'inherit' });
};
