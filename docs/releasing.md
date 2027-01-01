# Releasing

## Make a release

1. Set `version` in `Cargo.toml` and run `cargo check`, so `Cargo.lock` follows. Commit.
2. Tag and push: `git tag v0.1.0`, then `git push origin main v0.1.0`.
3. The **Release** workflow tests, builds and packages the app for Windows, macOS and
   Linux. If all three succeed, it drafts a GitHub release with the files and their
   checksums.
4. Download the files from the draft, try them, and publish the draft.

Publishing is what sends the update to everyone: installed copies pick it up within a day
or so. They ignore drafts, pre-releases and tags without a release, and only look at the
release GitHub marks as **latest**. Keep the names of the files, `RoomFerry-<version>-setup.exe`,
`-macos.zip` and `-linux-x86_64.tar.gz`, because the app reads the version from them. The
Mac app only installs an update signed by the same Apple developer team, and the Linux
program only updates itself when `LICENSE-libxkbcommon.txt` is next to it, as in the package.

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
Apple Developer ID, so macOS blocks downloaded copies until the user allows them.

To make a copy that opens without a warning, with a Developer ID Application certificate
in your keychain:

```sh
xcrun notarytool store-credentials roomferry --key AuthKey_XXXXXXXXXX.p8 --key-id XXXXXXXXXX --issuer <issuer id>
SIGN_IDENTITY="Developer ID Application" scripts/macos/bundle.sh
ditto -c -k --keepParent dist/RoomFerry.app dist/RoomFerry.zip
xcrun notarytool submit dist/RoomFerry.zip --keychain-profile roomferry --wait
xcrun stapler staple dist/RoomFerry.app
spctl --assess --type execute --verbose dist/RoomFerry.app
```

If Apple turns the app down, `xcrun notarytool log <id> --keychain-profile roomferry` says why.

## Turn on macOS signing

Without signing, the Mac app in a release is one that macOS blocks until the user allows it.
With `MAC_SIGNING` set, a tag makes the workflow sign the app and the driver inside it with
a Developer ID, send the app to Apple's notary service and staple Apple's answer to it. It
then opens without a warning, also offline. This needs a paid Apple Developer account.

1. Create a **Developer ID Application** certificate. Only the account holder can. In
   Keychain Access, choose **Certificate Assistant > Request a Certificate From a
   Certificate Authority** and save the request to disk. Upload it at
   [developer.apple.com](https://developer.apple.com/account/resources/certificates/add),
   download the certificate and open it. An "Apple Development" certificate doesn't work
   for this.
2. In Keychain Access, under **login > My Certificates**, export that certificate as a
   `.p12` file with a password. If it isn't listed there, the certificate landed in the
   System keychain; drag it to **login**.
3. In [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api), create
   a team API key with the role **Developer** and download the `.p8` file. Apple lets you
   download it once.
4. Store them in the `release` environment of the GitHub repository:

```sh
base64 -i certificate.p12 | gh secret set MAC_CERTIFICATE --env release
gh secret set MAC_CERTIFICATE_PASSWORD --env release
gh secret set APPLE_API_KEY --env release < AuthKey_XXXXXXXXXX.p8
gh variable set APPLE_API_KEY_ID --body XXXXXXXXXX
gh variable set APPLE_API_ISSUER --body <issuer id, shown above the list of keys>
gh variable set MAC_SIGNING --body apple
```

The workflow signs only when it runs on a tag. Run by hand from a branch, it builds the
unsigned app.

The certificate is valid for five years. Apps signed with it keep working after that, but
new releases need a new certificate in `MAC_CERTIFICATE`.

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
