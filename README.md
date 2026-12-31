<div align="center">

<img src="data/icons/hicolor/256x256/apps/io.github.kyleraykbs.Kubecord.png" width="112" alt="Kubecord logo">

# Kubecord

**A Discord client for Linux, Windows, macOS and Android, built from scratch in Rust.**

Native on every one of them: GTK4/libadwaita on the desktop, Jetpack Compose on Android. No Electron, no webview, no patched official client, FULL screen-share support.

[![License: GPL v3](https://img.shields.io/badge/license-GPL--3.0--only-blue.svg)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-Linux%20%7C%20Windows%20%7C%20macOS%20%7C%20Android-5865f2.svg)
![Rust](https://img.shields.io/badge/rust-1.98%2B-orange.svg)
![GTK4](https://img.shields.io/badge/GTK-4%20%2B%20libadwaita-4a86cf.svg)
![Nix](https://img.shields.io/badge/built%20with-Nix-5277c3.svg)

<img width="1720" height="1018" alt="image" src="https://github.com/user-attachments/assets/2b5d3bcb-eebc-40bc-a53e-9573532e877b" />

</div>

---

The Linux community has been shackled by the official Discord client for far too long! I thought someone else would do it, but I guess if you want something done right (or done at all) you gotta do it yourself. Welcome to your liberation from Electron!

Please open issues if you have suggestions for features or find any bugs. I've tested the client extensively, but I'm sure I missed *something*.

## Contents

- [Installation](#installation)
- [Is it safe to use?](#is-it-safe-to-use)
- [Features](#features)
- [Not supported yet](#not-supported-yet)
- [Building](#building)
- [Files](#files)
- [Development](#development)
- [License](#license)

## Installation

Pick the one for your system and open it for the steps.

| Package | For |
| --- | --- |
| **Windows** | Windows 10 and 11 |
| **macOS** | Macs with an Apple chip, macOS 14.2 and newer |
| **Android** | Android 10 and newer |
| **Flatpak** | Any Linux distribution |
| **AUR** (`kubecord-git`) | Arch Linux and its derivatives |
| **.deb** | Debian 13, Ubuntu 25.04 and newer |
| **AppImage** | Ubuntu 26.04, Fedora 44, Arch and newer |
| **Nix** | NixOS, or Nix on any distribution |
| **From source** | Anything else |

<details>
<summary><b>Windows</b>: 10 and 11</summary>

<br>

Download [`Kubecord-Setup.exe`](https://github.com/kyleraykbs/Kubecord/releases/latest/download/Kubecord-Setup.exe) and open it.
Windows may warn that it does not know the app: choose More info → Run anyway.
Kubecord tells you of new versions and installs them when you say so.

</details>

<details>
<summary><b>macOS</b>: 14.2 and newer, on an Apple chip</summary>

<br>

Download [`Kubecord-macOS.dmg`](https://github.com/kyleraykbs/Kubecord/releases/latest/download/Kubecord-macOS.dmg), open it and drag
Kubecord onto Applications. Apple does not know the app, so the first start is
refused: allow it under System Settings → Privacy & Security → Open Anyway.
From then on Kubecord tells you of new versions and installs them when you say
so. (The `Kubecord-macOS.zip` in a release is the same app, for the updates.)

</details>

<details>
<summary><b>Android</b>: 10 and newer</summary>

<br>

Download [`Kubecord-Android.apk`](https://github.com/kyleraykbs/Kubecord/releases/latest/download/Kubecord-Android.apk) on the phone and
open it. Android asks whether your browser may install apps. Kubecord tells you
of new versions, and Android asks once more before the first one is installed.

</details>

<details>
<summary><b>Flatpak</b>: any Linux distribution</summary>

<br>

Install it from Kubecord's own Flatpak repository, which also adds the
repository so `flatpak update` keeps it current:

```sh
flatpak install --user https://kyleraykbs.github.io/Kubecord/io.github.kyleraykbs.Kubecord.flatpakref
```

Or add the repository first, then install:

```sh
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists kubecord https://kyleraykbs.github.io/Kubecord/kubecord.flatpakrepo
flatpak install --user kubecord io.github.kyleraykbs.Kubecord
```

Updates are signed with the repository's key. Each
[release](https://github.com/kyleraykbs/Kubecord/releases) also has a
`Kubecord.flatpak` file you can install directly with
`flatpak install --user Kubecord.flatpak`;
from 3.0.0 on it gets its updates from the repository too.

</details>

<details>
<summary><b>AUR</b>: Arch Linux, Manjaro, EndeavourOS, …</summary>

<br>

> [!NOTE]
> AUR registration is closed at the moment, so `kubecord-git` isn't on the
> AUR yet. Until it is, build the same package from this repository, or use
> [Nix](#installation) (it works on Arch too).

Build and install it with the PKGBUILD in this repository:

```sh
git clone https://github.com/kyleraykbs/Kubecord.git
cd Kubecord/packaging/aur/kubecord-git
makepkg -si
```

Once it's published, it will install with your AUR helper:

```sh
paru -S kubecord-git    # or: yay -S kubecord-git
```

</details>

<details>
<summary><b>.deb</b>: Debian 13, Ubuntu 25.04 and newer</summary>

<br>

Download `kubecord_*_amd64.deb` from the latest
[release](https://github.com/kyleraykbs/Kubecord/releases) and install it,
which also pulls in the GStreamer plugins it needs:

```sh
sudo apt install ./kubecord_*_amd64.deb
```

On niri and other compositors like it, Debian 13's own GTK crashes at start;
use the Flatpak there.

</details>

<details>
<summary><b>AppImage</b>: Ubuntu 26.04, Fedora 44, Arch and newer</summary>

<br>

Download `Kubecord-x86_64.AppImage` from the latest
[release](https://github.com/kyleraykbs/Kubecord/releases), then:

```sh
chmod +x Kubecord-x86_64.AppImage
./Kubecord-x86_64.AppImage
```

Kubecord tells you of new versions and puts them in the file's place when you
say so.

The AppImage has no captcha view: if Discord asks for a captcha when you log
in with email and password, log in with a token instead.

</details>

<details>
<summary><b>Nix</b>: NixOS, or Nix on any distribution</summary>

<br>

Run it without installing:

```sh
nix run github:kyleraykbs/Kubecord
```

Install it into your profile:

```sh
nix profile install github:kyleraykbs/Kubecord
```

Or use the NixOS or Home Manager module, which can also set Kubecord's
settings declaratively (any you leave out stay changeable in the app):

```nix
# In your flake's inputs:
kubecord.url = "github:kyleraykbs/Kubecord";

# NixOS: in your modules
kubecord.nixosModules.default
{ programs.kubecord.enable = true; }

# Home Manager: in your imports
kubecord.homeManagerModules.default
{ programs.kubecord = { enable = true; settings.use_24_hour_time = true; }; }
```

See [docs/nix.md](docs/nix.md) for the options, how declared and in-app
settings combine, and every setting.

</details>

<details>
<summary><b>From source</b>: anything else</summary>

<br>

You need Rust 1.98 or newer, clang, and the development packages for GTK 4.14
or newer, libadwaita 1.7 or newer, WebKitGTK 6.0, PipeWire, Opus and GStreamer
(base, good, bad, ugly and libav, plus the gtk4 and pipewire plugins).

```sh
git clone https://github.com/kyleraykbs/Kubecord.git
cd Kubecord
cargo build --release -p kubecord
./target/release/kubecord
```

</details>

Then log in with your **email and password** (2FA, SMS codes and captchas are
handled) or paste a **user token**. Only the resulting token is kept: your
password and codes are never stored or logged.

## Is it safe to use?

> [!WARNING]
> Third-party clients are *kinda* against Discord's Terms of Service and *can*
> get an account banned. The risk is quite low, as Discord mainly looks for
> self-botting and mass friending (for scam prevention). Kubecord does its best
> to use the API the way the official client does.

<details>
<summary><b>The Terms of Service lines this <i>may</i> touch, and why the risk is low</b></summary>

<br>

**"using any unauthorized software designed to modify the services"**

While there technically are modifications to the original intent, they are
minor. Many other projects like Vesktop and Vencord allow for plugin
modifications that do much more, and those are generally considered low risk.
This project is slightly more risky, as it recreates the API interaction in full
rather than tacking onto the existing app. Its modifications are basic and try
to be respectful, for example:

- Hide whether you're typing
- See stream details
- Search GIF favorites
- Keep a local log of deleted and edited messages (only what Discord already
  sends the client; nothing is fetched to log it)

**"scraping our services without our written consent, including by using any robot, spider, crawler, scraper, or other automatic device, process, or software"**

Kubecord doesn't automate any scraping or messaging. It simply lets *you*
interact with Discord just like you normally would.

**"copying, dismantling, or reverse engineering any of our services or using our intellectual property without permission"**

You aren't reverse engineering anything by using this client. We did use
*other people's* clients as a reference, and reverse engineering was required to
make them, but we never reverse engineered the Discord app itself. Clients like
Vesktop and Vencord did the same.

**"trying to gain access to, intentionally overburdening, or attacking our systems"**

Kubecord doesn't try to bypass any rate limits or flood Discord's servers. If a
limit isn't enforced on the client's side yet, though, it *could* look like that
to Discord, say if you spam somewhere with a rate limit I haven't implemented.

**In summary:** nothing here is malicious, and that's where the main ban risk
is. Discord tends to ban for MASS calls or really suspicious API behavior.
Kubecord tries to be respectful to the API, but I can't promise no call will
ever get flagged. From my own use, it seems very unlikely. Be respectful and a
ban is unlikely; friending people is the most likely place to get one.

</details>

<details>
<summary><b>What Kubecord does to avoid getting flagged</b></summary>

<br>

**It looks like Discord's website in Chrome.** Kubecord was checked against
captures of the real website, request by request (every action, and how each
was checked: [docs/web-client-parity.md](docs/web-client-parity.md)):

- **The connection itself**: TLS through BoringSSL (Chrome's own library) with
  Chrome's handshake, and Chrome's HTTP/2 settings. A typical Rust or Python
  client is easy to tell apart from a browser before it sends a single request.
- **The identity**: the current Chrome version (checked against Google at
  startup) and Discord's current build number (read from discord.com), with
  the same headers, cookies and session details the website sends.
- **The gateway**: the website's login message and features, its heartbeats
  (including whether you're at the app), its compression, and the same
  messages at the same moments (opening a server, a DM, a call).
- **Each action**: sending, uploading, reacting, editing, slash commands,
  friend requests and joining servers send the same fields the website does,
  including where in the app they came from.
- **How much it fetches**: messages are loaded in the website's page sizes,
  profiles are kept for a few minutes instead of being fetched on every click,
  and member searches wait for you to stop typing.

**Safety limits.** The quickest way to get banned is doing what spammers do:
lots of new DMs, friend requests or server joins in a short time, the same
message in many channels, or going through many profiles. Kubecord asks
before you do these quickly, and stops past a limit until enough time has
passed. They can be turned off in Settings → Advanced, behind a big warning.

**Things it can't hide:**

- Kubecord doesn't send the website's analytics, shop, or quest requests.
  Plenty of people block analytics anyway, and faking them would be riskier.
- Several accounts signed in to one Kubecord share an IP address and an
  install, so Discord can tell they're on the same machine (just like
  several accounts in one browser). If one gets banned, the others may be
  looked at too.
- Chrome talks to discord.com over HTTP/3 when the network allows it;
  Kubecord only uses HTTP/2. Plenty of networks block HTTP/3, so Chrome on
  HTTP/2 is common, but it is a difference.
- Kubecord has no `cf_clearance` cookie. A browser gets it by running
  Cloudflare's JavaScript check on discord.com, which Kubecord can't do.
- Voice and video use Discord's UDP protocol, as the desktop app does; the
  website uses WebRTC.

The smaller differences are listed in
[docs/web-client-parity.md](docs/web-client-parity.md#what-isnt-matched).

</details>

## Features

### Voice and video
- **Voice calls**: send and receive audio, and see who's talking.
- **Per-user volume**: turn anyone up or down, boosted up to 5×.
- **Call sounds**: Discord's own join, leave, mute and deafen sounds with individual volume adjustment.
- **Sound packs**: Discord's Retro, Bubble, Ducky, Lofi, ASMR, Discodo, Halloween
  and Winter sounds, with the current season's used by themselves.

  <img src="https://github.com/user-attachments/assets/e46c6fed-7ef3-4d15-b2d2-158508b4c13e" width="653" alt="A voice call">

- **Screen share and webcam, with audio**: share the whole desktop, one window,
  or a dummy node for any patchbay.

  <img src="https://github.com/user-attachments/assets/9b550203-9f33-472f-8f1e-3b2de301846b" width="360" alt="Screen-share audio options">

- **Honest preview**: the screen-share preview shows the *encoded* stream, so
  what you see is what others see (barring connection stutters).
- **Stream details**: debug info for streams you share *and* streams you watch.
- **Fine-tuning**: MANY stream settings, so you're in full control.
- **DM and group calls**: including showing when the other side is being rung.
- **Side chat**: a voice channel's own text chat beside its call.
- **Stage channels**: speakers and audience, raising your hand, and for
  moderators starting the stage, setting its topic and inviting people up.
- **Soundboard**: Discord's sounds and your servers', played to the call (and
  heard when others play them), with right-click to preview. Whoever plays one
  gets a blue ring and its emoji; there's a soundboard volume and one per person.
- **Voice processing**: noise suppression with DeepFilterNet, RNNoise or both, as
  strong as you like, echo cancellation, automatic gain, input sensitivity and a
  microphone test, plus your microphone's bitrate and loss protection for a
  weak connection.
- **Stream previews**: hover someone's live stream to see it without joining,
  see who's watching yours, and pick the preview of your own (a still of the
  stream, or a picture of your choice).
- **Call controls**: a bar over the call while you point at it, a timer for
  how long you've been in, and per-user volumes remembered.
- **Activities**: Discord's Activities (its golf game, chess, Wordle, …).
  Start one from a call or from the message box in any channel or DM, join
  one from the call or from a Game Invitation card, and see who's playing.
  Optional Activity mods and a Web Inspector for tinkering.

  <img src="https://github.com/user-attachments/assets/74427ba5-3679-47b1-b78c-f0f7fddfb376" width="420" alt="Voice settings">

### Chat
- **Messages**: send, edit, reply, react, pin and forward.
- **Inbox**: your recent mentions, filtered by server, by whether that server
  notifies you, and by @everyone and role mentions.
- **Message requests**: DMs from people you haven't accepted wait under
  Message Requests (with Discord's spam guesses apart) to accept or ignore.
- **Polls**: vote, see results, end your own, and create them.
- **Voice messages**: play them with their waveform, and record your own.
- **Search**: a results panel beside the chat, across the whole server or a
  DM, with every filter Discord has (from, mentions, has, dates, channel,
  pinned, author type, links and files), its tabs and sort orders. Type
  filters (`from:ada has:image`) or pick them in the Filters dialog.
- **Long messages**: a counter shows the length limit, and anything longer is
  sent as several messages automatically.
- **Media**: images, videos and GIFs with a zooming viewer; right-click any of
  them to copy the link, open it in a browser or save it. Videos play right in
  the chat, with buttons for a larger view, a window of their own and full
  screen, and carry on when you move them there.
  YouTube videos have the same controls there, with speed and captions, and
  go on in a corner of the window when you open another chat. Twitch links
  play in the site's own player. (On Windows they open in a window where the
  chat cannot show them.)
  Other websites' videos play in the chat when
  [yt-dlp](https://github.com/yt-dlp/yt-dlp) is installed (the Nix package
  brings it).
- **Attachments**: embeds and files (with download), and previews of files
  before you send them. Drop or paste files to upload them; a picture that's
  too large can be compressed to fit. Remove the link previews from your own
  messages.
- **GIFs**: every kind (MP4, GIF, …), with favorites and search (including
  partial favorites search, matched by link).
- **Emoji**: server and standard emoji with a picker, `:shortcode:` emoji as
  you type, and optionally Discord's own emoji artwork, even in the message box.
- **Stickers**: all of them, including Discord's animated stock stickers, sent
  from a sticker picker (your servers' and Discord's on their own tabs); and
  "Wave to say hi" on join messages.
- **Spellcheck**: with suggestions on right-click.
- **Typing indicators**: with an option to hide your own.
- **Apps and bots**: slash commands with autocomplete and file options;
  buttons, select menus and forms; app commands on users and messages; Add
  App to install a bot's app to a server or your account.
- **Message logger**: keeps deleted messages (shown in red) and edit history,
  locally only, with separate keep times for text and media, and size limits
  that drop the largest media first.
- **Share mode**: pick a range of messages, redact or add single ones, and
  export it as a picture or text, to the clipboard or a file.
- **Admin tools**: everything available, including channel and server settings,
  and uploading a server's emoji, stickers and sounds.
- **Threads**: start one from a message or on its own (private ones too), see
  a channel's open and closed ones, search them, and follow, close, reopen or
  lock them.
- **Forums**: posts with their pictures and tags, sorted, filtered and
  searched, back to the oldest; write your own, with files and tags.

### Servers
- **Server list**: drag servers to reorder them, drop one on another to make a
  folder, and name and colour folders. Or keep the list sorted by how often you
  use each server, with pins for the ones you want on top.
- **Voice at a glance**: a badge on servers where people are in voice, and who's
  there when you hover.
- **Drag and drop**: reorder channels and categories, and move people between
  voice channels.
- **Create or join**: make a server (optionally a Community server from the
  start) or join one by invite.
- **Community**: turn an existing server into a Community server (or back),
  with its rules and updates channels made for you if you like.
- **Owner tools**: transfer ownership to another member, or delete the server.
- **Two-factor**: when Discord asks for your authenticator code, a backup code
  or your password before something sensitive, Kubecord asks for it too.

### Profiles
- **Last seen**: when someone offline was last online, in their DM, their
  profile and the friends list. Discord doesn't tell, so it's what your own
  Kubecord saw while it was running.
- **Your profile**: edit it, including status, notes and bio.
- **Other people's profiles**: view anyone's, with their status, bio and notes,
  the devices they're on (a phone replaces the status dot for people on
  mobile), and their linked accounts with each service's logo.
- **The Board**: favorite games, games in rotation and more, with what people
  say about them. Point at a game (or tap it on the phone) to read about it.
- **Activity**: what someone does right now, with a clock, and what they did
  lately.
- **Nitro looks**: animated banners, avatars, decorations, profile effects and
  frames, profile colors, the fonts, colors and effects of names, server tags
  and role icons. Each has its own switch in the settings.
- **Mutuals**: friends and servers you share.

### The app
- **No Electron**: native GTK4 and libadwaita (Compose on Android), the biggest
  feature of them all!
- **Updates**: Kubecord tells you when there is a new version and what is new
  in it, and installs it when you say so on Windows, macOS, Android and as an
  AppImage. Settings → Updates has a button to check, the release notes, and a
  switch for checking by itself.
- **Multiple accounts**: with a default account to open on.
- **Notifications**: desktop notifications, with per-server and per-channel
  settings.
- **Settings**: extensive, and settable from Nix too (see [docs/nix.md](docs/nix.md)).
- **Theming**: follows your GTK colors (Stylix compatible), or uses Discord's
  own themes (Dark, Ash, Onyx and Light, plus the Classic ones), with
  Discord's font optional.
- **Transparency**: a see-through background with adjustable opacity.

  <img width="600" alt="Kubecord with a transparent background" src="https://github.com/user-attachments/assets/ab7c98be-4eb6-4d38-b36c-92a870cdda3d" />

## Not supported yet

- Push-to-talk and voice keybinds
- Server events
- Sending super reactions
- AutoMod and onboarding settings

**On Android** there is also no:

- Activities (Discord's games in calls)
- Pinned servers, or sorting servers by use
- A stereo microphone, or settings for its bitrate and loss protection
- Discord's emoji artwork and square icons

## Building

With Nix (recommended):

```sh
nix run              # build and run
nix build            # build; the result also installs the desktop entry and icons
nix develop          # a shell with everything for cargo
cargo run -p kubecord
```

The flake provides GTK4, libadwaita, GStreamer with the plugins Kubecord uses,
libopus, rlottie (for Discord's animated stickers) and the Rust toolchain
(1.98+). The packaged build wraps the GStreamer
plugin path and GTK schemas. New files need `git add` before `nix build`, as the
flake only sees tracked files.

Packaging lives in `flatpak/` (the Flatpak manifest; run
`python3 flatpak/cargo-sources.py` after changing `Cargo.lock`) and
`packaging/` (the AUR PKGBUILD, the .deb and AppImage build scripts, and the
Flatpak repository's files). Pushing a `v*` tag runs
`.github/workflows/release.yml`, which builds the .deb, AppImage and Flatpak,
publishes the Flatpak repository on GitHub Pages and makes a release.
`scripts/release-files <version>` then adds the Windows installer, the Mac app
and the Android app, which are all built on Linux, as below. With `[skip ci]` in
the tagged commit nothing runs on GitHub, and everything can be built and
uploaded from one computer; `.github/workflows/pages.yml` then only copies a
finished Flatpak repository to GitHub Pages. Before the tag, set the version in
`Cargo.toml` and write `docs/releases/<version>.md`: Kubecord shows it to people when it offers
them the update.

### For Windows

From Linux, with Nix. This makes the installer, `target/windows/Kubecord-Setup.exe`
(`--zip` instead makes a folder to unpack anywhere):

```sh
nix develop .#windows -c cargo build --release -p kubecord --no-default-features
nix develop .#windows -c python3 packaging/windows/bundle.py \
    target/x86_64-pc-windows-gnullvm/release/kubecord.exe target/windows --installer
```

### For macOS

From Linux too, with Nix. This makes `target/macos/Kubecord-macOS.zip`; more
is in [docs/macos.md](docs/macos.md):

```sh
nix develop .#macos -c cargo build --release --no-default-features \
    --features webrtc-apm -p kubecord
nix develop .#macos -c python3 packaging/macos/bundle.py \
    target/aarch64-apple-darwin/release/kubecord target/macos --zip
```

The `.dmg` is made from that app on a Mac, as only Apple's tools can:

```sh
packaging/macos/dmg Kubecord.app Kubecord-macOS.dmg
```

### For Android

With Nix. This makes `android/app/build/outputs/apk/release/app-release.apk`:

```sh
nix develop .#android -c bash -c 'cd android && gradle :app:assembleRelease'
```

## Files

| What | Where |
| --- | --- |
| Accounts (tokens, mode 0600) | `$XDG_CONFIG_HOME/kubecord/accounts.json` |
| Settings | `$XDG_CONFIG_HOME/kubecord/settings.json` |
| Message log | `$XDG_DATA_HOME/kubecord/logger/` |
| Image, emoji and font cache; log file | `$XDG_CACHE_HOME/kubecord/` |

That is on Linux. On **Windows** the first two are in `%APPDATA%\kubecord`, the
message log is in `%LOCALAPPDATA%\kubecord\data` and the cache in
`%LOCALAPPDATA%\kubecord\cache`. On **macOS** they are in
`~/Library/Application Support/kubecord` and `~/Library/Caches/kubecord`.

On Linux, Windows and macOS tokens are stored in plain text on purpose (a
local, single-user client; a keyring would add a daemon requirement). On
Android they are encrypted with a key in the phone's Keystore.

## Development

### How it works

On the desktop the UI is GTK4/libadwaita and inherits the system Adwaita colors,
so it follows your GTK theme. The Android app is Kotlin with Jetpack Compose,
over the same Rust code as the desktop. Media is GStreamer. Voice uses Discord's UDP voice protocol
directly: SRTP with `aead_xchacha20_poly1305_rtpsize` (or AES-256-GCM when
offered) and DAVE end-to-end encryption through the `davey` crate. Each account
has its own gateway connection, REST client and at most one voice connection.

### Layout

```
crates/kc-core      snowflakes, accounts, tokens, super-properties
crates/kc-http      REST v9, rate limits, uploads, app commands
crates/kc-gateway   user gateway, heartbeat, identify/resume
crates/kc-state     Discord models and the event reducer
crates/kc-voice     voice gateway, UDP/SRTP/RTP, DAVE, streams
crates/kc-media     GStreamer capture, Opus, H.264, rendering
crates/kc-app       what the desktop and Android apps share
crates/kc-ui        GTK4/libadwaita application
crates/kc-android   the Rust side of the Android app
android/            the Android app (Kotlin, Compose)
crates/kc-probe     protocol probe CLI
crates/kubecord     application entry point
data/               desktop entry and icons
```

### Matching the web client

Every request, gateway message and header Kubecord sends is meant to match
discord.com in stock Chrome. What it does for each action, and how it was
checked, is in [docs/web-client-parity.md](docs/web-client-parity.md). The
tools to capture Kubecord and Chrome doing the same thing and compare them
are in [tools/wirecheck](tools/wirecheck/README.md). After changing a
request, compare it against a capture of the website.

### Demo mode

`KUBECORD_DEMO=<mode>` runs the interface against a made-up, offline account (no
Discord connection), for trying things out and taking screenshots. The modes are
listed at the top of `crates/kc-ui/src/demo.rs`.

```sh
KUBECORD_DEMO=default cargo run -p kubecord
```

### Protocol probe

`kc-probe` talks to Discord directly, without the interface:

```sh
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- user
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- guilds
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- channels <guild-id>
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- messages <channel-id>
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- watch
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- voice <guild-id> <channel-id>
KUBECORD_TOKEN=<token> cargo run -p kc-probe -- voice <guild-id> <channel-id> --stream --screen
```

`voice` joins a channel and speaks and receives; with `--stream --screen` it
starts a Go Live screen share through the XDG desktop portal. Add `--no-audio`
to test the voice handshake without opening the microphone or speaker.

## License

Kubecord is free software, licensed under the
[GNU General Public License v3.0 only](LICENSE).
