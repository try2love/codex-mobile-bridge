import { common, bundleManager, wantAgent } from '@kit.AbilityKit';
import { backgroundTaskManager } from '@kit.BackgroundTasksKit';
import { audio } from '@kit.AudioKit';
import { textToSpeech } from '@kit.CoreSpeechKit';
import { fileIo, fileUri, picker } from '@kit.CoreFileKit';
import { util } from '@kit.ArkTS';
import cloud from 'libbridge_cloud.so';

export interface LibraryRequest {
  background?: string;
  system?: boolean;
  op: string;
  id: string;
  base?: string;
  item?: string;
}

interface LibraryTask {
  pair?: string[];
  background?: string;
  op: string;
  token?: string;
  payload?: string;
  base?: string;
  item?: string;
}

interface RenderTask {
  op: string;
  voice: string;
  text: string;
  speed: number;
  pitch: number;
}

interface PrepareTask {
  op: string;
  voice: string;
  text: string;
}

interface SystemVoice {
  id: string;
  lang: string;
  name: string;
}

interface LibraryStatus {
  state: string;
  system?: SystemVoice[];
}

// Transfer only the randomly named inbox file to native code. A page can
// request the picker, but cannot supply a path or retrieve the selected bytes.
export class VoiceLibrary {
  private pending: string = '';
  private session: string = '';
  private respond: ((payload: string) => void) | undefined = undefined;
  private root: string = '';

  static async status(context: common.UIAbilityContext, system: boolean = false): Promise<string> {
    const value = await cloud.runVoice('{"op":"library"}', context.filesDir + '/voice-v1');
    if (!system) { return value; }
    try {
      const data = JSON.parse(value) as LibraryStatus;
      const installed = await textToSpeech.listVoices({ requestId: Date.now().toString(), online: 1 });
      const speakers: SystemVoice[] = [];
      for (const voice of installed) {
        if (voice.status && voice.status !== 'INSTALLED') { continue; }
        speakers.push({ id:voice.language + ':' + voice.person, name:voice.description, lang:voice.language });
        if (speakers.length >= 80) { break; }
      }
      data.system = speakers;
      return JSON.stringify(data);
    } catch { return value; }
  }

  command(context: common.UIAbilityContext, value: string, visible: () => boolean, touch: () => boolean,
    confirm: (question: string) => Promise<boolean>, emit: (id: string, kind: string, data: string) => void): boolean {
    if (!visible()) { return false; }
    if (value.startsWith('pack:')) { return this.step(value); }
    if (value.length > 4096) { return false; }
    let request: LibraryRequest;
    try { request = JSON.parse(value) as LibraryRequest; } catch { return false; }
    if (!request || typeof request.id !== 'string' || !/^[a-f0-9]{32}$/.test(request.id)) { return false; }
    if (request.op === 'cancel') { this.cancel(request.id); return true; }
    if (request.op !== 'library' && (!['acquire','import','export','erase'].includes(request.op) || !touch())) { return false; }
    return this.start(context,request,visible,confirm,(kind: string, data: string) => {
      if (visible()) { emit(request.id,kind,data); }
    });
  }

  private step(value: string): boolean {
    if (!this.respond || !this.session || value.length > 525000 ||
      !value.startsWith('pack:' + this.pending + ':')) { return false; }
    const action = this.respond;
    this.respond = undefined;
    action(value.slice(38));
    return true;
  }

  private discard(token: string, root: string): void {
    const release: LibraryTask = { op: 'discard', token: token };
    cloud.runVoice(JSON.stringify(release), root).catch(() => {});
  }
  private deferred: (() => void) | undefined = undefined;
  private selection: ((ready: boolean) => void) | undefined = undefined;

  cancel(id?: string): void {
    if (id && id !== this.pending) { return; }
    const selected = this.selection;
    if (this.session) { this.discard(this.session, this.root); }
    this.session = '';
    this.respond = undefined;
    this.selection = undefined;
    this.deferred = undefined;
    this.pending = '';
    if (selected) { selected(false); }
  }

