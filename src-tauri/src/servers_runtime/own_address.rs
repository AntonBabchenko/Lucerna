//! Is the address a game joined one of the user's own servers? Pure: the caller
//! reads the ports and this computer's addresses.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub port: u16,
    pub running: bool,
}

/// `localhost`, `127.0.0.0/8` and `::1`, as the game prints them.
pub fn is_loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The own server behind `host:port`. `lan` is this computer's LAN addresses, or
/// empty when they could not be read: then only loopback counts. Of several
/// servers on one port the single running one is meant; otherwise none is, since
/// naming one would be a guess.
pub fn pick<'a>(
    host: &str,
    port: u16,
    lan: &[String],
    candidates: &'a [Candidate],
) -> Option<&'a Candidate> {
    if !is_loopback(host) && !lan.iter().any(|ip| ip == host) {
        return None;
    }
    let on_port: Vec<&Candidate> = candidates.iter().filter(|c| c.port == port).collect();
    if let [only] = on_port[..] {
        return Some(only);
    }
    let mut running = on_port.into_iter().filter(|c| c.running);
    let first = running.next();
    first.filter(|_| running.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(id: &str, port: u16, running: bool) -> Candidate {
        Candidate {
            id: id.into(),
            name: id.into(),
            port,
            running,
        }
    }

    fn picked(host: &str, port: u16, lan: &[&str], c: &[Candidate]) -> Option<String> {
        let lan: Vec<String> = lan.iter().map(|s| s.to_string()).collect();
        pick(host, port, &lan, c).map(|c| c.id.clone())
    }

    #[test]
    fn only_this_computers_addresses_are_own() {
        let c = [server("a", 25565, false)];
        for host in ["localhost", "127.0.0.1", "127.0.0.2", "::1", "[::1]"] {
            assert_eq!(picked(host, 25565, &[], &c).as_deref(), Some("a"), "{host}");
        }
        assert_eq!(
            picked("192.168.1.5", 25565, &["192.168.1.5"], &c).as_deref(),
            Some("a")
        );
        assert_eq!(picked("192.168.1.6", 25565, &["192.168.1.5"], &c), None);
        assert_eq!(
            picked("play.example.org", 25565, &["192.168.1.5"], &c),
            None
        );
        assert_eq!(picked("localhost", 25566, &[], &c), None);
    }

    #[test]
    fn of_several_on_one_port_only_a_single_running_one_is_meant() {
        let at = |a, b| picked("localhost", 1, &[], &[server("a", 1, a), server("b", 1, b)]);
        assert_eq!(at(false, true).as_deref(), Some("b"));
        assert_eq!(at(false, false), None);
        assert_eq!(at(true, true), None);
    }
}
