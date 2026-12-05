# IrisRS 0.0.15

A video surveillance camera system and network video recorder (NVR) written in Rust, modelled on
Blue Iris 6. It provides motion detection, recording, AI object recognition,
**license plate recognition with a sighting log (plate · time · camera · make · model · color)**,
**natural-language search**, alerts and automation, PTZ, and a web UI with a JSON API.

It has no Rust crate dependencies: only the standard library, plus `ffmpeg` and `curl`
at runtime.

## Quick start (Windows)
1. Install Rust from https://rustup.rs (only needed on the PC where you **build** it).
2. Extract `irisrs.zip` to a folder, for example `C:\irisrs\`, then in that folder run `cargo build --release`.
3. Run `target\release\irisrs.exe`. On first start it creates `irisrs.json` (settings) and `data\` (recordings).
   If ffmpeg isn't found, it downloads a portable copy into the IrisRS folder once, using the curl and tar
   tools that come with Windows 10/11. Nothing is installed system-wide.
4. Open http://localhost:8081 and log in as `admin` / `admin`. Change the password in Settings.

### Running on other computers (portable)
`irisrs.exe` is built with the C runtime included, so it needs no Visual C++ redistributable and no installer.
Run `make-portable.cmd` to create a `portable\` folder containing `irisrs.exe` and `ffmpeg.exe` (plus
your `irisrs.json` if you have one). Copy that folder to any Windows 10/11 PC or USB stick and run `irisrs.exe`.
Rust is only needed on the PC that builds it.

ffmpeg is used for camera streams and video files (RTSP, H.264/H.265, MP4). IrisRS looks for it in
this order: the `ffmpeg` path in settings, next to `irisrs.exe`, a `bin\` sub-folder, the IrisRS
folder, then the system PATH. `irisrs --install-ffmpeg` downloads it manually.

### Only one copy at a time
IrisRS refuses to start a second copy (from any folder) and tells you the running one's address.
The lock is released automatically if IrisRS exits or crashes.

## Running as a Windows service (start with Windows)

1. Build IrisRS (`build.cmd`) and close any IrisRS window that is running.
2. Double-click **`install-service.cmd`** in the IrisRS folder and allow the administrator prompt. It installs the service and starts it.
   - The service is listed as **"IrisRS NVR"** in `services.msc`.
   - It starts automatically with Windows, shortly after boot, before anyone logs in.
   - It keeps running after you log off.
   - Windows restarts it if it stops unexpectedly: after 10 s, then 10 s, then 60 s.
   - A Windows Firewall rule lets other computers reach the web interface.
3. Open the web interface as usual: `http://<server>:8081/`. System settings → General → Windows service shows whether it is running as a service.

- **Updating:** run `build.cmd` from an administrator command prompt. It stops the service, builds, and starts the new version.
- **Removing:** run **`uninstall-service.cmd`**. Settings and recordings are kept.
- **Command line** (administrator): `irisrs.exe --install-service [irisrs.json]`, `--uninstall-service`, `--start-service`, `--stop-service`, `--service-status`.
- **Account:** the service runs as the Local System account.
  - Storage on another computer must use a network path such as `\\nas\cctv`. Mapped drive letters like `Z:` do not exist for services.
  - The NAS share must allow the server's computer account, or change the service's "Log on" account in `services.msc`.

