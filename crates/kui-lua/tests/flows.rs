//! Drive flows through real placements, timers, child emits and input.
use kui_core::{Core, Extensions, Key, NodeSpec, Size, UiEvent, Value, Vec2, testing};
use kui_lua::LuaExtension;
use std::sync::{Arc, Mutex};

struct Rig {
    fresh: bool,
    core: Core,
    exts: Extensions,
    lua: mlua::Lua,
    host: Vec<UiEvent>,
    errors: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    fn new(body: &str) -> Self {
        let ask = include_str!("../../../addons/kit/host/lua/kit/ask.lua");
        let src = format!(
            "package.preload['kit.ask'] = function()\n{ask}\nend\nlocal flow = require('kui.flow')\nlocal ask = require('kit.ask')\n{body}"
        );
        let ext = LuaExtension::from_source("@workflow.lua", &src).unwrap();
        let lua = ext.lua().clone();
        let errors = Arc::new(Mutex::new(Vec::new()));
        let log = errors.clone();
        kui_lua::set_event_error_handler(&lua, move |err| log.lock().unwrap().push(err));
        let mut exts = Extensions::new();
        exts.push_as("kit", Box::new(kui_kit::extension().unwrap()))
            .unwrap();
        exts.push_as("demo", Box::new(ext)).unwrap();
        Self {
            core: Core::new(),
            fresh: false,
            exts,
            lua,
            host: Vec::new(),
            errors,
        }
    }

    fn route(&mut self, events: Vec<UiEvent>) {
        self.exts.route(events, |e| self.host.push(e));
    }

    fn draw(&mut self, now: f64, stage: &str) {
        let warnings = self.draw_with_diagnostics(now, stage);
        assert!(warnings.is_empty(), "{warnings}");
    }

    fn build(&mut self, now: f64, stage: &str) {
        self.core.set_time(now);
        let mut ui = self
            .core
            .frame_with(Size::new(850., 560.), 1., &mut self.exts);
        Self::place(&mut ui, stage, self.fresh);
        ui.finish();
    }

    fn place(ui: &mut kui_core::Ui<'_>, stage: &str, fresh: bool) {
        ui.configure_root(NodeSpec::column().fill());
        if !stage.is_empty() {
            ui.component(
                "demo/main",
                &Value::map([
                    ("stage", Value::str(stage)),
                    ("fresh", Value::Bool(fresh)),
                    ("label", Value::str("Start")),
                    ("onDone", Value::map([("kind", Value::str("done"))])),
                ]),
            );
        }
    }

    // Let Kui retry a lazy crossing within one presented build. Keep
    // routing separate so tests can inspect or delay the batch.
    fn bounded_draw(&mut self, now: f64, stage: &str) -> Vec<UiEvent> {
        self.core.set_time(now);
        self.core
            .build_settled(Size::new(850., 560.), 1., Some(&mut self.exts), |ui| {
                Self::place(ui, stage, self.fresh)
            });
        self.core.take_pending_events()
    }

    fn draw_before_routing(&mut self, now: f64, stage: &str) -> Vec<UiEvent> {
        self.build(now, stage);
        self.core.take_pending_events()
    }

    fn draw_with_diagnostics(&mut self, now: f64, stage: &str) -> String {
        let batch = self.draw_before_routing(now, stage);
        self.route(batch);
        let warnings = self.core.take_warnings();
        warnings
            .into_iter()
            .map(|w| w.message)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn settle(&mut self, now: f64, stage: &str) {
        for offset in [0., 0.01, 0.2] {
            self.draw(now + offset, stage);
        }
    }

    fn node(&mut self, label: &str) -> (Key, Vec2) {
        let tree = self.core.access_tree();
        let node = tree
            .nodes
            .iter()
            .find(|n| n.name.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("missing {label}, errors {:?}", self.errors));
        let r = node.rect;
        (node.key, Vec2::new(r.x + r.w / 2., r.y + r.h / 2.))
    }

    fn click(&mut self, label: &str) -> Vec<UiEvent> {
        let at = self.node(label).1;
        let batch = testing::click(&mut self.core, at);
        self.route(batch.clone());
        batch
    }

    fn clean(&self) {
        let errors = self.errors.lock().unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn releasing_on_the_next_prompt_does_not_answer_it() {
    let mut r = Rig::new(
        r#"
        components = { main = flow.component(function()
          local go = { {id="go",label="Continue"} }
          assert(ask.countdown {title="First", delay=500, choices=go} == nil)
          local answer = ask.choice {title="Second", choices=go}
          return emit("on_done", {answer=answer})
        end) }
    "#,
    );
    for _ in 0..3 {
        r.draw(1., "a");
    }
    r.draw(1.35, "a");
    let (first, at) = r.node("Continue");
    let press = testing::press(&mut r.core, at);
    r.route(press);
    r.settle(1.55, "a");
    assert_ne!(first, r.node("Continue").0);
    let release = testing::release(&mut r.core);
    r.route(release);
    r.draw(2., "a");
    assert!(r.host.is_empty());
    r.click("Continue");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn a_duplicate_child_click_cannot_confirm_the_next_page() {
    let mut r = Rig::new(
        r#"
        components = { main = ask.action(function()
          if ask.confirm {title="First?", accept="Apply", decline="Keep"}
            and ask.confirm {title="Second?", accept="Apply", decline="Keep"} then
            return { accepted=true }
          end
        end) }
    "#,
    );
    r.settle(0., "a");
    let start = r.node("Start").0;
    r.core.set_focus(Some(start));
    r.click("Start");
    r.settle(1., "a");
    assert_eq!(r.core.focus(), Some(r.node("Keep").0));
    let replay = r.click("Apply");
    r.settle(2., "a");
    assert_eq!(r.core.focus(), Some(r.node("Keep").0));
    r.route(replay);
    r.settle(3., "a");
    assert!(r.host.is_empty());
    r.click("Apply");
    r.settle(4., "a");
    assert_eq!(r.host.len(), 1);
    assert_eq!(r.core.focus(), Some(start));
    r.clean();
}

#[test]
fn forwarded_child_in_a_memo_keeps_its_owner_and_cannot_overwrite_the_answer() {
    for stage in ["value", "op"] {
        let mut r = Rig::new(
            r#"
            components = {
              main = flow.component(function(p)
                local answer, ev = flow.wait(function(reply, _, ticket)
                  return memo("guest", {ticket=ticket}, function()
                    local answer = false
                    if p.stage == "value" then answer = "my-answer" end
                    return component("demo/forward", {}, {
                      component("demo/child", { ["on_"..p.stage] = reply(answer), field=p.stage })
                    })
                  end)
                end)
                assert(ev[p.stage].data == "raw")
                return emit("on_done", { answer=answer })
              end),
              forward = function() return component("demo/card", {}, { children() }) end,
              card = function() return row { children() } end,
              child = function(_, p)
                return button {label="Answer", on_click={field=p.field}}
              end,
            }
            function on_event(ev) return emit("on_"..ev.field, { data="raw" }) end
        "#,
        );
        r.settle(0., stage);
        r.settle(1., "rerender");
        r.click("Answer");
        r.clean();
        assert_eq!(r.host.len(), 1, "{stage}");
        let expected = if stage == "value" {
            Value::str("my-answer")
        } else {
            Value::Bool(false)
        };
        assert_eq!(
            r.host[0].payload.get("done").unwrap().get("answer"),
            Some(&expected)
        );
    }
}

#[test]
fn replacing_a_nested_flow_releases_it_before_the_next_component_draws() {
    for next in ["b", "plain"] {
        let mut r = Rig::new(
            r#"
            closed = 0
            local function job(name)
              return flow.component(function()
                local guard <close> = setmetatable({}, {__close=function() closed=closed+1 end})
                flow.wait(function(reply)
                  return button { label=name..closed, on_click=reply(true) }
                end)
                return emit("on_done",{name=name})
              end)
            end
            components = {
              main = function(_,p)
                return column {component("demo/"..p.stage,{key="same",on_done={handler=p.stage}})}
              end,
              a = job("A"), b = job("B"),
              plain = function() return button {label="Plain"..closed} end,
            }
            function on_event(ev)
              return emit("on_done",{result=ev.done.name.." via "..ev.handler})
            end
        "#,
        );
        r.settle(0., "a");
        r.node("A0");
        r.settle(1., next);
        assert_eq!(r.lua.globals().get::<i32>("closed").unwrap(), 1);
        if next == "b" {
            r.click("B1");
            assert_eq!(
                r.host[0].payload.get("done").unwrap().get_str("result"),
                Some("B via b")
            );
        } else {
            r.node("Plain1");
        }
        r.clean();
    }
}

#[test]
fn invalid_completions_never_reach_the_host() {
    for result in [
        "{emit('on_done',{}), {bogus=4}}",
        "{emit('on_done',{}), emit('done',{})}",
        "{emit('on_done',{}), emit('on_',{})}",
        "{[2]=emit('on_done',{})}",
        "{name='Ada'}",
        "{['$emit']='on_done', {bogus=4}}",
        "42",
    ] {
        let mut r = Rig::new(&format!(
            "components = {{main = flow.component(function() return {result} end)}}"
        ));
        r.settle(0., "a");
        assert!(r.host.is_empty());
        let errors = r.errors.lock().unwrap().join("\n");
        assert!(
            errors.contains("dense list") && errors.contains("flow.lua:"),
            "{errors}"
        );
    }
}

#[test]
fn body_and_cleanup_errors_are_both_reported() {
    let mut r = Rig::new(
        r#"
        components = {main = flow.component(function()
          local guard <close> = setmetatable({}, {__close=function() error("failed cleanup") end})
          error("failed resume")
        end)}
    "#,
    );
    r.settle(0., "a");
    let errors = r.errors.lock().unwrap().join("\n");
    for needle in [
        "failed resume",
        "failed cleanup",
        "stack traceback",
        "workflow.lua:",
    ] {
        assert!(errors.contains(needle), "{errors}");
    }
}

#[test]
fn cleanup_and_user_unmount_are_independent() {
    let mut r = Rig::new(
        r#"
        components = {main = flow.component(function()
          local guard <close> = setmetatable({}, {__close=function() error("failed cleanup") end})
          flow.sleep(10000)
        end)}
        function on_unmount() error("failed hook") end
    "#,
    );
    r.settle(0., "a");
    r.settle(1., "");
    let errors = r.errors.lock().unwrap().join("\n");
    for needle in ["failed cleanup", "failed hook"] {
        assert_eq!(errors.matches(needle).count(), 1, "{errors}");
    }
}

#[test]
fn unknown_replies_do_not_consume_the_wait_and_stale_replies_cannot_restart_it() {
    let mut r = Rig::new(
        r#"
        local function question(reply)
          return button {label="Answer", on_click=reply(false)}
        end
        components = {main = flow.component(function()
          assert(flow.wait(question, 5000) == false)
          assert(flow.wait(question) == false)
          return {emit("on_unwired",{}), emit("on_done",{ok=true})}
        end)}
    "#,
    );
    r.settle(0., "a");
    let at = r.node("Answer").1;
    let batch = testing::click(&mut r.core, at);
    let original = batch
        .iter()
        .find(|e| e.payload.get("$flow").is_some())
        .unwrap();
    let token = original
        .payload
        .get("$flow")
        .unwrap()
        .get("ticket")
        .unwrap();
    for id in [Value::Null, Value::Int(12345), Value::Bool(false)] {
        let mut e = original.clone();
        e.payload = Value::map([(
            "$flow",
            Value::map([
                ("ticket", token.clone()),
                ("op", Value::str("reply")),
                ("id", id),
            ]),
        )]);
        r.route(vec![e]);
    }
    let mut fake_timer = original.clone();
    fake_timer.payload = Value::map([(
        "$flow",
        Value::map([("ticket", token.clone()), ("op", Value::str("timeout"))]),
    )]);
    r.route(vec![fake_timer]);
    r.route(batch.clone());
    r.settle(1., "a");
    r.route(batch.clone());
    assert!(r.host.is_empty());
    r.click("Answer");
    assert_eq!(r.host.len(), 1);
    r.draw(2., "");
    r.settle(3., "a");
    r.route(batch);
    r.settle(4., "a");
    r.click("Answer");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn ordinary_messages_in_the_same_interpreter_reach_the_script() {
    let mut r = Rig::new(
        r#"
        components = {
          job = flow.component(function() flow.sleep(5000) end),
          main = function()
            return column {
              component("demo/job", {}),
              button {label="Custom", on_click={["$flow"]={ticket=1,op="start"}}},
            }
          end,
        }
        function on_event(ev) if ev["$flow"] then return emit("on_done", {}) end end
    "#,
    );
    r.settle(0., "a");
    r.click("Custom");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn a_window_can_retire_its_wait_without_disturbing_an_identical_key() {
    let mut r = Rig::new(
        r#"
        closed = ""
        components = {main=flow.component(function(props)
          local guard <close> = setmetatable({}, {__close=function() closed=closed..props.stage end})
          flow.wait(function(reply) return button {label="Go",on_click=reply(true)} end)
          return emit("on_done", {stage=props.stage})
        end)}
    "#,
    );
    let mut other = Core::new_in(r.core.session());
    let id = kui_core::WindowId(2);
    other.env.window.id = id;
    r.settle(0., "a");
    std::mem::swap(&mut other, &mut r.core);
    r.settle(0., "b");
    let at = r.node("Go").1;
    let mut wrong = testing::click(&mut r.core, at);
    for ev in &mut wrong {
        ev.window = kui_core::WindowId::MAIN;
    }
    r.route(wrong);
    assert!(r.host.is_empty());
    r.exts.forget_window(id);
    r.exts.forget_window(id);
    assert_eq!(r.lua.globals().get::<String>("closed").unwrap(), "b");
    std::mem::swap(&mut other, &mut r.core);
    r.click("Go");
    assert_eq!(r.host.len(), 1);
    assert_eq!(r.lua.globals().get::<String>("closed").unwrap(), "ba");
    r.clean();
}

#[test]
fn malformed_yield_reports_the_reason_and_allows_another_launch() {
    let mut r = Rig::new(
        r#"
        local first=true
        components = {main = ask.action(function()
          if first then first=false; coroutine.yield({}) end
          return {ok=true}
        end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Start");
    assert!(r.errors.lock().unwrap().remove(0).contains("use flow.wait"));
    r.settle(1., "a");
    r.click("Start");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn declining_returns_false_and_a_duplicate_start_does_not_replace_the_wait() {
    let mut r = Rig::new(
        r#"
        components = {main = ask.action(function()
          local accepted = ask.confirm { title="Change?", accept="Change", decline="Keep" }
          return {accepted=accepted}
        end)}
    "#,
    );
    r.settle(0., "a");
    let start = r.click("Start");
    r.settle(1., "a");
    let key = r.node("Keep").0;
    r.route(start);
    r.settle(2., "a");
    assert_eq!(key, r.node("Keep").0);
    r.click("Keep");
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get("accepted"),
        Some(&Value::Bool(false))
    );
    r.clean();
}

#[test]
fn reload_attempts_every_cleanup_even_when_guards_fail() {
    let mut r = Rig::new(
        r#"
        components = {
          main = function() return column {component("demo/job",{id="first"}),component("demo/job",{id="second"})} end,
          job = flow.component(function(p)
            local guard <close> = setmetatable({}, {__close=function() error(p.id.." guard failed") end})
            flow.sleep(10000)
          end),
        }
    "#,
    );
    r.settle(0., "a");
    let errors = kui_lua::reset_flows(&r.lua).unwrap_err().to_string();
    for needle in ["first guard failed", "second guard failed"] {
        assert!(errors.contains(needle), "{errors}");
    }
    kui_lua::reset_flows(&r.lua).unwrap();
    r.clean();
}

#[test]
fn input_restores_launcher_focus() {
    check_focus(false)
}
#[test]
fn focus_after_confirm() {
    check_focus(true)
}
fn check_focus(pre: bool) {
    let mut r = Rig::new(
        r#"
      components = {main=ask.action(function()
        if show then ask.confirm {title="OK?", accept="Apply", decline="Keep"} end
        local name = ask.input {title="Name"}
        return {name=name}
      end)}
    "#,
    );
    r.lua.globals().set("show", pre).unwrap();
    r.settle(0., "a");
    let start = r.node("Start").0;
    r.core.set_focus(Some(start));
    r.click("Start");
    r.settle(1., "a");
    if pre {
        r.click("Apply");
        r.settle(2., "a");
    }
    r.node("Name");
    r.click("Close");
    r.settle(3., "a");
    assert_eq!(r.core.focus(), Some(start));
    r.clean();
}
#[test]
fn press_while_sleeping_cannot_restart_the_action() {
    check_held_start(false)
}

#[test]
fn press_during_a_nonmodal_wait_cannot_restart_the_action() {
    check_held_start(true)
}

fn check_held_start(nonmodal: bool) {
    let mut r = Rig::new(
        r#"
      components = {main=ask.action(function()
        if nonmodal then
          flow.wait(function() return text("Waiting") end, 500)
        else
          flow.sleep(500)
        end
        return {result=1}
      end)}
    "#,
    );
    r.lua.globals().set("nonmodal", nonmodal).unwrap();
    r.settle(0., "a");
    r.click("Start");
    r.settle(1., "a");
    let at = r.node("Start").1;
    let ev = testing::press(&mut r.core, at);
    r.route(ev);
    r.settle(1.7, "a");
    assert_eq!(r.host.len(), 1);
    let release = testing::release(&mut r.core);

    r.route(release);
    r.settle(2., "a");
    r.settle(3., "a");
    assert_eq!(
        r.host.len(),
        1,
        "a press begun while busy started a second action"
    );
    r.clean();
}
#[test]
fn replay_start_after_finish() {
    let mut r = Rig::new(
        r#"
 components={main=ask.action(function() return {accepted=true} end)}
 "#,
    );
    r.settle(0., "a");
    let saved = r.click("Start");
    assert_eq!(r.host.len(), 1);
    r.settle(1., "a");
    r.route(saved);
    r.clean();
    assert_eq!(
        r.host.len(),
        1,
        "saved old start gesture fired the action twice"
    );
}
#[test]
fn replay_start_after_prompt() {
    let mut r = Rig::new(
        r#"
 components={main=ask.action(function()
   if ask.confirm {title="Check", accept="Yes", decline="No"} then return {accepted=true} end
 end)}
 "#,
    );
    r.settle(0., "a");
    let saved = r.click("Start");
    r.settle(1., "a");
    r.click("Yes");
    assert_eq!(r.host.len(), 1);
    r.settle(2., "a");
    assert!(r.core.modal().is_none());
    r.route(saved);
    r.settle(3., "a");
    r.clean();
    assert!(
        r.core.modal().is_none(),
        "saved old start gesture reopened the confirmation"
    );
}

#[test]
fn countdown_rejects_field_pages_before_waiting() {
    let mut r = Rig::new(
        r#"
      components={main=ask.action(function()
        local result=ask.countdown {title="Deadline",field="Text",value="prior",delay=300,
                                    choices={{id="submit",label="Apply"}}}
        return {result=tostring(result)}
      end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Start");
    r.settle(1., "a");
    r.settle(2., "a");
    assert!(r.host.is_empty());
    assert!(r.errors.lock().unwrap().join("\n").contains("field"));
}

#[test]
fn memo_hit_keeps_the_original_reply_with_or_without_a_new_sibling() {
    for sibling in [true, false] {
        let mut r = Rig::new(
            r#"
            builds=0
            function on_event(msg) if msg.kind == "changed" then revealed=true end end
            components={main=ask.action(function()
              local answer=flow.wait(function(reply,_,ticket)
                return row {
                  button{label="Reveal",on_click={kind="changed"}},
                  memo("cached",{ticket=ticket},function()
                    builds=builds+1
                    return button {label="Choose",on_click=reply("hello")}
                  end),
                  sibling and revealed and button{label="Other",on_click=reply("other")} or nil,
                }
              end)
              return {answer=answer}
            end)}
        "#,
        );
        r.lua.globals().set("sibling", sibling).unwrap();
        r.settle(0., "a");
        r.click("Start");
        r.settle(1., "a");
        r.click("Reveal");
        r.settle(2., "b");
        assert_eq!(r.lua.globals().get::<i32>("builds").unwrap(), 1);
        r.click("Choose");
        r.clean();
        assert_eq!(r.host.len(), 1);
        assert_eq!(
            r.host[0].payload.get("done").unwrap().get_str("answer"),
            Some("hello")
        );
    }
}

#[test]
fn removed_memo_cannot_answer_after_a_redraw() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local answer=flow.wait(function(reply)
            if removed then return button{label="New",on_click=reply("new")} end
            return memo("old",{},function()
              return button{label="Old",on_click=reply("old")}
            end)
          end)
          return emit("on_done",{answer=answer})
        end)}
    "#,
    );
    r.settle(0., "a");
    let at = r.node("Old").1;
    let stale = testing::click(&mut r.core, at);
    r.lua.globals().set("removed", true).unwrap();
    r.settle(1., "b");
    r.route(stale);
    assert!(r.host.is_empty());
    r.click("New");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn guard_observes_the_body_error_and_no_spurious_failure() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local guard <close> = setmetatable({},{__close=function(_,why) reason=why end})
          flow.sleep(5)
          error("failure marker")
        end)}
    "#,
    );
    r.settle(0., "a");
    r.settle(1., "a");
    let reason = r.lua.globals().get::<String>("reason").unwrap();
    assert!(reason.contains("failure marker"));
    let errors = r.errors.lock().unwrap().join("\n");
    assert_eq!(errors.matches("failure marker").count(), 1, "{errors}");
    assert!(!errors.contains("function: 0x"), "{errors}");
}

#[test]
fn a_live_declaration_change_retires_the_flow_before_a_plain_draw() {
    let mut r = Rig::new(
        r#"
        closed = 0
        components = {main=flow.component(function()
          local guard <close> = setmetatable({}, {__close=function() closed=closed+1 end})
          flow.sleep(500)
          return emit("on_done", {stale=true})
        end)}
        function on_event(ev) assert(not ev["$flow"], "private timer delivered") end
        function plain() observed = closed return row{} end
    "#,
    );
    r.settle(0., "a");
    r.lua.load("components.main = plain").exec().unwrap();
    r.settle(0.3, "b");
    assert_eq!(r.lua.globals().get::<usize>("observed").unwrap(), 1);
    r.settle(1., "b");
    assert!(r.host.is_empty());
    r.clean();
}

#[test]
fn focus_survives_a_sleep_after_a_confirmation() {
    let mut r = Rig::new(
        r#"
        components={main=ask.action(function()
          ask.confirm {title="Proceed?", accept="Yes", decline="No"}
          flow.sleep(300)
          return {ok=true}
        end)}
    "#,
    );
    r.settle(0., "a");
    let start = r.node("Start").0;
    r.core.set_focus(Some(start));
    r.click("Start");
    r.settle(1., "a");
    r.click("Yes");
    r.settle(2., "a");
    r.settle(3., "a");
    assert_eq!(r.host.len(), 1);
    assert_eq!(r.core.focus(), Some(start));
    r.clean();
}

#[test]
fn cached_messages_can_be_placed_again_directly_or_in_a_memo() {
    for cached in [true, false] {
        let mut r = Rig::new(
            r#"
            builds = 0
            components={main=flow.component(function()
              local choose
              local answer=flow.wait(function(reply,_,ticket)
                local other = changed and button{label="Other", on_click=reply("other")}
                choose = choose or reply("hello")
                local function build()
                  builds = builds + 1
                  return button {label="Choose",on_click=choose}
                end
                return row { cached and memo("choice",{ticket=ticket,message=choose},build) or build(), other }
              end)
              return emit("on_done",{answer=answer})
            end)}
        "#,
        );
        r.lua.globals().set("cached", cached).unwrap();
        r.settle(0., "a");
        r.lua.globals().set("changed", true).unwrap();
        r.settle(1., "b");
        if cached {
            assert_eq!(r.lua.globals().get::<usize>("builds").unwrap(), 1);
        }
        r.click("Choose");
        r.clean();
        assert_eq!(r.host.len(), 1);
        assert_eq!(
            r.host[0].payload.get("done").unwrap().get_str("answer"),
            Some("hello")
        );
    }
}

#[test]
fn a_failed_memo_cannot_commit_an_unseen_timed_answer() {
    let mut r = Rig::new(
        r#"
        closed=0
        components={main=flow.component(function()
          local guard <close> = setmetatable({},{__close=function() closed=closed+1 end})
          flow.wait(function() return memo("bad",{},function() error("renderer failed") end) end,500)
          return emit("on_done",{applied=true})
        end)}
    "#,
    );
    let mut warnings = String::new();
    for time in [0., 0.1, 0.2] {
        warnings.push_str(&r.draw_with_diagnostics(time, "a"));
    }
    assert!(warnings.contains("renderer failed"), "{warnings}");
    r.settle(1., "a");
    assert_eq!(r.lua.globals().get::<usize>("closed").unwrap(), 1);
    assert!(r.host.is_empty());
}

#[test]
fn validators_cannot_change_the_field_type_or_escape_its_bounds() {
    for (field, output, failure) in [
        ("input", "42", "field type"),
        ("number", "2.5", "whole number"),
        ("number", "3", "whole number"),
        ("number", "1.5", "whole number"),
        ("number", "2.0", ""),
    ] {
        let mut r = Rig::new(&format!(
            r#"
            components = {{main=ask.action(function()
              local v = ask.{field} {{title="Count", value="2", min=1, max=2,
                validate=function() return nil, {output} end}}
              return {{value=v}}
            end)}}
        "#
        ));
        r.settle(0., "a");
        r.click("Start");
        r.settle(1., "a");
        r.click("Continue…");
        if failure.is_empty() {
            r.clean();
            assert_eq!(r.host.len(), 1);
        } else {
            assert!(r.host.is_empty());
            assert!(r.errors.lock().unwrap().join(" ").contains(failure));
        }
    }
}

#[test]
fn keyboard_dismiss_retry_and_submit_restore_the_launcher() {
    use kui_core::EditKey::{Enter, Escape, Tab};
    let mut r = Rig::new(
        r#"
        components = {main=ask.action(function()
          local retries = 0
          local name = ask.input {title="Name", value="Ada", validate=function(value)
            retries = retries + 1
            if retries == 1 then return "Try again" end
            return nil, value:upper()
          end}
          return {name=name}
        end)}
    "#,
    );
    r.settle(0., "a");
    let start = r.node("Start").0;
    for (time, key) in [Tab, Enter, Escape, Enter, Enter, Enter]
        .into_iter()
        .enumerate()
    {
        let events = testing::edit_key(&mut r.core, key, Default::default());
        r.route(events);
        r.settle(time as f64 + 1., "a");
        match time {
            0 | 2 | 5 => assert_eq!(r.core.focus(), Some(start), "after key {time}"),
            _ => assert!(r.core.modal().is_some(), "after key {time}"),
        }
    }
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("name"),
        Some("ADA")
    );
}

#[test]
fn escape_answers_a_bare_modal_without_an_extra_button() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local answer=flow.wait(function(reply)
            return column {width=250, height=100, modal=reply("cancel"),
              button{label="Go", on_click=reply("go")}}
          end,500)
          return emit("on_done",{answer=answer})
        end)}
    "#,
    );
    r.settle(0., "a");
    let events = testing::edit_key(&mut r.core, kui_core::EditKey::Escape, Default::default());
    r.route(events);
    r.settle(1., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("cancel")
    );
}

#[test]
fn a_failed_foreign_prompt_and_its_cleanup_reach_the_host_without_diagnostics() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local guard <close> = setmetatable({}, {__close=function() error("failed guard") end})
          flow.wait(function(reply)
            return component("bad/prompt",{on_answer=reply(true)})
          end,500)
          return emit("on_done",{applied=true})
        end)}
    "#,
    );
    let ext = LuaExtension::from_source(
        "@broken.lua",
        r#"
        components={prompt=function()
          return memo("broken",{},function() error("no prompt") end)
        end}
    "#,
    )
    .unwrap();
    r.exts.push_as("bad", Box::new(ext)).unwrap();
    r.core.set_diagnostics(false);
    r.settle(0., "a");
    r.settle(1., "a");
    assert!(r.host.is_empty());
    let errors = r.errors.lock().unwrap().join("\n");
    assert!(
        errors.contains("failed guard") && errors.contains("no prompt"),
        "{errors}"
    );
}

#[test]
fn forgetting_to_return_a_prompt_cancels_the_deadline() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          flow.wait(function(reply)
            button{label="Confirm", on_click=reply(true)}
          end,200)
          return emit("on_done",{applied=true})
        end)}
    "#,
    );
    r.core.set_diagnostics(false);
    r.settle(0., "a");
    r.settle(1., "a");
    assert!(r.host.is_empty());
    let errors = r.errors.lock().unwrap().join("\n");
    assert!(errors.contains("renderer must return a node"), "{errors}");
}

