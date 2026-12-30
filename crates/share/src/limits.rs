use crate::{Error, Result};
use ash_cloud_storage::now;
use std::{collections::HashMap, net::IpAddr, sync::Mutex};

#[derive(Default)]
pub struct WriteLimits(Mutex<HashMap<IpAddr, (i64, u32)>>);
impl WriteLimits {
    pub fn check(&self, peer: IpAddr) -> Result<()> {
        self.check_at(peer, now())
    }
    pub(super) fn check_at(&self, peer: IpAddr, time: i64) -> Result<()> {
        let minute = time / 60_000;
        let mut map = self.0.lock().map_err(|_| Error::Unavailable)?;
        map.retain(|_, (m, _)| *m == minute);
        let (_, count) = map.entry(peer).or_insert((minute, 0));
        if *count >= 60 {
            return Err(Error::RateLimit);
        }
        *count += 1;
        Ok(())
    }
}
