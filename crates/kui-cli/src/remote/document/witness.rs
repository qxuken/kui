//! Client-held observations for the loopback document prototype.
//! With sharing enabled, trusted viewers volunteer the same checks on each other’s observations.
use super::{invalid, shared};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Point {
    position: i64,
    stamp: String,
}

impl Point {
    pub fn decode(raw: &[u8]) -> io::Result<Self> {
        if raw.len() != 24 {
            return Err(invalid("invalid observation"));
        }
        let position = i64::from_le_bytes(raw[..8].try_into().unwrap());
        if position <= 0 {
            return Err(invalid("invalid position"));
        }
        let stamp = format!("{:032x}", u128::from_be_bytes(raw[8..].try_into().unwrap()));
        Ok(Self { position, stamp })
    }
    pub(super) fn encode(&self) -> io::Result<shared::Observation> {
        let mut raw = [0; 24];
        raw[..8].copy_from_slice(&self.position.to_le_bytes());
        let stamp = u128::from_str_radix(&self.stamp, 16).map_err(invalid)?;
        raw[8..].copy_from_slice(&stamp.to_be_bytes());
        Ok(raw)
    }
}

fn history(path: &Path) -> io::Result<Connection> {
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(invalid)
}

pub(super) fn tip(path: &Path) -> io::Result<Point> {
    history(path)?
        .query_row(
            "SELECT position,stamp FROM continuity ORDER BY position DESC LIMIT 1",
            [],
            |r| {
                Ok(Point {
                    position: r.get(0)?,
                    stamp: r.get(1)?,
                })
            },
        )
        .map_err(invalid)
}

pub(super) fn check(path: &Path, point: &Point) -> io::Result<Option<&'static str>> {
    let db = history(path)?;
    let (position, stamp): (i64, Option<String>) = db
        .query_row(
            "SELECT max(position), (SELECT stamp FROM continuity WHERE position=?1) FROM continuity",
            [point.position],
            |r| Ok((r.get(0)?,r.get(1)?)),
        )
        .map_err(invalid)?;
    Ok(if point.position > position {
        Some("rollback")
    } else if stamp.is_none() {
        Some("unknown")
    } else if stamp.as_ref() != Some(&point.stamp) {
        Some("fork")
    } else {
        None
    })
}

#[derive(Default)]
pub(super) struct Pin {
    path: Option<PathBuf>,
    store: Option<shared::Store>,
    seen: Option<Point>,
    pub blocked: Option<&'static str>,
}
impl Pin {
    pub fn open(dir: &Path) -> io::Result<Self> {
        let path = dir.join("witness.json");
        if let Some(mut store) = shared::Store::open(&dir.join("witness"))? {
            let seen = store.read()?.as_deref().map(Point::decode).transpose()?;
            return Ok(Self {
                store: Some(store),
                seen,
                ..Self::default()
            });
        }
        let seen = match std::fs::read(&path) {
            Ok(bytes) => Some(serde_json::from_slice(&bytes).map_err(invalid)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        Ok(Self {
            path: Some(path),
            store: None,
            seen,
            blocked: None,
        })
    }
    pub fn seen(&self) -> Option<Point> {
        self.seen.clone()
    }
    pub fn accept(
        &mut self,
        props: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> io::Result<()> {
        if let Some(reason) = props.get("witness_error").and_then(|v| v.as_str()) {
            self.blocked = Some(match reason {
                "rollback" => "Client saw newer history · Writes paused",
                "fork" => "Client saw another history · Writes paused",
                _ => "History unavailable · Writes paused",
            });
            return Err(invalid(reason));
        }
        let Some(value) = props.get("witness_point") else {
            if self.seen.is_some() {
                return Err(invalid("missing witness point"));
            }
            return Ok(());
        };
        let point: Point = serde_json::from_value(value.clone()).map_err(invalid)?;
        if point.stamp.len() != 32
            || !point.stamp.bytes().all(|c| c.is_ascii_hexdigit())
            || point.position <= 0
        {
            return Err(invalid("invalid witness point"));
        }
        if let Some(prior) = &self.seen {
            if prior == &point {
                self.blocked = None;
                return Ok(());
            }
            if point.position <= prior.position {
                return Err(invalid("witness regression"));
            }
        }
        let raw = point.encode()?;
        if let Some(store) = &mut self.store {
            store.save(&raw)?;
        } else if let Some(path) = &self.path {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            tmp.write_all(&serde_json::to_vec(&point).map_err(invalid)?)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path).map_err(|e| e.error)?;
        }
        shared::publish(shared::DOC, raw);
        self.seen = Some(point);
        self.blocked = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cold_viewer_preserves_the_last_good_observation() {
        let dir = tempfile::tempdir().unwrap();
        let view = |n| {
            [(
                "witness_point".to_owned(),
                json!({"position":n,"stamp":"c".repeat(32)}),
            )]
            .into()
        };
        let mut pin = Pin::open(dir.path()).unwrap();
        pin.accept(&view(5)).unwrap();
        let prior = pin.seen();
        drop(pin);
        let mut pin = Pin::open(dir.path()).unwrap();
        assert_eq!(pin.seen(), prior);
        assert!(pin.accept(&view(4)).is_err());
        let failure = [("witness_error".to_owned(), json!("fork"))].into();
        assert!(pin.accept(&failure).is_err());
        assert!(pin.blocked.is_some());
        assert_eq!(Pin::open(dir.path()).unwrap().seen(), prior);
        pin.accept(&view(5)).unwrap();
        assert!(pin.blocked.is_none());
    }
}
