import { bundleManager } from '@kit.AbilityKit';
interface DiagnosticRow { timeMs: number; stage: string; state: string; elapsedMs: number; }
export class CloudDiagnostics {
  static enabled: boolean = false;
  private static rows: DiagnosticRow[] = [];
  static initialize(): boolean {
    const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
    CloudDiagnostics.enabled = info.name.endsWith('.reviewtest'); return CloudDiagnostics.enabled;
  }
  static record(stage: string, state: string, started: number = 0): void {
    if (!CloudDiagnostics.enabled) { return; }
    CloudDiagnostics.rows.push({ timeMs: Date.now(), stage, state, elapsedMs: started ? Math.max(0, Date.now() - started) : 0 });
    if (CloudDiagnostics.rows.length > 256) { CloudDiagnostics.rows.shift(); }
  }
  private static lines(rows: DiagnosticRow[]): string {
    return rows.slice(-30).reverse().map(row => new Date(row.timeMs).toISOString() + ' ' + row.stage + ' ' + row.state + ' ms=' + row.elapsedMs).join('\n');
  }
  static text(native: string): string {
    const info = bundleManager.getBundleInfoForSelfSync(bundleManager.BundleFlag.GET_BUNDLE_INFO_DEFAULT);
    let rows: DiagnosticRow[] = [];
    try { rows = JSON.parse(native) as DiagnosticRow[]; } catch {}
    return 'BridgeTestDiag/HarmonyOS ' + info.versionName + ' UTC\n[HarmonyOS] newest first\n' + CloudDiagnostics.lines(CloudDiagnostics.rows) + '\n[Native] newest first\n' + CloudDiagnostics.lines(rows);
  }
}
