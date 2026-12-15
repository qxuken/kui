#!/usr/bin/env nu
# Convert Cargo's JSON build messages to a rustc argument file for a
# standalone probe. Cargo 1.100 gives each dependency its own directory.
export def main [...crates: string] {
    let artifacts = ($in | lines | each { from json } | where reason == "compiler-artifact")
    let paths = ($artifacts | get filenames | flatten | path dirname | uniq
        | each {|dir| $"-Ldependency=($dir)" })
    let externs = ($artifacts | where {|a| $a.target.name in $crates }
        | each {|a| $a.filenames | where {|file| $file ends-with ".rlib" }
            | each {|file| $"--extern=($a.target.name)=($file)" } }
        | flatten)
    $paths | append $externs | str join "\n"
}
