# Releasing

Releases are notarized DMGs built by `.github/workflows/release.yml` when a `v*` tag is pushed.
The workflow creates a **draft** GitHub release; you publish it by hand.

## One-time setup

1. **Join the Apple Developer Program** (paid) and create a **Developer ID Application**
   certificate (Xcode → Settings → Accounts → Manage Certificates → + → Developer ID
   Application). Export it with its private key from Keychain Access as a `.p12` with a password.
2. **Create an App Store Connect API key** for notarization: App Store Connect → Users and Access
   → Integrations → App Store Connect API → Team Keys → +, role *Developer*. Download the `.p8`
   (only possible once) and note its Key ID and the Issuer ID.
3. **Add the repository secrets** (Settings → Secrets and variables → Actions):

   | Secret                | Value                                         |
   |-----------------------|-----------------------------------------------|
   | `MACOS_CERT_P12`      | `base64 -i DeveloperID.p12 \| pbcopy`         |
   | `MACOS_CERT_PASSWORD` | the `.p12` password                           |
   | `NOTARY_KEY_P8`       | the full text of `AuthKey_XXXXXXXXXX.p8`      |
   | `NOTARY_KEY_ID`       | the key's ID                                  |
   | `NOTARY_ISSUER_ID`    | the issuer ID                                 |

   Or with the GitHub CLI: `gh secret set MACOS_CERT_P12 < <(base64 -i DeveloperID.p12)` and so on.

To build a release on your own Mac instead (needs `rustup`, not Homebrew's `rust`):

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
xcrun notarytool store-credentials paradise-notary   # asks for Apple ID, team, app-specific password
SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" NOTARY_PROFILE=paradise-notary \
  scripts/release.sh
```

## Each release

1. Bump `version` in `Cargo.toml` (then `cargo check` to update `Cargo.lock`).
2. Move the changes in `CHANGELOG.md` under a heading `## [x.y.z] - YYYY-MM-DD`; the workflow uses
   that section as the release notes.
3. Commit, then `git tag vx.y.z && git push origin main vx.y.z`.
4. When the workflow finishes, check the draft release, download the DMG once to try it, and
   publish.

Notarization usually takes a few minutes, but a team's first submissions can sit "In Progress"
for an hour or more; `release.sh` waits up to two hours. `xcrun notarytool history` shows the queue.

`workflow_dispatch` (Actions → Release → Run workflow) runs the same build without a tag and keeps
the DMG as a workflow artifact, handy for testing the secrets.