## Updating to a new version
Your settings (`irisrs.json`) and recordings/database (`data\`) are never included in the release
zip, so updating cannot overwrite them.

1. **Stop IrisRS** (close its window or press Ctrl+C). Windows locks a running `.exe`, so the build
   fails with "Access is denied" if it's still running.
2. Extract the new **`irisrs.zip`** (always the same name) into your IrisRS folder, for example
   `C:\irisrs\`, and choose **Replace the files in the destination**. In File Explorer: right-click
   `irisrs.zip` → *Extract All…* → set the folder to `C:\irisrs` → *Extract* → *Replace*. The files sit
   at the top level of the zip, so they land directly in `C:\irisrs\`. PowerShell alternative:
   `Expand-Archive .\irisrs.zip -DestinationPath C:\irisrs -Force`
3. `cargo build --release`
4. Run it as before: `target\release\irisrs.exe`

On first start, the new version upgrades `irisrs.json` automatically. It adds any new settings
with their default values, keeps all of your values, and saves a backup of the old file as
`irisrs.json.v<old version>.bak`. The console lists what was added. If `irisrs.json` is ever not
valid JSON, IrisRS saves a copy and stops instead of replacing it.

## Backing up, moving or copying settings
- **Settings → Export configuration** downloads everything (cameras, users, AI, alarms, layouts…)
  as one JSON file. Use *Export without passwords* to share it safely.
- **Settings → Import configuration…**: *Replace everything* (restore a backup, or move to a new PC)
  or *Merge* (add or update cameras, groups and layouts from another server). Passwords left as `********` are
  kept from your current configuration.
- A backup is made automatically before every import, restore and edit, and you can restore any
  backup from the Backups list in Settings.
- Command line: `irisrs --export-config my-settings.json` and `irisrs --import-config my-settings.json [--merge]`.

## Configuring a camera
**Configuration → Camera settings**: pick a camera on the left, then use the tabs: Identity (name,
groups, device info and MAC read from the camera), Properties (address, ports, login, HTTPS), Video
(which stream is used for recording and for live view, and the camera's own resolution, frame rate,
bit rate and key-frame interval over ONVIF), Recording (inherit or custom, mode, cleanup days, audio,
pre-event time, manual length, schedule), Video analytics (motion, drawn zones, AI and plates,
alarms), Privacy protection (drawn masks), Color and Hardware (PTZ, rotation, tampering and dark-image
alarms). Press **Apply**.

System-wide options are under **Configuration → System settings**, split into sections.

## Recordings
- **Where**: System settings → Storage & recording → **Recordings root folder** (📁 Browse… to pick a
  drive/folder). Default: `C:\irisrs_recordings\`.
- **Find a time**: on the Live page, select a tile and press **📅 Go to time** for a calendar (days with
  recordings in green) and an hour-by-hour bar. Click a time to play it, or drag the timeline under the tile.
- Saved as `<recordings folder>\<camera>\<YYYY-MM-DD>\<camera>_<YYYY-MM-DD_HH-MM-SS>.mp4`, split into
  chunks (default 15 minutes, aligned to the clock, with a new file at midnight).
- **Settings → Where recordings are saved**: choose the folders (another disk or a network share is fine),
  size limits, how long to keep recordings, and the chunk length.
- **Recordings** page: choose a date/time range and cameras, search, play or download any chunk, and
  **export the results** as a ZIP containing either one continuous video per camera trimmed to the range,
  or the original chunks in camera/date folders. Each ZIP includes `manifest.csv` with SHA-256 hashes.

## Adding a camera
**Configuration → Cameras → ＋ Add camera**: enter the **IP address**, **username** and **password**
(and the HTTP port / HTTPS if not the default), then press **Add**. IrisRS identifies the camera
(ONVIF, Axis VAPIX, or known brand stream patterns), picks the recording and live streams, sets the
camera's stream quality to your defaults, reads its model/MAC, configures PTZ, names it, tests it and
starts recording.

Or press **Search network for cameras**, enter the login once, and click **＋ Add** next to each
camera (or **Add all new cameras**).

Default stream quality (resolution, frame rate, key-frame interval, bit rate) is set in **System
settings → Camera defaults**. Each camera can be changed afterwards in **Camera settings → Video**.
"Advanced…" in the dialog still lets you enter stream URLs by hand.

## AI / license plates
- **Local, free**: install CodeProject.AI Server with the *Object Detection (YOLO)* and *ALPR* modules,
  then set `"ai": {"provider":"codeproject","url":"http://127.0.0.1:32168"}`.
- **Make/model/color**: use Plate Recognizer: `"provider":"platerecognizer","token":"…","regions":"us-tx","mmc":true`.
- Test a provider with `irisrs --analyze some_car.jpg`.

## Search examples
`red truck yesterday` · `person with a dog last night` · `white toyota after 5pm` · `plate ABC*` · `animals this week`

See **CHANGELOG.md** for the full feature list and release notes.

## Axis cameras
```json
{ "short": "gate", "name": "AXIS Gate", "type": "axis", "url": "",
  "host": "192.168.1.60", "user": "root", "pass": "secret",
  "main_params": "videocodec=h264&resolution=1920x1080&fps=15",
  "ptz": { "type": "axis", "speed": 50, "pulse_ms": 400 } }
```
- Fill this in automatically: `POST /json {"cmd":"axisprobe","host":"192.168.1.60","user":"root","pass":"secret"}`.
- To trigger from the camera's own analytics or from AXIS License Plate Verifier, add an HTTP recipient in the camera
  pointing to `http://<irisrs-pc>:8081/api/event/gate` with an IrisRS user and password.

## Enterprise features (0.0.3)
Alarms with priorities and procedures · bookmarks · audit trail · health dashboard and counting stats ·
cases with chain of custody · signed, verifiable evidence export · privacy masking (black or blur) ·
hotlist CSV import · visual tracking between neighboring cameras · floor-plan maps · federation of
multiple IrisRS servers · mirrored (redundant) recording. See CHANGELOG.md for configuration details.
