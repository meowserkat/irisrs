# IrisRS Release Notes

All notable changes are recorded here. Versions follow semantic versioning (MAJOR.MINOR.PATCH).
Every release lists **Added**, **Changed**, **Fixed** and **Known limitations** so nothing is undocumented.

---

## 0.0.60

### Security fixes
- **The default login admin / admin now only works on the server itself**, at `https://localhost:8081/`. Before, anyone who could reach the page of a new install could take it over. **If you still use that password, log in on the server and change it**; until then, other computers, and programs that log in from them, are refused. Nothing changes for other passwords.
- **Visitors that come through a reverse proxy or tunnel no longer count as "on the local network".** With "No login needed on the local network" on, they became administrators, and "local network only" users could log in from outside. IrisRS recognises them by the headers a proxy adds, such as `X-Forwarded-For`. **A proxy that adds none can't be recognised**, so don't combine either setting with one.
- **A search for a plate with many `*` could crash or freeze IrisRS**, on the Plates page and in Search. Plate searches longer than 64 characters now find nothing, and only the first 200 characters of a search text are used.
- **Web page scripts.** A crafted link to the single-camera window, or a crafted bookmark, could run code in the browser of the person who opened it, with that person's rights.
- **Camera addresses.** A hostile device could answer with something other than a network stream and so make ffmpeg open or write files on the server. When a camera is added, only `rtsp`, `rtsps`, `http` and `https` addresses are now accepted from it. An address you type in yourself is not limited.
- **Other Windows users on the server:**
  - The storage clean-up could be pointed at other folders with a link (junction) and then deleted files there. In a linked storage folder it now only removes files from IrisRS's own list of recordings, and writes a message to the log about the rest.
  - A first installation stops if the settings or program folder is a link, or is below one. An upgrade shows a warning and goes on, so recording isn't interrupted.
  - The installation warns when a folder above the IrisRS folder can be renamed by other Windows users, for example `C:\tools` for `C:\tools\irisrs`.

### Known limitations
- If you use a link for a storage folder on purpose, old snapshots and other files that aren't in the list of recordings stay there. Choose the real folder in System settings instead.

---

## 0.0.59

### Fixed
- **Large exports had no SHA-256 hash.** Files over 512 MB had an empty value in `manifest.csv`. Every file now has one. If a file can't be read for it, the export fails with a message.

### Changed
- Removed unused code: the old `package.sh`, the library-copy job on GitHub, and the `embedding_url` setting, which did nothing.

### Known limitations
- Cancel takes effect only after the hash of the current file is finished, which can take a while for very large files.

---

## 0.0.58

### Security fixes
- **The HTTPS private key was written to the audit log** when a certificate was uploaded as separate files. Uploaded keys, certificates and files are no longer logged, and entries over 4 KB are shortened. Old entries are not changed: **if you uploaded a certificate and key this way, replace that certificate**, because the key is still in `data/db/audit.jsonl` and in earlier audit exports.
- **A password could become `********`** after renaming a user, or after importing settings without passwords. Saving or importing is now refused, with the user's name, until a password is entered. If a user already has that password, saving in System settings asks for a new one.
- **Email passwords are only sent encrypted.** With a user name set, `smtp://` servers must now offer encryption (STARTTLS). **A mail server with a login but no encryption no longer works**; remove the user name if it accepts mail without login.

### Fixed
- **Alerts were cancelled when the AI server didn't answer.** They are now confirmed with the note "AI unavailable", so alert actions still run.
- **A settings file that couldn't be read was replaced by the defaults** (login admin / admin). IrisRS now creates defaults only when there is no file. Otherwise it stops and leaves the file unchanged.
- **One damaged line in a database file lost every row after it.** Only the damaged line is skipped now, and a copy of the file is kept as `<name>.jsonl.broken-<time>`. If a database file can't be read at all, IrisRS stops instead of starting empty.
- **Cases older than 30 days couldn't be exported**, because their pictures had been deleted. Pictures used by cases and bookmarks are kept. If a file is missing anyway, the export continues and lists it under `missing`, also in the manifest.
- **Recordings could be overwritten in the hour that repeats when the clocks go back.** The second file now gets `_2` in its name. Snapshots too.
- **Protected recordings could be forgotten and then deleted** once the list of recordings passed about 200,000 entries. The limit is now 5 million.
- **Missing seconds between recording files.** The new file's recorder now starts before the old one stops. For a few seconds the camera therefore gets a second recording connection. If it refuses, IrisRS writes that to the log and works as before for 24 hours.
- **The tampering alarm** now also works with motion detection off, and "Minimum duration" is used as set. It was cut to 5 seconds before, so with the default of 20 seconds the alarm comes later than it did.
- **Failed file moves and deletes** no longer change the list of recordings, so existing video doesn't disappear from playback.
- **Failed saves are reported.** When settings can't be saved, the page says so. Settings and records that couldn't be saved are logged and saved again as soon as it works.
- Two quick changes to the same record could be saved in the wrong order, so the older one came back after a restart.
- An export could hang when ffmpeg reported many errors.
- Clients that stop reading are disconnected after 30 seconds. Many of them could block the web page.

### Known limitations
- Pictures and records lost before this version can't be brought back.

---

## 0.0.57

### Security fixes
- **Session IDs and keys on Windows** came from a time-based generator that isn't meant for security. Session IDs, the camera receiver key and the evidence signing key now come from Windows' secure random source.
  - **Evidence packages** are signed with a new key (`data/db/evidence-v2.key`). Packages exported before this version can still be verified; the result then shows `signed_with_old_key`. Keep `evidence.key` for that.
  - **The camera receiver key you already have is kept**, so cameras keep working. If you use the Axis receiver, create a new key in System settings → AI & license plates and paste the new address into the cameras.
- **Malformed requests could stop IrisRS.** Someone who wasn't logged in could send deeply nested JSON that crashed the program and stopped recording. Nesting is now limited to 64 levels for requests and 200 for files.
- **Windows service folder.** When the service runs from a folder such as `C:\irisrs`, every Windows user of the computer could usually change its program or settings and so gain full system rights.
  - Installing the service, or running the setup program, now restricts the IrisRS folder to the service, administrators and the person installing. Other Windows users can no longer open it.
  - Only folders with `irisrs` in their name are restricted. For any other folder, the installer shows a warning instead.
  - Setup takes over an old `\irisrs\irisrs.json` only if it belongs to an administrator or the person installing. Otherwise it is left unused (renamed to `irisrs.other-user.json` if the program is in the same folder), and the installer says so.
- **Users limited to some cameras:**
  - A recordings search or export that named only cameras they can't see returned details of every camera's recordings, or exported all of their own cameras. It now returns nothing.
  - They could open and change every case. They now see only the cases they made and cases whose evidence is all from their cameras, and can only add evidence from their cameras.
  - The known-plates list and plate pictures now cover only plates read by their cameras, with the counts and times of those reads.
  - Pictures of a camera whose name starts the same way as one of theirs (`front` and `front_door`) are no longer shown.
- **Export list:** users who aren't administrators see only their own exports.
- **Changing a password logs that user out everywhere.** Whoever saves the settings stays logged in.
- **Camera names and stream addresses in page buttons** are now fully escaped, so text sent by a camera can't run as a script.

### Fixed
- **Setup didn't keep old settings.** It created an empty settings file before looking for the ones an earlier version used, so an existing `\irisrs\irisrs.json`, or the settings of an already installed service, was ignored. It now looks first.
- Users limited to some cameras can download their own exports of several cameras.

### Changed
- The automatic build also builds and tests pull requests on Windows, without publishing them.

### Known limitations
- Everyone has to log in again after this update.
- Restricting a folder can't undo changes someone made to it before. If other people use the computer, replace the program files with a fresh download.
- If recordings are stored in the IrisRS folder, the first install of the service takes longer, because the access of every file is reset.
- A new install still starts with `admin` / `admin` and shows the red warning until it is changed.
- Passwords are still stored as plain text in `irisrs.json`.

## 0.0.56

### User roles
- Every user now has a role, chosen in **System settings → Users & access**:
  - **Administrator:** everything, including cameras, PTZ, manual recording, settings, users, the log and audit trail, and deleting.
  - **Review and download:** live view and map, plus playback, recordings, clips, alerts, alarms, plates, search, bookmarks, cases and downloads.
  - **View only:** live view and map, with sound and motion pop-ups. No playback or downloads.
- Menus and buttons a user may not use are hidden, and the server refuses those requests too.
- **Existing users:** administrators stay administrators. Everyone else becomes **Review and download**, so they keep their access to recordings. Unlike before, they can no longer move PTZ cameras, start manual recording, take snapshots or trigger alerts.
- New users start as **View only**.
- Settings can't be saved without at least one administrator.

### Added
- **Log out** button at the top right, next to your user name and role.
- **Export to text file** on the Log and Audit pages. The file holds every stored entry, not only the newest 500 shown on screen.

### Changed
- Times in the web interface are always **24-hour** (`2026-12-22 18:24:43`). The Log page also shows milliseconds, like the console window. The console format is unchanged.
- The live view now fits the browser window without scrolling, including when the warning bar or a second row of buttons is showing.
- When the web port is already taken, the error now says so and what to check.

### Known limitations
- The date and time pickers (Recordings search, Go to time) are drawn by the browser and follow the computer's own 12/24-hour setting.
- Log entries written before this version show `.000` milliseconds.

## 0.0.55

