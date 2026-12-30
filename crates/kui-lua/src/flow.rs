//! One driver per interpreter, shared by all reentrant extension handles.
//! Remove a placement from the registry before calling back into Lua.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use kui_core::{EventKind, Key, UiEvent, Value, WindowId};
use mlua::{Error, Function, Lua, Result, Table, Thread, Value as LuaValue};

const TIMER: &str = "$kui.flow";

struct Driver {
    owners: RefCell<HashMap<WindowId, HashMap<Key, Session>>>,
    serial: Cell<i64>,
    cancel_on_draw: RefCell<HashSet<(WindowId, Key)>>,
    module: Table,
    render: Function,
    close: Function,
    wait: Table,
    cancel: Table,
}

struct Session {
    name: String,
    declaration: Option<Function>,
    run: Function,
    launch: Option<Function>,
    ticket: i64,
    first_frame: Option<u64>,
    trigger: Option<kui_core::input::DeferredInput>,
    armed: bool,
    phase: Phase,
    reports: HashMap<(Key, EventKind, i64), Table>,
}

enum Phase {
    Ready(Option<Table>),
    Waiting(Thread, Table),
    Finished,
}

fn driver(lua: &Lua) -> Option<Rc<Driver>> {
    lua.app_data_ref::<Rc<Driver>>().map(|d| d.clone())
}

pub(super) fn register(lua: &Lua) -> Result<()> {
    lua.preload_module(
        "kui.flow",
        lua.create_function(|lua, ()| {
            // package.loaded may be cleared by a watch reload. Keep the same
            // private signals and monotonic tickets for the interpreter.
            if let Some(d) = driver(lua) {
                return Ok(d.module.clone());
            }
            let wait = lua.create_table()?;
            let cancel = lua.create_table()?;
            let bind = lua.create_function(bind)?;
            let event_prop = lua.create_function(|_, name: String| {
                Ok(kui_core::slot::is_event_prop(&name) && name != "on_")
            })?;
            let traceback = lua.create_function(|lua, ()| lua.traceback(None, 1))?;
            let (module, render): (Table, Function) = lua
                .load(include_str!("flow.lua"))
                .set_name("@kui/flow.lua")
                .call((bind, wait.clone(), cancel.clone(), traceback, event_prop))?;
            lua.set_app_data(Rc::new(Driver {
                owners: RefCell::default(),
                serial: Cell::new(0),
                cancel_on_draw: RefCell::default(),
                module: module.clone(),
                render,
                close: lua.globals().get::<Table>("coroutine")?.get("close")?,
                wait,
                cancel,
            }));
            Ok(module)
        })?,
    )
}

pub(super) fn is_waiting(lua: &Lua, window: WindowId, key: Key) -> bool {
    driver(lua).is_some_and(|d| {
        d.owners
            .borrow()
            .get(&window)
            .and_then(|m| m.get(&key))
            .is_some_and(|s| matches!(s.phase, Phase::Waiting(..)))
    })
}

