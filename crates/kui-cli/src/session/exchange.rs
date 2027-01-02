//! Local app bridge for a host-selected subscription and an independent
//! one-shot request export. Neither stream can acknowledge the other.
use super::{origin::Origin, *};
use crate::{ops::Inbound, simulator::Profile};
use mlua::{Lua, Table, UserData, UserDataMethods};
use serde_json::{Value, json};
use std::{io::Read, sync::Weak};

pub fn visitor(link: &str) -> io::Result<Client> {
    let name = link
        .strip_prefix("kui://")
        .filter(|n| n.contains('#'))
        .ok_or_else(|| bad("expected pinned origin"))?;
    Client::load(name)
}

fn send(conn: &mut Connection, msg: Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(&msg).map_err(bad)?;
    if bytes.len() > 16 << 10 {
        return Err(bad("request exceeds origin limit"));
    }
    conn.socket.write_all(&(bytes.len() as u32).to_le_bytes())?;
    conn.socket.write_all(&bytes)
}
fn receive(conn: &mut Connection, tag: &[u8; 4], limit: usize) -> io::Result<Value> {
    let mut size = [0; 4];
    conn.socket.read_exact(&mut size)?;
    let n = u32::from_le_bytes(size) as usize;
    if !(5..=limit + 4).contains(&n) {
        return Err(bad("export unavailable"));
    }
    let mut data = vec![0; n];
    conn.socket.read_exact(&mut data)?;
    if &data[..4] != tag {
        return Err(bad("unexpected reply"));
    }
    serde_json::from_slice(&data[4..]).map_err(bad)
}

