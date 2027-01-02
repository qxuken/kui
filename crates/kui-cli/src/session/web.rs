//! Outer HTTPS transport. WSS carries the existing pinned visitor TLS
//! stream. The gateway sends only the fixed guest preamble upstream.
use super::*;
use futures_util::{SinkExt, StreamExt};
use std::{
    pin::Pin,
    task::{Context, Poll},
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

pub(super) trait Transport:
    tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send
{
}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> Transport for T {}
pub(super) type Socket = Box<dyn Transport>;
pub(super) type Stream = tokio_rustls::client::TlsStream<Socket>;

// Closing the duplex socket alone cannot wake an upload blocked in
// WebSocket send while download is awaiting the next network frame.
struct Tunnel {
    socket: tokio::io::DuplexStream,
    pump: tokio::task::JoinHandle<()>,
}
impl Drop for Tunnel {
    fn drop(&mut self) {
        self.pump.abort();
    }
}
impl AsyncRead for Tunnel {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_read(cx, buf)
    }
}
impl AsyncWrite for Tunnel {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.socket).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

pub(super) fn parse(name: &str) -> io::Result<(String, &str)> {
    let (host, pin) = name
        .split_once("#wss=")
        .ok_or_else(|| bad("expected WSS link"))?;
    visitor::validate_pin(pin)?;
    let Authority::Dns(host, 443) = Authority::parse(host)? else {
        return Err(bad("expected DNS name and port 443"));
    };
    if !host.contains('.')
        || !host
            .rsplit('.')
            .next()
            .unwrap()
            .bytes()
            .any(|b| b.is_ascii_alphabetic())
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".lan")
        || host.split('.').any(|s| s.starts_with("xn--"))
    {
        return Err(bad("expected fully qualified ASCII DNS name and TLS port"));
    }
    Ok((host, pin))
}

// Deliberately conservative IPv4-only first cut. Never re-resolve after
// choosing an address. LAN pins and invitations retain their own resolver.
pub(super) fn public(addr: SocketAddr) -> bool {
    let std::net::IpAddr::V4(ip) = addr.ip() else {
        return false;
    };
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 31, 196, _]
            | [192, 52, 193, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [192, 175, 48, _]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
    )
}

// Keep the entire attempt under the existing admission deadline. Retry
// only TCP setup, never a protocol, identity or certificate failure.
pub(super) async fn dial(addrs: &[SocketAddr]) -> io::Result<tokio::net::TcpStream> {
    let (last, others) = addrs
        .split_last()
        .ok_or_else(|| bad("no public IPv4 address"))?;
    for addr in others {
        if let Ok(Ok(stream)) =
            timeout(Duration::from_secs(1), tokio::net::TcpStream::connect(addr)).await
        {
            return Ok(stream);
        }
    }
    tokio::net::TcpStream::connect(last).await
}

fn connector(roots: rustls::RootCertStore) -> io::Result<TlsConnector> {
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(bad)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.resumption = rustls::client::Resumption::in_memory_sessions(1);
    Ok(TlsConnector::from(Arc::new(config)))
}

async fn https(
    host: &str,
    tcp: tokio::net::TcpStream,
    connector: &TlsConnector,
) -> io::Result<tokio_rustls::client::TlsStream<tokio::net::TcpStream>> {
    let tls = connector
        .connect(host.to_owned().try_into().map_err(bad)?, tcp)
        .await?;
    if tls.get_ref().1.alpn_protocol() != Some(b"http/1.1") {
        return Err(bad("expected HTTPS upgrade"));
    }
    Ok(tls)
}

