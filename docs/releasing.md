# Releases

Tagged commits publish the library crates (`kui-derive`, `kui-value`,
`kui-channel`, `kui-trace`, `kui-core`, `kui-access`, `kui-metal`, `kui-wgpu`, `kui-dx11`, `kui-web`, `kui-native`,
`kui-lua`, `kui-kit`, `kui-ffi`) to crates.io; ten npm
packages to npmjs
([ADR 0068](adr/0068-how-kui-reaches-a-machine.md), esbuild's shape):
[`packages/kui`](../packages/kui) as `@qxuken/kui`, the JS and types, and
[`packages/kui-cli`](../packages/kui-cli) as `@qxuken/kui-cli`, a `bin`
shim over the `kui` runner, each naming four platform packages —
`@qxuken/kui-<platform>` (the Node addon alone) and
`@qxuken/kui-cli-<platform>` (the runner binary alone), for linux-x64,
linux-arm64, darwin-arm64 and win32-x64 — as exact-version
`optionalDependencies`, so an install downloads its own platform's only
(`native.cjs` resolves the platform package first; `KUI_NODE_LIB` still
overrides it, and an in-repo `cargo build` is found when no platform
package is installed); and, on the tag's GitHub release, the runner as
`kui-<version>-<platform>.tar.gz` (`.zip` on Windows) with `install.sh`,
`install.ps1` and a `SHA256SUMS` over every asset. For Rust, add the dependency below. Linux consumers
should also follow the [AccessKit instructions](../third_party/accesskit/README.md#using-kui-from-cratesio).

```toml
# Cargo.toml
kui-native = "0.1.0-alpha.95"  # `use kui_native::…`; `cargo add kui-native` writes it
```

crates.io has had them since 0.1.0-alpha.33; every earlier version is on
the Forgejo registry only, which holds every version up to 0.1.0-alpha.67
and takes no new ones. A project that already names that registry
(`[registries.drydock9]` with index
`sparse+https://drydock9.qxuken.dev/api/packages/qxuken/cargo/`, and
`registry = "drydock9"` on the dependency) still finds every version
there, but from 0.1.0-alpha.34 on their own `kui-*` dependencies name
crates.io: with one `kui-*` crate from drydock9 a build reads both and
works, with two (`kui-native` and `kui-core`) it holds two `kui_core`s
whose types do not meet. Dropping `registry = "drydock9"` is the move.
Node installs from npmjs, which has had the package since 0.1.0-alpha.35;
every earlier version is on the Forgejo npm registry only, which, like the
cargo one, stops at 0.1.0-alpha.67 (a project scoped to it, with an
`@qxuken:registry` line naming drydock9, drops that line):

```bash
npm install @qxuken/kui@alpha    # prereleases publish under their identifier as the dist-tag
npm create @qxuken/kui-node my-app   # or scaffold an app from the template
npm install -g @qxuken/kui-cli@alpha   # the runner, `kui`
```

Every release so far is a prerelease, so `latest` and `alpha` point at the same
thing — the newest alpha — and `npm install @qxuken/kui`, `npm view @qxuken/kui
version` and `npm outdated` all answer with it. `npm view @qxuken/kui@alpha
version` is the query that answers even if `latest` is ever missing, which it is
on a package published before this was arranged: `npm view` defaults to `latest`
and against a package without one prints nothing and exits 0.

The runner without npm, from the release:

```bash
curl -fsSL https://github.com/qxuken/kui/releases/download/v<version>/install.sh | sh   # macOS, Linux
irm https://github.com/qxuken/kui/releases/download/v<version>/install.ps1 | iex        # Windows
```

Either installs to `~/.kui/bin` (`%USERPROFILE%\.kui\bin`; `KUI_INSTALL_DIR`
moves it), checks the archive against the release's `SHA256SUMS` and
prints the PATH line for the user's shell without editing anything. With
no version (`KUI_VERSION` or `sh install.sh <version>` names one) they take
the newest release the GitHub API lists, prereleases included: GitHub's
own `latest` skips prereleases, and until alpha.69 an alpha's release
stayed one unless marked by hand. From alpha.69 the release job makes
each release GitHub's latest as its last step, so
`releases/latest/download/install.sh` names the newest version once its
run has finished — but a release is listed (a pre-release, its packages
not all up) while the run is still going, which is when the API list
answers with it and `latest` does not yet. `KUI_MIRROR=<base>` reads `<base>/v<version>/<asset>`
instead of GitHub, and `<base>/latest.txt` (the bare version) when no
version is named, so a mirror holds that file beside the release
directories (`kui runners fetch` lays one out).

A range does not pin a prerelease. Both `^0.1.0-alpha.8` and `~0.1.0-alpha.8`
admit every later alpha of the same `0.1.0` — that is npm's own semver, not a
quirk of the two spellings — so a range is a floor, not a choice. An app that
wants the version it tested writes that version exactly (`"@qxuken/kui":
"0.1.0-alpha.8"`) and commits its lockfile; the lockfile is what holds either
way, and without one a range reinstalls as whatever is newest.

To cut a release: `cargo xtask release-prep 0.1.0-alpha.2`, on any of the
machines. It refuses a dirty tree, runs `cargo fmt` and every generator a
check diffs (`cargo xtask gen`: the Lua type files under `packages/lua`,
`npm run gen` for the two `.d.ts` files and `docs/props.md`, `cargo xtask odin gen`,
the book's Examples part) and stops, with the regenerated files left in
the tree to commit, if any of them changes anything.
alpha.59 is why: a `schema::DOORS` row went out without its
`docs/props.md` line, Forgejo's `check` on the tag failed on the diff,
and its `publish` never ran while GitHub's had already put the version
on crates.io. `--skip odin` leaves steps out by name (a machine with
no Odin), and the summary says so;
without a version it runs the checks alone. Then it runs
`cargo xtask set-version` (workspace version, the `kui-*` dependency
requirements, package.json and the changelog's open `(unreleased)`
heading move together — registries refuse a version that already
exists), which it requires to read `## <version> (unreleased)` first,
and prints what is left. GitHub's [ci.yml](../.github/workflows/ci.yml)
checks pull requests and main. The tag runs the full check again with
smoke.yml beside it. Read both results on main first. The round on the release machines — the windowed smoke
round with a display, the accessibility audit, below — is what CI cannot
do. Then
commit, `git tag v0.1.0-alpha.2`, then push the branch and the tag:
`git push <github> main v0.1.0-alpha.2`, both refs named in the one push,
to the GitHub remote, the only one since alpha.68 (until then the
repository lived on a Forgejo whose push mirror carried refs to GitHub,
and a tag that arrived by the mirror alone started no workflow). The next
release's `## <version> (unreleased)` heading is opened by hand; the
script only dates the open one, and a tag whose top heading is missing,
stale or still says unreleased fails the release. The tag starts the
release pipeline:

- [release.yml](../.github/workflows/release.yml): `check` (ci.yml,
  called: the whole check a push to main gets) and, beside it, `smoke`
  (smoke.yml, called blocking: the macOS and Windows rounds below, which
  `packs` and `publish` wait for), then one build per platform on
  the platform itself (`ubuntu-24.04` and `ubuntu-24.04-arm` through
  cargo-zigbuild for a glibc 2.28 floor, `macos-15` for arm64 — Intel
  Macs have had no prebuild since alpha.41 — and `windows-2025`) of the
  addon and of the runner (`kui-cli`, packed by `cargo xtask pack-runner`
  into its release asset and asked `kui -V` on its own platform), then
  `publish`, which verifies the tag against the manifests and the
  changelog heading, runs the parity tests against the four shipped
  addons, checks that npmjs holds all ten package names, publishes the
  crates to crates.io in dependency order and publishes the ten npm
  packages on npmjs, the eight platform packages before `@qxuken/kui` and
  `@qxuken/kui-cli`. What it publishes is `npm-stage`'s: that job writes
  the ten from the legs' artifacts (`cargo xtask npm-platform-packages`,
  into `dist/npm/`), packs them, and installs them on linux-x64 as a user
  would — the addon must load out of `@qxuken/kui-linux-x64` and `npx kui`
  run out of `@qxuken/kui-cli-linux-x64` — before `publish` starts. Each
  build leg also packs `libkui_ffi` for its platform (`cargo xtask pack-ffi`, from
  the same target dir: the addon's tree is the library's but for 18
  crates) and, off Windows, links and runs the C and Odin counters
  against it shared and static, and the C and Odin host loops against
  the library without the runner; `packs`, beside `publish` and not in
  its way, bundles the four into two archives per platform, each with the
  C headers and the Odin package over one copy of its library:
  `kui-ffi-<version>-<platform>.tar.gz`, the library with the runner,
  shared and static, and `kui-ffi-core-<version>-<platform>.tar.gz`,
  the library without it, shared only (`.zip` for win32-x64; backlog
  F278 — until alpha.72 a C and an Odin archive per platform, each with
  both libraries in both kinds, and the two again over all four
  platforms, 252 MB each at alpha.71), checks linux-x64's two again, adds the
  four runner assets and the two install scripts, writes one `SHA256SUMS`
  over all of it, installs the linux-x64 runner through `install.sh`
  from those files laid out as a mirror, and attaches everything to the
  tag's GitHub release, creating it as a pre-release whatever the
  version. A failed `packs` is re-run on its own; the release's assets
  are replaced. Last, `latest` — after `publish` and `packs` both — makes
  the release a release and GitHub's latest, when its version sorts
  highest among the releases (semver, npm's rule: a re-run of an older
  tag takes nothing back), so GitHub's latest never names a version whose
  crates, npm packages or assets are not all up. Since alpha.69; until
  then an alpha stayed a pre-release unless marked by hand. "Re-run
  failed jobs" on a run whose `packs` failed runs `latest` after it.
  `workflow_dispatch` runs the same without `publish`, without the
  release and without `npm-stage` (a dry run stages nothing it will not
  publish; since alpha.69), leaving the release's assets as the run's
  `release-packs` artifact; the npm tarballs come from a tag's run only,
  or by hand from a run's build artifacts (below). macOS signing needs
  the Apple secrets below; crates.io and npmjs both take the run through
  trusted publishing. The runner is not on crates.io: `kui-cli` stays `publish =
  false` (ADR 0068).

## Checks on main and runner retries

CI and mobile can reuse the last successful check of a pull request from
this repository for 24 hours. The temporary merge must have the same Git
tree and parents as the actual merge. The check summary links the original
run. A dependency update still builds on main to refresh the CI cache.
Direct pushes, missing evidence, manual runs and releases run in full.

Mobile runs the personal dictionary test on the iPhone simulator host.
If GitHub reports a Mac job received no runner, retry-mac.yml can retry
that job and its dependents once after the workflow ends. A build, test or
notarization failure needs investigation. Windows smoke caches compiled
dependencies, and tag builds leave the cache budget for main.

## macOS signing and notarization

Tagged releases and full manual runs use the same Developer ID Application
certificate and temporary keychain. The macOS build makes two submissions.

1. Sign the CLI and Kui.app with a secure timestamp and hardened runtime.
   Submit both in a temporary ZIP and staple the accepted ticket to the
   app. GitHub and npm carry the same signed CLI. Gatekeeper retrieves its
   ticket online.
2. Build a read-only DMG containing the stapled app. Sign the image,
   submit it separately and staple its own ticket. Check the signature,
   image checksum and Gatekeeper assessment before moving the file into
   the upload directory. The release computes SHA256SUMS over these final
   bytes.

In GitHub → **Settings → Secrets and variables → Actions → Repository
secrets**, configure:

These names and value formats match Carnet's release workflow, so the
same signing setup can be used in both repositories. Repository secrets
must be set in kui too; they are not inherited from Carnet.

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | Base64 of a `.p12` export containing your **Developer ID Application** certificate and its private key. |
| `MACOS_CERTIFICATE_PASSWORD` | The nonempty password used to protect that `.p12` export. |
| `MACOS_SIGN_IDENTITY` | The complete identity, e.g. `Developer ID Application: Your Name (ABCD123456)`. |
| `APPLE_ID` | Apple Account email authorized to notarize for your team. |
| `APPLE_TEAM_ID` | The ten-character Apple Developer Team ID for that certificate. |
| `APPLE_APP_PASSWORD` | An app-specific password created for that Apple Account; not its normal login password. |

In Keychain Access, export the Developer ID Application identity from
**My Certificates** as `.p12`, including its private key. A downloaded
`.cer` alone is insufficient. Find the identity with
`security find-identity -v -p codesigning`. Copy the export's base64 to the
clipboard on your Mac, then paste it into the GitHub secret:

```bash
base64 -i /path/to/DeveloperID.p12 | pbcopy
```

If reusing Carnet's export, use `~/Downloads/carnet-developer-id.p12` and
its existing export password. No new certificate is needed for another
app published by the same Apple Developer team. A public `.cer` or CSR
cannot replace the private key: use the existing `.p12`, or export the
certificate together with its matching private key from Keychain Access.

No provisioning profile or Developer ID Installer certificate is needed.
The script creates a random password for a temporary keychain and removes
the keychain and certificate files on exit. Secrets are supplied only to
the signing step. Both submissions must return `Accepted`. Each has a
60-minute timeout. A failure blocks the release. The
`kui-notarization-darwin-arm64` workflow artifact keeps the responses in
`runner-app-submission.json` and `dmg-submission.json`, with separate
`*-log.json` files when available. Apple may keep processing after a
timeout. Use the submission ID in the corresponding response to check
progress. Re-running the build submits again.

For a quick check, run the release workflow with `signing_check_only`
enabled. It builds a small native CLI and app, exercises both submissions,
then mounts the final DMG and verifies and runs the app inside it. This
check skips publication and the Rust build.

```sh
gh workflow run release.yml --ref <branch> -f signing_check_only=true
```

On macOS, `bash scripts/test-macos-signing.sh --ad-hoc` checks local app
signing, packaging, mounting and execution without Apple credentials.
Use a full manual run to verify the actual release binaries without
publishing. Applications made by `kui pack` still need their own final
signing and notarization. See [Apple's notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)
and [GitHub's certificate setup guide](https://docs.github.com/en/actions/how-tos/deploy/deploy-to-third-party-platforms/sign-xcode-applications).

To release an app assembled by `kui pack`, follow the
[Linux Docker signing guide](book/src/pack-macos.md). It uses `rcodesign`
on the finished bundle and verifies the distribution ZIP on macOS.

## Registry trusted publishing

The crates.io half goes through trusted publishing too, since alpha.70
(until then a `CRATES_IO_TOKEN` repository secret, an API token with
publish rights on the `kui-*` crates): each crate's settings on crates.io
name GitHub, `qxuken/kui` and `release.yml` as its trusted publisher, with
no environment. `publish` runs `rust-lang/crates-io-auth-action`, which
trades GitHub's OIDC token (the job's `id-token: write`) for a crates.io
token that lives 30 minutes and is revoked when the job ends, then
`cargo xtask publish-crates crates-io --trusted`. What that needs and how it fails:

- A trusted publisher is set on a crate crates.io holds, so a crate it has
  never held — one split out of `kui-core`, as `kui-value` and
  `kui-channel` were for alpha.70 — cannot be created by the run.
  `--trusted` checks every crate it would publish before publishing any
  and fails naming the new ones, while nothing is out and the tag can
  still move. Publish those once by hand from the tag with a token of
  your own, with every pending crate before them in the order, since a
  verify build resolves even an optional dependency on crates.io (the
  error names the command: for alpha.70 `cargo publish -p kui-derive -p
  kui-value -p kui-channel --registry crates-io`; `cargo login` keeps the
  token in `~/.cargo/credentials.toml`), add `release.yml` as each new
  one's trusted publisher, and re-run `publish`: the crates already up
  are skipped.
- `kui-web` joins the crate release list at alpha.82, after `kui-wgpu`.
  Bootstrap it from the prepared alpha.81 manifest with
  `cargo publish -p kui-web --registry crates-io`, so its dependencies
  already exist. On crates.io, add GitHub owner `qxuken`, repository
  `kui`, workflow `release.yml`, with no environment, as its trusted
  publisher before tagging alpha.82. The package includes `canvas.js`
  and `editor.js`; the `kui-web-lua` runner stays private. Bootstrap and
  trusted publisher setup completed on 2026-11-13.
- `kui-kit` version [0.1.0-alpha.82](https://crates.io/crates/kui-kit/0.1.0-alpha.82)
  was published from merged `main` on 2026-11-13. Its crates.io trusted
  publisher is configured for GitHub owner `qxuken`, repository `kui`,
  workflow `release.yml`, with no environment. It follows `kui-lua` in
  `cargo xtask publish-crates`; subsequent tagged releases publish it through
  OIDC.
- `kui-native`'s mobile feature depends on the independently versioned
  `kui-winit` fork. [Version 0.30.13-kui.1](https://crates.io/crates/kui-winit/0.30.13-kui.1)
  was published manually and trusts `qxuken/kui`'s `release.yml` without
  a GitHub environment. When its pin changes, the release script publishes
  the backend before the workspace crates so Cargo can verify `kui-native`.
  A regular KUI version bump reuses the published backend.
- A field that does not match (another workflow file, an environment
  named on crates.io that the job does not use) shows only at the token
  step, as the action's error.
- The 30 minutes start at the token step, right before the publish, which
  took three minutes for alpha.69's seven crates.

The npmjs half is finished by the runner through trusted publishing, since
alpha.67: each package's settings on npmjs.com name GitHub Actions,
`qxuken/kui` and `release.yml` as its trusted publisher, with "Allow npm
publish" and "Allow npm dist-tag" ticked — all ten of them since ADR 0068:
`@qxuken/kui`, `@qxuken/kui-cli`, and `@qxuken/kui-<platform>` and
`@qxuken/kui-cli-<platform>` for linux-x64, linux-arm64, darwin-arm64 and
win32-x64. The `publish` job holds
`id-token: write`, npm trades GitHub's OIDC token for a publish token of
its own, and each `<package>@<version>` goes live under its dist-tag (`alpha`
for a prerelease) with provenance, then takes `latest` by the rule below.
No token is stored anywhere, and nobody approves. What that needs and how
it fails:

- npm 11.21 or newer (11.5.1 publishes; moving a dist-tag over OIDC came
  later) and Node 22.14 or newer; mise.toml pins npm and .node-version
  pins Node. CI and development install the same locked tools.
- `repository.url` in packages/kui/package.json must name the GitHub
  repository, `https://github.com/qxuken/kui`.
- npmjs does not check the trusted publisher when it is saved. A wrong
  field shows only at publish time, as `ENEEDAUTH`; the fields cannot be
  edited, only deleted and created again. A new one expires unless it
  publishes within two days.
- `npm stage list`/`approve` take no OIDC, so the job cannot see a stage:
  a version staged by hand makes its publish fail until the stage is
  approved or rejected.
- A trusted publisher is attached to a package npmjs already holds (to be
  verified on npmjs.com the first time: as of ADR 0068 the settings page
  offers it only for an existing package), so a name npmjs has never held
  cannot be published by the workflow. `publish` checks all ten names
  before it publishes anything, crates included, and fails naming the
  missing ones, while the tag can still move. The first release with
  per-platform packages (0.1.0-alpha.68, or whichever carries ADR 0068)
  needs the eight new names (and `@qxuken/kui-cli`) put up once by hand
  beforehand, which is [`cargo xtask npm-bootstrap`](../xtask/src/npm.rs):
  from a login on npmjs with 2FA (npm 11.15 or newer, `@qxuken` and the
  default registry both npmjs), `cargo xtask npm-bootstrap --trust`
  publishes a `0.0.0-bootstrap.0` placeholder of every name npmjs lacks
  and gives each `release.yml` as its trusted publisher (`npm trust
  github`; npm opens the browser for 2FA and npmjs offers to skip it for
  five minutes). `npm trust` cannot grant dist-tags, so then tick "Allow
  npm dist-tag" on each new package's settings page by hand — alpha.68
  went out without it and stopped at the first `latest` it moved. Then
  tag, within two days. The tag's run publishes the
  real versions with provenance and moves `latest` off the placeholders;
  after it, `cargo xtask npm-bootstrap --deprecate` from a login on
  npmjs deprecates them and drops their `bootstrap` tag (by hand: it
  needs the account, not the workflow). Done 2026-10-25 for the
  nine names: placeholders published and trusted. Or by
  hand: the ten tarballs packed from a `workflow_dispatch` run's build
  artifacts (`cargo xtask npm-platform-packages --pack`, as "To rebuild
  the staged copies" below says), the nine new ones published from them platform packages first
  (`npm publish ./qxuken-kui-cli-linux-x64-<version>.tgz --tag alpha
  --access public`, …), then each given a trusted publisher as above; the
  tag's run finds those versions live and skips them, without provenance. What to check on npmjs the first time: that the
  scope allows the new names, that each package's Trusted Publisher form
  saves, and that `npm view @qxuken/kui-cli-linux-x64@<version>` answers
  after the run.

Until alpha.67 a stage-only `NPM_TOKEN` staged the version and a maintainer
with 2FA approved it. That is still how a version staged by hand (the
fallbacks below) goes live, logged in on npmjs (`npm login`) with npm 11.15
or newer (`npm install -g npm@11`):

```bash
cargo xtask npm-approve              # the version package.json names; npmjs's approval opens in the browser
cargo xtask npm-approve --dry-run    # say what it would do
```

It finds the stage, approves it and then applies CI's `latest` rule, without
waiting for `npm view` to list the version — the packument that reads is
cached and ran more than a minute behind alpha.37's approval, so what is
live is read off the dist-tags instead. The rule: an alpha also takes `latest` when it is
the highest version the registry holds, so a bare `npm install @qxuken/kui`
resolves, and a stable release's `latest` is never taken back by a later
alpha (`--no-latest` skips that half). By hand, the same is:

```bash
npm stage list @qxuken/kui                # the pending stage and its id
npm stage view <stage-id>                 # or `npm stage download <stage-id>` to inspect the tarball
npm stage approve <stage-id> --otp <code> # publishes it; `npm stage reject <stage-id>` discards it
npm dist-tag add @qxuken/kui@<version> latest   # if `npm dist-tag ls` shows no `latest`, or an older one
```

A staged version holds its semver slot; rejecting it frees the slot.

What alpha.35, the first release staged this way, found out about it:

- `npm stage approve` does not ask for a code in the terminal. It prints an
  npmjs URL and waits for the approval in the browser, so run the script
  where one can open. `--otp` is still taken.
- Staging a package npmjs has never held creates it with a placeholder
  version, `0.0.0-stage`, published and holding `latest`. The approved
  version sorts above it, so the script's `latest` step moves the tag;
  until then a bare `npm install @qxuken/kui` answers with the placeholder.
  It stays in the version history; `npm deprecate
  @qxuken/kui@0.0.0-stage "<why>"` is what marks it.
- The registry is the answer, not the website: `npm view @qxuken/kui
  dist-tags` showed `latest` moved while the package page on npmjs.com
  still showed the placeholder under it.
- The maintainer's own npm needs `npm stage` too. Node's bundled npm can
  be older than 11.15 (11.6.2 on the machine that approved alpha.35), and
  the script stops with a message saying so.

When the job's npm step fails, the crates are on crates.io already and
the tag cannot move, so a fix to the workflow does not help that release:
a re-run of the job runs the workflow file the tag points at. alpha.35's
did fail there — the runner's npm predated `npm stage`, and `npm install
-g` without `sudo` cannot write under `/usr/local`; release.yml has
installed it with `sudo` since. The step is finished
from any machine, with the run's own packages rather than a rebuild —
the `npm-packages` artifact holds the ten tarballs `publish` would have
put up:

```bash
gh run download <run-id> -R qxuken/kui -D dist/npm -n npm-packages
cd dist/npm
for p in kui-linux-x64 kui-cli-linux-x64 kui-linux-arm64 kui-cli-linux-arm64 kui-darwin-arm64 kui-cli-darwin-arm64 kui-win32-x64 kui-cli-win32-x64 kui kui-cli; do
  mkdir -p "$p" && tar -xzf "qxuken-$p-<version>.tgz" -C "$p" --strip-components=1
  (cd "$p" && npm stage publish --registry https://registry.npmjs.org/ --tag alpha --access public)
done
```

(A package already live is refused at that step; leave it out.) That
stages with the maintainer's login instead of the runner's OIDC, which
changes nothing about what is staged: the binaries are the ones the run
built and `npm-stage` installed (only the provenance is missing). Then
`cargo xtask npm-approve`, which approves all ten in publish order, the
platform packages before the two that name them. Never publish
`packages/kui` or `packages/kui-cli` straight out of the repository: they
carry no `optionalDependencies` (those are written at staging time, so an
in-repo `npm install` never asks a registry for an unpublished platform
package), and their `prepublishOnly` refuses. To rebuild the staged copies
from a run's artifacts instead, `gh run download <run-id> -R qxuken/kui -D
packages/kui/prebuilds -n linux-x64 -n linux-arm64 -n darwin-arm64 -n
win32-x64`, `gh run download <run-id> -R qxuken/kui -D target/pack/runner
-p 'kui-runner-*'`, then `cargo xtask npm-platform-packages --pack`.

When `packs` cannot finish (and a re-run does not help), the runner's
release assets are the run's four `kui-runner-<platform>` artifacts:
download them into one directory with `install.sh` and `install.ps1`
beside them, `cargo xtask pack-runner sums <dir>` (it covers every
file there, so add the C and Odin archives first if they are to be in
it), and `gh release upload v<version> <dir>/* --clobber`. The C and Odin
archives come from the run's four `kui-pack-<platform>` artifacts: unpack
every tarball in them into `target/pack/`, then `cargo xtask pack-ffi
bundle` writes all eight to `target/pack/release/`. `gh run view
<run-id> -R qxuken/kui` lists where each job stands.

When the runner cannot publish the crates at all (alpha.17's tag job once
hung in checkout), `cargo xtask publish-crates crates-io` from a machine
with the tag checked out and a crates.io token publishes whatever crates.io
is missing, in dependency order; the npm half is the run's `npm-packages`
artifact, staged by hand as above.

The release's build legs on macOS and Windows compile the addon, the
runner and the C library and ask the runner its version, and `check` runs
on Linux; the tests on a Mac and on Windows are `smoke`'s, below. The Windows non-client
chrome ([windows_nc.rs](../crates/kui-native/src/windows_nc.rs)), the macOS traffic-light
inset in `widgets::titlebar_with` and the whole AccessKit bridge
([access_bridge.rs](../crates/kui-native/src/access_bridge.rs)) are compiled and linked by
the release build and never executed by it — and neither of those two files
carries a test, so the headless suite pins the data they hand the platform, not
the platform's acceptance of it. [smoke.yml](../.github/workflows/smoke.yml)
narrows the gap: on every push to main, on GitHub's `macos-15` and
`windows-2025`, it builds and runs `cargo test --workspace` natively against
the real SDK, then the C round (`cbuild --run`) on the platform's own
compiler. On a push it is non-blocking (`continue-on-error`), its own
workflow for the reason `audit` is: it shares nothing with what makes
`check` expensive. A release blocks on it since alpha.69: release.yml
calls it as its `smoke` job with `blocking: true`, beside `check`, and
`packs` and `publish` wait for both legs, so a red macOS or Windows round
stops the tag with nothing published and the tag still movable. It is the
release's longest leg (about 30 minutes on Windows). alpha.67 and
alpha.68 went out with these rounds run only on pushes to main, and
alpha.69's pre-tag round found a capture panic only macOS showed (backlog
F241). Read the last smoke run on main before tagging all the same: a red
one there is a release that will stop.

It does one thing more, and it is the only automated check in the repo that
opens a window: `cargo xtask smoke`
([examples/devtools/src/bin/smoke.rs](../examples/devtools/src/bin/smoke.rs))
runs every windowed example on the runner's own adapter (a hosted runner
has no GPU, so whatever software one the platform offers) for 120 frames apiece, on
both theme bases, and fails on a crash or a hang — one program for every
platform, so the round cannot drift between a unix host and the Windows
runner; `--node` adds the Node windows. `KUI_SMOKE_FRAMES=n` is what
makes an example self-terminating, and any dev build honours it —
`KUI_SMOKE_FRAMES=120 cargo run -p kui-native --example fragment` is the same check
by hand. A release build ignores it unless built with `--features smoke`, so
that an app you ship does not close its own window over a variable its author
never asked about. Run it before a tag, on Windows above all: the first round
found three crashes and a dead feature that the headless suite passes straight
through (backlog W3–W6). Which example is in which round — windowed,
headless, by hand — is enrolled from the manifests and the example itself
rather than a list somebody keeps ([ADR 0021](adr/0021-one-subject-per-example.md));
`cargo xtask smoke --headless` runs the headless round, which CI does, and
`--headless --list` prints it.

The C hosts built by `cargo xtask cbuild` survive both
`cargo xtask smoke --headless` and
`cargo run -p kui-lua --example lua_panel -- --headless`.
The combined build enables kui-ffi's default features. The standalone Lua
example builds its dependency without `runner`, but the pinned Cargo keeps
that copy separate from `target/debug/kui_ffi.dll`. The Windows smoke
workflow runs `target/debug/counter.exe --headless` and
`target/debug/host.exe --headless target/debug/panel.dll` after each build.
Windows resolves the hosts' imports, including `kui_run` and `kui_run_with`,
at startup even in headless mode.

Building **kui-ffi itself** without `runner` in the same profile replaces
the library beside the hosts. Use a separate output directory with
`cargo build -p kui-ffi --no-default-features --target-dir target/ffi-core`.
If you overwrote the DLL and the hosts fail with
`STATUS_ENTRYPOINT_NOT_FOUND`, run `cargo xtask cbuild` again to restore
the runner (W16).

The fuzz targets ([fuzz/](../fuzz/README.md)) are on no release path
either, and nothing runs them unasked: the `fuzz` workflow
([fuzz.yml](../.github/workflows/fuzz.yml)) is started by hand, and
`cargo xtask fuzz all` is the same run on a workstation. What they
once found is replayed by every test run (`fuzz/regressions/`, under
`cargo test --workspace`). Before a tag that touched a parser,
the image decoder or encoders, the Node wire, paths, text or the input
and edit paths, an hour of it is worth having: the first round found
seven defects the headless suite passed through, six of them a crash or
an allocation a host could not stop (backlog FZ1–FZ7). After the hour,
check what it grew on kept sessions (`KUI_FUZZ_CORPUS=1 cargo test
--release -p kui-fuzz --test reuse`, about five minutes for an hour's
corpus): an input that reads differently after others is a defect no
fuzzer reports, and the alpha.66 hour's was a cache every window of a
session shares (backlog FZ14).

Name both refs in the push. Not `--follow-tags`: it pushes annotated tags
only, and the tags here are lightweight, so it would push main and silently
leave the tag behind.

Before tagging, run the macOS accessibility audit by hand:

```bash
cargo xtask ax-audit
```

106 checks over roles, names, values, the text protocol, the actions and the
live regions, asked through the same API VoiceOver uses. Compile it once
rather than running `swift scripts/ax-audit.swift`: interpreted, every
attribute read waits on the app's run loop and the menu-focus checks fail on
timing alone (104/106 and 99/106 seen; 106/106 on every compiled run), and
run it once per launch — the first run leaves the fixture's toggles flipped.
Run the audit in a logged-in GUI session with an on-screen fixture, a Metal
device and Accessibility permission for the caller. The compiled audit
checks `AXIsProcessTrusted()` and exits with status 2 when the grant is
missing. On a workstation, grant it in System Settings → Privacy &
Security → Accessibility. A hosted `macos-15` runner met these requirements
in the [alpha.86 release check](https://github.com/qxuken/kui/actions/runs/46142802010).
Check the permissions and display on the machine used for each release.

Advisories are checked separately, by
[audit.yml](../.github/workflows/audit.yml): `cargo audit --deny warnings` over
`Cargo.lock`, on pushes that touch the lockfile and on a weekly schedule —
weekly because an advisory is published against code that has not moved, so a
commit-triggered check would only find it the next time someone happened to
push. `--deny warnings` means an unmaintained or unsound crate fails the same
as a vulnerability; the only way to accept one is an entry in
[.cargo/audit.toml](../.cargo/audit.toml) with a comment saying what pulls it in
and what would let the line be deleted. The workspace currently has
no advisory exceptions. Wayland window titles use Crossfont, so Linux
builds need Fontconfig and FreeType development files. Check the Linux
release artifacts on a clean system with both runtime libraries installed.

The [temporary AccessKit Unix patch](../third_party/accesskit/README.md)
keeps workspace builds on zbus 6.12 or later. Cargo only applies patches
from the root workspace. Before a Linux release, check a fresh crates.io
consumer using the [downstream instructions](../third_party/accesskit/README.md#using-kui-from-cratesio).

Yanked crates fail it too. On Forgejo's runner the job passed `--no-yanked`,
because one sparse-index request per crate timed out there and a timed-out
lookup is not a warning (run 141 printed 175 `error:` lines and reported
success); GitHub's runners complete it, as a workstation does.

That job is deliberately not in release.yml's way. A release is cut from a
tag, and an advisory landing between the last green `main` and the tag would
otherwise block a release whose code nobody had touched — so read the audit
job before tagging rather than having it read for you.


## Kui Desktop

`scripts/pack-desktop.py` stages the native CLI binary with the desktop
entry point and icon. Use Python 3 and build on each target platform.
Linux packaging checks require `desktop-file-utils`, `shared-mime-info`
and `gio` (Debian's `libglib2.0-bin`). Windows requires NSIS. For a local Apple silicon
build, run these commands from the workspace root.

```sh
cargo build --locked --release -p kui-cli --features document-sessions
cargo xtask pack-desktop darwin-arm64 target/release/kui
```

The release runner enables `document-sessions`. Packaging checks that
`kui session --help` identifies the session commands before registering `kui://`. Verify a cold
and warm browser link opens the address form without dialing. Keep the
existing file handlers for traces and archives. Linux also checks the
scheme with GIO and Windows checks per-user registry values on install
and uninstall. See [the browser trial](document-sessions.md).

To check the Windows installer and notarize a real macOS app and DMG
without publishing, dispatch the release workflow on the branch under test.

```sh
gh workflow run release.yml --ref <branch> -f desktop_check_only=true
```

Local macOS builds use an ad hoc signature. Only the macOS release job
supplies `--sign`. Each job uploads its installer separately from the CLI
archives so the npm packages continue to carry only the runner. The
release checks for all four desktop files before writing `SHA256SUMS`.

| Download | Install | Remove |
| --- | --- | --- |
| `kui-desktop-<version>-darwin-arm64.dmg` | Drag Kui.app to Applications | Remove Kui.app |
| `kui-desktop-<version>-win32-x64.exe` | Run the per-user installer | Use Installed apps |
| `kui-desktop-<version>-linux-{x64,arm64}.tar.gz` | Extract and run `Kui/install.sh` | Run `Kui/install.sh --uninstall` |

All installers advertise Kui for `.kuitrace`, `.kui` and `kui://`. On macOS, Finder
reads the exported document types from Kui.app. The Windows installer
registers Open With and Default Apps entries for the current user. The
Linux installer registers the file types and a separate hidden URL entry under
`XDG_DATA_HOME`. Install `shared-mime-info` and `desktop-file-utils` to
refresh those associations immediately.

The Linux packaging check queries all three handlers before and after uninstall.
The Windows release job runs the installer silently on a clean runner,
checks the file commands and registrations, then uninstalls the app.
Verify a cold start and an already-open window with a `.kuitrace` from
the file manager. Confirm that a `.kui` archive shows its path and asks
before running. See [the viewer guide](../tools/kui-perf/README.md).
