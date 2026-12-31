use super::super::tests::grant;
use super::*;

fn hub(n: usize) -> Arc<Hub> {
    Arc::new(Hub {
        state: Mutex::new(State {
            grants: vec![grant()],
            latest: Some(Arc::new(ByteBuf::from(vec![0xa5; n]))),
            ordinal: 1,
            fresh_until: now() + 10000,
            ..Default::default()
        }),
        ..Default::default()
    })
}
fn open(src: &Arc<Hub>, id: Id) -> Request {
    Request::Open(id, src.state.lock().unwrap().grants[0].clone())
}
#[test]
fn interleave_and_revoke_mid_value() {
    let sources = [hub(CHUNK * 3)];
    let mut s = Scheduler::default();
    for id in [1, 2] {
        s.request(open(&sources[0], id), &sources).unwrap();
    }
    for id in [1, 2, 1, 2] {
        assert!(matches!(s.next(),Some(Response::Part(i,..)) if i==id));
    }
    sources[0].state.lock().unwrap().grants.clear();
    for id in [1, 2] {
        assert!(matches!(s.terminal(),Some(Response::End(i,End::Denied)) if i==id));
    }
    assert!(s.next().is_none());
}
#[test]
fn churn_cannot_postpone_wrap() {
    let sources = [hub(MAX_VALUE)];
    let mut s = Scheduler::default();
    for id in 1..=2 {
        s.request(open(&sources[0], id), &sources).unwrap();
    }
    assert!(matches!(s.next(), Some(Response::Part(1, ..))));
    s.request(open(&sources[0], 3), &sources).unwrap();
    assert!(matches!(s.next(), Some(Response::Part(2, ..))));
    s.request(open(&sources[0], 4), &sources).unwrap();
    assert!(matches!(s.next(), Some(Response::Part(1, ..))));
    assert!(s.request(open(&sources[0], 1), &sources).is_err());
}
#[test]
fn denial_does_not_require_credit() {
    let sources = [hub(10)];
    let mut s = Scheduler::default();
    s.request(open(&sources[0], 1), &sources).unwrap();
    s.next().unwrap();
    assert!(s.next().is_none());
    sources[0].state.lock().unwrap().grants.clear();
    assert!(matches!(s.terminal(), Some(Response::End(1, End::Denied))));
    assert!(s.request(Request::Next(1, 2), &sources).unwrap().is_none());
}
#[test]
fn scope_and_credit_failures_are_local() {
    let sources = [hub(18)];
    let mut s = Scheduler::default();
    let Request::Open(_, mut g) = open(&sources[0], 1) else {
        unreachable!()
    };
    g.scope.dataset = "other".into();
    s.request(Request::Open(1, g), &sources).unwrap();
    for i in 2..=3 {
        s.request(open(&sources[0], i), &sources).unwrap();
    }
    assert!(matches!(
        s.terminal(),
        Some(Response::End(1, End::Incompatible))
    ));
    assert!(matches!(
        s.request(Request::Next(2, 2), &sources).unwrap(),
        Some(Response::End(2, End::Invalid))
    ));
    assert!(matches!(s.next(), Some(Response::Part(3, ..))));
}
#[test]
fn only_complete_consistent_values() {
    let mut a = Assembly::default();
    let b = || ByteBuf::from(vec![0; 3]);
    assert!(a.push(1, MAX_VALUE + 1, 0, b()).is_err());
    assert!(a.push(1, 6, 0, b()).unwrap().is_none());
    for (n, total, offset) in [(2, 6, 3), (1, 6, 0), (1, 7, 3), (1, 6, 4)] {
        assert!(a.push(n, total, offset, b()).is_err());
    }
    assert_eq!(a.push(1, 6, 3, b()).unwrap().unwrap().len(), 6);
    assert!(a.push(1, 6, 0, b()).is_err());
}
fn reader(id: Id) -> (Arc<Inbox>, Options) {
    let inbox = Arc::new(Inbox {
        registration: 1000 + id,
        slot: Mutex::default(),
        sockets: Mutex::default(),
        closed: AtomicBool::new(false),
        ops: Ops::default(),
        generation: 1,
    });
    (
        inbox,
        Options {
            started: now(),
            control: true,
            link: 0,
            addr: String::new(),
            generation: 1,
            grant: grant(),
        },
    )
}
#[test]
fn queued_open_can_expire_and_stream_ids_stay_local() {
    let (inbox, mut opt) = reader(81);
    let mut a = Clients::default();
    let mut b = Clients::default();
    opt.started = now() - LEASE;
    assert!(a.command(Command::Open(1, inbox.clone(), opt)).is_none());
    assert_eq!(
        inbox.slot.lock().unwrap().as_ref().unwrap().status,
        "expired"
    );
    for (i, c) in [&mut a, &mut b].into_iter().enumerate() {
        let (inbox, opt) = reader(i as Id);
        assert!(matches!(
            c.command(Command::Open(2, inbox, opt)),
            Some(Request::Open(2, _))
        ));
    }
}
#[test]
fn max_partial_values_drop_on_retirement() {
    let mut c = Clients::default();
    let mut weak = Vec::new();
    for i in 1..=LIMIT as Id {
        let (inbox, opt) = reader(i);
        weak.push(Arc::downgrade(&inbox));
        c.command(Command::Open(i, inbox, opt));
        c.0.get_mut(&i)
            .unwrap()
            .reply(
                Response::Part(i, 1, 1, MAX_VALUE, 0, ByteBuf::from(vec![0; CHUNK])),
                CHUNK + 24,
            )
            .unwrap();
    }
    for i in 1..=LIMIT as Id {
        if i % 2 == 0 {
            c.command(Command::Close(i));
        } else {
            c.retire(i, "denied");
        }
    }
    assert!(c.0.is_empty() && weak.iter().all(|v| v.upgrade().is_none()));
}
#[test]
fn saturated_close_never_cancels_siblings() {
    let (tx, mut rx) = queue::channel(1);
    let port = Port(tx, 2);
    assert!(port.ack(1));
    port.close();
    assert!(matches!(rx.try_recv(), Ok(Command::Ack(2, 1))));
    assert!(port.ack(2));
}
#[test]
fn strict_header_and_body() {
    runtime().unwrap().block_on(async {
        let valid = frame(MAGIC, &Response::End(1, End::Denied), FRAME).unwrap();
        assert!(packet::<Response>(&mut valid.as_slice()).await.is_ok());
        for (index, byte) in [(0, b'X'), (4, 1)] {
            let mut bad = valid.clone();
            bad[index] = byte;
            assert!(packet::<Response>(&mut bad.as_slice()).await.is_err());
        }
        let mut extra = valid;
        extra[7] += 1;
        extra.push(0);
        assert!(packet::<Response>(&mut extra.as_slice()).await.is_err());
    });
}
#[test]
fn denial_before_eof_wins() {
    runtime().unwrap().block_on(async {
        let (mut src, dst) = tokio::io::duplex(1000);
        src.write_all(&frame(MAGIC, &Response::End(1, End::Denied), FRAME).unwrap())
            .await
            .unwrap();
        src.shutdown().await.unwrap();
        let (inbox, opt) = reader(1);
        let mut c = Clients::default();
        c.command(Command::Open(1, inbox.clone(), opt));
        let (_tx, mut rx) = queue::channel(1);
        let e = duplex(dst, Profile::default(), |responses, link| {
            c.run(&mut rx, responses, link)
        })
        .await
        .unwrap_err();
        assert_eq!(failure(e), "lost");
        assert_eq!(
            inbox.slot.lock().unwrap().as_ref().unwrap().status,
            "denied"
        );
    });
}

