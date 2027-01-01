import { url } from '@kit.ArkTS';
import { GatewayUrl } from './GatewayUrl';
import { ArchiveObject } from './OfflineArchive';

interface NativeRoute { base: string; cookie: string; }

// Only native code can open a device route. A document receives a scoped local
// address, never the upstream credential or a handle to the signing key.
export class DirectTransport {
  static run: ((input: ArchiveObject) => Promise<ArchiveObject>) | undefined = undefined;
  static savedName: ((origin: string) => Promise<string>) | undefined = undefined;

  static direct(base: string): boolean {
    if (!base || GatewayUrl.httpOrigin(base) !== base) { return false; }
    const host = url.URL.parseURL(base).hostname;
    return !['127.0.0.1', '[::1]', '::1', 'localhost'].includes(host) && !host.endsWith('.cloud.codexbridge.invalid');
  }
  static lan(base: string): boolean {
    return DirectTransport.direct(base) && GatewayUrl.isLocalHost(url.URL.parseURL(base).hostname);
  }
  static secure(base: string): string {
    return base.startsWith('http://') && DirectTransport.direct(base) ? 'https' + base.slice(4) : base;
  }
  static session(cookies: string, name: string = ''): string {
    const found = cookies.split(';').map(value => value.trim()).filter(value =>
      /^codex_mobile_session(?:_[a-f0-9]{24})?=(?:[A-Za-z0-9_-]{43}|cmbroute1_[a-f0-9]{64})$/.test(value) &&
      (!name || value.startsWith(name + '=')));
    return found.length === 1 ? found[0] : '';
  }
  static async command(input: ArchiveObject): Promise<ArchiveObject> {
    if (!DirectTransport.run) { throw new Error('安全连接未初始化'); }
    return DirectTransport.run(input);
  }
  static async local(command: ArchiveObject): Promise<string> {
    const result = await DirectTransport.command(command), base = result['base'] as string;
    if (!/^http:\/\/127\.0\.0\.1:[0-9]+\/d\/[a-f0-9]{32}$/.test(base)) { throw new Error('无效的连接地址'); }
    return base;
  }
  static async route(origin: string, cookie: string, verifier: string): Promise<NativeRoute> {
    if (!DirectTransport.direct(origin)) { return { base: origin, cookie }; }
    let session = DirectTransport.session(cookie);
    // Web cookies share a host across ports. Resolve ambiguity with the exact
    // origin's saved name, never by restoring an old token into this request.
    if (!session && cookie.includes(';') && /(?:^|;\s*)codex_mobile_session(?:_[a-f0-9]{24})?=/.test(cookie)) {
      const name = await DirectTransport.savedName?.(origin);
      session = name ? DirectTransport.session(cookie, name) : '';
      if (!session) { throw new Error('无法确认当前电脑的登录'); }
    }
    const base = await DirectTransport.local({ 'op': 'directRoute', 'origin': origin, 'cookie': session, 'verifier': verifier });
    return { base, cookie: session };
  }
  static close(base: string): void {
    if (base) { DirectTransport.command({ 'op': 'directClose', 'base': base }).catch(() => {}); }
  }
}
