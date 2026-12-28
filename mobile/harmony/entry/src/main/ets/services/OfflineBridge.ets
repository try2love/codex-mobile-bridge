import { CloudScope } from './CloudScope';
import { webview } from '@kit.ArkWeb';
import { DocumentGuard } from './DocumentGuard';
import { GatewayHttp } from './GatewayHttp';
import { OfflineArchive, ArchiveObject, ArchiveAccount } from './OfflineArchive';
import { GatewayUrl } from './GatewayUrl';
import { DeviceBinding } from './DeviceBinding';
import { HistoryTransfer } from './HistoryTransfer';
import { NetworkPolicy } from './NetworkPolicy';
import { common } from '@kit.AbilityKit';

interface SyncIdentity { version: number; gatewayId: string; identity: string; }
interface ComputerName { name?: string; }
interface AuthProof { authenticated?: boolean; sessionSync?: SyncIdentity; computer?: ComputerName; cookieName?: string; }

export class OfflineBridge {
  private archive: OfflineArchive;
  private guard: DocumentGuard;
  private controller: webview.WebviewController;
  private token: string;
  private http: GatewayHttp = new GatewayHttp();
  private account: ArchiveAccount | null = null;
  private cookie: string = '';
  private proof: Promise<ArchiveAccount> | null = null;
  private authorizationRevision: number = 0;
  private transfers: HistoryTransfer | null = null;
  private network: NetworkPolicy | null = null;
  private context: common.UIAbilityContext | null = null;
  route: (() => string) | undefined = undefined;
  private base(): string { return this.route ? this.route() : this.guard.base; }
  authorized: ((account: ArchiveAccount, base: string, cookie: string, gateway: string) => void) | undefined = undefined;
  unauthorized: (() => void) | undefined = undefined;
  constructor(archive: OfflineArchive, guard: DocumentGuard, controller: webview.WebviewController, token: string) {
    this.archive = archive; this.guard = guard; this.controller = controller; this.token = token;
  }
  enableTransfers(transfers: HistoryTransfer, network: NetworkPolicy, context: common.UIAbilityContext): void {
    this.transfers = transfers; this.network = network; this.context = context;
  }
  async move(previous: string): Promise<void> {
    this.detach();
    const generation = this.guard.generation, cookie = DeviceBinding.cookies(this.base());
    const account = await this.archive.forAddress(previous);
    if (!account || !this.current(generation, cookie) || CloudScope.get(this.base())) { return; }
    // Establish the alias using fresh native auth; an old cache alone is never authority.
    await this.authorize({ 'type': 'auth', 'gatewayId': account.gateway, 'identity': account.identity }, generation, cookie);
    this.publish();
  }
  detach(): void { this.authorizationRevision++; this.account = null; this.cookie = ''; this.proof = null; this.http.cancel(); this.transfers?.cancel(); }
  private current(generation: number, cookie: string): boolean {
    return this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation) &&
      DeviceBinding.cookies(this.base()) === cookie;
  }
  enqueue(value: string): string | null {
    if (value.length > 2000000) { return null; }
    const event = JSON.parse(value) as ArchiveObject, id = event['requestId'] as string;
    if (!/^[0-9]{1,16}$/.test(id)) { return null; }
    const generation = this.guard.generation;
    const cookie = DeviceBinding.cookies(this.base());
    this.handle(event, generation, cookie).then(result => {
      if (this.current(generation, cookie)) { this.reply(id, true, result); }
    }).catch(() => { if (this.current(generation, cookie)) { this.reply(id, false, null); } });
    return 'queued';
  }
  private reply(id: string, ok: boolean, value: Object | null): void {
    this.controller.runJavaScript('window.CodexBridgeNativeOffline?.receive(' + JSON.stringify(this.token) + ',' +
      JSON.stringify({ id, ok, value }) + ')').catch(() => {});
  }
  private async authorize(event: ArchiveObject, generation: number, cookie: string): Promise<ArchiveAccount> {
    if (!cookie || !this.current(generation, cookie)) { throw new Error('登录已变化'); }
    if (this.proof) { await this.proof; }
    if (!this.account || this.cookie !== cookie || event['type'] === 'auth') {
      const base = this.base();
      const revision = this.authorizationRevision;
      const mappedGateway = await CloudScope.gateway(base, event['gatewayId'] as string);
      const archiveAddress = CloudScope.address(base);
      if (revision !== this.authorizationRevision || !this.current(generation, cookie)) { throw new Error('登录已变化'); }
      const proof = (async () => {
        const auth = await this.http.json(base, '/api/auth', cookie) as AuthProof;
        const sync = auth.sessionSync;
        if (revision !== this.authorizationRevision || !auth.authenticated || sync?.version !== 1 || !this.current(generation, cookie) ||
          sync.gatewayId !== event['gatewayId'] || sync.identity !== event['identity']) { throw new Error('离线身份核验失败'); }
        const account = await this.archive.serial(() => {
          if (revision !== this.authorizationRevision || !this.current(generation, cookie)) { throw new Error('登录已变化'); }
          return this.archive.bind(archiveAddress, auth.computer?.name || base, mappedGateway, sync.identity);
        }) as ArchiveAccount;
        if (revision !== this.authorizationRevision || !this.current(generation, cookie)) { throw new Error('登录已变化'); }
        this.account = account; this.cookie = cookie;
        this.authorized?.(account, base, cookie, sync.gatewayId);
        DeviceBinding.capture(base, cookie, auth.cookieName || 'codex_mobile_session').catch(() => {});
        return account;
      })();
      this.proof = proof;
      try { await proof; } finally { if (this.proof === proof) { this.proof = null; } }
    }
    if (!this.account || this.account.gateway !== await CloudScope.gateway(this.base(), event['gatewayId'] as string) || this.account.identity !== event['identity'] || !this.current(generation, cookie)) {
      throw new Error('离线身份不匹配');
    }
    return this.archive.current(this.account);
  }
  private async handle(event: ArchiveObject, generation: number, cookie: string): Promise<Object | null> {
    const type = event['type'] as string;
    if (type === 'ready' && CloudScope.get(this.base()) && this.current(generation, cookie)) {
      this.publish();
      return null;
    }
    if (type === 'preview') {
      const action = event['action'] as string, base = this.base();
      if (!CloudScope.get(base) || !this.current(generation, cookie) || !['list', 'session', 'transferAttachment'].includes(action)) { throw new Error('缓存预览不可用'); }
      const gateway = await CloudScope.gateway(base, event['gatewayId'] as string);
      const address = CloudScope.address(base);
      return this.archive.serial(async () => {
        if (!this.current(generation, cookie)) { throw new Error('页面已变化'); }
        const account = await this.archive.forAddress(address);
        if (!account || account.status !== 'valid' || account.gateway !== gateway || account.identity !== event['identity']) { throw new Error('缓存账号已变化'); }
        if (action === 'list') {
          if (event['snapshotOnly'] === true) {
            const snapshot: ArchiveObject = { 'sessions': [], 'composerWritable': false };
            return snapshot;
          }
          const result = await this.archive.list(account);
          result['composerWritable'] = false;
          return result;
        }
        if (action === 'session') { return this.archive.page(account, event['sessionId'] as string, event); }
        return this.transfers?.command(account, action, event) ?? null;
      });
    }
    if (type === 'auth' && event['status'] !== 'valid') {
      this.authorizationRevision++;
      this.unauthorized?.();
      const base = this.base(), address = CloudScope.address(base);
      const gateway = await CloudScope.gateway(base, event['gatewayId'] as string);
      await this.archive.serial(async () => {
        const previous = await this.archive.forAddress(address);
        if (previous && gateway === previous.gateway && event['identity'] === previous.identity) {
          await this.archive.status(previous, event['status'] as string);
        }
        return null;
      });
      DeviceBinding.clear(base).catch(() => {});
      this.account = null; this.cookie = ''; return this.facts();
    }
    const account = await this.authorize(event, generation, cookie);
    const current = (): boolean => this.current(generation, cookie);
    if (this.transfers && type === 'transferChunkFetch') { return this.transfers.fetch(account, event, this.base(), cookie, current); }
    if (this.transfers && (type === 'transferRecordCommit' || type === 'transferAttachmentCommit')) {
      return this.transfers.commit(account, event, type === 'transferAttachmentCommit', current);
    }
    if (this.transfers && this.context && type === 'transferAttachmentOpen') { return this.transfers.exportAttachment(this.context, account, event, current); }
    return this.archive.serial(async () => {
      if (!this.current(generation, cookie)) { throw new Error('登录已变化'); }
      const current = await this.archive.current(account);
      if (OfflineArchive.composerAction(type)) { return this.archive.composer(current, type, event); }
      if (type === 'catalog') {
        await this.archive.catalog(current, event); return { 'saved': true } as ArchiveObject;
      }
      if (type === 'merge') {
        if (!['manual', 'live'].includes(event['source'] as string) && !(event['source'] === 'prefetch' && this.network?.unmetered)) { throw new Error('不允许后台预取'); }
        const retained = await this.archive.merge(current, event);
        return { 'saved': true, 'retained': retained } as ArchiveObject;
      }
      if (type === 'appearance' || type === 'auth') {
        if (event['appearance']) { await this.archive.db.run('INSERT OR REPLACE INTO appearance VALUES(?,?)', [current.id, JSON.stringify(event['appearance'])]); }
        return this.state(current, event['sessionId'] as string || '');
      }
      if (type === 'read') {
        const session = event['sessionId'] as string;
        if (event['page']) { return { 'page': await this.archive.page(current, session, event) } as ArchiveObject; }
        if (event['body']) { return { 'body': await this.archive.body(current, session, event['body'] as ArchiveObject) } as ArchiveObject; }
        return { 'turns': [] } as ArchiveObject;
      }
      if (type === 'list') { return this.archive.list(current); }
      if (type === 'session') { return this.archive.page(current, event['sessionId'] as string, event); }
      if (type === 'state') { return this.state(current, event['sessionId'] as string || ''); }
      if (this.transfers && type.startsWith('transfer')) { return this.transfers.command(current, type, event); }
      throw new Error('不支持的离线命令');
    });
  }
  private facts(): ArchiveObject {
    return { 'recordPages': 1, 'foreground': this.guard.foreground,
      'allowPrefetch': this.guard.foreground && this.network?.unmetered === true,
      'allowTransfer': !!this.transfers && this.guard.foreground && this.network?.unmetered === true,
      'networkAvailable': this.network?.available === true, 'networkEpoch': this.network?.epoch || '' };
  }
  private async state(account: ArchiveAccount, session: string): Promise<ArchiveObject> {
    const state = await this.archive.state(account, session);
    for (const key of Object.keys(this.facts())) { state[key] = this.facts()[key]; } return state;
  }
  publish(): void {
    if (!this.guard.base || !GatewayUrl.sameOrigin(this.controller.getUrl(), this.guard.base)) { return; }
    this.controller.runJavaScript('window.CodexBridgeNativeOffline?.receive(' + JSON.stringify(this.token) + ',' +
      JSON.stringify({ state: this.facts() }) + ')').catch(() => {});
  }
}
