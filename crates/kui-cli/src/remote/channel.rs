//! Ordered, blocking byte streams for the legacy codecs. Only a pinned
//! document can take the TLS path. Never retry a failed TLS dial as plain TCP.
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
use crate::session;
#[cfg(not(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
)))]
pub use disabled::{Client, Grant, GuestJoin, Prepared, desktop_url};
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
pub use session::{Client, Grant, GuestJoin, Prepared, desktop_url};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    time::Duration,
};
pub const ENABLED: bool = cfg!(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
));
pub const UNAVAILABLE: &str = "this build lacks document-sessions";

#[cfg(not(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
)))]
mod disabled {
    use super::*;
    pub fn desktop_url(_: &str) -> Result<String, String> {
        Err(UNAVAILABLE.into())
    }
    #[derive(Clone)]
    #[allow(dead_code)]
    pub struct GuestJoin {
        pub profile: crate::simulator::Profile,
        pub cursor: Option<[u64; 2]>,
    }
    #[derive(Clone)]
    pub struct Client {
        pub name: String,
        pub actor: String,
        pub addr: SocketAddr,
    }
    impl Client {
        pub fn select_document(&mut self, _: &str) -> io::Result<()> {
            Err(io::Error::other(UNAVAILABLE))
        }
        pub fn is_guest(&self) -> bool {
            false
        }
        pub fn browser_url(&self, _: &str) -> io::Result<String> {
            Err(io::Error::other(UNAVAILABLE))
        }
        pub fn browser_origin(&self) -> Option<&str> {
            None
        }
        pub fn browser_link(&self, _: &str, _: crate::simulator::Profile) -> io::Result<String> {
            Err(io::Error::other(UNAVAILABLE))
        }
        pub fn device_label(&self) -> Option<String> {
            None
        }
        pub fn sign_in(&self, _: &str, _: &str) -> io::Result<()> {
            Err(io::Error::other(UNAVAILABLE))
        }
        pub fn label(&self) -> &str {
            &self.actor
        }
        pub fn load(_: &str) -> io::Result<Self> {
            Err(io::Error::other(UNAVAILABLE))
        }
    }
    pub enum Prepared {}
    impl Prepared {
        pub fn load(_: &str, _: &std::path::Path) -> io::Result<Self> {
            Err(io::Error::other(UNAVAILABLE))
        }
    }
    pub enum Grant {}
    impl Grant {
        pub fn bulk(&self) -> bool {
            match *self {}
        }
        pub fn renew_origin(&self) -> io::Result<bool> {
            Err(io::Error::other(UNAVAILABLE))
        }
        pub fn launch_browser(&self, _: &str) -> io::Result<String> {
            match *self {}
        }
        pub fn visitor(&self) -> bool {
            match *self {}
        }
        pub fn context(&self) -> io::Result<serde_json::Value> {
            match *self {}
        }
        pub fn request(&self, _: &str, _: &str) -> io::Result<()> {
            match *self {}
        }
        pub fn actor(&self) -> &str {
            match *self {}
        }
        pub fn active(&self) -> bool {
            match *self {}
        }
    }
}

