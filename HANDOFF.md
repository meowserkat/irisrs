# IrisRS handoff

> Repository: `meowserkat/irisrs`, moved from `claude-projects` on 2026-12-27. The project is the repository root.

State at version **0.0.59**, written on its branch `fix-audit-18-20` before the merge to `main`.
User guide and settings: [README.md](README.md). Every change since 0.0.1: [CHANGELOG.md](CHANGELOG.md).

## Current status

- 0.0.58 is published (PR 1). It fixes findings 1 to 17 of the code audit of 2026-12-27.
- 0.0.59 fixes the last three, 18 to 20. Merging its branch publishes it. Five smaller findings were left out of the audit report and not listed.
- All 37 unit tests pass on Windows. For 0.0.58, GitHub's Windows run passed too (build, install tests, release).
- On 2026-12-27 Anthony checked 0.0.57 on the real server with real cameras and reported that everything passed: version and login, recording, playback and export, the user roles, and one Axis detection rule (`/axis/event`) found by searching "person".
- The same day Anthony updated the server to 0.0.58 and reported "looks good", without saying which checks were done.
- Working: live layouts with timeline scrub-back, continuous and motion recording, search and export with a synchronized player, ONVIF and Axis setup from IP + login, PTZ, plate log, object detection, natural-language search, alarms and cases, notifications, RTMP output, live audio, HTTPS, three user roles, Windows service and installer.

**Not proven on real equipment**

| Area | Tested with |
| --- | --- |
| AXIS License Plate Verifier receiver | Axis's documented format; Anthony's current camera can't run the app |
| CodeProject.AI | Fake server in tests. The real one (2.9.5 with the plate module) was running on Anthony's server; results were never reported |
| Email through smtp2go | Fake mail server; delivery was never confirmed. Since 0.0.58 a mail server with a login must offer encryption |
| Second camera connection when the recording file changes (0.0.58) | ffmpeg test picture; not confirmed with real cameras |
| "AI unavailable" note on alerts (0.0.58) | Fake server in tests |
| Tampering alarm without motion detection (0.0.58) | Unit test |

## Architecture decisions

- **One Rust program; ffmpeg does the video.** Each camera has a worker thread that runs ffmpeg processes. Outgoing HTTP and email go through `curl`, with secrets passed on stdin. The web server is hand-written, one thread per connection.
- **Standard library only, with one exception.** HTTPS (0.0.54) added `rustls`, `rcgen`, `rustls-pemfile` and `p12-keystore`, so a source build now needs crates.io. JSON, database, HTTP, MQTT, ONVIF and NTP code is our own.
- **AI stays outside the program.** CodeProject.AI (local, free) or Plate Recognizer (adds make and model) does recognition. Axis cameras can also push plates and detections. Search reads saved detections only, so motion without AI finds nothing.
- **Storage.** Settings are one JSON file, `irisrs.json`, migrated at startup with automatic backups. The database is append-only `.jsonl` tables held in memory and compacted. There is no SQL.
- **Recordings** go to `<root>\<camera>\<YYYY-MM-DD>\<camera>_<date_time>.mp4`, in 15-minute chunks by default. Video is copied without re-encoding unless rotation, masks, color or a time stamp needs it.
- **UI** is a single embedded file, `src/ui.html`, with no framework or build step.
- **Security.** The server enforces roles in `cmd_role` and `path_role` in `src/web.rs`; anything not listed there needs an administrator. When adding a command, set its role and filter its results by the user's cameras. Passwords and stream URLs are never shown in the UI.
- **Plain HTTP still works on the HTTPS port (8081).** Browsers are redirected; cameras posting events are not.
- **Windows build settings are deliberate.** Rust crashed (`0xc0000005`) on Anthony's PC, so `Cargo.toml` uses `opt-level = 2` without LTO and `.cargo/config.toml` sets a 64 MB compiler stack. Keep functions small. That PC also crashed outright during a build, so faulty hardware was suspected but never confirmed.
- **Changing recording files (0.0.58).** The next recorder starts beside the running one, so files overlap by a few seconds. The old clip gets a `cut` value; joined exports and alert videos stop there, live playback repeats those seconds. A camera that refuses the second connection keeps a short gap for 24 hours.
- **Failed writes (0.0.58).** Settings and rows that can't be saved are logged and tried again every minute (`retry_saves` in `src/services.rs`). A settings file that can't be read stops the start instead of being replaced.