#[derive(Clone)]
struct Output {
    tx: mpsc::SyncSender<(&'static str, Value)>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
impl Output {
    fn emit(&self, kind: &'static str, data: Value) -> io::Result<()> {
        self.tx
            .try_send((kind, data))
            .map_err(|_| bad("consumer unavailable"))?;
        (self.wake)();
        Ok(())
    }
}
fn listen(mut conn: Connection, output: &Output) -> io::Result<()> {
    loop {
        let mut msg = receive(&mut conn, b"KVS1", 64 << 10)?;
        let id = msg["id"]
            .as_u64()
            .ok_or_else(|| bad("missing watch sequence"))?;
        let value = msg
            .get_mut("value")
            .ok_or_else(|| bad("missing watch value"))?
            .take();
        output.emit("watch", value)?;
        send(&mut conn, json!({"Applied":id}))?;
    }
}

type Active = Arc<Mutex<Option<Weak<Origin>>>>;
pub struct Channel {
    active: Active,
    dial: Stop,
    tx: Option<mpsc::SyncSender<Value>>,
    events: mpsc::Receiver<(&'static str, Value)>,
    pending: bool,
    ended: Arc<AtomicBool>,
}
impl Channel {
    pub fn start(
        client: Client,
        watch: String,
        call: String,
        profile: Profile,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let (tx, jobs) = mpsc::sync_channel(1);
        let (sender, events) = mpsc::sync_channel(4);
        let out = Output {
            tx: sender,
            wake: Arc::new(wake),
        };
        let active: Active = Arc::new(Mutex::new(Some(Weak::new())));
        let owner = active.clone();
        let dial = Stop::default();
        let cancel = dial.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let terminal = ended.clone();
        std::thread::spawn(move || {
            let run = || -> io::Result<()> {
                let origin = Arc::new(Origin::connect_cancellable(&client, profile, cancel)?);
                {
                    let mut slot = owner.lock().unwrap();
                    if slot.is_none() {
                        return Ok(());
                    }
                    *slot = Some(Arc::downgrade(&origin));
                }
                let input = origin.open(&format!("watch/{watch}"), None)?;
                let stop = Arc::downgrade(&origin);
                let notes = out.clone();
                std::thread::spawn(move || {
                    let _ = listen(input, &notes);
                    if let Some(socket) = stop.upgrade() {
                        socket.disconnect();
                    }
                });
                while !origin.closed() {
                    match jobs.recv_timeout(Duration::from_millis(200)) {
                        Ok(data) => {
                            let mut conn = origin.open(&format!("call/{call}"), None)?;
                            send(&mut conn, json!({"Call":data}))?;
                            out.emit("reply", receive(&mut conn, b"KRP1", 128 << 10)?)?;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => continue,
                        Err(_) => break,
                    }
                }
                Ok(())
            };
            let _ = run();
            // A terminal wake must not compete for a bounded data slot.
            terminal.store(true, Ordering::Release);
            (out.wake)();
        });
        Self {
            active,
            dial,
            tx: Some(tx),
            events,
            pending: false,
            ended,
        }
    }

    pub fn submit(&mut self, data: Value) -> io::Result<()> {
        if self.pending {
            return Err(bad("request pending"));
        }
        if serde_json::to_vec(&data).map_err(bad)?.len() > 15 << 10 {
            return Err(bad("request too large"));
        }
        self.tx
            .as_ref()
            .ok_or_else(|| bad("closed"))?
            .try_send(data)
            .map_err(|_| bad("origin unavailable"))?;
        self.pending = true;
        Ok(())
    }
    pub fn event(&mut self) -> Option<(&'static str, Value)> {
        self.tx.as_ref()?;
        let ended = self.ended.load(Ordering::Acquire);
        match self.events.try_recv() {
            Ok((kind, data)) => {
                if kind == "reply" {
                    self.pending = false;
                }
                Some((kind, data))
            }
            Err(mpsc::TryRecvError::Empty) if !ended => None,
            Err(_) => {
                self.close();
                Some(("closed", Value::Null))
            }
        }
    }
    fn close(&mut self) {
        self.tx.take();
        self.dial.notify_one();
        if let Some(socket) = self.active.lock().unwrap().take().and_then(|o| o.upgrade()) {
            socket.disconnect();
        }
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}
impl UserData for Channel {
    fn add_methods<M: UserDataMethods<Self>>(m: &mut M) {
        m.add_method_mut("send", |_, s, body: mlua::LuaString| {
            if body.as_bytes().len() > 15 << 10 {
                return Err(mlua::Error::runtime("request too large"));
            }
            let value = serde_json::from_slice(&body.as_bytes()).map_err(mlua::Error::external)?;
            s.submit(value).map_err(mlua::Error::external)
        });
        m.add_method_mut("take", |_, s, ()| {
            Ok(s.event().map(|(k, v)| (k, v.to_string())).unzip())
        });
        m.add_method_mut("close", |_, s, ()| {
            s.close();
            Ok(())
        });
    }
}

pub fn install(lua: &Lua, kui: &Table) -> mlua::Result<()> {
    let Ok(link) = std::env::var("KUI_APP_ORIGIN") else {
        return Ok(());
    };
    let client = visitor(&link).map_err(mlua::Error::external)?;
    let name = |key| {
        std::env::var(key)
            .ok()
            .filter(|s| {
                (1..=24).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
            .ok_or_else(|| mlua::Error::runtime("expected local export name"))
    };
    let watch = name("KUI_APP_WATCH")?;
    let call = name("KUI_APP_CALL")?;
    let scope = visitor::fingerprint(format!("{link} {} {watch} {call}", client.actor).as_bytes());
    let api = lua.create_table()?;
    api.set("scope", scope)?;
    api.set(
        "connect",
        lua.create_function(move |lua, level: u8| {
            if level > 2 {
                return Err(mlua::Error::runtime("expected simulator 0..2"));
            }
            let mut profile = Profile::default();
            for _ in 0..level {
                profile.adjust(3);
            }
            let ops = crate::modules::shared(lua).ops.clone();
            Ok(Channel::start(
                client.clone(),
                watch.clone(),
                call.clone(),
                profile,
                move || {
                    ops.send(Inbound::Dispatch(kui_core::Value::map([(
                        "kind",
                        kui_core::Value::Str("origin_ready".into()),
                    )])));
                },
            ))
        })?,
    )?;
    kui.set("__origin", api)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_cancels_pending_primary_handshake() {
        let endpoint = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (wake, wait) = mpsc::sync_channel(1);
        let mut port = Channel::start(
            visitor::test_guest(endpoint.local_addr().unwrap()),
            "revision".into(),
            "sync".into(),
            Profile::default(),
            move || {
                let _ = wake.try_send(());
            },
        );
        endpoint.set_nonblocking(true).unwrap();
        let t = std::time::Instant::now();
        let _stalled = loop {
            if let Ok((s, _)) = endpoint.accept() {
                break s;
            }
            assert!(t.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(5));
        };
        port.close();
        wait.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(port.event().is_none());
    }

    #[test]
    fn terminal_is_single_shot_even_after_backpressure() {
        let (jobs, _rx) = mpsc::sync_channel(1);
        let (event, events) = mpsc::sync_channel(1);
        let mut channel = Channel {
            tx: Some(jobs),
            events,
            active: Arc::default(),
            dial: Stop::default(),
            pending: false,
            ended: Arc::default(),
        };
        assert!(channel.submit(Value::String("x".repeat(15 << 10))).is_err());
        channel.submit(Value::Null).unwrap();
        assert!(channel.submit(Value::Null).is_err());
        event.try_send(("reply", Value::Null)).unwrap();
        channel.ended.store(true, Ordering::Release);
        assert_eq!(channel.event().unwrap().0, "reply");
        assert_eq!(channel.event().unwrap().0, "closed");
        event.try_send(("watch", Value::Null)).unwrap();
        assert!(channel.event().is_none());
        assert!(channel.submit(Value::Null).is_err());
    }
}
