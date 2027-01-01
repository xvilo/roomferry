# Signing in to Sonos

Most systems don't need this. RoomFerry talks to speakers directly over your network.
It offers a sign-in only when the speakers refuse local control or none are found.

Choose **Sign in** and log in to your Sonos account in the browser. If the browser can't
reach RoomFerry by itself afterwards, copy the address of the final page and choose
**Paste address**.

## What goes through roomferry.com

Sonos only gives tokens to an app that sends a client secret, and a desktop app can't
keep one. So the secret is on a service at `https://roomferry.com`, and RoomFerry uses
it twice:

- At sign-in the browser goes through it to Sonos and back, and RoomFerry sends it the
  code from Sonos to get the tokens.
- When the access token runs out, RoomFerry sends it the refresh token to get a new
  one.

The service passes these on to Sonos and stores nothing. The refresh token is stored on
your computer, in Windows Credential Manager, the macOS keychain or the Linux Secret
Service. Your Sonos password only goes to Sonos.

While the service can't be reached, signing in and renewing don't work. Streaming to
speakers that allow local control doesn't use it.

With a Sonos login, commands go through Sonos' servers, but speakers still fetch the
audio from this computer and must be able to reach it.

## Your own Sonos credentials (optional)

To sign in without roomferry.com, use a Sonos integration of your own. RoomFerry then
talks only to Sonos.

1. Host [`callback.html`](callback.html) on any HTTPS address you control, for example
   GitHub Pages. It only forwards the browser to RoomFerry on the same computer.
2. Create a Control Integration at <https://developer.sonos.com> and add that address
   as its redirect URI.
3. Fill in all three in the [settings file](../README.md#settings):

   ```json
   "sonos": {
     "client_id": "your key",
     "client_secret": "your secret",
     "redirect_uri": "https://example.com/callback.html"
   }
   ```

4. Choose **Sign in**.

The client secret sits in the settings file, so don't share that file. A login made one
way doesn't work the other way: if you were signed in, choose **Sign out** before
changing these three and sign in again after.
