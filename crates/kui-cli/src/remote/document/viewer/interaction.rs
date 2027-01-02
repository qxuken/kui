//! Trusted chrome. Only a local HOST gesture can dispatch an effect.
//! The document may offer a versioned method, never a URL or executable.
use super::*;
use std::io::{BufRead, Read, Write};

type Launch = (String, Instant, mpsc::Sender<bool>);

// One bounded, ordered pipe for this viewer. A stalled browser launcher
// cannot block rendering. Each response belongs to a single click.
fn launcher() -> SyncSender<Launch> {
    let (tx, rx) = mpsc::sync_channel::<Launch>(1);
    std::thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        for (id, when, reply) in rx {
            if when.elapsed() > Duration::from_secs(1) {
                continue;
            }
            let mut line = String::new();
            let ok = writeln!(std::io::stdout().lock(), "{}", json!({"browser":id})).is_ok()
                && input.by_ref().take(64).read_line(&mut line).is_ok()
                && line == format!("opened {id}\n");
            let _ = reply.send(ok);
        }
    });
    tx
}

#[derive(serde::Deserialize, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum Descriptor {
    SignIn { id: String, offers: Vec<String> },
    Complete { id: String },
}

#[derive(Default)]
pub(super) struct Panel {
    launcher: Option<SyncSender<Launch>>,
    launch: Option<Receiver<bool>>,
    id: String,
    browser: bool,
    desktop: bool,
    channel: bool,
    serial: u64,
    awaiting: Option<(Instant, mpsc::Sender<io::Result<String>>)>,
    opening: Option<Receiver<io::Result<String>>>,
    operator: bool,
    device: Option<String>,
    lookup: Option<Receiver<Option<String>>>,
    approval: Option<Receiver<bool>>,
    failed: bool,
    sent: Option<Instant>,
}

fn parse(raw: &Value) -> Option<Descriptor> {
    let id = raw.get("id")?.as_str()?;
    if id.len() != 12
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    serde_json::from_value(raw.clone()).ok()
}

