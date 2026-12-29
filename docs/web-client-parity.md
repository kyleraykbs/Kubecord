# Matching the Discord web client

Kubecord presents itself to Discord as the website (discord.com/app) in stock
Google Chrome on Windows. This page lists what it does, layer by layer and
action by action, so that what Discord receives is what the website would
send, and how each part was checked.

## How it was checked

Two kinds of evidence:

- **Wire-checked**: compared with Chrome's own traffic, decrypted from a
  packet capture, byte for byte where it matters (header order, HPACK
  encoding, frame priorities). Chrome 158, December 2026.
- **From captures**: matches captures of the web client doing the same thing
  (Discord build 683143, 2 December 2026; gateway frames from Chrome
  captures of 23 November 2026). These are checked in the code and its unit
  tests, but not yet compared against a logged-in Kubecord doing the same
  thing on the wire.

The tools are in [`tools/wirecheck`](../tools/wirecheck/README.md):
`capture-chrome.sh` and `capture-kubecord.sh` record the same scenario from
stock Chrome and from Kubecord (pcap plus TLS key log, no root), and
`wirecheck.py run` compares them request by request. The scenarios are in
`captures/CHECKLIST.md`. HAR exports alone are not enough: Chrome's HAR sorts
headers alphabetically, so only a packet capture shows their real order.
Captures decrypt to session tokens; `captures/` is gitignored.

## The connection

| What | Matches | Evidence |
| --- | --- | --- |
| TLS | BoringSSL (Chrome's library) with Chrome's ClientHello: cipher suites, extensions and their shuffling, GREASE (including in signature algorithms), key shares, ALPN, certificate compression, trust anchor IDs. JA4 is identical once GREASE is set aside. | Wire-checked |
| HTTP/2 connection | SETTINGS (values and order), WINDOW_UPDATE, pseudo-header order `:method :authority :scheme :path`. | Wire-checked |
| HTTP/2 priority | Each request's HEADERS frame carries weight 220 (a page's `fetch()`) and depends exclusively on the last request still open, else stream 0, as Chrome builds its priority tree. | Wire-checked (sequential requests) |
| HPACK | Every regular header goes into the compression table, `authorization`, `cookie` and `content-length` included; of the pseudo-headers only `:authority`. | Wire-checked |
| Gateway WebSocket | HTTP/1.1 handshake with Chrome's headers, order and capitalisation; `permessage-deflate` offered; `zlib-stream` compression. | Wire-checked |

The HTTP/2 priority and HPACK behaviour come from a patched copy of wreq's
HTTP/2 library in [`vendor/http2`](../vendor/README.md).

## Every request

What each REST request to `discord.com/api/v9` carries, set in
`kc-http/src/browser.rs` and `client.rs`:

| Header | Value | Evidence |
| --- | --- | --- |
| Order | Chrome orders a page's headers itself, and the order depends on the whole set present (it isn't a ranking by name). [`chrome_order.rs`](../crates/kc-http/src/chrome_order.rs) holds Chrome's exact order for every header set Kubecord sends, generated from Chrome's traffic; `browser::send` applies it to every API request. | Wire-checked |
| `user-agent`, `sec-ch-ua*` | Chrome on Windows at the current stable version (read from Google at startup); the `sec-ch-ua` brand list and its GREASE brand derived from the version as Chrome does. | Wire-checked |
| `accept`, `accept-encoding`, `accept-language` | `*/*`, `gzip, deflate, br, zstd`, `en-US,en;q=0.9`. | Wire-checked |
| `sec-fetch-*`, `priority` | `empty` / `cors` / `same-origin`, `u=1, i`. | Wire-checked |
| `origin` | Only on requests other than GET, as Chrome does. | Wire-checked |
| `content-length` | Sent as `0` on a POST, PUT or PATCH with no body. | Wire-checked |
| `cookie` | One header per cookie. Discord's cookies (`__dcfduid`, `__sdcfduid`, `_cfuvid`, `__Secure-recent_mfa`) are kept per account on disk, carried over from the login, so a launch doesn't start without them. | Wire-checked (shape), from captures (names) |
| `referer` | The page you're on: `/channels/@me`, `/channels/@me/{dm}`, `/channels/{guild}/{channel}`; `/login` during sign-in. | From captures |
| `x-super-properties` | The website's fields in its order, including `device_model_name` and `launch_signature` (a random UUID per launch with the bits that would report client mods cleared, as in every captured signature). `client_build_number` is read from discord.com at startup; `client_app_state` follows window focus. | From captures |
| `x-discord-locale`, `x-discord-timezone` | `en-US`; the system's IANA timezone (from `TZ` or `/etc/localtime`). | From captures |
| `x-debug-options`, `x-installation-id` | `bugReporterEnabled`; the installation id Discord assigned, once known. | From captures |
| `x-context-properties` | Where in the app an action came from, per action as listed below. | From captures |

