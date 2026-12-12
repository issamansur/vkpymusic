# yajarvis-plugin-vkpymusic

[![Downloads across all releases](https://img.shields.io/github/downloads/Moby812/yajarvis-plugin-vkpymusic/total.svg)](https://github.com/Moby812/yajarvis-plugin-vkpymusic/releases)

**[YaJarvis](https://github.com/newfpv/YaJarvis)** plugin (`kind: "rust"`, `api: 1`) that can **search for and play VK music right on the speaker**. It is a Rust package (a standalone binary), so unlike a Lua plugin it can download and decode audio itself and output sound through ALSA (`aplay`) — the same way the YaJarvis core does.

## Installation

In the YaJarvis web panel open **Connections → Plugins → Unofficial (community)**, find the `vkpymusic` plugin and install it, or upload `jarvis-plugin-arm64.zip` manually (release archives already contain everything needed — "plug and play").

## Requirements

- YaJarvis **0.10.28 or newer** (contract `provides: ["music"]`).
- A VK token for audio (see below).
- Music is output through `aplay` into the same ALSA mixer as Jarvis's voice. If something is playing simultaneously via Alice/YouTube, a sound-device conflict is possible.

## VK sign-in

The plugin has **two alternative ways to authorize**. Use only one: either fill in **login and password** (+ confirmation code if needed), or provide a **ready token**. You do not need to fill both at the same time.

1. **Login and password.** Fill in both fields (and `otp_code` with 2FA). On the first music request the plugin tries to sign in and get a token. If two-factor authentication is enabled, VK requests a code — you can enter it by voice command **«вк код <число>»** (or the `vk_submit_code` tool), or pre-fill the **«Код подтверждения входа (OTP)»** setting and the plugin enters it itself on the first music request.
2. **Ready token.** Leave the login and password fields empty, and paste into the **Ready VK audio token** field (bottom of settings) a token obtained via the vkpymusic library (class `TokenReceiver`). Use this option if login/password auth did not work (for example, VK asked for a captcha):
   ```bash
   pip install vkpymusic
   ```
   ```python
   from vkpymusic import TokenReceiver

   tr = TokenReceiver(login, password)
   if tr.auth():
       print(tr.get_token())  # copy this token
   ```

> **Why you can't just take a browser token.** VK opens the music API only to mobile-client tokens (the ones `TokenReceiver` issues). A regular browser token has no access to the `audio.*` methods.
>
> **Why curl-impersonate is needed.** VK rejects requests whose TLS fingerprint (JA3/JA4) and HTTP/2 headers look like a bot (regular `curl.exe`, `ureq`). The vkpymusic library bypasses this via `curl_cffi` with `impersonate="chrome110"`. The plugin does the same but bundles the **`curl-impersonate`** binary from the [curl-impersonate](https://github.com/lwthiker/curl-impersonate) project and calls it for all requests to oauth and the audio API. On devices without system CA certificates, certificate verification is disabled (`--insecure`) — this does not change the TLS fingerprint, so the Chrome 110 impersonation is preserved.
>
> **Captcha note.** The vkpymusic library solves VK-captcha by opening a browser (Selenium). There is no browser on the speaker, so if VK requests a captcha (usually after a suspicious sign-in or frequent attempts), auto-login will not work — you must paste a ready token obtained on a computer via `TokenReceiver`. This is a rare scenario.

## How music plays (HLS)

VK does not serve music as a direct mp3 but as an **HLS stream** (m3u8 playlist + MPEG-TS segments of ~5 seconds), sometimes encrypted with **AES-128**. Since there is no ffmpeg on the speaker and GStreamer is baked into a closed system library, the plugin parses the stream itself:

- parses m3u8 (including master → media playlists);
- downloads and, if needed, decrypts segments (AES-128-CBC);
- demuxes MPEG-TS (PAT → PMT → audio PID);
- decodes mp3 (via `minimp3`) or AAC (via `symphonia`);
- resamples to mono PCM and outputs it to `aplay`.

**Streaming start.** HLS tracks do not play "download everything → then play" but stream instead: the plugin quickly downloads only the playlist and the first (~5-second) segment, starts sound right away, and downloads/decodes the remaining segments on the fly. So the track starts almost instantly, without a ~10-second pause for a full download.

**Decoded-audio cache.** Regular mp3 tracks are decoded into memory and cached by id (up to 20 tracks). This makes repeated starts and seeking of the same track instant — without re-downloading and re-decoding.

## Jarvis player

The plugin is declared as a music source (`provides: ["music"]`), so it connects to the **core's standard player** through the `music` RPC contract:

- starting music goes through the standard `play_music` tool (VK source); the track appears in the web player on the main page / `/player` and via `/api/music`;
- quick voice commands and the physical pause button work;
- automatic pause during Jarvis's speech (`volume`-ducking) and mutual pause with Alice.

A separate `vk_play` tool is not needed: when music is requested, the model uses `play_music`, which the core routes to our source itself.

### Player features

- **Queue and auto-advance.** If an artist/group is requested (e.g. «включи в вк группу кино»), the plugin builds a queue of up to 44 most popular tracks: the first plays immediately, the rest play in order — tracks replace each other automatically, without silence. A specific song («Кино Кукушка») plays on its own, without a queue.
- **Genres.** The command «включи [жанр]» (jazz, rock, classical, etc.) plays popular tracks of that genre as a queue via `audio.getPopular`.
- **Seeking.** `seek` commands from the web panel and voice work across the whole track, taking the duration into account.
- **Covers.** The playing track's poster is shown in the web panel; covers of "recently played" (up to 12 tracks) and the queue are also loaded into cache.
- **Liked tracks.** On the command «включи понравившиеся» the plugin takes VK "My Audio", shuffles them and builds a full queue.
- **Likes.** The like button in the panel and the voice commands «поставь/убери лайк» set a like via `likes.add` + `audio.add` (saving to "My Music") and remove it via `likes.delete`. The real like state is reflected in the web panel.
- **Recently played.** The history of the last played tracks (up to 12) is shown in the panel and bounded in memory so the cache does not grow forever.

### Tools (for the LLM)
- `vk_search` — search music in VK and return a list (without playback).
- `vk_login` — sign in with login and password and get a token.
- `vk_submit_code` — enter a sign-in confirmation code (SMS/app/digit phone call).

### Quick voice commands
- «стоп музыка» / «останови музыку» — stop.
- «пауза» — pause.
- «продолжи музыку» / «продолжить» — resume.
- «что играет» / «какая музыка» — status.
- «вк код <число>» — enter a two-factor confirmation code.
- «проверь вк токен» — check the token and show the profile.
- «включи [артист]» — play the artist's popular tracks as a queue.
- «включи [артист] [песня]» — play a specific song.
- «включи [жанр]» («джаз», «рок», «классика»...) — play popular tracks of a genre as a queue.
- «включи понравившиеся» / «любимые» — play liked tracks shuffled as a queue.
- «следующий» / «дальше» / «другой трек» / «переключи» — switch to the next track in the queue.
- «поставь лайк» / «убери лайк» — like/unlike the current track.

## Plugin settings

Field order in the settings (in the YaJarvis panel):

- `login` (text) — VK login (with the password).
- `password` (password) — VK password.
- `otp_code` (password) — sign-in confirmation code (the last 4 digits of the number VK will call on the first music request, or SMS/app code). Filled only for login+password auth with 2FA enabled.
- `pause_on_talk` (bool, enabled by default) — pause music while Jarvis is talking. Without it Jarvis's reply is inaudible over the music.
- `token` (password, at the very bottom) — ready VK audio token, an alternative to the login+password pair.

## Building from source

```sh
scripts/release.sh            # build jarvis-plugin-arm64.zip (default)
```

The script needs: `rustup` with the `aarch64-unknown-linux-musl` target, `cargo-zigbuild`, `zig`, `jq`, `zip`. The script builds `jarvis-plugin-arm64.zip`.

> **About the curl-impersonate bundle.** For requests to VK the plugin needs the `curl-impersonate` binary with a Chrome 110 fingerprint (and the `curl_chrome110` wrapper). In **GitHub Actions** (workflow `release.yml`) they are downloaded automatically and included in the archive — the release zip is "plug and play", nothing needs to be added manually.
>
> For a local build `scripts/release.sh` calls `scripts/fetch_curl.sh arm64` itself, which downloads and unpacks a ready static (musl) binary into the `curl-impersonate-arm64/` directory. Then at the packaging stage the binary is stripped so the archive stays small (~3–4 MB, ~6–7 MB installed). So for arm64 one command is enough:
>
> ```sh
> scripts/release.sh arm64     # downloads curl-impersonate + curl_chrome110, builds and packages the archive
> ```
>
> Only **arm64** is supported (the architecture of most speakers). armv7 was removed from the build.

The repository also contains the GitHub Actions workflow `.github/workflows/release.yml` — on a push of a `v*` tag GitHub builds the archive itself and publishes it in a Release.

## Publishing to the catalog

- The repository is **public**, **not archived** and **not a fork**.
- The repository name is `yajarvis-vkpymusic` (matches the `id` in `plugin.json`).
- Under **About → Topics** the topics `yajarvis-plugin` and `yajarvis-media` are added.
- A regular (not Draft / not Pre-release) **GitHub Release** with the `jarvis-plugin-arm64.zip` asset is published.

## Limitations

- Requires `aplay` on the speaker (present in the YaJarvis core).
- Playback comes from a VK HLS link: if the link expires, the track will not play (a fresh search is needed).
- A sound conflict with Alice/YouTube is possible during simultaneous playback.

## License

MIT (the original vkpymusic library is distributed under MIT, see [LICENSE](LICENSE)).