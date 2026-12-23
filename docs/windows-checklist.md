# Trying Kubecord on a real Windows PC

So far Kubecord for Windows has only run under Wine. This list finds out what
works for real. It takes about 20 minutes and needs a second person (or a second
device with another account) in a voice channel.

**When something fails, note its number and send the log:** paste
`%LOCALAPPDATA%\kubecord\cache` into Explorer's address bar and take
`kubecord.log`. It names the PC's graphics cards and which microphone, screen
capture and encoder paths worked or why they failed. It is meant to hold no
messages or passwords, but look through it before you share it.

## Start

1. Run `Kubecord-Setup.exe`. Windows will probably warn about an unknown
   publisher: More info, then Run anyway. (Or unpack the zip and start
   `bin\kubecord.exe`.)
2. The first start takes some seconds longer than later ones. If no window comes
   within a minute, end `gst-plugin-scanner.exe` in Task Manager, and send the log.
   Otherwise the window opens and text looks sharp. Resize it, maximize it, snap it to a side.
3. Log in. If a captcha comes up, it shows in a window of its own and logging in
   goes on after it.
4. Close Kubecord and open it again: still logged in.
5. Open it a second time while it runs: the open window comes to the front.

## Chat

6. Send a message, a picture from a file, one pasted from the Snipping Tool, and
   one dragged in from Explorer.
7. A GIF moves, a video plays with sound, a link opens in the browser.
8. Settings, Notifications, send a test. A notification shows. Have someone
   message you while Kubecord is behind another window: clicking the notification
   opens that chat.

## Calls

9. Join a voice channel. You hear each other.
10. In Settings, change the microphone and the output during the call. Both switch
    without leaving.
    If nobody hears you at all, look in Windows' Settings, Privacy, Microphone:
    desktop apps must be allowed to use it.
11. Talk while the other person plays through speakers: no echo. Turn noise
    suppression on and off.
12. Play a soundboard sound: the other person hears it.
13. Choose a headset in Settings, then unplug it during the call: the sound moves
    to the default device. Plug it in again: it moves back within a second or so.

## Webcam

14. Turn the camera on. The preview moves and the other person sees it.
15. Change its quality during the call. With two cameras, switch between them.

## Screen share

16. Share a screen. The picker shows small pictures of screens and windows. The
    other person sees it move smoothly, mouse pointer included.
17. Share a window and cover it with another: only the shared one shows.
18. While sharing, change the resolution, framerate (60) and bitrate.
19. Sound "Desktop": play music. The other person hears it, and does not hear
    themselves.
20. Sound of one program: only that program is heard.
21. In the stream settings, turn "Use Software Encoder (x264)" off and share
    again. The other person must still see a picture. The log says which encoder
    ran: look for `capture running`.
22. Watch someone else's stream and camera, also full screen.

## Activities

23. Start an Activity in a voice channel. It opens in its own window, loads and
    reacts to clicks. Closing it leaves the Activity.