## The gateway

Main gateway (`kc-gateway/src/session.rs`), all from captures:

| Moment | Kubecord sends |
| --- | --- |
| Connecting | `?encoding=json&v=9&compress=zlib-stream`. The first identify of a launch is the page's "fast connect" identify: `token`, `capabilities`, `properties` (ending `is_fast_connect: true` and the installation id, with a launch id of its own), `client_state`. It goes out as soon as the socket opens, before HELLO. Later identifies in the same launch use the full form. |
| Heartbeats | The first at a random point within the interval, then every interval, with `qos` (`active`, `foregrounded`, `rtc_connected`). An extra heartbeat on returning to the window only if the last one said inactive. |
| After READY | Voice state (op 4), presence (op 3, always), then op 41 with op 40. |
| Opening a server | Op 43 (channel statuses), and a guild subscription `{typing, activities, threads}` once per server per session. |
| Member list shown | A member-list subscription for the channel, range `[[0, 99]]`, only while the list is visible. |
| Channel history loaded | 0.3 to 1 s later, op 8 for message authors with no known member (by id, `presences: false`, at most 100). |
| Opening a DM | Op 13 (is a call going on). |
| Going idle | Unsubscribe first, then the idle presence; `since` is when you left the window. On return, the guild subscription again. |

Voice gateway (`kc-voice/src/connection.rs`), from Chromium captures:
identify sent on open (field order of the web client) with `?v=9`, op 16
after READY, heartbeats acknowledging the last sequence number of any message,
speaking with `delay: 5`, video state (op 12) always listing the stream with
the web client's fields, media sink wants only once another user is known, and
a Go Live connection identifying with the stream's own channel id.

## Action by action

All from captures unless marked. "Context" is the decoded
`x-context-properties` header.

### Signing in

| Action | Requests |
| --- | --- |
| Login page shown | `GET /experiments?with_guild_experiments=true` (context `{"location":"Login"}`), its fingerprint then sent as `x-fingerprint` on signed-out requests. 1.4 s later together: `GET /auth/location-metadata` and `POST /auth/conditional/start` (no body, empty `authorization`). One sign-in session is kept across retries. |
| Email and password | `POST /auth/login` with the website's fields and order. |
| 2FA code | `POST /auth/mfa/totp` (or `sms`, `backup`): `code`, `ticket`, `login_source`, `gift_code_sku_id`, `login_instance_id` from the login answer. |
| Captcha | Retried with `x-captcha-key`, `x-captcha-rqtoken` and `x-captcha-session-id`. |

### Starting up

| Action | Requests |
| --- | --- |
| Launch | Build number from discord.com; installation id from `/apex/experiments` only while there isn't one. |
| After READY | `GET /users/%40me/badges` (~0.5 s), then `GET /users/@me/mfa/webauthn/credentials` and `GET /users/@me/saved-messages?bookmark_ids=true` (~4 s). |

### Reading