## Releasing

1. Bump `version` in `Cargo.toml` and add a matching `## 0.0.x` section to `CHANGELOG.md` (it becomes the release notes).
2. Open a pull request. Windows builds and tests it without publishing.
3. Merging to `main` publishes the installer and portable zip, and updates the `irisrs-latest` download.

In Claude Code, `/release` goes through these steps.

**Careful**
- A push to `main` publishes only a version that is not out yet. Code merged without a new version is not released; the build then shows a warning. To replace a published version on purpose, or to finish a release that failed halfway, start the build by hand from the Actions tab on `main`.
- `cargo audit` checks the libraries every Monday (`audit.yml`). GitHub stops such timed jobs after 60 days without activity in a public repository.
- Start new branches from `main`; only `main` publishes.

## Next steps

**Do first**
1. On the real server, go through the "Not proven" table for what is in use there. Start with a test email, then play a recording across a file change and look in the log for `did not give a second connection`.
2. If a certificate and key were ever uploaded there as separate files before 0.0.58, replace them: the old key is still in the audit log.
3. Update the server to 0.0.59 when convenient. It matters for exports with files over 512 MB, which had no SHA-256 hash before.

**Known gaps**
- New installs start with `admin`/`admin`, which since 0.0.60 only works on the server itself (`default_login_blocked` in `src/web.rs`).
- Passwords are plain text in `irisrs.json`, because the Blue Iris-style login needs them. Access to the folder is restricted.
- ffmpeg and CodeProject.AI downloads have no checksum check, including the ffmpeg and curl bundled by the GitHub build.
- Clients that keep reading very slowly can still hold web connections (limit 512).
- Cancelling an export waits until the hash of the current file is finished.
- The installer isn't code-signed, so SmartScreen warns.
- Keep port 8081 off the internet; use a VPN.

**Offered, not built**
- Run AI over past alerts, so older events become searchable.
- "Test sound level" button for camera microphones.
- Built-in plate reader without CodeProject.AI.

## Files from this project

Paths are relative to the repository root.

| Path | What it is |
| --- | --- |
| `.github/workflows/irisrs-windows.yml` | Windows build, install tests and release |
| `.github/workflows/audit.yml` | Weekly check of the libraries for known security problems |
| `CLAUDE.md`, `.claude/settings.json`, `.claude/skills/release/SKILL.md` | Rules, compile check and `/release` for Claude Code |
| `HANDOFF.md` | This file |
| `README.md`, `CHANGELOG.md` | User guide, release notes |
| `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `.gitignore` | Build settings |
| `build.cmd`, `make-portable.cmd` | Build and packaging helpers |
| `install-service.cmd`, `uninstall-service.cmd` | Service setup without the installer |
| `installer/irisrs.nsi` | Windows installer script |
| `src/main.rs`, `state.rs`, `config.rs`, `db.rs`, `json.rs`, `util.rs` | Startup, shared state, settings, database, JSON, helpers |
| `src/web.rs`, `http.rs`, `tls.rs`, `ui.html` | Web API and roles, HTTP server and curl client, HTTPS, browser UI |
| `src/camera.rs`, `discovery.rs`, `motion.rs`, `ptz.rs` | Camera workers, search and setup, motion, PTZ |
| `src/recordings.rs`, `export.rs`, `player.html` | Recording search and export, clip export, export player |
| `src/ai.rs`, `cpai.rs`, `lpr.rs`, `lpv.rs`, `search.rs` | AI providers, CodeProject.AI control, plate log, Axis plate and detection receiver, search |
| `src/actions.rs`, `security.rs`, `rtmp.rs`, `ntp.rs` | Alert actions, alarms/cases/audit/evidence, RTMP output, time |
| `src/services.rs`, `winsvc.rs`, `portable.rs` | Schedules and storage clean-up, Windows service, single instance and ffmpeg lookup |
| `docs/*.png` (9) | Screenshots |
