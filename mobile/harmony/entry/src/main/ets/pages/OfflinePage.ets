import { webview } from '@kit.ArkWeb';
import { common } from '@kit.AbilityKit';
import { util } from '@kit.ArkTS';
import { OfflineArchive, ArchiveAccount, ArchiveObject } from '../services/OfflineArchive';
import { OfflineShell } from '../services/OfflineShell';
import { HistoryTransfer } from '../services/HistoryTransfer';
import { DocumentGuard } from '../services/DocumentGuard';
import { NativeBridge } from '../services/NativeBridge';
import { VoiceLibrary } from '../services/VoiceLibrary';
import { NativePreferences } from '../services/NativePreferences';
import { WebScriptLoader } from '../services/WebScriptLoader';
import { WebNavigation } from '../services/WebNavigation';
import { MobileIdentity } from '../services/MobileIdentity';
import { SystemBars } from '../services/SystemBars';
import { PhoneStyle, PhoneIconButton } from '../components/PhoneUi';

@Component
export struct OfflinePage {
  @StorageLink('phoneDark') dark: boolean = false;
  @StorageLink('phoneLanguage') language: string = 'zh';
  archive: OfflineArchive | null = null;
  transfers: HistoryTransfer | null = null;
  prefs: NativePreferences = new NativePreferences();
  account: ArchiveAccount = new ArchiveAccount();
  historyOnly: boolean = false;
  onClose: () => void = () => {};
  onReconnect: () => void = () => {};
  resumeOnline: boolean = false;
  onResumeOnline: (session: string, anchor: ArchiveObject | null, accept: () => Promise<boolean>) => Promise<boolean> = async () => false;
  @State error: string = '';
  @State scripts: ScriptItem[] = [];
  private controller: webview.WebviewController = new webview.WebviewController();
  private shell: OfflineShell | null = null;
  private token: string = util.generateRandomUUID();
  private generation: number = 0;
  private foreground: boolean = true;
  private guard: DocumentGuard = new DocumentGuard();
  private bridge: NativeBridge | null = null;
  private backing: boolean = false;
  private systemBack = (): void => { this.back(); };
  private readingSession: string = '';
  private lifecycle = (foreground: boolean): void => {
    this.foreground = foreground;
    this.guard.foreground = foreground;
    if (!foreground) { this.bridge?.reader.close(); }
  };
  private async back(): Promise<void> {
    if (!this.foreground || this.backing) { return; }
    const generation = this.generation, current = (): boolean => this.foreground && generation === this.generation;
    this.backing = true;
    try { if (await this.controller.runJavaScript(WebNavigation.back(true)) === 'false' && current()) { this.onClose(); } }
    catch { if (current()) { this.onClose(); } }
    finally { this.backing = false; }
  }

