import { textToSpeech } from '@kit.CoreSpeechKit';
import { common } from '@kit.AbilityKit';
import { PackPlayer } from './VoiceLibrary';

interface ReadRequest {
  id: string;
  op: string;
  text: string;
  lang: string;
  rate: number;
  voice?: string;
  next?: string;
  after?: string;
  upcoming?: string[];
  clock?: boolean;
  offset?: number;
}

export class SystemReader {
  private engine: textToSpeech.TextToSpeechEngine | undefined = undefined;
  private language: string = '';
  private playing: string = '';
  private idle: number = -1;
  context?: common.UIAbilityContext;
  private pack?: PackPlayer;

  close(): void {
    clearTimeout(this.idle);
    this.pack?.stop();
    this.playing = '';
    const engine = this.engine;
    this.engine = undefined;
    if (engine) {
      try { engine.shutdown(); } catch {}
    }
  }

  command(raw: string, valid: () => boolean, emit: (id: string, status: string, position: number, duration: number) => void): boolean {
    if (raw.length > 4096) { return false; }
    let request: ReadRequest;
    try { request = JSON.parse(raw) as ReadRequest; } catch { return false; }
    if (!request || typeof request.id !== 'string' || !/^[0-9]{1,20}$/.test(request.id)) { return false; }
    if (request.op === 'cancel') {
      if (this.playing === request.id) { this.close(); }
      return true;
    }
    if (request.op === 'prime' && this.context && !this.playing &&
        typeof request.voice === 'string' && request.voice.startsWith('pack:user:') &&
        typeof request.text === 'string' && request.text.length <= 280) {
      PackPlayer.prime(this.context, request.voice, request.text);
      return true;
    }
    if (request.op !== 'play' || typeof request.text !== 'string' || !request.text || request.text.length > 512 ||
        typeof request.lang !== 'string' || request.lang.length > 12 ||
        !Number.isFinite(request.rate) || request.rate < 0.75 || request.rate > 2) { return false; }
    const offset = request.offset ?? 0;
    if (!Number.isFinite(offset) || offset < 0 || offset > 1) { return false; }
    clearTimeout(this.idle);
    if (this.playing || this.language !== request.lang + ':' + (request.voice ?? '')) { this.close(); }
    this.playing = request.id;
    const current = (): boolean => this.playing === request.id && valid();
    const finish = (status: string): void => {
      if (!current()) { return; }
      this.playing = '';
      this.pack?.stop();
      this.idle = setTimeout(() => this.close(), 15000);
      emit(request.id, status, 0, 0);
    };
    const context = this.context;
    if (context && typeof request.voice === 'string' && request.voice.startsWith('pack:')) {
      if (!this.pack) { this.pack = new PackPlayer(); }
      const report = (position: number, duration: number): void => {
        if (current()) { emit(request.id, 'time', position, duration); }
      };
      const ahead: string[] = [request.next ?? '', request.after ?? ''];
      if (Array.isArray(request.upcoming)) { ahead.push(...request.upcoming.slice(0, 4)); }
      this.pack.speak(context, request.voice, request.text, request.rate, current, finish,
        ahead, offset, request.clock ? report : undefined)
        .catch(() => finish('error'));
    } else {
      this.play(request, current, finish).catch(() => finish('error'));
    }
    return true;
  }

  private async play(request: ReadRequest, current: () => boolean, finish: (status: string) => void): Promise<void> {
    // CoreSpeechKit uses 1 for offline synthesis. Do not request missing resources.
    if (!this.engine) {
      const voices = (await textToSpeech.listVoices({ requestId: request.id, online: 1 }))
        .filter(voice => !voice.status || voice.status === 'INSTALLED');
      if (!current()) { return; }
      const voice = voices.find(v => request.voice === 'system:' + v.language + ':' + v.person &&
        v.language.slice(0,2) === request.lang.slice(0,2)) ?? voices.find(v => v.language.replace('_', '-') === request.lang) ??
        voices.find(v => v.language.slice(0, 2) === request.lang.slice(0, 2)) ?? voices[0];
      if (!voice) { finish('noVoice'); return; }
      const engine = await textToSpeech.createEngine({ language: voice.language, person: voice.person, online: 1 });
      if (!current()) { engine.shutdown(); return; }
      this.engine = engine;
      this.language = request.lang + ':' + (request.voice ?? '');
    }
    const listener: textToSpeech.SpeakListener = {
      onStart: (_id: string) => {},
      onComplete: (id: string) => { if (id === request.id) { finish('end'); } },
      onError: (id: string) => { if (id === request.id) { finish('error'); } },
      onStop: (id: string) => { if (id === request.id) { finish('interrupted'); } }
    };
    this.engine.setListener(listener);
    const params: Record<string, Object> = { 'speed': request.rate, 'queueMode': 0 };
    this.engine.speak(request.text, { requestId: request.id, extraParams: params });
  }
}
