import { GatewayChannels } from '../services/GatewayChannels';
import { ChannelSession, ChannelPeer } from '../services/ChannelSession';
import { MobileUpdate, UpdateState, MobileUpdateNotice, ReleaseNotice } from '../services/MobileUpdate';
import { pasteboard } from '@kit.BasicServicesKit';
import { CloudDiagnostics } from '../services/CloudDiagnostics';
import { webview } from '@kit.ArkWeb';
import { scanBarcode, scanCore } from '@kit.ScanKit';
import { common } from '@kit.AbilityKit';
import { fileIo, picker, statfs } from '@kit.CoreFileKit';
import { util } from '@kit.ArkTS';
import { ComputerStore } from '../services/ComputerStore';
import { GatewayUrl } from '../services/GatewayUrl';
import { DocumentGuard } from '../services/DocumentGuard';
import { NativeBridge } from '../services/NativeBridge';
import { NativePreferences } from '../services/NativePreferences';
import { WebScriptLoader } from '../services/WebScriptLoader';
import { AttachmentDownload, DownloadState } from '../services/AttachmentDownload';
import { RdbArchiveDatabase } from '../services/ArchiveDatabase';
import { OfflineArchive, ArchiveAccount } from '../services/OfflineArchive';
import { OfflineBridge } from '../services/OfflineBridge';
import { DeviceAuthentication } from '../services/DeviceAuthentication';
import { OfflinePage } from './OfflinePage';
import { MobileIdentity } from '../services/MobileIdentity';
import { DeviceBinding } from '../services/DeviceBinding';
import { NetworkPolicy } from '../services/NetworkPolicy';
import { HistoryTransfer } from '../services/HistoryTransfer';
import { SystemBars } from '../services/SystemBars';
import { CloudAccount, CloudConnection, CloudDevice } from '../services/CloudAccount';
import { CloudScope } from '../services/CloudScope';
import { ArchiveObject } from '../services/OfflineArchive';
import { NotificationRoute } from '../services/NotificationRoute';
import { CloudPage } from './CloudPage';
import { TaskNotifications } from '../services/TaskNotifications';

interface StagedUploads {
  chosen: string[];
  copied: string[];
}

@Entry
@Component
struct Index {
  @State peers: ChannelPeer[] = [];
  @State channelRows: string[] = [];
  @State managingChannels: string = '';
  @State managedRows: string[] = [];
  @State updateOpen: boolean = false;
  @State releaseNotice: ReleaseNotice | null = null;
  @State updateNoticesEnabled: boolean = true;
  private updateNotices: MobileUpdateNotice = new MobileUpdateNotice(MobileIdentity.version());
  private updatePosting: boolean = false;
  @State updateState: UpdateState = new UpdateState();
  private channels: GatewayChannels = new GatewayChannels();
  private updater: MobileUpdate = new MobileUpdate(state => {
    const copy = new UpdateState(); copy.phase = state.phase; copy.version = state.version; copy.message = state.message; this.updateState = copy;
  });
  @State cloudPage: boolean = false;
  @State cloudName: string = '';
  private cloud: CloudAccount = new CloudAccount();
  private cloudConnection: CloudConnection | null = null;
  private cloudRevision: number = 0;
  private cloudNoticeRevision: number = 0;
  private cloudNoticeTimer: number = -1;
  private cloudNotices: Map<string, TaskNotifications> = new Map();
  private cloudSources: Map<string, CloudConnection> = new Map();
  private networkTimer: number = -1;
  private networkEpoch: string = '';
  private notificationRevision: number = 0;
  private notificationTap = (): void => { this.openNotification().catch(() => { this.toast('无法打开通知对应的聊天'); }); };
  @State addresses: string[] = [];
  @State input: string = '';
  @State activeOrigin: string = '';
  @State webUrl: string = '';
  @State inWeb: boolean = false;
  @State ready: boolean = false;
  @State opening: boolean = false;
  @State scanning: boolean = false;
  @State errorText: string = '';
  @State scripts: ScriptItem[] = [];
  @State settingsOpen: boolean = false;
  @State renaming: string = '';
  @State computerName: string = '';
  @State download: DownloadState = new DownloadState();
  @State recordsOpen: boolean = false;
  @State offlineAccounts: ArchiveAccount[] = [];
  @State offlineAccount: ArchiveAccount | null = null;
  @State alertsEnabled: boolean = false;
  private database: RdbArchiveDatabase = new RdbArchiveDatabase();
  private archive: OfflineArchive = new OfflineArchive(this.database);
  private store: ComputerStore = new ComputerStore();
  private prefs: NativePreferences = new NativePreferences();
  private notifications: TaskNotifications = new TaskNotifications();
  private guard: DocumentGuard = new DocumentGuard();
  private token: string = util.generateRandomUUID();
  private controller: webview.WebviewController = new webview.WebviewController();
  private bridge: NativeBridge = new NativeBridge(this.controller, this.guard, this.prefs, this.token);
  private offline: OfflineBridge = new OfflineBridge(this.archive, this.guard, this.controller, this.token);
  private network: NetworkPolicy = new NetworkPolicy(() => { this.networkChanged(); });
  private channel: ChannelSession = new ChannelSession(this.controller, this.guard, this.channels, this.network,
    address => { this.channelChanged(address); }, message => { this.errorText = message; });
  private channelChanged(address: string): void {
    const previous = this.activeOrigin; this.activeOrigin = address;
    const record = this.channels.record(address); this.channelRows = record?.endpoints || [];
    if (record) { this.store.merge(address, record.endpoints.filter(alias => this.channels.record(alias)?.deviceId === record.deviceId)).then(() => { this.addresses = this.store.list(); }).catch(() => {}); }
    if (previous !== address) { this.offline.move(previous).catch(() => {}); this.notifications.move(address, DeviceBinding.cookies(address)).catch(() => {}); this.offline.publish(); }
  }
  private transfer: HistoryTransfer = new HistoryTransfer(this.archive, this.network,
    () => statfs.getFreeSizeSync((getContext(this) as common.UIAbilityContext).filesDir), () => { this.toast('无法保存附件，请重试'); });
  private downloads: AttachmentDownload = new AttachmentDownload(state => {
    const copy = new DownloadState();
    copy.phase = state.phase; copy.name = state.name; copy.bytes = state.bytes;
    copy.total = state.total; copy.speed = state.speed; copy.error = state.error; copy.restart = state.restart; this.download = copy;
  });
  private peerHandlers: Map<string, () => void> = new Map();
  private controllerAttached: boolean = false;
  private appForeground: boolean = true;
  private stagedUploads: string[] = [];
  private foregroundChanged = (foreground: boolean): void => {
    this.appForeground = foreground;
    this.notifications.visibility(foreground);
    if (foreground) { this.network.start().catch(() => {}); this.refreshCloudNotifications(); this.notificationTap(); this.channel.check('foreground'); this.channel.enroll(); }
    else { this.channel.stop(); this.downloads.pause(); this.updater.cancel(); clearTimeout(this.networkTimer); this.network.stop(); this.stopCloudNotifications(); }
    this.updateForeground();
    if (foreground) { this.channel.check('foreground'); this.channel.enroll(); }
  };
  private updateForeground(): void {
    this.guard.foreground = this.appForeground && this.inWeb && !this.offlineAccount && !this.recordsOpen;
    if (this.controllerAttached) { this.offline.publish(); }
    this.showPendingUpdate();
  }

