# 🚀 Build and Release

## ✅ ข้อ 1 Validate

```bash
npm ci
npm run build:web
cargo test -p mint-core -p mint-cli -p mint-desktop
cargo check -p mint-desktop
```

## Desktop commands

- `npm start`: ตรวจ Rust/UI และ build แบบเร็วก่อนเปิดเมื่อโค้ดเปลี่ยน; ถ้า build ไม่ผ่านจะหยุด
- `npm run dev`: เปิด Desktop สำหรับพัฒนา พร้อม UI hot reload
- `npm run build:desktop`: build ตัวเต็มโดยไม่เปิดแอป
- `npm run package`: build ตัวเต็มและสร้างแพ็กเกจติดตั้ง

คำสั่งเดิมยังเป็น compatibility aliases; ขั้นตอน UI แยกไว้ให้ Tauri เรียกภายใน

## 📦 ข้อ 2 Build Desktop Bundles

```bash
npm run package
```

Tauri writes platform bundles under `target/release/bundle/`.

## 🚀 ข้อ 3 Automated GitHub Release

The release body is `Release_Note.md`, published verbatim by the workflow. Before
tagging, rewrite its top sections for the new version and keep the "First Run —
Unsigned Build Warnings" footer — see [`.github/RELEASE_TEMPLATE.md`](.github/RELEASE_TEMPLATE.md).
That footer stays until Windows/macOS code signing lands.

Pushing a semver tag starts the release workflow:

```bash
git tag v1.19.1
git push origin v1.19.1
```

The workflow runs one job per platform on GitHub Actions and publishes their
artifacts to the same tagged GitHub Release. Desktop bundles are renamed to
`mint-agent_<platform>_<arch>.<ext>`; the standalone CLI archive to
`mint-cli_<platform>_<arch>.tar.gz` (`.zip` on Windows):

| Platform | Job | Desktop bundle | CLI binary |
| --- | --- | --- | --- |
| Linux (`ubuntu-latest`) | `linux` | `mint-agent_linux_x86_64.deb`, `mint-agent_linux_x86_64.tar.gz` | `mint-cli_linux_x86_64.tar.gz` |
| Windows (`windows-latest`) | `windows` | `mint-agent_windows_x64.exe` | `mint-cli_windows_x64.zip` |
| macOS (`macos-latest`, arm64) | `macos` | `mint-agent_macos_arm64.dmg` | `mint-cli_macos_arm64.tar.gz` |

- `mint-agent_linux_x86_64.deb` — Debian package (`target/release/bundle/deb/`).
- `mint-agent_linux_x86_64.tar.gz` — portable bundle of the `mint-desktop`
  binary (`target/release/bundle/tar/`).
- `mint-agent_windows_x64.exe` — NSIS installer (`target/release/bundle/nsis/`).
  Currently **unsigned**, so SmartScreen shows an "unknown publisher" warning
  on first run.
- `mint-agent_macos_arm64.dmg` — disk image containing `Mint.app`
  (`target/release/bundle/dmg/`). **Ad-hoc signed, not notarized** — Gatekeeper
  blocks it until the user right-clicks the app and chooses Open, or runs
  `xattr -cr /Applications/Mint.app`. arm64 only; no Intel build.
- `mint-cli_<platform>_<arch>.tar.gz` / `.zip` — the standalone `mint` CLI, built with
  `cargo build --release -p mint-cli` (`target/release/mint[.exe]`) after
  `npm run build:web`, which embeds the web UI so `mint web` works without a
  checkout. `MINT_REQUIRE_WEB_ASSETS=1` fails the build if it is missing. No Rust
  toolchain needed to run it: download, extract, and run `mint`. Each archive
  holds that single binary and has a matching `.sha256`; `install.sh` and
  `install.ps1` depend on these names and fall back to the uncompressed names
  used up to v1.19.0. The macOS binary is ad-hoc signed / not notarized, so clear
  its quarantine flag after extracting: `xattr -d com.apple.quarantine ./mint`.

Development checkouts read `Release_Note.md` at runtime from the checkout used
for the build. Editing it does not invalidate the CLI/Desktop development build.
Rust keeps a fallback snapshot in `OUT_DIR`, rather than including the source
Markdown directly. Missing, unreadable or empty live notes use that snapshot.

Shipping builds set `MINT_BUNDLE_RELEASE_NOTES=1` to track and embed the latest
notes and disable live checkout reads. The release workflow sets this for all
platforms, and `npm run package` sets it automatically for Desktop packages.
For a manual standalone CLI release from a checkout, run
`MINT_BUNDLE_RELEASE_NOTES=1 cargo build --release -p mint-cli` on Linux/macOS
(or set the environment variable before running Cargo on Windows). Source
packages without `.git`, including npm installs, bundle notes automatically.
Packaged Desktop builds do not validate the development launcher cache; the next
development start builds its own live-notes variant.

The same workflow can be started manually from the Actions tab with
`workflow_dispatch`; manual runs upload workflow artifacts but only tag-triggered
runs publish a GitHub Release.

## 🔐 ข้อ 4 Signed Updates

The updater requires a configured release endpoint, a public key in the Tauri config, and signed
release artifacts. Exercise update installation against the published endpoint before promoting a
release.

## 📤 ข้อ 5 Publish to npm

To publish the repository package to the npm registry as a public scoped package:

1. **Log in to npm** (if not already logged in):
   ```bash
   npm login
   ```

2. **Publish the package** (since `@pheem49/mint` is a scoped package, you must specify public access):
   ```bash

   npm publish --access public
   ```

*Note: You must bump the version number in `package.json` before publishing a new version.*






## Mint Companion

The optional character app is a separate npm workspace and Cargo binary in the same repo. Run `npm run dev:companion`, `npm run build:companion`, or `npm run package:companion -- --bundles deb|nsis|dmg` (choose one bundle type for your OS). Its UI builds to `out/companion`; the binary is `target/release/mint-companion`. Release jobs collect main Mint artifacts before building Companion, then attach `mint-companion_linux_x86_64.deb`, the Linux portable `.tar.gz`, `mint-companion_windows_x64.exe`, and `mint-companion_macos_arm64.dmg`. Both apps share the repo version but have independent application identifiers and installers. See `docs/MINT_COMPANION.md` for transport and manual GUI checks.
