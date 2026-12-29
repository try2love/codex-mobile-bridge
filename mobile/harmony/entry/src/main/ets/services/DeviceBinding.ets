import { DirectTransport } from './DirectTransport';
import { CloudScope } from './CloudScope';
import { asset } from '@kit.AssetStoreKit';
import { util } from '@kit.ArkTS';
import { BusinessError } from '@kit.BasicServicesKit';
import { webview } from '@kit.ArkWeb';
import { Digest } from './Digest';
import { GatewayHttp } from './GatewayHttp';
import { GatewayUrl } from './GatewayUrl';

export interface BindingValue { name: string; token: string; }
interface BindingAuth { authenticated?: boolean; cookieName?: string; }

/** Stores only a server-issued, revocable session token; never a gateway password. */
export class DeviceBinding {
  private static encoder: util.TextEncoder = new util.TextEncoder();
  private static async alias(base: string): Promise<Uint8Array> {
    return DeviceBinding.encoder.encodeInto('bridge-binding-' + await Digest.sha256(DeviceBinding.encoder.encodeInto(GatewayUrl.origin(base))));
  }
  static cookies(base: string): string {
    if (!base) { return ''; }
    const cloudCredential = CloudScope.credential(base);
    if (cloudCredential !== undefined) { return cloudCredential; }
    try {
      return webview.WebCookieManager.fetchCookieSync(DirectTransport.secure(base) + '/', false);
    } catch (error) {
      if ((error as BusinessError)?.code === 17100002) { return ''; }
      throw error as Error;
    }
  }
  static credential(cookie: string, name: string): BindingValue | null {
    if (!/^codex_mobile_session(?:_[a-f0-9]{24})?$/.test(name)) { return null; }
    const matches = cookie.split(';').map(part => part.trim()).filter(part => part.startsWith(name + '='));
    if (matches.length !== 1) { return null; }
    const token = matches[0].slice(name.length + 1);
    return /^[A-Za-z0-9_-]{32,128}$/.test(token) ? { name, token } : null;
  }
  static async capture(base: string, cookie: string, name: string): Promise<void> {
    if (CloudScope.get(base)) { return; }
    const saved = DeviceBinding.credential(cookie, name); if (!saved) { return; }
    const attributes: asset.AssetMap = new Map();
    attributes.set(asset.Tag.ALIAS, await DeviceBinding.alias(base));
    attributes.set(asset.Tag.SECRET, DeviceBinding.encoder.encodeInto(JSON.stringify(saved)));
    attributes.set(asset.Tag.ACCESSIBILITY, asset.Accessibility.DEVICE_UNLOCKED);
    attributes.set(asset.Tag.CONFLICT_RESOLUTION, asset.ConflictResolution.OVERWRITE);
    await asset.add(attributes);
  }
  static async clear(base: string): Promise<void> {
    if (CloudScope.get(base)) { return; }
    const query: asset.AssetMap = new Map(); query.set(asset.Tag.ALIAS, await DeviceBinding.alias(base)); await asset.remove(query);
  }
  static async load(base: string): Promise<BindingValue | null> {
    const query: asset.AssetMap = new Map(); query.set(asset.Tag.ALIAS, await DeviceBinding.alias(base)); query.set(asset.Tag.RETURN_TYPE, asset.ReturnType.ALL);
    try {
      const entries = await asset.query(query); if (entries.length !== 1) { return null; }
      const saved = JSON.parse(util.TextDecoder.create('utf-8', { ignoreBOM: true }).decodeToString(entries[0].get(asset.Tag.SECRET) as Uint8Array)) as BindingValue;
      return DeviceBinding.credential(saved.name + '=' + saved.token, saved.name);
    } catch { return null; }
  }
  static async open(base: string, target: string): Promise<string> {
    const pairing = GatewayUrl.pairingToken(target);
    if (pairing) { return DirectTransport.local({ 'op': 'directOpen', 'origin': base, 'secret': pairing }); }
    const saved = await DeviceBinding.load(base);
    const existing = DirectTransport.session(DeviceBinding.cookies(base), saved?.name || '');
    const cookie = existing || (saved ? saved.name + '=' + saved.token : '');
    return DirectTransport.local({ 'op': 'directOpen', 'origin': base, 'cookie': cookie });
  }
  static async remember(page: string, base: string, current: () => boolean): Promise<boolean> {
    const result = await DirectTransport.command({ 'op': 'directCookie', 'base': page, 'origin': base });
    const cookie = DirectTransport.session(result['cookie'] as string);
    if (!cookie || !current()) { return false; }
    webview.WebCookieManager.configCookieSync(DirectTransport.secure(base) + '/',
      cookie + '; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=34560000', false, true);
    await webview.WebCookieManager.saveCookieAsync();
    if (!current()) { return false; }
    await DeviceBinding.capture(base, cookie, cookie.split('=')[0]);
    return current();
  }
  static async restore(base: string, current: () => boolean): Promise<boolean> {
    if (CloudScope.get(base)) { return false; }
    if (!current() || /(?:^|;\s*)codex_mobile_session(?:_[a-f0-9]{24})?=/.test(DeviceBinding.cookies(base))) { return false; }
    const saved = await DeviceBinding.load(base); if (!saved || !current()) { return false; }
    const cookie = saved.name + '=' + saved.token;
    let proof: BindingAuth;
    try { proof = await new GatewayHttp(4000).json(base, '/api/auth', cookie) as BindingAuth; } catch { return false; }
    if (proof.authenticated !== true || (proof.cookieName || 'codex_mobile_session') !== saved.name) {
      if (current() && !DirectTransport.direct(base)) { await DeviceBinding.clear(base); } return false;
    }
    if (!current() || /(?:^|;\s*)codex_mobile_session(?:_[a-f0-9]{24})?=/.test(DeviceBinding.cookies(base))) { return false; }
    const prefix = base.slice(GatewayUrl.httpOrigin(base).length) || '/';
    webview.WebCookieManager.configCookieSync(DirectTransport.secure(base) + '/', cookie + '; Path=' + prefix + '; HttpOnly; SameSite=Strict' +
      (DirectTransport.secure(base).startsWith('https://') ? '; Secure' : ''), false, true);
    await webview.WebCookieManager.saveCookieAsync(); return true;
  }
}
