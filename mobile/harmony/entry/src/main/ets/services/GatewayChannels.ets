import { common } from '@kit.AbilityKit';
import { preferences } from '@kit.ArkData';
import { util, url } from '@kit.ArkTS';
import { webview } from '@kit.ArkWeb';
import { DeviceBinding, BindingValue } from './DeviceBinding';
import { Digest } from './Digest';
import { GatewayHttp } from './GatewayHttp';
import { GatewayUrl } from './GatewayUrl';
import { DirectTransport } from './DirectTransport';
import { CloudScope } from './CloudScope';

interface RacePolicy { parallel?: number; }
export interface RouteCatalog { deviceId: string; endpoints: string[]; anchor: string; race?: RacePolicy; unbound?: string[]; renewal?: string; }
interface RouteAuth { authenticated?: boolean; trustedDevice?: boolean; cookieName?: string; csrf?: string; mobileRoutes?: RouteCatalog; }
interface RouteProof { deviceId?: string; proof?: string; }
interface RouteGrant { digest: string; proof: string; }
export interface RouteLease { cookie: string; valid: () => boolean; rollback: () => void; }

/** Same protocol as Android GatewayChannels. Only cookie-free proofs may contact a new endpoint. */
export class GatewayChannels {
  private prefs: preferences.Preferences | null = null;
  private clients: Set<GatewayHttp> = new Set();
  revision: number = 0;
  async init(context: common.Context): Promise<void> { this.prefs = await preferences.getPreferences(context, 'bridge_gateway_channels'); }
  static vault(id: string): string { return 'https://' + id + '.route.invalid'; }
  static async hash(text: string): Promise<string> { return Digest.sha256(new util.TextEncoder().encodeInto(text)); }
  static async sign(key: string, message: string): Promise<string> { return Digest.hmac(new util.TextEncoder().encodeInto(key), new util.TextEncoder().encodeInto(message)); }
  static async token(root: string, anchor: string, target: string): Promise<string> { return target === anchor ? root : 'cmbroute1_' + await GatewayChannels.sign(root, 'gateway-route-v1\n' + target); }
  static parse(value: RouteCatalog): RouteCatalog | null {
    if (!value || !/^[a-f0-9]{32}$/.test(value.deviceId) || !Array.isArray(value.endpoints) || value.endpoints.length > 128) { return null; }
    const endpoints: string[] = [];
    for (const target of value.endpoints) {
      if (typeof target !== 'string') { return null; }
      try { if (GatewayUrl.origin(target) === target && GatewayUrl.httpOrigin(target) === target && !endpoints.includes(target)) { endpoints.push(target); } } catch {}
    }
    return endpoints.length ? { deviceId: value.deviceId, endpoints, anchor: value.anchor || '', race: value.race, unbound: value.unbound, renewal: value.renewal } : null;
  }
  record(address: string): RouteCatalog | null {
    if (CloudScope.get(address)) { return null; }
    try { return GatewayChannels.parse(JSON.parse(this.prefs?.getSync('route:' + address, '') as string) as RouteCatalog); } catch { return null; }
  }
  mode(d: RouteCatalog): string { return this.prefs?.getSync('mode:' + d.deviceId, 'auto') as string || 'auto'; }
  setMode(d: RouteCatalog, mode: string): void {
    if (!['auto', 'manual'].includes(mode)) { return; } this.revision++; this.prefs?.putSync('mode:' + d.deviceId, mode); this.prefs?.flush().catch(() => {});
  }
  private disabled(d: RouteCatalog): string[] {
    try {
      const saved = JSON.parse(this.prefs?.getSync('disabled:' + d.deviceId, '[]') as string) as string[];
      return saved.map(value => GatewayChannels.selection(value));
    } catch { return []; }
  }
  private static selection(value: string): string { return value.startsWith('https://') && value.endsWith('.trycloudflare.com') ? 'quick-tunnel' : DirectTransport.secure(value); }
  enabled(d: RouteCatalog): string[] { const disabled = this.disabled(d); return d.endpoints.filter(value => !disabled.includes(GatewayChannels.selection(value))); }
  toggle(d: RouteCatalog, target: string): void {
    if (!d.endpoints.includes(target)) { return; }
    const id = GatewayChannels.selection(target), disabled = this.disabled(d);
    const next = disabled.includes(id) ? disabled.filter(value => value !== id) : [...disabled, id];
    this.revision++; this.prefs?.putSync('disabled:' + d.deviceId, JSON.stringify(next)); this.prefs?.flush().catch(() => {});
  }
  cancel(): void { this.revision++; for (const client of this.clients) { client.cancel(); } this.clients.clear(); }
  private async proves(d: RouteCatalog, target: string, secret: string): Promise<boolean> {
    const key = await GatewayChannels.hash(secret), nonce = (util.generateRandomUUID() + util.generateRandomUUID()).replace(/-/g, '');
    const http = new GatewayHttp(4000); this.clients.add(http);
    try {
      const proof = await http.json(target, '/api/connection/prove?device=' + d.deviceId + '&id=' + await GatewayChannels.hash(key) + '&challenge=' + nonce, '', undefined, key) as RouteProof;
      return proof.deviceId === d.deviceId && typeof proof.proof === 'string' && Digest.equal(proof.proof, await GatewayChannels.sign(key, d.deviceId + '\n' + DirectTransport.secure(target) + '\n' + nonce));
    } catch { return false; } finally { this.clients.delete(http); http.cancel(); }
  }
  bind(d: RouteCatalog, verified: string): void {
    // A published URL is only a candidate; it cannot overwrite another saved computer's identity.
    if (d.endpoints.includes(DirectTransport.secure(verified))) {
      this.prefs?.putSync('route:' + verified, JSON.stringify(d));
    }
    for (const address of d.endpoints) {
      if (address !== verified && this.record(address)?.deviceId === d.deviceId) { this.prefs?.putSync('route:' + address, JSON.stringify(d)); }
    }
    this.prefs?.putSync('anchor:' + d.deviceId, d.anchor); this.prefs?.flush().catch(() => {});
  }
  async enroll(address: string, current: () => boolean): Promise<RouteCatalog | null> {
    if (CloudScope.get(address) || GatewayUrl.httpOrigin(address) !== address) { return null; }
    const revision = this.revision, cookie = DeviceBinding.cookies(address), http = new GatewayHttp(4000);
    const valid = (): boolean => current() && revision === this.revision && DeviceBinding.cookies(address) === cookie;
    const auth = await http.json(address, '/api/auth', cookie) as RouteAuth;
    const d = auth.mobileRoutes ? GatewayChannels.parse(auth.mobileRoutes) : null;
    const credential = DeviceBinding.credential(cookie, auth.cookieName || 'codex_mobile_session');
    if (!valid() || !auth.authenticated || !auth.trustedDevice || !d || !credential || !d.endpoints.includes(DirectTransport.secure(address))) { return null; }
    let root = await DeviceBinding.load(GatewayChannels.vault(d.deviceId));
    d.anchor = this.prefs?.getSync('anchor:' + d.deviceId, address) as string || address;
    if (!root || root.name !== credential.name || await GatewayChannels.token(root.token, d.anchor, address) !== credential.token) {
      if (credential.token.startsWith('cmbroute1_')) { return null; }
      const old = this.record(address);
      if (root && address !== d.anchor && (!old || old.deviceId !== d.deviceId || !old.endpoints.includes(address))) { return null; }
      if (!await this.proves(d, address, credential.token) || !valid()) { return null; }
      root = credential; d.anchor = address;
      await DeviceBinding.capture(GatewayChannels.vault(d.deviceId), root.name + '=' + root.token, root.name);
    }
    if (!valid()) { return null; }
    if (auth.csrf && d.unbound?.length) {
      const verifier = await GatewayChannels.hash(d.renewal === 'anchor' ? 'cmbroute1_' + await GatewayChannels.sign(root.token, 'gateway-route-v1\n' + d.anchor) : await GatewayChannels.sign(root.token, 'gateway-route-renew-v1'));
      let bindings: Record<string, RouteGrant> = {};
      const targets = d.unbound.filter(value => d.endpoints.includes(value));
      for (let i = 0; i < targets.length; i++) {
        const target = targets[i], digest = await GatewayChannels.hash('cmbroute1_' + await GatewayChannels.sign(root.token, 'gateway-route-v1\n' + target));
        bindings[target] = { digest, proof: await GatewayChannels.sign(verifier, 'route-grant-v1\n' + d.deviceId + '\n' + target + '\n' + digest) };
        if (Object.keys(bindings).length === 32 || i === targets.length - 1) {
          if (!valid()) { return null; }
          const response = await http.request(address, '/api/connection/routes', cookie, 65536, undefined,
            JSON.stringify({ deviceId: d.deviceId, anchor: d.anchor, bindings }), { 'X-CSRF-Token': auth.csrf });
          if (response.status !== 200) { throw new Error('无法更新连接信道'); } bindings = {};
        }
      }
    }
    if (!valid()) { return null; } this.bind(d, address); return d;
  }
  async probe(d: RouteCatalog, targets: string[], current: () => boolean, sample: (target: string, ms: number) => void): Promise<void> {
    const root = await DeviceBinding.load(GatewayChannels.vault(d.deviceId)); if (!root || !current()) { return; }
    let index = 0;
    const work = async (): Promise<void> => {
      while (index < targets.length && current()) {
        const target = targets[index++]; if (!this.enabled(d).includes(target)) { continue; }
        const start = Date.now(), secret = await GatewayChannels.token(root.token, d.anchor, target);
        const ok = await this.proves(d, target, secret);
        if (current()) { sample(target, ok ? Date.now() - start : -1); }
      }
    };
    const tasks: Promise<void>[] = [];
    for (let i = 0; i < Math.min(targets.length, Math.max(1, Math.min(8, d.race?.parallel || 4))); i++) { tasks.push(work()); }
    await Promise.all(tasks);
  }
  async stage(d: RouteCatalog, source: string, target: string, current: () => boolean): Promise<RouteLease | null> {
    const root = await DeviceBinding.load(GatewayChannels.vault(d.deviceId)); if (!root || !current() || !this.enabled(d).includes(target)) { return null; }
    const secret = await GatewayChannels.token(root.token, d.anchor, target), cookie = root.name + '=' + secret;
    // All cookie slots touched by a same-host HTTP/HTTPS handoff must belong to this binding.
    const host = url.URL.parseURL(target).hostname, secure = 'https://' + url.URL.parseURL(target).host;
    const read = (base: string): string => { const found = DeviceBinding.credential(DeviceBinding.cookies(base), root.name); return found ? found.name + '=' + found.token : ''; };
    const before = read(secure), plain = read('http://' + url.URL.parseURL(target).host), sourceCookie = read(source);
    const retained = await DeviceBinding.load(target), known: string[] = [];
    for (const endpoint of [...d.endpoints, d.anchor]) { known.push(root.name + '=' + await GatewayChannels.token(root.token, d.anchor, endpoint)); }
    if (!current() || (before && !known.includes(before)) || (plain && !known.includes(plain)) || (sourceCookie && !known.includes(sourceCookie)) ||
      (retained && (retained.name !== root.name || !known.includes(retained.name + '=' + retained.token)))) { return null; }
    const sameHost = url.URL.parseURL(source).hostname === host;
    const expected = sameHost ? cookie : sourceCookie;
    const write = (value: string, isSecure: boolean): void => { webview.WebCookieManager.configCookieSync(secure + '/',
      (value || root.name + '=; Max-Age=0') + '; Path=/; HttpOnly; SameSite=Strict' + (isSecure ? '; Secure' : ''), false, true); };
    write(cookie, DirectTransport.secure(target).startsWith('https://'));
    const written = (): boolean => read(target) === cookie && read(source) === expected;
    return { cookie, valid: (): boolean => current() && written(), rollback: (): void => { if (written()) { write(before, !!before && before !== plain); } } };
  }
}
