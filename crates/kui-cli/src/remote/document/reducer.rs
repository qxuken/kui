//! Prototype ABI 3 for a pure reducer packaged with a declarative Node tree.
//! The adapter lives in the child. Only the broker can commit its effects.
mod codec;
pub(super) mod retained;
use super::{
    Request, Snapshot, invalid, packed, patch::Body, surface::Source, unpack, viewer::Mount,
};
use kui_document::Node;
use mlua::{Lua, LuaString, Table};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeMap, io, rc::Rc};

fn stateless(mode: &u8) -> bool {
    *mode == 0
}
#[derive(Serialize, Deserialize)]
struct Turn {
    #[serde(default, skip_serializing_if = "stateless")]
    retain: u8,
    codec: u8,
    seq: u64,
    base: u64,
    request: Option<Request>,
    event: u8,
    time: f64,
    flags: u8,
    user: String,
    #[serde(with = "serde_bytes")]
    draft: Vec<u8>,
    #[serde(with = "serde_bytes")]
    session: Vec<u8>,
    #[serde(with = "serde_bytes")]
    record: Vec<u8>,
    version: u32,
}
#[derive(Clone, PartialEq, Serialize, Deserialize, prost::Message)]
struct Effects {
    #[prost(double, tag = "1")]
    wake: f64,
    #[prost(bytes = "vec", tag = "2")]
    #[serde(with = "serde_bytes")]
    save: Vec<u8>,
    #[prost(bytes = "vec", tag = "3")]
    #[serde(with = "serde_bytes")]
    session: Vec<u8>,
    #[prost(bytes = "vec", tag = "4")]
    #[serde(with = "serde_bytes")]
    send: Vec<u8>,
    #[prost(uint32, tag = "5")]
    version: u32,
}
#[derive(Serialize, Deserialize)]
struct Reply {
    view: Snapshot<Body>,
    effects: Effects,
}