| Action | Requests |
| --- | --- |
| Open a channel | `GET /channels/{id}/messages?limit=10`; the channel is marked read (`POST …/messages/{id}/ack` `{"token": null, "last_viewed": N}`). **Differs:** the web client waits 3 s and cancels if you leave first; Kubecord acks at once on opening, then at most every 3 s while messages keep arriving. Mark As Read (channels, DMs, groups) acks at once. **Differs (Kyle's wish):** open for a second and not scrolled, the page above is asked for too, once, by the request a scroll up makes (`?before={oldest}&limit=…`), where less than three screens are loaded. |
| Scroll back | `?before={id}&limit=20`. |
| Jump to a message | `?limit=30&around={id}`. |
| Mark a server read | `POST /read-states/ack-bulk`. |
| Mentions inbox | `GET /users/@me/mentions?limit=25&roles=true&everyone=true`, when the Mentions tab is shown; removing one `DELETE /users/@me/mentions/{id}`. Clearing them all is Kubecord's own and sends nothing: Discord has no request for it. |
| Mark All as Read in the inbox | `POST /read-states/ack-bulk`, as marking servers read. |
| Switching inbox tabs | About 5 s after the switch, `PATCH /users/@me/settings-proto/1` with only the inbox settings (`EgQIARAB` for Mentions), as the web client saved it; the inbox opens on the saved tab. |
| Unreads inbox | Built from the read states Kubecord has, so opening it sends nothing. Show Messages on a channel sends the same request as opening that channel (`?limit=10`). No capture of the web client's Unreads tab yet, so how it loads its messages isn't compared. |
| Search | Server or DM search with the website's parameter names and order. |

### Messages

| Action | Requests |
| --- | --- |
| Send | `POST /channels/{id}/messages`: `mobile_network_type`, `content`, `nonce` (a snowflake with the low bits zero), `tts`, then `message_reference` (`guild_id` in a server, `channel_id`, `message_id`), `allowed_mentions` only when the reply ping is off, `flags`, then attachments, stickers or a poll. Context `{"location":"chat_input"}`, or `poll_creation` for a poll. |
| Typing | `POST /channels/{id}/typing`, no body, about every 8 s; not while typing a slash command. |
| Edit | `PATCH …/messages/{id}` `{"content"}`, plus `allowed_mentions` when editing a reply that doesn't ping. |
| Attachments | Reserve with `POST /channels/{id}/attachments`, upload to the storage URL, then send the message with them. |
| Reactions | `PUT …/reactions/{emoji}/%40me?location=…&type=0` and `DELETE …/reactions/{emoji}/0/%40me?location=…&burst=false`; custom emoji as `name%3Aid`; location `Message Reaction Picker` from the picker, `Message Inline Button` from a reaction chip. |
| Pins | `GET /channels/{id}/messages/pins?limit=25`, `PUT`/`DELETE …/messages/pins/{id}`. |
| Polls | Vote `PUT …/polls/{id}/answers/@me` (answer ids as strings, `[]` to remove); end early `POST …/expire`, no body. |
| GIF picker | Opening it: `GET /gifs/trending?locale=en-US&media_format=webm`; Trending: `GET /gifs/trending-gifs?media_format=webm&locale=en-US`; search: `GET /gifs/search?q=…&media_format=webm&locale=en-US`. Before sending a trending or search GIF: `POST /gifs/select` `{"id", "q"}`. |
| Emoji picker in a server | `GET /guilds/{id}/top-emojis`, once per server per session. |

### Slash commands and apps

| Action | Requests |
| --- | --- |
| Command list | In a server the server's and your own command index together; in a DM only `/users/@me/application-command-index`. |
| Run a command | `POST /interactions`: `type`, `application_id`, `guild_id`, `channel_id`, `session_id`, `data` (`version`, `id`, `guild_id`, `name`, `type`, `options`, `application_command`, `attachments`), `nonce`, `analytics_location`. File options numbered from 0 per command, with `original_content_type`. |
| Add an app to a server | The app's public page and disclosures together, then the authorize preview, then `POST /oauth2/authorize` (query without `integration_type`; body `guild_id`, `permissions`, `authorize`, `integration_type`, `location_context`), then the disclosures acknowledged. |

### Profiles and settings

| Action | Requests |
| --- | --- |
| Someone's profile | `GET /users/{id}/profile?type=popout&with_mutual_guilds=true&with_mutual_friends=true&with_mutual_friends_count=false[&guild_id]` (bots: no mutual friends), with their badges, note and application identities. Fetched profiles are kept for 5 minutes. |
| Your own profile | `type=popout` (or `account_popout` from the user bar) with every mutual flag false. |
| Open a one-to-one DM | The profile without a type and no mutuals, then together the note, badges and the `type=sidebar` profile. |
| Edit your profile | Only the changed fields, to `PATCH /users/%40me/profile`; display name to `PATCH /users/@me` (`""` clears it). Server nickname: `PATCH /guilds/{id}/members/@me`. |
| Status and custom status | `PATCH /users/@me/settings-proto/1` with the whole status block (protobuf field 11) rebuilt from the account's settings, plus the gateway presence. |
| Mute or notification level | `PATCH /users/@me/guilds/settings` `{"guilds": {id: …}}`; a channel level change sends only `message_notifications`. Muted for a time: `{"muted": true, "mute_config": {"selected_time_window": 3600, "end_time": "…Z"}}` (from the web client's code, no capture). |
| Privacy settings | `PATCH /users/@me/settings-proto/1` with the whole `privacy` field (8), the fields Kubecord does not know as they came (from the web client's code, no capture). |
| Notes | `GET`/`PUT /users/@me/notes/{id}`. |

### Friends and DMs

| Action | Requests |
| --- | --- |
| Accept a request | From the Friends tab: `{"confirm_stranger_request": false}`, context `Friends`; from a menu `{}`, context `ContextMenu`. |
| Remove, cancel, block, unblock | Context `Friends` from the Friends tab, `ContextMenu` from a user menu, `DMUserContextMenu` from a DM row's menu; block body `{"type": 2}`. |
| Open a DM | `POST /users/@me/channels` `{"recipients": [id]}`, no context. |
| Add to a group DM | `PUT /channels/{id}/recipients/{user}`, no body, context `Add Friends to DM`. |
| Leave a group DM | `DELETE /channels/{id}?silent=false`. |

### Servers

| Action | Requests |
| --- | --- |
| See an invite | `GET /invites/{code}?with_counts=true&with_expiration=true&with_permissions=true`. |
| Join from an invite card | `POST /invites/{code}` `{"session_id", "invite_instance_id": "<message>:<code>"}`, context `Invite Button Embed` with the chat's guild (`null` in a DM), channel, channel type and message; no second lookup. From the join dialog: context `Join Guild`. |
| Create an invite | `POST /channels/{id}/invites` `{"validate", "max_age", "max_uses", "target_type": null, "temporary", "flags": 0}`, context `Guild Header`; `validate` names the last code so the same one comes back. |
| Leave | `DELETE /users/@me/guilds/{id}` `{"lurking": false}`. |
| Kick | `DELETE /guilds/{g}/members/{u}?reason=…` (the query even when empty). |
| Ban | `PUT /guilds/{g}/bans/{u}` `{"delete_message_seconds"}`, `x-audit-log-reason` always (empty when blank). |
| Channels | Create `{"type", "name", "permission_overwrites": [], "parent_id"}`, no context; overwrites `{"id", "type", "allow", "deny"}`. |
| Roles | Create with `name`, `color`, `colors`, `permissions`; save sends the whole role (`name`, `permissions`, `color`, `colors`, `hoist`, `mentionable`, `icon`, `unicode_emoji`); reordering `PATCH /guilds/{g}/roles`; giving or taking a role `PATCH /guilds/{g}/members/{u}` with the full `roles` list. |
| Rename / description | `GET` then `PATCH /guilds/{id}/profile` with the profile's fields. |
| Emoji, sticker, sound uploads | Emoji `{"image", "name"}` (a still image resized to 128×128), with `x-discord-original-md5` and context `{"client_event_source": "Emoji Studio"}`; stickers with `x-discord-original-md5`; sounds without emoji fields when there's no emoji. |
| Settings pages | The reads the website makes on opening them: welcome screen, templates, integrations, role member counts, emojis, stickers. |

### Calls, voice and activities

| Action | Requests |
| --- | --- |
| Ring / stop ringing | Starting a call: gateway op 4, then on `CALL_CREATE` `POST /channels/{id}/call/ring` `{"recipients": null}` (nothing when joining silently). One person, from their menu: `{"recipients": ["<id>"], "analytics_location": "user_context_menu"}`; `stop-ringing` with the recipients. |
| Join voice | Gateway op 4 (`self_mute`, `self_deaf`, `self_video`, `flags: 2`), then the voice gateway as above. |
| Soundboard | Default sounds from `GET /soundboard-sounds/catalog`; playing one as the website does. |
| Launch or join an activity | The proxy ticket (`{"use_stateless_ticket": true, "channel_id"}`) and the app's prewarm first, then the launch; the activity frame's URL parameters in the website's order and values. |
| Authorize an activity | `integration_type` on the preview GET only, `state=` always; `GET /oauth2/@me` with the page's headers. |

## What isn't matched

- **HTTP/3.** Chrome uses it for discord.com when the network allows;
  Kubecord only speaks HTTP/2.
- **`cf_clearance`.** Set by Cloudflare's JavaScript check in the page, which
  Kubecord can't run.
- **Voice transport.** UDP, as the desktop app uses; the website uses WebRTC.
  Codec payload types stay the UDP path's.
- **Analytics, shop, quests.** Not sent (see the README).
- **Smaller ones.** After a password login Kubecord makes one `GET /users/@me`
  the website doesn't; the post-login affinities calls aren't sent; the
  analytics session doesn't rotate after 30 minutes away;
  `x-discord-mfa-authorization` isn't in the header order table yet (it uses a
  general Chrome ranking); a few actions have no capture to compare with
  (adding a friend by username, renaming a group DM, member timeouts and
  moves, stage channels).

## Keeping it current

- The Chrome version and Discord's build number are read at startup.
- When Chrome's major version changes, run
  `tools/wirecheck/gen-chrome-order.sh` to regenerate the header order table.
- When Discord changes the client, capture the scenarios in
  `captures/CHECKLIST.md` with `capture-chrome.sh` and `capture-kubecord.sh`
  and run `wirecheck.py run`.
- When wreq updates its HTTP/2 library, re-apply the patch described in
  `vendor/README.md`.
