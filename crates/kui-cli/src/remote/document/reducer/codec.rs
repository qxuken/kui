//! Compare full named MessagePack with three encodings of the same hot path.
//! Only string assignments through ordinary children are specialized. A
//! structural change always has a lossless escape to the general document.
use super::{Body, Effects, Reply, Snapshot, invalid, io, packed, take, unpack};
use crate::remote::document::patch::Edit;
use prost::Message;
use serde_json::Value;

#[derive(Message, serde::Serialize, serde::Deserialize)]
struct Set {
    #[prost(uint32, repeated, tag = "1")]
    path: Vec<u32>,
    #[prost(string, tag = "2")]
    property: String,
    #[prost(string, tag = "3")]
    value: String,
}
#[derive(Message, serde::Serialize, serde::Deserialize)]
struct Update {
    #[prost(uint64, tag = "1")]
    seq: u64,
    #[prost(uint64, tag = "2")]
    base: u64,
    #[prost(message, repeated, tag = "3")]
    changes: Vec<Set>,
    #[prost(message, required, tag = "4")]
    effects: Effects,
    #[prost(bytes = "vec", tag = "5")]
    #[serde(with = "serde_bytes")]
    general: Vec<u8>,
}
fn flatten(edit: &Edit, path: &mut Vec<u32>, out: &mut Vec<Set>) -> bool {
    match edit {
        Edit::Properties(props) => {
            for (property, v) in props {
                let Value::String(value) = v else {
                    return false;
                };
                out.push(Set {
                    path: path.clone(),
                    property: property.clone(),
                    value: value.clone(),
                });
            }
        }
        Edit::Children(changes) => {
            for (i, child) in changes {
                path.push(*i as u32);
                if !flatten(child, path, out) {
                    return false;
                }
                path.pop();
            }
        }
        _ => return false,
    }
    true
}

impl Update {
    fn from_reply(r: Reply) -> io::Result<Self> {
        let mut u = Self {
            seq: r.view.id,
            effects: r.effects,
            ..Default::default()
        };
        if let Body::Delta { base, edit } = &r.view.root
            && matches!(edit, Edit::Children(_))
            && flatten(edit, &mut Vec::new(), &mut u.changes)
        {
            u.base = *base;
        } else {
            u.changes.clear();
            u.general = packed(&r.view.root)?;
        }
        Ok(u)
    }
    fn into_reply(self) -> io::Result<Reply> {
        let root = if !self.general.is_empty() {
            unpack(
                self.general
                    .strip_prefix(super::super::PACKED)
                    .ok_or_else(|| invalid("bad document escape"))?,
            )?
        } else {
            let mut children = Vec::new();
            for set in self.changes {
                let Some((&i, path)) = set.path.split_first() else {
                    return Err(invalid("empty property path"));
                };
                if path.len() > 32 {
                    return Err(invalid("property path too long"));
                }
                let mut edit = Edit::Properties([(set.property, Value::String(set.value))].into());
                for j in path.iter().rev() {
                    edit = Edit::Children(vec![(*j as usize, edit)]);
                }
                children.push((i as usize, edit));
            }
            Body::Delta {
                base: self.base,
                edit: Edit::Children(children),
            }
        };
        Ok(Reply {
            view: Snapshot {
                revision: None,
                session: 1,
                id: self.seq,
                ack: self.seq,
                last_rejected: None,
                stamp: 0,
                offer: None,
                root,
            },
            effects: self.effects,
        })
    }
}

// KMN1. Fixed field order, unsigned varints, little-endian f64, length-prefixed
// bytes/UTF-8. Unknown versions and trailing bytes are errors.
fn put(b: &mut Vec<u8>, mut n: u64) {
    while n >= 128 {
        b.push(n as u8 | 128);
        n >>= 7;
    }
    b.push(n as u8);
}
fn bytes(b: &mut Vec<u8>, data: &[u8]) {
    put(b, data.len() as u64);
    b.extend(data);
}
fn get(b: &mut &[u8]) -> io::Result<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let x = take(b, 1)?[0];
        if shift == 63 && x > 1 {
            break;
        }
        n |= u64::from(x & 127) << shift;
        if x < 128 {
            return Ok(n);
        }
    }
    Err(invalid("bad varint"))
}
fn read(b: &mut &[u8]) -> io::Result<Vec<u8>> {
    let len = usize::try_from(get(b)?).map_err(invalid)?;
    Ok(take(b, len)?.to_vec())
}
fn minimal(u: Update) -> Vec<u8> {
    let mut b = b"KMN1".to_vec();
    put(&mut b, u.seq);
    put(&mut b, u.base);
    let e = u.effects;
    b.extend(e.wake.to_le_bytes());
    put(&mut b, e.version.into());
    for v in [e.save, e.session, e.send, u.general] {
        bytes(&mut b, &v);
    }
    put(&mut b, u.changes.len() as u64);
    for set in u.changes {
        put(&mut b, set.path.len() as u64);
        for n in set.path {
            put(&mut b, n.into());
        }
        bytes(&mut b, set.property.as_bytes());
        bytes(&mut b, set.value.as_bytes());
    }
    b
}
fn parse(mut b: &[u8]) -> io::Result<Update> {
    let seq = get(&mut b)?;
    let base = get(&mut b)?;
    let effects = Effects {
        wake: f64::from_le_bytes(take(&mut b, 8)?.try_into().unwrap()),
        version: get(&mut b)?.try_into().map_err(invalid)?,
        save: read(&mut b)?,
        session: read(&mut b)?,
        send: read(&mut b)?,
    };
    let general = read(&mut b)?;
    let mut changes = Vec::new();
    let count = get(&mut b)?;
    if count > 1024 {
        return Err(invalid("too many sets"));
    }
    for _ in 0..count {
        let n = get(&mut b)?;
        if n > 32 {
            return Err(invalid("excessive path depth"));
        }
        let mut path = Vec::new();
        for _ in 0..n {
            path.push(get(&mut b)?.try_into().map_err(invalid)?);
        }
        changes.push(Set {
            path,
            property: String::from_utf8(read(&mut b)?).map_err(invalid)?,
            value: String::from_utf8(read(&mut b)?).map_err(invalid)?,
        });
    }
    if !b.is_empty() {
        return Err(invalid("trailing bytes"));
    }
    Ok(Update {
        seq,
        base,
        effects,
        general,
        changes,
    })
}
pub(super) fn encode(r: Reply, codec: u8) -> io::Result<Vec<u8>> {
    match codec {
        0 => packed(&r),
        1 => {
            let mut b = b"KPB1".to_vec();
            Update::from_reply(r)?.encode(&mut b).map_err(invalid)?;
            Ok(b)
        }
        2 => Ok(minimal(Update::from_reply(r)?)),
        3 => {
            let mut b = b"KMT1".to_vec();
            rmp_serde::encode::write(&mut b, &Update::from_reply(r)?).map_err(invalid)?;
            Ok(b)
        }
        _ => Err(invalid("unknown codec")),
    }
}
pub(super) fn decode(b: &[u8], codec: u8) -> io::Result<Reply> {
    match b.split_at_checked(4) {
        Some((b"KMB1", data)) if codec == 0 => unpack(data),
        Some((b"KPB1", data)) if codec == 1 => Update::decode(data).map_err(invalid)?.into_reply(),
        Some((b"KMN1", data)) if codec == 2 => parse(data)?.into_reply(),
        Some((b"KMT1", data)) if codec == 3 => unpack::<Update>(data)?.into_reply(),
        _ => Err(invalid("unsupported codec or version")),
    }
}