  aboutToAppear(): void {
    const context = getContext(this) as common.UIAbilityContext;
    context.eventHub.on('bridge-foreground', this.foregroundChanged);
    context.eventHub.on('bridge-notification', this.notificationTap);
    this.channel.init(context); this.downloads.init(context); this.connectUpdateReceiver(this.notifications);
    const archive = this.database.init(context).then(() => this.archive.init());
    this.offline.enableTransfers(this.transfer, this.network, context);
    this.offline.authorized = (account, base, cookie, gateway) => { if (!CloudScope.get(base)) { this.notifications.configure(account, base, cookie, gateway); this.channel.enroll(); } this.alertsEnabled = this.activeNotifications()?.enabled() ?? false; };
    this.offline.unauthorized = () => { this.channel.stop(); this.notifications.detach(); this.alertsEnabled = false; };
    this.network.start().catch(() => {});
    this.offline.route = () => this.activeOrigin || this.guard.base;
    this.bridge.channels = value => this.channel.command(value);
    this.bridge.offline = value => this.offline.enqueue(value);
    this.bridge.systemBars = (top, _bottom, current) => { SystemBars.apply(context, top, current).catch(() => {}); };
    this.bridge.saveFile = (fileName, bytes, current) => { this.saveBytesWithPicker(context, fileName, bytes, current).catch(() => {}); };
    Promise.all([this.store.init(context), this.channels.init(context), this.prefs.init(context), this.notifications.init(context), this.updateNotices.init(context), this.cloud.init(context), archive]).then(() => {
      this.addresses = this.store.list();
      this.ready = true; this.updateNoticesEnabled = this.updateNotices.enabled(); this.refreshCloudNotifications(); this.notificationTap(); this.showPendingUpdate();
    }).catch(() => { this.errorText = '无法读取本机配置或离线存储'; });
  }

  aboutToDisappear(): void {
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-foreground', this.foregroundChanged);
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-notification', this.notificationTap);
    clearTimeout(this.networkTimer); this.cloudRevision++; this.stopCloudNotifications(); this.closeCloud();
    this.guard.foreground = false; this.downloads.pause(); this.channel.stop(); this.updater.cancel(); this.offline.detach(); this.network.stop(); this.notifications.detach();
    this.cleanupStagedUploads();
  }

