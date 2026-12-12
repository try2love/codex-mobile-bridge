import { ArchiveObject } from './OfflineArchive';
import { CloudDevice } from './CloudAccount';
import { DeviceBinding } from './DeviceBinding';
import { GatewayHttp } from './GatewayHttp';

export interface HomeClient { id: string; unread: number; connected: boolean; }
export interface HomeSnapshot { base: string; online: boolean; clients: HomeClient[]; name?: string; }
export interface HomeEntry { id: string; address: string; name: string; device: CloudDevice | null; recent: number; alternatives?: string[]; }

/** Native home summaries are read-only and bound to the current cookie/grant.
 * They never restore credentials, open a workspace, or replay notifications. */
export class HomeDirectory {
  private revision: number = 0;
  private requests: Set<GatewayHttp> = new Set();
  static paired(device: CloudDevice): boolean {
    return ['active', 'disabled'].includes(device.status) && /^https:\/\/[a-f0-9]{64}\.cloud\.codexbridge\.invalid$/.test(device.archiveOrigin || '');
  }
  static clients(value: ArchiveObject): HomeClient[] {
    const result: HomeClient[] = [];
    for (const row of (Array.isArray(value['clients']) ? value['clients'] : []) as ArchiveObject[]) {
      const id = row['id'] as string;
      if (!['codex', 'claude', 'deepseek', 'zcode', 'antigravity'].includes(id) || row['enabled'] !== true || result.some(item => item.id === id)) { continue; }
      const count = row['unread'];
      result.push({ id, unread: Number.isSafeInteger(count) && (count as number) > 0 ? count as number : 0, connected: row['connected'] !== false });
    }
    return result;
  }
  static order(rows: HomeEntry[]): HomeEntry[] { return [...rows].sort((a, b) => b.recent - a.recent || a.id.localeCompare(b.id)); }
  cancel(): void { this.revision++; for (const request of this.requests) { request.cancel(); } this.requests.clear(); }
  async refresh(addresses: string[], current: () => boolean, publish: (snapshot: HomeSnapshot) => void): Promise<void> {
    this.cancel(); const revision = this.revision; let index = 0;
    const valid = (): boolean => revision === this.revision && current();
    const worker = async (): Promise<void> => {
      while (valid() && index < addresses.length) {
        const base = addresses[index++], http = new GatewayHttp(4000); this.requests.add(http);
        const snapshot: HomeSnapshot = { base, online: false, clients: [] };
        try {
          const cookie = DeviceBinding.cookies(base);
          const auth = await http.json(base, '/api/auth', cookie) as ArchiveObject;
          if (!valid() || DeviceBinding.cookies(base) !== cookie) { continue; }
          snapshot.online = typeof auth['authenticated'] === 'boolean' && typeof auth['instanceId'] === 'string' &&
            !!auth['instanceId'] && (auth['relay'] !== true || auth['online'] === true);
          const computer = auth['computer'] as ArchiveObject | undefined;
          if (auth['authenticated'] === true && typeof computer?.['name'] === 'string') { snapshot.name = computer['name'] as string; }
          if (snapshot.online && cookie && auth['authenticated'] === true) {
            // If summary fails the endpoint remains reachable; no stale counts.
            try {
              const data = await http.json(base, '/api/mobile/events?after=0', cookie) as ArchiveObject;
              if (valid() && DeviceBinding.cookies(base) === cookie) { snapshot.clients = HomeDirectory.clients(data); }
            } catch {}
          }
          if (valid() && DeviceBinding.cookies(base) === cookie) { publish(snapshot); }
        } catch { if (valid()) { publish(snapshot); } }
        finally { this.requests.delete(http); http.cancel(); }
      }
    };
    await Promise.all([worker(), worker(), worker()]);
  }
}
