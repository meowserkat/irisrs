# IrisRS

Camera recorder (NVR) in Rust; ffmpeg does the video. Read [HANDOFF.md](HANDOFF.md) first: status, design decisions, next steps.

## Commands
- Test: `cargo test --locked` (about 15 seconds; one test needs ffmpeg on the PATH)
- Release build: `cargo build --release --locked`
- Release: the user types `/release`

## Rules
- The development PC is not the IrisRS server. Real cameras, email and the AI server can only be checked by the user there: give steps, and never report those as tested.
- Work on a branch from `main`. A merge to `main` publishes when the version is new, so every change to the program raises `version` in `Cargo.toml` and `Cargo.lock` and gets a line in `CHANGELOG.md`.
- Keep the compact style with long lines. Don't run `cargo fmt`: it would rewrite the whole project.
- No new libraries without asking. HTTPS is the only reason there are any.
- A new command or page needs a role in `cmd_role` or `path_role` (`src/web.rs`), and its results must be limited to the user's cameras (`can_see`).
- Never show or log passwords, keys or stream addresses with a login. The audit log removes them by field name (`src/web.rs`).
- Settings and recordings must survive errors: change the list only after the file action worked, and report failed saves.
- Don't change the build settings in `Cargo.toml` and `.cargo/config.toml`: they avoid compiler crashes on Windows.
- The repository is public: no names, addresses or camera details from the real server.