  private connectUpdateReceiver(receiver: TaskNotifications): void {
    receiver.updatesEnabled = () => this.updateNotices.enabled();
    receiver.appUpdate = snapshot => { this.receiveAppUpdate(snapshot, receiver).catch(() => {}); };
  }
  private async receiveAppUpdate(snapshot: ArchiveObject, receiver: TaskNotifications): Promise<void> {
    await this.updateNotices.receive(snapshot);
    const row = this.updateNotices.pending();
    if (!row || !this.appForeground || this.updatePosting) { return; }
    if (!this.inWeb && !this.settingsOpen && !this.cloudPage && !this.updateOpen) { this.showPendingUpdate(); return; }
    this.updatePosting = true;
    try { await receiver.postUpdate(row.version); await this.updateNotices.shown(row); }
    finally { this.updatePosting = false; }
  }
  private showPendingUpdate(): void {
    if (!this.ready || this.inWeb || this.settingsOpen || this.cloudPage || this.recordsOpen || this.updateOpen || this.releaseNotice) { return; }
    this.showReleaseNotice(this.updateNotices.pending());
  }
  private showReleaseNotice(row: ReleaseNotice | null): void {
    if (!row || !this.appForeground) { return; }
    this.getUIContext().animateTo({ duration: 160 }, () => { this.releaseNotice = row; });
    this.updateNotices.shown(row).catch(() => {});
  }
  private closeReleaseNotice(): void { this.getUIContext().animateTo({ duration: 160 }, () => { this.releaseNotice = null; }); }
  private openReleasePage(): void {
    const row = this.releaseNotice || this.updateNotices.latest();
    if (row) { (getContext(this) as common.UIAbilityContext).openLink(row.page()).catch(() => { this.toast('无法打开版本页面'); }); }
  }
  private async toggleUpdateNotices(): Promise<void> {
    await this.updateNotices.enable(!this.updateNotices.enabled()); this.updateNoticesEnabled = this.updateNotices.enabled();
    if (!this.updateNoticesEnabled) { this.closeReleaseNotice(); }
    this.notifications.recover(); for (const receiver of this.cloudNotices.values()) { receiver.recover(); }
  }
  private activeNotifications(): TaskNotifications | undefined {
    return this.cloudConnection ? this.cloudNotices.get(this.cloudConnection.archiveOrigin) : this.notifications;
  }
  private networkChanged(): void {
    if (this.controllerAttached) { this.offline.publish(); }
    if (this.network.epoch === this.networkEpoch) { return; }
    this.networkEpoch = this.network.epoch; clearTimeout(this.networkTimer);
    if (!this.appForeground || !this.network.available) { return; }
    this.networkTimer = setTimeout(() => {
      if (!this.appForeground || !this.network.available) { return; }
      this.channel.check('network'); this.channel.enroll();
      this.cloud.networkChanged(); this.notifications.recover();
      for (const notice of this.cloudNotices.values()) { notice.recover(); }
      this.refreshCloudNotifications();
      if (this.controllerAttached) { this.offline.publish(); }
    }, 200);
  }
  private closeCloud(): void {
    if (this.cloudConnection) { CloudScope.remove(this.cloudConnection.origin); }
    this.cloudConnection = null; this.cloudName = '';
    this.cloud.run({ 'op': 'close' }).catch(() => {});
  }
  private stopCloudNotifications(): void {
    this.cloudNoticeRevision++; clearTimeout(this.cloudNoticeTimer);
    for (const notice of this.cloudNotices.values()) { notice.detach(); }
    for (const source of this.cloudSources.values()) { CloudScope.remove(source.origin); }
    this.cloudNotices.clear(); this.cloudSources.clear();
    this.cloud.run({ 'op': 'notificationSources', 'active': false }).catch(() => {});
  }
  private async refreshCloudNotifications(): Promise<void> {
    if (!this.ready || !this.appForeground) { return; }
    const revision = ++this.cloudNoticeRevision; clearTimeout(this.cloudNoticeTimer);
    try {
      const value = await this.cloud.run({ 'op': 'notificationSources' });
      if (revision !== this.cloudNoticeRevision || !this.appForeground) { return; }
      const retained: string[] = [];
      for (const row of value['sources'] as ArchiveObject[] || []) {
        const source = new CloudConnection(row, row['profile'] as string, row['binding'] as string, row['name'] as string || '云电脑');
        const existing = this.cloudSources.get(source.archiveOrigin);
        let notice = this.cloudNotices.get(source.archiveOrigin);
        if (!notice) { notice = new TaskNotifications(); await notice.init(getContext(this) as common.UIAbilityContext); }
        if (revision !== this.cloudNoticeRevision || !this.appForeground) { notice.detach(); return; }
        if (existing && existing.origin !== source.origin) { CloudScope.remove(existing.origin); }
        this.connectUpdateReceiver(notice); CloudScope.add(source); notice.configureCloud(source); retained.push(source.archiveOrigin);
        this.cloudSources.set(source.archiveOrigin, source); this.cloudNotices.set(source.archiveOrigin, notice);
        await this.cloud.remember(source);
      }
      if (revision !== this.cloudNoticeRevision) { return; }
      for (const address of Array.from(this.cloudNotices.keys())) {
        if (!retained.includes(address) && !(value['errors'] as string[] || []).length) {
          this.cloudNotices.get(address)?.detach(); this.cloudNotices.delete(address);
          const source = this.cloudSources.get(address); if (source) { CloudScope.remove(source.origin); }
          this.cloudSources.delete(address);
        }
      }
      this.alertsEnabled = this.activeNotifications()?.enabled() ?? false;
    } catch {} finally {
      if (revision === this.cloudNoticeRevision && this.appForeground) {
        this.cloudNoticeTimer = setTimeout(() => { this.refreshCloudNotifications(); }, 30000);
      }
    }
  }
  private async cloudChanged(profile: string, operation: string): Promise<void> {
    this.cloudRevision++; this.opening = false; this.stopCloudNotifications();
    if (['logout', 'remove', 'login'].includes(operation)) {
      if (this.cloudConnection?.profile === profile) { this.closeCloud(); this.inWeb = false; this.updateForeground(); }
      await this.archive.serial(async () => {
        const routes = await this.archive.db.rows('SELECT address,account FROM routes');
        for (const row of routes) {
          if (this.cloud.route(row[0] as string)?.['profile'] !== profile) { continue; }
          const account = await this.archive.account(row[1] as number);
          if (account?.status === 'valid') { await this.archive.status(account, 'loggedOut'); }
        }
        return null;
      });
    }
    this.refreshCloudNotifications();
  }
  private async openCloud(profile: string, binding: string, name: string, thread: string = '', host: string = 'local'): Promise<void> {
    if (!this.ready || this.opening) { return; }
    const revision = ++this.cloudRevision;
    if (this.cloudConnection?.profile === profile && this.cloudConnection?.binding === binding && this.controllerAttached &&
      GatewayUrl.sameOrigin(this.controller.getUrl(), this.cloudConnection.origin)) {
      this.cloudPage = false; this.inWeb = true; this.updateForeground();
      const fragment = thread ? GatewayUrl.chat(this.cloudConnection.origin, thread, host).split('#')[1] : '';
      await this.controller.runJavaScript('location.hash=' + JSON.stringify(fragment)); return;
    }
    this.opening = true;
    try {
      const value = await this.cloud.run({ 'op': 'open', 'profile': profile, 'binding': binding, 'name': 'HarmonyOS Codex Bridge' });
      if (revision !== this.cloudRevision) { return; }
      if (!this.appForeground) { this.closeCloud(); return; }
      const next = new CloudConnection(value, profile, binding, name);
      if (this.cloudConnection) { CloudScope.remove(this.cloudConnection.origin); }
      this.cloudConnection = next; CloudScope.add(next); await this.cloud.remember(next);
      if (revision !== this.cloudRevision || !this.appForeground) { return; }
      const script = WebScriptLoader.load(getContext(this) as common.UIAbilityContext, this.token, this.prefs.read('language') || 'zh', next.origin);
      this.scripts = [{ script, scriptRules: ['*'] }]; this.activeOrigin = next.origin; this.channel.reset(next.origin); this.peers = []; this.cloudName = next.name;
      this.guard.navigate(next.origin); this.offline.detach(); this.notifications.detach(); this.cleanupStagedUploads();
      this.inWeb = true; this.cloudPage = false; this.updateForeground();
      if (this.controllerAttached) { this.controller.loadUrl(next.target(thread, host)); } else { this.webUrl = next.target(thread, host); }
      this.errorText = ''; this.alertsEnabled = this.activeNotifications()?.enabled() ?? false;
    } catch (error) { if (revision === this.cloudRevision) { this.toast((error as Error).message); } }
    finally { if (revision === this.cloudRevision) { this.opening = false; this.notificationTap(); } }
  }
  private async openNotification(): Promise<void> {
    if (!this.ready || !this.appForeground || this.opening) { return; }
    const key = NotificationRoute.take(); if (!key) { return; }
    CloudDiagnostics.record('notification.tap', 'open');
    const revision = ++this.notificationRevision;
    const route = this.notifications.route(key);
    if (route?.['appUpdate'] === true) { this.showReleaseNotice(this.updateNotices.latest()); return; }
    if (!route || typeof route['base'] !== 'string') { return; }
    const base = route['base'] as string, thread = route['thread'] as string || '', host = route['host'] as string || 'local';
    if (route['profile']) {
      const saved = this.cloud.route(base);
      if (saved?.['profile'] !== route['profile'] || saved?.['binding'] !== route['binding']) { return; }
      await this.openCloud(route['profile'] as string, route['binding'] as string, route['name'] as string, thread, host); return;
    }
    if (!this.addresses.includes(base)) { return; }
    const account = await this.archive.serial(() => this.archive.forAddress(base)) as ArchiveAccount | null;
    if (revision !== this.notificationRevision || !account || account.gateway !== route['gateway'] || account.identity !== route['identity'] || account.status !== 'valid') { return; }
    await this.connect(base, thread, host);
  }

