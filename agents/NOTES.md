# Notes

## Protocol facts that cost exploration

- User tokens cannot use twilight or serenity: both force the `Bot ` prefix
  (`twilight-gateway` `ConfigBuilder::new`). The gateway and REST are ours.
- Discord's user gateway is v9 JSON. IDENTIFY carries `capabilities`,
  `client_state.guild_versions`, `properties` (super-properties) and `presence`;
  it does **not** carry `intents` or `shard` for this client shape.
- DAVE is mandatory for voice since 2026-03-02; a client without it is closed
  with 4017. The voice gateway reports `dave_protocol_version` in op 4; MLS
  messages are binary opcodes 25–31 with a 2-byte sequence prefix on receive.
- DAVE group id is the channel id for a voice connection, and
  `rtc_server_id - 1` for a Go Live stream connection.
- Voice transport can be UDP (`select_protocol: "udp"`, SRTP rtpsize modes) or
  WebRTC. UDP is the documented primary path and carries audio, camera and
  streams; it avoids per-SSRC transceiver renegotiation. Chosen: UDP.
- SRTP rtpsize: encrypt payload only; AAD is the RTP header (12 bytes plus the
  4-byte extension preamble when X is set); append the 16-byte tag, then the
  4-byte nonce counter. Nonce buffer is 12 bytes (AES-GCM) or 24 (XChaCha), the
  counter in the first four bytes, the rest zero.
- Go Live is a second voice connection, not a mode of the parent. Main gateway
  op 18 creates, op 19 deletes, op 20 watches, op 22 pauses; the stream server
  details arrive as `STREAM_CREATE` and `STREAM_SERVER_UPDATE` keyed by
  `stream_key = guild:<guild>:<channel>:<user>` (or `call:<channel>:<user>`).
- Voice heartbeat is op 3 JSON `{t, seq_ack}` with `seq_ack` from the last
  binary opcode sequence number.
- The UGREEN `2b89:5389` capture card is single-claimant. Never open
  `/dev/video0` while OBS may be using it; camera capture goes through the
  XDG camera portal and the code excludes UGREEN/MACROSILICON nodes.

## Environment gotchas

- `reqwest` 0.12 with `rustls-tls-webpki-roots`, not 0.13: 0.13's `rustls`
  feature always uses `rustls-platform-verifier` and fails in the Nix build
  sandbox with "No CA certificates were loaded from the system".
- The `opus` crate builds Opus with CMake; use `opus2` (links the system
  libopus through pkg-config) instead.
- `ashpd`'s `pipewire` feature pulls the `pipewire` crate, which runs bindgen:
  the build needs `clang` and `LIBCLANG_PATH`.
- GStreamer plugin paths are not implicit in `nix develop`; the flake shell
  exports `GST_PLUGIN_SYSTEM_PATH_1_0`, and the packaged binary wraps it.

## Abaddon parity findings (2026-11-17)

Reference: `reference-projects/abaddon` (uowuo/abaddon, commit 7b3a4ff).

- **READY guilds carry channels.** Abaddon calls `ProcessNewGuild` for every
  guild in READY, not only GUILD_CREATE, and attaches the enclosing guild id to
  each embedded channel. Our reducer previously inserted them with
  `guild_id: None`, so `guild_channels()` returned nothing and the sidebar
  said "No channels". Fixed in `State::merge_guild_channels`; GUILD_CREATE is
  now also covered. Regression tests are in `kc-state`.
- **Web identity, not desktop.** Abaddon sends `browser: "Chrome"`, no
  `client_version`, capabilities `4605`, and `client_state` with
  `guild_hashes` / `highest_last_message_id` / read-state versions. Our old
  `client_state: {guild_versions:{}}` and `capabilities: 0` were the wrong
  shape. Live Lambda test: READY now returns the test guild with four channels.
- **Voice endpoint includes a port.** Use the full `VOICE_SERVER_UPDATE`
  endpoint (`host:port`) in `wss://.../?v=9`; stripping the port caused a 4006
  "Session is no longer valid".
- **Arm media after the session description.** Abaddon sends a speaking payload
  with `speaking: 1` (microphone) and one encrypted Opus silence frame
  `F8 FF FE`, then starts the UDP reader. Sending only `speaking: 0` is not
  equivalent.
- **RTCP is not RTP.** The RTCP packet type is the full second byte
  (200–206); masking the RTP marker bit turns 201 into 73 and tries to SRTP
  decrypt receiver reports every second. Classify RTCP before RTP parsing.
