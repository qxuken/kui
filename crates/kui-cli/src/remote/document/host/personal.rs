//! A server-side projection with its own event registry per visitor.
//! The principal is native context, never a field supplied by Invoke.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Cache {
    views: VecDeque<(String, Rc<RefCell<Personal>>)>,
}
impl Cache {
    pub(super) fn open(&mut self, id: &str) -> io::Result<Rc<RefCell<Personal>>> {
        let p = if let Some(i) = self.views.iter().position(|(k, _)| k == id) {
            self.views.remove(i).unwrap().1
        } else {
            // Only eight active connections are possible. Drop idle trees
            // first and change the epoch on a miss to prevent stale replay.
            if self.views.len() >= 16
                && let Some(i) = self
                    .views
                    .iter()
                    .position(|(_, p)| Rc::strong_count(p) == 1)
            {
                self.views.remove(i);
            }
            // A restarted host must not reuse an epoch under a restored clock.
            let epoch = ring::rand::generate::<[u8; 8]>(&ring::rand::SystemRandom::new())
                .map_err(|_| invalid("visitor epoch unavailable"))?
                .expose();
            Rc::new(RefCell::new(Personal {
                epoch: u64::from_le_bytes(epoch),
                previous: None,
                watches: Default::default(),
                document: None,
                grant: None,
                state: State::default(),
                last: Instant::now(),
                context: Value::Null,
                parent: 0,
            }))
        };
        p.borrow_mut().context = Value::Null;
        self.views.push_back((id.into(), p.clone()));
        Ok(p)
    }
}
pub(super) struct Personal {
    pub epoch: u64,
    pub(super) watches: VecDeque<(String, Rc<RefCell<super::origin::Watch>>)>,
    pub(super) document: Option<String>,
    previous: Option<(u64, Box<[u8]>)>,
    grant: Option<Value>,
    pub state: State,
    last: Instant,
    context: Value,
    parent: u64,
}
impl Personal {
    // One displaced base per visitor, at most 4 MiB across 16 entries.
    // This is never a source for a full response or a registry of actions.
    fn remember(&mut self, previous: Option<Node>, grant: Option<&Value>) {
        if self.grant.as_ref() != grant {
            if previous.is_none() {
                // Even an identical tree must start a fresh baseline when
                // the native grant changes.
                self.state.revision += 1;
            }
            self.grant = grant.cloned();
            self.previous = None;
        } else if let Some(root) = previous {
            self.previous = serde_json::to_vec(&root)
                .ok()
                .filter(|bytes| bytes.len() <= 256 * 1024)
                .map(|bytes| (self.state.revision - 1, bytes.into_boxed_slice()));
        }
    }

    pub(super) fn resume(&self, [epoch, revision]: [u64; 2]) -> Option<Body> {
        if epoch != self.epoch || revision == 0 {
            return None;
        }
        if self.state.revision == revision {
            return Some(Body::Resume {
                from: revision,
                change: None,
            });
        }
        let (old, bytes) = self.previous.as_ref()?;
        if revision != *old {
            return None;
        }
        let base = serde_json::from_slice(bytes).ok()?;
        Body::resume(revision, &base, self.state.root.as_ref()?)
    }

    pub(super) fn invalidate(&mut self) {
        self.context = Value::Null;
    }

    pub(super) fn refresh_for_action(&mut self, lua: &Lua, g: &channel::Grant) -> io::Result<()> {
        self.invalidate();
        self.refresh(lua, g, self.parent)
    }

    pub(super) fn update(&mut self, lua: &Lua, g: &channel::Grant, msg: Value) -> io::Result<()> {
        let mut ctx = g.context()?;
        if let Some(name) = &self.document {
            ctx["document"] = Value::String(name.clone());
        }
        let update = lua
            .globals()
            .get::<Function>("session_update")
            .map_err(invalid)?;
        let request = update
            .call::<Option<Table>>((
                lua.to_value(&ctx).map_err(invalid)?,
                lua.to_value(&msg).map_err(invalid)?,
            ))
            .map_err(invalid)?;
        if let Some(req) = request {
            let method = match req.get::<Option<String>>("interaction").map_err(invalid)? {
                Some(kind) if kind == "sign-in" => kind,
                Some(_) => return Err(invalid("unsupported interaction")),
                None => req.get::<String>("method").map_err(invalid)?,
            };
            let scope = req
                .get::<Option<String>>("scope")
                .map_err(invalid)?
                .unwrap_or_default();
            g.request(&method, &scope)?;
        }
        self.context = Value::Null;
        Ok(())
    }
    pub(super) fn refresh(
        &mut self,
        lua: &Lua,
        g: &channel::Grant,
        revision: u64,
    ) -> io::Result<()> {
        if self.parent != revision {
            self.parent = revision;
            self.context = Value::Null;
        }
        if !self.context.is_null() && self.last.elapsed() < Duration::from_millis(150) {
            return Ok(());
        }
        self.last = Instant::now();
        let ctx = g.context()?;
        if self.context == ctx {
            return Ok(());
        }
        let view = match &self.document {
            Some(name) => super::origin::export(lua, "session_documents", name)?,
            None => lua
                .globals()
                .get::<Function>("session_view")
                .map_err(invalid)?,
        };
        let root = view
            .call::<Table>(lua.to_value(&ctx).map_err(invalid)?)
            .map_err(invalid)?;
        let prompt = ctx.get("interaction").cloned().or_else(|| {
            ctx.get("grant")?
                .get("proof")
                .map(|id| serde_json::json!({"kind":"complete","id":id}))
        });
        let displaced = self
            .state
            .capture_interaction(lua, root, prompt.filter(|_| self.document.is_none()))
            .map_err(invalid)?;
        if self.state.shared() {
            return Err(invalid("personal projections require ordinary controls"));
        }
        self.remember(displaced, ctx.get("grant"));
        self.context = ctx;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(value: &str) -> Node {
        serde_json::from_value(json!({"kind":"Text","props":{"value":value}})).unwrap()
    }

    #[test]
    fn cursor_is_personal_bounded_and_invalidated_by_authority_or_eviction() {
        let mut cache = Cache::default();
        let alice = cache.open("Alice").unwrap();
        let epoch = alice.borrow().epoch;
        let mut a = alice.borrow_mut();
        a.state.root = Some(text("two"));
        a.state.revision = 2;
        a.remember(Some(text("one")), None);
        assert!(matches!(
            a.resume([epoch, 1]),
            Some(Body::Resume {
                change: Some(_),
                ..
            })
        ));
        assert!(matches!(
            a.resume([epoch, 2]),
            Some(Body::Resume { change: None, .. })
        ));
        assert!(a.resume([epoch, 0]).is_none() && a.resume([epoch, 3]).is_none());
        let bob = cache.open("Bob").unwrap();
        bob.borrow_mut().state.revision = 2;
        assert!(bob.borrow().resume([epoch, 2]).is_none());
        a.remember(Some(text(&"x".repeat(256 * 1024))), None);
        assert!(a.resume([epoch, 1]).is_none());
        a.remember(None, Some(&json!({"proof":"new"})));
        assert!(a.resume([epoch, 2]).is_none());
        a.state.revision += 1;
        a.remember(Some(text("private")), None);
        assert!(a.resume([epoch, 3]).is_none());
        drop(a);
        drop(alice);
        for i in 0..16 {
            cache.open(&i.to_string()).unwrap();
        }
        assert_eq!(cache.views.len(), 16);
        assert_ne!(cache.open("Alice").unwrap().borrow().epoch, epoch);
    }
}
