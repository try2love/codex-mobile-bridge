use anyhow::Result;
use bridge_domain::cli_release::{Item, Request, Scope, Status, Target};

pub use bridge_domain::cli_release::Reservation;

pub trait ReleaseLedger: Send + Sync {
    fn history(&self, scope: Scope) -> Result<Vec<Item>>;
    fn reserve_release(
        &self,
        scope: Scope,
        request: &Request,
        current: &[Target],
    ) -> Result<Reservation>;
    fn transition(&self, scope: Scope, item: Item, status: Status) -> Result<bool>;
}