impl Panel {
    fn reset(&mut self, id: String) {
        *self = Self {
            id,
            launcher: self.launcher.take(),
            serial: self.serial,
            ..Self::default()
        };
    }
    pub(super) fn update(&mut self, opts: &Options, raw: Option<&Value>) -> bool {
        let Some(client) = opts.session.as_ref().filter(|c| c.is_guest()) else {
            return false;
        };
        match raw.and_then(parse) {
            Some(Descriptor::SignIn { id, offers }) => {
                if self.id != id {
                    self.reset(id);
                }
                let desktop =
                    offers.iter().any(|m| m == "browser/2") && client.browser_origin().is_some();
                self.browser = desktop || offers.iter().any(|m| m == "browser/1");
                let channel = desktop && offers.iter().any(|m| m == "browser-channel/1");
                if !self.browser || desktop != self.desktop || channel != self.channel {
                    self.cancel_launch();
                    self.sent = None;
                    self.launch = None;
                }
                self.desktop = desktop;
                self.channel = channel;
                self.operator = offers.iter().any(|m| m == "operator/1");
                if !offers.iter().any(|m| m == "enrolled-device/1") {
                    self.lookup = None;
                    self.device = None;
                } else if self.lookup.is_none() && self.device.is_none() {
                    let (tx, rx) = mpsc::channel();
                    self.lookup = Some(rx);
                    let client = client.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(client.device_label());
                    });
                }
                false
            }
            result => {
                let focus = matches!(result,Some(Descriptor::Complete{id}) if id==self.id)
                    && self
                        .sent
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(180));
                self.reset(String::new());
                focus
            }
        }
    }
    pub(super) fn cancel_launch(&mut self) {
        // Drop a late reply before it can open a browser after a reconnect.
        self.opening = None;
        self.awaiting = None;
    }
    pub(super) fn awaits(&self, serial: u64) -> bool {
        self.awaiting.is_some() && self.serial == serial
    }
    pub(super) fn serial(&self) -> u64 {
        self.serial
    }
    pub(super) fn reply(&mut self, opts: &Options, serial: u64, handle: Option<String>) {
        if serial != self.serial {
            return;
        }
        if let Some((deadline, reply)) = self.awaiting.take()
            && Instant::now() < deadline
        {
            let result = opts
                .session
                .as_ref()
                .zip(handle)
                .ok_or_else(|| invalid("launch declined"))
                .and_then(|(client, h)| client.browser_url(&h));
            let _ = reply.send(result);
        }
    }
    fn ready(&self, online: bool) -> bool {
        online
            && !self.id.is_empty()
            && self.approval.is_none()
            && self.opening.is_none()
            && self.launch.is_none()
            && self
                .sent
                .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
    }
    pub(super) fn click(&mut self, opts: &Options, online: bool, action: &str) -> Option<Request> {
        let client = opts.session.as_ref()?;
        if !self.ready(online) {
            return None;
        }
        let id = self.id.clone();
        if action == format!("desktop:{id}") && self.desktop {
            self.failed = false;
            self.sent = None;
            let client = client.clone();
            let profile = opts.profile;
            let (tx, rx) = mpsc::channel();
            self.opening = Some(rx);
            if self.channel {
                self.serial = self.serial.wrapping_add(1);
                self.awaiting = Some((Instant::now() + Duration::from_secs(5), tx));
                return Some(Request::Browser {
                    serial: self.serial,
                    code: id,
                });
            }
            std::thread::spawn(move || {
                let _ = tx.send(client.browser_link(&id, profile));
            });
        } else if action == format!("browser:{id}")
            && self.browser
            && !self.desktop
            && opts.interaction.is_some()
        {
            let (tx, rx) = mpsc::channel();
            self.failed = self
                .launcher
                .get_or_insert_with(launcher)
                .try_send((id, Instant::now(), tx))
                .is_err();
            if !self.failed {
                self.launch = Some(rx);
                self.sent = Some(Instant::now());
            } else {
                self.sent = None;
            }
        } else if action == format!("device:{id}")
            && let Some(account) = self.device.clone()
        {
            self.sent = None;
            self.failed = false;
            let (tx, rx) = mpsc::channel();
            self.approval = Some(rx);
            let client = client.clone();
            std::thread::spawn(move || {
                let _ = tx.send(client.sign_in(&id, &account).is_ok());
            });
        }
        None
    }
    pub(super) fn view(&mut self, ui: &mut Ui<'_>, opts: &Options, online: bool) {
        if self.id.is_empty() {
            return;
        }
        if self
            .awaiting
            .as_ref()
            .is_some_and(|(until, _)| !online || Instant::now() >= *until)
        {
            self.awaiting = None;
        }
        if let Some(rx) = &self.opening {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) if online => {}
                response => {
                    self.opening = None;
                    self.failed = !matches!(response,Ok(Ok(url)) if self.desktop && online && kui_native::open_external(&url).is_ok());
                    if !self.failed {
                        self.sent = Some(Instant::now());
                    }
                }
            }
        }
        if let Some(rx) = &self.launch {
            match rx.try_recv() {
                Ok(true) => self.launch = None,
                Err(mpsc::TryRecvError::Empty)
                    if self
                        .sent
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(10)) => {}
                _ => {
                    self.failed = true;
                    self.sent = None;
                    self.launch = None;
                }
            }
        }
        if let Some(rx) = &self.lookup
            && let Ok(account) = rx.try_recv()
        {
            self.device = account;
            self.lookup = None;
        }
        if let Some(rx) = &self.approval
            && let Ok(ok) = rx.try_recv()
        {
            self.failed = !ok;
            self.approval = None;
        }
        if self.opening.is_some()
            || self.lookup.is_some()
            || self.approval.is_some()
            || (self.sent.is_some() && !self.ready(true))
        {
            ui.request_frame_at(ui.now() + 0.1);
        }
        let Some(client) = &opts.session else { return };
        let browser = self.desktop || (self.browser && opts.interaction.is_some());
        let enabled = self.ready(online);
        ui.with_keyed(
            "kui:interaction",
            NodeSpec::column()
                .grow_width()
                .pad_xy(20., 14.)
                .gap(8.)
                .bg(Color::hex(0x173048ff)),
            |ui| {
                let regular = TextStyle::new(14.).color(Color::hex(0xe2effaff));
                ui.text(
                    &format!("Kui   /   Sign in to {}", client.name),
                    TextStyle::new(17.).bold().color(Color::hex(0xffffffff)),
                );
                let button = |ui: &mut Ui<'_>, key: &str, label: &str| {
                    let event = format!("{key}:{}", self.id);
                    kui_native::widgets::button_with(
                        ui,
                        &event,
                        label,
                        kui_native::widgets::button_spec(&ui.theme(), &ui.metrics())
                            .on_click(event.clone())
                            .disabled(!enabled),
                        None,
                    );
                };
                if browser {
                    if self.desktop {
                        let origin = client.browser_origin().unwrap();
                        let label = if origin.starts_with("http://") {
                            "Local test portal"
                        } else {
                            "Browser"
                        };
                        ui.text(
                            &format!("{label}   ·   {origin}   ·   Request {}", self.id),
                            regular,
                        );
                    } else if let Some(name) = opts.interaction.as_deref() {
                        ui.text(
                            if name == "demo" {
                                "Test provider · Use alice-demo and a made-up password only."
                            } else {
                                name
                            },
                            regular,
                        );
                    }
                    button(
                        ui,
                        if self.desktop { "desktop" } else { "browser" },
                        if self.sent.is_some() {
                            "Reopen browser"
                        } else {
                            "Continue in browser"
                        },
                    );
                }
                if let Some(account) = &self.device {
                    button(ui, "device", &format!("Use this device as {account}"));
                }
                if self.operator || (self.browser && !browser) {
                    ui.text(
                        &format!(
                            "{}   ·   {}",
                            if self.operator {
                                "Operator request"
                            } else {
                                "Browser portal request"
                            },
                            self.id
                        ),
                        regular,
                    );
                }
                let status = if !online {
                    "Waiting for the server. Sign-in is paused."
                } else if !self.operator
                    && !self.browser
                    && self.device.is_none()
                    && self.lookup.is_none()
                {
                    "No available method on this device. Cancel sign-in and retry after enrollment."
                } else if self.failed {
                    "Sign-in failed. Retry or cancel in the app."
                } else if self.approval.is_some() {
                    "Checking device…"
                } else if self.opening.is_some() || self.launch.is_some() {
                    "Opening browser…"
                } else if self.sent.is_some() {
                    "Finish sign-in in your browser. Reopening replaces the previous attempt."
                } else {
                    "Sign-in applies only to this request. It does not confirm an action."
                };
                // A live region presents its descendants as one announcement.
                // Keep the buttons outside it so they stay accessible.
                ui.with_keyed(
                    "status",
                    NodeSpec::column().grow_width().live(Live::Polite),
                    |ui| {
                        ui.text(status, regular);
                    },
                );
            },
        );
    }
}

#[cfg(test)]
mod tests;