#[derive(Deserialize)]
struct Template {
    #[serde(default)]
    operation_ids: bool,
    editor: u32,
    commands: BTreeMap<u32, String>,
    root: Node,
}
pub(super) struct Adapter {
    template: Template,
    state: Option<retained::WorkerState>,
    last: Option<(u64, Node)>,
    seq: u64,
    codec: u8,
}
pub(super) fn take<'a>(bytes: &mut &'a [u8], n: usize) -> io::Result<&'a [u8]> {
    let (a, b) = bytes
        .split_at_checked(n)
        .ok_or_else(|| invalid("short reducer result"))?;
    *bytes = b;
    Ok(a)
}
fn number(bytes: &mut &[u8]) -> io::Result<u32> {
    Ok(u32::from_le_bytes(take(bytes, 4)?.try_into().unwrap()))
}
pub(super) fn blob<'a>(bytes: &mut &'a [u8], limit: usize) -> io::Result<&'a [u8]> {
    let n = number(bytes)? as usize;
    if n > limit {
        return Err(invalid("effect budget exceeded"));
    }
    take(bytes, n)
}
fn bind(node: &mut Node, fields: &BTreeMap<&str, &str>) -> io::Result<()> {
    if let Some(Value::String(key)) = node.props.remove("$show")
        && fields.get(key.as_str()).is_none_or(|s| s.is_empty())
    {
        node.groups.clear();
        node.props = BTreeMap::from([("height".into(), 0.into())]);
        return Ok(());
    }
    if let Some(Value::String(key)) = node.props.remove("$bind") {
        let text = fields
            .get(key.as_str())
            .ok_or_else(|| invalid("unknown field"))?;
        node.props.insert("value".into(), Value::from(*text));
    }
    for child in node.groups.values_mut().flatten() {
        bind(child, fields)?;
    }
    Ok(())
}
impl Adapter {
    pub fn new(pack: &Source) -> io::Result<Self> {
        Ok(Self {
            state: None,
            template: serde_json::from_slice(&pack.member("document.json", 32 << 10)?)
                .map_err(invalid)?,
            last: None,
            seq: 0,
            codec: 0,
        })
    }
    // Both reducers retain their small, language-independent tick interface.
    // This translation never enters the viewer or its Lua environment.
    pub fn input(&mut self, data: &[u8]) -> io::Result<Vec<u8>> {
        let mut t: Turn = unpack(
            data.strip_prefix(super::PACKED)
                .ok_or_else(|| invalid("unknown turn version"))?,
        )?;
        if t.seq <= self.seq || t.user.len() > 255 {
            return Err(invalid("invalid reducer turn"));
        }
        if t.retain != 0 {
            if t.codec != 0 || t.retain > 2 {
                return Err(invalid("retained turns need MessagePack"));
            }
            self.state
                .get_or_insert_default()
                .prepare(&mut t, self.template.editor)?;
        } else if self.state.is_some() {
            return Err(invalid("retained mode switched"));
        }
        self.codec = t.codec;
        self.seq = t.seq;
        if self.last.as_ref().is_some_and(|(id, _)| *id != t.base) {
            self.last = None;
        }
        let mut text = None;
        let mut command = "";
        match t.request {
            Some(Request::Invoke { id, data, seq, .. }) if seq == t.seq => {
                if id == self.template.editor {
                    text = Some(
                        data["text"]
                            .as_str()
                            .ok_or_else(|| invalid("missing edit"))?
                            .to_owned(),
                    );
                } else {
                    command = self
                        .template
                        .commands
                        .get(&id)
                        .ok_or_else(|| invalid("unknown command"))?;
                }
            }
            None | Some(Request::FollowSlots) => (),
            _ => return Err(invalid("unsupported reducer request")),
        }
        let mut raw = vec![t.event];
        raw.extend(t.time.to_le_bytes());
        raw.push((t.flags & 3) | if text.is_some() { 4 } else { 0 });
        raw.push(t.user.len() as u8);
        raw.extend(t.user.as_bytes());
        for bytes in [
            t.draft.as_slice(),
            &t.session,
            text.as_deref().unwrap_or_default().as_bytes(),
            &t.record,
        ] {
            raw.extend((bytes.len() as u32).to_le_bytes());
            raw.extend(bytes);
        }
        raw.push(command.len().try_into().map_err(invalid)?);
        raw.extend(command.as_bytes());
        raw.extend(t.version.to_le_bytes());
        // An opt-in reducer may consume this candidate when proposing a new
        // write. A retry must use the ID in its accepted checkpoint.
        if self.template.operation_ids {
            raw.extend(crate::modules::operations::id()?.as_bytes());
        }
        if raw.len() > super::worker::SEMANTIC {
            return Err(invalid("reducer input limit"));
        }
        Ok(raw)
    }
    pub fn output(&mut self, mut data: &[u8]) -> io::Result<Vec<u8>> {
        let effects = Effects {
            wake: f64::from_le_bytes(take(&mut data, 8)?.try_into().unwrap()),
            save: blob(&mut data, 262144)?.to_vec(),
            session: blob(&mut data, 32768)?.to_vec(),
            send: blob(&mut data, 65536)?.to_vec(),
            version: number(&mut data)?,
        };
        let mut fields = BTreeMap::new();
        while !data.is_empty() {
            let len = take(&mut data, 1)?[0] as usize;
            let key = std::str::from_utf8(take(&mut data, len)?).map_err(invalid)?;
            let value = std::str::from_utf8(blob(&mut data, 131072)?).map_err(invalid)?;
            if fields.len() >= 64 || fields.insert(key, value).is_some() {
                return Err(invalid("bad fields"));
            }
        }
        let mut root = self.template.root.clone();
        bind(&mut root, &fields)?;
        let id = self.seq;
        if let Some(state) = &mut self.state {
            return state.propose(id, root, effects);
        }
        let body = Body::next(
            self.last.as_ref().map(|(_, n)| n),
            &root,
            self.last.as_ref().map_or(0, |(id, _)| *id),
            true,
        );
        self.last = Some((id, root));
        let view = Snapshot {
            revision: None,
            session: 1,
            id,
            ack: id,
            last_rejected: None,
            stamp: 0,
            offer: None,
            root: body,
        };
        codec::encode(Reply { view, effects }, self.codec)
    }
}

