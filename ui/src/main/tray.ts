import { Tray, Menu, nativeImage, app, BrowserWindow } from 'electron';

let tray: Tray | null = null;

function createTrayIcon(): Electron.NativeImage {
  // 22x22 is the standard macOS menu bar icon size (44x44 @2x).
  const size = 22;
  const canvas = Buffer.alloc(size * size * 4); // RGBA

  // Draw a simple "K" shape as a placeholder icon.
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const idx = (y * size + x) * 4;
      const inBounds = x >= 4 && x <= 18 && y >= 3 && y <= 19;
      // Left vertical bar of K
      const leftBar = x >= 5 && x <= 8;
      // Diagonal strokes of K
      const mid = 11; // vertical midpoint
      const dy = y - 3 - (mid - 3);
      const upperDiag = y < mid && Math.abs(x - 8 - (mid - y) * 0.7) < 2;
      const lowerDiag = y >= mid && Math.abs(x - 8 - (y - mid) * 0.7) < 2;

      if (inBounds && (leftBar || upperDiag || lowerDiag)) {
        // White pixel (template image will adapt to light/dark mode).
        canvas[idx] = 255;
        canvas[idx + 1] = 255;
        canvas[idx + 2] = 255;
        canvas[idx + 3] = 255;
      } else {
        canvas[idx + 3] = 0; // transparent
      }
    }
  }

  const img = nativeImage.createFromBuffer(canvas, { width: size, height: size });
  img.setTemplateImage(true); // Adapts to macOS dark/light menu bar.
  return img;
}

export function createTray(mainWindow: BrowserWindow): Tray {
  const icon = createTrayIcon();
  tray = new Tray(icon);

  const contextMenu = Menu.buildFromTemplate([
    {
      label: 'Show Config',
      click: () => {
        mainWindow.show();
        mainWindow.focus();
      },
    },
    { type: 'separator' },
    {
      label: 'Quit',
      click: () => {
        app.quit();
      },
    },
  ]);

  tray.setToolTip('OpenKB-KVM');
  tray.setContextMenu(contextMenu);

  tray.on('click', () => {
    mainWindow.show();
    mainWindow.focus();
  });

  return tray;
}

export function destroyTray(): void {
  if (tray) {
    tray.destroy();
    tray = null;
  }
}
