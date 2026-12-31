import { CloudDiagnostics } from './CloudDiagnostics';
import { common, wantAgent, bundleManager } from '@kit.AbilityKit';
import { notificationManager } from '@kit.NotificationKit';
import { preferences } from '@kit.ArkData';
import { util } from '@kit.ArkTS';
import { ArchiveAccount, ArchiveObject } from './OfflineArchive';
import { GatewayHttp } from './GatewayHttp';
import { DeviceBinding } from './DeviceBinding';
import { CloudConnection } from './CloudAccount';
import { CloudScope } from './CloudScope';
import { GatewayUrl } from './GatewayUrl';
import { Digest } from './Digest';
import { PushIdentity } from './PushIdentity';

/** The foreground owns connections. A granted handoff can only finish the current delivery. */
export class TaskNotifications {
  status: string = '暂未连接';
  statusChanged: (() => void) | undefined = undefined;
  private setStatus(value: string): void {
    if (this.status !== value) { this.status = value; this.statusChanged?.(); }
  }
  summary: ((base: string, snapshot: ArchiveObject) => void) | undefined = undefined;
  updatesEnabled: (() => boolean) | undefined = undefined;
  appUpdate: ((snapshot: ArchiveObject) => void) | undefined = undefined;
  registerPush: ((source: string, base: string, cookie: string, proof: ArchiveObject, current: () => boolean) => void) | undefined = undefined;
  private prefs: preferences.Preferences | null = null;
  private context: common.UIAbilityContext | null = null;
  private http: GatewayHttp = new GatewayHttp(75000);
  private changes: GatewayHttp = new GatewayHttp(3600000);
  private generation: number = 0;
  private timer: number = -1;
  private foreground: boolean = true;
  private receiving: boolean = false;
  private deliveryDone: (() => void) | undefined = undefined;
  private base: string = '';
  private cookie: string = '';
  private identity: string = '';
  private gateway: string = '';
  private archiveGateway: string = '';
  private account: ArchiveAccount | null = null;
  private cloud: CloudConnection | null = null;
  private key(): string { return this.cloud?.archiveOrigin || (this.account ? 'direct:' + this.account.gateway + ':' + this.account.identity : this.base); }
  async init(context: common.UIAbilityContext): Promise<void> {
    this.context = context; this.prefs = await preferences.getPreferences(context, 'bridge_task_notifications');
  }
  sourceKey(): string { return this.key(); }
  directOrigin(): string { return this.account && !this.cloud ? this.base : ''; }
  private migrateTasks(): void {
    if (this.prefs?.getSync('tasks-enabled', '') === '' && this.prefs?.getSync('enabled:' + this.key(), false) === true) {
      this.prefs.putSync('tasks-enabled', true); this.prefs.flush().catch(() => {});
    }
  }
  tasksEnabled(): boolean { return this.prefs?.getSync('tasks-enabled', this.prefs?.getSync('enabled:' + this.key(), false) === true) === true; }
  sourceEnabled(key: string = this.key()): boolean { return this.prefs?.getSync('enabled:' + key, true) === true; }
  enabled(): boolean { return !!this.base && this.tasksEnabled() && this.sourceEnabled(); }
  async enableTasks(value: boolean): Promise<void> {
    if (!this.context || !this.prefs) { throw new Error('通知尚未就绪'); }
    if (value) { await notificationManager.requestEnableNotification(this.context); }
    this.prefs.putSync('tasks-enabled', value); await this.prefs.flush(); this.restart();
  }
  async enableSource(value: boolean, key: string = this.key()): Promise<void> {
    if (!this.prefs || !/^(?:direct:[a-f0-9]{32}:[a-f0-9]{64}|https:\/\/[a-f0-9]{64}\.cloud\.codexbridge\.invalid)$/.test(key)) { throw new Error('请先登录电脑网关'); }
    this.prefs.putSync('enabled:' + key, value); await this.prefs.flush(); this.restart();
  }
  async enable(value: boolean): Promise<void> {
    if (!this.context || !this.prefs || !this.base) { throw new Error('请先登录电脑网关'); }
    if (value) { await notificationManager.requestEnableNotification(this.context); }
    if (value) { this.prefs.putSync('tasks-enabled', true); }
    this.prefs.putSync('enabled:' + this.key(), value); await this.prefs.flush(); this.restart();
  }
  configure(account: ArchiveAccount, base: string, cookie: string, gateway: string = account.gateway): void {
    if (this.base === base && this.cookie === cookie && this.identity === account.identity) { return; }
    this.account = account;
    const key = 'direct:' + account.gateway + ':' + account.identity;
    if (this.prefs?.getSync('enabled:' + key, '') === '' && this.prefs?.getSync('enabled:' + base, '') !== '') {
      this.prefs?.putSync('enabled:' + key, this.prefs?.getSync('enabled:' + base, false) === true); this.prefs?.flush().catch(() => {});
    }
    this.base = base; this.cookie = cookie; this.identity = account.identity; this.gateway = gateway; this.archiveGateway = account.gateway; this.cloud = null; this.migrateTasks(); this.restart();
  }
  async move(base: string, cookie: string): Promise<void> {
    if (this.cloud || !this.account || base === this.base) { return; }
    const account = this.account, generation = this.generation, gateway = this.gateway;
    const auth = await new GatewayHttp(4000).json(base, '/api/auth', cookie) as ArchiveObject;
    const sync = auth['sessionSync'] as ArchiveObject;
    if (generation !== this.generation || !this.foreground || DeviceBinding.cookies(base) !== cookie ||
      !auth['authenticated'] || !sync || sync['gatewayId'] !== gateway || sync['identity'] !== account.identity) { return; }
    this.configure(account, base, cookie, gateway);
  }
  configureCloud(source: CloudConnection): void {
    if (this.base === source.origin && this.cookie === 'cloud:' + source.authority) { return; }
    this.base = source.origin; this.cookie = 'cloud:' + source.authority; this.identity = source.archiveOrigin;
    this.account = null; this.cloud = source; this.gateway = source.binding; this.archiveGateway = ''; this.migrateTasks(); this.restart();
  }
  recover(): void { this.restart(); }
  route(key: string): ArchiveObject | null {
    if (!/^[a-f0-9]{64}$/.test(key)) { return null; }
    try { return JSON.parse(this.prefs?.getSync('route:' + key, '') as string) as ArchiveObject; } catch { return null; }
  }
  history(): ArchiveObject[] {
    try {
      const rows: ArchiveObject[] = [];
      for (const key of JSON.parse(this.prefs?.getSync('routes', '[]') as string) as string[]) {
        const row = this.route(key); if (row) { row['key'] = key; rows.push(row); }
      }
      return rows;
    } catch { return []; }
  }
  private async verifiedRead(): Promise<ArchiveObject> {
    const base = this.base, cookie = this.cookie, identity = this.identity;
    if (!base || !cookie || !this.foreground || DeviceBinding.cookies(base) !== cookie) { throw new Error('请先连接并登录电脑'); }
    const proof = await new GatewayHttp(10000).json(base, '/api/auth', cookie) as ArchiveObject;
    const sync = proof['sessionSync'] as ArchiveObject;
    if (base !== this.base || cookie !== this.cookie || identity !== this.identity || !this.foreground || DeviceBinding.cookies(base) !== cookie ||
      proof['authenticated'] !== true || (this.cloud ? proof['notifications'] !== true : sync?.['gatewayId'] !== this.gateway || sync?.['identity'] !== identity)) {
      throw new Error('通知连接已变化');
    }
    return proof;
  }
  async inbox(): Promise<ArchiveObject> {
    const base = this.base, cookie = this.cookie, identity = this.identity;
    await this.verifiedRead();
    const data = await new GatewayHttp(10000).json(base, '/api/mobile/events?after=0', cookie) as ArchiveObject;
    if (base !== this.base || cookie !== this.cookie || !this.foreground || DeviceBinding.cookies(base) !== cookie) { throw new Error('通知连接已变化'); }
    if (data['enabled'] !== true) { throw new Error('请在电脑网关开启手机 App 通知收件箱'); }
    if (typeof data['streamId'] !== 'string' || !Number.isSafeInteger(data['cursor']) || !Array.isArray(data['events'])) { throw new Error('无效通知快照'); }
    const cleared = this.prefs?.getSync('cleared:' + this.key() + ':' + data['streamId'], 0) as number;
    const rows: ArchiveObject[] = [];
    for (const event of data['events'] as ArchiveObject[]) {
      if (base !== this.base || cookie !== this.cookie || identity !== this.identity || !this.foreground || DeviceBinding.cookies(base) !== cookie) { throw new Error('通知连接已变化'); }
      if (!Number.isSafeInteger(event['sequence']) || (event['sequence'] as number) <= 0 || (event['sequence'] as number) > (data['cursor'] as number)) { throw new Error('无效通知顺序'); }
      if ((event['sequence'] as number) <= cleared) { continue; }
      rows.unshift(await this.routeFor(data['streamId'] as string, event));
    }
    data['rows'] = rows; return data;
  }
  async pushRoute(route: string, stream: string, sequence: number): Promise<ArchiveObject | null> {
    const key = this.key();
    if (!this.enabled() || await PushIdentity.route(key) !== route) { return null; }
    const snapshot = await this.inbox();
    if (key !== this.key() || snapshot['streamId'] !== stream) { return null; }
    return (snapshot['rows'] as ArchiveObject[]).find(row => row['sequence'] === sequence) || null;
  }
  async clearInbox(snapshot: ArchiveObject): Promise<void> {
    const base = this.base, cookie = this.cookie, key = this.key();
    const proof = await this.verifiedRead();
    if (typeof proof['csrf'] !== 'string' || typeof snapshot['streamId'] !== 'string' || !Number.isSafeInteger(snapshot['cursor'])) { throw new Error('无法安全清空通知'); }
    const result = await new GatewayHttp(10000).request(base, '/api/mobile/events/read', cookie, 512000, undefined,
      JSON.stringify({ provider: 'all', streamId: snapshot['streamId'], through: snapshot['cursor'] }), { 'X-CSRF-Token': proof['csrf'] as string });
    if (result.status !== 200 || base !== this.base || cookie !== this.cookie || DeviceBinding.cookies(base) !== cookie) { throw new Error('通知连接已变化'); }
    this.prefs?.putSync('cleared:' + key + ':' + snapshot['streamId'], snapshot['cursor'] as number);
    for (const row of this.history()) {
      if (row['source'] === key && row['stream'] === snapshot['streamId'] && (row['sequence'] as number) <= (snapshot['cursor'] as number)) {
        const id = row['key'] as string; this.prefs?.deleteSync('route:' + id);
        await notificationManager.cancel(parseInt(id.slice(0, 7), 16), id).catch(() => {});
        // Push Kit uses the default label; local notifications retain their route label.
        await notificationManager.cancel(parseInt(id.slice(0, 7), 16)).catch(() => {});
      }
    }
    await this.prefs?.flush(); this.recover();
  }
  private async routeFor(stream: string, event: ArchiveObject, delivery?: number): Promise<ArchiveObject> {
    const base = this.base, cookie = this.cookie, identity = this.identity;
    const update = event['kind'] === 'appUpdate';
    const messageId = update ? await Digest.sha256(new util.TextEncoder().encodeInto(JSON.stringify(['app-update', event['version']]))) :
      await PushIdentity.message(await PushIdentity.route(this.key()), stream, event['sequence'] as number);
    if (base !== this.base || cookie !== this.cookie || identity !== this.identity ||
      (!this.foreground && (update || delivery === undefined || !this.current(delivery))) || DeviceBinding.cookies(base) !== cookie) { throw new Error('通知连接已变化'); }
    const target = event['quotaRoute'] || event['threadId'];
    const thread = typeof target === 'string' ? target : '', host = typeof event['host'] === 'string' ? event['host'] as string : 'local';
    if (thread) { GatewayUrl.chat(this.base, thread, host); }
    return { 'key': messageId, 'base': this.cloud?.archiveOrigin || this.base, 'profile': this.cloud?.profile || '', 'binding': this.cloud?.binding || '', 'name': this.cloud?.name || '', 'gateway': this.archiveGateway, 'identity': this.identity, 'thread': thread, 'host': host, 'appUpdate': update,
      'source': this.key(), 'stream': stream, 'sequence': event['sequence'] || 0, 'title': String(event['title'] || '任务提醒').slice(0, 160), 'body': String(event['quotaDetail'] || event['body'] || '').slice(0, 600), 'time': typeof event['createdAt'] === 'number' ? (event['createdAt'] as number) * 1000 : Date.now() };
  }
  private async record(stream: string, event: ArchiveObject, generation: number): Promise<string> {
    const route = await this.routeFor(stream, event, generation), messageId = route['key'] as string;
    this.prefs?.putSync('route:' + messageId, JSON.stringify(route));
    const keys = JSON.parse(this.prefs?.getSync('routes', '[]') as string) as string[];
    const next = [messageId, ...keys.filter(key => key !== messageId)];
    for (const key of next.slice(64)) { this.prefs?.deleteSync('route:' + key); }
    this.prefs?.putSync('routes', JSON.stringify(next.slice(0, 64))); await this.prefs?.flush(); return messageId;
  }
  detach(): void { this.stop(); this.base = ''; this.cookie = ''; this.identity = ''; this.cloud = null; this.account = null; this.setStatus('暂未连接'); }
  canFinishDelivery(): boolean {
    return this.foreground && this.receiving && this.enabled() && this.current(this.generation);
  }
  visibility(foreground: boolean, done?: () => void): void {
    this.foreground = foreground;
    if (!foreground && done) { this.deliveryDone = done; return; }
    this.restart();
  }
  private stop(): void {
    const done = this.deliveryDone;
    this.deliveryDone = undefined; this.receiving = false;
    this.generation++; clearTimeout(this.timer); this.timer = -1; this.http.cancel(); this.changes.cancel();
    done?.();
  }
  private current(generation: number): boolean {
    if (generation !== this.generation || (!this.foreground && (!this.deliveryDone || !this.enabled())) || !this.base || !this.cookie ||
      !(this.enabled() || this.updatesEnabled?.() === true)) { return false; }
    // ArkWeb may still be starting when the foreground or network callback arrives.
    try { return DeviceBinding.cookies(this.base) === this.cookie; }
    catch { return false; }
  }
  private restart(): void {
    this.stop(); const generation = this.generation;
    if (this.current(generation)) { this.setStatus('等待同步'); this.subscribe(generation, 1).catch(() => {}); }
    else { this.setStatus('暂未连接'); }
  }
  private rejectLogin(generation: number): void {
    if (generation !== this.generation) { return; }
    this.stop(); this.setStatus('请重新登录');
  }
  private async checkpoint(binding: string): Promise<ArchiveObject> {
    try {
      const raw = this.prefs?.getSync('checkpoint:' + this.key(), '') as string;
      const saved = JSON.parse(raw) as ArchiveObject;
      if (saved['binding'] === binding && typeof saved['streamId'] === 'string' && (saved['streamId'] as string).length <= 128 &&
        Number.isSafeInteger(saved['cursor']) && (saved['cursor'] as number) >= 0) { return saved; }
    } catch {}
    return { 'binding': binding, 'streamId': '', 'cursor': 0 };
  }
  private async save(checkpoint: ArchiveObject, generation: number): Promise<void> {
    if (!this.current(generation) || !this.prefs) { throw new Error('通知连接已变化'); }
    this.prefs.putSync('checkpoint:' + this.key(), JSON.stringify(checkpoint)); await this.prefs.flush();
  }
  private async post(stream: string, event: ArchiveObject, generation: number): Promise<void> {
    const valid = (): boolean => this.current(generation) && (this.foreground || event['kind'] !== 'appUpdate');
    if (!this.context || !valid()) { throw new Error('通知连接已变化'); }
    const messageId = await this.record(stream, event, generation);
    if (!valid()) { throw new Error('通知连接已变化'); }
    const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
    const agent = await wantAgent.getWantAgent({ wants: [{ bundleName: info.name, abilityName: 'EntryAbility', parameters: { 'bridgeNotification': messageId } }],
      operationType: wantAgent.OperationType.START_ABILITY, requestCode: parseInt(messageId.slice(0, 7), 16), wantAgentFlags: [wantAgent.WantAgentFlags.UPDATE_PRESENT_FLAG] });
    if (!valid()) { throw new Error('通知连接已变化'); }
    const started = Date.now();
    await notificationManager.publish({ id: parseInt(messageId.slice(0, 7), 16), label: messageId, appMessageId: messageId,
      notificationSlotType: notificationManager.SlotType.SOCIAL_COMMUNICATION, tapDismissed: true, isAlertOnce: true, wantAgent: agent,
      content: { notificationContentType: notificationManager.ContentType.NOTIFICATION_CONTENT_BASIC_TEXT,
        normal: { title: String(event['title'] || '任务提醒').slice(0, 160), text: String(event['body'] || '电脑任务有新进展').slice(0, 600) } } });
    CloudDiagnostics.record('notice.post', 'shown', started);
  }
  async postUpdate(version: string): Promise<void> {
    const generation = this.generation;
    if (!this.foreground || this.updatesEnabled?.() !== true || !await notificationManager.isNotificationEnabled()) { throw new Error('更新提醒尚未启用'); }
    await this.post('', { 'kind': 'appUpdate', 'version': version, 'title': '发现新版本 ' + version, 'body': '查看新版与更新方式' }, generation);
    if (!this.current(generation)) { throw new Error('通知连接已变化'); }
  }
  private async subscribe(generation: number, backoff: number): Promise<void> {
    if (!this.current(generation)) { return; }
    let dirty = false, reading = false, line = '', bodyFailed = false, invalid = false;
    const decoder = util.TextDecoder.create('utf-8', { ignoreBOM: true });
    const refresh = async (): Promise<void> => {
      dirty = true;
      if (reading) { return; }
      reading = true;
      try {
        while (dirty && this.current(generation)) {
          dirty = false; await this.receive(generation); backoff = 1;
        }
      } catch (error) {
        // A late read owns only the stream that requested it.
        if (generation !== this.generation) { return; }
        if (error instanceof Error && /^网关请求失败 (401|403)$/.test(error.message)) { this.rejectLogin(generation); return; }
        bodyFailed = true; this.changes.cancel();
      }
      finally { reading = false; }
    };
    try {
      const proof = await this.http.json(this.base, '/api/auth', this.cookie) as ArchiveObject;
      const sync = proof['sessionSync'] as ArchiveObject;
      if (!this.current(generation)) { return; }
      if (proof['authenticated'] !== true || (this.cloud ? proof['notifications'] !== true :
        (sync?.['version'] !== 1 || sync['gatewayId'] !== this.gateway || sync['identity'] !== this.identity))) {
        this.rejectLogin(generation); return;
      }
      // Notification-only cloud grants deliberately cannot register a push device.
      // Cloud registration happens only through an authenticated workbench view.
      if (!this.cloud && this.enabled()) { this.registerPush?.(this.key(), this.base, this.cookie, proof, () => this.foreground && this.current(generation) && this.enabled()); }
      const result = await this.changes.request(this.base, '/api/updates', this.cookie, 1024 * 1024, chunk => {
        if (!this.current(generation) || bodyFailed) { throw new Error('通知连接已变化'); }
        // RCP supplies body chunks before the final HTTP status. Error pages
        // must not hide a definite capability or authentication response.
        if (invalid) { return; }
        for (const char of decoder.decodeToString(new Uint8Array(chunk))) {
          if (char !== '\n') {
            if (line.length >= 128) { invalid = true; return; }
            line += char;
          } else {
            if (line === 'data: changed') { refresh().catch(() => {}); }
            else if (line && !line.startsWith(':')) { invalid = true; return; }
            line = '';
          }
        }
      });
      if ([401, 403].includes(result.status)) { this.rejectLogin(generation); return; }
      if ([404, 405, 501].includes(result.status)) { this.poll(generation).catch(() => {}); return; }
    } catch (error) { if (error instanceof Error && /^网关请求失败 (401|403)$/.test(error.message)) { this.rejectLogin(generation); return; } }
    if (generation !== this.generation) { return; }
    this.receiving = false;
    if (!this.foreground) { this.stop(); return; }
    if (this.current(generation)) {
      this.setStatus('正在重试');
      this.timer = setTimeout(() => { this.subscribe(generation, Math.min(30, backoff * 2)).catch(() => {}); }, backoff * 1000);
    }
  }