#[test]
fn whole_numeric_defaults_submit_unchanged_and_text_keeps_its_spelling() {
    let mut r = Rig::new(
        r#"
        components={main=ask.action(function()
          local n = ask.number{title="Limit", value=1500.0, min=0, max=10000}
          local code = ask.input{title="Code",value="001500"}
          return {n=n, code=code}
        end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Start");
    r.settle(1., "a");
    r.click("Continue…");
    r.settle(2., "a");
    r.node("Code");
    r.click("Continue…");
    r.clean();
    assert_eq!(r.host.len(), 1);
    let result = r.host[0].payload.get("done").unwrap();
    assert_eq!(result.get_int("n"), Some(1500));
    assert_eq!(result.get_str("code"), Some("001500"));
}

#[test]
fn modal_entry_preserves_the_launcher_unless_focus_is_explicitly_redirected() {
    for explicit in [false, true] {
        let mut r = Rig::new(
            r#"
          components = {main=flow.component(function()
            flow.wait(function(reply)
              return column {modal=reply("cancel"),button{label="Next",on_click=reply("next")}}
            end)
            flow.wait(function(reply)
              return column {modal=reply("cancel"),
                button{label="Other",on_click=reply("other")},
                row{label="Answer",role="button",focusable=true,initial_focus=not explicit,
                    key_focus=explicit,on_click=reply("go"),text("OK")}}
            end)
          end,function(_,start) return button{label="Start",on_click=start} end)}
        "#,
        );
        r.lua.globals().set("explicit", explicit).unwrap();
        r.settle(0., "a");
        let start = r.node("Start").0;
        for (i, key) in [
            kui_core::EditKey::Tab,
            kui_core::EditKey::Enter,
            kui_core::EditKey::Enter,
            kui_core::EditKey::Escape,
        ]
        .into_iter()
        .enumerate()
        {
            let events = testing::edit_key(&mut r.core, key, Default::default());
            r.route(events);
            r.settle(i as f64 + 1., "a");
            if i == 2 {
                let answer = r.node("Answer").0;
                assert_eq!(r.core.focus(), Some(answer));
            }
        }
        assert_eq!(r.core.focus(), (!explicit).then_some(start));
        r.clean();
    }
}

#[test]
fn a_retired_press_trigger_cannot_select_or_dismiss_the_next_prompt() {
    check_held_press(false);
}

#[test]
fn a_held_launcher_cannot_select_or_dismiss_a_replacement_prompt() {
    check_held_press(true);
}

fn check_held_press(keep_launcher: bool) {
    for outside in [false, true] {
        let mut r = Rig::new(&format!(
            "persistent = {keep_launcher}\n{}",
            r#"
            local function trigger(msg)
              return row {width=100,height=40,role="button",label="Trigger",
                opens_on_press=true,on_click=msg,text("Trigger")}
            end
            components={main=flow.component(function()
              if persistent then
                flow.wait(function(reply)
                  return column {width=240,height=160,modal=reply("cancel"),text("Waiting")}
                end,500)
              else
                flow.wait(function(reply) return trigger(reply("next")) end)
              end
              local answer=flow.wait(function(reply)
                return column {width=240,height=160, modal=reply("cancel"),
                  row {height=80},
                  row {width=120,height=40,role="menuItem",label="Apply",
                    on_click=reply("apply"),text("Apply")}}
              end)
              return emit("on_done",{answer=answer})
            end, persistent and function(_,start) return trigger(start) end or nil)}
        "#
        ));
        r.settle(0., "a");
        let pos = r.node("Trigger").1;
        let events = testing::press(&mut r.core, pos);
        r.route(events);
        r.settle(1., "a");
        r.settle(2., "a");
        let target = if outside {
            Vec2::new(710., 410.)
        } else {
            r.node("Apply").1
        };
        let events = testing::hover(&mut r.core, target);
        r.route(events);
        let events = testing::release(&mut r.core);
        r.route(events);
        assert!(r.host.is_empty(), "outside={outside}: {:?}", r.host);
        r.settle(3., "a");
        r.click("Apply");
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn repeated_enter_cannot_answer_the_next_question_or_restart_a_launch() {
    use kui_core::{KeyCode, KeyMods, KeyPress};
    let mut r = Rig::new(
        r#"
        components={main=ask.action(function()
          if ask.confirm{title="Save file?",decline="Keep editing",accept="Save"} then return end
          return {answer="declined"}
        end)}
    "#,
    );
    r.settle(0., "a");
    let tab = testing::tab(&mut r.core, false);
    r.route(tab);
    let mut enter = KeyPress::new(KeyCode::Enter, KeyMods::default());
    let events = r.core.press(enter.clone());
    r.route(events);
    r.settle(1., "a");
    enter.repeat = true;
    let events = r.core.press(enter.clone());
    r.route(events);
    r.settle(2., "a");
    assert!(r.host.is_empty() && r.core.modal().is_some());
    let events = r.core.release(enter.clone());
    r.route(events);
    enter.repeat = false;
    let events = r.core.press(enter.clone());
    r.route(events);
    r.settle(3., "a");
    assert_eq!(r.host.len(), 1);
    enter.repeat = true;
    let events = r.core.press(enter);
    r.route(events);
    r.settle(4., "a");
    assert!(r.core.modal().is_none());
    r.clean();
}

#[test]
fn ordinary_handlers_can_distinguish_keyboard_repeat_through_kit() {
    use kui_core::{KeyCode, KeyMods, KeyPress};
    let mut r = Rig::new(
        r#"
        local repeats=""
        components={main=function()
          return component("kit/button",{label="Go",on_press={kind="go",key_repeat=false}})
        end}
        function on_event(ev,at)
          if ev.kind=="go" then
            repeats=repeats..(at.key_repeat and "r" or "p")
            return emit("on_done",{history=repeats})
          end
        end
    "#,
    );
    r.settle(0., "a");
    let tab = testing::tab(&mut r.core, false);
    r.route(tab);
    let mut key = KeyPress::new(KeyCode::Enter, KeyMods::default());
    for repeat in [false, true] {
        key.repeat = repeat;
        let events = r.core.press(key.clone());
        r.route(events);
    }
    r.clean();
    assert_eq!(r.host.len(), 2);
    assert_eq!(
        r.host[1].payload.get("done").unwrap().get_str("history"),
        Some("pr")
    );
}

#[test]
fn kit_actions_preserve_false_and_string_answers() {
    for (source, expected) in [
        ("false", Value::Bool(false)),
        ("'answer'", Value::str("answer")),
    ] {
        let mut r = Rig::new(&format!(
            "components={{main=ask.action(function() return {source} end)}}"
        ));
        r.settle(0., "a");
        r.click("Start");
        r.clean();
        assert_eq!(r.host.len(), 1);
        assert_eq!(r.host[0].payload.get("done"), Some(&expected));
    }
}

#[test]
fn parsing_integer_limits_rejects_decimal_overflow_before_rounding() {
    Rig::new(
        r#"
      local spec = {min=math.mininteger, max=math.maxinteger}
      for _, n in ipairs{math.mininteger, math.maxinteger} do
        assert(ask.parse_number(spec, tostring(n)) == n)
      end
      for _, text in ipairs{"-9223372036854775809", "9223372036854775808"} do
        local n, err = ask.parse_number(spec, text)
        assert(n == nil and err, text)
      end
    "#,
    );
}

#[test]
fn captured_child_gestures_cannot_relaunch_after_the_action_completes() {
    use kui_core::{EventKind, InputEvent, KeyCode, KeyPress, MouseButton};
    for kind in [
        EventKind::Drag,
        EventKind::Change,
        EventKind::Button,
        EventKind::Key,
    ] {
        for lost_focus in [false, true] {
            let mut r = Rig::new(
                r#"
              components={
                main=flow.component(function()
                  flow.sleep(500)
                  return emit("on_done",{accepted=true})
                end, function(_,start)
                  return row {button{label="Go",on_click=start},component("demo/trigger",{on_drop=start})}
                end),
                trigger=function()
                  if slide then
                    return slider {label="Child",width=180,value_now=30,value_min=0,
                      value_max=100,on_change={kind="release"}}
                  end
                  return row{label="Child",role="button",width=100,height=40,
                    on_drag={kind="release"},buttons="middle",on_button={kind="release"},
                    key_up=true,on_key={kind="release"},text("Child")}
                end
              }
              function on_event(ev)
                if ev.kind=="release" then return emit("on_drop",{}) end
              end
            "#,
            );
            r.lua
                .globals()
                .set("slide", kind == EventKind::Change)
                .unwrap();
            r.settle(0., "a");
            r.click("Go");
            r.settle(1., "a");
            let (target, at) = r.node("Child");
            let key = KeyPress::new(KeyCode::Enter, Default::default());
            let button = MouseButton::Middle;
            let press = match kind {
                EventKind::Key => {
                    r.core.set_focus(Some(target));
                    r.core.press(key.clone())
                }
                EventKind::Button => {
                    let events = testing::hover(&mut r.core, at);
                    r.route(events);
                    r.core
                        .handle_input(InputEvent::MouseDown { button, clicks: 1 })
                }
                _ => testing::press(&mut r.core, at),
            };
            let frame = press
                .iter()
                .find(|ev| ev.is(kind))
                .and_then(UiEvent::input_frame)
                .expect("delivered press");
            r.route(press);
            r.settle(1.7, "a");
            assert_eq!(r.host.len(), 1);
            if kind != EventKind::Key {
                let moved = testing::hover(&mut r.core, Vec2::new(at.x + 20., at.y));
                assert!(
                    moved
                        .iter()
                        .any(|ev| ev.is(kind) && ev.input_frame() == Some(frame)),
                    "{kind:?} move: {moved:?}"
                );
                r.route(moved);
            }
            let release = if lost_focus {
                r.core.set_focused(false);
                r.core.take_pending_events()
            } else {
                match kind {
                    EventKind::Key => r.core.release(key),
                    EventKind::Button => r.core.handle_input(InputEvent::MouseUp { button }),
                    _ => testing::release(&mut r.core),
                }
            };
            assert!(
                release
                    .iter()
                    .any(|ev| ev.is(kind) && ev.input_frame() == Some(frame)),
                "{kind:?} release: {release:?}"
            );
            r.route(release);
            r.settle(2., "a");
            r.settle(3., "a");
            r.clean();
            assert_eq!(r.host.len(), 1, "{kind:?} focus lost={lost_focus}");
        }
    }
}

#[test]
fn deepening_the_press_that_advanced_a_question_cannot_answer_the_next_one() {
    for (editor, lost_focus) in [(false, false), (false, true), (true, false)] {
        let mut r = Rig::new(
            r#"
      components={main=flow.component(function()
        flow.wait(function(reply)
          return row {width=100,height=40,role="button",label="Trigger",
            opens_on_press=true,on_click=reply("next"),text("Trigger")}
        end)
        local answer=flow.wait(function(reply)
          if editor then
            return edit {key="edit",width=100,height=40,label="Apply",on_focus=reply("apply")}
          end
          return row {width=100,height=40,role="button",label="Apply",
            on_force_click=reply("apply"),text("Apply")}
        end)
        return emit("on_done",{answer=answer})
      end)}
    "#,
        );
        r.lua.globals().set("editor", editor).unwrap();
        r.settle(0., "a");
        let at = r.node("Trigger").1;
        let press = testing::press(&mut r.core, at);
        r.route(press);
        r.settle(1., "a");
        assert_eq!(at, r.node("Apply").1);
        let press = r.core.handle_input(kui_core::InputEvent::ForceClick(at));
        if editor {
            assert!(
                press
                    .iter()
                    .any(|event| event.is(kui_core::EventKind::Focus))
            );
        }
        r.route(press);
        r.clean();
        assert!(r.host.is_empty(), "{:?}", r.host);
        if lost_focus {
            r.core.set_focused(false);
            r.core.set_focused(true);
        } else {
            let batch = testing::release(&mut r.core);
            r.route(batch);
        }
        if editor {
            continue;
        }
        let fresh = r.core.handle_input(kui_core::InputEvent::ForceClick(at));
        r.route(fresh);
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn forced_close_runs_all_guards_and_reports_the_error_lua_returns() {
    let mut r = Rig::new(
        r#"
      closed = ""
      local function guard(id)
        return setmetatable({}, {__close=function()
          closed = closed .. id
          error("failed " .. id)
        end})
      end
      components = {main=flow.component(function()
        local first <close> = guard("first")
        local second <close> = guard("second")
        flow.sleep(1)
        flow.cancel()
      end)}
    "#,
    );
    r.settle(0., "a");
    r.settle(1., "a");
    assert_eq!(
        r.lua.globals().get::<String>("closed").unwrap(),
        "secondfirst"
    );
    let errors = r.errors.lock().unwrap().join("\n");
    assert!(errors.contains("failed first"), "{errors}");
    assert!(r.host.is_empty());
}

#[test]
fn a_keyboard_repeat_does_not_relabel_a_pending_drag_release() {
    use kui_core::{KeyCode, KeyPress};
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        local answer=flow.wait(function(reply)
          return row {width=100,height=40,role="button",label="Handle",
            on_drag={kind="drag"},text("Handle")}
        end)
        return emit("on_done",{answer=answer})
      end)}
    "#,
    );
    r.settle(0., "a");
    let at = r.node("Handle").1;
    let press = testing::press(&mut r.core, at);
    r.route(press);
    r.core.set_focused(false);
    r.core.set_focused(true);
    let mut enter = KeyPress::new(KeyCode::Enter, Default::default());
    enter.repeat = true;
    let batch = r.core.press(enter);

    assert!(
        !batch
            .iter()
            .find(|e| e.is(kui_core::EventKind::Drag))
            .unwrap()
            .is_key_repeat()
    );
}

#[test]
fn a_held_enter_cannot_open_or_choose_a_dropdown_answer() {
    use kui_core::{KeyCode, KeyPress};
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local answer=flow.wait(function(reply)
            return dropdown {label="Language", options={"English","Deutsch"},
              current=1, on_menu=reply("pick")}
          end)
          return emit("on_done",{answer=answer})
        end)}
    "#,
    );
    r.settle(0., "a");
    let batch = testing::tab(&mut r.core, false);
    r.route(batch);
    let enter = KeyPress::new(KeyCode::Enter, Default::default());
    let mut repeated = enter.clone();
    repeated.repeat = true;
    let batch = r.core.press(repeated.clone());
    r.route(batch);
    r.settle(1., "a");
    assert!(r.core.modal().is_none());
    let batch = r.core.release(enter.clone());
    r.route(batch);
    let batch = r.core.press(enter.clone());
    r.route(batch);
    r.settle(2., "a");
    let menu = r.core.modal().expect("opened menu");
    let batch = r.core.press(repeated);
    r.route(batch);
    r.settle(3., "a");
    assert!(r.host.is_empty());
    assert_eq!(r.core.modal(), Some(menu));
    let batch = r.core.release(enter.clone());
    r.route(batch);
    let batch = r.core.press(enter);
    r.route(batch);
    r.clean();
    assert_eq!(r.host.len(), 1);
}

#[test]
fn a_repeated_tab_can_move_focus_without_answering_a_wait() {
    use kui_core::{KeyCode, KeyPress};
    let mut r = Rig::new(
        r#"
    components={main=flow.component(function()
      local answer=flow.wait(function(reply)
        return row {button{label="First",on_click={kind="a"}},
          row {role="button",label="Second",width=80,height=40,on_click={kind="b"},on_focus=reply("focus"),text("Second")}}
      end)
      return emit("on_done",{answer=answer})
    end)}
   "#,
    );
    r.settle(0., "a");
    let mut tab = KeyPress::new(KeyCode::Tab, Default::default());
    let batch = r.core.press(tab.clone());
    r.route(batch);
    assert_eq!(r.core.focus(), Some(r.node("First").0));
    tab.repeat = true;
    let batch = r.core.press(tab);
    r.route(batch);
    assert_eq!(r.core.focus(), Some(r.node("Second").0));
    r.clean();
    assert!(r.host.is_empty(), "{:?}", r.host);
}

fn right_click(r: &mut Rig, at: Vec2) {
    use kui_core::{InputEvent, MouseButton};
    let batch = testing::hover(&mut r.core, at);
    r.route(batch);
    let button = MouseButton::Secondary;
    for event in [
        InputEvent::MouseDown { button, clicks: 1 },
        InputEvent::MouseUp { button },
    ] {
        let batch = r.core.handle_input(event);
        r.route(batch);
    }
}

fn open_language_menu(r: &mut Rig, editor: bool) {
    if editor {
        let at = r.node("Language").1;
        right_click(r, at);
    } else {
        let enter = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
        let batch = r.core.press(enter.clone());
        r.route(batch);
        let batch = r.core.release(enter);
        r.route(batch);
    }
}

#[test]
fn a_menu_opened_while_busy_cannot_relaunch_on_release() {
    for editor in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.sleep(500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            local field = editor and edit {key="lang",width=250,height=40,label="Language",initial="English",on_menu=start}
              or dropdown {label="Language",options={"English","Deutsch"}, current=1, on_menu=start}
            return row {button{label="Go", on_click=start}, field}
          end)}
        "#,
        );
        r.lua.globals().set("editor", editor).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        if !editor {
            let tab = testing::tab(&mut r.core, false);
            r.route(tab);
        }
        open_language_menu(&mut r, editor);
        r.settle(1.23, "a");
        assert!(r.core.modal().is_some());
        let at = r.node(if editor { "Select All" } else { "Deutsch" }).1;
        let b = testing::press(&mut r.core, at);
        r.route(b);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let b = testing::release(&mut r.core);
        assert!(b.iter().any(|e| e.is(kui_core::EventKind::Menu)));
        r.route(b);
        r.settle(2., "a");
        r.settle(3., "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn an_expiring_dialog_retires_its_field_menu_and_restores_focus() {
    for editor in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.wait(function(reply)
              local field = editor and input {label="Language", value="English", on_submit=reply("submit")}
                or dropdown {label="Language",options={"English","Deutsch"}, current=1, on_menu=reply("pick")}
              return column {width=250, modal=reply("close"), field}
            end, 500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            return button{label="Go", on_click=start}
          end)}
        "#,
        );
        r.lua.globals().set("editor", editor).unwrap();
        r.settle(0., "a");
        let go = r.node("Go").0;
        r.click("Go");
        r.settle(1., "a");
        open_language_menu(&mut r, editor);
        r.settle(1.23, "a");
        assert!(r.core.menu().is_some());
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        r.clean();
        assert!(r.core.menu().is_none());
        assert_eq!(r.core.modal(), None);
        assert_eq!(r.core.focus(), Some(go));
    }
}

fn spelling_after(delayed: usize) -> kui_core::spelling::Spelling {
    use kui_core::spelling::{Spellchecker, Spelling, SpellingChoices};
    use std::ops::Range;
    struct Dictionary {
        delayed: usize,
    }
    impl Spellchecker for Dictionary {
        fn check(&mut self, text: &str) -> Option<&[Range<usize>]> {
            const TYPO: Range<usize> = 0..2;
            Some(if text == "ab" {
                std::slice::from_ref(&TYPO)
            } else {
                &[]
            })
        }
        fn choices(&mut self, word: &str) -> Option<SpellingChoices> {
            assert_eq!(word, "ab");
            if self.delayed > 0 {
                self.delayed -= 1;
                return None;
            }
            Some(SpellingChoices {
                suggestions: vec!["about".into()],
                can_learn: false,
            })
        }
        fn pending(&self) -> bool {
            self.delayed > 0
        }
        fn collect(&mut self) -> bool {
            false
        }
    }
    Spelling::with_provider(move || Box::new(Dictionary { delayed }))
}

#[test]
fn a_spelling_correction_keeps_the_original_press_even_when_suggestions_arrive_late() {
    for delayed in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.sleep(500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            return row {button{label="Go", on_click=start},
              edit {key="lang",width=250,height=40,label="Language",initial="ab",spellcheck=true,on_change=start}}
          end)}
        "#,
        );
        r.core.edit.spelling = spelling_after(usize::from(delayed));
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let mut at = r.node("Language").1;
        at.x -= 120.;
        at.y -= 12.;
        let frame = r.core.frame_number();
        right_click(&mut r, at);
        r.settle(1.23, "a");
        let at = r.node("about").1;
        let batch = testing::press(&mut r.core, at);
        r.route(batch);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let batch = testing::release(&mut r.core);
        let change = batch
            .iter()
            .find(|ev| ev.is(kui_core::EventKind::Change))
            .expect("correction");
        assert_eq!(change.input_frame(), Some(frame));
        r.route(batch);
        r.settle(2., "a");
        r.settle(3., "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn a_clipboard_answer_retains_the_gesture_that_requested_paste() {
    for focus in [false, true] {
        let mut r = Rig::new(
            r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end, function(_,start)
        return row {button{label="Go", on_click=start},
          edit {key="lang",width=250,height=40,label="Language",initial="English", on_change=start, on_focus=focus and start or nil}}
      end)}
    "#,
        );
        r.lua.globals().set("focus", focus).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let frame = r.core.frame_number();
        open_language_menu(&mut r, true);
        r.settle(1.23, "a");
        let at = r.node("Paste").1;
        let batch = testing::press(&mut r.core, at);
        r.route(batch);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let batch = testing::release(&mut r.core);
        if focus {
            assert!(
                batch
                    .iter()
                    .any(|ev| ev.is(kui_core::EventKind::Focus) && ev.input_frame() == Some(frame))
            );
        }
        r.route(batch);
        assert!(r.core.awaiting_paste());
        let batch = r.core.handle_input(kui_core::InputEvent::Paste {
            text: "xx".into(),
            marks: Default::default(),
        });
        let change = batch
            .iter()
            .find(|ev| ev.is(kui_core::EventKind::Change))
            .expect("paste");
        assert_eq!(change.input_frame(), Some(frame));
        r.route(batch);
        r.settle(2., "a");
        r.settle(3., "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn a_press_older_than_a_keyboard_opened_menu_cannot_choose_a_row() {
    let mut r = Rig::new(
        r#"
    components={main=flow.component(function()
      flow.wait(function(reply) return column {width=240,height=160,modal=reply("cancel"),text("Waiting")} end,500)
      local answer=flow.wait(function(reply)
        return column {width=240,height=160,modal=reply("cancel"),
          dropdown {label="Language",options={"English","Deutsch"},current=1,on_menu=reply("pick")}}
      end)
      return emit("on_done",{answer=answer})
    end,function(_,start)
      return row {width=100,height=40,role="button",label="Trigger",
            opens_on_press=true,on_click=start,text("Trigger")}
    end)}
 "#,
    );
    r.settle(0., "a");
    let p = r.node("Trigger").1;
    let e = testing::press(&mut r.core, p);
    r.route(e);
    r.settle(1., "a");
    r.settle(2., "a");
    let enter = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
    let b = r.core.press(enter.clone());
    r.route(b);
    let b = r.core.release(enter);
    r.route(b);
    r.settle(2.5, "a");
    let p = r.node("Deutsch").1;
    let b = testing::hover(&mut r.core, p);
    r.route(b);
    let b = testing::release(&mut r.core);
    r.route(b);
    r.clean();
    assert!(r.host.is_empty(), "{:?}", r.host);
    assert!(r.core.menu().is_some());
    r.click("Deutsch");
    r.clean();
    assert_eq!(r.host.len(), 1);
}

#[test]
fn an_outstanding_paste_cannot_edit_the_next_run_of_the_same_prompt() {
    use kui_core::EditKey::{Enter, Escape};
    let mut r = Rig::new(
        r#"
        components = {main=ask.action(function()
          local name = ask.input {title="Name", value="Ada"}
          return {name=name}
        end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Start");
    r.settle(1., "a");
    r.core.request_paste();
    for (time, key) in [Escape, Enter].into_iter().enumerate() {
        let events = testing::edit_key(&mut r.core, key, Default::default());
        r.route(events);
        r.settle(time as f64 + 2., "a");
    }
    assert!(r.core.awaiting_paste());
    let b = r.core.handle_input(kui_core::InputEvent::Paste {
        text: "PASTED".into(),
        marks: Default::default(),
    });
    assert!(!r.core.awaiting_paste());
    assert!(!b.iter().any(|ev| ev.is(kui_core::EventKind::Change)));
    r.route(b);
    r.settle(4., "a");
    let events = testing::edit_key(&mut r.core, Enter, Default::default());
    r.route(events);
    r.settle(5., "a");
    r.clean();
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("name"),
        Some("Ada")
    );
}

#[test]
fn momentum_cannot_answer_a_second_wait_or_relaunch_a_child_action() {
    use kui_core::InputEvent;
    let delta = Vec2::new(0., 2.);
    for gesture in [
        (
            InputEvent::Pinch {
                begins: true,
                delta: 0.2,
            },
            InputEvent::Pinch {
                begins: false,
                delta: 0.2,
            },
        ),
        (
            InputEvent::ScrollGesture {
                begins: true,
                delta,
            },
            InputEvent::ScrollGesture {
                begins: false,
                delta,
            },
        ),
        (
            InputEvent::Wheel {
                begins: true,
                lines: delta,
            },
            InputEvent::Wheel {
                begins: false,
                lines: delta,
            },
        ),
    ] {
        for child in [false, true] {
            let mut r = Rig::new(&format!(
                "local child={child}\n{}",
                r#"
              local function target(msg)
                return row {width=240,height=160,role="button",label="Target",on_scroll=msg,text("Swipe to advance")}
              end
              components={
                main=flow.component(function()
                  if not child then
                    for _=1,2 do
                      flow.wait(function(reply) return target(reply("next")) end)
                    end
                  end
                  return emit("on_done",{ok=true})
                end, child and function(_,start) return component("demo/step",{on_next=start}) end or nil),
                step=function() return target({kind="advance"}) end
              }
              function on_event(ev)
                if ev.kind=="advance" then return emit("on_next",{}) end
              end
            "#
            ));
            r.settle(0., "a");
            let at = r.node("Target").1;
            let events = testing::hover(&mut r.core, at);
            r.route(events);
            for (i, event) in [gesture.0.clone(), gesture.1.clone(), gesture.0.clone()]
                .into_iter()
                .enumerate()
            {
                let batch = r.core.handle_input(event);
                assert!(batch.iter().any(|ev| ev.is(kui_core::EventKind::Scroll)));
                r.route(batch);
                r.settle(i as f64 + 1., "a");
                assert_eq!(r.host.len(), usize::from(child) + usize::from(i == 2));
            }
            r.clean();
        }
    }
}

#[test]
fn a_memoized_button_binds_its_inherited_handler() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          local answer=flow.wait(function(reply)
             return memo("m",{},function()
               return button(setmetatable({label="Yes"},{__index={on_click=reply("yes")}}))
             end)
          end)
          return emit("on_done",{answer=answer})
        end)}
    "#,
    );
    r.settle(0., "a");
    r.settle(1., "a");
    r.click("Yes");
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("yes")
    );
}

#[test]
fn a_paste_requested_before_focus_cannot_mutate_a_new_editor() {
    use kui_core::{EditKey::Enter, InputEvent};
    let mut r = Rig::new(
        r#"
        components={main=ask.action(function()
            local name=ask.input {title="Name", value="Ada"}
            return {name=name}
        end)}
    "#,
    );
    r.settle(0., "a");
    assert_eq!(r.core.focus(), None);
    r.core.request_paste();
    r.click("Start");
    r.settle(1., "a");
    for input in [
        InputEvent::Paste {
            text: "STALE".into(),
            marks: Default::default(),
        },
        InputEvent::Text("!".into()),
    ] {
        let batch = r.core.handle_input(input);
        r.route(batch);
    }
    r.settle(2., "a");
    let batch = testing::edit_key(&mut r.core, Enter, Default::default());
    r.route(batch);
    r.clean();
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("name"),
        Some("Ada!")
    );
}

#[test]
fn ordinary_messages_with_strict_indexing_do_not_get_queried_for_flow_metadata() {
    let mut r = Rig::new(
        r#"
      local strict=setmetatable({kind="help"},{__index=function(_,k) error("No key "..k) end})
      components={main=flow.component(function()
        local answer=flow.wait(function(reply)
          return row{button{label="Help",on_click=strict},button{label="OK",on_click=reply("ok")}}
        end,500)
        return emit("on_done",{answer=answer})
      end)}
      function on_event(ev) if ev.kind=="help" then helped=true end end
    "#,
    );
    r.settle(0., "a");
    r.click("Help");
    assert!(r.lua.globals().get::<bool>("helped").unwrap());
    r.settle(0.25, "a");
    r.click("OK");
    r.clean();
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("ok")
    );
}

#[test]
fn scrolling_at_the_edge_of_a_held_drag_cannot_restart_a_finished_action() {
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end,function(_,start)
        return row {button{label="Go",on_click=start},
          row{width=250,height=48,on_scroll=start or {kind="sleep"},
           edit {key="lang",width=245,height=40,label="Language",initial="English"}}}
      end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    let at = r.node("Language").1;
    let b = testing::press(&mut r.core, at);
    r.route(b);
    let b = testing::hover(&mut r.core, Vec2::new(at.x, at.y + 100.));
    r.route(b);
    r.settle(1.23, "a");
    r.settle(1.7, "a");
    assert_eq!(r.host.len(), 1);
    r.settle(2., "a");
    r.settle(3., "a");
    assert_eq!(r.host.len(), 1);
    let batch = testing::release(&mut r.core);
    r.route(batch);
    r.clean();
}

#[test]
fn hovering_a_new_child_during_a_held_drag_cannot_relaunch() {
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end,function(_,start)
        return row {button{label="Go",on_click=start},component("demo/drop",{on_drop=start})}
      end),drop=function() return row {
          row{width=100,height=40,label="Drag",role="button",on_drag={kind="drag"},text("Drag")},
          row{width=100,height=40,label="Drop",role="button",on_hover={kind="drop"},text("Drop")}}
      end}
      function on_event(ev) if ev.kind=="drop" then return emit("on_drop",{}) end end
    "#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    let at = r.node("Drag").1;
    let b = testing::press(&mut r.core, at);
    r.route(b);
    r.settle(1.23, "a");
    r.settle(1.7, "a");
    let at = r.node("Drop").1;
    let b = testing::hover(&mut r.core, at);
    assert!(b.iter().any(|e| e.is(kui_core::EventKind::Hover)));
    r.route(b);
    r.settle(2., "a");
    r.settle(3., "a");
    assert_eq!(r.host.len(), 1);
    r.clean();
}

#[test]
fn redrawn_answers_preserve_numeric_type_and_signed_zero() {
    for zero in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              local n=changed and 1.0 or 1
              if zero then n=changed and -0.0 or 0.0 end
              return button{label=changed and "New" or "Old",on_click=reply(n)}
            end)
            return emit("on_done",{float=math.type(answer)=="float",negative=1 / answer<0})
          end)}
        "#,
        );
        r.lua.globals().set("zero", zero).unwrap();
        r.settle(0., "a");
        r.lua.globals().set("changed", true).unwrap();
        r.settle(1., "b");
        r.click("New");
        r.clean();
        let answer = r.host[0].payload.get("done").unwrap();
        assert_eq!(answer.get_bool("float"), Some(true));
        assert_eq!(answer.get_bool("negative"), Some(zero));
    }
}

#[test]
fn a_menu_bar_choice_held_across_completion_cannot_relaunch() {
    let mut r = Rig::new(
        r#"
components={main=flow.component(function()
 flow.sleep(500)
 return emit("on_done",{answer="ok"})
end,function(_,start)
 return column{width=400,menu_bar{menu={{label="File",items={{label="New",id="new"}}}},on_menu=start or {kind="busy"}},button{label="Go",on_click=start}}
end)}
"#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    r.click("File");
    r.draw(1.3, "a");
    let at = r.node("New").1;
    let b = testing::press(&mut r.core, at);
    r.route(b);
    r.draw(1.7, "a");
    r.draw(1.8, "a");
    assert_eq!(r.host.len(), 1);
    let b = testing::release(&mut r.core);
    assert!(b.iter().any(|event| event.is(kui_core::EventKind::Menu)));
    r.route(b);
    r.settle(2., "a");
    r.settle(3., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
}

fn scrolling_launcher() -> Rig {
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end,function(p,start)
        return row {button{label="Go",on_click=start},component("demo/drop",{on_drop=start,wide=p.stage=="b"})}
      end),drop=function(_,p) return column {width=p.wide and 240 or 110,height=70,scroll_y=true,
          row{width=100,height=60,label="Drag",role="button",on_click={kind="drag"},text("Drag")},
          row{width=210,height=60,label="Drop",role="button",on_hover={kind="drop"},text("Drop")},
          row{width=100,height=60,label="End",role="button",text("End")}}
      end}
      function on_event(ev) if ev.kind=="drop" and ev.hover.phase=="enter" then return emit("on_drop",{}) end end
    "#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    r
}

#[test]
fn releasing_a_scrollbar_before_layout_cannot_relaunch_through_hover() {
    // Also cover a wider viewport exposing a row outside the old clip.
    for (stage, dx) in [("a", 0.), ("b", 95.)] {
        let mut r = scrolling_launcher();
        let at = r.node("Drag").1;
        // Grab the thumb, then return to the viewport once the action is ready again.
        let b = testing::press(&mut r.core, Vec2::new(at.x + 55., at.y - 20.));
        r.route(b);
        r.settle(1.23, "a");
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let cursor = Vec2::new(at.x + dx, at.y + 3.);
        let b = testing::hover(&mut r.core, cursor);
        r.route(b);
        let b = testing::release(&mut r.core);
        r.route(b);
        r.settle(2., stage);
        assert!((r.node("Drop").1.y - cursor.y).abs() < 30.);
        r.settle(3., stage);
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn scrolling_a_new_row_under_the_pointer_cannot_relaunch_a_finished_action() {
    let mut r = scrolling_launcher();
    let at = r.node("Drag").1;
    let b = testing::hover(&mut r.core, at);
    r.route(b);
    let b = r.core.handle_input(kui_core::InputEvent::ScrollGesture {
        begins: true,
        delta: Vec2::new(0., -4.),
    });
    r.route(b);
    r.settle(1.23, "a");
    r.settle(1.7, "a");
    assert_eq!(r.host.len(), 1);
    let b = r.core.handle_input(kui_core::InputEvent::ScrollGesture {
        begins: false,
        delta: Vec2::new(0., -50.),
    });
    r.route(b);
    r.settle(2.0, "a");
    r.settle(3., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
    // A fresh gesture can still launch the same action.
    for (time, dy) in [(4., 50.), (5., -50.)] {
        let events = r.core.handle_input(kui_core::InputEvent::ScrollGesture {
            begins: true,
            delta: Vec2::new(0., dy),
        });
        r.route(events);
        r.settle(time, "a");
    }
    r.settle(6., "a");
    r.clean();
    assert_eq!(r.host.len(), 2);
}

#[test]
fn a_file_drag_can_answer_only_one_wait_or_launch_one_child_action() {
    use kui_core::InputEvent::{DragFiles, DropFiles};
    for child in [false, true] {
        let mut r = Rig::new(if child {
            r#"
            components={main=flow.component(function()
              return emit("on_done",{ok=true})
            end, function(_,start)
              return component("demo/target",{on_begin=start})
            end), target=function()
              return row {width=200,height=80,label="Target",role="button",
                on_drop={kind="files"},text("Target")}
            end}
            function on_event(ev)
              if ev.kind=="files" and ev.drop.phase~="leave" then return emit("on_begin",{}) end
            end
            "#
        } else {
            r#"
            components={main=flow.component(function()
              for i=1,2 do
                flow.wait(function(reply)
                  return row {width=200,height=80,label="Target",role="button",
                    on_drop=reply(i),text("Target")}
                end)
              end
              return emit("on_done",{ok=true})
            end)}
            "#
        });
        r.settle(0., "a");
        let at = r.node("Target").1;
        let events = r.core.handle_input(DragFiles {
            paths: vec!["foo".into()],
            at,
        });
        r.route(events);
        r.settle(1., "a");
        let drop_files = || DropFiles {
            paths: vec!["foo".into()],
            at,
        };
        let events = r.core.handle_input(drop_files());
        r.route(events);
        r.settle(2., "a");
        assert_eq!(r.host.len(), usize::from(child));
        // Some hosts deliver only the drop.
        let events = r.core.handle_input(drop_files());
        r.route(events);
        r.settle(3., "a");
        r.clean();
        assert_eq!(r.host.len(), usize::from(child) + 1);
    }
}

#[test]
fn repeated_tab_can_reveal_a_row_without_answering_through_hover() {
    use kui_core::{KeyCode, KeyPress};
    for repeated in [true, false] {
        let mut r = Rig::new(
            r#"
    components={main=flow.component(function()
      local answer=flow.wait(function(reply)
        return column {width=110,height=70,scroll_y=true,
          row{width=100,height=60,label="Drag",role="button",on_click={kind="drag"},text("Drag")},
          row{width=100,height=60,label="Drop",role="button",on_click={kind="drop"},on_hover=reply("hover"),text("Drop")},
          row{width=100,height=60,label="End",role="button",on_click={kind="end"},text("End")}}
      end)
      return emit("on_done",{answer=answer})
    end)}
   "#,
        );
        r.settle(0., "a");
        let at = r.node("Drag").1;
        let b = testing::hover(&mut r.core, at);
        r.route(b);
        let mut tab = KeyPress::new(KeyCode::Tab, Default::default());
        let batch = r.core.press(tab.clone());
        r.route(batch);
        assert_eq!(r.core.focus(), Some(r.node("Drag").0));
        r.settle(0.4, "a");
        assert!(r.host.is_empty());
        tab.repeat = repeated;
        let batch = r.core.press(tab);
        r.route(batch);
        assert_eq!(r.core.focus(), Some(r.node("Drop").0));
        r.settle(1., "a");
        r.settle(2., "a");
        r.clean();
        assert_eq!(r.host.len(), usize::from(!repeated));
        if repeated {
            // The same visible row still accepts a fresh pointer gesture.
            let b = testing::hover(&mut r.core, Vec2::new(400., 300.));
            r.route(b);
            r.settle(3., "a");
            r.clean();
            assert_eq!(r.host.len(), 1);
        }
    }
}

// C is taller than the placeholder, so the estimated scroll and the
// correction that lands the focused row are visible on different frames.
fn virtual_row_list(hover: Option<&str>, built: bool) -> Rig {
    let mut r = Rig::new(
        r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              return column{key="list",width=220,height=80,scroll_y=true,role="list",row_count=3,label="Rows",on_typeahead={kind="match"},
                row{index=0,width=200,height=40,role="listItem",focusable=true,label="A",text("A")},
                row{index=1,width=200,height=40,role="listItem",focusable=true,label="B",text("B")},
                show and row{index=2,width=200,height=70,role="listItem",focusable=true,label="C",
                  on_focus=not hover and reply("answer") or nil,
                  on_hover=hover and reply("answer") or nil,text("C")} or row{key="tail",width=200,height=40}
              }
            end)
            return emit("on_done",{answer=answer})
          end)}
        "#,
    );
    r.lua.globals().set("show", built).unwrap();
    r.settle(0., "a");
    let b = r.node("B").0;
    if let Some(label) = hover {
        r.lua.globals().set("hover", true).unwrap();
        let at = r.node(label).1;
        let events = testing::hover(&mut r.core, at);
        r.route(events);
    }
    r.core.set_focus(Some(b));
    r
}

fn reach_virtual_row(repeated: bool, hover: Option<&str>) -> Rig {
    let mut r = virtual_row_list(hover, false);
    let mut down = kui_core::KeyPress::new(kui_core::KeyCode::Down, Default::default());
    down.repeat = repeated;
    let events = r.core.press(down);
    r.route(events);
    r.lua.globals().set("show", true).unwrap();
    r.draw(0.4, "b");
    r.clean();
    assert_eq!(r.core.focus(), Some(r.node("C").0));
    r
}

#[test]
fn a_repeated_arrow_reaching_an_unbuilt_row_cannot_answer_on_focus() {
    for repeated in [true, false] {
        let r = reach_virtual_row(repeated, None);
        assert_eq!(r.host.len(), usize::from(!repeated));
    }
}

