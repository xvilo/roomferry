# Releasing

## Make a release

1. Set `version` in `Cargo.toml` and run `cargo check`, so `Cargo.lock` follows. Commit.
2. Tag and push: `git tag v0.1.0`, then `git push origin main v0.1.0`.
3. The **Release** workflow tests, builds and packages the app for Windows, macOS and
   Linux. If all three succeed, it drafts a GitHub release with the files and their
   checksums.
4. Download the files from the draft, try them, and publish the draft.

Publishing is what sends the update to everyone on Windows: installed copies pick it up within a day
or so. They ignore drafts, pre-releases and tags without a release, and only look at the
release GitHub marks as **latest**. Keep the installer's name, `RoomFerry-<version>-setup.exe`,
because the app reads the version from it.

A release can't be recalled from computers that already installed it. To undo one, publish a
higher version. Anyone who can publish releases here can run code on users' computers, so
protect the GitHub account with two-factor authentication.

Running the workflow by hand from the **Actions** tab builds everything without making a
release. It also opens the Linux program on several distributions, so do that after changing
its packaging.

## Build the Linux package locally

The script runs in a container, because the program needs at least the glibc version it was
built with:

```sh
docker run --rm -v "$PWD:/src" -v "$HOME/.cargo:/root/.cargo" -v "$HOME/.rustup:/root/.rustup" \
  -e CARGO_TARGET_DIR=/src/target/portable -e PATH=/root/.cargo/bin:/usr/sbin:/usr/bin:/sbin:/bin \
  ubuntu:20.04 /src/scripts/linux/package.sh
```

The result is in `dist/linux`.

## Build the macOS app locally

`scripts/macos/bundle.sh` makes `dist/RoomFerry.app` on a Mac. It is not signed with an
Apple Developer ID, so macOS blocks downloaded copies until the user allows them. Set
`SIGN_IDENTITY` to sign it with one; the workflow doesn't do that or notarize the app yet.

## Build the Windows installer locally

```powershell
cargo install cargo-about --version 0.9.3 --locked --features cli
./scripts/windows/package.ps1 stage
./scripts/windows/package.ps1 installer
```

The result is in `dist\release`. Use it for testing only: an exe built on your own computer
contains paths with your user name. Share the one that GitHub builds. The script
downloads Inno Setup, checks its hash and does not install it.

## Turn on Windows signing with Azure Artifact Signing

Signing is off until `SIGNING` is set. Azure accepts organisations in the EU, but
individuals only in the US and Canada; see
[Microsoft's requirements](https://learn.microsoft.com/azure/artifact-signing/quickstart).

1. In Azure, create an Artifact Signing account, pass identity validation and create a
   **Public Trust** certificate profile.
2. Create an app registration. Give it the role **Artifact Signing Certificate Profile
   Signer** on the signing account.
3. Add a federated credential to it for GitHub Actions: this repository, entity type
   **Environment**, name `release`. GitHub can then sign in without a stored password.
4. In the GitHub repository, limit the `release` environment to tags matching `v*`, and
   set these Actions **variables** (none of them is secret):

| Variable | Value |
| --- | --- |
| `SIGNING` | `azure` |
| `SIGNING_ENDPOINT` | The account's endpoint, such as `https://weu.codesigning.azure.net/` |
| `SIGNING_ACCOUNT` | Name of the signing account |
| `SIGNING_PROFILE` | Name of the certificate profile |
| `AZURE_CLIENT_ID` | Application ID of the app registration |
| `AZURE_TENANT_ID` | Directory ID |
| `AZURE_SUBSCRIPTION_ID` | Subscription ID |

The workflow signs the app and the installer, and fails if a signature isn't valid. The
uninstaller that Inno Setup generates is not signed.

SignPath, the free alternative for open-source projects, signs through its own service
and needs different steps in the workflow. It also asks for a release to exist first.

New apps get a SmartScreen warning until enough people have downloaded them, signed or
not. Signing keeps that reputation from one version to the next.
