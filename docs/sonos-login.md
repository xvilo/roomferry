# Signing in to Sonos

Most systems don't need this. RoomFerry talks to speakers directly over your network.
It offers a sign-in only when the speakers refuse local control or none are found.

Sonos has no public login for desktop apps: every app needs its own developer
credentials, and the login must return to a public HTTPS address. One-time setup:

1. Host [`callback.html`](callback.html) on any HTTPS address you control, for example
   GitHub Pages. It only forwards the browser to RoomFerry on the same computer.
2. Create a Control Integration at <https://developer.sonos.com> and add that address
   as its redirect URI.
3. In RoomFerry choose **Open settings file** and fill in:

   ```json
   "sonos": {
     "client_id": "your key",
     "client_secret": "your secret",
     "redirect_uri": "https://example.com/callback.html"
   }
   ```

4. Choose **Sign in**.

If the browser can't reach RoomFerry by itself, copy the address of the final page and
choose **Paste address**.

The refresh token is stored in Windows Credential Manager, the macOS keychain or the
Linux Secret Service. The client secret sits in the settings file, so don't share that
file. With a cloud login, commands go through Sonos' servers, but speakers still fetch
the audio from this computer and must be able to reach it.
