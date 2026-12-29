# Trying Kubecord on Windows

Thank you for testing! Kubecord is an app for Discord. Discord did not make it
and has nothing to do with it. Few people have run it on a real Windows PC, so some things
will probably break. Finding out which is the point.

You need Windows 10 or 11, about half an hour, and someone to call.

## Before you start: your Discord account

**Discord's terms do not allow apps like this one.** Discord could limit or close
an account that uses one. We don't know how likely that is, and nobody can promise it
won't happen. You choose: use your own account, or make a spare one just for
this test. If losing your account would hurt, use a spare one.

Your login stays on your PC, locked to your Windows user.

## 1. Install and open

1. Double-click `Kubecord-Setup.exe`.
2. Windows will probably show a blue box: **"Windows protected your PC"**. It does
   that for every program that has not paid for a certificate. Click **More info**,
   check that the file is `Kubecord-Setup.exe`, then click **Run anyway**. If your
   browser or antivirus stops the file, tell your friend instead of forcing it.
3. Click **Install**. It should not ask for an administrator.
4. If it says WebView2 is missing, click **Yes**, run the file that downloads, and
   carry on.
5. Click **Yes** to open Kubecord.

**You should see** a window within about ten seconds. The very first time, sound and
video can take up to a minute more to get ready.

**The size should be right:** text and buttons about as big as in other programs. To
try it, open Windows Settings, **System**, **Display**, and pick another **Scale** while
Kubecord is open. It should change size at once and stay sharp. If you have two
screens with different scales, drag Kubecord from one to the other.

If you had Kubecord before, close it, then run the new file. You stay logged in.

**The window should behave like any other:** drag it by its title bar to the left
edge, to a corner and to the top. It should fill that part of the screen, with no gap
and no strange border, and get its old size back when you drag it away. Try
**Windows key + arrows**, and rest the mouse on the maximize button: Windows 11 should
offer its layouts. In Settings, dragging an empty spot should not move the window.

## 2. Log in

1. Log in with your email and password, or the way it offers.
2. If a small window with a puzzle opens, solve it.
3. Close Kubecord and open it again from the Start menu.

**You should see** your servers and messages, and still be logged in the second time.

## 3. A voice call

1. Join a voice channel with your friend and talk.
2. In Settings, under **Voice**, pick another microphone or speaker while you talk.
3. Unplug your headset, wait a few seconds, plug it back in.

**You should** hear each other without an echo, and the call should carry on each time.
If nobody hears you: open Windows Settings, search for **microphone privacy**, and
allow desktop apps to use the microphone.

## 4. Your webcam

1. Turn your camera on in the call.

**You should see** yourself, and your friend should see you moving smoothly.

## 5. Screen share, both ways

1. Share your whole screen. Play a video with sound while you share.
2. Stop, then share only one window.
3. Now have your friend share their screen, and watch it for a minute.

**You should see** small pictures of your screens and windows to choose from. Your
friend should see your screen move smoothly and hear the video, but not hear their
own voice coming back. Their screen should look sharp and smooth to you.

## 6. The rest, if you still have time

- Send a picture: from a file, by pasting a screenshot, and by dragging it in.
- Look at a GIF and play a video.
- Send a YouTube link and click its picture. The video should start in the picture's
  place in the chat, by itself, with sound. (If it opens in a window of its own
  instead, write that down: the log says why.) Then:
  - Scroll the chat up and down: the video should move with it and never cover the
    bars above and below.
  - Move the mouse over it: pause, play, jump in the bar, change the volume.
  - Open another channel: it should go on in a corner. Go back with its first button.
  - Press its full screen button, wait ten seconds, and leave with Esc.
  - Press Pop Out, make that window bigger, and close it: the sound should stop.
  - Minimize Kubecord while it plays: the sound should go on.
- Put another window in front and have your friend write to you. A notification
  should pop up, and clicking it should bring Kubecord to the front and open that
  chat. Try it once more with Kubecord minimized.
- Watch a stream in its own window and drag that window around. The stream should
  keep playing and the window should follow the mouse.
