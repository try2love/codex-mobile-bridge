import { CloudConnection } from './CloudAccount';
import { Digest } from './Digest';
import { util } from '@kit.ArkTS';

/** App-owned loopback capabilities. Web content cannot add entries here. */
export class CloudScope {
  private static views: Map<string, CloudConnection> = new Map();
  static add(value: CloudConnection): void { CloudScope.views.set(value.origin, value); }
  static get(base: string): CloudConnection | undefined { return CloudScope.views.get(base); }
  static resolve(address: string): string {
    for (const view of CloudScope.views.values()) { if (view.archiveOrigin === address) { return view.origin; } }
    if (address.endsWith('.cloud.codexbridge.invalid')) { throw new Error('请先重新连接云电脑'); }
    return address;
  }
  static remove(base: string): void { CloudScope.views.delete(base); }
  static address(base: string): string { return CloudScope.get(base)?.archiveOrigin || base; }
  static async gateway(base: string, gateway: string): Promise<string> {
    const view = CloudScope.get(base);
    return view ? 'cloud:' + await Digest.sha256(new util.TextEncoder().encodeInto(view.archiveOrigin + '\u0000' + gateway)) : gateway;
  }
  static credential(base: string): string | undefined { const view = CloudScope.get(base); return view ? 'cloud:' + view.authority : undefined; }
  static header(base: string, credential: string): string {
    const view = CloudScope.get(base);
    if (!view || credential !== 'cloud:' + view.authority) { throw new Error('云连接已变化'); }
    return view.authority;
  }
}
