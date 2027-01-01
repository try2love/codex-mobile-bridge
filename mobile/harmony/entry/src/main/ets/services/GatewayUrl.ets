import { url } from '@kit.ArkTS';

export class GatewayUrl {
  private static parse(value: string): url.URL {
    if (!value || /[\u0000-\u0020\u007f\\]/.test(value) || !/^https?:\/\//i.test(value)) {
      throw new Error('请填写完整的 HTTP 或 HTTPS 网关地址');
    }
    const parsed = url.URL.parseURL(value);
    if (parsed.port === '0' || Number(parsed.port) > 65535) { throw new Error('请填写完整的 HTTP 或 HTTPS 网关地址'); }
    if (parsed.username || parsed.password || !parsed.hostname) {
      throw new Error('网关地址不应包含账号信息');
    }
    if (parsed.protocol !== 'https:' && !(parsed.protocol === 'http:' && GatewayUrl.isLocalHost(parsed.hostname))) {
      throw new Error('公网地址必须使用 HTTPS；HTTP 仅限局域网');
    }
    return parsed;
  }

  static isLocalHost(host: string): boolean {
    if (host === 'localhost' || host === '[::1]' || host === '::1') { return true; }
    const parts = host.split('.');
    if (parts.length !== 4 || parts.some((p: string) => !/^\d{1,3}$/.test(p) || String(Number(p)) !== p || Number(p) > 255)) { return false; }
    const nums = parts.map((p: string) => Number(p));
    return nums[0] === 10 || nums[0] === 127 || (nums[0] === 192 && nums[1] === 168) ||
      (nums[0] === 172 && nums[1] >= 16 && nums[1] <= 31);
  }

  static origin(value: string): string {
    const parsed = GatewayUrl.parse(value);
    const rawPath = value.replace(/^https?:\/\/[^/]+/i, '').split(/[?#]/)[0];
    if (/%|(?:^|\/)\.{1,2}(?:\/|$)/.test(rawPath) || parsed.search || parsed.hash ||
        (parsed.pathname !== '/' && !/^\/d\/[a-f0-9]{32}\/?$/.test(parsed.pathname))) {
      throw new Error('请使用网关根地址，不要附加查询参数或其他路径');
    }
    return parsed.origin + parsed.pathname.replace(/\/$/, '');
  }

  static httpOrigin(value: string): string { return GatewayUrl.parse(value).origin; }

  static apiPath(value: string, base: string): string {
    if (!GatewayUrl.sameOrigin(value, base)) { throw new Error('地址不属于当前网关'); }
    return GatewayUrl.parse(value).pathname.slice(GatewayUrl.parse(base).pathname.replace(/\/$/, '').length);
  }

  static pairingToken(value: string): string {
    const hash = value.indexOf('#');
    if (hash < 0) { return ''; }
    const match = value.slice(hash).match(/^#pair=([A-Za-z0-9_-]{43})(?:&transfer=local)?$/);
    return match ? match[1] : '';
  }

  static connection(value: string): string {
    const trimmed = value.trim();
    const hash = trimmed.indexOf('#');
    const base = GatewayUrl.origin(hash < 0 ? trimmed : trimmed.slice(0, hash));
    const fragment = hash < 0 ? '' : trimmed.slice(hash);
    if (fragment && !GatewayUrl.pairingToken(fragment)) {
      throw new Error('请使用电脑网关提供的配对二维码');
    }
    return base + '/' + fragment;
  }

  static chat(base: string, thread: string, host: string): string {
    if (/^quota-[a-f0-9]{32}-[1-9][0-9]{0,14}$/.test(thread) && /^(local|desktop:antigravity|codex:[a-f0-9]{32})$/.test(host)) {
      return GatewayUrl.origin(base) + '/#' + thread + '~' + encodeURIComponent(host);
    }
    const desktop = /^desktop:(claude|deepseek)(:[a-f0-9]{32})?$/.test(host) || host === 'desktop:zcode' || host === 'desktop:antigravity';
    if (!thread || thread.length > 512 || host.length > 256 || /[\u0000-\u001f\u007f]/.test(thread + host) ||
      (!desktop && (host.startsWith('desktop:') || !/^[a-fA-F0-9]{8}(?:-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$/.test(thread)))) { throw new Error('通知聊天地址无效'); }
    return GatewayUrl.origin(base) + '/#' + encodeURIComponent(thread).replace(/~/g, '%7E') + '~' + encodeURIComponent(host).replace(/~/g, '%7E');
  }

  static offlineTarget(base: string, session: string): string[] {
    const fields = JSON.parse(session) as string[];
    if (!Array.isArray(fields) || fields.length !== 3 || !fields.every((part: string) => typeof part === 'string')) {
      throw new Error('无效会话');
    }
    const provider = fields[0], host = fields[1], id = fields[2];
    const query = '?mode=recent&indexOnly=1&limit=1';
    if (/^(?:claude|deepseek)(?::[a-f0-9]{32})?$|^(?:zcode|antigravity)$/.test(provider)) {
      const family = provider.split(':')[0];
      const entry = family === provider ? '' : '&entry=' + encodeURIComponent(provider);
      return [GatewayUrl.chat(base, id, 'desktop:' + provider),
        '/api/desktop-sessions/' + family + '/sync' + query + '&sessionId=' + encodeURIComponent(id) + entry];
    }
    if ((provider !== 'codex' && provider !== 'wsl') || host.startsWith('desktop:')) { throw new Error('无效会话'); }
    return [GatewayUrl.chat(base, id, host), '/api/sessions/' + encodeURIComponent(id) + '/sync' + query + '&host=' + encodeURIComponent(host)];
  }

  static withAnchor(target: string, anchor: Record<string, Object | null> | null): string {
    const key = anchor?.['key'], offset = anchor?.['offset'], at = target.indexOf('#');
    if (!anchor || at < 0 || typeof key !== 'string' || !/^[A-Za-z0-9_-]{1,128}$/.test(key) ||
      typeof offset !== 'number' || !Number.isFinite(offset) || Math.abs(offset) > 100000) { return target; }
    const position: Record<string, Object | null> = { 'key': key, 'offset': offset };
    const turn = anchor['turnId'], question = anchor['questionKey'];
    if (typeof turn === 'string' && turn.length > 0 && turn.length <= 512) { position['turnId'] = turn; }
    if (typeof question === 'string' && /^[A-Za-z0-9_-]{1,128}$/.test(question)) { position['questionKey'] = question; }
    return target.slice(0, at) + '?offlineAnchor=' + encodeURIComponent(JSON.stringify(position)) + target.slice(at);
  }

  static passwordLogin(base: string, requested: string): string {
    if (GatewayUrl.origin(base) !== base || base.endsWith('.cloud.codexbridge.invalid') ||
      !GatewayUrl.sameOrigin(requested, base)) { throw new Error('聊天链接无效'); }
    const fragment = GatewayUrl.parse(requested).hash;
    return base + '/?login=password' + (/^#(?:pair=|cmb-cloud=)/.test(fragment) ? '' : fragment);
  }

  static sameOrigin(value: string, base: string): boolean {
    try {
      const parsed = GatewayUrl.parse(value);
      const expected = GatewayUrl.parse(base);
      const rawPath = value.replace(/^https?:\/\/[^/]+/i, '').split(/[?#]/)[0];
      if (/%|(?:^|\/)\.{1,2}(?:\/|$)/.test(rawPath)) { return false; }
      const prefix = expected.pathname.replace(/\/$/, '');
      return parsed.origin === expected.origin && (parsed.pathname === prefix || parsed.pathname.startsWith(prefix + '/'));
    } catch { return false; }
  }
}
