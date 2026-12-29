import { util } from '@kit.ArkTS';
import { Digest } from './Digest';

/** Same appMessageId for Push Kit and authenticated inbox catch-up (24h OS dedupe). */
export class PushIdentity {
  static async route(source: string): Promise<string> {
    return Digest.sha256(new util.TextEncoder().encodeInto(source));
  }
  static async message(route: string, stream: string, sequence: number): Promise<string> {
    return Digest.sha256(new util.TextEncoder().encodeInto(route + ':' + stream + ':' + sequence));
  }
}
