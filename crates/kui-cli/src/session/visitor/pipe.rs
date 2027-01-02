//! Delegate the operator role to one independently authenticated adapter.
//! The subject namespace and account mapping are local host policy.
use super::*;

pub(in super::super) const ASSERT: &[u8] = b"kui-assert/1";
const BROWSER: &[u8] = b"kui-browser/1";
const HANDOFF: &[u8] = b"kui-handoff/1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct Policy {
    certificate: Vec<u8>,
    #[serde(default)]
    desktop: bool,
    #[serde(default)]
    pub(in super::super) allow_device: bool,
    issuer: String,
    subjects: Vec<Mapping>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    subject: String,
    account: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Assertion {
    ticket: String,
    issuer: String,
    subject: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    launch: String,
}
pub(super) enum Proof {
    Launch { handle: String, expires: u64 },
    Ticket(String),
}

impl Policy {
    pub(super) fn public_browser(&self) -> bool {
        self.desktop && !self.allow_device && self.issuer.starts_with("https://")
    }

    pub(super) fn protocol(&self) -> &'static [u8] {
        if self.desktop { BROWSER } else { HANDOFF }
    }
    pub(super) fn offer(&self) -> &'static str {
        if self.desktop {
            "browser/2"
        } else {
            "browser/1"
        }
    }
    pub(in super::super) fn validate(&self, slots: &[String]) -> io::Result<()> {
        if self.certificate.len() > 2048
            || self.issuer.is_empty()
            || self.issuer.len() > 512
            || self.subjects.is_empty()
            || self.subjects.len() > 8
        {
            return Err(bad("invalid assertion policy"));
        }
        rustls::RootCertStore::empty()
            .add(self.certificate.clone().into())
            .map_err(bad)?;
        for (i, m) in self.subjects.iter().enumerate() {
            if !slots.contains(&m.account)
                || m.subject.is_empty()
                || m.subject.len() > 255
                || self.subjects[..i]
                    .iter()
                    .any(|prev| prev.subject == m.subject || prev.account == m.account)
            {
                return Err(bad("invalid or duplicate subject mapping"));
            }
        }
        Ok(())
    }
    pub(in super::super) fn distinct_key(&self, cert: &[u8]) -> io::Result<()> {
        if cert == self.certificate {
            return Err(bad("separate adapter certificate required"));
        }
        Ok(())
    }

    pub(super) fn server(
        &self,
        id: &auth::Identity,
        cert: &[u8],
    ) -> io::Result<Arc<rustls::ServerConfig>> {
        self.distinct_key(cert)?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.certificate.clone().into()).map_err(bad)?;
        let mut cfg = auth::server_tls(id, auth::client_verifier(roots)?)?;
        cfg.alpn_protocols = vec![ASSERT.to_vec()];
        Ok(Arc::new(cfg))
    }
}
impl Pending {
    fn handoff(
        &mut self,
        visitor: &str,
        code: &str,
        time: u64,
        desktop: bool,
    ) -> io::Result<String> {
        let r = self
            .0
            .get_mut(visitor)
            .filter(|r| {
                r.code == code
                    && matches!(r.method, OPERATOR | SIGNIN)
                    && r.until > time
                    && r.account.is_none()
            })
            .ok_or_else(|| bad("no pending request"))?;
        let ticket = hex(&random::<32>()?);
        r.proof = Some(if desktop {
            Proof::Launch {
                handle: ticket.clone(),
                expires: time + 30_000,
            }
        } else {
            Proof::Ticket(ticket.clone())
        });
        Ok(ticket)
    }
    // Only the pinned adapter can exchange a browser-visible reference.
    // Replacing the stage invalidates both a replay and an older consent.
    fn claim(&mut self, launch: &str, time: u64) -> io::Result<String> {
        let request=self.0.values_mut().find(|r| r.until > time && r.account.is_none()
            && matches!(&r.proof,Some(Proof::Launch{handle,expires}) if handle==launch && *expires>time))
            .ok_or_else(||bad("launch unavailable"))?;
        let ticket = hex(&random::<32>()?);
        let response = format!("{ticket}{}", request.code);
        request.proof = Some(Proof::Ticket(ticket));
        Ok(response)
    }
    fn complete(&mut self, ticket: &str, actor: &str, time: u64) -> bool {
        let Some(r) = self.0.values_mut().find(|r| {
            matches!(&r.proof,Some(Proof::Ticket(t)) if t==ticket)
                && matches!(r.method, OPERATOR | SIGNIN)
                && r.until > time
                && r.account.is_none()
        }) else {
            return false;
        };
        r.method = OPERATOR;
        r.proof = None;
        r.account = Some(actor.into());
        r.until = time + TTL;
        true
    }
}
impl Site {
    pub(in super::super) fn devices_allowed(&self) -> bool {
        self.pipe.as_ref().is_none_or(|(p, _)| p.allow_device)
    }
    pub(in super::super) fn valid_device(&self, der: &[u8]) -> bool {
        self.devices_allowed()
            && der != self.cert
            && self.pipe.as_ref().is_none_or(|(p, _)| der != p.certificate)
    }
    pub(super) fn operator_available(&self) -> bool {
        match &self.pipe {
            Some((p, _)) => {
                !self.path.join("pipe-disabled").try_exists().unwrap_or(true)
                    && p.subjects.iter().any(|m| self.allowed(&m.account))
            }
            None => self.actors.iter().any(|a| self.allowed(a)),
        }
    }
    pub(super) async fn issue(
        &self,
        tls: &mut tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
        visitor: &str,
    ) -> io::Result<()> {
        let mut code = [0; 12];
        tls.read_exact(&mut code).await?;
        let ticket = self.launch(visitor, std::str::from_utf8(&code).map_err(bad)?, false)?;
        tls.write_all(ticket.as_bytes()).await?;
        tls.shutdown().await
    }
    fn launch(&self, visitor: &str, code: &str, channel: bool) -> io::Result<String> {
        let (policy, _) = self.pipe.as_ref().ok_or_else(|| bad("no adapter"))?;
        if (channel && !policy.desktop) || !self.operator_available() {
            return Err(bad("handoff unavailable"));
        }
        self.pending
            .lock()
            .unwrap()
            .handoff(visitor, code, now(), policy.desktop)
    }
    pub(in super::super) async fn assertion(
        &self,
        hello: tokio_rustls::StartHandshake<tokio::net::TcpStream>,
    ) -> io::Result<()> {
        let (p, cfg) = self.pipe.as_ref().ok_or_else(|| bad("no adapter"))?;
        let mut tls = hello.into_stream(cfg.clone()).await?;
        auth::check_pin(&p.certificate, tls.get_ref().1.peer_certificates())?;
        let len = tls.read_u16().await? as usize;
        if !(1..=4096).contains(&len) {
            return Err(bad("bad assertion size"));
        }
        let mut data = vec![0; len];
        tls.read_exact(&mut data).await?;
        if p.desktop
            && let Ok(claim) = serde_json::from_slice::<Claim>(&data)
        {
            if !self.operator_available() {
                return Err(bad("adapter disabled"));
            }
            let response = self.pending.lock().unwrap().claim(&claim.launch, now())?;
            tls.write_all(response.as_bytes()).await?;
            return tls.shutdown().await;
        }
        let claim: Assertion = serde_json::from_slice(&data).map_err(bad)?;
        let accepted = claim.issuer == p.issuer
            && claim.ticket.len() == 64
            && self.operator_available()
            && p.subjects
                .iter()
                .find(|m| m.subject == claim.subject)
                .is_some_and(|m| {
                    self.allowed(&m.account)
                        && self
                            .pending
                            .lock()
                            .unwrap()
                            .complete(&claim.ticket, &m.account, now())
                });
        tls.write_u8(u8::from(accepted)).await?;
        tls.shutdown().await
    }
}

