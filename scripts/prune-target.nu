#!/usr/bin/env nu
# Keep third-party dependencies in the CI cache. Cargo 1.100 groups build
# outputs by package, so cargo clean --workspace can remove the workspace's
# libraries, examples and test binaries without matching their hashes.
# Clean each profile and cross target that CI built.

# Megabytes under `path`, as the disk holds them.
def megabytes [path: string] {
    (du $path | get 0.physical) / 1MB | math round
}

def main [] {
    cd ($env.FILE_PWD | path dirname)
    if not ("target" | path exists) {
        print "no target dir"
        return
    }
    let before = (megabytes target)
    let targets = (^rustc --print target-list | lines
        | where {|triple| ("target" | path join $triple | path exists) })
    for profile in [dev release web-release] {
        let dir = if $profile == "dev" { "debug" } else { $profile }
        let args = ["--workspace" "--offline" "--target-dir" "target" "--profile" $profile]
        if ("target" | path join $dir | path exists) {
            ^cargo clean ...$args
        }
        for triple in $targets {
            if ("target" | path join $triple $dir | path exists) {
                ^cargo clean ...$args --target $triple
            }
        }
    }

    print $"target: ($before) MB -> (megabytes target) MB"
    print "largest of what is left:"
    glob --depth 2 --no-file "target/*/*"
        | each {|p| {mb: (megabytes $p), path: ($p | path relative-to $env.PWD)} }
        | sort-by -r mb
        | first 12
        | each {|r| print $"($r.mb)\t($r.path)" }
        | ignore
}
