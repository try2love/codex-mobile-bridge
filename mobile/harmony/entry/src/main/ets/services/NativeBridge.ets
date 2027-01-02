import { webview } from '@kit.ArkWeb';
import { pasteboard } from '@kit.BasicServicesKit';
import { util } from '@kit.ArkTS';
import { DocumentGuard } from './DocumentGuard';
import { GatewayUrl } from './GatewayUrl';
import { NativePreferences } from './NativePreferences';
import { GatewayHttp } from './GatewayHttp';
import { DeviceBinding } from './DeviceBinding';
import { ArchiveObject } from './OfflineArchive';
import { SystemReader } from './SystemReader';

interface DisplayRequest {
  id: string;
  op: string;
  key: string;
  value?: Object;
}

const MAX_BLOB_SAVE_BYTES = 18 * 1024 * 1024;
const MAX_BLOB_PAYLOAD_CHARS = 26 * 1024 * 1024;

export class NativeBridge {
  private controller: webview.WebviewController;
  readonly reader: SystemReader = new SystemReader();
  voice?: (value: string, valid: () => boolean) => boolean;
  private guard: DocumentGuard;
  private prefs: NativePreferences;
  private token: string;
  private displayBinding: string = '';
  private displayIdentity: Promise<string> | null = null;
  channels: ((value: string) => string | null) | undefined = undefined;
  offline: ((value: string) => string | null) | undefined = undefined;
  route: (() => string) | undefined = undefined;
  systemBars: ((top: string, bottom: string, current: () => boolean) => void) | undefined = undefined;
  saveFile: ((name: string, bytes: Uint8Array, current: () => boolean) => void) | undefined = undefined;
  download: ((target: string) => boolean) | undefined = undefined;
  appearanceChanged: (() => void) | undefined = undefined;
  modalChanged: ((state: string) => void) | undefined = undefined;
  constructor(controller: webview.WebviewController, guard: DocumentGuard, prefs: NativePreferences, token: string) {
    this.controller = controller; this.guard = guard; this.prefs = prefs; this.token = token;
  }

  private static sanitizeFilename(raw: Object | undefined): string {
    const rawName = typeof raw === 'string' ? raw : 'download';
    let name = rawName.replace(/\\/g, '/').split('/').pop() || 'download';
    name = name.replace(/[\u0000-\u001f\u007f]/g, '_').trim();
    return !name || name === '.' || name === '..' ? 'download' : name.slice(0, 180);
  }

