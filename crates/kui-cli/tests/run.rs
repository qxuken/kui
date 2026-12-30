//! The `kui` runner end to end (ADR 0064): apps written to a scratch folder
//! and run headless by the built binary, each ending itself with
//! `kui.exit`, their output read back.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const KUI: &str = env!("CARGO_BIN_EXE_kui");

#[test]
fn run_preserves_native_chrome_on_an_ordinary_sample() {
    let dir = app(
        "presentation-preserves-chrome",
        &[(
            "main.lua",
            r#"
      function view(env)
        assert(not env.window.custom_chrome, "ordinary samples must keep native window decorations")
        print("native chrome preserved")
        kui.exit(0)
        return column { text("Sample") }
      end
    "#,
        )],
    );
    let output = kui(&dir, &["run", "--headless"], 20);
    let text = out(&output);
    assert!(
        output.status.success() && text.contains("native chrome preserved"),
        "{text}"
    );
}

#[test]
fn presentation_export_is_an_isolated_fixed_clock_png_sequence() {
    let dir = app(
        "presentation-export",
        &[(
            "main.lua",
            r#"
      local kit = require("kit.ui")
      require("kit.presentation")({ theme = "minimal", settings = { sizes = { heading = 58 } }, slides = {
        { key = "clock", title = "A fixed clock", notes = "Private notes stay off the audience",
          activate = function() error("export activated live work") end,
          view = function(c)
            assert(c.mode == "snapshot" and c.now == 2500)
            return c.content({ title = "A fixed clock" }, {
              c.reveal(1, { kit.paragraph({ text = tostring(c.now) }) }) })
          end },
      } })
    "#,
        )],
    );
    let args = [
        "run",
        "--export",
        "slides",
        "--steps",
        "--time",
        "2500",
        "--size",
        "800x600",
        "--appearance",
        "light",
    ];
    for run in 0..2 {
        let output = kui(&dir, &args, 20);
        let text = out(&output);
        assert!(
            output.status.success() && !text.contains("warning ["),
            "{text}"
        );
        let png = std::fs::read(dir.join("slides/0002.png")).unwrap();
        assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 800);
        assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 600);
        if run == 0 {
            std::fs::write(dir.join("first.png"), &png).unwrap();
        } else {
            assert_eq!(png, std::fs::read(dir.join("first.png")).unwrap());
        }
    }
    let manifest = std::fs::read_to_string(dir.join("slides/manifest.json")).unwrap();
    for field in [
        "\"key\":\"clock\"",
        "\"step\":0",
        "\"step\":1",
        "\"timestamp_ms\":2500",
    ] {
        assert!(manifest.contains(field), "missing {field}: {manifest}");
    }
    assert!(!manifest.contains("Private notes"));
}

#[test]
fn presentation_navigation_lifecycle_and_reload_match_the_shared_contract() {
    let dir = app(
        "presentation-contract",
        &[
            (
                "main.lua",
                include_str!("../../../addons/kit/tests/presentation.lua"),
            ),
            (
                "presentation-navigation.json",
                include_str!("../../../addons/kit/tests/presentation-navigation.json"),
            ),
        ],
    );
    let output = kui(&dir, &["run", "--headless"], 20);
    let text = out(&output);
    assert!(
        output.status.success() && text.contains("presentation contract OK"),
        "{text}"
    );
}

/// A fresh folder holding `files`.
fn app(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("kui-cli-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    dir
}

/// Pick a refused TCP endpoint rather than relying on a well-known port
/// that may have a service or be filtered by WSL's localhost bridge.
fn refused_http() -> (Option<socket2::Socket>, String) {
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)
        .expect("TCP socket");
    socket
        .bind(&std::net::SocketAddr::from(([127, 0, 0, 1], 0)).into())
        .expect("reserve a refused port");
    let addr = socket.local_addr().unwrap().as_socket().unwrap();
    // Windows and Linux refuse a bound, non-listening socket, which also
    // reserves the port. macOS instead drops the SYN until it times out:
    // release its reservation before asking for a refusal there.
    let socket = if cfg!(target_os = "macos") {
        drop(socket);
        None
    } else {
        Some(socket)
    };
    let error = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .expect_err("the fixture must not accept a connection");
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionRefused);
    (socket, format!("http://{addr}/"))
}

fn app_with_refused_http(name: &str, files: &[(&str, &str)]) -> (PathBuf, Option<socket2::Socket>) {
    let (socket, url) = refused_http();
    let sources: Vec<_> = files
        .iter()
        .map(|(path, source)| (*path, source.replace("http://127.0.0.1:9/", &url)))
        .collect();
    let files: Vec<_> = sources
        .iter()
        .map(|(path, source)| (*path, source.as_str()))
        .collect();
    (app(name, &files), socket)
}

/// Runs `kui <args>` in `dir`, killing it past `secs` (times
/// `KUI_TEST_TIMEOUT_SCALE`, for a slow machine) and saying so.
///
/// Its output is read while it runs, a thread per pipe: a pipe nobody
/// reads holds about 4 KB on Windows (64 on the unixes), and a run that
/// wrote more blocked on its own write until it was killed here, its
/// output lost — three tests failed on the first Windows runner that way,
/// reading as apps that said nothing.
fn kui(dir: &Path, args: &[&str], secs: u64) -> Output {
    let mut cmd = Command::new(KUI);
    cmd.args(args).current_dir(dir);
    run_kui(cmd, secs)
}

fn scaled_timeout(secs: u64) -> Duration {
    let scale: f64 = std::env::var("KUI_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    Duration::from_secs((secs as f64 * scale).ceil() as u64)
}

/// Both launch helpers drain pipes while running and report their deadline.
fn run_kui(mut cmd: Command, secs: u64) -> Output {
    use std::io::Read;
    let timeout = scaled_timeout(secs);
    let description = format!("{cmd:?}");
    let mut child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run kui");
    fn drain(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            buf
        })
    }
    let stdout = drain(child.stdout.take().unwrap());
    let stderr = drain(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            eprintln!("{description}: killed after {} s", timeout.as_secs());
            break child.wait().unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    Output {
        status,
        stdout: stdout.join().unwrap(),
        stderr: stderr.join().unwrap(),
    }
}

