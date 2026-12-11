import { pushService } from '@kit.PushKit';
import { common } from '@kit.AbilityKit';
import { BusinessError } from '@kit.BasicServicesKit';
import { preferences } from '@kit.ArkData';
import { util } from '@kit.ArkTS';
import { ArchiveObject } from './OfflineArchive';
import { GatewayHttp } from './GatewayHttp';
import { DeviceBinding } from './DeviceBinding';
import { PushIdentity } from './PushIdentity';

/** Optional system transport. No keepalive task, gateway password, or provider key. */
export class SystemPush {
  changed: (() => void) | undefined = undefined;
  status: string = '未开启';
  private prefs: preferences.Preferences | null = null;
  private token: string = '';
  private generation: number = 0;
  private retryAfter: number = 0;
  private queue: Promise<void> = Promise.resolve();
  private registered: Map<string, string> = new Map();
  private state(value: string): void { this.status = value; this.changed?.(); }
  private serial(work: () => Promise<void>): Promise<void> {
    const result = this.queue.then(work); this.queue = result.catch(() => {}); return result;
  }
  async init(context: common.UIAbilityContext): Promise<void> {
    this.prefs = await preferences.getPreferences(context, 'bridge_system_push');
    if (!this.prefs.getSync('device', '')) { this.prefs.putSync('device', util.generateRandomUUID(true)); await this.prefs.flush(); }
    // Token deletion interrupted by process death is retried before any enrollment.
    this.changed?.(); this.retry().catch(() => {});
  }
  enabled(): boolean { return this.prefs?.getSync('enabled', false) === true; }
  private failure(error: BusinessError): void {
    const code = error?.code;
    this.state(code === 1000900010 ? '应用签名尚未配置' : code === 1000900012 ? '华为推送尚未开通' :
      code === 1000900014 ? '当前设备不支持' : '推送连接失败，可重试');
  }
  async setEnabled(value: boolean): Promise<void> {
    if (!this.prefs) { return; }
    this.generation++; this.retryAfter = 0; this.prefs.putSync('enabled', value); await this.prefs.flush();
    if (!value) { await this.reset(); return; }
    await this.prepare();
  }
  async prepare(): Promise<void> {
    const generation = this.generation;
    return this.serial(async () => {
      if (!this.enabled() || generation !== this.generation || this.token || Date.now() < this.retryAfter) { return; }
      if (this.prefs?.getSync('revoking', false) === true) { this.state('关闭待同步，请重试'); return; }
      this.state('正在连接推送');
      try {
        const token = await pushService.getToken();
        // Persist the revocation obligation even if the switch changed during getToken.
        this.prefs?.putSync('has-token', true); await this.prefs?.flush();
        if (generation !== this.generation || !this.enabled()) { return; }
        this.token = token; this.state('等待连接电脑');
      } catch (error) { if (generation === this.generation) { this.retryAfter = Date.now() + 60000; this.failure(error as BusinessError); } }
    });
  }
  async reset(): Promise<void> {
    this.generation++; this.token = ''; this.registered.clear();
    if (!this.prefs) { return; }
    this.prefs.putSync('revoking', true); await this.prefs.flush();
    return this.serial(async () => {
      try {
        if (this.prefs?.getSync('has-token', false) === true) { await pushService.deleteToken(); }
        this.prefs?.putSync('has-token', false); this.prefs?.putSync('revoking', false); await this.prefs?.flush();
        this.state(this.enabled() ? '等待连接电脑' : '未开启');
      } catch { this.state('关闭待同步，请重试'); }
    });
  }
  async retry(): Promise<void> {
    this.retryAfter = 0; this.registered.clear();
    if (this.prefs?.getSync('revoking', false) === true) { await this.reset(); }
    await this.prepare();
  }
  async enroll(source: string, base: string, cookie: string, proof: ArchiveObject, current: () => boolean): Promise<void> {
    const generation = this.generation;
    if (!this.enabled() || !current()) { return; }
    await this.prepare();
    return this.serial(async () => {
      const valid = (): boolean => generation === this.generation && this.enabled() && !!this.token &&
        current() && DeviceBinding.cookies(base) === cookie;
      if (!valid() || proof['authenticated'] !== true || typeof proof['csrf'] !== 'string') { return; }
      const signature = base + ':' + cookie;
      if (this.registered.get(source) === signature) { return; }
      try {
        const http = new GatewayHttp(10000), status = await http.json(base, '/api/mobile/push', cookie) as ArchiveObject;
        if (!valid()) { return; }
        if (status['huawei'] !== true) { this.state('网关未配置推送'); return; }
        const route = await PushIdentity.route(source);
        if (!valid()) { return; }
        const result = await http.request(base, '/api/mobile/push', cookie, 64000, undefined,
          JSON.stringify({ deviceId: this.prefs?.getSync('device', ''), kind: 'huawei', token: this.token, route, enabled: true }),
          { 'X-CSRF-Token': proof['csrf'] as string });
        if (!valid()) { return; }
        if (result.status !== 200 || (JSON.parse(util.TextDecoder.create('utf-8', { ignoreBOM: true }).decodeToString(result.data)) as ArchiveObject)['registered'] !== true) { throw new Error('未注册'); }
        this.registered.set(source, signature); this.state('已注册系统推送');
      } catch { if (valid()) { this.state('推送注册失败，可重试'); } }
    });
  }
}