#[derive(Default)]
struct Stream {
    seq: u64,
    base: u64,
    accepted: Option<Snapshot>,
    proposed: Option<Snapshot>,
}
pub(super) fn install(lua: &Lua, host: &Table, source: &Source, retain: bool) -> mlua::Result<()> {
    let codec = match std::env::var("KUI_DOCUMENT_CODEC").as_deref() {
        Ok("protobuf") => 1,
        Ok("minimal") => 2,
        Ok("compact") => 3,
        Ok("msgpack") | Err(_) => 0,
        _ => return Err(mlua::Error::runtime("unknown document codec")),
    };
    if retain && codec != 0 {
        return Err(mlua::Error::runtime("retained mode needs MessagePack"));
    }
    let template: Template = serde_json::from_slice(&source.member("document.json", 32 << 10)?)
        .map_err(mlua::Error::external)?;
    host.set("operation_ids", template.operation_ids)?;
    let editor = template.editor;
    let stream = Rc::new(RefCell::new(Stream::default()));
    if retain {
        let reset = stream.clone();
        host.set(
            "reset_base",
            lua.create_function(move |_, ()| {
                // A grant change can supersede the initial recovery turn. The
                // next action still has to start with a seed in that case.
                let mut state = reset.borrow_mut();
                state.accepted = None;
                state.proposed = None;
                Ok(())
            })?,
        )?;
    }
    let turn = stream.clone();
    type Input = (
        String,
        f64,
        u8,
        String,
        LuaString,
        LuaString,
        Option<String>,
        LuaString,
        Option<u32>,
        u32,
        bool,
    );
    let make_turn = lua.create_function(move |lua, input: Input| {
        let (event, time, flags, user, draft, session, text, record, action, version, fault) =
            input;
        let mut s = turn.borrow_mut();
        s.seq += 1;
        let seq = s.seq;
        let warm = retain && s.accepted.is_some();
        s.base = if retain && !warm {
            0
        } else {
            s.accepted.as_ref().map_or(0, |v| v.id)
        };
        let request = if let Some(text) = text {
            Some(Request::Invoke {
                id: editor,
                data: if warm {
                    retained::edit(&s.accepted.as_ref().unwrap().root, &text)?
                } else {
                    serde_json::json!({"text":text})
                },
                seq,
                stamp: 0,
            })
        } else if let Some(id) = action {
            Some(Request::Invoke {
                id,
                data: Value::Null,
                seq,
                stamp: 0,
            })
        } else if event == "I" {
            Some(Request::FollowSlots)
        } else {
            None
        };
        let bytes = packed(&Turn {
            codec,
            seq,
            base: s.base,
            retain: if retain { 1 + u8::from(fault) } else { 0 },
            request,
            event: event.as_bytes()[0],
            time,
            flags,
            user,
            draft: if warm {
                Vec::new()
            } else {
                draft.as_bytes().to_vec()
            },
            session: if warm {
                Vec::new()
            } else {
                session.as_bytes().to_vec()
            },
            record: record.as_bytes().to_vec(),
            version,
        })?;
        lua.create_string(bytes)
    })?;
    host.set("turn", make_turn)?;
    let receive = stream.clone();
    host.set(
        "receive",
        lua.create_function(
            move |lua, (bytes, draft, edited): (LuaString, LuaString, Option<LuaString>)| {
                let mut s = receive.borrow_mut();
                let mut old = s.accepted.clone();
                let Reply { view, effects } = if retain {
                    let text = edited.as_ref().map(|v| v.to_str()).transpose()?;
                    retained::receive(
                        &bytes.as_bytes(),
                        s.base,
                        &draft.as_bytes(),
                        &mut old,
                        text.as_deref(),
                    )?
                } else {
                    codec::decode(&bytes.as_bytes(), codec)?
                };
                if view.id != s.seq
                    || view.ack != s.seq
                    || effects.save.len() > 262144
                    || effects.session.len() > 32768
                    || effects.send.len() > 65536
                    || !effects.wake.is_finite()
                {
                    return Err(mlua::Error::runtime("invalid effect batch"));
                }
                let proposal = view.expand(old)?;
                let root = Mount::default().node(lua, &proposal.root, true)?;
                s.proposed = Some(proposal);
                Ok((
                    root,
                    effects.wake,
                    lua.create_string(effects.save)?,
                    lua.create_string(effects.session)?,
                    lua.create_string(effects.send)?,
                    effects.version,
                ))
            },
        )?,
    )?;
    host.set(
        "commit",
        lua.create_function(move |_, ()| {
            let mut s = stream.borrow_mut();
            s.accepted = s.proposed.take();
            Ok(())
        })?,
    )
}