fn out(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn the_modules_answer_from_a_task() {
    let dir = app(
        "modules",
        &[
            (
                "main.lua",
                r#"
            print("json", kui.json.encode({ b = 1, a = { 1, 2 } }))
            print("toml", kui.toml.decode("x = 1\n[t]\ny = 'z'").t.y)
            print("yaml", kui.yaml.decode("a: [1, 2]").a[2])
            print("env", kui.env.FROM_DOTENV, kui.env.KEPT)
            kui.fs.write("out/a.txt", "hello")
            print("fs", kui.fs.read("out/a.txt"), kui.fs.exists("nope"))
            kui.spawn(function()
              local t0 = kui.now()
              kui.sleep(40)
              print("slept", kui.now() - t0 >= 35)
              local db = kui.sqlite.open(":memory:")
              db:exec("create table t(x); insert into t values (1); insert into t values (2);")
              db:exec("insert into t values (:v)", { v = 4 })
              print("sql", #db:query("select * from t"), db:first("select sum(x) s from t").s)
              -- `echo` is cmd's own on Windows, a program only where Git's
              -- tools are on PATH (GitHub's runner, not every machine)
              local p = kui.platform == "windows"
                and kui.process.run("cmd", { "/c", "echo hi" })
                or kui.process.run("echo", { "hi" })
              print("proc", p.code, p.stdout:gsub("%s+$", ""))
              local s = kui.http.serve { port = 0 }
              s:get("/api/:name", function(req) return { hello = req.params.name, q = req.query.q } end)
              s:post("/echo", function(req) return { got = req.json.x } end)
              local base = "http://127.0.0.1:" .. s.port
              local r = kui.http.get(base .. "/api/kit?q=1")
              print("get", r.status, r.json.hello, r.json.q)
              local e = kui.http.post(base .. "/echo", { json = { x = 7 } })
              print("post", e.json.got)
              print("404", kui.http.get(base .. "/nope").status)
              kui.exit(3)
            end)
            "#,
            ),
            (".env", "FROM_DOTENV=yes\nKEPT=from-file\n"),
        ],
    );
    let o = Command::new(KUI)
        .args(["run", "--headless", "."])
        .current_dir(&dir)
        .env("KEPT", "from-process")
        .output()
        .unwrap();
    let s = out(&o);
    for want in [
        "json\t{\"a\":[1,2],\"b\":1}",
        "toml\tz",
        "yaml\t2",
        "env\tyes\tfrom-process",
        "fs\thello\tfalse",
        "slept\ttrue",
        "sql\t3\t7",
        "proc\t0\thi",
        "get\t200\tkit\t1",
        "post\t7",
        "404\t404",
    ] {
        assert!(s.contains(want), "missing {want:?} in:\n{s}");
    }
    assert_eq!(o.status.code(), Some(3), "kui.exit's code is the process's");
}

#[test]
fn a_waiting_call_outside_a_task_blocks_and_answers() {
    let dir = app(
        "blocking",
        &[(
            "main.lua",
            r#"
            local t0 = kui.now()
            kui.sleep(30)
            print("top-level sleep", kui.now() - t0 >= 25)
            local db = kui.sqlite.open("data.db")
            db:exec("create table if not exists t(x)")
            print("db", db:first("select count(*) n from t").n)
            kui.exit(0)
            "#,
        )],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(s.contains("top-level sleep\ttrue"), "{s}");
    assert!(s.contains("db\t0"), "{s}");
}

#[test]
fn a_worker_hands_back_a_channel_and_teal_runs_as_it_is() {
    let dir = app(
        "worker",
        &[
            (
                "jobs/sum.lua",
                r#"
                function on_message(msg)
                  local xs = {}
                  for i = 1, msg.n do xs[i] = i * 2 end
                  kui.dispatch({ kind = "done", rows = channel { x = xs } })
                end
                "#,
            ),
            (
                "main.tl",
                r#"
                local record Done
                  kind: string
                  rows: kui.Channel
                end
                global function update(m: any)
                  local d = m as Done
                  if d.kind == "done" then
                    print("worker", #d.rows, d.rows:get(9, "x"))
                    kui.exit(0)
                  end
                end
                kui.worker("jobs/sum.lua"):dispatch({ n = 10 })
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(out(&o).contains("worker\t10\t20"), "{}", out(&o));
    let c = kui(&dir, &["check"], 60);
    assert!(out(&c).contains("ok: 1 file(s) checked"), "{}", out(&c));
}

/// `kui.trace` (ADR 0075): a recording opened as channels, filtered, a
/// frame's detail read; then the file grows, `update` is handed the
/// message `open` was given, and a poll appends what came — all in Teal,
/// which `kui check` takes as it is.
#[test]
fn a_recording_opens_as_channels_and_its_growth_reaches_update() {
    let bytes = kui_trace::synth::Synth {
        frames: 300,
        ..Default::default()
    }
    .trace()
    .to_bytes();
    let half = bytes.len() / 2;
    let dir = app(
        "trace",
        &[(
            "main.tl",
            r#"
            local rec = kui.trace.open("a.kuitrace", { message = { kind = "moved" } })
            local first = #rec.frames
            print("opened", first > 50, #rec.spans > 500, rec.spans.names[1])
            local f = rec:frame(3)
            print("frame", f.verdict.kind ~= nil, f.phases.build > 0)
            local kept = rec:filter { origins = { "host" } }
            print("filtered", kept > 0, kept < #rec.spans + 1, rec.filtered)
            rec:filter()
            local ok, err = kui.trace.try_open("missing.kuitrace")
            print("missing", ok, (err as string):find("missing") ~= nil)
            global function update(m: any)
              local msg = m as {string:any}
              if msg.kind == "moved" then
                local state = rec:poll()
                print("grew", state, #rec.frames > first)
                kui.exit(0)
              end
            end
            kui.fs.append("a.kuitrace", kui.fs.read("rest.bin"))
            "#,
        )],
    );
    std::fs::write(dir.join("a.kuitrace"), &bytes[..half]).unwrap();
    std::fs::write(dir.join("rest.bin"), &bytes[half..]).unwrap();
    let o = kui(&dir, &["run", "--headless"], 30);
    let s = out(&o);
    assert!(s.contains("opened\ttrue\ttrue\tname"), "{s}");
    assert!(s.contains("frame\ttrue\ttrue"), "{s}");
    assert!(s.contains("filtered\ttrue\ttrue\ttrue"), "{s}");
    assert!(s.contains("missing\tfalse\ttrue"), "{s}");
    assert!(s.contains("grew\tmore\ttrue"), "{s}");
    let c = kui(&dir, &["check"], 60);
    assert!(out(&c).contains("ok: 1 file(s) checked"), "{}", out(&c));
}

/// kui-perf (ADR 0075): its own headless test over a made-up recording —
/// the keys, the filters, the lanes, Live and the drawn menus — passes,
/// and the app type-checks as `kui check` reads it.
#[test]
fn kui_perf_drives_and_checks() {
    let bytes = kui_trace::synth::Synth {
        frames: 1200,
        ..Default::default()
    }
    .trace()
    .to_bytes();
    let dir = app("kui-perf", &[]);
    std::fs::create_dir_all(&dir).unwrap();
    let half = bytes.len() / 2;
    let a = dir.join("a.kuitrace");
    let rest = dir.join("rest.bin");
    std::fs::write(&a, &bytes[..half]).unwrap();
    std::fs::write(&rest, &bytes[half..]).unwrap();
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/kui-perf");
    let o = kui(
        &tool,
        &[
            "run",
            "test",
            "--headless",
            "--",
            a.to_str().unwrap(),
            rest.to_str().unwrap(),
        ],
        60,
    );
    let s = out(&o);
    assert!(s.contains("all passed"), "{s}");

    // The pointer-driven cases redraw the inspector after each action.
    // A short recording exercises the menus without redrawing the large
    // trace used for the timeline and filter assertions above.
    let menu_bytes = kui_trace::synth::Synth {
        frames: 24,
        ..Default::default()
    }
    .trace()
    .to_bytes();
    let (initial, remaining) = menu_bytes.split_at(menu_bytes.len() / 2);
    let recording = dir.join("menu.kuitrace");
    let growing = dir.join("menu-growing.kuitrace");
    let menu_rest = dir.join("menu-rest.bin");
    std::fs::write(&recording, &menu_bytes).unwrap();
    std::fs::write(&growing, initial).unwrap();
    std::fs::write(&menu_rest, remaining).unwrap();
    let mut menus = Command::new(KUI);
    menus
        .current_dir(&tool)
        // All cases share one file deadline. Scale it with the outer process
        // deadline for captures on the Windows software adapter.
        .args(["test", "test/fixtures/menus.lua", "--timeout"])
        .arg(scaled_timeout(60).as_millis().to_string())
        .arg("--output")
        .arg(dir.join("menu-results"))
        .env("KUI_PERF_TEST_RECORDING", &recording)
        .env("KUI_PERF_TEST_GROWING", &growing)
        .env("KUI_PERF_TEST_REST", &menu_rest);
    let o = run_kui(menus, 90);
    assert!(o.status.success(), "{}", out(&o));
    let c = kui(&tool, &["check"], 60);
    assert!(out(&c).contains("ok: 3 file(s) checked"), "{}", out(&c));
}

/// The public CLI and Lua facade cross the same query seam, including
/// expanded scope, filters, stable references and result completeness.
#[test]
fn perf_queries_match_lua_without_starting_a_window() {
    let dir = app(
        "perf-query-contract",
        &[(
            "main.lua",
            r#"
        local rec=kui.trace.open(kui.args[1],{watch=false})
        rec:filter{hide_names={"devtools"},name="fill"}
        local q=rec:query("spans",{first_frame=10,last_frame=20,all=true})
        kui.fs.write("lua.json",kui.json.encode(q))
        local first=rec.spans:get(0,"id")
        local detail=rec:span_id(first)
        rec:filter{name="no match"}
        assert(rec:span_id(first).id==detail.id)
        assert(rec:span_id(first).parent==detail.parent)
        assert(rec:frame_id(40).frame==40)
        package.path = kui.args[2] .. "/?.tl;" .. package.path
        local inspector=require("inspector")
        local raw=kui.trace.open("unframed.kuitrace",{watch=false})
        local st=inspector.new(raw,{lanes={}})
        inspector.restat(st)
        assert(st.stats.summary.frames==0 and #st.stats.spans>0)
        assert(st.tables.spans:get(0,"per_frame")=="—","unframed costs have no per-frame denominator")
        kui.exit(0)
    "#,
        )],
    );
    let trace = kui_trace::synth::Synth {
        frames: 40,
        ..Default::default()
    }
    .trace();
    std::fs::write(dir.join("run.kuitrace"), trace.to_bytes()).unwrap();
    let mut unframed = trace.clone();
    unframed
        .records
        .retain(|r| matches!(r, kui_trace::Record::Span(_)));
    std::fs::write(dir.join("unframed.kuitrace"), unframed.to_bytes()).unwrap();
    let output = kui(
        &dir,
        &[
            "perf",
            "spans",
            "run.kuitrace",
            "--frames",
            "10:20",
            "--name",
            "fill",
            "--all",
            "--json",
        ],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    let native = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/kui-perf");
    let output = kui(
        &dir,
        &[
            "run",
            "--headless",
            "--",
            "run.kuitrace",
            tool.to_str().unwrap(),
        ],
        20,
    );

    assert!(output.status.success(), "{}", out(&output));
    let lua =
        kui_core::json::parse(&std::fs::read_to_string(dir.join("lua.json")).unwrap()).unwrap();
    // Lua uses nil for unavailable optional fields, so encoding its table
    // omits those keys; CLI JSON spells the same absence as null.
    fn without_null_fields(v: kui_core::Value) -> kui_core::Value {
        use kui_core::Value;
        match v {
            Value::Map(fs) => Value::Map(
                fs.into_iter()
                    .filter(|(_, v)| !matches!(v, Value::Null))
                    .map(|(k, v)| (k, without_null_fields(v)))
                    .collect(),
            ),
            Value::List(vs) => Value::List(vs.into_iter().map(without_null_fields).collect()),
            v => v,
        }
    }
    for key in [
        "data",
        "scope",
        "filters",
        "matched",
        "returned",
        "truncated",
        "timing_scope",
        "limitations",
    ] {
        assert_eq!(
            native.get(key).cloned().map(without_null_fields),
            lua.get(key).cloned().map(without_null_fields),
            "{key}"
        );
    }
    let scope = native.get("scope").unwrap();
    assert_eq!(scope.get_int("frame_count"), Some(11));
    let output = kui(
        &dir,
        &["perf", "frames", "run.kuitrace", "--limit", "2", "--json"],
        20,
    );
    let rows = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(rows.get_int("matched"), Some(40));
    assert_eq!(rows.get_int("returned"), Some(2));
    assert_eq!(rows.get_int("omitted"), Some(38));
    let output = kui(
        &dir,
        &[
            "perf",
            "summary",
            "run.kuitrace",
            "--frames",
            "9999:10000",
            "--json",
        ],
        20,
    );
    let empty = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(empty.get("data").unwrap().get_int("frames"), Some(0));
    let output = kui(
        &dir,
        &[
            "perf",
            "summary",
            "run.kuitrace",
            "--time",
            "100ms:100.1ms",
            "--json",
        ],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    let timed = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert!(timed.get("scope").unwrap().get_int("frame_count").unwrap() > 0);
    let output = kui(
        &dir,
        &[
            "perf",
            "compare",
            "run.kuitrace",
            "run.kuitrace",
            "--before-frames",
            "1:10",
            "--after-frames",
            "11:30",
            "--all",
            "--json",
        ],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    let compared = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(
        compared
            .get("before")
            .unwrap()
            .get("scope")
            .unwrap()
            .get_int("frame_count"),
        Some(10)
    );
    assert_eq!(
        compared
            .get("after")
            .unwrap()
            .get("scope")
            .unwrap()
            .get_int("frame_count"),
        Some(20)
    );
    let text = kui(&dir, &["perf", "spans", "run.kuitrace", "--limit", "2"], 20);
    assert!(text.status.success(), "{}", out(&text));
    assert!(out(&text).contains("omitted"));
    let bad = kui(
        &dir,
        &[
            "perf",
            "frames",
            "run.kuitrace",
            "--time",
            "NaNs:1s",
            "--json",
        ],
        20,
    );
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
}

#[test]
fn perf_stale_frame_table_rows_never_retarget_selection() {
    use kui_trace::{Record, Session, Trace};
    let dir = app(
        "perf-stale-selection",
        &[(
            "main.lua",
            r#"
        package.path=kui.args[2].."/?.tl;"..package.path
        local inspector=require("inspector")
        local rec=kui.trace.open(kui.args[1],{watch=false})
        for _, kind in ipairs({"ins_frame","ins_activate"}) do
            local st=inspector.new(rec,{lanes={}})
            inspector.restat(st)
            assert(st.tables.frames:get(0,"frame")==10)
            inspector.update(st,{kind="ins_frames",change={value="changed"}})
            assert(st.stale and st.tables.frames:get(0,"frame")==10,
                   "the test clicks the old snapshot before deferred restat")
            assert(rec.frames:get(0,"frame")==20)
            inspector.update(st,{kind=kind,name="frames",select={row=0},activate={row=0}})
            assert(st.frame_ref==nil,kind.." must not select frame 20 through an insertion position")
            assert(st.r0==nil,kind.." must not activate a different frame's range")
            inspector.update(st,{kind=kind,name="frames",select={row=1},activate={row=1}})
            assert(st.frame_ref==20,"a retained frame still resolves from its original displayed row")
            inspector.restat(st)
            assert(st.tables.frames:get(0,"frame")==20)
        end
        print("stale frame selections stay exact")
        kui.exit(0)
    "#,
        )],
    );
    let mut trace = Trace::new();
    trace.session = Some(Session {
        budget_ms: 10.0,
        ..Default::default()
    });
    for (frame, begin, end, unchanged) in [(10, 0, 1000, true), (20, 2000, 3000, false)] {
        trace.records.extend([
            Record::FrameBegin {
                t: begin,
                frame,
                causes: vec![],
            },
            Record::FrameEnd {
                t: end,
                frame,
                unchanged: Some(unchanged),
                nodes: 0,
            },
            Record::Present {
                t: end,
                frame,
                render: 0,
                wait: 0,
            },
        ]);
    }
    std::fs::write(dir.join("frames.kuitrace"), trace.to_bytes()).unwrap();
    let tool = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/kui-perf");
    let output = kui(
        &dir,
        &[
            "run",
            "--headless",
            "--",
            "frames.kuitrace",
            tool.to_str().unwrap(),
        ],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    assert!(out(&output).contains("stale frame selections stay exact"));
}

#[test]
fn perf_missing_present_does_not_report_a_work_regression() {
    use kui_core::Value;
    use kui_trace::{Record, Session, Trace};
    let dir = app(
        "perf-missing-present",
        &[(
            "main.lua",
            r#"
        local rec=kui.trace.open("mixed.kuitrace",{watch=false})
        local work=rec.frames:get(0,"work")
        local render=rec.frames:get(0,"render")
        assert(work~=work and render~=render,"numeric channels mark missing work as NaN, never zero")
        assert(rec.frames:get(0,"verdict")=="unavailable")
        assert(rec:frame_id(10).work==nil and rec:frame_id(10).verdict==nil)
        assert(rec:frame_id(10).finish==0.1,"known core timing survives")
        assert(rec:stats().summary.complete_frames==1)
        for _, descending in ipairs({false,true}) do
            local rows=rec.frames:sort("work",descending)
            assert(rec.frames:get(rows[1],"frame")==20,"known work sorts before missing work")
            local q=rec:query("frames",{sort="work",descending=descending,all=true})
            assert(q.data[1].frame==20 and q.data[2].work==nil)
        end
        rec:filter{verdicts={"fine"}}
        assert(#rec.frames==1 and rec.frames:get(0,"frame")==20)
        print("missing rendering stays unavailable")
        kui.exit(0)
    "#,
        )],
    );
    let mut before = Trace::new();
    before.session = Some(Session {
        budget_ms: 1.0,
        ..Default::default()
    });
    before.records.extend([
        Record::FrameBegin {
            t: 0,
            frame: 10,
            causes: vec![],
        },
        Record::FrameEnd {
            t: 100,
            frame: 10,
            unchanged: Some(false),
            nodes: 0,
        },
    ]);
    let mut after = before.clone();
    after.records.push(Record::Present {
        t: 200,
        frame: 10,
        render: 100,
        wait: 0,
    });
    let mut mixed = before.clone();
    mixed.records.extend([
        Record::FrameBegin {
            t: 300,
            frame: 20,
            causes: vec![],
        },
        Record::FrameEnd {
            t: 400,
            frame: 20,
            unchanged: Some(false),
            nodes: 0,
        },
        Record::Present {
            t: 500,
            frame: 20,
            render: 100,
            wait: 0,
        },
    ]);
    for (name, trace) in [("before", before), ("after", after), ("mixed", mixed)] {
        std::fs::write(dir.join(format!("{name}.kuitrace")), trace.to_bytes()).unwrap();
    }
    let output = kui(
        &dir,
        &[
            "perf",
            "compare",
            "before.kuitrace",
            "after.kuitrace",
            "--all",
            "--json",
        ],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    let compared = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    let work = compared
        .get("data")
        .unwrap()
        .as_list()
        .unwrap()
        .iter()
        .find(|v| v.get_str("metric") == Some("work.avg"))
        .unwrap();
    assert_eq!(work.get("before"), Some(&Value::Null));
    assert_eq!(work.get_float("after"), Some(0.2));
    assert_eq!(work.get("delta"), Some(&Value::Null));
    assert_eq!(work.get("percent"), Some(&Value::Null));
    let output = kui(
        &dir,
        &["perf", "frame", "before.kuitrace", "10", "--json"],
        20,
    );
    assert!(output.status.success(), "{}", out(&output));
    let detail = kui_core::json::parse(std::str::from_utf8(&output.stdout).unwrap()).unwrap();
    assert_eq!(detail.get("data").unwrap().get("work"), Some(&Value::Null));
    let output = kui(&dir, &["perf", "frames", "before.kuitrace"], 20);
    assert!(output.status.success(), "{}", out(&output));
    let text = String::from_utf8(output.stdout).unwrap();
    let row = text
        .lines()
        .find(|s| s.split_whitespace().next() == Some("10"))
        .unwrap();
    assert_eq!(row.split_whitespace().nth(2), Some("—"));
    let output = kui(&dir, &["run", "--headless"], 20);
    assert!(output.status.success(), "{}", out(&output));
    assert!(out(&output).contains("missing rendering stays unavailable"));
}

/// ADR 0073: the runner opens the gallery it carries from a folder with no
/// app or repository beside it, and the run options apply to that app.
#[test]
fn kui_play_opens_the_carried_gallery_from_any_folder() {
    let dir = app("kui-play", &[]);
    std::fs::create_dir_all(&dir).unwrap();
    let cache = dir.join(".cache");
    let shot = dir.join("gallery.png");
    let o = kui_env(
        &dir,
        &["play", "--shot", shot.to_str().unwrap(), "--after", "300"],
        &[],
        &cache,
        60,
    );
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(shot.is_file(), "{s}");
    let gallery = cache.join("gallery").join(env!("CARGO_PKG_VERSION"));
    for file in ["main.lua", "demos/inputs/fields.lua", "design/tokens.json"] {
        assert!(gallery.join(file).is_file(), "the cache carries {file}");
    }
    assert!(
        !dir.join("main.lua").exists(),
        "nothing was written into cwd"
    );
}

/// Only the installed binary and the files it extracts participate. The
/// folder chooser is simulated so this test never opens a native window.
#[test]
fn kui_play_edits_a_primitive_and_exports_a_standalone_reproduction() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cache = root.join("cache");
    let run = |cwd: &Path, args: &[&str]| {
        let output = kui_env(cwd, args, &[], &cache, 60);
        let log = out(&output);
        assert!(output.status.success() && !log.contains("warning"), "{log}");
        log
    };
    run(root, &["play", "minColumn", "--shot", "play.png"]);
    assert!(root.join("play.png").is_file());
    assert!(!root.join("main.lua").exists());
    let gallery = cache.join("gallery").join(env!("CARGO_PKG_VERSION"));
    // The manifest otherwise selects main.lua even for an explicit script.
    std::fs::remove_file(gallery.join("kui.config.lua")).unwrap();
    let destination = root.join("my example");
    std::fs::create_dir(&destination).unwrap();
    std::fs::write(
        gallery.join("probe.lua"),
        r#"
        require("main")
        local pages = require("pages")
        model = init()
        assert(model.page == "playground" and model.play.axis == "column")
        assert(pages.find("kit.table")[1].card == "data/table")
        assert(pages.find("min_column")[1].page == "playground")
        update({kind="find", change={text="minColumn"}})
        update({kind="find_first"})
        assert(model.play.axis == "row" and model.find == "")
        update({kind="play.gap", change={value=7}})
        update({kind="play.minimum", change={value=100}})
        update({kind="play.labels", change={text='A "quote"\nC:\\temp\n東京\n"} end --'}})
        local folder = kui.args[3]
        local path = folder .. "/main.lua"
        local tag
        kui.next_frame = function(callback)
          callback({request_files = function(opts)
            assert(opts.mode == "folder")
            tag = opts.tag
            return true
          end})
        end
        local function reply(paths)
          update({kind="play.folder", files={paths=paths}})
        end
        reply({folder})
        assert(not kui.fs.exists(path))
        update({kind="play.save"})
        assert(tag.kind == "play.folder")
        reply({})
        assert(not kui.fs.exists(path))
        update({kind="play.save"})
        update({kind="play.labels", change={text="A later edit"}})
        reply({folder})
        local saved = kui.fs.read(path)
        assert(saved:find("gap = 7", 1, true) and saved:find("min_column = 100", 1, true))
        assert(saved:find("東京", 1, true) and not saved:find("later edit", 1, true))
        update({kind="play.save"})
        reply({folder})
        assert(kui.fs.read(path) == saved and model.play.status:find("already contains"))
        update({kind="play.labels", change={text=""}})
        update({kind="play.save"})
        assert(not model.play.pending)
        print("playground saved")
        kui.exit(0)
        "#,
    )
    .unwrap();
    let log = run(
        &gallery,
        &[
            "run",
            "probe.lua",
            "--headless",
            "--",
            "--topic",
            "column",
            destination.to_str().unwrap(),
        ],
    );
    assert!(log.contains("playground saved"), "{log}");
    run(&destination, &["run", "--shot", "repro.png"]);
    assert!(destination.join("repro.png").is_file());
}

#[test]
fn a_try_twin_returns_false_and_the_message_where_its_call_raises() {
    let (dir, _refused) = app_with_refused_http(
        "try-twins",
        &[
            ("bad.json", "{ not json"),
            (
                "typed.tl",
                r#"
                local ok, got = kui.http.try_get("http://127.0.0.1:9/")
                if got is kui.Response then print(got.status) else print(ok, got) end
                local _, lines = kui.fs.try_lines("x.txt")
                if lines is {string} then print(#lines) end
                "#,
            ),
            (
                "main.lua",
                r#"
                print("decode", kui.json.try_decode('{"a":[1]}'))
                local ok, err = kui.json.try_decode(kui.fs.read("bad.json"))
                print("bad json", ok, type(err), err)
                print("null", kui.json.try_decode("null"))
                print("read", kui.fs.try_read("missing.txt"))
                print("create", kui.fs.try_create("made.txt", "x"), kui.fs.try_create("made.txt", "x"))
                print("worker", kui.try_worker("nope.lua"))
                local db_ok, db = kui.sqlite.try_open(":memory:")
                print("db", db_ok, db:try_query("select * from nowhere"))
                print("tx", db:try_transaction(function(d) d:exec("create table t(x)"); error("undo") end))
                print("rolled back", db:try_first("select * from t"))
                print("no url", kui.http.try_get(""))
                print("wrong type raises", (pcall(kui.fs.try_read)))
                local _, plain = pcall(function() local v = kui.json.decode("{"); return v end)
                print("plain", plain)
                kui.spawn(function()
                  print("run", kui.process.try_run("kui-no-such-command"))
                  local hit, res = kui.http.try_get("http://127.0.0.1:9/")
                  print("refused", hit, type(res))
                  print("walk", kui.fs.try_walk("no-such-dir"))
                  kui.exit(0)
                end)
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(s.contains("decode\ttrue\ttable: "), "{s}");
    assert!(s.contains("bad json\tfalse\tstring\tjson: "), "{s}");
    assert!(
        s.contains("null\ttrue\tnil"),
        "a decoded null is a value, not a failure:\n{s}"
    );
    assert!(
        s.contains("missing.txt: ") && !s.contains("runtime error"),
        "the message alone:\n{s}"
    );
    assert!(s.contains("create\ttrue\ttrue\tfalse"), "{s}");
    assert!(s.contains("worker\tfalse\tkui.worker: no file"), "{s}");
    assert!(s.contains("db\ttrue\tfalse\tno such table: nowhere"), "{s}");
    assert!(s.contains("tx\tfalse\t") && s.contains("undo"), "{s}");
    assert!(s.contains("rolled back\tfalse\tno such table: t"), "{s}");
    assert!(s.contains("run\tfalse\tkui-no-such-command: "), "{s}");
    assert!(s.contains("refused\tfalse\tstring"), "{s}");
    assert!(s.contains("walk\tfalse\t"), "{s}");
    assert!(
        s.contains("no url\tfalse\thttp: no url"),
        "wrong input is a failure, not a raise:\n{s}"
    );
    assert!(s.contains("wrong type raises\tfalse"), "{s}");
    assert!(
        s.contains("plain\t") && s.contains("main.lua:15: json: "),
        "the plain call raises at its caller's line:\n{s}"
    );
    assert!(!s.contains("traceback"), "{s}");
    let c = kui(&dir, &["check"], 60);
    assert!(out(&c).contains("ok: 1 file(s) checked"), "{}", out(&c));
}

#[test]
fn a_try_twins_failure_says_its_code() {
    let (dir, _refused) = app_with_refused_http(
        "try-codes",
        &[
            ("bad.json", "{ not json"),
            ("full/x.txt", "x"),
            (
                "main.lua",
                r#"
                local function code(...) local r = table.pack(...); return tostring(r[3]) end
                print("ok", code(kui.fs.try_read("bad.json")))
                print("not_found", code(kui.fs.try_read("missing.txt")))
                print("exists", code(kui.fs.try_mkdir("bad.json")))
                print("parse", code(kui.json.try_decode(kui.fs.read("bad.json"))),
                  code(kui.toml.try_decode("= x")), code(kui.yaml.try_decode("a: [")),
                  code(kui.base64.try_decode("a")))
                print("invalid", code(kui.toml.try_encode(5)),
                  code(kui.http.try_get("")), code(kui.crypto.try_encrypt("short", "x")))
                print("worker", code(kui.try_worker("nope.lua")))
                local _, db = kui.sqlite.try_open(":memory:")
                db:exec("create table t(x unique)")
                db:exec("insert into t values (1)")
                print("sql", code(db:try_query("select * from nowhere")))
                print("constraint", code(db:try_exec("insert into t values (1)")),
                  code(db:try_transaction(function(d) d:exec("insert into t values (1)") end)),
                  code(db:try_transaction(function() error("mine") end)))
                print("integrity", code(kui.crypto.try_decrypt(kui.crypto.random(32), kui.crypto.random(40))))
                print("raised", pcall(kui.fs.read, "missing.txt"))
                kui.spawn(function()
                  print("spawn", code(kui.process.try_run("kui-no-such-command")),
                    code(kui.process.try_spawn("kui-no-such-command")))
                  print("refused", code(kui.http.try_get("http://127.0.0.1:9/")))
                  print("walk", code(kui.fs.try_walk("no-such-dir")))
                  local s = kui.http.serve({ port = 0 })
                  print("in_use", code(kui.http.try_serve({ port = s.port })))
                  kui.exit(0)
                end)
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 30);
    let s = out(&o);
    for want in [
        "ok\tnil",
        "not_found\tnot_found",
        "exists\texists",
        "parse\tparse\tparse\tparse\tparse",
        "invalid\tinvalid\tinvalid\tinvalid",
        "worker\tnot_found",
        "sql\tsql",
        "constraint\tconstraint\tconstraint\tfailed",
        "integrity\tintegrity",
        "spawn\tnot_found\tnot_found",
        "refused\trefused",
        "walk\tnot_found",
        "in_use\tin_use",
    ] {
        assert!(s.contains(want), "missing {want:?} in:\n{s}");
    }
    assert!(
        s.contains("raised\tfalse\t") && s.contains("missing.txt: ") && !s.contains("[not_found]"),
        "a plain call raises the message alone:\n{s}"
    );
}

#[test]
fn a_worker_that_throws_arrives_as_a_message() {
    let dir = app(
        "worker-error",
        &[
            (
                "boom.lua",
                "function on_message() error('kaboom') end\nerror('at load')\n",
            ),
            (
                "main.lua",
                r#"
                kui.worker("boom.lua", function(msg)
                  print("exit", msg.kind, msg.error ~= nil and msg.error:find("at load") ~= nil)
                  kui.exit(0)
                end)
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(out(&o).contains("exit\tworker_exit\ttrue"), "{}", out(&o));
}

#[test]
fn check_names_the_mistakes_in_teal() {
    let dir = app(
        "check",
        &[(
            "main.tl",
            r#"local kit = require("kit.ui")
global function view(_env: kui.Env): kui.Node
  kui.sleepz(1)
  local r = kui.http.get("x")
  local s: string = r.status
  return column { kit.button({ label = "x", variantt = "primary" }) }
end
"#,
        )],
    );
    let o = kui(&dir, &["check"], 60);
    let s = out(&o);
    assert_eq!(o.status.code(), Some(1));
    assert!(s.contains("main.tl:3:7: invalid key 'sleepz'"), "{s}");
    assert!(s.contains("main.tl:5:"), "{s}");
    assert!(s.contains("unknown field variantt"), "{s}");
}

#[test]
fn watch_reloads_the_app_and_keeps_its_model() {
    let dir = app(
        "watch",
        &[(
            "main.lua",
            r#"
            model = model or { loads = 0 }
            model.loads = model.loads + 1
            print("load", model.loads)
            if model.loads == 1 then
              kui.spawn(function()
                kui.sleep(400)
                kui.fs.append("main.lua", "\n-- touched\n")
              end)
            else
              kui.exit(0)
            end
            "#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        s.contains("load\t2"),
        "the reload ran with the model kept:\n{s}"
    );
    assert_eq!(o.status.code(), Some(0), "{s}");
}

#[test]
fn watch_retains_a_wait_on_rollback_and_restarts_it_after_a_successful_reload() {
    let dir = app(
        "watch-flow",
        &[(
            "main.lua",
            r#"
local flow = require("kui.flow")
model = { closed = 0 }
function view() return row { component("app/job", { key = "stable" }) } end
components = { job = flow.component(function()
  local guard <close> = setmetatable({}, { __close = function()
    model.closed = model.closed + 1
  end })
  flow.sleep(850)
  assert(model.closed == 0 and components.job and on_unmount)
  print("survived rollback")
  -- Save after the child is already asleep, with unchanged props and no pending reply.
  kui.timer.after(450, function()
    kui.fs.write("main.lua", [=[
      local flow = require("kui.flow")
      function view() return row { component("app/job", { key = "stable" }) } end
      components = { job = flow.component(function()
        assert(model.closed == 1)
        flow.sleep(30)
        print("new flow resumed")
        kui.exit(0)
      end) }
    ]=])
  end)
  flow.sleep(10000)
end) }
function on_unmount() end
kui.timer.after(300, function() kui.fs.write("main.lua", "error('broken save')") end)
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success()
            && s.contains("broken save")
            && s.contains("survived rollback")
            && s.contains("new flow resumed"),
        "{s}"
    );
}

#[test]
fn watch_checks_component_declarations_before_discarding_a_wait() {
    for (decl, diagnostic) in [
        ("components={job=1}", "components.job"),
        ("function init() components={job=1} end", "components.job"),
        (
            "components={function() return row{} end}",
            "component names must be strings",
        ),
        (
            "components={['']=function() return row{} end}",
            "component names must not be empty",
        ),
        (
            "components={['app/job']=function() return row{} end}",
            "component names must not contain `/`",
        ),
    ] {
        let dir = app(
            "watch-invalid-components",
            &[(
                "main.lua",
                r#"
local flow=require("kui.flow")
function view() return row {component("app/job",{key="stable"})} end
components={job=flow.component(function()
  local guard <close> = setmetatable({},{__close=function() print("closed") end})
  kui.timer.after(50,function()
    kui.fs.write("main.lua",[=[
      DECLARATION
      function view() return row {component("app/job",{key="stable"})} end
      kui.timer.after(500,function() print("broken script ran") kui.exit(7) end)
    ]=])
  end)
  flow.sleep(800)
  print("original resumed")
  kui.exit(0)
end)}
"#
                .replace("DECLARATION", decl)
                .as_str(),
            )],
        );
        let o = kui(&dir, &["run", "--headless", "--watch"], 20);
        let s = out(&o);
        assert!(
            o.status.success()
                && s.contains(diagnostic)
                && s.contains("original resumed")
                && !s.contains("broken script ran"),
            "{decl}: {s}"
        );
    }
}

const JOB_CONSUMER: &str = r#"
components={box=function() return row {component("app/job",{key="stable"})} end}
"#;

#[test]
fn init_exports_a_flow_to_another_extension_with_or_without_watch() {
    let dir = app(
        "init-export",
        &[
            (
                "main.lua",
                r#"
local flow = require("kui.flow")
function init()
  components = {job=flow.component(function()
    print("job started")
    kui.exit(0)
  end)}
  kui.timer.after(1200, function() kui.exit(7) end)
  return {}
end
function view(env)
  assert(env.add_extension("child",kui.dir.."/child"))
  return row {component("child/box",{})}
end
"#,
            ),
            ("child/init.lua", JOB_CONSUMER),
        ],
    );
    for args in [
        &["run", "--headless"][..],
        &["run", "--headless", "--watch"],
    ] {
        let o = kui(&dir, args, 20);
        let s = out(&o);
        assert!(
            o.status.success() && s.contains("job started") && !s.contains("unknown-component"),
            "{args:?}: {s}"
        );
    }
}

#[test]
fn watch_validates_contributions_against_the_declared_exports() {
    let dir = app(
        "watch-exports",
        &[(
            "main.lua",
            r#"
components={valid=function() return row{} end}
contributes={["app.tools"]="not_exported"}
function view(env)
  print("registered",env.slot_contributors("app.tools"))
  kui.exit(0)
  return row{}
end
"#,
        )],
    );
    for args in [
        &["run", "--headless"][..],
        &["run", "--headless", "--watch"],
    ] {
        let o = kui(&dir, args, 20);
        let s = out(&o);
        assert!(
            !o.status.success()
                && s.contains("a component it does not provide")
                && !s.contains("registered\t"),
            "{args:?}: {s}"
        );
    }
}

#[test]
fn watch_replaces_contributions_with_their_exports_and_rolls_back_invalid_saves() {
    let dir = app(
        "watch-contributions",
        &[(
            "main.lua",
            r#"
local flow=require("kui.flow")
components={old=flow.component(function()
  local guard <close> = setmetatable({},{__close=function() print("closed prior flow") end})
  print("started prior flow")
  flow.sleep(800)
  print("survived invalid contribution")
  kui.fs.write("main.lua",[=[
    components={new=function() print("new rendered") return text("new") end}
    contributes={["app.tools"]="new"}
    function view(env)
      assert(env.slot_contributors("app.tools")==1)
      return row{slot("app.tools",{})}
    end
    kui.timer.after(250,function() kui.exit(0) end)
  ]=])
  flow.sleep(10000)
end)}
contributes={["app.tools"]="old"}
function view() return row{slot("app.tools",{})} end
kui.timer.after(250,function()
  kui.fs.write("main.lua",[=[
    components={new=function() return text("new") end}
    contributes={["app.tools"]="not_exported"}
    function view() print("invalid script committed") return row{} end
  ]=])
end)
kui.timer.after(5000,function() kui.exit(7) end)
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success()
            && s.contains("a component it does not provide")
            && s.contains("survived invalid contribution")
            && s.matches("started prior flow").count() == 1
            && s.matches("closed prior flow").count() == 1
            && s.contains("new rendered")
            && !s.contains("invalid script committed")
            && !s.contains("script defines no components.old"),
        "{s}"
    );
}

#[test]
fn watch_exposes_a_new_flow_to_another_extension() {
    let dir = app(
        "watch-export",
        &[
            (
                "main.lua",
                r#"
function view() return text("before") end
kui.timer.after(300, function()
  kui.fs.write("main.lua",[=[
    local flow = require("kui.flow")
    components = {job=flow.component(function()
      print("new job started")
      kui.exit(0)
    end)}
    function view(env)
      assert(env.add_extension("child",kui.dir.."/child"))
      return row {component("child/box",{})}
    end
    kui.timer.after(1200, function() kui.exit(7) end)
  ]=])
end)
"#,
            ),
            ("child/init.lua", JOB_CONSUMER),
        ],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("new job started") && !s.contains("unknown-component"),
        "{s}"
    );
}

#[test]
fn watch_does_not_restart_a_deleted_declaration() {
    let dir = app(
        "watch-delete",
        &[(
            "main.lua",
            r#"
local flow = require("kui.flow")
function view() return row { component("app/job", {key="stable"}) } end
function on_unmount() print("obsolete unmount") end
components = {job=flow.component(function()
  local guard <close> = setmetatable({}, {__close=function() print("retired") end})
  print("started")
  flow.sleep(5000)
end)}
kui.timer.after(300, function()
  kui.fs.write("main.lua", [=[
    function view() return row { component("app/job", {key="stable"}) } end
    kui.timer.after(500, function()
      print("new script")
      kui.exit((components or on_unmount) and 3 or 0)
    end)
  ]=])
end)
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("new script") && !s.contains("obsolete unmount"),
        "{s}"
    );
    assert_eq!(s.matches("started").count(), 1, "{s}");
    assert_eq!(s.matches("retired").count(), 1, "{s}");
}

#[test]
fn watch_releases_a_flow_added_after_startup_before_replacement() {
    let dir = app(
        "watch-add",
        &[(
            "main.lua",
            r#"
function view() return text("original") end
kui.timer.after(500,function() kui.fs.write("main.lua", [=[
  local flow=require("kui.flow")
  local stage="waiting"
  local closed=0
  components={
    waiting=flow.component(function()
      local guard <close> = setmetatable({}, {__close=function() closed=closed+1 print("guard closed") end})
      print("flow started")
      kui.timer.after(250,function() stage="plain" end)
      flow.sleep(5000)
    end),
    plain=function()
      print("replacement drew",closed)
      kui.exit(closed==1 and 0 or 4)
      return text("replacement")
    end
  }
  function view() return row { component("app/"..stage, {key="stable"}) } end
  kui.timer.after(1900,function() print("no replacement") kui.exit(9) end)
]=]) end)
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("guard closed") && s.contains("flow started"),
        "{s}"
    );
}

#[test]
fn watch_cancels_the_timer_when_a_flow_becomes_an_ordinary_component() {
    let dir = app(
        "watch-stale",
        &[(
            "main.lua",
            r#"
local flow = require("kui.flow")
function view() return row{component("app/job",{key="same"})} end
components={job=flow.component(function()
  local guard <close> = setmetatable({},{__close=function() print("closed") end})
  print("old job started")
  flow.sleep(900)
end)}
kui.timer.after(300, function()
kui.fs.write("main.lua", [=[
function view() return row{component("app/job",{key="same"})} end
components={job=function() return row{} end}
function on_event(ev,at) if ev["$flow"] then print("stale",ev["$flow"].op,at.event,at.component) kui.exit(2) end end
kui.timer.after(1200,function() print("ok") kui.exit(0) end)
]=])
end)
kui.timer.after(2500,function() print("timeout") kui.exit(3) end)

"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    let s = out(&o);
    assert!(
        o.status.success()
            && s.contains("old job started")
            && s.contains("closed")
            && !s.contains("stale"),
        "{s}"
    );
}

#[test]
fn headless_shutdown_retires_the_same_root_and_its_child_before_exit() {
    let dir = app(
        "headless-guard",
        &[(
            "main.lua",
            r#"
local flow = require("kui.flow")
local root, exiting, closed, unmounted = nil, false, 0, false
function view(env,inst)
  root = root or inst.key
  if root ~= inst.key then print("root changed") end
  return row {component("app/job",{key="same"})}
end
components = {job=flow.component(function()
  local guard <close> = setmetatable({}, {__close=function()
    if exiting then closed=closed+1 end
    error("closing on shutdown")
  end})
  kui.timer.after(50, function() exiting=true kui.exit(0) end)
  flow.sleep(10000)
end)}
function on_unmount(w,k)
  if not exiting then print("early unmount") end
  if not k then unmounted=true end
end
function on_exit() if closed==1 and unmounted then print("clean exit order") end end
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert_eq!(o.status.code(), Some(1), "{s}");
    assert!(
        s.contains("clean exit order")
            && s.contains("closing on shutdown")
            && !s.contains("early unmount")
            && !s.contains("root changed"),
        "{s}"
    );
}

#[test]
fn child_extension_cleanup_errors_reach_the_host() {
    let dir = app(
        "child-guard",
        &[
            (
                "main.lua",
                r#"
function view(env)
  assert(env.add_extension("child",kui.dir.."/child"))
  return row{component("child/job",{key="same"})}
end
kui.timer.after(1200,function() kui.exit(0) end)
"#,
            ),
            (
                "child/init.lua",
                r#"
local flow = require("kui.flow")
components={job=flow.component(function()
  local guard <close> = setmetatable({},{__close=function() error("child guard failed") end})
  flow.sleep(10000)
end)}
function on_unmount(w,k) if k then error("child hook failed") end end
"#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert_eq!(o.status.code(), Some(1), "{s}");
    assert!(
        s.contains("child guard failed") && s.contains("child hook failed"),
        "{s}"
    );
}

#[test]
fn ordinary_unmount_errors_reach_the_host_without_loading_flows() {
    let dir = app(
        "ordinary-unmount",
        &[(
            "main.lua",
            r#"
function view() return row { component("app/control",{}) } end
components = { control=function()
  kui.exit(0)
  return row{}
end }
function on_unmount(w,k) if k then error("ordinary unmount") end end
"#,
        )],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("ordinary unmount"), "{}", out(&o));
}

#[test]
fn watch_keeps_running_past_a_broken_save_and_takes_the_fix() {
    let dir = app("broken", &[("main.lua", "this is not lua (\n")]);
    let fixer = {
        let dir = dir.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(900));
            std::fs::write(dir.join("main.lua"), "print('fixed')\nkui.exit(0)\n").unwrap();
        })
    };
    let o = kui(&dir, &["run", "--headless", "--watch"], 20);
    fixer.join().unwrap();
    let s = out(&o);
    assert!(s.contains("fixed"), "{s}");
    assert_eq!(o.status.code(), Some(0), "{s}");
}

#[test]
fn a_broken_app_without_watch_says_why_and_fails() {
    let dir = app("syntax", &[("main.lua", "local x = (\n")]);
    let o = kui(&dir, &["run", "--headless"], 20);
    assert_ne!(o.status.code(), Some(0));
    assert!(out(&o).contains("main.lua"), "{}", out(&o));
}

#[test]
fn an_empty_folder_says_what_it_looked_for() {
    let dir = app("empty", &[("README.md", "nothing")]);
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(s.contains("main.lua") && s.contains("kui new"), "{s}");
}

#[test]
fn new_starts_an_app_that_runs() {
    let root = app("new", &[]);
    std::fs::create_dir_all(&root).unwrap();
    let o = kui(&root, &["new", "hello"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let dir = root.join("hello");
    assert!(dir.join("main.lua").exists() && dir.join("kui.config.lua").exists());
    // It draws: a frame with Kit in it, then out.
    std::fs::write(
        dir.join("stop.lua"),
        "kui.timer.after(200, function() kui.exit(0) end)\n",
    )
    .unwrap();
    let main = std::fs::read_to_string(dir.join("main.lua")).unwrap();
    std::fs::write(dir.join("main.lua"), format!("{main}\nrequire('stop')\n")).unwrap();
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
}

/// A view's font file is read under the runner's folder rules (backlog
/// C117): against the app's folder, from wherever `kui run` was started;
/// and the platform reads as the build's (C116).
#[test]
fn a_font_file_is_read_against_the_app_folder() {
    let dir = app(
        "fonts",
        &[
            (
                "main.lua",
                r#"
                function view(env)
                  if not said then
                    said = true
                    print("missing", env.load_font_file("fonts/none.ttf"))
                    print("garbage", env.load_font_file("fonts/garbage.ttf"))
                    print("listed", type(env.system_font_families()))
                    print("platform", env.platform)
                    kui.exit(0)
                  end
                  return column {}
                end
                "#,
            ),
            ("fonts/garbage.ttf", "not a font"),
        ],
    );
    // Started from the folder above, naming the app's.
    let name = dir.file_name().unwrap().to_str().unwrap().to_string();
    // The first hosted Windows process can spend over a minute preparing
    // installed fonts. With the smoke timeout scale, allow two minutes.
    let o = kui(dir.parent().unwrap(), &["run", "--headless", &name], 40);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    let missing = s.lines().find(|l| l.starts_with("missing")).unwrap_or("");
    assert!(
        missing.starts_with("missing\tnil\t")
            && missing.contains(&name)
            && missing.contains("none.ttf"),
        "nil, and the path in the app's folder: {s}"
    );
    let garbage = s.lines().find(|l| l.starts_with("garbage")).unwrap_or("");
    assert!(
        garbage.starts_with("garbage\tnil\t") && garbage.contains("no face"),
        "the file in the app's folder was read, and holds no font: {s}"
    );
    assert!(s.contains("listed\ttable"), "{s}");
    let platform = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    assert!(s.contains(&format!("platform\t{platform}")), "{s}");
}

/// The Lua files under `dir`, as paths relative to it.
fn lua_files(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir.join(rel)).unwrap() {
        let e = e.unwrap();
        let r = rel.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            lua_files(dir, &r, out);
        } else if r.extension().is_some_and(|x| x == "lua") {
            out.push(r);
        }
    }
}

/// The files under `dir` a test copies of an app: its Lua and its docs
/// (the design system's Markdown and tokens.json), as paths relative to it.
fn app_files(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir.join(rel)).unwrap() {
        let e = e.unwrap();
        let r = rel.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            app_files(dir, &r, out);
        } else if r
            .extension()
            .is_some_and(|x| x == "lua" || x == "md" || x == "json")
        {
            out.push(r);
        }
    }
}

/// The Kit app (addons/kit/app), every Lua file and doc of it copied but
/// its manifest (whose entry would win over the walker), with an entry
/// that walks it.
fn kit_app(name: &str, entry: &str) -> PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/app");
    let mut rels = Vec::new();
    app_files(&src, Path::new(""), &mut rels);
    rels.retain(|r| r != Path::new("kui.config.lua"));
    let mut files: Vec<(String, String)> = Vec::new();
    for rel in rels {
        files.push((
            rel.to_string_lossy().replace('\\', "/"),
            std::fs::read_to_string(src.join(&rel)).unwrap(),
        ));
    }
    files.push(("walk.lua".into(), entry.into()));
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    app(name, &refs)
}

#[test]
fn gallery_finds_component_apis_and_exports_the_selected_theme() {
    let dir = kit_app(
        "kit-gallery-search",
        r#"
        local pages = require("pages")
        local theme = require("theme")
        assert(pages.find("LINE_CHART")[1].card == "charts/live_line")
        assert(pages.find("Charts")[1].page == "charts")
        assert(#pages.find("unknown_widget_name") == 0)
        local m = { theme = theme.defaults() }
        local copied
        local kit = { settings = function(s) copied = s end }
        assert(load(theme.lua(m.theme), "copy", "t", { kit = kit }))()
        assert(copied.skin == "neutral")
        assert(copied.roles.accent.light == 0x000000ff and copied.roles.accent.dark == 0xffffffff)
        theme.update(m, {kind="theme", field="skin", change={value="ledger"}})
        assert(theme.settings(m.theme).roles == nil)
        theme.update(m, {kind="theme_accent", color=0x16a34aff})
        assert(theme.settings(m.theme).roles.accent == 0x16a34aff)
        theme.update(m, {kind="theme_reset"})
        assert(theme.settings(m.theme).roles.accent.dark == 0xffffffff)
        kui.exit(0)
    "#,
    );
    let result = kui(&dir, &["run", "--headless", "walk.lua"], 60);
    assert!(result.status.success(), "{}", out(&result));
}

#[test]
fn the_kit_app_highlights_its_code_and_animates_the_content_shader() {
    let dir = kit_app(
        "kit-app-content",
        r#"
        local kit = require("kit.ui")
        local code, shader = kit.code, kit.shader
        local languages, animated = {}, false
        kit.code = function(p)
          local name = p.label or "card call"
          languages[name] = p.language
          if not p.language then print("plain code", name) end
          return code(p)
        end
        kit.shader = function(p)
          if model.page == "content" and p.preset == "noise" then animated = p.animate == true end
          return shader(p)
        end
        require("main")
        model = init()
        model.page = "content"
        local steps = { { kind = "source", name = "content/reading" }, { kind = "theme_open" } }
        local i = 0
        kui.timer.every(120, function()
          i = i + 1
          if steps[i] then kui.dispatch(steps[i]); return end
          for _, name in ipairs({ "card call", "demos/content/reading.lua", "project.lua", "Your theme" }) do
            print("code language", name, languages[name])
          end
          print("content shader animated", animated)
          kui.exit(0)
        end)
        "#,
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 20);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("content shader animated\ttrue"), "{s}");
    assert!(!s.contains("plain code\t"), "{s}");
    for name in [
        "card call",
        "demos/content/reading.lua",
        "project.lua",
        "Your theme",
    ] {
        assert!(s.contains(&format!("code language\t{name}\tlua")), "{s}");
    }
}

#[test]
fn the_kit_app_draws_every_page_in_every_skin_without_a_warning() {
    // Every card's Source open (each reads its file from the app's folder)
    // and the Theme panel open, every page, then every skin, both held
    // appearances, compact, no shadows, an accent, a radius and a colour.
    let dir = kit_app(
        "kit-app",
        r##"
        require("main")
        model = init()
        local pages = require("pages")
        local steps = { { kind = "theme_open" }, { kind = "theme_colors", toggle = { collapsed = false } } }
        for name in pairs(pages.DEMOS) do steps[#steps + 1] = { kind = "source", name = name } end
        for _, p in ipairs(PAGES) do steps[#steps + 1] = { kind = "page", change = { value = p.value } } end
        -- Back to the Loading page: every shader the shader box shows.
        steps[#steps + 1] = { kind = "page", change = { value = "loading" } }
        for _, s in ipairs({ "shimmer", "rings", "noise" }) do steps[#steps + 1] = { kind = "shader", change = { value = s } } end
        for _, s in ipairs({ "phosphor", "neutral", "ledger" }) do
          steps[#steps + 1] = { kind = "theme", field = "skin", change = { value = s } }
        end
        for _, a in ipairs({ "light", "dark" }) do
          steps[#steps + 1] = { kind = "theme", field = "appearance", change = { value = a } }
        end
        steps[#steps + 1] = { kind = "theme", field = "density", change = { value = "compact" } }
        steps[#steps + 1] = { kind = "theme", field = "shadows", toggle = { on = false } }
        steps[#steps + 1] = { kind = "theme_accent", color = 0x16a34aff }
        steps[#steps + 1] = { kind = "theme_number", field = "radius", change = { value = 6 } }
        steps[#steps + 1] = { kind = "theme_color", role = "panel", half = "dark", change = { text = "#202830" } }
        steps[#steps + 1] = { kind = "theme", field = "font_ui", change = { value = "serif" } }
        -- The family list: a pick for the data face, a filter that leaves
        -- nothing, and a font file that is not there.
        steps[#steps + 1] = { kind = "theme", field = "font_target", change = { value = "data" } }
        steps[#steps + 1] = { kind = "theme_font_pick", select = { row = 0 } }
        steps[#steps + 1] = { kind = "theme_font_filter", change = { text = "kui-no-such-family" } }
        steps[#steps + 1] = { kind = "theme_font_file", change = { text = "fonts/none.ttf" } }
        steps[#steps + 1] = { kind = "toast_all" }
        steps[#steps + 1] = { kind = "menu", open = true }
        steps[#steps + 1] = { kind = "dialog", open = true }
        local i = 0
        kui.timer.every(120, function()
          i = i + 1
          if steps[i] then kui.dispatch(steps[i]) else
            print("rows", model.rows and #model.rows or 0, "spans", model.spans and #model.spans or 0)
            print("profile", model.profile)
            for _, card in ipairs({ "charts/live_line", "charts/bars", "charts/histogram", "data/log" }) do
              print("source", card, table.concat(pages.files_of(card), " "))
            end
            print(require("theme").lua(model.theme))
            kui.exit(0)
          end
        end)
        "##,
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 90);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    assert!(
        !s.contains("could not be read"),
        "every card's source was read:\n{s}"
    );
    assert!(
        s.contains("rows\t100000\tspans\t18000"),
        "the worker's channels arrived:\n{s}"
    );
    assert!(
        s.contains("profile\tloaded"),
        "the loading card loaded:\n{s}"
    );
    // A chart card's Source shows where its data is made.
    for (card, data) in [
        ("charts/live_line", "demos/feeds.lua"),
        ("charts/bars", "jobs/generate.lua"),
        ("charts/histogram", "jobs/generate.lua"),
        ("data/log", "demos/feeds.lua"),
    ] {
        let line = s
            .lines()
            .find(|l| l.starts_with(&format!("source\t{card}\t")))
            .unwrap_or_else(|| panic!("no source line for {card}:\n{s}"));
        assert!(line.contains(data), "{card}'s Source shows {data}: {line}");
    }
    for line in [
        "appearance = \"dark\"",
        "radius = 6,",
        "accent = 0x16a34aff,",
        "panel = { dark = 0x202830ff },",
        "font_ui = { \"serif\" },",
        "font_data = { \"",
    ] {
        assert!(s.contains(line), "the theme as Lua has {line}:\n{s}");
    }
}

/// The walk the paint audit runs over (ADR 0074): every page in every skin,
/// each scrolled from its top to its end under the toolbar, then what
/// moves while it is drawn — the live line chart sliding under the edge of
/// its scroller, a slider springing to its ends, a checkbox's ring swept
/// past the edge, skeletons shimmering, toasts leaving, a menu and a dialog
/// open — each step a frame or more.
const KIT_AUDIT_WALK: &str = r##"
local kit = require("kit.ui")
local checkbox = kit.checkbox
kit.checkbox = function(p)
  if p.label ~= "Follow the log" then return checkbox(p) end
  return column { key = "probe.box", on_layout = { kind = "noop" }, checkbox(p) }
end
require("main")
model = init()
local inner = view
local scroll_y, reveal, box, pressed, ringed = nil, false, nil, nil, false
function view(env)
  local t = inner(env)
  if scroll_y then env.set_scroll("page." .. model.page, 0, scroll_y); scroll_y = nil end
  if reveal then env.reveal("probe.box"); reveal = false end
  if model.page == "inputs" then box = env.layout_of("probe.box") end
  if pressed == true then pressed = env.focus end
  ringed = pressed ~= nil and pressed ~= true and env.focus == pressed
  return t
end
local steps = {}
local function add(f) steps[#steps + 1] = f end
local function send(m) add(function() kui.dispatch(m) end) end
local function scroll(y) add(function() scroll_y = y; kui.dispatch({ kind = "audit_scroll" }) end) end
local function wait(n) for _ = 1, n do add(function() end) end end
local function page(p) send({ kind = "page", change = { value = p } }) end
for _, s in ipairs({ { "phosphor", "dark" }, { "neutral", "light" }, { "ledger", "dark" } }) do
  send({ kind = "theme", field = "skin", change = { value = s[1] } })
  send({ kind = "theme", field = "appearance", change = { value = s[2] } })
  for _, p in ipairs(PAGES) do
    page(p.value)
    for _, y in ipairs({ 0, 90, 260, 700, 1e9 }) do scroll(y) end
  end
  -- The live chart sliding under the scroller's top edge: it is the
  -- Charts page's first card, swept past the edge a few px a frame.
  page("charts")
  wait(20)
  for y = 0, 320, 6 do scroll(y) end
  -- Skeletons shimmering past the edge.
  page("loading")
  for y = 0, 300, 12 do scroll(y) end
end
-- A slider springing to its ends, and a checkbox's ring swept past the
-- edge: pressed (the focus, no ring), then Tab and Shift-Tab back (the
-- ring).
page("inputs")
send({ kind = "zoom", change = { value = 1 } })
wait(3)
send({ kind = "zoom", change = { value = 0 } })
wait(3)
add(function() reveal = true; kui.dispatch({ kind = "audit_scroll" }) end)
wait(3)
add(function() kui.input.click(box.x + 8, box.y + box.h / 2) end)
wait(3)
add(function() pressed = true; kui.dispatch({ kind = "audit_scroll" }) end)
wait(2)
add(function() kui.input.key("tab") end)
wait(1)
add(function() kui.input.key("tab", { shift = true }) end)
wait(2)
add(function() print("ringed", ringed, tostring(pressed), box and box.y) end)
for y = 0, 1400, 7 do scroll(y) end
-- Toasts arriving and leaving, a menu and a dialog open.
page("overlays")
send({ kind = "toast_all" })
wait(10)
add(function() kui.dispatch({ kind = "toast_off", id = model.toast_n }) end)
wait(3)
add(function() kui.dispatch({ kind = "toast_off", id = model.toast_n - 1 }) end)
wait(10)
for y = 0, 600, 20 do scroll(y) end
scroll(0)
send({ kind = "menu", open = true })
wait(3)
send({ kind = "menu", open = false })
send({ kind = "popover", open = true })
wait(3)
send({ kind = "popover", open = false })
send({ kind = "dialog", open = true })
wait(5)
local i = 0
kui.timer.every(30, function()
  i = i + 1
  if steps[i] then steps[i]() else kui.exit(0) end
end)
"##;

/// Runs the audit walk at `scale` and checks that nothing escaped: every
/// quad, glyph and mask a node drew inside a box that clips or scrolls
/// stayed inside it (ADR 0074), the audit having looked at many frames.
fn kit_paint_audit(name: &str, scale: &str) {
    let dir = kit_app(name, KIT_AUDIT_WALK);
    // Its output to a file, not a pipe: a walk that finds escapes writes a
    // line per node, past what a pipe holds while nothing reads it, and
    // would block there until killed.
    let log = dir.join("walk.log");
    let mut child = Command::new(KUI)
        .args(["run", "--headless", "--scale", scale, "walk.lua"])
        .current_dir(&dir)
        .env("KUI_CACHE_DIR", dir.join(".cache"))
        .env("KUI_PAINT_AUDIT", "1")
        .env_remove("KUI_FLAGS")
        .env_remove("KUI_LOG")
        .stdout(std::fs::File::create(&log).unwrap())
        .stderr(std::fs::File::options().append(true).open(&log).unwrap())
        .spawn()
        .expect("run kui");
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if start.elapsed() > Duration::from_secs(240) {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let s = std::fs::read_to_string(&log).unwrap();
    assert!(status.is_some_and(|s| s.success()), "{s}");
    let escapes: Vec<&str> = s.lines().filter(|l| l.contains("[paint-escape]")).collect();
    assert!(
        escapes.is_empty(),
        "{} node(s) drew outside the box they are in:\n{}",
        escapes.len(),
        escapes.join("\n")
    );
    assert!(
        s.contains("ringed\ttrue"),
        "Tab put the ring on the checkbox:\n{s}"
    );
    let line = s
        .lines()
        .find(|l| l.starts_with("kui: paint audit: "))
        .unwrap_or_else(|| panic!("no audit line:\n{s}"));
    let n: Vec<u64> = line
        .trim_start_matches("kui: paint audit: ")
        .split(", ")
        .map(|f| f.split(' ').next().unwrap().parse().unwrap())
        .collect();
    assert!(
        n[0] > 400 && n[1] > 100_000,
        "the audit looked at enough: {line}"
    );
    assert_eq!(n[2], 0, "{line}");
    assert!(!s.contains("warning"), "{s}");
}

#[test]
fn nothing_the_kit_app_draws_leaves_the_box_it_is_in() {
    kit_paint_audit("kit-app-audit", "1");
}

#[test]
fn nothing_the_kit_app_draws_leaves_the_box_it_is_in_at_a_fractional_scale() {
    kit_paint_audit("kit-app-audit-1-5", "1.5");
}

/// A walk of the Kit app driven by real input (`kui.input`): a view that
/// prints where focus is when asked (`probe(name)`) — the focused node's
/// label, or its key, and the page — and the live line chart wrapped in a
/// box of the app's own (`probe.chart`) whose rect it prints when asked
/// (`want_chart()`), so the walk can put the pointer on it.
const KIT_WALK_HEAD: &str = r##"
local kit = require("kit.ui")
local line_chart = kit.line_chart
kit.line_chart = function(p)
  if not p.focusable then return line_chart(p) end
  return column { key = "probe.chart", width = "grow", on_layout = { kind = "noop" }, line_chart(p) }
end
require("main")
model = init()
local inner, asked, chart_asked = view, nil, false
local viewed = 0
chart = nil
function probe(name) asked = name end
function want_chart() chart_asked = true end
function view(env)
  local t = inner(env)
  viewed = viewed + 1
  if chart_asked then
    chart, chart_asked = env.layout_of("probe.chart"), false
  end
  if asked then
    local f = env.focus
    print("focus", asked, model.page, f and (env.label_of(f) or tostring(f)) or "none")
    asked = nil
  end
  return t
end
local function run(steps)
  local i, last = 1, -1
  kui.timer.every(120, function()
    -- Wait for the previous step to reach a view, even under load.
    if viewed == last then return end
    last = viewed
    if not steps[i] then kui.exit(0)
    elseif steps[i]() ~= false then i = i + 1 end
  end)
end
"##;

/// What the walk printed: each `focus` line as (probe, page, focused).
fn focus_lines(s: &str) -> Vec<(String, String, String)> {
    s.lines()
        .filter_map(|l| l.strip_prefix("focus\t"))
        .map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f[0].to_string(), f[1].to_string(), f[2].to_string())
        })
        .collect()
}

/// Tab and Shift-Tab, pressed as keys, walk the Kit app's controls: the
/// gallery's key sink (its page shortcut) is around them all, and it is no
/// Tab stop and keeps no Tab (backlog: the regression where Tab moved
/// nothing anywhere in the gallery). From launch, a page reached with ⌥↓,
/// and a press on a control — which gives the sink the keyboard — Tab goes
/// on from where the press was.
#[test]
fn the_kit_app_tabs_through_the_inputs_page_with_real_keys() {
    let dir = kit_app(
        "kit-app-tab",
        &format!(
            "{KIT_WALK_HEAD}{}",
            r##"
        run({
          function() kui.input.key("down", { alt = true }) end,
          function() probe("paged") end,
          function() kui.input.key("tab") end, function() probe("t1") end,
          function() kui.input.key("tab") end, function() probe("t2") end,
          function() kui.input.key("tab") end, function() probe("t3") end,
          function() kui.input.key("tab") end, function() probe("t4") end,
          function() kui.input.key("tab") end, function() probe("t5") end,
          function() kui.input.key("tab", { shift = true }) end, function() probe("back") end,
          function() kui.input.key("tab", { shift = true }) end, function() probe("back2") end,
        })
        "##
        ),
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 60);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    let lines = focus_lines(&s);
    let at = |name: &str| {
        lines
            .iter()
            .find(|l| l.0 == name)
            .unwrap_or_else(|| panic!("no {name} in:\n{s}"))
            .clone()
    };
    assert_eq!(
        at("paged").1,
        "inputs",
        "⌥↓ from launch goes to the next page:\n{s}"
    );
    let tabs: Vec<String> = ["t1", "t2", "t3", "t4", "t5"]
        .iter()
        .map(|n| at(n).2)
        .collect();
    assert!(
        tabs.iter().all(|f| f != "none"),
        "each Tab lands somewhere: {tabs:?}"
    );
    let mut distinct = tabs.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), tabs.len(), "each Tab moves on: {tabs:?}");
    assert_eq!(at("back").2, tabs[3], "Shift-Tab goes back one:\n{s}");
    assert_eq!(at("back2").2, tabs[2], "and another:\n{s}");
    assert!(
        lines.iter().all(|l| l.1 == "inputs"),
        "Tab pages nothing:\n{s}"
    );
}

/// The Charts page: Tab moves focus with the pointer over the live line
/// chart (its readout up), and after a click on the chart; the chart, a
/// Tab stop, steps its readout with the arrows and leaves ⌥↓ to the page
/// shortcut and Tab to the ring.
#[test]
fn the_kit_app_tabs_after_hovering_and_pressing_the_live_chart() {
    let dir = kit_app(
        "kit-app-chart-tab",
        &format!(
            "{KIT_WALK_HEAD}{}",
            r##"
        local function middle() return chart.x + chart.w / 2, chart.y + chart.h / 2 end
        run({
          function() kui.dispatch({ kind = "page", change = { value = "charts" } }) end,
          function() want_chart() end, function() end,
          function() kui.input.move(middle()) end, function() end,
          function() kui.input.key("tab") end, function() probe("h1") end,
          function() kui.input.key("tab") end, function() probe("h2") end,
          function() kui.input.key("tab") end, function() probe("h3") end,
          function() kui.input.click(middle()) end, function() probe("pressed") end,
          function() kui.input.key("tab") end, function() probe("after") end,
          function() kui.input.key("tab", { shift = true }) end, function() probe("chart") end,
          function() kui.input.key("left") end, function() probe("stepped") end,
          function() kui.input.key("down", { alt = true }) end, function() probe("paged") end,
          function() kui.input.key("up", { alt = true }) end, function() probe("back") end,
        })
        "##
        ),
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 60);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    let lines = focus_lines(&s);
    let at = |name: &str| {
        lines
            .iter()
            .find(|l| l.0 == name)
            .unwrap_or_else(|| panic!("no {name} in:\n{s}"))
            .clone()
    };
    let hovered: Vec<String> = ["h1", "h2", "h3"].iter().map(|n| at(n).2).collect();
    let mut distinct = hovered.clone();
    distinct.dedup();
    assert!(
        hovered.iter().all(|f| f != "none") && distinct.len() == 3,
        "Tab moves on under a pointer over the chart: {hovered:?}"
    );
    let after = at("after").2;
    assert!(
        after != "none" && after != at("pressed").2,
        "Tab moves on after a press on the chart:\n{s}"
    );
    assert_eq!(
        at("chart").2,
        "plot",
        "Shift-Tab back onto the chart, a Tab stop:\n{s}"
    );
    assert_eq!(at("stepped").2, "plot", "an arrow keeps it there");
    assert_eq!(
        at("paged").1,
        "trace",
        "⌥↓ from the focused chart goes to the next page:\n{s}"
    );
    assert_eq!(at("back").1, "charts", "⌥↑ back:\n{s}");
}

/// ⌥↓ and ⌥↑, pressed as keys, go to the next and the previous page,
/// round the ends, from the key sink around the app; a text editor with
/// the keyboard keeps them, and another chord is not the shortcut.
#[test]
fn the_kit_app_pages_with_alt_up_and_down_but_not_in_an_editor() {
    let dir = kit_app(
        "kit-app-keys",
        &format!(
            "{KIT_WALK_HEAD}{}",
            r##"
        local function alt(code, shift) kui.input.key(code, { alt = true, shift = shift }) end
        -- The view, asked to move the keyboard on until a text editor has it.
        local walk, hunting, editing = view, false, false
        function view(env)
          local t = walk(env)
          editing = env.focus and env.edit_text(env.focus) ~= nil
          if hunting and not editing then env.focus_next() end
          return t
        end
        run({
          function() alt("down") end, function() probe("p1") end,
          function() alt("down") end, function() probe("p2") end,
          function() alt("up") alt("up") alt("up") end, function() probe("p3") end,
          function() alt("down", true) end, function() probe("p4") end,
          function() alt("down") end, function() probe("p5") end,
          function() kui.dispatch({ kind = "page", change = { value = "inputs" } }) hunting = true end,
          function()
            if not editing then return false end
            hunting = false
            alt("down")
          end,
          function() probe("editing") end,
        })
        "##
        ),
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 60);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    let lines = focus_lines(&s);
    let pages: Vec<&str> = lines
        .iter()
        .filter(|l| l.0.starts_with('p'))
        .map(|l| l.1.as_str())
        .collect();
    assert_eq!(
        pages,
        ["inputs", "data", "icons", "icons", "overview"],
        "⌥↓ on, ⌥↑ back round the first, ⇧⌥↓ nothing:\n{s}"
    );
    let editing = lines
        .iter()
        .find(|l| l.0 == "editing")
        .expect("the editing probe");
    assert_eq!(editing.1, "inputs", "a text field keeps ⌥↓:\n{s}");
}

/// Tab, pressed as a key, walks the Charts page's whole ring twice: as it
/// is, and with every chart drawn as an empty box. The stops the charts
/// add are the live line chart, which says `focusable = true` (its card
/// shows the arrows stepping the readout), and the bar chart whose bars
/// the app picks from (`on_select`): the sparkline, the histogram, the
/// lying bars — every chart that did not ask — are passed over.
#[test]
fn the_kit_app_tabs_past_every_chart_that_did_not_ask_to_be_a_stop() {
    let dir = kit_app(
        "kit-app-charts-tab",
        &format!(
            "{KIT_WALK_HEAD}{}",
            r##"
        no_charts = false
        for _, name in ipairs({ "line_chart", "sparkline", "histogram", "bar_chart" }) do
          local chart = kit[name]
          kit[name] = function(p) if no_charts then return row { width = 10, height = 10 } end return chart(p) end
        end
        local steps = { function() kui.dispatch({ kind = "page", change = { value = "charts" } }) end, function() end }
        for pass = 1, 2 do
          for i = 1, 40 do
            steps[#steps + 1] = function() kui.input.key("tab") end
            steps[#steps + 1] = function() probe("p" .. pass) end
          end
          steps[#steps + 1] = function() no_charts = true; kui.dispatch({ kind = "audit_scroll" }) end
          steps[#steps + 1] = function() end
        end
        run(steps)
        "##
        ),
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 120);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    let lines = focus_lines(&s);
    let stops = |pass: &str| {
        let mut v: Vec<String> = lines
            .iter()
            .filter(|l| l.0 == pass)
            .map(|l| l.2.clone())
            .collect();
        assert!(
            v.len() == 40
                && lines
                    .iter()
                    .filter(|l| l.0 == pass)
                    .all(|l| l.1 == "charts"),
            "{pass}:\n{s}"
        );
        v.sort();
        v.dedup();
        v
    };
    let (with, without) = (stops("p1"), stops("p2"));
    let charts: Vec<&String> = with.iter().filter(|k| !without.contains(k)).collect();
    assert_eq!(
        charts,
        ["b1", "plot"],
        "the charts' stops: the bars to pick and the live line chart that asked, no other:\n{s}"
    );
    assert!(
        without.iter().all(|k| with.contains(k)),
        "the rest of the ring is the same:\n{s}"
    );
}

/// The Kit app describes its own design system (addons/kit/app/design):
/// the Foundations page draws the brand book, the Colours page every colour
/// role Kit exports now, with its usage note and following the Theme
/// panel's skin, the Type and Icons pages draw, ⌥↓ from the last card page
/// reaches them, and a card's Guide shows its components' guidelines.
#[test]
fn the_kit_app_describes_its_design_system() {
    let dir = kit_app(
        "kit-app-design",
        &format!(
            "{KIT_WALK_HEAD}{}",
            r##"
        local design = require("design")
        local inner2, said = view, nil
        function view(env)
          local t = inner2(env)
          if said then
            local live = design.live_colors(env)
            local n = 0
            for _ in pairs(live) do n = n + 1 end
            print("design", said, model.page, n, string.format("%08x", live.panel or 0),
              tostring(design.tokens() ~= nil), #design.icon_names())
            said = nil
          end
          return t
        end
        run({
          function() kui.dispatch({ kind = "page", change = { value = "keyboard" } }) end,
          function() kui.input.key("down", { alt = true }) end, function() probe("paged") end,
          function() said = "foundations" end,
          function() kui.dispatch({ kind = "page", change = { value = "colours" } }) end,
          function() said = "neutral" end,
          function() kui.dispatch({ kind = "theme", field = "skin", change = { value = "phosphor" } }) end,
          function() end, function() said = "phosphor" end,
          function() kui.dispatch({ kind = "page", change = { value = "type" } }) end, function() said = "type" end,
          function() kui.dispatch({ kind = "page", change = { value = "icons" } }) end, function() said = "icons" end,
          function() kui.dispatch({ kind = "page", change = { value = "inputs" } }) end,
          function() kui.dispatch({ kind = "guide", name = "inputs/buttons" }) end,
          function() print("guides", table.concat(design.guides_of(require("pages").DEMOS["inputs/buttons"].call), " "),
            tostring(model.guide["inputs/buttons"])) end,
        })
        "##
        ),
    );
    let o = kui(&dir, &["run", "--headless", "walk.lua"], 60);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(!s.contains("warning"), "{s}");
    let lines = focus_lines(&s);
    let paged = lines
        .iter()
        .find(|l| l.0 == "paged")
        .expect("the paged probe");
    assert_eq!(
        paged.1, "foundations",
        "⌥↓ from the last card page reaches the design system:\n{s}"
    );
    let design: Vec<Vec<&str>> = s
        .lines()
        .filter_map(|l| l.strip_prefix("design\t"))
        .map(|l| l.split('\t').collect())
        .collect();
    let at = |name: &str| {
        design
            .iter()
            .find(|d| d[0] == name)
            .unwrap_or_else(|| panic!("no {name}:\n{s}"))
            .clone()
    };
    for name in ["foundations", "neutral", "phosphor", "type", "icons"] {
        let d = at(name);
        assert!(
            d[2].parse::<usize>().unwrap() >= 60,
            "{name}: Kit's colour roles read live: {d:?}"
        );
        assert_eq!(d[4], "true", "{name}: design/tokens.json read: {d:?}");
        assert_eq!(
            d[5], "40",
            "{name}: the icon set read from the brand book: {d:?}"
        );
    }
    assert_ne!(
        at("neutral")[3],
        at("phosphor")[3],
        "the Colours page follows the skin:\n{s}"
    );
    let guides = s
        .lines()
        .find_map(|l| l.strip_prefix("guides\t"))
        .expect("the guides line");
    assert!(
        guides.starts_with("Button IconButton") && guides.ends_with("true"),
        "the Buttons card's guides open: {guides}"
    );
}

/// The Kit app's live feeds tick only while the page in view reads them.
/// Drive the real timer callbacks with virtual time and count feed
/// messages independently of unrelated worker replies and redraws.
#[test]
fn the_kit_apps_feeds_tick_only_for_a_page_that_reads_them() {
    let dir = kit_app(
        "kit-app-feeds",
        r##"
        local test = require("kui.test")
        test.it("live feeds follow the page and Live switch", function()
          test.start()
          test.task([[
            -- The worker's large datasets are covered by the gallery
            -- tests. Keep them out of this probe's recorded frames.
            model.rows, model.spans = nil, nil
            local deliveries = { tick = 0, log = 0 }
            local app_update = update
            function update(msg)
              if msg.kind == "rows" or msg.kind == "trace" then return end
              if deliveries[msg.kind] ~= nil then
                deliveries[msg.kind] = deliveries[msg.kind] + 1
              end
              app_update(msg)
            end

            local function show(page)
              kui.dispatch({ kind = "page", change = { value = page } })
              repeat kui.sleep(1) until model.page == page
            end
            local function rev(ch) return ch and ch.rev or -1 end
            local function period(feed) return timers[feed] and timers[feed].ms end
            local function observe(ms, ticks, logs, samples)
              local tick, log = deliveries.tick, deliveries.log
              local chart_rev, log_rev = rev(model.chart), rev(model.log)
              local n, lines = #model.series.t, #model.log_lines.time
              kui.sleep(ms)
              local where = model.page .. (model.live and "" or " with Live off")
              assert(deliveries.tick - tick == ticks, where .. ": unexpected chart ticks")
              assert(deliveries.log - log == logs, where .. ": unexpected log ticks")
              assert(#model.series.t - n == samples, where .. ": unexpected chart sample count")
              assert(#model.log_lines.time - lines == logs, where .. ": unexpected log line count")
              assert((rev(model.chart) ~= chart_rev) == (ticks > 0), where .. ": unexpected chart revision")
              assert((rev(model.log) ~= log_rev) == (logs > 0), where .. ": unexpected log revision")
            end

            show("inputs")
            assert(next(timers) == nil, "Inputs does not schedule a feed")
            observe(1001, 0, 0, 0)

            show("charts")
            assert(period("tick") == 100 and period("log") == nil, "Charts runs the chart every 100 ms")
            observe(301, 3, 0, 3)

            show("data")
            assert(period("tick") == nil and period("log") == 400, "Data runs the log every 400 ms")
            observe(801, 0, 2, 0)

            show("overview")
            assert(period("tick") == 1000 and period("log") == nil, "Overview runs the chart every second")
            observe(2001, 2, 0, 20)

            kui.dispatch({ kind = "live", toggle = { on = false } })
            repeat kui.sleep(1) until not model.live
            assert(next(timers) == nil, "Live off cancels all feed timers")
            observe(1001, 0, 0, 0)

            local live = require("demos.feeds")
            model.live = true
            for _ = 1, 600 do live.log_line(model) end
            assert(#model.log == 500 and #model.log_lines.time == 500, "the log keeps its last 500 lines")
          ]])
        end)
        "##,
    );
    let o = kui(&dir, &["test", "walk.lua"], 60);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("1 passed, 0 failed"),
        "{s}"
    );
    assert!(!s.contains("warning"), "{s}");
}

/// Kit's design system docs stay true to Kit: a guideline for every
/// component of the schema and none for a component Kit lacks; the
/// brand book's icon set Kit's own; and tokens.json's colour roles and
/// values what Kit computes in every theme (design/tokens.lua's check,
/// which `-- --write` turns into a rewrite of the file).
#[test]
fn kits_design_docs_match_kit() {
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit");
    let schema = std::fs::read_to_string(kit.join("schema.lua")).unwrap();
    let components: Vec<String> = schema
        .lines()
        .filter_map(|l| l.strip_prefix("    { \""))
        .filter_map(|l| l.split('"').next())
        .map(|n| {
            n.split('_')
                .map(|w| {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                })
                .collect::<String>()
        })
        .collect();
    let mut guides: Vec<String> = std::fs::read_dir(kit.join("app/design/components"))
        .unwrap()
        .filter_map(|e| {
            e.ok()?
                .file_name()
                .to_str()?
                .strip_suffix(".md")
                .map(str::to_string)
        })
        .collect();
    guides.sort();
    let mut want = components.clone();
    want.sort();
    let missing: Vec<&String> = want.iter().filter(|c| !guides.contains(c)).collect();
    let stray: Vec<&String> = guides.iter().filter(|g| !want.contains(g)).collect();
    assert!(
        missing.is_empty(),
        "components with no guideline in app/design/components: {missing:?}"
    );
    assert!(
        stray.is_empty(),
        "guidelines for no component of the schema: {stray:?}"
    );

    let icons_src = std::fs::read_to_string(kit.join("src/icons.tl")).unwrap();
    let body = icons_src
        .split("local BODY")
        .nth(1)
        .unwrap()
        .split("\n}")
        .next()
        .unwrap();
    let mut icons: Vec<&str> = body
        .lines()
        .filter_map(|l| l.trim_start().split_once(" = "))
        .map(|(n, _)| n.trim())
        .filter(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect();
    icons.sort();
    let book = std::fs::read_to_string(kit.join("app/design/README.md")).unwrap();
    let line = book
        .lines()
        .find(|l| l.starts_with("- The set: "))
        .expect("the brand book's icon set");
    let mut listed: Vec<&str> = line.split('`').skip(1).step_by(2).collect();
    listed.sort();
    assert_eq!(listed, icons, "the brand book lists Kit's icons");

    let o = kui(
        &kit.join("app/design"),
        &["run", "--headless", "tokens.lua", "--", "--check"],
        60,
    );
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("tokens.json matches Kit"),
        "{s}"
    );
}

/// The Kit app is Kit's gallery: every component its schema describes is
/// placed on one of its pages (by its wrapper, `kit.<name>(`), so a new
/// component cannot ship without a live demo.
#[test]
fn the_kit_app_places_every_component() {
    let kit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit");
    let schema = std::fs::read_to_string(kit.join("schema.lua")).unwrap();
    let mut rels = Vec::new();
    lua_files(&kit.join("app"), Path::new(""), &mut rels);
    let app = rels
        .iter()
        .map(|f| std::fs::read_to_string(kit.join("app").join(f)).unwrap())
        .collect::<String>();
    // A component's entry opens a line of its own: `    { "name",`.
    let names: Vec<&str> = schema
        .lines()
        .filter_map(|l| l.strip_prefix("    { \""))
        .filter_map(|l| l.split('"').next())
        .collect();
    assert!(names.len() >= 39, "the schema's components: {names:?}");
    let missing: Vec<&&str> = names
        .iter()
        .filter(|n| !app.contains(&format!("kit.{n}(")))
        .collect();
    assert!(
        missing.is_empty(),
        "components with no demo in the Kit app: {missing:?}"
    );
    // And it runs as an app of its own: a name, an id, a window.
    let config = std::fs::read_to_string(kit.join("app/kui.config.lua")).unwrap();
    assert!(
        config.contains("name = \"Kit\"") && config.contains("id = \"dev.kui.kit.gallery\""),
        "{config}"
    );
}

/// Runs a Kit sample's own headless test (addons/kit/samples/<name>/test),
/// in place: each writes only to the temp folder and serves on a free port.
fn kit_sample(name: &str, cases: usize) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../addons/kit/samples")
        .join(name);
    let (_refused, url) = refused_http();
    let mut cmd = Command::new(KUI);
    let artifacts = tempfile::tempdir().unwrap();
    // Several scenarios share one file deadline. Scale it with the outer
    // process deadline on slower test hosts.
    cmd.args(["test", "--timeout"])
        .arg(scaled_timeout(30).as_millis().to_string())
        .arg("--output")
        .arg(artifacts.path())
        .current_dir(&dir)
        .env("KUI_TEST_REFUSED_URL", url.trim_end_matches('/'));
    let o = run_kui(cmd, 60);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains(&format!("{cases} passed, 0 failed")),
        "{name}:\n{s}"
    );
    assert!(!s.contains("warning"), "{name}:\n{s}");
}

/// The book's runner chapter (docs/book/src/runner.md) ends with this app
/// and its test, so the chapter cannot drift from what runs.
#[test]
fn the_books_task_list_passes_its_own_test() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/lua/tutorial/tasks");
    let artifacts = tempfile::tempdir().unwrap();
    let o = kui(
        &dir,
        &["test", "--output", artifacts.path().to_str().unwrap()],
        60,
    );
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("2 passed, 0 failed"),
        "{s}"
    );
    assert!(!s.contains("warning"), "{s}");
}

#[test]
fn sample_explicit_driver_rejects_stale_replies_and_validates_pages() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/workflows");
    let output = kui(&dir, &["run", "check.lua", "--headless"], 20);
    let text = out(&output);
    assert!(
        output.status.success() && text.contains("Workflow checks passed"),
        "{text}"
    );
}

#[test]
fn the_relay_sample_sends_real_requests_to_its_mock_api() {
    kit_sample("relay", 1);
}

#[test]
fn the_watchtower_sample_runs_its_teal_dashboard() {
    kit_sample("watchtower", 1);
}

#[test]
fn the_field_notes_sample_keeps_its_notes_in_sqlite() {
    kit_sample("field-notes", 5);
}

#[test]
fn the_preferences_sample_validates_saves_and_reads_back() {
    kit_sample("preferences", 17);
}

#[test]
fn the_watchtower_sample_type_checks() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/kit/samples/watchtower");
    let o = kui(&dir, &["check", "."], 60);
    let s = out(&o);
    assert!(o.status.success() && s.contains("ok:"), "{s}");
}

#[test]
fn types_writes_what_editors_read() {
    let dir = app("types", &[("main.lua", "")]);
    let o = kui(&dir, &["types"], 20);
    assert!(o.status.success(), "{}", out(&o));
    for f in [
        ".kui/types/kui.d.tl",
        ".kui/types/kit/ui.d.tl",
        ".kui/types/kui.lua",
        ".kui/types/kui_runner.lua",
        ".kui/types/kit/ui.lua",
        ".kui/types/kit/ask.lua",
        ".kui/types/kit/ask.d.tl",
        ".kui/types/kui/flow.lua",
        ".kui/types/kui/flow.d.tl",
        ".luarc.json",
        "tlconfig.lua",
    ] {
        assert!(dir.join(f).exists(), "{f}");
    }
    let decls = std::fs::read_to_string(dir.join(".kui/types/kui.d.tl")).unwrap();
    assert!(
        decls.contains("serve: function(opts?: ServeOpts): Server"),
        "the runner's API is in the kui record"
    );
}

#[test]
fn the_app_reads_its_arguments_folder_and_platform() {
    let dir = app(
        "args",
        &[(
            "main.lua",
            r#"
            print("args", table.concat(kui.args, ","))
            print("cwd", kui.cwd == kui.dir)
            print("platform", kui.platform ~= nil and kui.platform ~= "", kui.cpus >= 1, kui.process.pid > 0)
            print("create", kui.fs.create("lock", "a"), kui.fs.create("lock", "b"), kui.fs.read("lock"))
            kui.exit(0)
            "#,
        )],
    );
    let o = kui(
        &dir,
        &["run", "--headless", "--", "--port", "3001", "x y"],
        20,
    );
    let s = out(&o);
    assert!(s.contains("args\t--port,3001,x y"), "{s}");
    assert!(s.contains("cwd\ttrue"), "{s}");
    assert!(s.contains("platform\ttrue\ttrue\ttrue"), "{s}");
    assert!(
        s.contains("create\ttrue\tfalse\ta"),
        "a second create leaves the first's file:\n{s}"
    );
}

#[cfg(unix)]
#[test]
fn a_group_dies_whole_and_spawned_processes_end_with_the_app() {
    // The last spawn is `exec sleep`: dash (Ubuntu's sh) keeps `sh -c` as
    // the sleep's parent where macOS's sh execs, and a process outside a
    // group ends with the app by its own pid alone.
    let dir = app(
        "groups",
        &[
            (
                "tree.sh",
                "#!/bin/sh\n# a parent that starts a child and waits on it, as npx does\nsleep 31337 &\necho started\nwait\n",
            ),
            (
                "main.lua",
                r#"
                local function sleepers()
                  local r = kui.process.run("pgrep", { "-f", "sleep 3133" })
                  local n = 0
                  for _ in r.stdout:gmatch("%d+") do n = n + 1 end
                  return n
                end
                kui.spawn(function()
                  local p = kui.process.spawn("sh", { "tree.sh" }, { group = true })
                  print("line", p:read_line())
                  print("alive", kui.process.kill(p.pid, 0))
                  print("term", p:kill("term"))
                  print("code", p:wait())
                  kui.sleep(100)
                  print("orphans", sleepers())
                  print("after", p:kill())
                  -- what is still running when the app ends goes with it
                  kui.process.spawn("sh", { "-c", "exec sleep 31338" })
                  kui.exit(0)
                end)
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(s.contains("line\tstarted"), "{s}");
    assert!(s.contains("alive\ttrue"), "{s}");
    assert!(s.contains("term\ttrue"), "{s}");
    assert!(s.contains("code\tnil"), "a signal's exit has no code:\n{s}");
    assert!(
        s.contains("orphans\t0"),
        "the group's child died with it:\n{s}"
    );
    assert!(
        s.contains("after\tfalse"),
        "an exited process is not signalled again:\n{s}"
    );
    std::thread::sleep(Duration::from_millis(200));
    let left = Command::new("pgrep")
        .args(["-f", "sleep 31338"])
        .output()
        .unwrap();
    assert!(left.stdout.is_empty(), "the app's process ended with it");
}

#[test]
fn next_frame_hands_update_the_env_and_on_exit_runs_last() {
    let dir = app(
        "frame",
        &[(
            "main.lua",
            r#"
            function update(msg)
              if msg.kind == "go" then
                kui.next_frame(function(env)
                  print("env", type(env.set_clipboard), env.viewport_w > 0)
                  kui.exit(0)
                end)
              end
            end
            function on_exit() print("on_exit") end
            function view(env) return column {} end
            kui.dispatch({ kind = "go" })
            "#,
        )],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(s.contains("env\tfunction\ttrue"), "{s}");
    assert!(s.contains("on_exit"), "{s}");
}

#[test]
fn a_manifest_sets_the_window() {
    let dir = app(
        "manifest",
        &[
            (
                "kui.config.lua",
                r#"return { name = "Win", min_size = { w = 400, h = 300 }, chrome = "custom", titlebar = "medium" }"#,
            ),
            ("main.lua", "kui.exit(0)"),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let bad = app(
        "bad-manifest",
        &[
            ("kui.config.lua", r#"return { chrome = "glass" }"#),
            ("main.lua", ""),
        ],
    );
    let o = kui(&bad, &["run", "--headless"], 20);
    assert!(
        out(&o).contains("native, custom or borderless"),
        "{}",
        out(&o)
    );
}

#[test]
fn parse_args_reads_the_line_and_says_what_went_wrong_before_any_window() {
    let main = r#"
        local o = kui.parse_args {
          about = "a parser test",
          options = {
            port = { type = "integer", default = 3000, short = "p", help = "the port" },
            host = { default = "127.0.0.1", env = "PARSE_HOST" },
            dry_run = { type = "boolean" },
            tag = { many = true },
            mode = { choices = { "fast", "slow" }, default = "fast" },
          },
          args = { { name = "files", many = true } },
        }
        print("got", o.port, o.host, o.dry_run, kui.json.encode(o.tag), o.mode, kui.json.encode(o.files))
        function view(env) return column {} end
        kui.exit(0)
    "#;
    let dir = app("parse-args", &[("main.lua", main)]);
    let o = kui(
        &dir,
        &[
            "run",
            "--",
            "-p",
            "8080",
            "--dry-run",
            "--tag",
            "a",
            "--tag=b",
            "--mode=slow",
            "x",
            "y",
        ],
        20,
    );
    let s = out(&o);
    assert!(
        s.contains(r#"got	8080	127.0.0.1	true	["a","b"]	slow	["x","y"]"#),
        "{s}"
    );
    let o = kui(&dir, &["run"], 20);
    assert!(
        out(&o).contains(r#"got	3000	127.0.0.1	false	[]	fast	[]"#),
        "{}",
        out(&o)
    );

    // Help and mistakes end the app before its window, with no error of the runner's.
    let o = kui(&dir, &["run", "--", "--help"], 20);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(
        s.contains("parse-args")
            && s.contains("a parser test")
            && s.contains("-p, --port <integer>"),
        "{s}"
    );
    assert!(!s.contains("kui:") && !s.contains("got"), "{s}");
    let o = kui(&dir, &["run", "--", "--prot", "1"], 20);
    let s = out(&o);
    assert_eq!(o.status.code(), Some(2), "{s}");
    assert!(
        s.contains("unknown option --prot (did you mean --port?)"),
        "{s}"
    );
    assert!(!s.contains("stack traceback"), "{s}");
    let o = kui(&dir, &["run", "--", "--mode", "medium"], 20);
    assert!(
        out(&o).contains("expected one of fast, slow"),
        "{}",
        out(&o)
    );
}

#[test]
fn parse_args_subcommands_keep_each_scopes_values_and_inherit_flags() {
    let dir = app(
        "parse-commands",
        &[(
            "main.lua",
            r#"
            local spec = {
              options = {
                verbose = { type = "boolean", short = "v" },
                tag = { many = true },
                host = { default = "localhost" },
              },
              commands = {
                serve = {
                  options = {
                    port = { type = "integer", default = 3000, short = "p" },
                    mode = { choices = { "fast", "slow" }, default = "fast" },
                  },
                  args = { { name = "files", many = true } },
                },
                remote = {
                  command_required = true,
                  options = { host = { default = "remote" } },
                  commands = {
                    add = {
                      options = { force = { type = "boolean", short = "f" } },
                      args = { { name = "url", required = true } },
                      rest = "extra",
                    },
                  },
                },
              },
            }
            local o = kui.parse_args(spec, {})
            assert(o.command == nil and o.command_args == nil and not o.verbose)
            assert(o.host == "localhost" and #o.tag == 0)

            o = kui.parse_args(spec, {
              "--tag=before", "--verbose", "serve", "-p8080", "--tag", "after",
              "--no-verbose", "--mode=slow", "--", "--help", "remote",
            })
            assert(o.command == "serve" and not o.verbose)
            assert(table.concat(o.tag, ",") == "before,after")
            local c = o.command_args
            assert(c.port == 8080 and c.mode == "slow" and c.host == nil)
            assert(table.concat(c.files, ",") == "--help,remote")

            o = kui.parse_args(spec, {
              "--host=parent", "remote", "add", "--host=child", "-v", "-f", "https://example.com",
              "--tag=nested", "extra",
            })
            assert(o.command == "remote" and o.host == "parent" and o.verbose)
            assert(o.tag[1] == "nested")
            c = o.command_args
            assert(c.host == "child" and c.command == "add")
            assert(c.command_args.force and c.command_args.url == "https://example.com")
            assert(c.command_args.extra[1] == "extra")

            o = kui.parse_args({
              args = { { name = "project", required = true } },
              commands = { build = { args = { { name = "count", type = "integer" } } } },
            }, { "my-project", "build", "7" })
            assert(o.project == "my-project" and o.command == "build")
            assert(o.command_args.count == 7)

            o = kui.parse_args({
              options = { token = { required = true }, enabled = { type = "boolean", default = true } },
              commands = { test = {} },
            }, { "test", "--token=secret", "--enabled=false" })
            assert(o.token == "secret" and not o.enabled)

            kui.env.PARSE_COMMAND_PORT = "9000"
            local defaults = {
              options = { parent = { short = "p", default = "root" } },
              commands = {
                serve = { options = { port = { type = "integer", short = "p", env = "PARSE_COMMAND_PORT" } } },
              },
            }
            o = kui.parse_args(defaults, { "-p=before", "serve", "-p8080", "--parent=after" })
            assert(o.parent == "after" and o.command_args.port == 8080)
            o = kui.parse_args(defaults, { "serve" })
            assert(o.parent == "root" and o.command_args.port == 9000)
            kui.env.PARSE_COMMAND_PORT = nil
            print("subcommands OK")
            kui.exit(0)
            "#,
        )],
    );
    let o = kui(&dir, &["run"], 20);
    assert!(
        o.status.success() && out(&o).contains("subcommands OK"),
        "{}",
        out(&o)
    );
}

#[test]
fn parse_args_subcommands_print_scoped_help_and_errors_before_any_window() {
    let dir = app(
        "parse-command-help",
        &[(
            "main.lua",
            r#"
            kui.parse_args {
              name = "tool",
              about = "a command test",
              command_required = true,
              options = { verbose = { type = "boolean", short = "v", help = "all commands" } },
              commands = {
                serve = {
                  about = "serve files",
                  options = {
                    port = { type = "integer", required = true, short = "p" },
                    mode = { choices = { "fast", "slow" } },
                  },
                  args = { { name = "file", required = true } },
                },
                remote = {
                  about = "manage remotes",
                  command_required = true,
                  options = { token = { required = true } },
                  commands = {
                    add = {
                      about = "add a remote",
                      options = { version = { short = "v" } },
                      epilog = "A remote example",
                    },
                  },
                },
              },
            }
            error("parser returned")
            "#,
        )],
    );
    for (args, expected, absent) in [
        (
            vec!["--help"],
            vec![
                "usage: tool [options] <command>",
                "commands:",
                "serve files",
                "manage remotes",
            ],
            "--port",
        ),
        (
            vec!["serve", "--help"],
            vec![
                "tool serve — serve files",
                "usage: tool serve [options] <file>",
                "-p, --port",
                "-v, --verbose",
            ],
            "manage remotes",
        ),
        (
            vec!["remote", "add", "-h"],
            vec![
                "tool remote add — add a remote",
                "--token",
                "--verbose",
                "-v, --version",
                "A remote example",
            ],
            "--port",
        ),
    ] {
        let mut argv = vec!["run", "--"];
        argv.extend(args);
        let o = kui(&dir, &argv, 20);
        let s = out(&o);
        assert!(o.status.success(), "{s}");
        for text in expected {
            assert!(s.contains(text), "missing {text}:\n{s}");
        }
        assert!(!s.contains(absent) && !s.contains("parser returned"), "{s}");
        if argv.contains(&"add") {
            assert!(
                !s.contains("-v, --verbose"),
                "a shadowed short flag is not advertised:\n{s}"
            );
        }
        assert!(o.stderr.is_empty(), "{s}");
    }
    for (args, expected) in [
        (vec![], "tool: a command is required"),
        (
            vec!["sevre"],
            "unknown command \"sevre\" (did you mean serve?)",
        ),
        (vec!["nonsense"], "unknown command \"nonsense\""),
        (
            vec!["remote", "ad"],
            "tool remote: unknown command \"ad\" (did you mean add?)",
        ),
        (
            vec!["remote", "--token=x"],
            "tool remote: a command is required",
        ),
        (
            vec!["serve", "--prot=1"],
            "tool serve: unknown option --prot (did you mean --port?)",
        ),
        (vec!["serve", "--port"], "tool serve: --port needs a value"),
        (
            vec!["serve", "--port=nope"],
            "tool serve: --port: expected a whole number",
        ),
        (
            vec!["serve", "--port=3", "x", "--mode=bad"],
            "tool serve: --mode: expected one of fast, slow",
        ),
        (vec!["serve", "--port=3"], "tool serve: <file> is required"),
        (vec!["serve", "x"], "tool serve: --port is required"),
        (
            vec!["serve", "--port=3", "x", "y"],
            "tool serve: unexpected argument \"y\"",
        ),
        (vec!["--", "serve"], "tool: unexpected argument \"serve\""),
    ] {
        let mut argv = vec!["run", "--"];
        argv.extend(args);
        let o = kui(&dir, &argv, 20);
        let s = out(&o);
        assert_eq!(o.status.code(), Some(2), "{s}");
        assert!(s.contains(expected), "missing {expected}:\n{s}");
        assert!(
            !s.contains("stack traceback") && !s.contains("parser returned"),
            "{s}"
        );
        assert!(o.stdout.is_empty(), "{s}");
    }
}

#[test]
fn parse_args_subcommand_specs_type_check_in_teal() {
    let dir = app(
        "parse-command-teal",
        &[(
            "main.tl",
            r#"
            local o = kui.parse_args {
              command_required = true,
              options = { verbose = { type = "boolean" } },
              commands = {
                remote = {
                  commands = {
                    add = { args = { { name = "url", required = true } } },
                  },
                },
              },
            }
            print(o.command)
            kui.exit(0)
            "#,
        )],
    );
    let o = kui(&dir, &["check"], 20);
    assert!(o.status.success(), "{}", out(&o));
}

#[test]
fn hashes_arrays_walks_and_logs() {
    let dir = app(
        "batteries",
        &[
            ("src/a.txt", "alpha"),
            ("src/deep/b.txt", "beta"),
            ("node_modules/x/c.txt", "skipped"),
            (
                "main.lua",
                r#"
                print("sha256", kui.hash.sha256("abc"))
                print("sha1", kui.hash.sha1("abc"))
                print("fnv", kui.hash.fnv("abc"))
                print("array", kui.json.encode({ empty = kui.json.array(), map = {} }))
                local back = kui.json.decode('{"list":[],"obj":{}}')
                print("round", kui.json.encode(back))
                kui.log.warn("careful", 1)
                kui.spawn(function()
                  local files = kui.fs.walk(".", { match = "*.txt" })
                  print("walk", table.concat(files, ","))
                  local texts = kui.fs.read_all({ "src/a.txt", "nope.txt", "src/deep/b.txt" })
                  print("read_all", texts[1], texts[2], texts[3])
                  local cmd = kui.process.command_line(kui.process.pid)
                  print("cmd", cmd ~= nil and cmd:find("kui") ~= nil, kui.process.command_line(999999) == nil)
                  kui.exit(0)
                end)
                "#,
            ),
        ],
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(
        s.contains("sha256\tba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        "{s}"
    );
    assert!(
        s.contains("sha1\ta9993e364706816aba3e25717850c26c9cd0d89d"),
        "{s}"
    );
    assert!(s.contains("fnv\te71fa2190541574b"), "{s}");
    assert!(s.contains(r#"array	{"empty":[],"map":{}}"#), "{s}");
    assert!(
        s.contains(r#"round	{"list":[],"obj":{}}"#),
        "an empty list decoded stays a list:\n{s}"
    );
    assert!(s.contains("[warn] careful\t1"), "{s}");
    assert!(
        s.contains("walk\tsrc/a.txt,src/deep/b.txt"),
        "node_modules is skipped:\n{s}"
    );
    assert!(s.contains("read_all\talpha\tfalse\tbeta"), "{s}");
    assert!(s.contains("cmd\ttrue\ttrue"), "{s}");
}

#[test]
fn encodes_hashes_seals_and_keeps_secrets() {
    let dir = app(
        "crypto",
        &[(
            "main.lua",
            r##"
            local h = kui.hex.encode
            print("b64", kui.base64.encode("hello"), kui.base64.encode("\251\255", { url = true }))
            print("b64back", kui.base64.decode("aGVsbG8") == "hello", h(kui.base64.decode("-_8=")))
            print("b64bad", kui.base64.try_decode("a"))
            print("hex", h("\0\171"), kui.hex.decode("00AB") == "\0\171", kui.hex.try_decode("abc"))
            print("sha384", kui.hash.sha384("abc"))
            print("sha256b64", kui.hash.sha256("abc", "base64"), #kui.hash.sha256("abc", "raw"))
            print("hmac", kui.hash.hmac("sha256", "key", "The quick brown fox jumps over the lazy dog"))
            print("hmacbad", pcall(kui.hash.hmac, "md5", "k", "d"))
            print("random", #kui.crypto.random(32), kui.crypto.random(16) ~= kui.crypto.random(16))
            print("equal", kui.crypto.equal("abc", "abc"), kui.crypto.equal("abc", "abd"))
            local key = kui.crypto.random(32)
            for _, alg in ipairs({ "aes-256-gcm", "chacha20-poly1305" }) do
              local sealed = kui.crypto.encrypt(key, "secret text", { alg = alg, aad = "v1" })
              print("aead", alg, #sealed, kui.crypto.decrypt(key, sealed, { alg = alg, aad = "v1" }))
              print("aeadbad", alg, kui.crypto.try_decrypt(key, sealed, { alg = alg, aad = "v2" }))
            end
            print("shortkey", kui.crypto.try_encrypt("short", "x"))
            print("secrets.store", kui.secrets.store)
            kui.spawn(function()
              print("pbkdf2", h(kui.crypto.pbkdf2("password", "salt", { iterations = 1 })))
              local a = kui.crypto.argon2("pw", "somesalt", { memory = 64, iterations = 1 })
              print("argon2", #a, a == kui.crypto.argon2("pw", "somesalt", { memory = 64, iterations = 1 }))
              local phc = kui.crypto.hash_password("hunter2", { memory = 64, iterations = 1 })
              print("phc", phc:sub(1, 10), kui.crypto.verify_password("hunter2", phc),
                kui.crypto.verify_password("hunter3", phc))
              print("phcbad", kui.crypto.try_verify_password("x", "not a hash"))
              print("probe", kui.secrets.probe())
              print("noname", kui.secrets.try_get(""))
              print("raised", pcall(kui.secrets.get, ""))
              print("get0", kui.secrets.get("token"))
              kui.secrets.set("token", "s3cr3t")
              print("get1", kui.secrets.get("token"), kui.secrets.get("token", { service = "other" }))
              print("del", kui.secrets.delete("token"), kui.secrets.delete("token"), kui.secrets.get("token"))
              kui.exit(0)
            end)
            "##,
        )],
    );
    let o = kui_env(
        &dir,
        &["run", "--headless"],
        &[("KUI_SECRETS", "memory")],
        &dir.join(".cache"),
        60,
    );
    let s = out(&o);
    for want in [
        "b64\taGVsbG8=\t-_8",
        "b64back\ttrue\tfbff",
        "b64bad\tfalse\tbase64:",
        "hex\t00ab\ttrue\tfalse\thex: an odd number of digits (3)",
        "sha384\tcb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        "sha256b64\tungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=\t32",
        "hmac\tf7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8",
        "kui.hash.hmac: no digest named \"md5\"",
        "random\t32\ttrue",
        "equal\ttrue\tfalse",
        "aead\taes-256-gcm\t39\tsecret text",
        "aead\tchacha20-poly1305\t39\tsecret text",
        "aeadbad\taes-256-gcm\tfalse\tcrypto: cannot decrypt",
        "shortkey\tfalse\tcrypto: the key must be 32 bytes",
        "secrets.store\tmemory",
        "pbkdf2\t120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b",
        "argon2\t32\ttrue",
        "phc\t$argon2id$\ttrue\tfalse",
        "phcbad\tfalse\tcrypto: not a password hash",
        "probe\ttrue",
        "noname\tfalse\tsecrets: a secret needs a name\tinvalid",
        "raised\tfalse\tsecrets: a secret needs a name",
        "get0\tnil",
        "get1\ts3cr3t\tnil",
        "del\ttrue\tfalse\tnil",
    ] {
        assert!(s.contains(want), "missing {want:?} in:\n{s}");
    }
}

#[test]
fn the_devtools_log_tab_shows_what_the_app_printed() {
    let dir = app(
        "log-tab",
        &[(
            "main.lua",
            r#"
            print("hello from print")
            kui.log.error("a bad thing")
            kui.devtools("log")
            function view(env) return column { text("app") } end
            "#,
        )],
    );
    let shot = dir.join("shot.png");
    let o = kui(
        &dir,
        &["run", "--shot", shot.to_str().unwrap(), "--after", "300"],
        30,
    );
    assert!(o.status.success(), "{}", out(&o));
    assert!(shot.exists(), "{}", out(&o));
}

// -- kui pack (ADR 0068) -----------------------------------------------------

/// Runs `kui <args>` in `dir` with the runner's cache in `cache` and the
/// extra environment `env`, killing it past `secs`.
fn kui_env(dir: &Path, args: &[&str], env: &[(&str, &str)], cache: &Path, secs: u64) -> Output {
    let mut cmd = Command::new(KUI);
    cmd.args(args)
        .current_dir(dir)
        .env("KUI_CACHE_DIR", cache)
        .env_remove("KUI_FLAGS")
        .env_remove("KUI_LOG")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    run_kui(cmd, secs)
}

/// An app that says what it can see of itself when packed, then ends.
fn packer(name: &str) -> PathBuf {
    app(
        name,
        &[
            (
                "kui.config.lua",
                r#"return { name = "Packer", id = "dev.kui.test.packer", version = "2.0.0" }"#,
            ),
            ("data.txt", "an asset"),
            ("lib.lua", r#"return { said = "a module" }"#),
            ("test/skip.lua", "error('test/ is not packed')"),
            (
                ".kui/docs/props.md",
                "written for the editor, not packed (ADR 0071)",
            ),
            (
                "main.lua",
                r#"
                local p = kui.packed
                print("packed", p ~= nil, p and p.bytecode)
                print("args", table.concat(kui.args, ","))
                print("id", kui.id, kui.app_version)
                print("asset", kui.fs.read("data.txt"))
                print("module", require("lib").said)
                print("test dir", kui.fs.exists("test/skip.lua"))
                print("kui dir", kui.fs.exists(".kui/docs/props.md"))
                local ok, err = pcall(kui.fs.write, "x.txt", "no")
                print("write", ok, (tostring(err):find("read%-only")) ~= nil)
                kui.exit(0)
                "#,
            ),
        ],
    )
}

// Exercise the real CLI and ZIP writer with stand-ins for both signing tools.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn pack_macos_signs_before_archiving_and_stops_on_notary_failure() {
    use kui_runner::archive::ZipReader;
    use std::os::unix::fs::PermissionsExt;

    let dir = packer("pack-macos-signing");
    let tools = tempfile::tempdir().unwrap();
    // The signer gets canonical paths. On macOS /var is a symlink.
    let credentials = tools.path().canonicalize().unwrap();
    let certificate = credentials.join("certificate with spaces");
    let password = credentials.join("password file");
    let api_key = credentials.join("api key");
    for path in [&certificate, &password, &api_key] {
        std::fs::write(path, "fixture").unwrap();
    }
    let signer = tools.path().join("rcodesign");
    std::fs::write(
        &signer,
        r#"#!/bin/sh
set -eu
for bundle do :; done
test -s "$bundle/Contents/MacOS/Packer"
test -s "$bundle/Contents/Info.plist"
test -s "$bundle/Contents/Resources/app.zip"
seal="$bundle/Contents/seal"
check_audio() {
  test -s "$1"
  while read -r line; do
    case "$line" in *com.apple.security.device.audio-input*) return 0 ;; esac
  done < "$1"
  exit 1
}
case "$1" in
  --force)
    test "$#" = 7 && test "$5" = --entitlements || exit 1
    check_audio "$6"
    echo adhoc > "$seal" ;;
  sign)
    if [ "$#" = 4 ]; then
      test "$2" = --entitlements-xml-path
      check_audio "$3"
      echo adhoc > "$seal"
      exit
    fi
    test "$#" = 9 && test "$2" = --for-notarization && test "$3" = --p12-file &&
      test "$4" = "$MACOS_P12_FILE" && test "$5" = --p12-password-file &&
      test "$6" = "$MACOS_P12_PASSWORD_FILE" && test "$7" = --entitlements-xml-path || exit 1
    check_audio "$8"
    echo developer-id > "$seal" ;;
  notary-submit)
    test "$#" = 5 && test "$2" = --api-key-file && test "$3" = "$APPLE_NOTARY_API_KEY_FILE" &&
      test "$4" = --staple && test -s "$seal" || exit 1
    test "$FAIL_NOTARY" = no
    echo ticket >> "$seal" ;;
  *) exit 1 ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&signer, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::copy(&signer, tools.path().join("codesign")).unwrap();
    for (folder, notarize, fail) in [
        ("local", false, false),
        ("release", true, false),
        ("failed", true, true),
        ("credential-in-app", true, true),
    ] {
        let output = tools.path().join(folder);
        let mut cmd = Command::new(KUI);
        cmd.current_dir(&dir)
            .args([
                "pack",
                "--target",
                "darwin-arm64",
                "--runner",
                "data.txt",
                "--out",
            ])
            .arg(&output)
            .env("PATH", tools.path())
            .env(
                "MACOS_P12_FILE",
                if folder == "credential-in-app" {
                    dir.join("data.txt")
                } else {
                    certificate.clone()
                },
            )
            .env("MACOS_P12_PASSWORD_FILE", &password)
            .env("APPLE_NOTARY_API_KEY_FILE", &api_key)
            .env("FAIL_NOTARY", if fail { "yes" } else { "no" });
        if notarize {
            cmd.arg("--macos-notarize");
        }
        let result = cmd.output().unwrap();
        let path = output.join("Packer-2.0.0-darwin-arm64.app.zip");
        assert_eq!(result.status.success(), !fail, "{}", out(&result));
        if fail {
            if folder == "credential-in-app" {
                assert!(out(&result).contains("signing credential"));
            }
            assert!(!path.exists());
            assert!(!output.join("SHA256SUMS").exists());
        } else {
            let zip = ZipReader::open_file(&path).unwrap();
            let plist = zip
                .get("Packer.app/Contents/Info.plist")
                .unwrap()
                .read()
                .unwrap();
            assert!(
                String::from_utf8(plist)
                    .unwrap()
                    .contains("NSMicrophoneUsageDescription")
            );
            let seal = zip.get("Packer.app/Contents/seal").unwrap().read().unwrap();
            assert_eq!(
                seal,
                if notarize {
                    "developer-id\nticket\n"
                } else {
                    "adhoc\n"
                }
                .as_bytes()
            );
        }
    }
}

#[test]
fn a_packed_archive_runs_from_itself_read_only_with_its_arguments() {
    let dir = packer("pack-kui");
    let cache = dir.join(".cache");
    let o = kui_env(
        &dir,
        &["pack", "--format", "kui", "--out", "dist"],
        &[],
        &cache,
        60,
    );
    assert!(o.status.success(), "{}", out(&o));
    let archive = dir.join("dist/packer-2.0.0.kui");
    assert!(archive.is_file(), "{}", out(&o));
    let o = kui_env(
        &dir,
        &[
            "run",
            archive.to_str().unwrap(),
            "--headless",
            "--",
            "a",
            "b",
        ],
        &[],
        &cache,
        60,
    );
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("packed\ttrue\tfalse"), "{s}");
    assert!(s.contains("args\ta,b"), "{s}");
    assert!(s.contains("id\tdev.kui.test.packer\t2.0.0"), "{s}");
    assert!(s.contains("asset\tan asset"), "{s}");
    assert!(s.contains("module\ta module"), "{s}");
    assert!(s.contains("test dir\tfalse"), "{s}");
    assert!(
        s.contains("kui dir\tfalse"),
        ".kui/ stays out of the archive:\n{s}"
    );
    assert!(
        s.contains("write\tfalse\ttrue"),
        "a packed app's own files are read-only:\n{s}"
    );
}

#[test]
fn a_source_archive_records_the_lua_entry_resolved_from_teal_config() {
    let dir = app(
        "pack-teal-config",
        &[
            (
                "kui.config.tl",
                r#"
                local entry: string = "screens/start.lua"
                return { name = "Start", id = "dev.kui.test.start", entry = entry }
                "#,
            ),
            ("main.lua", "-- default entry"),
            ("screens/start.lua", "-- configured entry"),
        ],
    );
    let output = kui(&dir, &["pack", "--format", "kui", "--out", "dist"], 60);
    assert!(output.status.success(), "{}", out(&output));

    let archive =
        kui_runner::archive::ZipReader::open_file(&dir.join("dist/start-0.0.0.kui")).unwrap();
    let source = archive.get("kui.pack.lua").unwrap().read().unwrap();
    let lua = mlua::Lua::new();
    let manifest: mlua::Table = lua.load(&source).eval().unwrap();
    let entry: String = manifest.get("entry").unwrap();
    assert_eq!(entry, "screens/start.lua");
    assert!(archive.get(&format!("app/{entry}")).is_some());
}

#[test]
fn a_bytecode_archive_runs_and_bytecode_loads_nowhere_else() {
    let dir = packer("pack-bytecode");
    let cache = dir.join(".cache");
    let o = kui_env(
        &dir,
        &["pack", "--format", "kui", "--bytecode", "--out", "dist"],
        &[],
        &cache,
        60,
    );
    assert!(o.status.success(), "{}", out(&o));
    let archive = dir.join("dist/packer-2.0.0.kui");
    let o = kui_env(
        &dir,
        &["run", archive.to_str().unwrap(), "--headless"],
        &[],
        &cache,
        60,
    );
    let s = out(&o);
    assert!(
        s.contains("packed\ttrue\ttrue") && s.contains("module\ta module"),
        "{s}"
    );

    let plain = app(
        "bytecode-refused",
        &[(
            "main.lua",
            r#"
            local f, err = load(string.dump(function() return 1 end))
            print("load", f == nil, err)
            kui.exit(0)
            "#,
        )],
    );
    let o = kui_env(&plain, &["run", "--headless"], &[], &cache, 60);
    let s = out(&o);
    assert!(
        s.contains("load\ttrue") && s.contains("binary chunk"),
        "{s}"
    );
}

/// A runner with an archive appended runs it: every argument the app's,
/// the runner's own from KUI_FLAGS. Packed for Linux with this machine's
/// own runner, so it runs here.
#[cfg(unix)]
#[test]
fn a_fused_binary_runs_its_app_with_every_argument_the_apps() {
    let dir = packer("pack-fused");
    let cache = dir.join(".cache");
    let o = kui_env(
        &dir,
        &[
            "pack",
            "--target",
            "linux-x64",
            "--format",
            "bin",
            "--runner",
            KUI,
            "--out",
            "dist",
        ],
        &[],
        &cache,
        60,
    );
    assert!(o.status.success(), "{}", out(&o));
    let tar = Command::new("tar")
        .args(["-xzf", "packer-2.0.0-linux-x64.tar.gz"])
        .current_dir(dir.join("dist"))
        .status()
        .unwrap();
    assert!(tar.success());
    let mut child = Command::new(dir.join("dist/packer"))
        .args(["--port", "3001"])
        .env("KUI_FLAGS", "--headless")
        .env("KUI_CACHE_DIR", &cache)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let o = child.wait_with_output().unwrap();
    let s = out(&o);
    assert!(s.contains("args\t--port,3001"), "{s}");
    assert!(s.contains("asset\tan asset"), "{s}");
}

#[cfg(target_os = "macos")]
#[test]
fn a_packed_app_loads_path_and_shell_before_its_first_process() {
    let dir = app(
        "pack-shell-env",
        &[
            (
                "kui.config.lua",
                r#"return { name = "ShellEnv", id = "dev.kui.test.shell-env", version = "1.0.0" }"#,
            ),
            (
                "main.lua",
                r#"
                local r = kui.process.run("shell-tool")
                print("tool", r.code, r.stdout:gsub("%s+$", ""))
                local s = kui.process.run("/bin/sh", { "-c", 'printf %s "$SHELL"' })
                print("shell", s.stdout)
                local o = kui.process.run("/bin/sh", { "-c", 'printf %s "$SHELL"' }, {
                  env = { SHELL = "/override" }
                })
                print("override", o.stdout)
                kui.exit(0)
                "#,
            ),
        ],
    );
    let cache = dir.join(".cache");
    let o = kui_env(
        &dir,
        &[
            "pack",
            "--target",
            "linux-x64",
            "--format",
            "bin",
            "--runner",
            KUI,
            "--out",
            "dist",
        ],
        &[],
        &cache,
        60,
    );
    assert!(o.status.success(), "{}", out(&o));
    let tar = Command::new("tar")
        .args(["-xzf", "shellenv-1.0.0-linux-x64.tar.gz"])
        .current_dir(dir.join("dist"))
        .status()
        .unwrap();
    assert!(tar.success());

    let tools = dir.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let tool = tools.join("shell-tool");
    std::fs::write(&tool, "#!/bin/sh\nprintf 'tool-ok\\n'\n").unwrap();
    let shell = dir.join("zsh");
    std::fs::write(
        &shell,
        format!(
            "#!/bin/sh\nsleep 0.2\nprintf '__KUI_PATH__{}\\0__KUI_SHELL__/probe/zsh\\0'\n",
            tools.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    for path in [&tool, &shell] {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    let o = Command::new(dir.join("dist/shellenv"))
        .env("KUI_FLAGS", "--headless")
        .env("KUI_CACHE_DIR", &cache)
        .env("PATH", "/usr/bin:/bin")
        .env("SHELL", &shell)
        .output()
        .unwrap();
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(s.contains("tool\t0\ttool-ok"), "{s}");
    assert!(s.contains("shell\t/probe/zsh"), "{s}");
    assert!(s.contains("override\t/override"), "{s}");
}

#[test]
fn pack_asks_for_an_id_and_run_warns_on_a_pin_it_does_not_cover() {
    let dir = app(
        "pack-no-id",
        &[
            (
                "kui.config.lua",
                r#"return { name = "NoId", kui = "0.0.1" }"#,
            ),
            ("main.lua", "print('ran') kui.exit(0)"),
        ],
    );
    let cache = dir.join(".cache");
    let o = kui_env(&dir, &["pack", "--format", "kui"], &[], &cache, 60);
    assert!(
        !o.status.success() && out(&o).contains("needs an id"),
        "{}",
        out(&o)
    );
    let o = kui_env(&dir, &["run", "--headless"], &[], &cache, 60);
    let s = out(&o);
    assert!(s.contains("ran") && s.contains("pins kui 0.0.1"), "{s}");
}

/// `kui docs` (ADR 0071): the carried docs searched in the terminal, an
/// ADR printed whole, and the book's address handed to the opener — here
/// `echo`, so no browser opens.
#[test]
fn docs_searches_what_the_runner_carries_and_prints_an_adr() {
    let dir = app("docs", &[]);
    std::fs::create_dir_all(&dir).unwrap();
    let o = kui(&dir, &["docs", "hover_bg"], 20);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert!(
        s.starts_with("hoverBg — props.md › Container props"),
        "the exact prop first:\n{s}"
    );
    let o = kui(
        &dir,
        &["docs", "how", "do", "I", "animate", "a", "removal"],
        20,
    );
    let s = out(&o);
    assert!(
        s.starts_with("How do I animate a removal? — howto.md"),
        "{s}"
    );
    let o = kui(&dir, &["docs", "kit.button"], 20);
    assert!(
        out(&o).starts_with("kit.button — Kit's component reference"),
        "{}",
        out(&o)
    );
    assert!(
        out(&o).contains("`on_press`"),
        "its props and events: {}",
        out(&o)
    );
    let o = kui(&dir, &["docs", "--adr", "71"], 20);
    let s = out(&o);
    assert!(
        o.status.success() && s.contains("# Docs that travel with kui"),
        "{s}"
    );
    let o = kui(&dir, &["docs", "--adr", "9999"], 20);
    assert!(
        !o.status.success() && out(&o).contains("no ADR 9999"),
        "{}",
        out(&o)
    );
    let o = kui(&dir, &["docs", "nothing-is-called-this"], 20);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    // An `echo` that is a program on every platform: on Windows it is
    // cmd's own, and a program only where Git's tools are on PATH.
    let echo = if cfg!(windows) {
        let f = dir.join("echo.cmd");
        std::fs::write(&f, "@echo off\r\necho %*\r\n").unwrap();
        f.into_os_string()
    } else {
        "echo".into()
    };
    let o = Command::new(KUI)
        .arg("docs")
        .env("KUI_BROWSER", &echo)
        .current_dir(&dir)
        .output()
        .unwrap();
    let s = out(&o);
    assert!(
        o.status.success() && s.matches("https://kui-book.qxuken.dev").count() == 2,
        "said and opened:\n{s}"
    );
    let help = out(&kui(&dir, &["help"], 20));
    assert!(help.contains("kui docs [query]"), "{help}");
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Without `--docs` or `--agents`, `kui new` writes what it always did:
/// no docs, no agent file, no `tooling` (ADR 0071, decision 3).
#[test]
fn new_without_flags_writes_no_docs_or_agent_files() {
    let root = app("new-plain", &[]);
    std::fs::create_dir_all(&root).unwrap();
    let o = kui(&root, &["new", "plain"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let dir = root.join("plain");
    assert!(dir.join(".kui/types/kui.lua").exists());
    for f in [".kui/docs", "AGENTS.md", "CLAUDE.md"] {
        assert!(!dir.join(f).exists(), "{f} was written unasked");
    }
    let manifest = std::fs::read_to_string(dir.join("kui.config.lua")).unwrap();
    assert!(!manifest.contains("tooling"), "{manifest}");
    assert_eq!(
        std::fs::read_to_string(dir.join(".kui/version"))
            .unwrap()
            .trim(),
        VERSION
    );
}

/// `--docs` writes `.kui/docs`, `--agents` the agent block too, and each
/// is remembered as `tooling` in the manifest — written into a new app's,
/// and placed in an existing one's with the rest of it untouched.
#[test]
fn docs_and_agents_write_them_and_the_manifests_tooling() {
    let root = app("new-tooling", &[]);
    std::fs::create_dir_all(&root).unwrap();
    let o = kui(&root, &["new", "docs", "--docs"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let dir = root.join("docs");
    for f in [
        "props.md",
        "howto.md",
        "kit.md",
        "book/runner.md",
        "adr/0071-docs-that-travel-with-kui.md",
    ] {
        assert!(dir.join(".kui/docs").join(f).exists(), "{f}");
    }
    assert!(
        !dir.join("AGENTS.md").exists(),
        "--docs alone writes no agent block"
    );
    let manifest = std::fs::read_to_string(dir.join("kui.config.lua")).unwrap();
    assert!(
        manifest.contains("tooling = { docs = true },"),
        "{manifest}"
    );

    let o = kui(&root, &["new", "agents", "--agents"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let dir = root.join("agents");
    assert!(
        dir.join(".kui/docs/props.md").exists(),
        "--agents implies --docs"
    );
    let block = std::fs::read_to_string(dir.join("AGENTS.md")).unwrap();
    assert!(
        block.starts_with("<!-- kui:begin") && block.trim_end().ends_with("<!-- kui:end -->"),
        "{block}"
    );
    for want in [
        VERSION,
        ".kui/types",
        ".kui/docs",
        "kui run --watch",
        "kui check",
        "Lua 5.5",
        "kit.ui",
        "Events are data",
    ] {
        assert!(block.contains(want), "{want} missing from:\n{block}");
    }
    let manifest = std::fs::read_to_string(dir.join("kui.config.lua")).unwrap();
    assert!(
        manifest.contains("tooling = { docs = true, agents = true },"),
        "{manifest}"
    );

    // An app of its own: `kui types --docs` adds one line to its manifest.
    let mine = "-- my app\nreturn {\n    name = \"mine\", -- the name\n    size = { w = 300, h = 200 },\n}\n";
    let dir = app(
        "types-tooling",
        &[("main.lua", "kui.exit(0)\n"), ("kui.config.lua", mine)],
    );
    let o = kui(&dir, &["types", "--docs"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let manifest = std::fs::read_to_string(dir.join("kui.config.lua")).unwrap();
    assert_eq!(
        manifest,
        mine.replacen(
            "return {\n",
            "return {\n    tooling = { docs = true },\n",
            1
        )
    );
    let o = kui(&dir, &["types", "--agents"], 20);
    assert!(o.status.success(), "{}", out(&o));
    let manifest = std::fs::read_to_string(dir.join("kui.config.lua")).unwrap();
    assert_eq!(
        manifest,
        mine.replacen(
            "return {\n",
            "return {\n    tooling = { docs = true, agents = true },\n",
            1
        )
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(o.status.success(), "the manifest still runs: {}", out(&o));
    let o = kui(&dir, &["run", "--docs"], 20);
    assert!(
        !o.status.success() && out(&o).contains("kui new's and kui types'"),
        "{}",
        out(&o)
    );
}

/// The agent block goes after what a `CLAUDE.md` the app already has
/// says, and is rewritten between its markers alone.
#[test]
fn the_agent_block_is_appended_to_claude_md_and_rewritten_in_place() {
    let mine = "# Mine\n\nKeep this.\n";
    let dir = app(
        "agents-claude",
        &[("main.lua", "kui.exit(0)\n"), ("CLAUDE.md", mine)],
    );
    let o = kui(&dir, &["types", "--agents"], 20);
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        !dir.join("AGENTS.md").exists(),
        "the block went into CLAUDE.md"
    );
    let text = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert!(
        text.starts_with("# Mine\n\nKeep this.\n\n<!-- kui:begin"),
        "{text}"
    );
    // Written by an older runner, with more of the app's own after it.
    let old = text.replace(VERSION, "0.0.1") + "\nAfter the block.\n";
    std::fs::write(dir.join("CLAUDE.md"), &old).unwrap();
    std::fs::write(dir.join(".kui/version"), "0.0.1\n").unwrap();
    let o = kui(&dir, &["check"], 20);
    assert!(
        out(&o).contains("the agent block in CLAUDE.md"),
        "{}",
        out(&o)
    );
    let now = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert_eq!(now, text + "\nAfter the block.\n");
    assert_eq!(now.matches("<!-- kui:begin").count(), 1);
}

/// `.kui/` written by another runner is rewritten by `kui run` and `kui
/// check` — the types, and the docs where the app opted in — in one line,
/// once; an app that opted into nothing gets nothing (decision 6).
#[test]
fn a_version_change_refreshes_kui_and_creates_nothing_unasked() {
    let dir = app("refresh-types", &[("main.lua", "kui.exit(0)\n")]);
    assert!(kui(&dir, &["types"], 20).status.success());
    std::fs::write(dir.join(".kui/version"), "0.0.1\n").unwrap();
    std::fs::remove_file(dir.join(".kui/types/kui.lua")).unwrap();
    let o = kui(&dir, &["run", "--headless"], 20);
    let s = out(&o);
    assert!(o.status.success(), "{s}");
    assert_eq!(
        s.matches("kui: rewrote .kui/types for kui").count(),
        1,
        "{s}"
    );
    assert!(s.contains("(written by kui 0.0.1)"), "{s}");
    assert!(dir.join(".kui/types/kui.lua").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join(".kui/version"))
            .unwrap()
            .trim(),
        VERSION
    );
    assert!(
        !dir.join(".kui/docs").exists() && !dir.join("AGENTS.md").exists(),
        "not opted into"
    );
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(!out(&o).contains("rewrote"), "once: {}", out(&o));

    // Opted into docs, as a fresh clone is: no .kui/ yet.
    let dir = app(
        "refresh-docs",
        &[
            ("main.lua", "kui.exit(0)\n"),
            ("kui.config.lua", "return { tooling = { docs = true } }\n"),
        ],
    );
    let o = kui(&dir, &["check"], 20);
    assert!(
        out(&o).contains("rewrote .kui/types and .kui/docs"),
        "{}",
        out(&o)
    );
    assert!(dir.join(".kui/docs/howto.md").exists() && dir.join(".kui/types/kui.d.tl").exists());
    assert!(!dir.join("AGENTS.md").exists());
    std::fs::write(dir.join(".kui/version"), "0.0.1\n").unwrap();
    std::fs::remove_file(dir.join(".kui/docs/howto.md")).unwrap();
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(
        out(&o).contains("rewrote .kui/types and .kui/docs"),
        "{}",
        out(&o)
    );
    assert!(dir.join(".kui/docs/howto.md").exists());

    // Nothing opted into and no .kui/: nothing written.
    let dir = app("refresh-none", &[("main.lua", "kui.exit(0)\n")]);
    let o = kui(&dir, &["run", "--headless"], 20);
    assert!(
        o.status.success() && !out(&o).contains("rewrote"),
        "{}",
        out(&o)
    );
    assert!(!dir.join(".kui").exists());
    let o = kui(&dir, &["check"], 20);
    assert!(
        o.status.success() && !dir.join(".kui").exists(),
        "{}",
        out(&o)
    );
}

/// A timer whose callback dispatches rings the loop once (backlog C141):
/// the dispatch is delivered by the drain the timer's own wake runs, and
/// asks for no second frame with nothing new in it.
#[test]
fn a_timer_that_dispatches_draws_one_frame_a_tick() {
    let dir = app(
        "timer-frames",
        &[(
            "main.lua",
            r#"
            function init() return { ticks = 0, views = 0 } end
            function update(msg)
              if msg.kind == "tick" then model.ticks = model.ticks + 1 end
              if model.ticks == 20 then
                print("frames", model.views)
                kui.exit(0)
              end
            end
            function view(env)
              model.views = model.views + 1
              return column { text("tick " .. model.ticks) }
            end
            ticker = kui.timer.every(25, function() kui.dispatch({ kind = "tick" }) end)
            "#,
        )],
    );
    let o = kui(&dir, &["run", "--headless", "."], 20);
    let s = out(&o);
    let frames: u32 = s
        .lines()
        .find_map(|l| l.strip_prefix("frames\t"))
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(|| panic!("no frame count in:\n{s}"));
    // Twenty ticks, the first frame, and slack for a tick landing while
    // a frame is owed; two a tick was forty.
    assert!(frames <= 26, "{frames} frames for 20 ticks:\n{s}");
}

// Async HTTP fixtures start on a timer so request deadlines begin only
// after the host has initialized. Starting them while loading the script
// races system-font discovery on a cold Windows runner.
#[test]
fn http_pins_type_check_and_report_invalid_options_without_disabling_http() {
    let dir = app(
        "http-pins",
        &[(
            "main.tl",
            r#"
local opts: kui.RequestOpts = {
  pins = { "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" },
}
local defaults: kui.HttpClientOpts = { timeout = 1000, headers = { accept = "application/json" } }
kui.http.configure(defaults)
local configured = kui.http.try_configure { ca_file = "certs/missing.pem" }
assert(configured)
kui.http.configure()
local client: kui.HttpClient = kui.http.client(defaults)
client:configure { timeout = 1000 }
local observed = client:compose(function(next: kui.HttpDispatch): kui.HttpDispatch
  return function(request: kui.RequestOpts): boolean, kui.Response | string, string
    request.headers["x-client"] = "typed"
    return next(request)
  end
end)
kui.timer.after(0, function()
  local server = kui.http.serve { port = 0 }
  server:get("/", function(_req: kui.Request): any
    return { body = "ordinary HTTP" }
  end)
  local url = "http://127.0.0.1:" .. server.port .. "/"
  opts.url = url
  local ok, _, code = kui.http.try_request(opts)
  assert(not ok and code == "invalid")
  local accepted, _, invalid = kui.http.try_get("https://example.test", { pins = {} })
  assert(not accepted and invalid == "invalid")
  local file_opts: kui.RequestOpts = { url = "https://example.test", pin_file = "certs/missing.pem" }
  local read_ok, _, missing = kui.http.try_request(file_opts)
  assert(not read_ok and missing == "not_found")
  kui.fs.write("certs/invalid.pem", "not a certificate")
  file_opts.pin_file = "certs/invalid.pem"
  local valid, _, malformed = kui.http.try_request(file_opts)
  assert(not valid and malformed == "invalid")
  local ca_opts: kui.RequestOpts = { url = "https://example.test", ca_file = "certs/missing.pem" }
  local trusted, _, missing_ca = kui.http.try_request(ca_opts)
  assert(not trusted and missing_ca == "not_found")
  local response = kui.http.get(url)
  assert(response.status == 200 and response.body == "ordinary HTTP")
  client:configure { base_url = url, timeout = 1000 }
  local progressed = false
  assert(observed:get("", { on_progress = function(p: kui.HttpProgress)
    assert(p.direction == "download" and p.loaded >= 0)
    if p.done then progressed = true end
  end }).body == "ordinary HTTP")
  assert(progressed)
  assert(client:request { url = url }.status == 200)
  client:close()
  client:destroy()
  local made = kui.http.try_client()
  assert(made)
  print("http pins OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let checked = kui(&dir, &["check"], 60);
    assert!(checked.status.success(), "{}", out(&checked));
    let output = kui(
        &std::env::temp_dir(),
        &["run", "--headless", dir.to_str().unwrap()],
        20,
    );
    let text = out(&output);
    assert!(
        output.status.success() && text.contains("http pins OK"),
        "{text}"
    );
}

struct TlsTestServer {
    ca: String,
    cert: String,
    config: std::sync::Arc<rustls::ServerConfig>,
}

struct TlsTestServerTask {
    stop: std::sync::mpsc::Sender<()>,
    thread: std::thread::JoinHandle<usize>,
}

impl TlsTestServerTask {
    fn join(self) -> std::thread::Result<usize> {
        // The client has finished. Failed TLS handshakes need not open the
        // same number of TCP connections on every platform; count only the
        // HTTP requests that actually crossed the TLS boundary.
        drop(self.stop);
        self.thread.join()
    }
}

impl TlsTestServer {
    fn new() -> Self {
        use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca_key = KeyPair::generate().unwrap();
        let ca = params.self_signed(&ca_key).unwrap().pem();
        let issuer = Issuer::new(params, ca_key);
        let key = KeyPair::generate().unwrap();
        let cert = CertificateParams::new(vec!["127.0.0.1".into()])
            .unwrap()
            .signed_by(&key, &issuer)
            .unwrap();
        let config = rustls::ServerConfig::builder_with_provider(std::sync::Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
        )
        .unwrap();
        Self {
            ca,
            cert: cert.pem(),
            config: config.into(),
        }
    }

    fn serve(&self, body: &str) -> (String, TlsTestServerTask) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        // Match the listener's address: localhost may try ::1 first, and
        // Windows can spend a second refusing it for every TLS request.
        let url = format!("https://{}", listener.local_addr().unwrap());
        let tls = self.config.clone();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (stop, stopped) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut requests = 0;
            loop {
                let socket = loop {
                    if stopped.try_recv() != Err(std::sync::mpsc::TryRecvError::Empty) {
                        return requests;
                    }
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        other => panic!("TLS server did not receive its connections: {other:?}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut stream = rustls::StreamOwned::new(
                    rustls::ServerConnection::new(tls.clone()).unwrap(),
                    socket,
                );
                let mut data = Vec::new();
                let mut buf = [0; 1024];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    data.extend_from_slice(&buf[..n]);
                    if data.windows(4).any(|w| w == b"\r\n\r\n") {
                        requests += 1;
                        let _ = stream.write_all(response.as_bytes());
                        break;
                    }
                }
            }
        });
        (url, TlsTestServerTask { stop, thread })
    }
}

#[test]
fn http_extra_ca_bundle_extends_trust_and_preserves_pins() {
    let first = TlsTestServer::new();
    let second = TlsTestServer::new();
    let (a, server_a) = first.serve("trusted");
    let (b, server_b) = second.serve("trusted");
    let source = format!(
        r#"
kui.timer.after(0, function()
  assert(kui.http.get("{a}").body == "trusted")
  -- Trust is cached across requests and Lua states; changes require a restart.
  kui.fs.write("trust/bundle.pem", "no longer a certificate")
  assert(kui.http.get("{b}").body == "trusted")
  -- A per-request bundle keeps the environment-provided roots too.
  assert(kui.http.get("{a}", {{ ca_file = "trust/second.pem" }}).status == 200)
  local ok, _, code = kui.http.try_get("{a}", {{ ca_file = "trust/second.pem", pins = {{ "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }} }})
  assert(not ok and code == "tls")
  assert(kui.http.get("{a}", {{ pin_file = "leaf.pem" }}).status == 200)
  print("extra CAs OK")
  kui.exit(0)
end)
"#
    );
    let bundle = format!("{}{}", first.ca, second.ca);
    let dir = app(
        "extra-ca-env",
        &[
            ("main.lua", &source),
            ("trust/bundle.pem", &bundle),
            ("trust/second.pem", &second.ca),
            ("leaf.pem", &first.cert),
        ],
    );
    let relative = format!(
        "{}/trust/bundle.pem",
        dir.file_name().unwrap().to_str().unwrap()
    );
    let output = kui_env(
        dir.parent().unwrap(),
        &["run", "--headless", dir.to_str().unwrap()],
        &[
            ("KUI_EXTRA_CA_CERTS", &relative),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("extra CAs OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server_a.join().unwrap(), 3);
    assert_eq!(server_b.join().unwrap(), 1);

    // The runner's release downloads use the same trust configuration.
    std::fs::write(dir.join("trust/bundle.pem"), bundle).unwrap();
    let (mirror, server) = first.serve("0.0.0\n");
    let output = kui_env(
        &dir,
        &[
            "runners", "fetch", "latest", "--to", "mirror", "--mirror", &mirror,
        ],
        &[
            ("KUI_EXTRA_CA_CERTS", "trust/bundle.pem"),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        !output.status.success() && out(&output).contains("SHA256SUMS lists no"),
        "{}",
        out(&output)
    );
    assert_eq!(server.join().unwrap(), 2);
}

#[test]
fn http_ca_file_trust_is_scoped_to_the_request() {
    let identity = TlsTestServer::new();
    let (url, server) = identity.serve("trusted");
    let source = format!(
        r#"
kui.timer.after(0, function()
  assert(kui.http.get("{url}", {{ ca_file = "ca.pem" }}).status == 200)
  local ok = kui.http.try_get("{url}")
  assert(not ok, "request trust leaked")
  local matched, _, code = kui.http.try_get("{url}", {{ ca_file = "ca.pem", pins = {{ "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }} }})
  assert(not matched and code == "tls")
  local read, _, missing = kui.http.try_get("{url}", {{ ca_file = "missing.pem" }})
  assert(not read and missing == "not_found")
  local valid, _, invalid = kui.http.try_get("{url}", {{ ca_file = "bad.pem" }})
  assert(not valid and invalid == "invalid")
  print("request CAs OK")
  kui.exit(0)
end)
"#
    );
    let dir = app(
        "request-ca-file",
        &[
            ("main.lua", &source),
            ("ca.pem", &identity.ca),
            ("bad.pem", "invalid"),
        ],
    );
    let output = kui_env(
        &std::env::temp_dir(),
        &["run", "--headless", dir.to_str().unwrap()],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("request CAs OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server.join().unwrap(), 1);
}

#[test]
fn http_invalid_extra_ca_bundles_report_tls_errors() {
    let identity = TlsTestServer::new();
    let dir = app(
        "invalid-extra-ca",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  for i = 1, 2 do
    local ok, err, code = kui.http.try_get("https://127.0.0.1:9/", { timeout = 100 })
    assert(not ok and code == "tls" and err:find("KUI_EXTRA_CA_CERTS"), tostring(err))
  end
  kui.exit(0)
end)
"#,
        )],
    );
    for (name, data) in [
        ("empty.pem", String::new()),
        (
            "bad.pem",
            "-----BEGIN CERTIFICATE-----\nnot-base64\n-----END CERTIFICATE-----\n".into(),
        ),
        (
            "mixed.pem",
            format!(
                "{}-----BEGIN CERTIFICATE-----\nAA==\n-----END CERTIFICATE-----\n",
                identity.ca
            ),
        ),
    ] {
        std::fs::write(dir.join(name), data).unwrap();
    }
    for file in ["missing.pem", "empty.pem", "bad.pem", "mixed.pem"] {
        let output = kui_env(
            &dir,
            &["run", "--headless"],
            &[("KUI_EXTRA_CA_CERTS", file)],
            &dir.join("cache"),
            20,
        );
        assert!(output.status.success(), "{file}: {}", out(&output));
    }
}

#[test]
fn http_configure_merges_headers_replaces_defaults_and_resets() {
    let dir = app(
        "http-configure",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  local server = kui.http.serve { port = 0 }
  local function echo(req) return { value = req.headers["x-value"], kept = req.headers["x-keep"] } end
  server:get("/", echo)
  server:get("/change", function(req)
    kui.http.configure { headers = { ["x-value"] = "new defaults" } }
    return echo(req)
  end)
  server:post("/", function(req) return { content_type = req.headers["content-type"], value = req.json.value } end)
  local base = "http://127.0.0.1:" .. server.port
  local config = { timeout = 1000, headers = { ["X-Value"] = "default", ["x-keep"] = "retained" } }
  kui.http.configure(config)
  config.headers["X-Value"] = "mutated"
  assert(kui.http.get(base).json.value == "default")
  local response = kui.http.get(base, { headers = { ["x-value"] = "override" } })
  assert(response.json.value == "override" and response.json.kept == "retained")
  local before = kui.http.get(base .. "/change")
  assert(before.json.value == "default" and before.json.kept == "retained")
  local after = kui.http.get(base)
  assert(after.json.value == "new defaults" and after.json.kept == nil)
  for _, invalid in ipairs({ { timeout = -1 }, { timeout = math.huge }, { timeout = 0/0 }, { url = base }, { pins = {} }, { headers = { ["bad header"] = "invalid" } } }) do
    local ok, _, code = kui.http.try_configure(invalid)
    assert(not ok and code == "invalid")
    assert(kui.http.get(base).json.value == "new defaults")
  end
  local post = kui.http.post(base, { json = { value = 7 } })
  assert(post.json.content_type == "application/json" and post.json.value == 7)
  kui.http.configure()
  assert(kui.http.get(base).json.value == nil)
  kui.http.configure { headers = { ["x-value"] = "reset me" } }
  kui.http.configure {}
  assert(kui.http.get(base).json.value == nil)
  print("http configure OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("http configure OK"),
        "{}",
        out(&output)
    );
}

#[test]
fn http_configure_shares_tls_defaults_with_workers_and_allows_request_overrides() {
    let first = TlsTestServer::new();
    let second = TlsTestServer::new();
    let (a, server_a) = first.serve("trusted");
    let (b, server_b) = second.serve("trusted");
    let source = format!(
        r#"
function update(message)
  if message.kind == "http done" then
    assert(message.body == "trusted")
    kui.spawn(function()
      kui.http.configure()
      assert(kui.http.get("{a}", {{ ca_file = "ca-a.pem" }}).body == "trusted")
      print("shared TLS defaults OK")
      kui.exit(0)
    end)
  end
end
kui.timer.after(0, function()
  kui.http.configure {{ ca_file = "ca-a.pem", pin_file = "leaf-a.pem" }}
  assert(kui.http.get("{a}").body == "trusted")
  local valid, _, invalid = kui.http.try_configure {{ pins = {{}} }}
  assert(not valid and invalid == "invalid")
  assert(kui.http.get("{a}").body == "trusted")
  local ok, _, code = kui.http.try_get("{a}", {{ pins = {{ "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }} }})
  assert(not ok and code == "tls")
  assert(kui.http.get("{b}", {{ ca_file = "ca-b.pem", pin_file = "leaf-b.pem" }}).body == "trusted")
  kui.worker("jobs/http.lua")
end)
"#
    );
    let worker = format!(
        r#"local response = kui.http.get("{a}")
kui.dispatch {{ kind = "http done", body = response.body }}
"#
    );
    let dir = app(
        "http-configure-tls",
        &[
            ("main.lua", &source),
            ("jobs/http.lua", &worker),
            ("ca-a.pem", &first.ca),
            ("ca-b.pem", &second.ca),
            ("leaf-a.pem", &first.cert),
            ("leaf-b.pem", &second.cert),
        ],
    );
    let output = kui_env(
        &std::env::temp_dir(),
        &["run", "--headless", dir.to_str().unwrap()],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("shared TLS defaults OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server_a.join().unwrap(), 4);
    assert_eq!(server_b.join().unwrap(), 1);
}

#[test]
fn http_clients_isolate_tls_configuration_and_support_request_overrides() {
    let first = TlsTestServer::new();
    let second = TlsTestServer::new();
    let (a, server_a) = first.serve("trusted");
    let (b, server_b) = second.serve("trusted");
    let source = format!(
        r#"
kui.timer.after(0, function()
  kui.http.configure {{ ca_file = "missing.pem", pins = {{ "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }} }}
  local a = kui.http.client {{ ca_file = "ca-a.pem", pin_file = "leaf-a.pem" }}
  local b = kui.http.client {{ ca_file = "ca-b.pem", pin_file = "leaf-b.pem" }}
  assert(a:get("{a}").body == "trusted")
  assert(b:get("{b}").body == "trusted")
  local failures = 0
  a = a:compose(function(next)
    return function(request)
      local ok, value, code = next(request)
      if not ok then assert(code == "tls"); failures = failures + 1 end
      return ok, value, code
    end
  end)
  local ok, _, code = a:try_get("{b}")
  assert(not ok and code == "tls" and failures == 1)
  assert(a:get("{b}", {{ ca_file = "ca-b.pem", pin_file = "leaf-b.pem" }}).status == 200)
  a:configure {{ ca_file = "ca-a.pem", pins = {{ "sha256/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" }} }}
  local matched, _, mismatch = a:try_get("{a}")
  assert(not matched and mismatch == "tls")
  assert(b:get("{b}").status == 200)
  a:configure {{ ca_file = "ca-a.pem", pin_file = "leaf-a.pem" }}
  assert(a:get("{a}").status == 200)
  local ordinary = kui.http.client()
  assert(not ordinary:try_get("{a}"))
  local created, _, invalid = kui.http.try_client {{ timeout = 0 }}
  assert(not created and invalid == "invalid")
  print("isolated clients OK")
  kui.exit(0)
end)
"#
    );
    let dir = app(
        "http-clients-tls",
        &[
            ("main.lua", &source),
            ("ca-a.pem", &first.ca),
            ("ca-b.pem", &second.ca),
            ("leaf-a.pem", &first.cert),
            ("leaf-b.pem", &second.cert),
        ],
    );
    let output = kui_env(
        &std::env::temp_dir(),
        &["run", "--headless", dir.to_str().unwrap()],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("isolated clients OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server_a.join().unwrap(), 2);
    assert_eq!(server_b.join().unwrap(), 3);
}

#[test]
fn http_compose_middleware_wraps_dispatch_and_keeps_views_independent() {
    let dir = app(
        "http-compose",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  local server = kui.http.serve { port = 0 }
  server:get("/", function(req) return { value = req.headers["x-value"] } end)
  server:post("/", function(req) return { value = req.json.value } end)
  local base = "http://127.0.0.1:" .. server.port .. "/"
  local api = kui.http.client { headers = { ["x-value"] = "original" } }
  assert(api.interceptors == nil)
  local order = {}
  local function layer(name)
    return function(next)
      return function(request)
        order[#order+1] = name .. " before"
        kui.sleep(1)
        local ok, value, code = next(request)
        order[#order+1] = name .. " after"
        return ok, value, code
      end
    end
  end
  local wrapped = api:compose(layer("inner"), layer("outer"))
  assert(wrapped:get(base).json.value == "original")
  assert(table.concat(order, ",") == "outer before,inner before,inner after,outer after")
  order = {}
  assert(api:get(base).status == 200 and #order == 0)
  local transformed = wrapped:compose(function(next)
    return function(request)
      request.headers["x-value"] = "transformed"
      if request.json then request.json.value = request.json.value + 1 end
      local ok, response, code = next(request)
      if ok then response.transformed = true end
      return ok, response, code
    end
  end)
  assert(transformed:post(base, { json = { value = 4 } }).json.value == 5)
  assert(transformed:get(base).transformed)
  assert(api:get(base).json.value == "original")
  local cached = api:compose { function(_next)
    return function(request)
      assert(request.url == base .. "not-on-server")
      return true, { status = 200, ok = true, headers = {}, body = "cached" }
    end
  end }
  assert(cached:get(base .. "not-on-server").body == "cached")
  local throwing = api:compose(function(_next)
    return function() error("middleware failed") end
  end)
  local ok, err, code = throwing:try_get(base)
  assert(not ok and err:find("middleware failed") and code == "failed")
  local recovered = throwing:compose(function(next)
    return function(request)
      local ok, value, code = next(request)
      if not ok then return true, { status = 299, body = "recovered" } end
      return ok, value, code
    end
  end)
  assert(recovered:get(base).body == "recovered")
  local retries = 0
  local retrying = api:compose(function(next)
    return function(request)
      for attempt = 1, 2 do
        retries = retries + 1
        local ok, response, code = next(request)
        if not ok or attempt == 2 then return ok, response, code end
      end
    end
  end)
  assert(retrying:get(base).status == 200 and retries == 2)
  local made, _, invalid = api:try_compose(function() return false end)
  assert(not made and invalid == "invalid")
  local sparse, _, sparse_code = api:try_compose { [2] = layer("sparse") }
  assert(not sparse and sparse_code == "invalid")
  local malformed = api:compose(function() return function() return "bad" end end)
  local valid, _, invalid_result = malformed:try_get(base)
  assert(not valid and invalid_result == "invalid")
  api:configure { headers = { ["x-value"] = "configured" } }
  assert(wrapped:get(base).json.value == "configured")
  assert(wrapped:get(base .. "missing").status == 404)
  api:close()
  local open, _, closed = wrapped:try_get(base)
  assert(not open and closed == "closed")
  print("compose middleware OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("compose middleware OK"),
        "{}",
        out(&output)
    );
}

trait HttpTestStream: std::io::Read + std::io::Write {}
impl<T: std::io::Read + std::io::Write> HttpTestStream for T {}

/// Keep connections open and count requests on each accepted socket.
fn persistent_http_server(
    tls: Option<std::sync::Arc<rustls::ServerConfig>>,
    connections: usize,
) -> (String, std::thread::JoinHandle<Vec<usize>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let scheme = if tls.is_some() { "https" } else { "http" };
    let url = format!(
        "{scheme}://127.0.0.1:{}",
        listener.local_addr().unwrap().port()
    );
    let thread = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut handlers = Vec::new();
        for _ in 0..connections {
            let socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    other => panic!("missing pooled connection: {other:?}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let tls = tls.clone();
            handlers.push(std::thread::spawn(move || {
                let mut stream: Box<dyn HttpTestStream> = match tls {
                    Some(tls) => Box::new(rustls::StreamOwned::new(
                        rustls::ServerConnection::new(tls).unwrap(),
                        socket,
                    )),
                    None => Box::new(socket),
                };
                let mut requests = 0;
                loop {
                    let mut header = Vec::new();
                    let mut byte = [0];
                    while !header.ends_with(b"\r\n\r\n") {
                        if stream.read_exact(&mut byte).is_err() {
                            return requests;
                        }
                        header.push(byte[0]);
                    }
                    requests += 1;
                    if stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                        .and_then(|()| stream.flush())
                        .is_err()
                    {
                        return requests;
                    }
                }
            }));
        }
        handlers.into_iter().map(|h| h.join().unwrap()).collect()
    });
    (url, thread)
}

#[test]
fn http_clients_reuse_connections_and_composed_views_share_the_pool() {
    let (url, server) = persistent_http_server(None, 2);
    let source = format!(
        r#"
kui.timer.after(0, function()
  local api = kui.http.client {{ base_url = "{url}" }}
  assert(api:get("/one").body == "ok")
  assert(api:get("two").body == "ok")
  local wrapped = api:compose(function(next) return function(req) return next(req) end end)
  assert(wrapped:get("/three").body == "ok")
  wrapped:close()
  local open, _, code = api:try_get("/closed")
  assert(not open and code == "closed")
  local other = kui.http.client {{ base_url = "{url}" }}
  assert(other:get("/four").body == "ok")
  assert(other:get("/five").body == "ok")
  other:close()
  print("pooled sockets OK")
  kui.exit(0)
end)
"#
    );
    let dir = app("http-pool-reuse", &[("main.lua", &source)]);
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("pooled sockets OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server.join().unwrap(), vec![3, 2]);
}

#[test]
fn http_pool_keys_follow_ca_and_pin_file_contents() {
    let identity = TlsTestServer::new();
    let other = TlsTestServer::new();
    let (url, server) = persistent_http_server(Some(identity.config.clone()), 3);
    let source = format!(
        r#"
kui.timer.after(0, function()
  local ca, leaf = kui.fs.read("ca.pem"), kui.fs.read("leaf.pem")
  local api = kui.http.client {{ base_url = "{url}", ca_file = "ca.pem", pin_file = "leaf.pem" }}
  assert(api:get("/first").body == "ok")
  kui.fs.write("ca.pem", kui.fs.read("other-ca.pem"))
  local trusted, _, trust_code = api:try_get("/wrong-ca")
  assert(not trusted and trust_code == "tls")
  kui.fs.write("ca.pem", ca)
  assert(api:get("/restored-ca").body == "ok")
  kui.fs.write("leaf.pem", kui.fs.read("other-leaf.pem"))
  local pinned, _, pin_code = api:try_get("/wrong-pin")
  assert(not pinned and pin_code == "tls")
  kui.fs.write("leaf.pem", leaf)
  assert(api:get("/restored-pin").body == "ok")
  api:close()
  print("pool TLS isolation OK")
  kui.exit(0)
end)
"#
    );
    let dir = app(
        "http-pool-tls",
        &[
            ("main.lua", &source),
            ("ca.pem", &identity.ca),
            ("leaf.pem", &identity.cert),
            ("other-ca.pem", &other.ca),
            ("other-leaf.pem", &other.cert),
        ],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("pool TLS isolation OK"),
        "{}",
        out(&output)
    );
    assert_eq!(server.join().unwrap(), vec![3, 0, 0]);
}

#[test]
fn http_base_url_prefixes_paths_before_middleware_and_allows_absolute_urls() {
    let dir = app(
        "http-base-url",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  local server = kui.http.serve { port = 0 }
  server:get("/v1/profile", function(req) return { id = req.query.id } end)
  server:get("/v2/profile", function() return { version = 2 } end)
  server:get("/absolute", function() return "absolute" end)
  local origin = "http://127.0.0.1:" .. server.port
  local api = kui.http.client { base_url = origin .. "/v1///" }
  local seen = {}
  local logged = api:compose(function(next)
    return function(req)
      seen[#seen+1] = req.url
      return next(req)
    end
  end)
  assert(logged:get("/profile?id=7").json.id == "7")
  assert(logged:get("profile?id=8").json.id == "8")
  assert(seen[1] == origin .. "/v1/profile?id=7" and seen[2] == origin .. "/v1/profile?id=8")
  assert(logged:get(origin .. "/absolute").body == "absolute")
  assert(logged:request { url = "/profile", base_url = origin .. "/v2" }.json.version == 2)
  local changed = api:compose(function(next)
    return function(req) req.url = "/profile?id=9"; return next(req) end
  end)
  assert(changed:get("/ignored").json.id == "9")
  api:configure { base_url = origin .. "/v2" }
  assert(logged:get("/profile").json.version == 2)
  for _, base in ipairs({ "", "/relative", "ftp://example.test", "https://example.test?q=1", "https://example.test/#fragment", "https://user@example.test", "https:/bad" }) do
    local ok, _, code = api:try_configure { base_url = base }
    assert(not ok and code == "invalid", base)
  end
  local missing, _, missing_code = kui.http.try_get("/profile")
  assert(not missing and missing_code == "invalid")
  local empty, _, empty_code = api:try_request {}
  assert(not empty and empty_code == "invalid")
  local network, _, network_code = api:try_get("//elsewhere.test/profile")
  assert(not network and network_code == "invalid")
  kui.http.configure { base_url = origin .. "/v1" }
  assert(kui.http.get("/profile?id=10").json.id == "10")
  api:close()
  print("base URL OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("base URL OK"),
        "{}",
        out(&output)
    );
}

#[test]
fn http_close_drains_requests_and_destroy_interrupts_them() {
    let dir = app(
        "http-lifecycle",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  local server = kui.http.serve { port = 0 }
  local started, finished, result = false, false, nil
  server:get("/slow", function()
    started = true
    kui.sleep(50)
    finished = true
    return "finished"
  end)
  local release = false
  server:get("/held", function()
    started = true
    while not release do kui.sleep(1) end
    return "finished"
  end)
  local origin = "http://127.0.0.1:" .. server.port
  local api = kui.http.client { base_url = origin, timeout = 2000 }
  kui.spawn(function() result = api:get("/slow").body end)
  while not started do kui.sleep(1) end
  api:close()
  assert(finished)
  while result == nil do kui.sleep(1) end
  assert(result == "finished")
  local open, _, code = api:try_get("/slow")
  assert(not open and code == "closed")
  api:close() -- repeated graceful close is harmless
  local configured, _, closed = api:try_configure {}
  assert(not configured and closed == "closed")
  started, finished, result = false, false, nil
  local stopped = kui.http.client { base_url = origin, timeout = 2000 }
  kui.spawn(function()
    local ok, value, code = stopped:try_get("/held")
    result = { ok = ok, value = value, code = code }
  end)
  while not started do kui.sleep(1) end
  assert(result == nil, "held request completed before destroy: " .. tostring(result and result.code))
  stopped:destroy()
  release = true
  while result == nil do kui.sleep(1) end
  assert(not result.ok and result.code == "closed",
    "destroy result: ok=" .. tostring(result.ok) .. ", code=" .. tostring(result.code) .. ", value=" .. tostring(result.value))
  stopped:close()
  print("client lifecycle OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("client lifecycle OK"),
        "{}",
        out(&output)
    );
}

#[test]
fn http_destroy_rejects_a_close_delimited_body_as_success() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut header = Vec::new();
        let mut byte = [0];
        while !header.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            header.push(byte[0]);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\npartial")
            .unwrap();
        // Only the client can finish this response, by shutting down its
        // socket. EOF is valid framing, but cancellation is not success.
        match socket.read(&mut byte) {
            Ok(0) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionAborted
                        | std::io::ErrorKind::BrokenPipe
                        | std::io::ErrorKind::NotConnected
                ) => {}
            other => panic!("destroy did not close the response socket: {other:?}"),
        }
    });
    let source = format!(
        r#"
kui.timer.after(0, function()
  local api = kui.http.client {{ timeout = 5000 }}
  local reading, completed, result = false, false, nil
  kui.spawn(function()
    local ok, value, code = api:try_get("{url}", {{ on_progress = function(p)
      if p.direction == "download" then reading = true; completed = p.done end
    end }})
    result = {{ ok = ok, value = value, code = code }}
  end)
  while not reading do kui.sleep(1) end
  api:destroy()
  while result == nil do kui.sleep(1) end
  assert(not result.ok and result.code == "closed",
    "destroyed body: ok=" .. tostring(result.ok) .. ", code=" .. tostring(result.code) .. ", value=" .. tostring(result.value))
  assert(not completed, "destroyed download reported completion")
  print("destroyed body rejected")
  kui.exit(0)
end)
"#
    );
    let dir = app("http-destroy-body", &[("main.lua", &source)]);
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    server.join().unwrap();
    assert!(
        output.status.success() && out(&output).contains("destroyed body rejected"),
        "{}",
        out(&output)
    );
}

#[test]
fn http_body_read_errors_and_timeouts_reach_middleware() {
    use std::io::{Read, Write};
    for (name, response, hold) in [
        (
            "truncated",
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nshort",
            0,
        ),
        (
            "chunked",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\nab",
            0,
        ),
        (
            "timeout",
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n",
            1000,
        ),
    ] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://127.0.0.1:{}/",
            listener.local_addr().unwrap().port()
        );
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut header = Vec::new();
            let mut byte = [0];
            while !header.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                header.push(byte[0]);
            }
            socket.write_all(response.as_bytes()).unwrap();
            if hold > 0 {
                std::thread::sleep(Duration::from_millis(hold));
            }
        });
        let source = format!(
            r#"
kui.timer.after(0, function()
  local api = kui.http.client {{ timeout = 300 }}
  local observed = api:compose(function(next)
    return function(req)
      local ok, value, code = next(req)
      assert(not ok and type(value) == "string" and code ~= nil, "body error was swallowed")
      assert(value:find("body:"), value)
      if "{name}" == "timeout" then assert(code == "timeout", code) end
      return true, {{ status = 299, body = "body error observed" }}
    end
  end)
  assert(observed:get("{url}").body == "body error observed")
  api:close()
  print("body failure OK")
  kui.exit(0)
end)
"#
        );
        let dir = app(&format!("http-body-{name}"), &[("main.lua", &source)]);
        let output = kui_env(
            &dir,
            &["run", "--headless"],
            &[
                ("KUI_EXTRA_CA_CERTS", ""),
                ("NO_PROXY", "*"),
                ("no_proxy", "*"),
            ],
            &dir.join("cache"),
            20,
        );
        assert!(
            output.status.success() && out(&output).contains("body failure OK"),
            "{name}: {}",
            out(&output)
        );
        server.join().unwrap();
    }
}

#[test]
fn http_progress_reports_upload_and_download_on_the_request_coroutine() {
    let dir = app(
        "http-progress-task",
        &[(
            "main.lua",
            r#"
kui.timer.after(0, function()
  local owner = coroutine.running()
  local server = kui.http.serve { port = 0 }
  local body = string.rep("x", 512 * 1024)
  server:post("/echo", function(req)
    assert(req.body == body)
    return req.body
  end)
  server:get("/empty", function() return "" end)
  local api = kui.http.client { base_url = "http://127.0.0.1:" .. server.port }
  local counts, last, finished = {}, {}, {}
  local nested = false
  local function progress(p)
    assert(coroutine.running() == owner, "callback ran on a different coroutine")
    assert(p.__http_progress == nil)
    assert(p.loaded >= (last[p.direction] or 0) and p.loaded <= #body)
    if p.total ~= nil then assert(p.total == #body and p.fraction >= 0 and p.fraction <= 1)
    else assert(p.direction == "download" and p.fraction == nil) end
    counts[p.direction] = (counts[p.direction] or 0) + 1
    last[p.direction] = p.loaded
    if p.done then assert(p.loaded == #body and (p.fraction == nil or p.fraction == 1)); finished[p.direction] = true end
    if p.direction == "upload" and p.loaded == 0 then
      kui.spawn(function() kui.sleep(1); nested = true end)
    end
  end
  local wrapped = api:compose(function(next)
    return function(req)
      local callback = req.on_progress
      if callback then req.on_progress = function(p) callback(p) end end
      return next(req)
    end
  end)
  assert(wrapped:post("/echo", { body = body, on_progress = progress }).body == body)
  assert(finished.upload and finished.download and counts.upload >= 2 and counts.download >= 2)
  assert(last.upload == #body and last.download == #body)
  while not nested do kui.sleep(1) end
  local empty_done = false
  assert(api:get("/empty", { on_progress = function(p)
    assert(p.direction == "download" and p.loaded == 0 and p.total == 0)
    if p.done then assert(p.fraction == 1); empty_done = true end
  end }).body == "")
  assert(empty_done)
  local invalid, _, invalid_code = api:try_get("/empty", { on_progress = false })
  assert(not invalid and invalid_code == "invalid")
  local calls = 0
  local ok, err, code = api:try_get("/empty", { on_progress = function()
    calls = calls + 1
    error("progress callback failed")
  end })
  assert(not ok and code == "failed" and err:find("progress callback failed") and calls == 1)
  local waited, wait_err = api:try_get("/empty", { on_progress = function() kui.sleep(1) end })
  assert(not waited and wait_err:find("must not yield"))
  local yielded, yield_err = api:try_get("/empty", { on_progress = function() coroutine.yield() end })
  assert(not yielded and yield_err:find("yield"))
  assert(api:get("/empty").status == 200)
  api:close()
  print("task progress OK")
  kui.exit(0)
end)
"#,
        )],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("task progress OK"),
        "{}",
        out(&output)
    );
}

#[test]
fn http_progress_handles_blocking_calls_chunked_and_compressed_bodies() {
    use std::io::{Read, Write};
    let decoded = vec![b'x'; 256 * 1024];
    for mode in ["known", "chunked", "gzip"] {
        let payload = if mode == "gzip" {
            let mut encoder =
                flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&decoded).unwrap();
            encoder.finish().unwrap()
        } else {
            decoded.clone()
        };
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://127.0.0.1:{}/",
            listener.local_addr().unwrap().port()
        );
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut header = Vec::new();
            let mut byte = [0];
            while !header.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                header.push(byte[0]);
            }
            let framing = if mode == "chunked" {
                "Transfer-Encoding: chunked\r\n".into()
            } else {
                format!(
                    "Content-Length: {}\r\n{}",
                    payload.len(),
                    if mode == "gzip" {
                        "Content-Encoding: gzip\r\n"
                    } else {
                        ""
                    }
                )
            };
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n{framing}Connection: close\r\n\r\n"
            )
            .unwrap();
            for chunk in payload.chunks(64 * 1024) {
                if mode == "chunked" {
                    write!(socket, "{:x}\r\n", chunk.len()).unwrap();
                }
                socket.write_all(chunk).unwrap();
                if mode == "chunked" {
                    socket.write_all(b"\r\n").unwrap();
                }
                if mode != "gzip" {
                    std::thread::sleep(Duration::from_millis(65));
                }
            }
            if mode == "chunked" {
                socket.write_all(b"0\r\n\r\n").unwrap();
            }
        });
        let source = format!(
            r#"
local owner = coroutine.running()
local last, updates, done = 0, 0, false
local api = kui.http.client()
local response = api:get("{url}", {{ on_progress = function(p)
  assert(coroutine.running() == owner)
  assert(p.direction == "download" and p.loaded >= last)
  last, updates, done = p.loaded, updates + 1, p.done
  if "{mode}" == "known" then assert(p.total == 262144 and p.fraction == p.loaded / p.total)
  else assert(p.total == nil and p.fraction == nil) end
end }})
assert(#response.body == 262144 and last == 262144 and done and updates >= 2)
if "{mode}" ~= "gzip" then assert(updates <= 8) end
api:close()
print("blocking progress OK")
kui.exit(0)
"#
        );
        let dir = app(&format!("http-progress-{mode}"), &[("main.lua", &source)]);
        let output = kui_env(
            &dir,
            &["run", "--headless"],
            &[
                ("KUI_EXTRA_CA_CERTS", ""),
                ("NO_PROXY", "*"),
                ("no_proxy", "*"),
            ],
            &dir.join("cache"),
            20,
        );
        assert!(
            output.status.success() && out(&output).contains("blocking progress OK"),
            "{mode}: {}",
            out(&output)
        );
        server.join().unwrap();
    }
}

#[test]
fn http_progress_does_not_finish_a_truncated_download() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut header = Vec::new();
        let mut byte = [0];
        while !header.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            header.push(byte[0]);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nshort")
            .unwrap();
    });
    let source = format!(
        r#"
kui.timer.after(0, function()
  local last, updates = 0, 0
  local ok, _, code = kui.http.try_get("{url}", {{ on_progress = function(p)
    assert(p.direction == "download" and p.total == 10 and not p.done)
    last, updates = p.loaded, updates + 1
  end }})
  assert(not ok and code ~= nil and last == 5 and updates >= 2)
  print("failed progress OK")
  kui.exit(0)
end)
"#
    );
    let dir = app("http-progress-failure", &[("main.lua", &source)]);
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("failed progress OK"),
        "{}",
        out(&output)
    );
    server.join().unwrap();
}

#[test]
fn http_progress_runs_inside_a_workers_blocking_request() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut header = Vec::new();
        let mut byte = [0];
        while !header.ends_with(b"\r\n\r\n") {
            socket.read_exact(&mut byte).unwrap();
            header.push(byte[0]);
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\n\r\nworker")
            .unwrap();
    });
    let worker = format!(
        r#"
local owner = coroutine.running()
local updates, done, loaded = 0, false, 0
local api = kui.http.client()
local response = api:get("{url}", {{ on_progress = function(p)
  assert(coroutine.running() == owner and p.total == 6)
  updates, done, loaded = updates + 1, p.done, p.loaded
end }})
api:close()
kui.dispatch {{ kind = "progress done", body = response.body, updates = updates, done = done, loaded = loaded }}
"#
    );
    let dir = app(
        "http-progress-worker",
        &[
            ("jobs/download.lua", &worker),
            (
                "main.lua",
                r#"
function update(message)
  if message.kind == "progress done" then
    assert(message.body == "worker" and message.updates >= 2 and message.done and message.loaded == 6)
    print("worker progress OK")
    kui.exit(0)
  end
end
kui.worker("jobs/download.lua")
"#,
            ),
        ],
    );
    let output = kui_env(
        &dir,
        &["run", "--headless"],
        &[
            ("KUI_EXTRA_CA_CERTS", ""),
            ("NO_PROXY", "*"),
            ("no_proxy", "*"),
        ],
        &dir.join("cache"),
        20,
    );
    assert!(
        output.status.success() && out(&output).contains("worker progress OK"),
        "{}",
        out(&output)
    );
    server.join().unwrap();
}

#[test]
fn runner_reports_errors_in_worker_exit_handlers() {
    let dir = app(
        "exit-handler",
        &[
            ("job.lua", "return"),
            (
                "main.lua",
                r#"
kui.worker("job.lua",function() error("bad-worker-handler") end)
kui.timer.after(1500,function() kui.exit(0) end)
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    assert_eq!(result.status.code(), Some(1), "{}", out(&result));
    assert!(out(&result).contains("bad-worker-handler"));
}

#[test]
fn runner_capture_reports_writer_failures_and_invalid_clocks() {
    let dir = app(
        "capture-failure",
        &[
            ("main.lua", "function view() return text('shot') end"),
            ("blocker", "file"),
        ],
    );
    for args in [
        &["run", "--shot", "blocker/image.png", "--after", "0"][..],
        &[
            "run",
            "--shot",
            "blocker/clip.gif",
            "--after",
            "0",
            "--record",
            "50",
        ],
        &["run", "--shot", "invalid.abc", "--after", "0"],
        &["run", "--shot", "invalid.png", "--after", "NaN"],
        &["run", "--shot", "invalid.png", "--after", "1e300"],
        &["run", "--export", "slides", "--shot", "invalid.png"],
        &[
            "run",
            "--shot",
            "invalid.png",
            "--capture-time",
            "10",
            "--after",
            "1",
        ],
        &["run", "--headless", "--record", "100"],
        &["run", "--shot", "x.gif", "--record", "inf"],
    ] {
        let result = kui(&dir, args, 10);
        assert!(
            matches!(result.status.code(), Some(1 | 2)) && !out(&result).contains("kui: wrote"),
            "{args:?} {}",
            out(&result)
        );
    }
}

#[test]
fn runner_transactions_isolate_other_tasks_and_recover_after_failed_commit() {
    let dir = app(
        "transaction-owner",
        &[(
            "main.lua",
            r#"
local db=kui.sqlite.open()
db:exec("PRAGMA foreign_keys=ON; CREATE TABLE parent(id PRIMARY KEY); CREATE TABLE child(pid REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED)")
local ok,_,code=db:try_transaction(function(tx) tx:exec("INSERT INTO child VALUES(42)") end)
assert(not ok and code=="constraint")
assert(db:first("SELECT COUNT(*) AS n FROM child").n==0)
kui.spawn(function()
  local blocked
  local done=db:try_transaction(function(tx)
    kui.spawn(function()
      local wrote,_,reason=db:try_exec("INSERT INTO parent VALUES(7)")
      blocked=not wrote and reason=="busy"
    end)
    tx:exec("INSERT INTO parent VALUES(8)")
    error("cancel")
  end)
  assert(not done and blocked)
  db:transaction(function(tx) tx:exec("INSERT INTO parent VALUES(9)") end)
  assert(db:first("SELECT SUM(id) AS n FROM parent").n==9)
  print("isolated")
  kui.exit()
end)
"#,
        )],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    assert!(
        result.status.success() && out(&result).contains("isolated"),
        "{}",
        out(&result)
    );
}

#[test]
fn runner_queued_messages_hold_nested_channels_through_delivery() {
    let dir = app(
        "retained-channel",
        &[
            (
                "job.lua",
                r#"
kui.sleep(80)
function on_message(m)
  assert(m.nested[1].rows:get(0,'x')==7)
  kui.dispatch({kind="rows",rows=channel{x={42}}})
  kui.exit()
end"#,
            ),
            (
                "main.lua",
                r#"
function update(m)
  if m.kind=="rows" then assert(m.rows:get(0,'x')==42);print("rows delivered");kui.exit() end
end
local w=kui.worker('job.lua')
w:dispatch({nested={{rows=channel{x={7}}}}})
collectgarbage("collect")
kui.sleep(300)
kui.timer.after(1500,function() kui.exit(9) end)
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    assert!(
        result.status.success() && out(&result).contains("rows delivered"),
        "{}",
        out(&result)
    );
}

#[cfg(unix)]
#[test]
fn runner_process_drains_output_while_feeding_large_input() {
    let dir = app(
        "duplex",
        &[(
            "main.lua",
            r#"
local data=string.rep("abcdef",200000)
local result=kui.process.run("/bin/cat",{},{stdin=data})
assert(result.ok and result.stdout==data)
print("echoed")
kui.exit()
"#,
        )],
    );
    let result = kui(&dir, &["run", "--headless"], 8);
    assert!(
        result.status.success() && out(&result).contains("echoed"),
        "{}",
        out(&result)
    );
}

#[test]
fn runner_releases_finished_workers_and_cancelled_timer_callbacks() {
    let dir = app(
        "runner-lifetimes",
        &[
            ("job.lua", "kui.sleep(5)"),
            (
                "main.lua",
                r#"
local weak=setmetatable({},{__mode="v"})
local function schedule()
  local captured={}
  weak.timer=captured
  local t=kui.timer.after(60000,function() error(tostring(captured)) end)
  t:cancel();t:cancel()
end
schedule()
assert(kui.pending()==0)
weak.worker=kui.worker("job.lua",function(m)
  if m.kind=="worker_exit" then
    kui.timer.after(10,function()
      collectgarbage("collect");collectgarbage("collect")
      assert(not weak.timer and not weak.worker)
      print("released")
      kui.exit()
    end)
  end
end)
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    assert!(
        result.status.success() && out(&result).contains("released"),
        "{}",
        out(&result)
    );
}

#[test]
fn runner_early_exit_and_watch_close_the_run_once() {
    for (name, when, watch) in [
        ("early", "kui.exit(7)", false),
        (
            "watch-clean",
            "kui.timer.after(250,function() kui.exit(7) end)",
            true,
        ),
    ] {
        let script = format!(
            r#"
local temp=kui.fs.temp_dir()
kui.fs.write("temp-path",temp)
function view() return text('run') end
function on_exit() kui.fs.append('saved','x') end
{when}"#
        );
        let dir = app(name, &[("main.lua", &script)]);
        let mut args = vec!["run", "--headless"];
        if watch {
            args.push("--watch");
        }
        let result = kui(&dir, &args, 10);
        assert_eq!(result.status.code(), Some(7), "{}", out(&result));
        assert_eq!(std::fs::read_to_string(dir.join("saved")).unwrap(), "x");
        let temp = std::fs::read_to_string(dir.join("temp-path")).unwrap();
        assert!(!Path::new(&temp).exists(), "{temp}");
    }
}

#[test]
fn runner_failed_reload_keeps_live_model_modules_and_work() {
    let dir = app(
        "rollback-watch",
        &[
            ("dep.lua", "return {value=42}"),
            ("rejected.lua", "kui.fs.write('leaked','started')"),
            (
                "listener.lua",
                "function on_message() kui.fs.write('leaked','message') end",
            ),
            (
                "main.lua",
                r#"
local old=require("dep")
local original={__index={count=42}}
model=setmetatable({data={n=7}, worker=kui.worker("listener.lua")},original)
model.self=model
function view() return text("old") end
function update(msg)
  assert(msg=="check" and model.self==model and model.data.n==7 and require("dep")==old)
  assert(getmetatable(model)==original and model.count==42)
  print("original")
  kui.fs.write("main.lua",[[assert(model.data.n==7)
    kui.timer.after(80,function() print("recovered") kui.exit() end)]])
end
kui.timer.after(350,function()
  kui.fs.write("dep.lua", "error('broken dependency')")
  kui.fs.write("main.lua",[[model.data.n=99
    getmetatable(model).__index.count=0
    setmetatable(model,{__metatable="locked"})
    model.worker:dispatch("rejected")
    function update() kui.exit(9) end
    kui.timer.after(1,function() kui.exit(8) end)
    kui.dispatch("leaked")
    kui.worker("rejected.lua")
    kui.sleep(70)
    require("dep")]])
end)
kui.timer.after(1200,function() kui.dispatch("check") end)
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless", "--watch"], 12);
    let s = out(&result);
    assert!(
        !dir.join("leaked").exists(),
        "work ran during a failed reload"
    );
    assert!(
        result.status.success()
            && s.contains("broken dependency")
            && s.contains("original")
            && s.contains("recovered"),
        "{s}"
    );
}

#[test]
fn runner_custom_packed_entry_and_relative_svg_match_source() {
    let dir = app(
        "packed-custom",
        &[
            (
                "custom.lua",
                r#"function view() return column{svg{src="logo.svg",width=64,height=64}} end"#,
            ),
            (
                "kui.config.lua",
                r#"return {name="Probe",id="dev.kui.test.probe", version="1.0.0"}"#,
            ),
            (
                "logo.svg",
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#ff0000"/></svg>"##,
            ),
        ],
    );
    let pack = kui(
        &dir,
        &["pack", "custom.lua", "--format", "kui", "--out", "dist"],
        20,
    );
    assert!(pack.status.success(), "{}", out(&pack));
    let packed = std::fs::read_dir(dir.join("dist"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "kui"))
        .unwrap();
    let other = app("svg-parent", &[("placeholder", "")]);
    for path in [packed, dir.join("custom.lua")] {
        let result = kui(
            &other,
            &[
                "run",
                path.to_str().unwrap(),
                "--shot",
                "shot.png",
                "--size",
                "128x128",
                "--after",
                "0",
            ],
            15,
        );
        assert!(result.status.success(), "{}", out(&result));
        let bytes = std::fs::read(other.join("shot.png")).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .unwrap();
        let mut img = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut img).unwrap();
        let pixel = 30 * info.line_size + 30 * info.color_type.samples();
        assert_eq!(img[pixel..pixel + 3], [255, 0, 0], "{}", out(&result));
        std::fs::remove_file(other.join("shot.png")).unwrap();
    }
}

#[test]
fn runner_disabled_recording_skips_task_payloads() {
    let dir = app(
        "record-payload",
        &[(
            "main.lua",
            r#"
local original=tostring
local calls=0
tostring=function(v)
  if type(v)=="thread" then calls=calls+1 end
  return original(v)
end
kui.spawn(function()
  kui.sleep(1)
  assert(calls==0,"formatted task identity while recording disabled")
  kui.exit()
end)
"#,
        )],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    assert!(result.status.success(), "{}", out(&result));
}

#[test]
fn runner_watch_recovers_from_failed_initialization() {
    let dir = app(
        "watch-init",
        &[(
            "main.lua",
            r#"
        function view() return text("old") end
        function init()
            kui.exit(9)
            error("init failed")
        end
    "#,
        )],
    );
    let write = dir.clone();
    let fix = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(
            write.join("main.lua"),
            r#"
            local quit=kui.exit
            function init() return 42 end
            function view() return text("ready") end
            kui.timer.after(1,function() assert(model==42); print("fixed init"); quit() end)
        "#,
        )
        .unwrap();
    });
    let result = kui(&dir, &["run", "--headless", "--watch"], 12);
    fix.join().unwrap();
    assert!(
        result.status.success() && out(&result).contains("fixed init"),
        "{}",
        out(&result)
    );
}

#[test]
fn runner_recording_waits_for_written_frames() {
    let dir = app(
        "saved-record",
        &[("main.lua", r#"function view() return text("record") end"#)],
    );
    let result = kui(
        &dir,
        &[
            "run", "--shot", "clip.gif", "--record", "55", "--size", "128x128", "--after", "0",
        ],
        15,
    );
    assert!(result.status.success(), "{}", out(&result));
    let data = std::fs::read(dir.join("clip.gif")).unwrap();
    assert!(data.starts_with(b"GIF") && data.ends_with(b";"));
}

#[test]
fn runner_exiting_early_cannot_claim_an_unwritten_capture() {
    for (name, exit) in [
        ("before-window", "kui.exit()"),
        (
            "before-shot",
            "kui.timer.after(20,function() kui.exit() end)",
        ),
    ] {
        let script = format!("function view() return text('early') end\n{exit}");
        let dir = app(name, &[("main.lua", &script)]);
        let result = kui(
            &dir,
            &["run", "--shot", "missing.png", "--after", "3000"],
            10,
        );
        assert!(
            !result.status.success() && !dir.join("missing.png").exists(),
            "{}",
            out(&result)
        );
    }
}

#[test]
fn solar_shift_reuses_its_images_after_a_watch_reload() {
    let game = include_str!("../../../examples/lua/apps/solar-shift/main.lua");
    let probe = r#"
local draw = view
local reloaded = registrations ~= nil
registrations = registrations or 0
function view(env)
  local proxy = setmetatable({add_image = function(...)
    registrations = registrations + 1
    return env.add_image(...)
  end}, {__index=env})
  local tree = draw(proxy)
  if reloaded then
    print("registrations=" .. registrations)
    kui.exit()
  elseif not scheduled then
    scheduled = true
    kui.timer.after(150, function() kui.fs.append("main.lua", "\n-- save\n") end)
  end
  return tree
end
"#;
    let dir = app(
        "watch-solar-shift",
        &[("main.lua", &format!("{game}\n{probe}"))],
    );
    std::fs::write(
        dir.join("sprites.png"),
        include_bytes!("../../../examples/lua/apps/solar-shift/sprites.png"),
    )
    .unwrap();
    let result = kui(&dir, &["run", "--headless", "--watch"], 15);
    let log = out(&result);
    assert!(
        result.status.success() && log.contains("registrations=2"),
        "{log}"
    );
}

#[test]
fn runner_reload_preserves_live_workers_and_replaces_timer_subscriptions() {
    let dir = app(
        "watch-worker",
        &[
            ("job.lua", r#"function on_message(m) kui.dispatch(m) end"#),
            (
                "main.lua",
                r#"
function view() return text("ready") end
model=model or {worker=kui.worker("job.lua"),loads=0}
model.loads=model.loads+1
if model.loads==1 then
  model.feeds={tick=kui.timer.every(25,function()
    if model.loads>1 then model.ticking=true end
  end)}
  kui.timer.every(25,function()
    if model.loads>1 then kui.exit(8) end
  end)
  kui.timer.after(400,function() kui.fs.append("main.lua","\n-- reload\n") end)
else
  function update(m) if m=="ok" then assert(model.ticking,"retained timer stopped");print("still running"); kui.exit() end end
  kui.timer.after(200,function() model.worker:dispatch("ok") end)
end
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless", "--watch"], 12);
    assert!(
        result.status.success() && out(&result).contains("still running"),
        "{}",
        out(&result)
    );
}

#[test]
fn intentionally_stopping_a_busy_worker_is_quiet() {
    let dir = app(
        "busy-stop",
        &[
            (
                "job.lua",
                "function on_message() kui.dispatch('running'); while true do end end",
            ),
            (
                "main.lua",
                r#"
function view() return text("ready") end
local w=kui.worker("job.lua",function(m,worker)
  if m=="running" then worker:stop();print("stopped");kui.exit() end
end)
w:dispatch("run")
"#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless"], 10);
    let s = out(&result);
    assert!(
        result.status.success() && s.contains("stopped") && !s.contains("worker stopped"),
        "{s}"
    );
}

/// File associations must route documents to the inspector. Even a valid
/// executable archive must stay inert until a separate Run action.
#[test]
fn desktop_previews_a_bundle_instead_of_running_it() {
    let dir = packer("desktop-bundle");
    std::fs::write(dir.join("main.lua"), "kui.exit(42)").unwrap();
    let packed = kui(&dir, &["pack", "--format", "kui", "--out", "dist"], 60);
    assert!(packed.status.success(), "{}", out(&packed));
    let bundle = dir.join("dist/packer-2.0.0.kui");
    let file = "Example App.KUI";
    std::fs::rename(bundle, dir.join(file)).unwrap();
    let mut cmd = Command::new(KUI);
    cmd.current_dir(&dir)
        .env("KUI_CACHE_DIR", dir.join("cache"))
        .args([
            "desktop",
            file,
            "--shot",
            "preview.png",
            "--size",
            "480x420",
        ]);
    let preview = run_kui(cmd, 60);
    assert!(preview.status.success(), "{}", out(&preview));
    assert!(dir.join("preview.png").is_file());
    let run = kui(&dir, &["run", file, "--headless"], 60);
    assert_eq!(run.status.code(), Some(42), "{}", out(&run));
}

#[test]
fn throwing_worker_message_reaches_the_parent_instead_of_parking() {
    let dir = app(
        "throwing-worker-message",
        &[
            (
                "job.lua",
                "function on_message() error('message failed') end",
            ),
            (
                "main.lua",
                r#"
          local worker = kui.worker("job.lua", function(event)
            assert(event.kind=="worker_exit")
            assert(event.error:find("on_message") and event.error:find("message failed"))
            print("error delivered")
            kui.exit(0)
          end)
          worker:dispatch("start")
          kui.timer.after(3000,function() kui.exit(4) end)
        "#,
            ),
        ],
    );
    let result = kui(&dir, &["run", "--headless"], 8);
    assert!(
        result.status.success() && out(&result).contains("error delivered"),
        "{}",
        out(&result)
    );
}

#[test]
fn audio_rejects_invalid_options_before_opening_a_device() {
    let dir = app(
        "audio-options",
        &[(
            "main.lua",
            r#"
        local a = kui.audio
        local function rejects(f, arg, expected)
            local ok, message, code = f(arg)
            assert(not ok and #message > 0 and code == expected, tostring(code))
        end
        rejects(a.try_devices, "both", "invalid")
        rejects(a.try_open_input, {device_id="typo"}, "invalid")
        rejects(a.try_open_input, {channels=0}, "invalid")
        rejects(a.try_open_output, {sample_rate=-1}, "invalid")
        rejects(a.try_open_output, {capacity_frames=math.maxinteger}, "invalid")
        rejects(a.try_set_output, nil, "unavailable") -- no window
        assert(not pcall(a.open_input, {capacity_frames=0}))
        local returned = false
        kui.spawn(function()
            rejects(a.try_open_input, {capacity_frames=0}, "invalid")
            assert(returned, "device setup must yield inside a task")
            print("audio options checked")
            kui.exit(0)
        end)
        returned = true
        function view() return column{} end
    "#,
        )],
    );
    let output = kui(&dir, &["run", "--headless"], 15);
    let text = out(&output);
    assert!(
        output.status.success() && text.contains("audio options checked"),
        "{text}"
    );
}

#[test]
#[ignore = "requires an audio output device, writes silence only"]
fn audio_output_stream_accepts_frames_and_drains() {
    let dir = app(
        "audio-output",
        &[(
            "main.lua",
            r#"
        local a = kui.audio
        local id
        for _, d in ipairs(a.devices("output")) do
            if d.default then id = d.id end
        end
        local s <close> = a.open_output{ device=assert(id), capacity_frames=256 }
        local st = s:status()
        assert(st.device == id and st.format == "f32le" and st.sample_rate > 0)
        assert(s:write(string.rep(string.pack("<f", 0), 512 * st.channels)) == 256)
        local ok, _, code = s:try_write("x")
        assert(not ok and code == "invalid")
        ok, _, code = s:try_read()
        assert(not ok and code == "invalid")
        repeat
            kui.sleep(20)
            st = s:status()
            assert(not st.error, st.error)
        until st.drained and st.frames > 256
        assert(st.free_frames == 256 and st.silent_frames > 0)
        assert(#st.levels == st.channels and st.levels[1].peak == 0)
        s:close()
        s:close()
        ok, _, code = s:try_status()
        assert(not ok and code == "closed")
        local success, err = pcall(function() s:status() end)
        assert(not success and type(err) == "string" and kui.__code_of(err) == "closed")
        assert(not err:find("stack traceback"))
        kui.exit(0)
    "#,
        )],
    );
    let output = kui(&dir, &["run", "--headless"], 15);
    assert!(output.status.success(), "{}", out(&output));
}
