---
name: release
description: Prepare and follow an IrisRS release, from version number to published checksum
disable-model-invocation: true
---

Release the work on the current branch. Never push, merge or publish without the user's yes for that step.

1. **Check the branch.** `git fetch`; the branch starts from `origin/main`, is not `main`, and has nothing uncommitted that the user doesn't know about.
2. **Check the version.** `version` in `Cargo.toml` and `Cargo.lock` match, and `gh release view irisrs-v<version>` finds no release. If it is already published, raise the last number.
3. **Check the changelog.** `CHANGELOG.md` has a `## <version>` section that covers every change since the last release (`git log`, `git diff origin/main`). Changes that can break someone's setup are in bold.
4. **Test, both at the same time.** `cargo test --locked` and `cargo build --release --locked`. Stop if either fails.
5. **Update `HANDOFF.md`:** current status, what is not proven on real equipment, next steps.
6. **Commit** on the branch, then ask whether to push.
7. **After the push,** give the user the pull request link and a description to paste: what changed, what to check after updating, what was not tested.
8. **After the merge,** confirm the commit is in `origin/main`, wait for the build of that commit in the background, then report the SHA-256 of `IrisRS-Setup-<version>.exe` from the release.
9. **Give the server steps:** back up `irisrs.json` and `data` into a new folder inside `C:\ProgramData\IrisRS`, run the installer over the old version, and what to check. The user does these; the server can't be reached from here.