// Schema nodes and component props iterate their raw fields. Stock
// controls instead read a named field, which can come from __index.
pub(super) fn bind_replies(ui: &mut kui_core::Ui<'_>, props: &Table) -> Result<()> {
    if super::BUILD_EXT.get().is_some_and(|b| b.flow) {
        props.for_each::<LuaValue, LuaValue>(|key, value| {
            if matches!(key, LuaValue::String(_)) {
                bind_reply(ui, &value, ReplySource::Node)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub(super) enum ReplySource {
    Node,
    Audio(Key),
    Picker,
}

// Give Lua a liveness check without keeping the underlying tag alive.
struct ReplyLifetime(std::sync::Weak<()>);

impl mlua::IntoLua for ReplyLifetime {
    fn into_lua(self, lua: &Lua) -> Result<LuaValue> {
        Ok(LuaValue::Function(lua.create_function(move |_, ()| {
            Ok(self.0.strong_count() != 0)
        })?))
    }
}

pub(super) fn bind_reply(
    ui: &mut kui_core::Ui<'_>,
    value: &LuaValue,
    source: ReplySource,
) -> Result<()> {
    if let LuaValue::Table(message) = value
        && let Some(meta) = message.metatable()
        && let LuaValue::Function(bind) = meta.raw_get::<LuaValue>("__kui_reply")?
        && matches!(message.raw_get::<LuaValue>("$flow")?, LuaValue::Table(_))
    {
        let lifetime = match source {
            ReplySource::Node => ui.core().recording_lifetime(),
            ReplySource::Audio(key) => ui.core().audio_tag_lifetime(key),
            ReplySource::Picker => ui.core().file_tag_lifetime(),
        };
        super::with_frame(ui, || bind.call::<()>(lifetime.map(ReplyLifetime)))?;
    }
    Ok(())
}

pub(super) fn handler(ui: &mut kui_core::Ui<'_>, node: &Table, name: &str) -> Result<LuaValue> {
    let value = node.get(name)?;
    if super::BUILD_EXT.get().is_some_and(|b| b.flow) {
        bind_reply(ui, &value, ReplySource::Node)?;
    }
    Ok(value)
}

// Bind once at component declaration. Each call from a view then looks
// up the session for that placement in the interpreter's shared driver.
fn bind(lua: &Lua, (run, launch): (Function, Option<Function>)) -> Result<Function> {
    lua.create_function(move |lua, (env, props, inst): (Table, Table, Table)| {
        let d = driver(lua).expect("flow module initialized");
        let window = WindowId(env.get::<Table>("window")?.get("id")?);
        let key = Key(inst.get::<i64>("key")? as u64);
        let name = kui_core::full_name(
            &inst.get::<String>("namespace")?,
            &inst.get::<String>("name")?,
        );
        let mut owner = d.take(window, key);
        if owner
            .as_ref()
            .is_some_and(|s| s.name != name || s.run != run)
        {
            d.retire(owner.take())?;
        }
        let mut s = owner.unwrap_or_else(|| Session {
            name,
            declaration: None,
            run: run.clone(),
            launch: launch.clone(),
            ticket: d.ticket(),
            first_frame: None,
            trigger: None,
            phase: Phase::Ready(None),
            reports: HashMap::new(),
            armed: false,
        });
        let view = d.draw(lua, &mut s, env, props);
        d.restore(window, key, s, view)
    })
}

impl Driver {
    fn ticket(&self) -> i64 {
        let ticket = self.serial.get() + 1;
        self.serial.set(ticket);
        ticket
    }

    fn take(&self, window: WindowId, key: Key) -> Option<Session> {
        self.owners.borrow_mut().get_mut(&window)?.remove(&key)
    }

    fn close_thread(&self, thread: Thread) -> Result<()> {
        let (ok, error): (bool, LuaValue) = self.close.call(thread)?;
        if !ok {
            return Err(Error::runtime(error.to_string()?));
        }
        Ok(())
    }

    fn failure(&self, thread: Thread, err: Error) -> Error {
        match self.close_thread(thread) {
            Err(cleanup) if cleanup.to_string() != err.to_string() => {
                Error::runtime(format!("{err}\n{cleanup}"))
            }
            _ => err,
        }
    }

    fn retire(&self, owners: impl IntoIterator<Item = Session>) -> Result<()> {
        let mut errors = Vec::new();
        for s in owners {
            if let Phase::Waiting(thread, _) = s.phase
                && let Err(err) = self.close_thread(thread)
            {
                errors.push(err.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(Error::runtime(errors.join("\n")))
        }
    }

    fn restore<T>(
        &self,
        window: WindowId,
        key: Key,
        mut s: Session,
        result: Result<T>,
    ) -> Result<T> {
        let result = match result {
            Err(err) => {
                let phase = std::mem::replace(&mut s.phase, Phase::Finished);
                if let Phase::Waiting(thread, _) = phase {
                    Err(self.failure(thread, err))
                } else {
                    Err(err)
                }
            }
            ok => ok,
        };
        if matches!(s.phase, Phase::Finished) {
            s.trigger = None;
            s.reports.clear();
            // Even a one-shot flow may fail in an edit callback while
            // its deadline is still scheduled. Cancel it on the next draw.
            s.armed = false;
            if s.launch.is_some() {
                s.phase = Phase::Ready(None);
                s.ticket = self.ticket();
                s.first_frame = None;
            }
        }
        self.owners
            .borrow_mut()
            .entry(window)
            .or_default()
            .insert(key, s);
        result
    }

    fn message(&self, lua: &Lua, ticket: i64, op: &str) -> Result<Table> {
        let body = lua.create_table()?;
        body.set("binding", "kui.flow")?;
        body.set("ticket", ticket)?;
        body.set("op", op)?;
        if op == "timeout" || op == "start" {
            body.set("timer_id", TIMER)?;
        }
        let msg = lua.create_table()?;
        msg.set("$flow", body)?;
        Ok(msg)
    }

    // Retain the original answers of undrained reports and final exits.
    // A saved click is never one of these reports.
    fn retain_reports(
        wait: &Table,
        ticket: i64,
        reports: &mut HashMap<(Key, EventKind, i64), Table>,
    ) -> Result<()> {
        let Some(answers) = wait.raw_get::<Option<Table>>("answers")? else {
            return Ok(());
        };
        let mut next = HashMap::new();
        let mut ui = super::FrameUi.borrow_mut()?;
        for (key, kind, message) in ui.core().pending_component_reports() {
            let Some(msg) = message.get("$flow") else {
                continue;
            };
            if msg.get("ticket") != Some(&Value::Int(ticket)) {
                continue;
            }
            if let Some(Value::Int(id)) = msg.get("id")
                && let Some(slot) = answers
                    .raw_get::<Option<Table>>(*id)?
                    .or_else(|| reports.get(&(key, kind, *id)).cloned())
            {
                next.insert((key, kind, *id), slot);
            }
        }
        *reports = next;
        Ok(())
    }

    fn draw(&self, lua: &Lua, s: &mut Session, env: Table, props: Table) -> Result<Table> {
        let frame = super::FrameUi.borrow_mut()?.core().frame_number();
        let first_draw = *s.first_frame.get_or_insert(frame) == frame;
        if first_draw {
            // An ignored repeat can arrive between the accepted event and
            // this draw. Only the accepted event initiated the new wait.
            if let Some(input) = &s.trigger {
                super::FrameUi
                    .borrow_mut()?
                    .core()
                    .set_fill_input(input.clone());
            }
        } else {
            s.trigger = None;
        }
        let mut start = None;
        let mut pending = None;
        match &mut s.phase {
            Phase::Ready(input) => {
                *input = Some(props.clone());
                let msg = self.message(lua, s.ticket, "start")?;
                if s.launch.is_none() && !s.armed {
                    s.armed = env
                        .get::<Function>("next_frame")?
                        .call((TIMER, msg.clone()))?;
                    if !s.armed {
                        return Err(Error::runtime("could not schedule flow start"));
                    }
                }
                start = Some(msg);
            }
            Phase::Waiting(_, wait) => {
                Self::retain_reports(wait, s.ticket, &mut s.reports)?;
                if !s.armed
                    && let Some(ms) = wait.get::<Option<f64>>("delay")?
                {
                    let msg = self.message(lua, s.ticket, "timeout")?;
                    s.armed = env.get::<Function>("after")?.call((TIMER, ms, msg))?;
                    if !s.armed {
                        return Err(Error::runtime("could not schedule flow timer"));
                    }
                }
                pending = Some(wait.clone());
            }
            Phase::Finished => {}
        }
        if !s.armed {
            env.get::<Function>("cancel_timer")?.call::<()>(TIMER)?;
        }
        // The timer above continues the initiating input. A newly
        // rendered question can receive its own child's on-mount reply.
        if first_draw && pending.is_some() {
            super::FrameUi.borrow_mut()?.core().begin_input_scope();
        }
        self.render
            .call((s.launch.clone(), props, s.ticket, pending, start))
    }

    fn dispatch(
        &self,
        lua: &Lua,
        s: &mut Session,
        msg: &Value,
        ev: &UiEvent,
        event: Table,
    ) -> Result<LuaValue> {
        if msg.get("ticket") != Some(&Value::Int(s.ticket)) {
            return Ok(LuaValue::Nil);
        }
        let timer = ev.event == EventKind::Timer;
        let op = msg.get_str("op");
        // OS repeat is useful within an editor. It must not choose the
        // next answer or launch again when focus returns to the opener.
        // A saved child click or held menu drag can resolve through
        // the current handler even though it began before this ticket.
        let stale = ev
            .placement_input_frame()
            .zip(s.first_frame)
            .is_some_and(|(input, first)| input < first);
        // A private start timer belongs to a new placement. Its parent
        // may have heard a repeating key before mounting this component.
        if !timer && (stale || (ev.is_key_repeat() && matches!(op, Some("start" | "reply")))) {
            return Ok(LuaValue::Nil);
        }
        let (thread, answer) = match (&s.phase, op) {
            (Phase::Ready(Some(props)), Some("start")) if timer == s.launch.is_none() => (
                lua.create_thread(s.run.clone())?,
                LuaValue::Table(props.clone()),
            ),
            (Phase::Waiting(thread, _), Some("timeout")) if timer && s.armed => {
                (thread.clone(), LuaValue::Nil)
            }
            (Phase::Waiting(_, wait), Some("edit")) if !timer => {
                if let Some(edit) = wait.get::<Option<Function>>("edit")? {
                    edit.call::<()>(event)?;
                }
                return Ok(LuaValue::Nil);
            }
            (Phase::Waiting(thread, wait), Some("reply")) if !timer => {
                let Some(Value::Int(id)) = msg.get("id") else {
                    return Ok(LuaValue::Nil);
                };
                let Some(answers) = wait.get::<Option<Table>>("answers")? else {
                    return Ok(LuaValue::Nil);
                };
                let slot = if let Some(report) = s.reports.get(&(ev.key, ev.event, *id)) {
                    report.clone()
                } else {
                    let Some(slot) = answers.raw_get::<Option<Table>>(*id)? else {
                        return Ok(LuaValue::Nil);
                    };
                    if let Some(live) = slot.get::<Option<Function>>("live")?
                        && !live.call::<bool>(())?
                    {
                        return Ok(LuaValue::Nil);
                    }
                    slot
                };
                (thread.clone(), slot.raw_get("value")?)
            }
            _ => return Ok(LuaValue::Nil),
        };
        s.phase = Phase::Finished;
        s.reports.clear();
        s.armed = false;
        // xpcall unwound the guards before mlua consumed the error.
        // Closing that failed thread again would report a spurious error.
        let (signal, pending) = thread.resume::<(LuaValue, LuaValue)>((answer, event))?;
        if thread.is_finished() {
            return Ok(signal);
        }
        match (signal, pending) {
            (LuaValue::Table(tag), LuaValue::Table(wait)) if tag == self.wait => {
                s.phase = Phase::Waiting(thread, wait);
                s.trigger = Some(ev.deferred_input());
                s.ticket = self.ticket();
                s.first_frame = None;
            }
            (LuaValue::Table(tag), _) if tag == self.cancel => self.close_thread(thread)?,
            _ => {
                let err = Error::runtime("use flow.wait or flow.sleep to suspend");
                return Err(self.failure(thread, err));
            }
        }
        Ok(LuaValue::Nil)
    }
}

// None means this message belongs to the ordinary Lua handler.
pub(super) fn event(
    lua: &Lua,
    ev: &UiEvent,
    event: &Table,
    at: &Table,
) -> Result<Option<LuaValue>> {
    let (Some(key), Some(msg)) = (ev.instance, ev.payload.get("$flow")) else {
        return Ok(None);
    };
    if !matches!(msg.get("ticket"), Some(Value::Int(_)))
        || !matches!(
            msg.get_str("op"),
            Some("start" | "reply" | "edit" | "timeout")
        )
    {
        return Ok(None);
    }
    let Some(d) = driver(lua) else {
        return Ok(None);
    };
    let name = at.get::<Option<String>>("component")?;
    // A final leave or an undrained report can outlive a flow declaration.
    // Ordinary scripts can also use a field called "$flow".
    let retired = || {
        let generated = msg.get_str("binding") == Some("kui.flow")
            && msg
                .get_int("ticket")
                .is_some_and(|n| (1..=d.serial.get()).contains(&n));
        Ok(generated.then_some(LuaValue::Nil))
    };
    let Some(mut s) = d.take(ev.window, key) else {
        return retired();
    };
    let result = if name.as_deref() == Some(&s.name) {
        d.dispatch(lua, &mut s, msg, ev, event.clone()).map(Some)
    } else {
        retired()
    };
    d.restore(ev.window, key, s, result)
}

// A script can replace a declaration without changing the placement
// name or key. Retire before running the new view, even for a plain
// function. A reload already closed the thread outside the frame.
pub(super) fn before_draw(
    lua: &Lua,
    ui: &mut kui_core::Ui<'_>,
    key: Key,
    view: Option<&Function>,
) -> Result<()> {
    let Some(d) = driver(lua) else { return Ok(()) };
    let core = ui.core();
    let window = core.env.window.id;
    let changed = d
        .owners
        .borrow()
        .get(&window)
        .and_then(|m| m.get(&key))
        .is_some_and(|s| s.declaration.as_ref() != view);
    if d.cancel_on_draw.borrow_mut().remove(&(window, key)) || changed {
        core.cancel_timer(TIMER);
        d.retire(d.take(window, key))?;
    }
    Ok(())
}

// Drawing includes lowering deferred builders. A failed prompt must
// never time out and commit a choice the user had no chance to see.
pub(super) fn after_draw(
    ext: &super::LuaExtension,
    ui: &mut kui_core::Ui<'_>,
    key: Key,
    view: Function,
    result: std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    let Some(d) = driver(&ext.lua) else {
        return result;
    };
    let core = ui.core();
    let window = core.env.window.id;
    let Some(mut s) = d.take(window, key) else {
        return result;
    };
    s.declaration = Some(view);
    if result.is_err() {
        core.cancel_timer(TIMER);
        s.armed = false;
        if matches!(s.phase, Phase::Ready(_)) {
            s.phase = Phase::Finished;
        }
    }
    d.restore(window, key, s, result.map_err(Error::runtime))
        .map_err(|e| {
            ext.event_error(format!("kui-lua: '{}' flow view: {e}", ext.name));
            e.to_string()
        })
}

pub(super) fn unmount(lua: &Lua, window: WindowId, key: Option<Key>) -> Result<()> {
    let Some(d) = driver(lua) else { return Ok(()) };
    if let Some(key) = key {
        d.cancel_on_draw.borrow_mut().remove(&(window, key));
        d.retire(d.take(window, key))
    } else {
        d.cancel_on_draw.borrow_mut().retain(|(w, _)| *w != window);
        let owners = d.owners.borrow_mut().remove(&window).unwrap_or_default();
        d.retire(owners.into_values())
    }
}

/// Retire sessions after a host has successfully committed a script reload.
/// A failed reload retains the old placements and their pending waits.
pub fn reset_flows(lua: &Lua) -> Result<()> {
    let Some(d) = driver(lua) else { return Ok(()) };
    let owners = std::mem::take(&mut *d.owners.borrow_mut());
    for (window, sessions) in &owners {
        d.cancel_on_draw
            .borrow_mut()
            .extend(sessions.keys().map(|key| (*window, *key)));
    }
    d.retire(owners.into_values().flat_map(HashMap::into_values))
}
