# FORK.md: what this fork changes

<!-- herdr-fork: fork-only file. Unofficial stopgap; see docs/fork.md. -->

This is **Exploded-views/herdr**, an unofficial stopgap fork of
[herdrdev/herdr](https://github.com/herdrdev/herdr). It exists to add a per-pane input
allow-list until upstream ships an equivalent. The official path is upstream discussion
[#5638](https://github.com/herdrdev/herdr/discussions/5638). The fork is dropped the moment
upstream has an equivalent.

How the fork relates to upstream (licence, branches, syncing, CI, releases) is in
[docs/fork.md](docs/fork.md). Each user-visible change is in
[FORK-CHANGELOG.md](FORK-CHANGELOG.md).

## Authorship

This fork is built by AI coding agents (Claude) under its owner's supervision. Its commits carry
a `Co-Authored-By` trailer. herdr's AGENTS.md rule against AI co-author lines governs
contributions to upstream; this fork sends none.

## Build notes

Native macOS builds use the same pinned tools as upstream's CI. Each one sits outside the
system paths and goes on `PATH` only for herdr build and test commands:

- Zig `0.16.0`: the official tarball, sha256-checked, unpacked into its own directory
  (`crates/ghostty-vt/build.rs` runs `zig build`).
- Bun `1.3.14`: the official release zip, sha256-checked against the published
  `SHASUMS256.txt`, kept in its own directory beside any other Bun install (`just ci` runs Bun
  suites).
- `just` `1.58.0` and `cargo-nextest` `0.9.148`, via `cargo install --locked`.
- Rust `1.96.1` from `rust-toolchain.toml`.

Linux builds and tests use `.github/workflows/fork-ci.Dockerfile` (see
[docs/ci.md](docs/ci.md)), the same image fork CI uses.

## Changed files

Every file the fork adds or changes, with the reason. Files the fork changes carry a
`herdr-fork:` note at the top. Generated files can't carry one and are marked *(generated)*.

CI checks that this table names every upstream file the fork modifies, against the base pinned in
`scripts/fork/upstream-base`.

| Path | Kind | Why |
|---|---|---|
| `README.md` | changed | Banner: unofficial stopgap fork, link to #5638; "Divergence from upstream" section |
| `CONTRIBUTING.md` | changed | Fork note: the policy is upstream's; fork issues go in this repository |
| `README.zh-CN.md` | changed | Banner: unofficial fork, translation not updated for the fork, link to README.md |
| `.gitignore` | changed | Lets `docs/fork.md`, `docs/ci.md` and `docs/releases.md` be tracked (upstream ignores `/docs/*`) |
| `FORK.md` | new | This list |
| `FORK-CHANGELOG.md` | new | Fork changes, labelled *upstream candidate* or *fork-only* |
| `docs/fork.md`, `docs/ci.md`, `docs/releases.md` | new | Relationship to upstream, fork CI, fork releases |
| `.github/workflows/fork-ci.yml` | new | Fork CI (linux, mutants, bench, macos, windows); every job skips in upstream's repository |
| `.github/workflows/fork-release.yml` | new | Fork release channel: builds and publishes binaries for a `v*-ev.*` tag; every job skips in upstream's repository |
| `.github/workflows/fork-ci.Dockerfile` | new | Linux build and test image, shared by fork CI and local runs |
| `scripts/fork/linux-test.sh` | new | Runs the Linux image locally: repo read-only, offline after `--fetch` |
| `scripts/fork/run-mutants.sh` | new | Runs a shard of the security-guard mutants in a writable copy of the tree: each mutant's patch must apply, compile, and make its named test fail. Stopped by SIGTERM, SIGINT or SIGHUP (a time limit), it kills its build and removes the copy at once |
| `scripts/fork/mutants/manifest.tsv`, `scripts/fork/mutants/*.patch` | new | The mutants: one patch per broken guard, and the nextest filter of the test that must fail (see docs/ci.md, "Mutants in CI") |
| `.config/nextest.toml` | new | The `mutants` nextest profile used by `scripts/fork/run-mutants.sh`: terminates a hung test after two minutes (counts as failed) |
| `scripts/fork/test-run-mutants.sh` | new | Tests the mutant runner with a stub `cargo` in a fixture repo: killed, survived, stale and broken verdicts, shard selection, tree restore, and stopping on SIGTERM while a build ignores it |
| `scripts/fork/denylist-scan.py` | new | Scans a commit's tree (contents, symlink targets, path names) against the private denylist; prints paths and counts only |
| `scripts/fork/denylist-allow.sha256` | new | Denylist exemptions for unmodified vendored upstream files, each pinned by sha256 |
| `docs/next/website/src/data/config-reference.json` | changed | Documents the fork-only `[access]` keys (Access section) |
| `scripts/config_reference_check.py` | changed | Skips the user-defined `[access.<name>]` map, as it skips `[[keys.command]]` |
| `scripts/fork/test-denylist-scan.sh` | new | Tests the scanner: pinned exemptions lapse on any change, and every error fails rather than passing clean |
| `scripts/fork/test-fork-release-workflow.py` | new | Asserts the release workflow's triggers, permissions, pinned actions, secrets, repo guard and each publish guard's exact command from its YAML, and self-tests with in-memory mutations |
| `scripts/fork/test-release-check-step.sh` | new | Runs the release workflow's binary check step under /bin/bash (3.2 on macOS) against a stub binary: empty prefix, `arch` prefix, wrong version; run by fork-ci's macos job |
| `justfile` | changed | `fork-release-workflow-test` and `release-check-step-test` recipes |
| `src/update.rs` | changed | Self-update and background update checks disabled in fork builds (`FORK_BUILD`) |
| `src/api/schema/operations.rs` | changed | `AccessClass` enum and `Operation.access`; the operation macro requires a class on every row |
| `src/api/schema.rs` | changed | Access class on every row of the operation table; re-exports `AccessClass` |
| `src/platform/mod.rs` | changed | `ProcessIdentity`, `PeerLineage`, `LinkInfo` and the ssh-server name set; lineage entry points |
| `src/platform/unix_common.rs` | changed | The peer lineage walk, `random_secret` |
| `src/platform/macos.rs` | changed | `p_uniqueid` link info (proc_pidinfo flavors 13 and 17, readable on root-owned processes) and link check |
| `src/platform/linux.rs` | changed | `/proc` ppid and start-time link info and link check |
| `src/platform/fallback.rs` | changed | Lineage stubs |
| `src/access/mod.rs`, `src/access/policy.rs`, `src/access/caller.rs` | new | Pure access model: policy types, `decide`, caller classification (no wiring yet) |
| `src/main.rs` | changed | Declares `mod access` |
| `src/access/caller.rs` | changed | Adds `Caller` (peer lineage, optional token, remote flag) that rides on every api request |
| `src/api/mod.rs`, `src/api/server.rs`, `src/api/wait.rs`, `src/api/subscriptions.rs` | changed | Every `ApiRequestMessage` carries a `Caller`; the connection builds it from the socket peer and the request envelope (`caller_token`, `caller_origin`), and sub-requests inherit it |
| `src/remote.rs` | changed | The remote api bridge stamps `caller_origin: "remote"` on the first request line and refuses (fails closed) when that line is not a JSON object |
| `src/cli/target.rs`, `src/server/headless/tests/*.rs` | changed | Tests only: `--machine` refuses access commands; test constructors carry a `Caller` |
| `src/terminal/state.rs`, `src/persist/snapshot.rs`, `src/persist/restore.rs` | changed | Per-pane `access` policy on terminal state, saved in snapshots (`PaneSnapshot.access`) and restored in every restore branch |
| `src/config.rs`, `src/config/io.rs`, `src/config/model.rs` | changed | `[access]` config: `default` and named `accept_from` sections plus `remote_input`, `bridge_agent`, `remote_owner_tui`; read once at startup |
| `src/app/access.rs`, `src/app/access_tests.rs` | new | `bind_access`, `unbind_access`, sticky `bind_default_access`; their tests; `start_baseline_access` and `bind_access_for_start` for `agent start` |
| `src/app/mod.rs`, `src/app/state.rs`, `src/app/actions.rs`, `src/access/policy.rs` | changed | Startup-resolved `access_defaults` and remote settings on `AppState`; default bound on first agent detection and after restore; serde for policy types |
| `src/app/agents.rs`, `src/app/api/agents.rs`, `src/api/schema/agents.rs`, `src/api/schema/tests.rs`, `src/cli/agent.rs`, `src/cli/agent/bindings.rs`, `src/cli/agent/bindings_tests.rs`, `src/platform/macos/input_tests.rs`, `docs/next/website/src/content/docs/cli-reference.mdx` | changed | `agent start --accept-from` / `AgentStartParams.accept_from`: binds, keeps or opens the pane's policy as the agent starts (restored if the send fails); `invalid_accept_from`; tests; CLI reference |
| `docs/next/api/herdr-api.schema.json` | changed *(generated)* | Schema gains `accept_from` on `agent.start` and the `access.caller.*` and `access.pane.*` methods and results (regenerated, not hand-edited) |
| `src/app/access_gate.rs` | new | `check_access`: classifies the caller and calls `decide` for every Input-class method; exhaustive `gate_target`; an `agent.start` whose `accept_from` is looser than the pane's baseline is `AccessAdmin`; the `access_gate_profile` budget benchmark |
| `src/server/headless.rs`, `src/server/alt_screen_read.rs`, `src/server/headless/endpoint_requests.rs`, `src/server/clients.rs`, `src/server/client_transport.rs` | changed | The gate runs right after the shutdown check and again right before dispatch (after queued events are applied); a refusal is `access_denied` and writes no bytes; reads skip the alt-screen wheel harvest when Input would be refused; each client connection keeps the caller captured from its socket peer at accept, and shell-endpoint requests use it |
| `src/server/headless/tests/access_gate.rs`, `src/server/headless/tests/mod.rs`, `src/server/headless/tests/surface_interest.rs` | new / changed | Gate tests for every Input method, legacy and moved pane ids, bridge-only, restore, alt-screen reads and client callers |
| `src/platform/mod.rs`, `src/platform/unix_common.rs`, `src/pane.rs`, `src/terminal/runtime.rs`, `src/terminal/runtime_registry.rs` | changed | `process_identity` (a pane shell's identity with the same token the lineage walk records); runtime registry iteration on every platform; test-only child pid setter |
| `src/access/mod.rs`, `src/api/mod.rs`, `src/api/schema.rs`, `src/api/schema/operations.rs`, `src/config/model.rs`, `src/app/mod.rs`, `src/app/access_tests.rs`, `justfile` | changed | Temporary dead-code allows removed now that the gate uses them; `[access] input_log` key parsed (default true, not used yet); `just bench-access` |
| `src/access/registry.rs` | new | `CallerRegistry`: named callers, tokens stored only as sha256, constant-time `lookup`, saved 0600 by tmp + rename to `access-callers.json` |
| `src/api/schema/access.rs`, `src/api/schema/response.rs`, `src/api/schema.rs`, `src/api/schema/operations.rs` | new / changed | `access.caller.add/list/rotate/retarget/remove` (all Control); `AccessCallerToken` and `AccessCallers` results; `CallerToken` redacts itself in `Debug`; the policy-table test lists the new rows |
| `src/app/api/access_callers.rs`, `src/app/api.rs` | new / changed | Handlers for `access.caller.*`; a change is made on a copy, saved, then kept |
| `src/app/access_gate.rs`, `src/access/policy.rs` | changed | `access.caller.*` are `AccessAdmin` (outside callers only); a presented token is matched against the registry; the caller-name check is shared |
| `src/app/mod.rs`, `src/app/state.rs` | changed | The registry is loaded once at startup (`AppPolicy.persist_access_callers`); an unreadable file refuses changes instead of being overwritten |
| `src/app/agents.rs` | changed | `remote_input`, `bridge_agent` and `remote_owner_tui` are refused as agent names (start and rename) |
| `src/cli/access.rs`, `src/cli.rs`, `src/cli/spec.rs` | new / changed | `herdr access caller add/list/rotate/retarget/remove`; the token goes to a 0600 file and is never printed |
| `src/platform/mod.rs`, `src/platform/unix_common.rs` | changed | `create_private_file` (create-new, mode 0600) |
| `docs/next/website/src/content/docs/cli-reference.mdx` | changed | Documents `herdr access caller`, `herdr access pane`, the caller token file and binding-id targets |
| `src/api/schema/access.rs`, `src/api/schema/response.rs`, `src/api/schema.rs`, `src/api/schema/operations.rs` | changed | `access.pane.set` (Control) and `access.pane.get` (Meta); `AccessPolicy` result; `CallerToken` loses its derived `PartialEq` (constant-time `==` only) and its `new`/`expose` are crate-private; the policy-table test lists the new rows |
| `src/app/api/access_panes.rs`, `src/app/api.rs` | new / changed | Handlers for `access.pane.set` (`any` unbinds and opens the pane on purpose; any other list binds, keeping the binding id) and `access.pane.get` |
| `src/app/access_gate.rs` | changed | `access.pane.set` is `AccessAdmin`, `access.pane.get` is open; tests for the pane methods and for token confinement |
| `src/api/client.rs` | changed | `ApiClient` carries an optional `CallerToken` (redacted in `Debug`); `write_request` puts it in the request line as `caller_token`; without one the bytes are unchanged |
| `src/cli/caller_token.rs`, `src/cli/target.rs`, `src/cli.rs`, `src/main.rs` | new / changed | `HERDR_CALLER_TOKEN_FILE` or a leading `--caller-token-file PATH` (the flag wins); read for the local server only; `--caller-token-file` with `--machine` is a usage error; an unreadable file is `error: caller token file PATH unreadable: ...`, exit 2 |
| `src/pane.rs`, `src/server/autodetect.rs`, `src/server/handoff.rs` | changed | `HERDR_CALLER_TOKEN_FILE` is removed from pane shells, the server daemon and the handoff import child (a new `build_handoff_import_command`), so the path never reaches a child environment |
| `src/cli/access.rs`, `src/cli/spec.rs` | changed | `herdr access pane set <pane> --accept-from LIST` and `herdr access pane get <pane>` |
| `src/app/terminal_targets.rs`, `src/access/policy.rs`, `src/app/agents.rs` | changed | An agent target starting with `acc_` is a binding id only (a stale or malformed one is not found, never a name or position), and it resolves only while its holder is an agent terminal; the terminal resolver (`pane.read`, pane wait, attach) returns not found for any `acc_` target; agent names starting with `acc_` are refused for start and rename |
| `src/access/registry.rs`, `src/platform/mod.rs`, `src/platform/unix_common.rs`, `src/app/mod.rs` | changed | The registry file is refused when group or others can write it, or when another user owns it (fail closed, logged with a `chmod 600` hint); the registry directory is synced after a save (a directory that will not open is logged at debug); tests for the startup load and for constant-time `lookup` |
| `src/server/headless/tests/access_gate.rs` | changed | Whole-request-path tests for caller tokens (confined to the bridge, unknown/rotated/removed tokens, retarget) and for `access.pane.set` from a pane |
| `src/server/headless/bootstrap.rs`, `src/cli/access.rs`, `src/cli/agent.rs`, `docs/next/website/src/content/docs/cli-reference.mdx` | changed | The server drops `HERDR_CALLER_TOKEN_FILE` from its own environment at start; `herdr access ...` and the agent commands exit 2 (not 1) on an unreadable caller token file; the page says a binding id resolves only while its holder pane runs an agent |
| `docs/next/website/src/content/docs/ja/cli-reference.mdx`, `docs/next/website/src/content/docs/zh-cn/cli-reference.mdx` | changed | Translations of the access sections (`Access callers`, `Pane access policies`) and the `agent start --accept-from` usage and paragraph, so the heading outlines match English |
| `src/platform/windows.rs`, `src/platform/mod.rs`, `Cargo.toml` | changed | `random_secret` on Windows is `BCryptGenRandom` (system-preferred RNG), so binding ids and caller tokens can be minted there; the `Unsupported` stub remains only for targets that are neither unix nor windows |
| `src/app/access_gate.rs`, `src/access/policy.rs`, `src/app/terminal_targets.rs` | changed | A log-capture test that no caller token or token hash reaches the log; `AccessBindingId` Debug prints `AccessBindingId(acc_...)`; the resolver test's assert message names the target index, not the id |
| `src/server/headless.rs`, `src/server/clients.rs`, `src/app/access_gate.rs`, `src/config/model.rs`, `src/app/access_tests.rs`, `src/server/headless/tests/access_gate.rs`, `docs/fork.md`, `docs/next/website/src/data/config-reference.json` | changed | Shell-client pane and popup input and pane clipboard-image paste are checked (`shell_client_input_allowed`); client-shell API callers carry `remote: false`; `remote_owner_tui` is read; an invalid value fails closed under bridge-only; a remote denial names the bridge binding; a refusal is noticed once per pane |
| `src/client/shell/actions.rs`, `src/client/shell/tests/keybindings_settings.rs` | changed | An access refusal shows as "Input refused" instead of "Paste rejected" |
| `scripts/fork/mutants/T10-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants T10-M1a, T10-M1b, T10-M2 to T10-M8 |
| `src/access/input_log.rs`, `src/app/access_log.rs`, `src/server/headless/input_origin.rs` | new | The input-origin log: `InputEvent` (path, class, principal, client, host kind, byte count; no content field), a 4096-entry ring with 2 s coalescing of allow entries (a deny is never merged and goes to the writer at once), a writer thread appending JSON lines to `access-input.log` (mode 0600, `O_NOFOLLOW`, rotated at 1 MiB with one old file), drop markers, flush and resume; the app-side recording of `api` and `client` inputs and the `access.log` handler |
| `src/app/access_gate.rs`, `src/app/mod.rs`, `src/app/state.rs`, `src/app/api.rs`, `src/access/mod.rs`, `src/access/caller.rs`, `src/api/server.rs`, `src/server/clients.rs` | changed | `gate_input` classifies and records every Input request when `input_log` is on (`check_access` stays the off path); `access.log` is gated as `AccessAdmin`; classification compares cached shell identities; a `Peer` caller carries its connection number; the app owns the log and starts its writer |
| `src/pane.rs`, `src/terminal/runtime.rs`, `src/persist/restore.rs` | changed | A pane runtime caches its shell's identity at spawn and when a pane is adopted at live handoff (cleared when the child exits) and counts the bytes users send, so classification does no proc walk and client entries carry the bytes forwarded; a test pins the adoption |
| `src/server/headless.rs`, `src/server/headless/lifecycle.rs`, `src/server/alt_screen_read.rs` | changed | Shell pane input, pasted images, popup input, attach keystrokes and attach mouse reports are recorded; the log is flushed at shutdown and before a live handoff and resumed if the handoff fails; a test accessor for the harvest phase |
| `src/api/schema.rs`, `src/api/schema/access.rs`, `src/api/schema/response.rs`, `src/api/schema/operations.rs`, `docs/next/api/herdr-api.schema.json` | changed / *(generated)* | `access.log` (Control, `AccessAdmin`) and its `AccessInputLog` result; a test that no Input method rides the client-shell lane; the schema artifact is regenerated |
| `src/cli/access.rs`, `src/cli/access/log.rs`, `src/cli/spec.rs`, `src/cli/target.rs` | changed / new | `herdr access log [--limit N] [--json] [--file]`; `--machine` refuses it like the other access commands |
| `src/config/model.rs`, `src/app/agents.rs`, `src/app/access_tests.rs`, `docs/next/website/src/data/config-reference.json` | changed | `[access] input_log` is wired (default true) and `node_name` is read (default `"node"`); both are reserved agent names |
| `src/platform/mod.rs`, `src/platform/unix_common.rs` | changed | `open_private_append`: append-open with `O_NOFOLLOW`, mode 0600 and `fchmod` |
| `src/server/headless/tests/access_gate.rs` | changed | Tests for the input log (api, shell client, attach, popup, flush) and a policy bound mid-harvest |
| `docs/fork.md`, `docs/next/website/src/content/docs/cli-reference.mdx`, `docs/next/website/src/content/docs/ja/cli-reference.mdx`, `docs/next/website/src/content/docs/zh-cn/cli-reference.mdx`, `docs/next/website/src/content/docs/socket-api.mdx`, `FORK-CHANGELOG.md` | changed | The input log, `herdr access log` and its honest limits |
| `scripts/fork/mutants/T10b-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants T10b-M1 to T10b-M25 |
| `src/access/policy.rs` | changed | `InputMode` (`any`, `human-only`), `parse_input_mode` (`flag` refused as not in v1), `AccessDenied::HumanOnly`, `check_input_mode`, `RemoteSettings::bridge_if_bridge_only`; `AccessDefaults` carries the default and per-name modes |
| `src/events.rs`, `src/pane.rs`, `src/app/actions.rs` | changed | `AppEvent::AgentProcessIdentified` carries the pid and start token of a newly detected agent; the app stores it as `TerminalState.agent_process`, the session the input mode mark is tied to |
| `src/terminal/state.rs`, `src/persist/snapshot.rs`, `src/persist/restore.rs` | changed | `TerminalState.input_mode`, `input_mode_set_explicitly`, `input_mode_mark_owner`, `input_mode_mark_session` and `agent_process`, saved in `PaneSnapshot.input_mode`, `.input_mode_set_explicitly`, `.input_mode_mark_owner` and `.input_mode_mark_session` (omitted when `any`; an unreadable value restores `human-only`) and restored in every restore branch |
| `src/api/schema/access.rs`, `src/api/schema/response.rs`, `docs/next/api/herdr-api.schema.json` | changed / *(generated)* | `access.pane.set` takes an optional `accept_from` and an `input_mode`; `access.pane.get` reports `input_mode` |
| `src/app/api/access_panes.rs`, `src/app/access.rs`, `src/app/actions.rs` | changed | Set and report the mode; bind `[access.default]` and `[access.<name>]` modes; the bridge keeps `any` |
| `src/app/agents.rs`, `src/app/api/agents.rs` | changed | `agent start <bridge>` and `agent rename <bridge>` refused on a pane with a mode; a failed start restores the mode; tests |
| `src/config/model.rs` | changed | `input_mode` in `[access.default]` and `[access.<name>]`; a non-`any` mode on the bridge is a config diagnostic |
| `src/app/access_gate.rs`, `src/server/headless.rs`, `src/server/headless/input_origin.rs`, `src/server/pane_input.rs` | changed | The mode check after the allow-list on the api, shell-client and attach paths (attach input, mouse, wheel and image paste); `human-only` refusals are logged as `deny`; `attach_scroll_reaches_pty` says whether an attached client's scroll writes into the pane (a wheel the child asked for, or a page key it owns), so the mode gates only that and scrolling herdr's own history stays allowed; bench case `input_mode_any` |
| `src/cli/access.rs`, `src/app/access_tests.rs`, `src/server/headless/tests/access_gate.rs` | changed | `herdr access pane set --input-mode`, and tests for the mode |
| `docs/fork.md`, `docs/next/website/src/content/docs/cli-reference.mdx`, `docs/next/website/src/content/docs/ja/cli-reference.mdx`, `docs/next/website/src/content/docs/zh-cn/cli-reference.mdx`, `docs/next/website/src/data/config-reference.json`, `FORK-CHANGELOG.md` | changed | The `human-only` input mode, `access pane set --input-mode`, the config keys and the honest limits |
| `scripts/fork/mutants/T10c-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants T10c-M1, M2, M3, M5, M5b, M6, M6b, M7, M8 and, from fix round 1, M9 to M24; re-derived T6-M1, T6-M3, T8-M3, T9b-M10 and T10b-M11 |
| `tests/access_control.rs`, `tests/support/mod.rs`, `docs/ci.md` | new / changed / changed | End-to-end tests of the allow-list, caller tokens, the client path, the input log, `human-only`, the bridge guard and a login through an ssh server, against isolated test servers; `send_client_shell_text`; "End-to-end tests" in ci.md |
| `scripts/fork/mutants/T11-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants T11-M1 and T11-M2 (the saved session drops the pane's policy; the restore drops it) |
| `src/app/access_gate.rs`, `src/app/access_tests.rs`, `tests/access_control.rs` | changed | `server.live_handoff` is `AccessAdmin` (outside callers only) while anything is protected, open when idle; tests for the gate, for a restored input mode counting as protected, and end to end for a refusal from a pane, right after a restart and after a live handoff |
| `src/platform/macos/launchd_spawn.rs` | changed | The switch and tripwire decisions live in the new platform-neutral `src/platform/launchd_guard.rs` (unit-tested on every unix platform; `src/platform/mod.rs` declares it). `HERDR_NO_LAUNCHD` makes `spawn_launchd_job` fail before any `launchctl` call; unit tests refuse to start a job unless a recording fake (or the CI opt-in) is present; `launchctl()` panics under test, and returns an error in a non-test build, when the switch is set or nothing allows the call, and always panics under test for an argument naming a `dev.herdr.server.` job; test labels use `dev.herdr.test.` and the stale sweep takes the prefix; the two real-launchd unit tests run only with `HERDR_TEST_REAL_LAUNCHD=1` and `GITHUB_ACTIONS=true` (set in the fork's macOS CI job), on test labels; tests with a recording fake |
| `tests/*.rs`, `tests/cli/*.rs`, `tests/support/mod.rs`, `tests/launchd_guard.rs`, `docs/fork.md` | changed / new | Every herdr process the integration tests build gets `HERDR_NO_LAUNCHD=1`; `support::herdr_command`; `tests/launchd_guard.rs` checks the helpers |
| `scripts/fork/mutants/LG-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants LG-M1 (the switch check dropped) and LG-M2 (the tripwire dropped) |
| `scripts/fork/mutants/HG-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants HG-M1 and HG-M2 (live handoff mapped back to open; the admin class accepting a pane) |
| `scripts/fork/upstream-base`, `scripts/fork/check-fork-md-coverage.py`, `scripts/fork/test-check-fork-md-coverage.sh` | new | The pinned upstream base, the check that this table names every upstream file the fork modifies (modified, deleted or renamed since the base; added files are out of scope), and its self-test |
| `.github/workflows/fork-ci.yml`, `justfile` | changed | `release-policy` checks out full history and runs the self-test and the check; `fork-md-coverage-test` recipe |
| `src/terminal/state.rs`, `src/persist/restore.rs`, `src/app/actions.rs`, `src/app/api/access_panes.rs` | changed | An input-mode mark set while the agent is identified but its session is not known (and the mode is not `any`) is pending: the same agent's session completes it; a release, a no-agent detection or a different agent clears it; a saved pending mark is not restored. An empty-pane mark is still cleared by the first agent. A repeated `access pane set` that changes nothing does not dirty the session |
| `src/app/access_tests.rs`, `tests/access_control.rs` | changed | Tests for the mark rules, a restored human-only pane and a server restart; the human-only e2e waits for the agent before setting the mode |
| `scripts/fork/mutants/T20-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants T20-M1 to T20-M7 (the pending input-mode mark) |
| `build.rs`, `src/build_info.rs`, `src/main.rs` | changed | `HERDR_FORK_TAG` and the git commit (`HERDR_FORK_COMMIT`, from `git rev-parse HEAD` only when the repo's top level is this source tree, never failing the build) are baked in; `--version` stays upstream-identical (a tagged line is behind the constant `VERSION_LINE_NAMES_FORK`, off); the server hashes its own binary once, in the background, on the first identity request (never at start) |
| `src/api/schema/server.rs`, `src/api/schema/response.rs`, `src/api/schema/tests.rs`, `src/api/status.rs`, `src/api/client.rs`, `src/api/server.rs`, `src/update.rs` | changed | `ServerIdentity` (binary, fork_tag, commit, binary_sha256, all optional) is flattened into the `ping` result and carried by `RuntimeStatus`; `PingParams::identity` opts a ping in to the server identity, and only that ping starts the (lazy) binary hash; update tests carry the new field |
| `src/cli/status.rs` | changed | `status server` shows `binary:` (the resolved path), `fork:`, `commit:`, `sha256:` (also in `herdr status` and `.server` of `--json`); `status client` gains `fork:` (last line of each client block, so upstream's order is unchanged) and `client.fork_tag`; `status client` keeps its own `binary:` line; the stale-server check also compares fork tags |
| `src/cli/target.rs`, `src/cli.rs`, `src/api/client.rs` | changed | `server_status` and the client's status ping take an `identity` flag: only `herdr status` sets it; the protocol check and other pings do not |
| `docs/next/api/herdr-api.schema.json` | changed *(generated)* | `ServerIdentity` and the four optional `pong` fields (regenerated, not hand-edited) |
| `src/app/state.rs`, `src/app/mod.rs`, `src/app/access.rs`, `src/app/actions.rs`, `src/app/popup.rs`, `src/app/api/access_panes.rs`, `src/app/access_gate.rs`, `src/app/session.rs`, `src/server/headless/lifecycle.rs`, `src/persist/snapshot.rs`, `src/persist.rs`, `src/persist/io.rs`, `src/persist/restore.rs`, `src/server/handoff.rs` | changed | The handoff latch (`AppState.access_seen`): set one-way where protection is applied (a policy bound, a mode bound, `access pane set`), seen (the gate is active, a protected terminal is removed) or configured (bridge-only or an `[access.*]` policy or mode), saved in `SessionSnapshot.access_seen` and restored before the API is served (an empty-workspace session is kept as an empty snapshot while the latch is set, a latch going true schedules a save, and an unreadable session file starts latched); while set, `server.live_handoff` is outside-only even when idle |
| `src/app/access_gate.rs`, `src/app/access_tests.rs`, `tests/access_control.rs` | changed | Tests for the latch: policy or mode removed, protected terminal removed, detection binding, config, save and restore, and end to end after a close and after a restart |
| `scripts/fork/mutants/HL-M*.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants HL-M1 to HL-M8 (latch never set, not saved or restored, checked after the idle return, apply-site latch dropped, empty-workspace save clears, unreadable session starts unlatched, handoff import and export drop it) |
| `src/access/input_log.rs`, `src/api/server.rs`, `src/server/headless/bootstrap.rs`, `src/cli/caller_token.rs`, `src/cli/access.rs`, `src/platform/windows.rs`, `src/app/access_gate.rs`, `tests/access_control.rs` | changed | Test pins from the review minors: the writer's `wait_at` call and idle park (test-only fields), the token log test over eight token forms, the `run_server` env-drop call site and a bootstrap test that restores the variable afterwards, no random bytes in a Windows assert, ssh e2e tests that fail instead of skip when `CI` is set, and a plain poll timeout without an empty "last seen", the gate's token-log test over every non-empty token it presents; the log help text says a slow handler only delays an entry |
| `scripts/fork/denylist-scan.py` | changed | The stray-`#` error names the `[#]` escape; the docstring states the run rules exactly |
| `scripts/fork/mutants/T9b-M17.patch`, `scripts/fork/mutants/T9b-M18.patch`, `scripts/fork/mutants/T9b-M19.patch`, `scripts/fork/mutants/T9b-M20.patch`, `scripts/fork/mutants/T10-M9.patch`, `scripts/fork/mutants/T10b-M33.patch`, `scripts/fork/mutants/manifest.tsv` | new / changed | Mutants for the exit-2 mapping, the `acc_` guard in the terminal resolver, the registry owner check, the `run_server` env drop, the popup missing-client refusal and the writer's wait |
| `docs/next/website/src/content/docs/socket-api.mdx`, `docs/next/website/src/content/docs/ja/socket-api.mdx`, `docs/next/website/src/content/docs/zh-cn/socket-api.mdx` | changed | The "Access control" section in all three languages (classes, the denial text, the bridge, Limits, the live-handoff latch, the host-prompt caller, the input-mode mark), so the heading outlines match English |
| `docs/next/website/src/content/docs/cli-reference.mdx`, `docs/next/website/src/content/docs/ja/cli-reference.mdx`, `docs/next/website/src/content/docs/zh-cn/cli-reference.mdx` | changed | The `agent start --accept-from` loosening and `any` admin rule, the `rotate` interruption note, the pending input-mode mark and the slow-handler wording |
| `docs/next/website/src/content/docs/agents.mdx`, `docs/next/website/src/content/docs/ja/agents.mdx`, `docs/next/website/src/content/docs/zh-cn/agents.mdx` | changed | A fork-only note that attach is not covered by the allow-list |
| `docs/next/website/src/content/docs/config-reference.mdx`, `docs/next/website/src/content/docs/ja/config-reference.mdx`, `docs/next/website/src/content/docs/zh-cn/config-reference.mdx` | changed | A fork-only paragraph on the user-defined `[access.default]` and `[access.<name>]` tables and the reserved agent names |
| `docs/fork.md` | new | "A node that takes input from other hosts", and the Limits bullets for the gated class, the SSH key boundary, the four routes, bring-up, loosening, plugins after a handoff, peer identity, pane control, attach and the R2 gap |
| `.github/workflows/ci.yml`, `.github/workflows/fork-ci.yml`, `docs/ci.md` | changed | Upstream's `ci.yml` pins `taiki-e/install-action` to v2.90.19 (from v2.87.22), as `fork-ci.yml` does: the `windows-2022` image has no `unzip`, and v2.90.19 extracts with 7z, so the Windows jobs can install their tools |

## Limits

At one uid, the allow-list is a guardrail against **misrouted input from cooperative
agents**, not a security boundary. [docs/fork.md](docs/fork.md#limits) lists what it can't
stop.

An orphaned caller (parent exited, re-parented to init) gets a short lineage that still reports `complete`; see [docs/fork.md](docs/fork.md#limits).
