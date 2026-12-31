import { CachePage } from './CachePage';
import { StoragePage } from './StoragePage';
import { notificationManager } from '@kit.NotificationKit';
import { GatewayHttp } from '../services/GatewayHttp';
import { DshMobileStore, DshEntry } from '../services/DshMobile';
import { DshPage } from './DshPage';
import { GatewayChannels } from '../services/GatewayChannels';
import { ChannelSession, ChannelPeer } from '../services/ChannelSession';
import { MobileUpdate, UpdateState, MobileUpdateNotice, ReleaseNotice } from '../services/MobileUpdate';
import { pasteboard } from '@kit.BasicServicesKit';
import { CloudDiagnostics } from '../services/CloudDiagnostics';
import { webview } from '@kit.ArkWeb';
import { scanBarcode, scanCore } from '@kit.ScanKit';
import { common, ConfigurationConstant } from '@kit.AbilityKit';
import { fileIo, picker, statfs } from '@kit.CoreFileKit';
import { util } from '@kit.ArkTS';
import { ComputerStore } from '../services/ComputerStore';
import { GatewayUrl } from '../services/GatewayUrl';
import { DocumentGuard } from '../services/DocumentGuard';
import { NativeBridge } from '../services/NativeBridge';
import { VoiceLibrary } from '../services/VoiceLibrary';
import { NativePreferences } from '../services/NativePreferences';
import { WebScriptLoader } from '../services/WebScriptLoader';
import { DirectTransport } from '../services/DirectTransport';
import { WebNavigation } from '../services/WebNavigation';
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
import { NotificationHandoff } from '../services/NotificationHandoff';
import { SystemPush } from '../services/SystemPush';
import { PushIdentity } from '../services/PushIdentity';
import { HomeDirectory, HomeEntry, HomeSnapshot, HomeClient } from '../services/HomeDirectory';
import { PhoneStyle, PhoneIcon, PhoneIconButton, PhoneHeader, PhoneAction, PhoneRow, PhoneToggle, PhoneField, PhoneSection, PhoneDivider } from '../components/PhoneUi';

Environment.envProp('colorMode', ColorMode.LIGHT);
AppStorage.setOrCreate('phoneDark', false);
AppStorage.setOrCreate('phoneLanguage', 'zh');

const CLIENT_ICONS_CONTROL = 'const button=document.getElementById("client-switch-toggle");const available=document.getElementById("app")?.hidden===false&&button&&!button.hidden;';

interface StagedUploads {
  chosen: string[];
  copied: string[];
}

