import { app, BrowserWindow, ipcMain } from 'electron';
import { join } from 'node:path';
import { ChiakiAddonBridge } from './chiaki-addon';

let mainWindow: BrowserWindow | null = null;
const chiakiBridge = new ChiakiAddonBridge();

function createWindow() {
  mainWindow = new BrowserWindow({
    width: 1200,
    height: 760,
    webPreferences: {
      preload: join(__dirname, '../preload/index.js'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });

  if (process.env.ELECTRON_RENDERER_URL) {
    mainWindow.loadURL(process.env.ELECTRON_RENDERER_URL);
  } else {
    mainWindow.loadFile(join(__dirname, '../renderer/index.html'));
  }
}

app.whenReady().then(() => {
  // IPC 只暴露必要能力，避免渲染层直接触达原生模块
  ipcMain.handle('chiaki:call', (_evt, method: string, ...args: unknown[]) =>
    chiakiBridge.call(method, ...args),
  );

  createWindow();

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) {
      createWindow();
    }
  });
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') {
    app.quit();
  }
});
