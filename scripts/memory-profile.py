#!/usr/bin/env python3
"""C145/C146/C162. Build and measure an instrumented runner in a fresh directory on macOS."""
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess as sp
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
FONT_TIMING = sys.argv[2:3] == ['--fonts']
if sys.platform != 'darwin' or len(sys.argv) not in ((3, 4) if FONT_TIMING else (2,)):
    sys.exit('Usage on macOS: python3 scripts/memory-profile.py <fresh work directory> [--fonts [baseline binary]]')
WORK = Path(sys.argv[1]).resolve()
SRC = WORK / 'src'
CLI = SRC / 'crates/kui-cli/src/main.rs'
NATIVE = SRC / 'crates/kui-native/src'
CORE = SRC / 'crates/kui-core'
COSMIC = CORE / 'vendor/cosmic-text/src'
GALLERY = SRC / 'addons/kit/app'


def replace(path, old, new):
    text = path.read_text()
    if text.count(old) != 1:
        raise RuntimeError(f'Expected a single instrumentation point in {path}: {old}')
    path.write_text(text.replace(old, new))


def append(path, code):
    with path.open('a') as f:
        f.write('\n' + code)


def instrument():
    replace(CLI, 'static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;',
            'static GLOBAL: Counted = Counted;')
    replace(CLI, '    tune_allocator();',
            '    tune_allocator(); if memory_probe() { return ExitCode::SUCCESS; }')
    append(CLI, Path(__file__).with_name('memory-probe.rs').read_text())
    append(NATIVE / 'system/fonts/source.rs', """
impl Source {
    pub(super) fn snapshot(&self) -> Option<(usize, usize)> {
        let bytes = self.mapping.get()?.as_ref()?;
        Some((self.indices.as_ref().len(), bytes.as_ref().as_ref().len()))
    }
}
""")
    append(NATIVE / 'system/fonts.rs', """
pub fn snapshots() -> (usize, usize, usize) {
    let guard = CATALOG.lock().unwrap();
    guard.iter().flat_map(|scan| scan.sources.iter()).filter_map(|s| s.snapshot())
        .fold((0,0,0), |(files, faces, bytes), (n, len)| (files+1, faces+n, bytes+len))
}
""")
    append(NATIVE / 'system.rs', 'pub use fonts::snapshots;')
    append(COSMIC / 'font/system.rs', """
impl FontSystem {
    pub fn cached(&self) -> usize { self.font_cache.len() }
    pub fn profile(&self) -> (usize, usize, usize) {
        (self.db().faces().count(), self.font_cache.values().flatten().count(),
            self.font_codepoint_support_info_cache.len())
    }
}
""")
    append(CORE / 'src/runtime.rs', """
impl Core {
    pub fn clear_shape_runs(&self) {
        self.session.state().fonts.shape_run_cache = Default::default();
    }
    pub fn profile_fonts(&self) -> (usize, usize, usize) {
        self.session.state().fonts.profile()
    }
}
""")
    replace(COSMIC / 'shape.rs', '// Re-use the previous script buffer if possible.',
            'let before = font_system.cached(); let start = std::time::Instant::now();')
    replace(COSMIC / 'shape.rs', '// Restore the scripts buffer.', """
    let elapsed = start.elapsed().as_nanos();
    let added = font_system.cached() - before;
    let run = &glyphs[glyph_start..];
    let misses = run.iter().filter(|g| g.glyph_id == 0).count();
    static TEXT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if added > 10 || misses > 0 || *TEXT.get_or_init(|| std::env::var_os("PROBE_TEXT").is_some()) {
        eprintln!("RUN {:?} added={} glyphs={} misses={} ns={elapsed}", &line[start_run..end_run],
                  added, run.len(), misses);
    }""")
    # Metal needs an unoccluded window. Avoid taking focus or intercepting clicks.
    windows = NATIVE / 'windows.rs'
    replace(windows, 'window.set_visible(true);', """let ns = macos_chrome::ns_window(&window).unwrap();
        ns.setIgnoresMouseEvents(true);
        ns.setHasShadow(false);
        ns.setAlphaValue(1.0 / 255.0);
        ns.orderFrontRegardless();""")
    replace(windows, '.with_active(config.activates);', '.with_active(false);')
    gui = NATIVE / 'gui.rs'
    replace(gui, 'if pane.activates && !pane.hidden_by_app {', 'if false {')
    replace(gui, 'let build = || EventLoop::<access_bridge::UserEvent>::with_user_event().build();', """
    let build = || {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        EventLoop::<access_bridge::UserEvent>::with_user_event()
            .with_activation_policy(ActivationPolicy::Prohibited)
            .with_activate_ignoring_other_apps(false).build()
    };""")
    replace(gui, 'Some(Ok(report)) => {', """Some(Ok(report)) => {
        eprintln!("DRAW {} {:?} scale={}", frame_number, pane.window.inner_size(), pane.window.scale_factor());""")
    append(GALLERY / 'main.lua', """
live.pace = function() end
local draw, seen, index = view, nil, 1
function view(env)
  local tree = draw(env)
  if model.rows and model.spans then seen = model.page end
  return tree
end
local tour
tour = kui.timer.every(150, function()
  local target = PAGES[index] or PAGES[1]
  if seen ~= target.value then return end
  print("VISIT", index, #PAGES, seen)
  seen = nil
  if index > #PAGES then
    tour:cancel()
    collectgarbage("collect")
    print("READY", #model.rows, #model.spans)
    return
  end
  index = index + 1
  kui.dispatch({ kind = "page", change = { value = (PAGES[index] or PAGES[1]).value } })
end)
""")