  resume(): void {
    const selected = this.selection;
    this.selection = undefined;
    if (selected) { selected(true); }
    if (this.deferred) {
      const action = this.deferred;
      this.deferred = undefined;
      action();
    }
  }

  private start(context: common.UIAbilityContext, request: LibraryRequest, visible: () => boolean,
    confirm: (question: string) => Promise<boolean>, send: (kind: string, data: string) => void): boolean {
    const id = request.id;
    const op = request.op;
    if (op === 'library') {
      VoiceLibrary.status(context,request.system).then((value: string) => {
        send('result', value);
      }).catch(() => { send('error', 'unavailable'); });
      return true;
    }
    if (this.pending) { return false; }
    this.pending = id;
    const root = context.filesDir + '/voice-v1';
    this.root = root;
    const token = op !== 'erase' ?
      util.generateRandomUUID().replace(/-/g, '').toLowerCase() : '';
    this.session = token;
    const finish = (value: string): void => {
      if (this.pending !== id || token !== this.session) {
        if (token) { this.discard(token, root); }
        return;
      }
      if (!visible()) {
        this.deferred = (): void => finish(value);
        return;
      }
      let state = '';
      try { state = (JSON.parse(value) as LibraryStatus).state; } catch {}
      if (token && (state === 'transfer' || state === 'details')) {
        this.respond = (payload: string): void => {
          const reply: LibraryTask = { op: 'step', token: token, payload: payload };
          cloud.runVoice(JSON.stringify(reply), root).then(finish).catch(() => { finish('{"state":"error"}'); });
        };
        send('next', value);
        return;
      }
      this.session = '';
      this.cancel(id);
      send('result', value);
    };
    const active = (): boolean => this.pending === id && this.session === token && visible();
    setTimeout(() => {
      if (!active()) { this.cancel(id); return; }
      this.manage(context, request, confirm, active, token).then(finish).catch(() => { finish('{"state":"error"}'); });
    }, 0);
    return true;
  }

