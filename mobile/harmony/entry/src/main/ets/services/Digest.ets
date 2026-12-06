import { cryptoFramework } from '@kit.CryptoArchitectureKit';

export class Digest {
  static hex(data: Uint8Array): string { return Array.from(data).map(value => value.toString(16).padStart(2, '0')).join(''); }
  static async hmac(key: Uint8Array, message: Uint8Array): Promise<string> {
    const secret = await cryptoFramework.createSymKeyGenerator('HMAC').convertKey({ data: key });
    const mac = cryptoFramework.createMac('SHA256'); await mac.init(secret); await mac.update({ data: message });
    return Digest.hex((await mac.doFinal()).data);
  }
  static equal(a: string, b: string): boolean {
    if (a.length !== b.length) { return false; }
    let difference = 0; for (let i = 0; i < a.length; i++) { difference |= a.charCodeAt(i) ^ b.charCodeAt(i); } return difference === 0;
  }
  static async sha256(data: Uint8Array): Promise<string> {
    const digest = cryptoFramework.createMd('SHA256'); await digest.update({ data }); return Digest.hex((await digest.digest()).data);
  }
}
