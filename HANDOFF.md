# IrisRS handoff

State of `irisrs/` at version **0.0.57** (`main`, checked at commit `6820030`).
User guide and settings: [README.md](README.md). Every change since 0.0.1: [CHANGELOG.md](CHANGELOG.md).

## Current status

- 0.0.57 is merged and published (PR 26). No IrisRS pull requests are open, and nothing in `irisrs/` on `main` has changed since.
- At this commit it builds and all 19 unit tests pass on Linux. GitHub's Windows run for the 0.0.57 merge also passed: build, install, upgrade, uninstall and service-folder locking.
- Working: live layouts with timeline scrub-back, continuous and motion recording, search and export with a synchronized player, ONVIF and Axis setup from IP + login, PTZ, plate log, object detection, natural-language search, alarms and cases, notifications, RTMP output, live audio, HTTPS, three user roles, Windows service and installer.

**Not proven on real equipment**

| Area | Tested with |
| --- | --- |
| 0.0.57 login and role fixes | Linux only |
| 0.0.57 as a whole | No real cameras |
| AXIS License Plate Verifier receiver | Axis's documented format; Anthony's current camera can't run the app |
| Camera detections (`/axis/event`) | Simulated messages. One real camera event raised an alert on 0.0.46; 0.0.47 then fixed the image-message crash, and a full retest was never reported |
| CodeProject.AI | Fake server in tests. The real one (2.9.5 with the plate module) was running on Anthony's server; results were never reported |
| Email through smtp2go | Fake mail server; delivery was never confirmed |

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

## Releasing

1. Bump `version` in `Cargo.toml` and add a matching `## 0.0.x` section to `CHANGELOG.md` (it becomes the release notes).
2. Open a pull request. Windows builds and tests it without publishing.
3. Merging to `main` publishes the installer and portable zip, and updates the `irisrs-latest` download.

**Careful**
- Any push to `main` that touches `irisrs/` republishes the current version, even for a documentation change such as this file.
- `main` no longer publishes for `add-irisrs`, but that old branch (0.0.56) has its own copy of the workflow. Until it is deleted, a push there would still replace the 0.0.57 download with older code. Start new branches from `main`.
- `irisrs.zip` (built by `package.sh`) was the delivery format up to 0.0.50. The installer and portable zip replaced it from 0.0.51, though the project instructions still describe the old zip.

## Next steps

**Do first**
1. Update the server to 0.0.57, log in again and change `admin`/`admin` if it is still set. If cameras use the Axis receiver, create a new key and paste the new addresses into them.
2. On the real server, check recording, playback, each role and one Axis detection rule, then search "person".
3. Delete the `add-irisrs` branch on GitHub. Everything in it is already in `main`, and both workflows on `main` have stopped using it. `irisrs-vendor.yml` is now run by hand from the Actions tab.

**Known gaps**
- New installs start with `admin`/`admin`; only a warning asks for a change.
- Passwords are plain text in `irisrs.json`, because the Blue Iris-style login needs them. Access to the folder is restricted.
- ffmpeg and CodeProject.AI downloads have no checksum check, including the ffmpeg and curl bundled by the GitHub build.
- The installer isn't code-signed, so SmartScreen warns.
- Keep port 8081 off the internet; use a VPN.

**Offered, not built**
- Run AI over past alerts, so older events become searchable.
- "Test sound level" button for camera microphones.
- Built-in plate reader without CodeProject.AI.

## Files from this project

Paths are relative to the repository root. Everything was created here except the two shared root files.

| Path | What it is |
| --- | --- |
| `README.md` | Shared, modified: the IrisRS entry only |
| `.gitignore` | Shared, modified: added `irisrs/vendor/` |
| `.github/workflows/irisrs-windows.yml` | Windows build, install tests and release |
| `.github/workflows/irisrs-vendor.yml` | Stores crate sources on the `irisrs-vendor` branch |
| `irisrs/HANDOFF.md` | This file |
| `irisrs/README.md`, `irisrs/CHANGELOG.md` | User guide, release notes |
| `irisrs/Cargo.toml`, `irisrs/Cargo.lock`, `irisrs/.cargo/config.toml`, `irisrs/.gitignore` | Build settings |
| `irisrs/build.cmd`, `irisrs/make-portable.cmd`, `irisrs/package.sh` | Build and packaging helpers |
| `irisrs/install-service.cmd`, `irisrs/uninstall-service.cmd` | Service setup without the installer |
| `irisrs/installer/irisrs.nsi` | Windows installer script |
| `irisrs/src/main.rs`, `state.rs`, `config.rs`, `db.rs`, `json.rs`, `util.rs` | Startup, shared state, settings, database, JSON, helpers |
| `irisrs/src/web.rs`, `http.rs`, `tls.rs`, `ui.html` | Web API and roles, HTTP server and curl client, HTTPS, browser UI |
| `irisrs/src/camera.rs`, `discovery.rs`, `motion.rs`, `ptz.rs` | Camera workers, search and setup, motion, PTZ |
| `irisrs/src/recordings.rs`, `export.rs`, `player.html` | Recording search and export, clip export, export player |
| `irisrs/src/ai.rs`, `cpai.rs`, `lpr.rs`, `lpv.rs`, `search.rs` | AI providers, CodeProject.AI control, plate log, Axis plate and detection receiver, search |
| `irisrs/src/actions.rs`, `security.rs`, `rtmp.rs`, `ntp.rs` | Alert actions, alarms/cases/audit/evidence, RTMP output, time |
| `irisrs/src/services.rs`, `winsvc.rs`, `portable.rs` | Schedules and storage clean-up, Windows service, single instance and ffmpeg lookup |
| `irisrs/docs/*.png` (9) | Screenshots |
