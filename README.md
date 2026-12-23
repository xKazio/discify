<img src="assets/logo.svg" width="96" alt="">

# Discify

Discord shows the songs you play on Spotify, but not the podcasts. Discify fills that gap: it sets a status with the episode, show, cover and time bar that looks like the one for songs.

While music is playing it does nothing and leaves the status to Discord.

## Install

1. Download `discify.exe` from the [latest release](https://github.com/xKazio/discify/releases/latest).
2. Run it. It has no window, only a tray icon.

The first launch adds Discify to Windows startup. You can turn that off in the tray menu. The exe is not signed, so SmartScreen may warn you about it.

You need Windows 10 or 11 and the desktop apps of Discord and Spotify.

To uninstall, untick **Start with Windows**, click **Quit** and delete the exe.

## How it works

- Windows media controls report what Spotify is playing. Episodes have no artist and no track number, which tells them apart from songs.
- The episode ID comes from Spotify's local player files, and the cover from Spotify's public oEmbed endpoint. No login or API key.
- The status goes to the Discord app over its local RPC.

It checks every 2 seconds and uses about 20 MB of RAM.

## Limitations

- Only sees playback on the same PC, not on your phone.
- The local player files are undocumented. If Spotify changes them, the cover may disappear.
- The Spotify icon next to "Listening to Spotify" is missing. Discord only draws it for its own integration.
- Not tested with the Microsoft Store version of Spotify. The cover will probably be missing there.

## Build

```
cargo build --release
```

If you publish a fork, create your own [Discord application](https://discord.com/developers/applications) and change `CLIENT_ID` in `src/discord.rs`.

## License

[MIT](LICENSE). Not affiliated with Spotify or Discord.
