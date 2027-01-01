use super::*;
#[test]
fn framing_errors_are_terminal() {
    let mut unknown = pack(&Reply::<ByteBuf>::Denied).unwrap();
    unknown[3] = b'9';
    assert!(read::<Reply>(&mut unknown.as_slice(), MAX).is_err());
    let largest = pack(&Reply::Replace(
        u64::MAX,
        u64::MAX,
        ByteBuf::from(vec![7; MAX_VALUE]),
    ))
    .unwrap();
    assert!(largest.len() <= MAX + 8);
    assert!(pack(&Reply::Replace(1, 1, ByteBuf::from(vec![7; MAX]))).is_err());
    for body in [
        vec![0xc1],
        rmp_serde::to_vec("UnknownV2").unwrap(),
        vec![0xa6, b'D', b'e', b'n', b'i', b'e', b'd', 0],
    ] {
        let mut input = VERSION.to_vec();
        input.extend((body.len() as u32).to_be_bytes());
        input.extend(body);
        let err = read::<Reply>(&mut input.as_slice(), MAX).err().unwrap();
        assert_eq!(failure(err), "invalid");
    }
    for n in [0u32, MAX as u32 + 1] {
        let err = read::<Reply>(
            &mut [VERSION.as_slice(), &n.to_be_bytes()].concat().as_slice(),
            MAX,
        )
        .err()
        .unwrap();
        assert_eq!(failure(err), "invalid");
    }
    assert_eq!(failure(io::ErrorKind::UnexpectedEof.into()), "lost");
}
#[test]
fn no_payload_after_close() {
    let inbox = Arc::new(Inbox {
        registration: REGISTRATION.fetch_add(1, Ordering::Relaxed),
        slot: Mutex::default(),
        sockets: Mutex::default(),
        closed: AtomicBool::new(false),
        ops: Ops::default(),
        generation: 2,
    });
    let (tx, _rx) = mpsc::sync_channel(1);
    let w = Watch(inbox.clone(), Endpoint::Direct(tx, vec![thread::current()]));
    w.close();
    inbox.put(Delivery {
        status: "late",
        ticket: 1,
        ordinal: 1,
        expires: 0,
        limit: None,
        size: 0,
        cut: None,
    });
    assert!(inbox.slot.lock().unwrap().is_none());
    assert!(inbox.ops.take().1.is_empty());
}

pub(super) fn grant() -> Grant {
    Grant {
        secret: "t".repeat(32),
        scope: Scope {
            recipient: "chart".into(),
            meaning: "integer@1".into(),
            issuer: "test".into(),
            dataset: "numbers".into(),
            epoch: "run".into(),
            until: now() + 30000,
        },
    }
}

#[test]
fn one_publisher_never_mixes_profiles_or_recipients() {
    let g = grant();
    assert!(listen(vec![]).is_err());
    assert!(listen(vec![g.clone(), g.clone()]).is_err());
    let mut other = g.clone();
    other.secret = "s".repeat(32);
    other.scope.recipient = "second".into();
    other.scope.meaning = "other@1".into();
    assert!(listen(vec![g.clone(), other]).is_err());
    let mut stale = g;
    stale.scope.until = now();
    assert!(listen(vec![stale]).is_err());
}

fn fixture() -> (Publisher, Vec<u8>, Options) {
    let grant = grant();
    let (publisher, cert) = listen(vec![grant.clone()]).unwrap();
    {
        let mut state = publisher.0.state.lock().unwrap();
        state.ordinal = 1;
        state.latest = Some(Arc::new(ByteBuf::from(vec![0, 42, 255])));
        state.fresh_until = now() + 10000;
    }
    let options = Options {
        control: true,
        addr: publisher.1.to_string(),
        grant,
        link: 0,
        generation: 1,
        started: now(),
    };
    (publisher, cert, options)
}
fn wake(w: &Watch) {
    w.0.ops.wait_any(Duration::from_secs(3));
    assert!(!w.0.ops.take().1.is_empty());
}

#[test]
fn withdrawal_preempts_unconsumed_data_without_an_ack() {
    let (publisher, cert, options) = fixture();
    let w = Watch::open(options, cert, Ops::default()).unwrap();
    wake(&w);
    {
        let slot = w.0.slot.lock().unwrap();
        assert_eq!(
            slot.as_ref().unwrap().cut.as_ref().unwrap().as_slice(),
            &[0, 42, 255]
        );
    }
    publisher.0.state.lock().unwrap().grants.clear();
    publisher.0.changed.notify_all();
    wake(&w);
    let slot = w.0.slot.lock().unwrap();
    assert_eq!(slot.as_ref().unwrap().status, "denied");
    assert!(slot.as_ref().unwrap().cut.is_none());
}

#[test]
fn wrong_meaning_never_releases_data() {
    let (_publisher, cert, mut options) = fixture();
    options.grant.scope.meaning = "other@1".into();
    let w = Watch::open(options, cert, Ops::default()).unwrap();
    wake(&w);
    let slot = w.0.slot.lock().unwrap();
    assert_eq!(slot.as_ref().unwrap().status, "incompatible");
    assert!(slot.as_ref().unwrap().cut.is_none());
}

#[test]
fn rapid_retirement_before_installation_does_not_leave_a_socket_or_slot() {
    let (_publisher, cert, options) = fixture();
    let mut readers = vec![];
    for _ in 0..16 {
        let w = Watch::open(options.clone(), cert.clone(), Ops::default()).unwrap();
        w.close();
        readers.push(w);
    }
    let until = Instant::now() + Duration::from_secs(3);
    for w in readers {
        while Arc::strong_count(&w.0) > 1 && Instant::now() < until {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(Arc::strong_count(&w.0), 1);
        assert!(w.0.slot.lock().unwrap().is_none());
        assert!(w.0.sockets.lock().unwrap().iter().all(Option::is_none));
    }
}