pub(super) async fn open(
    host: &str,
    pin: &str,
    tcp: tokio::net::TcpStream,
    cache: &std::sync::OnceLock<TlsConnector>,
) -> io::Result<(Socket, bool)> {
    if cache.get().is_none() {
        let roots =
            rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let _ = cache.set(connector(roots)?);
    }
    let tls = https(host, tcp, cache.get().unwrap()).await?;
    let resumed = tls.get_ref().1.handshake_kind() == Some(rustls::HandshakeKind::Resumed);
    let url = format!("wss://{host}/kui/v1/{pin}");
    let config = WebSocketConfig::default()
        .read_buffer_size(16 << 10)
        .write_buffer_size(16 << 10)
        .max_write_buffer_size(128 << 10)
        .max_message_size(Some(64 << 10))
        .max_frame_size(Some(64 << 10));
    let (ws, _) = client_async_with_config(url, tls, Some(config))
        .await
        .map_err(|_| bad("public document upgrade failed"))?;
    let (local, link) = tokio::io::duplex(64 << 10);
    let (mut read, mut write) = tokio::io::split(link);
    let (mut tx, mut rx) = ws.split();
    let pump = tokio::spawn(async move {
        let upload = async {
            let mut bytes = [0u8; 16 << 10];
            while let Ok(n) = read.read(&mut bytes).await {
                if n == 0 || tx.send(Message::binary(bytes[..n].to_vec())).await.is_err() {
                    break;
                }
            }
        };
        let download = async {
            while let Some(Ok(msg)) = rx.next().await {
                match msg {
                    Message::Binary(data) => {
                        if write.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Message::Ping(_) | Message::Pong(_) => continue,
                    _ => break,
                }
            }
        };
        tokio::select! {_=upload=>{},_=download=>{}}
    });
    Ok((
        Box::new(Tunnel {
            socket: local,
            pump,
        }),
        resumed,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dropping_the_transport_cancels_a_stalled_pump() {
        runtime().unwrap().block_on(async {
            let (socket, _peer) = tokio::io::duplex(32);
            let (guard, closed) = tokio::sync::oneshot::channel::<()>();
            let pump = tokio::spawn(async move {
                std::future::pending::<()>().await;
                drop(guard);
            });
            let tunnel: Socket = Box::new(Tunnel { socket, pump });
            drop(tunnel);
            assert!(
                timeout(Duration::from_secs(2), closed)
                    .await
                    .unwrap()
                    .is_err()
            );
        });
    }

    #[test]
    fn edge_certificate_change_preserves_dns_checks() {
        runtime().unwrap().block_on(async {
            let mut roots = rustls::RootCertStore::empty();
            for _ in 0..2 {
                let pair = rcgen::generate_simple_self_signed(vec!["shop.example".into()]).unwrap();
                let cert = pair.cert.der().clone();
                let identity =
                    auth::Identity::from_parts(cert.to_vec(), pair.signing_key.serialize_der())
                        .unwrap();
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                for (host, valid) in [
                    ("shop.example", false),
                    ("shop.example", true),
                    ("other.example", false),
                ] {
                    if valid {
                        roots.add(cert.clone()).unwrap();
                    }
                    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(
                        auth::pairing_tls(&identity, b"http/1.1").unwrap(),
                    ));
                    let server = async {
                        let (tcp, _) = listener.accept().await.unwrap();
                        let _ = acceptor.accept(tcp).await;
                    };
                    let client = async {
                        let tcp = tokio::net::TcpStream::connect(address).await.unwrap();
                        https(host, tcp, &connector(roots.clone()).unwrap()).await
                    };
                    let (_, result) = tokio::join!(server, client);
                    assert_eq!(result.is_ok(), valid);
                }
            }
        });
    }

    #[test]
    fn secondary_address_can_complete_tcp_setup() {
        runtime().unwrap().block_on(async {
            let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let target = server.local_addr().unwrap();
            let empty = SocketAddr::from(([127, 0, 0, 1], 0));
            let stream = dial(&[empty, target]).await.unwrap();
            assert_eq!(stream.peer_addr().unwrap(), target);
            assert!(dial(&[]).await.is_err());
        });
    }

    #[test]
    fn public_transport_is_explicit() {
        let pin = "ab".repeat(32);
        assert_eq!(
            desktop_url(&format!("KUI://Shop.Example:443/#wss={pin}")).unwrap(),
            format!("kui://shop.example:443#wss={pin}")
        );
        for host in [
            "127.0.0.1:443",
            "8.8.8.8:443",
            "shop:443",
            "shop.local:443",
            "shop.localhost:443",
            "shop.example:8443",
            "shop.example:443/path",
            "xn--invalid.example:443",
            "shop.123:443",
            "shop.example:443#wss=",
        ] {
            assert!(
                desktop_url(&format!("kui://{host}#wss={pin}")).is_err(),
                "{host}"
            );
        }
        assert!(public("1.1.1.1:443".parse().unwrap()));
        for a in [
            "127.0.0.1",
            "10.0.0.1",
            "100.64.1.1",
            "169.254.0.1",
            "172.31.4.2",
            "192.168.1.1",
            "198.19.1.1",
            "203.0.113.5",
            "224.1.1.1",
            "255.255.255.255",
            "[::1]",
        ] {
            assert!(!public(format!("{a}:443").parse().unwrap()), "{a}");
        }
    }
}