#[test]
fn neither_the_estimate_nor_the_corrected_scroll_can_answer_on_a_key_repeat() {
    for label in ["A", "B"] {
        for repeated in [true, false] {
            let mut r = reach_virtual_row(repeated, Some(label));
            assert_eq!(r.host.len(), usize::from(!repeated && label == "B"));
            r.draw(0.5, "b");
            r.clean();
            assert_eq!(r.host.len(), usize::from(!repeated));
        }
    }
}

#[test]
fn answering_typeahead_preserves_repeat_for_built_and_virtual_rows() {
    use kui_core::{InputEvent, KeyCode, KeyPress};
    for built in [true, false] {
        for repeated in [true, false] {
            let mut r = virtual_row_list(None, built);
            // The host searches another field than the visible label.
            let mut key = KeyPress::new(KeyCode::Char('z'), Default::default());
            key.repeat = repeated;
            let mut events = r.core.handle_input(InputEvent::KeyDown(key));
            events.extend(r.core.handle_input(InputEvent::Text("z".into())));
            let list = r.node("Rows").0;
            assert!(r.core.answer_typeahead(list, 2));
            r.route(events);
            r.lua.globals().set("show", true).unwrap();
            r.draw(0.4, "b");
            r.clean();
            assert_eq!(r.core.focus(), Some(r.node("C").0));
            assert_eq!(r.host.len(), usize::from(!repeated));
        }
    }
}

#[test]
fn repeated_clipboard_shortcuts_edit_without_answering_a_wait() {
    use kui_core::{EditKey, EventKind, InputEvent, KeyCode, KeyMods, KeyPress};
    for (letter, commit) in [('x', false), ('v', false), ('v', true)] {
        for repeated in [false, true] {
            let mut r = Rig::new(
                r#"
              components={main=flow.component(function()
                local answer=flow.wait(function(reply)
                  return edit{label="Name",value="abc",width=200,on_change=reply("done")}
                end)
                return emit("on_done",{answer=answer})
              end)}
            "#,
            );
            r.settle(0., "a");
            let field = r.node("Name").0;
            r.core.set_focus(Some(field));
            let events = r
                .core
                .handle_input(InputEvent::Key(EditKey::SelectAll, Default::default()));
            r.route(events);
            let mut k = KeyPress::new(
                KeyCode::Char(letter),
                KeyMods {
                    ctrl: true,
                    ..Default::default()
                },
            );
            k.repeat = repeated;
            let events = r.core.handle_input(InputEvent::KeyDown(k.clone()));
            r.route(events);
            let events = if letter == 'x' {
                assert_eq!(r.core.cut_selection().as_deref(), Some("abc"));
                r.core.take_pending_events()
            } else {
                r.core.request_paste();
                // The OS may deliver the clipboard after the key comes up.
                let events = r.core.release(k);
                r.route(events);
                r.core.handle_input(if commit {
                    InputEvent::Commit("hello".into())
                } else {
                    InputEvent::Paste {
                        text: "hello".into(),
                        marks: Default::default(),
                    }
                })
            };
            let change = events
                .iter()
                .find(|e| e.is(EventKind::Change))
                .expect("editor changed");
            assert_eq!(change.is_key_repeat(), repeated);
            r.route(events);
            r.clean();
            assert_eq!(r.host.len(), usize::from(!repeated));
        }
    }
}

#[test]
fn returning_focus_does_not_revive_a_pending_paste() {
    use kui_core::{EventKind, InputEvent};
    for remount in [false, true] {
        for commit in [false, true] {
            let mut r = Rig::new(
                r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              return row{not hide and edit{key="field",label="A",width=140,value="",on_change=reply("A")} or row{},
                         edit{label="B",width=140,value="",on_change=reply("B")}}
            end)
            return emit("on_done",{answer=answer})
          end)}
        "#,
            );
            r.settle(0., "a");
            let a = r.node("A").0;
            let b = r.node("B").0;
            r.core.set_focus(Some(a));
            r.core.request_paste();
            if remount {
                r.lua.globals().set("hide", true).unwrap();
                r.settle(1., "b");
                assert_ne!(r.core.focus(), Some(a));
                r.lua.globals().set("hide", false).unwrap();
                r.settle(2., "c");
                assert_eq!(r.node("A").0, a);
            } else {
                r.core.set_focus(Some(b));
            }
            r.core.set_focus(Some(a));
            assert!(r.core.awaiting_paste());
            let paste = || {
                if commit {
                    InputEvent::Commit("hello".into())
                } else {
                    InputEvent::Paste {
                        text: "hello".into(),
                        marks: Default::default(),
                    }
                }
            };
            let events = r.core.handle_input(paste());
            assert!(!events.iter().any(|e| e.is(EventKind::Change)));
            r.route(events);
            assert!(r.host.is_empty());
            assert!(!r.core.awaiting_paste());
            r.core.request_paste();
            r.core.set_focus(Some(a));
            let events = r.core.handle_input(paste());
            r.route(events);
            r.clean();
            assert_eq!(r.host.len(), 1);
        }
    }
}

#[test]
fn reattaching_a_launcher_to_an_already_focused_editor_cannot_start_another_run() {
    for repeated in [true, false] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.sleep(500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            return row {button{label="Go", on_click=start},
              edit {key="lang",width=250,height=40,label="Language",initial="English",on_focus=start}}
          end)}
        "#,
        );
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let mut tab = kui_core::KeyPress::new(kui_core::KeyCode::Tab, Default::default());
        tab.repeat = repeated;
        let batch = r.core.press(tab);
        r.route(batch);
        assert_eq!(r.core.focus(), Some(r.node("Language").0));
        for time in [1.7, 2., 3., 4.] {
            r.settle(time, "a");
        }
        assert_eq!(r.host.len(), 1);
        // A fresh focus transition still reaches the rearmed launcher.
        r.core.set_focus(None);
        for time in [5., 6., 7.] {
            r.settle(time, "a");
        }
        r.clean();
        assert_eq!(r.host.len(), 2);
    }
}

#[test]
fn reattaching_hover_under_a_still_pointer_cannot_start_another_run() {
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end, function(_,start)
        return row {button{label="Go", on_click=start},
          row {key="lang",role="button",width=250,height=40,label="Language",on_hover=start,text("Language")}}
      end)}
    "#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    let at = r.node("Language").1;
    let batch = testing::hover(&mut r.core, at);
    r.route(batch);
    for time in [1.7, 2., 3., 4.] {
        r.settle(time, "a");
    }
    assert_eq!(r.host.len(), 1);
    let batch = testing::hover(&mut r.core, Vec2::new(400., 300.));
    r.route(batch);
    for time in [5., 6., 7.] {
        r.settle(time, "a");
    }
    r.clean();
    assert_eq!(r.host.len(), 2);
}

#[test]
fn an_edit_error_cancels_the_deadline_of_a_one_shot_flow() {
    let mut r = Rig::new(
        r#"
      components={main=flow.component(function()
        flow.wait(function(_,edit_msg)
          return edit{label="Language",width=180,height=30,on_change=edit_msg}
        end, 10000, function(ev) error("bad edit") end)
      end)}
    "#,
    );
    r.settle(0., "a");
    let a = r.node("Language").0;
    r.core.set_focus(Some(a));
    let events = r.core.handle_input(kui_core::InputEvent::Text("a".into()));
    r.route(events);
    assert!(r.errors.lock().unwrap().join("").contains("bad edit"));
    r.settle(1., "a");
    assert_eq!(r.core.next_frame_at(), None);
}

#[test]
fn a_held_escape_cannot_dismiss_a_new_menu_and_answer_through_returned_focus() {
    use kui_core::{KeyCode, KeyPress};
    for repeated in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local x=flow.wait(function(reply)
              return component("demo/pick",{on_done=reply("returned")})
            end)
            return emit("on_done",{answer=x})
          end),pick=function()
            return row {on_focus={kind="listen"},
              dropdown {label="Language",options={"English","Deutsch"},current=1,on_menu={kind="select"}}}
          end}
          function on_event(ev)
            if ev.kind=="listen" then
              if ev.focus.phase=="out" then left=true
              elseif left then return emit("on_done",{}) end
            end
          end
        "#,
        );
        r.settle(0., "a");
        let escape = KeyPress::new(KeyCode::Escape, Default::default());
        let b = r.core.press(escape.clone());
        r.route(b);
        if !repeated {
            let b = r.core.release(escape.clone());
            r.route(b);
        }
        r.click("Language");
        r.settle(1., "a");
        assert!(r.core.modal().is_some());
        assert!(r.lua.globals().get::<bool>("left").unwrap());
        let mut key = escape;
        key.repeat = repeated;
        let b = r.core.press(key.clone());
        r.route(b);
        let b = r.core.release(key);
        r.route(b);
        r.settle(2., "a");
        r.clean();
        assert_eq!(r.core.modal().is_some(), repeated);
        assert_eq!(r.host.len(), usize::from(!repeated));
    }
}

#[test]
fn a_custom_menu_choice_cannot_restart_a_run_that_finished_while_held() {
    for child in [true, false] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.sleep(500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            local action=start or {kind="busy"}
            return row {button{label="Go", on_click=start},
              child and component("demo/picker",{on_done=action,fresh=true}) or
                row {key="lang",role="button",width=250,height=40,label="Language",
                  on_menu=action,text("Language")}}
          end), picker=function(env)
            if show then env.open_menu("lang",90,60,{{label="Deutsch"}}) show=false end
            return row {key="lang",role="button",width=250,height=40,label="Language",
              on_menu={kind="choose"},text("Language")}
          end}
          function on_event(ev)
            if ev.kind=="choose" then return emit("on_done",{}) end
          end
        "#,
        );
        r.lua.globals().set("child", child).unwrap();
        let open = |r: &mut Rig| {
            if child {
                r.lua.globals().set("show", true).unwrap();
            } else {
                let (target, at) = r.node("Language");
                r.core.open_menu(kui_core::Menu::new(
                    target,
                    at,
                    vec![kui_core::MenuItem::new("Deutsch")],
                ));
            }
        };
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        open(&mut r);
        r.settle(1.23, "a");
        let at = r.node("Deutsch").1;
        let b = testing::press(&mut r.core, at);
        r.route(b);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let b = testing::release(&mut r.core);
        assert!(b.iter().any(|e| e.is(kui_core::EventKind::Menu)));
        r.route(b);
        r.settle(2., "a");
        r.settle(3., "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
        open(&mut r);
        r.settle(4., "a");
        r.click("Deutsch");
        r.settle(5., "a");
        r.settle(6., "a");
        r.clean();
        assert_eq!(r.host.len(), 2);
    }
}

#[test]
fn a_custom_menu_retires_with_its_timed_component_and_restores_focus() {
    for placeholder in [false, true] {
        let mut r = Rig::new(
            r#"
      components={main=flow.component(function()
        flow.wait(function(reply)
          return column {width=250,modal=reply("close"),
            component("demo/picker",{on_done=reply("choose"),fresh=true})}
        end,500)
        return emit("on_done",{answer="ok"})
      end, function(_,start)
        return button{label="Go",on_click=start}
      end), picker=function(env)
        if show then
          assert(env.open_menu("lang",90,60,{{label="Deutsch"}}))
          show=false
          loading=placeholder
        end
        if loading then return text("Loading") end
        return row {key="lang",role="button",width=250,height=40,label="Language",
          on_menu={kind="choose"},text("Language")}
      end}
      function on_event(ev)
        if ev.kind=="choose" then return emit("on_done",{}) end
      end
    "#,
        );
        r.lua.globals().set("placeholder", placeholder).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        r.lua.globals().set("show", true).unwrap();
        r.settle(1.23, "a");
        assert!(r.core.menu().is_some());
        r.settle(1.7, "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
        assert!(r.core.menu().is_none());
        assert!(r.core.modal().is_none());
        assert_eq!(r.core.focus(), Some(r.node("Go").0));
    }
}

#[test]
fn native_and_drawn_menu_bars_answer_the_declaring_flow() {
    for native in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              return column{width=400,
                menu_bar{menu={{label="File",items={{label="New",id="new"}}}},on_menu=reply("done")},
                button{label="Go",on_click=reply("go")}}
            end)
            return emit("on_done",{answer=answer})
          end)}
        "#,
        );
        r.core.set_native_menu_bar(native);
        r.settle(0., "a");
        let batch = r.core.activate_menu_bar_item(0, 0);
        assert_eq!(batch[0].input_frame(), Some(r.core.frame_number()));
        r.route(batch);
        r.settle(1., "a");
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn replacing_a_component_at_the_same_key_retires_its_menu_actions() {
    for native in [true, false] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              local stage=stage or "a"
              return component("demo/"..stage,{key="same",fresh=true,on_done=reply(stage)})
            end)
            return emit("on_done",{answer=answer})
          end),
          a=function(env)
            if native then
              return menu_bar{menu={{label="File",items={{label="Deutsch",id="de"}}}},on_menu={kind="choose"}}
            end
            if show then assert(env.open_menu("lang",90,60,{{label="Deutsch"}})) show=false end
            return row{key="lang",role="button",width=250,height=40,label="Language",on_menu={kind="choose"},text("Language")}
          end,
          b=function()
            return row{key="lang",role="button",width=250,height=40,label="Other",on_menu={kind="changed"},text("Other")}
          end}
          function on_event(ev)
            if ev.kind=="changed" or ev.kind=="choose" then return emit("on_done",{}) end
          end
        "#,
        );
        r.core.set_native_menu_bar(native);
        r.lua.globals().set("native", native).unwrap();
        r.settle(0., "a");
        r.lua.globals().set("show", true).unwrap();
        r.settle(0.5, "a");
        if native {
            assert!(r.core.menu_bar().is_some_and(|bar| !bar.is_empty()));
        } else {
            assert!(r.core.menu().is_some());
        }
        r.lua.globals().set("stage", "b").unwrap();
        r.settle(1., "b");
        if native {
            let ev = r.core.activate_menu_bar_item(0, 0);
            r.route(ev);
        } else if r.core.menu().is_some() {
            r.click("Deutsch");
        }
        r.clean();
        assert!(r.host.is_empty());
        assert!(r.core.menu().is_none());
        assert!(r.core.menu_bar().is_none_or(|bar| bar.is_empty()));
    }
}

#[test]
fn an_editor_cannot_inherit_another_components_pending_input() {
    for paste in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              return component(stage or "demo/old",{key="same",on_done=reply("changed"),fresh=true})
            end)
            return emit("on_done",{answer=answer})
          end),
          old=function() return edit{key="lang",width=250,height=40,label="Language",
            initial="ab",spellcheck=true,on_change={kind="old"}} end,
          new=function() return edit{key="lang",width=250,height=40,label="New",
            initial="ab",spellcheck=true,on_change={kind="new"}} end}
          function on_event(ev)
            if ev.kind=="new" then return emit("on_done",{}) end
          end
        "#,
        );
        r.core.edit.spelling = spelling_after(2);
        r.settle(0., "a");
        let (key, at) = r.node("Language");
        if paste {
            r.click("Language");
            r.core.request_paste();
        } else {
            right_click(&mut r, Vec2::new(at.x - 120., at.y - 12.));
            assert!(r.core.menu().is_none());
        }
        r.lua.globals().set("stage", "demo/new").unwrap();
        r.settle(1., "b");
        assert_eq!(r.node("New").0, key);
        if paste {
            let batch = r.core.handle_input(kui_core::InputEvent::Paste {
                text: "PASTED".into(),
                marks: Default::default(),
            });
            assert!(!batch.iter().any(|e| e.is(kui_core::EventKind::Change)));
            r.route(batch);
            assert!(!r.core.awaiting_paste());
        } else {
            assert!(r.core.menu().is_none());
        }
        r.clean();
        assert!(r.host.is_empty());
    }
}

#[test]
fn a_menu_closes_when_its_target_is_replaced_in_either_declaration_order() {
    for late_opener in [false, true] {
        for same_frame in [false, true] {
            let mut r = Rig::new(
                r#"
   components={main=flow.component(function()
        local answer=flow.wait(function(reply)
          return component("demo/picker",{fresh=true,on_done=reply("chosen")})
        end)
        return emit("on_done",{answer=answer})
      end),
   picker=function(env)
      local child=component("demo/"..(stage or "a"),{key="same",fresh=true,on_done={kind="forward"}})
      if late then return row{child,component("demo/opener",{fresh=true})} end
      if show then assert(env.open_menu(show,90,60,{{label="Deutsch"}})) show=nil end
      return child
   end,
   opener=function(env)
      if show then assert(env.open_menu(show,90,60,{{label="Deutsch"}})) show=nil end
      return row{}
   end,
   a=function(env)
      return row{key="lang",role="button",width=250,height=40,label="Language",on_click={kind="open"},on_menu={kind="choose"},text("Language")}
   end,
   b=function(env)
      return row{key="lang",role="button",width=250,height=40,label="Other",on_menu={kind="changed"},text("Other")}
   end}
   function on_event(ev,at)
      if ev.kind=="open" then show=at.node_key end
      if ev.kind=="changed" or ev.kind=="choose" or ev.kind=="forward" then return emit("on_done",{}) end
   end
 "#,
            );
            r.lua.globals().set("late", late_opener).unwrap();
            r.settle(0., "a");
            r.click("Language");
            if !same_frame {
                r.settle(0.5, "a");
                assert!(r.core.menu().is_some());
            }
            r.lua.globals().set("stage", "b").unwrap();
            r.settle(1., "b");
            assert!(r.core.menu().is_none());
            r.clean();
            assert!(r.host.is_empty());
        }
    }
}

#[test]
fn a_press_on_keep_cannot_activate_a_replacement_delete_button() {
    for kit in [false, true] {
        for replace in [true, false] {
            let mut r = Rig::new(
                r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              local stage=stage or "a"
              return component("demo/"..stage,{key="same",fresh=true,on_done=reply(stage)})
            end)
            return emit("on_done",{answer=answer})
          end),
          a=function() return pick("Keep","a") end,
          b=function() return pick("Delete","b") end}
          function pick(label,kind)
            if kit then return component("kit/button",{key="pick",label=label,on_press={kind=kind}}) end
            return button{key="pick",label=label,on_click={kind=kind}}
          end
          function on_event(ev)
            if ev.kind=="b" or ev.kind=="a" then return emit("on_done",{}) end
          end
        "#,
            );
            r.lua.globals().set("kit", kit).unwrap();
            r.settle(0., "a");
            let at = r.node("Keep").1;
            let b = testing::press(&mut r.core, at);
            r.route(b);
            if replace {
                r.lua.globals().set("stage", "b").unwrap();
            }
            r.settle(1., "b");
            let b = testing::release(&mut r.core);
            r.route(b);
            assert_eq!(r.host.len(), usize::from(!replace));
            if replace {
                r.click("Delete");
            }
            r.clean();
            assert_eq!(r.host.len(), 1);
        }
    }
}

#[test]
fn a_late_file_picker_answer_cannot_launch_a_new_action() {
    check_delayed_child("files");
}

#[test]
fn a_delayed_child_timer_cannot_relaunch_a_completed_action() {
    check_delayed_child("timer");
}

#[test]
fn a_delayed_child_menu_cannot_relaunch_a_completed_action() {
    check_delayed_child("menu");
}

#[test]
fn a_child_delegating_a_delayed_action_keeps_the_triggering_press() {
    for effect in ["delegate", "sleep"] {
        check_delayed_child(effect);
    }
}

#[test]
fn a_child_timer_started_on_mount_can_answer_a_new_question() {
    let mut r = Rig::new(
        r#"
        components={main=flow.component(function()
          flow.sleep(500)
          local answer=flow.wait(function(reply)
            return component("demo/delay",{on_done=reply("ready")})
          end)
          return emit("on_done",{answer=answer})
        end),
        delay=flow.component(function() flow.sleep(300) return emit("on_done",{}) end)}
    "#,
    );
    r.settle(0., "a");
    r.settle(1., "a");
    assert!(r.host.is_empty());
    r.settle(2., "a");
    r.settle(3., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
}

fn check_delayed_child(effect: &str) {
    for held in [false, true] {
        let mut r = Rig::new(
            r#"
      components={main=flow.component(function()
        flow.sleep(500)
        return emit("on_done",{answer="ok"})
      end, function(_,start)
        return row {button{label="Go", on_click=start},
          component("demo/picker",{key="file",fresh=true,on_done=start})}
      end),
      picker=function(env)
        if open then
          if effect=="delegate" or effect=="sleep" then
            return component("demo/"..effect,{on_done={kind="forward"}})
          elseif effect=="files" then assert(env.request_files{tag={kind="selected"}})
          elseif effect=="timer" then assert(env.after("delay",700,{kind="selected"}))
          else assert(env.open_menu(open,90,60,{{label="Select"}})) end
          open=nil
        end
        if effect=="menu" then
          return row{role="button",label="Pick",width=100,height=40,
            on_click={kind="open"},on_menu={kind="selected"},text("Pick")}
        end
        return button{label="Pick",on_click={kind="open"}}
      end,
      delegate=function(env)
        if not armed then assert(env.after("delay",700,{kind="selected"})) armed=true end
        return row{}
      end,
      sleep=flow.component(function() flow.sleep(700) return emit("on_done",{}) end)}
      function on_event(ev,at)
        if ev.kind=="open" then open=at.node_key end
        if ev.kind=="forward" then open,armed=nil,nil end
        if ev.kind=="selected" or ev.kind=="forward" then return emit("on_done",{}) end
      end
    "#,
        );
        r.lua.globals().set("effect", effect).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let at = r.node("Pick").1;
        let press = testing::press(&mut r.core, at);
        r.route(press);
        if !held {
            let b = testing::release(&mut r.core);
            r.route(b);
        }
        r.settle(1.23, "a");
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        if held {
            let b = testing::release(&mut r.core);
            r.route(b);
            r.settle(2., "a");
        }
        // A fresh click after the stale answer still starts one new run.
        for (now, expected) in [(3., 1), (6., 2)] {
            if expected == 2 {
                r.click("Pick");
                r.settle(5., "a");
            }
            if effect == "files" {
                assert_eq!(r.core.take_file_requests().len(), 1);
                let batch = r
                    .core
                    .handle_input(kui_core::InputEvent::Files(vec!["a.md".to_string()]));
                assert_eq!(batch.len(), 1);
                r.route(batch);
            } else if effect == "menu" {
                let batch = r.core.activate_menu_item(0).unwrap();
                r.route(batch);
            }
            r.settle(now, "a");
            r.settle(now + 1., "a");
            r.clean();
            assert_eq!(r.host.len(), expected, "{effect}, held={held}");
        }
    }
}

#[test]
fn a_key_release_cannot_activate_a_replacement_sink() {
    for release in ["key", "blur", "queued"] {
        for replace in [true, false] {
            let mut r = Rig::new(
                r#"
          components={main=flow.component(function()
            local answer=flow.wait(function(reply)
              local stage=stage or "a"
              return component("demo/"..stage,{key="same",fresh=true,on_done=reply(stage)})
            end)
            return emit("on_done",{answer=answer})
          end),
          a=function() return row{key="pick",role="button",width=100,height=40,label="Keep",key_up=true,on_key={kind="a"}} end,
          b=function() return row{key="pick",role="button",width=100,height=40,label="Delete",key_up=true,on_key={kind="b"}} end}
          function on_event(ev)
            if ev.key and ev.key.phase=="up" then return emit("on_done",{}) end
          end
        "#,
            );
            r.settle(0., "a");
            let at = r.node("Keep").0;
            r.core.set_focus(Some(at));
            let key = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
            let b = r.core.press(key.clone());
            r.route(b);
            if release == "queued" {
                r.core.set_focused(false);
            }
            if replace {
                r.lua.globals().set("stage", "b").unwrap();
            }
            r.settle(1., "b");
            let b = if release != "key" {
                r.core.set_focused(false);
                r.core.take_pending_events()
            } else {
                r.core.release(key)
            };
            r.route(b);
            r.clean();
            assert_eq!(r.host.len(), usize::from(!replace));
        }
    }
}

#[test]
fn a_replaced_menu_trigger_cannot_drag_to_select_a_new_action() {
    check_replaced_trigger(false);
}

#[test]
fn a_force_click_cannot_deepen_a_press_on_a_replaced_trigger() {
    check_replaced_trigger(true);
}

fn check_replaced_trigger(force: bool) {
    let mut r = Rig::new(
        r#"
    components={main=flow.component(function()
      local answer=flow.wait(function(reply)
        local stage=stage or "a"
        return component("demo/"..stage,{key="same",fresh=true,on_done=reply(stage)})
      end)
      return emit("on_done",{answer=answer})
    end),
    a=function() return column{row{key="pick",role="button",width=100,height=40,label="Keep",opens_on_press=true,on_click={kind="a"}}} end,
    b=function() return column{row{key="pick",role="button",width=100,height=40,label="Other",on_force_click={kind="b"},opens_on_press=true,on_click={kind="other"}},
      row{role="menuItem",width=100,height=40,label="Delete",on_click={kind="b"}}} end}
    function on_event(ev)
      if ev.kind=="b" then return emit("on_done",{}) end
    end
  "#,
    );
    r.settle(0., "a");
    let (k, at) = r.node("Keep");
    let batch = testing::press(&mut r.core, at);
    r.route(batch);
    r.lua.globals().set("stage", "b").unwrap();
    r.settle(1., "b");
    assert_eq!(k, r.node("Other").0);
    if force {
        let batch = r.core.handle_input(kui_core::InputEvent::ForceClick(at));
        r.route(batch);
    } else {
        let item = r.node("Delete").1;
        let batch = testing::hover(&mut r.core, item);
        r.route(batch);
    }
    let batch = testing::release(&mut r.core);
    r.route(batch);
    assert!(r.host.is_empty());
    if force {
        let batch = r.core.handle_input(kui_core::InputEvent::ForceClick(at));
        r.route(batch);
    } else {
        r.click("Delete");
    }
    r.clean();
    assert_eq!(r.host.len(), 1);
}

#[test]
fn a_nested_wait_accepts_its_child_without_rearming_an_outer_launcher() {
    for effect in ["timer", "files", "menu", "outer-menu", "sleep", "click"] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            flow.sleep(500)
            return emit("on_done",{answer="ok"})
          end, function(_,start)
            return row {button{label="Go", on_click=start},
              component("demo/picker",{fresh=true,on_done=start})}
          end),
          picker=function()
            return column{row{role="button",label="Pick",width=100,height=40,
              on_click={kind="open"},on_menu={kind="selected"},text("Pick")},
              open and component("demo/delay",{on_done={kind="forward"}})}
          end,
          delay=flow.component(function()
            flow.wait(function(reply)
              return component(effect=="sleep" and "demo/sleeper" or "demo/nested",
                {on_done=reply("ok")})
            end)
            return emit("on_done",{})
          end),
          sleeper=flow.component(function() flow.sleep(700) return emit("on_done",{}) end),
          nested=function(env)
            if effect=="click" then return button{label="New",on_click={kind="selected"}} end
            -- A label can be resolved once its node has been drawn.
            if effect=="menu" and not declared then
              if not requested then assert(env.next_frame("menu",{kind="declared"})) requested=true end
            elseif not armed then
              if effect=="timer" then assert(env.after("delay",700,{kind="selected"}))
              elseif effect=="files" then assert(env.request_files{tag={kind="selected"}})
              else
                local target=effect=="outer-menu" and open or "local-menu"
                assert(env.open_menu(target,90,60,{{label="Select"}}))
              end
              armed=true
            end
            return row{key="local-menu",role="button",label="Local",width=100,height=40,
              on_menu={kind="selected"},text("Local")}
          end}
          function on_event(ev,at)
            if ev.kind=="open" then open=at.node_key end
            if ev.kind=="declared" then declared=true end
            if ev.kind=="forward" then forwarded=true end
            if ev.kind=="selected" then selected=true end
            if ev.kind=="selected" or ev.kind=="forward" then return emit("on_done",{}) end
          end
        "#,
        );
        r.lua.globals().set("effect", effect).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let at = r.node("Pick").1;
        let press = testing::press(&mut r.core, at);
        r.route(press);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let release = testing::release(&mut r.core);
        r.route(release);
        r.settle(2., "a");
        r.settle(2.25, "a");
        match effect {
            "files" => {
                assert_eq!(r.core.take_file_requests().len(), 1);
                let b = r
                    .core
                    .handle_input(kui_core::InputEvent::Files(vec!["a.md".into()]));
                r.route(b);
            }
            "menu" | "outer-menu" => {
                r.clean();
                let b = r.core.activate_menu_item(0).expect(effect);
                r.route(b);
            }
            "click" => {
                r.click("New");
            }
            _ => {}
        }
        for t in [3.2, 4., 5.] {
            r.settle(t, "a");
        }
        r.clean();
        // A menu explicitly targeting Pick bypasses the nested wait.
        let forwarded = r.lua.globals().get::<bool>("forwarded").unwrap();
        if effect == "outer-menu" {
            assert!(r.lua.globals().get::<bool>("selected").unwrap());
            assert!(!forwarded);
        } else {
            assert!(forwarded, "{effect}");
        }
        assert_eq!(r.host.len(), 1 + usize::from(effect == "click"), "{effect}");
    }
}

