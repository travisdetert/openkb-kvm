// Being controlled by another machine is never invisible (security plan 1.4).
// What the tray shows while a peer drives this machine. Pure; tested.

export interface ControlIndicator {
  /** macOS menu-bar text beside the tray icon ('' when nobody is driving). */
  title: string;
  tooltip: string;
  /** Top line of the tray menu, or null. */
  menuLabel: string | null;
}

/** The first label of a host name: "framework.openkb.cloud" → "framework". */
export function shortName(hostname: string): string {
  const first = hostname.split('.')[0];
  return first || hostname;
}

export function controlIndicator(controller: { hostname?: string | null; machineId?: string | null } | null): ControlIndicator {
  if (!controller || (!controller.hostname && !controller.machineId)) {
    return { title: '', tooltip: 'OpenKB-KVM', menuLabel: null };
  }
  const name = controller.hostname || (controller.machineId ?? '').slice(0, 8);
  return {
    title: `◀ ${shortName(name)}`,
    tooltip: `OpenKB-KVM — being controlled by ${name}`,
    menuLabel: `Being controlled by ${name}`,
  };
}