### Security fixes
- **Cross-site request protection.** Another web site open in the same browser could send commands to IrisRS using the browser's saved login (session cookie, remembered password, or "no login on the local network"), for example to turn the shield off or read the settings. Requests from other sites now have to carry their own session or user name and password. The session cookie is also marked `SameSite=Strict` (and `Secure` over HTTPS).
- **No more open cross-origin access.** Every answer used to include `Access-Control-Allow-Origin: *`, so with "no login on the local network" switched on, any web page a local user visited could read the configuration export, including camera passwords. That header is gone.
- **Password guessing is limited.** After 10 wrong passwords from one address within 10 minutes, that address is refused for 10 minutes and the log says so. This covers the login page, Basic logins and `user=`/`pw=` in addresses. Password checks now take the same time whether the password is nearly right or completely wrong.
- **Login challenge flood.** Each unanswered login challenge was kept for 7 days, so a script could fill the server's memory. Unanswered challenges now expire after 2 minutes, and the number of sessions is capped.
- **Request size limits.** The web server now refuses request and header lines over 16 KB, more than 100 headers, and bodies over 64 MB (with "413 Payload Too Large"), and reads bodies as they arrive instead of reserving the announced size first. At most 512 connections are served at once. Before, one connection could make IrisRS reserve 64 MB, or grow a header line without limit.
- **Names in addresses are checked.** Camera and file names in `/image`, `/mjpg`, `/audio`, `/frame`, `/playback`, `/thumb` and `/sound` may only contain letters, digits, space, `-`, `_` and `.`. On Windows, `/image/..%5C..%5Csomefile` could read other `.jpg` files on the disk.
- **Users limited to some cameras** could still see other cameras' plates (list and `plates.csv`), detected objects, bookmarks, search results and thumbnails, push events to any camera, change alarms, flag clips, and cancel or delete other people's exports. All of these now follow the user's camera list, and exports can only be cancelled or deleted by an administrator or the user who made them.
- **Passwords no longer appear in the process list.** Camera logins, API keys, federation logins and the mail server password were passed to curl on its command line, where any program on the computer could read them. They are now handed to curl privately on its standard input.
- **Outgoing requests are limited to http:// and https://**, including redirects, so a configured or typed `file://` or other address can't make curl read local files. Form fields are sent with `--form-string`, so a value starting with `@` can't attach a file.
- **Email header injection.** Line breaks in the subject, To or From (for example from a camera name or plate text) could add extra mail headers. They are now replaced with spaces.
- **Spreadsheet formula injection in `plates.csv`.** Plate text can come from outside (cameras, plate readers). Cells are now quoted, and values starting with `=`, `+`, `-` or `@` are prefixed with `'` so Excel never runs them as formulas.
- **Settings folder locked down.** `C:\ProgramData\IrisRS` holds camera and user passwords and the HTTPS private key, and every user of the computer could read it. The setup program now restricts it to the service (Local System) and administrators.
- **Default password warning.** While the `admin` user still has the password `admin`, administrators see a red bar at the top of every page with a link to change it.
- Extra browser protection headers on every answer: `X-Frame-Options: SAMEORIGIN` (no clickjacking in frames), `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer` (session ids in addresses aren't passed to other sites).
- Header values can no longer contain line breaks (file names in downloads are cleaned).
- The "play sound" action quotes the file name safely for PowerShell.

### Bug fixes
- **Video seeking (Range requests):** a range starting past the end of a file produced a broken answer, and "last N bytes" ranges (`bytes=-500`) returned the start of the file instead. Both now work, and impossible ranges get "416 Range Not Satisfiable".
- **Slow start-up with a large database:** loading each table compared every line against every row loaded so far, so a busy server with hundreds of thousands of motion or plate records could take minutes to start. Loading is now a single pass, and finding a record by id uses a binary search instead of a full scan.
- **Database files grew forever:** every update (for example a recording being finished) added a line, and files were only rewritten when a table was full. A table is now compacted once its superseded lines outnumber its live rows, and the rewrite is buffered and flushed to disk before it replaces the old file.
- **Settings could be lost in a power cut:** `irisrs.json` is now flushed to disk before it replaces the old file, so a crash can't leave an empty or half-written settings file that stops IrisRS from starting.

### Faster and lighter
- **Settings are shared instead of copied.** Reading the configuration used to copy the whole thing (every camera, user and layout) each time; the camera threads and web pages do that many times a second. It is now shared, and only copied when something changes.
- **Storage use is counted at most once a minute.** The status bar asked every 3 seconds, in every open browser, and each time IrisRS listed every recording file on the disk. Changing storage settings or running housekeeping still counts right away.
- **Federated servers are asked at most every 10 seconds** for their camera list, instead of on every refresh of every browser (each refresh could wait up to 4 seconds per server).
- **The web page is cached by the browser** until the next version (ETag / 304), instead of downloading 216 KB on every visit.
- **Motion detection does less work per frame:** each 4×4 block is counted once per frame and each zone's blocks are worked out when the camera starts, instead of scanning every pixel once per zone.

### Downloads and instructions
- **One link for the newest version:** every release also updates `irisrs-latest`, so
  `https://github.com/meowserkat/irisrs/releases/download/irisrs-latest/IrisRS-Setup.exe` always downloads the newest setup program.
- **Portable zip** (`IrisRS-Portable-<version>.zip`) with every release: `irisrs.exe`, ffmpeg and curl, to run from any folder without installing.
- Release notes on GitHub now come from this changelog, with install steps at the top.
- **README rewritten** as a short step-by-step guide: download, install, log in, add cameras, upgrade, uninstall, where files are, help and security notes. The detailed reference follows below it.

### Known limitations
- Passwords are still stored as plain text in `irisrs.json`, because the Blue Iris-compatible login needs them; the folder is now readable only by administrators.
- Users who reach IrisRS through a reverse proxy on another host name must make the proxy pass the original `Host` or `X-Forwarded-Host`, or browser commands are treated as coming from another site.
- If the service's "Log on" account was changed from Local System, give that account access to `C:\ProgramData\IrisRS` again after upgrading.

## 0.0.54

### HTTPS web interface
- The web interface now uses **HTTPS** by default, on the same port as before (8081).
  - On first start IrisRS makes a **self-signed certificate** for this computer's name, `localhost` and its IP address, valid for 10 years.
  - Browsers warn about a self-signed certificate once; click *Advanced → Continue*.
- **Upload your own certificate** in System settings → General → HTTPS. It takes effect immediately, with no restart.
  - Accepts a **.pfx / .p12** file with its password (a Windows certificate export), or a **PEM certificate** (with intermediate certificates appended) plus its **private key**.
  - The certificate is checked before it is used: a wrong password or a key that doesn't match the certificate is refused, and the working certificate stays. The previous certificate is kept as `data/tls/cert.previous.pem`.
  - The settings page shows the certificate's name, issuer, alternative names and expiry date. The log warns 30 days before it expires.
  - **↻ Create a new self-signed certificate**, for example after the server's name or IP address changes.
- **Plain http://:** browsers that open a plain `http://` address are redirected to `https://` on the same port.
  - Cameras and scripts that post events over plain HTTP keep working, for example `/axis/event`, license plate events and the JSON API.
  - Both the redirect and HTTPS can be switched off.
- Links in notification emails use `https://` when HTTPS is on.
- Uses rustls, a pure-Rust TLS library, with TLS 1.2 and 1.3.
  - IrisRS's first external crates: rustls, rcgen (self-signed certificates), rustls-pemfile and p12-keystore.
  - The setup program is still a single download with nothing else to install.

## 0.0.53

### Setup program fixes
- **Installing over a previous version failed** with "The IrisRS service could not be installed or started (code 1)".
  - The old service was deleted and created again straight away, which Windows refuses while anything still has the service open.
  - The existing service is now updated in place: stopped, waited for, pointed at the new program, then started.
  - A brand-new service waits for Windows to finish removing an old one before it is created.
- **Upgrading keeps your existing settings.** If the service already used a settings file, for example `D:\irisrs\irisrs.json` from `install-service.cmd`, the upgraded service keeps using it, so cameras, users and the database stay.
  - On a first install, an existing `\irisrs\irisrs.json` on any drive (C: to Z:) is used instead of starting with empty settings.
- The automatic build now also test-installs over a running install and checks that the service and web interface come back.

## 0.0.52

### Fixes
- **Changing the recordings drive or folder didn't take effect.** On the Storage settings page, the green **Save** button at the bottom saved the whole settings page and ignored the storage form.
  - If you had already saved the storage form with its own button, the bottom Save put the old folders, such as `C:\irisrs_recordings`, back.
  - The bottom Save now saves the storage form, and the settings page no longer holds an old copy of the folders.
- **A folder change now applies straight away.** Cameras that are recording finish the current piece and continue in the new folder within a few seconds. Before, they waited until the piece ended, up to 15 minutes later. Recordings already on the old drive stay there and remain searchable.

## 0.0.51

### Windows setup program
- **IrisRS-Setup-<version>.exe** is a single download that installs IrisRS on a Windows server with nothing else installed: no Rust, no build tools, no ffmpeg or curl needed.
  - Installs to `C:\Program Files\IrisRS`, with `ffmpeg.exe` and `curl.exe` bundled.
  - Settings and the database go to `C:\ProgramData\IrisRS`. Recordings go to `C:\irisrs_recordings` by default.
  - Registers and starts the **"IrisRS NVR"** Windows service, set to start automatically with Windows and restart on failure, and adds a firewall rule for the web interface.
  - Adds Start menu shortcuts: web interface, settings folder, uninstall.
  - Listed in **Apps & features** with an uninstaller.
    - The uninstaller removes the service, firewall rule and program.
    - It asks whether to also delete the settings and database; the default is to keep them.
    - Recordings are never deleted.
  - **Upgrading:** run a newer setup program. It stops the service, replaces the program and starts it again; settings and recordings are kept.
  - Silent install and uninstall for scripted installs: `IrisRS-Setup-<version>.exe /S`, `uninstall.exe /S`.
- The setup program is built automatically on GitHub's Windows build machines. Each build is test-installed there first: the service must start, the web interface must answer, a stop/start must work, and the uninstall must work. Builds are published as GitHub releases.
- When run as a service with a settings file in another folder, IrisRS keeps its `data` folder next to the settings file.

## 0.0.50

### Windows service
- IrisRS can run as a **Windows service** that starts automatically with Windows Server, before anyone logs in, and keeps running after you log off.
  - **`install-service.cmd`**: asks for administrator rights, closes a running IrisRS window, installs the service as "IrisRS NVR" and starts it.
    - The service is set to automatic (delayed) start.
    - It restarts automatically on failure: after 10 s, then 10 s, then 60 s.
    - A Windows Firewall rule is added for the web interface.
  - **`uninstall-service.cmd`** removes the service and its firewall rule. Settings and recordings are kept.
  - Command line: `--install-service [config.json]`, `--uninstall-service`, `--start-service`, `--stop-service`, `--service-status`.
  - The service works in the IrisRS folder and uses the settings file chosen at install time.
  - A normal Windows stop or shutdown stops recordings and RTMP streams cleanly.
- `build.cmd` stops the service before building, because a running program can't be replaced, then starts the new version.
- System settings → General → **Windows service** shows whether IrisRS is running as a service.
- On Windows, ffmpeg processes now always end together with IrisRS. Before, closing the IrisRS window or a crash could leave ffmpeg running and holding cameras or files.

## 0.0.49

### Synchronized export player
- Every export ZIP now includes **player.html**, a player that plays all the exported cameras side by side, in sync. It needs no install; extract the ZIP and double-click `player.html` to open it in Edge, Chrome or Firefox.
- Works with both export types:
  - *one video per camera*: a gap in a recording keeps the other cameras in the right place.
  - *original chunks*: the player switches from file to file automatically.
- **Timeline**: shows where each camera has video. Click anywhere on it to jump to that time.
- **Controls**: play/pause, ±10 s, frame step, speed 0.25×–8×, and the date and time in the IrisRS server's time zone.
- **Missing video**: a camera with no video at that moment shows *no recording at this time*.
- **Enlarge**: click a camera to enlarge it (and hear its audio); click it again or press Esc to go back to the grid.
- **Keys**: Space plays/pauses, ←/→ jump 5 s, , and . step one frame.
- **📷 Snapshot** saves a PNG with the camera name and time burned in.
- **Requirements**:
  - The videos must be extracted next to `player.html`; it can't play them inside a ZIP viewer.
  - H.265 cameras only play in browsers with HEVC support, such as Edge or Safari.

## 0.0.48

### Exports
- The **Exports** section now sits above the search results on the Recordings page, and the page scrolls to it when you start an export.
- A running export shows a **progress bar with a percentage**, which follows ffmpeg's progress through the video. Creating the ZIP is the last 5 %.
- **✖ Cancel** stops a running export straight away, kills ffmpeg and removes the partial files. The export is then marked *cancelled*.
- **🗑 Delete** removes an export's ZIP, its folder and its entry.
- Finished, failed and cancelled exports are **deleted automatically after 12 hours**.
  - Change the time in the box above the list; 0 keeps exports until you delete them. The setting is `exports_keep_hours`.
  - Each export shows when it will be deleted.

### Time
- **Time source** (System settings → General → Time):
  - *This computer's clock* is the default.
  - *NTP time servers* uses a comma-separated list, for example `pool.ntp.org, time.windows.com`. The servers are checked every 15 minutes (configurable).
  - With NTP, IrisRS corrects its own clock by the measured offset; recordings, timestamps and logs all use the corrected time. The Windows clock itself is not changed.
  - The log warns when the computer's clock is more than 2 s off.
  - **Sync now** and **Test servers** buttons, plus live status: offset, round trip, stratum and last check.
- **Time server for cameras**: IrisRS can answer NTP (SNTP) requests on UDP port 123, so cameras without internet access keep the same time as the recordings.
  - It is off by default. The listen address and port are configurable.
  - The status shows the number of requests answered and the last camera that asked.
  - If port 123 is busy (usually the Windows Time service), the error explains how to stop that service.
- Axis cameras get a **🕒 Use IrisRS as the camera's time server** button (Camera settings → Video → Camera clock). It sets the camera to NTP using this computer's address toward that camera.

## 0.0.47 — 2026-11-28

### Fixed
- **Crash on camera messages carrying an image** (Axis "Send images through HTTP"). The URL/form decoder (`util::url_decode`) sliced text at byte positions and panicked when a `%` was followed by a multi-byte character, so the request was dropped without an answer. It now decodes byte by byte, with a unit test. The camera-event receiver also only reads form fields from form-encoded bodies.
- **Camera detections no longer separate from the alert they caused:** when a detection raises a new alert, IrisRS now waits up to 6 s (was 3 s) for it, so the detection is attached to that alert.

### Changed
- **Pictures sent by the camera are used:** with "Send images through HTTP", the camera's JPEG becomes the detection's picture, and the alert's snapshot when the event created the alert.
- **Clearer unknown-camera message:** an event with an unknown `camera=` name (for example the placeholder `CAMERA`) that can't be matched by address is logged and shown in Camera detections, with the list of valid camera names.

## 0.0.46 — 2026-11-28

### Fixed
- **Camera couldn't reach the receiver address** ("Failed to connect to 172.30.1.106:8081"). On a server with several networks (LAN, camera network, VPN or remote access), IrisRS showed the address of the network used to reach the internet, which the cameras may not be able to reach. System settings → AI & license plates → Camera detections now lists a ready-made address **for each camera**, using the server address on the network that camera is on (`discovery::ip_toward`). `lpvinfo` returns `cameras:[{camera, name, camera_ip, server_ip, event_url, lpv_url}]`.
- The page reminds you to allow the port in Windows Firewall if the camera still can't connect.

## 0.0.45 — 2026-11-28

### Added
- **Camera detections receiver** (`/axis/event`). Cameras that recognise objects themselves (AXIS Object Analytics, or any camera that can call a URL on an event) send what they saw, and it becomes searchable in Investigation → Search.
  - **Camera rule:** condition = Object Analytics scenario; action = "Send notification through HTTP" to `http://<irisrs>:<port>/axis/event?key=<key>&camera=<short>&label=person`. One rule per object type.
  - **Authentication:** the same private key as the AXIS plate receiver, in the URL or as `Authorization: Bearer`. The camera is matched by `&camera=` or by IP address.
  - **Formats:** GET or POST (query string, form or JSON).
  - **Labels:** human → person, vehicle → car, and also animal, cat, dog, truck, bus, bicycle, motorcycle, licenseplate.
  - **Linking to alerts:** detections attach to the camera's current alert, or a new alert is raised. The alert's memo shows "person (camera)", and the alert counts as confirmed. Repeated events for the same object in one alert are recorded once. "Ended" events (`state=0/inactive`) are ignored.
  - Setup instructions, a ready-to-copy address and activity are shown in System settings → AI & license plates → Camera detections.
- **Alert video download:** a ⬇ button on every alert (Investigation → Alerts) and on every search result. One MP4 runs from 10 s before the alert to 15 s after it ended (adjustable with `?pre=`/`?post=`, up to 15 min). It's cut from the recording chunks without re-encoding, with picture and sound, and named `<camera>_alert_<date_time>.mp4`. New route `/alertvideo/<alert id>`.
- **Search explains empty results:** when nothing has ever been recognised, the search says that motion alone doesn't say what moved, and points to AI or camera detections.
- "animal", "pet" and "pets" also match camera detections labelled `animal`.

## 0.0.44 — 2026-11-27

### Fixed
- **CodeProject.AI install stuck on "waiting for CodeProject.AI Server to start…" when Windows blocked the installer** (Smart App Control, SmartScreen or antivirus). The page waited up to 4 minutes and hid the Install button meanwhile. Now:
  - If the Windows installer leaves no "CodeProject.AI Server" service after 60 seconds, or Windows refuses to start it, the install stops.
  - It then explains what happened and how to continue: use Docker (install Docker Desktop, then press Install again), or install by hand (download, Properties → Unblock, run, allow).
  - It also notes that Smart App Control can only be switched off as a whole, and usually can't be turned back on.
  - The Install button comes back as soon as an install ends.

### Added
- **✕ Cancel** next to a running CodeProject.AI install. New JSON command `cpaicancel` (admin).

## 0.0.43 — 2026-11-20

### Fixed
- **Recordings had no sound when IrisRS re-encoded them** (rotation, date/time stamp, privacy masks, or colour applied to recordings). The re-encode path only included the picture; it now keeps the camera's audio (AAC) when "Record audio" is on. Verified: a recording rotated 90° has H.264 360×640 plus AAC audio.
- **Playback had no sound to unmute.** The playback stream only sent the picture (`-map 0:v:0`); it now includes the recording's audio.
- **Fallback recordings from Axis cameras had no sound:** when recording falls back to the live stream, that stream now asks Axis for sound too (`audio=1` when "Record audio" is on).

### Added
- **🔈 button on playback tiles:** unmutes and mutes the recording's own sound. The setting is kept while scrubbing or jumping in time. If a recording has no sound track, a message says so.

### Notes
- Recordings made before this version (or before 0.0.41 for Axis cameras) have no sound and can't get it back. New recordings and downloads include it.

## 0.0.42 — 2026-11-20

### Fixed
- **Live sound could crackle.** The live audio stream skipped ffmpeg's network buffer (`-fflags nobuffer`), which is fine for pictures, but in audio the timing gaps are heard as crackle and static. Audio now keeps its buffer, and timing gaps are filled smoothly (`aresample=async`).

### Changed
- Live sound quality raised to 44.1 kHz, 96 kbit/s MP3 (was 22 kHz, 64 kbit/s).

### Added
- **"Reduce background hiss"** (System settings → Camera defaults → Live sound): an optional filter (high-pass at 100 Hz plus FFT noise reduction) that removes steady noise such as microphone hiss and fans while keeping voices clear. Off by default; applies the next time 🔈 is turned on.

## 0.0.41 — 2026-11-19

### Added
- **Live sound from cameras.**
  - Each live tile has a 🔈 button: click to listen (🔊, green) and click again to mute. Several cameras can be heard at once.
  - The camera's audio is converted to MP3 on the server (`/audio/<camera>`, add `?hq` for the recording stream). It plays in any browser, with about 1–2 s delay.
  - One ffmpeg runs per listener and stops when they mute or leave.
  - Sound stops automatically when the tile's camera changes or goes to playback.
  - If a camera sends no sound, the tile shows "No sound from …" and the log says why, for example "this camera's stream has no sound (turn the microphone/audio on in the camera)".
  - Axis cameras are asked for sound (`audio=1`) automatically.

### Fixed
- **Axis recordings had no sound.** Axis only includes audio when the stream address asks for it (`audio=1`). The recording stream now asks whenever "Record audio" is on, unless `audio=` is already set. If a camera refuses it, the automatic stream-settings repair from 0.0.27 removes it.

## 0.0.40 — 2026-11-18

### Added
- **Email log:** the full conversation with the mail server for every email (motion, test, actions) is saved to `data\email.log`, with logins hidden and the newest at the end; older entries are trimmed automatically. View it from Maintenance → Log → "✉ Email log". New JSON command `emaillog` (admin).
- **The mail server's answer is now logged:**
  - Every motion email logs "sending motion email to … via …" and then "accepted by the mail server: 250 OK id=…".
  - Failures quote the server's refusal, for example "mail server said: 550 sender not verified".
  - The test email shows the server's answer and what to check if the message doesn't arrive.
- **Custom notification sound** (Notifications → Motion notifications, and per camera):
  - Choose the built-in beep or an uploaded **.wav, .mp3, .aac, .m4a, .ogg or .flac** file (up to 5 MB), with a **volume** slider and a **▶ Test** button.
  - Uploaded sounds are kept on the server (`data\sounds`) and can be used by every camera; cameras can set their own sound and volume.
  - New JSON commands `soundlist`, `soundupload`, `sounddelete`, plus `/sound/<file>`.
- The Log page notes that the log is also saved on the server in `data\log.jsonl`.

### Fixed
- Range sliders on the System settings pages are saved as numbers.

## 0.0.39 — 2026-11-18

### Fixed
- **Motion email failed with "curl: (1) Received HTTP/0.9 when not allowed".** A mail server address without `smtp://` or `smtps://` was treated by curl as a web address. Server addresses are now normalised before sending:
  - `host:465` → `smtps://host:465`; `host:587` (or any other port) → `smtp://host:587`.
  - A bare `host` gets `smtp://host:587`.
  - `http(s)://` is corrected to `smtp(s)://`; other schemes are refused with a clear message.
  - Unit tested.
- **Sender and recipients:**
  - The envelope sender is a bare address: "IrisRS <cams@x.com>" becomes cams@x.com, and the user name is used when From is blank.
  - Recipients may be written "Name <addr>"; anything without an @ is skipped.
  - Sending times out after 60 seconds (15 seconds to connect) instead of hanging.

### Added
- **"✉ Send test email" button** (System settings → Notifications → Email): sends a test message with the saved settings to the given address, or to the motion email address if left blank, and shows the exact error if it fails. New JSON command `testemail {to}` (admin).
- Server URL examples on the page for Gmail, Outlook/Microsoft 365 and Yahoo.

## 0.0.38 — 2026-11-18

### Added
- **Motion notifications**, off by default.
  - **Where:** global settings in System settings → Notifications → "Motion notifications". Per camera in Camera settings → Video analytics, with "Inherit from system" (the default) or "Custom for this camera". Cameras resolve inherit at run time (`App::cam_cfg`).
  - **Email on motion:**
    - The email has the snapshot attached.
    - It contains three links: watch live (`<address>/?cam=<camera>`), the direct video stream (`<address>/mjpg/<camera>`, for a browser or VLC) and the alerts page (`<address>/#alerts`).
    - Sent in the background, and every send or failure is logged.
    - Multiple recipients can be separated with commas.
  - **Pop-up in the browser:** any open IrisRS page shows a message with the camera name, time and snapshot, plus "▶ Watch live" and "Alerts" buttons. At most 4 are shown, each for 60 seconds.
  - **Open a live window:** the camera opens in its own window. If the browser blocks it, the pop-up says to allow pop-ups for the site.
  - **Sound:** a short beep with the notification.
  - **Quiet period:** per camera, 120 seconds by default. No repeat email or pop-up until it has passed.
  - **Address in links:** new setting `web.public_url`, the address people use to reach IrisRS from outside. Blank means this server's LAN address.
- **Single-camera window** (`/?cam=<camera>`): full-window live picture with a status dot, recording/motion state and offline notice. Reconnects by itself. Used by the email links and pop-ups, and works after logging in.
- **`/#<page>` links** open that page directly, for example `/#alerts`.
- `camlist` now includes each camera's resolved `notify` settings.

### Fixed
- **Email to `smtp://` servers without encryption failed** ("STARTTLS not supported"). `smtp://` now uses STARTTLS when the server offers it and plain SMTP otherwise; `smtps://` still requires TLS.

## 0.0.37 — 2026-11-05

### Added
- **CodeProject.AI Server management from IrisRS** (System settings → AI & license plates → "CodeProject.AI Server"). Everything runs on the IrisRS server, so it can be done from any browser.
  - **Status:** running and version, installed but stopped (Docker container or Windows service), or not installed. Also shows whether the License Plate Reader module is installed and its state.
  - **One-click install:**
    - **Docker** (when Docker is available; fully automatic): pulls `codeproject/ai-server`, then runs it as container "CodeProject.AI" on port 32168 with `--restart unless-stopped` and persistent settings/modules folders (`C:\ProgramData\CodeProject\AI\docker\…` on Windows, `/etc/codeproject/ai` and `/opt/codeproject/ai` on Linux).
    - **Windows installer:** downloads the official CodeProject.AI Server 2.9.5 installer, unpacks it and runs it silently with elevation. Windows may show a permission prompt on the server, unless IrisRS runs as administrator.
    - Then: waits for the server to answer, switches IrisRS to use it, and installs the License Plate Reader (ALPR) module.
    - Progress and errors are shown live on the page.
  - **"Install plate reader module" button:** uses the server's module installer (`/v1/module/install/ALPR/<version>`), with the version taken from its module catalogue. If the server refuses, it explains how to install from the dashboard.
  - **On/off switch:** sets IrisRS's AI provider to CodeProject.AI or None, and starts/stops the Docker container or Windows service ("CodeProject.AI Server"). Explains when IrisRS lacks permission to control the service.
  - **"Open CodeProject.AI dashboard" link,** using the server's address.
  - New JSON commands (admin): `cpaistatus`, `cpaiinstall {method: docker|windows}`, `cpaialpr`, `cpaienable {on}`.

### Notes
- CodeProject.AI is a separate server of several hundred MB with its own Python AI modules, so it can't be built into irisrs.exe. IrisRS installs and controls it instead.
- The silent switches of the Windows installer and the module-install address are not in CodeProject.AI's published API documentation. If either is refused, IrisRS reports it and points to the dashboard.
- Tested against a mock CodeProject.AI server: status, module install and the on/off switch. The Docker and Windows install paths have not been tested against the real installer.

## 0.0.36 — 2026-11-05

### Added
- **"🔍 Plate": read license plates on demand** (live view control panel; replaces the "AI" button, which gave no feedback).
  - Grabs one full-resolution frame from the camera's recording stream and sends it to the plate reader. Falls back to the live picture if the frame can't be grabbed.
  - Works even when automatic plate reading is off for that camera.
  - Shows the result in a pop-up: plate, colour, make and model, confidence, and a link to the plate log.
  - Plates found are logged like automatic reads, and plate-list alarms apply.
  - Clear messages for the common problems:
    - No plate reader set up: points to System settings → AI & license plates.
    - The plate reader can't be reached, with the reason.
    - No plate found, with the size needed.
  - New JSON command `readplate {camera}` → `{plates:[…], ms, full_resolution}`.

## 0.0.35 — 2026-11-03

### Added
- **"On air" indicator.** While a layout stream is broadcasting, the live view's Stream layout button pulses green and reads "📡 On air", or "On air (2)" for several streams. Hovering lists what's streaming. A failing stream shows "📡 Stream layout ⚠" with the error on hover. The indicator updates with the regular status poll, every 3 seconds.
- **Stream layout dialog:**
  - After "▶ Start streaming", the button becomes a red **"⏹ Stop streaming"**, which stops that layout's RTMP stream. It turns back into Start when stopped.
  - The footer shows the live state: starting…, "● Streaming since …", or the error.
  - A **Close** button (in place of Cancel) closes the dialog and leaves the stream running.
  - Reopening the dialog while broadcasting selects the running stream and shows Stop. Typing another name switches to that stream's state.

## 0.0.34 — 2026-11-03

### Changed
- **Camera settings → new "Streaming" tab** for the camera's RTMP settings, moved off the Video tab. It also explains how to stream a whole layout.
- **Configuration → Cameras: new "RTMP" column.**
  - A checkbox switches each camera's RTMP stream on or off, with a status mark: ● green = streaming, ⚠ = error (hover for the reason).
  - Cameras without an RTMP server show a "set up" link that opens their Streaming tab.
  - New JSON command `camrtmp {camera, enabled}` (admin).
- **"Stream this layout" dialog:** narrower labels, and inputs limited to the dialog width, so every setting box stays inside the window.

## 0.0.33 — 2026-11-03

### Changed
- Console log: the UTC offset (e.g. "-06:00") is no longer shown after the timestamp. Times are still local.

## 0.0.32 — 2026-11-03

### Changed
- **Coloured, easier-to-read console log.** Each line now reads like other Rust services: `2026-11-03 19:23:10.131 -06:00  INFO cam_1: message`.
  - **Colours:** dim timestamp (with milliseconds and UTC offset); level coloured INFO green, WARN yellow, ERROR red, ALERT magenta; source in cyan. Warning and error messages are tinted so they stand out.
  - **One line per entry:** multi-line ffmpeg errors are joined with " · ", and ffmpeg's internal tags (`[tcp @ 0x55…]`) are removed.
  - **The start-up "configuration upgraded" line** uses the same format and lists at most 6 new settings, then "(+N more)".
  - **Windows:** colours are enabled for the classic console window (virtual terminal processing). Windows Terminal and PowerShell 7 already support them.
  - **No colours** when the output is redirected to a file or `NO_COLOR` is set.
  - The log page in the browser and the database log are unchanged.

## 0.0.31 — 2026-11-03

### Added
- **RTMP relay: send live video to an external RTMP server** (YouTube Live, Twitch, Facebook, nginx-rtmp, MediaMTX, Wowza, …).
  - **Per camera** (Camera settings → Video → "Stream to an RTMP server"):
    - Server address and stream key; the key is stored as a secret and masked in the browser and in exports.
    - Recording (high) or live (low) stream.
    - Pass-through without re-encoding (no CPU) by default. Optional re-encode to H.264 at a set bit rate, needed for H.265 cameras because classic RTMP/FLV only carries H.264, or to limit upload.
    - Optional audio (AAC).
    - Status shown next to the switch.
  - **Whole layout as one stream** (Live view → "📡 Stream layout"):
    - The current tile layout, including the big-tile patterns 1+5, 1+7 and 1+12, is combined into one picture: each camera's live stream scaled into its tile (`xstack`) with optional camera names.
    - Encoded once as H.264 + AAC, with picture size (854×480 to 2560×1440), frame rate and bit rate settings.
    - Includes a silent audio track, because YouTube and Twitch reject streams without audio.
    - Offline cameras show as a dark tile marked "offline"; the stream is rebuilt automatically when a camera goes online or offline.
    - Runs on the server, so it keeps streaming with the browser closed.
    - Managed in System settings → Integrations → "RTMP layout streams": status, Start/Stop, Delete.
  - **Supervisor:** checks every 5 seconds. It starts wanted streams, restarts failed ones (5 seconds after a long run, 30 seconds after a quick failure), stops streams that were turned off, and restarts a stream when its settings change. Layout streams wait 15 seconds after IrisRS starts so cameras can connect first.
  - New JSON commands: `rtmpstatus`, `rtmplayout {op: save|delete|enable|disable, layout|name}`.
  - Verified with ffmpeg as the RTMP server: the camera stream arrived as H.264 640×360 (pass-through), and a 2×2 layout arrived as H.264 1280×720 + AAC with names, an offline tile and an empty tile.

## 0.0.30 — 2026-11-03

### Fixed
- **PTZ commands took effect 3–4 seconds late.**
  - **Faster commands:** every PTZ command used to start curl, and with Axis Digest login that meant two HTTP round trips per command. PTZ commands (click-to-centre, drag, zoom slider, wheel, the joystick buttons) now go straight over a socket, plain HTTP only. Digest needs one round trip: IrisRS remembers the camera's challenge (realm, nonce, qop) and counts nonce uses, re-learning it only when the camera refuses. Basic login works too, and https cameras still use curl. Measured against a Digest-protected mock camera: about 2 ms per command, one request each.
  - **Live picture closer to real time:** the live/motion ffmpeg no longer buffers network streams (`-fflags nobuffer -flags low_delay`), so you see the camera move sooner. Recording keeps normal buffering.

### Known limitations
- Some delay remains, from the camera's own encoder buffer (typically under a second on Axis) and the live view frame rate (Camera settings → Video → Live view rate; higher = smoother).

## 0.0.29 — 2026-11-02

### Fixed
- **On-video controls (the tile control bar and timeline) missing or not working after upgrading from 0.0.25.** Not reproduced in Chromium. The suspected cause is the PTZ live-picture code added in 0.0.26: if it hits an error, the rest of the tile setup never runs (timeline drawing and dragging, control bar, drop handlers, playback handlers). The PTZ setup is now isolated, so an error there can no longer affect the tile.

### Added
- **On-screen page errors:** any script error in the browser now appears as a red notice in the bottom-left corner with the message and line number. Click it to hide it. This makes browser-specific problems reportable precisely.

## 0.0.28 — 2026-11-02

### Added
- **`build.cmd`**, a Windows build helper. rustc 1.99.1 on the user's PC now crashes with STATUS_ACCESS_VIOLATION at optimisation level 2 as well, so lowering the level was not the cure. `build.cmd` tries, in order:
  1. A normal release build.
  2. One retry.
  3. A single compiler thread (`codegen-units=1`).
  4. `opt-level=1`.
  5. `opt-level=0`.
  
  It stops at the first one that succeeds and reports which step worked. The executable is always `target\release\irisrs.exe`.

### Notes
- No program changes compared with 0.0.27.

## 0.0.27 — 2026-11-02

### Fixed
- **Windows build crashed every time** (rustc 1.99.1, STATUS_ACCESS_VIOLATION) at optimisation level 3. The user's tests showed levels 1 and 2 always build, so the release profile now uses `opt-level = 2`. Run-time speed is practically the same; the heavy video work is done by ffmpeg.
- **Axis cameras recorded the low-resolution stream.** The camera answered "400 Bad Request" to one of the recording stream settings, and IrisRS fell back to the live stream indefinitely. Now:
  - **Automatic fix:** on the first 400 from an Axis camera, IrisRS tests the recording stream without each setting in turn (frame rate, key frame, compression, bit rate, resolution, …).
    - When one variant opens, it saves the settings the camera accepts and logs exactly what was removed ("the camera does not accept compression=30 — removed it").
    - If none works, it tries the camera's defaults (codec only, then nothing), and logs a clear message if even that is refused.
    - The camera reconnects with the corrected settings.
  - **Fresh start on new addresses:** when the stream addresses change (this fix, or a manual edit), the fallback to the secondary stream is reset, so the high-resolution stream is tried again instead of staying on the low-resolution one.
  - The "recording is working" message now says when it is the secondary stream.

## 0.0.26 — 2026-11-02

### Added
- **PTZ control on the live picture.** Applies to any live tile of a camera with Axis or ONVIF PTZ; other tiles behave as before.
  - **Click to centre:** a click points the camera at that spot.
    - Axis: exact, using VAPIX `center=x,y&imagewidth&imageheight`; the camera knows its field of view at every zoom.
    - ONVIF: `RelativeMove`, scaled by the new "Click-to-centre strength" setting (Camera settings → Hardware), because ONVIF cameras don't report their field of view.
    - Clicks are mapped to the actual picture area, so the letterbox bars are ignored, and "Fill tiles" is respected.
    - A double-click still maximises the tile and doesn't move the camera.
  - **Click and drag to move:** drag in any direction and the camera moves that way; the further you drag, the faster it goes.
    - An arrow is drawn from the start point while dragging. Releasing stops the camera.
    - Commands: Axis `continuouspantiltmove`, ONVIF `ContinuousMove`.
  - **Zoom on the picture:**
    - A vertical slider on the right edge, shown when the mouse is over the tile, goes straight to a zoom level (Axis `zoom=1…9999`, ONVIF `AbsoluteMove`) and reads back the camera's current zoom.
    - Hold ＋ / － for continuous zoom.
    - The mouse wheel over the picture zooms in or out.
  - **Safety stop:** while moving, the browser repeats the command every half second. If the server hears nothing for 1.5 seconds (browser closed, network lost), it stops the camera itself.
  - The live picture of a PTZ camera is no longer draggable for swapping tiles; drag its header bar instead.
  - New JSON commands: `ptzcenter {camera,x,y}` (0–1 from the top-left), `ptzmove {camera,pan,tilt,zoom}` (−1…1; all 0 = stop), `ptzzoom {camera[,set]}` (0–1).

## 0.0.25 — 2026-11-01

### Added
- **Date & time stamp on video.**
  - **Global setting:** System settings → Camera defaults → "Date & time stamp".
  - **Per camera:** Camera settings → Video, with "Inherit from system" (the default) or "Custom for this camera".
  - **Options:**
    - On or off.
    - On live view and/or on recordings.
    - Format: 2026-11-01 17:20:05 · 11/01/2026 17:20:05 · 11/01/2026 05:20:05 PM · 01/11/2026 17:20:05 · Sun Nov 01 2026 17:20:05.
    - Position: top or bottom; left, centre or right.
    - Text size as a % of picture height.
    - Optional camera name.
  - **How it looks:** white text on a semi-transparent black box. It uses the PC's clock and a system font (Consolas or Arial on Windows, DejaVu on Linux).
  - **Recordings:** a stamp on recordings is burned into the saved video, so those recordings are re-encoded (more CPU). With the stamp off for recordings, they stay direct-to-disk.
  - **Applies within seconds:** changing the stamp restarts the camera immediately, using the restart-on-change logic from 0.0.23. Cameras set to inherit resolve the global settings at run time (`App::cam_cfg`).
  - **Verified:** the stamp appears on both the live picture and the recorded file, and a camera switched to Custom with the stamp off loses it within seconds while the global setting stays on.

### Fixed
- **Re-encoded recordings were written to disk in large, delayed pieces.** ffmpeg's default key-frame spacing (250 frames) held back video for up to 25 seconds. That affected rotation, privacy masks, colour and timestamps whenever recordings were re-encoded. A key frame is now forced every 2 seconds (`-force_key_frames expr:gte(t,n_forced*2)`).

## 0.0.24 — 2026-11-01

### Fixed
- **Axis cameras still did not rotate.** 0.0.23 added `rotation=` to the Axis stream address, and the camera ignored it; many Axis models only honour it under certain capture modes. The **Video rotation** setting is now always done by IrisRS (an ffmpeg filter) for every camera, including Axis. It is the same method verified in 0.0.23.

### Added
- **Rotate in the camera instead** (Camera settings → Hardware, Axis cameras only).
  - Sets the camera's own image rotation over VAPIX (`param.cgi?action=update&Image.I<n>.Appearance.Rotation=…`), so every stream arrives already turned: no extra CPU, and recordings stay direct to disk.
  - On success, IrisRS's own rotation is set back to 0° so the picture isn't turned twice, and the camera reconnects.
  - If the camera refuses (no administrator login, or an unsupported angle), the reason is shown. The IrisRS rotation still works.

## 0.0.23 — 2026-11-01

### Fixed
- **Video rotation did nothing.** The setting was saved, but a running camera only restarted for changes to its stream address, analysis, motion or enabled settings. Rotation waited until the camera happened to reconnect. The camera now restarts within a second when any of these change: rotation, colour adjustments, privacy masks, live view frame rate, "apply colour to recordings" or recording encoding. The live view and new recordings pick up the change. Verified: changing rotation from 0° to 90° turned the live picture from 640×360 to 360×640 within seconds.

### Changed
- **Axis cameras rotate the picture in the camera** (`rotation=` added to the VAPIX stream address) instead of IrisRS re-encoding the video. Recordings stay direct-to-disk with no extra CPU, and the Hardware tab says so. A `rotation=` already in the stream parameters takes precedence. Other cameras still rotate with an ffmpeg filter, which re-encodes recordings.

## 0.0.22 — 2026-11-01

### Fixed
- **Windows: rustc crashed again with STATUS_ACCESS_VIOLATION (0xc0000005) building 0.0.21,** after 0.0.19 and 0.0.20 had built. 0.0.21 only added a few lines to the camera worker and the web router, so the Windows compiler is crashing on function size. The largest functions are split:
  - The camera worker (`camera::run`, about 16 KB → 9 KB): the recording state machine moves to `rec_tick` with its own `RecState`, and the tamper/dark-image check moves to `tamper_check`.
  - The web router (`route`, about 17 KB): the admin page, configuration API, camera event API and plates CSV move to `route_more`.
  - No behaviour changes. Verified: recording, live view, single pictures, playback frames, the configuration API, plates CSV and the admin page.

## 0.0.21 — 2026-11-01

### Fixed
- **A frozen picture showed while a camera was reconnecting or rebooting.** Three causes:
  - **The live stream ended** shortly after the camera stopped sending, and the browser kept showing the last frame. It now stays open and waits up to 5 minutes for the camera to come back, so the picture resumes on the same connection.
  - **The camera stayed "online" for the whole 15-second no-video timeout,** so the offline overlay never appeared during short outages. A camera now shows offline 3 seconds after its last frame, with "No video — reconnecting… the picture returns by itself", and online again on the next frame.
  - **The picture only reloaded when coming back from offline.** It now also reloads whenever the camera worker restarted (the `restarts` count changed), so a tile can't stay frozen after a reconnect.
- Single pictures (`/image/<camera>`) are refused once the last frame is more than 3 seconds old (was 10 seconds).

## 0.0.20 — 2026-11-01

### Added
- **Stream quality for Axis cameras** (Camera settings → Video), using VAPIX, with no ONVIF user needed.
  - **Why:** Axis cameras keep ONVIF users separate from their normal login, so "Get streams" and "Read from camera" (both ONVIF) failed with "login rejected" or HTTP 404, and quality couldn't be changed.
  - **What it is:** two columns, **Recording stream** and **Live stream**, each with codec (H.264 / H.265), resolution, frame rate, key-frame interval, compression and max bit rate.
  - **Resolutions** are read from the camera (`param.cgi` Properties.Image.Resolution/Format). Common sizes are offered if it can't be reached. H.265 is greyed out when the camera doesn't support it.
  - **Saving:** settings are stored in the camera's stream parameters (`main_params` / `sub_params`), which IrisRS uses for every connection. Unknown parameters already in place are kept. Apply reconnects the camera within seconds.
  - **Apply default quality** fills both columns from System settings → Camera defaults.
- **Safeguards for pages left open for hours:**
  - Live video reconnects every 30 minutes; browsers slowly use more memory on never-ending MJPEG streams.
  - Live streams pause while the tab is hidden or minimised and resume when it's shown again.
  - Status checks never overlap or pile up when the server is slow, and timeline redraws stop while the tab is hidden.

### Fixed
- **Axis responses not understood.** IrisRS didn't expect the `root.` prefix that Axis cameras put in front of each `param.cgi` setting, so it missed values. This also affected PTZ detection and the resolution list in the Axis setup check.

## 0.0.19 — 2026-11-01

### Fixed
- **Windows: rustc crashed with STATUS_ACCESS_VIOLATION (0xc0000005) while building 0.0.18.** The cause could not be reproduced here because the Windows Rust target can't be downloaded in the build environment. These changes remove the likely triggers:
  - **Windows system calls removed.** The `extern "system"` calls added in 0.0.16 and 0.0.17 (`GetTimeZoneInformation`, `GetDiskFreeSpaceExW`) were the only code compiled on Windows alone. They are replaced by built-in PowerShell commands, run with no window: the time zone through .NET `TimeZoneInfo`, free space through `System.IO.DriveInfo`. IrisRS now has no `unsafe` code at all.
  - **Command handler split again.** The largest function (`json_cmd_more`, about 32 KB of source) is split, and camera, discovery and maintenance commands move to a new `json_cmd_tools`.
- **Security: "admin only" commands ran for non-admin users.** The admin check wrapped the command's result, so the command, such as deleting a camera or changing a setting, had already run before "admin required" was returned. The check now happens first, as a macro, in all three command handlers. Verified: a viewer account trying `camdelete` is refused and the camera stays.

### Changed
- The time-zone check (daylight saving) runs every 2 minutes instead of every 30 s, because it now starts PowerShell.
- On Windows, drive protection only works for drive-letter paths. A network share (\\server\share) used as the recordings folder is not checked; set a size limit for it instead.

## 0.0.18 — 2026-11-01

### Added
- **AXIS License Plate Verifier receiver.** Axis cameras that read plates on the camera itself can send their readings straight to IrisRS, with no AI server needed.
  - **Endpoint:** `POST /axis/lpv?key=<receiver key>`. The key is generated on first start and stored as `lpv.token`, masked like every other secret. It can also be sent as `Authorization: Bearer <key>` or `X-Api-Key` (the camera's Auth-Header field). Without the right key the request is refused with 401.
  - **Formats accepted:**
    - ALPV "Push events" over HTTP POST, as plain JSON or multipart (JSON part plus JPEG images).
    - Base64 images inside `imageArray` / `ImageArray`.
    - Chunked uploads. The web server now reads `Transfer-Encoding: chunked` request bodies.
  - **Fields used:**
    - Plate: `plateUTF8`, `plateUnicode`, `plateText` or `plateASCII`.
    - `plateConfidence` (0–1 or 0–100).
    - Region: `plateRegion` and `plateCountry`.
    - Vehicle: `vehicle_info.type` and `vehicle_info.color`.
    - `carState`.
    - The Axis allow/block list: `plateList` and `plateListMode`, stored as `axis_list` and `axis_list_mode`.
    - `camera_info` (serial number, IP address, MAC address).
  - **Event handling:**
    - `new` readings are recorded.
    - `update` readings refine the same sighting; this can be turned off.
    - `lost` readings are ignored.
    - A message with no plate (the camera's **Test** button) is answered OK and shown as "last test".
  - **Camera matching:** `&camera=<short>` in the URL first, then serial number or MAC address (Camera settings → Identity, or the new optional "AXIS plate reader serial" field), then IP address (the camera's host or stream URL). Readings from an unknown camera are still logged, under `axis-<serial>`, with a warning on the settings page.
  - **Same handling as AI plate reads:** the plate log and de-duplication, plate lists, plate alarms, `on_plate` actions and the saved plate image. The image is the largest one the camera sent, or the camera's live frame if it sent none.
  - **Optional camera event:** "Treat a plate as a camera event" (on by default) creates an alert and starts recording on cameras set to "on motion / event".
  - **Settings page** (System settings → AI & license plates): on/off switches, the ready-to-paste receiver URL with Copy and New key buttons, step-by-step camera instructions, and live activity (readings, last plate, last test, rejected requests, unknown cameras).

### Known limitations
- AXIS License Plate Verifier does not send make or model, so those stay blank for Axis readings. Colour and vehicle type need ALPV 2.9.19 or later.
- Tested against Axis's documented payload format, not yet against a real camera.
- Activity counters reset when IrisRS restarts. The plate readings themselves are kept.

## 0.0.17 — 2026-11-01

### Added
- **Drive protection** (System settings → Storage): "Always keep at least N% of the drive free". It is on by default at **10%**.
  - Checked every minute.
  - When a drive holding Recordings or Long-term storage drops below the limit, the oldest video on that drive is deleted until it is 1% above the limit.
  - Recordings in progress and protected clips are never deleted.
  - Each clean-up is logged. If other files are filling the drive and there is no video left to delete, that is logged as an error.
  - The page shows the recordings drive's free space.
- **When full** is now a choice for each folder: "delete oldest" or "move oldest to Long-term". Long-term storage can only delete.

### Why "% to keep free" and not "% of the drive for video"
A free-space floor protects the drive no matter what else is stored on it: Windows, other programs, other files. A video share does not: video kept at 80% of a disk that is also 25% full of other data still fills it completely. Video can always use whatever is left above the floor. The per-folder size limits are still there for capping video's share.

## 0.0.16 — 2026-11-01

### Fixed
- **Continuous recording never started / no recording folder.** Three causes:
  - **Settings changes were ignored by a running camera.** Changes that don't need a reconnect, such as the recording mode or chunk length, were not seen until IrisRS restarted. They now apply within a second.
  - **Recorder errors were discarded.** When ffmpeg could not record the main stream (bad stream address, refused login, unsupported parameters), its error was thrown away and the camera kept retrying silently. The error is now logged ("recording failed: …") and shown on the tile.
  - **No fallback stream.** After two failures on the main stream, IrisRS records the camera's secondary (live) stream instead and says so in the log. It tries the main stream again later.
- **Green timeline bar with no video.** A failed recording left a database row behind, and the timeline drew it as recorded video. Recordings that write no video are now deleted from disk and from the database. The timeline, the archives and the calendar only show chunks whose file exists.
- **Times off by one hour after daylight saving ended.** The time zone was a fixed UTC offset applied only at startup. IrisRS now follows the computer's own time zone, including daylight saving, and re-checks it every 30 s. A fixed offset is still available in System settings → General.
- **Archive rows were one hour off on daylight-saving days.** Hour rows assumed every day has 24 hours. They are now built from real local hours: the day clocks go back has 1 AM twice, and the day they go forward skips 2 AM.

### Added
- **Recording indicator** on every tile header:
  - **● REC** (red) while recording; the tooltip names the current file.
  - **⚠ NOT RECORDING** (amber) when recording fails; the tooltip gives the reason.
  - **REC OFF** when the camera's recording mode is Off.
  - The control panel shows "● Recording" or "⚠ Not recording" under Live.
- **Motion histogram.** Motion activity is stored per minute in a new `motion` table and drawn as green bars on the tile timeline and in Video archives.
- **Drag a camera between tiles:** drag the tile header or the picture onto another tile. If that tile already has a camera, the two swap.
- **⬚ Fill tiles:** stretches video to fill each tile; remembered per browser.
- **⛶ Full screen:** shows the tile layout full screen.

### Changed
- **Tile timeline:**
  - It is now an overlay that fades in when the mouse is over the tile and hides otherwise, so the video uses the whole tile.
  - It stays visible while you drag the playhead.
  - Genetec colours: white = video recorded, dark = no video, green bars = motion, red ticks = events.
- **Zoom (+ / −) buttons** moved to the left end of the timeline, away from the live moment on the right.
- **Video archives:**
  - Only the current and past hours are listed.
  - Hours without video are dark bars, recorded periods are white, and motion is shown as green bars.
  - Clicking a dark hour does nothing.
  - Calendar days are green only when video files actually exist.
- The "Live" label dot on tiles is green. Red now means recording.
- `camlist` resolves "inherit from system" in `recmode` and adds `recError` and `recSub`.

### Known limitations
- Motion bars start from this version; older recordings have no motion data.
- Fill tiles distorts the picture when the tile shape differs from the camera's.
## [0.0.15] — 2026-10-31 — Fix: password change reconnects the camera; no frozen picture when offline

### Fixed
- **Changing a camera's password in Camera settings didn't reconnect it** (the camera had to be
  removed and added again). The new password was saved in the login field, but the stream addresses
  IrisRS connects with still had the old password embedded, so nothing changed and it kept retrying
  the old one. Now, when the **user name or password changes**:
  - the login is rewritten inside **every stored stream URL** (high/low resolution and the stream list),
    the **PTZ login** and the **ONVIF password** wherever they used the old login;
  - the camera **reconnects immediately**. This also happens when the address, ports, protocol,
    channel or stream URLs change. The log shows "connection settings changed — reconnecting".
- **An offline camera kept showing its last picture** in the live layout. Now:
  - the tile shows **"⚠ Camera offline — reconnecting…"** with the reason (for example
    "401 Unauthorized") instead of a frozen frame, and the live picture **comes back automatically**
    when the camera reconnects;
  - the server deletes the camera's last frame when its stream stops, `/image/{camera}` returns
    "camera offline" for frames older than 10 s, and live MJPEG streams end instead of repeating an old
    frame;
  - the camera tree dot and the control panel ("Live" / "Offline") follow the camera's real state.

### Tested
- Fake camera that requires the *new* password: with the old password the camera was offline
  ("401 Unauthorized") and `/image` returned 404. After changing **only the password** (as in
  Camera settings → Properties), it was **online again within 10 s** without being removed. The stored
  URL, stream list and PTZ password were all updated.
- In a browser: an online tile showed no overlay. After a wrong password, the overlay appeared and the
  picture was hidden. After the correct password, the overlay was gone and the live picture was back.
  No page errors. 12 unit tests passing.

---

## [0.0.14] — 2026-10-31 — Fix: timeline flickering

### Fixed
- **The timeline bar under each tile flashed rapidly.** Two causes:
  - Each redraw (once a second) cleared the canvas first and then waited for the server's recording
    data before drawing, so the bar went blank on every tick.
  - The "is new data needed?" check compared the visible window's end (which runs a little past
    *now*) with the end of the loaded data (which stops at *now*), so it always thought data was missing
    and asked the server **every second** instead of every 10 seconds.
- Now the data is fetched first and the bar is redrawn only once it's ready, using the previous data in
  the meantime. The canvas is only resized when its size actually changes, and the refresh check uses
  the right end point.

### Tested
- In a browser with a live camera tile: sampling the timeline canvas 200 times over 10 seconds found
  **0 blank frames**, and the timeline asked the server **1 time** in those 10 seconds (it was 10 before).

---

## [0.0.13] — 2026-10-31 — Security: passwords never shown or sent to the browser

### Security
- **Camera passwords were visible in plain text** on Camera settings → Video (stream URLs with the
  login embedded) and were sent to the browser in several places. Fixed throughout:
  - The server **never sends passwords to the browser**. Every password, `pass`, `*_pass`, `pw` and
    token field becomes `********`, and every `scheme://user:password@host` address is masked as
    `user:********@host`. This covers `/api/config` (including `?full=1`, which no longer returns
    secrets), `camget`, `camadd`/`camupdate`/`camconfig` replies, `onvifstreams`, `presetfill`,
    `axisprobe`, `camautoadd` and the logs.
  - **Saving keeps the stored password**: anything that comes back as `********` (fields or masked
    URLs) is restored from the saved configuration, matched by field, camera and stream name. URLs
    that are still masked get the camera's password. You only type a password to change it. This
    applies to Camera settings, Add/Edit camera, System settings and the configuration editor.
  - **Stream tests** with a masked address use the matching stored URL or the camera password.
  - **Logs, camera status errors, health events, alarms and the audit trail** mask passwords
    (ffmpeg error messages included the full stream URL). Entries written before this version are
    masked when displayed.
  - The full copy with passwords is still available only through the explicit
    **Export configuration** download (admin).

### Changed
- **Camera settings → Video**: the stream table now shows only **stream name, resolution and codec**
  with the **Recording / High resolution** and **Live · Remote / Low resolution · Motion/AI** choices.
  Stream URLs are no longer displayed. They're in a collapsed **Advanced** section, with the password
  hidden, in case a URL ever needs editing by hand.
- **Cameras list**: the "Stream" column (URL) is replaced by **Address** (IP · model · VAPIX).

### Tested
- With a camera whose password appears in its URLs, stream list, PTZ and ONVIF settings: `camget`,
  `camlist`, `log`, `health`, `audit`, `alarmlist` and `/api/config` (with and without `full=1`) contained
  the password 0 times.
- Round trips kept every real password: `camupdate` built from the masked `camget` (including picking the
  sub stream from the masked stream list), and posting the masked `/api/config` back (camera password,
  PTZ, ONVIF, stream URLs and the admin password all unchanged).
- A stream test with a masked URL connected using the stored address.
- In a browser: Camera settings (Properties, Video, Apply), Cameras and System settings (Backup &
  advanced). **0 responses contained the password**, and the stored URL still had the real password
  after Apply. 12 unit tests passing (new: credential masking).

---

## [0.0.12] — 2026-10-31 — Fix: Windows release build crash (rustc STATUS_ACCESS_VIOLATION)

### Fixed
- `cargo build --release` on Windows failed with
  `process didn't exit successfully: rustc.exe … (exit code: 0xc0000005, STATUS_ACCESS_VIOLATION)`.
  This was the compiler itself crashing (stack exhaustion while optimizing), not a code error. It was
  triggered by whole-program LTO combined with the very large web-command function, and showed up
  on Windows because Windows gives threads smaller stacks than Linux. Three changes:
  - **Release profile**: `lto = false`, `codegen-units = 16` (opt-level stays 3). Builds are also
    faster.
  - **`.cargo/config.toml`** gives the compiler a 64 MB stack (`[env] RUST_MIN_STACK`), applied
    automatically to every build.
  - The JSON command handler is **split into two functions** (`json_cmd` / `json_cmd_more`), so no
    single function is huge to optimize. Behaviour is unchanged.

### Tested
- Release build and 12 unit tests passing. Commands from both halves of the handler (status, camlist,
  alertlist, alarmlist, health, stats, storagecfg, campresets, recdays, layouts, camadd, unknown
  command) answered correctly against a running server.
- Not yet built on Windows here; the fix targets the reported crash.

---

## [0.0.11] — 2026-10-31 — Video archives (go to specific time), recordings root folder with browser, demo camera removed

### Added — Video archives window ("Go to specific time")
- Opened from **📅 Go to time** in the camera control panel or **📅** on a tile's playback controls.
  Modelled on the Genetec Video archives dialog:
  - **Month calendar** with every day that has recordings for the camera **highlighted green**,
    today in bold, the selected day outlined, and arrows to change month.
  - **Date box** and **Refresh**.
  - **24 hour rows (12 AM–11 PM)**, each a white bar with 5-minute ticks showing **recorded footage
    (green), events (red), bookmarks (orange)** and the current time (purple). Hovering shows the
    exact time; **clicking plays that moment in the tile**.
  - **Timeline / Thumbnails** switch: thumbnails show a recorded frame every 10 minutes for each
    hour (loaded as you scroll); click one to play from there.
  - Scrolls to the first recorded hour automatically.
- New JSON command `recdays` (days with recordings for a camera in a date range).

### Added — Recordings root folder (System settings → Storage & recording)
- **Recordings root folder** with **📁 Browse…** and **Use default**. Recordings go to
  `<root>\<camera>\<YYYY-MM-DD>\<camera>_<YYYY-MM-DD_HH-MM-SS>.mp4`.
- If no folder is chosen, IrisRS creates and uses **`C:\irisrs_recordings\`** (on Linux/macOS,
  `irisrs_recordings` next to the program).
- The other storage areas default to sub-folders of the root: `_long-term`, `_snapshots`,
  `_exports`, `_evidence`. Each can still be set to its own folder (another disk or a NAS) in
  **Folders, limits and retention**, each with a 📁 browse button, or put back inside the root.
- **Folder browser**: lists the computer's drives (C:\, D:\, …) or file-system roots, opens folders
  with a double-click, has Up and Go-to-path, and can **create a new folder**. It browses the computer
  IrisRS runs on, so it also works from a phone or another PC.
- The chosen folder is checked for write access before saving, and the reason is shown if it fails.
- Housekeeping and usage figures skip the other storage areas nested inside the root, so snapshots
  and exports are never counted or moved as recordings.
- New JSON command `fsbrowse`. `storagecfg` accepts `root` and `all_under_root`, and reports the
  folders actually in use.

### Removed — Demo test-pattern camera
- New installs start with **no cameras** (and no demo group). The Live page shows "No cameras yet"
  with **Add camera** and **Search network** buttons.
- Existing installs: the built-in demo camera (`demo`, test pattern) and its "Demo/Test patterns"
  group are removed automatically, once, at the next start. Other cameras are not touched.
- Internally, new cameras are filled from a dedicated camera template instead of the demo camera.

### Changed
- The camera control panel's date-time field is replaced by the **📅 Go to time** archives window.

### Fixed
- Clicking on a green recorded stretch in the archives window now plays the exact time under the
  pointer (it previously measured from the start of the green bar).

### Tested
- Fresh configuration: no cameras, groups = All cameras, recordings root blank (so the default is used).
- Upgrading a 0.0.9 config with the demo camera plus "gate" removed only the demo camera and its group.
- A camera added on a fresh install recorded to `irisrs_recordings/lobby/2026-10-31/lobby_2026-10-31_17-27-56.mp4`,
  with `_snapshots/_exports/_long-term/_evidence` created alongside. A file in `_snapshots` was counted
  as a snapshot, not a recording.
- Folder browser listed roots, created "NewRecFolder", and listed sub-folders. The root changed to the
  new folder (sub-areas followed), and an unwritable path was rejected with the reason.
- `recdays` returned 2026-10-31.
- In a browser: the archives window showed the green day and the 5 PM recorded segment and events;
  clicking the bar played 17:30:55 in the tile; thumbnails view; folder picker over Storage settings.
  No page errors. 12 unit tests passing.

---

## [0.0.10] — 2026-10-31 — Draggable timeline scrubbing

### Added
- **Drag the recording bar under any live tile to go back in time.** Press on the timeline and
  drag left (or right). Works with a mouse, touchscreen or pen.
  - The orange playhead follows your finger or cursor, and the stretch between the current position
    and the drag point is highlighted.
  - **Preview frames**: while you drag, the tile shows the recorded picture at that moment
    (about 4 per second), with an orange time badge. Moments with no recording are dimmed and
    marked "no recording".
  - **Auto-scroll**: hold the drag at the left edge and the timeline keeps scrolling further back,
    with more recordings loaded as it goes. At the right edge it scrolls forward again up to "now".
  - **Release to play** from the chosen moment. If that moment has no recording, playback starts
    at the next recorded footage. Dragging into the purple live zone returns to live.
  - A short tap still jumps straight to that moment.
- During playback the timeline **follows the playhead**: it scrolls along when playback nears the
  right edge, re-centres after a jump outside the visible window, and zooming keeps the playhead in view.
- New server endpoint **`/frame/{camera}?t=<unix time>&w=<width>`**: one JPEG frame from the
  recordings at that moment (fast seek, no re-encoding of the clip), used for the scrub preview.

### Changed
- The timeline bar is slightly taller (30 px) and shows a left-right cursor to show it can be dragged.
- The timeline loads recordings for the visible window plus a margin each side, so scrolling back
  far shows segments and events right away.

### Tested
- `/frame` returned a JPEG for a recorded moment, and 404 for a time with no recording.
- In a browser, a mouse drag across the timeline showed the preview overlay at 17:15:20 while
  dragging. Releasing started playback (not live, video playing, readyState 4) at the nearest
  recorded footage. Holding at the left edge auto-scrolled the window back 144 s. No page errors.

---

## [0.0.9] — 2026-10-31 — One-step camera add (IP + login only) with default stream quality

### Added — Add camera with only the IP address and login
- New **Add camera** dialog (Cameras page, Camera settings tree, search results), laid out like
  the Genetec "Manual add": **IP address, HTTP port, username, password, Use HTTPS**, and an
  optional name and group. Buttons: **Add** (keeps the dialog open for the next camera), **Close**,
  **Add and close**. "Advanced…" opens the full manual form with stream URLs.
- IrisRS then sets up everything itself (`camautoadd`) and shows each step:
  1. **Identifies the camera**, trying in order:
     - **ONVIF**: device info, profiles, stream URLs, encoder tokens, PTZ.
     - **Axis VAPIX** (`basicdeviceinfo.cgi`) for Axis cameras with ONVIF off.
     - **Known brand stream patterns** (Hikvision, Dahua/Amcrest/Lorex, Reolink, Uniview, Hanwha,
       Tapo, Foscam, Bosch, Vivotek, Axis), tested in parallel with ffmpeg.
  2. **Picks the streams**: the highest-resolution profile for recording, and the profile closest
     to the live resolution (default 640 wide) for live view and motion/AI.
  3. **Applies the default stream quality on the camera**:
     - ONVIF: SetVideoEncoderConfiguration with resolution (maximum or closest supported), frame
       rate (clamped to the camera's range), key-frame interval (fps × seconds), bit-rate limit and
       optional image quality. Stream URLs are refreshed afterwards.
     - Axis VAPIX: `videocodec`, `fps`, `videokeyframeinterval`, `resolution`, `videomaxbitrate`
       in the stream URLs.
  4. **Reads identity** (manufacturer, model, firmware, serial, **MAC**).
  5. **Configures PTZ** if the camera supports it.
  6. **Names it** "model (IP)" with a matching short name (kept unique).
  7. **Tests the connection** and shows a snapshot.
  8. Applies the new-camera defaults (recording mode, motion, AI, plates, group) and
     **starts recording**.
- Refuses a camera that is **already added** (same IP, port and channel).
- **Search network → ＋ Add** now adds a found camera in one click with the login entered above
  the results, and **"Add all new cameras with this login"** adds every new device found.
  "…" opens the dialog to change the login or name first.

### Added — System settings → Camera defaults
- **When a camera is added**: set stream quality on the camera (on/off), recording (inherit /
  continuous / on motion / off), motion detection, AI, license plates, default group.
- **Recording stream (high resolution)**: resolution (maximum, 4K, 2688×1512, 1440p, 1080p,
  720p), frame rate (15), key-frame interval in seconds (2), maximum bit rate (0 = unlimited),
  image quality (0 = keep), and codec for Axis without ONVIF.
- **Live / motion stream (low resolution)**: resolution (640×360, 640×480, 800×450, 720p or
  lowest), frame rate (7), key-frame interval, bit rate, quality.
- **Camera settings → Video → "Apply default quality"** re-applies these defaults to an existing
  camera. Everything stays editable per camera on the Video tab (Read from camera / Apply to camera).

### Changed
- "Get streams from camera" now also remembers each stream's encoder token, so the default
  quality can be applied later.
- Camera names no longer repeat the brand (e.g. "AXIS M3088-V (172.26.66.196)").

### Tested
- Mock ONVIF Axis M3088-V, entering only IP, port and login. Result: found the camera, configured
  PTZ, set the recording stream to H.264 2688×1512 @ 15 fps with a key frame every 30 frames, set
  the live stream to 640×360 @ 7 fps with a key frame every 14 frames (the SetVideoEncoderConfiguration
  messages were checked), read MAC B8-A4-4F-F6-58-A0, connection test OK with snapshot, recording
  started, camera online.
- Adding the same camera again was refused.
- Mock Axis with ONVIF off: identified over VAPIX and built stream parameters from the defaults
  (`videocodec=h264&fps=15&videokeyframeinterval=30` /
  `…resolution=640x360&fps=7&videokeyframeinterval=14`), MAC from the serial number.
- No camera at the address: a clear error message.
- In a browser: Add camera dialog → success with step list and snapshot; Camera defaults section
  rendered and saved. No page errors. 12 unit tests passing.

### Known limitations
- Brand-pattern detection (cameras without ONVIF) can't change the camera's quality settings, so
  those cameras keep their current stream settings.
- Cameras whose ONVIF account differs from the web login need the ONVIF login entered in Camera
  settings → Properties after adding.

---

## [0.0.8] — 2026-10-31 — Per-camera settings (Config Tool style), menus, sectioned System settings

### Added — Camera settings page (Configuration → Camera settings)
Modelled on the Genetec Config Tool: a searchable camera tree on the left (grouped as in the live
view), the camera's snapshot and model in a header, eight tabs, and **Apply / Revert**. Each tab saves
only its own fields. Changes take effect live, and the camera reconnects only when needed.
- **Identity**:
  - Type, name, short name (renaming updates groups), description, logical ID, enabled, groups
    (tick existing groups or create one), location (lat/lon).
  - **Device**: manufacturer, product type, **MAC address**, firmware, serial number and when they
    were last read, with **Read from camera** (ONVIF GetDeviceInformation + GetNetworkInterfaces).
- **Properties**:
  - IP/host, command (HTTP) port, **Use HTTPS**, RTSP port, channel, protocol (RTSP/ONVIF or Axis VAPIX).
  - Username and password, plus an optional separate ONVIF account and ONVIF service URL.
  - The camera's **event push URL** (for Axis Object Analytics, plate apps and HTTP notifications)
    and the watchdog timeout.
  - Connection tests for the main and sub streams, with a snapshot.
- **Video**:
  - **Stream usage** table: every known stream with resolution and codec, and radio buttons for
    which one feeds **Recording / High resolution** and which feeds **Live / Remote / Low
    resolution / motion & AI**. **Get streams from camera** lists the ONVIF profiles.
  - **Video quality (camera encoder)**: **Read from camera** loads each encoder configuration
    (tabs along the bottom, like "H.264 - 5 / H.265 - 1") with resolution (from the camera's
    supported list), maximum bit rate (0 = unlimited), image quality, frame rate, key-frame
    interval and profile. Ranges come from the camera.
  - **Apply to camera** writes the change with ONVIF SetVideoEncoderConfiguration
    (ForcePersistence) and reconnects.
  - IrisRS processing: motion/AI analysis rate and size, live view frame rate, and recording
    encoding (direct to disk, or re-encode H.264/H.265 on CPU, NVIDIA NVENC or Intel Quick Sync,
    with CRF).
- **Recording**:
  - **Inherit from system / Custom settings**. Inherited fields are greyed out and show the
    system values.
  - Recording mode, **automatic cleanup after N days** (per camera), chunk length, storage folder.
  - Advanced: **record audio**, record metadata (always on), **redundant archiving** (per camera),
    **time to record before an event**, time to record after detected motion, **default manual
    recording length**.
  - **Schedule**: the profiles the camera is active in.
- **Video analytics**:
  - Motion detection: on/off, sensitivity, minimum object size, make time, re-trigger.
  - **Graphical zone editor**: drag rectangles for zones A–H over the live image; select one and
    delete it, clear a zone, or set the whole image as zone A.
  - AI objects / license plates / whole-image plates, confirm and cancel labels, minimum
    confidence, images per trigger.
  - Alarm priority on alerts, and neighbouring cameras for visual tracking.
- **Privacy protection**: black or blur masks, drawn as rectangles on the live image.
- **Color**: brightness, contrast, saturation, sharpness, black & white, optionally applied to
  recordings, with a live preview and reset to defaults.
- **Hardware**:
  - PTZ type, address, ONVIF token, speed and pulse, with test buttons and presets 1–7.
  - **Video rotation** 0/90/180/270°.
  - **Camera tampering** alarm with minimum duration, **alarm for dark images** with threshold,
    **storage error** alarm, and alarm priority.
- The Cameras list's **⚙ Settings** button opens this page for that camera.

### Added — Features behind the new settings
- **Rotation** is applied to live view, snapshots, motion/AI analysis and recordings (recordings
  are re-encoded when rotated).
- **Color adjustments** are applied to live view and snapshots, and to recordings if chosen.
  Live/AI images use the chain rotate → color → privacy masks.
- **Record audio** off records video only.
- **Pre-event recording**: in "On motion / event" mode with a pre-event time, IrisRS records
  continuously in 1-minute pieces. Housekeeping then deletes pieces that have no event within
  [start − pre-event, end + post-motion] and keeps the rest.
- **Per-camera automatic cleanup** deletes that camera's chunks older than N days (protected and
  bookmarked clips are kept).
- **Manual recording length**: manual recording stops by itself after the default length.
- **Camera tampering**: sustained whole-image change (covered, moved, sprayed, blinded) for the
  minimum duration raises an alarm and a health event.
- **Dark image**: average brightness below the threshold for the minimum duration raises an alarm.
- **Storage error**: an alarm when a recording can't be started.
- Recording inheritance: cameras set to inherit use System settings → Recording defaults
  (mode, cleanup, pre-event, audio, manual length, redundant archiving).
- New JSON commands: `camidentity`, `camencoders`, `camencoderset`.

### Changed — Navigation menus
- The top bar is now grouped into **Monitoring** (Live, Map, Alarms), **Investigation**
  (Recordings, Clips, Alerts, Plates, Search, Bookmarks, Cases), **Configuration** (Cameras,
  Camera settings, Plate lists, System settings) and **Maintenance** (Health, Audit, Log). Menus
  open on hover or click, plus a quick **▶ Live** button. The browser tab shows the current page.

### Changed — System settings split into sections
The one big settings page is now **System settings** with a section list:
- **General**: system name, time zone, shield, web server address/port/LAN login/realm, ffmpeg
  path and auto-download.
- **Storage & recording**: folders and limits, chunk length, recording defaults for inheriting
  cameras, and the mirror (redundant archive) folder.
- **Users & access**: add or remove users, passwords, administrator, local-network-only, and
  which cameras each user may see.
- **AI & license plates**: provider, server URL, token, regions, MMC, confidence, color
  estimation, plate merge window and misread tolerance, saving plate images.
- **Notifications**: email (SMTP) and MQTT broker.
- **Schedules & profiles**: profile names, active profile, schedule rules table (days, from, to,
  profile), and the profile outside all rules.
- **Alarms**: AI-label and plate-list → priority rules, and operator procedures (default,
  hotlist, tampering).
- **Integrations**: federation servers, maps, and the event webhook.
- **Backup & advanced**: export/import, backups list with restore, and the full configuration
  editor (for action sets and anything else).

### Fixed
- Saving one tab of a camera (for example only Hardware) no longer fails with "enter a camera
  name". Partial updates keep the camera's name.
- Dropdown values that are numbers (rotation, priority, sizes) are stored as numbers.

### Tested
- Against a mock Axis M3088-V (ONVIF):
  - Identity read the manufacturer, model, firmware, serial and **MAC B8-A4-4F-F6-58-A0**.
  - Encoder list returned two streams with resolution options (2688×1512 / 1920×1080 / 640×360),
    frame-rate range 1–30, key-frame interval range 1–1023 and quality range 0–100.
  - **Apply to camera** sent SetVideoEncoderConfiguration with 2688×1512, 15 fps and key-frame
    interval 30.
- Rotation 180°, brightness, black & white and a privacy mask all appeared in the live image.
  Motion zones A and B were reported separately.
- A black test camera raised "Dark image on Dark Cam".
- Pre-event cleanup: a piece with no nearby event was deleted, and a piece next to an event was
  kept ("kept_for_event").
- In a browser: menus; every camera tab rendered; encoder read; zone editor; Hardware change
  applied from the UI; System settings sections; system name saved from General. No page errors.
  12 unit tests passing.

### Known limitations
- The Color tab adjusts the picture in IrisRS. It does not change the camera's own image
  settings (ONVIF Imaging) yet.
- The encoder editor uses ONVIF Media (profile S). Cameras that only support Media2 for H.265
  may show their H.265 streams read-only.
- Pre-event recording keeps whole 1-minute pieces around events, so it isn't trimmed to the exact second.

---

## [0.0.7] — 2026-10-31 — Camera search & Add Camera screen

### Added — Cameras page
- New **Cameras** page listing every camera with a live thumbnail, name, short name, status
  (online with fps / offline with the reason / disabled), stream address (password hidden),
  recording mode, AI/LPR and an **Enabled** switch. Each camera has **Edit**, **Test** and
  **Delete** buttons (deleting keeps the recordings on disk, still searchable).

### Added — Network search
- **ONVIF WS-Discovery**: multicast Probe (NetworkVideoTransmitter and Device types), plus a
  subnet broadcast for networks that drop multicast. Replies within 3 s are collected with the
  device name, model, manufacturer, location and ONVIF service address. The IP is taken from the
  address the device advertises.
- **RTSP port scan** running at the same time: checks 554/8554 on every address in the range,
  then 80/8000/8080/2020 on hosts that answered. 32 hosts in parallel; a /24 takes about 5 s.
- The range can be blank (this PC's /24), `192.168.1.10-60`, `192.168.1.0/24`, `192.168.1.*`
  or one IP.
- Results are merged by IP, show how each device was found (ONVIF / RTSP) and its open ports,
  guess the brand, and flag devices **already added** (with their camera name).
- JSON: `discover`.

### Added — Add / edit camera form
- Fields: name (the short name is filled in automatically), short name, brand/type, IP or host,
  user name, password, RTSP port, channel (for NVRs/encoders), main and sub stream URLs, recording
  mode, PTZ type, motion detection, AI objects, license plates, enabled, and group membership
  (existing groups, or create a new one such as `Outside/Front`).
- **Get streams from camera (ONVIF)**: GetDeviceInformation → GetCapabilities (finds the Media
  and PTZ services) → GetProfiles → GetStreamUri for every profile.
  - Shows the manufacturer, model, firmware, PTZ support and each stream's resolution and codec,
    with "use as Main / Sub" buttons.
  - Picks the highest resolution as main and the lowest as sub, and adds the login to the RTSP URLs.
  - Detects PTZ and fills in the ONVIF profile token.
  - Works with cameras that want either WS-Security digest or HTTP digest.
  - Clear message when the login is rejected (including the tip that some cameras need a separate
    ONVIF user).
- **Brand presets** (15): Any ONVIF camera, Axis, Hikvision/Annke/HiLook, Dahua/Amcrest/Lorex,
  Reolink, Uniview, Hanwha/Wisenet/Samsung, TP-Link Tapo/VIGI, Foscam, Bosch, Vivotek, UniFi
  Protect, Wyze (RTSP firmware), generic MJPEG, and custom. Each fills in the main and sub stream
  URLs from IP, login, port and channel (special characters in passwords are encoded), with
  brand-specific tips such as "enable RTSP in the Reolink app" or "create a camera account in Tapo".
- **Test main / sub stream**: connects with ffmpeg (15 s limit), shows a **snapshot**, codec,
  resolution and connect time, or explains the failure: login rejected, unknown stream path,
  connection refused (RTSP disabled or wrong port), unreachable, or timeout, with ffmpeg's last
  message.
- Saving checks the name (no duplicate short names) and that there is a stream URL (not needed
  for Axis host/login mode). Every other setting is filled in with defaults. The camera
  **starts immediately**, and the previous configuration is backed up.
- **Renaming** a camera's short name updates every group that referenced it. **Deleting** removes
  it from its groups, and groups left empty are removed.
- JSON: `campresets`, `presetfill`, `onvifstreams`, `camtest`, `camget`, `camadd`, `camupdate`,
  `camdelete`.

### Fixed
- A group with no cameras no longer appears in the camera lists as if it were a camera.

### Tested
- New unit test: XML parsing of ONVIF responses, preset URL building (including encoding a
  password with `@`), IP range parsing and short-name cleanup (12 unit tests passing).
- Against a mock ONVIF camera (WS-Discovery responder plus SOAP service): discovery found it,
  login without a password was rejected with the friendly message, and streams were returned
  (1920×1080 main, 640×360 sub, PTZ detected, Axis recognized).
- Stream test: a working source returned an H.264 1280×720 snapshot; a closed port returned
  "connection refused: RTSP may be disabled or on another port".
- Add, duplicate rejected, rename (group followed), delete (group cleaned up), and the new
  camera came online.
- In a browser: search → "Add this camera" → streams fetched → snapshot test → saved → listed.
  Testing found and fixed a bug where the short name was empty when adding from search results.

### Known limitations
- Discovery only searches the PC's own network segment (multicast doesn't cross routers or
  VLANs). For other subnets, type a range to port-scan, or add the camera manually.
- ONVIF stream lookup needs ONVIF enabled on the camera. Some brands ship with it off.

---

## [0.0.6] — 2026-10-31 — Recording folders & chunks, recording search/export, portable build, single instance

### Added — Only one copy can run
- IrisRS takes an exclusive operating-system lock (`irisrs.instance.lock` in the temp folder) at
  startup. A second copy, **from any folder**, prints who is running (PID, start time, folder) and
  the web address, then exits with code 3.
- The lock is released by the OS automatically if IrisRS exits or crashes, so a stale lock never
  blocks a restart.
- `--import-config` also refuses to run while IrisRS is running, because the running copy would
  overwrite the imported file.

### Added — Configurable recording destination (Settings → "Where recordings are saved")
- Form for each storage folder: **Recordings (new), Long-term storage, Snapshots & alert images,
  Exports, Evidence packages**. Each has a path (local, another disk, or a UNC network share), a
  maximum size in GB and how many days to keep files. Current usage is shown.
- Paths are **validated before saving**: the folder is created if needed and a test file is written;
  unwritable paths are rejected with the reason. The previous configuration is backed up first.
- New JSON command `storagecfg` (get/set).

### Added — Per-camera folders, date folders, timestamped chunks
- Recordings are written to `<folder>\<camera>\<YYYY-MM-DD>\<camera>_<YYYY-MM-DD_HH-MM-SS>.mp4`.
  Snapshots go to `<alerts folder>\<camera>\<YYYY-MM-DD>\<camera>_<YYYY-MM-DD_HH-MM-SS>.jpg`.
- **Chunking**: continuous recording is split into manageable slices, **15 minutes by default**
  (`recording.chunk_minutes`, 1–1440, set in Settings). Each camera can override this with
  `record.chunk_minutes`.
  - Chunks are **aligned to the clock**: with 15 minutes they start at :00, :15, :30 and :45.
  - A new chunk always starts at local midnight, so each file belongs to exactly one date folder.
  - Every chunk is a complete, independently playable MP4.
- Storage housekeeping now **scans the camera/date folders recursively**. Moving to long-term
  storage keeps the `<camera>\<date>\` structure, and empty date folders are removed.

### Added — Recording search and export (new **Recordings** page)
- Search by **date/time range** (From/To pickers plus quick ranges 1h / 6h / 24h / 7d / Today) and
  **camera selection** (checkboxes with all/none; the selection is remembered).
- Results are grouped by camera and day with start, end, length, size and file name. Each chunk
  can be played or downloaded, and a summary shows the chunk count, hours of video and GB per camera.
- **Export the search results** as a ZIP, in two ways:
  - **One video per camera**: all chunks in the range are joined into one continuous MP4 per
    camera and trimmed to the requested start and end. There is no re-encoding, so it's fast and
    lossless. The ends are accurate to the nearest keyframe.
  - **Original chunks**: the recorded files, in `camera\date\` folders.
- Every export includes `manifest.csv` (camera, file, range, bytes, SHA-256).
- Exports run in the background with live progress ("camera 1/2: demo", "creating ZIP"), and the
  list of exports offers a download link. Exports over 4 GB stay as a folder in the exports
  location, and the list says where.
- New JSON commands: `recsearch`, `recexport`, `exportjobs`.
- Large downloads (ZIPs, long clips) are now **streamed** instead of loaded into memory, with
  Content-Length and a proper file name. Previously, full downloads over 32 MB were cut short.

### Added — Portable, self-contained program
- `.cargo/config.toml` links the C runtime **statically** on Windows (x64, ARM64, x86), so
  `irisrs.exe` runs on any Windows PC without the Visual C++ Redistributable or any installer.
- **ffmpeg no longer needs to be installed.** IrisRS finds it in this order: the configured path,
  next to `irisrs.exe`, `bin\`, the IrisRS project folder, the current folder, then PATH. If none
  works, it **downloads a portable copy once** into the IrisRS folder using the `curl.exe` and
  `tar.exe` built into Windows 10/11. This can be turned off with `"ffmpeg_auto_download": false`.
  The `irisrs --install-ffmpeg` command does the same on demand.
- `make-portable.cmd` builds if needed and creates a `portable\` folder with `irisrs.exe`,
  `ffmpeg.exe`, your settings and the docs. Copy it to any PC or USB stick and run it.
- The ffmpeg in use is shown in Settings and in the log at startup.

### Changed
- **Release download is now always named `irisrs.zip`** (no version number), with its files at
  the top level. Extracting it into the same `\irisrs\` folder updates in place every time.
- Default demo camera uses `chunk_minutes` instead of the old `max_clip_s`; the global default
  chunk length is 15 minutes.
- New settings (added automatically to existing installs by the config upgrade):
  `ffmpeg_auto_download`, `recording.chunk_minutes`, `recording.folder_layout`.

### Fixed
- Chunks left marked "recording" after a crash, power loss or killed process are closed at the
  next startup. Their end time and size are taken from the file, so they show up correctly in
  searches and exports.
- Two exports of the same range no longer overwrite each other (unique export names).
- Joined exports use absolute file paths (relative recording folders previously failed).

### Tested
- Two cameras with 1-minute chunks: files were created at `data/new/<cam>/2026-10-31/<cam>_2026-10-31_11-48-00.mp4`
  and so on, cut exactly on the minute.
- A second copy was refused with exit code 3 and a message naming the running copy.
- Recording search across both cameras returned the correct per-camera summary.
- Joined export: a ZIP with one MP4 per camera, about 100 s each for a 90 s range (keyframe
  snapping), and a manifest with SHA-256 hashes. `unzip -t` passed.
- Original-chunks export: a ZIP with `lot/2026-10-31/…` structure.
- Storage path change validated, and an unwritable path rejected with the reason.
- Stale "recording" rows recovered at restart.
- Recordings and Settings pages rendered in a browser. 12 unit tests passing (new: CRC-32).

### Known limitations
- The automatic ffmpeg download is for Windows. On Linux and macOS, install ffmpeg with the
  package manager or put a static binary next to `irisrs`.
- I could only build on Linux here. The Windows static-CRT setting applies when you build on
  Windows with `cargo build --release`.

---

## [0.0.5] — 2026-10-31 — Safe in-place updates, configuration export & import

### Added — Configuration export / import
- **Settings → Export configuration**: downloads the full configuration as
  `irisrs-config-<system>-<date>.json`, including an `_export` header (software version, time,
  system name, whether secrets are included).
- **Export without passwords**: passwords, `pass`, `pw` and API tokens are replaced with
  `********`, so the file is safe to share or use as a template.
- **Settings → Import configuration…** with two modes:
  - **Replace everything**: the imported file becomes the configuration.
  - **Merge**: cameras are added or updated by `short` name; users, layouts, maps and federation
    entries by `name`; groups, action sets and macros by name. Other sections in the file
    overwrite the current ones, and anything not in the file is left alone. Useful for copying
    cameras or layouts between servers.
- On import, `********` placeholders are **filled back in from the current configuration**
  (matched by camera / user name), so a redacted export can be imported back without losing
  passwords.
- Imports are validated: the file must be valid JSON, every camera needs a `short` name, and an
  import that would leave **no admin user** is refused. Exports from **older versions** are
  upgraded on import (newer settings filled with defaults).
- **Automatic backups**: the current configuration is saved as
  `irisrs.json.<pre-import|pre-restore|pre-edit>-<time>.bak` before every import, restore and
  Settings-editor save. Names are unique even when several happen in the same second.
- **Backups list** in Settings: download any backup or **restore** it with one click (which itself
  backs up the current configuration first).
- Cameras are started, stopped or restarted to match the imported configuration without
  restarting IrisRS.
- Every export, import and restore is recorded in the **audit trail**.
- HTTP API (admin only): `GET /api/config/export[?secrets=0]`,
  `POST /api/config/import?mode=replace|merge`, `GET /api/config/backups`,
  `POST /api/config/restore?name=…`, `GET /api/config/download?name=…`.
- Command line: `irisrs --export-config [file] [--no-secrets]` and
  `irisrs --import-config <file> [--merge]` (backs up first), plus `--config <file>` to choose
  the configuration file.

### Added — Safe in-place updates
- **Automatic configuration upgrade**. On startup, IrisRS compares the `config_version` in
  `irisrs.json` with its own version and adds every setting introduced since then (top-level
  and per camera) with its default value. **Existing values are never changed.**
  - Nothing is added to user-owned sections (`groups`, `action_sets`, `macros`, PTZ `commands`,
    alarm `label_rules` / `plate_lists` / `procedures`, web `headers`). Demo groups, demo action
    sets and default users are never added to an existing install.
  - The pre-upgrade file is kept as `irisrs.json.v<old version>.bak`, and the console lists
    every setting that was added.
  - The upgrade only happens once (running it again changes nothing). `config_version` is now
    written to the file.
- `package.sh` build script for releases and a `.gitignore`.
- README section **"Updating to a new version"**: stop IrisRS → extract over the folder →
  `cargo build --release` → run as before.

### Changed
- **Release zips now have their files at the top level** (no `irisrs/` folder inside), so
  extracting into the existing install folder replaces the program files in place.
- Release zips **never contain** `irisrs.json`, its backups, the `data/` folder (recordings,
  database, thumbnails, evidence) or `target/`.

### Fixed
- Command-line `.json` arguments that belong to an option (such as `--export-config out.json`)
  are no longer mistaken for the configuration file.
- **Data-loss risk**: if `irisrs.json` contained invalid JSON, earlier versions started with
  default settings and could later save over the user's file. IrisRS now saves a copy as
  `irisrs.json.broken-<time>`, prints the parse error and stops without changing anything.

### Tested
- New unit test for migration: user values kept, new settings added, no demo groups or actions
  added, users not added, running it again changes nothing.
- New unit test for export/import: redaction, secrets restored on import, merge adds cameras
  and groups, and an import with no admin is refused (11 unit tests passing).
- Through the web API: export with and without passwords, replace import, merge import (added
  camera "gate" and group "Perimeter" while keeping the admin password), invalid import refused,
  backup listing, restore. Through the command line: export without secrets, merge import.
- Simulated update: an existing install (customized config without the newer settings, recordings
  and database) had the 0.0.5 zip extracted over it, followed by `cargo build --release` and a
  normal start. Settings were kept and upgraded, the backup was written, and every recording and
  database record was still there.

---

## [0.0.4] — 2026-10-30 — Security-Desk-style Live view: layouts, scroll-back playback, camera tree

### Added — Collapsible camera and group tree (left pane)
- A tree of the system, its groups and its cameras. Groups can be **nested** by using `/` in
  their names (for example `"Fire Department/Station 25": "cam1,cam2"`). An "All cameras" folder
  is always present, and remote cameras appear under "🌐 Federated sites".
- Search box filters cameras live. Each camera shows its online state and a PTZ/fixed icon.
- **Click** a camera to put it in the selected tile (the selection then moves to the next tile),
  **drag** a camera onto any tile, or **double-click** a folder to fill the tiles with its cameras
  (the tile pattern grows automatically if needed).
- **Hide area view** / **Show area view** button collapses the pane (remembered). The pane can be
  resized by dragging its edge.

### Added — Tile layouts
- Tile patterns **1, 4, 9, 16** plus "More…": **2×3, 1+5, 1+7, 1+12, 25, 36** (the "1+N"
  patterns have one large main tile).
- Numbered tiles. The selected tile has a yellow border, and a tile turns red while its camera is
  triggered. Status dots show online and recording.
- **Maximize** a tile (⤢ or double-click) and restore the previous layout; remove a tile (✕);
  **Clear all**.
- **Saved layouts**: "Save layout" stores the pattern and camera assignment on the server
  (`layouts` in config, `layout` / `layouts` JSON commands), shared across browsers and users.
  Pick one from the Layouts menu, or delete it. The current layout is also restored automatically
  in each browser.
- Fewer frames per second are streamed per tile in patterns larger than 9 tiles, to save bandwidth.

### Added — Live scroll-back on recorded video
- Every tile has a **timeline ruler** (default 5-minute window, like Security Desk):
  - HH:MM:SS tick labels with minor ticks
  - recorded footage shown as a light green band
  - motion/alert events as **green bars**
  - bookmarks as orange markers
  - the **purple "live" zone** at the right edge, labelled with the window size
  - an **orange playhead box** showing the current position
- **Click** the timeline to jump back to that moment. **Mouse wheel** or +/− zooms the window from
  1 minute to 7 days. Hovering shows the exact time.
- **Floating transport controls** appear over the video on hover: 👁 go live, 🎞 bookmark,
  ⏪ back 10 s, ⏸/⏯ play/pause, ⏩ forward 10 s, ⏺ record. A badge in the corner shows **● Live**
  or the playback time.
- Playback continues seamlessly into the next clip and **returns to live** automatically when it
  catches up.
- **Synchronize video**: plays every tile from the selected tile's time, for following an incident
  across cameras. **All live** returns every tile to live.
- New server endpoint **`/playback/{cam}?t=<unix time>`**. It finds the clip covering that time
  and streams it from the right offset as fragmented MP4. The seeking happens on the server with
  ffmpeg stream copy (no re-encoding), so scroll-back also works on the clip that is still being recorded.
- New JSON command **`timeline`**: recorded segments, alert markers and bookmarks for a camera
  over any time range.

### Added — Camera / PTZ control panel (right pane, collapsible)
- Shows **Live** or **Playback + time** for the selected tile.
- Transport: −60 s, −10 s, play/pause, +10 s, go live; playback speed 0.25×–16×; jump to a
  date and time.
- Manual **REC** start/stop, snapshot, bookmark, trigger and "run AI now".
- **PTZ pad** (8 directions + home), zoom in/out, and **presets 1–7** (click to go to a preset,
  right-click to save one). The PTZ section is disabled for cameras without PTZ.
- Tile tools: maximize, previous/next tile, clear tile. "Hide / show controls" toggles the panel
  (remembered).

### Changed
- The default demo camera now records **continuously** (10-minute clips) so scroll-back works
  immediately, and the default config includes a nested group example.
- The Live view now uses the full window (no page margins), with a bottom toolbar like Security Desk.

### Tested
- `/playback` returns valid H.264 MP4 starting at the requested offset in a clip that was still
  recording.
- In a headless browser: tree, 4-tile layout, live tiles, clicking the timeline switched tile 1
  to playback (video playing 4.6 s in, no errors) while tile 2 stayed live; control panel
  showed playback time.

### Known limitations
- Dragging the playhead along the timeline isn't supported yet (click to seek). There is no
  frame-by-frame stepping and no reverse playback.
- Audio is not included in playback.
- Federated cameras show live images only, with no remote scroll-back yet.

---

## [0.0.3] — 2026-10-30 — Enterprise VMS features (inspired by Genetec Security Center / Omnicast)

These features are modelled on Genetec Omnicast and Security Center capabilities: alarm management,
bookmarks, audit trails, health monitoring, case and evidence management with chain of custody,
tamper-proof export, privacy protection, AutoVu-style hotlists, people and vehicle counting,
visual tracking, maps (Plan Manager), federation and redundant archiving. IrisRS does not use any
Genetec code, protocols or branding.

### Added — Alarm management
- New **alarms** table and **Alarms** view. Each alarm has a **priority** (P1 = highest), a state
  (`active → acknowledged / investigating / forwarded → closed`, plus reopen) and a full history
  recording who changed it, when, and their comment.
- **Procedures**: operator instructions shown with each alarm (`alarms.procedures`: `default`,
  `hotlist`, or any source).
- Raised automatically when:
  - a camera with `alarm_priority` > 0 has a confirmed alert;
  - an alert's AI labels match `alarms.label_rules` (for example `{"person": 2}`);
  - a plate on an alarm list is seen (`alarms.plate_lists`, `badplates` = P1 by default). This
    covers plates IrisRS reads and plates pushed through the webhook.
- Repeat alarms within 30 seconds are merged into one, with a count.
- Manual alarms (`raisealarm`). An alarm counter in the header shows active alarms and links to the view.
- JSON: `alarmlist` (state filter, sorted active → priority → time), `alarm` (ack, investigate,
  close, reopen, forward, with comment), `raisealarm`.

### Added — Bookmarks
- 🔖 button on each live tile and a `bookmark` command. A bookmark saves the camera, time, a
  description, the user, a snapshot, and a link to the clip being recorded. The linked clip is
  **protected** so storage cleanup won't delete it.
- **Bookmarks** view with search; `bookmarks` and `delbookmark` commands.

### Added — Audit trail
- Every user action that changes something (and every search) is recorded with user, IP address,
  command and parameters. Passwords and session tokens are stripped before storing.
- **Audit** view and `audit` command (filter by user, action and date). Admin only.

### Added — Health monitoring and statistics
- **Health** view and `health` command: per-camera health score, online state, fps, recording
  state, restarts, offline count over 24 hours and last error, plus storage usage and the
  number of open alarms.
- Health events (camera offline / restart) are logged automatically by the watchdog.
- **Counting statistics** (`stats` command, also on the Health view): people, vehicles, animals and
  plates per hour (or any time interval), per camera. Uses the highest simultaneous count in each event.

### Added — Case management and chain of custody
- **Cases** view and `case` command (`create`, `get`, `add`, `remove`, `note`, `close`, `reopen`, `export`).
- Clips, alerts, plate sightings and bookmarks can be attached to a case with **+Case** buttons
  throughout the UI. Clips added to a case are protected from storage cleanup.
- Every change to a case is written to its **chain-of-custody** log (who, when, what).

### Added — Tamper-evident evidence export
- **Export signed package**: copies all of the case's media to `data/evidence/case<N>_<time>/`
  and writes a `manifest.json` (case, notes, custody log, metadata and the **SHA-256** hash of each
  file) and a `manifest.sig` (**HMAC-SHA256** signature using a server key in `db/evidence.key`).
- **Export with privacy blur**: the same package, with the camera's privacy regions blurred in the video.
- `verify` command and UI button: re-hashes every file and checks the signature. It reports
  `authentic` or lists the files that were tampered with or are missing (tested by editing a file
  after export).

### Added — Privacy protection
- Per-camera `privacy.rects` regions (0–1 coordinates) with `mode` set to `black` (filled boxes)
  or `blur`.
- Applied to the live view, the AI analysis images and **recordings**. If a camera has privacy
  regions, its recordings are re-encoded instead of stream-copied so the masking is burned in.

### Added — AutoVu-style hotlists
- Import hotlists from CSV (`plate,list,name,notes`) with the `hotlist` command or the upload box
  on the Plate lists view. Imported plates are added or updated in their lists.

### Added — Visual tracking
- Each camera can list `neighbors`. Clicking a live tile or map pin opens a large view with
  buttons to jump to neighboring cameras, so you can follow a subject from camera to camera.

### Added — Maps
- `maps` configuration: a floor plan or site image per map (uploaded from the Map view to
  `/api/map/{name}`; PNG, JPEG or SVG) with camera pins at x/y positions.
- Pins show live state (green online, red triggered, gray offline) and open the visual-tracking view.

### Added — Federation
- `federation` list of remote IrisRS servers (`name`, `url`, `user`, `pass`). Their cameras appear
  in `camlist` and the live grid as `[site] camera` (id `site:short`), with live images relayed
  through `/fed/{site}/image/{cam}`.

### Added — Redundant archiving
- `storage_mirror`: every finished clip is also copied to a second location, such as another
  disk or a NAS share, as a failover archive.

### Added — Layouts
- The live view now has a group selector and a column count (1–6 or automatic). The choice is
  remembered in the browser.

### Changed
- Default configuration gains `alarms`, `storage_mirror`, `federation`, `maps`, `layouts` and
  `exports`/`evidence` storage folders, and per-camera `alarm_priority`, `privacy`, `neighbors`
  and `location`.

### Fixed
- Plates pushed through `/api/event/{camera}` now raise hotlist alarms.
- Federation no longer calls itself in a loop when a server is federated with itself, and remote
  servers now receive credentials correctly (explicit Basic authentication).

### Tested
- New SHA-256 / HMAC-SHA256 implementations checked against standard test vectors.
- End to end: hotlist CSV import; hotlist hit raising a P1 alarm ("STOLEN1 red Ford F-150");
  AI alert raising a P2 alarm; acknowledge with comment; bookmark linked to the recording clip;
  case with alert, plate, bookmark and clip; signed export verified as authentic, then reported as
  tampered after a file was changed; health and counting statistics; audit entries; federated
  camera and relayed image; privacy blur visible in the live image; UI screens rendered in a browser.

### Known limitations
- Federation relays camera lists and live images. Remote alarms, clips and plates are not merged yet.
- Video Synopsis, facial recognition, people-flow/queue analytics, SIP intercom, access-control
  integration and a cloud archive tier are not implemented.
- The evidence signature proves a package came unaltered from this server. It is not a
  third-party (PKI) signature.

---

## [0.0.2] — 2026-10-30 — Axis camera support

### Added — Axis Communications cameras
- **Camera type `axis`**: give `host`, `user` and `pass` (and optionally `channel` for multi-sensor
  or encoder units, and `rtsp_port`), and IrisRS builds the VAPIX RTSP URLs itself:
  - Main stream: `rtsp://user:pass@host:554/axis-media/media.amp?camera=1&videocodec=h264`,
    used for recording.
  - Analysis sub-stream: `...&videocodec=h264&resolution=640x360&fps=10`.
  - Both can be changed with `main_params` / `sub_params` (for example `videocodec=h265`,
    `resolution=2688x1512`, `fps=15`, `compression=30`).
  - Special characters in usernames and passwords are URL-encoded automatically.
  - An explicit `url` / `sub_url` still overrides the generated URLs.
- **Axis PTZ over VAPIX** (`ptz.type: "axis"`, using `/axis-cgi/com/ptz.cgi`):
  - Continuous pan, tilt and diagonal moves, zoom, focus and iris, with adjustable `speed` (1–100)
    and an automatic stop after `pulse_ms`.
  - Home position, autofocus, and go to / set server presets by number.
  - Uses the camera's credentials when the PTZ section doesn't have its own.
  - ONVIF PTZ (`ptz.type: "onvif"`) also works with Axis.
- **HTTP Digest authentication** for all outgoing requests (curl `--anyauth`). Axis firmware
  requires Digest by default, so VAPIX calls work without lowering the camera's security.
- **`axis_io` action**: switches an Axis output port (relay, siren, light, door strike) on, off,
  or as a timed pulse, using `/axis-cgi/io/port.cgi`.
- **`axisprobe` JSON command**: queries a device through `basicdeviceinfo.cgi` and `param.cgi` and
  returns its model, product name, serial number, firmware, PTZ capability, supported resolutions,
  number of video sources and a **ready-to-paste camera configuration**.
- **Camera event webhook `/api/event/{camera}`** (GET or POST, authenticated):
  - Lets Axis action rules ("Send notification to HTTP recipient") trigger IrisRS directly, using
    the camera's own motion detection, AXIS Object Analytics, audio, tampering or I/O-input events.
  - Also accepts plate events from **AXIS License Plate Verifier** or any other edge LPR: field names
    such as `plate`, `plateText`, `plateUTF8`, `licensePlate`, `region`/`country`, `carMake`, `carModel`,
    `carColor`, `vehicleType`, `confidence` and an optional base64 `image` are recognized, at the top
    level or nested under `data`, `event` or `result`.
  - Plates pushed this way go into the same sighting log, plate lists and `on_plate` actions as plates
    IrisRS reads itself.

### Changed
- Cameras now restart automatically when their resolved stream URLs change, not only when the raw `url` changes.

### Fixed
- Numeric values in webhook JSON (for example `"confidence": 87`) are read correctly and scaled to 0–1.

### Tested
- New unit test for Axis URL generation and credential encoding (9 unit tests, all passing).
- Tested end to end against a mock VAPIX server: PTZ move, stop and preset requests, the device probe,
  and a plate pushed through the webhook (XYZ789, Volvo XC90, black).
- **Not yet tested on a physical Axis camera.**

---

## [0.0.1] — 2026-10-30 — Initial release

First working build of IrisRS, a video surveillance NVR written in Rust and modelled on the
Blue Iris 6 manual. It is a single executable that uses only the Rust standard library (no crates)
plus two external tools: `ffmpeg` for video and `curl` for outgoing HTTPS, SMTP and multipart requests.

### Added — Cameras and video
- Camera inputs: RTSP (TCP transport), HTTP/MJPEG, local video files (looped in real time) and
  `lavfi:` test patterns. Each camera can have a separate main stream and **sub-stream** (dual-streaming):
  the sub-stream is used for analysis and the main stream for recording, which keeps CPU use down.
- Per-camera worker thread. ffmpeg decodes a downscaled grayscale stream for motion detection
  (resolution and fps are configurable) and keeps a live JPEG updated about 4 times per second.
- **Watchdog**: if no frames arrive within the configurable timeout, the camera restarts automatically.
  The restart count and last error appear in the status.
- Changing a camera's configuration restarts it live; adding or removing a camera starts or stops
  its worker without restarting the program.
- Camera enable/disable, **pause** (for N minutes or indefinitely), and a per-camera
  **profile override**.
- Camera groups (`groups` in config). A group can be used as the `camera` filter in JSON commands.

### Added — Motion sensor and triggering
- Motion detection by comparing each frame against an adaptive background model, with
  **sensitivity** (0–100), **minimum object size** (% of zone), **make time** (ms) and
  rejection of global light changes.
- **Zones A–H**, each defined as a set of rectangles. Zones are reported with each alert and
  can be used in action-set conditions.
- Trigger state machine with **break time**, optional **re-trigger**, and external triggers
  (JSON, `/admin`, actions, other cameras).

### Added — Recording and clips
- Recording modes: `continuous`, `continuous_alerts`, `triggered`, `off`, plus **manual recording**
  (start, stop, toggle) at any time.
- Direct-to-disc **stream copy** (no re-encode) or re-encoding with a choice of encoder
  (`libx264`, `libx265`, `h264_nvenc`, `h264_qsv`, … with optional `crf`).
- Fragmented MP4 files, so a clip stays playable even if the process is killed. Clips are split
  when they reach the maximum clip length.
- **Snapshots** saved to the alerts folder.
- **Trim, convert and export** (copy / H.264 / H.265, optional burned-in timestamp) as a queued
  job with status `queued → active → done/error`.
- Clip download with HTTP Range support, so browsers can seek inside a clip.

### Added — Storage and database
- Storage folders (`new`, `stored`, `alerts`, `exports`, …), each with a **size limit (GB)**, an
  **age limit (days)** and an action when full: `delete` or `move:<folder>`. Housekeeping runs every
  minute. Clips that are recording or flagged/protected are never removed.
- Embedded database stored as append-only JSON-lines tables (`clips`, `alerts`, `objects`,
  `plates`, `known_plates`, `log`), compacted automatically. Preview images are stored separately
  in `db/thumbs` and can be replaced without losing records, the same two-tier split Blue Iris 6 uses.

### Added — AI: object recognition
- Pluggable AI providers:
  - `codeproject` / `deepstack`: a local CodeProject.AI Server or any DeepStack-compatible API
    (`/v1/vision/detection`). Everything stays on your network.
  - `platerecognizer`: Plate Recognizer Snapshot API (cloud, or their on-prem SDK by setting the URL).
- On each trigger, N frames are analyzed at a configurable interval. Every detected object is logged
  with label, confidence, bounding box, camera, time, alert id and image.
- **Color** is estimated for each person and vehicle: the torso area for people and the body area
  for vehicles is averaged with ffmpeg and named in HSV color space (red, orange, yellow, green,
  teal, blue, purple, pink, brown, black, white, silver, gray).
- **Alert confirmation and cancellation**: label lists support `,` (OR), `+` (AND), `:NN` (minimum
  confidence), and the special labels `vehicle`, `myplates`, `badplates` and `notmyplates`. Alerts
  that AI cancels are kept and can be viewed under "All incl. cancelled".
- **Analyze now** button and command, which runs AI on the live frame without needing an alert.
- `--analyze image.jpg` command-line option to test the AI provider on a single image.

### Added — License plate recognition (LPR/ALPR)
- Plates are read through the configured provider (`/v1/vision/alpr` or Plate Recognizer).
  Reading happens after a vehicle is detected, or over the whole image (`lpr_whole_image`),
  matching the behavior described in the manual.
- **Sighting log**: plate, first seen, last seen, **camera**, confidence, region, vehicle type,
  **make**, **model**, **color**, number of reads, best image and the linked alert.
- Plate Recognizer **MMC** returns make, model and color. With other providers, color comes from
  the IrisRS color estimator.
- **De-duplication**: repeat reads of the same plate on the same camera within `dedupe_seconds`
  update the existing sighting instead of creating new ones, keeping the image with the highest confidence.
- **Fuzzy merging** of near-identical misreads (Levenshtein distance ≤ `fuzzy_merge`) into the known plate.
- **Plate lists**: new plates are added automatically with status `new`. They can be moved to
  `myplates`, `badplates` or any custom list name, with a name and notes, and counters can be zeroed.
  Lists can be used in alert labels and action conditions (for example, alert only on `badplates`).
- Plate search: substring, fuzzy match, wildcards (`AB*12`, `A?C123`), camera, list, color, make
  and time range. **CSV export** at `/plates.csv`.
- Separate `on_plate` action sets per camera. Macros `&PLATE`, `&MAKE`, `&MODEL` and `&COLOR`
  are available in actions.

### Added — Natural-language search
- Search objects, plates and events in plain English, for example
  "red truck yesterday", "person with a dog last night", "white toyota after 5pm",
  "packages this week", "animals on backyard", "plate ABC*".
- Understands about 150 synonyms (people/kid/intruder → person, vehicle → car/truck/van/suv/…,
  animal/wildlife → dog/cat/deer/…, package/parcel/box, and more), colors, car makes, camera
  names, plate patterns and times (today, yesterday, this morning, last night, last N hours/days,
  this week, a weekday name, after/before a time).
- Requires every object mentioned to appear in the same event ("person with dog").
- Each result shows how the query was understood, including any words that were ignored.

### Added — Action sets (alerts and automation)
- Named action sets that can be assigned to `on_trigger`, `on_alert`, `on_plate` and `on_reset`.
- Conditions: shield state, profiles, cameras, zones, AI labels (OR/AND), excluded labels,
  plate lists, and hours of the day.
- Actions: web request (any method, headers, body, optional image upload), push (via web
  services such as ntfy or Pushover), **MQTT** publish (built-in MQTT 3.1.1 client), **email**
  with the alert image attached (SMTP through curl), **SMS** via an email gateway, run program,
  write to file, play sound, Sonoff/eWeLink DIY switch, change shield, change profile (with hold),
  camera command (trigger, record, snapshot, reset, PTZ preset), wait, and popup to the log.
- Macros in action text: `&CAM &NAME &TYPE &MEMO &PLATE &MAKE &MODEL &COLOR &ZONES &TIME
  &PROFILE &SYSTEM &ALERT_PATH &ALERT_DB %Y %m %d %H %M %S`, plus user-defined `macros`.
- `testaction` JSON command to fire an action set manually.

### Added — Shield, profiles and schedules
- Shield on/off: when off, actions do not run (each action set can override this with
  `require_shield: false`).
- Profiles 0–7 with names. Each camera lists the profiles it is active in.
- Weekly schedule rules (days, start and end times, including overnight ranges) that switch
  the profile, a default profile, and **hold** (manual override until released).

### Added — PTZ
- **ONVIF** PTZ: pan, tilt and zoom (continuous move with automatic stop after a pulse),
  home position, and go to / set presets, authenticated with WS-Security UsernameToken digest.
- Generic **HTTP** PTZ using URL templates per command (`{user}` / `{pass}` placeholders,
  `preset` with `{n}`).

### Added — Webserver and remote access
- Built-in HTTP/1.1 server (one thread per connection, keep-alive).
- Browser UI with a dark theme and these views: Live (MJPEG grid, trigger, snapshot, manual
  record, AI analyze, PTZ pad), Alerts (thumbnails, AI memo, confirmed/cancelled, play clip, flag),
  Clips (play, download, export, delete), Plates (live-updating sighting table with filters and CSV),
  Plate lists (manage myplates/badplates), Search (natural language), Log, and Settings (edit,
  save and export the full configuration). Shield toggle and profile selector are in the header.
- **JSON interface** at `/json`, compatible in style with Blue Iris: `login` (MD5
  `user:session:password` challenge, or user/pw), `logout`, `status` (set signal/profile/hold),
  `camlist`, `camconfig`, `trigger`, `ptz`, `alertlist`, `alertflag`, `cliplist`, `clipflag`,
  `delclip`, `delalert`, `objects`, `search`, `plates`, `platelist` (list/add/update/delete/zero),
  `log`, `sysconfig`, `testaction`, `dbreport`, `housekeeping`, `export`.
- **HTTP interface**: `/image/{cam}`, `/mjpg/{cam}?fps=`, `/thumb/{name}`, `/clip/{id}[?dl=1]`,
  `/admin?camera=x&trigger|snapshot|manrec|reset|enable=|pause=|profile=`, `/admin?profile=&signal=`,
  `/api/config` (GET/POST), `/plates.csv`.
- **Users**: admin and non-admin users, LAN-only users, per-user camera access lists,
  optional no-login access from the LAN, sessions (7-day idle timeout), HTTP Basic auth, and
  `?user=&pw=` for simple integrations. Login successes and failures are logged.

### Added — Administration
- Status and log, viewable in the UI, through JSON and in `db/log.jsonl`, with levels
  info, warn, error and alert.
- Import and export of settings: the whole configuration is a single JSON file.
- Command-line options: `--version`, `--help`, `--print-default-config`, `--analyze`.
- Unit tests for JSON, MD5/SHA-1/base64, dates, motion detection, color naming, plate
  globbing, schedule logic and time parsing. All pass.

### Known limitations (planned for upcoming releases)
- No built-in ONNX neural network yet. Object detection and LPR need a provider: CodeProject.AI
  (free, local) or Plate Recognizer (free tier and paid). A native in-process model is on the roadmap.
- Make/model recognition needs Plate Recognizer MMC. Color works with any provider.
- HTTPS is not served directly yet. Use a reverse proxy or tunnel (Caddy, nginx, Tailscale,
  Cloudflare Tunnel). The manual's HTTPS server is planned.
- Not yet implemented from the manual: pre-trigger buffer recording, audio analysis and audio
  triggers, timeline/scrubbing playback UI, webcasting/RTMP, image posting/FTP upload, a
  Windows-service installer, joystick and keyboard shortcuts, DIO hardware boards, DDE, and
  configuration sync between servers.
- Time zone is a fixed offset (`tz_offset_minutes`); there is no automatic daylight-saving change.