#[test]
fn an_ignored_repeat_before_redraw_cannot_suppress_a_child_timer() {
    for launcher in [false, true] {
        let mut r = Rig::new(
            &(format!("launcher={launcher}\n")
                + r#"
          local function run()
            if not launcher then
              flow.wait(function(reply) return button{label="Go",on_click=reply("go")} end)
            end
            local answer=flow.wait(function(reply)
              return component(launcher and "demo/timer" or "demo/delay",{on_done=reply("ready")})
            end)
            return emit("on_done",{answer=answer})
          end
          components={main=flow.component(run, launcher and function(_,start) return button{label="Go",on_click=start} end or nil),
          timer=function(env)
            if not armed then assert(env.after("delay",700,{kind="selected"})) armed=true end
            return row{}
          end,
          delay=flow.component(function() flow.sleep(300) return emit("on_done",{}) end)}
          function on_event(ev)
            if ev.kind=="selected" then return emit("on_done",{}) end
          end
        "#),
        );
        r.settle(0., "a");
        let key = r.node("Go").0;
        r.core.set_focus(Some(key));
        let mut enter = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
        for repeat in [false, true] {
            enter.repeat = repeat;
            let batch = r.core.press(enter.clone());
            r.route(batch);
        }
        for t in [1., 2., 3., 4.] {
            r.settle(t, "a");
        }
        r.clean();
        assert_eq!(r.host.len(), 1, "launcher={launcher}");
    }
}

#[test]
fn holding_a_launcher_through_timeout_cannot_pick_from_the_next_menu() {
    let mut r = Rig::new(
        r#"
    components={main=flow.component(function()
      flow.wait(function(reply) return column {width=240,height=160,modal=reply("cancel"),text("Waiting")} end,500)
      local answer=flow.wait(function(reply)
        return column {width=240,height=160,modal=reply("cancel"),
          component("demo/picker",{on_done=reply("pick")})}
      end)
      return emit("on_done",{answer=answer})
    end,function(_,start)
      return row {width=100,height=40,role="button",label="Trigger",
            opens_on_press=true,on_click=start,text("Trigger")}
    end),
    picker=function(env)
      if not requested then assert(env.next_frame("menu",{kind="open"})) requested=true
      elseif open then assert(env.open_menu("lang",90,60,{{label="Deutsch"}})) open=false end
      return row{key="lang",role="button",width=100,height=40,label="Pick",on_menu={kind="selected"},text("Pick")}
    end}
    function on_event(ev,at)
      if ev.kind=="open" then open=true end
      if ev.kind=="selected" then return emit("on_done",{}) end
    end
    "#,
    );
    r.settle(0., "a");
    let p = r.node("Trigger").1;
    let e = testing::press(&mut r.core, p);
    r.route(e);
    r.settle(1., "a");
    r.settle(2., "a");
    r.settle(2.5, "a");
    let p = r.node("Deutsch").1;
    let b = testing::hover(&mut r.core, p);
    r.route(b);
    let b = testing::release(&mut r.core);
    r.route(b);
    r.clean();
    assert!(r.host.is_empty(), "{:?}", r.host);
    assert!(r.core.menu().is_some());
    r.click("Deutsch");
    r.clean();
    assert_eq!(r.host.len(), 1);
}

#[test]
fn the_documented_rename_prompt_runs_its_check_before_emitting() {
    let guide = include_str!("../../../addons/kit/samples/workflows/README.md");
    let (_, section) = guide.split_once("## Writing a placed extension").unwrap();
    let (_, block) = section.split_once("```lua\n").unwrap();
    let (example, _) = block.split_once("```").unwrap();
    let mut r = Rig::new(
        &(example.to_owned()
            + r#"
        components.main=function()
          return component("demo/rename",{label="Rename…", input={name="Office",revision=7},
            on_done={kind="renamed"}})
        end
        function on_event(ev)
          if ev.kind=="renamed" then return emit("on_done", ev.done) end
        end
    "#),
    );
    r.settle(0., "a");
    r.click("Rename…");
    r.settle(1., "a");
    r.node("Keep current name");
    r.click("Rename");
    r.settle(2., "a");
    assert!(r.host.is_empty());
    r.settle(3., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
    let done = r.host[0].payload.get("done").unwrap();
    assert_eq!(done.get_str("name"), Some("Office"));
    assert_eq!(done.get_int("revision"), Some(7));
}

fn playback(r: &mut Rig) -> kui_core::PlaybackId {
    let commands = r.core.take_audio_commands();
    commands
        .iter()
        .find_map(|cmd| match cmd {
            kui_core::AudioCommand::Play { playback, .. } => Some(*playback),
            _ => None,
        })
        .expect("expected a play command")
}

fn add_test_sound(r: &mut Rig) {
    // Only the driver notification is under test. No device or decoder runs.
    let sound = r.core.add_sound(b"RIFF....WAVE".to_vec());
    r.lua.globals().set("sound", sound.to_ffi()).unwrap();
}

#[test]
fn tagged_audio_can_answer_a_wait_on_completion_or_refusal() {
    for refused in [false, true] {
        let mut r = Rig::new(
            r#"
            components={main=flow.component(function()
              local answer,ev=flow.wait(function(reply)
                return audio{src=sound,tag=reply("played")}
              end)
              return emit("on_done",{answer=answer,phase=ev.sound.phase})
            end)}
            function on_event() error("audio reply escaped the flow") end
        "#,
        );
        add_test_sound(&mut r);
        r.settle(0., "a");
        let id = playback(&mut r);
        if refused {
            r.core.audio_refused(id);
        } else {
            r.core.audio_ended(id);
        }
        let events = r.core.take_pending_events();
        r.route(events);
        r.clean();
        assert_eq!(r.host.len(), 1);
        let done = r.host[0].payload.get("done").unwrap();
        assert_eq!(done.get_str("answer"), Some("played"));
        assert_eq!(
            done.get_str("phase"),
            Some(if refused { "refused" } else { "ended" })
        );
        r.core.audio_ended(id);
        assert!(r.core.take_pending_events().is_empty());
    }
}

#[test]
fn another_window_can_drain_a_sound_without_claiming_its_reply() {
    for refused in [false, true] {
        let mut r = Rig::new(
            r#"
            components={main=flow.component(function(props)
              flow.wait(function(reply) return audio{src=sound,tag=reply(true)} end)
              return emit("on_done",{stage=props.stage})
            end)}
        "#,
        );
        add_test_sound(&mut r);
        let mut other = Core::new_in(r.core.session());
        let secondary = kui_core::WindowId(2);
        other.env.window.id = secondary;
        r.settle(0., "main");
        let first = playback(&mut r);
        std::mem::swap(&mut other, &mut r.core);
        r.settle(0., "secondary");
        let second = playback(&mut r);
        for (id, window, stage) in [
            (first, kui_core::WindowId::MAIN, "main"),
            (second, secondary, "secondary"),
        ] {
            if refused {
                r.core.audio_refused(id);
            } else {
                r.core.audio_ended(id);
            }
            let events = r.core.take_pending_events();
            assert_eq!(events.len(), 1);
            assert_eq!(events[0].window, window);
            r.route(events);
            let done = r.host.pop().unwrap();
            assert_eq!(done.window, window);
            assert_eq!(
                done.payload.get("done").unwrap().get_str("stage"),
                Some(stage)
            );
            std::mem::swap(&mut other, &mut r.core);
        }
        r.clean();
    }
}

#[test]
fn released_audio_cannot_deliver_to_a_replacement_at_the_same_key() {
    for refused in [false, true] {
        for timing in ["after", "queued", "drained"] {
            let mut r = Rig::new(
                r#"
        components={main=flow.component(function()
          flow.wait(function(reply)
            return component("demo/"..(stage or "a"),{key="same",fresh=true,on_done=reply("played")})
          end)
          return emit("on_done",{})
        end),
        a=function() return audio{src=sound,finish=true,tag={kind="finished"}} end,
        b=function() return row{} end}
        function on_event(ev)
          if ev.kind=="finished" then return emit("on_done",{}) end
        end
    "#,
            );
            add_test_sound(&mut r);
            r.settle(0., "a");
            let old = playback(&mut r);
            let finish = |core: &mut Core| {
                if refused {
                    core.audio_refused(old)
                } else {
                    core.audio_ended(old)
                }
            };
            let mut drained = Vec::new();
            if timing != "after" {
                finish(&mut r.core);
                r.core.take_warnings();
                if timing == "drained" {
                    drained = r.core.take_pending_events();
                    assert_eq!(drained.len(), 1);
                }
            }
            r.lua.globals().set("stage", "b").unwrap();
            r.settle(1., "b");
            if timing == "after" {
                finish(&mut r.core);
            }
            r.route(drained);
            assert!(r.core.take_pending_events().is_empty());
            assert!(r.host.is_empty(), "{timing}, refused={refused}");
            r.clean();
        }
    }
}

#[test]
fn released_audio_keeps_its_reply_while_the_question_remains() {
    for refused in [false, true] {
        for queued in [false, true] {
            let mut r = Rig::new(
                r#"
          components={main=flow.component(function()
            local result=flow.wait(function(reply)
              if hidden then return text("Waiting") end
              return audio{src=sound,finish=true,tag=reply("ready")}
            end)
            return emit("on_done",{answer=result})
          end)}
        "#,
            );
            add_test_sound(&mut r);
            r.settle(0., "a");
            let id = playback(&mut r);
            let finish = |core: &mut Core| {
                if refused {
                    core.audio_refused(id)
                } else {
                    core.audio_ended(id)
                }
            };
            if queued {
                finish(&mut r.core);
                r.core.take_warnings();
            }
            r.lua.globals().set("hidden", true).unwrap();
            r.settle(1., "b");
            if !queued {
                finish(&mut r.core);
                let events = r.core.take_pending_events();
                r.route(events);
            }
            r.clean();
            assert_eq!(r.host.len(), 1, "queued={queued}, refused={refused}");
            assert_eq!(
                r.host[0].payload.get("done").unwrap().get_str("answer"),
                Some("ready")
            );
        }
    }
}

#[test]
fn a_tab_repeat_on_the_parent_cannot_suppress_an_automatic_child_or_its_timer() {
    for repeated in [false, true] {
        let mut r = Rig::new(
            r#"
        components={
          main=function() return column{
            button{label="A",on_click={kind="A"}},
            row{role="button",label="B",width=100,height=40,on_click={kind="B"},on_focus={kind="focus"},text("B")},
            show and component("demo/detail",{}) or row{}
          } end,
          detail=flow.component(function()
            flow.wait(function(reply) return component("demo/timer",{on_done=reply("ready")}) end)
            completed=true
          end),
          timer=flow.component(function() flow.sleep(300) return emit("on_done",{}) end)}

        function on_event(ev) if ev.kind=="A" then show=true end end
        "#,
        );
        r.settle(0., "a");
        r.click("A");
        let key = r.node("A").0;
        r.core.set_focus(Some(key));
        let mut tab = kui_core::KeyPress::new(kui_core::KeyCode::Tab, Default::default());
        tab.repeat = repeated;
        let events = r.core.press(tab);
        r.route(events);
        assert!(r.lua.globals().get::<bool>("show").unwrap());
        for t in [1., 2., 3., 4.] {
            r.settle(t, "a");
        }
        r.clean();
        assert!(
            r.lua.globals().get::<bool>("completed").unwrap(),
            "repeat={repeated}"
        );
    }
}

#[test]
fn an_enter_repeat_on_the_parent_cannot_suppress_a_new_one_shot_flow() {
    let mut r = Rig::new(
        r#"
 components={main=function()
   if shown then return component("demo/child",{on_done={kind="done"}}) end
   return button{label="Show", on_click={kind="show"}}
 end,
 child=flow.component(function()
   runs=(runs or 0)+1
   flow.wait(function(reply) return button{label="Approve",on_click=reply("yes")} end)
   return emit("on_done",{})
 end)}
 function on_event(ev,at)
  if ev.kind=="show" and not at.key_repeat then shown=true end
  if ev.kind=="done" then return emit("on_done",{}) end
 end
 "#,
    );
    r.settle(0., "a");
    let key = r.node("Show").0;
    r.core.set_focus(Some(key));
    let mut enter = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
    let batch = r.core.press(enter.clone());
    r.route(batch);
    enter.repeat = true;
    let batch = r.core.press(enter);
    r.route(batch);
    for i in 1..=5 {
        r.settle(i as f64, "a");
    }
    r.clean();
    assert!(r.lua.globals().get::<bool>("shown").unwrap());
    assert_eq!(r.lua.globals().get::<Option<i64>>("runs").unwrap(), Some(1));
    r.click("Approve");
    assert_eq!(r.host.len(), 1);
}

#[test]
fn a_new_question_does_not_inherit_an_open_menu_with_the_same_title() {
    let mut r = Rig::new(
        r#"
  components={main=flow.component(function()
    for _,label in ipairs({"Old","New"}) do
      local action=flow.wait(function(reply)
        return column{width=400,menu_bar{menu={{label="File",items={{label=label,id=label}}}},on_menu=reply(label)}}
      end,label=="Old" and 500 or nil)
      if action then return emit("on_done",{answer=action}) end
    end
  end)}
 "#,
    );
    r.settle(0., "a");
    r.click("File");
    r.draw(0.3, "a");
    r.node("Old");
    r.settle(1., "a");
    r.clean();
    assert!(r.core.menu_bar_open().is_none());
    r.click("File");
    r.settle(2., "a");
    r.click("New");
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("New")
    );
}

#[test]
fn a_deferred_click_or_timer_cannot_reach_a_new_placement() {
    for timer in [false, true] {
        for replacement in ["same", "other", "remount"] {
            let mut r = Rig::new(
                r#"
          components={main=flow.component(function()
            local selected=flow.wait(function(reply)
              if stage=="hide" then return row{} end
              return component("demo/"..(stage or "a"),{key="same",fresh=true,on_done=reply(stage or "a")})
            end)
            return emit("on_done",{selected=selected})
          end),
          a=function(env)
            if timer and not armed then
              armed=true
              assert(env.after("due",500,{kind="finished"}))
            end
            return button{label="Keep",on_click={kind="finished"}}
          end,
          b=function() return button{label="Delete",on_click={kind="finished"}} end}
          function on_event(ev)
            if ev.kind=="finished" then return emit("on_done",{}) end
          end
        "#,
            );
            r.lua.globals().set("timer", timer).unwrap();
            r.settle(0., "a");
            let batch = if timer {
                r.draw_before_routing(1., "a")
            } else {
                let at = r.node("Keep").1;
                testing::click(&mut r.core, at)
            };
            assert!(!batch.is_empty());
            if replacement == "remount" {
                r.lua.globals().set("stage", "hide").unwrap();
                r.settle(1.5, "hide");
            }
            let stage = if replacement == "other" { "b" } else { "a" };
            r.lua.globals().set("stage", stage).unwrap();
            r.settle(2., stage);
            r.route(batch);
            assert_eq!(
                r.host.len(),
                usize::from(replacement == "same"),
                "timer={timer}, replacement={replacement}"
            );
            if replacement != "same" {
                r.click(if stage == "a" { "Keep" } else { "Delete" });
            }
            r.clean();
            assert_eq!(r.host.len(), 1);
        }
    }
}

#[test]
fn an_undrained_layout_belongs_to_its_original_component() {
    for replace in [false, true] {
        let mut r = Rig::new(
            r#"
        components={main=flow.component(function()
          local answer=flow.wait(function(reply)
            return component("demo/"..(stage or "a"),{key="same",fresh=true,on_done=reply(stage or "a")})
          end)
          return emit("on_done",{answer=answer})
        end),
        a=function() return row{key="test",width=100,height=40,on_layout=ready and {kind="old"} or nil} end,
        b=function() return row{key="test",width=100,height=40,on_layout={kind="new"}} end}
        function on_event(ev)
          if ev.kind=="old" then return emit("on_done",{}) end
          if ev.kind=="new" then measured=true end
        end
    "#,
        );
        r.settle(0., "a");
        r.lua.globals().set("ready", true).unwrap();
        r.build(1., "a2");
        if replace {
            r.lua.globals().set("stage", "b").unwrap();
        }
        r.settle(2., "b");
        r.clean();
        assert_eq!(r.host.len(), usize::from(!replace));
        assert_eq!(r.lua.globals().get::<bool>("measured").unwrap(), replace);
    }
}

#[test]
fn cached_blur_and_hover_leave_cannot_answer_for_a_replacement() {
    for listener in [true, false] {
        let mut r = Rig::new(
            r#"
            components={main=flow.component(function()
              flow.wait(function(reply)
                return column{button{label="Else",on_click={kind="ignore"}},
                  component("demo/"..(stage or "a"),{key="same",fresh=true,on_done=reply("done")})}
              end)
              return emit("on_done",{})
            end),
            a=function() return row{key="pick",role="button",width=100,height=40,label="Keep",
              on_click={},on_focus={kind="old"},on_hover={kind="old"}} end,
            b=function()
              local new=listener and {kind="new"} or nil
              return row{key="pick",role="button",width=100,height=40,label="Delete",
                on_click={},on_focus=new,on_hover=new}
            end}
            function on_event(ev)
              if ev.hover and ev.hover.phase=="leave" then left=ev.kind end
              if ev.focus and ev.focus.phase=="out" then blurred=ev.kind end
              if left=="old" or blurred=="old" then return emit("on_done",{}) end
            end
        "#,
        );
        r.lua.globals().set("listener", listener).unwrap();
        r.settle(0., "a");
        r.click("Keep");
        r.settle(1., "a");
        assert_eq!(r.core.focus(), Some(r.node("Keep").0));
        r.lua.globals().set("stage", "b").unwrap();
        r.settle(2., "b");
        r.click("Else");
        r.clean();
        assert!(r.host.is_empty());
        for field in ["left", "blurred"] {
            assert_eq!(
                r.lua
                    .globals()
                    .get::<Option<String>>(field)
                    .unwrap()
                    .as_deref(),
                listener.then_some("new"),
                "{field}"
            );
        }
    }
}

#[test]
fn removing_one_control_keeps_its_exit_events_in_the_live_component() {
    use kui_core::{InputEvent, MouseButton};
    let mut r = Rig::new(
        r#"
      components={main=function(env,p)
        if p.stage=="b" then return row{key="other"} end
        return row{key="button",width=100,height=40,role="button",label="Press",on_click={},
                   on_hover={},on_focus={},on_button={},buttons="middle"}
      end}
      function on_event(ev,at)
        assert(at.component=="demo/main", tostring(at.component))
        if ev.button then btn=ev.button.phase end
        if ev.hover then hov=ev.hover.phase end
        if ev.focus then foc=ev.focus.phase end
      end
    "#,
    );
    r.settle(0., "a");
    r.click("Press");
    let button = MouseButton::Middle;
    let b = r
        .core
        .handle_input(InputEvent::MouseDown { button, clicks: 1 });
    r.route(b);
    r.settle(1., "b");
    // F105 drops a capture when its control disappears.
    assert_eq!(r.core.interaction.button_owner(button), None);
    let b = r.core.handle_input(InputEvent::MouseUp { button });
    r.route(b);
    r.clean();
    assert_eq!(
        ["btn", "hov", "foc"].map(|field| r.lua.globals().get::<String>(field).unwrap()),
        ["press", "leave", "out"]
    );
}

#[test]
fn replacement_lists_and_queries_receive_their_own_first_report() {
    for query in ["range", "when", "lazy"] {
        for queued in [false, true] {
            let mut r = Rig::new(
                r#"
      seen=""
      local function child(name)
        return function()
          if query=="lazy" then
            return row{width=100,height=40,lazy{key="same",needs={w=10},on_query={kind=name},render=function() return row{} end}}
          elseif query=="when" then
            return row{key="same",width=100,height=40,on_query={kind=name},when={{width={below=400},gap=4}}}
          end
          return row{key="list",width=100,height=40,on_range={kind=name},row{index=0,width=50,height=20}}
        end
      end
      components={main=flow.component(function()
        local answer=flow.wait(function(reply)
          return component("demo/"..(stage or "a"),{key="same",fresh=true,on_done=reply("ok")})
        end,1500)
        return emit("on_done",{answer=answer})
      end),a=child("a"),b=child("b")}
      function on_event(ev)
        seen=seen..ev.kind
        if ev.kind=="b" then return emit("on_done",{}) end
      end
    "#,
            );
            r.lua.globals().set("query", query).unwrap();
            if queued {
                r.draw(0., "a");
                r.draw(0.01, "a");
                r.build(0.2, "a");
            } else {
                r.settle(0., "a");
            }
            r.lua.globals().set("stage", "b").unwrap();
            r.settle(1., "b");
            r.clean();
            assert_eq!(
                r.lua.globals().get::<String>("seen").unwrap(),
                if queued { "b" } else { "ab" },
                "{query}, queued={queued}"
            );
            assert_eq!(r.host.len(), 1);
            assert_eq!(
                r.host[0].payload.get("done").unwrap().get_str("answer"),
                Some("ok")
            );
        }
    }
}

#[test]
fn a_replacement_cannot_replay_the_previous_components_memo() {
    for launcher in [false, true] {
        let src = r#"
          local launcher = LAUNCHER
          builds=0
          local function child(label)
            local function view(_,start)
              return memo("buttons",{},function()
                builds=builds+1
                return button{label=label,on_click=start or {kind=label}}
              end)
            end
            if launcher then
              return flow.component(function() return emit("on_done",{label=label}) end,view)
            end
            return function() return view() end
          end
          components={main=flow.component(function()
            local answer,ev=flow.wait(function(reply)
              return component("demo/"..(stage or "a"),{key="same",on_done=reply(stage or "a")})
            end)
            return emit("on_done",{answer=answer,label=ev.done.label})
          end),a=child("Keep"),b=child("Delete")}
          function on_event(ev)
            return emit("on_done",{label=ev.kind})
          end
        "#
        .replace("LAUNCHER", &launcher.to_string());
        let mut r = Rig::new(&src);
        r.fresh = true;
        r.settle(0., "a");
        r.node("Keep");
        r.lua.globals().set("stage", "b").unwrap();
        r.settle(1., "b");
        r.click("Delete");
        r.clean();
        assert_eq!(r.lua.globals().get::<i64>("builds").unwrap(), 2);
        assert_eq!(r.host.len(), 1);
        let done = r.host[0].payload.get("done").unwrap();
        assert_eq!(done.get_str("answer"), Some("b"));
        assert_eq!(done.get_str("label"), Some("Delete"));
    }
}

#[test]
fn a_shared_child_starts_its_own_timer_after_parent_replacement() {
    let mut r = Rig::new(
        r#"
  components={main=flow.component(function()
    local answer=flow.wait(function(reply)
      return component("demo/"..(stage or "a"),{key="same",on_done=reply(stage or "a")})
    end)
    return emit("on_done",{answer=answer})
  end),
  a=function() return component("demo/c",{key="same",on_done={kind="a"}}) end,
  b=function() return component("demo/c",{key="same",on_done={kind="b"}}) end,
  c=flow.component(function()
    flow.sleep(500)
    return emit("on_done", {t=1})
  end)}
  function on_event(ev) if ev.kind=="a" or ev.kind=="b" then return emit("on_done",{}) end end
 "#,
    );
    r.settle(0., "a");
    r.settle(0.21, "a");
    r.lua.globals().set("stage", "b").unwrap();
    r.settle(0.42, "b");
    r.draw(0.85, "b");
    r.clean();
    assert!(r.host.is_empty(), "{:?}", r.host);
    r.settle(1.35, "b");
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("b")
    );
}

#[test]
fn settled_layout_reports_through_the_final_draws_reply() {
    for report in ["lazy", "when", "layout", "range", "focus", "hover"] {
        for memo in [false, true] {
            for table in [false, true] {
                let mut r = Rig::new(
                    r#"
                  components={main=flow.component(function()
                    local answer=flow.wait(function(reply)
                      if report=="hover" and not ready then return row{} end
                      local function build()
                        local msg=reply(structured and {v="ok"} or "ok")
                        local branch=lazy{key="same",needs={w=10},on_query=report=="lazy" and msg or nil,
                          render=function() return row{} end}
                        if report=="lazy" then return branch end
                        local target=row{key="target",width=100,height=40,
                          label="Target",role="button",on_click={},key_focus=report=="focus",
                          on_focus=report=="focus" and msg or nil,on_hover=report=="hover" and msg or nil,
                          on_query=report=="when" and msg or nil,when={{width={below=400},gap=4}},
                          on_range=report=="range" and msg or nil,on_layout=report=="layout" and msg or nil,
                          row{index=0,width=50,height=20}}
                        return column{width=100,height=40,target,branch}
                      end
                      return row{width=100,height=40,usememo and memo("question",{},build) or build()}
                    end,1500)
                    return emit("on_done",{answer=type(answer)=="table" and answer.v or answer})
                  end)}
                "#,
                );
                r.lua.globals().set("report", report).unwrap();
                r.lua.globals().set("usememo", memo).unwrap();
                r.lua.globals().set("structured", table).unwrap();
                r.draw(0., "a");
                r.draw(0.01, "a");
                if report == "hover" {
                    // Move after the question is armed. An earlier
                    // cursor position cannot answer a new question.
                    r.draw(0.1, "a");
                    r.lua.globals().set("ready", true).unwrap();
                    let moved = testing::hover(&mut r.core, Vec2::new(20., 20.));
                    r.route(moved);
                }
                let batch = r.bounded_draw(0.2, "a");
                assert_eq!(batch.len(), 1, "{report} memo={memo} table={table}");
                r.route(batch);
                r.clean();
                assert_eq!(r.host.len(), 1, "{report} memo={memo} table={table}");
                assert_eq!(
                    r.host[0].payload.get("done").unwrap().get_str("answer"),
                    Some("ok")
                );
                r.settle(2., "a");
                assert_eq!(r.host.len(), 1);
            }
        }
    }
}

#[test]
fn a_provisional_control_cannot_answer_on_exit_during_a_layout_retry() {
    for hover in [true, false] {
        let mut r = Rig::new(
            r#"
 components={main=flow.component(function()
   local answer,ev=flow.wait(function(reply)
     if not visible then return column{} end
     local old=reply("old")
     local new=reply("new")
     local first=row{key="target",width=100,height=40,label="A",role="button",on_click={},key_focus=not hover,on_focus=not hover and old or nil,on_hover=hover and old or nil}
     local second=lazy{key="same",query={width={below=150}},render=function()
      return row{key="real",width=100,height=40,label="B",role="button",on_click={},key_focus=not hover,on_focus=not hover and new or nil,on_hover=hover and new or nil}
     end}
     return column{width=100,height=100,hover and second or first,hover and first or second}
   end,1500)
   return emit("on_done",{answer=answer,phase=(ev.hover or ev.focus).phase})
 end)}
 "#,
        );
        r.lua.globals().set("hover", hover).unwrap();
        r.draw(0., "a");
        r.draw(0.01, "a");
        r.draw(0.15, "a");
        r.lua.globals().set("visible", true).unwrap();
        let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
        r.route(b);
        let batch = r.bounded_draw(0.2, "b");

        assert_eq!(batch.len(), 1, "hover={hover}");
        r.route(batch);
        r.clean();
        assert_eq!(r.host.len(), 1);
        let done = r.host[0].payload.get("done").unwrap();
        assert_eq!(done.get_str("answer"), Some("new"));
        assert_eq!(
            done.get_str("phase"),
            Some(if hover { "enter" } else { "in" })
        );
    }
}

#[test]
fn a_fresh_hover_leave_after_redraw_uses_the_current_reply() {
    for structured in [false, true] {
        let mut r = Rig::new(
            r#"
components={main=flow.component(function()
 local answer,ev=flow.wait(function(reply)
  local msg=reply(structured and {v="ok"} or "ok")
  return row{key="button",width=100,height=40,role="button",label="Hover",on_click={},on_hover=msg}
 end)
 return emit("on_done",{answer=answer,phase=ev.hover.phase})
end)}
"#,
        );
        r.lua.globals().set("structured", structured).unwrap();
        r.draw(0., "a");
        let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
        r.route(b);
        r.settle(0.2, "a");
        assert!(r.host.is_empty());
        r.settle(0.7, "b");
        let b = testing::hover(&mut r.core, Vec2::new(300., 300.));
        r.route(b);
        r.clean();
        assert_eq!(r.host.len(), 1, "structured={structured}");
    }
}
#[test]
fn a_fresh_blur_after_redraw_uses_the_current_reply() {
    for retry in [false, true] {
        for structured in [false, true] {
            use kui_core::{KeyCode, KeyPress};
            let mut r = Rig::new(
                r#"
    components={main=flow.component(function()
      local answer=flow.wait(function(reply)
        return column {show and lazy{key="retry",needs={w=10},render=function() return row{} end} or row{},button{label="First",on_click={kind="a"}},
          row {key="second",role="button",label="Second",width=80,height=40,on_click={kind="b"},on_focus=reply(structured and {v="focus"} or "focus"),text("Second")}}
      end)
      return emit("on_done",{answer=answer})
    end)}
   "#,
            );
            r.lua.globals().set("structured", structured).unwrap();
            r.settle(0., "a");
            let mut tab = KeyPress::new(KeyCode::Tab, Default::default());
            let batch = r.core.press(tab.clone());
            r.route(batch);
            assert_eq!(r.core.focus(), Some(r.node("First").0));
            tab.repeat = true;
            let batch = r.core.press(tab);
            r.route(batch);
            let second = r.node("Second").0;
            assert_eq!(r.core.focus(), Some(second));
            r.clean();
            r.settle(0.7, "b");
            assert!(r.host.is_empty());
            r.lua.globals().set("show", retry).unwrap();
            r.core.set_focus(None);
            r.core.set_time(1.7);
            r.core
                .build_settled(Size::new(850., 560.), 1., Some(&mut r.exts), |ui| {
                    Rig::place(ui, "c", true)
                });
            if !retry {
                r.build(1.71, "d");
            }
            assert_eq!(r.node("Second").0, second);
            let batch = r.core.take_pending_events();
            r.route(batch);
            r.clean();
            assert_eq!(r.host.len(), 1, "structured={structured}");
        }
    }
}

#[test]
fn a_temporary_move_under_a_stationary_pointer_is_not_a_leave() {
    for (height, earlier_leave) in [(40, false), (80, false), (40, true)] {
        for queued in [false, true] {
            let mut r = Rig::new(
                r#"
                components={main=flow.component(function()
                  local answer,ev=flow.wait(function(reply)
                    local spacer=row{key="pad",width=100,height=away and 80 or 40}
                    if ready then
                      spacer=lazy{key="same",query={width={below=150}},render=function()
                        return row{key="real",width=100,height=height}
                      end}
                    end
                    return column{width=100,height=100,spacer,
                      row{key="button",width=100,height=40,role="button",label="Hover",
                        on_click={},on_hover=reply({value="ok"})}}
                  end)
                  return emit("on_done",{answer=answer.value,phase=ev.hover.phase})
                end)}
            "#,
            );
            r.lua.globals().set("height", height).unwrap();
            r.draw(0., "a");
            let b = testing::hover(&mut r.core, Vec2::new(20., 60.));
            r.route(b);
            r.settle(0.2, "a");
            let b = testing::hover(&mut r.core, Vec2::new(25., 60.));
            r.route(b);
            assert!(r.host.is_empty());
            if earlier_leave {
                // An undrained completed build moved the button away.
                r.lua.globals().set("away", true).unwrap();
                r.build(0.6, "away");
            }
            r.lua.globals().set("ready", true).unwrap();
            r.core.set_time(0.7);
            r.core
                .build_settled(Size::new(850., 560.), 1., Some(&mut r.exts), |ui| {
                    Rig::place(ui, "b", false)
                });
            if queued {
                r.build(0.71, "c");
            }
            let b = r.core.take_pending_events();
            assert_eq!(
                b.len(),
                if earlier_leave {
                    2
                } else {
                    usize::from(height != 40)
                }
            );
            r.route(b);
            r.clean();
            assert_eq!(r.host.len(), usize::from(earlier_leave || height != 40));
            if earlier_leave || height != 40 {
                let done = r.host[0].payload.get("done").unwrap();
                assert_eq!(done.get_str("phase"), Some("leave"));
                assert_eq!(done.get_str("answer"), Some("ok"));
            }
        }
    }
}

#[test]
fn a_removed_control_can_answer_only_through_its_own_final_exit() {
    use kui_core::{KeyCode, KeyPress};
    for hover in [false, true] {
        for queued in [false, true] {
            let mut r = Rig::new(
                r#"
              components={main=flow.component(function()
                local answer,ev=flow.wait(function(reply)
                  if gone then return row{key="other"} end
                  local msg=reply({v=back and "new" or "old"})
                  return column{
                    row{key="button",width=100,height=40,role="button",label="Target",
                      on_click=msg,on_hover=hover and msg or nil,on_focus=not hover and msg or nil}}
                end)
                return emit("on_done",{answer=answer.v,phase=(ev.hover or ev.focus).phase})
              end)}
            "#,
            );
            r.lua.globals().set("hover", hover).unwrap();
            r.draw(0., "a");
            if hover {
                let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
                r.route(b);
            }
            r.settle(0.2, "a");
            let b = if hover {
                testing::hover(&mut r.core, Vec2::new(25., 20.))
            } else {
                let mut tab = KeyPress::new(KeyCode::Tab, Default::default());
                tab.repeat = true;
                r.core.press(tab)
            };
            r.route(b);
            assert!(r.host.is_empty());
            r.lua.globals().set("gone", true).unwrap();
            r.build(0.7, "b");
            if queued {
                r.build(0.8, "c");
                r.lua.globals().set("gone", false).unwrap();
                r.lua.globals().set("back", true).unwrap();
                r.build(0.9, "d");
            }
            let b = r.core.take_pending_events();
            r.route(b);
            r.clean();
            assert_eq!(r.host.len(), 1, "hover={hover} queued={queued}");
            let done = r.host[0].payload.get("done").unwrap();
            assert_eq!(
                done.get_str("phase"),
                Some(if hover { "leave" } else { "out" })
            );
            assert_eq!(done.get_str("answer"), Some("old"));
        }
    }
}

#[test]
fn a_completed_build_keeps_the_handler_that_requested_each_report() {
    for lazy_sibling in [false, true] {
        for changed in [true, false] {
            for ordinary in [true, false] {
                let mut r = Rig::new(
                    r#"
                components={main=flow.component(function()
                  local answer,ev=flow.wait(function(reply)
                    local old=ordinary and {kind="old"} or reply({value="old"})
                    local target=row{key="same",width=ready and w or 100,height=40,
                      on_layout=ready and reply({value="new"}) or old}
                    if not lazy_sibling then return target end
                    return column{lazy{key="spacer",needs={w=10},render=function() return row{} end}, target}
                  end)
                  return emit("on_done",{answer=answer.value,w=ev.layout.w})
                end)}
                function on_event(ev) if ev.kind=="old" then heard=ev.layout.w end end
            "#,
                );
                r.lua.globals().set("ordinary", ordinary).unwrap();
                r.lua.globals().set("lazy_sibling", lazy_sibling).unwrap();
                r.draw(0., "a");
                r.draw(0.01, "a");
                r.build(0.2, "a");
                r.lua.globals().set("ready", true).unwrap();
                r.lua
                    .globals()
                    .set("w", if changed { 150 } else { 100 })
                    .unwrap();
                r.build(0.3, "b");
                let batch = r.core.take_pending_events();
                r.route(batch);
                r.clean();
                if ordinary {
                    assert_eq!(r.lua.globals().get::<f64>("heard").unwrap(), 100.);
                    if !changed {
                        assert!(r.host.is_empty());
                        continue;
                    }
                }
                assert_eq!(r.host.len(), 1);
                let done = r.host[0].payload.get("done").unwrap();
                assert_eq!(
                    done.get_str("answer"),
                    Some(if ordinary { "new" } else { "old" })
                );
                assert_eq!(
                    done.get("w"),
                    Some(&Value::Float(if ordinary { 150. } else { 100. }))
                );
            }
        }
    }
}

#[test]
fn a_retry_compares_layout_to_the_last_settled_position() {
    for height in [40, 60] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer,ev=flow.wait(function(reply)
              local spacer=row{key="pad",width=100,height=40}
              if ready then
                spacer=lazy{key="same",query={width={below=150}},render=function()
                  return row{key="real",width=100,height=height}
                end}
              end
              return column{width=100,height=100,spacer,
                row{key="button",width=100,height=40,on_layout=ready and reply(true) or {}}}
            end)
            return emit("on_done",{y=ev.layout.y})
          end)}
        "#,
        );
        r.settle(0.2, "a");
        r.lua.globals().set("ready", true).unwrap();
        r.lua.globals().set("height", height).unwrap();
        let batch = r.bounded_draw(0.7, "b");
        assert_eq!(batch.len(), usize::from(height != 40));
        r.route(batch);
        r.clean();
        assert_eq!(r.host.len(), usize::from(height != 40));
        if height != 40 {
            assert_eq!(
                r.host[0].payload.get("done").unwrap().get("y"),
                Some(&Value::Float(60.))
            );
        }
    }
}

#[test]
fn a_failed_wait_releases_answers_kept_for_control_exits() {
    let mut r = Rig::new(
        r#"
      weak=setmetatable({}, {__mode="v"})
      components={main=flow.component(function()
        local marker={}
        weak[1]=marker
        flow.wait(function(reply,edit_msg)
          return edit{label="Language",width=180,height=30,on_change=edit_msg,on_hover=reply(marker)}
        end,nil,function() error("bad edit") end)
      end)}
    "#,
    );
    r.draw(0., "a");
    let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
    r.route(b);
    r.settle(0.2, "a");
    let key = r.node("Language").0;
    assert_eq!(r.core.interaction.hovered(), Some(key));
    r.core.set_focus(Some(key));
    let b = r.core.handle_input(kui_core::InputEvent::Text("a".into()));
    r.route(b);
    assert!(r.errors.lock().unwrap().join("").contains("bad edit"));
    r.lua.gc_collect().unwrap();
    r.lua.gc_collect().unwrap();
    assert!(r.lua.load("return weak[1]==nil").eval::<bool>().unwrap());
}

#[test]
fn a_retry_that_restores_the_same_visible_range_does_not_answer_twice() {
    for index in [0, 1] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local _,ev=flow.wait(function(reply)
              local function item()
                return row{key="real",index=ready and index or 0,width=100,height=40}
              end
              local child=ready and lazy{key="same",query={width={below=150}},render=item} or item()
              return column{key="target",width=100,height=100,
                on_range=ready and reply(true) or {kind="initial"},child}
            end)
            return emit("on_done",{first=ev.range.first})
          end)}
          function on_event(ev) if ev.kind=="initial" then initial=ev.range.first end end
        "#,
        );
        r.settle(0.2, "a");
        assert_eq!(r.lua.globals().get::<i64>("initial").unwrap(), 0);
        r.lua.globals().set("ready", true).unwrap();
        r.lua.globals().set("index", index).unwrap();
        let batch = r.bounded_draw(0.7, "b");
        r.route(batch);
        r.clean();
        assert_eq!(r.host.len(), usize::from(index != 0));
        if index != 0 {
            assert_eq!(
                r.host[0].payload.get("done").unwrap().get("first"),
                Some(&Value::Int(1))
            );
        }
    }
}