  private async manage(context: common.UIAbilityContext, request: LibraryRequest,
    confirm: (question: string) => Promise<boolean>, active: () => boolean, session: string): Promise<string> {
    const root = context.filesDir + '/voice-v1';
    const op = request.op;
    const question = op === 'erase' ? '从本机删除这个音色或基础包？' :
      op === 'acquire' ? '将音色下载到本机？优先通过网关获取，必要时手机会直接下载基础包。' :
      op === 'export' ? '将音色导出为 ZIP 文件？' :
        '选择语音包或有权使用的音色文件。文件只在本机处理。';
    if (!await confirm(question) || !active()) { return '{"state":"cancelled"}'; }
    if (op === 'erase' || op === 'acquire') {
      const task: LibraryTask = op === 'erase' ? { op: op, item: request.item } :
        { op: 'begin', base: request.base, token: session, background: request.background };
      if (op === 'acquire' && request.background) {
        return this.download(context, task, active);
      }
      return cloud.runVoice(JSON.stringify(task), root);
    }
    const exporting = op === 'export';
    const path = root + (exporting ? '/outbox-' : '/inbox-') + session;
    if (!fileIo.accessSync(root)) { await fileIo.mkdir(root, true); }
    try {
      const dialog = new picker.DocumentViewPicker(context);
      let files: string[];
      if (exporting) {
        const task: LibraryTask = { op: 'export', item: request.item, token: session };
        const reply = await cloud.runVoice(JSON.stringify(task), root);
        if (!active() || (JSON.parse(reply) as LibraryStatus).state !== 'exported') { return '{"state":"error"}'; }
        const options = new picker.DocumentSaveOptions();
        options.newFileNames = ['voice.zip'];
        files = await dialog.save(options);
      } else {
        const options = new picker.DocumentSelectOptions();
        options.maxSelectNumber = 2;
        files = await dialog.select(options);
      }
      if (!files || !files.length || request.id !== this.pending) { return '{"state":"cancelled"}'; }
      if (files.length > (exporting ? 1 : 2)) { return '{"state":"pair"}'; }
      // Pickers can resolve just before the ability regains the foreground.
      if (!active()) {
        const ready = await new Promise<boolean>((resolve) => {
          this.selection = (visible: boolean): void => resolve(visible);
        });
        if (!ready || !active()) { return '{"state":"cancelled"}'; }
      }
      const limit = (files.length === 2 ? 4 : 180) * 1024 * 1024;
      for (let index = 0; index < files.length; index++) {
        const local = index === 0 ? path : path + '-pair';
        const source = await fileIo.open(exporting ? local : files[index], fileIo.OpenMode.READ_ONLY);
        try {
          const stat = await fileIo.stat(source.fd);
          if (!stat.isFile() || !Number.isSafeInteger(stat.size) || stat.size <= 0 || stat.size > limit) {
            return '{"state":"error"}';
          }
          const target = await fileIo.open(exporting ? files[index] : local,
            fileIo.OpenMode.CREATE | fileIo.OpenMode.WRITE_ONLY | fileIo.OpenMode.TRUNC);
          try {
            const bytes = new ArrayBuffer(65536);
            let left = stat.size;
            while (left > 0) {
              const count = await fileIo.read(source.fd, bytes, { length: Math.min(bytes.byteLength, left) });
              if (!count || await fileIo.write(target.fd, bytes, { length: count }) !== count) { return '{"state":"error"}'; }
              left -= count;
            }
          } finally { await fileIo.close(target); }
        } finally { await fileIo.close(source); }
      }
      if (exporting) { return '{"state":"exported"}'; }
      if (!active()) { return '{"state":"cancelled"}'; }
      const inspect: LibraryTask = { op: 'inspect', token: session };
      if (files.length === 2) { inspect.pair = files.map((uri: string) => new fileUri.FileUri(uri).name); }
      return await cloud.runVoice(JSON.stringify(inspect), root);
    } finally {
      try { await fileIo.unlink(path); } catch {}
      if (!exporting) { try { await fileIo.unlink(path + '-pair'); } catch {} }
    }
  }

  private async download(context: common.UIAbilityContext, task: LibraryTask, active: () => boolean): Promise<string> {
    let running = false;
    try {
      try {
        const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
        const intent = await wantAgent.getWantAgent({
          wants: [{ bundleName: info.name, abilityName: 'EntryAbility' }],
          operationType: wantAgent.OperationType.START_ABILITY, requestCode: 48,
          wantAgentFlags: [wantAgent.WantAgentFlags.UPDATE_PRESENT_FLAG]
        });
        if (active()) {
          await backgroundTaskManager.startBackgroundRunning(context, ['dataTransfer'], intent);
          running = true;
        }
      } catch {} // Foreground transfer is still available if the system denies the extension.
      if (this.session !== task.token) { return '{"state":"cancelled"}'; }
      return await cloud.runVoice(JSON.stringify(task), context.filesDir + '/voice-v1');
    } finally {
      if (running) { await backgroundTaskManager.stopBackgroundRunning(context).catch(() => {}); }
    }
  }
}

export class PackPlayer {
  private static used: boolean = false;

  static trim(context: common.UIAbilityContext): void {
    if (!PackPlayer.used) { return; }
    PackPlayer.used = false;
    cloud.runVoice('{"op":"standby"}', context.filesDir + '/voice-v1').catch(() => {});
  }

  static prime(context: common.UIAbilityContext, voice: string, text: string): void {
    PackPlayer.used = true;
    const task: PrepareTask = { op: 'prime', voice: voice, text: text };
    cloud.runVoice(JSON.stringify(task), context.filesDir + '/voice-v1').catch(() => {});
  }

