//! A server-side projection with its own event registry per visitor.
//! The principal is native context, never a field supplied by Invoke.
use super::*;
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Cache {
    views: VecDeque<(String, Rc<RefCell<Personal>>)>,
    next: u64,
}
impl Cache {
    pub(super) fn open(&mut self, id: &str, session: u64) -> Rc<RefCell<Personal>> {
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
            self.next += 1;
            Rc::new(RefCell::new(Personal {
                epoch: session + self.next,
                state: State::default(),
                last: Instant::now(),
                context: Value::Null,
                parent: 0,
            }))
        };
        p.borrow_mut().context = Value::Null;
        self.views.push_back((id.into(), p.clone()));
        p
    }
}
pub(super) struct Personal {
    pub epoch: u64,
    pub state: State,
    last: Instant,
    context: Value,
    parent: u64,
}
impl Personal {
    pub(super) fn update(&mut self, lua: &Lua, g: &channel::Grant, msg: Value) -> io::Result<()> {
        let ctx = g.context()?;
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
        let view = lua
            .globals()
            .get::<Function>("session_view")
            .map_err(invalid)?;
        let root = view
            .call::<Table>(lua.to_value(&ctx).map_err(invalid)?)
            .map_err(invalid)?;
        let prompt = ctx.get("interaction").cloned().or_else(|| {
            ctx.get("grant")?
                .get("proof")
                .map(|id| serde_json::json!({"kind":"complete","id":id}))
        });
        self.state
            .capture_interaction(lua, root, prompt)
            .map_err(invalid)?;
        if self.state.shared() {
            return Err(invalid("personal projections require ordinary controls"));
        }
        self.context = ctx;
        Ok(())
    }
}