  private cleanupStagedUploads(paths?: string[]): void {
    const targets = paths ?? this.stagedUploads;
    for (let i = 0; i < targets.length; i++) {
      try { fileIo.unlinkSync(targets[i]); } catch {}
      try { fileIo.rmdirSync(targets[i].slice(0, targets[i].lastIndexOf('/'))); } catch {}
    }
    if (!paths) { this.stagedUploads = []; }
  }

  private async stageSelectedUploads(context: common.UIAbilityContext, uris: string[]): Promise<StagedUploads> {
    const chosen: string[] = [];
    const copied: string[] = [];
    try {
      for (const uri of uris.slice(0, 10)) {
        let name = decodeURIComponent(uri.slice(uri.lastIndexOf('/') + 1));
        if (!name || name === '.' || name === '..' || /[\\/\u0000-\u001f]/.test(name)) { name = 'attachment'; }
        const directory = context.cacheDir + '/bridge-upload-' + util.generateRandomUUID();
        const destPath = directory + '/' + name;
        const src = await fileIo.open(uri, fileIo.OpenMode.READ_ONLY);
        try {
          const stat = await fileIo.stat(src.fd);
          // This chooser also serves directory uploads. Business size limits
          // belong to the shared upload UI and its authenticated HTTP handler.
          if (!stat.isFile() || !Number.isSafeInteger(stat.size) || stat.size < 0 ||
            stat.size > statfs.getFreeSizeSync(context.cacheDir)) {
            throw new Error('无法暂存所选文件');
          }
          await fileIo.mkdir(directory);
          copied.push(destPath);
          await fileIo.copyFile(src.fd, destPath);
          chosen.push(destPath);
        } finally { await fileIo.close(src); }
      }
      return { chosen, copied };
    } catch {
      this.cleanupStagedUploads(copied);
      throw new Error('无法读取附件，请检查文件大小和访问权限');
    }
  }

  private toast(message: string): void {
    this.getUIContext().getPromptAction().showToast({ message, duration: 2200 });
  }

  private async saveBytesWithPicker(context: common.UIAbilityContext, fileName: string, bytes: Uint8Array,
    current: () => boolean): Promise<void> {
    if (!current()) { return; }
    try {
      const options = new picker.DocumentSaveOptions();
      options.newFileNames = [fileName];
      const uris = await new picker.DocumentViewPicker(context).save(options);
      if (uris.length !== 1 || !current()) { return; }
      const file = fileIo.openSync(uris[0], fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.CREATE | fileIo.OpenMode.TRUNC);
      try {
        let offset = 0;
        while (offset < bytes.byteLength) {
          const written = fileIo.writeSync(file.fd, bytes.buffer.slice(bytes.byteOffset + offset, bytes.byteOffset + bytes.byteLength));
          if (written <= 0) { throw new Error('无法写入下载文件'); }
          offset += written;
        }
      } finally { fileIo.closeSync(file); }
      this.toast('已保存：' + fileName);
    } catch {
      this.toast('保存文件失败，请重试');
    }
  }

