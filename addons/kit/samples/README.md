# Kit samples

For remote sessions, run these prototypes from the repository root.

* [Port Roast](shop/) with three storefront layouts, offline quantity drafts and simulated checkout — `python3 scripts/compare-remote.py --shop`
* [Nightshift chat](chat/) with a million messages and an offline outbox — `python3 scripts/compare-remote.py --chat`
* [Preflight checklist](checklist/main.lua) with a two-field form in the same collection viewer — `python3 scripts/compare-remote.py --checklist`
* [Harbor server console](server-console/) with optimistic settings — `python3 scripts/compare-remote.py --console`

Try Kit in four sample apps and a presentation. Each directory has a
manifest and a README. The four apps also have headless tests and
screenshot scripts. The presentation has a [guide to presenting and
exporting slides](presentations/README.md).

| Sample | What it is | Preview |
| --- | --- | --- |
| [presentations](presentations/) | A native deck with reveals, private notes, charts, highlighted code and a stateful demonstration. Four themes, independent layouts and project overrides. Lua; [TSX counterpart](../../../examples/node/apps/presentation.tsx). | `kui run addons/kit/samples/presentations -- --presenter` |
| [relay](relay/) | An HTTP client that serves its own mock API (Larder, a grocery-delivery backend): history, method and URL, params and headers, body, and the response's status, body, headers and timing waterfall. Lua. | [body](relay/shots/relay-body.png) · [timing](relay/shots/relay-timing.png) · [headers](relay/shots/relay-headers.png) · [POST](relay/shots/relay-post.png) · [not JSON](relay/shots/relay-badjson.png) · [error](relay/shots/relay-error.png) · [sending](relay/shots/relay-sending.png) · [empty](relay/shots/relay-empty.png) |
| [watchtower](watchtower/) | An ops dashboard over a simulated fleet mid-incident: headline stats, live charts, a sortable services table, a service's detail with restart and scale, the event log. **Teal** (`kui check`). | [overview](watchtower/shots/watchtower-overview.png) · [attention](watchtower/shots/watchtower-attention.png) · [restart](watchtower/shots/watchtower-restart.png) · [scale](watchtower/shots/watchtower-scale.png) · [errors](watchtower/shots/watchtower-errors.png) · [spread](watchtower/shots/watchtower-spread.png) · [empty](watchtower/shots/watchtower-empty.png) |
| [field-notes](field-notes/) | Notes with checklists in notebooks, kept in sqlite: search, pin, sort, autosave, a confirm before deleting. Lua. | [note](field-notes/shots/field-notes-note.png) · [checklist](field-notes/shots/field-notes-checklist.png) · [search](field-notes/shots/field-notes-search.png) · [delete](field-notes/shots/field-notes-delete.png) · [empty](field-notes/shots/field-notes-empty.png) · [error](field-notes/shots/field-notes-error.png) |
| [preferences](preferences/) | A settings window (Tidewater, a pretend sync client): sections, every input kind, validation, search across settings, save and revert over TOML. Lua. | [general](preferences/shots/preferences-general.png) · [sync](preferences/shots/preferences-sync.png) · [network](preferences/shots/preferences-network.png) · [invalid](preferences/shots/preferences-invalid.png) · [a bad name](preferences/shots/preferences-named.png) · [notifications](preferences/shots/preferences-notifications.png) · [advanced](preferences/shots/preferences-advanced.png) · [search](preferences/shots/preferences-search.png) · [nothing found](preferences/shots/preferences-nothing.png) · [reverted, with Undo](preferences/shots/preferences-reverted.png) · [reset](preferences/shots/preferences-reset.png) |

The [coroutine experiment](workflows/) adds optional multi-step dialogs
to Field Notes and Preferences. Run either with `-- --workflows` from
a checkout built with the current core. Preferences also accepts
`-- --onboarding coroutine` or `-- --onboarding explicit` to compare
the same guided setup with a state machine.

Run these commands from the repository root. For any of the four apps,
substitute its directory name for `relay`. The screenshot command
selects apps with a `test/shots.json` file. Each entry sets the skin and
defaults to dark appearance unless it specifies `appearance: "light"`.

```bash
kui run addons/kit/samples/relay
kui test addons/kit/samples/relay
cargo test -p kui-cli --test run sample
cargo build -p kui-cli
cargo xtask shots
```

Every sample is Kit as it is, with no stand-ins: the confirm dialogs
are `kit.dialog`, the note and the request body `kit.text_area`, a new
note's title `autofocus`, Preferences' fields carry their own `error` and
its toast an Undo. A sample that has to draw something Kit should have
drawn is a Kit bug to file.
