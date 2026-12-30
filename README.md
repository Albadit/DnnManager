# DNN Manager

DNN Manager runs DNN (DotNetNuke) websites on your PC's IIS. It creates them from a DNN release or from a backup,
clones, backs up, restores, upgrades and removes them, keeps them warm, and shows each site's state, logs, settings
and database in one window. It is written in Rust with [GPUI](https://gpui.rs), Zed's UI framework.

## Download

Every [release](https://github.com/Albadit/DnnManager.NET/releases) has a package per system:

| System | Package |
|---|---|
| Windows 10/11, x64 | `DnnManager-windows-x86_64.msi` |
| Windows 11, ARM | `DnnManager-windows-arm64.msi` |
| macOS, Apple silicon | `DnnManager-macos-arm64.dmg` |
| macOS, Intel | `DnnManager-macos-x86_64.dmg` |
| Debian / Ubuntu, x64 | `DnnManager-linux-amd64.deb` (also as `-x86_64.deb`) |
| Debian / Ubuntu, ARM | `DnnManager-linux-arm64.deb` (also as `-aarch64.deb`) |

`SHA256SUMS.txt` lists every file's checksum. The packages aren't code-signed yet: Windows SmartScreen and macOS
Gatekeeper ask before the first start (on macOS: **System Settings → Privacy & Security → Open Anyway**). If macOS
calls the app "damaged" (releases before 2.0.0-rc3), run `xattr -dr com.apple.quarantine "/Applications/DNN Manager.app"`
once - see the [user guide](.docs/user-guide.md#install).

**Experimental**: a new site can also run on oxiis in Docker instead of IIS - see the
[user guide](.docs/user-guide.md#sites-on-oxiis-experimental).

**IIS is Windows only**, so managing websites needs Windows. On macOS and Linux DNN Manager opens and says IIS
isn't available there - see the [user guide](.docs/user-guide.md#on-macos-and-linux).

## Build from source

```powershell
cargo build -p dnnmanager      # target\debug\DnnManager.exe
cargo test --workspace         # no IIS, SQL Server or administrator rights needed
```

Prerequisites and running against a stand-in IIS: [.docs/development.md](.docs/development.md).

## Structure

```text
crates/      the program: the window is crates/app, every other crate is a library it uses
assets/      the program's icons and the MSI's template
vendor/      third-party crates with a local fix
scripts/     packaging, releasing, versions, Linux build dependencies
.docs/       documentation and release notes
.github/     CI and the release workflow
```

What each crate holds and which may use which: [.docs/architecture.md](.docs/architecture.md#five-layers). Where new
code goes: [.docs/development.md](.docs/development.md#where-code-goes).

## Documentation

| | |
|---|---|
| [User guide](.docs/user-guide.md) | Installing, the pages, settings, troubleshooting |
| [Development](.docs/development.md) | Setting up, building, running, debugging, where code goes |
| [Architecture](.docs/architecture.md) | The five layers, crates, data flow, IIS, shared data, decisions |
| [Design system](.docs/design-system.md) | Colours, sizes and controls |
| [Testing](.docs/testing.md) | The tests, the stand-in IIS |
| [Test matrix](.docs/test-matrix.md) | What was tried in the running app, and what wasn't |
| [Releasing](.docs/releasing.md) | Versions, release notes, the release workflow and its packages |

## License

[MIT](LICENSE)
