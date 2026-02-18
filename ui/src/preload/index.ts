import { contextBridge, ipcRenderer } from 'electron';

export interface DaemonAPI {
  sendRequest: (request: any) => Promise<{ ok?: boolean; error?: string }>;
  getStatus: () => Promise<{ connected: boolean }>;
  onDaemonEvent: (callback: (event: any) => void) => () => void;
  onConnectionChange: (callback: (status: { connected: boolean }) => void) => () => void;
}

contextBridge.exposeInMainWorld('daemon', {
  sendRequest: (request: any) => ipcRenderer.invoke('daemon-request', request),
  getStatus: () => ipcRenderer.invoke('daemon-status'),

  onDaemonEvent: (callback: (event: any) => void) => {
    const handler = (_event: any, data: any) => callback(data);
    ipcRenderer.on('daemon-event', handler);
    return () => ipcRenderer.removeListener('daemon-event', handler);
  },

  onConnectionChange: (callback: (status: { connected: boolean }) => void) => {
    const handler = (_event: any, data: any) => callback(data);
    ipcRenderer.on('daemon-connection', handler);
    return () => ipcRenderer.removeListener('daemon-connection', handler);
  },
} satisfies DaemonAPI);