// Called by the private companion, once per explicit sign-in. stdout is
// a private pipe. Neither the visitor secret nor account is exported.
pub(in super::super) fn handoff(url: &str, args: &[String]) -> io::Result<()> {
    if io::IsTerminal::is_terminal(&io::stdout()) {
        return Err(bad("handoff requires private stdout"));
    }
    let [code, rest @ ..] = args else {
        return Err(bad(HELP));
    };
    if code.len() != 12 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("expected 12 hex characters"));
    }
    let link = enroll::profile(rest)?;
    let c = client(&desktop_url(url).map_err(bad)?[6..])?;
    println!("{}", exchange(&c, code, link, HANDOFF)?);
    Ok(())
}

// The link selects the pinned site. Neither the document nor the server
// can instruct Desktop to open an arbitrary URL or loopback port.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lab {
    link: String,
    port: u16,
}
pub(super) fn portal(authority: &Authority, pin: &str) -> io::Result<String> {
    let file = root()?.join(".browser-lab.json");
    if file.try_exists()? {
        let lab: Lab = enroll::read(&file)?;
        if lab.link == format!("kui://{}#sha256={pin}", authority.name()) && lab.port >= 1024 {
            return Ok(format!("http://127.0.0.1:{}", lab.port));
        }
    }
    let host = match authority {
        Authority::Dns(host, _) => host.clone(),
        Authority::Numeric(addr) => addr.ip().to_string(),
    };
    Ok(format!("https://{host}"))
}

