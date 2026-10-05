import { describe, expect, it } from 'vitest';
import { controlIndicator, shortName } from './control-indicator';

describe('control indicator (security plan 1.4)', () => {
  it('names the machine in control, everywhere it shows', () => {
    const i = controlIndicator({ hostname: 'framework.openkb.cloud', machineId: '89836dfa-d051' });
    expect(i.title).toBe('◀ framework');
    expect(i.tooltip).toContain('being controlled by framework.openkb.cloud');
    expect(i.menuLabel).toBe('Being controlled by framework.openkb.cloud');
  });

  it('shows nothing when nobody is driving', () => {
    expect(controlIndicator(null)).toEqual({ title: '', tooltip: 'OpenKB-KVM', menuLabel: null });
    expect(controlIndicator({ hostname: null, machineId: null }).menuLabel).toBeNull();
  });

  it('falls back to the machine id when the name is unknown', () => {
    expect(controlIndicator({ hostname: '', machineId: '89836dfa-d051-4f8d' }).title).toBe('◀ 89836dfa');
  });

  it('short names keep a plain host name', () => {
    expect(shortName('studio')).toBe('studio');
  });
});