#[test]
fn a_synthetic_key_release_keeps_its_reply_across_an_undrained_build() {
    for queued in [false, true] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer,ev=flow.wait(function(reply)
              return row{key="pick",role="button",width=100,height=40,label="Keep",
                key_up=true,on_key=ready and reply({value="ok"}) or {kind="down"}}
            end)
            return emit("on_done",{answer=answer.value,phase=ev.key.phase})
          end)}
          function on_event(ev) if ev.kind=="down" then ready=true end end
        "#,
        );
        r.settle(0., "a");
        let key = r.node("Keep").0;
        r.core.set_focus(Some(key));
        let batch = r.core.press(kui_core::KeyPress::new(
            kui_core::KeyCode::Enter,
            Default::default(),
        ));
        r.route(batch);
        r.build(0.7, "b");
        r.core.set_focused(false);
        if queued {
            r.build(0.8, "c");
        }
        let batch = r.core.take_pending_events();
        r.route(batch);
        r.clean();
        assert_eq!(r.host.len(), 1, "queued={queued}");
        let done = r.host[0].payload.get("done").unwrap();
        assert_eq!(done.get_str("answer"), Some("ok"));
        assert_eq!(done.get_str("phase"), Some("up"));
    }
}

#[test]
fn a_scroll_during_selection_drag_keeps_its_reply_across_a_redraw() {
    let mut r = Rig::new(
        r#"
components={main=flow.component(function()
 local answer,ev=flow.wait(function(reply)
  return row{width=250,height=48,on_scroll=reply({v="go"}),
           edit {key="lang",width=245,height=40,label="Language",initial="English"}}
 end)
 return emit("on_done",{answer=answer.v})
end)}
"#,
    );
    r.fresh = true;
    r.settle(0., "a");
    let at = r.node("Language").1;
    let b = testing::press(&mut r.core, at);
    r.route(b);
    let b = testing::hover(&mut r.core, Vec2::new(at.x, at.y + 100.));
    r.route(b);
    for now in [0.23, 0.26, 0.29, 0.32] {
        r.build(now, "a");
        let b = r.core.take_pending_events();
        r.route(b);
    }
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("go")
    );
}
#[test]
fn cutting_a_selection_keeps_its_change_reply_across_a_redraw() {
    use kui_core::{EditKey, InputEvent};
    let mut r = Rig::new(
        r#"
components={main=flow.component(function()
 local answer,ev=flow.wait(function(reply)
   return edit{label="Name",value="abc",width=200,on_change=reply({v="done"})}
 end)
 return emit("on_done",{answer=answer.v})
end)}
"#,
    );
    r.settle(0., "a");
    let at = r.node("Name").0;
    r.core.set_focus(Some(at));
    let b = r
        .core
        .handle_input(InputEvent::Key(EditKey::SelectAll, Default::default()));
    r.route(b);
    assert_eq!(r.core.cut_selection().as_deref(), Some("abc"));
    r.build(0.5, "b");
    let b = r.core.take_pending_events();
    r.route(b);
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get_str("answer"),
        Some("done")
    );
}

#[test]
fn a_cached_message_does_not_retain_a_retired_question() {
    for advance in [false, true] {
        let mut r = Rig::new(
            r#"
          weak=setmetatable({}, {__mode="v"})
          local function ask_once()
            local document={name="One"}
            weak[1]=document
            return flow.wait(function(reply)
              cached=cached or reply(true)
              return button{label=document.name,on_click=cached}
            end)
          end
          components={main=flow.component(function()
            local answer=ask_once()
            if advance then flow.sleep(10000) end
            return emit("on_done",{answer=answer})
          end)}
        "#,
        );
        r.lua.globals().set("advance", advance).unwrap();
        r.settle(0., "a");
        r.lua.gc_collect().unwrap();
        r.settle(0.5, "b");
        r.click("One");
        assert_eq!(r.host.len(), usize::from(!advance));
        r.settle(1., if advance { "a" } else { "" });
        r.clean();
        r.lua.gc_collect().unwrap();
        r.lua.gc_collect().unwrap();
        assert!(
            r.lua
                .load("return cached ~= nil and weak[1] == nil")
                .eval::<bool>()
                .unwrap()
        );
    }
}

#[test]
fn the_settled_hover_listener_receives_the_entry_after_resize() {
    for narrow in [true, false] {
        let mut r = Rig::new(
            r#"
          components={main=flow.component(function()
            local answer,ev=flow.wait(function(reply)
              local function make(narrow)
                local msg=listen_narrow==narrow and reply(narrow and "narrow" or "wide") or nil
                return row{key="button",width=w,height=40,role="button",label="Target",on_click={},on_hover=msg}
              end
              return column{width=w,height=100,lazy{key="same",query={width={below=150}},
                render=function() return make(true) end,fallback=function() return make(false) end}}
            end,1500)
            return emit("on_done",{answer=answer,phase=ev.hover.phase})
          end)}
        "#,
        );
        r.lua.globals().set("listen_narrow", narrow).unwrap();
        r.lua.globals().set("w", 100).unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let b = testing::hover(&mut r.core, Vec2::new(160., 20.));
        r.route(b);
        assert!(r.host.is_empty());
        r.lua.globals().set("w", 200).unwrap();
        let batch = r.bounded_draw(0.7, "b");
        r.route(batch);
        r.clean();
        assert_eq!(r.host.len(), usize::from(!narrow));
        if !narrow {
            let done = r.host[0].payload.get("done").unwrap();
            assert_eq!(done.get_str("answer"), Some("wide"));
            assert_eq!(done.get_str("phase"), Some("enter"));
        }
    }
}

#[test]
fn a_disappearing_lazy_control_exits_with_its_last_presented_message() {
    for hover in [true, false] {
        for ordinary in [false, true] {
            let mut r = Rig::new(
                r#"
              components={main=flow.component(function()
                local answer,ev=flow.wait(function(reply)
                  return column{width=w,height=100,lazy{key="same",query={width={below=150}},
                    render=function()
                      local msg=ordinary and w==100 and {kind="ordinary"} or reply({width=w})
                      return row{key="button",width=w,height=40,role="button",label="Target",on_click={},
                        on_hover=hover and msg or nil,on_focus=not hover and msg or nil}
                    end,fallback=function() return row{key="other",width=w,height=40} end}}
                end,1500)
                return emit("on_done",{answer=answer.width,phase=(ev.hover or ev.focus).phase})
              end)}
              function on_event(ev) if ev.kind=="ordinary" then phase=(ev.hover or ev.focus).phase end end
            "#,
            );
            r.lua.globals().set("hover", hover).unwrap();
            r.lua.globals().set("ordinary", ordinary).unwrap();
            r.lua.globals().set("w", 100).unwrap();
            r.draw(0., "a");
            if hover {
                let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
                r.route(b);
            }
            r.settle(0.2, "a");
            r.draw(0.5, "a");
            let b = if hover {
                testing::hover(&mut r.core, Vec2::new(25., 20.))
            } else {
                let mut t = kui_core::KeyPress::new(kui_core::KeyCode::Tab, Default::default());
                t.repeat = true;
                r.core.press(t)
            };
            r.route(b);
            assert!(r.host.is_empty());
            r.lua.globals().set("w", 200).unwrap();
            let b = r.bounded_draw(0.7, "b");
            r.route(b);
            r.clean();
            let phase = if hover { "leave" } else { "out" };
            if ordinary {
                assert!(r.host.is_empty());
                assert_eq!(r.lua.globals().get::<String>("phase").unwrap(), phase);
            } else {
                assert_eq!(r.host.len(), 1);
                let done = r.host[0].payload.get("done").unwrap();
                assert_eq!(done.get_str("phase"), Some(phase));
                assert_eq!(done.get("answer"), Some(&Value::Int(100)));
            }
        }
    }
}

#[test]
fn a_retired_flow_hover_leave_does_not_reach_a_plain_replacement() {
    for reset in [false, true] {
        let mut r = Rig::new(
            r#"
 components={main=flow.component(function()
   local answer,ev=flow.wait(function(reply)
    return row{key="btn",width=100,height=40,role="button",label="Target",on_click=reply("click"),on_hover=reply("hover")}
   end,2000)
   return emit("on_done",{answer=answer})
 end)}
 function on_event(ev) if ev["$flow"] then error("private flow message leaked to ordinary script "..ev.event) end end
 function plain() return row{} end
 "#,
        );
        r.draw(0., "a");
        r.draw(0.01, "a");
        let b = testing::hover(&mut r.core, Vec2::new(20., 20.));
        r.route(b);
        r.draw(0.2, "a");
        r.draw(0.3, "a");
        r.clean();
        assert!(r.host.is_empty());
        r.lua.load("components.main=plain").exec().unwrap();
        if reset {
            kui_lua::reset_flows(&r.lua).unwrap();
        }
        r.core.invalidate_views();
        r.build(0.5, "b");
        let b = r.core.take_pending_events();
        assert!(
            b.iter()
                .any(|ev| ev.event.name() == "hover" && ev.payload.get("$flow").is_some())
        );
        r.route(b);
        r.clean();
    }
}

#[test]
fn a_retired_flow_layout_does_not_reach_a_plain_replacement() {
    let mut r = Rig::new(
        r#"
 components={main=flow.component(function()
   flow.wait(function(reply)
    return row{key="report",width=100,height=40,on_layout=reply("layout")}
   end)
 end)}
 function on_event(ev) if ev["$flow"] then error("retired layout reply") end end
 function plain() return row{} end
 "#,
    );
    r.draw(0., "a");
    r.draw(0.01, "a");
    r.build(0.2, "a");
    r.lua.load("components.main=plain").exec().unwrap();
    r.core.invalidate_views();
    r.build(0.5, "b");
    let b = r.core.take_pending_events();
    assert!(
        b.iter()
            .any(|ev| ev.event.name() == "layout" && ev.payload.get("$flow").is_some()),
        "{b:?}"
    );
    r.route(b);
    r.clean();
}

#[test]
fn a_temporarily_hidden_launcher_regains_focus_after_replacement_dialogs() {
    for twice in [false, true] {
        let mut r = Rig::new(
            r#"
        components = {main=flow.component(function()
          local function prompt(reply)
            return column {modal=reply("cancel"),button{label="Next",on_click=reply("next")}}
          end
          flow.wait(prompt)
          if twice then flow.wait(prompt) end
        end,function(_,start)
          if not start then return text("Busy") end
          return button{key="start",label="Start",on_click=start}
        end)}
"#,
        );
        r.lua.globals().set("twice", twice).unwrap();
        r.settle(0., "a");
        let start = r.node("Start").0;
        r.click("Start");
        r.settle(1., "a");
        r.click("Next");
        r.settle(2., "a");
        if twice {
            r.click("Next");
            r.settle(3., "a");
        }
        r.clean();
        assert_eq!(r.node("Start").0, start);
        assert_eq!(r.core.focus(), Some(start), "twice={twice}");
    }
}

#[test]
fn a_control_missing_only_during_layout_retry_keeps_focus_without_replying() {
    for repeated in [false, true] {
        let mut r = Rig::new(
            r#"
 components={main=flow.component(function()
    local answer,ev=flow.wait(function(reply)
      local function draw(wide)
        if wide ~= (w > 150) then return row {key="other",width=w,height=40} end
        return row{key="button",width=100,height=40,role="button",label="Target",on_click={},on_focus=(wide or repeated) and reply("pressed") or {kind="initial"}}
      end
      return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
    end,5000)
    return emit("on_done",{answer=answer,phase=ev.focus.phase})
 end)}
 "#,
        );
        r.lua.globals().set("repeated", repeated).unwrap();
        r.lua.globals().set("w", 100).unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let key = r.node("Target").0;
        let mut tab = kui_core::KeyPress::new(kui_core::KeyCode::Tab, Default::default());
        tab.repeat = repeated;
        let b = r.core.press(tab);
        r.route(b);
        assert!(r.host.is_empty());
        assert_eq!(r.core.focus(), Some(key));
        r.clean();
        r.lua.globals().set("w", 200).unwrap();
        let b = r.bounded_draw(0.7, "b");
        r.route(b);
        r.clean();
        assert_eq!(r.node("Target").0, key);
        assert!(r.host.is_empty(), "{:?}", r.host);
        assert_eq!(r.core.focus(), Some(key));
    }
}

#[test]
fn provisional_focus_does_not_steal_a_modal_return_target() {
    let mut r = Rig::new(
        r#"
 components={main=flow.component(function()
    flow.wait(function(reply)
      return column{modal=reply("cancel"),button{label="Next",on_click=reply("next")}}
    end)
 end, function(_,start)
   local function draw(wide)
     if wide ~= (w > 150) then return row{key="other",key_focus=true,role="button",focusable=true,on_click={},width=w,height=40} end
     return row{}
   end
   return column{width=w,height=100,button{key="start",label="Start",on_click=start},lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
 end)}
 "#,
    );
    r.lua.globals().set("w", 100).unwrap();
    r.settle(0.2, "a");
    r.draw(0.5, "a");
    let key = r.node("Start").0;
    r.click("Start");
    assert_eq!(r.core.focus(), Some(key));
    r.clean();
    r.lua.globals().set("w", 200).unwrap();
    let b = r.bounded_draw(0.7, "b");
    r.route(b);
    r.clean();
    assert_eq!(r.core.focus(), Some(r.node("Next").0));
    r.click("Next");
    r.settle(1., "a");
    assert_eq!(r.node("Start").0, key);
    assert_eq!(r.core.focus(), Some(key));
}

#[test]
fn a_temporary_lazy_branch_cannot_take_focus_or_release_a_held_key() {
    for keyfocus in [false, true] {
        let mut r = Rig::new(
            r#"
 components={main=flow.component(function()
    local answer,ev=flow.wait(function(reply)
      local function draw(wide)
        if wide ~= (w > 150) then return row {key="other",key_focus=kf,on_key={},width=w,height=40} end
        return row{key="button",width=100,height=40,role="button",label="Target",on_click={},key_up=true,on_key={kind="press"},on_focus=wide and reply("pressed") or {kind="initial"}}
      end
      return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
    end,5000)
    return emit("on_done",{answer=answer,phase=ev.focus.phase})
 end)}
 "#,
        );
        r.lua.globals().set("kf", keyfocus).unwrap();
        r.lua.globals().set("w", 100).unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let key = r.node("Target").0;
        r.core.set_focus(Some(key));
        let k = kui_core::KeyPress::new(kui_core::KeyCode::Enter, Default::default());
        let b = r.core.press(k.clone());
        r.route(b);
        assert!(r.host.is_empty());
        assert_eq!(r.core.focus(), Some(key));
        assert!(r.core.holds_key(&k));
        r.clean();
        r.lua.globals().set("w", 200).unwrap();
        let b = r.bounded_draw(0.7, "b");

        r.route(b);
        assert!(r.host.is_empty());
        assert_eq!(r.core.focus(), Some(key));
        assert!(r.core.holds_key(&k));
        let b = r.core.release(k);
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].key, key);
        assert_eq!(b[0].data().and_then(|d| d.get_str("phase")), Some("up"));
        r.route(b);
        r.clean();
        assert_eq!(r.node("Target").0, key);
    }
}

#[test]
fn a_placement_omitted_only_during_a_retry_keeps_its_wait_and_deadline() {
    for other in [None, Some("other"), Some("same")] {
        let mut r = Rig::new(
            r#"
 starts=0
 closed=0
 components={main=function()
   local function draw(wide)
     if wide ~= (w > 150) then
       if other then return component("demo/tmp",{key=other}) end
       return row{key="other",width=w,height=40}
     end
     return component("demo/inner",{key="same"})
   end
   return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
 end, tmp=function() return text("tmp") end, inner = flow.component(function()
    starts=starts+1
    local g <close> = setmetatable({}, {__close=function() closed=closed+1 end})
    flow.wait(function(reply)
      return button{label="Next",on_click=reply("next")}
    end, 5000)
    timed=true
 end)}
 "#,
        );
        r.lua.globals().set("other", other).unwrap();
        r.lua.globals().set("w", 100).unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let key = r.node("Next").0;
        r.clean();
        r.lua.globals().set("w", 200).unwrap();
        let b = r.bounded_draw(0.7, "b");
        r.route(b);
        r.clean();
        r.settle(1., "b");
        if other == Some("same") {
            // Replacement retires before draw, even on a provisional pass.
            assert_eq!(r.lua.globals().get::<i64>("closed").unwrap(), 1);
            assert_eq!(r.lua.globals().get::<i64>("starts").unwrap(), 2);
            r.settle(5.6, "b");
            assert!(!r.lua.globals().get::<bool>("timed").unwrap());
            r.settle(6.5, "b");
            assert!(r.lua.globals().get::<bool>("timed").unwrap());
            r.clean();
            continue;
        }
        assert_eq!(r.lua.globals().get::<i64>("closed").unwrap(), 0);
        assert_eq!(r.lua.globals().get::<i64>("starts").unwrap(), 1);
        let new = r.node("Next").0;
        r.settle(5.6, "b");
        let timed = r.lua.globals().get::<bool>("timed").unwrap();
        assert_eq!(new, key);
        assert!(timed);
    }
}
#[test]
fn temporarily_omitting_a_listener_does_not_repeat_a_query_or_layout() {
    for layout in [false, true] {
        for stable in [false, true] {
            let mut r = Rig::new(
                r#"
 components={main=flow.component(function()
    local answer,ev=flow.wait(function(reply)
      local function draw(wide)
        local msg=wide == (w > 150) and (wide and not stable and reply("new") or {kind="initial"}) or nil
        return row{key="button",width=100,height=40,role="button",label="Target",on_click={},when={{width={below=400},gap=4}},on_query=not layout and msg or nil,track_layout=layout,on_layout=layout and msg or nil}
      end
      return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
    end,5000)
    return emit("on_done",{answer=answer})
 end)}
 "#,
            );
            r.lua.globals().set("stable", stable).unwrap();
            r.lua.globals().set("layout", layout).unwrap();
            r.lua.globals().set("w", 100).unwrap();
            r.settle(0.2, "a");
            r.draw(0.5, "a");
            let key = r.node("Target").0;
            r.lua.globals().set("w", 200).unwrap();
            let b = r.bounded_draw(0.7, "b");
            assert!(b.is_empty(), "{b:?}");
            r.route(b);
            r.clean();
            assert_eq!(key, r.node("Target").0);
            assert!(r.host.is_empty(), "{:?}", r.host);
        }
    }
}

#[test]
fn a_delegated_timer_keeps_its_trigger_through_a_lazy_retry() {
    for crossing in [false, true] {
        let mut r = Rig::new(
            r#"
 components={main=flow.component(function()
     flow.sleep(500)
     return emit("on_done",{answer="ok"})
 end,function(_,start)
    return row {button{label="Go", on_click=start},component("demo/picker",{fresh=true,on_done=start})}
 end),
 picker=function(env)
   return column{width=(open or not crossing) and 200 or 100,height=100,
    row{role="button",label="Pick",width=100,height=40,on_click={kind="open"},text("Pick")},
    lazy{key="same",query={width={below=150}},render=function() return row{} end,
      fallback=function() if not open then return row{} end return component("demo/timer",{on_done={kind="forward"}}) end}}
 end,
 timer=function(env)
    if not armed then assert(env.after("delay",700,{kind="selected"})) armed=true end
    return row{}
 end}
 function on_event(ev,at)
   if ev.kind=="open" then open=true end
   if ev.kind=="selected" or ev.kind=="forward" then return emit("on_done",{}) end
 end
 "#,
        );
        r.lua.globals().set("crossing", crossing).unwrap();
        r.settle(0., "a");
        r.click("Go");
        r.settle(1., "a");
        let at = r.node("Pick").1;
        let press = testing::press(&mut r.core, at);
        r.route(press);
        r.settle(1.7, "a");
        assert_eq!(r.host.len(), 1);
        let release = testing::release(&mut r.core);
        r.route(release);
        let b = r.bounded_draw(2., "b");
        r.route(b);
        assert!(r.lua.globals().get::<bool>("armed").unwrap());
        for t in [2.2, 3.2, 4., 5.] {
            r.settle(t, "b");
        }
        r.clean();
        assert_eq!(r.host.len(), 1);
    }
}

#[test]
fn a_child_remounted_during_resize_rejects_clicks_presses_and_timers_from_its_old_mount() {
    for source in ["click", "press", "timer"] {
        let mut r = Rig::new(
            r#"
 w=100
 unmounted=0
 components={main=flow.component(function()
   local answer=flow.wait(function(reply)
    local function draw(wide)
     if wide ~= (w > 150) then return component("demo/tmp",{key="same"}) end
     return component("demo/inner",{key="same",fresh=true,on_done=reply(w==100 and "Keep" or "Delete")})
    end
    return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
   end)
   return emit("on_done",{answer=answer})
 end),
 tmp=function() return text("temp") end,
 inner=function(env)
   if timer and not armed then assert(env.after("x",1200,{kind="choose"})) armed=true end
   return button{key="fixed",label=w==100 and "Keep" or "Delete",on_click={kind="choose"}} end}
 function on_unmount() unmounted=unmounted+1 end
 function on_event(ev)
  if ev.kind=="choose" then return emit("on_done",{}) end
 end
 "#,
        );
        r.lua.globals().set("timer", source == "timer").unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let at = r.node("Keep").1;
        let batch = match source {
            "press" => {
                let press = testing::press(&mut r.core, at);
                r.route(press);
                Vec::new()
            }
            "timer" => {
                assert!(r.lua.globals().get::<bool>("armed").unwrap());
                Vec::new()
            }
            _ => testing::click(&mut r.core, at),
        };
        r.lua.globals().set("w", 200).unwrap();
        let b = r.bounded_draw(0.7, "b");
        r.route(b);
        r.node("Delete");
        r.clean();
        assert_eq!(r.lua.globals().get::<i64>("unmounted").unwrap(), 2);
        match source {
            "press" => {
                let b = testing::release(&mut r.core);
                r.route(b);
            }
            "timer" => r.settle(2.0, "b"),
            _ => r.route(batch),
        }
        r.clean();
        assert!(r.host.is_empty(), "{source} {:?}", r.host);
        r.click("Delete");
        assert_eq!(r.host.len(), 1);
        r.clean();
    }
}

#[test]
fn requesting_paste_in_a_view_keeps_the_focused_editors_mount() {
    let mut r = Rig::new(
        r#"
 components={main=function(env,p)
 if paste then env.request_paste() end
 return edit{key="foo",label="Name",initial="abc",width=150,height=40}
 end}
 "#,
    );
    r.fresh = true;
    r.settle(0., "a");
    r.click("Name");
    let k = r.node("Name").0;
    assert_eq!(r.core.focus(), Some(k));
    r.lua.globals().set("paste", true).unwrap();
    r.draw(1., "b");
    assert!(r.core.awaiting_paste());
    let b = r.core.handle_input(kui_core::InputEvent::Paste {
        text: "PASTE".into(),
        marks: Default::default(),
    });
    r.route(b);
    r.clean();

    assert!(r.core.edit.text(k).unwrap().contains("PASTE"));
}

#[test]
fn a_paste_delegated_from_a_held_press_cannot_restart_a_flow() {
    let mut r = Rig::new(
        r#"
    components={main=flow.component(function()
      flow.sleep(500)
      return emit("on_done",{answer="ok"})
    end, function(_,start)
      return row {button{label="Go", on_click=start},
        component("demo/picker",{key="file",fresh=true,on_done=start})}
    end),
    picker=function(env)
      if open then env.request_paste() open=nil end
      return row{role="button",label="Pick",width=100,height=40,key_focus=true,
        on_click={kind="open"},on_key={kind="selected"},text("Pick")}
    end}
    function on_event(ev,at)
      if ev.kind=="open" then open=true end
      if ev.kind=="selected" then return emit("on_done",{}) end
    end
 "#,
    );
    r.settle(0., "a");
    r.click("Go");
    r.settle(1., "a");
    let (k, at) = r.node("Pick");
    r.core.set_focus(Some(k));
    let press = testing::press(&mut r.core, at);
    r.route(press);
    r.settle(1.7, "a");
    assert_eq!(r.host.len(), 1);
    let release = testing::release(&mut r.core);
    r.route(release);
    r.settle(2., "a");
    assert!(r.core.awaiting_paste());
    let b = r.core.handle_input(kui_core::InputEvent::Paste {
        text: "hello".into(),
        marks: Default::default(),
    });
    r.route(b);
    r.settle(3., "a");
    r.settle(4., "a");
    r.clean();
    assert_eq!(r.host.len(), 1);
}

#[test]
fn a_held_menu_bar_paste_belongs_to_the_original_editor() {
    for replace in [false, true] {
        let mut r = Rig::new(
            r#"
    components={main=flow.component(function()
      local answer=flow.wait(function(reply)
        return column{width=400,menu_bar{menu={{label="Edit",items={{label="Paste",role="paste"}}}},on_menu={kind="bar"}},
          component(stage or "demo/old",{key="same",on_done=reply("changed"),fresh=true})}
      end)
      return emit("on_done",{answer=answer})
    end),
    old=function() return edit{key="lang",width=250,height=40,label="Language",initial="ab",on_change={kind="old"}} end,
    new=function() return edit{key="lang",width=250,height=40,label="New",initial="ab",on_change={kind="new"}} end}
    function on_event(ev) if ev.kind=="new" then return emit("on_done",{}) end end
    "#,
        );
        r.settle(0., "a");
        r.click("Language");
        let key = r.node("Language").0;
        r.click("Edit");
        r.settle(0.5, "a");
        let at = r.node("Paste").1;
        let b = testing::press(&mut r.core, at);
        r.route(b);
        if replace {
            r.lua.globals().set("stage", "demo/new").unwrap();
        }
        r.settle(1., "b");
        assert_eq!(r.node(if replace { "New" } else { "Language" }).0, key);
        let b = testing::release(&mut r.core);
        r.route(b);
        assert_eq!(r.core.awaiting_paste(), !replace);
        if !replace {
            let b = r.core.handle_input(kui_core::InputEvent::Paste {
                text: "PASTED".into(),
                marks: Default::default(),
            });
            r.route(b);
        }
        r.clean();
        assert_eq!(r.core.edit.text(key).unwrap().contains("PASTED"), !replace);
        assert!(r.host.is_empty());
    }
}

#[test]
fn a_dropdown_survives_a_layout_retry_without_answering_on_focus() {
    let mut r = Rig::new(
        r#"
 starts=0
 closed=0
 components={main=function()
   local function draw(wide)
     if wide ~= (w > 150) then
       return row{key="other",width=w,height=40}
     end
     return component("demo/inner",{key="same",fresh=true,on_done={kind="forward"}})
   end
   return column{width=w,height=100,lazy{key="same",query={width={below=150}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
 end,inner = flow.component(function()
    starts=starts+1
    local g <close> = setmetatable({}, {__close=function() closed=closed+1 end})
    local a=flow.wait(function(reply)
      return row { on_focus=(w>150 and reply("focus") or {}),dropdown {label="Language", options={"English","Deutsch"},current=1,on_menu=reply("pick")}}
    end, 5000)
    return emit("on_done",{answer=a})
 end)}
 function on_event(ev) if ev.kind=="forward" then return emit("on_done",ev.done) end end
 "#,
    );
    r.lua.globals().set("w", 100).unwrap();
    r.settle(0.2, "a");
    r.draw(0.5, "a");
    let key = r.node("Language").0;
    r.click("Language");
    r.draw(0.6, "a");
    assert!(r.host.is_empty(), "{:?}", r.host);
    assert!(r.core.menu().is_some());
    r.lua.globals().set("w", 200).unwrap();
    let b = r.bounded_draw(0.7, "b");
    r.route(b);
    r.clean();
    assert_eq!(r.node("Language").0, key);
    assert!(r.host.is_empty(), "{:?}", r.host);
    assert_eq!(r.lua.globals().get::<i64>("closed").unwrap(), 0);
    assert!(r.core.menu().is_some(), "Lost open menu");
}

#[test]
fn an_open_menu_bar_survives_a_temporary_omission() {
    for alternative in ["empty", "temporary", "permanent"] {
        let mut r = Rig::new(
            r#"
 w=450
 components={main=function()
   local function draw(wide)
     if wide ~= (w > 550) or (alternative=="permanent" and wide) then
       if alternative=="empty" then return row{key="other",width=w,height=40} end
       return menu_bar{key="alternate",menu={{label="File",items={{label="Choose",id="new"}}}}} end
     return component("demo/inner",{key="same",fresh=true})
   end
   return column{width=w,height=100,lazy{key="same",query={width={below=550}},render=function() return draw(false) end,fallback=function() return draw(true) end}}
 end, inner = flow.component(function()
    got=flow.wait(function(reply)
      return column{width=400,on_focus=w>550 and reply("focus") or {},menu_bar{menu={{label="File",items={{label="Choose",id="new"}}}},on_menu=reply("next")}, edit{width=200,height=30,label="Foo",on_focus=w>550 and reply("stolen") or {}}}
    end, 5000)
    timed=true
 end)}
 "#,
        );
        r.lua.globals().set("alternative", alternative).unwrap();
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        let key = r.node("File").0;
        r.click("Foo");
        r.click("File");
        r.settle(0.55, "a");
        r.node("Choose");
        assert!(r.core.menu_bar_open().is_some());
        r.lua.globals().set("w", 600).unwrap();
        let b = r.bounded_draw(0.9, "b");
        r.route(b);
        r.clean();
        if alternative == "permanent" {
            assert!(r.core.menu_bar_open().is_none());
            continue;
        }
        assert_eq!(key, r.node("File").0);
        assert!(
            r.lua
                .globals()
                .get::<Option<String>>("got")
                .unwrap()
                .is_none(),
            "answered on provisional closure!"
        );
        assert!(r.core.menu_bar_open().is_some());
        r.node("Choose");
    }
}

#[test]
fn a_menu_in_a_memo_uses_the_settled_declaration_and_answer() {
    for native in [true, false] {
        let mut r = Rig::new(
            r#"
      w=450
      components={main=flow.component(function()
        got=flow.wait(function(reply)
          return column{width=w,height=100,
           memo("bar",{width=w},function()
             return column{width=400,menu_bar{menu={{label="File",items={{label="Choose"..w,id="new"}}}},on_menu=reply("pick"..w)}}
           end),
           lazy{key="same",query={width={below=550}},render=function() return text("narrow") end,fallback=function() return text("wide") end}}
        end, 5000)
      end)}
    "#,
        );
        r.core.set_native_menu_bar(native);
        r.settle(0.2, "a");
        r.draw(0.5, "a");
        r.lua.globals().set("w", 600).unwrap();
        let b = r.bounded_draw(0.9, "b");
        r.route(b);
        r.clean();
        assert_eq!(
            r.core.menu_bar().unwrap().menus[0].items[0].label,
            "Choose600"
        );
        let b = r.core.activate_menu_bar_item(0, 0);
        r.route(b);
        r.clean();
        assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "pick600");
    }
}

#[test]
fn an_expired_wait_cannot_intercept_the_next_questions_first_shortcut() {
    let mut r = Rig::new(
        r#"
 components={main=flow.component(function()
   flow.wait(function(reply)
     return column{width=400,menu_bar{menu={{label="File",items={{label="Choose",id="new",accel="mod+n"}}}},on_menu=reply("next")}}
   end, 500)
   got=flow.wait(function(reply) return row{role="button",key="editor",label="Editor",width=300,height=40,on_key=reply("key")} end)
 end)}
 "#,
    );
    r.settle(0.0, "a");
    r.click("File");
    r.draw(0.3, "a");
    r.node("Choose");
    r.settle(1.0, "a");
    let k = r.node("Editor").0;
    r.core.set_focus(Some(k));
    r.clean();
    assert!(r.core.menu_bar_open().is_none());
    assert!(r.core.menu_bar().is_some());
    let press = kui_core::KeyPress::new(
        kui_core::KeyCode::Char('n'),
        kui_core::KeyMods::NONE.with_ctrl(),
    );
    let events = r.core.press(press);
    r.route(events);
    r.clean();
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "key");
}

#[test]
fn a_native_pick_expires_before_a_new_question_reuses_the_same_path() {
    let mut r = Rig::new(
        r#"
  local function bar(reply, label)
    return column {width=400,menu_bar {menu={{label="File",items={{label=label,id=label}}}},on_menu=reply(label)}}
  end
  components={main=flow.component(function()
    flow.wait(function(reply) return bar(reply, "Keep") end, 500)
    got=flow.wait(function(reply) return bar(reply, "Delete") end)
  end)}
 "#,
    );
    r.core.set_native_menu_bar(true);
    r.settle(0., "a");
    r.clean();
    assert_eq!(r.core.menu_bar().unwrap().menus[0].items[0].label, "Keep");
    let revision_a = r.core.menu_bar_revision();
    let chosen = (0, vec![0]);
    r.settle(1., "a");
    r.clean();
    assert_eq!(r.core.menu_bar().unwrap().menus[0].items[0].label, "Delete");
    assert_ne!(r.core.menu_bar_revision(), revision_a);
    // The native pump drops the previous revision before dispatching
    // a path. The same row on the newly applied bar still works.
    let batch = r.core.activate_menu_bar_path(chosen.0, &chosen.1);
    r.route(batch);
    r.clean();
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "Delete");
}

#[test]
fn a_discarded_child_cannot_move_focus_onto_another_answer() {
    for command in ["step", "set", "blur"] {
        let mut r = Rig::new(
            r#"
 w=450
 components={main=flow.component(function()
   got=flow.wait(function(reply)
     return column{width=w,height=100,
       row{key="arow",on_focus=w>550 and reply("A blur") or {},button{key="a",label="A",on_click={}}},
       lazy{key="same",query={width={below=550}},render=function()
          if w>550 then return component("demo/discarded",{key="tmp"}) end
          return text("narrow") end, fallback=function() return text("wide") end},
       row{key="b", on_focus=reply("B focus"),button{key="b",label="B",on_click={}}},
     }
   end)
 end),discarded=function(env)
   called=true
   if command=="set" then env.set_focus(bkey)
   elseif command=="blur" then env.blur()
   else env.focus_next() end
   return button{label="Discarded",on_click={}}
 end}
 "#,
        );
        r.settle(0.0, "a");
        let k = r.node("A").0;
        r.core.set_focus(Some(k));
        r.settle(0.4, "a");
        assert_eq!(r.core.focus(), Some(k));
        r.lua.globals().set("command", command).unwrap();
        let b = r.node("B").0;
        r.lua.globals().set("bkey", b.0 as i64).unwrap();
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.clean();
        assert!(r.lua.globals().get::<bool>("called").unwrap());
        assert_eq!(r.core.focus(), Some(k));
        assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
    }
}

