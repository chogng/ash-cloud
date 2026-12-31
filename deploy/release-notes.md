### Upgrading from v0.1.0

The built-in updater now verifies GitHub HTTPS using bundled public roots. The v0.1.0 executable cannot download this fix itself. Stop the server and back up your data first. Use `brew update && brew upgrade ash-cloud` for Homebrew installations. For portable installations, verify the new archive against `SHA256SUMS` and replace only the executable. Keep your original data directory and startup options. Check existing data with `ash-cloud admin check` before restarting.

### Install

Run Ash Cloud on a trusted LAN. The single executable includes the console, HTTPS server and SQLite. Only the host needs to install it for sharing, sites, files and collaboration.

### macOS and Linux

```sh
curl -fsSL https://github.com/chogng/ash-cloud/releases/latest/download/install.sh | sh
"$HOME/.local/bin/ash-cloud" up
```

Homebrew users can run `brew install chogng/tap/ash-cloud` and `ash-cloud up`.

### Windows x64

```powershell
irm https://github.com/chogng/ash-cloud/releases/latest/download/install.ps1 | iex
ash-cloud up
```

In Ash Desktop, open **Settings → Ash Cloud** to pair. Keep the displayed code private. To run only on this computer, use `up --local`.

### Maintenance

- Check portable installations with `ash-cloud update --check`. Run `ash-cloud update` to install a newer stable release. Preview removal with `ash-cloud uninstall`.
- On Linux, `ash-cloud service install` enables and starts a systemd user service. Stop a manually started server first.
- Homebrew manages its own updates and removal. Stop the server and back up data before changing versions.
- The archives below are version-specific. Check them against `SHA256SUMS`. macOS uses an ad hoc signature without notarization. Windows has no publisher signature.

[中文安装与升级指南](https://github.com/chogng/ash-cloud/blob/main/QUICKSTART.zh-CN.md) · [Documentation](https://github.com/chogng/ash-cloud#install-a-release)