- Click a link. It should open in your browser.
- Start an Activity (a game) in the voice channel.
- Play a soundboard sound.
- In Settings, under **Theming**, turn **Transparent Background** on. What is behind
  the window should show through blurred, also while you drag the window, make it
  bigger, maximize it, or click another window. Then turn it off again.

## When something goes wrong

Write down the number of the step and what you saw. A screenshot helps. Then send
the log, a text file that says what the app was doing:

- **If Kubecord opens:** go to Settings, **Advanced**, scroll to **Log File**, and click
  **Copy to Desktop**. Send the file `Kubecord log.txt` from your desktop.
- **If it does not open:** press the Windows key and R together, paste
  `%LOCALAPPDATA%\kubecord\cache` and press Enter. Send `kubecord.log` and
  `kubecord.log.1` from that folder.

Send the log **before** you open Kubecord twice more: it keeps only the last two runs.

The log is made to leave out passwords, login keys, messages, your email address,
your Discord name and your Windows user name. It does hold the names of your graphics
card and Discord's numbers for channels and people. Send it only to your friend.

## Removing it

Open Windows Settings, Apps, find Kubecord and click **Uninstall**. It asks whether to
remove your login, settings and saved messages too: click **Yes** to leave nothing
behind. To be extra sure the login is dead, change your Discord password: that logs
out every device.

---

# For Kyle

Your friend can skip this part.

## What the log answers

| Line | Meaning |
| --- | --- |
| `the window is up after_ms=` | how long the window took |
| `window glass on behind=` | `Backdrop`: Windows 11's frosted glass; `Blur`: Windows 10's; `Clear`: neither. `alpha_bits` must not be 0 |
| `the media plugins are read took_ms=` | first start and after updates only |
| `a media plugin hung and was stopped` | a driver or plugin hung; it gets one more try |
| `a media plugin is left out` | it hung or crashed; tried again after a week or an update |
| `the graphics card's works` / `is not used` | each hardware encoder and the decoder, with the reason |
| `sound device in use` | the microphone and output, and whether the chosen one is missing |
| `capture running` | how the screen or camera is captured, and the encoder |
| `decoding on the graphics card` | a watched stream or camera uses the hardware decoder |
| `the graphics card's decoder failed` | it switched to the processor during the call |

To try hardware encoding, turn **Use Software Encoder (x264)** off in the stream
settings and share again.

## Drawing on the graphics card

Wine cannot show how Windows blends the window. Look at the main window, a right-click
menu and a tooltip:

- The edge around the window is a soft shadow, not black. The same for menus.
- Text is sharp, on each monitor.
- Resizing, maximizing and moving to another monitor leave nothing behind.

If something is wrong, turn off **Draw on the Graphics Card** in Settings > Advanced
and start Kubecord again. The log says `drawing renderer="GskGLRenderer"` with the
card, `GskCairoRenderer` without.

## Which browser WebView2 says it is

Kubecord tells Discord it is Chrome on Windows. Captchas and Activities run in WebView2,
which is built from Edge. Kubecord sets its user agent to the same Chrome, but
WebView2 may still name Edge in its client hints. To find out, on the real PC:

1. In Settings turn **Web Inspector** on, start an Activity, and choose **Web
   Inspector** from the menu of its window.
2. In the **Network** tab tick **Preserve log**, then choose **Reload with Mods** from
   the menu.
3. Click the first request to `<numbers>.discordsays.com`. Under **Request Headers**
   write down exactly: `user-agent`, `sec-ch-ua`, `sec-ch-ua-mobile`,
   `sec-ch-ua-platform` and `accept-language`. Leave out `cookie` and everything
   after `?` in the address: they hold keys.
4. In the **Console** tab run this and copy what it prints:
   `JSON.stringify([navigator.userAgent, navigator.userAgentData?.brands, navigator.userAgentData?.platform, navigator.languages])`
5. Do the same in stock Chrome on that PC with any https page, to compare.

It is a mismatch if `sec-ch-ua` or `brands` names "Microsoft Edge" or "Microsoft Edge
WebView2" while the user agent says only Chrome, or if the version numbers differ.
The captcha window has no inspector, but uses the same settings.