#[test]
fn a_pending_step_survives_a_retry_once_for_the_driver_or_a_surviving_child() {
    for driver in [true, false] {
        let mut r = Rig::new(
            r#"
          w=450
          components={main=function(env,props)
            return column{width=w,height=100,
              button{label="A",on_click={}},
              lazy{query={width={below=550}},render=function() return text("small") end,
                  fallback=function() wide=true return text("large") end},
              component("demo/step",{key="step",enabled=props.stage=="b" and not driver}),
              button{label="B",on_click={}}}
          end,step=function(env,p)
             if p.enabled and not consumed then consumed=true env.focus_next() end
             return text("step")
          end}
        "#,
        );
        r.lua.globals().set("driver", driver).unwrap();
        r.settle(0., "a");
        let a = r.node("A").0;
        r.core.set_focus(Some(a));
        if driver {
            r.core.request_focus_step(true);
        }
        r.lua.globals().set("w", 600).unwrap();
        for (now, stage) in [(1., "b"), (2., "c")] {
            let e = r.bounded_draw(now, stage);
            r.route(e);
            r.clean();
            assert!(r.lua.globals().get::<bool>("wide").unwrap());
            assert_eq!(r.core.focus(), Some(r.node("B").0));
        }
    }
}

#[test]
fn a_queued_native_paste_expires_when_a_question_stops_declaring_its_bar() {
    let mut r = Rig::new(
        r#"
 components={main=flow.component(function()
  flow.wait(function(reply)
    return column{width=400,menu_bar{menu={{label="Edit",items={{label="Paste",role="paste"}}}},on_menu=reply("A")},
          edit{key="lang",width=250,height=40,label="Language",initial="ab",key_focus=true}}
  end,500)
  got=flow.wait(function(reply)
    return column{width=400,edit{key="lang",width=250,height=40,label="Replacement",initial="cd",key_focus=true,on_change=reply("B")}}
  end)
 end)}
 "#,
    );
    r.core.set_native_menu_bar(true);
    r.settle(0.0, "a");
    r.clean();
    let rev = r.core.menu_bar_revision();
    let a = r.node("Language").0;
    assert_eq!(r.core.focus(), Some(a));
    r.settle(1.0, "a");
    let b = r.node("Replacement").0;
    assert_ne!(a, b);
    assert_eq!(r.core.focus(), Some(b));
    assert_ne!(rev, r.core.menu_bar_revision());
    assert!(r.core.menu_bar().is_none_or(|bar| bar.is_empty()));
    assert!(r.core.activate_menu_bar_item(0, 0).is_empty());
    assert!(!r.core.awaiting_paste());
    assert_eq!(r.core.edit.text(b).as_deref(), Some("cd"));
    r.clean();
    assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
}

#[test]
fn a_discarded_child_cannot_paste_into_the_surviving_question() {
    for prior in [true, false] {
        let mut r = Rig::new(
            r#"
 w=450
 components={main=flow.component(function()
   got=flow.wait(function(reply)
     return column{width=w,height=100,
       edit{key="a",label="A",initial="Hello",width=150,height=40,on_change=reply("Answer")},
       lazy{key="same",query={width={below=550}},render=function()
          if w>550 then return component("demo/discarded",{key="tmp"}) end
          return text("narrow") end, fallback=function() wide=true return text("wide") end},
     }
   end)
 end),discarded=function(env) called=true env.request_paste() return text("Discarded") end}
 "#,
        );
        r.settle(0.0, "a");
        let k = r.node("A").0;
        r.core.set_focus(Some(k));
        r.settle(0.4, "a");
        if prior {
            r.core.request_paste();
        }
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        assert!(r.lua.globals().get::<bool>("called").unwrap());
        assert!(r.lua.globals().get::<bool>("wide").unwrap());
        assert_eq!(r.core.awaiting_paste(), prior);
        assert_eq!(r.core.take_menu_actions().len(), usize::from(prior));
        if r.core.awaiting_paste() {
            let e = r.core.handle_input(kui_core::InputEvent::Paste {
                text: "PASTE".into(),
                marks: Default::default(),
            });
            r.route(e);
        }
        r.clean();
        assert_eq!(
            r.lua
                .globals()
                .get::<Option<String>>("got")
                .unwrap()
                .as_deref(),
            prior.then_some("Answer")
        );
    }
}

#[test]
fn a_child_requesting_focus_preserves_the_key_repeat() {
    for explicit in [true, false] {
        for bounded in [true, false] {
            for repeat in [false, true] {
                let mut r = Rig::new(
                    r#"
w=450; components={main=flow.component(function()
 got=flow.wait(function(reply)
 return column{height=250,width=w,edit{key="a",label="Aeditor",initial="Hello",width=150,height=40},component("demo/next",{fresh=true}),
 row{on_focus=reply("B"),button{label="B",on_click={}}},lazy{key="same",query={width={below=550}},render=function() if w>550 then small=true return component("demo/tmp",{key="tmp"}) end return text("small") end, fallback=function() crossed=true return text("large") end},
 }
 end)
end),
 tmp=function(env) return text("Discarded") end,next=function(env) if step then step=nil if explicit then env.set_focus(bkey) else env.focus_next() end end
 return row{label="A",role="button",key_focus=true,height=40,on_key={kind="move"},text("A")}
 end}
function on_event(ev,at)
 if ev.kind=="move" and at.event=="key" then
  moved=at.key_repeat or false
  step=true
 end
end
"#,
                );
                r.settle(0., "a");
                r.settle(0.4, "a");
                let a = r.node("A").0;
                let b = r.node("B").0;
                assert_eq!(Some(a), r.core.focus());
                r.lua.globals().set("explicit", explicit).unwrap();
                r.lua.globals().set("bkey", b.0 as i64).unwrap();
                let mut kp =
                    kui_core::KeyPress::new(kui_core::KeyCode::Char('j'), Default::default());
                kp.repeat = repeat;
                let events = r.core.handle_input(kui_core::InputEvent::KeyDown(kp));
                r.route(events);
                assert_eq!(
                    r.lua.globals().get::<Option<bool>>("moved").unwrap(),
                    Some(repeat)
                );
                r.lua.globals().set("w", 600).unwrap();
                let events = if bounded {
                    r.bounded_draw(1., "b")
                } else {
                    r.draw_before_routing(1., "b")
                };
                r.route(events);
                r.clean();
                if bounded {
                    assert!(r.lua.globals().get::<bool>("crossed").unwrap());
                }
                assert_eq!(Some(b), r.core.focus());
                assert_eq!(
                    r.lua
                        .globals()
                        .get::<Option<String>>("got")
                        .unwrap()
                        .is_some(),
                    !repeat
                );
            }
        }
    }
}

#[test]
fn a_discarded_child_cannot_open_a_file_picker() {
    let mut r = Rig::new(
        r#"
    w=450
    components={main=flow.component(function()
       got=flow.wait(function(reply)
         return column{width=w,height=100, edit{key="a",label="A",initial="Hello",width=150,height=40,on_change=reply("Answer")},
           lazy{key="same",query={width={below=550}},render=function()
              if w>550 then return component("demo/discarded",{key="tmp"}) end
              return text("narrow") end, fallback=function() wide=true return text("wide") end},
         }
       end)
     end),discarded=function(env) called=true assert(env.request_files{tag={kind="pick"}}) return text("Discarded") end}
    "#,
    );
    r.settle(0.0, "a");
    let k = r.node("A").0;
    r.core.set_focus(Some(k));
    r.settle(0.4, "a");
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    assert!(r.lua.globals().get::<bool>("called").unwrap());
    assert!(r.lua.globals().get::<bool>("wide").unwrap());
    r.clean();
    let prompts = r.core.take_file_requests();
    let e = r
        .core
        .handle_input(kui_core::InputEvent::Files(vec!["abc".into()]));
    assert!(
        prompts.is_empty(),
        "abandoned dialogs: {}, answers delivered: {}",
        prompts.len(),
        e.len()
    );
}

#[test]
fn automatic_modal_entry_keeps_the_trigger_for_focus_and_blur() {
    for blur in [false, true] {
        for repeat in [false, true] {
            let mut r = Rig::new(
                r#"
components={main=flow.component(function()
 got=flow.wait(function(reply)
 return column{
 component("demo/next",{on_done=reply("B")})}
 end)
end),
 next=function(env)
 return column{
 row{label="A",role="button",on_focus=blur and {kind="selected"} or {},key_focus=true,width=100,height=40,on_key={kind="move"},text("A")},
 step and row{modal={},on_focus=not blur and {kind="selected"} or {},button{label="B",on_click={}}} or nil}
 end}
function on_event(ev,at)
 if ev.kind=="move" and at.event=="key" then
  moved=at.key_repeat or false
  step=true
 elseif ev.kind=="selected" and ev.focus.phase==(blur and "out" or "in") then return emit("on_done",{}) end
end
"#,
            );
            r.lua.globals().set("blur", blur).unwrap();
            r.settle(0., "a");
            let a = r.node("A").0;
            assert_eq!(Some(a), r.core.focus());
            let mut kp = kui_core::KeyPress::new(kui_core::KeyCode::Char('j'), Default::default());
            kp.repeat = repeat;
            let events = r.core.handle_input(kui_core::InputEvent::KeyDown(kp));
            r.route(events);
            assert_eq!(
                r.lua.globals().get::<Option<bool>>("moved").unwrap(),
                Some(repeat)
            );
            let events = r.draw_before_routing(1., "a");
            r.route(events);
            r.clean();
            let b = r.node("B").0;
            assert_eq!(Some(b), r.core.focus());
            assert_eq!(
                r.lua
                    .globals()
                    .get::<Option<String>>("got")
                    .unwrap()
                    .is_some(),
                !repeat
            );
        }
    }
}

#[test]
fn a_repeated_key_closing_a_child_modal_cannot_answer_on_return() {
    for forwarded in [false, true] {
        for repeat in [false, true] {
            let mut r = Rig::new(
                r#"
local function sink()
 return row{label="B",role="button",width=100,height=40,on_key={kind="close"},text("B")}
end
local function dialog()
 if forwarded then return component("demo/dialog",{key="dialog"},{sink()}) end
 return component("demo/dialog",{on_hide={kind="hide"}})
end
components={main=flow.component(function()
 got=flow.wait(function(reply)
 return column{component("demo/next",{on_done=reply("B")})}
 end)
end),
 next=function(env)
 return column{
 row{label="A",role="button",on_focus={kind="selected"},key_focus=true,width=100,height=40,on_key={kind="move"},text("A")},
 step and dialog() or nil}
 end,
 dialog=function(env)
 return row{modal={},forwarded and children() or sink()}
 end}
function on_event(ev,at)
 if ev.kind=="move" and at.event=="key" then step=true
 elseif ev.kind=="close" and at.event=="key" then
   assert(at.component==(forwarded and "demo/next" or "demo/dialog"),tostring(at.component))
   if not forwarded then return emit("on_hide",{}) end
   step=false closed=true
 elseif ev.kind=="hide" then step=false closed=true
 elseif ev.kind=="selected" and ev.focus.phase=="in" and closed then return emit("on_done",{}) end
end
"#,
            );
            r.lua.globals().set("forwarded", forwarded).unwrap();
            r.settle(0., "a");
            let a = r.node("A").0;
            assert_eq!(Some(a), r.core.focus());
            let mut kp = kui_core::KeyPress::new(kui_core::KeyCode::Char('j'), Default::default());
            let events = r
                .core
                .handle_input(kui_core::InputEvent::KeyDown(kp.clone()));
            r.route(events);
            r.settle(1., "a");
            let b = r.node("B").0;
            assert_eq!(Some(b), r.core.focus());
            kp.repeat = repeat;
            let events = r.core.handle_input(kui_core::InputEvent::KeyDown(kp));
            r.route(events);
            assert!(r.lua.globals().get::<bool>("closed").unwrap());
            let events = r.draw_before_routing(2., "a");
            r.route(events);
            r.clean();
            assert_eq!(Some(a), r.core.focus());
            assert_eq!(
                r.lua
                    .globals()
                    .get::<Option<String>>("got")
                    .unwrap()
                    .is_some(),
                !repeat
            );
        }
    }
}

#[test]
fn a_discarded_child_cannot_block_the_final_picker_or_paste() {
    for paste in [false, true] {
        let mut r = Rig::new(
            r#"
    w=450
    components={main=flow.component(function()
       got=flow.wait(function(reply)
         return column{width=w,height=100, edit{key="a",label="A",initial="Hello",width=150,height=40,on_change=reply("Answer")},
           lazy{key="same",query={width={below=550}},render=function()
              if w>550 then return component("demo/discarded",{key="tmp"}) end
              return text("narrow") end, fallback=function() return component("demo/wide",{key="wide",fresh=true,on_done=reply("picked")}) end},
         }
       end)
     end),discarded=function(env) called=true if paste then env.request_paste() else assert(env.request_files{tag={kind="pick"}}) end return text("Discarded") end,
         wide=function(env) if w>550 then if paste then env.request_paste() else accepted=env.request_files{tag={kind="wide"}} end end return text("Wide") end}
function on_event(ev) if ev.kind=="wide" then return emit("on_done",{}) end end
    "#,
        );
        r.lua.globals().set("paste", paste).unwrap();
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        let a = r.node("A").0;
        r.core.set_focus(Some(a));
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.clean();
        assert!(r.lua.globals().get::<bool>("called").unwrap());
        if paste {
            assert_eq!(r.core.take_menu_actions().len(), 1);
            let batch = r.core.handle_input(kui_core::InputEvent::Paste {
                text: "!".into(),
                marks: Default::default(),
            });
            r.route(batch);
            assert!(r.core.edit.text(a).unwrap().contains('!'));
        } else {
            assert!(r.lua.globals().get::<bool>("accepted").unwrap());
            assert_eq!(r.core.take_file_requests().len(), 1);
            let batch = r
                .core
                .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
            r.route(batch);
            assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "picked");
        }
        r.clean();
    }
}

#[test]
fn a_one_shot_focus_command_keeps_its_order_against_earlier_declarations() {
    for blur in [true, false] {
        let mut r = Rig::new(
            r#"
    local pending = true
    components={main=function(env,props)
      local active=props.stage=="b"
      return column{width=active and 600 or 450,height=100,
        row {key="a",label="A",focusable=true,key_focus=active,width=50,height=20,role="button"},
        row {key="b",label="B",focusable=true,width=50,height=20,role="button"},
        memo("move", {pending,active}, function()
          if active and pending then pending=false if blur then env.blur() else env.set_focus("b") end end
          return text("m")
        end),
        lazy{key="step",query={width={below=550}},render=function() small=true return text("small") end, fallback=function() large=true return text("large") end},
      }
    end}
    "#,
        );
        r.lua.globals().set("blur", blur).unwrap();
        r.settle(0., "a");
        r.lua.globals().set("large", false).unwrap();
        let events = r.bounded_draw(1., "b");
        r.route(events);
        r.clean();
        assert!(r.lua.globals().get::<bool>("small").unwrap());
        assert!(r.lua.globals().get::<bool>("large").unwrap());
        assert_eq!(r.core.focus(), (!blur).then(|| r.node("B").0));
    }
}

#[test]
fn the_first_surviving_file_picker_keeps_priority_during_a_retry() {
    let mut r = Rig::new(
        r#"
components={main=flow.component(function()
 got=flow.wait(function(reply)
 return column{width=w,height=100,
  component("demo/first",{key="1",fresh=true,on_done=reply("first")}),
  component("demo/second",{key="2",fresh=true,on_done=reply("second")}),
  lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() large=true return text("large") end},
 }
 end)
end),
 first=function(env) if w==600 and not asked then asked=env.request_files{title="first",tag={kind="pick"}} end return text("1") end,
 second=function(env) if w==600 then second=env.request_files{title="second",tag={kind="pick"}} end return text("2") end}
function on_event(ev) if ev.kind=="pick" then return emit("on_done",{}) end end
w=450
"#,
    );
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert!(r.lua.globals().get::<bool>("large").unwrap());
    assert!(r.lua.globals().get::<bool>("asked").unwrap());
    assert_eq!(r.core.take_file_requests().len(), 1);
    let batch = r
        .core
        .handle_input(kui_core::InputEvent::Files(vec!["foo".into()]));
    r.route(batch);
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "first");
}
#[test]
fn a_parents_later_focus_request_wins_over_an_earlier_child_on_retry() {
    for mode in ["once", "repeat", "observe"] {
        for w in [480, 600] {
            let mut r = Rig::new(
                r#"
local once=true
components={main=function(env,props)
 local active=props.stage=="b"
 return column{width=active and w or 450,height=100,
 row{key="a",label="A",role="button",focusable=true,width=40,height=30},
 row{key="b",label="B",role="button",focusable=true,width=40,height=30},
 component("demo/first",{active=active,fresh=true}),
 memo("after",{once,active},function()
 if active and once then once=false env.set_focus("b") end
 return text("f") end),
 lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() large=true return text("large") end}}
end,
first=function(env,props) if props.active then
   if mode=="observe" then assert(not env.focus,"saw later memo move")
   elseif mode=="repeat" or not firstDone then firstDone=true env.set_focus(ak) end
 end return text("1") end}
"#,
            );
            r.lua.globals().set("mode", mode).unwrap();
            r.settle(0.0, "a");
            let ak = r.node("A").0;
            r.lua.globals().set("ak", ak.0 as i64).unwrap();
            r.lua.globals().set("w", w).unwrap();
            let e = r.bounded_draw(1.0, "b");
            r.route(e);
            r.clean();
            let bk = r.node("B").0;
            assert_eq!(r.core.focus(), Some(bk), "w={w}, A={ak:?}");
        }
    }
}

#[test]
fn replaying_moves_that_precede_a_paste_keeps_the_request_live() {
    for blur in [true, false] {
        for w in [480, 600] {
            let mut r = Rig::new(
                r#"
 components={main=function(env,p)
 if p.stage=="b" and not done then
   done=true
   if blur then env.blur() else env.set_focus("a") end
   env.set_focus("b")
   env.request_paste()
 end
 return column{width=p.stage=="b" and w or 450,height=100,
 edit{key="a",label="A",initial="abc",width=150,height=30},
 edit{key="b",label="B",initial="def",width=150,height=30},
 lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() large=true return text("large") end}}
 end}
 "#,
            );
            r.fresh = true;
            r.lua.globals().set("blur", blur).unwrap();
            r.settle(0., "a");
            let k = r.node("B").0;
            r.lua.globals().set("w", w).unwrap();
            let e = r.bounded_draw(1., "b");
            r.route(e);
            r.clean();
            assert_eq!(Some(k), r.core.focus());
            assert!(r.core.awaiting_paste());
            assert_eq!(r.core.take_menu_actions().len(), 1);
            let b = r.core.handle_input(kui_core::InputEvent::Paste {
                text: "PASTE".into(),
                marks: Default::default(),
            });
            r.route(b);
            r.clean();
            assert!(r.core.edit.text(k).unwrap().contains("PASTE"), "w={w}");
        }
    }
}

#[test]
fn an_earlier_sibling_added_on_retry_cannot_steal_a_picker_or_paste() {
    for cached in [true, false] {
        let mut r = Rig::new(
            r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return column{width=w,height=140,
      edit{key="a",label="A",initial="abc",width=150,height=30},
      edit{key="b",label="B",initial="def",width=150,height=30},
      lazy{key="same",query={width={below=550}},render=function() return text("small") end,
        fallback=function() return component("demo/new",{key="new",fresh=true,on_done=reply("new")}) end},
      component("demo/first",{key="old",fresh=true,on_done=reply("first")})
    }
  end)
end),
first=function(env)
  local function draw()
  if w==600 and not asked then
    asked=env.request_files{title="first",tag={kind="pick"}}
    env.set_focus(bkey)
    env.request_paste()
  end
  return text("1")
  end
  if cached then return memo("stable",{w},draw) end
  return draw()
end,
new=function(env)
  if w==600 then
    assert(env.awaiting_files() and env.awaiting_paste())
    second=env.request_files{title="second",tag={kind="pick"}}
    env.request_paste()
  end
  return text("2")
end}
function on_event(ev) if ev.kind=="pick" then return emit("on_done",{}) end end
"#,
        );
        r.fresh = cached;
        r.lua.globals().set("cached", cached).unwrap();
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        let a = r.node("A").0;
        let b = r.node("B").0;
        r.core.set_focus(Some(a));
        r.lua.globals().set("bkey", b.0 as i64).unwrap();
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.clean();
        assert!(r.lua.globals().get::<bool>("asked").unwrap());
        assert_eq!(
            r.lua.globals().get::<Option<bool>>("second").unwrap(),
            Some(false)
        );
        assert_eq!(r.core.focus(), Some(b));
        assert_eq!(r.core.take_menu_actions().len(), 1);
        let batch = r.core.handle_input(kui_core::InputEvent::Paste {
            text: "PASTE".into(),
            marks: Default::default(),
        });
        r.route(batch);
        assert!(r.core.edit.text(b).unwrap().contains("PASTE"));
        assert_eq!(r.core.take_file_requests().len(), 1);
        let batch = r
            .core
            .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
        r.route(batch);
        assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "first");
        r.clean();
    }
}

#[test]
fn a_discarded_lazy_builder_cannot_answer_through_its_surviving_parent() {
    let mut r = Rig::new(
        r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("wide"),on_bad=reply("discarded")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    edit{key="editor",label="Editor",initial="Hello",width=100,height=40,on_change={kind="bad"}},
    row{key="a",label="A",role="button",focusable=true,width=40,height=30,on_focus={kind="bad"}},
    lazy{key="same",query={width={below=550}},render=function()
      if w==600 then
        small=env.request_files{tag={kind="bad"}}
        env.request_paste()
        env.set_focus("a")
      end
      return text("small")
    end, fallback=function()
      if w==600 then wide=env.request_files{tag={kind="wide"}} end
      return text("large")
    end}}
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_bad",{}) end
  if ev.kind=="wide" then return emit("on_done",{}) end
end
"#,
    );
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    let editor = r.node("Editor").0;
    r.core.set_focus(Some(editor));
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert!(r.lua.globals().get::<bool>("small").unwrap());
    assert!(r.lua.globals().get::<bool>("wide").unwrap());
    assert_eq!(r.core.focus(), Some(editor));
    assert!(r.core.take_menu_actions().is_empty());
    assert!(!r.core.awaiting_paste());
    assert_eq!(r.core.take_file_requests().len(), 1);
    let batch = r
        .core
        .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
    r.route(batch);
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "wide");
    r.clean();
}

#[test]
fn a_memo_retries_a_request_blocked_by_a_discarded_sibling() {
    let mut r = Rig::new(
        r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("wide"),on_bad=reply("discarded")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    edit{key="editor",label="Editor",initial="Hello",width=100,height=40,on_change={kind="bad"}},
    lazy{key="same",query={width={below=550}},render=function()
      if w==600 then
        small=env.request_files{tag={kind="bad"}}
        env.request_paste()
      end
      return text("small")
    end, fallback=function() large=true return text("large") end},
    memo("kept",{w},function()
      if w==600 then wide=env.request_files{tag={kind="wide"}} env.request_paste() end
      return text("wide")
    end)}
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_bad",{}) end
  if ev.kind=="wide" then return emit("on_done",{}) end
end
"#,
    );
    r.fresh = true;
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    let editor = r.node("Editor").0;
    r.core.set_focus(Some(editor));
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert!(r.lua.globals().get::<bool>("small").unwrap());
    assert!(r.lua.globals().get::<bool>("large").unwrap());
    assert!(r.lua.globals().get::<bool>("wide").unwrap());
    assert!(r.core.awaiting_paste());
    assert_eq!(r.core.take_file_requests().len(), 1);
    let batch = r
        .core
        .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
    r.route(batch);
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "wide");
    r.clean();
}

#[test]
fn a_replayed_lazy_node_restores_its_one_shot_focus_command() {
    for w in [480, 600] {
        let mut r = Rig::new(
            r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("B")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    row{key="a",label="A",role="button",focusable=true,width=40,height=30},
    row{key="b",label="B",role="button",focusable=true,width=40,height=30,on_focus={kind="selected"}},
    memo("kept",{w},function()
      return lazy{key="stable",query={width={below=750}},render=function()
        if w>450 then count=(count or 0)+1 env.set_focus("b") end
        return text("stable")
      end}
    end),
    lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() large=true return text("large") end}}
end}
function on_event(ev)
  if ev.kind=="selected" then return emit("on_done",{}) end
end
"#,
        );
        r.fresh = true;
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        let a = r.node("A").0;
        let b = r.node("B").0;
        r.core.set_focus(Some(a));
        r.lua.globals().set("w", w).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.clean();
        assert_eq!(r.lua.globals().get::<u64>("count").unwrap(), 1);
        assert_eq!(r.core.focus(), Some(b));
        assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "B");
    }
}

#[test]
fn a_discarded_lazy_timer_cannot_answer_or_change_a_live_deadline() {
    for operation in ["new", "replace", "cancel"] {
        let mut r = Rig::new(
            r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_bad=reply("discarded"),on_done=reply("original")})
  end)
end),
question=function(env)
  if not armed then armed=env.at("live",2,{kind="done"}) end
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function()
      if w==600 then
        if operation=="cancel" then changed=env.cancel_timer("live")
        elseif operation=="replace" then changed=env.after("live",30,{kind="bad"})
        else changed=env.after("discarded",30,{kind="bad"}) end
      end
      return text("small")
    end, fallback=function() large=true return text("large") end}}
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_bad",{}) end
  if ev.kind=="done" then return emit("on_done",{}) end
end
"#,
        );
        r.lua.globals().set("operation", operation).unwrap();
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.clean();
        assert!(r.lua.globals().get::<bool>("changed").unwrap());
        assert!(r.lua.globals().get::<bool>("large").unwrap());
        r.draw(1.99, "b");
        assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
        r.draw(2.0, "b");
        assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "original");
        r.clean();
    }
}

#[test]
fn a_shared_child_or_memo_keeps_its_commands_across_a_lazy_switch() {
    for (shared_child, fresh) in [(true, true), (true, false), (false, true)] {
        for command in ["files", "paste", "focus", "timer"] {
            for w in [480, 600] {
                let mut r = Rig::new(
                    r#"
w=450
local function branch(draw)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=draw,
      fallback=function() large=true return draw() end}}
end
components={main=flow.component(function()
  got=flow.wait(function(reply)
    local function draw()
      return component("demo/question",{key="keep",w=w,on_done=reply("B")})
    end
    if shared_child then return branch(draw) end
    return draw()
  end)
end),
question=function(env)
  local function common()
    return memo("kept",{w},function()
      if w>450 then
        builds=(builds or 0)+1
        if not issued then
          issued=true
          if command=="files" then asked=env.request_files{tag={kind="done"}} end
          if command=="paste" then env.request_paste() end
          if command=="focus" then env.set_focus("b") end
          if command=="timer" and (not shared_child or not fresh) then asked=env.after("finish",500,{kind="done"}) end
        end
      end
      return column{width=200,height=120,
        edit{key="a",label="A",initial="Hello",width=100,height=40,on_change={kind="done"}},
        row{key="b",label="B",role="button",focusable=true,width=40,height=30,on_focus={kind="done"}},
        lazy{key="inner",query={width={below=700}},render=function()
          if w>450 and command=="timer" and shared_child and fresh and not asked then
            asked=env.at("finish",1.5,{kind="done"})
          end
          return text("inner")
        end}}
    end)
  end
  if shared_child then return common() end
  return branch(common)
end}
function on_event(ev)
  if ev.kind=="done" then return emit("on_done",{}) end
end
"#,
                );
                r.lua.globals().set("command", command).unwrap();
                r.lua.globals().set("shared_child", shared_child).unwrap();
                r.lua.globals().set("fresh", fresh).unwrap();
                r.fresh = fresh;
                r.settle(0.0, "a");
                r.settle(0.4, "a");
                let a = r.node("A").0;
                let b = r.node("B").0;
                r.core.set_focus(Some(a));
                r.lua.globals().set("w", w).unwrap();
                let e = r.bounded_draw(1.0, "b");
                r.route(e);
                r.clean();
                if fresh {
                    assert_eq!(r.lua.globals().get::<u64>("builds").unwrap(), 1);
                }
                assert_eq!(r.lua.globals().get::<bool>("large").unwrap(), w == 600);
                match command {
                    "paste" => {
                        assert_eq!(r.core.take_menu_actions().len(), 1);
                        let events = r.core.handle_input(kui_core::InputEvent::Paste {
                            text: "PASTE".into(),
                            marks: Default::default(),
                        });
                        r.route(events);
                        assert!(r.core.edit.text(a).unwrap().contains("PASTE"));
                    }
                    "files" => {
                        assert!(r.lua.globals().get::<bool>("asked").unwrap());
                        assert_eq!(r.core.take_file_requests().len(), 1);
                        let batch = r
                            .core
                            .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
                        r.route(batch);
                    }
                    "timer" => {
                        assert!(r.lua.globals().get::<bool>("asked").unwrap());
                        r.draw(1.5, "b");
                    }
                    _ => assert_eq!(r.core.focus(), Some(b)),
                }
                r.clean();
                assert_eq!(
                    r.lua
                        .globals()
                        .get::<Option<String>>("got")
                        .unwrap()
                        .as_deref(),
                    Some("B"),
                    "{shared_child} {command} {w}"
                );
            }
        }
    }
}

#[test]
fn a_rebuilt_memo_with_new_inputs_cannot_inherit_a_discarded_builders_commands() {
    for nested in [true, false] {
        for command in ["files", "paste", "focus", "timer"] {
            let mut r = Rig::new(
                r#"
w=450
local function switch(draw)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},
      render=function()return draw(true)end, fallback=function()return draw(false)end}}
end
components={main=flow.component(function()
  got=flow.wait(function(reply)
    local function draw(small)
      return component("demo/question",{key="keep",fresh=true,w=w,small=small,on_done=reply("B")})
    end
    if nested then return switch(draw) end
    return draw(false)
  end)
end),
question=function(env,p,inst)
  local function branch(small)
    return memo("kept",{w,small},function()
      if w>450 then
        builds=(builds or 0)+1
        if small then
          if command=="files" then asked=env.request_files{tag={kind="bad"}} end
          if command=="paste" then env.request_paste() end
          if command=="focus" then env.set_focus("b") end
          if command=="timer" then asked=env.at("finish",1.5,{kind="bad"}) end
        else wide=true end
      end
      return column{width=200,height=110,
        edit{key="a",label="A",initial="Hello",width=100,height=40,on_change={kind="bad"}},
        row{key="b",label="B",role="button",focusable=true,width=40,height=30,on_focus={kind="bad"}}}
    end)
  end
  if nested then return branch(p.small) end
  return switch(branch)
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_done",{}) end
end
"#,
            );
            r.lua.globals().set("command", command).unwrap();
            r.lua.globals().set("nested", nested).unwrap();
            r.fresh = true;
            r.settle(0.0, "a");
            r.settle(0.4, "a");
            let a = r.node("A").0;
            r.core.set_focus(Some(a));
            r.lua.globals().set("w", 600).unwrap();
            let e = r.bounded_draw(1.0, "b");
            r.route(e);
            r.clean();
            assert_eq!(r.lua.globals().get::<u64>("builds").unwrap(), 2);
            assert!(r.lua.globals().get::<bool>("wide").unwrap());
            assert_eq!(r.core.focus(), Some(a));
            assert!(r.core.take_menu_actions().is_empty());
            assert!(r.core.take_file_requests().is_empty());
            r.draw(1.5, "b");
            r.clean();
            assert_eq!(
                r.lua.globals().get::<Option<String>>("got").unwrap(),
                None,
                "{command}"
            );
        }
    }
}

#[test]
fn a_replayed_cancellation_follows_the_final_timer_arm() {
    for narrow_arms in [false, true] {
        let mut r = Rig::new(
            r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("bad")})
  end)
end),
question=function(env)
  local function branch(name)
    return memo(name,{w},function()
      if w==600 and (narrow_arms or name=="large") then assert(env.after("common",80,{kind=name})) end
      return text(name)
    end)
  end
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function()
      return branch("small")
    end, fallback=function()
      large=true
      return branch("large")
    end},
    memo("cancel",{w},function()
      if w==600 then
        cancels=(cancels or 0)+1
        assert(env.cancel_timer("common")==narrow_arms)
      end
      return text("cancel")
    end)}
end}
function on_event(ev)
  if ev.kind=="large" or ev.kind=="small" then return emit("on_done",{}) end
end
"#,
        );
        // Let the question's own memos be kept, as in the fresh host view.
        r.lua.globals().set("narrow_arms", narrow_arms).unwrap();
        r.fresh = true;
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        r.lua.globals().set("w", 600).unwrap();
        let e = r.bounded_draw(1.0, "b");
        r.route(e);
        r.draw(1.5, "b");
        r.clean();
        assert!(r.lua.globals().get::<bool>("large").unwrap());
        assert_eq!(r.lua.globals().get::<u64>("cancels").unwrap(), 1);
        assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
    }
}

