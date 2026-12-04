# Package a macOS app from Linux

A Linux Docker job can turn a KUI project into a macOS `.app` using a compatible
macOS runner. `kui pack` signs the finished bundle before writing the ZIP.
Use ad hoc signing for local testing or add `--macos-notarize` for direct
distribution. [Apple's Developer ID distribution guide](https://developer.apple.com/developer-id/)

## Assemble the app

Run from the repository checkout in a Linux build container with the Linux KUI
CLI and `rcodesign` on `PATH`. Install the signer with
`cargo install --locked apple-codesign` or use its prebuilt Linux binary.
To build the KUI CLI in that container, install the
[Linux build prerequisites](setup.md#linux) and run
`cargo build --locked -p kui-cli`. Mount a macOS ARM64 `kui` executable read-only at
`/work/kui-darwin-arm64`. Use the runner version pinned in the project's
`kui.config.lua`, or the CLI's version when the project leaves it unpinned.
The runner can come from a KUI release or a macOS build of that version.

```sh
kui pack examples/lua/tutorial/tasks \
  --format app --target darwin-arm64 \
  --runner /work/kui-darwin-arm64 --out /work/dist
```

The output is `/work/dist/Tasks-1.0.0-darwin-arm64.app.zip`. Inside the bundle,
`Contents/MacOS/Tasks` is the native runner and `Contents/Resources/app.zip`
holds the Lua project. The ZIP includes the ad hoc signature and `SHA256SUMS`
covers the completed ZIP.

## Verify a local build

Extract the ZIP on an Apple Silicon development Mac. Run
`codesign --verify --strict --verbose=2 Tasks.app` and open the app.
For a ZIP that users download, use Developer ID signing and notarization.

## Sign and notarize for distribution

Mount three read-only credential files **outside the Lua project directory**
and set these environment variables to their paths.

| Variable | File |
| --- | --- |
| `MACOS_P12_FILE` | The **Developer ID Application** certificate and private key exported as a `.p12` |
| `MACOS_P12_PASSWORD_FILE` | The password for that export |
| `APPLE_NOTARY_API_KEY_FILE` | App Store Connect API credentials encoded as JSON by `rcodesign encode-app-store-connect-api-key` |

The job needs network access to Apple's timestamp and notary services.

```sh
kui pack examples/lua/tutorial/tasks \
  --format app --target darwin-arm64 --macos-notarize \
  --runner /work/kui-darwin-arm64 --out /work/dist
```

Kui runs `rcodesign sign --for-notarization` and `rcodesign notary-submit --staple`
on the staged app. Once both succeed, publish
`Tasks-1.0.0-darwin-arm64.app.zip` and `SHA256SUMS` from `/work/dist`.
Configure CI to publish only after a successful pack.
[Apple's notarization requirements](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) · [rcodesign notarization commands](https://gregoryszorc.com/docs/apple-codesign/stable/apple_codesign_rcodesign_notarizing.html)

Keep the submission ID in the build log. If notarization fails, obtain Apple's
diagnostics with `rcodesign notary-log --api-key-file "$APPLE_NOTARY_API_KEY_FILE" SUBMISSION_ID`.
Repeat the signing and notarization steps after changing the app bundle.

## Check the distribution ZIP on macOS

Download `Tasks-1.0.0-darwin-arm64.app.zip` through the channel your users will use on a
separate Apple Silicon Mac. Unzip it and run the checks from the directory
containing `Tasks.app`.

```sh
codesign --verify --strict --verbose=2 Tasks.app
xcrun stapler validate Tasks.app
syspolicy_check distribution Tasks.app
```

Open the app in Finder and add a task. Quit and reopen it to check that the task
was saved. `syspolicy_check` is available on recent macOS versions, and the
Finder launch exercises the receiving Mac's actual policy.
[Apple's distribution testing guide](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution) · [Gatekeeper diagnostics](https://developer.apple.com/forums/thread/813858)