- **RTP header extensions.** SRTP `rtpsize` authenticates only the header and
  extension preamble, but the extension block itself is inside the encrypted
  region. The codec payload starts after the full extension block
  (Abaddon's `GetPayloadOffset`); `RtpHeader::payload_offset` now carries that.
- **SOUNDSHARE vs microphone.** Stream audio must be sent with speaking flag
  `2`; `VoiceHandle::send_soundshare_audio` does that, while the parent voice
  connection keeps flag `1`.
- Abaddon itself does not send camera or Go Live video (voiceclient only handles
  Opus); its value is the gateway/REST/voice state machine, not video.

## Verified against Lambda Ignition (2026-11-17)

- Gateway `cache` on the test guild: 4 channels in READY, including text
  `general` and voice `General`.
- REST history for text `general`: returns messages.
- Voice handshake for voice `General`: full endpoint, DAVE v1, key package and
  external sender; connection stayed up. Audio receive needs a second
  participant.

## Camera / Go Live fixes from live test (2026-11-17)

- Joining voice must not send `self_video: true` by default. Discord shows a
  camera tile for the flag and then errors 2015 when no track follows. The join
  now announces `voice.camera` (false unless the user toggled it); camera toggles
  send a main-gateway op 4 update with the new `self_video` value, in addition
  to voice op 12.
- Go Live needs `STREAM_SET_PAUSED { paused: false }` immediately after
  `STREAM_CREATE`, as DVS's `signalStream` does. Without it the stream is
  announced (viewers see LIVE) but never starts, then errors 2012.
- Keep the camera portal fd alive with the pipeline; dropping it made the
  camera source produce no frames.
- Stream/camera diagnostics now log stream voice READY (SSRCs, mode, DAVE),
  first encoded stream frame, and DAVE readiness.

## Join UI stuck on "Join Voice" (2026-11-17)

- Discord sends a self `VOICE_STATE_UPDATE` with `channel_id: null` for the
  previous state while a join is pending. The account loop used to treat that
  as a real leave, clear `pending_join`, and never connect; the user appeared in
  the channel but the UI stayed on Join Voice and no microphone path started.
  Now a null self state tears down only when a voice connection already exists.
- Guild `VOICE_STATE_UPDATE` carries a `member.user`; the reducer indexes it so
  voice-channel occupants have names even when they were not in READY.

## DAVE roster race (2026-11-17)

- With a second user already in the channel, the gateway sent an MLS add
  proposal before `CLIENT_CONNECT`; passing a local expected-user roster to
  `davey` rejected it (`unexpected user in add proposal`), closing the voice
  connection. Proposals now pass `None`: the voice gateway is the authenticated
  MLS delivery service. Live test with a second participant reached `DAVE ready`.
- `READY_SUPPLEMENTAL` voice states and guild `voice_states` now index
  `member.user`; unknown occupants fall back to their snowflake so the channel
  list does not silently drop them.

## Voice occupancy and camera pipeline (2026-11-18)

- Existing members in a voice channel are not delivered until the client sends
  gateway op 14 `GUILD_SUBSCRIPTIONS` for the channel. Opening a channel now
  subscribes with member ranges `[[0,99],[100,199]]`; live cache output then
  listed `voice General: kyleraykbs, Lambda Ignition`. This also feeds the
  member list.
- Camera/screen capture pipelines now include `videorate` before the
  width/height/framerate capsfilter; pipewiresrc can emit 0/1 or 60 fps and the
  old caps negotiation failed with "Element failed to change its state".
- Pipeline state failures now surface the GStreamer error and debug string in
  the UI status line.

## H.264 profile was the video failure (2026-11-18)

- The capture pipeline negotiated `High 4:4:4 Predictive` because nothing forced
  chroma layout; Discord expects 4:2:0 baseline (`42e01f`) for these streams.
  Constraining the capsfilter to `format=I420` makes x264enc emit
  `Constrained Baseline` level 3.1 (verified with ffprobe). This is the likely
  cause of the camera 2015 and Go Live 2012 timeouts.
- `videorate` precedes the caps so 0/1 or 60 fps sources can produce the
  requested 30 fps without failing state negotiation.

## pipewiresrc portal fd variant (2026-11-18)

- `pipewiresrc path=<node> fd=<fd>` failed state setup on the camera portal with
  `error set output format: -22`. `pipewiresrc fd=<fd>` alone works (verified
  90 encoded frames in 3s). The capture wrapper tries fd-only first and falls
  back to path/target-object variants.
- Failed pipeline attempts now go to NULL before being dropped, avoiding the
  "dispose element in READY" GStreamer critical.

## Screen capture selected the camera node (2026-11-18)

- `pipewiresrc fd=<fd>` without `path` defaults to the first portal node, which
  was the camera; Go Live therefore showed the camera feed instead of the
  selected display. Screen capture now prefers `path=<node>` and sets `fd`/`path`
  as element properties directly, matching the gtk4 paintable example. Camera
  capture keeps fd-only first because path fails its format setup.

## Screen fallback stole the camera (2026-11-18)

- Screen capture previously fell back to `pipewiresrc fd=<fd>`, which chooses
  the portal's first node (the camera). That made Go Live show the camera and
  left the camera unavailable to the camera toggle. Screens now try only
  `path=<node>` and `target-object=<node>`; fd-only is camera-only.
- Screen path probe: `variant=Path`, 2 frames in 3s on a static desktop; camera
  probe: `variant=FdOnly`, 90 frames in 3s.

## Streaming hitches (2026-11-18)

- `Srtp::decrypt_rtcp` treated the top bit of the trailing nonce counter as an
  RFC 3711 E-flag and returned feedback packets undecrypted. Every field past
  the 8-byte RTCP header was ciphertext, so NACK retransmission, PLI and RR
  stats were all dead. Discord's SRTCP is always AEAD with the counter nonce.
- RTCP datagrams are compound (RR + NACK, NACK video + NACK audio); walk them
  by length field.
- x264enc's default 600 ms VBV made every IDR ~150 KB at 2.5 Mbit/s; the pacer
  sent it at ~38 Mbit/s and the SFU dropped runs of packets out of the burst.
  `vbv-buf-capacity=150` plus a rate-based pacer (2.5x measured bitrate, 5
  Mbit/s floor) fixed it.
- `force_keyframe`: send the upstream force-key-unit event through the
  pipeline; the appsink's static sink pad returned false.
- Video RTP step must be `90000 / fps`, not `frame_ms * 90` (33 ms truncation
  ran the clock 1% slow).
- REMB (PSFB fmt 15) reported a constant 4.2 Mbit/s for a 720p30 stream.

## READY payload with capabilities 4605 (2026-11-18)

Captured with `KUBECORD_DUMP_DISPATCH=<dir>` (writes `<EVENT>.json` per
dispatch; contains account data).

- User objects are deduplicated: `users` holds them; `private_channels` carry
  `recipient_ids`, `relationships` carry `user_id`, `merged_members[i]` (aligned
  with `guilds[i]`) carry `user_id`.
- `read_state` and `user_guild_settings` are `{entries, partial, version}`.
- Legacy `user_settings` (with `guild_folders`, `status`, `custom_status`) is
  still present because capability bit 9 is not set. Keep it that way: the
  protobuf form has no parser here.
- Presences are in READY_SUPPLEMENTAL `merged_presences.{friends,guilds}` with
  `user_id` and a flat `status`; PRESENCE_UPDATE uses `user.id` and may carry a
  partial user that must not overwrite the cached one.
- GUILD_MEMBER_LIST_UPDATE group rows inside `items` have no count; counts are
  in the top-level `groups` array.

## UI development aids

- `KUBECORD_SCREENSHOT=<png>` renders the window to a PNG after 7 s and quits.
- `KUBECORD_OPEN=<channel id>` opens that channel once the account is ready.
- GtkLabel cannot embed images, so text with custom emoji uses a read-only
  GtkTextView with child anchors; text buffers reject `<a>` markup, so links
  in such messages are underlined but not clickable yet.
- Ellipsised labels report their full text as natural width; the sidebar is
  wrapped in an `AdwClamp` to keep a fixed width.

## Media display (2026-11-18)

- "Own GIFs don't show" was really WebP: Discord's GIF picker now returns
  Klipy links (`/gifs/*` still accepts `provider=tenor`). A Klipy link
  unfurls as a `gifv` embed whose thumbnail is WebP and whose `video` is
  an MP4. GTK reads only PNG/JPEG/TIFF itself and the rest through
  GdkPixbuf, which has no WebP loader here (`GDK_PIXBUF_MODULE_FILE` points
  at librsvg's cache). `images.rs` decodes WebP with `image-webp`. The
  media proxy's `format=webp` video posters needed the same fix.
- `gifv` embeds are short MP4s that Discord plays muted and looping. They
  play inline via `player.rs`: the file is downloaded by the image cache
  (no GStreamer TLS needed), and the still stays up until `AsyncDone`.
- Discord's media proxy keeps GIFs as GIFs when given `width`/`height`.
  Animated GIF attachments and animated custom emoji still show their
  first frame.
- `kc-probe raw /api/path` prints any GET as raw JSON; use it to check real
  payload shapes before guessing.

## GTK/libadwaita layout gotchas (2026-11-18)

- `AdwClamp` centres its child, and between its tightening threshold
  (default 400) and its maximum it eases the child narrower than its
  allocation while asking for more natural width. A left-aligned card
  therefore drifts right. Use `widgets::max_width`, which sets threshold =
  maximum.
- Negative margins are not supported in GTK4: they log "adjusted size …
  must not decrease below min" on every measure. The hover toolbar is one
  overlay child placed with `Overlay::connect_get_child_position`.
- Don't change a widget's visibility from a scroll adjustment's
  `value-changed`/`changed` handler: those fire during size allocation
  ("Allocation height too small"). Defer to an idle.
- `GtkFlowBox` asks for room for `max_children_per_line` children, so with
  `halign: center` one child still sits at the start. Set the maximum to
  the child count.
- The sidebar is rebuilt after each click, so a widget-level double-click
  gesture never sees the second press. Voice channels time double-clicks
  in `AppState::voice_channel_clicked`.
- The app is single-instance: a second launch activates the first and
  exits. `KUBECORD_SCREENSHOT` runs are `NON_UNIQUE` so they work while the
  app is open.
- New source files must be tracked (`git add -N`) or the flake build,
  which only sees git-tracked files, fails with "file not found for
  module".
- The flake checks `cargo fmt` and clippy with `-D warnings`; both pass
  as of this date.

## Voice receive (2026-11-18)

- Right after READY the voice gateway describes everyone already in the
  channel: op 11 (user ids), op 5 (user id + audio SSRC), ops 18/20. They
  arrive while the handshake is still waiting for op 4. The handshake used
  to keep only the DAVE opcodes, so people present before we joined never
  got an SSRC mapping and all their audio was dropped. Everything except
  heartbeat acks and HELLO is now replayed after the handshake.
- Op 5 is an SSRC announcement, not a per-utterance signal. Speaking is
  derived from voice packets arriving (`SPEAKING_HOLD` after the last one);
  clients stop sending when their user stops talking, after a few
  `F8 FF FE` silence frames that bypass DAVE.
- RTP and RTCP share the socket. RTCP is second byte 192..=223 (RFC 5761);
  `>= 200` misreads marker-bit RTP (Opus 248, H.264 229).
- Playback is pulled by the sound device (`appsrc need-data` into
  `pulsesink buffer-time=60000`), not pushed by a timer, and each speaker
  has a jitter buffer in `kc-media/src/receive.rs`.
- `kc-probe --token x playback-test` plays a synthetic speaker through the
  receive path; point `KUBECORD_PLAYBACK_DEVICE` / `KUBECORD_MONITOR_DEVICE`
  at a `module-null-sink` to run it silently.
- The microphone still transmits continuously while unmuted (no voice
  activity gating); the local ring comes from a level detector only.

## Video receive: cameras and watching streams (2026-11-18)

- The server sends no video until the client has sent its own video state
  (voice op 12, even "off") and media sink wants (op 15, `{"any": 100}`).
  Both go out right after the session description.
- Op 12 from the server maps a user to video SSRCs: each `streams[]` entry
  has `ssrc` and `rtx_ssrc`. `video_ssrc: 0` or no active stream means the
  video stopped. Retransmissions arrive on `rtx_ssrc` (payload type 102)
  with the original sequence number in the first two bytes.
- Receive path: `kc-voice/src/video_rx.rs` reorders packets, asks for
  missing ones (NACK, `rtcp.rs`), waits up to 250 ms for a retransmission,
  then drops the frame and holds everything until a keyframe (requested
  with PLI). Whole frames are DAVE-decrypted, then decoded by
  `kc-media/src/decode.rs` (`avdec_h264`), shown through
  `gtk4paintablesink` in `kc-ui/src/live.rs`.
- RTCP we send is a compound packet (empty receiver report + feedback),
  encrypted like RTP: first 8 bytes clear and authenticated, 4-byte nonce
  counter appended. Verified live: PLI and NACK are honoured.
- A frame is several NAL units (SPS, PPS, fragmented IDR). Only the marker
  bit or a new timestamp ends it; DAVE decrypts the frame as a whole.
- Watching a stream: gateway op 20 with `guild:{guild}:{channel}:{user}`
  (or `call:{channel}:{user}`), then STREAM_CREATE (`rtc_server_id`) and
  STREAM_SERVER_UPDATE (token, endpoint), then a second voice connection
  with `server_id = rtc_server_id`, DAVE group `rtc_server_id - 1`, and
  nothing transmitted (`VoiceParams::receive_only`). Op 19 leaves it.
- Checks without a second person: `kc-probe --token x video-test [N]`
  (offline, loses every Nth packet), `KUBECORD_VIDEO_DEMO=1` (test pattern
  in the stream view), and `kc-probe watch-stream <guild> <channel> <user>`
  (headless, against a real stream).
- Not done: stream sound is routed to playback but has not been heard
  live; video is shown as it arrives (no clock smoothing); software decode
  only; no fullscreen or pop-out; own camera has no local preview.


## UI parity additions (2026-11-18, later)

- Right-click user menu (`menu.rs`): attached to member rows, voice tiles,
  sidebar voice rows, DM rows and message avatars. Popovers are parented to
  the window via `anchor_popover` (not the clicked row) so a sidebar rebuild
  under an open menu can't orphan the grab and freeze input.
- Profiles are a floating `adw::Dialog` card (members.rs `show_profile`),
  with Member Since, mutual counts, editable note, and — for yourself — an
  Edit Profile button (`edit_profile_dialog`: global name, pronouns, bio via
  `set_global_name` / `set_profile`).
- DM/group-DM voice calls: header call button (`toggle_dm_call`), `join_call`
  rings via `ring_call`. Screenshare and camera now work in DM calls —
  `stream_create` takes `Option<guild>` and emits a `call` stream; the
  guild-only guards are gone. `stream_key(guild, channel, owner)` builds the
  key for both guild and `call:` forms.
- Incoming DM call: `CALL_CREATE` with us in `ringing` → `UiEvent::IncomingCall`
  → a toast with a Join button.
- Per-user volume: `Command::SetUserVolume` → account loop sets it on the
  voice audio (and the stream-audio key); remembered in `AppState.user_volumes`
  and re-applied on reconnect.
- Audio device selection in Settings (the former "Capture Quality" dialog,
  now "Settings"): `kc_media::devices` enumerates sources/sinks and holds the
  process-global choice; `CapturePreferences.{input,output}_device` persist it
  and `apply_devices()` pushes it to capture/playback. Both default to system
  default. Takes effect on the next call.
- Server header is a dropdown (`server.rs`): Invite, Create Channel/Category,
  Server Settings (rename), Mute/Unmute, Copy ID, Leave — gated by perms.

## Settings panel and user bar (2026-11-18)

- Settings is a two-pane `adw::Dialog` (`kc-ui/src/settings_panel.rs`): My Account and Voice & Video. Changes apply immediately via `AppState::update_prefs`, which saves to `settings.json` after a 400 ms debounce.
- Mic/speaker volume are process-global gains in `kc_media::devices` (`set_input_gain`/`set_output_gain`), applied live in the capture callback and the playback mixer. `audio::MicTest` loops the mic back to the chosen output and reports the peak level.
- Camera/screenshare tests run the real encode pipeline into a `VideoFeed` and decode it with `LiveVideo`, so they show what viewers get at the current quality settings. Use `spawn_local` there, not `AppState::spawn`: its callback must be `Send`, and GTK objects are not.
- Audio devices are listed via `pulsedeviceprovider`; a general `DeviceMonitor` also probes cameras and floods the log with GstFractionRange criticals.
- The channel sidebar is a `gtk::Paned` (default 340px, 220–480, persisted as `sidebar_width`). The settings gear sits in the user bar beside Deafen.
- Dev aid: `KUBECORD_SETTINGS=account|voice` opens the panel 4 s after launch (pair with `KUBECORD_SCREENSHOT`).

## Camera and Go Live popouts (2026-11-18)

- The camera and screen buttons always open a popout (`kc-ui/src/video_setup.rs`) before anything is sent: "Ready to video chat?" and "Share Your Screen". Both offer an optional preview, the source, and one-time quality and Advanced settings (a copy of the prefs; Settings holds the permanent values). The share popout adds source type (screen/window/camera), Go Live delay, and a system-audio switch (`StartStream { audio }`).
- A previewed screen goes live without a second picker by handing over the running capture, not by reconnecting. The preview's `VideoSource` sends frames through a `FrameTap`. Go Live passes `PreparedCapture { source, tap }` in `Command::StartStream { capture }`, and the session points the tap at its sender and forces a keyframe. Reconnecting to the portal node does not work on every portal: the node vanished after the preview disconnected, and pipewiresrc fell back to the default camera. Screen captures now set `node.dont-fallback`/`node.dont-reconnect` in `stream-properties`. A quality change stops a screen preview, which can't be reopened without the picker.
- `quality_controls(initial, stream, apply)` builds the quality rows for both Settings (`apply` = `update_prefs`) and the popouts (`apply` = their local copy).
- Clicking outside the visible `adw::Dialog` closes it (capture-phase `GestureClick` on the window in `connect_signals`).
- A wrapping label in a horizontal box needs `max_width_chars(1)` + hexpand, otherwise its height is measured at full width and GTK logs "Allocation height too small".
- Dev aid: `KUBECORD_POPUP=camera|share|profile` opens that popout 4 s after launch.

## Profile popout (2026-11-18)

- `kc-ui/src/profile.rs` replaces the old card in members.rs; `show_profile(user_id, anchor)` keeps its signature. Left: a banner (image, else the theme/accent colour, else a colour picked from the user id) with the avatar over it; name, original names, the actions, bio (rendered with `rich`), member/friends since, roles, note. Right: Activity / Mutual Friends / Mutual Servers in an `adw::InlineViewSwitcher`.
- Server/Global (`adw::ToggleGroup`) shows only when they are a member of the current server: cached, or the profile response has `guild_member`. Server look = `guild_member_profile` / `guild_member`, each field falling back to the global one.
- The name on top is server nick > friend nick > global name; the username line is always shown, plus the global name when it differs.
- Nicknames (pencil button): friend nickname via `PATCH /users/@me/relationships/{id} {nickname}` (`set_friend_nickname`); server nickname needs CHANGE_NICKNAME (self) or MANAGE_NICKNAMES plus a higher top role (others). Owner and administrator can always.
- Widgets hold the `Profile` weakly; the dialog's `closed` handler holds the only strong ref, so a closed profile is freed. Rebuilds after a signal go through `idle_add_local_once`, because the card owns the widget emitting it.
- Dev aids: `KUBECORD_POPUP=profile|profile-guild|profile-friend` (own; own inside the first server; first friend inside the first server).

## Captchas (2026-11-18)

- Friend requests can get a captcha challenge: a 400 whose body is `{"captcha_key": [...], "captcha_sitekey", "captcha_service": "hcaptcha", "captcha_rqdata", "captcha_rqtoken"}`, with no `message`/`code`. Confirmed with `kc-probe befriend <username>` (PUT relationships). kc-http turns it into `Error::Captcha`; other non-standard error bodies now show up in the message instead of being dropped.
- With the `captcha` feature (kc-ui; on by default in the kubecord binary and the Nix package, which adds webkitgtk_6_0 + glib-networking), `AppState::with_captcha(prompt, request, done)` runs a request. On `Error::Captcha` it shows the hCaptcha in a WebKit view and retries with `X-Captcha-Key`/`X-Captcha-Rqtoken` (`kc_http::CaptchaAnswer`). The page is loaded via `load_html(.., base_uri = "https://discord.com/")`, so hCaptcha's site check passes: Discord's real key `a9b5fb07-…` renders a normal checkbox there. The view uses an ephemeral network session and the client's own user agent. Confirmed working end to end on a live friend-request challenge (2026-11-18).
- Off (Settings → Compatibility), closed unsolved, or built without the feature: the caller gets the challenge error and shows `captcha_needed` (a toast with Open in Browser). The test button and `KUBECORD_POPUP=captcha` use hCaptcha's public test key. `KUBECORD_SCREENSHOT_DELAY` waits longer for network pages.
- kc-probe takes the token from `KUBECORD_TOKEN`. Set it from `~/.config/kubecord/accounts.json` with jq, without printing it.

## DM calls in the chat column (2026-11-18)

- The chat column is a vertical `gtk::Paned`: `call_area` (the voice tiles) above `chat_box` (messages + composer). `voice::call_layout` decides: voice-only channel → `Only`; a DM whose call has anyone in it (you or not) → `WithChat`; otherwise `Hidden`. `render_messages`, `refresh_voice_view` and `render_voice_view` all go through it, so hanging up or the last person leaving takes the call away. The height is saved as `call_height`.
- Discord only sends DM-call voice state updates to the people in the call. The store seeds participants from `CALL_CREATE.voice_states` and clears the channel's voice states on `CALL_DELETE`, which arrives when the call ends.
- A DM call you are not in shows a Join Call button under the tiles. Dev aids: `KUBECORD_POPUP=call-dm` / `call-dm-end` (a local fake CALL_CREATE, then CALL_DELETE).

## Webcam framerate and self-preview (2026-11-18)

- Webcams must be captured as MJPEG: a C920 gives raw 720p at 10 fps (USB 2 bandwidth) but MJPEG 720p at 30. The old `video/x-raw` capsfilter got the 10 fps mode and `videorate` padded it with duplicates sent three at a time, which viewers saw as stutter. `camera_inputs` lists what to ask for, best first (MJPEG exact, larger MJPEG, MJPEG any rate, raw exact, raw ≥640 wide, any raw); every entry but the last must produce a frame (`wait_for_first_frame`, up to 15 s). A format the node lacks is refused at once ("no more input formats"), so silence means a slow camera, not a wrong format; one silent format skips to the last resort. `VideoSettings.camera_format` (pref `camera_format`: 0 auto, 1 MJPEG, 2 raw) narrows the list.
- `kc-probe camera-timing [seconds] [name part] [cpu|auto] [kbit/s]` runs a camera through the real pipeline and prints frame gaps, fps and kbit per second. `RUST_LOG=kc_media=info` shows the format chosen. The C310 (046d:081b) takes about 8-10 s to deliver its first frame. In the probe its frames then arrive in bursts (about 85 real frames every ~3 s, nothing between) in both MJPEG and raw, while the C920 is even; where they are held is not found yet. Camera pipelines use `videorate skip-to-first=true`, or the warm-up time is filled with a burst of duplicates.
- Self-preview: `LocalPreview` (session.rs) sits in the camera and stream frame callbacks, pushes the encoded frames into a `VideoFeed` and reports them as `VideoStarted`/`VideoStopped` for your own user id, so the tiles show them like anyone's video. It starts on a keyframe and ends when the capture is dropped. `set_self_preview` (pref `self_preview`, the tile menu checkbox, Settings → Voice & Video) gates it live. Not yet seen in a real call.

## Camera frame damage, colour range, call log (2026-11-18)

- A webcam's MJPEG frame that loses a USB packet still arrives, shorter; `jpegdec` decodes it with garbage and gray from the hole on (a libjpeg warning, not an error). `kc_media::mjpeg::check` walks the entropy-coded data (Huffman codes, 64-coefficient blocks, end marker right after the last block) and a pad probe on `jpegdec name=mjpeg` (`guard_mjpeg`) drops damaged frames; `videorate` repeats the previous one. Frames it cannot walk (progressive, no DHT of their own) pass unchecked; if most of the last 60 frames fail, the check switches itself off.
- PipeWire hands camera frames over in full-size buffers (1,843,200 bytes for 720p) with stale data after the JPEG, so "ends with FFD9" is not a usable truncation test.
- MJPEG decodes to full-range YUV. The encoder input caps now carry `colorimetry=bt709` (bt601 below 720p), so `videoconvert` converts to limited range; before, Discord's decoder stretched the full-range picture and viewers saw it darker with crushed shadows.
- `~/.cache/kubecord/kubecord.log` (previous run in `.log.1`, mode 0600) records info-level logs of every crate. kc-voice logs a "sent video" line once a minute while sending, and at once when something is wrong: frames, kbit, dropped, nack_requested/nack_found, keyframe_requests, backlog_max_ms, loss_max_percent, remb_kbit. Far-end camera freezes that do not show in the self-preview are still undiagnosed; read this log after a call that had them.

## Ping and the first call log (2026-11-18)

- Ping: the time from a voice gateway heartbeat (op 3, sent every 5 s, more often than the server's interval) to its acknowledgement (op 6). The server does not echo an eight-byte counter keepalive over UDP (tried: no replies), so the UDP keepalive is back to Abaddon's two bytes every 10 s. `VoiceEvent::Ping { millis }` (None when a heartbeat went unacknowledged) → `UiEvent::VoicePing` → `kc-ui/src/ping.rs`: signal bars in the voice panel and a five-minute graph in its popover. Dev aid: `KUBECORD_POPUP=ping` (made-up samples).
- First logged camera call (130 s, 1 Mbit/s, C920 MJPEG): 150 frames every 5 s, no drops, backlog under 30 ms, no keyframe requests after the first, REMB 9 Mbit/s. Six bursts of video NACKs (1, 2, 6, 19 with 4% reported loss, 8, 4), all answered from the retransmit cache. So the far-end hitches line up with short packet-loss bursts on the uplink, repaired by retransmission; whether the server had to ask twice is now counted as `nack_repeated`.
- x264 with `tune=zerolatency` slices each frame per thread: about 13 RTP packets for a 4 KB frame. Not changed.

## Video retransmission must be RTX (2026-11-18)

- Hitch times the user noted matched "video packets asked for again" log lines to the second: 1-4 packets lost on the uplink, all found in the cache and resent, never asked for twice, and yet the viewer froze about 2 s (the keyframe interval) where the official client recovers in 0.25-0.5 s. The resend was a copy of the original packet on the main SSRC. Discord repairs video as RFC 4588 RTX: on the stream's `rtx_ssrc`, payload type 102, its own sequence numbers, the original sequence number in the first two payload bytes (the same form the server sends us). `SessionState::retransmission` now builds that from the cached pre-SRTP payload (`SentVideo`); audio is still resent as it was. A NACK for packets no longer cached forces a keyframe.
- `KUBECORD_TEST_DROP_VIDEO=n` skips sending every nth video packet, to test repair without waiting for real loss. Not yet confirmed against a live viewer.
- Forced-loss run (`KUBECORD_TEST_DROP_VIDEO=300`) after the RTX change: the server asked for each withheld packet once, every one was resent as RTX and almost never asked for twice, no viewer keyframe requests arrived, and the viewer still froze 0.5-2 s per loss (until the next scheduled keyframe). So neither a plain resend nor RTX has been seen to unfreeze an official-client viewer, and no PLI reaches us during those freezes. Every video NACK now also forces a keyframe (`VoiceEvent::ForceKeyframe`); `VideoSource::force_keyframe` spaces them 750 ms apart and defers, rather than drops, a request inside that time. Non-REMB picture feedback (RTCP 206) is logged at info with its media SSRC, to learn whether viewers' requests arrive under an SSRC we ignore.
- Forcing a keyframe on every video NACK backfired: from the first loss on, the server asked for about 29 single packets a second (RR loss 7-9%, roughly one keyframe's worth of packets per forced keyframe, 750 ms apart) where calls before had one small burst every ~10 s. Why forced keyframes are followed by resend requests is not understood. Loss-triggered keyframes are now at least 3 s apart (`LOSS_KEYFRAME_SPACING`). The NACK log line lists each packet as `sequence:index/count[K]@age` (place in its frame, K for a keyframe, time since first sent), and each keyframe sent is logged, to find out which packets the server asks for.

## Camera hitches follow scheduled keyframes (2026-11-18)

- With every keyframe logged, the hitch times the user noted did not match resend requests (3 in 75 s, at other times) but each fell 0.4-1.4 s after a scheduled keyframe, in two separate calls, and the hitches lasted about the keyframe interval (2 s). Reading: about one scheduled keyframe in six is not accepted by an official-client viewer, which then shows nothing new until the next one. Why is not known. The viewer sends no NACK or PLI in that time (libwebrtc waits 3 s before asking).
- Ruled out: the end-to-end encryption step. 3,003 recorded camera frames (`KUBECORD_DUMP_FRAMES=<file>` with `kc-probe camera-timing`) replayed through davey's Encryptor → WebRTC-style packetise/reassemble → Decryptor all decrypt, in order and with video delayed behind interleaved audio (the nonce counter is shared). `rtp::packetize` reproduces encrypted frames byte for byte (brute-force test in rtp.rs). Camera frames here are an AUD plus 11 slices, long start codes throughout, slices of 6-9 bytes in repeated frames.
- Cameras now send keyframes only on request (`keyframe_secs = 0` → one-hour GOP, set in `start_camera`), as WebRTC senders do: on PLI/FIR, and on video NACKs at most every 3 s. The Keyframe Interval setting applies to Go Live only.
- The user confirmed the camera is smooth with on-demand keyframes, and that Go Live had only looked smooth with a high stream delay. Go Live now defaults to on-demand too: `KEYFRAME_INTERVALS` gained 0 ("Only when needed", the default) and the pref is stored as `stream_keyframe_secs`, so the old default of 2 in existing settings files is ignored. A schedule can still be chosen (Scheduled Keyframes, under Advanced).
- Screenshares then stopped delivering frames: the stream connected, "stream source ready" was logged, and no frame ever came (viewers saw the tile appear and vanish). The user's compositor is custom ("europa"; its portal reports source type 4) and the screen `pipewiresrc` setup is known to be temperamental: what worked was found by trial. The only change to that source since it worked was `stream-properties` (`node.dont-fallback`, `node.dont-reconnect`), added for a bug since fixed another way (the preview capture is handed over, not reconnected). Removed: the screen source sets `fd` and `path` only. Do not add properties to it without testing a real share. Whether this restores screenshares is not yet confirmed.
- The capture thread is now the only reader of the pipeline bus: errors and warnings are logged ("capture pipeline error"), the latest error is kept for `wait_for_first_frame`, and a pipeline silent for 4 s logs once.

## Logging switches, defaults and guidance (2026-11-18)

- Logging lives in `kc-ui/src/logging.rs` (`kc_ui::logging::init()` from main): terminal as before; the file layer uses a dynamic filter and a writer that keeps the newest 10 to 20 MB of a run (`kubecord.log.0` is its earlier part). Prefs `log_to_file` (default on) and `log_detailed` (default off; adds debug from kc_voice, kc_media and kc_ui::session) apply live through `logging::configure`, called from `apply_devices`. Settings → Debug has the switches, this run's size and Open Folder. Normal logging measured 20 KB for a 7-minute session with several streams (about 170 KB/hour). `RUST_LOG`, when set, overrides both outputs.
- Defaults reviewed: Go Live delay 1 s (the user's choice: it evens out uneven capture; each loss-recovery keyframe waits that long in the delay queue), automatic bitrate lowered to 0.07 × pixels × fps, clamped 800-6000 kbit/s (1.9 Mbit/s at 720p30, 4.4 at 1080p30; the server's REMB for a stream was 4.2), keyframes on demand in `VideoSettings::default` too. Every quality row carries a subtitle saying what it trades and what to leave alone.

## Camera plus Go Live together (2026-11-18)

- With a 1080p stream (about 4.1 Mbit/s) and a camera (about 1.9 Mbit/s) both running, resend requests rose sharply (stream: up to 55 packets per 5 s, 2-4% reported loss; camera: every few seconds), where either alone had a small burst every 7-10 s. That looks like the upload nearing its limit. There is no congestion response: bitrate never follows the receiver reports or REMB. An adaptive bitrate would be the next step.
- A long camera freeze traced to the loss-keyframe spacing: a loss within the spacing of the previous loss keyframe got none, and with scheduled keyframes gone nothing ended the freeze until the next loss. Such a loss now leaves a keyframe owed (`loss_keyframe_owed`), sent from the 100 ms tick as soon as the spacing (now 2 s) has passed.
- A tile with both a stream and a camera for the same person shows the camera as an inset in the stream's corner; clicking the inset focuses the camera.
- Unexplained: bursts of davey warnings "Encrypted frame is too small to contain min supplemental bytes" (30/s for several seconds) on the receive side, i.e. tiny frames arriving from the other participant.

## Bitrate adaptation, loss recovery spacing, dead buttons (2026-11-18)

- With Bitrate on Automatic (`VideoSettings.adaptive_bitrate`), the encoder follows the network: kc-voice emits `VoiceEvent::VideoNetwork { sent, lost, remb_kbps }` every 2 s (video packets sent, packets NACKed, the server's REMB); the session passes it to `VideoSource::network_report`, where `BitrateController` cuts 15% when a report shows 2% loss or more (floor: 30% of the target), adds 10% after five reports averaging under 0.8%, and stays under 95% of REMB. The encoder is `name=enc`; x264enc takes a new `bitrate` while running (tested: 3000 → 600 kbit/s). A fixed bitrate never adapts. Changes are logged as "video bitrate adapted". Not yet seen in a real call.
- The least time between loss keyframes is a setting (Fastest Loss Recovery, pref `loss_keyframe_ms`, default 1 s; `VoiceHandle::set_loss_keyframe_spacing`).
- A session ended up with every button dead: hover worked, clicks did nothing, while the GTK thread idled normally and the session kept sending video and handling loss reports. The only window-wide click interceptor was the capture-phase "click outside a dialog closes it" gesture, which claimed the click whenever `visible_dialog()` was set and the point fell outside the dialog's child (or its bounds could not be computed). It now never claims, ignores unmapped or empty dialogs, takes only the primary button, and logs when it closes one. Which dialog it believed open was not established (a debugger could not attach: ptrace_scope=1).

## Discord signing an account out (2026-11-18)

- After a failed friend-request captcha, Discord closed the gateway with 4003 then 4004 "Authentication failed", and REST answered 401 for the saved token. The web client showed "Verification Required / Re-verify by Email". So the token is dead (not merely restricted): after re-verifying, the user signs in again with a new token.
- `GatewayEvent::Closed` now carries `fatal`. The account loop used to `break` on every Close frame, fatal or not, so after any ordinary server close the gateway reconnected but nothing read its events any more (the UI said "Reconnecting…" for ever). It now only stops on a fatal close.
- 4004 → `ConnState::SignedOut`: a banner ("Discord signed this account out." + What Now?), the user bar shows the account label and "Signed out", and the "Discord Signed You Out" dialog (`account_notice.rs`) explains it is not a ban, gives the steps, and offers Open Discord (opens discord.com/login, then the token page) / Enter New Token / Not Now. Signing in again drops the dead session of the same user.
- A token that still works but has a `required_action` (READY field, `USER_REQUIRED_ACTION_UPDATE`) gets a "Verification Required" dialog; REST code 40002 is `Error::needs_verification`.
- `adw::AlertDialog` ignores `set_content_width` and stays 372 px; notices that need width use a plain `adw::Dialog` (`notice_dialog`).

## Keyframe safety net (2026-11-18)

- An official viewer (the user's alt, on the same lossy local network) froze and went to endless loading while another viewer saw the stream clean; turning the video off and on at the viewer fixed it at once. The log showed steady 30 fps, loss 0–1% all repaired by RTX, a keyframe every ~4 s (one per NACK at the 1 s spacing), and no PLI from that viewer for 7 minutes. So nothing wrong was sent; the fault lay between Discord and that viewer. Loss bursts hit camera and stream at the same instants, i.e. the local network.
- On-demand keyframes are no guarantee for a viewer whose own download loses packets and whose request never arrives. `VideoSettings.keyframe_gap_secs` (pref of the same name, default 5; Advanced → "Full Frame at Least": Off/3/5/10/15 s) has the capture thread ask for a keyframe through the usual `request_keyframe` path whenever the encoder has produced none for that long (`VideoSource::set_keyframe_gap`, set by the session for camera and stream). Any keyframe resets the timer. Logged as "no keyframe for a while; sending one". Whether these hitch official viewers the way encoder-scheduled ones did is not yet known.
- Idea not done: skip the loss keyframe when every NACKed packet was resent (it is unknown whether RTX alone unfreezes official viewers).

## Call view rebuilt as tiles (2026-11-18)

- `voice.rs`: every person is a tile and every stream is a tile of its own (streams first). `tile_face` decides what a tile shows: `Video`, `Avatar`, `Connecting` (watching, no picture yet), `NotWatching` (Watch button), `OwnStream` (preview off), `PoppedOut`. One function, `call_tile`, draws all three roles: `Grid`, `Mini` (176x99, in the row under an enlarged tile), `Stage` (enlarged, with pop-out / back-to-grid / Stop Watching and the Hide Members toggle; `members_hidden` is not saved).
- `tile_grid.rs`: `TileGrid`, the first GObject subclass in the project (a `gtk::Widget` that lays its children out itself). `arrange` picks the column count giving the largest 16:9 tiles for the room; a short last row is centred; below 160x90 tiles stop shrinking and the call's scroller takes over (height-for-width minimum).
- Pop-out: `pop_out_video(key, title)` shows the same paintable in a `gtk::Window` (double-click / F / F11 fullscreen); closing it, Pop In, or the video ending puts it back. `popouts` holds them; they close with the main window. Also in the user menu (Focus / Pop Out / Pop Back In, for stream and camera separately).
- `KUBECORD_VIDEO_DEMO=grid|focus|hidden|popout|sequence` draws a made-up six-person call with test-pattern video and needs no account: run with `XDG_CONFIG_HOME` and `XDG_CACHE_HOME` pointed at empty directories (the latter also keeps the real log from being rotated) plus `KUBECORD_SCREENSHOT`.
- Reported bug "watch a stream, enlarge a camera, put it back: stream gone and no Watch button" was not reproduced or explained in the old code (the log shows the stream's video never stopped). The new tiles cannot be in that state: a stream tile always shows a picture, Connecting, or Watch. `sequence` covers the steps.
- Per-user volume: top of the slider is `volume_boost_cap` (Features → Maximum User Volume, 1×–5×, default 3×); kc-media clamps at `MAX_USER_VOLUME` 5.0. `adw::AlertDialog` aside, `adw::ComboRow` ellipsizes long values, so keep them short.

## Go Live sound sources (2026-11-18)

- Share popup → Stream Audio: No Sound / Desktop Audio / One Application (+ program list and refresh) / Patchbay Node. Pref `share_audio` (0–3, default 1) plus `share_audio_app` (key) and `share_audio_app_name`; `CapturePreferences::audio_share()` gives `Option<AudioShare>` for `StartStream`/`StartStreamCamera`.
- `kc_media::share_audio`: every mode records a **virtual output** of kubecord's own (`support.null-audio-sink`, media.class Audio/Sink, description "kubecord Go Live") from its monitor with `pulsesrc device=<name>.monitor`. The node is held by a `pw-cli` child (`VirtualOutput`) fed `create-node …` on stdin. It is killed through its handle on drop, and by `PR_SET_PDEATHSIG` if kubecord dies (set in `pre_exec`; the spawning thread lives as long as the child, since the death signal follows the thread). pw-cli does NOT exit when its stdin closes. Checked: killing the probe with -9 removes the node.
- `pipewiresrc autoconnect=false` (as a stream or as Audio/Sink) does not reach PLAYING until something is linked to it: basesrc holds the live lock while pipewiresrc waits for format negotiation. Don't use it for an unlinked node.
- Desktop and One Application: `Linker` runs `pw-dump` every 1.5 s and `pw-link <out port id> <in port id>` for missing links (FL/FR by `audio.channel`; MONO/FC to both; LFE dropped). Desktop = Stream/Output/Audio nodes linked into the default output (`default.audio.sink` metadata, which keeps its props at the top level, not under `info`), minus kubecord (own pid, or application.name "kubecord"). One Application = streams whose `application.process.binary` (else application.name) equals the key. The list shows only streams with a process id, which drops patchbay keep-alive `pw-cat` streams. Without the tools, Desktop falls back to `@DEFAULT_MONITOR@` (kubecord included).
- Patchbay Node uses the fixed name `kubecord-go-live` so a patchbay can remember connections; linker modes use `kubecord-go-live-<pid>-<n>`.
- `kc-probe share-audio list | desktop | node | app <key> [seconds]` captures without sending and prints frames and RMS each second. For a test source that plays nowhere use `pw-cat --playback --target 0 --properties '{ application.name = "x" }' file.wav`; a `pipewiresink mode=provide` fake app stalls once linked.
- The user's machine runs Patch Space (their patchbay) as the default output; see the warnings in memory about never pattern-killing `pw-cli` and never mixing a nix-shell interpreter with the dev shell's GStreamer plugin path.
- flake: `gappsWrapperArgs = [...]` as a derivation attribute is ignored by wrapGAppsHook (the GStreamer path in the launcher came from the hook's own handling). Extra launcher arguments go in `preFixup` with `gappsWrapperArgs+=(...)`; checked in `result/bin/kubecord`.

## Stream brightness (2026-11-19)

- User suspected the camera's limited-range fix also brightened Go Live screens. It does not: only `pipeline_downstream` (cameras, and the Camera option of Go Live) forces `colorimetry=bt709/bt601`; `screen_description` (portal screens) does not. Measured through the screen pipeline with a BGRx source: black→Y16, 64→Y71, white→Y235; decoded back 0 / 62 / 253, whether the decoder honours the declared range or assumes limited.
- Encoder-input caps carry no colorimetry field; GStreamer falls back to the default for the format and size (I420 ≥720p → bt709 limited). Each capture now logs "capture formats" on its first frame: `captured` (what entered videoconvert) and `encoded`, with the effective colorimetry (`describe_video_caps`). For a screen expect `BGRx … sRGB` → `I420 … bt709`. If the compositor sends YUV with a wrong range label, it shows up here.
- Not yet known: where the user saw the brightening (official viewer, kubecord's own view, or their friend's).

## Go Live stuck after closing the screen picker (2026-11-19)

- Log: picker cancelled → the StreamSource error branch called `teardown_stream` (local only, no `stream_delete`) → the next Go Live's `stream_create` got no STREAM_CREATE back (the old stream still existed on Discord) → `stream_pending` stayed true and every later Go Live returned silently until restart.
- Fixed: a failed or cancelled screen source and `StreamClosed` both use `stop_stream` (sends `stream_delete`). A portal cancel is `kc_media::Error::Cancelled` (ashpd `ResponseError::Cancelled`) and shows no error. Every Go Live arms `StreamStartTimeout { attempt }` (15 s); if Discord still has not answered, the attempt is given up with an error. The control handling moved out of the account loop into `handle_voice_control` so tests can drive it.

## Hitch theories, delay default, send-twice, loss-position logging (2026-11-19)

- A 24-minute 720p30 Go Live at a fixed bitrate (~3.9 Mbit/s, set one-time in the popup; REMB 4200) lost a steady 3.3% in single packets, all resent. 46% of the lost packets were index 0 of their frame (only 557 of 28,291 were in keyframes). Cause unknown. With the 1 s loss-keyframe spacing that meant 1,365 keyframes (about one a second). An earlier call at ~1.9 Mbit/s lost 0.10%, in bursts.
- The Go Live delay (`DelayedSender`) also delays forced keyframes, so any freeze that needs a keyframe lasts at least the delay. Default is now 0; the pref is saved as `go_live_delay_ms` so the old 1 s default does not carry over (`stream_delay_ms` in old files is ignored).
- "Send Packets Twice" (Advanced, pref `send_twice`, off by default): `Redundancy` queues each video packet's second copy 20 ms later as an RTX packet through the pacer (pacing rate doubles). `VoiceHandle::set_redundancy`. Whether Discord's SFU uses unsolicited RTX is NOT yet confirmed; kubecord's own receiver ignores duplicates. Log: `sent_twice` in "sent video".
- To explain the first-packet losses: each NACK entry is now `seq:index/count[K]@age,p<pause ms before it was sent>,b<bytes>`, and "sent video" counts `nack_first` and `nack_after_pause` (pause ≥ 5 ms). If lost packets mostly follow a pause, look at what a sender-side pause does (pacer credit lets the first ~3 packets of a frame leave back to back; NIC/Wi-Fi wake-up); if not, at their size.
- Done right after: a loss keyframe is sent only when a resend cannot repair the loss (`loss_keyframe`): a NACKed packet is no longer in the cache (at once), or the same packet is NACKed again within 1 s (spaced by `loss_keyframe_spacing`, owed if too soon). Logged as "a resend cannot repair this loss; sending a keyframe". Still unconfirmed whether a resend alone unfreezes official viewers: if it does not, expect `keyframe_requests` (viewer PLIs) to rise in "sent video" compared with the 5 in 24 minutes seen before, and reconsider.
- The ping graph measures the voice gateway (TCP websocket) every 5 s; it cannot show short UDP loss, which is what causes hitches.
- The 5 s keyframe safety net showed as a pulse of compression artifacts every 5 s (user report, 2026-11-19). "Full Frame at Least" now defaults to Off; the pref is saved as `full_frame_gap_secs` so the old 5 does not carry over. With that, a clean stream sends keyframes only on a viewer's request or a loss a resend cannot repair.

## Automatic ranges for bitrate and framerate (2026-11-19)

- Bitrate on Automatic has a range: prefs `auto_bitrate_min` / `auto_bitrate_max` (`None` = left to kubecord: top from resolution and framerate, bottom three tenths of the top). `VideoSettings.bitrate_floor_kbps` (0 = default) and `bitrate_follows_estimate`: a top set by hand is NOT capped at 95% of REMB (Discord's REMB for a Go Live sat at 4200 kbit/s while the user found 6000 at 24 fps looked good); the automatic top still is.
- Framerate can be Automatic (prefs `fps_auto`, `fps_auto_min`, `fps_auto_max`; `VideoSettings.fps` is then the top and `fps_floor` the bottom). It follows the same controller: `BitrateController::level()` (1 at the top of the bitrate range, 0 at the floor) → `framerate_for(level, min, max)`, the highest of 5/10/15/20/24/30/45/60 (or an end of the range) not above that share. With a fixed bitrate the controller still runs, only to steer the framerate.
- A live framerate change sets new caps on the `name=rate` capsfilter (both pipelines); the encoder restarts its stream with a keyframe, so changes are at least 10 s apart (`FRAMERATE_CHANGE_SPACING`). `VideoSource.frame_ms` follows, so frame durations stay right. Tested on x264enc and vah264enc. `VideoSource::adapt(&settings)` replaces `adapt_bitrate`.
- UI: Framerate and Bitrate each list Automatic; the Lowest/Highest rows show only on Automatic. Not yet seen on screen (below the fold of the dev screenshot) or in a real call.

## Stream information panel (2026-11-19)

- An (i) button in a video tile's controls (hover on grid tiles, always on the enlarged one, hover in a pop-out window) toggles a panel over the picture: size and shown fps, bitrate, frames in/shown, full frames and how long since the last. For your own camera or stream it adds upload loss and where adaptation stands. Not on the small tiles under an enlarged one.
- `video_info.rs`: `VideoInfo` (which keys show, weak refs to the labels, last sample per key, latest `VideoUpload` per own camera/stream) and a pure `describe`. One 1 s timer (`refresh_video_info`, started in app.rs) measures every shown video; tiles are redrawn often, so labels register themselves weakly and pick up the last text.
- Sources: `VideoFeed::stats()` (frames, bytes, keyframes, frames since the last keyframe), decoder's decoded count, the paintable's intrinsic size; `UiEvent::VideoUpload` forwarded from `VoiceControl::VideoNetwork` with `VideoSource::adapted()`.
- `KUBECORD_VIDEO_DEMO=info | info-grid` shows it offline. The pop-out window's button was not captured.
- "When the Connection Struggles" (pref `adapt_priority`: 0 Balanced, 1 Prefer Bitrate, 2 Prefer Framerate; `VideoSettings.adapt_priority`), shown only with both bitrate and framerate on Automatic. `split_level(level, priority)`: Balanced moves both with the controller's level; a priority hands the first half of the way down (level 1 → 0.5) to the other one alone, then lowers its own. The encoder bitrate is now `floor + bitrate_level × (top − floor)` (equal to the controller's own value when Balanced), tracked as `applied_kbps`.
- The range settings are one row each (`range_row`, an `adw::PreferencesRow` with Lowest and Highest side by side); `QualityControls.rows` is now `Vec<gtk::Widget>`.
- Dev aids for long pages: `KUBECORD_WINDOW_HEIGHT=<px>` (window and settings dialog; the window cannot exceed the screen) and `KUBECORD_SETTINGS_SCROLL=<px>`.

## Capture died when the framerate adapted (2026-11-19)

- User log: "video framerate adapted from_fps=30 to_fps=24" was followed within a second by `capture pipeline error … error set output format: -22 (Invalid argument) gstpipewiresrc.c on_state_changed` and "Internal data stream error"; the compositor's capture indicator vanished and viewers got endless loading. Cause: new caps on the `rate` capsfilter send a RECONFIGURE event upstream, and pipewiresrc renegotiates by tearing its stream down. Reproduced without a screen: `cargo test -p kc-media pipewire_capture -- --ignored` (a `videotestsrc ! pipewiresink mode=provide` child as the source) gave 59 frames in 2 s before the change and 13 after.
- Fix: `hold_source_format` puts a probe on the sink pad of the videorate (`name=pace`, both pipelines) that drops upstream RECONFIGURE events, installed at the first framerate change. videorate takes any input rate, so nothing upstream needs to change. Same test: 59 → 48 (24 fps). The earlier framerate tests used videotestsrc, which renegotiates happily; test live changes against a real pipewiresrc.
- A dead stream capture is now noticed: `VideoSource::failed()` (bus error) or `quiet_for()` ≥ 10 s (a healthy screencast resends a still screen every second) ends the stream with a message. kc-voice sends `VideoNetwork` every 2 s while video is on even when nothing went out, so the check keeps running.
- That log also shows the trigger: bursts where more packets were asked for again than were sent in the window (sent=1271 lost=1654) at a Highest Bitrate of 8000.

## Targets inside the automatic ranges; bitrates to 20000 (2026-11-19)

- Each range row is Target | Lowest | Highest (prefs `fps_auto_target`, `auto_bitrate_target`; `None` = Automatic). Target is used while clean and is where it starts; loss takes it toward Lowest and it returns to Target after 5 clean reports per +10% step; above Target it climbs toward Highest only with 15 clean reports (30 s) per step (`BitrateController::with_range(floor, target, top)`, `level()` below target, `headroom()` above). Above Target, bitrate and framerate climb together.
- Settings mapping: Automatic Target = Highest; Automatic Highest = Target if set; neither = computed from the picture (and kept under Discord's REMB). Either set by hand turns off the REMB cap. So with neither target set, behaviour is unchanged.
- `VideoSettings.fps` is the highest the capture is built for; `fps_target` is applied at `adapt()` via `set_framerate` (through the RECONFIGURE-dropping probe). Checked on a real PipeWire source: 47 frames per 2 s at 24 out of a 30 build, then 40 at the next step down. `bitrate_top_kbps` is the bitrate's highest.
- `BITRATES` now go to 20000 (12000, 15000, 20000 added).
- `KUBECORD_SETTINGS_SCROLL` also scrolls the share and camera popups (`settings_panel::dev_scroll`).

## Signal bars in the status colours (2026-11-19)

- The voice panel's ping bars are 13×11 in a `kc-ping-button` (rounded rectangle, 6 px radius, no `circular`). Lit bars take the icon's CSS colour, set per state by `kc-ping-good` / `kc-ping-fair` / `kc-ping-poor` = `@success_bg_color` / `@warning_bg_color` / `@error_bg_color`, the same as the online / idle / dnd status dots. Unlit bars are faint in the button's colour. "Voice Connected" uses `kc-voice-connected` (`@success_bg_color`) instead of libadwaita's `success`, so a good connection matches it.
- `KUBECORD_VIDEO_DEMO` also shows the voice panel, with a made-up ping from `KUBECORD_DEMO_PING` (ms, default 40).

- Info panel position: on grid tiles and pop-outs the panel sits in the top corner (margin 6) and the `kc-video-info-yields` class adds 34px top margin while the tile/pop-out is hovered, so it moves below the controls. The enlarged tile keeps its controls on the right, so its panel never moves.

- Hardware encoding (vah264enc) never loaded for viewers: WebRTC receivers rewrite any SPS whose VUI lacks a bitstream restriction, allows reordering, or has `max_dec_frame_buffering > max_num_ref_frames` (`SpsVuiRewriter`, run in the H.264 depacketizer). VA-API on AMD declares 2 with 1 reference frame. The SPS is unencrypted but authenticated under DAVE, so the receiver's edit makes every keyframe fail decryption. Official clients rewrite before encrypting; `kc_media::h264::conform` now does the same (same rules), applied to every encoded frame where it leaves the pipeline. x264's SPS already passes and comes back byte for byte.
- `conform` also drops filler NAL units (type 12): AMD CBR pads each frame to its share of the bitrate (914 KB of a 1 MB test clip was filler).
- `vah264enc key-int-max` only goes to 1024; a larger value is refused with a GLib critical and the encoder falls back to a keyframe every second. Clamped (`HARDWARE_KEYFRAME_DISTANCE`), so "only when asked" on hardware still means one every 1024 frames.
- On this GPU a live `bitrate` change makes vah264enc emit a keyframe, and its keyframes are ~3× x264's (167 KB vs 60 KB at 4 Mbit 720p; `cpb-size` has no effect). Adaptive bitrate on hardware therefore changes at most every 10 s (`HARDWARE_BITRATE_SPACING`).
- Default is now the CPU encoder (`cpu_encoder: true`); a saved `false` is kept.
- Not verified against an official client: no second account to watch with. Verified: SPS check on real vah264enc output, independent parse, avdec_h264 decode of the corrected stream.

- The actual reason hardware streams never loaded (found in the user's log, `encryption failed, encrypted frame buffer is too small` on every frame once DAVE was ready): davey, like libdave, leaves 64 bytes (`TRANSFORM_PADDING_BYTES`) after a frame for the nonce plus the LEB128 list of unencrypted ranges, one range per slice. `num-slices=32` (raised from 4 in 21238e3) needs ~130. Frames were dropped before sending; until DAVE became ready they went out in passthrough, which is why the first seconds looked alive. Now `HARDWARE_SLICES = 4`, and `kc_voice::dave::MAX_VIDEO_SLICES = 12` with `video_frame_fits` (a conservative bound) checked in tests for both encoders at 720p and 1080p.
- x264 with `tune=zerolatency` makes one slice per thread, capped by height (11 at 720p, 16 at 1080p on a 16-thread machine). 16 is over the limit, so `threads=` is now capped at 12. CPU 1080p keyframes were probably failing to encrypt on machines with 16+ threads.
- When encryption fails for a frame that does not fit, the connection now warns `video frame is in too many slices to be encrypted` instead of the debug line about waiting for DAVE.
- Lesson: read the log of the failing attempt before theorising. The SPS rewrite (previous note) is real and still needed, but it was not what stopped the stream.
- Ending a stream paused the user's YouTube video: WirePlumber 0.5's `linking/mpris-pause.lua` (`linking.pause-playback`, on by default) pauses MPRIS players whose streams are linked, directly or through other nodes, to an Audio/Sink that is removed. Removing the Go Live null sink with browser streams still linked triggered it. `VirtualOutput::drop` now removes every link into the sink (`pw-link --disconnect`), waits 250 ms, then removes the sink. Checked live with a throwaway silent pw-cat stream: links reach 0 while the node is still present. Not covered: kubecord being killed (PDEATHSIG removes the sink with links in place).

## Mute and deafen shown to others (2026-11-19)

- Mute and deafen only changed the local microphone and the voice server's speaking flag; nobody else saw them. Others see `self_mute` / `self_deaf` from the main-gateway voice state (op 4). `announce_voice_state` (session.rs) sends it for the call being joined or in, on join and on every toggle; deafening also sends `self_mute: true`, as the official client does. Camera updates use the same flags.
- Your own entry in the sidebar and the call tiles uses the local choice (`VoiceUiState::own_flags`) instead of waiting for Discord's echo.
- `GatewayHandle::detached()` gives a handle whose payloads land on a receiver, for tests of what is sent.

## Chat could not reach a message just sent (2026-11-19)

- Reproduced offline with `KUBECORD_DEMO=chat`: after a message was added, the scroll adjustment reported the bottom (`upper - page - value = 0`) while the new row was drawn just below the window (top at the old visible bottom). Cause: the list's `changed` handler set the adjustment value. The viewport emits `changed` at the end of its size allocation (its adjustments are frozen while it allocates), after it has placed the list; the reallocation the new value queues is dropped, so the list stays at the old offset. Scrolling down could not move a value already at the maximum; scrolling up moved it and reallocated. The same applied to keeping the place when older rows are prepended.
- Fix: `queue_scroll_settle` does that work on the next idle (coalesced). Rows that grow late (images, embeds, edits) go through the same path.
- Rule: never set an adjustment's value from its own `changed` (or `value-changed`) handler; defer it, as with visibility changes.
- Dev aid `KUBECORD_DEMO=chat|sidebar|voice-empty|voice-people|voice-joined` (demo.rs): an offline made-up account and server fed through the real store reducers; prints `demo:` scroll measurements on stderr. Run with `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` in a scratch directory plus `KUBECORD_SCREENSHOT`.

## Channel list jumped to the top on a click (2026-11-19)

- Reproduced with `KUBECORD_DEMO=sidebar` (value 199 → 16 after clicking a voice channel near the bottom). The sidebar is rebuilt on every click and store event; the clicked button had taken the focus, and when it was removed GTK handed the focus on and the viewport scrolled to the new focus. Restoring the old value straight after the rebuild was not enough: the scroll to the focus lands later.
- Fix (sidebar.rs `render_channels`): sidebar rows no longer take focus on click; if the focus is inside the list anyway (keyboard), it is cleared before the rebuild; the adjustment value is put back after the rebuild and again on the next idle (the viewport clamps to its old height until it has measured the new rows). Redrawing the same list (`sidebar_shown`: DM mode and guild) keeps its position; another server's list starts at the top. Checked with focus forced onto the row too.
- The demo's READY guild `voice_states` are not read by the reducer (only GUILD_CREATE and READY_SUPPLEMENTAL carry them), so the demo seeds voice states with VOICE_STATE_UPDATE.

## Join Voice on the voice channel page (2026-11-19)

- A voice channel you are not in shows a Join Voice button (pill, suggested-action): under "No One Is Here" ("Nobody is in this voice channel yet.") when it is empty, and under the tiles when others are there. DM calls keep their Join Call button; both come from `voice::join_button`, which disables itself once clicked. Seen with `KUBECORD_DEMO=voice-empty|voice-people`; joining itself was not exercised (no account in the demo).

## 12-hour clock by default (2026-11-19)

- Times of day are `5:58 PM` unless Settings → Features → Time → "Use 24-Hour Time" (pref `use_24_hour_time`, default off, so existing settings files get 12-hour). `content::clock_of` / `clock_text` build every clock: message headers, "Yesterday at", edited tooltips, Discord `<t:…>` timestamps (t, T, f, F, s, S), and the ping graph's minute labels. AM/PM is spelled out, not taken from the locale's `%p` (empty in some locales).
- The time beside a grouped message floats over the avatar's 40 px, AM/PM and all, and carries the full time as its tooltip.
- Switching the setting redraws the open channel (`redraw_times`); other times update as they are next drawn. Seen with `KUBECORD_DEMO=chat` in both modes (24-hour via a sandbox settings.json); the live switch itself was not watched on screen.

## Calls that ended by themselves; voice reconnects (2026-11-19)

- User report: after a long call with a Go Live, the Voice Connected panel vanished. The log of that run (it reached the 20 MB cap and stops early the next morning) shows a Go Live that ran about two hours, then: the main gateway read failed ("Connection reset by peer"), a resumable reconnect after 1 s with no connect failure and no invalid session logged, and 49 s later the own-stream preview ended and nothing more came from the voice or stream connections. No line says why. Every path that ends a call was silent: a self voice state with no channel, a voice websocket close or error (its close code was dropped), RESUMED, op 7 and op 9. So the cause is NOT established. One candidate the code had: `VOICE_SERVER_UPDATE` during a call was ignored (`maybe_connect` returns when no join is pending), so a voice-server move ended the call as soon as the old server closed the connection.
- Also seen: the gateway's reconnect backoff never reset (1, 2, 4 … 30 s over the day). It now resets after READY or RESUMED.
- Logging added: gateway identify/resume/resumed, op 7, op 9, closes without a frame; the voice server's close code and reason, a lost connection, heartbeat send failures; "call ended" with the reason for every teardown; voice server updates during a call, a new voice session, being moved, the gateway starting a new session during a call; Go Live closes and reconnects.
- Recovery (session.rs): `VoiceHandle` (kc-voice) is now shared: `retarget` moves every clone (microphone, camera, stream video and sound) to a new connection, so a call or a Go Live changes connection without restarting its capture.
  - `VOICE_SERVER_UPDATE` during a call with a different endpoint or token → `reconnect_voice` to the new server (no leave, no UI change). A null endpoint → wait for the next update.
  - Voice close (`voice_close_action`): no close frame, 1000/1001/1006, 4009, 4015 and unknown codes → reconnect to the same server, backing off 1-16 s, 5 tries, then the call is given up and Discord told we left. 4014 and 4022 → wait up to 15 s for the gateway to name a server (or to say we left); 4006 also states the call again (op 4). 4001-4005, 4011, 4012, 4016, 4017, 4020, 4021 → the call ends.
  - READY while in a call (the gateway could not resume): the call is stated again (op 4), the new session's server update reconnects it; a running Go Live is carried (`stream_carry`) and created anew once the call is ready, its capture handed to the new stream connection.
  - Moved to another channel: the connection follows (new DAVE group), a Go Live is ended.
  - The Go Live's own connection: a dropped connection with a running capture is reconnected to its server (same backoff); `STREAM_SERVER_UPDATE` with a new endpoint moves it.
- Covered by tests that drive the account loop's handlers with a detached gateway handle and a voice connection pointed at nothing. Not seen against Discord: whether a resent op 4 for the same channel gets a new server update, and whether re-identifying to the same voice server with the same token works after 4015 or a dropped socket (no voice-gateway RESUME, op 7, is implemented). A late STREAM_DELETE for a re-created stream would end the new one (same key).
- The stream teardown now disconnects before dropping the sound share, which blocks for a moment (the log showed the stream still reporting 1.7 s after its capture was dropped).

## Image viewer no longer blocks the main window (2026-11-19)

- The viewer was an `adw::Window` with `.modal(true)` and `transient_for`; on niri it ended up out of view and the main window ignored every click while it existed. It is now a separate non-modal, non-transient window (`image_viewer.rs`, registered through `windows.rs`: one window per key, presented again instead of duplicated, closed with the main window). Rule: a separate toplevel must never be modal; short prompts are in-window `adw::AlertDialog`s. The only other toplevel, the video pop-out, was already non-modal.
- Zoom: wheel (toward the pointer), pinch, `+`/`-`/`0`, header buttons, double-click fitted ↔ 100 %, drag to pan. Starts fitted (never enlarged); 8× at most. The maths (`zoom_about`, `fit_scale`, `clamp_scroll`) is unit-tested. New scroll offsets are applied after the layout grows the adjustments (from an idle after `changed`), and zooms in quick succession start from those pending offsets, or they drift. `KUBECORD_DEMO=viewer` saves the zoomed viewer to `<screenshot>.viewer.png`.

## Moderation and server administration (2026-11-19)

- Permission logic: `kc_state::permissions` lists every bit plus `GROUPS` (the editor catalogue, `in_channels` marks bits that make sense in overwrites). `kc_state::moderation`: role hierarchy (`member_rank`, `outranks`, `can_manage_role`: owner bypasses, Administrator does NOT lift the hierarchy, nobody acts on the owner, admins cannot be timed out, managed roles and `@everyone` are never assignable) and `State::member_actions(guild, user, now)` which gates every menu item. Voice moderation (move/disconnect/mute/deafen) checks the voice channel's permissions without the hierarchy; Move To lists channels with View + Connect + Move Members.
- REST (kc-http): kick, ban (`delete_message_seconds`), unban, bans, `edit_member(MemberEdit::{Nick, Roles, Timeout, Move, Mute, Deafen})`, per-role PUT/DELETE, roles create/edit/delete/reorder, channel edit/delete, overwrites PUT/DELETE, invites list/create/revoke, audit log. Reasons go in `X-Audit-Log-Reason`, percent-encoded, at most 512 chars. 50035 errors carry the first field error in the message; `Error::describe()` explains 50013 and other common codes. NONE of these writes has been sent to Discord (no test account may be modified); only their payloads are unit-tested.
- UI: the user menu gets the moderation items (`moderation.rs`); Server Settings is an in-window two-pane `adw::Dialog` (`server_settings.rs`) with Overview / Roles (+ role editor) / Members / Invites / Bans / Audit Log, each page shown only with its permission; failures appear as toasts in the dialog and controls snap back. Channel management is on the sidebar's right-click (`channel_settings.rs`). Server mute/deafen show red.
- Reducer: GUILD_UPDATE reads description, AFK channel/timeout, system channel and default notifications; GUILD_BAN_ADD/REMOVE become `StoreEvent::BansUpdated` (bans are not cached; the Bans page reloads). Roles and members were already handled.
- `KUBECORD_DEMO=mod-*|settings-*|invite|channel-*` show all of it offline. The demo's REST client points at `https://127.0.0.1:9`, so nothing in the demo can reach Discord; `mod-error` and `settings-error` show how a failed request looks. Popovers are separate surfaces and are not in the window picture; the demo saves them to `<screenshot>.menu.png`.
- Not done: drag-and-drop of a voice participant was added but never exercised (no pointer in the demo); member search in Server Settings relies on gateway op 8 results arriving as GUILD_MEMBERS_CHUNK.

## Settings pages, voice processing, notifications, sounds (2026-11-19)

- Settings tabs (`settings_panel.rs` `PAGES`): My Account | Voice, Video, Notifications, Sounds, Chat | Advanced (captchas + log). `KUBECORD_SETTINGS=<page>` opens one; old names (`features`, `compat`, `debug`) map through `page_alias`. `KUBECORD_DEMO_LEVEL=<dB>` puts a made-up level on the sensitivity meter.
- Microphone (`kc_media::processing`): process-global `VoiceProcessing` like the devices. The mic `Capture` thread rebuilds its pipeline whenever `processing::generation()` changes (processing chain, input device, or the echo probe appearing/disappearing), so all of it applies live; a processed pipeline that fails to start or errors falls back to the plain one (`Capture::is_processed`). Chain: `webrtcdsp` (noise-suppression / echo-cancel / gain-control) from gst-plugins-bad, or WebRTC's library called directly (`apm`, feature `webrtc-apm`); then `denoise` for Strong (see "Strong noise suppression fades"). Echo cancellation needs a `webrtcechoprobe name=kcechoprobe` in a playback pipeline of the same process: call playback (`RemoteAudio`) carries it; webrtcdsp refuses to start without it, so echo-cancel is only put in the chain while a probe exists (`EchoProbeGuard` counts them). Not in the mic test's playback (it would cancel the mic itself). Properties of webrtcdsp are read at setup, hence rebuilds rather than live property changes. Test: `microphone_processing_passes_audio_and_follows_changes` (audiotestsrc through every variant, with a fakesink probe pipeline).
- The microphone is now gated (`VoiceGate`): automatic (noise floor = quickest-falling minimum, rising 1.5 dB/s; speech = 12 dB above it and at least -60 dBFS) or a manual threshold; opens on the first loud frame, holds 400 ms. Closing sends `VoiceHandle::end_talk_burst` (five unencrypted `F8 FF FE` frames, then speaking 0); held-back frames call `skip_audio` so the RTP timestamp keeps time. The gate starts open, so a silent start still ends with silence frames. The local ring follows the gate (the old -38 dB detector is gone). The mic test plays back what would be sent (gated, processed). Not yet heard by another person in a real call.
- Notifications: `kc_state::notify::decide(MessageFacts, NotifyPrefs)` is the whole rule set (own/blocked/@silent/call-start message/viewing/DND → none; DMs unless the DM is muted; level NO_MESSAGES → none; mentions (you, reply pings via `mentions`, your roles unless `suppress_roles`, everyone/here unless `suppress_everyone`) even in muted places; otherwise only ALL_MESSAGES and not muted). `State::notification_level` walks channel override → parent (category; thread → channel → category) → guild setting → `default_message_notifications`; 3 is inherit at every level. `GuildSettings.channel_overrides` values are now `ChannelOverride { mute, message_notifications }`.
- `notifications.rs`: `gio::Notification` through the application, id per channel (`message-<account>-<channel>`, so a burst replaces itself), icon = cached avatar file, click → `app.open-message` with `account:channel:message` (switches account, opens the channel, `jump_or_fetch`). Opening a channel withdraws its notification. Calls: `call-<channel>`, only while the window is not active. GTK 4 has no urgency hint, so "(N) title" in the window title stands in (`set_window_title` keeps the count in front of whatever members.rs sets). Demo runs (`KUBECORD_DEMO`, or `KUBECORD_NOTIFY_DRY`) print `demo: notification …` instead of sending. `KUBECORD_DEMO=notify` walks the cases and clicks one through the real action.
- Channel right-click: Mute/Unmute and the level (Server Default / All / Only @mentions / Nothing) via `PATCH /users/@me/guilds/{guild}/settings` with `channel_overrides: {id: {muted, message_notifications, mute_config}}`; the response is fed to the store as `USER_GUILD_SETTINGS_UPDATE`. Mute Server used `/users/@me/guild-settings/{id}` (not a documented path) and now uses the same endpoint. NONE of these writes has been sent to Discord.
- Sounds (`kc_media::sound`, `kc-ui/src/sounds.rs`): each sound is its own playbin (flags=audio, `pulsesink` with `media.role=event`, the configured output) watched by a thread; loops seek to 0 on EOS. Discord's files are not in the repo or package: `discover()` loads `https://discord.com/app`, reads `/assets/web.*.js` first (then other scripts, at most 40), collects `"./<name>.mp3":"<module>"` and `<module>(e,t,n){…e.exports=n.p+"<hash>.mp3"}` (regexes also take the `id:function(…)` / `id:(…)=>` forms), downloads `https://discord.com/assets/<hash>.mp3` into `~/.cache/kubecord/sounds/discord/`, and saves `manifest.json`. As of 2026-11-19 the main bundle (~13 MB) alone names 89 sounds and all 14 kubecord uses; `cargo test -p kc-ui discord_sounds -- --ignored` checks it live (and decodes one into a fakesink). If Discord changes how the bundle is built, discovery fails and built-in tones (WAVs generated by `tone_wav`) play; Refresh Sounds retries. Overrides: `~/.config/kubecord/sounds/<event key>.{mp3,ogg,wav,flac,opus}`.
- Sound triggers: VoiceJoined only when the UI's voice channel changes (it is reported several times per call); `VoiceLeft { lost }` (`call_lost` set by `give_up_call`) picks the disconnect sound; others joining/leaving your call are diffed from voice states; viewers from `Stream.viewer_ids` (STREAM_UPDATE) of your own stream key; outgoing ring stops when someone joins, when `CallRinging.anyone` turns false (after a 4 s grace: the call is created before we ring), on leave, or after 60 s. `KUBECORD_DEMO=sounds` prints each sound.

## Email & password login (2026-11-19)
- `kc_http::auth`: the logged-out web-client flow. `AuthClient` (no `authorization`; same browser headers and super properties as `HttpClient` via the shared `browser_headers`, referer `https://discord.com/login`, `X-Fingerprint` from `GET /experiments`, fetched once per sign-in and reused for the code step). `POST /auth/login {login, password, undelete:false, login_source:null, gift_code_sku_id:null}`; codes `POST /auth/mfa/{totp,backup,sms}` `{code, ticket, login_source:null, gift_code_sku_id:null}`; `POST /auth/mfa/sms/send {ticket}` → `{phone}`. Captcha retries put `captcha_key`/`captcha_rqtoken` in the body and in the `X-Captcha-*` headers. Auth requests are never retried (a 429 comes back as `Rejection::RateLimited`).
- `parse_response` (pure) → `AuthResponse::{Token, Mfa, Captcha, Rejected(..)}`; `Rejection` covers field errors (`errors.login/password/code._errors`), `ACCOUNT_LOGIN_VERIFICATION_EMAIL`, `ACCOUNT_DISABLED`/`ACCOUNT_SCHEDULED_FOR_DELETION`, 429, 60006 / `errors.ticket` (ticket expired), 60008 (wrong code). Messages come from Discord's `message`/field text, never the raw body. The client turns `Captcha` into `Error::Captcha`, so `AppState::with_captcha` handles it like friend requests.
- Secrets: `Password` zeroizes on drop and prints redacted; `MfaChallenge` hides its ticket; request bodies and the response bytes are `Zeroizing`. reqwest's own body copy and GTK's `GString` from the entry are not wiped. Nothing logs a body; the log file only takes other crates' warnings anyway.
- `kc-ui/src/login.rs`: the page (`LoginPage`, replacing the old token widgets on `AppState`) with an `adw::ToggleGroup` (Email & Password | Token), `adw::PasswordEntryRow`, per-field error labels, spinner while busy, code step with Back and "Text Me a Code". One code field takes 6 digits (TOTP, or SMS once a text was sent) or an 8-character backup code (`code_method`). `advance(step, result) → Next::{SignedIn, Show(step, feedback)}` is the tested state machine. A token from either form goes through `Command::Login` (checks `/users/@me`, saves exactly as before). The password field is emptied as soon as it is read. The signed-out dialog opens the Token form.
- `KUBECORD_DEMO=login-<password|token|add|busy|errors|location|code|code-sms|code-wrong|expired|submit>` shows each state offline; in demo runs `AuthClient` points at `https://127.0.0.1:9`.
- Never tried against Discord (it may flag the account): the live request shapes, the `/experiments` fingerprint, field error codes other than INVALID_LOGIN / ACCOUNT_LOGIN_VERIFICATION_EMAIL, and the body-vs-header captcha retry are from knowledge of the web client, not observed. Tests use canned JSON and a local mock HTTP server (`AuthClient::with_base("http://127.0.0.1:…")`; only loopback may be plain HTTP).

## Jumping to messages beyond the loaded history (2026-11-20)

- Clicking a reply's quote now uses `jump_or_fetch` (as search, pins and notifications did): a message outside the window loads the page around it (`?around=`).
- That page replaces the channel's window and is marked `detached` (`MessageBuffer::replace_around`) when its last message is older than the channel's `last_message_id`. A detached window takes no live MESSAGE_CREATEs, so it never has a gap; the channel's last id and unread state still update.
- Scrolling within 400 px of the bottom of a detached window fetches `?after=` the newest row (`load_newer`); a short page means it reached the present and live messages are added again.
- A "Jump to Present" pill shows over the list while detached. It, and sending a message from a detached view (`follow_sent_message`), drop the window at once (so messages arriving meanwhile are kept), fetch the newest page and rebuild.
- Before, `jump_or_fetch` replaced the window with an old page and then appended live messages after it, leaving a silent gap and no way back down.
- Unverified on screen: the demo has no REST, so the fetches were not exercised; reducers are unit-tested.

## Group DMs (group_dm.rs)
- DM list header has a `+` (Create DM) → `group_dm_dialog(None)`: an `adw::Dialog` with search (name and username), a checklist of friends (`relationships_of(FRIEND)`), removable chips for the picks, "You can add N more friends." and a Create button. One friend → `open_dm_with` (reuses an existing DM); several → `POST /users/@me/channels {"recipients": [...]}` (`create_group_dm`), the response applied as CHANNEL_CREATE (the gateway's copy then just updates the same entry) and opened.
- Cap: 10 people including you (`MAX_GROUP_SIZE`); when full, unticked rows go insensitive and `toggle_pick` refuses more. Adding to a group counts its recipients + you.
- Group DM row right-click (and the member panel's "Add Friends to Group" button): add friends (`PUT /channels/{id}/recipients/{user}` each, applied locally as CHANNEL_RECIPIENT_ADD), rename (`PATCH /channels/{id} {"name"}`, empty → null = members' names), leave (`DELETE /channels/{id}` after an AlertDialog; applied as CHANNEL_DELETE, goes to Friends if open). The member menu shows "Remove From Group" (`DELETE /channels/{id}/recipients/{user}`) in a group you own.
- CHANNEL_RECIPIENT_ADD/REMOVE were already handled by the reducer (replace-by-id, so local + gateway copies don't duplicate).
- None of these endpoints has been exercised against Discord (no live writes); bodies are unit-tested. `KUBECORD_DEMO=group-create|group-picked|group-search|group-full|group-add|group-menu|group-members|group-rename|group-leave` shows the UI offline (the demo now has ten more friends and a group DM you own).

## DM list: hover close button and full-status tooltip (2026-11-20)

- Each DM row has a small circular `window-close-symbolic` button (`kc-dm-close`), shown only while the row is hovered (CSS `button.kc-channel:hover`), with `focus-on-click` off so its click does not select the row. A 1:1 DM closes (`close_private_channel`, DELETE /channels/{id}); a group asks first (`confirm_leave_group`). Demo: `KUBECORD_DEMO=dm-hover|dm-leave|dm-deleted`.
- The DM row's status/subtitle line is ellipsised, so it now carries a tooltip of the full `row.subtitle` (the presence summary). The demo account has no custom status, so the tooltip text itself was not shown in a screenshot.

## Stream volume separate from voice; stopping a watch (2026-11-20)

- A person's screen-share sound and their voice now have separate playback volumes. The mixer (`kc_media::receive`) already keyed stream audio apart (`stream_audio_key(user_id) = id | 1<<63`); what was added is a second stored value and a second UI control. `session.rs`: `VoiceRuntime.stream_volumes` beside `user_volumes`; `SetUserVolume` now applies only to `user_id.get()`, new `SetStreamVolume` applies only to `stream_audio_key`. Both maps are re-applied on (re)connect; a watched stream's saved volume is set on its first audio packet (new mixer entries default to 100%).
- UI: the user menu gains a "Stream Volume" slider beside "User Volume" while the person is screen-sharing (`ctx.streaming`). Both built by one `playback_slider` helper in `menu.rs` on the same scale (Features → Maximum User Volume cap). `AppState.stream_volumes` mirrors the chosen values so the slider reopens at them, like `user_volumes`. Neither map is persisted to disk — same as before.
- Stop Watching: already had `Command/VoiceCommand::StopWatching` and a button on the enlarged (Stage) stream tile. Added a "Stop Watching" user-menu item (inverse of "Watch Stream", shown when `ctx.watching`) and a button in the stream pop-out window beside its info control. Stopping clears `voice.watching`, so the tile returns to `NotWatching` (a "Watch Stream" button).
- Verified on screen: `KUBECORD_DEMO=stream-menu` (the menu, with both sliders at 100% and Stop Watching) and `KUBECORD_VIDEO_DEMO=focus` (Stop Watching on the enlarged tile). The pop-out's new button is hover-revealed (CSS `.kc-popout:hover .kc-tile-controls`) so, like the pre-existing pop-out info button, it is not captured in a static screenshot; `KUBECORD_VIDEO_DEMO=popout` now saves the pop-out to `<screenshot>.popout.png` but shows only the video. Tests: mixer independence and the command→state mapping. Not verified live: no second account to watch, and watching/stopping and the two volumes against a real call are untested (voice-gateway/RTP actions).

## Optimistic (pending) message sending (2026-11-20)

- Sending a message now shows it immediately as a greyed row with a spinner and "Sending…", replaced in place by Discord's confirmation. A failed send stays as a row with "Couldn't send." + Retry / Delete.
- `Message` gained `#[serde(skip)] send_state: SendState` (Sent/Sending/Failed; Sent is the serde default, so every gateway message is Sent). `Message::pending(id, channel, author, content, nonce)` builds one.
- The temp id is `Snowflake::from_unix_millis(now, counter)` (kc-core), which sorts after every real message so the row sits at the bottom. The nonce is that id's value as a string; Discord echoes it, and `message_create` matches it to drop the pending row (`MessageBuffer::take_pending`) before inserting the real one. Idempotent: applying the HTTP response and the gateway echo both reconcile.
- `Store`: `add_pending` (skips a detached window), `set_send_state`, `drop_pending`. `nonce_str` reads a nonce as a string whether Discord sent it as a string or a number.
- Composer: `dispatch_send(channel, OutgoingDraft)` is the one send path (normal + retry). It adds the pending row, sends with `Outgoing.nonce`, and on failure marks it Failed. `OutgoingDraft` (content/reply/mention/uploads) is kept in `ChatView.pending_sends` by nonce so Retry re-sends (uploads are `Arc`, cheap to keep). Optimistic is skipped for attachments-only sends (empty bubble) and while the view is on older messages (it jumps to present instead). Demo: `KUBECORD_DEMO=chat-sending`.
- Recovery note: this work was briefly lost when a parallel agent stashed the shared tree; it was restored from `stash@{1}`/`stash@{0}`. When two agents share a tree, commit often and never `git stash`/`reset` the whole tree.

## Diagnosing a periodic app-wide hitch / DM hover flicker (2026-11-20)

- User reports: a slight hitch across the whole app "every so often", DM hover highlight flickering off/on, and the same stall affecting a running screencast — "all at once", not isolated to one area. A global, periodic main-thread stall.
- Confirmed mechanism for the DM flicker: `queue_sidebar` rebuilds the guild rail + channel list with `clear_box` (full teardown), destroying the hovered row so its PRELIGHT resets. It is queued on frequent events: DM-mode `PresenceUpdated`, `ReadStateUpdated` (every message anywhere), `VoiceStateUpdated`, `SettingsUpdated`. `PresenceUpdated` is already gated to DM mode (no rebuild while viewing a guild channel).
- Not yet pinned: the *app-wide* stall's single cause (candidates: the member-list rebuild `render_members`, a burst of store events, or sidebar rebuilds coinciding). Rather than guess, added measurement (lesson: measure the failing run first).
- Instrumentation added in `app.rs`: the UI event loop times each `handle_event` and logs `WARN "a UI event blocked the main thread" event=<kind> millis=<n>` at ≥16 ms; a 100 ms watchdog timer logs `WARN "main thread stalled" millis=<n>` at ≥250 ms. Labels are event-kind only (`event_label`/`store_event_label`), never payloads, so the log carries no private data. Next step: have the user reproduce and read which `event=` dominates.

## Boosting the user's own outgoing screen-share audio (2026-11-19)

- Feature: a "Shared Audio Boost" that makes viewers hear the user's shared stream sound louder, WITHOUT changing the user's own output/monitor volume. It scales the outgoing PCM in the stream's monitor tap, which is a separate capture (`SharedSound` records kubecord's `kubecord Go Live` virtual output), so the user's playback is untouched.
- `kc-media::audio::ScreenAudio` gained a `gain: Arc<AtomicU32>` (f32 bits) and `set_gain(f32)`; `ScreenAudio::start` takes a `gain` param (callers pass the saved value). `on_frame` calls `crate::devices::apply_gain(&mut frame, gain)` before Opus-encoding. `apply_gain` already existed (used for mic/speaker gain): scales `sample as f32 * gain` and clamps to i16 (saturates, never wraps); unity returns early. Tests in `devices.rs`: `unity_gain_leaves_samples_unchanged`, `large_boost_clips_to_the_rails_not_wraps`, plus the pre-existing `gain_scales_and_saturates` (0 = silence). Live-adjustable: the atomic is read per frame, so `set_gain` takes effect on the next 20 ms frame without restarting the stream.
- Plumbing (mirrors `SetStreamVolume`): new `Command::SetStreamAudioGain { account, gain }` → `VoiceCommand::SetStreamAudioGain { gain }`. The voice handler stores it on `VoiceRuntime.stream_audio_gain` (default 1.0) and, if a stream connection with audio is up, calls `audio.set_gain(gain)`. `ScreenAudio::start` (in `VoiceControl::StreamSource`) reads `voice.stream_audio_gain` so a stream that starts later begins at the saved boost. Test: `stream_audio_gain_is_kept_on_the_runtime`.
- Setting: `CapturePreferences.stream_audio_gain: f32` (default 1.0; the struct's `#[serde(default)]` fills it from `Default` so old settings files read as 1.0 / 100 %). UI control is in the Go Live popup's Stream Audio group (`video_setup.rs::stream_audio_controls`, now takes `account`): a `gtk::Scale` 100 %–500 % (gain 1.0–5.0) with a 100 % mark, default 100 %, and a subtitle noting it boosts what viewers hear (not the user's own volume) and that too much distorts/clips. Moving it `update_prefs` (persist) and sends `SetStreamAudioGain` live. The Go Live action also sends the saved gain before `StartStream`/`StartStreamCamera`, so the runtime has it even when the slider was not touched.
- Verified: `cargo fmt --check`, `clippy -D warnings`, `cargo test --workspace` (incl. the 3 gain tests + the runtime mapping test), `nix build` all green. Screenshot of the new control offline: `KUBECORD_POPUP=share KUBECORD_SCREENSHOT=<path>` (the share popup is an in-window dialog, so the main-window PNG catches it; a save hook was added to the no-account `share` branch in `app.rs`). The slider, 100 % mark/readout and subtitle render correctly.
- NOT verified live: no second account / real viewer, so the actual loudness viewers hear and whether a large boost audibly clips are unconfirmed against Discord. No live account actions were taken.

## "Full frames: N s ago" jittered (2026-11-20)

- The video info panel's "N s ago" was `stats.since_keyframe / arriving_fps`, where `arriving_fps` is an instantaneous estimate over the last ~1 s sample. The frame count since the keyframe climbs steadily but the fps estimate wobbles, so the quotient jumped (e.g. 39 → 37 → 39 → 40) instead of only counting up.
- Fix: `refresh_video_info` now records the `Instant` the keyframe count last increased (`Sample.keyframe_at`, carried forward until `stats.keyframes` goes up) and passes real elapsed seconds to `describe`; `describe` no longer divides by fps. The value now only climbs and resets to ~0 (within the 1 s sample granularity) when a new full frame arrives. `arriving` was removed as unused.

## Hitch diagnosis, round 2 (2026-11-20)

- The user's log (instrumented build e0fb4b2): 140× "main thread stalled" 250–300 ms in dense bursts, ZERO "a UI event blocked the main thread". Stalls begin only after joining a call with video (clean while idle/connected). So it is not kc-ui event code and not the sidebar; it is tied to in-call video. Stream was 720p30 at 17–19 Mbit/s, hardware VA-API. The self-preview re-decodes the own stream (avdec_h264) — `LocalPreview::push` feeds encoded frames to a `VideoFeed`/`VideoDecoder` into a gtk4paintablesink.
- Switching to the software (x264) encoder did NOT help → not GPU/VA-API encoder contention.
- Remaining hypotheses: whole-process CPU starvation (x264/avdec saturating cores), the GTK renderer repainting the window at frame rate, or main-thread lock contention (e.g. the store RwLock held by a background thread during big payloads).
- Added an off-thread watchdog (`kc-watchdog` std::thread, 100 ms sleep, warns ≥250 ms "off-thread watchdog stalled") alongside the main-loop one. If both stall together → process-wide CPU starvation; if only the main-loop watchdog → main thread busy/blocked. Next: user reproduces, compare the two warnings in the log.

## Hitch diagnosis, round 3 — it's the sidebar/member rebuild on a big account (2026-11-20)

- Decisive clue from the user: the hitch happens ONLY on their large account (many servers + DMs), not a small one, and with NO screenshare. So it is not video — the earlier "in-call only" was incidental (a call just generates more store events: voice states, presence).
- Why the event timer missed it: `queue_sidebar` rebuilds the guild rail + channel list in a `glib::idle_add_local_once` callback, and `render_members` runs from event arms — but the heavy sidebar rebuild is in that idle callback, OUTSIDE `handle_event`, so the per-event timer never covered it. The watchdog (outside the event loop) did catch it as "main thread stalled".
- The rebuild is a full `clear_box` + recreate of every guild tile and channel/DM row; its cost scales with account size, and it is queued on frequent events (DM-mode presence, read-state on every message anywhere, voice state, settings). Big account × frequent triggers = the bursts of 250–300 ms stalls, and the DM hover flicker (the hovered row is destroyed and remade).
- This round: `queue_sidebar` now coalesces over an 80 ms timeout (was next-idle) so event bursts collapse into one rebuild, and both the sidebar rebuild and `render_members` are timed (WARN "rebuilding the sidebar/member list blocked the main thread" millis=…). Next: confirm the per-rebuild cost from the user's log, then the real fix is to stop full-rebuilding (rebuild the rail only on guild/unread changes, the channel list only for relevant changes, and update DM status/unread in place instead of tearing down the list).

## Rail rebuild skipped when unchanged (2026-11-20)

- Confirmed from the user's log: one sidebar rebuild blocks the main thread up to 174 ms on their large account (many servers); the off-thread watchdog never stalled, so it is main-thread rebuild work, not CPU starvation; `render_members` never exceeded 16 ms. So it is the guild rail + channel list rebuild.
- `render_guilds` now fingerprints its snapshot (the `entries` rail model + the unread-DM shortcuts by id/title/icon/count + selected_guild/dm_mode/open_folders) and returns early when it matches the last render (`rail_fingerprint` on AppState), instead of recreating an avatar widget per server. Most triggers (read-state on a message in some server, presence of someone not shown) do not change the rail, so they now skip it. The rail is a pure function of that data, so skipping an identical render is safe.
- Still rebuilds unconditionally: the channel list (`render_channels`/`fill_channels` → `render_dm_list`/`render_guild_channels`). If the user's post-fix log still shows "rebuilding the sidebar blocked …" with high millis, that residual is the channel list; fingerprint it the same way, but hash only display-relevant fields (NOT the whole `Channel`, whose `last_message_id` churns on every message).

## Channel list rebuild skipped when unchanged (2026-11-20)

- After the rail skip, the user's log still showed "rebuilding the sidebar blocked the main thread" ~130–146 ms — that residual is `render_channels` (the DM list / open server's channels), which rebuilt unconditionally.
- `render_dm_list` and `render_guild_channels` now fingerprint their model and skip the rebuild when it would draw the same list (`channels_fingerprint` on AppState). The clear (`clear_box` + `voice_rows.clear()`) moved out of `fill_channels` into each builder, after its gate, so a skip leaves the list, its scroll position and hover untouched.
- The fingerprint hashes only displayed fields (`hash_channel_row`, and the DM row fields), NOT the raw `Channel` — `Channel::last_message_id` changes on every message without changing the row's look, so hashing it would defeat the skip. Includes a mode tag ("dm"/"guild"), guild_id, `selected`, collapsed categories, and incoming-request count, so switching lists or selection always rebuilds. `VoiceUser` derives `Hash`.
- Verified: fmt/clippy/`cargo test --workspace` (335) and `nix build` green; demo screenshots of the guild channel list and the DM list both render.

## Rail rebuild made cheap by reusing tiles (2026-11-20)

- Measured locally with `KUBECORD_DEMO_GUILDS=N` (adds N iconned servers to the demo READY) + a scratch timer: the rail rebuild (`render_guilds`) scales linearly with server count and dominates; the channel list is ~2 ms. Recreating an `adw::Avatar` + Button + Overlay + gestures per server is the cost (150 servers ≈ 45 ms with no image; more in reality, since cached avatars also run `set_custom_image`).
- Fix: `cached_guild_slot` memoizes each guild tile by a hash of its drawn state (name, icon, unread, mentions, selected) in `AppState::guild_slots`. A rebuild (triggered by one server's unread changing) reuses the other tiles — and their already-loaded avatars — instead of recreating them; only changed/added tiles are built. `clear_box` unparents the cached tiles first, so a reused one re-appends cleanly; stale ids are evicted each rebuild. Measured 150 servers 45 → 14 ms, and in reality more since reused tiles skip `set_custom_image` entirely.
- Remaining cost is `clear_box` + re-append of all tiles (GTK reparenting), ~0.1 ms/server. A true in-place update (no reparent when order is unchanged) would cut it further but needs widget-order diffing; deferred.
- The rail rebuild timing is now split (`rail_ms` / `channels_ms`) in the queue_sidebar log line.

## Performance diagnostics behind a setting (2026-11-20)

- The main-thread watchdogs (main-loop + off-thread), the per-event timer, and the sidebar/member rebuild timings now log only when `crate::logging::diagnostics()` is on (checked before building the warning, so free when off).
- New setting `CapturePreferences.log_diagnostics` (serde default false), applied via `crate::logging::set_diagnostics` in `apply()`, with a "Performance Diagnostics" switch in Settings → Advanced → Log File. Off by default, so release logs stay clean; turn on to investigate a hitch.

## Release correctness review fixes (2026-11-20)

Four read-only review agents went over the session's untested code. No high-severity bugs. Fixed:
- notify.rs: a muted server/channel still notified for role and @everyone/@here pings — a muted place now notifies only for a direct @mention (gated the role/everyone branches on `!muted`). Test extended.
- group_dm.rs: "Add Friends to Group" applied the optimistic CHANNEL_RECIPIENT_ADD for every selected user even when the HTTP add failed; now it applies only the ids the server accepted (stops at the first failure, reports the rest).
- menu.rs + server_settings.rs: the Server Settings members list moderated `session.selected_guild`, not the dialog's guild — so switching servers behind the (non-modal) settings window could kick/ban on the wrong server. Added `show_user_menu_in`/`attach_user_menu_in` taking an explicit guild; the members list passes `panel.guild`.
- sounds.rs: the ring's 60 s auto-stop backstop used one shared serial, so a concurrent opposite-direction ring defeated it; now one serial per direction. Also dedup script URLs with a set (not adjacent-only) before the priority sort.
- server_settings.rs: removed the dead `filling` guard (never set; the set-before-connect order already prevents spurious patches).

Left (low / uncertain, noted for the user): login Cancel during an in-flight request can still add the account (edge case); SMS-send captcha not routed through the solve flow (rare); a late STREAM_DELETE after a gateway-session rejoin could tear down a re-created stream (timing-dependent).

## Login edge fixes + LICENSE (2026-11-20)

- Login Cancel/restart race: `LoginPage.generation` is bumped in `reset()`; each request captures it and a stale result (from a cancelled or superseded attempt) is dropped (`login_answered_if_current`, and the SMS-send callback checks it). So backing out of a login no longer signs you in when the in-flight request returns.
- SMS-send captcha: `AuthClient::send_sms` now takes a captcha answer and returns `Error::Captcha` on a captcha response (via the same path as `/auth/login`); `sms_send_body` carries the captcha key. The UI's `send_login_sms` goes through `with_captcha`, so a captcha on "Text Me a Code" is solved in-app and retried instead of dead-ending. Test covers the captcha body.
- Added an MIT `LICENSE` (copyright kyleraykbs, 2026) — swap for another license if wanted; version stays 0.1.0.

## Edit Profile (user + server) and account Log Out (2026-11-20)

- Profile editor (`members.rs::edit_profile_dialog`, opened from the own-profile popup's Edit Profile button and Settings → My Account) is now an `adw::ViewStack` with an `InlineViewSwitcher`: a User Profile tab and a Server Profile tab, with one shared Cancel/Save row. Save routes by the visible tab (`save_user_profile` / `save_server_profile`).
- Avatar editing: `avatar_field` builds a 64 px preview with Change (a `FileDialog` image pick → `spawn_local` reads the bytes, refuses > 10 MB, previews via `gdk::Texture::from_bytes`, keeps the pending `AvatarEdit::Set`) and Remove (`AvatarEdit::Remove`, shows initials again). The pending edit lives in an `Rc<RefCell<AvatarEdit>>` read on save. Picking must use `spawn_local` not `spawn`: the done-callback touches GTK widgets and is not `Send`.
- User tab saves display name (`set_global_name`), bio+pronouns (`set_profile`) and avatar (new `HttpClient::set_avatar(Option<&[u8]>)` → `PATCH /users/@me` with a data URI, or `{"avatar": null}` to remove). Server tab saves nickname (`set_nickname(guild, me_id, true, nick)` — the `@me` member route) and bio/pronouns/avatar via the new `set_server_profile` (`PATCH /guilds/{id}/profile/@me`) built from `ServerProfileEdit` (nick/bio/pronouns `None` = untouched, empty string = clear; `AvatarEdit` Keep/Remove/Set). Server picker defaults to the open guild; nick prefills from state, bio/pronouns from the member profile fetch.
- kc-http: `AvatarEdit`, `ServerProfileEdit`, `avatar_body`, `set_avatar`, `set_server_profile`; payload bodies unit-tested (data URI, null remove, server-profile keep/clear/set).
- Account Log Out: each row in the account menu (`app.rs::render_account_controls`) has a `system-log-out-symbolic` button → `confirm_log_out` (an in-window `adw::AlertDialog`, destructive, since it drops the saved token) → `log_out_account`. That removes the session from `model.sessions`, removes the account from the store (`AccountStore::remove_by_token`, which handles pre-READY accounts with no `user_id`; the token is only used to identify, never printed), stops the running loop, and if it was active switches to another running session or shows the login page.
- Clean teardown: new `Command::StopAccount { account }` removes the account's entries from `VOICE_COMMANDS` (dropping the only long-lived `voice_tx`, so the account loop's `voice_rx.recv()` returns None and the loop ends) and `GATEWAYS`. The loop's exit now runs `teardown_voice` (ends call/stream) and then `gateway_task.abort()` — the gateway reconnects on its own after a socket drop, so dropping the handle is not enough; the stored `JoinHandle` (was `_gateway_task`) is aborted so no socket/heartbeat is left. Dev aid `KUBECORD_DEMO=accounts|accounts-logout|accounts-done` (the menu's Log Out buttons, the confirmation, and an actual logout that prints `demo: after logout sessions=.. accounts=.. page=..`). `accounts-done` shows sessions=0 accounts=1 page=login.
- NOT verified live (constraint: no real account writes): no avatar/profile/nick PATCH or server-profile PATCH was sent to Discord, and no real account was logged out. Only the payloads/removal logic are unit-tested and the UI is screenshotted offline. Per-server avatar/bio/pronouns beyond nickname are built and payload-tested but their live acceptance by Discord is unconfirmed.

## "Ringing …" banner on an outgoing call (2026-11-20)

- When you start a DM/group call, `start_call_with` rings the others and sets the outgoing ring (`calling_channel()`). `build_call_view` now shows a "Ringing <names>…" pill (`ringing_banner`, spinner + the channel's recipients not yet in the call) above the tiles while `calling_channel() == channel_id`.
- It clears when the ring stops: the `CallRinging { anyone: false }` handler now calls `refresh_voice_view()` after `call_stopped_ringing()`, and a recipient answering re-renders the view (they move into `people`, so they drop out of the banner; when all have answered, `anyone` is false and the banner goes).
- Screenshot-unverified: in demo mode sounds don't play so the calling slot isn't set; the logic compiles and is straightforward (a spinner + label in a `kc-ringing-banner` pill). Verify on a real outgoing call.

## Unlabeled accounts: filler text, then the name saved as the label (2026-11-20)

- `account_name` (app.rs) no longer falls back to the redacted token for an account with no label and no live session yet; it shows "Signing in…" instead (the token is never shown in the list).
- On `UiEvent::Ready`, if the account's label is empty/None it is set to the user's `display_name()` and saved (`model.accounts.upsert` + `save`). So a token-only account is named by its user once, permanently, and the filler is only ever seen during the brief first connect.

## Diagnosing MFA code rejection (2026-11-20)

- User: email+password login succeeds (`/auth/login` 200), but BOTH `/auth/mfa/totp` and `/auth/mfa/sms` return 400 ("invalid code"); `/auth/mfa/sms/send` succeeds (200). So it is not clock skew (SMS is not time-based) and not the ticket (sms/send used it fine) — it is specific to the code-submit request (`submit_code`/`mfa_body`).
- Added safe diagnostics in kc-http `auth.rs` (no secrets): `send` logs Discord's error `code`/`message`/`fields` on any failure (`WARN login request refused`); `submit_code` logs the code's length + digit count + ticket length + method (`INFO submitting a two-factor code`), never the code or ticket value. Next: user retries, and these two lines say whether the code is mangled/empty (field-read bug) or clean (a request/API issue — then the error code/message names it).

## MFA code rejected: missing device cookies (2026-11-20)

- Diagnostics confirmed: the code reaches `/auth/mfa/totp` as a clean 6 digits with a valid 70-char ticket (the one `sms/send` accepted), the system clock is NTP-synced, and Discord returns a real `60008 "Invalid two-factor code"` for BOTH TOTP and SMS. So not the code, ticket, or clock — the request itself is distrusted.
- Cause: `AuthClient`'s reqwest client had no cookie store, so Discord's device cookies (`__dcfduid`/`__sdcfduid`, set on the first request and tied to the fingerprint) were discarded and never sent on the code submit. Discord issues the ticket but rejects the actual code verification without them — the same as a browser with cookies blocked, which is why login and `sms/send` pass but the verify fails.
- Fix: `reqwest` "cookies" feature added (workspace Cargo.toml), and `AuthClient::with_base` now builds the client with `.cookie_store(true)`, so the cookies from the lazy `GET /experiments` (fingerprint fetch, the first request) carry through login → mfa. Unverified live (needs the user's next login attempt); the refused-request diagnostics stay in to confirm.

## Unlimited scroll-back, jump-to-latest button, sliding window (2026-11-20)

- The store capped each channel at 300 messages and `extend` (scroll-back) pruned the OLDEST — so loading an older page past 300 dropped the page just loaded. Scroll-back hard-stopped at 300.
- Window raised to `MESSAGE_WINDOW = 2000` and the prune direction fixed: `extend` no longer caps; callers cap the correct end — `cap_oldest` (drop the top) for live `insert`/`extend_newer`, `cap_newest` (drop the bottom, set `detached`) for `State::load_history` (scroll-back). Gated by `UNLOAD_DISTANT` (`set_unload_distant`, default on). With it on the window slides: scroll back forever, the distant newest unload and reload on the way down (reusing the detached-window machinery). With it off nothing is dropped (everything scrolled into view stays).
- Setting `CapturePreferences.unload_distant_messages` (serde default true via `default_true`), applied through `kc_state::set_unload_distant`, with a Chat → History → "Unload Distant Messages" switch.
- `chat.rs`: the old "Jump to Present" overlay is now a round go-bottom pill shown whenever scrolled up (`update_present` on `!at_bottom || detached`); clicking scrolls to the bottom, or reloads the newest page when detached. `history_loaded` calls `trim_to_store` (synchronously, before the scroll-restore anchor) to drop UI rows the store unloaded, keeping the view and store in step and actually freeing the widgets.
- Test `the_window_caps_the_correct_end_and_can_be_turned_off`. Verified on screen: not yet (the demo tree is mid-edit by another agent); the logic is unit-tested and the jump button is a standard overlay.

## Animated GIFs, favourite GIFs, file downloads (gif/favorites/download)
- Real animated `.gif` files rendered frozen: images decode to a single `gdk::Texture` (`images.rs`). New `animation.rs`: `decode` (bytes → `PixbufAnimation` via `MemoryInputStream`, `None` for a still), `GifPlayer::attach` drives a `gtk::Picture` by advancing a live `PixbufAnimationIter` on a `glib::timeout` against a virtual clock, repainting from `MemoryTexture` of each frame. Runs only while mapped (offscreen gifs stop), owned by the picture (dropped with it). `images.rs set_animated_picture` downloads via the disk cache (`file(url,"gif",…)`), animates `image/gif` bytes, else falls back to a still texture. Discord's `gifv` embeds (MP4s) keep the unchanged GStreamer `LoopingVideo` path.
- Applied to: message `image/gif` attachments (`content.rs`, new `MediaKind::AnimatedGif`), the GIF picker tiles (`composer.rs`, cap `GIF_PICKER_ANIMATED=16` animated tiles, rest still), and the image viewer (`image_viewer.rs`, `.gif` URL → animated; zoom/pan unchanged). Clicking a real gif attachment opens it in the viewer (item: click-to-open); a `gifv` keeps playing inline (its MP4 can't animate as a pixbuf in the viewer).
- GdkPixbuf gotchas learned the hard way: a GIF's Graphic Control Extension must be a full 8 bytes ending in a block terminator, and LZW code width steps up to 4 bits once the dictionary hits 8 entries — a 1-literal frame decodes as "truncated". `on_currently_loading_frame` is true for the LAST frame of a finished animation, so it can't be a frame-enumeration guard; drive the live iterator instead. Test builds a 2-frame 3x1 GIF by hand and checks it advances through distinct frames with delays.
- Favourite GIFs: `HttpClient::favorite_gifs()` (read-only `GET /users/@me/settings-proto/2`) base64-decodes the `FrecencyUserSettings` protobuf and reads `favorite_gifs` (field 1) → `gifs` map<string,FavoriteGif> (FavoriteGif: format 1 [2=image,3=video], src 2, width 3, height 4, order 5). Hand-rolled varint/length-delimited walker in `favorites.rs` (no prost/build step); fails soft to empty on any error. `Gif` gained a `video` flag so a favourite video plays as a gifv. Picker's empty-search view now shows a Favorites section then Trending (labelled sections like the emoji picker); search shows Results. Parser unit-tested against a hand-built base64 blob. Not verified live (no account exercised).
- File attachments (`content.rs attachment_widget` kc-file card): added a right-side Download button (`folder-download-symbolic`/`document-save-symbolic`), name/size left-aligned, text column `hexpand`. Click → `FileDialog::save` (initial name = filename) → `images.file` download → `gio::File::copy` to the chosen path → `set_status` Saved/Could not. Filename link unchanged.
- Demo aids (`demo.rs`): `KUBECORD_DEMO=gif` (message attachment), `gif-viewer` (viewer, saved `<shot>.viewer.png`), `gif-picker` (Favorites+Trending sections, saved `<shot>.menu.png`), `file` (file card). GIF URLs point at a public Wikipedia GIF so a still/first frame shows offline; motion needs the network. The demo REST points nowhere, so real favourites/trending/search never load there.

## Ringing banner: vibrating phone icon (2026-11-20)

- The outgoing-call "Ringing …" banner now shows a `call-start-symbolic` phone icon (class `kc-ringing-phone`, success-green) instead of a spinner. CSS `@keyframes kc-phone-vibrate` animates `-gtk-icon-transform: rotate()` in a shake burst then rest (1.3 s loop), like a vibrating phone. `-gtk-icon-transform` is the GTK4 way to transform an icon and is animatable; verified the CSS parses with no theme error.

## GIF picker: Favorited / Search tabs (2026-11-20)

- Replaced the Favorites-then-Trending sections with two tabs (linked ToggleButtons, `GIF_TAB`): **Favorited** (default) and **Search**. Opening the picker lands on Favorited.
- Favorited tab: favourites are fetched once per opening and cached (`GIF_FAVORITES`, cleared on each `connect_show`); typing filters the cache by the Tenor URL slug (favourites carry no title). Placeholder "Search your favorites".
- Search tab: empty shows Trending; a query runs `gif_search` over all of Tenor. Placeholder "Search Tenor".
- One shared flow (`gif_flow`/`fill_gif_flow`, `show_gifs`) replaces the multi-section layout; switching tab re-runs the current search against that tab's source. Verified with `KUBECORD_DEMO=gif-picker` (tabs + favourite tiles render).

## Jump button, viewer zoom, demo sign-out dialog (2026-11-20)

- Jump-to-latest button lingered: visibility only refreshed when `at_bottom` toggled, but `scroll_to_bottom` pre-sets `at_bottom`, so reaching the bottom (and clicking the button) often didn't hide it. Now `update_present` runs on every scroll event (short-circuited: the store `detached` read only happens when already at the bottom) and `scroll_to_bottom` calls it directly.
- Image viewer zoom stretched vertically at some zooms: with `ContentFit::Fill` + a size request, the ScrolledWindow stretched the picture to the viewport in the non-scrolling dimension (a wide image zoomed shorter than the viewport → vertical stretch). Fixed by centering the picture when zoomed (`halign`/`valign` Center) so it gets exactly its requested size; reset to Fill when fitted.
- Offline demos showed a real "Discord Signed You Out" dialog (for the demo account): `start_existing` started real accounts from a leftover sandbox `accounts.json`, whose token Discord rejects (4004). Activate now skips `start_existing` when `KUBECORD_DEMO`/`KUBECORD_VIDEO_DEMO` is set (the demo brings its own session); `KUBECORD_POPUP` still uses a real account.

## Setting: animate GIFs while unfocused (2026-11-20)

- Real GIFs (`GifPlayer`) previously animated whenever mapped, ignoring focus; gifv videos paused when unfocused. Now both pause when the window is unfocused by default, kept in sync by a global `WINDOW_FOCUSED` (set from the window's `is-active` handler) and `ANIMATE_UNFOCUSED` setting.
- `animation.rs`: `awake() = WINDOW_FOCUSED || ANIMATE_UNFOCUSED`; a `PLAYERS` registry of live `GifPlayer`s; `set_window_focused`/`set_animate_unfocused` refresh them all; `GifPlayer::refresh` runs the timer only when mapped && awake, and `tick` stops instead of rescheduling when not awake. `player.rs` gifv gate is now `is_active() || animate_unfocused()`.
- Setting `CapturePreferences.animate_gifs_unfocused` (serde default false), applied in `apply_devices` via `animation::set_animate_unfocused` (so it takes effect live from `update_prefs`), with a Chat → GIFs → "Animate GIFs While Unfocused" switch (off by default). The toggle also calls set directly for immediacy.

## Favourite GIFs: star button + proto writer (2026-11-20)

- Write side (`kc-http/src/favorites.rs`): added a hand-rolled protobuf *writer* beside the reader. `add_favorite`/`remove_favorite` round-trip the `FrecencyUserSettings` blob by splitting the top-level message into ordered `(field, wire, raw-value)` spans (`split_fields`), keeping every field's bytes verbatim, and only re-encoding `favorite_gifs` (field 1): its own non-`gifs` fields stay raw too, only the `gifs` map (field 1 entries) changes. Add computes `order` as max+1 and de-dupes by url (map set semantics); remove drops the entry whose key matches. Malformed input returns `None` (caller refuses to PATCH rather than clobber settings). `HttpClient::set_favorite_gif`/`favorite_gif`/`unfavorite_gif` GET the proto, apply, base64, `PATCH /users/@me/settings-proto/2`. New `Error::Other(String)`; public `FAVORITE_GIF_FORMAT_IMAGE=2`/`_VIDEO=3`.
- Safety test `favouriting_adds_an_entry_and_preserves_everything_else`: builds a blob with favorite_gifs (2 gifs + a nested unknown field 9) plus top-level unknown varint field 5, unrelated field 7, and unknown LEN field 9; favourites a new gif → asserts 3 gifs with right key/src/format/order, every other top-level field byte-identical, nested unknown survived; then unfavourites → back to 2, others still identical. Plus dedupe, empty-proto-creates-favorite_gifs, missing-url-noop (byte-identical), malformed-refuses. **The live PATCH is unverified against the real account.**
- Shared cache (`kc-ui/src/gif_favorites.rs`): thread-local `Vec<Gif>` cache used by both picker and chat. `is_favorited(url, src)` matches a cached gif by either `url` or `src`. `set_star_icon` picks filled (`starred-symbolic`) vs outline (`non-starred-symbolic`), falls back to ★/☆ labels, toggles a `kc-favorited` class (keeps filled stars visible without hover). The cache is fetched once on `UiEvent::Ready` (`prefetch_gif_favorites`, re-renders messages) and refreshed on each picker opening. **Caution:** the picker fetch must run in `done` (GTK thread), not the spawned future (runtime worker thread) — thread-locals are per-thread. `spawn`'s `done` is `Send` so it can't capture widgets; the star toggle uses `video_setup::spawn_local` (runs `done` on the GTK thread) so it can flip the button icon.
- UI: `gif_star`/`toggle_gif_favorite` (composer.rs) build the star and toggle optimistically (flip icon + cache, revert on error). Picker tiles (`fill_gif_flow`) wrap the send button in a `gtk::Overlay` with the star top-right. Chat gifs (`content.rs media_preview`) add the star to the existing overlay when `Media.favorite: Some(FavoriteTarget)` is set — real-gif attachments (format IMAGE, key = attachment.url) and gifv embeds (format VIDEO, key = original non-proxy media url). CSS `button.kc-gif-star` (style.rs): opacity 0, revealed by `overlay:hover`, gold when `.kc-favorited`.
- Demo: `KUBECORD_DEMO=gif` now seeds the favourites cache so the chat GIF's star shows filled (verified: gold star top-right of the GIF message). `gif-picker` tiles render the star too (6 tiles confirmed built), but offline the tile `Picture`s have no paintable so a popover snapshot shows empty tiles — the star structure is identical to the chat path. Screenshots: `KUBECORD_SCREENSHOT=<path>` saves to `<path>` verbatim (no `.png` suffix for the main window; `.menu.png` for popovers).

## Favorites tab empty: wrong proto field number (2026-11-20)

- The favourites parser/writer put `favorite_gifs` at field 1 of `FrecencyUserSettings`, so it never found any (the tab was empty). Confirmed against the user's live settings-proto/2 (read-only dump of field structure, no values): field 1 is `versions` (4 bytes); `favorite_gifs` is **field 2** — its values are exactly `FavoriteGif` (format/src/width/height/order) keyed by URL (the account had 3). Other frecency maps: fields 6, 9, 13.
- Fixed to `FAVORITE_GIFS_FIELD = 2` in `favorites.rs` reader (`parse_settings_proto`) and writer (`apply_change` find + create), and the round-trip tests' blob builders. The inner `gifs` map stays field 1 of `FavoriteGifs`. All kc-http tests pass.

## GIF picker animation, jump icon, reply-bar corners (2026-11-20)

- Picker tiles (search + trending) didn't animate: Discord's gif results give `src` = an animated `.gif` (media_format=tinygif) but `gif_src` = a provider alternate that Klipy serves as `.webp`, which the GIF animator can't decode. `fill_gif_flow` preferred `gif_src` → no animation. Now it animates from `src`. (Also confirmed live that `gif_search` works with `limit=50`; `limit` under ~20 is what Discord rejects as 50035, not our call.)
- The GIF star is present on every picker tile (`gif_star` in `fill_gif_flow`, both tabs); it is hover-revealed (`kc-gif-star` opacity 0→1) and gold when favourited. "Missing in search" is a stale build / not-hovered, not a code gap.
- Jump-to-latest button icon changed from `go-bottom-symbolic` (arrow + bar, reads as a dot) to `go-down-symbolic` (plain down arrow).
- Reply/edit context bar: the composer below had all four corners rounded, leaving notches where the bar's square bottom met it. `update_composer_corners` adds `kc-attached` to the composer whenever the context bar or upload tray is shown, squaring the composer's top corners so bar + composer read as one rounded box.
- Open/unverified: a specific Klipy `.mp4` gifv in chat not animating — depends on its embed `kind` (only `"gifv"` auto-plays); needs the message's embed data / log to pin down.

## Favorite GIFs are videos: play them in the picker (2026-11-20)

- Favourites loaded (3 stars) but the tiles were blank. Checked the live proto: the saved `src` of each favourite is a VIDEO (`.mp4`/`.webm`) even though `format` is IMAGE (2), and favourites carry no `preview`/`gif_src`. The pixbuf GIF animator can't render a video, and there was no still fallback → blank.
- `fill_gif_flow` now renders by media type: a `.gif` src animates via the pixbuf player; anything else (mp4/webm from favourites) plays as a looping video via `AppState::play_gif` (now `pub(crate)`, the same GStreamer path chat gifv uses), within the animate budget. Trending/search `src` is a `.gif`, so they still use the pixbuf path.
- Unverified offline (needs the account + real media URLs): that the favourite mp4/webm actually plays in a tile; the logic matches the working chat gifv path.

## Drag-and-drop, pasting copied files, compressing oversized pictures (2026-11-23)

- Paste: `connect_paste_clipboard` now checks for a `gdk::FileList` first (files copied in a file manager, which used to paste as their paths) and attaches them; a URI list with any non-local entry (a link copied from a browser) is pasted as text instead (`paste_text`). Then a `Texture` (copied image data) as before.
- Drop: `chat_drop` (a `gtk::Overlay` around `chat_box`, its visibility bound to `chat_box` so the voice-only layout is unaffected) carries a capture-phase `DropTarget` for `FileList` and `Texture`, so the composer's own text drop target never sees files. `chat_drop_hint` ("Drop to Upload", `.kc-drop-hint`) shows while a drag is over it. Files without a local path are read through GIO. Chosen, pasted and dropped files all go through `attach_files`.
- Limit: `upload_limit` is per channel: the larger of the account's (10/50/500 MiB) and the server's boost limit (`Guild::premium_tier`, new; tier 2 → 50, tier 3 → 100 MiB; kept across lighter GUILD_CREATEs, updated on GUILD_UPDATE).
- Over the limit, `add_upload` hands off to `prompt_too_large` (`upload_compress.rs`): an AlertDialog with Cancel Upload / Compress… / Auto Compress for still pictures (animated GIFs and non-pictures get just OK). Output is always JPEG (`name.jpg`), alpha flattened onto white, EXIF orientation applied.
- Auto Compress: for each JPEG quality (92 → 50) find the largest longest side that fits (sqrt-of-ratio guesses, then bisection to within ~2.5%), score = 2·log2(min(side, 2560)) + a per-quality cost, keep the best; stops early when a lower quality cannot win. Pixels past 2560 are free to give up, so huge photos get downscaled before quality drops.
- Compress…: resolution (original + standard longest sides under it) and a quality slider; every change re-encodes off the main thread (slider debounced 350 ms, so it measures when the drag settles), stale results dropped by a generation counter. Upload is insensitive until the last measured result fits the channel's current limit.
- Dev aid in `KUBECORD_DEMO=uploads`: `KUBECORD_UPLOAD_RESPOND=auto|compress` answers the prompt; `KUBECORD_UPLOAD_DROP_HINT=1` shows the drop hint. Checked by screenshot: prompt, Compress (fits and over-limit), Auto (66 MB plasma → 1.9 MiB at full size; 23 MB noise → 9.7 MiB), drop hint.
- Not exercised: a real drag from a file manager or browser, and a real clipboard file paste (no input automation here); a boosted server's limit live.

## Call timer (2026-11-23)

- `VoiceUiState.since` (an `Instant`): set when the account joins a channel, kept when `VoiceJoined` repeats for the same channel, restarted on a move. `voice_elapsed` beside "Voice Connected" shows `m:ss` / `h:mm:ss` (`call_duration`), ticked by a 1 s `call_timer` that stops itself when the call ends. Local clock only: a call joined before kubecord started (or on another client) counts from when this client saw it. Checked with `KUBECORD_DEMO=voice-joined` (0:05 after 5 s).
- Nix builds only see git-tracked files: a new source file needs `git add` (or `-N`) before `nix run`/`nix build`.

## Attachments in the "Sending…" row; call times for calls you are not in (2026-11-23)

- `dispatch_send` now shows attachment-only sends optimistically too. `pending_attachments` gives the pending message its attachments: pictures are copied to `$XDG_CACHE_HOME/kubecord/sending/<nonce>-<i>.<ext>` and shown from that `file://` URL (the image cache and GIF player already read `file://`), with their size read from the header (`picture_size`: PixbufLoader `size-prepared`, image-webp for WebP); other files show as a name/size card. The row gets the usual `kc-sending` grey + spinner, or Retry/Delete. Copies go on success or Delete; the folder is emptied at startup. Checked offline (`KUBECORD_DEMO=uploads KUBECORD_UPLOAD_SEND=1`): the failed row with greyed pictures.
- `State::call_starts` (channel → `CallStart { at, exact }`), kept by `track_call_starts` after voice-related events: a channel gets a start when it becomes occupied and loses it when empty. A DM call's start is its CALL_CREATE `message_id` timestamp (exact, even for calls under way at sign-in). Server voice channels occupied at READY/GUILD_CREATE have no known start (Discord sends none): `exact: false`, shown as `≥ 4:07` with an explaining tooltip.
- `call_timer.rs`: `label(start)` registers a label weakly; one 1 s tick updates mapped ones and stops when none are left. Shown beside occupied voice channels in the sidebar and above the tiles in the call view (joined or not). Checked with `KUBECORD_DEMO=voice-people` (+ `KUBECORD_SIDEBAR_END=1` to scroll to the voice channels).
- Correction (from the user's HAR `discord.com4.calltime.har`): Discord DOES give a server voice channel's call start. `select_guild` already sent op 43 `{guild_id, fields: ["status","voice_start_time"]}`; the answer is the `CHANNEL_INFO` dispatch `{guild_id, channels: [{id, status, voice_start_time}]}`, and live changes come as `VOICE_CHANNEL_START_TIME_UPDATE {id, guild_id, voice_start_time | null}`. `voice_start_time` is Unix SECONDS (the web client's `VoiceChannelStartTimeStore` multiplies by 1000; it only reads it for GUILD_VOICE). Both now set `call_starts` exactly and emit `StoreEvent::CallStartUpdated` (sidebar + open call view redraw). The `≥` fallback remains only until that answer arrives (or for a server never opened). Not yet seen against live Discord.

## Grouped messages lined up with the first one (2026-11-24)

- A grouped row's hidden hover time (`12:22`, 0.7em) was wider than its 40 px `width_request`, so the gutter grew (~4 px here; depends on the font) and the text sat right of the text under the avatar. The time is now an overlay on a fixed 40 px slot (unclipped), so it can never size the gutter. Checked with `KUBECORD_DEMO=chat`.

## Per-user voice and stream volumes are remembered (2026-11-24)

- `volumes.rs`: `$XDG_CONFIG_HOME/kubecord/volumes.json` (`{"users": {id: f32}, "streams": {id: f32}}`, mode 0600), only values away from 1.0. Loaded into `AppState.user_volumes`/`stream_volumes` (the menu sliders' starting values) and into each account loop's `VoiceRuntime` maps, which are applied to the mixer when a call connects and when a stream is watched (unchanged paths). `set_user_volume`/`set_stream_volume` call `save_volumes_soon` (written 600 ms after the last change). Local Mute (volume 0) is remembered too. Kept per user, not per account. Not yet checked in a real call.

## Videos play in the chat; YouTube and other sites through yt-dlp (2026-11-29)

- Clicking a video (attachment, bare video link, or a webpage `video` embed such as YouTube) plays it in place (`play_inline`, video_player.rs) over its poster, with GTK's own controls (`gtk::Video`) and a Pop Out button shown on hover. Pop Out moves the same `gtk::Video` widget into a window (`pop_out_chat_video`), so it carries on; handing the stream to a NEW `gtk::Video` made its controls seek the stream to 10 s while setting up (measured: 307 s → 10 s). Closing the window pauses it.
- `media_stream.rs`: `UriStream`, a `GtkMediaStream` subclass (also re-implements `GdkPaintable`, forwarding to `gtk4paintablesink`'s paintable) over a `gst::Pipeline` of one `uridecodebin` per URI (one, or a video and an audio one). Branches are added in `pad-added` as streams appear (first video → videoconvert → sink, first audio → … → `volume name=kc-volume` → autoaudiosink, the rest → fakesink). Prepared on the first ASYNC_DONE; position ticked every 250 ms; `update_audio` drives the volume element. HTTP URIs use `download=true` + `ring-buffer-max-size` 64 MiB: fed as a plain stream, qtdemux cannot seek YouTube's fragmented MP4 (seek returned false); with it, seek to 300 s landed at 305 s.
- `resolve` runs `yt-dlp --dump-json --format "bv*[height<=1080][vcodec^=avc1]+ba[acodec^=mp4a]/bv*[height<=1080]+ba/b[height<=1080]/b"` and keeps each chosen format's URL + `http_headers` (cached 1 h per page). YouTube no longer offers above 360p with sound in one file, hence two streams.
- `media_proxy.rs`: a 127.0.0.1 HTTP server (random 32-hex token per stream) GStreamer reads site streams from. It fetches the real URL in closed ranges of 2 MiB (`kc_http::cdn::fetch_range`, no credentials) with the site's headers and answers GStreamer's Range requests. Measured on googlevideo: a plain GET, `bytes=0-`, or a closed range of 3 MiB+ gets 403; 2 MiB ranges get 206. Pieces are clamped to the known length.
- yt-dlp age matters: 2026.07.04 (nixos-26.05 at the July lock) gets 403 from YouTube even for its own downloads; 2026.11.23 (unstable) works. The Nix wrapper appends nixpkgs' yt-dlp to PATH (`--suffix`), so a newer system one wins. AUR: optional dependency. Flatpak: not bundled (website videos open in the browser there, with a notice).
- Dev aid `KUBECORD_DEMO=video-inline` (+ `KUBECORD_DEMO_VIDEO=<mp4>`, `KUBECORD_DEMO_PAGE`, `KUBECORD_VIDEO_PLAY=file|page`, `KUBECORD_VIDEO_SEEK=<s>`, `KUBECORD_VIDEO_POPOUT=1`). Checked: local file plays; YouTube 1080p plays, seeks, pops out and continues. Not checked: other sites, hover look of the Pop Out button, a real Discord attachment (CDN URL, direct, no proxy).


## Wire fidelity checked against Chrome (2026-12-02)

- `tools/wirecheck/` (README there): captures Kubecord and stock Chrome with pasta (no root) plus TLS key logs (`KUBECORD_KEYLOG`), and compares them request by request; `wirecheck.py run` reports on `captures/` (gitignored: it decrypts to tokens). `kc-probe wire-probe` sends one request of each shape to a 404 path for header checks without an account.
- HAR exports can't show header order: Chrome's HAR sorts headers alphabetically. Only a pcap shows it. A LibreWolf HAR does keep the order Discord's JS adds its headers in.
- Chrome reorders a page's fetch() headers itself, and the order depends on the whole set of headers (a hash table's order). `crates/kc-http/src/chrome_order.rs` is generated from Chrome's own traffic for every set Kubecord sends; regenerate with `tools/wirecheck/gen-chrome-order.sh` when Chrome's major version changes. All API requests go through `kc_http::browser::send`, which applies it.
- `vendor/http2` patches wreq's HTTP/2 library for Chrome's HPACK indexing and per-request priority dependency (vendor/README.md). Re-apply when wreq updates http2.
- Verified identical to Chrome 158 on the wire: TLS ClientHello (JA4 without GREASE), HTTP/2 SETTINGS/WINDOW_UPDATE/pseudo order, header order for every request shape, HPACK policy, priority weight 220 (sent 219), `content-length: 0` on bodiless POST/PUT/PATCH, `origin` only on non-GET, one `cookie` field per cookie.
- Known gaps: no HTTP/3; no `cf_clearance` (Cloudflare JS); UDP voice vs WebRTC; analytics not sent; `x-discord-mfa-authorization` isn't in the order table yet (falls back to a general ranking); after a password login Kubecord still makes one `GET /users/@me` the web client doesn't.
- The REST/gateway/voice changes from the 2026-12-02 captures are not yet verified with a logged-in Kubecord capture: do the checklist scenarios with `tools/wirecheck/capture-kubecord.sh` and run `wirecheck.py run`.

## File choosers without a FileChooser portal; stream previews without joining (2026-12-07)

- `gtk::FileDialog` goes through xdg-desktop-portal whenever it runs. With `default=gnome` outside a GNOME session, x-d-p-gnome exports only Settings, so the frontend's call fails (`Backend call failed: No such interface "org.freedesktop.impl.portal.FileChooser"` in the portal's journal) and nothing shows. GTK maps the portal's failure response to `DialogError::Dismissed`, the same as the person closing it. `file_picker.rs` treats "dismissed while our window never lost focus, within 3 s" (or `Failed`) as the portal failing, reopens the request as the in-process `FileChooserDialog`, and uses that for the rest of the run. Every `FileDialog` goes through `crate::file_picker::{open, open_multiple, save}`.
- Stream previews: `GET /api/v9/streams/{key percent-encoded}/preview?version={ms since epoch}` → `{url}` on cdn.discordapp.com (from the 2026-12 HARs; needs Connect, not being in the call; `call:` keys often 404). `stream_preview.rs` reuses an answer for 30 s. Shown when hovering a LIVE row in the channel list, and dimmed behind an unwatched stream tile. Our own Go Live uploads one: `POST /streams/{key}/preview` with `{"thumbnail": "data:image/jpeg;base64,…"}`, a 512×288 JPEG (13-voice.har: posted 2–3 s after the stream's voice session description; a second within a minute got 429, retry_after ≈ 38 s). `PreviewGrab` in `session.rs` asks the encoder for a keyframe 3 s after StreamReady and every 5 min (the repeat interval is a guess, not seen in a capture), `kc_media::thumbnail::keyframe_jpeg` decodes it, and the UI posts it with the account's own `HttpClient`. Settings → Video → Stream Preview can send a picture of your own instead (`custom_stream_preview`, kept at `$XDG_CONFIG_HOME/kubecord/stream-preview.jpg`, centre-cropped to 16:9).

## Rail voice badge and stream viewers (2026-12-09)

- Web client (captured bundle): each server icon gets an "upper badge" (top
  right; mentions stay bottom right). Not in the server's call: hidden if
  the server is muted; else a live stage you can see, else the busiest of
  stream / camera / voice among voice states in channels you can VIEW, not
  muted, not the AFK channel, not a stage, not blocked users. In the call:
  stage, else your own stream, else anyone's camera in your channel, else
  voice, drawn green (`isCurrentUserConnected`). A closed folder shows only
  your own call's badge. `State::guild_voice_activity` + `rail::rail_voice`.
- Stream viewers come from STREAM_UPDATE `viewer_ids` (owner gets them for
  their stream). The web client shows up to 3 24px faces, the last replaced
  by "+N" past 3, with a hover list. Kubecord puts them bottom right of
  stream tiles (one CenterBox row with the name and members toggle, so they
  never overlap) and of a popped-out stream window; `stream_viewers_changed`
  refreshes both. Demo: `KUBECORD_DEMO=stream-viewers`.

## Server rail drag and drop, folders, window size (2026-12-10)

- Web client (SortedGuildStore): GUILD_MOVE_BY_ID {sourceId, targetId,
  moveToBelow, combine}. Combine onto a top-level server makes a folder
  (random 32-bit id, `Math.floor(2**32*Math.random())`), onto a folder adds
  to it; folders never go in folders; emptied folders vanish. On drag end it
  saves `guild_folders` whole (`updateAsync("guildFolders")`, folders only:
  loose servers as id-less entries, folders with id/name/colour wrappers).
  Kubecord: `rail_drag.rs` (`drop_for` zones: top/bottom quarter above/below,
  middle joins; `plan_rail_move`), `settings_proto::guild_folders_to_settings_base64`,
  `HttpClient::set_guild_folders` (one PATCH settings-proto/1 per drop,
  optimistic; a failed save restores the old list).
- Folders: closed = 2×2 server icons on a tile of the folder colour (40%),
  right-click Folder Settings (name, Discord's colour choices) / Mark Folder
  As Read / Ungroup Folder. Demo: `KUBECORD_DEMO=rail`.
- Discord also tracks per-server usage itself: FrecencyUserSettings
  (settings-proto/2) field 12 `guild_and_channel_frecency`, a map of id →
  FrecencyItem. Candidate source for sorting the rail by use.
- Window: first launch 1280×800 fitted to 85% of the screen; size and
  maximized state remembered in `<data>/window.json` (`window_size.rs`),
  not written by demo/screenshot runs.

## Server list sorted by use, pins; voice right-click (2026-12-10)

- Settings → Server List (`servers` page; `auto_sort_servers`) and a cog
  under + in the rail. `server_sort.rs`: score = Discord frecency formula
  (age-weighted recent uses: 100/70/50/30/10 at 3/15/30/45/80 days, times
  total / count) over Discord's `guild_and_channel_frecency` (one GET of
  settings-proto/2 per account per run, while sorting is on) plus servers
  opened here (`server_sort.json`, with the pins). Scores bucketed by
  log₁.₂₅ so near-equal servers don't swap. Folders rank by their best
  server and keep their inside order.
- Pins (per account, `guild:`/`folder:` keys): pinned items first in their
  dragged order, the rest sorted; a drop next to a pinned item pins, next to
  an unpinned one unpins; a folder made on a pinned server is pinned.
- Re-sorts on window focus-out. Saves: user actions (drag, pin, Sort Now)
  debounce 1.5 s into one PATCH; automatic re-sorts at most every 10 min
  (`rail_drag::SaveQueue`). Demo: `KUBECORD_DEMO=rail-sorted`.
- Right-click on a voice occupant sometimes did nothing: `user_context`
  bailed when the user wasn't in `state.users` (voice states can arrive
  without `member.user`; opening the member list loaded them, which is why
  it "fixed itself"). The menu now opens regardless and asks for the member
  (op 8 by id) when unknown.

## Noise suppression works; GStreamer echo cancellation measures nothing (2026-12-10)

- Kubecord's mic processing is in-process GStreamer (`processing::chain`:
  `webrtcdsp`, `audiornnoise`), so it never shows as PipeWire nodes. The
  installed build has all three elements; logs show `microphone pipeline
  rebuilt processed=true`, and the processed audio is what is sent.
- Measured (`cargo test -p kc-media noise_is_suppressed -- --ignored
  --nocapture`): steady white noise −35.2 dB → −47.8 (Standard, webrtcdsp)
  and → −47.4 (Strong, RNNoise).
- Echo (`echo_is_cancelled`, same flags): pink noise through
  `webrtcechoprobe`, fed back 40 ms later at 0.3 gain into `webrtcdsp
  echo-cancel=true`: −42.6 → −42.6 dB, i.e. nothing. Also nothing with
  delay-agnostic, extended-filter, mono, unattenuated, or without the
  timestamp offset. Read the 1.28 source (probe stores running-time PTS,
  dsp reads by capture PTS + probe latency, `set_stream_delay_ms(delay)`);
  no obvious misuse found. Call playback always carries the probe
  (`RemoteAudio::start` → `Output::start_with(.., true)`).
- PipeWire's own `libpipewire-module-echo-cancel` (+ `libspa-aec-webrtc`)
  is installed on NixOS; candidate replacement that also shows in patchbays.
- Settings → Voice already has Mic Test: the processed mic (suppression and
  sensitivity gate, no echo cancellation since nothing plays) played back.

## Volume sliders on Discord's curve (2026-12-11)

- Web client (module with `perceptualToAmplitude`/`amplitudeToPerceptual`,
  t = 100): slider p → gain: p<1 ? p^2.8 : 10^((p−1)·6/20); the user volume
  slider shows `M(stored)` and stores `w(slider)`, i.e. Discord stores the
  gain (0–200, played at /100). `volumes::{slider_to_gain, gain_to_slider}`;
  `menu::playback_slider` moves on the curve, volumes.json still holds
  gains. Boost caps (gain 1–5×) top the slider at 100/200/259/300/333%.
- The "right-click on voice tiles often does nothing" relay (kyle-b4) is the
  uncached-user bail fixed the day before (same `attach_user_menu`); no
  overlay or gesture in voice.rs/call_bar.rs catches secondary clicks, and
  speaking does not rebuild the call view.

## Soundboard effects and volumes; incoming audio per SSRC (2026-12-12)

- VOICE_CHANNEL_EFFECT_SEND carries `emoji {id,name,animated}`,
  `animation_type/id`, `sound_volume`, `name` (web client handler). The
  store event now passes the emoji. `soundboard_effect.rs`: blurple ring
  (`.kc-soundboard`) + emoji popover over the avatar on the person's voice
  row and call tile, re-applied on a 150 ms tick (rows/tiles are rebuilt),
  ended when the sound here finishes (unheard: 3 s; cap 8 s).
- Volumes: Settings → Sounds → Soundboard Volume (`soundboard_volume`,
  gain, Discord curve) × per-person "Soundboard Volume" in the user menu
  (`volumes.json` `soundboard`) × the sound's own volume. `sound::play`
  now allows gain up to 2.0.
- A friend sounded "lagging on a steady interval, robotic, slow motion"
  only to us: the mixer keyed jitter buffers by user, dropping the SSRC, so
  two streams from one person (two devices / a stale SSRC) shared one
  buffer and decoder; each clash read as a gap or late packet and was
  concealed. Speakers are now keyed (mixer key, SSRC); volumes follow the
  key. Depths are scaled to each stream's packet length
  (`opus packet get_nb_samples`), so 40/60 ms packets do not multiply the
  delay. `RemoteAudio::log_trouble` logs per-SSRC late/concealed/skipped
  every 5 s when any happened ("someone's sound had trouble").
- Settings dialog: 90% of the window, following resizes and maximize.

## Incoming voice timed by RTP timestamp, not sequence (2026-12-12)

- The real cause of the one "robotic, slow motion on a steady beat" friend
  (user 802195191007281153): his client's RTP sequence numbers do not step
  by one per 20 ms packet (`odd_sequence` ≈ 80–90% of packets: timestamp
  advanced exactly one packet length while the sequence did not advance by
  one). Arrival was steady (longest gap 40–60 ms in speech). By sequence,
  every skipped number read as a loss: FEC/concealment filled it, two frames
  played per real packet, the backlog overflowed (`skipped` 80–160 per 5 s).
- `Speaker::push` now places a packet by `timestamp / (packet_ms·48)` on the
  16-bit counter the buffer extends (wraps every ~24.8 h as a restart).
  After: skipped 0, recovered ~0, concealed only at speech ends. Discord's
  clients (NetEq) time by timestamp, which is why only we heard it.
- The trouble line also has `longest_gap_ms` and `odd_sequence`.

## In-app WebRTC audio processing (feature `webrtc-apm`, on in the flake)

- `kc-media/src/apm.rs`: one `webrtc_audio_processing::Processor` (crate
  2.1 → system webrtc-audio-processing-2), mono, 10 ms frames. Render =
  the call mixer's output frame (`RemoteAudio::start`), capture = each mic
  frame (`Capture::start`). Echo (AEC3, delay estimated by the library),
  Standard NS (Moderate; High when Strong but RNNoise missing) and auto gain
  (GainController2). With the feature, `processing::chain` leaves out
  `webrtcdsp`; RNNoise (Strong) stays in GStreamer.
- Measured (`cargo test -p kc-media --features webrtc-apm --test
  webrtc_apm_echo -- --nocapture`): simulated echo −28.8 → −46.9 dB, vs
  0 dB through `webrtcdsp`. Not yet tried in a real call.
- **Never load GStreamer's webrtcdsp plugin beside it** (2026-12-26): it
  brings webrtc-audio-processing 1.3, whose calls land in 2.1's functions of
  the same name (1,287 of them) with objects of another size. A test with
  both crashed every time; a call loaded both as well, through the
  `webrtcechoprobe` in its playback, until `echo_probe_available` said no.
  Test kc-media with `--features webrtc-apm`, as the flake does.

## Settings/menus round (2026-12-12)

- Voice → Connection is now tabs (gtk::StackSwitcher; adw::InlineViewSwitcher
  was suspected of breaking the layout, but the real culprit was the banner
  below): "Your Mic" (default) = `send_bitrate_kbps` (0 = the voice channel's
  `bitrate`, set on VoiceJoined via `audio::set_channel_bitrate`) and
  `send_loss_percent` (Opus in-band FEC + packet_loss_perc, default 10),
  applied live by the mic encode loop; "Hearing Others" = the four buffer
  settings.
- Nix banner: per page, only where that page has Nix-marked rows
  (`declared_on` counts badges under the page), plus "N declarative" by the
  close button. An `adw::Banner` inside a stack page blanked every page
  (negative width allocations); a plain label is used.
- Stream tiles get a stream-only menu (`attach_stream_menu`: Watch / Stop
  Watching + Stream Volume / Pop Out); the person menu shows Stream Volume
  only while watching.
- Soundboard emoji sits in the middle of call cards (overlay), popover
  above smaller avatars; your user-bar avatar gets the speaking and
  soundboard rings.
- Server icons: custom tooltip (`guild_hover`): name + faces of people in
  its viewable non-AFK voice channels, FlowBox of 24 px avatars, 8 a row,
  +N past 24. Not checked on screen (hover can't be scripted in the demo).

## Settings and menu redesign (2026-12-12)

- Followed anthropics/skills frontend-design: plan first; no imposed palette
  or typeface (Kubecord follows the system/Stylix or Discord theme and the
  user's font), so hierarchy, copy and structure carry it.
- Menus: `menu_item` gives every item an icon from what it does
  (`menu_icon`, same action same icon), blank when none so text aligns;
  volumes are one row (icon, slider, value; name in the tooltip); order is
  profile → voice → stream → apps → moderation → Copy ID → relationships,
  destructive red last; rounded hover, focus ring; popover pops in
  (`popover.kc-popmenu`).
- Settings: page titles hidden (the header names the page); column 900 px;
  `condense` cuts group descriptions, row subtitles and page intros over
  110 chars to their first sentence, the full text in the tooltip.
- Theming → Motion → Animations (`animations`, default on): `motion.rs`
  sets `gtk-enable-animations` to system && setting, so CSS animations and
  transitions all follow it and reduce-motion always wins.

## Responsiveness audit (2026-12-12)

- Settings opened in ~290 ms (release, demo data): all 11 pages built
  (~60 ms; Voice 25 ms listing PulseAudio devices twice) and the stack,
  homogeneous, measured every page. Now pages are built on first selection
  (placeholders + `ensure_page`), the stack is non-homogeneous, and device
  lists come from `devices::known()` (cached; refreshed in the background
  at launch and after each use): ~15 ms to open.
- Watchdog is a 50 ms tick reporting gaps ≥ 120 ms (was 100/250), so click
  stalls of ~70 ms+ show with Log Diagnostics on. Clicks are not UiEvents
  and were invisible to the per-event timing.
- perf (nixpkgs#perf, `-e cpu-clock:u`, paranoid=2 is enough): the other
  stalls in demos (startup ~200 ms, first dialog ~350 ms, first Server
  Settings ~340 ms) are Mesa compiling shaders (`nir_*` in
  libvulkan_radeon). Demos used a fresh XDG_CACHE_HOME, so an empty Mesa
  shader cache; with a kept `MESA_SHADER_CACHE_DIR` every later run had no
  stall ≥ 70 ms at all. GSK_RENDERER=ngl was worse. Use a persistent
  MESA_SHADER_CACHE_DIR when measuring demos.
- User-bar avatar ring: a `.kc-user-ring` overlay box on `user_avatar_slot`
  (style on the avatar inside the account MenuButton never rendered);
  members.rs keeps it when rebuilding the slot's overlays.

## Transparency surfaces and Edit Profile redesign (2026-12-12)

- Transparent mode: raised surfaces (user bar, message box, `.card` such
  as the voice panel, hover toolbar, share bar, notices, dark tiles) all
  use one "raised" opacity, halfway between the pane opacity and solid,
  capped at 95%, from the same `transparency_css` in both themes (the
  Discord path had 99% message box and solid cards; the system path left
  them to the theme). Nothing raised is fully opaque, so no surface
  becomes the window's opaque region (the 1px-line compositor bug).
- Edit Profile: header with Cancel/Save, tabs on their own bar under it
  (in the header they truncated with monospace fonts), identity block
  (88 px clickable avatar with pencil, name and pronouns updating live,
  Change Avatar / red Remove), Adwaita EntryRows with Discord's limits
  (32/40/128), About Me in a card with a live x/190 count, custom status
  as one EntryRow with the emoji as prefix; server tab: Server ComboRow,
  then the same identity block and rows; empty state when in no servers.

## Login clarity and focused-account-first startup (2026-12-12)

- `ConnState::Connected` (gateway Hello, no READY yet) now reads
  "Logging in…" (was "Connected"); the top notice says "Logging in as
  <name>…" in that state too; the Friends page shows a "Logging In…"
  status page instead of "No One Is Online"; the user-bar avatar gets a
  spinning accent arc (`.kc-user-slot.kc-connecting`, on the ring overlay)
  and loses its status dot until READY; account menu rows show a spinner
  while connecting, logging in, or waiting their turn.
- Startup: the default/focused account starts alone; the others
  (`WAITING_ACCOUNTS`) start when it is READY, after 10 s, or when one of
  them is picked in the account menu. Before, all started at once in saved
  order. Demo: `KUBECORD_DEMO=logging-in`.

## Mobile indicator, devices and connections in profiles (2026-12-12)

- `Presence.client_status` (desktop/mobile/web/embedded/vr → status) is kept
  from PRESENCE_UPDATE, member-list items and READY presences. The web
  client's `isMobileOnline`: mobile online and desktop and VR not; then the
  dot is a phone. `State::dot_status` returns `online-mobile` for that and
  every avatar dot (friends, members, DMs, profiles) uses it; `status_dot`
  draws a green phone for it, `status_label` says "Online on Mobile".
- Profiles: a device line (Desktop/Mobile/Web icons) under the handle while
  not offline (`State::devices_of`), and a Connections section from the
  profile response's `connected_accounts` (service name, account name,
  verified check, an open-page button for services with a known URL form:
  GitHub, Twitch, Reddit, Steam, YouTube, Spotify, X, Bluesky, TikTok,
  domains, Mastodon). Generic icons, no brand logos.
  Demo: `KUBECORD_DEMO=mobile`.

## Connection logos and cards (2026-12-12)

- Logos are Discord's own, discovered like the sounds: the main web bundle
  (`web.*.js`) has the platform list (`type:…GITHUB,name:"GitHub",…,
  icon:{…lightSVG:n(514003),darkSVG:n(911272)…}`) and the icon modules
  (`911272(e){"use strict";e.exports="/assets/<hash>.svg"}`); all 31
  services resolved from the captured bundle. `connection_icons.rs` keeps a
  manifest and the SVGs in `~/.cache/kubecord/connections/`, fetched on
  first need (darkSVG on dark themes, as the web client picks); a generic
  icon shows until then. Keys normalise `EPIC_GAMES`/`amazon-music` to
  alphanumerics.
- Profile Connections: a two-column `gtk::Grid` (homogeneous; a FlowBox
  fell to one column because the widest card's natural width set them
  all); cards are buttons (logo tile 36 px, bold name ellipsized with the
  full name in the tooltip, verified check, service caption, open/copy
  mark floating in the corner on hover/focus). Click opens the page, or
  copies the name and shows a check for a moment.
- Demo: `KUBECORD_DEMO=profile` (seeds a made-up profile via
  `HttpClient::seed_profile`), `KUBECORD_DEMO_SCROLL=1` to scroll to the
  end; the logos need the network (public discord.com assets).

## Login freeze (2026-12-12)

Measured with `KUBECORD_DEMO=big-login` (a busy account's READY and
READY_SUPPLEMENTAL a second after the window shows, applied off the main
thread as the gateway task does; `KUBECORD_DEMO_SCALE=3` for 300 servers,
1500 DMs, 900 friends). It turns the performance diagnostics on, and
`render_all` now logs each part over 5 ms with them on.

- The worst by far: every friend's presence in READY_SUPPLEMENTAL redrew
  the Friends page (the startup view) at once: 300 friends, 300 rebuilds
  of a 300-row list, a 35 s freeze (release build). Now `queue_friends`
  (80 ms, coalesced, like `queue_sidebar`).
- READY drew everything twice (the store's Ready event and the session's
  `UiEvent::Ready`). Both now `queue_render_all` (one idle redraw); the
  session's Ready still clears the user bar's spinner at once.
- The DM list, the Friends list and the server rail are built a screenful
  first and the rest in idle batches (frames draw between them). Filling
  stops when a newer list replaces it (its fingerprint, or the Friends
  ListBox losing its parent). Only when it cannot jump under the reader:
  the DM and Friends lists batch only when shown from the top, the rail
  only when many tiles are new (later rebuilds reuse cached tiles at once).
- Release build, 3x scale, after: no main-thread stall over 120 ms (was
  365+143 ms for READY, then the presences freeze).
- The demo's store listener now continues past `Lagged` as the session's
  does; stopping there had hidden the presence storm at 3x.

## Servers and DMs features (2026-12-12)

Settings → Features → Servers and DMs, each read from `CapturePreferences`.
Demos: `KUBECORD_DEMO=places-…` (list at the top of `demo.rs`).

- Show Hidden Channels (`hidden_channels.rs`): Discord sends a user account
  every channel of its servers with names, topics and overwrites; the web
  client just filters them. `State::channel_tree_with_hidden(guild, true)`
  keeps them in their category and position; the sidebar marks rows
  `hidden` (part of the row fingerprint), dimmed (`.kc-hidden-channel`)
  with a lock, no drag/drop, no menu, no mention badge. A click opens a
  panel from the store only (type, category, topic, slowmode, why you can't
  view it, which roles/members its overwrites allow or deny View Channel).
  `open_channel` is never called for one, so nothing is fetched or
  subscribed.
- Pin DMs (`dm_pins.rs`): local, per account (user id), in
  `dm_pins.json` in the data folder, ordered. "Pin DM"/"Unpin DM" in the
  DM row's user menu and the group DM menu; a PINNED section above DIRECT
  MESSAGES (built at once, before the batched rest); pinned rows carry the
  rail's pin (`kc-pin kc-pinned`, `view-pin-symbolic`; click unpins) and
  drag onto each other to reorder (`.kc-dm-row.kc-drop-above/below`). The
  pin list is in the DM list fingerprint. A closed DM keeps its pin.
- Read All (rail, under Home, own `kc-read-all-symbolic` double tick):
  `State::unread_guilds` (unread or mentioned viewable channels, muted
  too), confirm when more than 3, then `mark_guilds_read`. Bulk acks now
  follow the web client (module `567035` + the `BULK_ACK` handler in
  `web.*.js`): per server every viewable text-like then voice channel and
  joined active thread at its newest message, kept when unread or
  mentioned, plus every forum/media channel at a snowflake of now (the web
  always sends those); `/read-states/ack-bulk` with `{read_states:
  [{channel_id, message_id, read_state_type: 0}]}`, at most 100 a request,
  one at a time, 1 s apart (`HttpClient::ack_bulk`). A server's "Mark As
  Read" and "Mark Folder As Read" use the same path; the folder now sends
  one bulk ack for all its servers (was one per server). Not sent: the
  web's per-server GUILD_EVENT (type 1) and onboarding (type 2) read
  states, which it only sends when those are unread; the store does not
  track them.
- Permissions viewer (`permissions_view.rs`): "Permissions" in the member
  menu (in the open channel when the menu is opened in one of that
  server's channels, server-wide from Server Settings), "View Permissions"
  in the channel/category menu (the account's own; "Permissions" there
  already edits overwrites). `kc_state::permissions::explain` gives per
  bit the roles and overwrites with a say and which decided (the last step
  of everyone → roles → member that touched it; allows win within the
  role step); `override_of` notes owner/administrator. There is no role
  context menu to add it to.
- Mutual Group DMs: a profile tab from the store's group DMs whose
  recipients include them; a row opens the group.
- Shared target dir: Cargo's artifact names for workspace crates do not
  depend on the checkout path, so another agent's kc-state can be taken as
  fresh for this worktree (errors about missing kc-state items). Touch the
  crate's sources and build again.

## Chat features: link previews, who reacted, link tracking, View Raw (2026-12-12)

- **Message Link Previews** (`message_links.rs`, `message_link_embeds`):
  `discord.com/channels/<g|@me>/<c>/<m>` links (also ptb./canary./www.,
  discordapp.com; not in code or `<…>`, at most 3, not to itself) get a
  card under the message: 20 px avatar, name in role colour, time, text
  through `text_widget` cut to 4 lines/300 chars, first non-spoiler image,
  "#channel · Server" or "Direct Message with X"; click =
  `jump_to_result`. Store copy first; else the web client's
  `fetchMessage`: `GET /channels/{c}/messages?limit=1&around={m}` (bundle:
  `async fetchMessage(e){…s.Bo.get({url:D.Rsh.MESSAGES(t),query:{limit:1,
  around:n}…` → `HttpClient::messages_around(c, 1, m)`), answer checked
  for the id (around answers with a neighbour when it is gone). Cached per
  (account, message) for the session, failures too (card hidden); never
  fetched for a channel not in the store or without VIEW_CHANNEL and
  READ_MESSAGE_HISTORY. Clicking a message link in text still opens the
  browser (only the card jumps).
- **Who Reacted** (`who_reacted.rs`): a custom tooltip on each reaction
  chip (query-tooltip, like `guild_hover`): `:name:`, up to 3 faces and
  names, "and N more". Request = the web client's hover tooltip
  (`MessageReactionsStore.getReactions(c, m, emoji, 3, type)` →
  `GET …/reactions/{emoji}?limit=3&type=0|1`; `HttpClient::reactors` now
  takes limit and burst). Cached per (account, message, emoji, burst) with
  the count it was asked at; asked again only when the chip's count
  differs. `type=1` when the reaction is super reactions only:
  `Reaction.count_details` (burst/normal) is now kept from REST/READY and
  updated by the reaction reducer from the event's `burst`/`type`.
  `who_reacted_inline`: three 16 px overlapping faces in the chip; asked
  for through a queue (one request per 333 ms tick, only for chips inside
  their ScrolledWindow's visible part; ticks stop when nothing queued is
  on screen, chat scrolling restarts them).
- **Remove Link Tracking** (`link_tracking.rs`, `strip_tracking`): pure
  `strip_tracking(text)` applied in `send_current` after slash handling,
  so sends and edits. Global list (utm_*, fbclid, gclid, dclid, msclkid,
  mc_cid/eid, igshid/igsh, _hsenc/_hsmi, yclid, spm, …) plus `si`
  (YouTube/Spotify/SoundCloud), `feature=share|shared` (YouTube),
  ref_src/ref_url (X/Twitter), `s`/`t` on X status links. Untouched links
  are never rewritten; code spans and masked-link text are skipped; links
  end like Discord's rule (not on `.,:;"')]`).
- **View Raw** (`view_raw.rs`): message (toolbar "More" menu; messages have
  no right-click menu of their own), channel (sidebar menu), server
  (server-name menu and the rail's right-click), user (user menu and
  profile "…"). Serializes the store's struct (`#[serde(skip)]` fields
  absent), `scrub`s token/email/phone/password-like keys, monospace
  selectable TextView; messages have a Content/JSON switcher; Copy copies
  the page shown.
- **Voice messages** had no download: the player card now has a Download
  button and a right-click Download (`download_attachment`, now
  `pub(crate)`).
- Demos: `chat-extras` (card, faces, voice download), `chat-reactors`
  (tooltip panel in a popover → `<shot>.menu.png`), `view-raw`.
- **Shared target dir gotcha:** cargo hashes path packages relative to the
  workspace root, so every worktree's kc-state/kc-ui share artifacts in
  `target-agents`; a build can say "Finished" with another agent's code.
  `touch` your changed crates' sources right before building/running.

## Account features: removal notices, new-server settings, devices (2026-12-12)

- `account_watch.rs`: a `Watch` per account in the gateway task looks at
  each dispatch *before* `store.apply` (what was removed is only known
  until then) and sends `UiEvent::AccountChange`s. Removals done from this
  app are marked first with `expect_removal(account, id)` (Remove Friend /
  decline / unblock, Leave Server, Delete Server, Leave Group) and stay
  quiet; the mark lasts 2 minutes. Removals done from another client of
  the same account (phone) cannot be told apart and do notify.
- Live: RELATIONSHIP_REMOVE of a type-1 friend (the store's relationship,
  not the event's type), GUILD_DELETE without `unavailable`, and for group
  DMs both CHANNEL_RECIPIENT_REMOVE of yourself and CHANNEL_DELETE of a
  type-3 channel (whichever Discord sends; reported once per group).
- While closed: `$XDG_DATA_HOME/kubecord/account-watch/<user id>.json`
  keeps a snapshot (friends, group DMs, servers with names and icon URLs),
  the Removals list (200 kept) and the device kinds seen. At READY the
  store is compared with it; the snapshot is redone 3 s after any change
  and the removed id taken out at once. Unavailable servers keep their old
  name; an empty READY is not judged. A friend now blocked or pending is
  not "removed you". More than 3 at one login make one summary
  notification. Clicks run `app.open-removals` / `app.open-devices`
  (target: account), registered with the message notification action.
- Joins: a GUILD_CREATE for an id not seen this session (READY guilds,
  unavailable ones included), `joined_at` within 10 minutes, not owned by
  the account. Settings go as one `PATCH /users/@me/guilds/settings
  {"guilds":{id:{<one key>}}}` each, 2 s after the join and 0.8 s apart,
  as toggling them in the web dialog would (`updateGuildNotificationSettings`
  → `saveUserGuildSettings`; `toggleCollapseGuild` sends
  `{hide_muted_channels}`); only settings the server doesn't already have.
  Mobile push is Discord-default on, so only "off" is ever sent.
  `GuildSettings` now has `mute_scheduled_events`, `hide_muted_channels`,
  `mobile_push` (default true). The server menu has Notification Settings
  (`show_server_notifications`), also what "Change for This Server" opens.
- Devices: `GET /auth/sessions` → `user_sessions` (`id_hash`,
  `approx_last_used_time`, `client_info.os/platform/location`);
  `POST /auth/sessions/logout {"session_id_hashes":[…]}` through
  `with_mfa`. Only the route constants (`AUTH_SESSIONS`,
  `AUTH_SESSIONS_LOGOUT`) are in the captured bundle (the Devices page
  chunk is not); the shapes are from docs.discord.food. This login is
  READY's `auth_session_id_hash`. Alerts use READY `sessions` and
  SESSIONS_REPLACE only (never the REST list): kinds are `os/client`,
  `all` and headless `h:` sessions skipped; first time learns silently;
  learned even with alerts off.
- Demos: `account-removals`, `account-closed`, `account-join`,
  `account-server-notifications`, `account-devices`, `account-device-alert`.
- Shared `target-agents`: Cargo hashes path packages by their path
  *relative to the workspace*, so every worktree's `kc-*` units share one
  artifact and one dep-info (listing the other worktree's files). A change
  in your `kc-http`/`kc-state` can go unbuilt (kc-ui then fails on missing
  items) and builds overwrite each other. Building with
  `--config 'profile.dev.package.kc-core.codegen-units=253'` (any unusual
  value) gives all our crates their own hashes; run the binary from
  `target-agents/debug/deps/kubecord-<hash>`, as `debug/kubecord` is
  shared.

## In-window media viewer, video replay, spoiler sizes (2026-12-12)

- `media_overlay.rs`: with `media_in_window` (Features, default on) a
  click on a picture, GIF (real or gifv) or video file in the chat opens
  it over the main window: a `gtk::Overlay` added to the window's root
  overlay (`window.content()`, the one holding the notices; the notices
  are re-added on top so "Link copied" still shows). `app.stack` gets
  `.kc-media-behind` (CSS `filter: blur(3px)`) and `can_focus = false`
  while it is open; the viewer takes the keyboard and hands it back on
  close. Fades with an `adw::TimedAnimation` (none with Animations off).
  Top left avatar/name/"Today at …", top right a pill (Zoom, Open in
  Browser, Pop Out, Save, More = the media menu, Close). Esc, a click
  off the media, Left/Right and arrows (shown while the pointer moves),
  "n / m" counter. A page video (YouTube) still plays in place.
- How a click finds its message's other media: `mark_item` puts an
  `Rc<MediaItem>` on each media frame (GObject data, class
  `kc-media-frame`), `mark_owner` puts the author/time on each message
  body (one call in `chat.rs message_body`). The click walks up to the
  owner and collects the frames under it in order (still-covered
  spoilers left out).
- Zoom/pan is the separate viewer's code, now `image_viewer::zoomable`
  (+ `Viewer::set_layout`): the overlay fits to the window less an inset
  (`fitted_in`, room for the bars) but zooms over the whole window, and
  lays out at the message's width/height (so the small preview shown
  first is already the final size) unless that has another shape than
  the picture (`same_shape`). Double-click / Zoom go fitted ↔ 100 %
  (2× for an image already at its own size). Pop Out opens the separate
  viewer (or moves the playing `gtk::Video` to a window, like the chat's
  Pop Out). With the setting off, everything opens as before.
- Replay was broken for `UriStream` (chat, chat pop-out, overlay): at
  the end GTK only marks the stream ended; the pipeline stays PLAYING at
  EOS, so `play()` set PLAYING again, got EOS again at once, and the
  stream went straight back to ended. `play()` now flush-seeks to 0 first
  when `is_ended()`. The player window (`gtk::MediaFile`/GstPlay)
  replayed fine. Checked with `KUBECORD_VIDEO_REPLAY` (presses the
  controls' own play button): before, 1.93 s → still 1.93 s, ended;
  after, 0.27 s → 0.77 s playing, in the chat, the window and the overlay.
- Spoilered pictures/GIFs were not loaded until revealed and an empty
  `gtk::Picture` with width -1 is as narrow as the "SPOILER" label. The
  picture now holds `gdk::Paintable::new_empty(display w, h)` until the
  media replaces it, so it measures exactly as the media will (same
  `fit`, same clamp, same shrink in a narrow chat). Videos already had a
  fixed width. Media-gallery components now pass their items' `spoiler`.
  `KUBECORD_DEMO=media-reveal`: frames 420x236 200x300 420x236 420x210
  200x300 420x236 both covered and revealed.
- Shared `target-agents`: `debug/kubecord` is whichever agent linked
  last. Run your own `debug/deps/kubecord-<hash>` (same inode as
  `debug/kubecord` right after your build) and never copy the binary
  (600 MB; it filled the disk once).

## Scroll anchoring, smooth scrolling, and tests for what broke (2026-12-13)

- Chat scroll anchoring (`scroll_anchor.rs`, `Keeper` in `ChatView`): the
  message at the top of the view and its offset are kept. After every
  layout, before the paint (frame clock `layout`, connected after the
  window is realized so GTK's own handler runs first), `settle` reads
  where that row was really put and sets the value so it shows where it
  was; GTK lays out again before painting (it loops the layout phase up
  to 4 times). Following the bottom goes through the same `settle`, only
  when `changed` reported a new height. The offset follows every user
  scroll by the value delta; the anchor is re-taken only after a paint
  (`after-paint`), never between a change and its layout. Replaced rows
  hand the anchor on.
- NEVER set the adjustment's value from its `changed` signal (see "the
  reallocation the new value queues is dropped" far above: this was known
  and done again anyway). The viewport emits `changed` at the end of its
  allocation, after placing the list for the old value, and
  `gtk_widget_allocate` clears `alloc_needed` afterwards: the value is
  right, the list is drawn where it was, for a frame or until the next
  scroll. For a while the chat predicted the value in `changed` and
  corrected after layout; a frame was only right when the prediction was
  wrong (the correction then re-placed the list). `settle` also checks
  `placed()` (the viewport's child is at −value) and queues an allocate
  if not, and a test pins GTK's behaviour.
- Measure a row's place on screen with `compute_bounds(&scroll)`, never
  `compute_bounds(&list).y − value`: the second is blind to the list
  being placed for another value, and passed while frames were wrong.
- Tests that see painted frames must use `after-paint`; a tick-callback
  check passed with a late correction. The GTK test in `scroll_anchor`
  fails (862–890 px) with either regression put back. In GTK tests keep
  the keyboard out of the list: a focused row removed scrolls (animated)
  to the next one.
- Smooth scrolling (`smooth_scroll.rs`): one chase per view toward a
  target, `distance × e^(-dt/τ)` per frame by frame time (τ 50 ms), wheel
  steps move the target. A restarted ease-out per step started fast and
  stalled between steps. The anchor calls `shift()` so a glide continues
  through history loading.
- kc-media's live-audio tests waited fixed times and failed under load
  (the Nix build runs them; a deploy failed): they wait until audio comes.

## The scroll audit (2026-12-13)

- `KUBECORD_DEMO=scroll-audit` (`kc-ui/src/scroll_audit.rs`) runs the real
  chat: a DM of every kind of message (text, wrapped, code, quotes, lists,
  replies, reactions, embeds with and without images, one and two
  attachments), older pages from a stand-in `chat::set_history_source`
  and images held back by `images::set_delivery_delay`, both delayed by
  `KUBECORD_AUDIT_PROFILE` (fast/slow/mixed). Wheel glides up to the start;
  every painted frame checks the followed message's place + the glide's
  remaining distance never changes between wheel steps, that the glide
  never stalls (≥1.5 px expected and nothing moved), goes back or stops
  early, and that the list never moves in its column. Places are taken
  from where rows are drawn in the scrolled window (not from the value),
  the content must be `placed()` every frame, and no message in view may
  change height after it was first painted. Exit 0 = PASS.
- `cargo test -p kubecord --test scroll_audit` runs it in headless Weston
  (`--renderer=pixman --refresh-rate`, socket in `$XDG_RUNTIME_DIR`: the
  scratch path is too long for a socket) at 144 and 60 Hz. Skips without
  Weston (the Nix build). On the desktop a hidden window gets no frames, so
  frame-driven checks there are meaningless: use Weston.
- What it found: the history spinner sat above the list in its column
  (moved everything 40 px each load: now an overlay); rows whose measured
  height differs from what GtkListBox gives them (a quote's text settling
  its wrapping: measured 58, laid out 24) defeated the prediction in
  `adjustment::changed`, so the anchor is also put right from real places
  in the frame clock's `layout` signal (after GTK's; GTK lays out again
  before painting). Turn that off and the audit fails (845 px).

## Loading older messages without stalling (2026-12-13)

- A row inserted *before* siblings makes GTK restyle every sibling after it
  and everything inside them (`gtk_css_node_reposition` invalidates the next
  sibling, `_gtk_css_change_for_sibling` carries it down the chain; traced
  with gdb on `gtk_css_node_real_update_style`: ~1000 style updates for one
  message going in above 60). Prepending a page to the one list cost 0.13 ms
  per message already loaded (21-31 ms a page at 160, ~250 ms at 2000).
  Giving the rows their own CSS name did not help: it is not selector
  matching on `row`, it is the restyle itself.
- So older pages are separate `ListBox`es in `history_stack::HistoryStack`,
  which draws its children bottom-up: each page is *appended* (nothing
  after it to restyle) and drawn on top. `messages_list` holds the newest.
  `chat.rows` stays the one ordered index of every row; places are measured
  in `messages_column` (the viewport's child), never in one list.
- Pages are built in slices from a tick callback (`build_older`,
  `slice_budget` 1-4 ms each frame), newest first, each slice its own page.
- `rebuild_row` keeps the row and swaps its child (a new row in its place
  would restyle everything after it too).
- Release build, scroll audit: layout on a load frame 21-31 ms -> 4-8 ms,
  worst gap between frames 42-75 ms -> 15-17 ms. `KC_TIMING=1` with the
  audit prints the frame phases of slow frames.

## Video controls, GIF picker shapes, wheel past the top (2026-12-13)

- `video_controls::Player` replaces `gtk::Video` everywhere (inline, media
  viewer, player window): a `Picture` of the stream with our controls. A
  click on the picture plays/pauses, or replays once ended
  (`click_action`); the bottom bar has play, time, seek and a mute button;
  a vertical volume slider sits at the middle right; both show on hover
  and hide 2 s after the pointer rests while playing. The volume chosen is
  kept for the next video. `player.rs` is something else (looping GIF
  videos): do not confuse the two.
- GIF picker: two columns (`GifGrid`), each tile the column's width and
  as tall as its shape (`gif_tile_height`), going under the shorter column.
  A `Picture` asks for its image's own height whatever its size request,
  so the tile is sized by a box with the picture overlaid on it.
- Smooth scroll: wheel steps past the top are kept only for the chat
  (`remember_past_top`), and a step that turns back starts from the view,
  not the aim. Elsewhere (the DM list) spinning up at the top piled up aim
  that a scroll down had to undo before anything moved.

## The first load's hitch: code highlighting compiled on the main thread (2026-12-13)

- `KUBECORD_DEMO=scroll-audit KUBECORD_AUDIT_COLD=1` (release build) times
  building and measuring one message of each kind, cold then warm. The
  first code block in a language cost 13-37 ms (syntect compiles a
  language's rules when first reached; `warm()` only loaded the set), so
  the first older page holding code dropped 2-5 frames at 144 Hz.
- `code::warm` (a thread at start) now highlights a sample in the common
  languages and both themes; `code::ready` says whether a language has
  been highlighted all through once. `content::code_block` highlights a
  ready language at once, and shows any other plain, colouring it in from
  `gio::spawn_blocking` (colours only: the height does not change). Now
  0.25-0.7 ms. Still cold: a first quote, 3.4 ms.
- `KC_TIMING=1` also prints each history load's parts and every gap over
  10 ms between painted frames in the audit.

## The message log held the window; a record of hitches (2026-12-13)

- The log (369 MB on Kyle's machine) has one `Mutex<Connection>`. `prune`
  at start (and hourly) took 1.4 s on it, holding the lock; the main
  thread's `merge_logged` on every history page waited on it. Clean-up
  passes now open a connection of their own (`with_own_db`; WAL and a busy
  timeout on every connection): a page asked during the clean-up waited
  3.7 ms instead of the whole pass. History pages merge logged deletions
  and edits from a worker (`merge_logged_later`), then add/rebuild those
  rows; a channel opening still merges before building.
- `KUBECORD_DEMO=scroll-audit KUBECORD_AUDIT_LOGGER=1` with XDG_DATA_HOME
  on a copy of a real log times the log's queries and the clean-up.
- `stalls.rs` times every turn of the main loop (it wraps GLib's poll
  function): one over 50 ms goes to the log as `the window was held ms=… by=…`
  with what ran in it, at most 12 a minute, then a line that counts them. A
  thread reports a turn over 250 ms while it still lasts (`the window hangs`,
  `late_ms` says whether the whole computer was busy). Put suspicious work in
  `stalls::step("name", || …)`; never contents or names. `something unnamed`
  means a step is missing. There is no `stalls.log` any more.
- In headless Weston a first paint of ~150 ms appears with cold shader
  caches (llvmpipe compiling pipelines); with the caches kept between runs
  (as a real machine keeps them) it is gone. Don't chase it: point
  MESA_SHADER_CACHE_DIR and XDG_CACHE_HOME at a kept folder when timing.

## Mosaic of several pictures (2026-12-22)

- Two or more pictures/videos in one message (also forwarded ones and bot
  galleries) share a mosaic. `kc-state/src/mosaic.rs` places the tiles from
  the pictures' sizes alone (no GTK, for the Android app too): the cheapest
  sequence of full-width blocks (rows of 1-5, or one large beside a stack of
  2-3), costed on cropping, uneven areas and tiles too small.
  `kc-ui/src/mosaic.rs` is the widget; its height is known before anything
  loads, so the scroll anchoring is not disturbed.
- A video in a mosaic opens in the viewer even with "in window" off: a tile
  has no room for the controls.
- `KUBECORD_DEMO=mosaic KUBECORD_MOSAIC=ww,twv,wsttw` renders mixes. The
  "Allocation width too small" CRITICALs at startup (sidebar's paned) come
  once per layout pass and were there before.

## Motion: springs, speeds and switches (2026-12-22)

- `motion.rs` writes a stylesheet for the Motion settings (speed, springy
  buttons, arrivals) over the app's own; it is replaced only when one of them
  changes. Everything still obeys `gtk-enable-animations`. New stacks:
  `motion::fade_pages`, so they follow the speed.
- Button effects transform the button's child, never the button: shrinking
  the button itself loses clicks near its edge.
- Lists here are rebuilt on every change, so "just arrived" is worked out by
  `motion::Newcomers` (who was in the list last time; still new when redrawn
  within 120 ms). New messages only fade: a transform would fight the scroll
  anchoring.
- `wobble.rs`: a drag's card on a spring. During a drag the window gets no
  pointer motion, only `DropControllerMotion`; outside the window there is
  none and the card just settles. The icon is larger than the card (room to
  lean) and the hotspot moves with it. `KUBECORD_DEMO=wobble` shows it; a real
  drag has to be tried by hand.

## Building for Android (2026-12-22)

- `CARGO_TARGET_DIR=target-agents/android nix develop .#android -c cargo build
  -p kc-core -p kc-state -p kc-http -p kc-gateway -p kc-voice` builds the core
  crates for arm64 (the shell sets the target). kc-media and kc-ui do not
  build there (GStreamer, portals, GTK).
- Not cargo-ndk: it gives bindgen a target without the Android version, which
  the NDK's headers refuse, and overrides ours. CC must be the NDK's plain
  `clang` with `--target` in CFLAGS, not the `…29-clang` wrapper: BoringSSL is
  configured twice and the wrapper makes CMake drop its cache in between.
- After changing any of that, delete `build/btls-sys-*` in the target folder
  (`cargo clean -p btls-sys` leaves half of it, and the copy then fails).
- `kc-http`'s `connection_check` example (no account) prints the fingerprint
  a phone presents and tries the gateway. On a Pixel 7 it equals the PC's
  (2026-12-22). Push it with the NDK's `libc++_shared.so` to
  `/data/local/tmp` and run with `LD_LIBRARY_PATH=.`; the app has to bundle
  that library too.

## The Android app: kc-app, kc-android and android/ (2026-12-22)

- **kc-app** is what every platform shares: the accounts' sessions
  (`session.rs`, moved from kc-ui), the message log, volumes, sign-in steps,
  the captcha page, page sizes and the message text parser (`rich.rs`). No GTK
  in it, ever. kc-ui re-exports the old paths (`crate::session`,
  `crate::rich`, ...), so desktop code reads as before.
  - Media is behind `kc_app::media`: with the `gstreamer` feature (kc-ui turns
    it on) that is kc-media itself; without, `media/none.rs`, where nothing can
    be opened and a call connects silently. A new platform adds its own module
    there; whatever `session.rs` newly uses of kc-media needs a stand-in in
    `none.rs`, or only the Android build breaks.
  - Test it with `cargo test -p kc-app --features kc-app/gstreamer`: one test
    needs a real `is_keyframe`.
  - Interface work from a task is `UiEvent::Run`, a closure over `&dyn Any`;
    in kc-ui make one with `session::ui_task`.
- **kc-android** is the bridge: JSON requests in, JSON and "changed" events
  out. `app.rs` is the phone's `AppState` and copies the desktop's order of
  requests (`open_channel`, `dispatch_send`, acks, typing); when that changes
  in kc-ui for wire fidelity, change it here too. `view.rs` is what screens
  draw, `Data.kt` mirrors it field for field. Its tests run on the PC. It is
  not in the workspace's `default-members`, so the desktop package does not
  build it.
- **android/** is the Compose app. Build:
  `cd android && CARGO_TARGET_DIR=$PWD/../target-agents/android nix develop
  ..#android -c gradle --no-daemon :app:assembleDebug` (runs cargo itself;
  APK in `app/build/outputs/apk/debug`). `:app:compileDebugKotlin -x buildRust`
  checks only the Kotlin; `:app:testDebugUnitTest -x buildRust` runs the
  screens on the PC from made-up answers and leaves pictures of them in
  `app/build/screens` (Compose's own `captureToImage` hangs there).
- Library versions are held back by the shell: Gradle 8.14 takes Android's
  plugin 8.13 at most, and SDK 36 rules out newer androidx releases.
- The token is in SharedPreferences, sealed with an Android Keystore key
  (`TokenStore.kt`), never in kc-core's `accounts.json`. It crosses the bridge
  only in `resume`, `loginToken` and the `signedIn` event: log none of them.
- Pictures go through Rust (`Core.media`), not a Kotlin HTTP library, whose
  connections would not look like Chrome's.
- One account at a time, and no message log yet (`keep_nothing`).
- **Always connected** (`Connection.kt`). Discord pushes only to its own app,
  so `ConnectionService` keeps the process and its gateway. Its type is
  `specialUse`: `dataSync` may run 6 hours a day and not start at boot
  (Android 15). `RestartReceiver` starts it after boot (after the first
  unlock: the Keystore) and after an update; it stops only on logging out.
  - A sleeping phone's timers stand still, so the gateway's heartbeat would
    not go out and Discord would hang up. `kc_gateway::link` is the way
    between the two: `Pulse::Due` sets an alarm a second after the beat
    (so awake, Rust is first), the alarm calls `awake`, `Pulse::Quiet` ends
    the wakelock (20 s at most). Exact alarms that often need the battery
    exemption; without it the connection drops in deep sleep and comes back
    when Android lets it.
  - Networks: `network` with an id. None: no attempts at all. Another: a beat
    at once, 15 s to answer it, else a reconnect. Attempts are never less
    than a second apart. On the desktop nothing calls `link`, and only the
    30 s limits on opening a connection and on HELLO are new there.
  - A RESUME refused with op 9 (d false) starts the backoff over (1-5 s,
    from Discord's documentation: no capture has one); an IDENTIFY refused
    keeps backing off. `GatewayEvent::Dropped` makes the wait show as
    "Reconnecting…".
- **Notifications.** Rust decides (`kc-android/src/notify.rs`, by
  `kc_state::notify::decide`) and never asks about other devices;
  `Notifications.kt` shows. `Place`/`Notice` there and `Event` in `Data.kt`
  mirror each other. Messages missed without a resumable session are told by
  count: `files/newest-message` holds the newest one seen, so old ones are
  never told. What is up is read back from Android after a restart
  (`synced` → `notified`), then cleared by read marks from any device.
  With no screen up the model reads nothing (`inFront`).
- `BackgroundTest` and `ServiceTest` run both on the PC. The `probe` build
  type (`:app:assembleProbe -x buildRust`, id ending in `.probe`) has a
  made-up core and logs how late each beat's alarm came: allow it with
  `adb shell cmd deviceidle whitelist +<id>`, then
  `adb shell am broadcast -n <id>/io.github.kyleraykbs.kubecord.ProbeReceiver
  -a start`, and read `adb logcat -s kubecord-probe`. Use that on Kyle's
  phone, never the real app's data.
- Open: the phone is one more session that is always there, so the account
  shows as online around the clock, as with a desktop left on. Idle after a
  while would be new traffic: Kyle's to decide.
- **Voice, later.** Kyle wants the microphone and the sound output chosen
  separately. The bridge should list inputs and outputs, "Default" first, and
  take one of each. On Android: `AudioManager.getDevices`,
  `setPreferredDevice` on the recorder and the player, and
  `setCommunicationDevice` only when a Bluetooth headset's own microphone is
  chosen, so the phone's microphone with Bluetooth sound never forces the
  headset into call mode. The reverse (headset microphone, phone speaker) is
  up to the phone: Android may send the sound to the headset anyway. No
  Voice settings until they do something.

## Opening a DM without a hitch, one spinner, the rail's bar (2026-12-22)

- A click on a DM held the window 90-160 ms (dev build, 200 DMs, 60 loaded
  messages); now ~20 ms. `KUBECORD_DEMO=dm-open` measures it, and prints
  FAULT when the highlight or the list's order is wrong. What changed:
  - The DM list is updated in place (`update_dm_rows`, `dm_rows`): the
    highlight moves, changed or new rows are built, moved ones are moved.
    It was rebuilt whole at every click and every new message.
  - A channel opens with the rows that fill the window (`first_rows`); up
    to `INITIAL_ROWS` follow a few a frame (`build_older`, which with
    `go_on` false asks Discord for nothing). So a loaded message may have no
    row yet: jumps call `build_down_to` first.
  - The message log is merged off the main thread (`merge_logged_later`).
- Following the bottom gives way to a glide up (`gliding_up`): within 48 px
  of the bottom, rows going in pulled the view back.
- Every spinner is `widgets::loader(size)` (accent arc, fades in late so
  quick loads show none; `kc-loader-over` puts it on a disc). The chat's
  was never shown for an empty chat: it waited for a height.
- The rail's bar is `rail_pill.rs`: slots are rebuilt on each change, so
  heights are kept per server and the new bar springs from the old height.
  `KUBECORD_DEMO=rail-bar` prints them frame by frame.
- `a_value_set_while_the_list_is_laid_out_…` failed once with a demo window
  running beside the tests, and passed on every run alone.

## Live stream changes, a bitrate that remembers, long lists (2026-12-22)

- Tests and demos draw on a hidden Weston display: `cargo test` goes through
  `scripts/headless` (`.cargo/config.toml`), and demos are run as
  `scripts/headless ./target/debug/kubecord`. `KC_ON_DESKTOP=1` shows them.
  It has no GPU: the first paint of new widgets there includes a second of
  shader building; `GSK_RENDERER=cairo` leaves that out of timings.
- `kc-media/src/adapt.rs` picks the bitrate. It remembers where packets were
  lost (the wall), stays under it, and tests past it only after a calm spell
  that doubles with each failure. On a simulated 3 Mbit/s line that spills
  when overrun: about 10 spells of loss an hour, where the one before had 187.
  Not yet seen on a real bad connection; "video bitrate adapted" logs each
  change with what it knows.
- A running stream changes without stopping: `SetStreamAudio`,
  `RetuneStream` (size, framerate, bitrate), `SwitchStream` (the old picture
  stays until the new capture has produced a frame). The encoder and the
  delay are built with the stream. `StreamConnection::frames` is the tap any
  capture feeds. `AppState::live_stream` holds what the running one uses.
- `fps_auto_target`, `auto_bitrate_target`, `stream_keyframe_secs` and
  `leaky_queue` said the same as other settings; they still load and
  `normalize` folds them into those.
- A call reports itself joined from the session loop (`VoiceReady`), not from
  its event task: hung up while connecting, it came back as a ghost.
- Hiding the call bar closes any menu open from it, so `menu_open` looks for
  popovers under it, whoever made them.
- The DM and Friends lists have rows for the first 30 and more as they are
  scrolled (`near_the_end`); Friends updates changed rows in place.
  `KUBECORD_DEMO=long-lists` and `call-menus` check these.
- Kyle saw the window stop painting until resized. Cause unknown:
  `paint_watch.rs` logs "a click has not been painted" and whether the window
  was busy or the desktop gave no frame.
- An incoming call is a popover that is not autohide, with buttons that take
  no focus: as a dialog with Accept focused, a Space typed into a message
  answered it. `KUBECORD_DEMO=call-typing` checks where the keyboard stays.
- The package's build has no display at all, so every `#[gtk::test]` starts with
  `if !gtk::is_initialized() { return; }`. To see what it sees, run the tests with
  `XDG_RUNTIME_DIR`, `DISPLAY` and `WAYLAND_DISPLAY` unset, for several crates at
  once (`-p kc-ui -p kubecord`): `kc-ui` alone is built without the web player.
- `.cargo` is left out of the package's source: `scripts/headless` cannot
  start in the build sandbox (no `/usr/bin/env`). Run `nix build` before
  deploying when the flake, the workspace or `.cargo` changed.

## Android: GIFs, videos, sending files, editing, reactions (2026-12-22)

- A picture's `moving` is a real GIF (Android's `AnimatedImageDrawable`),
  `clip` a video GIF (silent `MediaPlayer` on a `TextureView`, from the disk
  cache), `play` a video or sound for `VideoScreen`. That one streams through
  `Core.mediaPart` (`RemoteFile`), never the player's own connection.
- Anything in `RemotePicture` that turns out to be a GIF moves by itself
  (emoji, stickers), unless the phone is set to remove animations.
- Picked files are copied to `cache/uploads`, sent by path, and removed once
  sent or given up. A retry sends them again.
- Editing shows Discord's own text (`<@id>` for a mention), unlike the desktop.
- `kc_app::links` has the link rules both apps share.
- In ScreensTest: sheets and dialogs are windows of their own, so `picture()`
  does not show them, and changes made off the main thread need a wait on
  something drawn, not on the model.

## Building for Windows (2026-12-22)

- Route: cross-built from Linux. `nix/windows` is a sysroot of MSYS2 CLANG64 packages pinned by hash (`packages.json`, made by `lock.py`), Clang/LLD and Rust from Nix, target `x86_64-pc-windows-gnullvm`. nixpkgs' own mingw cross has no libadwaita. rlottie is built from source; webrtc-audio-processing is missing, so `webrtc-apm` is off and `webrtcdsp` cleans the microphone.
- Always `--no-default-features`: WebKitGTK does not exist there. Captchas and Activities use WebView2 (`kc-ui/src/platform/windows/webview.rs`, `activity_webview2.rs`).
- After changing the compiler wrappers in `nix/windows`, delete `target/x86_64-pc-windows-gnullvm/*/build/btls-sys-*`: its CMake cache is stale and falls back to the host's gcc.
- Platform code: `kc-ui/src/platform/{linux,windows}`, `kc-media/src/windows`, `kc-media/src/elements.rs`, `kc-core/src/{secret,paths}.rs`. `kc-ui/src/windows.rs` is about GTK windows, not the system.
- What is sent to Discord is the same: Kubecord says it is Chrome on Windows on every system.
- The token is encrypted with DPAPI (`dpapi:` in the accounts file).
- `packaging/windows/loaders.cache` lists the picture loaders (GIFs need it). Made with `gdk-pixbuf-query-loaders.exe` under Wine, run from the package's `bin`; paths must stay relative.
- Wine for a look: run it inside `scripts/headless`, unset `GDK_BACKEND`, set the registry's `Software\\Wine\\Drivers` `Graphics` to `wayland`, and give it a real font: Wine's own Tahoma loses letters with straight strokes. Wine says little about toasts, WASAPI, capture, cameras or WebView2.
- GTK is our own build of the sysroot's version, for `nix/windows/gtk/fractional-scale.patch` (GDK rounds the scale down to a whole number otherwise); `bundle.py` puts its DLL in. When `packages.json` moves to another GTK, move `gtk` in `nix/windows/default.nix` with it. Wine takes the scale from `HKCU\\Control Panel\\Desktop` `LogPixels`; its Wayland driver shows the window shrunk by it again, so look on a Weston with `--scale=2`.
- `room-between-frames.patch`: GTK's frame clock never stops on Windows, and its source comes before idle work. When a frame takes longer than the refresh interval while anything moves, `glib::idle_add` never ran: channels did not open, older messages did not load. `KUBECORD_DEMO=gif KUBECORD_AUDIT_BUSY=45` shows it.
- What holds the window: `KUBECORD_DEMO=heavy KUBECORD_VIDEO_DEMO=popout` (big account, a call with a popped-out stream, channels of embeds, DMs, scrolling, a member list that changes) prints the long turns of each part; `KUBECORD_AUDIT_BUSY=25` makes each frame slow. `KUBECORD_DEMO=windows KUBECORD_VIDEO_DEMO=grid` opens and closes the popout 20 times, resizes, maximizes and quits. Look at real pictures of the hidden display as well: a run can print fine numbers with black windows.
- `SwapBuffers` runs on the main thread with swap interval 0; `time-the-swap.patch` logs what it takes (`handing frames of all windows to the screen`), `KUBECORD_SWAP_MS=17` makes it slow. A thread with a second, sharing context left every window black under Wine with Mesa. Don't try that again without real pictures from each make of card.
- Opening a channel (`render_opened`) draws the channel first, the server bar and members after that frame. Rows are built within a budget, since laying them out takes about four times as long again. Old rows are let go of a few a frame (`widgets::drop_later`). The member list keeps the rows that did not change.
- Video decoders start and stop on threads of their own (`live.rs`). The sink's pad is linked without asking what it takes: right after getting ready it may answer "nothing", which once left a stream to the processor.
- `draw-on-the-card.patch`: GTK 4.24 draws with OpenGL on Windows only through Direct Composition, which it has switched off, so everything was drawn by the processor. Ours draws into the window. `platform/windows/drawing.rs` goes back to the processor after two early ends or a wrong test picture (`drawing.txt` in the cache folder), or by the switch in Settings > Advanced. GTK's reasons are in the log as `GTK from="Gsk"`.
- Under Wine a tooltip can stay empty with OpenGL: its Wayland driver, not GTK (its X11 driver on Xvfb shows them all).
- Under Wine copy only `DejaVuSans.ttf` and `DejaVuSans-Bold.ttf` into the prefix, then `wineserver -k`: fonts added while it runs are not seen. With all of the family the letters break; Wine's DirectWrite draws smoothed letters wrongly without GTK too.
- Direct3D 12 decoders have no rank (`leave_out_d3d12`): one took a tester's driver down.
- Media starts in `kc-media/src/windows/startup.rs`: a helper process (`kubecord.exe --media-helper`) reads the plugins and tries the card's encoders and decoder, each with a limit. Never call `gst::init` on Windows, always `kc_media::init()`: it fails at once on the main thread while media is pending. Interface code that plays something goes through `platform::when_media_ready`.
- The log file is filtered on Windows (`logging::cleaned`), since testers send it. `docs/windows-checklist.md` is for a tester who is no developer.
- Frosted glass (`platform/windows/glass.rs`) goes with the transparency setting: Windows 11 22H2 and later has a system backdrop (acrylic), Windows 10 only the undocumented blur; which one is in the log (`window glass on`). The backdrop fills the whole client area, so with it the window has the class `kc-glass`, for which our GTK leaves no margin for a shadow (`nix/windows/gtk/glass-to-the-edge.patch`). `WM_NCACTIVATE` is answered as if the window were active: acrylic turns into a plain colour otherwise. Wine draws none of this. GTK reads the shadow's width before a new style applies, so don't change `box-shadow` together with the size.
- Do not run `cargo fmt --all` here: the tree is not formatted that way and 169 files change.

## A call taken over by another device (2026-12-22)

- Discord allows one call per account. When another device of ours joined one, `handle_voice_state` took that device's voice session for our own and tried to keep the connection. Now each own voice state is compared with this connection's gateway session (`VoiceRuntime::gateway_session`, from READY):
  - theirs with a channel while we are in a call → `taken_over`: the call, stream and watching end here and nothing is sent (a leave or stream delete could end what the other device just started), and the status line says why;
  - theirs with no channel (it left), or while we join or rejoin → ignored.
- Covered by the `another_device…` tests. Not seen against Discord yet.

## Channels of embeds, stuck history, picture memory (2026-12-22)

- From the first real Windows PC (4K). A channel of large embeds froze for seconds: `AdwClamp` passes on "how wide at this height?", which a wrapping label answers by laying its text out at one width after another. `max_width.rs` answers from the width alone. Don't put wrapping text in an `AdwClamp` in the chat. `KUBECORD_DEMO=dm-open KUBECORD_AUDIT_EMBEDS=1` measures it: many frames per opening is good, 1 is the freeze.
- An opened channel builds rows for `ROW_COST.opening()`, newest first, then a few a frame.
- API requests have no timeout. Message pages go through `kc_app::pages::messages` (12 s a try, 4 tries). When it gives up, `UiEvent::HistoryFailed` shows "Messages Did Not Load" with Try Again; before, the spinner stayed for ever and the channel was never asked for again. `KUBECORD_DEMO=history-failed`.
- At the top a scroll up changes no value, so the wheel itself asks for older messages there.
- `ImageCache` keeps 96 MB of decoded pictures (was 1500 pictures of any size).

## Ringing people, and asking before a group call (2026-12-22)

- The rules are the web client's, read from its scripts in the captures (`kc_state::calls`: `start_call`, `ring_action`): Ring / Stop Ringing is in a person's menu only while a call is going on in that DM or group (you need not be in it), and only for friends; nobody else can be rung one by one. `State.calls` keeps who is rung (`ongoing_rings`, as the web client reads it).
- Ringing everyone waits for `CALL_CREATE` (`VoiceRuntime::pending_ring`), as the web client does. It used to go out with the join. Hanging up before that drops it.
- Every way to start a call goes through `AppState::join_call`; in a group it asks (`ask_how_to_call`), with Cancel holding the keyboard. `review_call_question` closes the question when someone else starts the call or another channel or account opens. Answering a call never rings.
- `KUBECORD_DEMO=group-call|group-call-checks|group-ring|group-ring-stop`. Not tried in a real call.
- Known gap: for a DM with someone who is not a friend, the web client asks `GET /channels/{id}/call` first; this does not.

## Strong noise suppression silences clicks (2026-12-22)

- Reported: a friend's mouse clicks heard on every setting, Strong the worst. Measured with made-up clicks and espeak voices: Off -12.9 dB (typical click), Standard -20, RNNoise alone -22.6 but its loudest clicks (-8.2) above Standard's (-11).
- Strong is now `webrtcdsp` at `high`, then `audiornnoise` with `voice-activity-threshold=0.5`: 116 of 117 clicks silenced (four voices), voice level -0.4 dB, 1-5 % of speech frames lost (the quietest voice the most). Either change alone was not enough. With `webrtc-apm` the `webrtcdsp` stage is still needed, as `apm` runs after RNNoise.

## Sound packs and seasonal sounds (2026-12-22)

- `kc_app::sound_packs` decides which of Discord's files plays (season, then chosen pack, then default); `sounds.rs` downloads and plays. The table is the web app's own (module 458640 in `web.*.js`, search `halloween_call_calling`): Retro, Bubble (`bop_`), Ducky, Lofi, ASMR and Discodo replace only the message sound; Halloween has ten sounds; Winter has nine and no message sound. The bundle's sound map also has misspelt `halloween_defean`/`undefean`, which nothing uses.
- Winter's dates are in the bundle (`startTimeMs`/`endTimeMs` beside `2026-11-holiday-ringtone`: 14 December 2026 to 4 January 2027), taken as every year's. Halloween's were not, so all of October. Look again next autumn.
- The chosen pack's and the season's files are fetched at start, a season's a week ahead. Failed downloads are tried again after 1 min, doubling up to a day. Names Discord drops from the bundle stay in `manifest.json`.
- Only this program's settings change (`sound_pack`, `seasonal_sounds`); nothing is sent with the account.
- The settings page cuts subtitles over 110 characters to their first sentence (`condense`).

## A gateway session that dies takes the call's streams along (2026-12-22)

- From a real log: gateway close 4000, then within 60 ms the voice server closes the call, the watched stream and our Go Live with 4014; the resume is refused, READY comes 5 s later. The call came back, both streams did not.
- A Go Live closed with "await the server" keeps its capture for `RELOCATE_WAIT` (`VoiceControl::StreamLost`); `rejoin_after_new_session` carries it. A watched stream is remembered (`dropped_watch`) and asked for again after the call is ready (`rewatch`). A `STREAM_DELETE` for it cancels that.
- Tested with made-up events only, not with a real dying session.

## A message too long for one asks how to go (2026-12-22)

- `send_current` asks (`ask_how_to_send`) before splitting: several messages, or `message.txt` holding the text as typed (names, not mention codes; so mentions in it ping nobody). Slowmode rules out splitting, missing Attach Files or ten files rule out the file. Cancel is the default, so a held Enter sends nothing.
- `KUBECORD_DEMO=long-message` with `KUBECORD_LONG_SEND=ask|file|messages`.
- The phone app does not ask yet.
- Shared pictures no longer quote a redacted message above the answers to it (`without_redacted_reply`).

## Strong noise suppression fades (2026-12-22)

- GStreamer's `audiornnoise` mutes every 10 ms frame it is not sure is
  speech: chopped word ends and pops. `kc_media::denoise` replaces it:
  RNNoise in Rust (`nnnoiseless`), run in the capture after WebRTC's
  suppression at "high", then a gate of our own. It opens after 3 sure
  frames (a click has fewer), 40 ms ahead of the word because the sound is
  held back that long, stays open 120 ms after the last possible speech and
  fades over 200 ms. Bursts of 20 ms or less with quiet on both sides are
  turned down to their surroundings (clicks while the gate is open).
- Measured with four made-up voices (espeak) and made-up clicks: quiet parts
  of words lost 48-68 % before, 3-28 % now; clicks on their own silent but
  for 3 of 104, those at -40 dB or less. Clicks just after a word are still
  heard at times, about as often as before.

## Older messages that stopped loading (2026-12-22)

- `History::top` goes with `reached_top`: the window of 2000 messages drops
  its oldest when newer ones load, and "the top was reached" was then wrong
  for good.
- `kc_http` reads a page message by message (`parse_page`): one it cannot
  read keeps its place with text and author, instead of failing the page.
- `queue_load_older` runs at `HIGH_IDLE`, above painting: on Windows an
  ordinary idle can wait for as long as anything animates.

## Windows moves and snaps the window itself (2026-12-22)

- GTK's windows had no frame styles on Windows and GDK moved them by hand, so nothing snapped, the size before maximizing was lost and a drag waited for every frame. `nix/windows/gtk/native-frame.patch` gives them an ordinary window's styles with a client area as large as the window (`WM_NCCALCSIZE`), and hands moving and sizing to Windows (`gdk_win32_surface_begin_native_drag`: a posted `WM_NCLBUTTONDOWN`). Pen and touch still use GDK's own way.
- While Windows moves a window it reads the messages; GDK must not (`windows_reads_messages`), or movements and the release get lost. GTK's main loop runs in between, paced by `run_during_move`.
- A snapped window is "tiled" to GTK (`IsWindowArranged`): no shadow, no round corners. Its size is never set by us then: that would undo the snap or become the size to restore.
- The maximize button answers `HTMAXBUTTON` for Windows 11's layouts; its mouse messages are turned back into ordinary ones.
- `nix/windows/gtk/native-frame-test.sh` checks this under Wine, without a display driver: under the Wayland driver the compositor sizes windows too, and maximizing comes out wrong there. Wine never snaps; the test replaces `IsWindowArranged`.
- A toast's click goes through a COM activator (`platform/windows/activation.rs`), as Windows gives that call the right to come to the front. `gdk_toplevel_focus` now calls `SetForegroundWindow`; before, `present()` never came in front of another program. A click after Kubecord was closed starts it, but does not open the message.
- libadwaita makes dialogs' header bars, alerts and the dimmed area window handles, one inside another. `dialog_drag.rs` silences them below the window's own title bar, on every system.

## Middle-click scrolling, Paste in the menu, closing a profile (2026-12-22)

- `autoscroll.rs`: attached by `smooth_scroll::attach`, so a new long list
  needs only that. It listens on the window only while scrolling. Its
  controllers are removed on the next idle: removing another controller
  from inside one's handler crashes GTK (it keeps the next in its list).
- The mark is a popover. A popover is at least twice its border radius
  wide, so `border-radius: 9999px` makes one that covers the screen.
- `Label::current_uri` is the link clicked or focused, not the hovered one;
  the "pointer" cursor tells the latter.
- `KUBECORD_AUDIT_MIDDLE=1` runs the scroll audit by middle click.
- GTK turns `clipboard.paste` off as it opens a text view's menu without
  text on the clipboard; the composer turns it back on once the menu maps.
- Real clicks without the desktop: Xvfb, openbox, xcompmgr and xdotool from
  nixpkgs with `GDK_BACKEND=x11`. xclip cannot stand in for a file manager:
  it answers every format asked for with the same bytes.

## Video on the graphics card (2026-12-22)

- `kc_media::decoders` decodes what others share on the card: `d3d11h264dec` on Windows, VA-API on Linux. `Front` has a pipeline of its own; an error, a second without a picture, or a display that refuses the pictures brings the processor's decoder, from the latest keyframe on. Three failures in a run and the card is left alone.
- On Linux each decoder is tried 2 s after the start in a process of its own (`kubecord --try-decoder vah264dec`). It is used only if its pictures can stay on the card (DMABuf in a format the window's OpenGL takes, so the card that draws). Copied through main memory a Radeon is worse than the processor. NVIDIA's `nvh264dec` would need that copy and is not used.
- Measured (6900 XT, debug build, busy PC; share of one core, median delay to GTK): 1080p60 31 % and 3.4 ms on the processor, 8 % and 0.6 ms on the card; 1440p60 43 % and 2.6 ms, 9 % and 1.1 ms; copied 49 % and 98 %.
- GStreamer's card decoders (all of them, `gsth264decoder.c`) hold each picture back until the next frame when the reference frames fill the DPB, which is what a stream made for WebRTC promises. `h264::with_room` declares one more on arrival. Trials fail a decoder that holds anything back.
- `KC_RENDERER=gl scripts/headless` draws with a card; `DRI_PRIME=pci-0000_03_00_0` picks which. `KC_RENDERER=gl KC_DECODERS=vah264dec cargo test -p kc-ui live:: -- --ignored --test-threads=1` compares pictures; `KC_BENCH=file.h264` measures.
- Videos in the chat (`UriStream`) use whatever decoder ranks first and start again on the processor where they were if the card's fails. GIF videos always decode on the processor. Direct3D 12's decoders are ranked out on Windows: they lost the card on a real PC (`0x887a0005`).
- `gtk4paintablesink` offers decoders shared memory (udmabuf), and GTK 4.24's Vulkan renderer keeps one such picture and its fence for each video that ended (not every time); the same with OpenGL textures from `glsinkbin`. Where in GTK is not known. `live::prepare_sink` takes the offer out of the sink's answer, and on Linux live video goes to the sink without `glsinkbin`: GTK converts the colours, no slower. `ended_gifs_leave_nothing`, `ended_videos_leave_nothing` and `an_ended_video_leaves_nothing` (ignored; run with `GSK_RENDERER=vulkan KC_RENDERER=gl`) count what is held.
- `prepare_sink` also labels video as sRGB: GTK otherwise converts from BT.709's brightness curve and draws a grey of 128 as 140 (`colours_are_shown_as_sent`). HDR is left alone.
- A `UriStream` is set playing only once it has loaded (`AsyncDone`). Before, the sink could start with a base time of 0; the first picture looked days late, the decoder skipped the rest and the video ended at once.

## Text size on Windows, picture sizes, Interface Size (2026-12-22)

- GTK on Windows takes the message box font, Segoe UI 9 pt (12 px); everything else here is laid out around 15-16 px. `platform/windows/font.rs` makes it a third larger (16 px), from `SystemParametersInfoForDpi` at 96 DPI, so no monitor's scale gets in. Windows' own Text Size should come with it (not tried).
- `GtkPicture` wishes for as many pixels as its image has; `set_size_request` is only the least. Put pictures of a known size in `fitted::Fitted`. Its height at width -1 is the least at any width: `GtkBox` never goes below that, so the full height there leaves a gap under a shrunk picture.
- A tester's screenshot had one picture about 900 px wide. Not reproduced; no code path for it was found, only that `Fitted` now rules it out for attachments, embeds, links and stickers.
- Interface Size (`interface_size.rs`) replaces `measure` and `size_allocate` in GtkWindow's class and `show` in GtkPopover's. `window.width()` and `default_size()` stay in the system's pixels: use `inner_size` for something inside the window, `picture_scale` for the pixels to fetch.
- `KUBECORD_DEMO=picture-sizes` prints text and picture sizes. `KC_SCALE=2 scripts/headless` for a dense screen. The desktop's own font comes through the portal even with `GSETTINGS_BACKEND=memory`; `GDK_DEBUG=no-portals` stops that.
- Wine draws letters with parts missing, in other fonts than Tahoma too, and did before this: look at sizes there, not at letter shapes. Its message font is 11 px unless `WindowMetrics\\MessageFont` is set.

## YouTube, Vimeo and Twitch in the site's own player (2026-12-23)

- Without yt-dlp (every Windows PC) a click on a YouTube preview only opened the browser. Now `web_video.rs` shows the site's embedded player in a page of ours, after the click; yt-dlp and then the browser come after it, when there is no web view or the site refuses (YouTube's errors 101, 150, 153). Only known players are loaded: `video.url` comes from whatever page was linked.
- The page says it is `https://discord.com/`, as Discord's own is; the site gets that as the referrer. The session is in memory only and shared with nothing.
- Linux (`web_video_webkit.rs`): in the thumbnail's place. A row drawn anew (a reaction) hands the video on (`leave`/`enter` in `rebuild_row`). It stops when its row leaves the window's tree: another channel, or trimmed. WebKit starts nothing with sound unless the view's `WebsitePolicies` say `Allow`; the setting about gestures is not enough. For full screen WebKit fills the screen with whatever window the view is in, so it moves to one of its own first, and back.
- Windows, until 2026-12-28 and now only where the chat cannot show it (`web_video_webview2.rs`): a window. WebView2 is a window over what GTK draws: in the chat it would trail behind scrolling and cover dialogs. **Playing there has not been seen**: it compiles, and under Wine without WebView2 the browser fallback shows. To check on a PC: it starts by itself with sound, full screen and back, Open in Browser, links in the player.
- `KUBECORD_DEMO=web-video` with `KUBECORD_WEB_VIDEOS` and `KUBECORD_WEB_STEPS` (see demo.rs). Give it its own `XDG_RUNTIME_DIR`: a private session bus starts portals that would mount in the real one. Give it a stub browser in `mimeapps.list` too.
- Vimeo 76979871 stayed black in WebKitGTK, 1084537 played; not looked into.

## Leave sounds, text heights, what is listed (2026-12-23)

- `State::voice_snapshot` changes whenever Discord tells anew who is in a
  voice channel (READY_SUPPLEMENTAL, GUILD_CREATE, GUILD_DELETE, CALL_CREATE):
  the sounds take a difference across it as nobody coming or going. Voice
  states are replaced there, never added to.
- STREAM_UPDATE is partial (merged into the stream kept); `Stream::opened`
  tells a stream made again from the one before with the same key.
- `GtkTextView` measures as the height last worked out, whatever the width
  asked about, and a resize it queues inside its own allocation is lost.
  `rich_text::RichText` works the whole text out when allocated and asks for
  another layout in the same frame. `KUBECORD_DEMO=row-heights` checks every
  part of every kind of message for blank space.
- Channel type 20 (a server's "space") is not a channel in Discord's list; it
  and unknown types are left out (`ChannelType::is_listed`). The sidebar uses
  `State::channel_list` (Browse Channels picks, the server guide's pages,
  hidden muted ones); `channel_tree` has everything viewable, for `#` and `in:`.

## Dots left under text by a scroll (2026-12-23)

- GTK (4.24, Vulkan and OpenGL; not cairo) takes a text's part of the window to be its unhinted outline, then draws it at the nearest whole pixel: up to half a pixel lower, so the faint row under round letters can be outside and is never drawn over. Which font sizes do it is chance (baseline 21.76 for JetBrains Mono 16 pt: yes; 12 pt: no). A list's part ends with its lowest text, so it showed under the last message. `GSK_DEBUG=full-redraw` hides it. The scroll position is not the cause: the viewport places its content on whole pixels.
- `text_edges.rs` replaces `snapshot` in GtkLabel's class and adds a clear strip above and below the letters. They must not overlap the letters (an opacity over overlapping nodes costs an offscreen).
- To see it, the text has to rest a few frames between one-pixel steps while something else is drawn (a glide's end on a fast monitor); otherwise the buffers' older damage covers it. `KUBECORD_DEMO=smears` does that: `weston --debug --renderer=gl` and `weston-screenshooter` at "demo: rest" and "demo: redrawn", in JetBrains Mono 16, must give the same picture.
- `dbus-run-session` starts portals and the keyring helper on its bus, on the desktop's display. A `--config-file` without service folders does not.

## Where Windows' memory went (2026-12-23)

- The tester's PC: 640 MB after the start, 1.2 GB after 50 channels with two streams, pictures never over 86. Not a leak: 150 channel openings and streams playing for minutes stay flat.
- Half of it was ours, at every start, on Linux too: `code::warm` compiled 26 languages' rules (syntect with `fancy-regex`, about 5 MB each, kept for ever: 140 MB), and the spell checker kept 370,000 words as strings in two hash tables (over 100 MB with Windows' heap, now 6: `spelling::Words`). A language is compiled by the first block in it, beside the main loop; don't warm them again.
- Before and after with `KUBECORD_DEMO=memory` at 4K: Wine 574 -> 328 MB at the start, 697 -> 444 after the channels; Linux's own memory 241 -> 99 and 376 -> 186.
- The log's `memory` line says what it is made of: `heap_*` is ours, GLib's and GTK's; `private_mb` less that is mostly drivers, `files_mb` programs and libraries; `videos` how many play. `KUBECORD_MEMORY_EVERY=<seconds>` logs it that often. Under Wine `own_mb` is 0.
- To find who holds memory: `heaptrack` on the Linux debug build (names are there without debug info), flame graph by `peak`, grouped by the first `kc_` function.
- Not done, not measurable here: every decoder and capture makes its own Direct3D 11 device, which NVIDIA's driver may charge much for. Sharing one makes streams wait for each other's lock.

## The border behind a transparent window (2026-12-23)

- niri and Tethum paint their border as a solid backdrop behind windows that decorate themselves, so a transparent Kubecord came out in the border's colour until `kde_transparency_workaround` was switched on by hand. `border_fix` (`BorderFix::wanted`, the same rule as Grid's) now does that by itself there while the window is transparent; the old switch, when on, is read as "on".
- Kept as a new setting: a value of the wrong type makes the whole settings file unreadable, so the old one's type must not change.
- niri offers the protocol only with `prefer-no-csd` in its config; without it the log says "no border fix", and only a window rule (`draw-border-with-background false`) helps.
- Seen in a niri of its own inside the headless weston (`niri -c <config> -- kubecord`, own `XDG_RUNTIME_DIR` holding a link to weston's socket, `niri msg action screenshot-screen`).

## Every Windows check in one command (2026-12-23)

- `nix develop .#windows -c scripts/windows-tests build`, then `KC_WINE=.../bin/wine nix develop -c scripts/windows-tests [name]...`: about five minutes. Needs `target/windows` (bundle.py with `--installer`). Runs the unit tests of eight crates as Windows programs, GTK's window frame at 100 and 150 %, real mouse drags of the main window and a stream's window, install/reinstall/start/uninstall, memory after 150 channels, and the demos `heavy` (slow driver, slow frames), `scroll-audit` and `windows`. Only failures keep their folder.
- `heavy` now fails when an opened channel is not painted within 900 ms of the click, also after minimizing.
- A freeze fails with what held the window, from the program's own log.
- First catch: a video that arrived before GStreamer was ready (the first start after an install) was never shown; `VideoStarted` now waits with `when_media_ready`.
- `Moment` ignored the tests' clock outside Linux, so three kc-gateway tests could never pass on Windows; the waits themselves were right.
- Not covered: the tester's graphics driver, WebView2, frosted glass, snapping, notifications.

## GIFs that ended the program (2026-12-23)

- gst-libav's `avdec_*` abort the whole process (`g_error`, "video meta uses 432x240 instead of 426x240") when a buffer of the pool they decode straight into has the stored size rather than the shown one: a race, for videos whose sides are no multiple of 16. `direct-rendering=false` never gets there. `kc_media::decode_safely` sets it on every decoder a playbin or uridecodebin makes; decoders made by name set it themselves. Any new pipeline that decodes video needs one of the two; `gtk::MediaFile` can have neither, so don't use it.
- GTK 4.22 (Mycelion's; the dev shell has 4.24) makes no texture of an odd size in 4:2:0, and the sink of gst-plugins-rs 0.14 then draws a null one: a blank GIF and thousands of criticals. `whole_blocks` in live.rs asks for another format then.
- Reproduce with the libraries of the installed copy, not the dev shell's: `KC_RUSH=1 KC_CLIP=<426x240 mp4> cargo test -p kc-ui a_clip_over_and_over -- --ignored`, with `LD_LIBRARY_PATH` and `GST_PLUGIN_SYSTEM_PATH_1_0` from the installed one. It died within 50 s in 3 of 3 runs before, 0 of 6 after.

## What ends or holds the program is in the log (2026-12-23)

- `library_messages.rs` (Linux): what C libraries print to `stderr`, and
  GLib's messages, go to `kubecord.log` as `library: …` too, at once, so the
  last words before an abort (`g_error`) are kept. The same message 3 times a
  minute, 200 lines a minute. A Rust panic is logged as well.
- `stuck.rs` (Linux): once a turn of the main loop lasts 100 ms, the watchdog
  has the main thread write down its return addresses (a real-time signal);
  the log says `the window is held here place="…"`. `scripts/stuck <log>
  <.kubecord-wrapped of that build>` names the functions. A first run without
  a shader cache shows radv compiling pipelines: about 200 ms, once.
- An Activity's window logs its page's steps, its web process ending, and
  after 8 s whether the view draws anything (`drawn`), for the empty windows
  seen on 2026-12-23 that could not be reproduced (either graphics card, the
  installed libraries, Tethum, with Kyle's settings). `KUBECORD_DEMO=activity`
  opens one offline: `KUBECORD_ACTIVITY_APP=<id> KUBECORD_ACTIVITY_PICTURE=<png>`.
- Sounds start on their own thread (`kc_media::sound::play` returns at once):
  opening the output waits for the sound server. A voice state redraws the
  call on show only if it is one of that call's (`voice_states_changed`);
  before, anyone joining any voice channel of any server rebuilt it.

## YouTube under our own controls, and the mini player (2026-12-26)

- At the 420 px of a chat preview YouTube's own controls (title, "More videos", share, logo) cover most of the picture, paused above all. On Linux its player is now loaded with `controls=0` and driven through its player API (`postMessage`, `ask` in the page of `web_video.rs`). `site_stream.rs` makes a `GtkMediaStream` of it, so `video_controls::Player` works on it as on any video (`Player::over`).
- An advert, a consent question or an error must get the clicks. There is no word from the API for them, but the video's time stands still meanwhile: `SiteStream::is_ours` is false until the time has moved, and when it stops moving for 2.5 s while playing; then the controls step aside (`set_hands_off`). Not seen with a real advert: none came up in testing.
- The still stays until the time moves, and returns at the end (YouTube shows suggestions there). After a seek YouTube shows its title for about 3 s; nothing turns that off.
- `loadModule("captions")` / `unloadModule` turn captions on and off, `setPlaybackRate` works. Quality cannot be asked for: YouTube picks it from the size.
- `mini_player.rs`: a playing video moves to a corner of the window when its row goes (`mini_player` setting). Go to Message brings it back. Never give what is moved about a `gtk::Picture` as an overlay's main child: it asks for the picture's own size.
- The page's content policy forbids `eval`: give `KUBECORD_WEB_STEPS` scripts as `run:@<file>`. `KUBECORD_VIDEO_STATS=1` prints size, frames and drops each second. Measured: 854x480 at 30 fps in the chat, no drops, 1280x720 and up in full screen.
- yt-dlp is now often refused by YouTube ("Sign in to confirm you're not a bot"), so it can only be what comes after the site's player.
- An ordinary video on its still: the still shows until the first picture is there (`UriStream::snapshot`).
- A video that never starts (black, `prepared: false`; YouTube: buffered, at 0.0) in a hidden test session: no sound output. Without WirePlumber the sink never gets a device and the pipeline waits for it, in the site's player as well. Wait for `pactl info` before starting the program; under load a second is not enough. `KUBECORD_DEMO=web-video` with a `file://` link, `inline:0` and `state` shows where a video is.
- Vimeo is no longer known (2026-12-26): its player stayed black or asked for a browser check in WebKitGTK, and nobody here uses it.

## Calls and streams, from a day's log (2026-12-26)

From one run's log of 2026-12-25/26 (it filled its 20 MB in a day, 124,812 of its lines being one per NACK).

- `encryption failed, no ratchet`: everybody else had left. The server then starts a new group (op 24, epoch 1), which has no key until somebody joins; davey's `is_ready` stays true, `can_encrypt` does not. Frames are now held (`Outgoing::Held`), one line at each end, and a keyframe is asked for when a key is there again. DAVE version 0 (a downgrade, op 21) is not followed on the sending side: it would turn end-to-end encryption off in the middle of a call without a word. To support it, show it in the call first. Before a call's first group exists we do too, as we always have.
- `Encrypted frame is too small`: about a second of Opus frames under 11 bytes, unencrypted, all at once after a join. Silence; dropped as before, without a warning each.
- `encoded stream frame gap`: a still screen gives one frame a second, so only gaps over 1.5 s are logged. `video RTP pacing backlog` of 200 to 400 ms: a keyframe of 150 to 280 KB each 1024 frames, the most the VA encoder goes without one.
- The Go Live was asked for 0.4 to 0.6 packets again per frame for four hours, nearly always a frame's first or second, repaired at once; the camera beside it 1,335 times in 158,678 frames. The cause is NOT known. The bitrate controller took it for a bad line and held the stream at 20 fps. `adapt.rs` now blames the line when cutting does not lower the loss, also at the floor.
- A voice server's close code during the handshake is passed on (4006 was retried five times with the same dead session). 30 s without a word from it counts as closed. A packet the system refuses to send no longer ends the call. Microphone sound queued while connecting is dropped, not sent late in one burst.
- A microphone or output that fails (device pulled, sound server restarted) is tried again for as long as the call lasts. `autoaudiosrc` without a sound server plays a silent `audiotestsrc` and reports nothing. Test: `scripts/with-own-sound cargo test -p kc-media sound_server -- --ignored --nocapture`; it has a PulseAudio of its own.
- `kc-voice/src/server_tests.rs` is a voice server for tests, on `ws://` (`cfg!(test)`).
- `kubecord.log` keeps its newest: at 10 MB it becomes `kubecord.log.0` and a new one begins.
- `cargo test -p kc-app` alone builds without the `gstreamer` feature, and `local_preview_starts_on_a_keyframe...` then always fails; test it together with `-p kc-ui`.

## The core read through (2026-12-26)

- `MessageBuffer::opened`: a channel no page of history was loaded into keeps
  30 messages. A session of 33 hours had 17,000 in 284 channels, nearly all
  never opened, and its heap grew with them (about 18 KB a message overnight,
  pictures left out).
- A second READY (no resume) empties the channels not opened yet. Opened ones
  still miss what was sent in between: kc-ui never fetches again what is in
  `Session::fetched`; kc-android's `after_ready` clears it.
- Your own message is applied twice, from the gateway and as the answer to
  sending it, in either order. The second changes nothing. Deleted ids are
  remembered (`State::gone`, the last 512): a page asked for before a delete
  still has the message.
- wreq gives every connection a TCP keepalive (15 s) and `TCP_USER_TIMEOUT`
  (30 s), so a request on a dead network fails by itself, without a timeout
  of ours. Its `read_timeout` also counts the time the reader takes between
  two reads, and `timeout` the whole body: neither suits a video read as fast
  as it plays (`cdn::answered` instead).
- Files are saved with `kc_core::paths::replace_file` (a new file, then a
  rename): `std::fs::write` empties the old file first, and on a full disk
  that is what stays.
- kc-gateway's tests can run a gateway on this machine: a `Session` with an id
  and a `ws://` resume URL connects there.

## What held the window, and what it kept (2026-12-26)

- `the window was held` now says `cpu_ms` and `page_ins` (of the main thread):
  a long turn with little `cpu_ms` waited for the disk or for swap, one with
  much worked. `after` is the last input before it. Time in no named step is
  `unnamed`, and the watchdog writes the place down again at 200, 400, 800 ms.
- A button in a popover whose handler holds that popover keeps both for ever.
  `leaks.rs` empties each closed popover and dialog that is out of the window.
  One that is shown again with its contents needs `leaks::keep`; a
  `MenuButton`'s menu goes through `leaks::menu_when_opened`. Handlers on a
  widget must not hold that widget either (use `gesture.widget()`).
  `KUBECORD_DEMO=leaks` counts what is left (`KUBECORD_LEAKS="20 Settings"`
  for one part, more often). The heap grows in it from Mesa's software
  shaders: use `GSK_RENDERER=cairo` to read its KB. `AdwInlineViewSwitcher`
  leaks a few widgets itself. AdwDialog says `closed` while it still has its
  parent (it fades out after): watch `parent`.
- GtkIconTheme reads every theme's folders again (150 to 260 ms) if one of
  them changed, at the first lookup five seconds after the last.
  `icon_available` keeps its answers until the theme says it changed.
- A server's channel list is changed in place, row by row
  (`KUBECORD_DEMO=channel-list` compares it with one made anew).
- A `Message` in the store is 1.6 to 3.6 KB; 17,000 are about 45 MB.
- Under 920 px the lists step aside (`narrow.rs`), under 640 the members lie
  over the chat; `KUBECORD_DEMO=narrow` checks it. The dev shell has no icon
  theme with every icon, so its buttons show as text and are wider: add one to
  XDG_DATA_DIRS for a screenshot.

## Threads, forums and last seen (2026-12-26)

- What is sent is in `kc-http/src/threads.rs` (from the web client of
  2026-12-02), what is done in `kc-app/src/threads.rs`, who may do it and
  which threads are listed in `kc-state/src/threads.rs`; the desktop and the
  phone share all three. Discord changes nothing in a closed thread: locking
  one opens it, locks it and closes it again, as the web client does.
- A thread started from a message has that message's id, and a post's first
  message has the post's. `State::first_message` is `None` for one not asked
  about yet and `Some(None)` for one that was deleted.
- A post list asks for first messages ten at a time, once each, for the rows
  it draws; closed posts come when the end of the open ones is near, 25 at a
  time. A thread closed while it is listed moves below the others.
- THREAD_LIST_SYNC names every open thread of its channels: those it leaves
  out were closed meanwhile.
- Discord has no "last seen". `kc-state/src/last_seen.rs` notes when somebody
  goes offline or writes (that shows invisible people too); friends and people
  in DMs who are online are noted every two minutes, so a crash loses little.
  `kc-app/src/last_seen.rs` keeps it in `<data>/last-seen/<account>.json`.
  Each device has its own.
- `KUBECORD_DEMO=threads-forum` (`-post`, `-locked`, `-new-post`, `-list`,
  `-new`, `-chip`, `-seen`, `-friends`) shows the screens without an account;
  `threads-check` uses them against a pretend Discord and ends with 1 if
  something does not happen.

## A tester's Windows: videos that would not play, a server list that jumped (2026-12-28)

- "Error while writing to download file" with the reason "No error": `downloadbuffer` (uridecodebin's `download=true`) writes to its file right after reading from the same place without a seek between, which Microsoft's C library refuses. Wine's does not, so no test here shows it. Windows streams uploaded videos without that file; `KUBECORD_DEMO=video-inline` takes a web address in `KUBECORD_DEMO_VIDEO` now (files alone never went this way).
- The server list went to the top when a folder opened: servers in closed folders counted as tiles still to make, so the list came back in batches, short at first; and the focus of the removed button went to the first one. `KUBECORD_DEMO=rail-folder` checks it.

## The same tester: search suggestions, the member list, previews made of components (2026-12-28)

- Clicking a search suggestion did nothing, for two reasons. A `GtkSearchEntry` claims every press that passes through it, those on a popover of its own too: the popover now hangs on the box around it. And on Windows a press on a popover that does not take a grab moves the focus away from the box first, whose focus-leave closed the list before the click reached it. A list that closes on focus-leave must stay while the pointer is on it. Checked with real clicks (`SendInput`) under Wine: `KUBECORD_DEMO=search-complete` prints what the box says.
- The member list asks for the rows around those that show (`kc_state::member_list::ranges`): the top hundred always, the hundred looked at, the next one near its end. There is no capture of a scrolled list in Chrome yet: compare when there is one. `INVALIDATE` keeps the rows as last known, or the list would shrink under the reader. Demo and test: `members-scroll`.
- A link's preview can be an embed of type `components` (fixsteamcommunity.com): the components of a message, drawn without what needs an app (`Embed::parts`). Demo: `embed-parts`.
- Freezes at the first start: his log has plugin reading (`the media plugins are read`, 9-10 s, after every update only) at that time and nothing held for a second. It now runs below normal priority. Not proven to be the cause.

## Searching the settings (2026-12-28)

- `settings_search.rs`: a box over the page list (Ctrl+F, or just typing on the list). What it finds is read off the pages' own widgets: titled rows, labels with a mnemonic widget (`field_label`), buttons outside groups. A new row is found by itself; a row with a child of its own needs `set_title` (not shown). Everyday words are in `SYNONYMS`, only for settings that exist (there are no keybinds to find).
- **Building a settings page must send and start nothing**: the first use of the box builds all of them unseen, one per idle turn. The account picture is therefore fetched when it is mapped, the cameras are asked for when Video is selected, and the sensitivity meter rests while unmapped. Checked with `strace`: a search connects to nothing but PulseAudio (the device list).
- Rows are read again at the start of each search, so hidden ones (Border Fix on Windows, an account's own) are left out as they are then.
- An option of a feature that is off cannot be opened without switching it on: the feature's row is shown instead.
- Demos: `find-setting`, `find-setting-pick` (`KUBECORD_FIND`, `KUBECORD_FIND_FROM`), `find-setting-time`; `find-setting-check` is also a test (`every_setting_is_found`): every row of every page, every synonym, one pick per place, and the keys.

## Loading rings, new messages, and what a tester found on Windows (2026-12-28)

- `images.rs::loader_over` puts a ring over a picture until it is in, only
  after a moment. Not over the full-size viewer: the preview shows there.
- `new_messages.rs`: the red "NEW" line (on the date's line when both fall
  together) and the bar with "Mark As Read". Where they start is noted before
  the channel is acked, and forgotten with an own message.
- A stream in a window of its own has the stream's menu (`anchor_popover`:
  a popover must belong to the window that was clicked).
- `links::same_link` compares without the query string, so text after a link
  passed for part of it: "link, blank line, words" lost its words. Text with
  a space in it is no link.
- Discord sends no still with a linked upload (`video` embed with only a
  video), but the media host makes one: `format=webp` on
  `media.discordapp.net`.
- `crashes.rs` (Windows) writes faults and aborts into the log, as library
  and offset. `llvm-symbolizer --obj=kubecord.exe 0x140000000+offset` with
  the very build names the function: keep the released `kubecord.exe`.
  GLib's messages go there too. `std::process::abort` cannot be caught; a
  panic is told of before it. Demos: `crash`, `abort`, `library-error`.
  Stack overflow and a damaged heap are told of from a vectored handler,
  with stack kept for it (`says-overflow`; Wine cannot deliver a real one).
  The main thread has 8 MB of stack (`build.rs`), not Windows' 1 MB; the
  demos' screens use about 0.4. An abort of Windows' own kind (fail fast)
  leaves no line: only the exit code names it, 0xC0000409.
  A log without "Kubecord closes" at its end was cut short. Windows' own
  reports are switched off on some computers: finding none says nothing.
- For a new title Windows draws its title bar over GTK's by itself
  (`title-without-a-bar.patch`). GTK passes on even the same title again.
- GTK looks what is under a resting pointer after a layout, but outside
  Wayland only with the next event; `feel_for_pointer` asks for the
  `FLUSH_EVENTS` phase. Demo `rail-hover`, with xdotool or under Wine.
- Square window buttons on Windows; `KUBECORD_SQUARE_BUTTONS=1` elsewhere.
- The NEW line never stands on the oldest loaded message: it went from there
  as older ones loaded, 33 px under the reader (`scroll_audit`, slow).

## YouTube in the chat on Windows (2026-12-28)

- `web_video_chat.rs` has everything about a website's video in the chat (controls, corner, pop out, full screen) for both systems. What differs is its `View`: `web_video_webkit.rs` is WebKitGTK's widget, `web_video_picture.rs` a picture of a WebView2 that is in no window.
- `platform/windows/web_capture.rs`: `ICoreWebView2CompositionController` draws into a `ContainerVisual` in no window; `GraphicsCaptureItem::CreateFromVisual` and a free-threaded frame pool take its pictures. The flutter-webview-windows plugin does the same, down to the message-only parent window, which is why it was taken to work. Two threads of its own per video: one with COM, a dispatcher queue, the compositor, the view and a message loop, one that copies. GTK's thread only sends orders and never waits for either.
- `web_picture.rs` is the seam, on every system in the tests: a `Source` of pictures, `copy` between threads, the `WebPicture` widget. The newest picture is held on the graphics card and brought into memory only after GTK drew the one before (or every 500 ms), so a chat scrolled away or a minimized window costs little. Asked for at 2560x1440 at most, since GTK uploads on the window's thread.
- Through memory on purpose: GTK draws with OpenGL, perhaps on the other of two cards. Sharing textures is only worth it if a log shows a large `copy_ms`.
- Chromium is told not to look at whether its window is covered and not to give the video a layer of the screen's own (`ARGUMENTS`). Views with other arguments need another folder than `videos`, or they do not start: `videos-in-chat`.
- `CreateDispatcherQueueController` is looked up, not linked: a Windows without it would not start Kubecord.
- Falls back to the window, for the rest of the run, when a step fails, WebView2 takes over 12 s or its first picture over 5 s; once, when a running video gives no picture for 5 s. After two early ends of the program while showing one, windows for a week (`chat-video.txt` in the cache folder, as `drawing.txt`).
- The log: `the web view for the chat is there`, `takes the web view's pictures card=`, `the first picture of the video in the chat` (after_ms, size, copy_ms), after 10 s `pictures of the video in the chat` (fps, shown_fps, copy_ms, longest_copy_ms, one_colour_only); or `cannot be shown in the chat` with step, code (HRESULT) and error.
- `KUBECORD_WEB_PICTURES=made-up` plays coloured bars as the video, `none` gives no pictures, `try` goes the usual way without WebView2, all with `KUBECORD_DEMO=web-video`. For Wine: its Windows Graphics Capture says it is not supported. There give Wine a stub browser first (`HKCU\\Software\\Wine\\WineBrowser` `Browsers`), or the fallback opens the desktop's own. `unshare -rn` keeps a demo off the network: demos read Discord's app page otherwise.
- **Not seen on a real PC**: anything of WebView2, the compositor and the capture. Open questions: whether frames come from a visual in no window on every Windows, colours with HDR on, Chromium slowing down, clicks on adverts and Twitch's controls, how smooth 60 fps is in full screen.

## What a frame of a scroll costs (2026-12-28)

- `KUBECORD_DEMO=scroll-audit KUBECORD_AUDIT_TIMES=1` (or `=big`, an account with 100 servers) times the frames of a scroll and checks nothing (`scroll_audit/times.rs`): run it with `KC_HZ=120 KC_RENDERER=gl scripts/headless` and a release build, `KUBECORD_AUDIT_PAGES=25` for a long history. `GSK_RENDERER=gl GSK_DEBUG=full-redraw` is the nearest to Windows, where every frame draws the whole window. Compare builds in turns: other work on the computer moves the numbers more than most changes do.
- GTK 4.24 goes through every part of everything it was handed, shown or not, in every frame (`gsk_render_node_replace_copy_paste`, called by `gsk_gpu_frame_render` whether or not anything uses it). The cost grew with every page loaded: 838 messages, median frame 1.5-3.1 ms, now 0.5-0.6. So `long_list.rs` hands over only the rows near what shows: `HistoryStack`, the newest messages' `ListBox` (`shorten`), and the rail, channel and member lists (`long_box`). A new long list should use one of these.
- A `DrawingArea` is a cairo picture that GTK draws again and uploads as a new texture in every frame that touches it, even when it is empty (the rail's bars, one a server, and the composer's hamburger). Drawing them with GTK's own nodes instead showed no gain on Linux that stood out from the noise, so it was left out; on Windows, which draws the whole window each frame, it is worth another try.
- A frame that takes in older messages is still the longest: about 2 ms to build a slice of rows, and 4-5 ms to style and lay them out, which `slice_budget` does not count.
- The Windows log's `painting` runs from the end of the layout to the end of the frame, so it includes `SwapBuffers` and any wait for the card. Linux draws the same scene in 1-2 ms with OpenGL and whole frames: 15 ms there is mostly not this program's work, but which part waits is not known.

## Menus that grow, and the frames older messages come in with (2026-12-28)

- A popover's content must not grow while it opens: GTK's
  `gtk_popover_native_layout` closes it when a size arrives that is less than
  the content now needs. The microphone's ▾ in the call bar listed the
  devices a moment after opening and vanished at times (Tethum, 2026-12-28).
  Its devices are looked up when the bar comes up (`DEVICES`). A list that
  loads late goes in a scrolled window with a maximum height (soundboard).
- Older messages: what rows cost beyond their building is measured
  (`RowCost`), and a frame's share is a third of it. The fixed guess (a fifth
  for building, four times that for layout) was all of a 120 Hz frame.

## The pointer, the call page and activities (2026-12-28)

- Each time the pointer went from one widget to another, GTK took `:hover` off
  every ancestor and put it back, and restyled nearly the whole window: 16 ms
  a step with many servers. `nix/gtk/hover-stays.patch` leaves what the
  pointer is still in alone (126 layouts over 2 ms became 10 in the same
  mouse run). Our CSS had no part in it: the same with none loaded. On Linux
  only `kubecord` links the patched GTK (first in its rpath; libadwaita and
  WebKit then use the one loaded), on Windows it is in the shipped DLL.
  `KC_TIMING` prints layouts of 2 ms and more.
- `call_page.rs`: there is one call page. Its own window is that page moved,
  so it stays with its call as other channels open; another voice channel, or
  leaving the call, takes it back. Hidden behind a call, a chat is not read:
  no acks, it notifies, and `calls_over_chat` counts. Demo `call-page` checks
  all steps and prints FAULT. Never destroy a window from within its own
  `fullscreened` notify: it crashes.
- The log names what an activity asks and what it gets (never contents), and
  what stays unanswered for 8 s: for the black screens.
- A DM's card has a green phone while you are in a call with that person.

## Cards (2026-12-28)

- `card_list` (lists) and `.kc-dm-row` (DMs): a ground of their own, all
  equally high (`name_alone` takes the height of a name over a caption). The
  count sits at the row's end; `.kc-dm-close-room` opens under the pointer
  and moves it over for the ×. Demo `card-hover` shows both hover states.
- The × asks first unless you are friends (`ask_to_close_dm`, demo `close-dm`).
- Something with nothing to show yet gets `list_loader`, not "Loading…".

## Jump to the latest (2026-12-28)

- The round button glides there (`smooth_scroll::glide_to_end`): at most five
  views, gently at first, and on to wherever the end is by then. While it
  does, the button stays away and no newer pages are asked for. The button
  drops out (`kc-away`) and is hidden after. Demo `jump-down` checks it.
- `flake.nix`: the dependencies' source names only `vendor/http2`. With all of
  `src` each change to Kubecord rebuilt them (2.5 minutes a deploy).
- The controls over a call covered the names and the members button of the
  tiles under them: `CallBar::make_way` lifts the bottom row of a tile that
  something is over. Demos `KUBECORD_VIDEO_DEMO=hidden-bar|grid-bar`.
- Windows draws its own title bar buttons as the pointer comes to or leaves
  its frame, the maximize button included (`title-and-pointer.patch`).
- `rail_card.rs`: the card beside a hovered rail icon, a popover that takes no
  input, at once (GTK's tooltips wait 500 ms). The web client of our captures
  has no counts in it; ours come from the server and its member list, so the
  online count only once the server was opened. Demos `rail-card`,
  `rail-card-few` (the card's own picture is `<name>.card.png`).
- "About Me" has 190 letters, or 300 for accounts in the web client's
  experiment `2026-08-user-bio-max-length` (`State::about_limit`, from
  READY's `apex_experiments`: rows of [murmur3 of the name, variant, …]).
- `kc-tray`: the buttons beside the account and of the voice panel; demo
  `tray` shows their states.
- Audio files play in their card (`voice_message.rs::audio_player`, on the
  voice messages' `Player`); demo `audio-files` (`KUBECORD_DEMO_AUDIO`).
  `KUBECORD_TEST_SILENT=1` plays into nothing. A recording over Discord's 20
  minutes (or the upload limit) goes on in another part, all sent in order at
  Send; `KUBECORD_DEMO_VOICE_PART=3` splits after about 3 s.

## Holding a jump, clicks by an edge, louder than 100 % (2026-12-28)

- A message jumped to is centred after layout and before painting (`settle_scroll_after_layout`), as the anchor is. In an idle it was a frame late: each older page going in above showed the message pushed away. Demo `jump-load` measures every frame.
- Rows added after opening have `ROW_COST.opening()` a frame until about three views are filled; the smaller budget is for a scroll under way.
- A widget that grows when hovered and shrinks when pressed must not be what takes the pointer: it leaves the pointer in mid-click. Rail buttons have a square face (`steady_face`), and no rounded corners of their own: GTK counts a release only within the button's rounded outline.
- `gtk::MediaStream` keeps its volume within 1. More is `UriStream::set_boost`; websites' players stay at 100 %.
- An audio file's seek bar seeks once it rests (60 ms). Every pixel of a drag or a shaky click was a flushing seek: the sound began anew each time.
- The mixer keeps a person's volume when they leave a call.
- A right-click on the call goes to the tile there by its place, also under the controls.

## Ringing and conversations' calls (2026-12-28)

- A DM's or group's call with no camera, stream or activity shows only pictures (`call_faces`, `Role::Face`); anything to watch brings the tiles back. Rung people are `Participant { ringing }`: gray, `kc-rung-pulse` round them. The "Ringing …" pill is gone.
- Alone with nobody rung: "Ring …" (`ring_button`). A DM rings with `recipients: null`, as the web client's call does; a group opens `ring_picker.rs`: everyone (`null`), or one request a person as the user menu sends it (friends only).
- `calling_all`: until Discord's first CALL_UPDATE everyone counts as rung only if everyone was.
- A call over a chat has a share of the height, half until dragged (`call_share_*`, `place_call`): one for faces, one for something to watch.
- Square Icons: a stylesheet over the others (`theme::SQUARE_ICONS`). New round things around a picture belong in its list.
- Windows drags: once no mouse button is down for 300 ms the drag is cancelled (`release_was_lost`); `pen_touch_input` tells whether it was a mouse. In Wine a drop outside every window still hangs, at any scale: untested on real Windows.

## Answering at once (2026-12-28)

- The web client asks for a channel's first page when the mouse goes *down* on its row (`CHANNEL_PRELOAD`), so we do (`load_on_press`). A pressed row looks open (`:active`), and rows have no transitions: each was a dozen whole frames on Windows.
- Another server: name, pill and a spinner in the first frame (`show_server_opening`), then 4 channels a frame while they show, each fading in (`kc-arrive-row`), and 8 beyond that, or 3 ms of them (`queue_guild_rows`, `guild_rows_left`), the messages behind a spinner of their own. Demo `servers`: 400 channels, first frame after 16 ms, all after 0.85 s, 17 ms between frames (release).
- The rail shows no card while it scrolls (`rest_while_scrolling`): each icon passing under the pointer opened a window.
- A `gtk::Paned` position changed by a window without room is not a choice: check `max_position` before saving. The channel list was kept at its least width that way; saved widths of 220 go back to the default.
- Demos and `KUBECORD_TEST_SILENT` open no links (`widgets::open_uri`): test clicks had opened tabs in the developer's browser. In Wine also put a fake `xdg-open` first in PATH.
- Video controls: `hold_controls(true)` shows them even if the pointer is not known to be there. On Windows a menu's window takes the pointer before `visible` is told, and the controls took the menu with them. The buttons over a website's video hold them too: hiding each other they flickered, with the pointer hidden.
- Windows: `paint-while-resizing.patch` paints each new size within WM_WINDOWPOSCHANGED. `no-title-bar-at-all.patch` keeps DefWindowProc from painting the old title bar for the remaining messages. `tooltip-at-once.patch`: tooltips were placed at the last one's size first.
- The Windows log has `the window was resized` (frames a second, layout and paint), `steps of painting` (where a paint waits) and the channel in `a channel opens`.
- A redrawn message keeps its open toolbar menu where it is (demo `menu-holds`).

## Tracks nobody hears, the inbox, media menus (2026-12-28)

- `MediaStream` time comes from the pipeline, which answers with its furthest
  sink. The `fakesink` for a recording's other sound tracks (OBS makes three)
  must have `sync=true`, or the bar is at the end while the picture runs on
  (`the_time_shown_is_that_of_the_picture`).
- The inbox opens empty with a spinner and has one size whatever is in it
  (`SIZE`, an overlay): a popover that grows is moved, which Windows shows.
  Its cards come a few each frame (`fill`).
- Media with a right-click menu keeps its `MediaLinks` on the widget; the
  message's body answers for it in the space beside, and its ⋮ menu lists the
  same items.

## No frame over 16 ms

- The rule: nothing is built in bulk. What a click asks for shows in the next frame, with a spinner, and is filled a few pieces a frame.
- Demo `frames` opens everything twice and prints the turns of the main loop over 16 ms with what took them (`stalls::collected`). Measure on an idle PC, and with the cache kept: with an empty one the first paint of the call, the inbox and Settings is radv compiling shaders (90-150 ms, once).
- The rail keeps every piece (`rail::Piece`, `rail_piece`, `Placing`) and makes again only those whose hash changed. `State::guilds_unread` looks at every channel once for all servers.
- `emoji_list.rs`: widgets only for the emoji lines in view. Its pictures do not draw with cairo under Xvfb, in older versions neither: use `scripts/headless` with `KC_RENDERER=gl` and `KUBECORD_POPOVER_SHOT`.
- `LIST_FIRST` and `LIST_MORE` are 5: `near_the_end` asks again each frame until there is enough.
- The inbox makes a card and then its messages one by one (`Made`), and lets go of them gently when it closes.
- A message's embeds after the first come one a frame (`widgets::fill_later`); older rows wait while there are any (`filling_later`).
- Rows of a cleared member list are let go of a few a frame (`drop_later`); changed friends are made again five a frame.
- No file is written on the main thread by a click: `saving::write_later`. A server click wrote the server sort record first.
- Release build, quiet PC, shaders cached: 3 turns over 16 ms in the whole of `frames`, 17 ms the longest ("nothing" is the demo making its account). With a build running beside it the same version had about 60: check `/proc/loadavg` first.
- The call bar is an `AdwWrapBox` of two groups; `connect_get_child_position` gives it its natural width or, where that does not fit, its least, which is two rows.
- A click on the red NEW line does what Mark As Read does (`read_what_is_new`).
- `scripts/windows-tests` makes the list of media plugins with the program's own `--media-helper scan` first. A test that lets GStreamer scan by itself reads every plugin in its own process, and one of them holds the window's thread for good under Wine.
- The chat button on a voice channel's row closes the chat when it is open (`side_chat_open`; demo `sidebar-chat`).
- A setting that changes every channel row remakes them in place, a few a frame (their `looks` are made wrong): emptied and filled again, the list lost its scroll position. While a list fills, `queue_guild_rows` calls `render_guild_channels` itself: `render_channels` puts the scroll back.
- `shader_warmup.rs` draws a sample of every kind of thing GTK draws, for each clip, straight and aside, as the window opens: 1.9 s from an empty cache (radv), 0.34 s and unseen otherwise. The bar shows once two frames were slow. Which shaders are still compiled later: `GSK_DEBUG=shaders` prints `Create Vulkan pipeline (name, clip/colours/variation/blend/format)`; format 44 is the window, 37 what is drawn aside. From an empty cache the first inbox went from 152 to 17 ms, Settings from 124 to no slow frame.
- A list that gets its rows as it is scrolled keeps room for the others (`widgets::leave_room`): where it ended early a fast flick ran into the end, and GTK drops the momentum when the list then grows. And nothing may set the scroll position back while it moves: `render_channels` did on every status change (up to 1000 px). `KUBECORD_DEMO=fling` flicks both lists as a touchpad does.
- Selecting message text is all ours (`chat_select.rs`): a label takes a drag for itself as soon as it covers a letter, so the list's gesture claims it first. A label whose CSS sets no Pango attribute merges `set_attributes` into its own markup for good (`_gtk_pango_attr_list_merge(NULL, markup_attrs)`): `.kc-message-text` sets `font-feature-settings` for that reason alone.
- While an `AdwDialog` is open the window's controllers see no presses, only the dialog's do: `dialog_drag.rs` watches both. A click beside a dialog closes it.

## One share of a frame, and what a message row costs (2026-12-29)

- `frame_share.rs`: everything that loads a few pieces a frame (channels, members, inbox cards, friends to pick, rows let go of) takes `turn(limit)` and asks `is_over()`; together they get 35 % of a frame, as long as this screen's frames are (8.3 ms at 120 Hz). Message rows have their own budget and `spend()` what they took, so the others get less. A new loader must use it too, not a clock of its own.
- Chunks, with room: lists are still made and asked for in chunks. `leave_room` keeps blank room below for up to 400 rows, as far as the hardest flick goes, so that a flick never runs into an end that then moves. The member list counts the rows that wait to be made as room too; without that the list shrank for a moment. The room is a row of its own: one gap of the box less.
- What a row costs (demo `row-cost`, release, desktop): one line 0.23 ms, with name and picture 0.5, reply 0.8, card 1.0, code 1.2. Hover watchers and menus are 0.006 ms each: making them on demand gains nothing.
- Three lines of text took 1.5 ms, 1.3 of it GTK asking how narrow the label can be: it lays the text out at width 0, a line break wherever one can be. `wrap_cheaply` gives long text a least width of 10 letters: 0.54 ms. Short text keeps its own width, cards are made to fit it.
- `scripts/speed-test` runs `frames` at 60 and 120 Hz and reports. It depends on the computer: never let a build or a test suite depend on it. One slow frame in one run means nothing; compare versions side by side over several rounds.
- A text with an emoji picture: the `TextBuffer` is put together before the view gets it, and the picture added last. Each insert into a buffer on a view lays the text out again: 1.54 → 0.37 ms.
- A message's first card is made with it, always, though it costs 1 ms. Tried a frame later for rows above the view: a fast scroll is there by then, and what is read jumps (the history audits catch it).
- After a click, the servers, the members and the voice panel are drawn a frame apart each. The red line of a channel that is left goes 300 ms later (`leave_unread`), when nobody waits for it.
- The inbox makes cards only as far as it is scrolled (`end_is_near`), and hides its spinner while it waits: a spinner out of sight still has every frame drawn.

## Our patches to GTK, and why styles were most of a frame (2026-12-29)

`nix/gtk/*.patch` are for Linux (Nix package) and Windows, `nix/windows/gtk/*.patch` for Windows alone. Packages that use the system's GTK (AUR, deb, AppImage, Flatpak) run without them, only slower.

- `share-styles.patch`: GTK is meant to compute a style once for all widgets in like places. It hardly did: the cache was thrown away with every new style; a fading row had all in it computed again each frame; a change of focus (a page closing with the message box in it) had all of the window computed, the 100 servers too, twice. Styles computed over the `frames` demo: 49,450 → 17,300. A widget costs 0.1 ms of style work when it is not shared, so this is what a new row or page costs.
- What keeps styles from being shared: a rule that depends on a sibling (`a + b`, `a ~ b`, `:nth-child`) for the widget or any parent, a style provider of the widget's own (cards with a colour), an animation that changes a colour or a size. Fading and moving (`opacity`, `transform`, `filter`) are free. So: no sibling rules in `style.rs`, animate only those three.
- How it was checked: a build that computes each shared style again and compares, 46,000 of them, none different, and no missing change flag; the window's picture is the same to the pixel. Do that again when the patch moves to a newer GTK: a wrongly shared style shows as a wrong colour somewhere, sometimes.
- `popover-outline.patch`: a popover with an arrow drew its outline in software each time anything in it changed (2.5 ms a frame while the inbox fills or a spinner turns, four times that at 200 %).
- `save-shaders-aside.patch`: ten seconds after the last new shader GTK wrote its cache and waited for the disk on the main thread, 27 ms without a frame, later more. It looked like a hitch of whatever was open then (the inbox).
- To find such things: time turns by the wall clock as well as the CPU's. "N ms of it waiting" in the log means that something slept; only a sampler on the wall clock shows what.

## Rings and reactions (2026-12-29)

- GTK 4.22 (what Kyle's system builds Kubecord with; the flake has 4.24) draws
  a see-through `box-shadow` ring round a full circle with its pieces lying
  over each other: four lines across it. Blur does not help. `border-radius:
  49%` does, on both. To see such things, draw them with that version's
  `gtk4-rendernode-tool render`.
- A change of reactions alone is `StoreEvent::ReactionsUpdated`: the chips stay
  and change their number (`reactions_updated`; `KUBECORD_DEMO=reaction-stays`
  checks it). Rebuilding the row made the clicked one flicker.
- `KUBECORD_VIDEO_DEMO=focus-two`: a stream enlarged in a call of two.

## The member list: cards, counts, folding (2026-12-29)

- Cards as in the DMs, all equally high (`leave_room` counts on it). The counts
  above it are `member_counts.rs`.
- Sections fold (`member_sections.rs`, per server, on this device only: Discord
  has no such thing). With one folded the rows come from
  `MemberList::unfolded`, which knows every heading's place from the counts, and
  `unfolded_ranges` asks for what shows, past what is folded. With none folded
  nothing is asked for differently. Demo `member-sections`.
- Online counts of servers not opened: stock Discord shows none. As Vencord's
  MemberCount does, the server is loaded ahead (`load_ahead`: the messages of
  the channel it opens at, the server's and the member list's subscription, all
  as opening it sends them) once the pointer has rested on it for a second.
  Stock does this only for a channel the mouse is pressed on: Kyle decided
  for it (2026-12-29). Demo `rail-card-wait`.

## Building runs no tests (2026-12-29)

The package has `doCheck = false`: it must build on any computer, however
slow, and one test that counts on time would stop it (Kyle). The tests are
`nix flake check` (`checks.tests`), and run before every push. A test must not
fail on a slow computer either: one that needs something to happen within a
time tries again, or measures how long it really took.

## Selecting text in the chat (2026-12-29)

- `GtkLabel` and `GtkTextView` claim the button when it is *pressed*, which
  ends a gesture above them that has not claimed it: a drag beginning on text
  stayed in that one message, one beginning beside it did not. `chat_select`
  claims presses on `.kc-message-text` itself, and counts double and triple
  clicks (`Unit`).
- A plain click is given back by denying the sequence when the button is let
  go: GTK then emulates the press for what is below. Text views (emoji
  messages) work with that; labels do not follow a link then, so
  `follow_link` does. Test links and spoilers in both kinds
  (`KUBECORD_DEMO=select-across KUBECORD_NO_SELECT=1`, with a real mouse).
- The highlight takes the theme's accent from a hidden label
  (`.kc-selected-color`): the style manager only knows the system's.

## Icons and emoji (2026-12-29)

- `bundled_icons.rs`: Adwaita's icons for every name we use, put in `hicolor`
  so that a theme's own win. A new `…-symbolic` name needs its file in
  `assets/icons` and a line there, or buttons show their name as text where
  the theme lacks it. Sending is `paper-plane-symbolic` or our `kc-send`.
- An emoji in text stands on the baseline; `.kc-inline-emoji` lets it reach
  below, so its line is as high as any other (18 px at the usual size).

## Finding favourite GIFs (2026-12-29)

- `gif_search.rs`: words of the link, your own (right-click a favourite),
  what was searched for when it was starred or sent, and its caption; any
  order, in part, with slips. Kept in `gif_words.json`. Comparing letters is
  the slow part: each word met is compared once a search (1,000 favourites:
  about 1 ms).
- `gif_captions.rs` reads captions with Tesseract, a program of its own
  (`KUBECORD_TESSERACT`, named by the package; beside the program on
  Windows). `ocrs`, all in Rust, read next to nothing right. White writing is
  picked out first: over a busy picture Tesseract makes nothing of it.
- One at a time at the lowest priority, about 0.7 s each, once. While the
  favourites are open those not scrolled to are loaded too, one by one, as
  scrolling would: the user asked for every one to be read.
- No `videorate` on files from outside: it aborts the program over a frame
  that lasts no time (every still WebP). `stills.rs` picks frames by their
  times itself. Its ignored test reads a whole folder (`KC_STILLS_DIR`): try
  it on copies of a real cache, still pictures too, on the packaged GStreamer.
- Its bar has Pause (`gif_captions_paused` in the settings, so it stays so).
  Paused, nothing further down is loaded either, and the bar stays to go on.
- `KUBECORD_DEMO=gif-words` with `KUBECORD_GIF_DIR` and `KUBECORD_GIF_FIND`
  checks it all, and tells how long the window was held up meanwhile.

## Server menu, mutes, privacy, clearing the inbox (2026-12-29)

- `flyout.rs`: menus beside a menu's item. They do not take the pointer (no
  autohide): the menu they come from has it. Opening one before that menu is
  on screen crashes Weston, so demos wait first.
- A menu too long for the room below and above the pointer starts further up
  (`anchor_popover`); compositors only flip it, off the screen.
- `mutes.rs`: every mute with how long. Nothing is sent when one ends, so
  `watch_mutes` redraws then.
- Privacy settings are written back whole: `privacy.rs` in `kc-state` keeps
  every field it does not know. Its lists hold the servers where a thing is
  *not* allowed.
- The inbox leaves out muted servers, except mentions. Clearing the mentions
  is remembered per account in `inbox.json`, here only: Discord can only
  delete them one by one.
- Report Server is missing: Discord builds that form from its own server.
- Demos `server-menu` (`KUBECORD_MENU_HOLD` stops it for a picture) and
  `inbox-clear`.

## Tests on a slow computer, fast captions, the spinner's place (2026-12-29)

- No test goes by the clock alone. In `kc-ui` wait with `steady` (`wait`,
  `until`, `at_rest`; `run`, `run_until` in unit tests): turns of the main loop,
  each with an answer from the display, instead of time. In `kc-media` use
  `crate::until`, and `crate::patience` for a limit a person would feel. What
  must happen is waited for; only never is a fault. Never count frames a second
  or compare how long two things took: look at the frames' own times (`Apart`).
- To try them slowly: `systemd-run --user --scope -p CPUQuota=5% <test binary>`.
- `gif_captions`: fast mode (`gif_captions_fast`, off by default) reads as many
  at once as there are cores. Tesseract runs as `SCHED_IDLE`. Each GIF is
  `take`n from when its file is asked for until it is read, so that none is
  read twice. Settings › Chat › GIF Search has the same switches and clears the
  captions (your own words and searches stay).
- `history_spinner` is at the top over messages (below the "new" bar), in the
  middle only of an empty chat (`sync_history_spinner`).

## Search over DMs and friends (2026-12-29)

- `find.rs` has the matching and the box, `find_demo.rs` the check (demo `name-search`). They only sift what is loaded; nothing is asked of Discord.
- The DM box lives in `DmList::search` for good and is put back when the list is built again whole (with the focus and the cursor), so typing survives any event. Opening a private chat empties both boxes (`end_searches`).
- After the Windows library list changes, CMake caches in the Windows target folder name the old tools: delete `x86_64-pc-windows-gnullvm/release/build/*/out/build` where there is a `CMakeCache.txt`.

## Text viewer, and what is new (2026-12-29)

- `text_viewer.rs` (dialog, demo `text-viewer`) and `text_pieces.rs` (which files, decoding, colouring, Markdown by `pulldown-cmark`): a worker sends styled pieces over a bounded channel, the window puts in 3 ms of them a frame. Lines over 2,000 bytes are broken for GTK's sake; Copy gives the file whole. Pictures in Markdown are links: loading them would tell their host who reads it.
- The blue bar is for what arrived out of sight only (`note_arrival`: `GtkWindow:suspended`), or was unread when the channel was opened. In view, focused or not, scrolled up or not, nothing is announced. Marking read has not changed (focused and at the bottom).

## A tester's log: slower and larger with every channel (2026-12-29)

- One session on Windows went from 400 MB to 1.5 GB and from 8 to 51 ms a frame. Kubecord is to stay under 800 MB in all, and to use less again when left alone.
- `Session::visit` / `unload_channels`: loaded are the open channel and the five left last, each for ten minutes at most; `AppState::free_unused` looks every half minute and, over 650 MB resident, keeps only the open one, trims the pictures and gives memory back (`malloc_trim`, `HeapOptimizeResources`). Not in the call, not while loading; unsent messages stay. "Unload Distant Messages" is only about one channel's window.
- Of a channel unloaded only the place is kept (`ChatView::places`, message and offset, never written down). Back in it, 30 messages around that one are asked for, as for a jump. Demo `left-places` checks itself.
- A GIF that is a video takes about 10 MB and several threads loaded, playing or not, and every row of the open channel had one. `player.rs` loads those within half a view of the screen, one a frame, 16 at most, and lets go past one and a half. Demo `wander` with `KUBECORD_WANDER=<an MP4>` (645 MB before, 428 after); `GSK_DEBUG=full-redraw` for whole frames.
- Pictures and `.gif` files of messages go too, three views away, and load again (from the disk) at one and a half: `AppState::load_near`. A video played stays until its channel is left, so as not to lose its place.
- `hold_scroll_through_resize` undid a scroll made in its 30 frames.
- A video ended with "Internal data stream error" from `souphttpsrc` and no other message: it had used up its three tries at once. Now twelve, spread over about a minute. The log's "graphics card's decoder failed" was wrong about the cause.

## Windows: whole frames, drags, popups (2026-12-29)

- `only-what-changed.patch`: `draw-on-the-card.patch` had every frame draw the whole window (a 4K one). Frames are now drawn into a picture of our own and copied to the window. `KUBECORD_WHOLE_FRAMES=1` for the old way. The log's "drawing a frame, on average" tells how much of the window that is. `clip` is gone once the frame is recorded: count before.
- `drag-where-the-pointer-is.patch`: a tester with screens at 150, 100 and 300 % saw drops marked far above the pointer. The pointer is asked for (`GetCursorPos`). Wine never tells the source which window the drag is over, so GTK did not know its own drags there; now it does. `scripts/windows/drag.c … inside` with the demo `rail-drag`; not reproduced with one screen.
- `say-when-a-popup-jumps.patch`: popups were seen elsewhere for a frame. Not reproduced; nothing but us places them now, and the log tells of a jump. `KUBECORD_POPUP_TRACE=1`.
- `RichText` asked for its height again and again when its parent measured it for one width and gave it another ("layout continuously requested"); now once.

## Avatars at full size, last seen (2026-12-29)

- A click on the avatar in a profile opens it in the media viewer (`Profile::view_avatar`, `cdn::full_size`); the profile is back when that closes, without asking anew. Demo `profile-avatar`.
- "Last seen 57 years ago": Discord sends `processed_at_timestamp: 0`. Times before Discord began count as now, and saved ones are dropped.

## Videos fetched into a file, tall windows, clicks nobody read (2026-12-29)

- `video_cache.rs`: a video sent in a chat is fetched from front to back into a temporary file, and GStreamer reads that from `media_proxy`. A read far off (a fragmented MP4 has its sound tens of MB behind the picture) gets a request of its own. A tester's 95 Mbit/s film, 25 s and 298 MB, was a slide show at 7 MB/s (83 pictures in 40 s) and took 5 s to begin on Linux at any speed. `UriStream::wait_for_more` holds a video whose next picture is not there until 3 s of it have come. Measure with `KC_VIDEO_URL=… KC_VIDEO_SECS=48 cargo test -p kc-ui a_video_from_an_address -- --ignored --nocapture`.
- `souphttpsrc` gives up after 15 s without data, with "Internal data stream error".
- `fill_view`: messages that leave a part of the window empty do not change the scroll adjustment, so nothing asked for more until the page a second later. Demo `fill-view`.
- `read-clicks-again.patch`: `native-frame.patch` reads no messages while Windows moves the window. A tester's window took no clicks any more and got Windows' own title bar, as one that hangs does. Not reproduced; `GetGUIThreadInfo` now says whether a move is still on, and the log tells ("A move of the window had ended without a word"). `DisableProcessWindowsGhosting`: Windows never puts that bar over us.
- A text file's name is a link as before; the magnifier beside it opens the viewer.
- The Windows demos `slow-frames` and `slow-driver` run `kubecord.exe`, which `scripts/windows-tests build` does not build.

## A menu that jumped by itself, and what is kept (2026-12-29)

- A popup shares its parent's frame clock. A layout it asks for reaches the parent too, which on Windows had no size noted for that and took GTK's own: with a menu open, a maximized window was laid out at its restored size and at its real one in every frame. The menu follows what it points at, so it jumped with nobody touching anything. `maximized-keeps-its-size.patch` ends it, `popup-moves-once.patch` moves a popup once a frame, before the painting. Demo `text-menu` with `KUBECORD_POPUP_TRACE=1` shows each placement; "its window ... is" must never be the restored size.
- `KUBECORD_WANDER=everything` (demo `wander`) opens 120 channels with custom emoji, stickers, pictures, GIFs, videos and cards, all different, and counts what is still there. It needs `KUBECORD_STAND_IN=<png>` and `KUBECORD_WANDER_FILM=<mp4>`. Frames took 1.1 to 1.4 ms in Wine through 81 channels, twice.
- A single run of `wander` proves nothing about slowing down: one went from 1.0 to 3.4 ms, the next stayed at 1.2. Run it twice, with nothing else running. GTK's sheets of letters doubled in a run that did not slow.
- A picture nothing shows is let go after three minutes (`Kept::drop_unused`), besides the limit of 96 MB. One held by a widget stays, or it would be loaded a second time beside itself.
- Tests are not heard: `scripts/headless` and `scripts/windows-tests` hide the sound server (`KC_SOUND=1` for `headless` undoes it). A hidden display does not hide sound.
- A video that is closed stops being fetched at once, not after the piece it waits for (`a_closed_video_is_over`).

## Videos end with what showed them (2026-12-29)

- Demo and test `video-ends`: five clicks on a video make one player; its channel left, or the viewer closed (while it plays, right after the click, while it loads), there is none 2.5 s later.
- On Windows a video without a working sound card waited for its sound for ever. `heard_on` asks `wasapi2sink` to go on without one, as calls do.
- Wine at 150 % makes a maximized window 5760 wide on a screen of 3840, a plain one too, and restores ours to a wrong size; at 100 % both are right. Do not chase window sizes there.
- The Windows tests need the computer to themselves: beside a deploy, `frame-*` and `slow-frames` failed and passed alone after.

## Texts laid out twenty times over (2026-12-29)

- A forum froze Windows for up to 1.3 s: a horizontal `GtkBox` asks every child whose size is not fixed how narrow it can be at the box's height, and a wrapping label answers by trying width after width. It does not ask where one child is not fixed, it alone expands, and the others have one size (`gtk_box_layout_allocate`). `widgets::dear_text` finds such places; `KC_DEAR_TEXT=1` with any demo prints them, the demo and test `forums` fails on one.
- What has to be beside such a text goes into `Fitted::still`. `valign` on what holds it costs one measuring more: `in_the_middle`.
- A channel's rows get more of each frame until they fill the view (300 ms at most): `ChatView::filling`. They are seen as they come: hiding them behind a spinner until then was no faster, and Kyle would rather see them. The log says "a view of messages was filled".
- Settings pages are made in the frame after the click, their sections one a frame. The search makes them whole.
- Rows of the channel list changed at once are made a few a frame, also in a list that is whole.
- Open: in a server of 970 channels one row put in costs 13 to 22 ms of layout, one taken out 1 ms (demo `channel-list-large`). Maximizing with DMs and friends: 250 ms of layout and 270 of paint on a friend's computer, 30 here.
- Stopping a player can be refused (`set_state(Null)` gives an error, about one in 800 closed while loading on a busy computer), and the pipeline then stays as it was with nobody left to stop it. `media_stream::stop` tries again until it has stopped. The log says "a closed video did not stop". It may have been the sound of closed videos heard on the desktop; that is not proven.
- Tried without effect: having GTK only check, not restyle, the rows after one put in (`gtk_css_node_reposition`). The cost in a large channel list is elsewhere.
- A player with a `gtk4paintablesink` is never stopped, paused or started from the main thread while it loads: a thread of GStreamer's starts the sink, holding its lock, and waits for the main thread. Leaving a channel just then froze the window for good (4 of 10 runs of `video-ends` side by side). `media_stream::stop` for videos and GIFs; `LoopingVideo::ready`.
- Messages come in groups (`chat.rs`, `Together`): 5 a frame until the view is full, 3 after where frames are late anyway. On the friend's Windows a frame with 1 row took 67 ms, with 5 59, with 10 95: the window's own layout and drawing. `RowCost` took that for the row's cost and built one a frame. Measured with `KUBECORD_DEMO=wander KUBECORD_WANDER=varied KUBECORD_AUDIT_BUSY=60` and rows made 1.5 ms slower to build: 3 rows shown after 0.3 s before, 9 or 10 since. Why Windows is slow at layout and drawing is not known.
- Where a frame with rows built in it is late (`Together::shows`), rows go in while the view stands still or nearly (`scroll_watch::still`), not in the middle of a movement, as long as 1.5 views of messages are above. Demo `wheel-history` with `KUBECORD_AUDIT_ROWS_LATE=35`: 43 late frames with rows while moving before, 10 since. The log has a line "messages were scrolled" for each scroll: frames, late ones, those with rows built, the worst.
- The Windows build in Wine lays a frame with new rows out in 3 ms, as on Linux; the friend's takes 25 to 40. So it is something of that computer, not the build. Not known what.
- `platform/windows/stuck.rs`: while a turn of the main loop is over 20 ms, a thread takes samples of where it is, and 16 a minute go to the log ("the window is held here", `what` is the part of the frame). `kc-sampler` suspends the main thread only to copy its stack. Made because the friend's Kubecord slows as he opens channels (a view filled in 105 ms at first, in 359 after 8 minutes; layout and the preparing of a paint both three times slower, building rows not) and Wine shows nothing of it.
- **Beside names** (`kc-ui/src/name_extras.rs`): the Nitro font of a name, the server tag, the role icon; one switch each
  (Theming → Beside Names). In a server Discord uses only the *font* of a name style, the role's colour stays; colours
  and effects are for DMs (not done). The 12 fonts are faces of the web app's main stylesheet, all 1.33 high, so rows
  keep their height; font 17 is "Pricedown For Discord" inside. The app names its first stylesheets `id.hash.css`, the
  rest `hash.css` alone. Demo `names`; `KUBECORD_NAME_FONTS=1` makes it really download them.
- The start of a channel (`channel_start.rs`): a header always in the chat's column, above `messages_history`, shown once `History::reached_top` and the oldest row is that message. A click on a name (over a message, in a reply, in a sentence of Discord's) shows the profile (`opens_profile`). A mention has its person's role colour (`Resolver::user_colour`). Demo `channel-start` checks all but the colour, which has a test in `rich.rs`.

## Fonts found at once, dialogs that come back, the list's width (2026-12-29)

- A tester's Windows got slower the longer it ran. Of 80 samples of slow
  moments, 63 were in Pango's search for a font: `pango_cairo_win32_font_new`
  walks a list of every font of a face, and makes and drops cairo options for
  each. `nix/windows/pango/fonts-found-at-once.patch` looks it up in a table
  (3000 fonts: 58 to 3.4 µs a search, in Wine). The memory line in the log has
  `fonts=` and `fonts_made=`: 33,000 after three minutes. What grows or shrinks
  while it is drawn makes a font for each size, and GTK kept a hold on the font
  of every space it drew (`nix/gtk/spaces-let-their-font-go.patch`, Linux too).
  With that about 290 stay (Pango keeps the last 256).
- `leaks.rs` empties a dialog once it is out of the window. One that is only
  out of the way (a profile, while its picture is looked at) carries
  `leaks::COMES_BACK`, or it comes back empty. A check that closes the viewer
  at once does not see that: `profile-avatar` looks at it for up to 1.5 s.
- The list beside the chat is pushed in by a window without room. It is as
  wide as chosen again in the very layout that has room, not from an idle
  handler: that showed it narrow for a frame whenever the window was maximized.

## The crash 0xC00000FF (2026-12-29)

- An animated sticker with a very detailed shape. rlottie leaves its drawing
  with `longjmp` when a strip of the picture has more edges than it has room
  for, and was built with `-fno-unwind-tables`, without which Windows cannot
  follow such a jump. `nix/windows/default.nix` takes the flags out;
  `draws_a_very_detailed_shape` in `lottie.rs` ended the test program before.
- Cargo did not link a library built anew: `kc-media/build.rs` now watches
  `KUBECORD_WINDOWS_PC`.
- A crash's place in the log is where a call returns to. With the call last in
  its function that is the start of the *next* one: look one byte before.

## Nitro (profiles, avatars, names)

- `moving.rs` draws pictures that move (`Scene`): one decoding thread per picture, two frames ahead, all let go of when hidden, closed or not asked to play. `nitro.rs` knows the shop's products (effects, frames), `nitro_colors.rs` Discord's colour rules, `fancy_name.rs` the moving name in the profile. Lists and the chat use coloured letters, which cost nothing.
- `KUBECORD_DEMO=nitro` checks it with made-up pictures and no requests; `KUBECORD_NITRO_LOOK=1` leaves the profile open, `KUBECORD_NITRO_EFFECT=2..8` picks the name's effect, `KUBECORD_NITRO_TIMES=1` prints frame times. Measure those with `KC_HZ=120 KC_RENDERER=gl` and a release build: the hidden display draws with the processor otherwise (641 ms for a frame that takes 11 on a card).
- A first opening that stutters is a shader being compiled: `GSK_DEBUG=shaders` prints each one, and `shader_warmup.rs` should have made it at the start. Its samples must be clear of the window's round corners and overlap what they are faded with, or GTK compiles other variants than the interface uses.
- Fontconfig drops fonts added by the program when it reads its folders again. `theme::keep_added_fonts` pins Pango's font map to its first setup (Linux).

## Mono and stereo microphone

- Settings → Voice → Mono Audio (on by default; `audio::Sending::mono`). On: both channels are mixed before any processing and a mono Opus encoder sends them. Off: a stereo encoder, and WebRTC's processing and RNNoise work on left and right apart. Opus says mono or stereo in each packet, so nothing changes in the call's setup.

## Updates (2026-12-30)

- `kc_http::updates` asks GitHub's releases with a plain client of its own (no Chrome looks, no cookies): 10 s after the start, every 3 hours, and from Settings, Advanced. `kc_ui::updates::Kind` says how this Kubecord was installed, and with that whether it looks by default and what the button does. NixOS, the AUR and own builds: off by default.
- A release is offered only once the file for that kind is attached, with the SHA-256 GitHub gives for it. The notes of all versions skipped are shown.
- Windows: the installer started with `/UPDATE` asks nothing, waits for Kubecord to end and opens it again. `scripts/windows-tests install` updates a running one. An AppImage is replaced in place.
- Debug builds ask `KUBECORD_UPDATES_FROM` instead of GitHub; demo `update` has a GitHub of its own (`KUBECORD_UPDATE_KIND=flatpak`, `KUBECORD_UPDATE_FETCH=1` for pictures).
- A release: the version in `Cargo.toml`, `flake.nix`, the AUR files and the metainfo; `docs/releases/<version>.md`; `flatpak/cargo-sources.py` in the dev shell; the Windows and Mac builds, tested; the tag; then `scripts/release-files`.
- The Mac app is replaced from `Kubecord-macOS.zip` (`bundle.py --zip`, only with our key), unpacked beside it, its signature checked, then renamed.