  prompt(url: string, message: string, value: string): string | null {
    if (!this.guard.accepts(url, this.controller.getUrl()) || !message.endsWith(':' + this.token)) { return null; }
    const action = message.slice(0, message.length - this.token.length - 1);
    if (action === 'codexbridge-read-aloud' || action === 'codexbridge-voice') {
      const generation = this.guard.generation;
      const valid = (): boolean => this.guard.accepts(url, this.controller.getUrl(), generation) &&
        GatewayUrl.apiPath(url, this.guard.base) === '/' && GatewayUrl.apiPath(this.controller.getUrl(), this.guard.base) === '/';
      if (!valid()) { return null; }
      if (action === 'codexbridge-voice') { return this.voice?.(value, valid) ? 'queued' : null; }
      return this.reader.command(value, valid, (id: string, status: string, position: number, duration: number) => {
        if (valid()) {
          this.controller.runJavaScript('window.BridgeDeviceReading?.receive(' + JSON.stringify(this.token) + ',' +
            JSON.stringify(id) + ',' + JSON.stringify(status) + ',' + String(position) + ',' + String(duration) + ')').catch(() => {});
        }
      }) ? 'queued' : null;
    }
    if (action === 'codexbridge-download') {
      const base = this.guard.base;
      if (!this.download || value.length > 16384 || !value.startsWith(base + '/api/') ||
        GatewayUrl.apiPath(url, base) !== '/' || GatewayUrl.apiPath(this.controller.getUrl(), base) !== '/' ||
        !this.guard.consumeTouch()) { return null; }
      return this.download(value) ? 'queued' : null;
    }
    if (action === 'codexbridge-offline') { return this.offline ? this.offline(value) : null; }
    if (action === 'codexbridge-system-bars' && value.length <= 128 && this.systemBars) {
      const colors = JSON.parse(value) as Record<string, string>;
      if (!/^#[a-f0-9]{6}$/i.test(colors['top']) || !/^#[a-f0-9]{6}$/i.test(colors['bottom'])) { return null; }
      const generation = this.guard.generation;
      this.systemBars(colors['top'], colors['bottom'], () => this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation));
      return 'saved';
    }
    if (action === 'codexbridge-copy') {
      if (value.length > 262144 || !this.guard.consumeTouch()) { return null; }
      pasteboard.getSystemPasteboard().setDataSync(pasteboard.createData(pasteboard.MIMETYPE_TEXT_PLAIN, value));
      return 'copied';
    }
    if (action === 'codexbridge-save-file') {
      if (!this.saveFile || value.length > MAX_BLOB_PAYLOAD_CHARS || !this.guard.consumeTouch()) { return null; }
      try {
        const parsed = JSON.parse(value) as Record<string, Object>;
        if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) { return null; }
        const dataBase64 = parsed['dataBase64'];
        if (typeof dataBase64 !== 'string') { return null; }
        const bytes = dataBase64.length > 0 ? new util.Base64Helper().decodeSync(dataBase64) : new Uint8Array(0);
        if (bytes.byteLength > MAX_BLOB_SAVE_BYTES) { return null; }
        const safeName = NativeBridge.sanitizeFilename(parsed['name']);
        const generation = this.guard.generation;
        this.saveFile(safeName, bytes, () => this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation));
        return 'saving';
      } catch {
        return null;
      }
    }
    if (action === 'codexbridge-theme' && ['system', 'light', 'dark'].includes(value)) {
      this.prefs.save('theme', value).then(() => { this.appearanceChanged?.(); }).catch(() => {}); return 'saved';
    }
    if (action === 'codexbridge-language' && value === '') { return this.prefs.read('language') || 'zh'; }
    if (action === 'codexbridge-language' && ['zh', 'en'].includes(value)) {
      this.prefs.save('language', value).then(() => { this.appearanceChanged?.(); }).catch(() => {}); return 'saved';
    }
    if (action === 'codexbridge-display' && value.length <= 65536) {
      const command = JSON.parse(value) as DisplayRequest;
      if (!/^[0-9]{1,16}$/.test(command.id) || !['read', 'write'].includes(command.op) ||
        !NativePreferences.displayKey(command.key)) { return null; }
      const generation = this.guard.generation;
      this.display(command, generation).catch(() => {}); return 'queued';
    }
    if (action === 'codexbridge-channel-failure') { return this.channels ? this.channels('failure') : null; }
    if (action === 'codexbridge-channels') { return this.channels ? this.channels(value) : '{}'; }
    if (action === 'codexbridge-uu') { return '{}'; }
    if (action === 'codexbridge-modal' && ['open', 'closed', 'immersive'].includes(value)) {
      this.modalChanged?.(value); return 'saved';
    }
    return null;
  }

  private async display(command: DisplayRequest, generation: number): Promise<void> {
    const base = this.route ? this.route() : this.guard.base, cookie = DeviceBinding.cookies(base);
    const current = (): boolean => this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation) && DeviceBinding.cookies(base) === cookie;
    let value: Object | null = null, ok = true;
    try {
      if (!cookie || !current()) { return; }
      const binding = JSON.stringify([generation, base, cookie]);
      if (this.displayBinding !== binding || !this.displayIdentity) {
        this.displayBinding = binding;
        this.displayIdentity = new GatewayHttp(5000).json(base, '/api/auth', cookie).then(result => {
          const auth = result as ArchiveObject, display = auth['displayPreferences'] as ArchiveObject;
          if (!current() || auth['authenticated'] !== true) { throw new Error('登录已变化'); }
          return display?.['version'] === 1 && typeof display['gatewayId'] === 'string' && /^[a-f0-9]{32}$/.test(display['gatewayId'] as string) ?
            'gateway:' + display['gatewayId'] : 'origin:' + base;
        });
      }
      const scope = await this.displayIdentity;
      if (!current()) { return; }
      if (command.op === 'write') {
        if (!command.value || typeof command.value !== 'object' || Array.isArray(command.value)) { return; }
        await this.prefs.save(command.key, JSON.stringify(command.value), scope); value = true;
      } else {
        const raw = this.prefs.read(command.key, scope); value = raw ? JSON.parse(raw) as Object : null;
      }
    } catch {
      if (!current()) { return; }
      this.displayIdentity = null; ok = false;
    }
    if (!current()) { return; }
    const reply = JSON.stringify({ id: command.id, ok, value });
    await this.controller.runJavaScript('window.BridgeMobileStorage?.receive(' + JSON.stringify(this.token) + ',' + reply + ')');
  }
}
