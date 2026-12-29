import { common } from '@kit.AbilityKit';
import { fileIo, fileUri, picker } from '@kit.CoreFileKit';
import { filePreview } from '@kit.PreviewKit';
import { util } from '@kit.ArkTS';
import { GatewayHttp, GatewayResponse } from './GatewayHttp';
import { GatewayUrl } from './GatewayUrl';
import { DeviceBinding } from './DeviceBinding';
import { CloudScope } from './CloudScope';
import { Digest } from './Digest';

export class DownloadState {
  phase: string = 'idle';
  name: string = 'download';
  bytes: number = 0;
  total: number = 0;
  speed: number = 0;
  error: string = '';
  restart: boolean = false;
}
interface DownloadCheckpoint { version: number; address: string; route: string; identity: string; etag: string; state: DownloadState; preview?: string; }
interface DownloadAuth { authenticated?: boolean; sessionSync?: DownloadIdentity; }
interface DownloadIdentity { gatewayId: string; identity: string; }

/** Complete validated chunks are durable; credentials and loopback grants never enter the checkpoint. */
export class AttachmentDownload {
  state: DownloadState = new DownloadState();
  private http: GatewayHttp = new GatewayHttp();
  private directory: string = '';
  private previewName: string = '';
  private address: string = '';
  private route: string = '';
  private identity: string = '';
  private etag: string = '';
  private generation: number = 0;
  private changed: (state: DownloadState) => void;
  constructor(changed: (state: DownloadState) => void) { this.changed = changed; }
  static accepts(value: string, base: string): boolean {
    try {
      const path = GatewayUrl.apiPath(value, base);
      if (value.includes('#')) { return false; }
      if (/^\/api\/(?:sessions\/[0-9a-f-]{36}\/(?:files\/[0-9a-f]{64}|workspace\/download)|desktop-sessions\/(?:claude|deepseek|zcode|antigravity)\/workspace\/download)$/.test(path)) { return true; }
      const query = value.includes('?') ? value.slice(value.indexOf('?') + 1) : '';
      if (path === '/api/sessions/diagnostics') { return !query || /^thread=[0-9a-fA-F-]{36}$/.test(query); }
      const flags = query.split('&').filter(part => part.startsWith('download='));
      return flags.length === 1 && flags[0] === 'download=1' &&
        /^\/api\/(?:sessions\/[0-9a-f-]{36}\/(?:uploads\/[0-9a-f-]{36}\/preview|desktop-images\/[a-f0-9]{64})|desktop-sessions\/(?:claude|deepseek|zcode|antigravity)\/(?:uploads\/[0-9a-f-]{36}\/preview|images\/[a-f0-9]{64}))$/.test(path);
    } catch { return false; }
  }
  static filename(value: string): string {
    const raw = /filename\*=UTF-8''([^;]+)/i.exec(value);
    const quoted = /filename="([^"]+)"|filename=([^;]+)/i.exec(value);
    let name = quoted ? (quoted[1] || quoted[2]) : 'download';
    if (raw) { try { name = decodeURIComponent(raw[1]); } catch {} }
    name = name.replace(/\\/g, '/').split('/').pop() || 'download';
    name = name.replace(/[\u0000-\u001f\u007f]/g, '_').trim();
    if (!name || name === '.' || name === '..') { return 'download'; }
    const suffix = name.match(/\.[a-zA-Z0-9]{1,16}$/)?.[0] || '';
    return name.length > 180 ? name.slice(0, 180 - suffix.length) + suffix : name;
  }
  private publish(): void { this.changed(this.state); }
  private path(): string { return this.directory + '/' + (this.previewName || 'attachment.part'); }
  private checkpoint(): void {
    if (!this.directory || !this.route) { return; }
    const record: DownloadCheckpoint = { version: 1, address: this.address, route: this.route, identity: this.identity, etag: this.etag, state: this.state, preview: this.previewName };
    const file = fileIo.openSync(this.directory + '/attachment.json.tmp', fileIo.OpenMode.CREATE | fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC);
    try { fileIo.writeSync(file.fd, JSON.stringify(record)); } finally { fileIo.closeSync(file); }
    fileIo.renameSync(this.directory + '/attachment.json.tmp', this.directory + '/attachment.json');
  }
  init(context: common.UIAbilityContext): void {
    this.directory = context.filesDir + '/bridge-download';
    try { fileIo.mkdirSync(this.directory); } catch {}
    for (const name of fileIo.listFileSync(this.directory)) { if (/^incoming-[0-9]+$/.test(name)) { try { fileIo.unlinkSync(this.directory + '/' + name); } catch {} } }
    try {
      if (fileIo.statSync(this.directory + '/attachment.json').size > 16384) { throw new Error('记录损坏'); }
      const row = JSON.parse(fileIo.readTextSync(this.directory + '/attachment.json')) as DownloadCheckpoint;
      const base = GatewayUrl.origin(row.address), state = row.state;
      if (row.preview && /^preview-[0-9a-f-]{36}\.[a-z0-9]{1,16}$/.test(row.preview) && state.phase === 'complete') {
        // An interrupted rename leaves the original attachment.part in place.
        try { fileIo.statSync(this.directory + '/' + row.preview); this.previewName = row.preview; } catch {}
      }
      if (row.version !== 1 || base !== row.address || !AttachmentDownload.accepts(base + row.route, base) ||
        !/^[a-f0-9]{64}$/.test(row.identity) || !Number.isSafeInteger(state.bytes) || state.bytes < 0 ||
        !Number.isSafeInteger(state.total) || state.total < state.bytes || state.total > 1073741824 ||
        fileIo.statSync(this.path()).size !== state.bytes || (state.bytes > 0 && state.phase !== 'complete' && !AttachmentDownload.strong(row.etag))) { throw new Error('记录损坏'); }
      this.address = base; this.route = row.route; this.identity = row.identity; this.etag = row.etag;
      this.state = state; this.state.name = AttachmentDownload.filename('attachment; filename="' + state.name.replace(/"/g, '') + '"');
      this.state.phase = state.phase === 'complete' && state.bytes === state.total ? 'complete' : 'paused'; this.state.speed = 0;
      this.publish();
    } catch { this.cancel(); }
    for (const name of fileIo.listFileSync(this.directory)) {
      if (name !== this.previewName && name.startsWith('preview-')) { try { fileIo.unlinkSync(this.directory + '/' + name); } catch {} }
    }
  }
  static strong(etag: string): boolean { return /^"[^"\r\n]{1,256}"$/.test(etag); }
  private static header(response: GatewayResponse, name: string): string {
    const key = Object.keys(response.headers).find(value => value.toLowerCase() === name);
    return key ? String(response.headers[key]) : '';
  }
  pause(): void {
    if (this.state.phase !== 'running') { return; }
    this.generation++; this.http.cancel(); this.state.phase = 'paused'; this.state.speed = 0; this.checkpoint(); this.publish();
  }
  cancel(): void {
    this.generation++; this.http.cancel();
    for (const name of [this.previewName || 'attachment.part', 'attachment.json', 'attachment.json.tmp']) {
      if (this.directory) { try { fileIo.unlinkSync(this.directory + '/' + name); } catch {} }
    }
    this.previewName = ''; this.route = ''; this.state = new DownloadState(); this.state.phase = 'cancelled'; this.publish();
  }
  private async authorize(base: string, cookie: string): Promise<string> {
    if (!cookie) { throw new Error('请先登录电脑网关'); }
    const auth = await this.http.json(base, '/api/auth', cookie) as DownloadAuth;
    if (!auth.authenticated || DeviceBinding.cookies(base) !== cookie) { throw new Error('请重新登录原电脑后继续'); }
    const scope = auth.sessionSync ? auth.sessionSync.gatewayId + '\n' + auth.sessionSync.identity : cookie;
    return Digest.sha256(new util.TextEncoder().encodeInto(scope));
  }
  async start(context: common.UIAbilityContext, value: string, base: string, disposition: string, total: number): Promise<void> {
    if (['running', 'paused', 'complete'].includes(this.state.phase) || !AttachmentDownload.accepts(value, base)) { throw new Error('此下载不属于当前电脑附件'); }
    if (!this.directory) { this.init(context); }
    this.cancel(); this.address = CloudScope.address(base); this.route = value.slice(base.length); this.etag = ''; this.identity = '';
    this.state = new DownloadState(); this.state.name = AttachmentDownload.filename(disposition);
    const file = fileIo.openSync(this.path(), fileIo.OpenMode.CREATE | fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC); fileIo.closeSync(file);
    await this.resume();
  }
  async resume(restart: boolean = false): Promise<void> {
    if (!this.route || this.state.phase === 'running') { return; }
    if (restart) {
      const file = fileIo.openSync(this.path(), fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC); fileIo.closeSync(file);
      this.state.bytes = 0; this.state.total = 0; this.state.restart = false; this.etag = '';
    }
    if (this.state.restart) { return; }
    const generation = ++this.generation; this.state.phase = 'running'; this.state.error = ''; this.publish();
    const incoming = this.directory + '/incoming-' + generation;
    try {
      const base = CloudScope.resolve(this.address), cookie = DeviceBinding.cookies(base);
      const identity = await this.authorize(base, cookie);
      if (generation !== this.generation) { return; }
      if (this.identity && this.identity !== identity) { throw new Error('登录身份已变化，请取消后重新下载'); }
      this.identity = identity; let sample = Date.now(), previous = this.state.bytes;
      do {
        const offset = this.state.bytes;
        if (offset > 0 && !AttachmentDownload.strong(this.etag)) { this.state.restart = true; throw new Error('服务器不支持续传，请重新下载'); }
        if (fileIo.statSync(this.path()).size !== offset) { this.state.restart = true; throw new Error('本地文件已变化，请重新下载'); }
        const headers: Record<string, string> = { 'Range': 'bytes=' + offset + '-' + (offset + 1048575) };
        if (offset) { headers['If-Range'] = this.etag; }
        let received = 0;
        const staged = fileIo.openSync(incoming, fileIo.OpenMode.CREATE | fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.TRUNC);
        let response: GatewayResponse;
        try {
          response = await this.http.request(base, this.route, cookie, 1073741824, data => {
            if (generation !== this.generation || DeviceBinding.cookies(base) !== cookie) { throw new Error('下载已暂停'); }
            let offset = 0; while (offset < data.byteLength) {
              const n = fileIo.writeSync(staged.fd, data.slice(offset)); if (n <= 0) { throw new Error('存储空间不足'); } offset += n;
            }
            received += data.byteLength;
          }, undefined, headers);
        } finally { fileIo.closeSync(staged); }
        if (generation !== this.generation) { return; }
        if (DeviceBinding.cookies(base) !== cookie) { throw new Error('登录状态已变化'); }
        if (response.status === 401 || response.status === 403) { throw new Error('请重新登录原电脑后继续'); }
        const etag = AttachmentDownload.header(response, 'etag'), range = AttachmentDownload.header(response, 'content-range');
        if ((response.status === 200 && offset > 0) || (this.etag && etag !== this.etag) ||
          (response.status === 409 && received <= 4096 && fileIo.readTextSync(incoming).includes('download_changed'))) {
          this.state.restart = true; throw new Error('电脑上的文件已变化，请重新下载');
        }
        let total = 0;
        if (response.status === 206) {
          const match = /^bytes ([0-9]+)-([0-9]+)\/([0-9]+)$/.exec(range);
          if (!match || Number(match[1]) !== offset || Number(match[2]) < offset || Number(match[2]) >= offset + 1048576 ||
            Number(match[2]) + 1 > Number(match[3]) || Number(match[2]) - offset + 1 !== received) { throw new Error('服务器续传范围无效'); }
          total = Number(match[3]);
        } else if (response.status === 200 && offset === 0) { total = received; }
        else if (!(response.status === 416 && offset === 0 && range === 'bytes */0' && received === 0)) { throw new Error('下载失败，请稍后继续'); }
        const length = AttachmentDownload.header(response, 'content-length');
        if (!Number.isSafeInteger(total) || total > 1073741824 || (this.state.total && this.state.total !== total) ||
          (length && (!/^[0-9]+$/.test(length) || Number(length) !== received)) ||
          (AttachmentDownload.header(response, 'content-encoding') && AttachmentDownload.header(response, 'content-encoding') !== 'identity')) { throw new Error('附件长度无效'); }
        if (total > received && !AttachmentDownload.strong(etag)) { this.state.restart = true; throw new Error('服务器未提供安全续传标识'); }
        const disposition = AttachmentDownload.header(response, 'content-disposition');
        if (!offset && disposition) { this.state.name = AttachmentDownload.filename(disposition); }
        // Headers and identity are validated before any byte is appended.
        const file = fileIo.openSync(this.path(), fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.APPEND);
        const source = fileIo.openSync(incoming, fileIo.OpenMode.READ_ONLY);
        try {
          let copied = 0;
          while (copied < received) {
            const bytes = new ArrayBuffer(Math.min(65536, received - copied));
            const count = fileIo.readSync(source.fd, bytes); if (count <= 0) { throw new Error('临时文件不完整'); }
            let written = 0; while (written < count) {
              const n = fileIo.writeSync(file.fd, bytes.slice(written, count)); if (n <= 0) { throw new Error('存储空间不足'); } written += n;
            }
            copied += count;
          }
          fileIo.fsyncSync(file.fd);
        } finally { fileIo.closeSync(file); fileIo.closeSync(source); }
        this.state.bytes += received; this.state.total = total; this.etag = etag;
        const now = Date.now(); this.state.speed = (this.state.bytes - previous) * 1000 / Math.max(1, now - sample);
        sample = now; previous = this.state.bytes; this.checkpoint(); this.publish();
      } while (this.state.bytes < this.state.total && generation === this.generation);
      if (generation === this.generation) { this.state.phase = 'complete'; this.state.speed = 0; this.checkpoint(); this.publish(); }
    } catch (error) {
      if (generation === this.generation) {
        this.state.phase = 'paused'; this.state.error = (error as Error).message || '下载中断，可继续下载';
        try { this.checkpoint(); } catch {} this.publish();
      }
    } finally { try { fileIo.unlinkSync(incoming); } catch {} }
  }
  private async authorizeFile(): Promise<() => boolean> {
    if (!this.route || this.state.phase !== 'complete') { throw new Error('下载未完成'); }
    const generation = this.generation, base = CloudScope.resolve(this.address), cookie = DeviceBinding.cookies(base);
    const current = (): boolean => generation === this.generation && this.state.phase === 'complete' &&
      CloudScope.resolve(this.address) === base && DeviceBinding.cookies(base) === cookie;
    if (await this.authorize(base, cookie) !== this.identity || !current()) { throw new Error('登录身份已变化'); }
    return current;
  }
  static previewType(name: string): string {
    const extension = name.toLowerCase().match(/\.([a-z0-9]{1,16})$/)?.[1] || '';
    const formats: Record<string, string> = { 'txt': 'text/plain', 'md': 'text/plain', 'pdf': 'application/pdf',
      'png': 'image/png', 'jpg': 'image/jpeg', 'jpeg': 'image/jpeg', 'gif': 'image/gif', 'webp': 'image/webp',
      'docx': 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      'xlsx': 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
      'pptx': 'application/vnd.openxmlformats-officedocument.presentationml.presentation' };
    return Object.keys(formats).includes(extension) ? formats[extension] : '';
  }
  async preview(context: common.UIAbilityContext): Promise<void> {
    const current = await this.authorizeFile();
    if (!current()) { return; }
    const mimeType = AttachmentDownload.previewType(this.state.name);
    if (!mimeType) { throw new Error('暂不支持此文件预览'); }
    // Never grant the viewer a reusable download path. Rename instead of duplicating the file.
    if (!this.previewName) {
      const before = this.path(), extension = this.state.name.slice(this.state.name.lastIndexOf('.')).toLowerCase();
      const name = 'preview-' + util.generateRandomUUID() + extension;
      this.previewName = name;
      try { this.checkpoint(); fileIo.renameSync(before, this.path()); }
      catch (error) { this.previewName = ''; throw error as Error; }
    }
    const info: filePreview.PreviewInfo = { title: this.state.name, uri: fileUri.getUriFromPath(this.path()), mimeType };
    await filePreview.openPreview(context, info);
  }
  async save(context: common.UIAbilityContext): Promise<void> {
    const current = await this.authorizeFile();
    if (!current()) { return; }
    const options = new picker.DocumentSaveOptions(); options.newFileNames = [this.state.name];
    const selected = await new picker.DocumentViewPicker(context).save(options);
    if (selected.length !== 1 || !current()) { return; }
    const target = fileIo.openSync(selected[0], fileIo.OpenMode.READ_WRITE);
    try { fileIo.copyFileSync(this.path(), target.fd); } finally { fileIo.closeSync(target); }
    this.cancel();
  }
}
