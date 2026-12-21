//! A single bounded diagnostic subscription per owner, including on a
//! multi-address bus. The last receiver releases the owner's diagnostic slot.

use super::session::Live;
use crate::{observability::DiagnosticEvent, Result};
use tokio::sync::{broadcast, Mutex};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Update {
    Event(DiagnosticEvent),
    Gap,
}

pub(super) struct Receiver {
    pub generation: Uuid,
    inner: broadcast::Receiver<Update>,
}

impl Receiver {
    pub async fn recv(&mut self) -> Option<Update> {
        match self.inner.recv().await {
            Ok(update) => Some(update),
            Err(broadcast::error::RecvError::Lagged(_)) => Some(Update::Gap),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Events(Mutex<Option<(Uuid, broadcast::WeakSender<Update>)>>);

impl Events {
    pub async fn subscribe(&self, live: &Live) -> Result<Receiver> {
        let mut slot = self.0.lock().await;
        if let Some((generation, weak)) = &*slot {
            if *generation == live.generation {
                if let Some(tx) = weak.upgrade().filter(|tx| tx.receiver_count() > 0) {
                    return Ok(Receiver {
                        generation: live.generation,
                        inner: tx.subscribe(),
                    });
                }
            }
        }
        let capacity = crate::observability::DiagnosticCapacity::MAX;
        let stream = live.owner().subscribe_diagnostics(capacity).await?;
        let (tx, rx) = broadcast::channel(usize::from(capacity.value()));
        *slot = Some((live.generation, tx.downgrade()));
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    biased;
                    _ = tx.closed() => break,
                    event = stream.recv_async() => {
                        let Ok(event) = event else { break };
                        if tx.send(Update::Event(event)).is_err() {
                            break;
                        }
                        if stream.take_gap() {
                            let _ = tx.send(Update::Gap);
                        }
                    }
                }
            }
        });
        Ok(Receiver {
            generation: live.generation,
            inner: rx,
        })
    }
}
