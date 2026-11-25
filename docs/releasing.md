# Releasing Byron

A tag builds `byron-studio` (the desktop app) and `byron` (the command line
and MCP server) for Linux and Windows, self-tests what it built, and attaches
the files to a draft GitHub Release (`.github/workflows/release.yml`).

| Platform | Files | Self-tested |
|---|---|---|
| Linux x64 | `byron-<tag>-Linux.tar.gz` | The archive, unpacked into an empty folder, under xvfb |
| Windows x64 | `byron-<tag>-Windows.zip` | The archive, unpacked into an empty folder |
| Windows x64, stable tags | `byron-<tag>-Windows-x64.msi`, a per-user installer | Installed into a scratch folder, self-tested there, then uninstalled |

Each platform also gets `checksums-<platform>.txt` (SHA-256).

"Self-tested" means `scripts/selftest-artifact.sh`: every user journey of
`byron-studio --selftest`, run on the real window. It uses the `byron` next to
the app for the steps that compare the palette with `byron do`. The self-test
keeps its project, journal, settings and keys in its own folder, so nothing of
the author's is read or written.

## Tagged release

Set the same version in `app/Cargo.toml` and `crates/byron-cli/Cargo.toml`,
then push a semantic-version tag:

```sh
git tag v0.2.0
git push origin v0.2.0
```

The workflow checks that both manifests match the tag. Tags containing `-`
are marked as prereleases and get no MSI: Windows Installer versions are
numbers only, so a prerelease and its release would share one. Review the
draft release, then publish it by hand.

The workflow also runs on `workflow_dispatch`, and on any pull request that
changes the release files. In those runs it builds and self-tests everything,
the MSI included, and keeps the files as workflow artifacts for 14 days
instead of releasing them.

## Runners and credentials

- The Linux leg runs on the repository's self-hosted runner (`sg-byron`),
  with its own target directory beside CI's.
- The Windows leg needs a hosted `windows-latest` runner. When the hosted
  quota is exhausted it queues; it never falls back to Linux.
- Both legs fetch the private `splatterfacegames/jethaforge` repository
  through `scripts/configure-shared-stack-auth.sh`, with the
  `BYRON_SHARED_STACK_DEPLOY_KEY` Actions secret, as CI does.

## The Windows installer

`installer/byron.wxs` is built with WiX v5 (`dotnet tool install --global
wix --version 5.0.2`) by `scripts/build-msi.sh <byron-studio.exe> <byron.exe>
<out.msi>`.

- **Where it installs:** per user, with no administrator rights, into
  `%LOCALAPPDATA%\Programs\Byron`. Pass `INSTALLFOLDER=<folder>` to
  `msiexec /i` to install elsewhere.
- **What it adds:** a Start menu shortcut and an Apps & features entry. A
  newer MSI replaces an older one.
- **The author's work is left alone.** Projects are folders the author
  chooses. Settings and preferences are in `%APPDATA%\com.jethac.byron`.
  Provider keys are in Windows Credential Manager under the service `byron`.
  Uninstalling leaves all of these in place.
