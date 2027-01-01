use super::{Journal, open_connection};
use anyhow::{Context, Result, ensure};
use bridge_app::cli_release::{ReleaseLedger, Reservation};
use bridge_domain::cli_release::{Item, Mode, Provider, Request, Scope, Status, Target};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::collections::HashSet;
use uuid::Uuid;

fn decoded(scope: Scope, instance: String, data: String) -> Result<Item> {
    let mut item: Item = serde_json::from_str(&data)?;
    if instance != scope.instance.to_string()
        && matches!(item.status, Status::Waiting | Status::Releasing)
    {
        item.status = Status::Unknown;
    }
    Ok(item)
}

fn previous_control(db: &Connection, scope: Scope, key: Uuid) -> Result<Option<Item>> {
    db.query_row(
        "SELECT instance,item FROM cli_releases WHERE profile=?1 AND connection=?2
         AND json_extract(item,'$.mode') != 'check' ORDER BY rowid DESC LIMIT 1",
        params![scope.profile, key.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()?
    .map(|(instance, data)| decoded(scope, instance, data))
    .transpose()
}

fn replace(db: &Connection, scope: Scope, item: Item, status: Status) -> Result<bool> {
    let changed = db.execute(
        "UPDATE cli_releases SET item=?1 WHERE profile=?2 AND request=?3 AND connection=?4
         AND instance=?5 AND item=?6",
        params![
            serde_json::to_string(&Item { status, ..item })?,
            scope.profile,
            item.request.to_string(),
            item.target.key.to_string(),
            scope.instance.to_string(),
            serde_json::to_string(&item)?
        ],
    )?;
    Ok(changed == 1)
}

fn ensure_no_uncertain_write(db: &Connection, provider: Provider, thread: Uuid) -> Result<()> {
    let query = match provider {
        Provider::Codex => {
            "SELECT EXISTS(SELECT 1 FROM receipts WHERE host='local' AND thread=?1
         AND outcome NOT IN ('accepted','rejected'))"
        }
        Provider::Claude => {
            "SELECT EXISTS(SELECT 1 FROM claude_operations WHERE session=?1
         AND outcome='unknown') OR EXISTS(SELECT 1 FROM creation_receipts WHERE request=?1
         AND state!='complete')"
        }
    };
    let blocked: bool = db.query_row(query, [thread.to_string()], |row| row.get(0))?;
    ensure!(!blocked, "此会话仍有未确认的写入");
    Ok(())
}

