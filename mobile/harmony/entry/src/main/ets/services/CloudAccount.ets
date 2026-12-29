import { MobileIdentity } from './MobileIdentity';
import { CloudDiagnostics } from './CloudDiagnostics';
import { common } from '@kit.AbilityKit';
import { preferences } from '@kit.ArkData';
import { fileIo } from '@kit.CoreFileKit';
import cloud from 'libbridge_cloud.so';
import { GatewayUrl } from './GatewayUrl';
import { ArchiveObject } from './OfflineArchive';

export interface CloudProfile { id: string; label: string; login: string; serverType: string; customOrigin: string; signedOut: boolean; }
export interface CloudGateway { id: string; name: string; online: boolean; }
export interface CloudDevice { profile: string; binding_id: string; name: string; source: string; status: string; gateway: CloudGateway; archiveOrigin?: string; access_allowed?: boolean; safety?: string; }
interface CloudReply { ok: boolean; error?: string; result: ArchiveObject; }
export class CloudConnection {
  profile: string;
  binding: string;
  name: string;
  entry: string;
  origin: string;
  archiveOrigin: string;
  authority: string;
  constructor(value: ArchiveObject, profile: string, binding: string, name: string) {
    const entry = value['entry'] as string;
    const match = /^http:\/\/127\.0\.0\.1:([0-9]{1,5})\/#cmb-cloud=([a-f0-9]{32})$/.exec(entry || '');
    const archive = value['archiveOrigin'] as string;
    if (!match || Number(match[1]) < 1 || Number(match[1]) > 65535 || !/^https:\/\/[a-f0-9]{64}\.cloud\.codexbridge\.invalid$/.test(archive || '')) { throw new Error('云连接无效，请重新配对'); }
    this.profile = profile; this.binding = binding; this.name = value['name'] as string || name;
    this.entry = entry; this.origin = entry.split('/#')[0]; this.archiveOrigin = archive; this.authority = match[2];
  }
  target(thread: string = '', host: string = 'local', provider: string = ''): string {
    if (thread) { return this.entry + '&chat=' + encodeURIComponent(GatewayUrl.chat(this.origin, thread, host).split('#')[1]); }
    if (['codex', 'claude', 'deepseek', 'zcode', 'antigravity'].includes(provider)) { return this.origin + '/?client=' + provider + '#cmb-cloud=' + this.authority; }
    return this.entry;
  }
  resume(previous: string): string {
    const fragment = previous.split('#')[1] || '';
    const chat = fragment.startsWith('cmb-cloud=') ? fragment.match(/&chat=([^&]+)/)?.[1] : '';
    if (chat) { return this.entry + '&chat=' + chat; }
    if (fragment && !/^(?:pair=|cmb-cloud=)/.test(fragment)) { return this.entry + '&chat=' + encodeURIComponent(fragment); }
    const provider = previous.match(/[?&]client=(codex|claude|deepseek|zcode|antigravity)(?:[&#]|$)/)?.[1] || '';
    return this.target('', 'local', provider);
  }
}
/** This interface is never exposed to ArkWeb. Account commands are serialized;
 * socket cancellation has a separate native entry and cannot queue behind login. */
export class CloudAccount {
  private queue: Promise<void> = Promise.resolve();
  private root: string = '';
  private prefs: preferences.Preferences | null = null;
  async init(context: common.UIAbilityContext): Promise<void> {
    cloud.diagnosticsEnable(CloudDiagnostics.initialize());
    this.prefs = await preferences.getPreferences(context, 'bridge_cloud_routes');
    this.root = context.filesDir + '/cloud-v1';
    try { fileIo.mkdirSync(this.root); } catch { if (!fileIo.accessSync(this.root)) { throw new Error('无法初始化云账号存储'); } }
  }
  async remember(connection: CloudConnection): Promise<void> {
    this.prefs?.putSync(connection.archiveOrigin, JSON.stringify({ 'profile': connection.profile, 'binding': connection.binding, 'name': connection.name }));
    await this.prefs?.flush();
  }
  route(address: string): ArchiveObject | null {
    try { return JSON.parse(this.prefs?.getSync(address, '') as string) as ArchiveObject; } catch { return null; }
  }
  directory(): ArchiveObject {
    try { return JSON.parse(this.prefs?.getSync('directory', '{}') as string) as ArchiveObject; } catch { return {}; }
  }
  hideUnpaired(): boolean { return this.prefs?.getSync('hide-unpaired', true) !== false; }
  async setHideUnpaired(value: boolean): Promise<void> {
    this.prefs?.putSync('hide-unpaired', value); await this.prefs?.flush();
  }
  run(input: ArchiveObject): Promise<ArchiveObject> {
    if (!this.root) { return Promise.reject(new Error('云账号未初始化')); }
    const command: ArchiveObject = {};
    for (const key of Object.keys(input)) { command[key] = input[key]; }
    command['stateRoot'] = this.root;
    command['deviceModel'] = MobileIdentity.model();
    const stage = ['devices', 'open', 'close', 'notificationSources'].includes(input['op'] as string) ? 'native.' + input['op'] : 'native.account';
    const started = Date.now(); CloudDiagnostics.record(stage, 'queued');
    const execute = async (): Promise<ArchiveObject> => {
      CloudDiagnostics.record(stage, 'start', started);
      try {
      const response = JSON.parse(await cloud.run(JSON.stringify(command), this.root + '/vault.enc')) as CloudReply;
      if (!response.ok) { throw new Error(response.error || '云服务暂不可用'); }
      if (input['op'] === 'devices') { this.prefs?.putSync('directory', JSON.stringify(response.result)); await this.prefs?.flush(); }
      if (input['op'] === 'forgetBinding') {
        const address = response.result['archiveOrigin'] as string;
        if (address) { this.prefs?.deleteSync(address); }
        const directory = this.directory();
        directory['devices'] = (directory['devices'] as CloudDevice[] || []).filter(row => row.profile !== input['profile'] || row.binding_id !== input['binding']);
        this.prefs?.putSync('directory', JSON.stringify(directory)); await this.prefs?.flush();
      }
      if (['logout', 'remove', 'login'].includes(input['op'] as string)) { this.prefs?.deleteSync('directory'); await this.prefs?.flush(); }
      return response.result;
      } finally { CloudDiagnostics.record(stage, 'done', started); }
    };
    const result = this.queue.then(execute, execute);
    this.queue = result.then(() => {}, () => {}); return result;
  }
  networkChanged(): void { CloudDiagnostics.record('network.reset', 'dispatch'); cloud.networkChanged(); }
  diagnostics(): string { return CloudDiagnostics.text(cloud.diagnostics()); }
}