#[test]
fn stalled_sibling_reaped_when_close_queue_full() {
    runtime().unwrap().block_on(async {
        let mut c = Clients::default();
        let (a, opt) = reader(1);
        let (b, other) = reader(2);
        c.command(Command::Open(1, a.clone(), opt));
        c.command(Command::Open(2, b.clone(), other));
        let (tx, mut commands) = queue::channel(1);
        tx.try_send(Command::Close(99)).unwrap();
        let watch = Watch(a.clone(), Endpoint::Shared(Port(tx.clone(), 1)));
        watch.close();
        let (send, rx) = queue::channel(4);
        let (out, mut sink) = queue::channel(4);
        let link = Link {
            out,
            profile: Profile::default(),
            free: Instant::now(),
            lane: Lane::default(),
        };
        let driver = async {
            let (_, frame) = sink.recv().await.unwrap();
            assert!(matches!(
                packet::<Request>(&mut frame.as_slice()).await.unwrap().0,
                Request::Close(1)
            ));
            for id in 1..=2 {
                send.send(Ok((
                    Response::Part(id, 1, 1, 1, 0, ByteBuf::from(vec![3])),
                    24,
                )))
                .await
                .unwrap();
            }
            while b.slot.lock().unwrap().is_none() {
                tokio::task::yield_now().await;
            }
            assert!(a.slot.lock().unwrap().is_none());
            tx.send(Command::Ack(2, 1)).await.unwrap();
            let (_, frame) = sink.recv().await.unwrap();
            assert!(matches!(
                packet::<Request>(&mut frame.as_slice()).await.unwrap().0,
                Request::Next(2, 2)
            ));
        };
        tokio::select! {
            result=timeout(Duration::from_secs(2),driver)=>result.unwrap(),
            _=c.run(&mut commands,rx,link)=>panic!("unexpected shutdown"),
        }
    });
}
#[test]
fn pinned_value_then_latest_after_ack() {
    let sources = [hub(CHUNK + 10)];
    let mut s = Scheduler::default();
    let mut c = Clients::default();
    let (a, opt) = reader(1);
    c.command(Command::Open(1, a.clone(), opt));
    s.request(open(&sources[0], 1), &sources).unwrap();
    let r = c.0.get_mut(&1).unwrap();
    r.reply(s.next().unwrap(), CHUNK + 20).unwrap();
    assert!(a.slot.lock().unwrap().is_none());
    for n in [2, 3] {
        let mut state = sources[0].state.lock().unwrap();
        state.ordinal = n;
        state.latest = Some(Arc::new(ByteBuf::from(vec![n as u8; 5])));
    }
    r.reply(s.next().unwrap(), 30).unwrap();
    let delivery = a.slot.lock().unwrap().take().unwrap();
    assert_eq!(delivery.size, CHUNK + 50);
    assert_eq!(delivery.cut.unwrap().as_slice(), vec![0xa5; CHUNK + 10]);
    assert!(s.next().is_none());
    s.request(c.command(Command::Ack(1, 1)).unwrap(), &sources)
        .unwrap();
    c.0.get_mut(&1)
        .unwrap()
        .reply(s.next().unwrap(), 25)
        .unwrap();
    let d = a.slot.lock().unwrap().take().unwrap();
    assert_eq!(d.ordinal, 3);
    assert_eq!(d.cut.unwrap().as_slice(), [3; 5]);
    s.request(c.command(Command::Ack(1, 2)).unwrap(), &sources)
        .unwrap();
    s.streams.get_mut(&1).unwrap().confirm = Instant::now();
    let r = c.0.get_mut(&1).unwrap();
    assert!(r.reply(Response::Confirm(1, 99, 3), 30).is_err());
    r.reply(s.next().unwrap(), 30).unwrap();
    assert_eq!(a.slot.lock().unwrap().as_ref().unwrap().status, "confirm");
}

#[test]
fn session_expiry_before_first_payload_is_final() {
    let mut c = Clients::default();
    let (a, opt) = reader(1);
    c.1 = Some(now());
    assert!(c.command(Command::Open(1, a.clone(), opt)).is_none());
    assert_eq!(a.slot.lock().unwrap().as_ref().unwrap().status, "denied");
    let (b, opt) = reader(2);
    c.1 = Some(now() + 1000);
    c.command(Command::Open(2, b.clone(), opt));
    c.1 = Some(now());
    c.retire(2, "expired");
    assert_eq!(b.slot.lock().unwrap().as_ref().unwrap().status, "denied");
}
