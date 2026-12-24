//! Proof that an address receives what is sent to it, without keeping anything about it.

use std::{hash::Hasher, net::SocketAddr, time::Duration};

use siphasher::sip::SipHasher24;

/// A cookie works for at least this long, and less than twice as long.
pub(crate) const LIFETIME: Duration = Duration::from_secs(10);

pub(crate) struct Cookies {
    secret: [u64; 2],
}

impl Cookies {
    pub(crate) fn new(secret: [u64; 2]) -> Self {
        Self { secret }
    }

    pub(crate) fn make(&self, now: Duration, address: SocketAddr) -> u64 {
        self.of(period(now), address)
    }

    pub(crate) fn accepts(&self, now: Duration, address: SocketAddr, cookie: u64) -> bool {
        let now = period(now);
        [now, now.saturating_sub(1)]
            .into_iter()
            .any(|period| self.of(period, address) == cookie)
    }

    fn of(&self, period: u64, address: SocketAddr) -> u64 {
        let [first, second] = self.secret;
        let mut hasher = SipHasher24::new_with_keys(first, second);
        hasher.write_u64(period);
        match address {
            SocketAddr::V4(address) => hasher.write(&address.ip().octets()),
            SocketAddr::V6(address) => hasher.write(&address.ip().octets()),
        }
        hasher.write_u16(address.port());
        hasher.finish()
    }
}

fn period(now: Duration) -> u64 {
    now.as_secs() / LIFETIME.as_secs()
}
