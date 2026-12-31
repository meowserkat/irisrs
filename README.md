# IrisRS

IrisRS is a security camera recorder (NVR) for Windows that you use from your web browser. It records
your IP cameras, detects motion, people and vehicles, **reads license plates** (plate, time, camera,
make, model and color), lets you **search in plain English** ("red truck yesterday"), and plays back
any moment on a timeline. It works with ONVIF cameras and most brands (Axis, Hikvision, Dahua/Amcrest,
Reolink, Uniview, Hanwha, Tapo and more).

![Live view](docs/live.png)

## Install (Windows 10, 11 or Windows Server)

1. **Download** the installer: **[IrisRS-Setup.exe](https://github.com/meowserkat/irisrs/releases/download/irisrs-latest/IrisRS-Setup.exe)**
   (this link always gives the newest version).
2. **Double-click** `IrisRS-Setup.exe` and click through it.
   If Windows shows "Windows protected your PC", click **More info → Run anyway** (the installer is not code-signed).
3. **Open** <https://localhost:8081/> in your browser. Your browser warns about the certificate the
   first time: click **Advanced → Continue**. Log in as **admin** with password **admin**.
   This first login only works on the server itself.
4. **Change the admin password** in System settings → Users. Until you do, nobody can log in from
   another computer.

That's it. IrisRS runs in the background as a Windows service, starts automatically with Windows
(even when nobody is logged in), and restarts itself if it ever stops. ffmpeg and everything else it
needs are included; there is nothing else to install.

From another computer, open `https://<this computer's name or IP address>:8081/`.

## Add your cameras

1. Go to **Configuration → Cameras** and click **Search network for cameras**.
2. Type your cameras' username and password once, then click **＋ Add** next to each camera
   (or **Add all new cameras**).
3. A camera that doesn't show up: click **＋ Add camera**, type its IP address, username and password, and click **Add**.

IrisRS works out the camera's video streams, names it, tests it and starts recording.
Each camera's settings (recording, motion zones, AI and plates, privacy masks, PTZ) are under
**Configuration → Camera settings**.

## Users and roles

Add people in **System settings → Users & access**, give each a password and pick a role:

| Role | Can do |
| --- | --- |
| **Administrator** | Everything: cameras, PTZ, recording, settings, users, logs, deleting |
| **Review and download** | Live view, playback, search, plates, alarms, cases and downloads |
| **View only** | Live view and map |

Each user only sees the menus their role allows. **Log out** is at the top right.
The **Log** and **Audit** pages have an **Export to text file** button.

## Upgrade

Download the newest [IrisRS-Setup.exe](https://github.com/meowserkat/irisrs/releases/download/irisrs-latest/IrisRS-Setup.exe)
and run it over the old version. Your settings, cameras, users and recordings are kept.
Every version and its release notes are on the [Releases page](https://github.com/meowserkat/irisrs/releases?q=irisrs).

## Uninstall

**Settings → Apps → IrisRS NVR → Uninstall** (or Start menu → IrisRS → Uninstall IrisRS).
It asks whether to keep your settings. Recordings are never deleted.

## Where things are

| What | Where |
| --- | --- |
| Program | `C:\Program Files\IrisRS` |
| Settings, users, database | `C:\ProgramData\IrisRS` (readable only by administrators) |
| Recordings | `C:\irisrs_recordings` by default. Change it in System settings → Storage. |
| Web interface | `https://localhost:8081/` (port and HTTPS in System settings → General) |

To store recordings on a NAS, use a network path such as `\\nas\cctv`, not a mapped drive letter like `Z:`
(Windows services can't see mapped drives). The NAS share must allow the server's computer account.

## Portable version (no installer)

Download [IrisRS-Portable.zip](https://github.com/meowserkat/irisrs/releases/download/irisrs-latest/IrisRS-Portable.zip),
extract it to any folder (or a USB stick), and double-click `irisrs.exe`, then open <https://localhost:8081/>.
Settings are kept next to it; recordings go to `C:\irisrs_recordings` unless you choose another folder.
It runs only while its window is open. Only one copy of IrisRS runs at a time.

## Getting help

- **Log** page in the web interface: shows camera connection errors in plain words (wrong password, wrong address, no stream).
- **A camera stays offline**: check its address and login with the **Test** button on the Cameras page.
- **Can't open the web page from another computer**: the installer adds a Windows Firewall rule for port 8081.
  Check that any other firewall allows it too.
- **Forgot the admin password**: stop the service (`services.msc` → IrisRS NVR → Stop), open
  `C:\ProgramData\IrisRS\irisrs.json` in Notepad as administrator, set the admin user's `"password"`, save, and start the service again.

## Security notes

- The default **admin / admin** login only works on the server itself. Change it straight away, and give other people their own users
  (each with a role, and optionally limited to some cameras or to your local network).
- If you install the service from your own folder, use one with `irisrs` in its name, such as `C:\irisrs`. Installing
  the service then blocks other Windows users from opening or changing it.
- Ten wrong passwords from one address block that address for 10 minutes.
- The web interface uses HTTPS. To get rid of the browser warning, upload a certificate for the server's name
  in System settings → General → HTTPS.
- Behind a reverse proxy or tunnel, don't use "No login needed on the local network" or "Local network only". IrisRS
  recognises visitors that come through a proxy by headers such as `X-Forwarded-For`, but not every proxy adds them.
- Don't forward port 8081 from your router to the internet. For remote viewing, use a VPN
  (for example WireGuard or Tailscale).

## Build from source (developers)

You only need this to change the code. Install [Rust](https://rustup.rs), then:

```
cargo build --release
target\release\irisrs.exe
```

ffmpeg must be next to `irisrs.exe`, on the PATH, or downloaded with `irisrs --install-ffmpeg`.
Pull requests are built and tested on Windows. Every push to `main` builds and tests too, and publishes the installer when the version is new
(`.github/workflows/irisrs-windows.yml`).

Command line (administrator): `irisrs.exe --install-service [irisrs.json]`, `--uninstall-service`,
`--start-service`, `--stop-service`, `--service-status`, `--export-config file.json`,
`--import-config file.json [--merge]`, `--version`.

---

# Reference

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