  aboutToAppear(): void {
    const context = getContext(this) as common.UIAbilityContext;
    context.eventHub.on('bridge-foreground', this.lifecycle);
    context.eventHub.on('bridge-offline-back', this.systemBack);
    try {
      this.shell = new OfflineShell(context);
      this.guard.navigate(OfflineShell.ORIGIN);
      this.bridge = new NativeBridge(this.controller, this.guard, this.prefs, this.token);
      this.bridge.reader.context = context;
      this.bridge.systemBars = (top, _bottom, current) => { SystemBars.apply(context, top, current).catch(() => {}); };
      const script = '(function(){if(window!==window.top||location.origin!==' + JSON.stringify(OfflineShell.ORIGIN) + ')return;' +
        'window.OfflineChatHost=Object.freeze({postMessage:value=>window.prompt(' + JSON.stringify('codexbridge-reader:' + this.token) + ',value)});})();';
      // The offline reader has its own transport. Injecting mobile-offline here
      // would incorrectly suspend that transport while no gateway is connected.
      this.scripts = [{ script: WebScriptLoader.load(context, this.token, this.prefs.read('language') || 'zh', OfflineShell.ORIGIN, false, this.account.name) + script, scriptRules: ['*'] }];
    } catch { this.error = '无法读取离线资源，请重新编译安装包'; }
  }
  aboutToDisappear(): void {
    this.generation++; this.foreground = false; this.guard.foreground = false;
    this.bridge?.reader.close();
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-foreground', this.lifecycle);
    (getContext(this) as common.UIAbilityContext).eventHub.off('bridge-offline-back', this.systemBack);
  }
  private async read(value: string, generation: number): Promise<void> {
    const event = JSON.parse(value) as ArchiveObject, id = event['id'] as string;
    const archive = this.archive;
    if (!archive || !/^[0-9]{1,16}$/.test(id)) { return; }
    try {
      let result: Object | null;
      const action = event['action'] as string;
      if (action === 'close') { this.onClose(); return; }
      if (this.historyOnly && (action === 'reconnect' || OfflineArchive.composerAction(action))) { throw new Error('只读'); }
      if (action === 'reconnect') {
        if (!this.resumeOnline) { this.onReconnect(); return; }
        const accept = async (): Promise<boolean> => {
          if (generation !== this.generation || !this.foreground || !OfflineShell.contains(this.controller.getUrl())) { return false; }
          const allowed = await this.controller.runJavaScript('window.OfflineChatReader?.resumeAllowed(' + JSON.stringify(id) + ')');
          return generation === this.generation && this.foreground && allowed === 'true';
        };
        if (!await this.onResumeOnline(event['sessionId'] as string || '', event['anchor'] as ArchiveObject, accept)) {
          throw new Error('无法重新连接电脑');
        }
        return;
      }
      if (action === 'attachmentOpen' && this.transfers) {
        if (!this.guard.consumeTouch()) { throw new Error('请点击附件后重试'); }
        result = await this.transfers.exportAttachment(getContext(this) as common.UIAbilityContext, this.account, event,
          () => generation === this.generation && this.foreground);
      } else {
        result = await archive.serial(async () => {
          if (generation !== this.generation || !this.foreground) { throw new Error('离线页面已关闭'); }
          const account = await archive.current(this.account, false);
          if (OfflineArchive.composerAction(action)) { return archive.composer(account, action, event); }
          const session = event['sessionId'] as string;
          if (action === 'reading' && session && session === this.readingSession) {
            const command = event['command'] as ArchiveObject;
            if (command['op'] === 'library') {
              return JSON.parse(await VoiceLibrary.status(getContext(this) as common.UIAbilityContext,
                command['system'] === true)) as ArchiveObject;
            }
            const valid = (): boolean => generation === this.generation && this.foreground &&
              session === this.readingSession && OfflineShell.contains(this.controller.getUrl());
            const ok = valid() && this.bridge?.reader.command(JSON.stringify(command),valid,(key: string, status: string, position: number, duration: number) => {
              if (valid()) {
                this.controller.runJavaScript('window.BridgeOfflineReading?.receive(' + JSON.stringify(key) + ',' +
                  JSON.stringify(status) + ',' + String(position) + ',' + String(duration) + ')').catch(() => {});
              }
            });
            return { 'status': ok ? 'queued' : 'error' } as ArchiveObject;
          }
          if (action === 'list') {
            this.bridge?.reader.close();
            this.readingSession = '';
            const listing = await archive.list(account);
            const saved = await archive.db.rows('SELECT content FROM appearance WHERE account=?', [account.id]);
            const raw = this.prefs.read('appearance') || (saved.length ? saved[0][0] as string : '');
            if (raw) {
              try { listing['appearance'] = JSON.parse(raw) as Object; } catch (_) { /* Optional appearance. */ }
            }
            if (saved.length) {
              try { listing['reading'] = (JSON.parse(saved[0][0] as string) as ArchiveObject)['reader']; } catch (_) {}
            }
            listing['historyOnly'] = this.historyOnly;
            listing['resumeOnline'] = this.resumeOnline && !this.historyOnly && account.status === 'valid';
            if (this.historyOnly) { listing['composerWritable'] = false; }
            listing['lang'] = this.prefs.read('language') || 'zh';
            listing['nativeTheme'] = { 'theme': this.prefs.read('theme') || 'system' } as ArchiveObject; return listing;
          }
          if (action === 'session') {
            const page = await archive.page(account, session, event);
            if (page && session !== this.readingSession) { this.bridge?.reader.close(); this.readingSession = session; }
            return page;
          }
          if (action === 'attachment' && this.transfers) { return this.transfers.attachment(account, event); }
          throw new Error('此附件未保存到本机，请联网上看。');
        });
      }
      if (generation === this.generation && this.foreground && this.controller.getUrl().startsWith(OfflineShell.ORIGIN + '/')) {
        await this.controller.runJavaScript('window.OfflineChatReader?.receive(' + JSON.stringify(id) + ',' + JSON.stringify(result) + ')');
      }
    } catch {
      if (generation === this.generation && this.foreground) {
        await this.controller.runJavaScript('window.OfflineChatReader?.receive(' + JSON.stringify(id) + ',{"error":"无法读取离线缓存"})');
      }
    }
  }
  private appearance(): void {
    this.controller.runJavaScript('document.querySelector("[data-open-appearance]")?.click()').catch(() => {});
  }
  build() {
    Column() {
      if (!this.historyOnly) {
        Row({ space: 8 }) {
          PhoneIconButton({ action: () => { this.back(); } })
          Text(PhoneStyle.text(this.account.status === 'valid' ? '离线' : '离线（只读）', this.language)).layoutWeight(1).fontSize(16).fontColor(PhoneStyle.color('text', this.dark))
          PhoneIconButton({ icon: 'appearance', label: '显示设置', action: () => { this.appearance(); } })
          PhoneIconButton({ icon: 'refresh', label: '重新连接', action: () => {
            if (!this.resumeOnline || !this.shell) { this.onReconnect(); return; }
            this.controller.runJavaScript('window.OfflineChatReader?.reconnect()').catch(() => {});
          } })
        }.padding(8).width('100%').backgroundColor(PhoneStyle.color('surface', this.dark))
      }
      if (!this.shell && this.historyOnly) {
        Blank()
        Button(this.language === 'en' ? 'Exit offline history' : '退出离线记录浏览').onClick(this.onClose)
      }
      if (this.error) { Text(PhoneStyle.text(this.error, this.language)).padding(16).fontColor(PhoneStyle.color('danger', this.dark)) }
      if (this.shell) {
        Web({ src: OfflineShell.ORIGIN + '/offline-reader.html', controller: this.controller })
          .width('100%').layoutWeight(1).javaScriptAccess(true).domStorageAccess(true).fileAccess(false).mixedMode(MixedMode.None)
          .runJavaScriptOnDocumentStart(this.scripts)
          .onControllerAttached(() => { this.controller.setCustomUserAgent(this.controller.getUserAgent() + ' ' + MobileIdentity.userAgent()); })
          .onTouch(event => { if (event.type === TouchType.Up) { this.guard.touch(); } })
          .onLoadIntercept(event => !event || !OfflineShell.contains(event.data.getRequestUrl()))
          .onInterceptRequest(event => {
            if (this.shell) { return this.shell.response(event?.request.getRequestUrl() || '', event?.request.getRequestMethod() || ''); }
            const response = new WebResourceResponse();
            response.setResponseCode(403); response.setReasonMessage('Forbidden'); response.setResponseData('');
            return response;
          })
          .onPageBegin(() => { this.generation++; this.guard.navigate(OfflineShell.ORIGIN); })
          .onPrompt(event => {
            if (!event) { return false; }
            try {
              if (event.message === 'codexbridge-reader:' + this.token) {
                if (event.value.length > 2000000 || !this.guard.accepts(event.url, this.controller.getUrl())) { event.result.handleCancel(); return true; }
                event.result.handlePromptConfirm('queued'); this.read(event.value, this.generation).catch(() => {});
              } else {
                const result = this.bridge?.prompt(event.url, event.message, event.value);
                if (result === null || result === undefined) { event.result.handleCancel(); } else { event.result.handlePromptConfirm(result); }
              }
            } catch { event.result.handleCancel(); }
            return true;
          })
          .onShowFileSelector(event => { event?.result.handleFileList([]); return true; })
          .onSslErrorEventReceive(event => { event?.handler.handleCancel(); })
      }
    }.width('100%').height('100%').backgroundColor(PhoneStyle.color('page', this.dark))
  }
}
