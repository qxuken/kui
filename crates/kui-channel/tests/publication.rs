use kui_channel::{Channel, Column};

#[test]
fn publications_are_unique_and_resolve_the_latest_survivor() {
    let base = Channel::bytes(vec![0]);
    let a = base.publish_bytes(vec![1]);
    let b = base.publish_bytes(vec![2]);
    assert_ne!(a.handle(), b.handle());
    assert_ne!(a, b);
    let c = a.publish_from(&b);
    assert!(c.rev() > b.rev());
    let handle = c.handle();
    drop(c);
    assert_eq!(Channel::resolve(&handle), Some(b.clone()));
    drop(b);
    assert_eq!(Channel::resolve(&handle), Some(a.clone()));
    assert_eq!(base.publish_bytes(vec![]).rev(), 5);
    drop((a, base));
    assert!(Channel::resolve(&handle).is_none());
}

#[test]
fn concurrent_writers_publish_distinct_revisions() {
    let base = Channel::table(vec![("x".into(), Column::F64(vec![0.]))]).unwrap();
    let writers: Vec<_> = (0..8)
        .map(|i| {
            let base = base.clone();
            std::thread::spawn(move || {
                base.publish(vec![("x".into(), Column::F64(vec![i as f64]))])
                    .unwrap()
            })
        })
        .collect();
    let mut outputs: Vec<_> = writers.into_iter().map(|w| w.join().unwrap()).collect();
    outputs.sort_by_key(Channel::rev);
    assert_eq!(
        outputs.iter().map(Channel::rev).collect::<Vec<_>>(),
        (2..=9).collect::<Vec<_>>()
    );
    assert_eq!(Channel::resolve(&base.handle()).as_ref(), outputs.last());
}

#[test]
fn restored_revisions_leave_room_for_publication() {
    let data = || kui_channel::Data::Bytes(vec![1]);
    assert!(Channel::from_snapshot(data(), u64::MAX).is_err());
    let saved = Channel::from_snapshot(data(), 37).unwrap();
    assert_eq!(saved.publish_bytes(vec![]).rev(), 38);
}

#[test]
fn stale_appends_branch_from_their_own_rows() {
    let row = |x| vec![("x".into(), Column::F64(vec![x]))];
    let base = Channel::table(row(1.)).unwrap();
    let first = base.append(row(2.), None).unwrap();
    let second = base.append(row(3.), None).unwrap();
    assert_eq!((first.rev(), second.rev()), (2, 3));
    assert_eq!(second.len(), 2);
    assert_eq!(second.get(1, 0), kui_channel::Cell::F64(3.));
    drop(second);
    assert_eq!(Channel::resolve(&base.handle()), Some(first));
}