impl Grant {
    pub fn launch_browser(&self, code: &str) -> io::Result<String> {
        let site = self
            .site
            .as_ref()
            .filter(|_| self.active())
            .ok_or_else(|| bad("inactive visitor"))?;
        site.launch(self.actor(), code, true)
    }
}

impl Client {
    pub fn browser_url(&self, handle: &str) -> io::Result<String> {
        if handle.len() != 64
            || !handle
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        {
            return Err(bad("bad launch handle"));
        }
        let origin = self
            .browser_origin()
            .ok_or_else(|| bad("expected visitor"))?;
        Ok(format!("{origin}/open/{handle}"))
    }
    pub fn browser_origin(&self) -> Option<&str> {
        match &self.route {
            Route::Guest(g) => g.portal.as_deref(),
            _ => None,
        }
    }
    pub fn browser_link(
        &self,
        code: &str,
        profile: crate::simulator::Profile,
    ) -> io::Result<String> {
        self.browser_origin()
            .ok_or_else(|| bad("expected visitor"))?;
        self.browser_url(&exchange(self, code, profile, BROWSER)?)
    }
}

fn exchange(
    c: &Client,
    code: &str,
    link: crate::simulator::Profile,
    protocol: &[u8],
) -> io::Result<String> {
    if code.len() != 12 || !code.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("bad request"));
    }
    let Route::Guest(guest) = &c.route else {
        return Err(bad("expected visitor"));
    };
    let ticket = runtime()?.block_on(async {
        timeout(c.dial_budget(), async {
            let tcp = c.socket().await?;
            tcp.set_nodelay(true)?;
            let (mut tls, _) = guest.open(tcp, protocol).await?;
            enroll::delay(link, 44).await;
            tls.write_all(&guest.token).await?;
            tls.write_all(code.to_ascii_lowercase().as_bytes()).await?;
            tls.flush().await?;
            let mut ticket = [0; 64];
            tls.read_exact(&mut ticket)
                .await
                .map_err(|_| bad("handoff declined"))?;
            enroll::delay(link, 64).await;
            if !ticket.iter().all(u8::is_ascii_hexdigit) {
                return Err(bad("bad ticket"));
            }
            Ok::<_, io::Error>(ticket)
        })
        .await?
    })?;
    Ok(std::str::from_utf8(&ticket).map_err(bad)?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_is_short_lived_and_never_an_assertion_ticket() {
        let mut p = Pending::default();
        p.begin("v", SIGNIN, "scope", 0).unwrap();
        let code = p.0["v"].code.clone();
        let expired = p.handoff("v", &code, 1, true).unwrap();
        assert!(p.claim(&expired, 30_001).is_err());
        let first = p.handoff("v", &code, 30_002, true).unwrap();
        assert!(!p.complete(&first, "Alice", 30_003));
        let reply = p.claim(&first, 30_004).unwrap();
        assert_eq!(&reply[64..], code);
        assert!(p.claim(&first, 30_005).is_err());
        let second = p.handoff("v", &code, 30_006, true).unwrap();
        assert!(!p.complete(&reply[..64], "Alice", 30_007));
        let current = p.claim(&second, 30_008).unwrap();
        assert!(p.complete(&current[..64], "Alice", 30_009));
        assert!(!p.complete(&current[..64], "Alice", 30_010));
    }

    #[test]
    fn mixed_proofs_have_one_winner_and_cannot_follow_a_replaced_request() {
        let mut p = Pending::default();
        p.begin("v", SIGNIN, "first", 0).unwrap();
        let code = p.0["v"].code.clone();
        let ticket = p.handoff("v", &code, 1, false).unwrap();
        assert!(!p.approve(&code, DEVICE, "Bob", binding("other"), 2));
        assert!(p.approve(&code, DEVICE, "Alice", binding("v"), 3));
        assert!(p.0["v"].proof.is_none());
        assert!(!p.complete(&ticket, "Bob", 4));
        assert_eq!(p.0["v"].method, DEVICE);
        assert_eq!(p.0["v"].account.as_deref(), Some("Alice"));

        p.begin("v", SIGNIN, "second", 5).unwrap();
        let replaced = p.0["v"].code.clone();
        let stale = p.handoff("v", &replaced, 6, false).unwrap();
        p.begin("v", SIGNIN, "third", 7).unwrap();
        assert!(!p.complete(&stale, "Bob", 8));
        assert!(!p.approve(&replaced, DEVICE, "Alice", binding("v"), 9));
        let current = p.0["v"].code.clone();
        let ticket = p.handoff("v", &current, 10, false).unwrap();
        assert!(p.complete(&ticket, "Bob", 11));
        assert!(!p.approve(&current, DEVICE, "Alice", binding("v"), 12));
        assert_eq!(p.0["v"].account.as_deref(), Some("Bob"));
        assert_eq!(p.0["v"].scope, "third");
    }

    #[test]
    fn disabling_the_pipe_withdraws_only_browser_authority() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path();
        let host = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert = host.cert.der().to_vec();
        fs::write(path.join("cert.der"), &cert).unwrap();
        let id =
            auth::Identity::from_parts(cert.clone(), host.signing_key.serialize_der()).unwrap();
        let adapter = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let policy = Policy {
            certificate: adapter.cert.der().to_vec(),
            allow_device: true,
            desktop: true,
            issuer: "https://issuer.example".into(),
            subjects: vec![Mapping {
                subject: "alice-id".into(),
                account: "Alice".into(),
            }],
        };
        let site = Arc::new(Site::new(path, &id, vec!["Alice".into()], Some(policy)).unwrap());
        assert!(!site.valid_device(&cert));
        assert!(!site.valid_device(adapter.cert.der()));
        site.devices.lock().unwrap().push("Alice".into());
        let visit = |name: &str| Grant {
            bulk: false,
            site: Some(site.clone()),
            member: Member {
                name: name.into(),
                der: vec![],
                revoked: Arc::default(),
                marker: path.join("visitors-disabled"),
            },
            admission: Arc::new(Mutex::new(Admission::new())),
        };
        let browser = visit("browser");
        let device = visit("device");
        let explicit = visit("explicit");
        explicit.request(OPERATOR, "quote").unwrap();
        assert_eq!(
            explicit.context().unwrap()["interaction"]["offers"],
            json!(["browser/2", "browser-channel/1"])
        );
        let waiting = visit("waiting");
        for visitor in [&browser, &device, &waiting] {
            visitor.request(SIGNIN, "quote").unwrap();
            let ctx = visitor.context().unwrap();
            let offers = ctx["interaction"]["offers"].as_array().unwrap();
            assert!(offers.iter().any(|m| m == DEVICE));
            assert!(offers.iter().any(|m| m == "browser/2"));
            assert!(!offers.iter().any(|m| m == OPERATOR));
        }
        {
            let mut p = site.pending.lock().unwrap();
            let code = p.0["browser"].code.clone();
            let handle = p.handoff("browser", &code, now(), true).unwrap();
            let reply = p.claim(&handle, now()).unwrap();
            assert!(p.complete(&reply[..64], "Alice", now()));
            let code = p.0["device"].code.clone();
            assert!(p.approve(&code, DEVICE, "Alice", binding("device"), now()));
        }
        assert_eq!(browser.context().unwrap()["grant"]["account"], "Alice");
        let code = site.pending.lock().unwrap().0["waiting"].code.clone();
        assert!(browser.launch_browser(&code).is_err());
        assert!(waiting.launch_browser(&code).is_ok());
        fs::File::create_new(path.join("pipe-disabled")).unwrap();
        assert!(waiting.launch_browser(&code).is_err());
        assert!(browser.context().unwrap().get("grant").is_none());
        assert_eq!(device.context().unwrap()["grant"]["method"], DEVICE);
        assert_eq!(
            waiting.context().unwrap()["interaction"]["offers"],
            json!([DEVICE])
        );
        fs::File::create_new(marker(path, "Alice")).unwrap();
        assert!(device.context().unwrap().get("grant").is_none());
        assert!(waiting.context().unwrap().get("interaction").is_none());
    }

    #[test]
    fn single_use_same_visit_same_request() {
        let mut p = Pending::default();
        p.begin("v", OPERATOR, "quote", 0).unwrap();
        let code = p.0["v"].code.clone();
        assert!(p.handoff("other", &code, 1, false).is_err());
        let old = p.handoff("v", &code, 1, false).unwrap();
        let current = p.handoff("v", &code, 2, false).unwrap();
        assert!(!p.complete(&old, "A", 3));
        assert!(p.complete(&current, "A", 4));
        assert!(!p.complete(&current, "B", 5));
        assert!(p.handoff("v", &code, 6, false).is_err());
        p.begin("v", OPERATOR, "next", 7).unwrap();
        let code = p.0["v"].code.clone();
        let ticket = p.handoff("v", &code, 8, false).unwrap();
        assert!(!p.complete(&ticket, "B", 7 + TTL));
        p.begin("v", DEVICE, "next", 9).unwrap();
        assert!(p.handoff("v", &p.0["v"].code.clone(), 10, false).is_err());
    }
}
