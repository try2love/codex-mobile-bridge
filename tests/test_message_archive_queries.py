"""The native first-screen SQL must stay indexed as saved history grows."""
import re
import sqlite3
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class MessageArchiveQueries(unittest.TestCase):
    def test_retained_storage_measures_payload_per_account(self):
        swift = (ROOT / 'mobile/ios/BridgePreview/OfflineArchive.swift').read_text(encoding='utf-8')
        java = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/OfflineArchive.java').read_text(encoding='utf-8')
        schema = [s for s in swift.splitlines() if s.strip().startswith('CREATE ') and 'IF NOT EXISTS' in s]
        ios = swift.split('func summary(', 1)[1].split('let bytes = try rows("""', 1)[1].split('"""', 1)[0]
        android = ''.join(re.findall(r'"([^"]+)"', java.split('long bytes=DatabaseUtils.longForQuery(db,', 1)[1].split(',new String[]', 1)[0]))
        with sqlite3.connect(':memory:') as db:
            db.executescript('\n'.join(schema))
            db.execute("INSERT INTO turns VALUES(1,'s','t',1,'旧',0)")
            db.execute("INSERT INTO archive_records VALUES(1,'s','a','t',1,0,1,'v',1,'abc',3)")
            db.execute("INSERT INTO archive_parts VALUES(1,'s','a',0,'v','图📁')")
            db.execute("INSERT INTO archive_patches VALUES(1,'s','a',0,0,'v','+图')")
            db.executemany("INSERT INTO transfer_chunks VALUES(1,'v',?,?)", [(0, b'abc'), (1, b'd')])
            db.execute("INSERT INTO transfer_chunks VALUES(2,'v',0,zeroblob(1048576))")
            for query in (ios, android):
                self.assertEqual(db.execute(query, (1,) * 5).fetchone(), (21,))
                self.assertEqual(db.execute(query, (2,) * 5).fetchone(), (1048576,))
                self.assertEqual(db.execute(query, (3,) * 5).fetchone(), (0,))

    def test_native_schema_and_bounded_recent_lookup(self):
        swift = (ROOT / 'mobile/ios/BridgePreview/OfflineArchive.swift').read_text(encoding='utf-8')
        java = (ROOT / 'mobile/android/src/io/github/try2love/codexbridge/OfflineArchive.java').read_text(encoding='utf-8')
        schema = [line.strip() for line in swift.splitlines()
                  if line.strip().startswith('CREATE ') and 'IF NOT EXISTS' in line]
        names = ('archive_records', 'archive_parts', 'archive_patches', 'archive_deleted', 'turns_recent', 'turns_legacy')
        records = {line for line in schema if any(name in line for name in names)}
        android = set(re.findall(r'db.execSQL\("(CREATE (?:TABLE|INDEX) IF NOT EXISTS [^"\n]+)"\);', java))
        self.assertEqual(records, android)
        # Execute the production query with its recent-page filter and ordering.
        query = swift.split('let candidates=try rows("""', 1)[1].split('"""+filter', 1)[0]
        query += ' AND r.visible=1 ORDER BY r.asked DESC,r.turn DESC,r.position DESC,r.key DESC LIMIT 41'
        with sqlite3.connect(':memory:') as db:
            db.executescript('\n'.join(schema))
            db.execute("INSERT INTO accounts VALUES(1,'g','i','n','valid',0,0,0)")
            db.execute("INSERT INTO sessions VALUES(1,'s','s',1,1,0)")
            costs = []
            start = 0
            for count in (100, 10000):
                for i in range(start, count):
                    turn = f'{i:06}'
                    db.execute('INSERT INTO turns VALUES(1,?,?,?,NULL,0)', ('s', turn, i))
                    db.execute('INSERT INTO archive_records VALUES(1,?,?,?,?,?,1,?,1,?,1)',
                               ('s', turn, turn, i, 0, 'v', '{}'))
                steps = [0]
                def tick():
                    steps[0] += 1
                    return 0
                db.set_progress_handler(tick, 1)
                self.assertEqual(len(db.execute(query, (1, 's', 0)).fetchall()), 41)
                db.set_progress_handler(None, 0)
                costs.append(steps[0])
                start = count
            self.assertLessEqual(costs[1], costs[0] * 1.1, costs)
            plan = db.execute('EXPLAIN QUERY PLAN ' + query, (1, 's', 0)).fetchall()
            self.assertTrue(any('archive_recent' in row[3] for row in plan), plan)
            self.assertFalse(any('TEMP B-TREE' in row[3] for row in plan), plan)


if __name__ == '__main__':
    unittest.main()