def build():
    if any(WORK.iterdir()) or WORK.is_relative_to(ROOT):
        sys.exit('Choose an empty work directory outside the repository.')
    files = sp.check_output(['git', 'ls-files', '--cached', '--others', '--exclude-standard', '-z'], cwd=ROOT)
    SRC.mkdir()
    for raw in files.split(b'\0'):
        if raw:
            path = os.fsdecode(raw)
            (SRC / path).parent.mkdir(exist_ok=True, parents=True)
            shutil.copy2(ROOT / path, SRC / path, follow_symlinks=False)
    instrument()
    sp.run(['cargo', 'build', '--manifest-path', SRC / 'Cargo.toml', '--target-dir', SRC / 'target',
            '--locked', '--release', '-p', 'kui-cli', '--bin', 'kui'], cwd=ROOT, check=True)


def verify_tour(log, headless):
    visits = []
    count = 0
    drawn = False
    for line in log.splitlines():
        if line.startswith('DRAW '):
            if 'width: 2560, height: 1720 } scale=2' not in line:
                raise RuntimeError(f'Expected 1280x860 at scale 2, got {line}')
            drawn = True
        if line.startswith('VISIT\t'):
            if not (headless or drawn):
                raise RuntimeError(f'No rendered frame before {line}')
            _, index, total, name = line.split('\t')
            count = int(total)
            if int(index) != len(visits) + 1:
                raise RuntimeError(f'Unexpected tour order: {line}')
            visits.append(name)
            drawn = False
    if (len(visits) != count + 1 or len(set(visits)) != count or 'playground' not in visits
            or (visits[0], visits[-1]) != ('overview', 'overview')):
        raise RuntimeError(f'Incomplete tour: {visits}')


def measure(name, text=None, headless=False, binary=None):
    out = WORK / name
    out.mkdir()
    log = out / 'log'
    env = dict(HOME=str(out), TMPDIR=str(out), XDG_CONFIG_HOME=str(out),
               XDG_DATA_HOME=str(out), XDG_CACHE_HOME=str(out), MIMALLOC_OS_TAG='246',
               LANG='en_US.UTF-8', PATH='/usr/bin:/bin')
    args = [binary or SRC / 'target/release/kui']
    if text is None:
        args += ['run', GALLERY, '--no-rename', '--appearance', 'light', '--size', '1280x860']
        if headless:
            args += ['--headless', '--scale', '2', '--platform', 'macos']
    else:
        env['PROBE_TEXT'] = text
        if FONT_TIMING:
            env['PROBE_REPEAT'] = '1'
    if FONT_TIMING:
        result = sp.run(args, cwd=SRC, env=env, input=b'\n', capture_output=True, check=True)
        log.write_bytes(result.stderr)
        runs = []
        elapsed = 0
        misses = 0
        for line in log.read_text().splitlines():
            if line.startswith('RUN ') and '"…"' not in line:
                elapsed += int(line.split('ns=')[1])
                misses += int(line.split('misses=')[1].split()[0])
            elif line.startswith('FONTS '):
                cached = int(line.split(', ')[1])
            elif line.startswith('MEM '):
                mem = dict(item.split('=') for item in line.split()[1:])
                runs.append((elapsed, cached, int(mem['requested']), int(mem['files']), misses))
                elapsed = misses = 0
        if len(runs) != 2 or any(r[-1] != int(text == '\u0378') for r in runs):
            raise RuntimeError(log.read_text())
        return runs[0][0], *runs[1]
    with log.open('wb') as output:
        child = sp.Popen(args, cwd=SRC, env=env, stdin=sp.PIPE, stdout=output, stderr=sp.STDOUT)
        deadline = time.monotonic() + 30

        def wait_for(marker, count=1):
            while log.read_text().count(marker) < count:
                if child.poll() is not None or time.monotonic() > deadline:
                    raise RuntimeError(log.read_text()[-1500:])
                time.sleep(0.05)
        try:
            if text is None:
                wait_for('READY\t100000\t18000')
                time.sleep(1)
                child.stdin.write(b'\n')
                child.stdin.flush()
                wait_for('MEM requested=')
                verify_tour(log.read_text(), headless)
            else:
                wait_for('MEM requested=', 2)
                time.sleep(1)
            with (out / 'vm').open('wb') as vm:
                sp.run(['vmmap', '-wide', '-pages', str(child.pid)], stdout=vm, check=True)
            if text is None:
                with (out / 'footprint').open('wb') as fp:
                    sp.run(['footprint', '-f', 'bytes', '-p', str(child.pid)], stdout=fp, check=True)
            print(name, [line for line in log.read_text().splitlines()
                         if line.startswith(('MEM ', 'FONTS ', 'READY'))], flush=True)
        finally:
            child.terminate()
            child.wait()


if __name__ == '__main__':
    build()
    samples = [('latin', 'Search 123'), ('keys', '⌥⇧⌘↑↓←→'), ('mixed', '日本語 العربية हिंदी'),
               ('missing', '\u0378')]
    if FONT_TIMING:
        binaries = [('current', None)]
        if len(sys.argv) == 4:
            binaries.insert(0, ('baseline', Path(sys.argv[3]).resolve()))
        trials = {}
        for i in range(5):
            for name, text in samples:
                for label, binary in binaries:
                    key = f'{label}-{name}'
                    trials.setdefault(key, []).append(measure(f'{key}-{i}', text, binary=binary))
            binaries.reverse()
        print('sample first_ns repeat_ns cached live_bytes files missing')
        for key, rows in trials.items():
            print(key, *map(median, zip(*rows)))
        sys.exit(0)
    for i in range(3):
        for name, text in [('empty', ''), *samples]:
            measure(f'{name}-{i}', text)
    for i in range(3):
        for headless in [i % 2 == 0, i % 2 != 0]:
            measure(('headless-' if headless else 'window-') + str(i), headless=headless)
