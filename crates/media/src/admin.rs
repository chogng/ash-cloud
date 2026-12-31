//! Loopback administration. Do not wake a dormant child during inspection.
use super::*;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;

pub struct Usage {
    pub room: String,
    pub connected: u32,
    pub created: i64,
}

impl Media {
    pub async fn usage(&self) -> Result<Vec<Usage>> {
        ensure!(
            self.local.is_none() || self.running() == Some(true),
            "Managed media is offline"
        );
        Ok(self
            .rooms
            .list_rooms(vec![])
            .await?
            .into_iter()
            .map(|room| Usage {
                room: room.name,
                connected: room.num_participants,
                created: if room.creation_time_ms > 0 {
                    room.creation_time_ms
                } else {
                    room.creation_time.saturating_mul(1000)
                },
            })
            .collect())
    }

    pub async fn diagnostics(&self) -> Value {
        let started = Instant::now();
        let rooms = self.usage().await.ok();
        let running = self.running();
        let state = if rooms.is_some() {
            "online"
        } else if self.local.is_some() && running == Some(false) {
            "stopped"
        } else {
            "unavailable"
        };
        json!({"state":state,"mode":self.mode(),"running":running,"signal":self.signal,
            "api":self.endpoint,"latency":rooms.as_ref().map(|_|(started.elapsed().as_secs_f64()*10000.0).round()/10.0),
            "rooms":rooms.as_ref().map(Vec::len),
            "participants":rooms.as_ref().map(|r|r.iter().map(|u|u64::from(u.connected)).sum::<u64>())})
    }

    pub fn set_always(&self, value: bool) {
        if let Some(local) = &self.local {
            local.always.store(value, Ordering::Release);
        }
    }

    pub async fn control(&self, restart: bool) -> Result<()> {
        let local = self.local.as_ref().context("External media")?;
        if restart {
            let mut slot = local.child.lock().await;
            let child = slot.as_mut().context("No managed child")?;
            ensure!(child.try_wait()?.is_none(), "Child exited");
            // Fail closed if the API is unavailable. Empty rooms may still be joining.
            ensure!(
                self.rooms.list_rooms(vec![]).await?.is_empty(),
                "Room in use"
            );
            child.kill().await?;
            *slot = None;
        }
        local.start().await
    }
}
