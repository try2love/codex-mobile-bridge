import { Want } from '@kit.AbilityKit';
/** Only an opaque key to a locally issued notification is accepted from Want. */
export class NotificationRoute {
  static pending: string = '';
  static receive(want: Want): void {
    const key = want.parameters?.['bridgeNotification'];
    if (typeof key === 'string' && /^[a-f0-9]{64}$/.test(key)) { NotificationRoute.pending = key; }
  }
  static take(): string { const value = NotificationRoute.pending; NotificationRoute.pending = ''; return value; }
}
