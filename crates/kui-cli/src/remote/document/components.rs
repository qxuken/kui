//! Trusted local semantic surface prototype. The viewer owns the grant,
//! endpoint, simulator, and one private autosave. The app owns record bytes.
use super::super::{
    address, invalid,
    link::{self, Event, Lane, Link, Profile},
    packet,
};
use super::surface::Source;
use mlua::{Lua, LuaString, Table};
use std::{
    cell::RefCell, collections::VecDeque, io::Write, net::SocketAddr, path::PathBuf, rc::Rc,
    sync::mpsc, time::Instant,
};

const LIMIT: usize = 64 << 10;
struct Session {
    rx: mpsc::Receiver<Event<Vec<u8>>>,
    link: Option<Link>,
    lane: Lane,
    waiting: VecDeque<(Instant, Vec<u8>)>,
}
impl Session {
    fn open(addr: SocketAddr, wake: Option<kui_native::Waker>) -> Self {
        let (tx, rx) = mpsc::sync_channel(16);
        // No Kui preface or route negotiation. The app sends its own handshake.
        link::open_with(
            addr,
            0,
            b"",
            |b| {
                if b.len() > LIMIT {
                    return Err(invalid("service record too large"));
                }
                Ok(b.to_vec())
            },
            move |e| {
                if tx.send(e).is_err() {
                    return false;
                }
                if let Some(w) = &wake {
                    w.wake();
                }
                true
            },
        );
        Self {
            rx,
            link: None,
            lane: Lane::default(),
            waiting: VecDeque::new(),
        }
    }
    fn poll(&mut self, p: Profile) -> (&'static str, Option<Vec<u8>>) {
        while self.waiting.len() < 16 {
            match self.rx.try_recv() {
                Ok(Event::Connected(_, conn)) => {
                    self.link = Some(conn);
                    return ("open", None);
                }
                Ok(Event::Frame(_, at, len, data)) => {
                    self.waiting.push_back((self.lane.due(at, len, p), *data))
                }
                Ok(Event::Closed(..)) | Err(mpsc::TryRecvError::Disconnected) => {
                    return ("closed", None);
                }
                Err(mpsc::TryRecvError::Empty) => break,
            }
        }
        if self
            .waiting
            .front()
            .is_some_and(|(due, _)| *due <= Instant::now())
        {
            return ("data", self.waiting.pop_front().map(|(_, b)| b));
        }
        ("idle", None)
    }
}
#[derive(Default)]
struct Broker {
    session: Option<Session>,
    profile: Profile,
}
pub(super) fn install(lua: &Lua, source: &Source, digest: &str, sync: bool) -> mlua::Result<()> {
    let g = lua.globals();
    let host = lua.create_table()?;
    // Route viewer controls separately from action names chosen by the pack.
    let mut tag = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut tag)
        .map_err(|_| mlua::Error::runtime("control id unavailable"))?;
    host.set("control", format!("{:032x}", u128::from_le_bytes(tag)))?;
    let endpoint = std::env::var("KUI_DEMO_SERVICE")
        .ok()
        .filter(|_| sync)
        .map(|a| address(&a))
        .transpose()
        .map_err(mlua::Error::runtime)?;
    host.set("endpoint", endpoint.map(|a| a.to_string()))?;
    host.set(
        "user",
        std::env::var("KUI_DEMO_USER").unwrap_or_else(|_| "Local".into()),
    )?;
    let state = Rc::new(RefCell::new(Broker {
        session: None,
        profile: Profile {
            latency: 350,
            jitter: 35,
            kbps: 256,
        },
    }));
    let b = state.clone();
    host.set(
        "connect",
        lua.create_function(move |lua, ()| {
            let wake = lua.app_data_ref::<kui_native::Waker>().map(|v| v.clone());
            b.borrow_mut().session = endpoint.map(|addr| Session::open(addr, wake));
            Ok(())
        })?,
    )?;
    let b = state.clone();
    host.set(
        "close",
        lua.create_function(move |_, ()| {
            // Drop the real socket, scheduled inbound frames, and the old receiver.
            // An unfinished dial cannot publish a connection to a new grant.
            b.borrow_mut().session = None;
            Ok(())
        })?,
    )?;
    let b = state.clone();
    host.set(
        "profile",
        lua.create_function(move |_, advance: bool| {
            let mut b = b.borrow_mut();
            if advance {
                if b.profile.latency == 100 {
                    b.profile = Profile {
                        latency: 350,
                        jitter: 35,
                        kbps: 256,
                    }
                } else {
                    b.profile.adjust(3);
                }
            }
            let p = b.profile;
            Ok(if p.kbps == 0 {
                "Local".into()
            } else {
                format!("{} ± {} ms · {} kbps", p.latency, p.jitter, p.kbps)
            })
        })?,
    )?;
    let b = state.clone();
    host.set(
        "poll",
        lua.create_function(move |lua, ()| {
            let mut b = b.borrow_mut();
            let p = b.profile;
            let (tag, data) = b
                .session
                .as_mut()
                .map(|s| s.poll(p))
                .unwrap_or(("idle", None));
            let delay = b
                .session
                .as_ref()
                .and_then(|s| s.waiting.front())
                .map(|(at, _)| at.saturating_duration_since(Instant::now()).as_secs_f64());
            Ok((tag, data.map(|v| lua.create_string(v)).transpose()?, delay))
        })?,
    )?;
    host.set(
        "send",
        lua.create_function(move |_, bytes: LuaString| {
            let mut b = state.borrow_mut();
            let p = b.profile;
            let Some(l) = b.session.as_mut().and_then(|s| s.link.as_mut()) else {
                return Ok(false);
            };
            Ok(l.send_packet(packet(&bytes.as_bytes(), LIMIT)?, p).is_ok())
        })?,
    )?;
    if let Some(root) = std::env::var_os("KUI_DEMO_DRAFTS") {
        let path = PathBuf::from(root).join(digest);
        std::fs::create_dir_all(path.parent().unwrap())?;
        match std::fs::read(&path) {
            Ok(data) => host.set("initial", lua.create_string(data)?)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        host.set(
            "save",
            lua.create_function(move |_, bytes: LuaString| {
                if bytes.as_bytes().len() > 256 << 10 {
                    return Ok(false);
                }
                let mut f = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                f.write_all(&bytes.as_bytes())?;
                f.persist(&path).map_err(mlua::Error::external)?;
                Ok(true)
            })?,
        )?;
    }
    let code = source.member("main.lua", 256 << 10)?;
    host.set(
        "load",
        lua.create_function(move |lua, env: Table| {
            lua.load(&code)
                .set_mode(mlua::chunk::ChunkMode::Text)
                .set_environment(env)
                .set_name("@pack/main.lua")
                .eval::<Table>()
        })?,
    )?;
    lua.load(include_str!("components.lua"))
        .set_name("@viewer/components")
        .call::<()>(host)?;
    g.set("component_guest", true)
}
