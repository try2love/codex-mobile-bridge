import { common } from '@kit.AbilityKit';
import { util } from '@kit.ArkTS';
import { webview } from '@kit.ArkWeb';
import { GatewayChannels, RouteCatalog, RouteLease } from './GatewayChannels';
import { DeviceBinding } from './DeviceBinding';
import { DocumentGuard } from './DocumentGuard';
import { NetworkPolicy } from './NetworkPolicy';
import { DirectTransport } from './DirectTransport';
import { CloudScope } from './CloudScope';

export class ChannelPeer {
  id: string = util.generateRandomUUID();
  controller: webview.WebviewController = new webview.WebviewController();
  target: string;
  script: string;
  opened: boolean = false;
  constructor(target: string, script: string) { this.target = target; this.script = script; }
}
interface PendingRoute { peer: ChannelPeer; lease: RouteLease; commit: () => boolean; manual: boolean; }
interface ChannelSample { url: string; ms: number; }

/** The main WebView never navigates during a handoff. Shared channel-link owns reads and pending writes. */
export class ChannelSession {
  active: string = '';
  document: string = '';
  pending: PendingRoute | null = null;
  private ticket: number = 0;
  private timer: number = -1;
  private deadline: number = -1;
  private times: Map<string, number> = new Map();
  private probing: boolean = false;
  private enrolling: boolean = false;
  private enrollmentEpoch: number = 0;
  private loginPending: boolean = false;
  private changed: (address: string) => void;
  private status: (message: string) => void;
  private controller: webview.WebviewController;
  private guard: DocumentGuard;
  private channels: GatewayChannels;
  private network: NetworkPolicy;
  private settledNetwork: string;
  private source: string = '';
  constructor(controller: webview.WebviewController, guard: DocumentGuard, channels: GatewayChannels, network: NetworkPolicy,
    changed: (address: string) => void, status: (message: string) => void) {
    this.controller = controller; this.guard = guard; this.channels = channels; this.network = network; this.settledNetwork = network.epoch; this.changed = changed; this.status = status;
  }
  init(context: common.Context): void {
    this.source = util.TextDecoder.create('utf-8', { ignoreBOM: true }).decodeToString(context.resourceManager.getRawFileContentSync('generated/channel-link.js'));
  }
  reset(address: string): void { this.stop(); this.active = address; this.document = address; }
  stop(): void {
    this.enrollmentEpoch++; this.loginPending = false;
    this.ticket++; this.channels.cancel(); clearTimeout(this.timer); this.timer = -1; clearTimeout(this.deadline);
    this.pending?.lease.rollback(); this.pending = null; this.probing = false; this.enrolling = false;
  }
  private live(ticket: number, generation: number, revision: number, address: string): boolean {
    return ticket === this.ticket && revision === this.channels.revision && address === this.active &&
      this.guard.accepts(this.controller.getUrl(), this.controller.getUrl(), generation) && !CloudScope.get(address);
  }
  private evaluate(source: string): void { this.controller.runJavaScript(source).catch(() => {}); }
  check(reason: string): void {
    if (reason === 'network' || reason === 'foreground') { this.settledNetwork = this.network.epoch; }
    if (!this.guard.foreground || !this.channels.record(this.active) || CloudScope.get(this.active)) { return; }
    // A retained document can outlive its last timer on the computers screen.
    if (reason === 'foreground' && this.timer === -1 && !this.enrolling) { this.scheduleCheck(3); }
    if (reason === 'network' || reason === 'foreground') {
      if (!this.network.available) { return; }
      this.ticket++; this.probing = false; clearTimeout(this.deadline);
      this.pending?.lease.rollback(); this.pending = null;
    }
    this.evaluate('window.BridgeChannelLink?.check(' + JSON.stringify(reason) + ')');
  }
  // Keep the shared 30 s health check independent of route catalog refresh.
  private scheduleCheck(ticks: number): void {
    this.timer = setTimeout(() => {
      this.timer = -1;
      if (!this.guard.foreground || !this.active || CloudScope.get(this.active)) { return; }
      this.check('tick');
      if (ticks > 1) { this.scheduleCheck(ticks - 1); }
      else { this.enroll(); }
    }, 30000);
  }
  async enroll(): Promise<void> {
    if (this.enrolling || !this.guard.foreground || !this.active || CloudScope.get(this.active)) { return; }
    const epoch = this.enrollmentEpoch;
    this.enrolling = true;
    const address = this.active, ticket = this.ticket, generation = this.guard.generation, revision = this.channels.revision;
    const current = (): boolean => this.live(ticket, generation, revision, address);
    try {
      const d = await this.channels.enroll(address, current);
      if (d && current()) {
        this.changed(address); this.evaluate('window.BridgeMobileChannels?.bound();window.dispatchEvent(new Event("bridge-channel-sample"))');
      }
    } catch {} finally {
      if (epoch === this.enrollmentEpoch) {
        this.enrolling = false;
        clearTimeout(this.timer); this.timer = -1;
        const replay = this.loginPending; this.loginPending = false;
        if (this.guard.foreground) {
          if (replay) { this.enroll(); }
          else { this.scheduleCheck(this.channels.record(this.active) ? 3 : 1); }
        }
      }
    }
  }
  menu(): string {
    const d = this.channels.record(this.active); if (!d) { return '{}'; }
    const rows: ChannelSample[] = this.channels.enabled(d).map((address: string): ChannelSample => { return { url: address, ms: this.times.get(address) ?? -1 }; });
    return JSON.stringify({ rows, current: this.active, mode: this.channels.mode(d), localNetwork: this.network.localNetwork, settling: this.network.epoch !== this.settledNetwork, probing: this.probing });
  }
  command(value: string): string | null {
    if (value === 'authenticated' && this.guard.foreground && this.active && !CloudScope.get(this.active)) {
      if (this.enrolling) { this.loginPending = true; } else { this.enroll(); }
      return 'queued';
    }
    const d = this.channels.record(this.active); if (!d || value.length > 32768 || CloudScope.get(this.active)) { return null; }
    if (value === 'failure') { this.check('error'); return 'ok'; }
    if (value === 'read' || value === 'settled') { return this.menu(); }
    if (value.startsWith('mode:')) { this.pending?.lease.rollback(); this.pending = null; this.ticket++; this.probing = false; this.channels.setMode(d, value.slice(5)); return this.menu(); }
    if (value === 'probe') { this.race(d, this.channels.enabled(d), true); return this.menu(); }
    if (value.startsWith('pick:')) {
      const target = value.slice(5);
      if (target !== this.active && this.channels.enabled(d).includes(target)) {
        this.pending?.lease.rollback(); this.pending = null; clearTimeout(this.deadline);
        this.race(d, [target], false, true);
      }
      return this.menu();
    }
    if (/^verify:[0-9]{1,12}$/.test(value)) {
      const id = value.slice(7), address = this.active, ticket = this.ticket, generation = this.guard.generation, revision = this.channels.revision;
      const current = (): boolean => this.live(ticket, generation, revision, address);
      this.channels.probe(d, [address], current, (_address, ms) => { if (current()) { this.evaluate('window.BridgeChannelLink?.result(' + id + ',' + (ms >= 0) + ',' + ms + ')'); } }).catch(() => {});
      return 'started';
    }
    if (/^traffic:[0-9]{1,6}$/.test(value)) { this.times.set(this.active, Math.min(120000, Number(value.slice(8)))); return 'ok'; }
    if (value === 'unreachable') { this.status('当前信道暂不可达'); return 'ok'; }
    if (/^(prefer|adaptive|outage|retry):/.test(value)) {
      if (this.channels.mode(d) !== 'manual') {
        try {
          const targets = JSON.parse(value.slice(value.indexOf(':') + 1)) as string[];
          if (!Array.isArray(targets)) { return null; }
          // Reapply policy natively: webpage cannot request public-to-public automatic hopping.
          const eligible = targets.filter(target => typeof target === 'string' && target !== this.active &&
            (DirectTransport.lan(target) ? this.network.localNetwork : !value.startsWith('prefer:') && DirectTransport.lan(this.active)));
          const adaptive = value.startsWith('adaptive:');
          if (!adaptive || (DirectTransport.lan(this.active) && this.network.localNetwork)) {
            this.race(d, eligible, false, false, adaptive || value.startsWith('prefer:'));
          }
        } catch { return null; }
      }
      return 'ok';
    }
    const pending = this.pending;
    if (pending && value === 'ready:' + pending.peer.id) {
      this.pending = null; clearTimeout(this.deadline); return pending.commit() ? 'accepted' : 'expired';
    }
    if (pending && value === 'failed:' + pending.peer.id) {
      this.pending = null; clearTimeout(this.deadline); pending.lease.rollback(); if (pending.manual) { this.unavailable(); } return 'ok';
    }
    return null;
  }
  private async race(d: RouteCatalog, targets: string[], inspect: boolean, manual: boolean = false, compare: boolean = false): Promise<void> {
    if (this.pending || !targets.length || (inspect && this.probing)) { return; }
    const ticket = inspect ? this.ticket : ++this.ticket, address = this.active, generation = this.guard.generation, revision = this.channels.revision;
    const path = this.network.epoch;
    const current = (): boolean => path === this.network.epoch && this.live(ticket, generation, revision, address);
    this.probing = inspect; let chosen = false;
    try {
      await this.channels.probe(d, targets, current, (target, ms) => {
        this.times.set(target, ms); this.evaluate('window.dispatchEvent(new Event("bridge-channel-sample"))');
        const select = !inspect && !chosen && ms >= 0 && target !== address &&
          (manual || (d.race?.select ?? 'firstVerified') === 'firstVerified');
        if (compare) {
          const script = 'window.BridgeChannelLink?.sample(' + JSON.stringify(target) + ',' + ms + ')';
          this.controller.runJavaScript(script).then((accepted: string) => {
            if (!chosen && select && accepted === 'true' && current() && this.network.localNetwork) {
              chosen = true;
              this.move(d, target, current, false).catch(() => {});
            }
          }).catch(() => {});
        } else if (select) {
          chosen = true;
          this.move(d, target, current, manual).catch(() => { if (manual && current()) { this.unavailable(); } });
        }
      });
    } catch {} finally { if (current()) {
      if (manual && !chosen) { this.unavailable(); }
      this.probing = false; this.evaluate('window.dispatchEvent(new Event("bridge-channel-sample"))'); } }
  }
  private unavailable(): void { this.status('所选信道暂不可达'); }
  private async move(d: RouteCatalog, target: string, current: () => boolean, manual: boolean): Promise<void> {
    const lease = await this.channels.stage(d, this.active, target, current); if (!lease) { if (manual && current()) { this.unavailable(); } return; }
    if (!lease.valid()) { lease.rollback(); return; }
    const peer = new ChannelPeer(target, '');
    if (DirectTransport.direct(this.active)) {
      try {
        await DirectTransport.command({ 'op': 'directStage', 'base': this.guard.base, 'origin': target, 'cookie': lease.cookie, 'nonce': peer.id });
      } catch { lease.rollback(); if (manual && current()) { this.unavailable(); } return; }
      if (!lease.valid()) { lease.rollback(); return; }
    }
    peer.script = this.source + ';window.BridgeChannelLink.worker(' + JSON.stringify(this.document) + ',' + JSON.stringify(peer.id) + ',' + JSON.stringify(d.deviceId) + ')';
    const commit = (): boolean => {
      if (!lease.valid()) { lease.rollback(); return false; }
      this.channels.bind(d, target); this.active = target; this.changed(target);
      const name = lease.cookie.slice(0, lease.cookie.indexOf('=')); DeviceBinding.capture(target, lease.cookie, name).catch(() => {});
      webview.WebCookieManager.saveCookieAsync().catch(() => {}); this.status(''); return true;
    };
    this.pending = { peer, lease, commit, manual };
    this.deadline = setTimeout(() => { if (this.pending?.peer === peer) { lease.rollback(); this.pending = null; if (manual && current()) { this.unavailable(); } } }, 12000);
    this.evaluate('window.BridgeChannelLink?.prepare(' + JSON.stringify(target) + ',' + JSON.stringify(peer.id) + ',' + JSON.stringify(d.deviceId) + ')');
  }
  takePeer(target: string): ChannelPeer | null {
    const pending = this.pending;
    if (!pending || pending.peer.opened || !pending.lease.valid() || target !== pending.peer.target + '/mobile-channel#' + pending.peer.id) { return null; }
    pending.peer.opened = true; return pending.peer;
  }
  async first(address: string, active: () => boolean, recovery: boolean = false): Promise<string> {
    const d = this.channels.record(address); if (!d || CloudScope.get(address)) { return address; }
    const epoch = this.network.epoch, revision = this.channels.revision;
    const current = (): boolean => active() && revision === this.channels.revision && (!recovery || epoch === this.network.epoch);
    let candidates = this.channels.enabled(d);
    if (this.channels.mode(d) === 'manual') { if (!candidates.includes(address)) { throw new Error('请在信道管理中启用当前地址'); } return address; } if (!candidates.length) { throw new Error('请启用一个连接信道'); }
    if (recovery) {
      if (!this.network.available || !candidates.includes(address)) { return address; }
      candidates = candidates.filter(target => target !== address &&
        (DirectTransport.lan(target) ? this.network.localNetwork : DirectTransport.lan(address)));
      if (!candidates.length) { return address; }
    }
    let chosen = '';
    const winner = await new Promise<string>(resolve => {
      this.channels.probe(d, candidates, () => current() && !chosen, (target, ms) => {
        if (ms >= 0 && !chosen && current() && candidates.includes(target)) { chosen = target; resolve(target); }
      }).then(() => { if (!chosen) { resolve(''); } }).catch(() => { resolve(''); });
    });
    const fallback = (): string => {
      if (!this.channels.enabled(d).includes(address)) { throw new Error('已启用的信道暂不可达'); }
      return address;
    };
    if (!winner || winner === address || !current() || !this.channels.enabled(d).includes(winner)) { return fallback(); }
    const lease = await this.channels.stage(d, address, winner, current);
    if (!lease) { return fallback(); }
    if (lease.valid()) {
      try {
        await DeviceBinding.capture(winner, lease.cookie, lease.cookie.split('=')[0]);
        if (lease.valid()) { this.channels.bind(d, winner); return winner; }
      } catch { /* Roll back before considering the original route. */ }
    }
    lease.rollback(); return fallback();
  }
}
