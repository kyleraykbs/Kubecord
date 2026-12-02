# Discord web client capture checklist

HARs, pcaps and .keys files here contain or decrypt to your session token
and cookies. This folder is gitignored.
Never share these files with anyone. When you're done capturing, log out in
that browser profile so Discord revokes the session's token.

## Setup

Each file is its own Chrome session. Start Chrome with the capture script,
which records a decrypted packet capture (pcap) next to the HAR you export:

    tools/wirecheck/capture-chrome.sh 01-login-cold

The script runs stock Google Chrome at the current Linux stable version,
in a separate profile (`captures/.chrome-profile`), so the first run is a
cold start and later runs are warm. Don't use your everyday browser, Helium
or LibreWolf: Kubecord claims to be stock Chrome, so the reference has to be
stock Chrome. It also isn't Selenium: this is an ordinary Chrome you click
through yourself.

In each session:

1. DevTools opens on a blank page. In the Network tab, turn **Preserve log**
   ON and leave **Disable cache** OFF. The first time only, also open
   DevTools Settings (gear) → Preferences → Network and turn on
   **"Allow to generate HAR with sensitive data"**.
2. Go to https://discord.com/app (or /login for 01) and wait for the app to
   finish loading.
3. Do the steps for that file once, in order, waiting about 3 seconds
   between steps. I split the steps apart by their timing. If you skip or
   change a step, write it in `captures/notes.txt`.
4. Right-click in the request list → **"Save all as HAR (with sensitive
   data)"** → save as `captures/NN-name.har`. The sanitized export removes
   the cookie and auth headers, and those are what we compare.
5. Close Chrome. That ends the pcap.

Do anything involving friend requests, server joins or moderation with an
alt account and a test server you own.

### The same in Kubecord

For each file, do the same steps in Kubecord, started with:

    tools/wirecheck/capture-kubecord.sh 04-messaging

It needs a release build from this checkout (the key log switch is new):
`nix develop -c cargo build --release -p kubecord`. Kubecord files are
`captures/kc-NN-name.pcap` and `.keys`. Use the same NN-name as the Chrome
capture, so the two get compared.

## Files

### 01-login-cold.har
The first run of the script (a fresh profile).
- Go to https://discord.com/login
- Log in with email and password. Complete 2FA (TOTP, and SMS if you can),
  plus the captcha if one appears.
- Wait 60 seconds after the app has fully loaded.

### 02-startup-warm.har
- Start the script again (you stay logged in) and go to
  https://discord.com/app
- Wait 60 seconds. Kubecord does this on every launch, so it's the most
  important file.

### 03-navigation.har
- Click a server, then a text channel.
- Scroll up far enough to load older messages twice.
- Switch to another channel in the same server, then to a different server.
- Open the member list and scroll it.
- Click a user to open their profile popout, then open their full profile.
- Go to Direct Messages, open a DM, then open a group DM.
- Switch to another window for 60 seconds, then come back.
- Leave the tab in front, untouched, for 3 minutes.

### 04-messaging.har
Use a DM with your alt or a channel in your test server.
- Type without sending for 10 seconds.
- Send plain text.
- Send a message with an @mention.
- Send an `@silent` message.
- Reply to a message with mention ON, then reply with mention OFF.
- Edit a message.
- Delete a message.
- Add and remove a unicode reaction, then do the same with a custom emoji.
- Pin a message, open the pins list, then unpin it.
- Send a sticker.
- In the GIF picker, open trending, search for something, send a GIF, and
  favorite a GIF.
- Upload one image.
- Upload two files in one message, one of them marked as a spoiler.
- Right-click a message and choose "Mark Unread", then click back into the
  channel.

### 05-commands.har
- Type `/` to open the command menu, then scroll it.
- Run a bot slash command that takes options, including one with
  autocomplete if you can find one.
- Click a button on a bot message, then pick an option from a select menu.

### 06-polls.har
- Create a poll.
- Vote, then remove your vote.
- End the poll early.

### 07-search.har
- Search inside a server for plain text.
- Search with `from:` and `has:` filters.
- Search inside a DM.
- Jump to a result.
- Open the inbox (recent mentions) and remove a mention from it.

### 08-profile-settings.har
- Set a custom status, then clear it.
- Switch your status through idle, dnd, invisible, and back to online.
- Edit your bio and pronouns, then save.
- Set a per-server nickname and server profile.
- Toggle one Appearance setting (24-hour time, for example) and toggle it
  back.
- Mute a server, then unmute it. Change a channel's notification level.
- Add a note to a user.
- Right-click a server and choose "Mark as Read".

### 09-relationships.har
Use your alt.
- Send a friend request by username, then cancel it.
- Send it again and accept it on the alt.
- Remove the friend.
- Block the alt, then unblock it.
- Open Message Requests.

### 10-guild-membership.har
- Create an invite in your test server.
- Join a server through an invite link (with the alt, or into your own
  test server).
- Leave the server.

### 11-moderation.har
Do this in your test server.
- Create a channel, edit it, and set a permission override on it.
- Create a role and assign it to the alt, then remove it from the alt and
  delete the role.
- Change the alt's nickname, kick the alt, ban it, then unban it.
- Open the audit log and the bans list.
- Upload an emoji, a sticker and a soundboard sound, then delete each one.
- Rename the server.

### 12-group-dm.har
- Create a group DM, add a member, rename it, remove the member, and leave.
- Open a brand-new DM and send the "wave" greet sticker.

### 13-voice.har
- Join a server voice channel.
- Mute and unmute, deafen and undeafen.
- Talk for 5 seconds.
- Turn the camera on, then off.
- Go Live with a screen and keep it running 20 seconds. Have the alt watch
  it, and watch the alt's stream if you can.
- Play a soundboard sound.
- Disconnect.
- Start a DM call with the alt, let it ring, and stop the ringing. Call
  again and have the alt answer.
- Join a stage channel if you have one.

### 14-activities.har
- Open the activity shelf in a voice channel, launch an activity, and
  leave it.
- Join an activity the alt started.

### 15-oauth.har
- Open an OAuth authorize link (any bot's "Add App" link) and authorize it
  to your test server.

### 16-reconnect.har
- Once the app has loaded, go to DevTools Network → throttling dropdown →
  **Offline** for 30 seconds, then back to **No throttling**.
- Do this twice: once for 30 seconds and once for 3 minutes. The short one
  should resume the session and the long one should reconnect from scratch.
- Leave the tab in the background for 10 minutes or more.
