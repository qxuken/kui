//! Parsing is pure. No lookup occurs until a device or an invitation
//! identifies the intended host, port and pinned certificate.
use super::*;

#[derive(Debug, Clone)]
pub(super) enum Authority {
    Numeric(SocketAddr),
    Dns(String, u16),
}
impl Authority {
    pub(super) fn parse(value: &str) -> io::Result<Self> {
        let value = value.strip_suffix('/').unwrap_or(value);
        let invalid = || bad("expected a private IPv4 address or DNS name and port");
        let (host, port) = value.split_once(':').ok_or_else(invalid)?;
        let n = port.parse::<u16>().map_err(|_| invalid())?;
        if n == 0 || n.to_string() != port {
            return Err(invalid());
        }
        if let Ok(addr) = value.parse::<SocketAddr>() {
            if auth::lan(addr) && value == addr.to_string() {
                return Ok(Self::Numeric(addr));
            }
            return Err(invalid());
        }
        let host = host.to_ascii_lowercase();
        // Exclude numeric shorthand and hexadecimal IPv4 aliases interpreted
        // by some system resolvers. Accept ASCII DNS labels only.
        if host.len() > 253
            || host.split('.').any(|label| {
                label.is_empty()
                    || label.len() > 63
                    || label.starts_with('-')
                    || label.ends_with('-')
                    || !label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || host.split('.').all(|s| {
                s.bytes().all(|b| b.is_ascii_digit())
                    || s.strip_prefix("0x")
                        .is_some_and(|v| v.bytes().all(|b| b.is_ascii_hexdigit()))
            })
        {
            return Err(invalid());
        }
        Ok(Self::Dns(host, n))
    }
    pub(super) fn name(&self) -> String {
        match self {
            Self::Numeric(a) => a.to_string(),
            Self::Dns(h, p) => format!("{h}:{p}"),
        }
    }
    pub(super) fn matches(&self, addr: SocketAddr, host: Option<&str>) -> bool {
        auth::lan(addr)
            && match self {
                Self::Numeric(a) => *a == addr && host.is_none(),
                Self::Dns(h, p) => *p == addr.port() && Some(h.as_str()) == host,
            }
    }
}

pub fn desktop_url(input: &str) -> Result<String, String> {
    let (scheme, authority) = input.split_once("://").ok_or("expected kui://HOST:PORT")?;
    if !scheme.eq_ignore_ascii_case("kui") {
        return Err("expected kui://HOST:PORT".into());
    }
    if authority.contains("#wss=") {
        let (host, pin) = web::parse(authority).map_err(|e| e.to_string())?;
        return Ok(format!("kui://{host}:443#wss={pin}"));
    }
    if authority.contains('#') {
        let (a, pin) = visitor::parse(authority).map_err(|e| e.to_string())?;
        return Ok(format!("kui://{}#sha256={pin}", a.name()));
    }
    Authority::parse(authority)
        .map(|a| format!("kui://{}", a.name()))
        .map_err(|e| e.to_string())
}

fn choose(addr: SocketAddr, answers: impl Iterator<Item = SocketAddr>) -> io::Result<SocketAddr> {
    let mut eligible = answers.filter(|a| {
        auth::lan(*a) && a.port() == addr.port() && a.ip().is_loopback() == addr.ip().is_loopback()
    });
    let first = eligible
        .next()
        .ok_or_else(|| bad("no matching private IPv4 address"))?;
    Ok(eligible.find(|a| *a == addr).unwrap_or(first))
}

pub(super) async fn resolve(host: Option<&str>, addr: SocketAddr) -> io::Result<SocketAddr> {
    let Some(host) = host else { return Ok(addr) };
    Ok(lookup(host, addr, false).await?[0])
}
pub(super) async fn lookup(
    host: &str,
    addr: SocketAddr,
    public: bool,
) -> io::Result<Vec<SocketAddr>> {
    // Bound outstanding system lookups even if the dial times out. A
    // non-cancellable OS resolver must not keep the UI or runtime alive.
    static LIMIT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let permit = LIMIT.try_acquire().map_err(bad)?;
    let (send, recv) = tokio::sync::oneshot::channel();
    let host = if public {
        format!("{host}.")
    } else {
        host.to_owned()
    };
    std::thread::Builder::new()
        .name("kui-dns".into())
        .spawn(move || {
            use std::net::ToSocketAddrs;
            let _permit = permit;
            let answer = (host.as_str(), addr.port())
                .to_socket_addrs()
                .and_then(|list| {
                    if !public {
                        return choose(addr, list).map(|one| vec![one]);
                    }
                    let mut candidates = Vec::new();
                    for answer in list.filter(|a| a.port() == addr.port() && web::public(*a)) {
                        if !candidates.contains(&answer) {
                            candidates.push(answer)
                        }
                        if candidates.len() == 3 {
                            break;
                        }
                    }
                    if candidates.is_empty() {
                        Err(bad("no public IPv4 address"))
                    } else {
                        Ok(candidates)
                    }
                });
            let _ = send.send(answer);
        })?;
    recv.await.map_err(bad)?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn external_links_are_only_explicit_server_addresses() {
        assert_eq!(
            desktop_url("KUI://Chat.Example:443/").unwrap(),
            "kui://chat.example:443"
        );
        for value in [
            "studio",
            "127.1:4",
            "0x7f.1:4",
            "1.2.3.4:4",
            "01.02.03.4:4",
            "a:0",
            "a:04",
            "a:65536",
            "a:4//",
            "a:4/x",
            "a:4?key",
            "a:4#b",
            "me@host:4",
            "chat%2Elan:4",
            "a..b:4",
            "-a:4",
            "a.:4",
            "[::1]:4",
            "a:4\n",
        ] {
            assert!(desktop_url(&format!("kui://{value}")).is_err(), "{value:?}");
        }
    }
    #[test]
    fn visitor_link_has_one_canonical_pin() {
        let pin = "ab".repeat(32);
        let url = format!("kui://shop.lan:4#sha256={pin}");
        assert_eq!(
            desktop_url(&format!("KUI://Shop.LAN:4/#sha256={pin}")).unwrap(),
            url
        );
        for bad in [
            url[..url.len() - 1].to_owned(),
            format!("{url}f"),
            format!("{url}?extra"),
            url.to_uppercase(),
        ] {
            assert!(desktop_url(&bad).is_err());
        }
    }
    #[test]
    fn dns_cannot_cross_network_class_or_select_a_different_port() {
        let a = "192.168.2.1:4".parse().unwrap();
        let b = "10.0.0.1:4".parse().unwrap();
        assert_eq!(choose(a, [b, a].into_iter()).unwrap(), a);
        assert_eq!(choose(a, [b].into_iter()).unwrap(), b);
        for s in ["1.1.1.1:4", "127.0.0.1:4", "[::1]:4", "10.0.0.1:5"] {
            assert!(choose(a, [s.parse().unwrap()].into_iter()).is_err());
        }
    }
}