#[test]
fn a_memo_that_rebuilds_after_a_changed_read_drops_the_old_commands() {
    for fresh in [true, false] {
        for mode in ["direct", "nested", "removed", "tainted", "replaced"] {
            for command in ["timer", "focus", "files", "paste"] {
                let mut r = Rig::new(
                    r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("bad")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function()
      if w==600 then
        if command=="files" then env.request_paste()
        else assert(env.request_files{tag={kind="picker"}}) end
      end
      return text("small")
    end, fallback=function() return text("large") end},
    memo("dependent",{w},function()
      if w==600 then
        local pending
        if command=="files" then pending=env.awaiting_paste()
        else pending=env.awaiting_files() end
        if mode=="replaced" and not pending then
          if command=="files" then env.request_paste() else assert(env.request_files{tag={kind="replacement"}}) end
        end
        local function draw()
        if pending then
          first=true
          if command=="timer" then assert(env.after("common",80,{kind="bad"}))
          elseif command=="focus" then env.set_focus("cancel")
          elseif command=="files" then assert(env.request_files{tag={kind="bad"}})
          else env.request_paste() end
        else
          second=true
        end
        if mode=="tainted" then env.request_frame_at(5) end
        return row{key="cancel",label="Cancel",role="button",focusable=true,width=40,height=30,on_focus={kind="bad"}}
        end
        if mode=="direct" then return draw() end
        if mode=="removed" and not pending then second=true return text("gone") end
        return memo("inner",{pending},draw)
      end
      return row{key="cancel",label="Cancel",role="button",focusable=true,width=40,height=30,on_focus={kind="bad"}}
    end)}
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_done",{}) end
end
"#,
                );
                r.lua.globals().set("mode", mode).unwrap();
                r.fresh = fresh;
                r.lua.globals().set("command", command).unwrap();
                r.settle(0.0, "a");
                r.settle(0.4, "a");
                r.lua.globals().set("w", 600).unwrap();
                let e = r.bounded_draw(1.0, "b");
                r.route(e);
                r.clean();
                assert!(r.lua.globals().get::<bool>("first").unwrap());
                assert!(r.lua.globals().get::<bool>("second").unwrap());
                assert_eq!(
                    r.core.take_file_requests().len(),
                    usize::from(mode == "replaced" && command != "files")
                );
                assert_eq!(
                    r.core.take_menu_actions().len(),
                    usize::from(mode == "replaced" && command == "files")
                );
                assert_eq!(r.core.focus(), None);
                // Answer the final branch's own request before the next draw.
                // Otherwise the pending state is genuinely true at that point.
                if mode == "replaced" {
                    let input = if command == "files" {
                        kui_core::InputEvent::Paste {
                            text: String::new(),
                            marks: Default::default(),
                        }
                    } else {
                        kui_core::InputEvent::Files(Vec::new())
                    };
                    let e = r.core.handle_input(input);
                    r.route(e);
                }
                r.draw(1.5, "b");
                r.clean();
                assert_eq!(
                    r.lua.globals().get::<Option<String>>("got").unwrap(),
                    None,
                    "{mode} {command}"
                );
            }
        }
    }
}

#[test]
fn a_memo_cannot_invalidate_its_own_one_shot_request_on_retry() {
    for nested in [true, false] {
        for paste in [false, true] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
 return column{width=450,height=100,
  lazy{key="other",query={width={below=550}},render=function() small=true return text("small") end},
  memo("outer",{},function()
    if env.awaiting_files() or env.awaiting_paste() then return text("busy") end
    local function request()
    builds=(builds or 0)+1
    if paste then assert(not env.awaiting_paste()) else assert(not env.awaiting_files()) end
    if not asked then
      if paste then env.request_paste() asked=true
      else asked=env.request_files{tag={kind="choose"}} end
    end
    if paste then assert(env.awaiting_paste()) else assert(env.awaiting_files()) end
    return text("ok")
    end
    if nested then return memo("request",{},request) end
    return request()
  end)}
end}
"#,
            );
            r.lua.globals().set("nested", nested).unwrap();
            r.fresh = true;
            r.lua.globals().set("paste", paste).unwrap();
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            assert!(r.lua.globals().get::<bool>("small").unwrap());
            assert!(r.lua.globals().get::<bool>("asked").unwrap());
            assert_eq!(r.lua.globals().get::<u64>("builds").unwrap(), 1);
            assert_eq!(r.core.awaiting_files(), !paste);
            assert_eq!(r.core.awaiting_paste(), paste);
        }
    }
}

#[test]
fn an_unread_picker_cannot_invalidate_a_memos_timer_or_focus_command() {
    for mode in ["timer", "focus"] {
        for ask in [false, true] {
            let mut r = Rig::new(
                r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{key="keep",w=w,fresh=true,on_done=reply("ok")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function()
      if w==600 and should_ask then assert(env.request_files{tag={kind="picker"}}) end
      return text("small")
    end, fallback=function() return text("large") end},
    memo("stable",{w},function()
      if w==600 then
        env.request_frame_at(5)
        if not started then
          if mode=="timer" then assert(env.after("common",80,{kind="done"}))
          else env.set_focus("cancel") end
          started=true
        end
      end
      return row{key="cancel",label="Cancel",role="button",focusable=true,width=40,height=30,on_focus={kind="done"}}
    end)}
end}
function on_event(ev)
  if ev.kind=="done" then return emit("on_done",{}) end
end
"#,
            );
            r.fresh = true;
            r.lua.globals().set("mode", mode).unwrap();
            r.lua.globals().set("should_ask", ask).unwrap();
            r.settle(0.0, "a");
            r.settle(0.4, "a");
            r.lua.globals().set("w", 600).unwrap();
            let e = r.bounded_draw(1.0, "b");
            r.route(e);
            r.clean();
            assert!(r.lua.globals().get::<bool>("started").unwrap());
            assert!(r.core.take_file_requests().is_empty());
            r.draw(1.5, "b");
            r.clean();
            assert_eq!(
                r.lua
                    .globals()
                    .get::<Option<String>>("got")
                    .unwrap()
                    .as_deref(),
                Some("ok"),
                "{mode} {ask}"
            );
        }
    }
}

#[test]
fn a_changed_layout_read_invalidates_the_provisional_timer() {
    let mut r = Rig::new(
        r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/question",{fresh=true,on_done=reply("bad")})
  end)
end),
question=function(env)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() return text("large") end},
    memo("dependent",{w},function()
      if w==600 then
        local prev=env.layout_of("cancel")
        if prev and prev.w < 550 then
          first=true
          assert(env.after("common",80,{kind="bad"}))
        else second=true end
      end
      return row{key="cancel",track_layout=true,label="Cancel",role="button",focusable=true,width=w,height=30}
    end)}
end}
function on_event(ev)
  if ev.kind=="bad" then return emit("on_done",{}) end
end
"#,
    );
    r.fresh = true;
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert!(r.lua.globals().get::<bool>("first").unwrap());
    assert!(r.lua.globals().get::<bool>("second").unwrap());
    r.draw(1.5, "b");
    r.clean();
    assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
}

#[test]
fn a_memo_can_draw_the_focus_it_just_requested() {
    let mut r = Rig::new(
        r#"
w=450
components={main=function(env)
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() return text("large") end},
    memo("dependent",{w},function()
      if w==600 then
        if not asked then env.set_focus("cancel") asked=true end
        assert(env.is_focused("cancel"))
        assert(not env.focus) -- env.focus is the value on frame entry
      end
      return row{key="cancel",label="Cancel",role="button",focusable=true,width=w,height=30}
    end)}
end}
"#,
    );
    r.fresh = true;
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert_eq!(r.core.focus(), Some(r.node("Cancel").0));
}

#[test]
fn a_layout_change_frees_a_stale_memo_reservation_before_the_final_view() {
    for nested in [true, false] {
        for cmd in ["picker", "paste"] {
            let mut r = Rig::new(
                r#"
w=450
components={main=function(env)
  local function ask(which)
    if cmd=="picker" then assert(env.request_files{tag={kind=which}}) else env.request_paste() end
  end
  return column{width=w,height=140,
    lazy{key="same",query={width={below=550}},render=function() small=true return text("small") end, fallback=function() small=false if w==600 then ask("final") end return text("large") end},
    memo("dependent",{w},function()
      local child
      if w==600 then
        local prev=env.layout_of("cancel")
        if prev and prev.w<550 then
          if nested then
            child=memo("child",{w},function() ask("old") return text("old") end)
          else ask("old") end
        end
      end
      return column{width=w,height=40,row{key="cancel",width=w,height=30,track_layout=true},child}
    end)}
end}
"#,
            );
            r.lua.globals().set("nested", nested).unwrap();
            r.fresh = true;
            r.lua.globals().set("cmd", cmd).unwrap();
            r.settle(0.0, "a");
            r.settle(0.4, "a");
            r.lua.globals().set("w", 600).unwrap();
            let e = r.bounded_draw(1.0, "b");
            r.route(e);
            r.clean();
            assert_eq!(
                r.core.take_file_requests().len(),
                usize::from(cmd == "picker")
            );
            assert_eq!(
                r.core.take_menu_actions().len(),
                usize::from(cmd == "paste")
            );
        }
    }
}
#[test]
fn a_nested_focus_read_cannot_invalidate_its_parents_command() {
    let mut r = Rig::new(
        r#"
w=450
components={main=function(env)
  return column{width=w,height=140, row{key="cancel",label="Cancel",role="button",focusable=true,width=w,height=30},
    lazy{key="same",query={width={below=550}},render=function() return text("small") end, fallback=function() return text("large") end},
    memo("dependent",{w},function()
      if w==600 then
        if not asked then env.set_focus("cancel") asked=true end
      end
      return memo("child",{w},function() assert(env.is_focused("cancel") == (w==600)) return text("probe") end)
    end)}
end}
"#,
    );
    r.fresh = true;
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    r.lua.globals().set("w", 600).unwrap();
    let e = r.bounded_draw(1.0, "b");
    r.route(e);
    r.clean();
    assert_eq!(r.core.focus(), Some(r.node("Cancel").0));
}

#[test]
fn a_change_earlier_in_the_retry_releases_a_conditional_reservation() {
    for picker in [true, false] {
        for focus in [true, false] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
  local function changed()
    if focus then return env.is_focused("choose") end
    if picker then return env.awaiting_paste() end
    return env.awaiting_files()
  end
  local function ask(kind)
    if picker then
      assert(env.request_files{tag={kind=kind}})
    else
      assert(not env.awaiting_paste())
      env.request_paste()
    end
  end
  return column{width=450,height=100,
    row{key="choose",label="Choose",focusable=true,width=80,height=40},
    lazy{key="other",query={width={below=550}},render=function()
      if focus then env.set_focus("choose")
      elseif picker then env.request_paste()
      else assert(env.request_files{tag={kind="other"}}) end
      ask("final")
      return text("small")
    end},
    memo("dependent",{},function()
      if not changed() then provisional=true ask("old") else settled=true end
      return text("conditional")
    end)}
end}
"#,
            );
            r.fresh = true;
            r.lua.globals().set("picker", picker).unwrap();
            r.lua.globals().set("focus", focus).unwrap();
            let events = r.bounded_draw(0.0, "a");
            r.route(events);
            r.clean();
            for name in ["provisional", "settled"] {
                assert!(r.lua.globals().get::<bool>(name).unwrap());
            }
            assert_eq!(
                r.core.take_file_requests().len(),
                usize::from(picker || !focus)
            );
            assert_eq!(
                r.core.take_menu_actions().len(),
                usize::from(!picker || !focus)
            );
        }
    }
}

#[test]
fn a_direct_childs_one_shot_belongs_to_its_key_across_layout_changes() {
    for keep in [true, false] {
        let mut r = Rig::new(
            r#"
w=450
components={main=flow.component(function()
  got=flow.wait(function(reply)
    local function draw(small)
      return component("demo/question",{key=(keep or small) and "same" or "wide",
        small=small,w=w,on_done=reply("B")})
    end
    return column{width=w,height=140,
      lazy{key="same",query={width={below=550}},render=function() return draw(true) end,
        fallback=function() return draw(false) end}}
  end)
end),
question=function(env,p)
  if w==600 then
    if p.small then asked=env.at("finish",1.5,{kind="done"}) else wide=true end
  end
  return text("question")
end}
function on_event(ev)
  if ev.kind=="done" then return emit("on_done",{}) end
end
"#,
        );
        r.lua.globals().set("keep", keep).unwrap();
        r.settle(0.0, "a");
        r.settle(0.4, "a");
        r.lua.globals().set("w", 600).unwrap();
        let events = r.bounded_draw(1.0, "b");
        r.route(events);
        r.clean();
        for name in ["asked", "wide"] {
            assert!(r.lua.globals().get::<bool>(name).unwrap());
        }
        r.draw(1.5, "b");
        r.clean();
        assert_eq!(
            r.lua
                .globals()
                .get::<Option<String>>("got")
                .unwrap()
                .as_deref(),
            keep.then_some("B")
        );
    }
}

#[test]
fn a_reservation_checks_the_other_slot_and_the_memo_placing_a_child() {
    for picker in [true, false] {
        for child in [true, false] {
            let mut r = Rig::new(
                r#"
local function ask(env,files,kind)
  if files then assert(env.request_files{tag={kind=kind}})
  else assert(not env.awaiting_paste()) env.request_paste() end
end
components={main=function(env)
  return column{width=450,height=100,
    row{key="choose",label="Choose",focusable=true,width=80,height=40},
    lazy{key="other",query={width={below=550}},render=function()
      env.set_focus("choose")
      ask(env,picker,"final")
      final=true
      return text("small")
    end},
    memo("parent",{},function()
      if not env.is_focused("choose") then
        if child then return component("demo/ask",{key="extra"}) end
        ask(env,not picker,"first")
      end
      return text("parent")
    end),
    memo("dependent",{},function()
      if not child and ((picker and env.awaiting_paste()) or (not picker and env.awaiting_files())) then
        ask(env,picker,"old")
        provisional=true
      end
      return text("dependent")
    end)}
end,
ask=function(env)
  ask(env,picker,"old")
  provisional=true
  return text("child")
end}
"#,
            );
            r.fresh = true;
            r.lua.globals().set("picker", picker).unwrap();
            r.lua.globals().set("child", child).unwrap();
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            for key in ["provisional", "final"] {
                assert!(r.lua.globals().get::<bool>(key).unwrap());
            }
            assert_eq!(r.core.take_menu_actions().len(), usize::from(!picker));
            assert_eq!(r.core.take_file_requests().len(), usize::from(picker));
        }
    }
}

#[test]
fn an_explicit_layout_dependency_retires_provisional_replies_on_either_side_of_a_switch() {
    for variant in ["direct", "wrapped", "gone", "forwarded", "named"] {
        for prefix in [true, false] {
            for fresh in [true, false] {
                let mut r = Rig::new(
                    r#"
components={main=flow.component(function()
  got=flow.wait(function(reply)
    return component("demo/probe",{key="probe",on_done=reply("unseen")})
  end)
end),
relay=function() return row{children(),children("actions")} end,
probe=function(env)
  local ready=env.layout_of("box")~=nil
  local conditional=memo(prefix and "dependent" or 42,{ready},function()
    if not ready then
      assert(env.after("old",1,{kind="stale"}))
      assert(env.request_files{tag={kind="stale"}})
      env.request_paste()
      env.set_focus("box")
      provisional=true
    else rebuilt=true end
    return text("conditional")
  end)
  if variant=="forwarded" then conditional=component("demo/relay",{key="relay"},{conditional}) end
  if variant=="named" then conditional=component("demo/relay",{key="relay"},{actions={conditional}}) end
  if variant=="wrapped" then conditional=column{row{conditional}} end
  if variant=="gone" and ready then conditional=text("gone") rebuilt=true end
  local switch=lazy{key="other",query={width={below=550}},render=function()
    if not final then
      assert(not env.awaiting_files() and not env.awaiting_paste())
      assert(env.request_files{tag={kind="final"}})
      env.request_paste()
      final=true
    end
    return text("small")
  end}
  return column{width=450,height=100,
    row{key="box",focusable=true,track_layout=true,width=80,height=20},
    prefix and conditional or switch, prefix and switch or conditional}
end}
function on_event(ev)
  if ev.kind=="stale" then return emit("on_done",{}) end
end
"#,
                );
                r.lua.globals().set("variant", variant).unwrap();
                r.fresh = fresh;
                r.lua.globals().set("prefix", prefix).unwrap();
                r.draw(0.0, "a");
                r.draw(0.01, "a");
                let e = r.bounded_draw(0.02, "a");
                r.route(e);
                r.clean();
                for key in ["provisional", "rebuilt", "final"] {
                    assert!(
                        r.lua.globals().get::<bool>(key).unwrap(),
                        "{key}, variant={variant}, prefix={prefix}, fresh={fresh}"
                    );
                }
                assert_eq!(r.core.focus(), None);
                assert_eq!(r.core.take_menu_actions().len(), 1);
                assert_eq!(r.core.take_file_requests().len(), 1);
                let batch = r
                    .core
                    .handle_input(kui_core::InputEvent::Files(vec!["file".into()]));
                r.route(batch);
                r.draw(0.1, "a");
                r.clean();
                assert_eq!(r.lua.globals().get::<Option<String>>("got").unwrap(), None);
            }
        }
    }
}

#[test]
fn focus_queries_before_a_label_exists_do_not_cancel_a_one_shot_move() {
    let mut r = Rig::new(
        r#"
local pending=true
components={main=function(env)
  got=env.is_focused("b")
  return column{width=400,
    row{key="a",focusable=true,key_focus=true,width=50,height=20},
    row{key="b",label="B",focusable=true,width=50,height=20},
    memo("move",{pending},function()
      if pending then pending=false env.set_focus("b") end
      return text("m")
    end),
    lazy{key="step",query={width={below=550}},render=function() return text("small") end}}
end}
"#,
    );
    let e = r.bounded_draw(0.0, "a");
    r.route(e);
    r.clean();
    assert_eq!(r.core.focus(), Some(r.node("B").0));
}

#[test]
fn a_long_dialog_keeps_the_last_detail_and_choice_reachable() {
    let mut r = Rig::new(
        r#"
components={main=flow.component(function()
  local choices={}
  for i,label in ipairs({"Use local","Use cloud","Keep both","Merge changes","Inspect files…"}) do
    choices[i]={id=tostring(i),label=label}
  end
  got=ask.choice{title="Resolve changes?",detail="Primary\nNightly\nOffsite\nWeekly\nThis also deletes the last copy.",
    choices=choices,dismiss="Skip"}
end)}
"#,
    );
    r.settle(0.0, "a");
    r.settle(0.4, "a");
    let tree = r.core.access_tree();
    let detail = tree
        .nodes
        .iter()
        .find(|n| {
            n.name
                .as_deref()
                .is_some_and(|name| name.contains("last copy"))
        })
        .expect("dialog detail")
        .key;
    assert!(!r.core.text_cut(detail));
    let first = r.node("Skip").1;
    let last = r.node("Inspect files…").1;
    assert!(last.y > first.y && last.x < 645.0);
    r.click("Inspect files…");
    r.clean();
    assert_eq!(r.lua.globals().get::<String>("got").unwrap(), "5");
}

#[test]
fn a_later_parked_request_cannot_invalidate_an_earlier_empty_slot_read() {
    for picker in [true, false] {
        for depends in [true, false] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
  local function busy(files)
    if files then return env.awaiting_files() end
    return env.awaiting_paste()
  end
  local function ask(files)
    if files then assert(env.request_files{tag={kind="owned"}}) else env.request_paste() end
  end
  return column{width=450,height=100,
    lazy{key="other",query={width={below=550}},render=function()
      assert(env.awaiting_files() and env.awaiting_paste())
      assert(not env.request_files{tag={kind="sibling"}})
      retried=true
      return text("small")
    end},
    memo("first",{},function()
      if not busy(not picker) and not first then
        ask(picker)
        first=true
      end
      return text("first")
    end),
    memo("second",{},function()
      if (not depends or busy(picker)) and not second then
        ask(not picker)
        second=true
      end
      return text("second")
    end)}
end}
"#,
            );
            r.lua.globals().set("picker", picker).unwrap();
            r.lua.globals().set("depends", depends).unwrap();
            r.fresh = true;
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            assert!(r.lua.globals().get::<bool>("retried").unwrap());
            assert_eq!(r.core.take_menu_actions().len(), 1);
            assert_eq!(r.core.take_file_requests().len(), 1);
        }
    }
}

#[test]
fn omitted_or_remeasured_children_cannot_keep_a_slot_reserved() {
    for placement in [
        "direct",
        "measured",
        "forwarded",
        "named",
        "relay",
        "relay-measures",
    ] {
        for fresh in [true, false] {
            let mut r = Rig::new(
                r#"
local function ask(env)
  assert(env.request_files{tag={kind="provisional"}})
  env.request_paste()
  provisional=true
end
components={main=function(env)
  local ready=env.layout_of("box")~=nil
  local child=component("demo/sub",{key="sub",fresh=true})
  if placement=="direct" and ready then child=text("gone") end
  if placement=="relay" or placement=="relay-measures" then
    child=component("demo/relay",{key="relay",ready=placement=="relay" and ready},{
      memo("conditional",{},function() ask(env) return text("conditional") end)})
  end
  return column{width=450,height=120,
    row{key="box",width=80,height=20,track_layout=true},
    lazy{key="other",query={width={below=550}},render=function()
      assert(not env.awaiting_files() and not env.awaiting_paste())
      assert(env.request_files{tag={kind="final"}})
      env.request_paste()
      final=true
      return text("small")
    end},
    child}
end,
relay=function(env,p)
  if placement=="relay-measures" then
    local ready=env.layout_of("receiver")~=nil
    return column{row{key="receiver",track_layout=true,width=80,height=20},ready and text("gone") or children()}
  end
  if p.ready then return text("gone") end
  return row{children(),children("actions")}
end,
sub=function(env)
  if placement=="direct" then ask(env) return text("direct") end
  local ready=env.layout_of("measure")~=nil
  local first=memo("first",{ready},function()
    if not ready then ask(env) end
    return text("first")
  end)
  if placement=="forwarded" then first=component("demo/relay",{key="relay"},{first}) end
  if placement=="named" then first=component("demo/relay",{key="relay"},{actions={first}}) end
  return column{row{key="measure",track_layout=true,width=80,height=20},first}
end}
"#,
            );
            r.fresh = fresh;
            r.lua.globals().set("placement", placement).unwrap();
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            for name in ["provisional", "final"] {
                assert!(
                    r.lua.globals().get::<bool>(name).unwrap(),
                    "{name}, placement={placement}, fresh={fresh}"
                );
            }
            assert_eq!(r.core.take_file_requests().len(), 1);
            assert_eq!(r.core.take_menu_actions().len(), 1);
        }
    }
}

#[test]
fn a_later_memo_keeps_uncontested_requests_and_reserves_only_when_known_stable() {
    for (measured, compete) in [(false, true), (true, true), (true, false)] {
        for constant in [true, false] {
            for fresh in [true, false] {
                let mut r = Rig::new(
                    r#"
components={main=function(env)
  return column{width=450,height=120,
    lazy{key="other",query={width={below=550}},render=function()
      seen=env.awaiting_files()
      assert(seen==env.awaiting_paste())
      if not compete then return text("pass") end
      sibling=env.request_files{tag={kind="sibling"}}
      env.request_paste()
      return text("small")
    end},
    component("demo/sub",{key="sub",fresh=true})}
end,
sub=function(env)
  local ready=measured and env.layout_of("measure")~=nil
  local first=memo("first",constant and {"const"} or {},function()
    if not asked then
      asked=env.request_files{tag={kind="original"}}
      env.request_paste()
    end
    return text("first")
  end)
  return column{row{key="measure",track_layout=true,width=80,height=20},first,text(ready and "ready" or "pending")}
end}
"#,
                );
                r.lua.globals().set("constant", constant).unwrap();
                r.lua.globals().set("measured", measured).unwrap();
                r.lua.globals().set("compete", compete).unwrap();
                r.fresh = fresh;
                let e = r.bounded_draw(0.0, "a");
                r.route(e);
                r.clean();
                assert_eq!(r.lua.globals().get::<bool>("seen").unwrap(), !measured);
                assert_eq!(
                    r.lua.globals().get::<Option<bool>>("sibling").unwrap(),
                    compete.then_some(measured)
                );
                let requests = r.core.take_file_requests();
                assert_eq!(requests.len(), 1);
                assert_eq!(
                    requests[0].tag.get("kind"),
                    Some(&Value::str(if measured && compete {
                        "sibling"
                    } else {
                        "original"
                    }))
                );
                assert_eq!(r.core.take_menu_actions().len(), 1);
            }
        }
    }
}

#[test]
fn a_remeasured_components_descendants_compete_in_settled_order() {
    for kind in [
        "direct",
        "memo",
        "relay",
        "stable",
        "wrapped",
        "unrelated",
        "region",
        "inherited",
        "focus",
    ] {
        for fresh in [true, false] {
            let mut r = Rig::new(
                r#"
local function ask(env)
  if not done then
    env.request_paste()
    done=env.request_files{tag={kind="original"}}
  end
  return text("first")
end
components={main=function()
 return column{width=450,height=120,
   lazy{key="other",query={width={below=550}},render=function()
     return component("demo/contender",{key="new"})
   end},
   component(kind=="wrapped" and "demo/wrapper" or "demo/sub",{key="sub",fresh=true})}
end,
wrapper=function() return row{component("demo/sub",{key="sub",fresh=true})} end,
contender=function(env)
  if kind=="focus" then assert(not env.focus) env.blur() end
  seen=env.awaiting_files() and env.awaiting_paste()
  env.request_paste()
  won=env.request_files{tag={kind="final"}}
  return text("small")
end,
sub=function(env)
  builds=(builds or 0)+1
  local ready=env.layout_of("measure")~=nil
  local child=component("demo/child",{key="child"})
  if kind=="memo" then child=memo("first",{},function() return ask(env) end) end
  if kind=="focus" and ready then env.set_focus("b") immediate=env.is_focused("b") end
  if kind=="inherited" then
    child=memo("same",{"stable"},function() return ask(env) end)
    local deps=child.deps
    child.deps=nil
    setmetatable(child,{__index={deps=deps}})
  elseif kind=="unrelated" or kind=="region" then child=component("demo/relay",{key="relay",fresh=true},{child})
  elseif kind=="relay" then child=component("demo/relay",{key="relay",ready=ready},{child})
  elseif kind=="stable" then child=memo("first",{"const"},function() return ask(env) end)
  elseif ready then child=text("gone") end
  return column{row{key="measure",track_layout=true,width=80,height=20},row{key="b",label="B",focusable=true,width=50,height=20},child,text(tostring(ready))}
end,
relay=function(env,p)
  if kind=="region" then return memo("region",{},function() return children() end) end
  if kind=="unrelated" then
    local measured=env.layout_of("receiver")~=nil
    return column{row{key="receiver",track_layout=true,width=80,height=20},children(),text(tostring(measured))}
  end
  return p.ready and text("gone") or children()
end,
child=ask}
"#,
            );
            r.fresh = fresh;
            r.lua.globals().set("kind", kind).unwrap();
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            if kind == "focus" {
                assert!(r.lua.globals().get::<bool>("immediate").unwrap());
                assert_eq!(r.core.focus(), Some(r.node("B").0));
            }
            assert_eq!(r.lua.globals().get::<u64>("builds").unwrap(), 2);
            assert!(
                !r.lua.globals().get::<bool>("seen").unwrap(),
                "{kind}, fresh={fresh}"
            );
            assert!(r.lua.globals().get::<bool>("won").unwrap());
            assert_eq!(r.core.take_menu_actions().len(), 1);
            let dialogs = r.core.take_file_requests();
            assert_eq!(dialogs.len(), 1);
            assert_eq!(dialogs[0].tag.get("kind"), Some(&Value::str("final")));
        }
    }
}

#[test]
fn a_measured_fill_replaces_or_cancels_its_provisional_timer() {
    for (cancel, discarded) in [(true, false), (false, false), (true, true)] {
        for nested in [true, false] {
            let mut r = Rig::new(
                r#"
components={main=function()
  return column{width=450,height=120,
    lazy{key="other",query={width={below=550}},render=function() return text("Hi") end},
    component("demo/sub",{key="sub",fresh=true})}
end,
sub=function(env)
  local ready=env.layout_of("measure")~=nil
  if not armed then
    if ready and cancel then
      assert(env.cancel_timer("clock"))
      if discarded then assert(env.after("clock",50,{kind="replacement"})) end
    else assert(env.after("clock",50,{kind=ready and "new" or "old"})) end
    if ready then armed=true elseif not nested then env.request_paste() end
  end
  return column{row{key="measure",track_layout=true,width=80,height=20},
    nested and component("demo/child",{key="child"}) or text("title"),
    memo("child",{ready},function()
      if discarded and not ready then assert(env.cancel_timer("clock")) end
      return text("child")
    end)}
end,
child=function(env)
  if not asked then env.request_paste() asked=true end
  return text("child")
end}
function on_event(ev) if ev.event=="timer" then got=ev.kind end end
"#,
            );
            r.lua.globals().set("discarded", discarded).unwrap();
            r.lua.globals().set("cancel", cancel).unwrap();
            r.lua.globals().set("nested", nested).unwrap();
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            assert!(r.lua.globals().get::<bool>("armed").unwrap());
            r.draw(0.1, "a");
            r.clean();
            assert_eq!(
                r.lua
                    .globals()
                    .get::<Option<String>>("got")
                    .unwrap()
                    .as_deref(),
                if discarded {
                    Some("replacement")
                } else {
                    (!cancel).then_some("new")
                }
            );
        }
    }
}

#[test]
fn a_forwarded_child_omitted_by_its_receiver_only_runs_in_the_first_pass() {
    for receiver in ["named", "wildcard", "external"] {
        for nested in [false, true] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
  local ready=env.layout_of("main")~=nil
  return column{width=450,height=150,
    row{key="main",track_layout=true,width=80,height=20},
    lazy{key="other",query={width={below=550}},render=function()
      won=env.request_files{tag={kind="winner"}}
      return text("Win")
    end},
    component(receiver=="external" and "other/relay" or "demo/relay",{key="relay",ready=ready},{component("demo/sub",{key="sub",fresh=true})})}
end,
relay=function(env,p) return p.ready and text("gone") or children() end,
sub=function(env)
  runs=(runs or 0)+1
  if env.layout_of("measure") then env.request_files{tag={kind="omitted"}} elseif nested then
    return column{row{key="measure",track_layout=true,width=80,height=20},component("demo/paste",{})}
  else env.request_paste() end
  return column{row{key="measure",track_layout=true,width=80,height=20},text("title")}
end,paste=function(env) env.request_paste() return text("paste") end}
"#,
            );
            r.lua.globals().set("receiver", receiver).unwrap();
            r.lua.globals().set("nested", nested).unwrap();
            if receiver == "wildcard" {
                r.lua
                    .load(r#"components["*"]=components.relay components.relay=nil"#)
                    .exec()
                    .unwrap();
            }
            if receiver == "external" {
                let other=LuaExtension::from_source("other",r#"components={relay=function(env,p) return p.ready and text("gone") or children() end}"#).unwrap();
                r.exts.push_as("other", Box::new(other)).unwrap();
            }
            let e = r.bounded_draw(0.0, "a");
            r.route(e);
            r.clean();
            assert_eq!(r.lua.globals().get::<u64>("runs").unwrap(), 1);
            assert!(r.lua.globals().get::<bool>("won").unwrap());
            assert_eq!(r.core.take_file_requests().len(), 1);
            assert!(r.core.take_menu_actions().is_empty());
        }
    }
}

#[test]
fn a_positional_child_with_strict_props_can_answer_a_wait() {
    let mut r = Rig::new(
        r#"
        components = {
          main=flow.component(function()
            local answer=flow.wait(function(reply)
              local props=setmetatable({on_go=reply("ok")},{
                __index=function(_,k) error("missing prop "..k) end
              })
              local child=component("demo/child",props)
              return row{setmetatable(row{child},{__index=function(_,k) error("strict missing "..k) end})}
            end,500)
            return emit("on_done",{answer=answer})
          end),
          child=function() return button{label="Choose",on_click={kind="go"}} end
        }
        function on_event(ev) return emit("on_go",{}) end
    "#,
    );
    r.settle(0., "a");
    r.click("Choose");
    r.clean();
    assert_eq!(r.host.len(), 1);
    assert_eq!(
        r.host[0].payload.get("done").unwrap().get("answer"),
        Some(&Value::str("ok"))
    );
}

#[test]
fn a_later_measured_child_sees_focus_set_by_the_earlier_sibling() {
    let make = || {
        Rig::new(
            r#"
components={main=function(env)
 return column{width=450,height=120,
   row{key="a",label="A",focusable=true,width=50,height=20},
   lazy{key="other",query={width={below=550}},render=function()
     env.set_focus("a")
     return text("small")
   end},
   component("demo/sub",{key="sub",fresh=true})}
end,
sub=function(env)
  local ready=env.layout_of("measure")~=nil
  if ready and target then
    seen=env.is_focused(target)
    if not seen then env.set_focus("b") end
  end
  return column{row{key="measure",track_layout=true,width=80,height=20},
   row{key="b",label="B",focusable=true,width=50,height=20},
   ready and text("gone") or component("demo/child",{key="child"})}
end,
child=function(env) env.request_paste() return text("child") end}
"#,
        )
    };
    let mut control = make();
    control.bounded_draw(0., "a");
    let target = control.node("A").0;
    let mut r = make();
    r.lua.globals().set("target", target.0 as i64).unwrap();
    let events = r.bounded_draw(0., "a");
    r.route(events);
    r.clean();
    assert!(r.lua.globals().get::<bool>("seen").unwrap());
    assert_eq!(r.core.focus(), Some(target));
}