// Replay both the optimized and general representations against the real
// template. Compare the expanded documents, since equivalent patches can
// group adjacent assignments differently.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_edit_keeps_the_following_versioned_action() -> mlua::Result<()> {
        let lua = mlua::Lua::new();
        let install = lua.load(include_str!("components.lua")).into_function()?;
        lua.load(
            r#"
            local install=...
            function row(t) return t end
            column=row
            function text(t) return t end
            local function noop() end
            local turns={}
            local worker={send=noop,poll=function() return "reply",1 end}
            install({
                runtime="test",user="Alice",profile=function() return "local" end,
                worker=function() return worker end,
                turn=function(_,_,_,_,_,_,edit,_,action,version)
                    turns[#turns+1]={edit=edit,action=action,version=version}
                    return "request"
                end,
                receive=function()
                    return {{type="edit",value="accepted"},{fit_editor=true},{save_status=true}},
                        0,"draft","","",7
                end,
                commit=noop
            })
            local function frame()
                components.surface({now=1,viewport_h=720,request_frame_at=noop},{})
            end
            frame()
            frame()
            on_event({change={text="mine"}})
            frame()
            on_event({action_id=4})
            frame() -- discard stale proposal, submit latest edit
            frame() -- accept edit, submit the choice for the original revision
            frame()
            assert(#turns==4)
            assert(turns[3].edit=="mine" and not turns[3].action)
            assert(not turns[4].edit and turns[4].action==4 and turns[4].version==7)
            local _,_,_,_,busy=semantic_probe()
            assert(not busy)
        "#,
        )
        .call::<()>(install)
    }

    #[test]
    fn same_document_and_effects_through_all_reply_encodings() {
        let template: Template = serde_json::from_str(include_str!(
            "../../../../../examples/lua/folio/client/document.json"
        ))
        .unwrap();
        for codec in 0..=3 {
            let mut previous: Option<Snapshot> = None;
            for (index, (text, conflict)) in [
                ("", ""),
                ("One 🌊", ""),
                ("Two", "review"),
                ("Three", "review"),
                ("Four", ""),
            ]
            .into_iter()
            .enumerate()
            {
                let id = index as u64 + 1;
                let mut root = template.root.clone();
                bind(
                    &mut root,
                    &BTreeMap::from([
                        ("value", text),
                        ("status", "Online"),
                        ("detail", text),
                        ("shared", "Remote"),
                        ("conflict", conflict),
                    ]),
                )
                .unwrap();
                let body = Body::next(previous.as_ref().map(|v| &v.root), &root, id - 1, true);
                let effects = Effects {
                    wake: 0.125,
                    version: 42,
                    session: vec![1, 2],
                    send: vec![255, 0, 3],
                    save: vec![0; 4096],
                };
                let wire = codec::encode(
                    Reply {
                        view: Snapshot {
                            revision: None,
                            session: 1,
                            id,
                            ack: id,
                            last_rejected: None,
                            stamp: 0,
                            offer: None,
                            root: body,
                        },
                        effects: effects.clone(),
                    },
                    codec,
                )
                .unwrap();
                assert!(codec::decode(&wire, (codec + 1) % 4).is_err());
                if codec == 2 {
                    assert!(codec::decode(&wire[..wire.len() - 1], codec).is_err());
                }
                let reply = codec::decode(&wire, codec).unwrap();
                assert_eq!(reply.effects, effects);
                let view = reply.view.expand(previous).unwrap();
                assert_eq!(view.root, root);
                assert_eq!(view.ack, id);
                previous = Some(view);
            }
        }
    }
}
