#!/usr/bin/env nu
# Compare prebuilt Kawoosh or Carnet probes. See docs/startup-performance.md
# for the app revisions and the first-frame hooks used by each executable.
def fixture [app: string] {
    if $app == 'kawoosh' {
        0..9999 | each { |i|
            let name = $i | fill --alignment right --character '0' --width 5
            $"pub fn double_($name)\(x: usize\) -> usize { x * 2 + ($i) }\n"
        } | str join
    } else {
        let sections = 0..19 | each { |i|
            let rows = 0..9 | each { |j|
                $"| Task ($i)-($j) | ($j * 10)% | Editor | A short note about item ($j). |\n"
            } | str join
            $"## Project ($i)\n\nThis is a **short note** with several words and a [link]\(https://example.org\). A second sentence wraps the paragraph when space is tight.\n\n| Item | Progress | Owner | Detail |\n| --- | --- | --- | --- |\n($rows)\n"
        } | str join
        $"# Display audit\n\n($sections)"
    }
}

def launch [app: string, exe: path, file: path, home: path] {
    mkdir $home
    let out = $home | path join perf
    let dirs = {
        HOME: $home
        KAWOOSH_PERF_FILE: $file
        XDG_CONFIG_HOME: ($home | path join config)
        XDG_CACHE_HOME: ($home | path join cache)
        XDG_DATA_HOME: ($home | path join data)
        XDG_STATE_HOME: ($home | path join state)
    }
    mkdir $dirs.XDG_CONFIG_HOME $dirs.XDG_CACHE_HOME $dirs.XDG_DATA_HOME $dirs.XDG_STATE_HOME
    let result = with-env $dirs {
        if $app == 'kawoosh' {
            ^$exe --exact frame_probe --nocapture | complete
        } else {
            ^$exe --native-perf $file $out window 1 | complete
        }
    }
    let log = $result.stdout + $result.stderr
    $log | save ($home | path join launch.log)
    if $result.exit_code != 0 { error make {msg: $log} }
    if $app == 'kawoosh' {
        let row = $log | parse -r 'startup .*total=(?<ms>[0-9.]+).*quads=(?<quads>\d+)' | first
        if ($log !~ '32 faces loaded, iosevka on') or ($row.quads == '0') or ($log !~ '1 passed') {
            error make {msg: $log}
        }
        return ($row.ms | into float)
    }
    let meta = open ($out | path join metadata.json)
    let frames = open ($out | path join frames.csv)
    if $meta.tables != 20 or $meta.laid_out_cells <= 0 or ($frames | length) < 2 {
        error make {msg: $"Invalid Carnet recording in ($out)"}
    }
    ($frames.0.frame_started_ms | into float) + ($frames.0.cpu_total_ms | into float)
}

def main [app: string, before: path, after: path, output: path, --pairs: int = 24] {
    if $app not-in [kawoosh carnet] or $pairs < 1 {
        error make {msg: 'Choose kawoosh or carnet and a positive pair count'}
    }
    if ($output | path exists) { error make {msg: 'Choose a new output directory'} }
    let root = $output | path expand
    mkdir $root
    let name = if $app == 'kawoosh' { 'sample.rs' } else { 'note.md' }
    let file = $root | path join $name
    fixture $app | save $file
    let bins = [$before $after] | each { path expand }
    let rows = 1..$pairs | each { |i|
        let order = if $i mod 2 == 1 { [0 1] } else { [1 0] }
        let times = $order | each { |side|
            launch $app ($bins | get $side) $file ($root | path join $"($i)-($side)")
        }
        let a = $times | get $order.0
        let b = $times | get $order.1
        {pair: $i, before_ms: $a, after_ms: $b, delta_ms: ($b - $a)}
    }
    $rows | save ($root | path join pairs.csv)
    $rows | select before_ms after_ms delta_ms | math median
}