#[test]
fn a_remeasured_parent_can_request_before_omitting_its_child() {
    for kind in ["direct", "forwarded", "root"] {
        let mut r = Rig::new(
            r#"
local function parent(env)
  local ready=env.layout_of("measure")~=nil
  if ready then
    seen=env.awaiting_files() or env.awaiting_paste()
    won=env.request_files{tag={kind="winner"}}
    env.request_paste()
  end
  return column{width=450,height=150,row{key="measure",track_layout=true,width=80,height=20},
    lazy{key="other",query={width={below=550}},render=function() return text("retry") end},
    ready and text("gone") or (kind=="forwarded" and children() or component("demo/sub",{key="sub",fresh=true}))}
end
components={main=function(env)
  if kind=="root" then return parent(env) end
  return row{component("demo/relay",{key="relay",fresh=true},{component("demo/sub",{key="sub",fresh=true})})}
end,relay=parent,
sub=function(env)
  asked=env.request_files{tag={kind="omitted"}}
  env.request_paste()
  return text("sub")
end}
"#,
        );
        r.lua.globals().set("kind", kind).unwrap();
        let e = r.bounded_draw(0., "a");
        r.route(e);
        r.clean();
        assert!(r.lua.globals().get::<bool>("asked").unwrap(), "{kind}");
        assert!(!r.lua.globals().get::<bool>("seen").unwrap(), "{kind}");
        assert!(r.lua.globals().get::<bool>("won").unwrap(), "{kind}");
        let requests = r.core.take_file_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tag.get("kind"), Some(&Value::str("winner")));
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn a_retry_reads_dynamic_fields_only_when_the_builder_runs() {
    for group in ["unused", "expanded", "direct"] {
        let mut r = Rig::new(
            r#"
reads=0
components={main=function()
  local ready=false
  local item=memo("item", {}, function() return text("valid item") end)
  item.deps=nil
  setmetatable(item, {__index=function(_, k)
    if k=="deps" then
      reads=reads+1
      if reads>1 then assert(ready, "read before ready") end
      return {}
    end
  end})
  return column{width=450,height=150,
    lazy{key="other",query={width={below=550}},render=function() ready=true return text("new") end},
    group=="direct" and item or component("demo/relay",{key="relay",fresh=true},{item}),
    component("demo/sub",{key="sub",fresh=true})}
end,relay=function() return group=="expanded" and children() or text("nothing") end,
sub=function(env) env.request_paste() return text("sub") end}
"#,
        );
        r.lua.globals().set("group", group).unwrap();
        let e = r.bounded_draw(0., "a");
        r.route(e);
        r.clean();
        assert_eq!(
            r.lua.globals().get::<u64>("reads").unwrap(),
            if group == "unused" { 0 } else { 2 },
            "{group}"
        );
    }
}

#[test]
fn a_sibling_can_change_the_inputs_of_a_fill_that_places_a_requester() {
    for change in ["focus", "paste", "picker"] {
        for fresh in [false, true] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
  return column{width=450,height=150,
    row{key="a",label="A",focusable=true,width=50,height=20},
    lazy{key="other",query={width={below=550}},render=function()
      if change=="focus" then env.set_focus("a")
      elseif change=="paste" then env.request_paste()
      else assert(env.request_files{tag={kind="winner"}}) end
      if change~="picker" then won=env.request_files{tag={kind="winner"}} end
      if change~="paste" then paste_free=not env.awaiting_paste() env.request_paste() end
      return text("new")
    end},
    component("demo/relay",{key="relay",fresh=fresh})}
end,
relay=function(env)
  if change=="paste" and env.awaiting_paste() or change=="picker" and env.awaiting_files()
     or change=="focus" and env.focus then removed=true return text("gone") end
  return component("demo/sub",{key="sub",fresh=true})
end,
sub=function(env)
  ran=true
  if change~="picker" then assert(env.request_files{tag={kind="omitted"}}) end
  if change~="paste" then env.request_paste() end
  return text("sub")
end}
"#,
            );
            r.lua.globals().set("change", change).unwrap();
            r.lua.globals().set("fresh", fresh).unwrap();
            let e = r.bounded_draw(0., "a");
            r.route(e);
            r.clean();
            for name in ["ran", "removed", "won", "paste_free"] {
                if name == "won" && change == "picker" || name == "paste_free" && change == "paste"
                {
                    continue;
                }
                assert!(
                    r.lua.globals().get::<bool>(name).unwrap(),
                    "{name} {change} {fresh}"
                );
            }
            let requests = r.core.take_file_requests();
            assert_eq!(requests.len(), 1);
            assert_eq!(requests[0].tag.get("kind"), Some(&Value::str("winner")));
            assert_eq!(r.core.take_menu_actions().len(), 1);
        }
    }
}

#[test]
fn an_ancestor_does_not_omit_a_child_because_of_its_own_parked_request() {
    for fresh in [false, true] {
        for check in ["picker", "paste"] {
            for rival in [true, false] {
                let mut r = Rig::new(
                    r#"
components={main=function(env)
  root_busy=env.awaiting_files()
  return column{width=450,height=150,
    lazy{key="other",query={width={below=550}},render=function()
      if rival then
        rival_busy=env.awaiting_files() and env.awaiting_paste()
        won=env.request_files{tag={kind="rival"}}
        env.request_paste()
      end
      return text("new")
    end},
    component("demo/relay",{key="relay",fresh=fresh}),
    component("demo/post",{key="post",fresh=true})}
end,
relay=function(env)
  local files,paste=env.awaiting_files(),env.awaiting_paste()
  if check=="picker" and files or check=="paste" and paste then
    removed=true
    return text("gone")
  end
  return component("demo/sub",{key="sub",fresh=true})
end,
sub=function(env)
  if not asked then
    asked=env.request_files{tag={kind="child"}}
    env.request_paste()
  end
  return text("child")
end,
post=function(env)
  pending=env.awaiting_files() and env.awaiting_paste()
  return text("post")
end}
"#,
                );
                let globals = r.lua.globals();
                globals.set("fresh", fresh).unwrap();
                globals.set("check", check).unwrap();
                globals.set("rival", rival).unwrap();
                let ev = r.bounded_draw(0., "a");
                r.route(ev);
                r.clean();
                assert!(!globals.get::<bool>("root_busy").unwrap());
                assert!(!globals.get::<bool>("removed").unwrap());
                assert!(globals.get::<bool>("pending").unwrap());
                if rival {
                    assert!(globals.get::<bool>("rival_busy").unwrap());
                    assert!(!globals.get::<bool>("won").unwrap());
                }
                let requests = r.core.take_file_requests();
                assert_eq!(requests.len(), 1);
                assert_eq!(requests[0].tag.get("kind"), Some(&Value::str("child")));
                assert_eq!(r.core.take_menu_actions().len(), 1);
            }
        }
    }
}

#[test]
fn a_rival_cannot_rewrite_an_already_returned_parents_observations() {
    for change in ["focus", "paste", "picker", "late"] {
        for nested in [true, false] {
            let mut r = Rig::new(
                r#"
local function rival(env)
    if change=="focus" then env.set_focus(nested and 100 or "a")
    elseif change=="paste" then env.request_paste()
    elseif change=="picker" then assert(env.request_files{tag={kind="sibling"}}) end
    if change~="picker" then won=env.request_files{tag={kind="rival"}} end
    if change~="paste" then busy=env.awaiting_paste() env.request_paste() end
    if change=="late" then env.set_focus(nested and 100 or "a") end
    return text("new")
end
components={main=function(env)
    observed=env.focus~=nil or env.awaiting_paste() or env.awaiting_files()
    return column{width=450,height=150,
        row{key="a",label="A",focusable=true,width=50,height=20},
        lazy{key="other",query={width={below=550}},render=function()
          return nested and component("demo/rival",{}) or rival(env)
        end},
        component(change=="late" and "demo/later" or "demo/sub",{key="sub",fresh=true})}
end,
rival=rival,
later=function(env)
    if env.focus then return text("gone") end
    return component("demo/sub",{key="child",fresh=true})
end,
sub=function(env)
    if not asked then
      if change~="picker" then assert(env.request_files{tag={kind="child"}}) end
      if change~="paste" then env.request_paste() end
      asked=true
    end
    return text("child")
end}
"#,
            );
            let globals = r.lua.globals();
            globals.set("change", change).unwrap();
            globals.set("nested", nested).unwrap();
            let ev = r.bounded_draw(0., "a");
            r.route(ev);
            r.clean();
            let warnings = r.core.take_warnings();
            assert!(warnings.is_empty(), "{change} {nested} {warnings:?}");
            assert!(!globals.get::<bool>("observed").unwrap());
            assert!(globals.get::<bool>("asked").unwrap());
            if change != "picker" {
                assert!(
                    globals.get::<Option<bool>>("won").unwrap().is_some(),
                    "{change} {nested}"
                );
                assert!(!globals.get::<bool>("won").unwrap(), "{change} {nested}");
            }
            if change != "paste" {
                assert!(globals.get::<bool>("busy").unwrap(), "{change} {nested}");
            }
            let requests = r.core.take_file_requests();
            let count = usize::from(change != "late");
            assert_eq!(requests.len(), count);
            if let Some(request) = requests.first() {
                assert_eq!(
                    request.tag.get("kind"),
                    Some(&Value::str(if change == "picker" {
                        "sibling"
                    } else {
                        "child"
                    }))
                );
            }
            assert_eq!(r.core.take_menu_actions().len(), count);
        }
    }
}

#[test]
fn changed_props_affect_descendant_reservations_but_not_direct_commands() {
    for kind in ["child", "memo", "direct", "stable"] {
        for fresh in [false, true] {
            let mut r = Rig::new(
                r#"
local function ask(env)
  if not asked then
    asked=env.request_files{tag={kind="old"}}
    env.request_paste()
  end
  return text("first")
end
components={main=function(env)
  local ready=env.layout_of("box")~=nil
  return column{width=450,height=150,
    row{key="box",track_layout=true,width=80,height=20},
    lazy{key="other",query={width={below=550}},render=function()
      seen=env.awaiting_files() and env.awaiting_paste()
      won=env.request_files{tag={kind="winner"}}
      env.request_paste()
      return text("new")
    end},
    component("demo/relay",{key="relay",fresh=fresh,ready=kind~="stable" and ready}),
    component("demo/post",{key="post",fresh=true})}
end,
relay=function(env,p)
  if p.ready then return text("gone") end
  if kind=="direct" then return ask(env) end
  if kind=="memo" then return memo("question",{p.ready},function() return ask(env) end) end
  return component("demo/sub",{key="sub",fresh=true})
end,
sub=ask,
post=function(env)
  pending=env.awaiting_files() and env.awaiting_paste()
  return text("post")
end}
"#,
            );
            let g = r.lua.globals();
            g.set("kind", kind).unwrap();
            g.set("fresh", fresh).unwrap();
            let ev = r.bounded_draw(0., "a");
            r.route(ev);
            r.clean();
            let stable = matches!(kind, "direct" | "stable");
            assert!(g.get::<bool>("asked").unwrap());
            assert_eq!(g.get::<bool>("seen").unwrap(), stable, "{kind} {fresh}");
            assert_eq!(g.get::<bool>("won").unwrap(), !stable, "{kind} {fresh}");
            assert!(g.get::<bool>("pending").unwrap(), "{kind} {fresh}");
            let requests = r.core.take_file_requests();
            assert_eq!(requests.len(), 1);
            assert_eq!(
                requests[0].tag.get("kind"),
                Some(&Value::str(if stable { "old" } else { "winner" }))
            );
            assert_eq!(r.core.take_menu_actions().len(), 1);
        }
    }
}

#[test]
fn a_retry_tracks_returned_slots_providers_and_count_queries() {
    for mode in [
        "stable",
        "direct",
        "nested",
        "omit",
        "replace",
        "remove",
        "memo",
        "component",
    ] {
        let mut r = Rig::new(
            r#"
local function counted(env)
  if env.slot_contributors("bar")==0 then return text("gone") end
  if mode=="component" then return component("demo/ask",{key="sub",fresh=true}) end
  return components.ask(env)
end
components={
main=function(env)
  assert(env.add_extension("child",file))
  local ready=env.layout_of("box")~=nil
  local child=slot("bar",{key="tools",fresh=true,nested=mode=="nested",ready=mode~="stable" and ready})
  if mode=="omit" and ready then child=text("gone")
  elseif mode=="memo" then child=memo("m",{},function() return counted(env) end)
  elseif mode=="component" then child=component("demo/relay",{key="r",fresh=true}) end
  return column{width=450,height=150,
    row{key="box",track_layout=true,width=80,height=20},
    lazy{key="other",query={width={below=550}},render=function()
      if mode=="replace" then
        assert(env.set_contributions("child",{{slot="bar",component="first"},{slot="bar",component="replacement"}}))
      elseif mode=="remove" or mode=="memo" or mode=="component" then
        assert(env.set_contributions("child",{}))
      end
      seen=env.awaiting_files() and env.awaiting_paste()
      won=env.request_files{tag={kind="new"}}
      env.request_paste()
      return text("new")
    end}, child, component("demo/post",{key="post",fresh=true})}
end,
relay=counted,
ask=function(env)
  assert(env.request_files{tag={kind="original"}})
  env.request_paste()
  return text("requester")
end,
post=function(env)
  pending=env.awaiting_files() and env.awaiting_paste()
  return text("post")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("mode", mode).unwrap();
        g.set(
            "file",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/flow_contributor.lua"
            ),
        )
        .unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        let warnings = r.core.take_warnings();
        assert!(warnings.is_empty(), "{mode}: {warnings:?}");
        let stable = matches!(mode, "stable" | "direct");
        assert_eq!(g.get::<bool>("seen").unwrap(), stable, "{mode}");
        assert_eq!(g.get::<bool>("won").unwrap(), !stable, "{mode}");
        assert!(g.get::<bool>("pending").unwrap(), "{mode}");
        let requests = r.core.take_file_requests();
        assert_eq!(requests.len(), 1, "{mode}");
        assert_eq!(
            requests[0].tag.get("kind"),
            Some(&Value::str(if stable { "original" } else { "new" }))
        );
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn confirming_a_view_does_not_confirm_its_unreturned_lazy_renderers() {
    for picker in [true, false] {
        let mut r = Rig::new(
            r#"
components={main=function(env)
 return column{width=450,height=150,
    row{key="a",label="a",focusable=true,width=50,height=20},
    enabled and lazy{key="other",query={width={below=550}},render=function()
      env.set_focus("a")
      if picker then won=env.request_files{tag={kind="winner"}}
      else won=not env.awaiting_paste() env.request_paste() end
      return text("new")
    end} or text("none"),
    lazy{key="old",query={width={below=550}},render=function()
      if not enabled or env.is_focused("a") then return text("gone") end
      return component("demo/sub",{key="sub",fresh=true})
    end},
    component("demo/extra",{key="extra",fresh=true}),
    component("demo/post",{key="post",fresh=true})}
end,
extra=function(env)
  if enabled then
    if picker then env.request_paste() else env.request_files{tag={kind="extra"}} end
  end
  return text("extra")
end,
post=function(env)
  pending=env.awaiting_files() and env.awaiting_paste()
  return text("post")
end,
sub=function(env)
  asked=true
  if picker then assert(env.request_files{tag={kind="omitted"}}) else env.request_paste() end
  return text("sub")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("picker", picker).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        g.set("enabled", true).unwrap();
        let ev = r.bounded_draw(1., "b");
        r.route(ev);
        r.clean();
        for name in ["asked", "won", "pending"] {
            assert!(g.get::<bool>(name).unwrap(), "{name}, picker={picker}");
        }
        assert_eq!(r.core.take_file_requests().len(), 1);
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn a_removed_lazy_declaration_frees_the_picker() {
    for direct in [true, false] {
        let mut r = Rig::new(
            r#"
components={main=function(env)
 local ready=env.layout_of("box")~=nil
 return column{width=450,height=150,
    enabled and row{key="box",track_layout=true,width=80,height=20} or text("no box"),
    enabled and lazy{key="new",query={width={below=550}},render=function()
      won=env.request_files{tag={kind="new"}}
      return text("new")
    end} or text("none"),
    not ready and lazy{key="old",query={width={below=550}},render=function()
      if not enabled then return text("gone") end
      if direct then return components.sub(env) end
      return component("demo/sub",{key="sub",fresh=true})
    end} or text("gone"),
    component("demo/extra",{key="extra",fresh=true})}
end,
extra=function(env)
 if enabled then env.request_paste() end
 return text("extra")
end,
sub=function(env)
 asked=env.request_files{tag={kind="old"}}
 return text("sub")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("direct", direct).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        g.set("enabled", true).unwrap();
        let ev = r.bounded_draw(1., "b");
        r.route(ev);
        r.clean();
        for name in ["asked", "won"] {
            assert!(g.get::<bool>(name).unwrap(), "{name}, direct={direct}");
        }
        let requests = r.core.take_file_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tag.get("kind"), Some(&Value::str("new")));
    }
}

#[test]
fn stable_keys_determine_retry_priority_when_siblings_change() {
    for mode in [
        "slot",
        "explicit",
        "positional",
        "shifted",
        "default_key",
        "fractional",
        "button",
        "indexed",
        "edit",
        "inverse",
        "toggle",
        "group",
    ] {
        let mut r = Rig::new(
            r#"
contributes={["app.tools"]="old"}
components={main=function(env)
 local ready=env.layout_of("box")~=nil
 local kids={width=450,height=150,
    row{key="box",track_layout=true,width=80,height=20},
    lazy{key="other",query={width={below=550}},render=function()
      files,paste=env.awaiting_files(),env.awaiting_paste()
      won=env.request_files{tag={kind="new"}}
      env.request_paste()
      return text("new")
    end}}
 if ready then
   local cases={positional=row{key="fixed"},button=button{label="New",on_click="x"},
     indexed=row{index=278},fractional=row{index=278.9},edit=edit{label="New"},toggle=checkbox{label="New"},
     group=radio_group{label="New"}}
   table.insert(kids,cases[mode] or text("added"))
 elseif mode=="shifted" then table.insert(kids,row{key="fixed"})
 elseif mode=="inverse" then table.insert(kids,button{label="New",on_click="x"}) end
 if mode=="default_key" then
   table.insert(kids,slot("app.tools",{key=ready and "app.tools" or nil,fresh=true}))
 elseif mode=="slot" or mode=="explicit" then
   table.insert(kids,slot("app.tools",{key=mode=="explicit" and "explicit" or nil,fresh=true}))
 else table.insert(kids,component("demo/old",{fresh=true})) end
 return column(kids)
end,
old=function(env)
 if not asked then asked=env.request_files{tag={kind="old"}} env.request_paste() end
 return text("old")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("mode", mode).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        let stable = !matches!(mode, "shifted" | "inverse");
        assert!(g.get::<bool>("asked").unwrap(), "{mode}");
        for name in ["files", "paste"] {
            assert_eq!(g.get::<bool>(name).unwrap(), stable, "{mode} {name}");
        }
        assert_eq!(g.get::<bool>("won").unwrap(), !stable, "{mode}");
        let requests = r.core.take_file_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].tag.get("kind"),
            Some(&Value::str(if stable { "old" } else { "new" }))
        );
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn picker_and_paste_can_choose_retry_priority_independently() {
    for mask in 0..8 {
        let (picker_first, paste_first, keep) = (mask & 1 != 0, mask & 2 != 0, mask & 4 != 0);
        let mut r = Rig::new(
            r#"
components={main=function(env)
 local ready=env.layout_of("measure")~=nil
 return column{width=450,height=120,
   row{key="measure",track_layout=true,width=80,height=20},
   lazy{key="other",query={width={below=550}},render=function()
     files,paste=env.awaiting_files(),env.awaiting_paste()
     won=env.request_files{tag={kind="rival"}}
     env.request_paste()
     return text("new")
   end},
   component("demo/relay",{key="relay",fresh=true,ready=ready})}
end,
relay=function(env,p)
 if p.ready and not keep then return text("gone") end
 return component("demo/sub",{key="sub",fresh=true})
end,
sub=function(env)
 if not asked then
   asked=env.request_files{tag={kind="old"},retry_priority=picker_first and "first" or "settled"}
   env.request_paste{retry_priority=paste_first and "first" or "settled"}
 end
 return text("old")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        for (name, b) in [
            ("picker_first", picker_first),
            ("paste_first", paste_first),
            ("keep", keep),
        ] {
            g.set(name, b).unwrap();
        }
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        for (name, expected) in [
            ("asked", true),
            ("files", picker_first),
            ("paste", paste_first),
            ("won", !picker_first),
        ] {
            assert_eq!(
                g.get::<bool>(name).unwrap(),
                expected,
                "{name}, mask={mask}"
            );
        }
        let requests = r.core.take_file_requests();
        assert_eq!(
            requests.len(),
            usize::from(!picker_first || keep),
            "mask={mask}"
        );
        if let Some(req) = requests.first() {
            assert_eq!(
                req.tag.get("kind"),
                Some(&Value::str(if picker_first { "old" } else { "rival" }))
            );
        }
        assert_eq!(
            r.core.take_menu_actions().len(),
            usize::from(!paste_first || keep),
            "mask={mask}"
        );
        if !keep && (picker_first || paste_first) {
            assert!(r.core.owed().requested, "mask={mask}");
            r.draw(0.1, "b");
            r.clean();
            assert_eq!(g.get::<bool>("won").unwrap(), picker_first);
            assert_eq!(r.core.take_file_requests().len(), usize::from(picker_first));
            assert_eq!(r.core.take_menu_actions().len(), usize::from(paste_first));
        }
    }
}

#[test]
fn invalid_retry_priority_is_rejected_before_requesting() {
    let mut r = Rig::new(
        r#"
components={main=function(env)
 for _,ask in ipairs{env.request_files,env.request_paste} do
   for _,bad in ipairs{"typo",1} do
     local ok,err=pcall(ask,{retry_priority=bad})
     assert(not ok and tostring(err):find("retry_priority"))
   end
 end
 return text("done")
end}
"#,
    );
    r.draw(0., "a");
    r.clean();
    assert!(r.core.take_file_requests().is_empty());
    assert!(r.core.take_menu_actions().is_empty());
}

#[test]
fn invalidating_a_memo_drops_the_command_but_keeps_first_priority_until_frame_end() {
    for early in [true, false] {
        let mut r = Rig::new(
            r#"
components={main=function(env)
 local ready=env.layout_of("box")~=nil
 local owner=memo("old",{ready},function()
   if not ready then
     asked=env.request_files{tag="old",retry_priority="first"}
     env.request_paste{retry_priority="first"}
   else dropped=true end
   return text("old")
 end)
 local other=lazy{key="other",query={width={below=550}},render=function()
   files,paste=env.awaiting_files(),env.awaiting_paste()
   won=env.request_files{tag="rival"}
   env.request_paste()
   return text("rival")
 end}
 return column{width=450,height=100,row{key="box",track_layout=true,width=80,height=20},
   early and owner or other,early and other or owner}
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("early", early).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        for name in ["asked", "dropped", "files", "paste"] {
            assert!(g.get::<bool>(name).unwrap(), "{name}, early={early}");
        }
        assert!(!g.get::<bool>("won").unwrap());
        assert!(r.core.take_file_requests().is_empty());
        assert!(r.core.take_menu_actions().is_empty());
        assert!(r.core.owed().requested);
        r.draw(0.1, "b");
        r.clean();
        assert!(g.get::<bool>("won").unwrap());
        assert_eq!(r.core.take_file_requests().len(), 1);
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn empty_lazy_renderers_release_removed_requesters() {
    for mode in ["empty", "nil", "absent", "direct"] {
        let mut r = Rig::new(
            r#"
components={main=function(env)
 local ready=env.layout_of("box")~=nil
 local function old()
   if not enabled or ready then
     if mode=="empty" then return {} end
     return nil
   end
   if mode=="direct" then return components.sub(env) end
   return component("demo/sub",{key="sub",fresh=true})
 end
 return column{width=450,height=150,
    enabled and row{key="box",track_layout=true,width=80,height=20} or text("no box"),
    lazy{key="old",query={width={below=550}},render=((mode~="absent" and mode~="direct") or not ready) and old or nil},
    enabled and lazy{key="new",query={width={below=550}},render=function()
      files,paste=env.awaiting_files(),env.awaiting_paste()
      won=env.request_files{tag="new"}
      env.request_paste()
      return text("new")
    end} or text("none")}
end,
sub=function(env)
 asked=env.request_files{tag="old"}
 env.request_paste()
 return text("sub")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("mode", mode).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        g.set("enabled", true).unwrap();
        let ev = r.bounded_draw(1., "b");
        r.route(ev);
        r.clean();
        for name in ["asked", "won"] {
            assert!(g.get::<bool>(name).unwrap(), "{name}, mode={mode}");
        }
        for name in ["files", "paste"] {
            assert!(!g.get::<bool>(name).unwrap(), "{name}, mode={mode}");
        }
        let requests = r.core.take_file_requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].tag, Value::str("new"));
        assert_eq!(r.core.take_menu_actions().len(), 1);
    }
}

#[test]
fn a_file_picker_tag_alone_can_answer_a_wait_across_redraws() {
    for delayed in [false, true] {
        let mut r = Rig::new(
            r#"
local ask
local job=flow.component(function()
 local answer,ev=flow.wait(function(reply)
   if not sent then sent=ask{tag=reply("selected")} end
   return text("waiting")
 end,1000)
 got=answer
 path=ev.files.paths[1]
end)
components={main=function(env,props,inst)
 ask=env.request_files
 local tree=job(env,props,inst)
 ask=nil
 return tree
end}
"#,
        );
        r.fresh = true;
        r.draw(0., "a");
        r.draw(0.01, "a");
        r.draw(0.02, "a");
        r.clean();
        let g = r.lua.globals();
        assert!(g.get::<bool>("sent").unwrap());
        if delayed {
            r.draw(0.03, "a");
        }
        assert_eq!(r.core.take_file_requests().len(), 1);
        if delayed {
            r.draw(0.04, "a");
            r.draw(0.05, "a");
        }
        let batch = r
            .core
            .handle_input(kui_core::InputEvent::Files(vec!["a.md".into()]));
        if delayed {
            r.draw(0.06, "a");
        }
        r.route(batch);
        r.clean();
        assert_eq!(
            g.get::<Option<String>>("got").unwrap().as_deref(),
            Some("selected")
        );
        assert_eq!(g.get::<String>("path").unwrap(), "a.md");
    }
}

#[test]
fn a_surviving_paste_keeps_its_place_between_clipboard_writes_on_retry() {
    use kui_core::MenuAction;
    for priority in ["settled", "first"] {
        let mut r = Rig::new(
            r#"
components={main=function(env)
  return column{width=450,height=120,
    component("demo/owner",{key="owner",fresh=true}),
    lazy{key="other",query={width={below=550}},render=function()
      retried=true
      return text("small")
    end}}
end,
owner=function(env)
  if not asked then
    asked=true
    env.set_clipboard("before")
    env.request_paste{retry_priority=priority}
    env.set_clipboard("after")
  end
  return text("owner")
end}
"#,
        );
        r.fresh = true;
        let g = r.lua.globals();
        g.set("priority", priority).unwrap();
        let ev = r.bounded_draw(0., "a");
        r.route(ev);
        r.clean();
        assert!(g.get::<bool>("retried").unwrap());
        let actions = r.core.take_menu_actions();
        assert!(
            matches!(actions.as_slice(),[
            MenuAction::SetClipboard{text:before,..},
            MenuAction::Paste,
            MenuAction::SetClipboard{text:after,..}
        ] if before=="before" && after=="after"),
            "{priority} {actions:?}"
        );
    }
}

#[test]
fn only_the_settled_audio_declaration_can_answer_a_flow() {
    for omit in [true, false] {
        let mut r = Rig::new(
            r#"
local measured
local job=flow.component(function()
 got=flow.wait(function(reply)
   if measured then final=true else provisional=true end
   return column{width=450,height=120,
      row{key="box",track_layout=true,width=80,height=20},
      (not measured or not omit) and audio{key="sample",src=sound,tag=reply(measured and "new" or "old")} or text("silent"),
      lazy{key="other",query={width={below=550}}, render=function() return text("small") end}}
 end)
end)
components={main=function(env,props,inst)
 measured=env.layout_of("box")~=nil
 return job(env,props,inst)
end}
"#,
        );
        r.fresh = true;
        add_test_sound(&mut r);
        let g = r.lua.globals();
        g.set("omit", omit).unwrap();
        r.draw(0., "a");
        r.draw(0.01, "a");
        let ev = r.bounded_draw(0.02, "a");
        r.route(ev);
        r.clean();
        for name in ["provisional", "final"] {
            assert!(g.get::<bool>(name).unwrap(), "{name}");
        }
        if omit {
            assert!(r.core.take_audio_commands().is_empty());
        } else {
            let id = playback(&mut r);
            r.core.audio_ended(id);
            let events = r.core.take_pending_events();
            r.route(events);
            r.clean();
            assert_eq!(g.get::<String>("got").unwrap(), "new");
        }
    }
}

#[test]
fn a_rust_placed_component_releases_its_reservation_on_omission() {
    for priority in ["first", "settled"] {
        for files in [false, true] {
            let mut r = Rig::new(
                r#"
components={main=function(env)
 if files then assert(env.request_files{retry_priority=priority})
 else env.request_paste{retry_priority=priority} end
 return text("one-shot")
end}
"#,
            );
            r.lua.globals().set("files", files).unwrap();
            r.lua.globals().set("priority", priority).unwrap();
            let mut passes = 0;
            r.core
                .build_settled(Size::new(850., 560.), 1., Some(&mut r.exts), |ui| {
                    passes += 1;
                    ui.configure_root(NodeSpec::column().fill());
                    ui.lazy(kui_core::Needs::w(20.), |_| {});
                    if passes == 1 {
                        ui.component("demo/main", &Value::map([("key", Value::str("requester"))]));
                    } else if files {
                        assert!(!ui.request_files(kui_core::FileDialog::open()));
                    } else {
                        assert!(ui.awaiting_paste());
                        ui.request_paste();
                    }
                });
            r.clean();
            assert_eq!(passes, 2);
            assert!(r.core.take_menu_actions().is_empty());
            assert!(r.core.take_file_requests().is_empty());
            assert!(r.core.owed().requested, "files={files}");
        }
    }
}

#[test]
fn a_build_already_paying_a_lazy_retry_keeps_its_presented_requests() {
    let mut r = Rig::new(
        r#"
components={main=function(env)
 local kids={width=450,height=120,
    lazy{key="a",query={width={below=550}},render=function() return text("a") end}}
 if enabled then
    table.insert(kids,component("demo/sub",{key="sub"}))
    table.insert(kids,lazy{key="b",query={width={below=550}},render=function() return text("b") end})
 end
 return column(kids)
end,
sub=function(env)
 if not asked then
    asked=env.request_files{tag="chosen"}
    env.request_paste{retry_priority="first"}
 end
 return text("sub")
end}
"#,
    );
    r.fresh = true;
    r.draw(0., "a");
    assert!(r.core.rerun_owed());
    let g = r.lua.globals();
    g.set("enabled", true).unwrap();
    let ev = r.bounded_draw(0.01, "b");
    r.route(ev);
    r.clean();
    assert!(g.get::<bool>("asked").unwrap());
    assert_eq!(r.core.take_file_requests().len(), 1);
    assert_eq!(r.core.take_menu_actions().len(), 1);
}

#[test]
fn a_context_menu_opened_during_retry_keeps_its_own_editor() {
    let mut r = Rig::new(
        r#"
components={main=function(env)
 if open then
   assert(env.open_menu(open,90,60,{{label="Paste",role="paste"}}))
   open=nil
 end
 return column{width=450,height=160,
    edit{key="a",label="First",initial="abc",width=150,height=30},
    edit{key="b",label="Second",initial="def",width=150,height=30},
    resize and lazy{key="other",query={width={below=550}},render=function()
       retried=true
       return text("small")
    end} or text("before")}
end}
"#,
    );
    r.fresh = true;
    r.core.set_native_menus(true);
    r.settle(0., "a");
    let first = r.node("First").0;
    let second = r.node("Second").0;
    let g = r.lua.globals();
    r.core.set_focus(Some(first));
    g.set("open", "a").unwrap();
    r.draw(0.3, "a");
    assert!(r.core.close_menu());
    r.core.set_focus(Some(second));
    g.set("open", "b").unwrap();
    g.set("resize", true).unwrap();
    let events = r.bounded_draw(1., "b");
    r.route(events);
    r.clean();
    assert!(g.get::<bool>("retried").unwrap());
    let events = r.core.activate_menu_item(0).unwrap();
    r.route(events);
    assert_eq!(r.core.focus(), Some(second));
    assert!(r.core.awaiting_paste());
    let events = r.core.handle_input(kui_core::InputEvent::Paste {
        text: "PASTED".into(),
        marks: Default::default(),
    });
    r.route(events);
    assert_eq!(r.core.edit.text(first).as_deref(), Some("abc"));
    assert!(r.core.edit.text(second).unwrap().contains("PASTED"));
}

#[test]
fn a_child_can_request_paste_for_an_editor_in_its_still_building_parent() {
    for mode in ["parent", "host", "replacement"] {
        let mut r = Rig::new(
            r#"
components={main=function(env,p)
 return component(p.stage=="old" and "demo/old" or "demo/new",{key="same"})
end,
old=function()
 return column{width=350,height=120,edit{key="name",label="Old",initial="hi",width=150,height=30}}
end,
new=function()
 return column{width=350,height=120,
   edit{key="name",label="Name",autofocus=true,initial="hi",width=150,height=30},
   component("demo/child",{key="child"})}
end,
child=function(env)
 env.request_paste()
 return text("paste")
end}
"#,
        );
        let mut old_key = None;
        if mode == "replacement" {
            r.draw(0., "old");
            old_key = Some(r.node("Old").0);
            assert_eq!(r.core.focus(), None);
        }
        if mode == "host" {
            let mut ui = r.core.frame_with(Size::new(850., 560.), 1., &mut r.exts);
            ui.configure_root(NodeSpec::column().fill());
            ui.text_edit(
                "name",
                "hi",
                &kui_core::EditOptions {
                    autofocus: true,
                    ..Default::default()
                },
                NodeSpec::row().size(150., 30.),
            );
            ui.component("demo/child", &Value::Null);
            ui.finish();
        } else {
            r.draw(0., "a");
        }
        r.clean();
        let editor = r.core.focus().unwrap();
        if let Some(old) = old_key {
            assert_eq!(editor, old);
        }
        assert!(r.core.awaiting_paste());
        let events = r.core.handle_input(kui_core::InputEvent::Paste {
            text: "PASTED".into(),
            marks: Default::default(),
        });
        r.route(events);
        r.clean();
        assert!(
            r.core.edit.text(editor).unwrap().contains("PASTED"),
            "mode={mode}"
        );
    }
}

#[test]
fn retagging_a_completed_sound_cannot_retain_a_lua_answer() {
    for outcome in ["ended", "refused", "stopped"] {
        let mut r = Rig::new(
            r#"
            weak=setmetatable({},{__mode="v"})
            components={main=flow.component(function()
              flow.wait(function(reply)
                if step=="gone" then return text("silent") end
                local tag
                if step=="tag" then
                  local value={}
                  weak[1]=value
                  tag=reply(value)
                end
                return audio{key="x",src=sound,finish=true,tag=tag}
              end)
            end)}
            "#,
        );
        r.fresh = true;
        add_test_sound(&mut r);
        r.settle(0., "a");
        let id = playback(&mut r);
        if outcome == "refused" {
            r.core.audio_refused(id);
            r.core.take_warnings();
        } else if outcome == "stopped" {
            r.core.stop(id, 0.);
        } else {
            r.core.audio_ended(id);
        }
        assert!(r.core.take_pending_events().is_empty());
        r.lua.globals().set("step", "tag").unwrap();
        r.draw(1., "a");
        r.lua.globals().set("step", "gone").unwrap();
        r.settle(2., "a");
        r.clean();
        r.lua.gc_collect().unwrap();
        r.lua.gc_collect().unwrap();
        assert!(
            r.lua.load("return weak[1]==nil").eval::<bool>().unwrap(),
            "outcome={outcome}"
        );
        r.core.audio_ended(id);
        assert!(r.core.take_pending_events().is_empty());
    }
}