@Entry
@Component
struct Index {
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  @StorageProp('colorMode') @Watch('syncTheme') systemColorMode: ColorMode = ColorMode.LIGHT;
  @State theme: string = 'system';
  @State homeEntries: HomeEntry[] = [];
  @State homeSnapshots: HomeSnapshot[] = [];
  @State homeRefreshing: boolean = false;
  @State addressOpen: boolean = false;
  @State managedComputer: HomeEntry | null = null;
  @State cloudSelection: string = '';
  @State cloudRename: CloudDevice | null = null;
  @State inboxOpen: boolean = false;
  @State inboxRows: ArchiveObject[] = [];
  @State dshInputOpen: boolean = false;
  @State dshInput: string = '';
  @State dshEntries: DshEntry[] = [];
  @State dshTarget: string = '';
  @State dshId: string = '';
  @State menuOpen: boolean = false;
  @State webModal: string = 'closed';
  @State clientIconsAvailable: boolean = false;
  @State clientIconsHidden: boolean = false;
  private menuRevision: number = 0;
  @State sourcesOpen: boolean = false;
  @State sourceRows: ArchiveObject[] = [];
  @State tasksEnabled: boolean = false;
  @State notificationAllowed: boolean = false;
  @State inboxLoading: boolean = false;
  @State inboxError: string = '';
  @State inboxSource: string = '';
  @State storageOpen: boolean = false;
  @State cacheOpen: boolean = false;
  @State cacheInitial: number = 0;
  private inboxSnapshot: ArchiveObject | null = null;
  private inboxRevision: number = 0;
  private directRevision: number = 0;
  private sourceRevision: number = 0;
  private directNotices: Map<string, TaskNotifications> = new Map();
  private systemPush: SystemPush = new SystemPush();
  @State pushEnabled: boolean = false;
  @State pushStatus: string = '未开启';
  private resolvingPush: boolean = false;
  private cloudPushEnroll: (() => void) | undefined = undefined;
  private pushReceived = (): void => { if (this.appForeground) { this.recoverNotifications(); this.cloudPushEnroll?.(); } };
  private dsh: DshMobileStore = new DshMobileStore();
  private homeDirectory: HomeDirectory = new HomeDirectory();
  private homeTimer: number = -1;
  private homeRevision: number = 0;
  private connectingByUser: boolean = false;
  private c(name: string): string { return PhoneStyle.color(name, this.dark); }
  private L(value: string): string { return PhoneStyle.text(value, this.language); }
  private animate(action: () => void): void { this.getUIContext().animateTo({ duration: 180 }, action); }
  private pageLoaded: boolean = false;
  private appliedTheme: string = '';
  onPageShow(): void { this.pageLoaded = true; this.applyAppTheme(); }
  private applyAppTheme(): void {
    if (!this.pageLoaded || !this.ready || this.appliedTheme === this.theme) { return; }
    this.appliedTheme = this.theme;
    const mode = this.theme === 'dark' ? ConfigurationConstant.ColorMode.COLOR_MODE_DARK : this.theme === 'light' ? ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT : ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET;
    try { (getContext(this) as common.UIAbilityContext).getApplicationContext().setColorMode(mode); } catch { this.appliedTheme = ''; }
  }
  private syncTheme(): void {
    this.applyAppTheme();
    this.dark = this.theme === 'dark' || (this.theme === 'system' && this.systemColorMode === ColorMode.DARK);
    if (!this.inWeb || this.settingsOpen) { SystemBars.apply(getContext(this) as common.UIAbilityContext, this.c('surface'), () => !this.inWeb || this.settingsOpen).catch(() => {}); }
  }
  private readAppearance(): void { this.theme = this.prefs.read('theme') || 'system'; this.language = this.prefs.read('language') || 'zh'; this.syncTheme(); }
  private chooseClient(provider: string): void {
    if (provider && this.controllerAttached) { this.controller.runJavaScript('if(typeof clientNavigation!=="undefined")clientNavigation.choose(' + JSON.stringify(provider) + ',{activate:false})').catch(() => {}); }
  }
  private async rememberEntry(): Promise<void> {
    const device = (this.cloud.directory()['devices'] as CloudDevice[] || []).find(row => row.binding_id === this.cloudConnection?.binding && row.profile === this.cloudConnection?.profile);
    await this.store.connected(device ? 'cloud:' + device.profile + ':' + device.gateway.id : this.channels.record(this.activeOrigin)?.deviceId || this.activeOrigin);
    this.connectingByUser = false;
  }
  private async setTheme(value: string): Promise<void> {
    await this.prefs.save('theme', value); this.animate(() => { this.theme = value; this.syncTheme(); });
    if (this.controllerAttached) { this.controller.runJavaScript('window.BridgeNativeTheme={theme:' + JSON.stringify(value) + ',dark:' + this.dark + '};document.dispatchEvent(new Event("bridge-native-theme"))').catch(() => {}); }
  }
  private async setLanguage(value: string): Promise<void> {
    await this.prefs.save('language', value); this.language = value;
    if (this.controllerAttached) { this.controller.runJavaScript('window.BridgeNativeLanguage?.apply(' + JSON.stringify(value) + ')').catch(() => {}); }
  }
  private stopHome(): void { this.homeRevision++; clearTimeout(this.homeTimer); this.homeDirectory.cancel(); this.homeRefreshing = false; }
  private home(): void {
    this.entryRetryPending = false; this.entryTried = false;
    this.cancelConnectionDeadline(); this.recoveryOpen = false;
    this.webBackRevision++; this.webBackPending = false;
    this.animate(() => { this.inWeb = false; this.settingsOpen = false; }); this.updateForeground(); this.syncTheme(); this.refreshHome();
  }
  private alternatives(address: string): string[] {
    const record = this.channels.record(address);
    return record ? this.channels.enabled(record).filter(item => item !== address) : [];
  }
  private rebuildHome(): void {
    const rows: HomeEntry[] = this.store.list().map(address => ({ id: address, address,
      name: this.store.name(address) === address ? this.homeSnapshots.find(row => row.base === address)?.name || address.replace(/^https?:\/\//, '') : this.store.name(address),
      device: null, alternatives: this.alternatives(address), recent: this.store.recent(this.channels.record(address)?.deviceId || address) } as HomeEntry));
    for (const device of this.cloud.directory()['devices'] as CloudDevice[] || []) {
      if (this.cloud.hideUnpaired() && !HomeDirectory.paired(device)) { continue; }
      const id = 'cloud:' + device.profile + ':' + device.gateway.id;
      rows.push({ id, address: device.archiveOrigin || '', name: device.name || device.gateway.name,
        device, recent: this.store.recent(id) });
    }
    this.dshEntries = this.dsh.list();
    for (const entry of this.dshEntries) { rows.push({ id: 'dsh:' + entry.id, address: entry.origin, name: entry.name, device: null, recent: entry.recent }); }
    this.homeEntries = HomeDirectory.order(rows);
  }
  private async refreshHome(): Promise<void> {
    this.stopHome(); this.rebuildHome(); this.refreshDirectNotifications();
    if (!this.ready || !this.appForeground || this.inWeb || this.cloudPage) { return; }
    const revision = this.homeRevision; this.homeRefreshing = true;
    const current = (): boolean => this.homeRevision === revision && this.appForeground && !this.inWeb && !this.cloudPage;
    const direct = this.homeDirectory.refresh(this.store.list(), current, row => {
      this.homeSnapshots = [...this.homeSnapshots.filter(value => value.base !== row.base), row]; this.rebuildHome();
    });
    try {
      if ((this.cloud.directory()['profiles'] as Object[] || []).length) {
        await this.cloud.run({ 'op': 'devices' });
        if (current()) { this.rebuildHome(); }
      }
      await direct;
    } catch { if (current()) { this.toast('云服务暂不可用，请稍后刷新'); } }
    finally {
      if (current()) { this.homeRefreshing = false; this.homeTimer = setTimeout(() => { this.refreshHome(); }, 30000); }
    }
  }
  private homeClients(entry: HomeEntry): HomeClient[] { return entry.id.startsWith('dsh:') ? [] : this.homeSnapshots.find(row => row.base === entry.address)?.clients || []; }
  private homeStatus(entry: HomeEntry): string {
    if (entry.id.startsWith('dsh:')) { return 'DSH Mobile'; }
    if (entry.device) { return entry.device.gateway.online ? '在线' : '离线'; }
    const snapshot = this.homeSnapshots.find(row => row.base === entry.address);
    return snapshot ? snapshot.online ? '在线' : '离线' : '状态未知';
  }
  private openHomeEntry(entry: HomeEntry, provider: string = ''): void {
    if (entry.id.startsWith('dsh:')) { const dsh = this.dshEntries.find(row => 'dsh:' + row.id === entry.id); if (dsh) { this.openDsh(dsh); } return; }
    if (entry.device) {
      if (entry.device.status !== 'active' || entry.device.access_allowed === false) { this.cloudSelection = entry.device.profile; this.animate(() => { this.cloudPage = true; }); return; }
      this.stopHome(); this.connectingByUser = true;
      this.openCloud(entry.device.profile, entry.device.binding_id, entry.name, '', 'local', provider);
    } else { this.stopHome(); this.connectingByUser = true; this.connect(entry.address, '', 'local', provider); }
  }
  private openCloudPage(profile: string = '', rename: CloudDevice | null = null): void { this.stopHome(); this.cloudSelection = profile; this.cloudRename = rename; this.animate(() => { this.cloudPage = true; }); }
  private notificationSources(): Map<string, TaskNotifications> {
    const values = new Map(this.directNotices);
    const origin = this.notifications.directOrigin();
    if (origin && !this.cloudConnection) { values.set(origin, this.notifications); }
    for (const key of this.cloudNotices.keys()) { values.set(key, this.cloudNotices.get(key)!); }
    return values;
  }
  private sourceName(key: string): string { return this.cloud.route(key)?.['name'] as string || this.store.name(key); }
  private recoverNotifications(): void {
    for (const receiver of this.notificationSources().values()) { receiver.recover(); }
  }
  private async refreshSources(): Promise<void> {
    const revision = ++this.sourceRevision;
    this.tasksEnabled = this.notifications.tasksEnabled();
    notificationManager.isNotificationEnabled().then(value => { if (revision === this.sourceRevision) { this.notificationAllowed = value; } }).catch(() => {});
    const rows: ArchiveObject[] = [];
    for (const base of this.store.list()) {
      const account = await this.archive.serial(() => this.archive.forAddress(base)) as ArchiveAccount | null;
      if (revision !== this.sourceRevision) { return; }
      if (!account) { continue; }
      const key = 'direct:' + account.gateway + ':' + account.identity;
      const existing = rows.find(row => row['settingKey'] === key);
      if (!existing) { rows.push({ 'key': base, 'settingKey': key, 'name': this.sourceName(base), 'enabled': this.notifications.sourceEnabled(key) }); }
      else if (this.notificationSources().get(base)?.sourceKey() === key) { existing['key'] = base; existing['name'] = this.sourceName(base); }
    }
    for (const device of this.cloud.directory()['devices'] as CloudDevice[] || []) {
      if (!HomeDirectory.paired(device) || !device.archiveOrigin) { continue; }
      const key = device.archiveOrigin;
      rows.push({ 'key': key, 'settingKey': key, 'name': device.name || device.gateway.name, 'enabled': this.notifications.sourceEnabled(key) });
    }
    // Recheck the retained routes; a removed or replaced account cannot reappear
    // through a late settings read. These switches never authorize a connection.
    const sources = this.notificationSources();
    for (const row of rows) {
      const receiver = sources.get(row['key'] as string);
      row['status'] = receiver && receiver.sourceKey() === row['settingKey'] ? receiver.status : '暂未连接';
    }
    this.sourceRows = rows.filter(row => this.store.list().includes(row['key'] as string) || !!this.cloud.route(row['key'] as string));
  }
  private sourceDetail(row: ArchiveObject): string {
    const key = row['key'] as string;
    const location = this.cloud.route(key) ? this.L('云服务') : key === row['name'] ? '' : key;
    const status = this.L(row['status'] as string);
    return location ? location + '\n' + status : status;
  }
  private detachDirect(base: string): void {
    this.directNotices.get(base)?.detach(); this.directNotices.delete(base);
  }
  private async refreshDirectNotifications(): Promise<void> {
    if (!this.ready || !this.appForeground) { return; }
    const revision = ++this.directRevision, addresses = this.store.list();
    for (const base of Array.from(this.directNotices.keys())) {
      if (!addresses.includes(base) || base === this.activeOrigin) { this.detachDirect(base); }
    }
    let index = 0; const identities: Set<string> = new Set<string>([this.notifications.sourceKey()]);
    const current = (): boolean => revision === this.directRevision && this.appForeground;
    const worker = async (): Promise<void> => {
      while (current() && index < addresses.length) {
        const base = addresses[index++]; if (base === this.activeOrigin) { continue; }
        try {
          const cookie = DeviceBinding.cookies(base);
          if (!cookie) { this.detachDirect(base); continue; }
          const account = await this.archive.serial(() => this.archive.forAddress(base)) as ArchiveAccount | null;
          if (!current()) { return; }
          if (!account || account.status !== 'valid') { this.detachDirect(base); continue; }
          const proof = await new GatewayHttp(4000).json(base, '/api/auth', cookie) as ArchiveObject, sync = proof['sessionSync'] as ArchiveObject;
          if (!current()) { return; }
          if (DeviceBinding.cookies(base) !== cookie || proof['authenticated'] !== true || sync?.['gatewayId'] !== account.gateway || sync?.['identity'] !== account.identity) {
            this.detachDirect(base); continue;
          }
          // Multiple addresses of the same account share one receiver/cursor.
          const identity = 'direct:' + account.gateway + ':' + account.identity;
          if (identities.has(identity)) { this.detachDirect(base); continue; }
          identities.add(identity);
          const receiver = this.directNotices.get(base) || new TaskNotifications(); await receiver.init(getContext(this) as common.UIAbilityContext);
          if (!current()) { if (this.directNotices.get(base) !== receiver) { receiver.detach(); } return; }
          if (DeviceBinding.cookies(base) !== cookie) { this.detachDirect(base); continue; }
          this.connectUpdateReceiver(receiver); receiver.configure(account, base, cookie); this.directNotices.set(base, receiver);
        } catch { /* Keep an existing receiver's own bounded retry on transient failures. */ }
      }
    };
    await Promise.all([worker(), worker(), worker()]); if (current()) { this.refreshSources(); this.notificationTap(); }
  }
  private openSettings(): void { this.refreshSources(); this.animate(() => { this.menuOpen = false; this.settingsOpen = true; }); }
  private async setTaskNotifications(value: boolean): Promise<void> {
    this.tasksEnabled = value;
    try { await this.notifications.enableTasks(value); if (!value) { await this.systemPush.reset(); } this.pushReceived(); this.refreshSources(); }
    catch { this.toast('请在系统设置中允许通知'); this.refreshSources(); }
  }
  private async changeSystemPush(value: boolean): Promise<void> {
    // ArkUI switches change visually before an asynchronous permission result.
    // Drive that state explicitly so denial rolls the control back as well.
    this.pushEnabled = value;
    try {
      if (value) { await notificationManager.requestEnableNotification(getContext(this) as common.UIAbilityContext); }
      await this.systemPush.setEnabled(value); this.pushReceived();
    } catch { this.toast('请在系统设置中允许通知'); }
    finally { this.pushEnabled = this.systemPush.enabled(); this.refreshSources(); }
  }
  private async enrollCloudPush(account: ArchiveAccount, base: string, cookie: string, gateway: string): Promise<void> {
    const source = CloudScope.get(base); if (!source) { return; }
    const current = (): boolean => this.appForeground && CloudScope.get(base) === source && DeviceBinding.cookies(base) === cookie &&
      this.notifications.tasksEnabled() && this.notifications.sourceEnabled(source.archiveOrigin) && !!this.cloud.route(source.archiveOrigin);
    const proof = await new GatewayHttp(10000).json(base, '/api/auth', cookie) as ArchiveObject, sync = proof['sessionSync'] as ArchiveObject;
    if (!current() || proof['authenticated'] !== true || sync?.['gatewayId'] !== gateway || sync?.['identity'] !== account.identity) { return; }
    await this.systemPush.enroll(source.archiveOrigin, base, cookie, proof, current);
  }
  private async testNotification(): Promise<void> {
    try {
      await notificationManager.requestEnableNotification(getContext(this) as common.UIAbilityContext);
      setTimeout(() => { notificationManager.publish({ id: 317, label: 'bridge-local-test', notificationSlotType: notificationManager.SlotType.SOCIAL_COMMUNICATION,
        content: { notificationContentType: notificationManager.ContentType.NOTIFICATION_CONTENT_BASIC_TEXT, normal: { title: this.L('手机通知测试'), text: this.L('本机通知已开启') } } }).catch(() => {}); }, 10000);
      this.toast('10 秒后显示本地测试通知，可以先返回桌面。此测试不代表远程推送已经接通。');
    } catch { this.toast('请在系统设置中允许通知'); }
  }
  private chooseInboxSource(): void {
    this.inboxRevision++; this.inboxSource = ''; this.inboxRows = []; this.inboxSnapshot = null; this.inboxIdentity = '';
    this.inboxLoading = false; this.inboxError = '';
  }
  private closeInbox(): void {
    const choosing = !!this.inboxSource && this.sourceRows.length > 1;
    this.chooseInboxSource();
    if (!choosing) { this.animate(() => { this.inboxOpen = false; }); this.showPendingUpdate(); }
  }
  private openInbox(): void {
    this.chooseInboxSource();
    this.animate(() => { this.menuOpen = false; this.inboxOpen = true; });
    const active = this.cloudConnection?.archiveOrigin || this.activeOrigin;
    const revision = this.inboxRevision;
    this.refreshSources().then(() => {
      if (this.inboxOpen && revision === this.inboxRevision && this.sourceRows.length === 1) {
        this.readInbox(this.sourceRows[0]['key'] as string);
      }
    });
    if (this.notificationSources().has(active)) { this.readInbox(active); }
  }
  private inboxIdentity: string = '';
  private async readInbox(source: string, retry: boolean = false): Promise<void> {
    this.chooseInboxSource(); this.inboxSource = source;
    const revision = this.inboxRevision;
    this.inboxLoading = true;
    try {
      const previous = this.sourceRows.find(row => row['key'] === source);
      if (retry && !this.notificationSources().has(source)) {
        if (this.cloud.route(source)) { await this.refreshCloudNotifications(); } else { await this.refreshDirectNotifications(); }
        if (revision !== this.inboxRevision || !this.inboxOpen) { return; }
      }
      const receiver = this.notificationSources().get(source);
      if (!receiver || (previous && previous['settingKey'] !== receiver.sourceKey())) { this.inboxError = '电脑暂未连接，请连接后重试'; return; }
      this.inboxIdentity = receiver.sourceKey();
      const data = await receiver.inbox();
      if (revision !== this.inboxRevision || !this.inboxOpen) { return; }
      if (this.notificationSources().get(source) !== receiver || receiver.sourceKey() !== this.inboxIdentity) { this.inboxError = '电脑暂未连接，请连接后重试'; return; }
      this.inboxSnapshot = data; this.inboxRows = data['rows'] as ArchiveObject[];
    } catch (error) { if (revision === this.inboxRevision) { this.inboxError = (error as Error).message; } }
    finally { if (revision === this.inboxRevision) { this.inboxLoading = false; } }
  }
  private async clearInbox(): Promise<void> {
    const revision = this.inboxRevision, source = this.inboxSource;
    const receiver = this.notificationSources().get(source), snapshot = this.inboxSnapshot;
    if (!receiver || !snapshot || receiver.sourceKey() !== this.inboxIdentity) { return; }
    const current = (): boolean => revision === this.inboxRevision && this.inboxOpen && this.notificationSources().get(source) === receiver &&
      receiver.sourceKey() === this.inboxIdentity;
    const result = await this.getUIContext().getPromptAction().showDialog({ title: this.L('清空通知？'), buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('清空'), color: this.c('danger') }] });
    if (result.index !== 1 || !current()) { return; }
    try { await receiver.clearInbox(snapshot); if (current()) { this.readInbox(source); } }
    catch (error) { if (current()) { this.inboxError = (error as Error).message; } }
  }
  private closeMenu(): void {
    this.menuRevision++;
    this.animate(() => { this.menuOpen = false; });
  }
  private async toggleMenu(): Promise<void> {
    if (this.webModal !== 'closed') { return; }
    if (this.menuOpen) { this.closeMenu(); return; }
    const revision = ++this.menuRevision;
    this.clientIconsAvailable = false;
    this.animate(() => { this.menuOpen = true; });
    if (!this.controllerAttached) { return; }
    const url = this.controller.getUrl(), generation = this.guard.generation;
    if (!this.guard.accepts(url, url, generation)) { return; }
    try {
      const hidden = await this.controller.runJavaScript('(()=>{' + CLIENT_ICONS_CONTROL + 'return available?button.getAttribute("aria-expanded")==="false":null;})()');
      if (revision !== this.menuRevision || !this.menuOpen || !this.inWeb || this.controller.getUrl() !== url ||
        !this.guard.accepts(url, this.controller.getUrl(), generation)) { return; }
      this.animate(() => {
        this.clientIconsHidden = hidden === 'true';
        this.clientIconsAvailable = hidden === 'true' || hidden === 'false';
      });
    } catch { /* The page may have navigated while its menu was opening. */ }
  }
  private toggleClientIcons(): void {
    this.closeMenu();
    if (this.controllerAttached && this.guard.accepts(this.controller.getUrl(), this.controller.getUrl())) {
      this.controller.runJavaScript('(()=>{' + CLIENT_ICONS_CONTROL + 'if(available)button.click();})()').catch(() => {});
    }
  }
  private webAction(selector: string): void {
    this.closeMenu();
    if (this.controllerAttached && this.guard.accepts(this.controller.getUrl(), this.controller.getUrl())) {
      this.controller.runJavaScript('document.querySelector(' + JSON.stringify(selector) + ')?.click()').catch(() => {});
    }
  }
  private async backFromWeb(): Promise<void> {
    if (this.webBackPending || !this.inWeb) { return; }
    if (!this.controllerAttached) { this.home(); return; }
    const generation = this.guard.generation, url = this.controller.getUrl();
    if (!this.guard.accepts(url, url, generation)) { this.home(); return; }
    const revision = ++this.webBackRevision;
    const current = (): boolean => revision === this.webBackRevision && this.inWeb && this.controller.getUrl() === url && this.guard.accepts(url, url, generation);
    this.webBackPending = true;
    try {
      const handled = await this.controller.runJavaScript(WebNavigation.back());
      if (current() && handled === 'false') { this.home(); }
    } catch {
      if (current()) {
        if (!this.webReady) { this.home(); } else { this.showConnectionRecovery('暂时无法连接电脑'); }
      }
    } finally { if (revision === this.webBackRevision) { this.webBackPending = false; } }
  }
  private cancelConnectionDeadline(): void {
    clearTimeout(this.connectionDeadline); this.connectionDeadline = -1;
    clearTimeout(this.archiveDeadline); this.archiveDeadline = -1;
  }
  private savedHome(): boolean {
    return !this.cloudConnection && this.navigationTarget === this.guard.base + '/' && this.addresses.includes(this.activeOrigin);
  }
  private async entryChannel(address: string, target: string): Promise<string> {
    const generation = this.guard.generation, revision = this.channels.revision;
    let pending = true;
    const active = (): boolean => pending && this.appForeground && this.opening;
    const selection = this.channel.first(address, active);
    const record = this.channels.record(address);
    // Leave a warm WebView (and its unsent input) in charge of its own recovery.
    const cold = (): boolean => active() && !this.webUrl && !this.inWeb && !this.cloudConnection && !this.offlineAccount &&
      !this.addressOpen && !this.settingsOpen && !this.recordsOpen && !this.managingChannels && !this.managedComputer &&
      this.guard.generation === generation && this.channels.revision === revision && this.addresses.includes(address);
    if (target !== address + '/' || !record || !this.channels.enabled(record).includes(address) || !cold()) { return selection; }
    let timer = -1;
    const cached = new Promise<string>(resolve => {
      timer = setTimeout(() => {
        if (!cold()) { return; }
        this.archive.serial(() => this.archive.readable(address)).then(value => {
          const account = value as ArchiveAccount | null;
          if (!account || account.status !== 'valid' || !cold() || !this.channels.enabled(record).includes(address)) { return; }
          pending = false;
          this.activeOrigin = address; this.inWeb = true;
          this.offlineAccount = account; this.updateForeground();
          resolve('');
        }).catch(() => {});
      }, 4000);
    });
    try { return await Promise.race<string>([selection, cached]); }
    finally { pending = false; clearTimeout(timer); }
  }
  private async cachedEntry(generation: number, address: string, current: () => boolean): Promise<void> {
    const pending = (): boolean => generation === this.guard.generation && address === this.activeOrigin && this.savedHome() &&
      this.appForeground && this.inWeb && !this.webReady && !this.offlineAccount && !this.recordsOpen && !this.managingChannels &&
      this.errorText !== 'HTTPS 证书校验失败' && current();
    if (!pending()) { return; }
    const account = await this.archive.serial(() => this.archive.readable(address)) as ArchiveAccount | null;
    if (!account || account.status !== 'valid' || !pending()) { return; }
    this.cancelConnectionDeadline();
    this.entryRetryPending = false;
    this.offlineAccount = account; this.updateForeground();
  }
  private watchConnection(): void {
    this.cancelConnectionDeadline();
    const generation = this.guard.generation, address = this.activeOrigin;
    if (this.savedHome()) {
      const timer = setTimeout(() => {
        this.cachedEntry(generation, address, () => this.archiveDeadline === timer && !this.recoveryOpen && !this.navigationFailed).catch(() => {});
      }, 4000);
      this.archiveDeadline = timer;
    }
    this.connectionDeadline = setTimeout(() => {
      this.connectionDeadline = -1;
      if (generation === this.guard.generation && this.appForeground && this.inWeb && !this.webReady && !this.offlineAccount) {
        this.showConnectionRecovery(this.errorText || '暂时无法连接电脑');
        this.retryFailedEntry().catch(() => {});
      }
    }, 30000);
  }
  private showConnectionRecovery(message: string): void {
    if (!this.inWeb || !this.appForeground) { return; }
    this.cancelConnectionDeadline();
    this.animate(() => { this.errorText = message; this.recoveryOpen = true; });
  }
  private navigationStarted(target: string): void {
    this.webBackRevision++; this.webBackPending = false;
    this.entryRetryPending = false;
    this.navigationTarget = target; this.navigationBegun = false; this.webReady = false; this.navigationFailed = false;
    this.animate(() => { this.recoveryOpen = false; this.errorText = ''; });
    this.watchConnection();
  }
  private interceptNavigation(target: string, mainFrame: boolean): boolean {
    if (target === 'codexbridge://home' || target === 'codexbridge://home/') {
      if (mainFrame && this.inWeb && this.controllerAttached &&
        this.guard.accepts(this.controller.getUrl(), this.controller.getUrl()) && this.guard.consumeTouch()) {
        this.home();
      }
      return true;
    }
    if (!mainFrame && target === 'about:blank') { return false; }
    if (!GatewayUrl.sameOrigin(target, this.guard.base)) { return true; }
    // ArkWeb can report the HTTP response before onPageBegin. Register the
    // request first, so its failure belongs to this navigation, not the old URL.
    if (mainFrame) { this.navigationStarted(target); }
    return false;
  }
  private navigationBeginning(target: string): void {
    if (this.navigationBegun || !this.navigationMatches(target)) { this.navigationStarted(target); }
    else if (!this.navigationFailed) { this.watchConnection(); }
    this.navigationBegun = true;
  }
  private navigationMatches(target: string): boolean {
    return GatewayUrl.sameOrigin(target, this.guard.base) && GatewayUrl.sameOrigin(this.navigationTarget, this.guard.base) &&
      GatewayUrl.apiPath(target, this.guard.base) === GatewayUrl.apiPath(this.navigationTarget, this.guard.base);
  }
  // The document may never have loaded, so a script request alone cannot
  // recover. Race only verified alternatives, at most once per failed entry.
  private entryTried: boolean = false;
  private entryRetryPending: boolean = false;
  private async retryFailedEntry(): Promise<void> {
    const address = this.activeOrigin, page = this.guard.base, requested = this.navigationTarget;
    if (this.entryTried || this.cloudConnection || this.webReady || !this.inWeb || !this.controllerAttached ||
      this.errorText === 'HTTPS 证书校验失败' || !requested.startsWith(page + '/') ||
      !GatewayUrl.sameOrigin(requested, page) || GatewayUrl.apiPath(requested, page) !== '/' ||
      !/^\/(\?client=[A-Za-z0-9_-]+)?(#(?!pair=|cmb-cloud=).*)?$/.test(requested.slice(page.length))) { return; }
    const catalog = this.channels.record(address);
    if (!catalog || this.channels.mode(catalog) === 'manual') { return; }
    this.entryRetryPending = true;
    if (!this.appForeground || !this.network.available) { return; }
    const generation = this.guard.generation, epoch = this.network.epoch, revision = this.channels.revision;
    const current = (): boolean => this.appForeground && this.inWeb && !this.webReady && !this.cloudConnection &&
      this.entryRetryPending && this.recoveryOpen && !this.recordsOpen && !this.offlineAccount && !this.managingChannels &&
      this.activeOrigin === address && this.navigationTarget === requested && this.errorText !== 'HTTPS 证书校验失败' &&
      generation === this.guard.generation && epoch === this.network.epoch && revision === this.channels.revision;
    if (!current()) { return; }
    this.entryTried = true;
    try {
      const next = await this.channel.first(address, current, true);
      if (!current() || address === next || !this.channels.enabled(catalog).includes(next)) { return; }
      const target = next + requested.slice(page.length);
      const direct = DirectTransport.direct(next) ? await DeviceBinding.open(next, target) : '';
      if (!current()) { DirectTransport.close(direct); return; }
      this.loadConnection(next, target, direct);
      this.channelChanged(next, address);
    } finally {
      if (current()) { this.entryRetryPending = false; }
    }
  }
  private navigationError(target: string, message: string, retryable: boolean = true): void {
    if (!this.navigationMatches(target)) { return; }
    this.navigationFailed = true; this.webReady = false;
    this.showConnectionRecovery(this.errorText === 'HTTPS 证书校验失败' ? this.errorText : message);
    if (retryable) {
      const generation = this.guard.generation, address = this.activeOrigin, revision = this.webBackRevision;
      this.retryFailedEntry().catch(() => {}).then(() =>
        this.cachedEntry(generation, address, () => this.recoveryOpen && this.navigationFailed && this.webBackRevision === revision)).catch(() => {});
    }
    else { this.entryRetryPending = false; }
  }
  private navigationFinished(target: string): void {
    if (!this.navigationMatches(target) || this.navigationFailed) { return; }
    this.entryTried = false; this.entryRetryPending = false;
    this.cancelConnectionDeadline(); this.webReady = true; this.navigationTarget = target;
    this.animate(() => { this.errorText = ''; this.recoveryOpen = false; });
    webview.WebCookieManager.saveCookieAsync().catch(() => {});
    this.offline.publish(); this.channel.enroll();
  }
  private reloadCurrentPage(target: string): void {
    const base = this.activeOrigin;
    if (!this.inWeb || !this.appForeground || !this.controllerAttached || !GatewayUrl.sameOrigin(target, base)) { return; }
    if (this.directBase) {
      this.reopenDirect(base, target).catch(() => { this.toast('请检查电脑连接'); });
      return;
    }
    const script = WebScriptLoader.load(getContext(this) as common.UIAbilityContext, this.token,
      this.prefs.read('language') || 'zh', base, true, this.cloudConnection?.name || this.store.name(base), !!this.channels.record(base));
    this.scripts = [{ script, scriptRules: ['*'] }];
    this.channel.reset(base); this.peers = []; this.guard.navigate(base);
    this.navigationStarted(target); this.controller.loadUrl(target);
  }
  private async reopenDirect(base: string, target: string): Promise<void> {
    const generation = this.guard.generation;
    const page = await DeviceBinding.open(base, target);
    if (!this.appForeground || !this.inWeb || generation !== this.guard.generation || base !== this.activeOrigin) {
      DirectTransport.close(page); return;
    }
    this.loadConnection(base, target, page);
  }
  private loadConnection(origin: string, target: string, direct: string): void {
    const page = direct || origin, destination = page + target.slice(origin.length);
    const previousOrigin = this.activeOrigin, previousPage = this.guard.base, previousDirect = this.directBase;
    try {
      const script = WebScriptLoader.load(getContext(this) as common.UIAbilityContext, this.token,
        this.prefs.read('language') || 'zh', page, true, this.store.name(origin), !!this.channels.record(origin));
      this.scripts = [{ script, scriptRules: ['*'] }];
      this.activeOrigin = origin; this.directBase = direct;
      this.channel.reset(origin); this.peers = [];
      this.guard.navigate(page); this.cleanupStagedUploads();
      this.navigationStarted(destination);
      if (this.controllerAttached) { this.controller.loadUrl(destination); }
      else { this.webUrl = destination; }
      DirectTransport.close(previousDirect);
    } catch (error) {
      DirectTransport.close(direct);
      this.activeOrigin = previousOrigin; this.directBase = previousDirect;
      this.channel.reset(previousOrigin);
      if (previousPage) { this.guard.navigate(previousPage); }
      throw error as Error;
    }
  }
  private refreshPage(): void {
    this.entryTried = false; this.entryRetryPending = false;
    this.closeMenu();
    if (!this.inWeb || !this.appForeground || !this.controllerAttached) { return; }
    if (this.webReady && !this.network.available) { this.offline.publish(); return; }
    const current = this.controller.getUrl();
    const requested = GatewayUrl.sameOrigin(current, this.guard.base) ? current : this.navigationTarget;
    if (!GatewayUrl.sameOrigin(requested, this.guard.base)) { return; }
    this.reloadCurrentPage(this.activeOrigin + requested.slice(this.guard.base.length));
  }
  private async retryConnection(): Promise<void> {
    if (this.webReady && !this.network.available) { this.offline.publish(); this.animate(() => { this.recoveryOpen = false; }); return; }
    const cloud = this.cloudConnection;
    if (cloud) { await this.openCloud(cloud.profile, cloud.binding, cloud.name, '', 'local', '', true); }
    else { this.refreshPage(); }
  }
  private passwordLogin(): void {
    if (this.cloudConnection || !this.inWeb || !this.appForeground) { return; }
    const catalog = this.channels.record(this.activeOrigin);
    if (catalog && !this.channels.enabled(catalog).includes(this.activeOrigin)) { this.manageRecovery(); return; }
    const current = this.controller.getUrl();
    const requested = GatewayUrl.sameOrigin(current, this.guard.base) ? current : this.navigationTarget;
    try { this.reloadCurrentPage(GatewayUrl.passwordLogin(this.activeOrigin, this.activeOrigin + requested.slice(this.guard.base.length))); }
    catch { this.toast('聊天链接无效'); }
  }
  private async recoveryRecords(): Promise<void> {
    const generation = this.guard.generation, address = this.cloudConnection?.archiveOrigin || this.activeOrigin;
    const current = (): boolean => generation === this.guard.generation && this.inWeb && this.appForeground && this.recoveryOpen &&
      address === (this.cloudConnection?.archiveOrigin || this.activeOrigin);
    const account = await this.archive.serial(() => this.archive.forAddress(address)) as ArchiveAccount | null;
    if (!current()) { return; }
    if (!account) { this.toast('暂无保留的离线记录'); return; }
    await this.browse(account, current);
  }
  private manageRecovery(): void {
    this.rebuildHome();
    const cloud = this.cloudConnection;
    const entry = this.homeEntries.find(row => cloud ? row.device?.binding_id === cloud.binding &&
      row.device?.profile === cloud.profile : row.address === this.activeOrigin);
    if (entry?.device) { this.openCloudPage(entry.device.profile); }
    else if (entry) { this.animate(() => { this.managedComputer = entry; }); }
    else { this.home(); }
  }
  private async openDsh(entry: DshEntry): Promise<void> {
    try { const target = await this.dsh.load(entry.id); this.stopHome(); this.animate(() => { this.dshId = entry.id; this.dshTarget = target; this.dshInputOpen = false; this.dshInput = ''; }); }
    catch (error) { this.toast((error as Error).message); }
  }
  private async manageDsh(entry: DshEntry): Promise<void> {
    const result = await this.getUIContext().getPromptAction().showDialog({ title: entry.name, message: entry.origin,
      buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('移除这台电脑'), color: this.c('danger') }] });
    if (result.index === 1) { await this.dsh.remove(entry.id); this.rebuildHome(); }
  }
  @State peers: ChannelPeer[] = [];
  @State channelRows: string[] = [];
  @State managingChannels: string = '';
  @State managedRows: string[] = [];
  @State updateOpen: boolean = false;
  @State releaseNotice: ReleaseNotice | null = null;
  @State latestVersion: string = '';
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
  private directBase: string = '';
  @State webUrl: string = '';
  @State inWeb: boolean = false;
  @State ready: boolean = false;
  @State opening: boolean = false;
  @State scanning: boolean = false;
  @State errorText: string = '';
  @State recoveryOpen: boolean = false;
  private webReady: boolean = false;
  private webBackPending: boolean = false;
  private webBackRevision: number = 0;
  private navigationFailed: boolean = false;
  private navigationBegun: boolean = false;
  private navigationTarget: string = '';
  private connectionDeadline: number = -1;
  private archiveDeadline: number = -1;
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
  private notificationHandoff: NotificationHandoff = new NotificationHandoff();
  private guard: DocumentGuard = new DocumentGuard();
  private voiceLibrary: VoiceLibrary = new VoiceLibrary();
  private token: string = util.generateRandomUUID();
  private controller: webview.WebviewController = new webview.WebviewController();
  private bridge: NativeBridge = new NativeBridge(this.controller, this.guard, this.prefs, this.token);
  private offline: OfflineBridge = new OfflineBridge(this.archive, this.guard, this.controller, this.token);
  private network: NetworkPolicy = new NetworkPolicy(() => { this.networkChanged(); });
  private channel: ChannelSession = new ChannelSession(this.controller, this.guard, this.channels, this.network,
    address => { this.channelChanged(address); }, message => {
      if (!this.guard.foreground || !this.webReady) { return; }
      if (message) {
        if (!this.recoveryOpen && !this.errorText) { this.toast(message); }
        return;
      }
      this.animate(() => { this.errorText = ''; this.recoveryOpen = false; });
    });
  private channelChanged(address: string, previous: string = this.activeOrigin): void {
    this.activeOrigin = address;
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
    this.directRevision++;
    if (foreground) {
      this.notificationHandoff.end();
      this.notifications.visibility(true);
      for (const receiver of this.directNotices.values()) { receiver.visibility(true); }
      if (this.inWeb) { this.refreshDirectNotifications(); }
      this.refreshSources(); this.network.start().catch(() => {}); this.refreshCloudNotifications(); this.notificationTap();
    } else {
      this.cloudNoticeRevision++; clearTimeout(this.cloudNoticeTimer);
      const receivers = [this.notifications, ...Array.from(this.directNotices.values()), ...Array.from(this.cloudNotices.values())];
      this.notificationHandoff.pause(receivers, this.systemPush.enabled(), () => { this.stopCloudNotifications(); });
      this.stopHome(); this.channel.stop(); this.downloads.pause(); this.updater.cancel(); clearTimeout(this.networkTimer); this.network.stop();
    }
    this.updateForeground();
    if (foreground && this.inWeb && !this.webReady && !this.recoveryOpen && !this.offlineAccount) { this.watchConnection(); }
    if (foreground && this.entryRetryPending) {
      if (!this.recoveryOpen) { this.showConnectionRecovery('暂时无法连接电脑'); }
      this.entryTried = false; this.retryFailedEntry().catch(() => {});
    } else if (foreground) { this.channel.check('foreground'); this.channel.enroll(); }
    if (foreground && !this.inWeb) { this.refreshHome(); }
  };
  private updateForeground(): void {
    this.guard.foreground = this.appForeground && this.inWeb && !this.offlineAccount && !this.recordsOpen;
    if (!this.guard.foreground) { this.bridge.reader.close(); } else { this.voiceLibrary.resume(); }
    if (this.controllerAttached) { this.offline.publish(); }
    this.showPendingUpdate();
  }

  aboutToAppear(): void {
    const context = getContext(this) as common.UIAbilityContext;
    PhoneStyle.init(context);
    context.eventHub.on('bridge-foreground', this.foregroundChanged);
    context.eventHub.on('bridge-notification', this.notificationTap);
    context.eventHub.on('bridge-push', this.pushReceived);
    this.systemPush.changed = () => { this.pushEnabled = this.systemPush.enabled(); this.pushStatus = this.systemPush.status; };
    DirectTransport.run = input => this.cloud.run(input);
    DirectTransport.savedName = async origin => (await DeviceBinding.load(origin))?.name || '';
    this.channel.init(context); this.downloads.init(context); this.connectUpdateReceiver(this.notifications);
    const archive = this.database.init(context).then(() => this.archive.init());
    this.offline.enableTransfers(this.transfer, this.network, context);
    this.offline.authorized = (account, base, cookie, gateway) => {
      if (this.webReady) { this.animate(() => { this.recoveryOpen = false; this.errorText = ''; }); }
      if (!CloudScope.get(base)) { this.notifications.configure(account, base, cookie, gateway); this.channel.enroll(); this.refreshDirectNotifications(); }
      else { this.cloudPushEnroll = () => { this.enrollCloudPush(account, base, cookie, gateway).catch(() => {}); }; this.cloudPushEnroll(); }
      if (this.connectingByUser) {
        this.rememberEntry().catch(() => {});
      }
      this.alertsEnabled = this.activeNotifications()?.enabled() ?? false;
    };
    this.offline.unauthorized = () => { this.channel.stop(); this.notifications.detach(); this.alertsEnabled = false; this.systemPush.reset().then(() => { this.pushReceived(); }).catch(() => {}); };
    this.network.start().catch(() => {});
    this.offline.route = () => this.activeOrigin || this.guard.base;
    this.bridge.appearanceChanged = () => { this.readAppearance(); };
    this.bridge.modalChanged = state => {
      this.webModal = state;
      if (state !== 'closed' && this.menuOpen) { this.closeMenu(); }
    };
    this.bridge.route = () => this.activeOrigin || this.guard.base;
    this.bridge.channels = value => {
      if (value !== 'authenticated' || !this.directBase) { return this.channel.command(value); }
      const page = this.directBase, address = this.activeOrigin, generation = this.guard.generation;
      const current = (): boolean => page === this.directBase && address === this.activeOrigin &&
        this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation);
      DeviceBinding.remember(page, address, current).then(saved => {
        if (!saved || !current()) { return; }
        this.controller.runJavaScript('window.BridgeDirect?.saved()').catch(() => {});
        this.channel.command('authenticated'); this.offline.publish();
      }).catch(() => { if (current()) { this.toast('无法保存登录，请检查设备存储'); } });
      return 'queued';
    };
    this.bridge.offline = value => this.offline.enqueue(value);
    this.bridge.reader.context = context;
    this.bridge.voice = (value, valid) => this.voiceLibrary.command(context, value,
      () => this.webReady && !this.recoveryOpen && valid(), () => this.guard.consumeTouch(),
      async (question: string): Promise<boolean> => {
        const result = await this.getUIContext().getPromptAction().showDialog({ title: this.L(question),
          buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('确定'), color: this.c('accent') }] });
        return result.index === 1;
      }, (id: string, kind: string, data: string) => {
        this.controller.runJavaScript('window.BridgeVoiceDevice?.receive(' + JSON.stringify(id) + ',' +
          JSON.stringify(kind) + ',' + JSON.stringify(data) + ')').catch(() => {});
      });
    this.bridge.systemBars = (top, _bottom, current) => { SystemBars.apply(context, top, current).catch(() => {}); };
    this.bridge.saveFile = (fileName, bytes, current) => { this.saveBytesWithPicker(context, fileName, bytes, current).catch(() => {}); };
    this.bridge.download = target => {
      const base = this.guard.base;
      if (!this.inWeb || (this.directBase !== base && this.cloudConnection?.origin !== base) ||
        !AttachmentDownload.accepts(target, base)) { return false; }
      this.downloads.start(context, this.activeOrigin + target.slice(base.length), this.activeOrigin, '', 0)
        .catch(() => { this.toast('无法开始下载，请检查登录和附件地址'); });
      return true;
    };
    Promise.all([this.dsh.init(context), this.store.init(context), this.channels.init(context), this.prefs.init(context), this.notifications.init(context), this.systemPush.init(context), this.updateNotices.init(context), this.cloud.init(context), archive]).then(() => {
      this.addresses = this.store.list();
      this.readAppearance();
      this.ready = true; this.applyAppTheme(); this.latestVersion = this.updateNotices.latest()?.version || ''; this.updateNoticesEnabled = this.updateNotices.enabled(); this.refreshCloudNotifications(); this.notificationTap(); this.showPendingUpdate();
      this.refreshHome();
    }).catch(() => { this.errorText = '无法读取本机配置或离线存储'; });
  }

  aboutToDisappear(): void {
    this.bridge.reader.close();
    this.voiceLibrary.cancel();
    this.notificationHandoff.end(); this.cancelConnectionDeadline();
    this.stopHome(); this.directRevision++; for (const receiver of this.directNotices.values()) { receiver.detach(); }
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-foreground', this.foregroundChanged);
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-notification', this.notificationTap);
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-push', this.pushReceived);
    clearTimeout(this.networkTimer); this.cloudRevision++; this.stopCloudNotifications(); this.closeCloud();
    DirectTransport.close(this.directBase); this.directBase = '';
    this.guard.foreground = false; this.downloads.pause(); this.channel.stop(); this.updater.cancel(); this.offline.detach(); this.network.stop(); this.notifications.detach();
    this.cleanupStagedUploads();
  }

  private connectUpdateReceiver(receiver: TaskNotifications): void {
    receiver.statusChanged = () => { if (this.sourcesOpen && this.appForeground) { this.refreshSources(); } };
    receiver.registerPush = (source, base, cookie, proof, current) => { this.systemPush.enroll(source, base, cookie, proof, current).catch(() => {}); };
    receiver.summary = (base, data) => { this.homeSnapshots = [...this.homeSnapshots.filter(row => row.base !== base), { base, online: true, name: this.homeSnapshots.find(row => row.base === base)?.name, clients: HomeDirectory.clients(data) }]; };
    receiver.updatesEnabled = () => this.updateNotices.enabled();
    receiver.appUpdate = snapshot => { this.receiveAppUpdate(snapshot, receiver).catch(() => {}); };
  }
  private async receiveAppUpdate(snapshot: ArchiveObject, receiver: TaskNotifications): Promise<void> {
    await this.updateNotices.receive(snapshot);
    this.latestVersion = this.updateNotices.latest()?.version || '';
    const row = this.updateNotices.pending();
    if (!row || !this.appForeground || this.updatePosting) { return; }
    if (this.canPresentUpdate()) { this.showPendingUpdate(); return; }
    this.updatePosting = true;
    try { await receiver.postUpdate(row.version); await this.updateNotices.shown(row); }
    finally { this.updatePosting = false; this.showPendingUpdate(); }
  }
  private canPresentUpdate(): boolean {
    return this.ready && this.appForeground && !this.inWeb && !this.settingsOpen && !this.cloudPage && !this.recordsOpen &&
      !this.offlineAccount && !this.dshTarget && !this.addressOpen && !this.inboxOpen && !this.managingChannels &&
      !this.managedComputer && !this.opening && !this.scanning && !this.updateOpen && !this.releaseNotice;
  }
  private showPendingUpdate(): void {
    if (!this.canPresentUpdate() || this.updatePosting) { return; }
    this.showReleaseNotice(this.updateNotices.pending());
  }
  private showReleaseNotice(row: ReleaseNotice | null): void {
    if (!row || !this.appForeground) { return; }
    this.getUIContext().animateTo({ duration: 160 }, () => { this.releaseNotice = row; });
    this.updateNotices.shown(row).catch(() => {});
  }
  private closeReleaseNotice(): void { this.getUIContext().animateTo({ duration: 160 }, () => { this.releaseNotice = null; }); }
  private closeSettings(): void {
    this.animate(() => { this.settingsOpen = false; }); this.showPendingUpdate();
  }
  private checkUpdate(): void {
    this.closeReleaseNotice(); this.animate(() => { this.updateOpen = true; });
    this.updater.check(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen);
  }
  private openReleasePage(): void {
    const row = this.releaseNotice || this.updateNotices.latest();
    if (row) { (getContext(this) as common.UIAbilityContext).openLink(row.page()).catch(() => { this.toast('无法打开版本页面'); }); }
  }
  private async toggleUpdateNotices(): Promise<void> {
    await this.updateNotices.enable(!this.updateNotices.enabled()); this.updateNoticesEnabled = this.updateNotices.enabled();
    if (!this.updateNoticesEnabled) { this.closeReleaseNotice(); }
    this.recoverNotifications();
    if (this.updateNoticesEnabled) { this.refreshDirectNotifications(); this.refreshCloudNotifications(); }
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
      if (this.entryRetryPending) { this.entryTried = false; this.retryFailedEntry().catch(() => {}); }
      else { this.channel.check('network'); this.channel.enroll(); }
      this.cloud.networkChanged(); this.recoverNotifications();
      this.refreshDirectNotifications(); this.refreshCloudNotifications();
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
      this.notificationTap();
    } catch {} finally {
      if (revision === this.cloudNoticeRevision && this.appForeground) {
        this.cloudNoticeTimer = setTimeout(() => { this.refreshCloudNotifications(); }, 30000);
      }
    }
  }
  private async cloudChanged(profile: string, operation: string, binding: string = ''): Promise<void> {
    if (['visibility', 'rename'].includes(operation)) { this.rebuildHome(); return; }
    if (['forgetBinding', 'logout', 'remove', 'login'].includes(operation)) { await this.systemPush.reset(); }
    if (operation === 'forgetBinding') {
      if (this.cloudConnection?.profile === profile && this.cloudConnection?.binding === binding) {
        this.cloudRevision++; this.opening = false; this.closeCloud(); this.home();
      }
      for (const address of Array.from(this.cloudSources.keys())) {
        const source = this.cloudSources.get(address)!;
        if (source.profile !== profile || source.binding !== binding) { continue; }
        this.cloudNotices.get(address)?.detach(); this.cloudNotices.delete(address); this.cloudSources.delete(address); CloudScope.remove(source.origin);
        this.homeSnapshots = this.homeSnapshots.filter(row => row.base !== address);
      }
      this.rebuildHome(); this.refreshCloudNotifications(); return;
    }
    this.cloudRevision++; this.opening = false; this.stopCloudNotifications();
    if (['logout', 'remove', 'login'].includes(operation)) {
      if (this.cloudConnection?.profile === profile) { this.closeCloud(); this.inWeb = false; this.updateForeground(); }
      this.homeSnapshots = [];
    }
    if (['logout', 'remove', 'login'].includes(operation)) {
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
    this.rebuildHome();
  }
  private async openCloud(profile: string, binding: string, name: string, thread: string = '', host: string = 'local', provider: string = '', retry: boolean = false): Promise<void> {
    if (!this.ready || this.opening) { return; }
    const revision = ++this.cloudRevision;
    const previous = this.cloudConnection;
    const resume = retry && previous?.profile === profile && previous?.binding === binding && this.controllerAttached &&
      GatewayUrl.sameOrigin(this.controller.getUrl(), previous.origin) ? this.controller.getUrl() : '';
    if (!retry && this.cloudConnection?.profile === profile && this.cloudConnection?.binding === binding && this.controllerAttached &&
      GatewayUrl.sameOrigin(this.controller.getUrl(), this.cloudConnection.origin)) {
      this.cloudPage = false; this.inWeb = true; this.updateForeground();
      if (!this.webReady) { this.refreshPage(); return; }
      const fragment = thread ? GatewayUrl.chat(this.cloudConnection.origin, thread, host).split('#')[1] : '';
      await this.controller.runJavaScript('location.hash=' + JSON.stringify(fragment)); this.chooseClient(provider); if (this.connectingByUser) { await this.rememberEntry(); } return;
    }
    this.opening = true;
    try {
      const value = await this.cloud.run({ 'op': 'open', 'profile': profile, 'binding': binding });
      if (revision !== this.cloudRevision) { return; }
      if (!this.appForeground) { this.closeCloud(); return; }
      const next = new CloudConnection(value, profile, binding, name);
      if (this.cloudConnection) { CloudScope.remove(this.cloudConnection.origin); }
      this.cloudConnection = next; CloudScope.add(next); await this.cloud.remember(next);
      if (revision !== this.cloudRevision || !this.appForeground) { return; }
      const script = WebScriptLoader.load(getContext(this) as common.UIAbilityContext, this.token, this.prefs.read('language') || 'zh', next.origin, true, next.name);
      DirectTransport.close(this.directBase); this.directBase = '';
      this.scripts = [{ script, scriptRules: ['*'] }]; this.activeOrigin = next.origin; this.channel.reset(next.origin); this.peers = []; this.cloudName = next.name;
      this.guard.navigate(next.origin); this.offline.detach(); this.notifications.detach(); this.cleanupStagedUploads();
      this.inWeb = true; this.cloudPage = false; this.updateForeground();
      const target = resume ? next.resume(resume) : next.target(thread, host, provider);
      this.navigationStarted(target);
      if (this.controllerAttached) { this.controller.loadUrl(target); } else { this.webUrl = target; }
      this.errorText = ''; this.alertsEnabled = this.activeNotifications()?.enabled() ?? false;
    } catch (error) { if (revision === this.cloudRevision) { this.toast((error as Error).message); } }
    finally { if (revision === this.cloudRevision) { this.opening = false; this.notificationTap(); } }
  }
  private async openNotification(requested: string = '', selected: ArchiveObject | null = null): Promise<void> {
    if (!this.ready || !this.appForeground || this.opening) { return; }
    let key = requested || NotificationRoute.take();
    const push = NotificationRoute.push;
    if (!key && !selected && push && !this.resolvingPush) {
      this.resolvingPush = true;
      try {
        for (const receiver of this.notificationSources().values()) {
          if (await PushIdentity.route(receiver.sourceKey()) !== push['route']) { continue; }
          if (NotificationRoute.push !== push) { return; }
          NotificationRoute.push = null;
          selected = await receiver.pushRoute(push['route'] as string, push['stream'] as string, push['sequence'] as number);
          if (selected) { key = selected['key'] as string; }
          break;
        }
      } finally { this.resolvingPush = false; }
    }
    if (!key) { return; }
    CloudDiagnostics.record('notification.tap', 'open');
    const revision = ++this.notificationRevision;
    const route = selected || this.notifications.route(key);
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
    this.getUIContext().getPromptAction().showToast({ message: this.L(message), duration: 2200 });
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

  private async connect(raw: string, thread: string = '', host: string = 'local', provider: string = ''): Promise<void> {
    if (!this.ready || this.opening || (this.webUrl && !this.controllerAttached)) { return; }
    this.opening = true;
    try {
      const entry = GatewayUrl.connection(raw);
      let origin = GatewayUrl.origin(entry.split('#')[0]);
      let target = thread ? GatewayUrl.chat(origin, thread, host) : provider ? origin + '/?client=' + provider : entry;
      const saved = this.channels.record(origin), live = this.channels.record(this.activeOrigin);
      if (!target.includes('#pair=') && saved && live && saved.deviceId === live.deviceId && this.channels.enabled(live).includes(this.activeOrigin) && this.webUrl) {
        this.inWeb = true; this.updateForeground(); this.channel.check('foreground');
        if (!this.webReady) { this.refreshPage(); return; }
        if (thread) { await this.controller.runJavaScript('location.hash=' + JSON.stringify(target.split('#')[1])); } this.chooseClient(provider); if (this.connectingByUser) { await this.rememberEntry(); } return;
      }
      if (!target.includes('#pair=')) {
        let selected: string;
        try { selected = await this.entryChannel(origin, target); }
        catch (error) {
          if (!this.appForeground) { return; }
          const record = this.channels.record(origin);
          if (!record || this.channels.enabled(record).includes(origin)) { throw error as Error; }
          this.managedRows = [...record.endpoints];
          this.animate(() => { this.managingChannels = origin; });
          this.toast((error as Error).message); return;
        }
        if (!selected || !this.appForeground || !this.opening) { return; }
        target = selected + target.slice(origin.length); origin = selected;
      }
      if (this.webUrl && (this.inWeb && origin !== this.activeOrigin || target.includes('#pair='))) {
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
      this.input = ''; this.addressOpen = false;
      if (this.webUrl && origin === this.activeOrigin && !target.includes('#pair=')) {
        this.inWeb = true; this.updateForeground();
        if (!this.webReady) { this.refreshPage(); return; }
        if (thread) { await this.controller.runJavaScript('location.hash=' + JSON.stringify(target.split('#')[1])); }
        this.chooseClient(provider); if (this.connectingByUser) { await this.rememberEntry(); } return;
      }
      const revision = ++this.cloudRevision;
      const page = DirectTransport.direct(origin) ? await DeviceBinding.open(origin, target) : '';
      if (!page && !target.includes('#pair=')) { await DeviceBinding.restore(origin, () => this.appForeground && revision === this.cloudRevision); }
      if (!this.appForeground || revision !== this.cloudRevision) { DirectTransport.close(page); return; }
      this.entryTried = false; this.closeCloud(); this.loadConnection(origin, target, page);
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
      await this.systemPush.reset();
      this.directRevision++; this.directNotices.get(origin)?.detach(); this.directNotices.delete(origin);
      if (origin === this.activeOrigin && !this.cloudConnection) { this.notifications.detach(); }
      this.rebuildHome(); this.pushReceived();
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
      if (result.originalValue) { this.connectingByUser = true; await this.connect(result.originalValue); }
    } catch { this.toast('扫码未完成，可手动输入地址'); }
    finally { this.scanning = false; }
  }

  private closeChannels(): void {
    this.animate(() => { this.managingChannels = ''; });
    this.channel.check('network'); this.channel.enroll(); this.showPendingUpdate();
    if (!this.inWeb && !this.settingsOpen && !this.managedComputer) { this.refreshHome(); }
  }
  private channelEnabled(address: string): boolean {
    const record = this.channels.record(this.managingChannels);
    return !!record && this.channels.enabled(record).includes(address);
  }
  private automaticChannels(): boolean {
    const record = this.channels.record(this.managingChannels);
    return !!record && this.channels.mode(record) !== 'manual';
  }
  onBackPress(): boolean {
    if (this.releaseNotice) { this.closeReleaseNotice(); return true; }
    if (this.renaming) { this.animate(() => { this.renaming = ''; }); return true; }
    if (this.addressOpen) { this.animate(() => { this.addressOpen = false; }); return true; }
    if (this.managingChannels) { this.closeChannels(); return true; }
    if (this.managedComputer) { this.animate(() => { this.managedComputer = null; }); return true; }
    if (this.updateOpen) { this.animate(() => { this.updateOpen = false; }); this.updater.cancel(); return true; }
    if (this.storageOpen) { this.animate(() => { this.storageOpen = false; }); return true; }
    if (this.cacheOpen) { this.animate(() => { this.cacheOpen = false; }); return true; }
    if (this.dshTarget) { this.animate(() => { this.dshTarget = ''; this.dshId = ''; }); this.refreshHome(); return true; }
    if (this.dshInputOpen) { this.animate(() => { this.dshInputOpen = false; this.dshInput = ''; }); return true; }
    if (this.menuOpen) { this.closeMenu(); return true; }
    if (this.sourcesOpen) { this.animate(() => { this.sourcesOpen = false; }); return true; }
    if (this.inboxOpen) { this.closeInbox(); return true; }
    if (this.cloudPage) { (getContext(this) as common.UIAbilityContext).eventHub.emit('bridge-cloud-back'); return true; }
    if (this.offlineAccount) { (getContext(this) as common.UIAbilityContext).eventHub.emit('bridge-offline-back'); return true; }
    if (this.recordsOpen) { this.animate(() => { this.recordsOpen = false; }); this.updateForeground(); return true; }
    if (this.settingsOpen) { this.closeSettings(); return true; }
    if (this.recoveryOpen) { this.animate(() => { this.recoveryOpen = false; }); return true; }
    if (this.opening || this.scanning) { return true; }
    if (this.inWeb) { this.backFromWeb(); return true; }
    return false;
  }

  private async records(): Promise<void> {
    if (!this.ready) { return; }
    this.offlineAccounts = await this.archive.serial(() => this.archive.available()) as ArchiveAccount[];
    this.animate(() => { this.recordsOpen = true; }); this.updateForeground();
  }
  private async browse(account: ArchiveAccount, accept: () => boolean = () => true): Promise<void> {
    if (['revoked', 'unknownRejected'].includes(account.status)) { this.toast('登录状态需要验证，请使用原账号重新连接'); return; }
    if (account.status !== 'valid' && !await DeviceAuthentication.verify()) { this.toast('身份验证未完成，请使用设备屏幕锁验证'); return; }
    const current = await this.archive.serial(() => this.archive.current(account, false)) as ArchiveAccount;
    if (accept()) { this.offlineAccount = current; this.updateForeground(); }
  }
  private async clearRecords(account: ArchiveAccount): Promise<void> {
    this.cacheInitial = account.id; this.animate(() => { this.cacheOpen = true; });
  }
  private async resumeOffline(session: string, anchor: ArchiveObject | null, accept: () => Promise<boolean>): Promise<boolean> {
    const account = this.offlineAccount, address = this.activeOrigin, generation = this.guard.generation;
    if (!account || account.status !== 'valid' || this.cloudConnection || this.recordsOpen || session.length > 4096) { return false; }
    const cookie = DeviceBinding.cookies(address), revision = this.channels.revision;
    const current = (): boolean => this.inWeb && this.appForeground && !this.cloudConnection && !this.recordsOpen &&
      this.offlineAccount === account && this.activeOrigin === address && generation === this.guard.generation &&
      revision === this.channels.revision && !!cookie && DeviceBinding.cookies(address) === cookie && this.addresses.includes(address);
    const record = this.channels.record(address);
    if (!current() || (record && !this.channels.enabled(record).includes(address))) { return false; }
    const http = new GatewayHttp(4000);
    const auth = await http.json(address, '/api/auth', cookie) as ArchiveObject, scope = auth['sessionSync'] as ArchiveObject;
    if (!current() || auth['authenticated'] !== true || scope?.['version'] !== 1 ||
      scope['gatewayId'] !== account.gateway || scope['identity'] !== account.identity) { return false; }
    let target = address + '/';
    if (session) {
      const route = GatewayUrl.offlineTarget(address, session);
      const proof = await http.json(address, route[1], cookie) as ArchiveObject;
      if (!current() || !Array.isArray(proof['index']) || proof['authenticated'] === false) { return false; }
      target = GatewayUrl.withAnchor(route[0], anchor);
    }
    const linked = await this.archive.serial(() => this.archive.forAddress(address)) as ArchiveAccount | null;
    if (!linked || linked.id !== account.id || linked.status !== 'valid' || linked.epoch !== account.epoch ||
      linked.identity !== account.identity || linked.gateway !== account.gateway || !current()) { return false; }
    const direct = DirectTransport.direct(address) ? await DeviceBinding.open(address, target) : '';
    let resume = false;
    try { resume = current() && await accept() && current(); }
    finally { if (!resume) { DirectTransport.close(direct); } }
    if (!resume) { return false; }
    this.entryTried = false;
    this.loadConnection(address, target, direct);
    this.offlineAccount = null; this.updateForeground();
    return true;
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

  @Builder
  homeCard(entry: HomeEntry) {
    Column({ space: 12 }) {
      Column({ space: 8 }) {
        Row({ space: 8 }) {
          Text(entry.name).fontSize(17).fontWeight(FontWeight.Medium).fontColor(this.c('text')).layoutWeight(1)
            .maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
          if (this.homeClients(entry).length) {
            Scroll() {
              Row({ space: 4 }) {
                ForEach(this.homeClients(entry), (client: HomeClient) => {
                  Stack({ alignContent: Alignment.TopEnd }) {
                    Image($rawfile('generated/ui/' + client.id + '.png')).width(24).height(24).margin(10).opacity(client.connected ? 1 : 0.5)
                    if (client.unread > 0) {
                      Text(client.unread > 99 ? '99+' : String(client.unread)).fontSize(10).fontColor(Color.White)
                        .backgroundColor('#CF3939').borderRadius(8).padding({ left: 4, right: 4 }).constraintSize({ minHeight: 14 })
                    }
                  }.width(44).height(44).onClick(() => { this.openHomeEntry(entry, client.id); }).accessibilityText(client.id + ' ' + this.L('未读通知') + ' ' + client.unread)
                }, (client: HomeClient) => JSON.stringify(client))
              }
            }.scrollable(ScrollDirection.Horizontal).scrollBar(BarState.Off).constraintSize({ maxWidth: '58%' })
          }
        }.width('100%')
        Row({ space: 8 }) {
          Circle().width(8).height(8).fill(this.homeStatus(entry) === '在线' ? (this.dark ? '#73CDA6' : '#23815B') : Color.Transparent)
            .stroke(this.homeStatus(entry) === '在线' ? (this.dark ? '#73CDA6' : '#23815B') : this.c('muted')).strokeWidth(1.5)
          Text(this.L(this.homeStatus(entry))).fontSize(13).fontColor(this.c('muted'))
          if (entry.device) { Text(this.L(HomeDirectory.paired(entry.device) ? '已配对' : '未配对')).fontSize(13).fontColor(this.c('muted')) }
          Text(entry.device ? entry.device.source : entry.address).layoutWeight(1).fontSize(13)
            .wordBreak(WordBreak.BREAK_ALL).fontColor(this.c('muted'))
        }.width('100%').alignItems(VerticalAlign.Center)
        ForEach(entry.alternatives || [], (address: string) => {
          Row({ space: 8 }) {
            Circle().width(8).height(8).fill(Color.Transparent).stroke(this.c('muted')).strokeWidth(1.5)
            Text(address).layoutWeight(1).fontSize(13).wordBreak(WordBreak.BREAK_ALL).fontColor(this.c('muted'))
          }.width('100%').alignItems(VerticalAlign.Center)
        }, (address: string) => address)
      }.width('100%').constraintSize({ minHeight: 72 }).onClick(() => { this.openHomeEntry(entry); })
        .accessibilityText(this.L('连接 ') + entry.name).enabled(!this.opening && !this.scanning)
      Row({ space: 8 }) {
        PhoneAction({ label: '重命名', available: !this.opening, action: () => {
          if (entry.id.startsWith('dsh:')) { this.computerName = entry.name; this.renaming = entry.id; }
          else if (entry.device) { this.openCloudPage(entry.device.profile, entry.device); }
          else { this.computerName = this.store.name(entry.address); this.animate(() => { this.renaming = entry.address; }); }
        } }).layoutWeight(1)
        PhoneAction({ label: '管理', available: !this.opening, action: () => {
          if (entry.id.startsWith('dsh:')) { const row = this.dshEntries.find(value => 'dsh:' + value.id === entry.id); if (row) { this.manageDsh(row).catch(() => {}); } }
          else if (entry.device) { this.openCloudPage(entry.device.profile); }
          else { this.animate(() => { this.managedComputer = entry; }); }
        } }).layoutWeight(1)
      }.width('100%')
    }.padding(16).borderRadius(16).backgroundColor(this.c('surface')).width('100%')
      .transition(TransitionEffect.OPACITY)
  }

  @Builder
  homePage() {
    Column() {
      Row({ space: 8 }) {
        Image($rawfile('generated/ui/' + (this.dark ? 'dark/' : 'light/') + 'brand.png')).width(30).height(30)
        Text('Codex Bridge').fontSize(18).fontWeight(FontWeight.Bold).fontColor(this.c('text')).layoutWeight(1)
        PhoneIconButton({ icon: 'bell', label: '通知', action: () => { this.openInbox(); } })
        PhoneIconButton({ icon: 'settings', label: '手机设置', action: () => { this.openSettings(); } })
      }.padding({ left: 20, right: 12, top: 8, bottom: 8 }).width('100%').backgroundColor(this.c('surface'))
      Scroll() {
        Column({ space: 16 }) {
          Column({ space: 12 }) {
            PhoneIcon({ name: 'computer', iconSize: 48 })
            Text(this.L('电脑上的工作，\n带在身边。')).fontSize(26).fontWeight(FontWeight.Bold).textAlign(TextAlign.Center).fontColor(this.c('text'))
            Text(this.L('继续聊天、查看结果，让电脑替你运行。')).fontSize(14).textAlign(TextAlign.Center).fontColor(this.c('muted'))
          }.width('100%').padding({ top: 8, bottom: 4 })
          Column({ space: 8 }) {
            PhoneAction({ label: '云服务', primary: true, available: this.ready && !this.opening, action: () => { this.openCloudPage(); } })
            PhoneAction({ label: '扫码连接电脑', primary: true, available: this.ready && !this.opening && !this.scanning, action: () => { this.scan(); } })
            Row({ space: 8 }) {
              PhoneAction({ label: '输入网关地址', compact: true, available: this.ready && !this.opening, action: () => { this.animate(() => { this.addressOpen = true; }); } }).layoutWeight(1)
              PhoneAction({ label: 'DSH Mobile', available: this.ready, compact: true, action: () => { this.animate(() => { this.dshInputOpen = true; }); } }).layoutWeight(1)
            }.width('100%')
          }.padding({ left: 20, right: 20, top: 16, bottom: 16 }).width('100%').backgroundColor(this.c('surface')).borderRadius(22)
          Row() {
            Text(this.L('我的电脑')).fontSize(19).fontWeight(FontWeight.Bold).fontColor(this.c('text')).layoutWeight(1)
            if (this.homeRefreshing) { LoadingProgress().width(22).height(22).color(this.c('muted')) }
            PhoneAction({ label: '刷新状态', compact: true, plain: true, available: !this.homeRefreshing, action: () => { this.refreshHome(); } }).width(96)
          }.width('100%')
          if (!this.homeEntries.length && !this.dshEntries.length) {
            Text(this.L('还没有连接的电脑')).fontSize(16).fontColor(this.c('muted')).padding(24)
              .width('100%').textAlign(TextAlign.Center).backgroundColor(this.c('surface')).borderRadius(16)
          }
          ForEach(this.homeEntries, (entry: HomeEntry) => { this.homeCard(entry) }, (entry: HomeEntry) => JSON.stringify(entry))
          if (this.errorText) { Text(this.L(this.errorText)).fontSize(14).fontColor(this.c('danger')).width('100%') }
        }.padding({ left: 20, right: 20, top: 16, bottom: 24 }).width('100%').constraintSize({ maxWidth: 680 })
      }.layoutWeight(1).width('100%').align(Alignment.Top).scrollBar(BarState.Auto)
    }.width('100%').height('100%').backgroundColor(this.c('page'))
      .visibility(this.inWeb ? Visibility.None : Visibility.Visible)
  }

  build() {
    Stack() {
      this.homePage()

      if (this.webUrl) {
        Column() {
          if (this.errorText) {
            PhoneRow({ label: this.errorText, icon: 'refresh', action: () => { this.showConnectionRecovery(this.errorText); } })
              .transition(TransitionEffect.OPACITY)
          }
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
            .onPageBegin(event => {
              this.bridge.reader.close();
              this.voiceLibrary.cancel();
              if (!event || !GatewayUrl.sameOrigin(event.url, this.guard.base)) { return; }
              this.webModal = 'closed';
              this.offline.detach(); this.notifications.detach(); this.alertsEnabled = false;
              if (!this.directBase) { this.activeOrigin = this.guard.base || this.activeOrigin; }
              this.channel.reset(this.activeOrigin);
              this.peers = []; this.peerHandlers.clear(); this.guard.navigate(this.guard.base || this.activeOrigin); this.cleanupStagedUploads();
              this.navigationBeginning(event.url);
            })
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
              return this.interceptNavigation(event.data.getRequestUrl(), event.data.isMainFrame());
            })
            .onPageEnd(event => { if (event) { this.navigationFinished(event.url); } })
            .onErrorReceive((event) => {
              if (event && event.request.isMainFrame()) {
                this.navigationError(event.request.getRequestUrl(), '暂时无法连接电脑');
              }
            })
            .onHttpErrorReceive(event => {
              if (event?.request.isMainFrame() && event.response.getResponseCode() >= 400) {
                const status = event.response.getResponseCode();
                this.navigationError(event.request.getRequestUrl(), '暂时无法连接电脑', status === 404 || status === 410 || (status >= 500 && status <= 599));
              }
            })
            .onSslErrorEventReceive((event) => {
              if (event) { event.handler.handleCancel(); }
              // This callback has no frame identity. Only the main-frame error
              // or its deadline may replace the page with recovery actions.
              if (!this.webReady) { this.errorText = 'HTTPS 证书校验失败'; }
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
              Text(this.download.name).fontColor(this.c('text')).maxLines(2).textOverflow({ overflow: TextOverflow.Ellipsis })
              if (this.download.phase === 'running') {
                Text(this.L('已下载') + ' ' + (this.download.bytes / 1048576).toFixed(1) + ' MB  ' +
                  (this.download.speed / 1024).toFixed(0) + ' KB/s').fontColor(this.c('muted')).fontSize(13)
                if (this.download.total > 0) { Progress({ value: this.download.bytes, total: this.download.total, type: ProgressType.Linear }) }
              } else if (this.download.phase !== 'complete') {
                Text(this.L(this.download.error || '已暂停') + '  ' + (this.download.bytes / 1048576).toFixed(1) + ' MB').fontSize(13).fontColor(this.c('muted'))
              }
              Row({ space: 6 }) {
                if (this.download.phase === 'complete') {
                  if (AttachmentDownload.previewType(this.download.name)) {
                    PhoneAction({ label: '预览', compact: true, action: () => {
                      this.downloads.preview(getContext(this) as common.UIAbilityContext).catch(() => { this.toast('无法预览，请保存后打开'); });
                    } }).layoutWeight(1)
                  }
                  PhoneAction({ label: '保存文件', compact: true, primary: true, action: () => {
                    this.downloads.save(getContext(this) as common.UIAbilityContext).catch(() => { this.toast('无法保存文件，请重试'); });
                  } }).layoutWeight(1)
                } else if (this.download.phase === 'running') {
                  PhoneAction({ label: '暂停', compact: true, action: () => { this.downloads.pause(); } }).layoutWeight(1)
                } else {
                  PhoneAction({ label: this.download.restart ? '重新下载' : '继续下载', compact: true, primary: true,
                    action: () => { this.downloads.resume(this.download.restart); } }).layoutWeight(1)
                }
                PhoneAction({ label: this.download.phase === 'running' ? '取消下载' : '关闭', compact: true, plain: true,
                  action: () => { this.downloads.cancel(); } }).layoutWeight(1)
              }.width('100%')
            }.padding(12).width('100%')
          }
        }.width('100%').height('100%')
          .visibility(this.inWeb ? Visibility.Visible : Visibility.None)
      }
      if (this.inWeb) {
        if (this.menuOpen) {
          // Dismissal consumes the tap; it must not activate the Web page underneath.
          Column() {}.width('100%').height('100%').backgroundColor(Color.Transparent)
            .id('phone-menu-dismiss').onClick(() => { this.closeMenu(); })
        }
        Column() {
          PhoneIconButton({ icon: 'more', label: '更多选项', available: this.webModal === 'closed', action: () => { this.toggleMenu(); } })
            .visibility(this.webModal === 'immersive' ? Visibility.Hidden : Visibility.Visible)
            .opacity(this.webModal === 'closed' ? 1 : 0.35)
            .hitTestBehavior(this.webModal === 'closed' ? HitTestMode.Default : HitTestMode.None)
            .accessibilityLevel(this.webModal === 'closed' ? 'auto' : 'no-hide-descendants')
          if (this.menuOpen) {
            Column() {
              PhoneRow({ label: '返回电脑列表', icon: 'computer', action: () => { this.closeMenu(); this.home(); } })
              PhoneDivider()
              PhoneRow({ label: '账号与接入', icon: 'user', action: () => { this.closeMenu(); if (this.guard.accepts(this.controller.getUrl(), this.controller.getUrl())) { this.controller.runJavaScript('if(typeof window.BridgeNavigation?.accounts==="function")window.BridgeNavigation.accounts();else document.getElementById("accounts-button")?.click()').catch(() => {}); } } })
              PhoneRow({ label: '通知收件箱', icon: 'bell', action: () => { this.openInbox(); } })
              PhoneDivider()
              PhoneRow({ label: '外观与显示', icon: 'appearance', action: () => { this.webAction('[data-open-appearance]'); } })
              PhoneRow({ label: '手机设置', icon: 'settings', action: () => { this.openSettings(); } })
              PhoneDivider()
              PhoneRow({ label: '刷新页面', icon: 'refresh', action: () => { this.refreshPage(); } })
              if (this.clientIconsAvailable) {
                PhoneRow({ label: this.clientIconsHidden ? '显示底部 APP 图标' : '隐藏底部 APP 图标', icon: this.clientIconsHidden ? 'eye' : 'eye-off', action: () => { this.toggleClientIcons(); } })
                  .transition(TransitionEffect.OPACITY)
              }
            }.width(260).borderRadius(16).clip(true).shadow({ radius: 16, color: '#22000000', offsetY: 4 })
              .margin({ right: 4 }).transition(TransitionEffect.OPACITY)
          }
        }.alignItems(HorizontalAlign.End).position({ top: 4, right: 8 })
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
      if (this.inWeb && this.recoveryOpen) {
        Column() {
          PhoneHeader({ title: '暂时无法连接电脑', close: () => { this.animate(() => { this.recoveryOpen = false; }); } })
          Scroll() {
            Column({ space: 12 }) {
              if (this.errorText && this.errorText !== '暂时无法连接电脑') {
                Text(this.L(this.errorText)).fontSize(15).fontColor(this.c('danger')).width('100%')
              }
              PhoneAction({ label: '重试', primary: true, available: !this.opening, action: () => { this.retryConnection().catch(() => { this.toast('暂时无法连接电脑'); }); } })
              if (!this.cloudConnection) {
                PhoneAction({ label: '使用密码登录', available: !this.opening, action: () => { this.passwordLogin(); } })
              }
              PhoneAction({ label: '离线聊天', action: () => { this.recoveryRecords().catch(() => { this.toast('无法读取离线缓存'); }); } })
              PhoneAction({ label: '管理这台电脑', action: () => { this.manageRecovery(); } })
              PhoneAction({ label: '返回电脑列表', plain: true, action: () => { this.home(); } })
            }.padding(24).width('100%').constraintSize({ maxWidth: 560 })
          }.layoutWeight(1).width('100%').align(Alignment.Center)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.settingsOpen) {
        Column() {
          PhoneHeader({ title: '设置', close: () => { this.closeSettings(); } })
          Scroll() {
            Column({ space: 16 }) {
              Column() {
                PhoneSection({ label: '通知' })
                Column() {
                  PhoneToggle({ label: '任务通知', checked: this.tasksEnabled, change: value => { this.setTaskNotifications(value); } })
                  PhoneDivider()
                  PhoneToggle({ label: '后台推送', detail: '退到后台后可短时接收任务通知，长时间接收需华为推送。', checked: this.pushEnabled, change: value => { this.changeSystemPush(value); } })
                  PhoneDivider()
                  PhoneRow({ label: '华为推送状态', icon: 'bell', value: this.pushStatus, action: () => {
                    this.systemPush.retry().then(() => { this.pushReceived(); }).catch(() => {});
                  } })
                  PhoneDivider()
                  PhoneToggle({ label: '更新提醒', checked: this.updateNoticesEnabled, change: value => {
                    if (value !== this.updateNoticesEnabled) { this.toggleUpdateNotices().catch(() => { this.toast('无法保存更新设置'); }); }
                  } })
                }.borderRadius(12).clip(true)
              }
              Column() {
                PhoneSection({ label: '系统权限' })
                Column() {
                  PhoneRow({ label: '通知权限', icon: 'bell', value: this.notificationAllowed ? '已允许' : '前往授权', action: () => {
                    notificationManager.openNotificationSettings(getContext(this) as common.UIAbilityContext).then(() => { this.refreshSources(); }).catch(() => { this.toast('无法打开系统通知设置'); });
                  } })
                  PhoneDivider()
                  PhoneRow({ label: '通知来源', icon: 'computer', action: () => { this.refreshSources(); this.animate(() => { this.sourcesOpen = true; }); } })
                  PhoneDivider()
                  PhoneRow({ label: '发送测试通知', value: '10 秒后提醒', action: () => { this.testNotification(); } })
                  PhoneDivider()
                  PhoneRow({ label: '通知收件箱', icon: 'history', action: () => { this.openInbox(); } })
                }.borderRadius(12).clip(true)
              }
              Column() {
                PhoneSection({ label: '应用' })
                Column() {
                PhoneRow({ label: '主题', icon: 'appearance', value: this.theme === 'system' ? '跟随系统' : this.theme === 'dark' ? '深色' : '浅色', action: () => {
                  this.getUIContext().getPromptAction().showDialog({ title: this.L('主题'), buttons: [
                    { text: this.L('跟随系统'), color: this.c('text') }, { text: this.L('浅色'), color: this.c('text') }, { text: this.L('深色'), color: this.c('text') }
                  ] }).then(result => { this.setTheme(['system', 'light', 'dark'][result.index]).catch(() => { this.toast('无法保存设置'); }); }).catch(() => {});
                } })
                PhoneRow({ label: '语言 / Language', value: this.language === 'en' ? 'English' : '简体中文', action: () => {
                  this.getUIContext().getPromptAction().showDialog({ title: '语言 / Language', buttons: [
                    { text: '简体中文', color: this.c('text') }, { text: 'English', color: this.c('text') }
                  ] }).then(result => { this.setLanguage(result.index === 1 ? 'en' : 'zh').catch(() => { this.toast('无法保存设置'); }); }).catch(() => {});
                } })
                  PhoneDivider()
                  PhoneRow({ label: '云服务', icon: 'cloud', action: () => { this.openCloudPage(); } })
                  PhoneDivider()
                  PhoneRow({ label: '保留的离线记录', icon: 'history', action: () => { this.records().catch(() => { this.toast('无法读取离线缓存'); }); } })
                  PhoneDivider()
                  PhoneRow({ label: '存储空间', action: () => { this.animate(() => { this.storageOpen = true; }); } })
                  PhoneDivider()
                  PhoneRow({ label: '清除离线缓存', action: () => { this.records().then(() => { this.recordsOpen = false; this.cacheInitial = 0; this.animate(() => { this.cacheOpen = true; }); }).catch(() => { this.toast('无法读取离线缓存'); }); } })
                  PhoneDivider()
                  PhoneRow({ label: '应用更新', icon: 'refresh', value: this.latestVersion || MobileIdentity.version(), action: () => {
                    const row = this.updateNotices.latest();
                    if (row) { this.showReleaseNotice(row); } else { this.checkUpdate(); }
                  } })
                }.borderRadius(12).clip(true)
              }
              if (this.inWeb && !this.cloudConnection && this.channelRows.length) {
                PhoneRow({ label: '管理连接信道', action: () => { this.managingChannels = this.activeOrigin; this.managedRows = this.channelRows; } })
              }
              if (CloudDiagnostics.enabled) {
                PhoneRow({ label: '复制云连接诊断', action: () => {
                  pasteboard.getSystemPasteboard().setDataSync(pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, this.cloud.diagnostics())); this.toast('云连接诊断已复制');
                } })
              }
            }.padding({ left: 20, right: 20, top: 12, bottom: 24 }).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.updateOpen) {
        Column() {
          PhoneHeader({ title: '应用更新', close: () => { this.animate(() => { this.updateOpen = false; }); this.updater.cancel(); } })
          Scroll() {
            Column({ space: 16 }) {
              Column({ space: 12 }) {
                Image($rawfile('generated/ui/' + (this.dark ? 'dark/' : 'light/') + 'brand.png')).width(64).height(64)
                Text('Codex Bridge').fontSize(18).fontWeight(FontWeight.Bold).fontColor(this.c('text'))
                Text(MobileIdentity.version()).fontSize(15).fontColor(this.c('muted'))
              }.width('100%').padding(24)
              if (this.updateState.message) { Text(this.updateState.message).fontColor(this.c('muted')).fontSize(14).width('100%') }
              PhoneAction({ label: '检查更新', primary: true, available: !['checking', 'opening'].includes(this.updateState.phase), action: () => {
                this.updater.check(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen);
              } })
              if (this.updateState.phase === 'available') { PhoneAction({ label: '前往更新', action: () => {
                this.updater.install(getContext(this) as common.UIAbilityContext, () => this.appForeground && this.updateOpen);
              } }) }
              if (this.updateNotices.latest()) { PhoneRow({ label: 'GitHub Releases ↗', action: () => { this.openReleasePage(); } }) }
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.releaseNotice) {
        Column() {
          Column({ space: 12 }) {
            Row({ space: 8 }) {
              Text(this.L('发现新版本 ') + this.releaseNotice.version).fontColor(this.c('text')).fontSize(20).fontWeight(FontWeight.Bold).layoutWeight(1)
              PhoneIconButton({ icon: 'close', label: '关闭', action: () => { this.closeReleaseNotice(); } })
            }.width('100%')
            Scroll() { Text(this.releaseNotice.notes).fontColor(this.c('text')).fontSize(15).width('100%') }.constraintSize({ maxHeight: '45%' })
            Row({ space: 4 }) {
              PhoneAction({ label: 'GitHub Releases ↗', compact: true, action: () => { this.openReleasePage(); } }).layoutWeight(2)
              PhoneAction({ label: '更新', compact: true, primary: true, action: () => {
                this.checkUpdate();
              } }).layoutWeight(1)
              PhoneAction({ label: '跳过', compact: true, action: () => {
                if (this.releaseNotice) { this.updateNotices.skip(this.releaseNotice).catch(() => {}); }
                this.closeReleaseNotice();
              } }).layoutWeight(1)
            }.width('100%')
          }.padding(16).width('92%').constraintSize({ maxWidth: 560 }).borderRadius(20).backgroundColor(this.c('surface'))
        }.width('100%').height('100%').justifyContent(FlexAlign.Center).backgroundColor('#66000000').transition(TransitionEffect.OPACITY)
      }
      if (this.recordsOpen) {
        Column() {
          PhoneHeader({ title: '保留的离线记录', close: () => { this.animate(() => { this.recordsOpen = false; }); this.updateForeground(); } })
          Scroll() {
            Column({ space: 12 }) {
              if (!this.offlineAccounts.length) { Text(this.L('暂无保留的离线记录')).fontSize(16).fontColor(this.c('muted')).padding(32) }
              ForEach(this.offlineAccounts, (account: ArchiveAccount) => {
                Column({ space: 8 }) {
                  PhoneRow({ label: account.name, detail: account.summary(this.language), icon: 'history', action: () => { this.browse(account).catch(() => { this.toast('无法读取离线缓存'); }); } })
                  PhoneAction({ label: '清除离线缓存', compact: true, danger: true, action: () => { this.clearRecords(account).catch(() => { this.toast('无法清除离线缓存'); }); } })
                }.padding(12).backgroundColor(this.c('surface')).borderRadius(16).width('100%')
              }, (account: ArchiveAccount) => String(account.id))
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.inboxOpen) {
        Column() {
          PhoneHeader({ title: '通知', close: () => { this.closeInbox(); } })
          Scroll() {
            Column({ space: 12 }) {
              if (!this.inboxSource) {
                ForEach(this.sourceRows, (source: ArchiveObject) => {
                  PhoneRow({ label: source['name'] as string, icon: 'computer', value: this.cloud.route(source['key'] as string) ? this.L('云服务') : '',
                    action: () => { this.readInbox(source['key'] as string); } })
                }, (source: ArchiveObject) => source['key'] as string)
                if (!this.sourceRows.length) { Text(this.L('请先连接并登录电脑')).fontSize(15).fontColor(this.c('muted')).padding(24) }
              } else {
                Row({ space: 8 }) {
                  PhoneAction({ label: '选择电脑', compact: true, plain: true, action: () => { this.chooseInboxSource(); } }).layoutWeight(1)
                  PhoneAction({ label: '刷新', compact: true, plain: true, available: !this.inboxLoading, action: () => { this.readInbox(this.inboxSource, true); } }).layoutWeight(1)
                }.width('100%')
                if (this.inboxLoading) { LoadingProgress().width(32).height(32).color(this.c('muted')) }
                if (this.inboxError) { Text(this.L(this.inboxError)).fontSize(14).fontColor(this.c('danger')).width('100%') }
                if (!this.inboxLoading && !this.inboxError && !this.inboxRows.length) { Text(this.L('暂无通知')).fontSize(16).fontColor(this.c('muted')).padding(32) }
                if (this.inboxRows.length) { PhoneAction({ label: '清空通知', compact: true, danger: true, action: () => { this.clearInbox(); } }) }
              }
              ForEach(this.inboxRows, (row: ArchiveObject) => {
                Column({ space: 8 }) {
                  Text(String(row['title'] || '任务提醒')).fontSize(16).fontWeight(FontWeight.Medium).fontColor(this.c('text')).width('100%')
                  if (row['body']) { Text(String(row['body'])).fontSize(14).fontColor(this.c('muted')).width('100%').maxLines(4).textOverflow({ overflow: TextOverflow.Ellipsis }) }
                  if (row['time']) { Text(new Date(row['time'] as number).toLocaleString()).fontSize(12).fontColor(this.c('muted')).width('100%') }
                }.padding(16).borderRadius(16).backgroundColor(this.c('surface')).width('100%').onClick(() => {
                  this.inboxOpen = false; this.settingsOpen = false; this.openNotification(row['key'] as string, row).catch(() => { this.toast('无法打开通知对应的聊天'); });
                })
              }, (row: ArchiveObject) => row['key'] as string)
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.cloudPage) {
        CloudPage({ cloud: this.cloud, selected: this.cloudSelection, initialRename: this.cloudRename, onClose: () => { this.animate(() => { this.cloudPage = false; }); this.refreshHome(); this.showPendingUpdate(); },
          onOpen: (device: CloudDevice) => { this.connectingByUser = true; this.openCloud(device.profile, device.binding_id, device.name || device.gateway.name); },
          onChanged: (profile: string, operation: string, binding?: string) => { this.cloudChanged(profile, operation, binding || ''); } })
      }
      if (this.offlineAccount) {
        OfflinePage({ archive: this.archive, account: this.offlineAccount, historyOnly: this.recordsOpen, transfers: this.transfer, prefs: this.prefs,
          resumeOnline: !this.recordsOpen && !this.cloudConnection && this.offlineAccount.status === 'valid',
          onResumeOnline: (session: string, anchor: ArchiveObject | null, accept: () => Promise<boolean>) => this.resumeOffline(session, anchor, accept),
          onClose: () => {
            this.offlineAccount = null; this.recordsOpen = false; this.home();
          },
          onReconnect: () => { this.reconnectOffline().catch(() => { this.toast('无法重新连接电脑'); }); }
        })
      }
      if (this.managedComputer) {
        Column() {
          PhoneHeader({ title: this.managedComputer.name, close: () => { this.animate(() => { this.managedComputer = null; }); } })
          Scroll() {
            Column({ space: 16 }) {
              PhoneRow({ label: '连接', icon: 'computer', value: this.homeStatus(this.managedComputer), action: () => {
                const entry = this.managedComputer; this.managedComputer = null; if (entry) { this.openHomeEntry(entry); }
              } })
              if (this.channels.record(this.managedComputer.address)) {
                PhoneRow({ label: '管理连接信道', action: () => {
                  this.managingChannels = this.managedComputer!.address; this.managedRows = this.channels.record(this.managingChannels)?.endpoints || [];
                } })
              }
              PhoneRow({ label: '保存的离线记录', icon: 'history', action: () => { this.managedComputer = null; this.records(); } })
              PhoneRow({ label: '移除这台电脑', danger: true, action: () => {
                const entry = this.managedComputer; if (!entry) { return; }
                this.getUIContext().getPromptAction().showDialog({ title: this.L('移除这台电脑？'), message: entry.name,
                  buttons: [{ text: this.L('取消'), color: this.c('muted') }, { text: this.L('移除'), color: this.c('danger') }]
                }).then(result => { if (result.index === 1) { this.remove(entry.address); this.managedComputer = null; } }).catch(() => {});
              } })
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.managingChannels) {
        Column() {
          PhoneHeader({ title: '管理连接信道', close: () => { this.closeChannels(); } })
          Scroll() {
            Column({ space: 12 }) {
              PhoneToggle({ label: '自动切换信道', checked: this.automaticChannels(), change: value => {
                const d = this.channels.record(this.managingChannels); if (d) { this.channels.setMode(d, value ? 'auto' : 'manual'); }
              } })
              ForEach(this.managedRows, (address: string) => {
                PhoneToggle({ label: address, checked: this.channelEnabled(address), change: value => {
                  const d = this.channels.record(this.managingChannels); if (d && value !== this.channels.enabled(d).includes(address)) {
                    this.channel.stop(); this.channels.toggle(d, address); this.managedRows = [...d.endpoints];
                  }
                } })
              })
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.storageOpen) {
        StoragePage({ onClose: () => { this.animate(() => { this.storageOpen = false; }); } })
      }
      if (this.cacheOpen) {
        CachePage({ archive: this.archive, accounts: this.offlineAccounts, initial: this.cacheInitial,
          onClose: () => { this.animate(() => { this.cacheOpen = false; }); }, onCleared: () => { this.offline.publish(); this.toast('清理完成'); } })
      }
      if (this.sourcesOpen) {
        Column() {
          PhoneHeader({ title: '通知来源', close: () => { this.animate(() => { this.sourcesOpen = false; }); } })
          Scroll() {
            Column({ space: 1 }) {
              if (!this.sourceRows.length) { Text(this.L('尚未保存电脑连接')).fontColor(this.c('muted')).padding(24) }
              ForEach(this.sourceRows, (row: ArchiveObject) => {
                PhoneToggle({ label: row['name'] as string, detail: this.sourceDetail(row),
                  checked: row['enabled'] === true, change: value => {
                  this.notifications.enableSource(value, row['settingKey'] as string).then(async () => { if (!value) { await this.systemPush.reset(); } this.pushReceived(); this.refreshSources(); }).catch(() => { this.toast('无法保存设置'); });
                } })
              }, (row: ArchiveObject) => JSON.stringify(row))
              PhoneAction({ label: '刷新', plain: true, action: () => {
                this.recoverNotifications(); this.refreshDirectNotifications(); this.refreshCloudNotifications();
              } })
            }.width('100%').padding(20)
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.dshInputOpen) {
        Column() {
          PhoneHeader({ title: 'DSH Mobile', close: () => { this.animate(() => { this.dshInputOpen = false; this.dshInput = ''; }); } })
          Column({ space: 16 }) {
            PhoneField({ label: 'DSH Mobile 地址', value: this.dshInput, placeholder: 'https://…', change: value => { this.dshInput = value; } })
            PhoneAction({ label: '连接', primary: true, available: !!this.dshInput.trim(), action: () => {
              this.dsh.save(this.dshInput).then(entry => { this.rebuildHome(); this.openDsh(entry); }).catch((error: Error) => { this.toast(error.message); });
            } })
          }.padding(20).width('100%')
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
      if (this.dshTarget) {
        DshPage({ target: this.dshTarget, onClose: () => { this.animate(() => { this.dshTarget = ''; this.dshId = ''; }); this.refreshHome(); },
          onConnected: () => { this.dsh.connected(this.dshId).then(() => { this.rebuildHome(); }).catch(() => {}); } })
      }
      if (this.addressOpen || this.renaming) {
        Column() {
          PhoneHeader({ title: this.renaming ? '重命名电脑' : '输入网关地址', close: () => { this.animate(() => { this.addressOpen = false; this.renaming = ''; }); } })
          Scroll() {
            Column({ space: 20 }) {
              PhoneField({ label: this.renaming ? '电脑名称' : '网关地址', value: this.renaming ? this.computerName : this.input,
                placeholder: this.renaming ? '' : 'https://…', available: !this.opening, change: value => {
                  if (this.renaming) { this.computerName = value; } else { this.input = value; }
                } })
              PhoneAction({ label: this.renaming ? '保存' : this.opening ? '正在连接…' : '连接', primary: true, available: !this.opening && (!!this.renaming || !!this.input.trim()), action: () => {
                if (this.renaming) {
                  (this.renaming.startsWith('dsh:') ? this.dsh.rename(this.renaming.slice(4), this.computerName) : this.store.rename(this.renaming, this.computerName)).then(() => { this.renaming = ''; this.rebuildHome(); }).catch(() => { this.toast('未能保存电脑名称'); });
                } else { this.stopHome(); this.connectingByUser = true; this.connect(this.input); }
              } })
            }.padding(20).width('100%').constraintSize({ maxWidth: 680 })
          }.layoutWeight(1).width('100%').align(Alignment.Top)
        }.width('100%').height('100%').backgroundColor(this.c('page')).transition(TransitionEffect.OPACITY)
      }
    }.width('100%').height('100%').backgroundColor(this.c('page'))
  }
}
