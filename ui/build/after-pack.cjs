// electron-builder afterPack hook: give an unsigned Mac build an ad-hoc signature.
//
// With no certificate electron-builder skips signing altogether, but it has
// edited the bundle (Info.plist, the daemon in Resources/bin), so the stock
// Electron signature no longer matches and Apple Silicon refuses to launch it.
// An ad-hoc signature makes it runnable. When a real identity is configured
// (CSC_LINK), electron-builder signs after this hook and replaces it.
const { execFileSync } = require('node:child_process');
const path = require('node:path');

exports.default = async function afterPack(context) {
  if (context.electronPlatformName !== 'darwin' || process.env.CSC_LINK) return;
  const app = path.join(context.appOutDir, `${context.packager.appInfo.productFilename}.app`);
  console.log(`  • ad-hoc signing (no certificate)  app=${app}`);
  execFileSync('codesign', ['--force', '--deep', '--sign', '-', app], { stdio: 'inherit' });
};