  private async poll(generation: number): Promise<void> {
    if (!this.current(generation)) { return; }
    let delay = 3000;
    try { delay = await this.receive(generation, true); }
    catch (error) {
      if (error instanceof Error && /^网关请求失败 (401|403)$/.test(error.message)) { this.rejectLogin(generation); return; }
      if (this.current(generation)) { this.setStatus('正在重试'); }
    }
    if (generation !== this.generation) { return; }
    this.receiving = false;
    if (!this.foreground) { this.stop(); return; }
    if (this.current(generation)) {
      this.timer = setTimeout(() => { this.poll(generation).catch(() => {}); }, delay);
    }
  }

  private async receive(generation: number, legacy: boolean = false): Promise<number> {
      const binding = await Digest.sha256(new util.TextEncoder().encodeInto(this.key()));
      if (!this.current(generation)) { return 0; }
      const checkpoint = await this.checkpoint(binding), stream = checkpoint['streamId'] as string;
      if (!this.current(generation)) { return 0; }
      const revision = checkpoint['revision'] as string;
      const waiting = legacy && !!stream && /^[a-f0-9]{32}$/.test(revision || '');
      if (waiting) { this.receiving = true; }
      const query = '?after=' + checkpoint['cursor'] + (waiting ? '&wait=60&streamId=' + encodeURIComponent(stream) + '&revision=' + revision : '') +
        (this.foreground && this.updatesEnabled?.() === true ? '&appUpdates=1' : '');
      const started = Date.now(); CloudDiagnostics.record('notice.inbox', 'start');
      const data = await this.http.json(this.base, '/api/mobile/events' + query, this.cookie) as ArchiveObject;
      if (!this.current(generation)) { return 0; }
      if (typeof data['streamId'] !== 'string' || !(data['streamId'] as string).length || (data['streamId'] as string).length > 128 ||
        !Number.isSafeInteger(data['cursor']) || (data['cursor'] as number) < 0 || !Array.isArray(data['events'])) { throw new Error('无效通知快照'); }
      const same = stream === data['streamId']; let previous = checkpoint['cursor'] as number;
      if (same && (data['cursor'] as number) < previous) { throw new Error('通知游标倒退'); }
      this.setStatus(data['enabled'] === true ? '已连接' : '网关通知未开启');
      if (this.foreground) {
        this.summary?.(this.cloud?.archiveOrigin || this.base, data);
        if (this.updatesEnabled?.() === true && data['appUpdate']) { this.appUpdate?.(data['appUpdate'] as ArchiveObject); }
      }
      CloudDiagnostics.record('notice.inbox', 'received', started);
      let delivered = false;
      if (same && data['enabled'] === true && this.enabled()) {
        for (const event of data['events'] as ArchiveObject[]) {
          const sequence = event['sequence'] as number;
          if (!Number.isSafeInteger(sequence) || sequence <= previous || sequence > (data['cursor'] as number)) { throw new Error('无效通知顺序'); }
          if (event['unread'] !== false) { await this.post(stream, event, generation); delivered = true; }
          previous = sequence; await this.save({ 'binding': binding, 'streamId': stream, 'cursor': sequence }, generation);
        }
      }
      // First use and stream replacement establish a baseline, never replay old alerts.
      await this.save({ 'binding': binding, 'streamId': data['streamId'], 'cursor': data['cursor'],
        'revision': data['enabled'] === true && data['longPoll'] === 60 ? data['revision'] || '' : '' }, generation);
      if (generation === this.generation) {
        this.receiving = data['enabled'] === true;
        // Unrelated SSE changes (e.g. summary refreshes) don't finish an outstanding batch.
        if (!this.foreground && (!this.receiving || !same || delivered)) { this.stop(); }
      }
      return waiting ? Math.max(250, 1000 - (Date.now() - started)) : 3000;
  }
}
