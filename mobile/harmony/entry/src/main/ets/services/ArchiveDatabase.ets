import { common } from '@kit.AbilityKit';
import { relationalStore } from '@kit.ArkData';

export type ArchiveValue = string | number | Uint8Array | null;
export interface ArchiveDatabase {
  run(sql: string, values?: ArchiveValue[]): Promise<void>;
  rows(sql: string, values?: ArchiveValue[]): Promise<ArchiveValue[][]>;
}

export class RdbArchiveDatabase implements ArchiveDatabase {
  private store: relationalStore.RdbStore | undefined = undefined;
  private transaction: relationalStore.Transaction | undefined = undefined;
  async init(context: common.Context): Promise<void> {
    this.store = await relationalStore.getRdbStore(context, {
      name: 'offline-archive.db', securityLevel: relationalStore.SecurityLevel.S3, encrypt: true
    });
  }
  async run(sql: string, values: ArchiveValue[] = []): Promise<void> {
    if (!this.store) { throw new Error('离线存储尚未就绪'); }
    if (sql === 'BEGIN') {
      if (this.transaction) { throw new Error('离线存储事务尚未结束'); }
      this.transaction = await this.store.createTransaction();
    } else if (sql === 'COMMIT' || sql === 'ROLLBACK') {
      if (!this.transaction) { throw new Error('离线存储事务尚未开始'); }
      if (sql === 'COMMIT') { await this.transaction.commit(); }
      else { await this.transaction.rollback(); }
      this.transaction = undefined;
    }
    else if (this.transaction) { await this.transaction.execute(sql, values); }
    else { await this.store.executeSql(sql, values); }
  }
  async rows(sql: string, values: ArchiveValue[] = []): Promise<ArchiveValue[][]> {
    if (!this.store) { throw new Error('离线存储尚未就绪'); }
    // Ordinary RdbStore queries use a separate read connection and cannot see pending writes.
    const result = await (this.transaction || this.store).querySql(sql, values);
    const rows: ArchiveValue[][] = [];
    try {
      while (result.goToNextRow()) {
        const row: ArchiveValue[] = [];
        for (let index = 0; index < result.columnCount; index++) { row.push(result.getValue(index) as ArchiveValue); }
        rows.push(row);
      }
    } finally { result.close(); }
    return rows;
  }
}