impl ReleaseLedger for Journal {
    fn history(&self, scope: Scope) -> Result<Vec<Item>> {
        let db = open_connection(&self.0)?;
        let mut query = db.prepare(
            "SELECT instance,item FROM cli_releases WHERE profile=?1 AND request IN
             (SELECT request FROM cli_releases WHERE profile=?1 GROUP BY request
              ORDER BY max(rowid) DESC LIMIT 100) ORDER BY rowid",
        )?;
        let mut rows = query.query([scope.profile])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            items.push(decoded(scope, row.get(0)?, row.get(1)?)?);
        }
        Ok(items)
    }

    fn reserve_release(
        &self,
        scope: Scope,
        request: &Request,
        current: &[Target],
    ) -> Result<Reservation> {
        let mut unique = HashSet::new();
        ensure!(
            !request.id.is_nil()
                && (1..=64).contains(&request.connections.len())
                && request
                    .connections
                    .iter()
                    .all(|id| !id.is_nil() && unique.insert(*id)),
            "请选择有效的 CLI 连接"
        );
        let mut db = open_connection(&self.0)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut items = Vec::new();
        {
            let mut query = tx.prepare(
                "SELECT instance,item FROM cli_releases WHERE profile=?1 AND request=?2 ORDER BY rowid",
            )?;
            let mut rows = query.query(params![scope.profile, request.id.to_string()])?;
            while let Some(row) = rows.next()? {
                items.push(decoded(scope, row.get(0)?, row.get(1)?)?);
            }
        }
        if !items.is_empty() {
            ensure!(
                items.iter().all(|item| item.mode == request.mode)
                    && items
                        .iter()
                        .map(|item| item.target.key)
                        .eq(request.connections.iter().copied()),
                "释放请求已绑定其他操作"
            );
            return Ok(Reservation::Existing(items));
        }
        for &key in &request.connections {
            let previous = previous_control(&tx, scope, key)?;
            let (target, observes) = if request.mode == Mode::Check {
                let last = previous.context("没有可核对的释放记录")?;
                ensure!(
                    matches!(last.status, Status::Detached | Status::Unknown),
                    "释放结果无需核对"
                );
                (last.target, Some((last.request, last.status)))
            } else {
                let target = current
                    .iter()
                    .find(|target| target.key == key)
                    .context("原 CLI 连接已变化")?;
                if let Some(last) = previous {
                    if last.status == Status::Waiting && request.mode == Mode::Stop {
                        ensure!(
                            replace(&tx, scope, last, Status::Superseded)?,
                            "等待操作已变化"
                        );
                    } else {
                        ensure!(last.status == Status::Failed, "已有释放请求，请核对结果");
                    }
                }
                ensure_no_uncertain_write(&tx, scope.provider, target.thread)?;
                (*target, None)
            };
            let item = Item {
                request: request.id,
                mode: request.mode,
                target,
                status: Status::Waiting,
                observes,
            };
            tx.execute(
                "INSERT INTO cli_releases(profile,request,connection,instance,item) VALUES(?1,?2,?3,?4,?5)",
                params![scope.profile, request.id.to_string(), key.to_string(),
                    scope.instance.to_string(), serde_json::to_string(&item)?],
            )?;
            items.push(item);
        }
        tx.commit()?;
        Ok(Reservation::New(items))
    }

    fn transition(&self, scope: Scope, item: Item, status: Status) -> Result<bool> {
        let mut db = open_connection(&self.0)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if status == Status::Releasing {
            ensure_no_uncertain_write(&tx, scope.provider, item.target.thread)?;
        }
        let changed = replace(&tx, scope, item, status)?;
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Directory;
    use std::sync::Arc;

    fn target() -> Target {
        Target {
            key: Uuid::new_v4(),
            thread: Uuid::new_v4(),
            binding: [7; 32],
        }
    }

    fn request(mode: Mode, target: Target) -> Request {
        Request {
            id: Uuid::new_v4(),
            mode,
            connections: vec![target.key],
        }
    }

    #[test]
    fn a_release_claim_binds_the_entire_selection_and_generation_across_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = Directory::open(temp.path().join("profile"))?;
        let ledger = Arc::new(Journal::open(&dir)?);
        let scope = Scope {
            provider: Provider::Codex,
            profile: [3; 32],
            instance: Uuid::new_v4(),
        };
        let selected = target();
        let mut batch = request(Mode::Wait, selected);
        batch.connections.push(Uuid::new_v4());
        assert!(ledger.reserve_release(scope, &batch, &[selected]).is_err());
        assert!(ledger.history(scope)?.is_empty());
        batch.connections.pop();
        let request = Arc::new(batch);
        let mut workers = Vec::new();
        for _ in 0..4 {
            let ledger = ledger.clone();
            let request = request.clone();
            workers.push(std::thread::spawn(move || {
                ledger.reserve_release(scope, &request, &[selected])
            }));
        }
        let mut winners = 0;
        for worker in workers {
            if matches!(worker.join().unwrap()?, Reservation::New(_)) {
                winners += 1;
            }
        }
        assert_eq!(winners, 1);
        let current = ledger.history(scope)?[0];
        assert!(ledger.transition(scope, current, Status::Releasing)?);
        assert!(!ledger.transition(scope, current, Status::Releasing)?);
        let new_scope = Scope {
            instance: Uuid::new_v4(),
            ..scope
        };
        let reopened = Journal::open(&dir)?;
        let Reservation::Existing(rows) = reopened.reserve_release(new_scope, &request, &[])?
        else {
            panic!("replayed release")
        };
        assert_eq!(rows[0].status, Status::Unknown);
        let wrong_intent = Request {
            id: request.id,
            mode: Mode::Stop,
            connections: request.connections.clone(),
        };
        assert!(
            reopened
                .reserve_release(new_scope, &wrong_intent, &[selected])
                .is_err()
        );
        assert!(
            reopened
                .history(Scope {
                    profile: [2; 32],
                    ..scope
                })?
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn only_a_waiting_release_can_be_upgraded_and_checks_never_claim_control() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let ledger = Journal::open(&Directory::open(temp.path().join("profile"))?)?;
        let scope = Scope {
            provider: Provider::Codex,
            profile: [3; 32],
            instance: Uuid::new_v4(),
        };
        let selected = target();
        let wait = request(Mode::Wait, selected);
        let stop = request(Mode::Stop, selected);
        ledger.reserve_release(scope, &wait, &[selected])?;
        let waiting = ledger.history(scope)?[0];
        assert!(
            ledger
                .reserve_release(scope, &request(Mode::Wait, selected), &[selected])
                .is_err()
        );
        ledger.reserve_release(scope, &stop, &[selected])?;
        assert!(!ledger.transition(scope, waiting, Status::Releasing)?);
        let rows = ledger.history(scope)?;
        assert_eq!(rows[0].status, Status::Superseded);
        assert!(ledger.transition(scope, rows[1], Status::Releasing)?);
        assert!(
            ledger
                .reserve_release(scope, &request(Mode::Stop, selected), &[selected])
                .is_err()
        );
        let releasing = ledger.history(scope)?[1];
        assert!(ledger.transition(scope, releasing, Status::Detached)?);
        let check = request(Mode::Check, selected);
        let Reservation::New(rows) = ledger.reserve_release(scope, &check, &[])? else {
            panic!("missing check")
        };
        assert_eq!(rows[0].observes, Some((stop.id, Status::Detached)));
        assert_eq!(rows[0].target, selected);
        assert!(ledger.transition(scope, rows[0], Status::Released)?);
        let replacement = Target {
            key: Uuid::new_v4(),
            ..selected
        };
        assert!(
            ledger
                .reserve_release(scope, &request(Mode::Stop, selected), &[replacement])
                .is_err()
        );
        assert!(matches!(
            ledger.reserve_release(scope, &request(Mode::Wait, replacement), &[replacement])?,
            Reservation::New(_)
        ));
        Ok(())
    }
}