  private showWebDialog(url: string, title: string, message: string, cancellable: boolean,
    confirm: () => void, cancel: () => void): boolean {
    if (!this.guard.accepts(url, this.controller.getUrl())) { cancel(); return true; }
    const generation = this.guard.generation;
    const text = (message || '').slice(0, 500);
    let settled = false;
    const finish = (accepted: boolean): void => {
      if (settled) { return; }
      settled = true;
      if (accepted) { confirm(); } else { cancel(); }
    };
    try {
      const prompt = cancellable
      ? this.getUIContext().getPromptAction().showDialog({
          title, message: text, buttons: [{ text: '取消', color: '#64748B' }, { text: '确定', color: '#2563EB' }]
        })
      : this.getUIContext().getPromptAction().showDialog({
          title, message: text, buttons: [{ text: '确定', color: '#2563EB' }]
        });
      prompt.then(result => {
        const current = this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation);
        finish(current && (!cancellable || result.index === 1));
      }).catch(() => { finish(false); });
    } catch { finish(false); }
    return true;
  }

  private async connect(raw: string, thread: string = '', host: string = 'local'): Promise<void> {
    if (!this.ready || this.opening || (this.webUrl && !this.controllerAttached)) { return; }
    this.opening = true;
    try {
      const entry = GatewayUrl.connection(raw);
      let origin = GatewayUrl.origin(entry.split('#')[0]);
      let target = thread ? GatewayUrl.chat(origin, thread, host) : entry;
      const saved = this.channels.record(origin), live = this.channels.record(this.activeOrigin);
      if (!target.includes('#pair=') && saved && live && saved.deviceId === live.deviceId && this.webUrl) {
        this.inWeb = true; this.updateForeground(); this.channel.check('foreground');
        if (thread) { await this.controller.runJavaScript('location.hash=' + JSON.stringify(target.split('#')[1])); } return;
      }
      if (!target.includes('#pair=')) {
        const selected = await this.channel.first(origin, () => this.appForeground && this.opening);
        if (!this.appForeground) { return; }
        target = selected + target.slice(origin.length); origin = selected;
      }
      if (this.webUrl && (origin !== this.activeOrigin || target.includes('#pair='))) {
        const confirmed = await this.getUIContext().getPromptAction().showDialog({
          title: '打开另一地址或重新配对',
          message: '这会重新加载工作台，当前页面的未发送内容可能丢失。是否继续？',
          buttons: [{ text: '取消', color: '#64748B' }, { text: '继续', color: '#2563EB' }]
        }).then(result => result.index === 1).catch(() => false);
        if (!confirmed) { return; }
      }
      const next = this.addresses.includes(origin) ? this.addresses : [origin, ...this.addresses];
      // Persist only an address; the one-time pairing fragment stays in memory.
      if (target.includes('#pair=')) { await this.archive.serial(async () => { await this.archive.unlinkRoute(origin); return null; }); }
      await this.store.save(next);
      this.addresses = next;
      this.input = '';
      if (this.webUrl && origin === this.activeOrigin && !target.includes('#pair=')) {
        this.inWeb = true; this.updateForeground();
        if (thread) { await this.controller.runJavaScript('location.hash=' + JSON.stringify(target.split('#')[1])); }
        return;
      }
      this.cloudRevision++; this.closeCloud();
      const previousOrigin = this.activeOrigin;
      const script = WebScriptLoader.load(getContext(this) as common.UIAbilityContext, this.token,
        this.prefs.read('language') || 'zh', origin);
      this.scripts = [{ script, scriptRules: ['*'] }];
      this.activeOrigin = origin;
      this.channel.reset(origin); this.peers = [];
      this.guard.navigate(origin);
      this.cleanupStagedUploads();
      try {
        if (!target.includes('#pair=')) { await DeviceBinding.restore(origin, () => this.appForeground && this.activeOrigin === origin); }
        if (this.controllerAttached) { this.controller.loadUrl(target); }
        else { this.webUrl = target; }
      } catch (error) {
        this.activeOrigin = previousOrigin;
        if (previousOrigin) { this.guard.navigate(previousOrigin); }
        throw error as Error;
      }
      this.errorText = '';
      this.inWeb = true; this.updateForeground();
    } catch { this.toast('无法打开地址，请检查网关地址和本机存储'); }
    finally { this.opening = false; this.notificationTap(); }
  }

  private async remove(origin: string): Promise<void> {
    if (!this.ready || this.opening || this.scanning) { return; }
    this.opening = true;
    try {
      const next = this.addresses.filter((value: string) => value !== origin);
      await this.store.save(next);
      this.addresses = next;
    } catch { this.toast('未能保存地址列表'); }
    finally { this.opening = false; this.notificationTap(); }
  }

  private async scan(): Promise<void> {
    if (!this.ready || this.opening || this.scanning) { return; }
    this.scanning = true;
    try {
      const result = await scanBarcode.startScanForResult(getContext(this) as common.UIAbilityContext, {
        scanTypes: [scanCore.ScanType.QR_CODE], enableMultiMode: false, enableAlbum: true
      });
      if (result.originalValue) { await this.connect(result.originalValue); }
    } catch { this.toast('扫码未完成，可手动输入地址'); }
    finally { this.scanning = false; }
  }

  onBackPress(): boolean {
    if (this.offlineAccount) { this.offlineAccount = null; this.updateForeground(); return true; }
    if (this.recordsOpen) { this.recordsOpen = false; this.updateForeground(); return true; }
    if (this.settingsOpen) { this.settingsOpen = false; return true; }
    if (this.renaming) { this.renaming = ''; return true; }
    if (this.opening || this.scanning) { return true; }
    if (this.inWeb) { this.inWeb = false; this.updateForeground(); return true; }
    return false;
  }

  private async records(): Promise<void> {
    if (!this.ready) { return; }
    this.offlineAccounts = await this.archive.serial(() => this.archive.available()) as ArchiveAccount[];
    this.settingsOpen = false; this.recordsOpen = true; this.updateForeground();
  }
  private async browse(account: ArchiveAccount): Promise<void> {
    if (['revoked', 'unknownRejected'].includes(account.status)) { this.toast('登录状态需要验证，请使用原账号重新连接'); return; }
    if (account.status !== 'valid' && !await DeviceAuthentication.verify()) { this.toast('身份验证未完成，请使用设备屏幕锁验证'); return; }
    const current = await this.archive.serial(() => this.archive.current(account, false)) as ArchiveAccount;
    this.offlineAccount = current; this.updateForeground();
  }
  private async clearRecords(account: ArchiveAccount): Promise<void> {
    const result = await this.getUIContext().getPromptAction().showDialog({ title: '清除离线缓存？',
      message: '清除“' + account.name + '”保存在此设备上的聊天、附件、草稿和待发送内容，电脑上的内容和绑定保持不变。',
      buttons: [{ text: '取消', color: '#64748B' }, { text: '清除', color: '#DC2626' }] });
    if (result.index !== 1) { return; }
    await this.archive.serial(async () => { await this.archive.clear(account, 0, Number.MAX_SAFE_INTEGER, true); return null; });
    this.offline.publish(); await this.records();
  }
  private async reconnectOffline(): Promise<void> {
    const account = this.offlineAccount; if (!account) { return; }
    const routes = await this.archive.serial(() => this.archive.db.rows('SELECT address FROM routes WHERE account=?', [account.id])) as Object[][];
    const saved = this.store.list(), addresses = routes.map(row => row[0] as string).filter(address => saved.includes(address) || !!this.cloud.route(address));
    const address = addresses.includes(this.activeOrigin) ? this.activeOrigin : addresses[0];
    if (!address) { this.toast('请先扫码或输入原电脑地址'); return; }
    const cloud = this.cloud.route(address);
    if (cloud) { await this.openCloud(cloud['profile'] as string, cloud['binding'] as string, cloud['name'] as string); }
    else { await this.connect(address); }
    if ((this.activeOrigin === address || this.cloudConnection?.archiveOrigin === address) && this.inWeb) { this.offlineAccount = null; this.recordsOpen = false; this.updateForeground(); }
  }

  build() {
    Stack() {
      Column({ space: 16 }) {
        Text('Codex Bridge · Harmony 实验版').fontSize(22).fontWeight(FontWeight.Bold)
        Text('扫码或输入电脑网关地址，登录后打开工作台。').fontSize(14)
        Text('电脑继续执行任务，手机查看并继续对话。').fontSize(13).fontColor('#64748B')
        TextInput({ text: this.input, placeholder: 'https://… 或 http://192.168.x.x:端口' })
          .enabled(!this.opening && !this.scanning)
          .onChange((value: string) => { this.input = value; })
        Row({ space: 12 }) {
          Button('连接').enabled(this.ready && !this.opening && !this.scanning).onClick(() => { this.connect(this.input); })
          Button('扫码连接').enabled(this.ready && !this.opening && !this.scanning).onClick(() => { this.scan(); })
        }
        Button('检查更新').onClick(() => { this.updateOpen = true; })
        Button('云服务').enabled(this.ready && !this.opening).onClick(() => { this.cloudPage = true; })
        Button('保存的离线记录').enabled(this.ready).onClick(() => { this.records().catch(() => { this.toast('无法读取离线缓存'); }); })
        List({ space: 12 }) {
          ForEach(this.addresses, (origin: string) => {
            ListItem() {
              Row({ space: 8 }) {
                Button(this.store.name(origin)).layoutWeight(1).enabled(!this.opening && !this.scanning).onClick(() => { this.connect(origin); })
                if (this.channels.record(origin)) {
                  Button('信道').fontSize(12).onClick(() => { this.managingChannels = origin; this.managedRows = this.channels.record(origin)?.endpoints || []; })
                }
                Button('重命名').enabled(!this.opening && !this.scanning).onClick(() => {
                  this.computerName = this.store.name(origin); this.renaming = origin;
                })
                Button('移除').enabled(!this.opening && !this.scanning).onClick(() => { this.remove(origin); })
              }
            }
          }, (origin: string) => origin)
        }.layoutWeight(1)
        if (this.errorText) { Text(this.errorText).fontColor('#B91C1C') }
      }.padding(20).width('100%').height('100%')
        .visibility(this.inWeb ? Visibility.None : Visibility.Visible)

      if (this.webUrl) {
        Column() {
          Row() {
            Button('电脑列表').onClick(() => { this.inWeb = false; this.updateForeground(); })
            Text(this.cloudName || this.activeOrigin).fontSize(12).maxLines(1).layoutWeight(1)
            Button('更多').onClick(() => { this.settingsOpen = true; })
          }.width('100%').padding(8)
          if (this.errorText) { Text(this.errorText).fontColor('#B91C1C').padding(8) }
          Web({ src: this.webUrl, controller: this.controller })
            .width('100%').layoutWeight(1)
            .javaScriptAccess(true).domStorageAccess(true)
            .multiWindowAccess(true).allowWindowOpenMethod(true)
            .onWindowNew(event => {
              if (!event) { return; }
              const peer = this.channel.takePeer(event.targetUrl);
              if (!peer) { event.handler.setWebController(null); return; }
              this.peers = [...this.peers, peer];
              // Binding is deferred until ArkUI has attached the child controller.
              this.peerHandlers.set(peer.id, () => { event.handler.setWebController(peer.controller); });
            })
            .fileAccess(false).mixedMode(MixedMode.None)
            .runJavaScriptOnDocumentStart(this.scripts)
            .onControllerAttached(() => {
              this.controllerAttached = true;
              this.controller.setCustomUserAgent(this.controller.getUserAgent() + ' ' + MobileIdentity.userAgent());
            })
            .onTouch((event) => { if (event.type === TouchType.Up) { this.guard.touch(); } })
            .onPageBegin(() => { this.offline.detach(); this.notifications.detach(); this.alertsEnabled = false; this.activeOrigin = this.guard.base || this.activeOrigin; this.channel.reset(this.activeOrigin); this.peers = []; this.peerHandlers.clear(); this.guard.navigate(this.guard.base || this.activeOrigin); this.cleanupStagedUploads(); })
            .onPrompt((event) => {
              if (!event) { return false; }
              try {
                const result = this.bridge.prompt(event.url, event.message, event.value);
                if (result === null) { event.result.handleCancel(); } else { event.result.handlePromptConfirm(result); }
              } catch { event.result.handleCancel(); }
              return true;
            })
            .onConfirm((event) => {
              if (!event) { return false; }
              return this.showWebDialog(event.url, '确认操作', event.message, true,
                () => { event.result.handleConfirm(); }, () => { event.result.handleCancel(); });
            })
            .onAlert((event) => {
              if (!event) { return false; }
              return this.showWebDialog(event.url, '提示', event.message, false,
                () => { event.result.handleConfirm(); }, () => { event.result.handleCancel(); });
            })
            .onLoadIntercept((event) => {
              if (!event) { return true; }
              const target = event.data.getRequestUrl();
              if (!event.data.isMainFrame() && target === 'about:blank') { return false; }
              return !GatewayUrl.sameOrigin(target, this.guard.base);
            })
            .onPageEnd((event) => {
              if (event && GatewayUrl.sameOrigin(event.url, this.guard.base)) {
                this.errorText = '';
                webview.WebCookieManager.saveCookieAsync().catch(() => {});
                this.offline.publish(); this.channel.enroll();
              }
            })
            .onErrorReceive((event) => {
              if (event && event.request.isMainFrame()) {
                this.channel.check('error');
                this.errorText = '连接中断，请检查电脑网关；页面和未发送内容仍保留。';
              }
            })
            .onSslErrorEventReceive((event) => {
              if (event) { event.handler.handleCancel(); }
              this.errorText = 'HTTPS 证书校验失败';
            })
            .onShowFileSelector((event) => {
              if (!event) { return false; }
              if (!this.guard.accepts(this.controller.getUrl(), this.controller.getUrl()) || !this.guard.consumeTouch() ||
                ![FileSelectorMode.FileOpenMode, FileSelectorMode.FileOpenMultipleMode].includes(event.fileSelector.getMode())) {
                event.result.handleFileList([]); return true;
              }
              const generation = this.guard.generation;
              const options = new picker.DocumentSelectOptions();
              options.maxSelectNumber = event.fileSelector.getMode() === FileSelectorMode.FileOpenMultipleMode ? 10 : 1;
              const context = getContext(this) as common.UIAbilityContext;
              new picker.DocumentViewPicker(context).select(options).then(async files => {
                if (!files || !files.length || !this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation)) {
                  event.result.handleFileList([]); return;
                }
                const staged = await this.stageSelectedUploads(context, files);
                if (!this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation)) {
                  this.cleanupStagedUploads(staged.copied);
                  event.result.handleFileList([]); return;
                }
                this.stagedUploads.push(...staged.copied);
                event.result.handleFileList(staged.chosen);
              }).catch(() => { event.result.handleFileList([]); this.toast('无法读取附件，请检查文件大小和访问权限'); });
              return true;
            })
            .onDownloadStart((event) => {
              if (!event || !this.guard.accepts(event.url, this.controller.getUrl()) || !this.guard.consumeTouch()) { return; }
              this.downloads.start(getContext(this) as common.UIAbilityContext, this.activeOrigin + event.url.slice(this.guard.base.length), this.activeOrigin,
                event.contentDisposition, event.contentLength).catch(() => { this.toast('无法开始下载，请检查登录和附件地址'); });
            })
          if (['running', 'paused', 'complete', 'failed'].includes(this.download.phase)) {
            Column({ space: 8 }) {
              Text(this.download.name).maxLines(1)
              if (this.download.phase === 'running') {
                Text('已下载 ' + (this.download.bytes / 1048576).toFixed(1) + ' MB · ' +
                  (this.download.speed / 1024).toFixed(0) + ' KB/s').fontSize(13)
                if (this.download.total > 0) { Progress({ value: this.download.bytes, total: this.download.total, type: ProgressType.Linear }) }
              } else if (this.download.phase === 'complete') {
                Button('保存文件').onClick(() => {
                  this.downloads.save(getContext(this) as common.UIAbilityContext).catch(() => { this.toast('无法保存文件，请重试'); });
                })
              } else {
                Text(this.download.error || ('已暂停 · ' + (this.download.bytes / 1048576).toFixed(1) + ' MB')).fontSize(13)
                Button(this.download.restart ? '重新下载' : '继续下载').onClick(() => { this.downloads.resume(this.download.restart); })
              }
              if (this.download.phase === 'running') { Button('暂停').onClick(() => { this.downloads.pause(); }) }
              Button(this.download.phase === 'running' ? '取消下载' : '关闭').onClick(() => { this.downloads.cancel(); })
            }.padding(12).width('100%')
          }
        }.width('100%').height('100%')
          .visibility(this.inWeb ? Visibility.Visible : Visibility.None)
      }
      ForEach(this.peers, (peer: ChannelPeer) => {
        Web({ src: '', controller: peer.controller }).width(1).height(1).opacity(0.01)
          .javaScriptAccess(true).fileAccess(false).mixedMode(MixedMode.None).domStorageAccess(false)
          .multiWindowAccess(false).allowWindowOpenMethod(false).accessibilityLevel('no-hide-descendants')
          .onControllerAttached(() => { this.peerHandlers.get(peer.id)?.(); this.peerHandlers.delete(peer.id); })
          .onLoadIntercept(event => !event || (event.data.getRequestUrl() !== 'about:blank' &&
            event.data.getRequestUrl() !== peer.target + '/mobile-channel#' + peer.id))
          .onPageEnd(event => { if (event?.url === peer.target + '/mobile-channel#' + peer.id && this.channel.pending?.peer === peer) {
            peer.controller.runJavaScript(peer.script).catch(() => {});
          } })
          .onSslErrorEventReceive(event => { event?.handler.handleCancel(); })
          .onWindowExit(() => { this.peers = this.peers.filter(value => value.id !== peer.id); })
      }, (peer: ChannelPeer) => peer.id)
      if (this.settingsOpen) {
        Column({ space: 16 }) {
          Text('手机设置').fontSize(22).fontWeight(FontWeight.Bold)
          Button('外观与显示').onClick(() => {
            this.settingsOpen = false;
            this.controller.runJavaScript('document.querySelector("[data-open-appearance]")?.click()').catch(() => {});
          })
          Button('刷新页面').onClick(() => { this.settingsOpen = false; this.controller.refresh(); })
          Button('保存的离线记录').onClick(() => { this.records().catch(() => { this.toast('无法读取离线缓存'); }); })
          Button(this.alertsEnabled ? '关闭当前电脑前台任务提醒' : '开启当前电脑前台任务提醒').onClick(() => {
            this.activeNotifications()?.enable(!this.alertsEnabled).then(() => { this.alertsEnabled = this.activeNotifications()?.enabled() ?? false; })
              .catch(() => { this.toast('请先登录电脑，并允许系统通知'); });
          })
          Button('返回电脑列表').onClick(() => { this.settingsOpen = false; this.inWeb = false; this.updateForeground(); })
          if (CloudDiagnostics.enabled) {
            Button('复制云连接诊断').onClick(() => {
              pasteboard.getSystemPasteboard().setDataSync(pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, this.cloud.diagnostics())); this.toast('云连接诊断已复制');
            })
          }
          if (!this.cloudConnection && this.channelRows.length) {
            Text('参与连接的信道').fontSize(16)
            ForEach(this.channelRows, (address: string) => {
              Button((this.channels.enabled(this.channels.record(this.activeOrigin)!).includes(address) ? '✓ ' : '○ ') + address)
                .onClick(() => { const d = this.channels.record(this.activeOrigin); if (d) { this.channel.stop(); this.channels.toggle(d, address); this.channelRows = [...d.endpoints]; this.channel.check('network'); } })
            })
          }
          Button(this.updateNoticesEnabled ? '关闭更新提醒' : '开启更新提醒').onClick(() => { this.toggleUpdateNotices().catch(() => { this.toast('无法保存更新设置'); }); })
          Button('检查应用更新').onClick(() => { this.updateOpen = true; })
          Text(MobileIdentity.version()).fontSize(13)
          Button('关闭').onClick(() => { this.settingsOpen = false; })
        }.padding(24).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
      }
      if (this.updateOpen) {
        Column({ space: 16 }) {
          Text('应用更新').fontSize(22).fontWeight(FontWeight.Bold)
          Text('当前版本 ' + MobileIdentity.version()).fontSize(14)
          Text(this.updateState.message || '检查适用于当前应用的更新').fontSize(14)
          if (this.updateNotices.latest()) { Button('GitHub Releases ↗').onClick(() => { this.openReleasePage(); }) }
          Button('检查更新').enabled(!['checking', 'opening'].includes(this.updateState.phase)).onClick(() => {
            this.updater.check(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen);
          })
          if (this.updateState.phase === 'available') {
            Button('前往更新').onClick(() => { this.updater.install(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen); })
          }
          Button('关闭').onClick(() => { this.updateOpen = false; this.updater.cancel(); })
        }.padding(24).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
      }
      if (this.releaseNotice) {
        Column() {
          Column({ space: 12 }) {
            Row({ space: 8 }) {
              Text('发现新版本 ' + this.releaseNotice.version).fontSize(20).fontWeight(FontWeight.Bold).layoutWeight(1)
              Button('×').width(44).height(44).accessibilityText('关闭').onClick(() => { this.closeReleaseNotice(); })
            }.width('100%')
            Scroll() { Text(this.releaseNotice.notes).fontSize(15).width('100%') }.constraintSize({ maxHeight: '45%' })
            Row({ space: 4 }) {
              Button('GitHub Releases ↗').fontSize(14).layoutWeight(2).constraintSize({ minHeight: 44 }).onClick(() => { this.openReleasePage(); })
              Button('更新').fontSize(14).layoutWeight(1).constraintSize({ minHeight: 44 }).onClick(() => {
                this.closeReleaseNotice(); this.updateOpen = true;
                this.updater.check(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen);
              })
              Button('跳过').fontSize(14).layoutWeight(1).constraintSize({ minHeight: 44 }).onClick(() => {
                if (this.releaseNotice) { this.updateNotices.skip(this.releaseNotice).catch(() => {}); }
                this.closeReleaseNotice();
              })
            }.width('100%')
          }.padding(20).width('92%').borderRadius(20).backgroundColor($r('sys.color.ohos_id_color_background'))
        }.width('100%').height('100%').justifyContent(FlexAlign.Center).backgroundColor('#66000000').transition(TransitionEffect.OPACITY)
      }
      if (this.recordsOpen) {
        Column({ space: 16 }) {
          Text('保存的离线记录').fontSize(22).fontWeight(FontWeight.Bold)
          if (!this.offlineAccounts.length) { Text('暂无保留的离线记录') }
          ForEach(this.offlineAccounts, (account: ArchiveAccount) => {
            Row({ space: 12 }) {
              Button(account.name).layoutWeight(1).onClick(() => { this.browse(account).catch(() => { this.toast('无法读取离线缓存'); }); })
              Button('清除').onClick(() => { this.clearRecords(account).catch(() => { this.toast('无法清除离线缓存'); }); })
            }
          }, (account: ArchiveAccount) => String(account.id))
          Button('关闭').onClick(() => { this.recordsOpen = false; this.updateForeground(); })
        }.padding(24).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
      }
      if (this.cloudPage) {
        CloudPage({ cloud: this.cloud, onClose: () => { this.cloudPage = false; },
          onOpen: (device: CloudDevice) => { this.openCloud(device.profile, device.binding_id, device.name || device.gateway.name); },
          onChanged: (profile: string, operation: string) => { this.cloudChanged(profile, operation); } })
      }
      if (this.offlineAccount) {
        OfflinePage({ archive: this.archive, account: this.offlineAccount, transfers: this.transfer, prefs: this.prefs,
          onClose: () => { this.offlineAccount = null; this.updateForeground(); },
          onReconnect: () => { this.reconnectOffline().catch(() => { this.toast('无法重新连接电脑'); }); }
        })
      }
      if (this.managingChannels) {
        Column({ space: 12 }) {
          Text('管理连接信道').fontSize(22)
          ForEach(this.managedRows, (address: string) => {
            Button((this.channels.enabled(this.channels.record(this.managingChannels)!).includes(address) ? '✓ ' : '○ ') + address)
              .onClick(() => { const d = this.channels.record(this.managingChannels); if (d) {
                this.channel.stop(); this.channels.toggle(d, address); this.managedRows = [...d.endpoints];
              } })
          })
          Button('关闭').onClick(() => { this.managingChannels = ''; this.channel.check('network'); this.channel.enroll(); })
        }.padding(24).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
      }
      if (this.renaming) {
        Column({ space: 16 }) {
          Text('重命名电脑').fontSize(22)
          TextInput({ text: this.computerName }).maxLength(80).onChange(value => { this.computerName = value; })
          Button('保存').onClick(() => {
            this.store.rename(this.renaming, this.computerName).then(() => {
              this.renaming = ''; this.addresses = [...this.store.list()];
            }).catch(() => { this.toast('未能保存电脑名称'); });
          })
          Button('取消').onClick(() => { this.renaming = ''; })
        }.padding(24).width('100%').height('100%').backgroundColor($r('sys.color.ohos_id_color_background'))
      }
    }.width('100%').height('100%')
  }
}
