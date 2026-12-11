import { util, url } from '@kit.ArkTS';
import { common } from '@kit.AbilityKit';
import { asset } from '@kit.AssetStoreKit';
import { preferences } from '@kit.ArkData';
import { GatewayUrl } from './GatewayUrl';

/** DSH URLs may contain credentials. They must never enter the gateway address store. */
export class DshMobileUrl {
  static connection(input: string): string {
    const value = input.trim();
    if (!value || value.length > 8192 || /[\u0000-\u0020\u007f\\]/.test(value) || !/^https?:\/\//i.test(value)) { throw new Error('DSH Mobile 地址无效'); }
    const parsed = url.URL.parseURL(value);
    if (!parsed.hostname || parsed.username || parsed.password || parsed.port === '0' || Number(parsed.port) > 65535) { throw new Error('DSH Mobile 地址无效'); }
    const localV6 = /^\[(?:f[cd][0-9a-f]{2}:|fe[89ab][0-9a-f]:)/i.test(parsed.hostname) && !parsed.hostname.includes('%');
    if (parsed.protocol !== 'https:' && !(parsed.protocol === 'http:' && (GatewayUrl.isLocalHost(parsed.hostname) || localV6))) {
      throw new Error('公网地址必须使用 HTTPS；HTTP 仅限局域网');
    }
    // Preserve encoded paths, query and fragment exactly; never show them in a card.
    return value.replace(/^https?:\/\/[^/?#]+/i, parsed.origin).replace(/^(https?:\/\/[^/?#]+)(?=[?#]|$)/, '$1/');
  }
  static display(value: string): string { return url.URL.parseURL(DshMobileUrl.connection(value)).origin; }
  static sameOrigin(value: string, base: string): boolean {
    try { return DshMobileUrl.display(value) === DshMobileUrl.display(base); } catch { return false; }
  }
}

export interface DshEntry { id: string; name: string; origin: string; recent: number; }
export class DshMobileStore {
  private prefs: preferences.Preferences | null = null;
  private encoder: util.TextEncoder = new util.TextEncoder();
  async init(context: common.Context): Promise<void> { this.prefs = await preferences.getPreferences(context, 'bridge_dsh_mobile'); }
  list(): DshEntry[] { try { return JSON.parse(this.prefs?.getSync('entries', '[]') as string) as DshEntry[]; } catch { return []; } }
  private async write(rows: DshEntry[]): Promise<void> {
    if (!this.prefs) { throw new Error('DSH Mobile 尚未就绪'); }
    this.prefs.putSync('entries', JSON.stringify(rows)); await this.prefs.flush();
  }
  private alias(id: string): Uint8Array {
    if (!/^[a-f0-9-]{36}$/.test(id)) { throw new Error('DSH Mobile 连接无效'); }
    return this.encoder.encodeInto('bridge-dsh-mobile-' + id);
  }
  async load(id: string): Promise<string> {
    const query: asset.AssetMap = new Map(); query.set(asset.Tag.ALIAS, this.alias(id)); query.set(asset.Tag.RETURN_TYPE, asset.ReturnType.ALL);
    const rows = await asset.query(query);
    if (rows.length !== 1) { throw new Error('无法读取 DSH Mobile 连接，请重新添加'); }
    return DshMobileUrl.connection(util.TextDecoder.create('utf-8').decodeToString(rows[0].get(asset.Tag.SECRET) as Uint8Array));
  }
  async save(input: string): Promise<DshEntry> {
    const value = DshMobileUrl.connection(input), rows = this.list();
    for (const row of rows) { try { if (await this.load(row.id) === value) { return row; } } catch {} }
    const row: DshEntry = { id: util.generateRandomUUID(), name: 'DSH Mobile', origin: DshMobileUrl.display(value), recent: 0 };
    const attributes: asset.AssetMap = new Map(); attributes.set(asset.Tag.ALIAS, this.alias(row.id));
    attributes.set(asset.Tag.SECRET, this.encoder.encodeInto(value)); attributes.set(asset.Tag.ACCESSIBILITY, asset.Accessibility.DEVICE_UNLOCKED);
    await asset.add(attributes); await this.write([...rows, row]); return row;
  }
  async rename(id: string, name: string): Promise<void> {
    if (!name.trim() || name.trim().length > 80) { throw new Error('请输入 1–80 个字符的名称'); }
    await this.write(this.list().map(row => row.id === id ? { id: row.id, name: name.trim(), origin: row.origin, recent: row.recent } : row));
  }
  async connected(id: string): Promise<void> {
    await this.write(this.list().map(row => row.id === id ? { id: row.id, name: row.name, origin: row.origin, recent: Date.now() } : row));
  }
  async remove(id: string): Promise<void> {
    const query: asset.AssetMap = new Map(); query.set(asset.Tag.ALIAS, this.alias(id)); await asset.remove(query);
    await this.write(this.list().filter(row => row.id !== id));
  }
}