  private renderer: audio.AudioRenderer | undefined = undefined;
  private clock: number = -1;

  private async prepare(context: common.UIAbilityContext, voice: string, ahead: string[], output: audio.AudioRenderer): Promise<void> {
    for (const text of ahead) {
      if (this.renderer !== output || typeof text !== 'string' || !text || text.length > 280) { break; }
      const task: PrepareTask = { op: 'prepare', voice: voice, text: text };
      await cloud.runVoice(JSON.stringify(task), context.filesDir + '/voice-v1');
    }
  }

  stop(): void {
    clearInterval(this.clock);
    const output = this.renderer;
    this.renderer = undefined;
    if (!output) { return; }
    try { output.off('writeData'); } catch {}
    output.release().catch(() => {});
  }

  async speak(context: common.UIAbilityContext, voice: string, text: string, speed: number,
    current: () => boolean, finish: (kind: string) => void, ahead: string[], fraction: number,
    onTime?: (position: number, duration: number) => void): Promise<void> {
    PackPlayer.used = true;
    const command: RenderTask = { op: 'pronounce', voice: voice, text: text, speed: speed, pitch: 1 };
    const buffer = await cloud.renderVoice(JSON.stringify(command), context.filesDir + '/voice-v1');
    if (!current()) { return; }
    const wav = new Uint8Array(buffer);
    if (wav.byteLength <= 44) { finish('noVoice'); return; }
    const hz = new DataView(wav.buffer).getUint32(wav.byteOffset + 24, true);
    if (hz !== 22050 && hz !== 24000) { finish('noVoice'); return; }
    const output = await audio.createAudioRenderer({
      streamInfo: {
        samplingRate: hz === 22050 ? audio.AudioSamplingRate.SAMPLE_RATE_22050 : audio.AudioSamplingRate.SAMPLE_RATE_24000,
        channels: audio.AudioChannel.CHANNEL_1,
        sampleFormat: audio.AudioSampleFormat.SAMPLE_FORMAT_S16LE,
        encodingType: audio.AudioEncodingType.ENCODING_TYPE_RAW
      },
      rendererInfo: { usage: audio.StreamUsage.STREAM_USAGE_AUDIOBOOK, rendererFlags: 0 }
    });
    if (!current()) { await output.release(); return; }
    this.renderer = output;
    const samples = Math.floor((wav.length - 44) / 2);
    const start = Math.min(samples - 1, Math.floor(samples * fraction));
    let offset = 44 + start * 2;
    output.on('writeData', (buffer: ArrayBuffer): audio.AudioDataCallbackResult => {
      if (this.renderer !== output || offset >= wav.length) { return audio.AudioDataCallbackResult.INVALID; }
      const slice = wav.subarray(offset, Math.min(offset + buffer.byteLength, wav.length));
      const data = new Uint8Array(buffer);
      data.set(slice);
      offset += slice.length;
      if (slice.length < data.length) { data.fill(0, slice.length); }
      if (offset >= wav.length) {
        setTimeout(() => {
          if (this.renderer !== output) { return; }
          output.drain().then(() => finish('end')).catch(() => finish('error'));
        }, 0);
      }
      return audio.AudioDataCallbackResult.VALID;
    });
    await output.start();
    if (this.renderer !== output || !current()) { return; }
    if (onTime) {
      // The buffer is already rate-adjusted. Report the original media clock.
      const ms = speed * 1000 / hz;
      const tick = (): void => {
        if (this.renderer !== output) { return; }
        if (!current()) { this.stop(); return; }
        let played = (offset - 44) / 2 - start;
        try { played = Math.min(played, output.getAudioTimestampInfoSync().framePos); } catch {}
        onTime(Math.round((start + Math.max(0, played)) * ms), Math.round(samples * ms));
      };
      tick();
      this.clock = setInterval(tick, 200);
    }
    this.prepare(context, voice, ahead, output).catch(() => {});
  }
}
