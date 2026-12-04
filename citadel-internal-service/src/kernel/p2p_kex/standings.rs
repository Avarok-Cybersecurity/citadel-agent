//! The standing book (`standing.rs`), kept where the pins are kept (`pins.rs`'s stores). Every
//! change is saved before it enters the book, so nothing is signed, approved or revoked on a
//! standing a crash could lose. One change runs at a time.

use super::pins::PeerKeyStore;
use super::standing::{Standing, StandingBook};
use parking_lot::Mutex;
use std::sync::Arc;

pub(crate) struct DeviceStandings {
    book: Mutex<StandingBook>,
    store: Arc<dyn PeerKeyStore>,
    changing: tokio::sync::Mutex<()>,
}

impl DeviceStandings {
    /// Loads the saved book. One that does not parse is an error: a standing is never
    /// silently forgotten, which would make a certified device sign as an identity.
    pub(crate) async fn load(store: Arc<dyn PeerKeyStore>) -> Result<Arc<Self>, String> {
        let book = match store.load().await? {
            Some(bytes) => StandingBook::decode(&bytes)?,
            None => StandingBook::default(),
        };
        Ok(Arc::new(Self {
            book: Mutex::new(book),
            store,
            changing: tokio::sync::Mutex::new(()),
        }))
    }

    /// `cid`'s standing here; `None` is the first-device rule (`standing::sign`).
    pub(crate) fn get(&self, cid: u64) -> Option<Standing> {
        self.book.lock().get(cid).cloned()
    }

    /// Applies `change` to `cid`'s standing and saves the result before it takes effect.
    /// `change` sees the current standing and returns the next one with what to answer, or an
    /// error that leaves everything as it was.
    pub(crate) async fn change<T, E: From<String>>(
        &self,
        cid: u64,
        change: impl FnOnce(Option<&Standing>) -> Result<(Standing, T), E>,
    ) -> Result<T, E> {
        let _one = self.changing.lock().await;
        let mut next = self.book.lock().clone();
        let (standing, answer) = change(next.get(cid))?;
        next.set(cid, standing);
        self.store.save(next.encode()).await?;
        *self.book.lock() = next;
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "standings_tests.rs"]
mod tests;
