import { Want } from '@kit.AbilityKit';
import { ArchiveObject } from './OfflineArchive';
/** Only an opaque key to a locally issued notification is accepted from Want. */
export class NotificationRoute {
  static pending: string = '';
  static push: ArchiveObject | null = null;
  static receive(want: Want): void {
    const key = want.parameters?.['bridgeNotification'];
    if (typeof key === 'string' && /^[a-f0-9]{64}$/.test(key)) { NotificationRoute.pending = key; }
    const route = want.parameters?.['bridgePushRoute'], stream = want.parameters?.['bridgePushStream'], sequence = want.parameters?.['bridgePushSequence'];
    if (typeof route === 'string' && /^[a-f0-9]{64}$/.test(route) && typeof stream === 'string' && /^[a-f0-9]{32}$/.test(stream) &&
      typeof sequence === 'string' && /^[1-9][0-9]{0,14}$/.test(sequence) && Number.isSafeInteger(Number(sequence))) {
      NotificationRoute.push = { 'route': route, 'stream': stream, 'sequence': Number(sequence) };
    }
  }
  static take(): string { const value = NotificationRoute.pending; NotificationRoute.pending = ''; return value; }
}