pub trait Stream: Read + Write + Send {
    fn duplicate(&self) -> io::Result<Socket>;
    fn close(&self);
}
pub type Socket = Box<dyn Stream>;
impl Stream for TcpStream {
    fn duplicate(&self) -> io::Result<Socket> {
        Ok(Box::new(self.try_clone()?))
    }
    fn close(&self) {
        let _ = self.shutdown(Shutdown::Both);
    }
}
#[cfg(all(
    feature = "document-sessions",
    any(windows, target_os = "macos", target_os = "linux")
))]
mod secure {
    use super::*;
    use session::Connection;
    impl Read for Connection {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.socket.read(b)
        }
    }
    impl Write for Connection {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.socket.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.socket.flush()
        }
    }
    impl Stream for Connection {
        fn duplicate(&self) -> io::Result<Socket> {
            Ok(Box::new(Self {
                socket: self.socket.try_clone()?,
                stop: self.stop.clone(),
            }))
        }
        fn close(&self) {
            self.stop.notify_one();
            let _ = self.socket.shutdown(Shutdown::Both);
        }
    }
}
pub fn plain(socket: TcpStream) -> io::Result<TcpStream> {
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    Ok(socket)
}
pub fn dial(
    addr: SocketAddr,
    client: Option<Client>,
    demo: bool,
    version: &[u8],
    _join: Option<GuestJoin>,
) -> io::Result<(Socket, Option<&'static str>)> {
    if let Some(_client) = client {
        #[cfg(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        ))]
        {
            let transport = if _client.is_guest() {
                "pinned TLS"
            } else {
                "mTLS"
            };
            if let Some(join) = _join {
                if let Some((socket, _hs)) = _client.open_selected(join)? {
                    return Ok((Box::new(socket), Some("shared guest TLS")));
                }
                let (socket, hs) = _client.connect_document(Some(join))?;
                let mode = match (hs.document, hs.edge) {
                    (true, true) => "both TLS layers resumed",
                    (true, false) => "guest TLS resumed",
                    (false, true) => "edge TLS resumed",
                    (false, false) => "pinned TLS",
                };
                return Ok((Box::new(socket), Some(mode)));
            }
            let mut socket = _client.connect()?;
            socket.write_all(version)?;
            return Ok((Box::new(socket), Some(transport)));
        }
        #[cfg(not(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        )))]
        return Err(io::Error::other(UNAVAILABLE));
    }
    if !addr.ip().is_loopback() {
        return Err(super::invalid("expected loopback"));
    }
    let mut socket = plain(TcpStream::connect_timeout(&addr, Duration::from_secs(2))?)?;
    socket.write_all(version)?;
    let path = if demo {
        let mut tag = [0];
        socket.set_read_timeout(Some(Duration::from_secs(5)))?;
        socket.read_exact(&mut tag)?;
        socket.set_read_timeout(None)?;
        Some(match tag[0] {
            b'Q' => "QUIC",
            b'T' => "TCP + TLS",
            _ => return Err(super::invalid("unknown demo path")),
        })
    } else {
        None
    };
    Ok((Box::new(socket), path))
}
pub enum Listener {
    Local(TcpListener),
    #[cfg(all(
        feature = "document-sessions",
        any(windows, target_os = "macos", target_os = "linux")
    ))]
    Secure(session::Listener),
}
impl Listener {
    pub fn visitors(&self) -> bool {
        match self {
            Self::Local(_) => false,
            #[cfg(all(
                feature = "document-sessions",
                any(windows, target_os = "macos", target_os = "linux")
            ))]
            Self::Secure(l) => l.visitors,
        }
    }
    pub fn enrolled(_config: Prepared) -> io::Result<Self> {
        #[cfg(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        ))]
        return session::Listener::bind(_config).map(Self::Secure);
        #[cfg(not(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        )))]
        Err(io::Error::other(UNAVAILABLE))
    }
    pub fn local(addr: SocketAddr) -> io::Result<Self> {
        if !addr.ip().is_loopback() {
            return Err(super::invalid("expected loopback"));
        }
        let l = TcpListener::bind(addr)?;
        l.set_nonblocking(true)?;
        eprintln!(
            "kui serve: trusted local demo. Open with kui connect {} --mode document",
            l.local_addr()?
        );
        Ok(Self::Local(l))
    }
    pub fn check(&self, _shared: bool) -> Result<(), String> {
        #[cfg(all(
            feature = "document-sessions",
            any(windows, target_os = "macos", target_os = "linux")
        ))]
        if let Self::Secure(l) = self
            && l.shared != _shared
        {
            return Err("document kind differs from enrolled app policy".into());
        }
        Ok(())
    }
    pub fn accept(&self, _busy: impl Fn(&Grant) -> bool) -> io::Result<(Socket, Option<Grant>)> {
        match self {
            Self::Local(l) => Ok((Box::new(plain(l.accept()?.0)?), None)),
            #[cfg(all(
                feature = "document-sessions",
                any(windows, target_os = "macos", target_os = "linux")
            ))]
            Self::Secure(l) => l
                .accept(_busy)
                .map(|(s, g)| (Box::new(s) as Socket, Some(g))),
        }
    }
}
