//! Lucerna's own two identities. Windows needs no registration for them: an
//! access entry and a token may name any well-formed identity.

use sha1::{Digest as _, Sha1};

/// Every limited game carries it: read access to the shared game files, and
/// the identity the closed folders name.
pub const COMMON: &str = "S-1-5-21-770553541-1299894963-2482002476-7001";

/// The identity of one instance, from its `uid`: a folder rename keeps it.
pub fn of_instance(uid: &str) -> String {
    let h = Sha1::digest(format!("lucerna-instance:{uid}").as_bytes());
    let n = |i: usize| u32::from_be_bytes([h[i], h[i + 1], h[i + 2], h[i + 3]]);
    format!(
        "S-1-5-21-{}-{}-{}-{}",
        n(0),
        n(4),
        n(8),
        100_000 + n(12) % 1_000_000_000
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_and_distinct() {
        assert_eq!(of_instance("a"), of_instance("a"));
        assert_ne!(of_instance("a"), of_instance("b"));
        assert_ne!(of_instance(""), COMMON);
    }
}
