//! Application CSS. Colours come from the libadwaita palette so a system
//! theme (including generated ones such as stylix) carries through.

use gtk::gdk;

/// Windows' own way: the buttons of a window are square, as high as its bar
/// and reach its corner, so that throwing the pointer into the corner of the
/// screen and clicking closes a maximized window.
const SQUARE_WINDOW_BUTTONS: &str = r#"
headerbar.kc-title-bar > windowhandle > box,
window.kc-aux-window headerbar > windowhandle > box,
headerbar.titlebar > windowhandle > box,
headerbar.titlebar {
    padding-top: 0;
    padding-bottom: 0;
    padding-right: 0;
}
headerbar.kc-title-bar windowcontrols.end,
window.kc-aux-window headerbar windowcontrols.end,
headerbar.titlebar windowcontrols.end {
    margin: 0;
    padding: 0;
    border-spacing: 0;
}
headerbar.kc-title-bar windowcontrols.end > button,
window.kc-aux-window headerbar windowcontrols.end > button,
headerbar.titlebar windowcontrols.end > button {
    margin: 0;
    padding: 0;
    min-width: 46px;
    min-height: 40px;
    border-radius: 0;
    background: none;
    box-shadow: none;
}
headerbar.kc-title-bar windowcontrols.end > button > image,
window.kc-aux-window headerbar windowcontrols.end > button > image,
headerbar.titlebar windowcontrols.end > button > image {
    margin: 0;
    padding: 0;
    border-radius: 0;
    background: none;
    box-shadow: none;
}
headerbar.kc-title-bar windowcontrols.end > button:hover,
window.kc-aux-window headerbar windowcontrols.end > button:hover,
headerbar.titlebar windowcontrols.end > button:hover {
    background-color: alpha(currentColor, 0.1);
}
headerbar.kc-title-bar windowcontrols.end > button.close:hover,
window.kc-aux-window headerbar windowcontrols.end > button.close:hover,
headerbar.titlebar windowcontrols.end > button.close:hover {
    color: white;
    background-color: #c42b1c;
}
"#;

const CSS: &str = r#"
/* A setting declared in Nix, and the same setting changed here for now. */
.kc-nix-badge {
    font-size: 0.75em;
    font-weight: 700;
    padding: 1px 8px;
    border-radius: 999px;
    color: #7ebae4;
    background-color: alpha(#7ebae4, 0.16);
}
.kc-nix-badge.kc-temporary {
    color: @warning_color;
    background-color: alpha(@warning_color, 0.16);
}

/* Near or past the message length limit. */
.kc-length {
    color: @warning_color;
    font-weight: 700;
    padding: 0 6px;
    margin: 0 2px 2px 0;
    border-radius: 6px;
    background-color: alpha(@window_bg_color, 0.85);
}
.kc-length.kc-length-over {
    color: @error_color;
}

/* How long a call has been going: beside a voice channel, over a call. */
.kc-call-time {
    font-size: 0.8em;
}
.kc-channel .kc-call-time {
    color: @success_color;
    opacity: 0.9;
}
.kc-call-length {
    margin-top: 8px;
}
/* Over an enlarged picture: there while the pointer is on it. */
.kc-call-length.kc-over-picture {
    margin-top: 6px;
    padding: 3px 10px;
    border-radius: 8px;
    color: white;
    background-color: alpha(black, 0.6);
    opacity: 0;
    transition: opacity 120ms ease;
}
.kc-tile:hover .kc-call-length.kc-over-picture {
    opacity: 1;
}
.kc-over-picture .dim-label {
    opacity: 1;
}

/* The call controls over a call you are in (shown while hovering it). */
.kc-call-bar {
    padding: 6px;
    border-radius: 14px;
    background-color: alpha(@popover_bg_color, 0.92);
    box-shadow: 0 2px 10px alpha(black, 0.35);
}
.kc-call-bar button {
    min-width: 36px;
    min-height: 36px;
    padding: 0 6px;
    border-radius: 10px;
}
.kc-call-bar .kc-call-group > button,
.kc-call-bar .kc-call-group > menubutton > button {
    background-color: alpha(currentColor, 0.08);
}
.kc-call-bar .kc-call-arrow > button {
    min-width: 22px;
    padding: 0 2px;
}
.kc-call-bar button.kc-call-off {
    color: @error_color;
    background-color: alpha(@error_color, 0.18);
}
.kc-call-bar button.kc-call-hang-up {
    min-width: 52px;
    color: white;
    background-color: @error_bg_color;
}
.kc-call-bar button.kc-call-hang-up:hover {
    background-color: shade(@error_bg_color, 1.1);
}

.kc-call-corner button {
    min-width: 36px;
    min-height: 36px;
    padding: 0;
    background-color: alpha(@popover_bg_color, 0.92);
    box-shadow: 0 2px 10px alpha(black, 0.35);
}
.kc-call-corner button:hover {
    background-color: mix(@popover_bg_color, currentColor, 0.12);
}
.kc-call-corner .kc-badge {
    min-width: 20px;
    min-height: 20px;
    border-radius: 10px;
    font-size: 0.85em;
}
.kc-call-window {
    background-color: black;
}

/* Files dragged over the chat. */
.kc-drop-hint {
    margin: 12px;
    border-radius: 12px;
    border: 2px dashed @accent_color;
    background-color: alpha(@window_bg_color, 0.85);
    color: @accent_color;
}

/* A file attached to the message being written. */
.kc-upload-card {
    padding: 8px;
}
.kc-upload-preview {
    border-radius: 6px;
    background-color: alpha(currentColor, 0.06);
}

/* The slim bar across the top of the window, with the app's name. */
headerbar.kc-title-bar {
    min-height: 40px;
}
headerbar.kc-title-bar .kc-app-name {
    font-size: 1.15em;
    font-weight: 800;
}
headerbar.kc-title-bar windowcontrols button {
    min-height: 22px;
    min-width: 22px;
    padding: 2px;
}
/* 1px lines, as in Discord: under the channel list's and the chat's
   headers (one line across the window) and down the member list's edge. */
headerbar.kc-chat-header,
.kc-pane-sidebar headerbar {
    box-shadow: inset 0 -1px alpha(@window_fg_color, 0.1);
}
.kc-pane-members {
    box-shadow: inset 1px 0 alpha(@window_fg_color, 0.1);
}
/* The chat pane has two top bars (the header and a banner), so libadwaita
   gives it "collapse spacing": 3px above and below the bars, and a 40px
   header. The line above is drawn at the header's bottom edge, so 3px of
   that spacing fell below the line and the header's contents sat 6px from
   the top but 2px from the line. The header takes the whole height instead. */
toolbarview.kc-pane-chat > .top-bar .collapse-spacing {
    padding-top: 0;
    padding-bottom: 0;
}
toolbarview.kc-pane-chat > .top-bar .collapse-spacing headerbar.kc-chat-header,
.kc-pane-sidebar .top-bar headerbar {
    min-height: 46px;
}
/* The same height as the chat's header, or the line breaks where the two
   meet: the server button's own padding made this one taller. */
.kc-pane-sidebar .top-bar headerbar > windowhandle > box {
    padding-top: 0;
    padding-bottom: 0;
}
.kc-rail {
    background-color: @headerbar_shade_color;
    background-color: color-mix(in srgb, @window_bg_color 92%, black);
}

.kc-rail-button {
    padding: 0;
    min-width: 48px;
    min-height: 48px;
}
/* Square to the pointer, corners and all: a click counts only within the
   button's own outline. What is seen of it is its face. */
button.kc-rail-button,
button.kc-rail-button:hover,
button.kc-rail-button:active,
button.kc-rail-button:focus:focus-visible {
    border-radius: 0;
    background: none;
    box-shadow: none;
    outline: none;
}
.kc-rail-face {
    border-radius: 16px;
}
.kc-rail-button:hover > .kc-rail-face {
    background-color: alpha(currentColor, 0.07);
}
.kc-rail-button:active > .kc-rail-face {
    background-color: alpha(currentColor, 0.16);
}
.kc-rail-button.suggested-action > .kc-rail-face {
    background-color: @accent_bg_color;
}
.kc-rail-button:focus-visible > .kc-rail-face {
    outline: 2px solid alpha(@accent_color, 0.5);
    outline-offset: 1px;
}

/* Pressed, it goes in: seen before the server is open. */
button.kc-rail-button {
    transition: none;
}
.kc-rail-button:active > * {
    transform: translateY(1px) scale(0.95);
}
.kc-rail-button avatar {
    border-radius: 16px;
}

.kc-rail-add {
    color: #3ba55d;
}

.kc-rail-add:hover {
    color: #ffffff;
}
.kc-rail-add:hover > .kc-rail-face {
    background-color: #3ba55d;
}

/* Drawn in this color by rail_pill.rs. */
.kc-pill {
    color: @window_fg_color;
}

/* The inbox's tabs, as Discord draws them: words, the open one underlined. */
popover.kc-inbox > contents {
    padding: 6px 8px 8px;
}
.kc-inbox-tabs > button {
    min-width: 0;
    background: none;
    box-shadow: none;
    border-radius: 0;
    padding: 4px 12px;
    color: alpha(@window_fg_color, 0.6);
}
.kc-inbox-tabs > button:hover {
    color: @window_fg_color;
}
.kc-inbox-tabs > button:checked {
    color: @window_fg_color;
    box-shadow: inset 0 -2px @accent_color;
}

/* Edit Profile: the tabs under the header, Remove in red, the face
   (click to change) and its pencil. */
.kc-profile-tabs {
    padding: 0 12px 6px;
}
.kc-profile-identity button.kc-danger {
    color: @error_color;
}
.kc-profile-face {
    padding: 0;
    border-radius: 9999px;
}
.kc-profile-face-edit {
    padding: 6px;
    border-radius: 9999px;
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    box-shadow: 0 0 0 3px @dialog_bg_color;
}
.kc-small-pill {
    padding: 4px 14px;
    min-height: 0;
}
.kc-bio-card textview,
.kc-bio-card textview text {
    background: none;
}
.kc-bio-card {
    padding: 10px 12px;
}

/* A profile's devices and linked accounts. */
.kc-profile-devices {
    margin-top: 2px;
    color: alpha(currentColor, 0.75);
    font-size: 0.9em;
}
/* Linked accounts: cards two to a row, the service's logo on a soft tile,
   lifting a little under the pointer, an open (or copy) mark fading in. */
flowbox.kc-connections > flowboxchild {
    padding: 0;
    background: none;
}
.kc-connection-card {
    padding: 10px 12px 10px 10px;
    border-radius: 12px;
    background-color: alpha(@window_fg_color, 0.05);
    box-shadow: none;
    transition: background-color 150ms ease, box-shadow 150ms ease;
}
.kc-connection-card:hover {
    background-color: alpha(@window_fg_color, 0.09);
    box-shadow: 0 2px 10px alpha(black, 0.18);
}
.kc-connection-card:active {
    background-color: alpha(@window_fg_color, 0.12);
}
.kc-connection-card:focus-visible {
    outline: 2px solid alpha(@accent_color, 0.8);
    outline-offset: -2px;
}
.kc-connection-logo {
    min-width: 36px;
    min-height: 36px;
    border-radius: 10px;
    background-color: alpha(@window_fg_color, 0.07);
}
.kc-connection-name {
    font-weight: 700;
}
.kc-connection-verified {
    color: @accent_color;
}
.kc-connection-go {
    margin: -4px -6px 0 0;
    opacity: 0;
    transition: opacity 150ms ease;
}
.kc-connection-card:hover .kc-connection-go,
.kc-connection-card:focus-visible .kc-connection-go,
.kc-connection-go.kc-copied {
    opacity: 0.75;
}

/* Hovering a server: its name and who is in voice. */
/* The card beside a hovered icon of the rail (rail_card.rs): at once. */
popover.kc-rail-card > contents {
    padding: 10px 12px;
    animation: none;
}
.kc-rail-card-name {
    font-size: 16px;
    font-weight: 600;
}
.kc-rail-card-icon,
.kc-rail-card-more,
.kc-rail-card-muted,
.kc-rail-card-counts label.kc-all {
    color: alpha(currentColor, 0.65);
}
.kc-rail-card-more,
.kc-rail-card-muted {
    font-size: 12px;
}
.kc-rail-card-more {
    margin-left: 6px;
}
/* Over the one before, with a gap cut out of it. */
.kc-rail-card-face {
    border-radius: 50%;
    background-color: @popover_bg_color;
    box-shadow: 0 0 0 2px @popover_bg_color;
}
.kc-rail-card-line > .kc-rail-card-face:not(:first-child) {
    margin-left: -6px;
}
/* As high with a spinner as with the number that takes its place. */
.kc-rail-card-counts {
    min-height: 22px;
}
.kc-rail-card-counts label {
    font-size: 14px;
    font-weight: 600;
}
.kc-rail-card-counts label.kc-online {
    color: #23a55a;
}
.kc-count-dot {
    min-width: 12px;
    min-height: 12px;
    border-radius: 50%;
}
.kc-count-dot.kc-online {
    background-color: #23a55a;
}
.kc-count-dot.kc-all {
    min-width: 6px;
    min-height: 6px;
    border: 3px solid #80848e;
}

/* A closed folder, as Discord draws it: its servers' icons, two by two,
   on a tile of the folder's colour (blurple when it has none). */
.kc-folder-closed {
    border-radius: 16px;
    background-color: alpha(#5865f2, 0.4);
}
.kc-folder-swatch {
    border-radius: 12px;
}
/* A server's pin while sorting by use: shown on hover, always when pinned. */
.kc-pin {
    min-width: 18px;
    min-height: 18px;
    padding: 0;
    border-radius: 9px;
    color: white;
    background-color: #4e5058;
    box-shadow: 0 0 0 3px color-mix(in srgb, @window_bg_color 92%, black);
    opacity: 0;
    transition: opacity 120ms ease;
}
.kc-rail-slot:hover .kc-pin,
.kc-pin.kc-pinned {
    opacity: 1;
}
.kc-pin.kc-pinned {
    background-color: @accent_bg_color;
}
.kc-rail-order {
    color: alpha(@window_fg_color, 0.6);
}

/* Drops in the rail: a line above or below the icon, or a ring round it
   for "make a folder" / "put in this folder". */
/* The toolkit frames whatever a drag is over: ours says enough. */
.kc-rail-slot:drop(active) {
    box-shadow: none;
}
.kc-rail-slot.kc-drop-above {
    box-shadow: inset 0 3px 0 @accent_bg_color;
}
.kc-rail-slot.kc-drop-below {
    box-shadow: inset 0 -3px 0 @accent_bg_color;
}
/* A pinned DM dragged over another: where it would go. */
.kc-dm-row.kc-drop-above {
    box-shadow: inset 0 2px 0 @accent_bg_color;
}
.kc-dm-row.kc-drop-below {
    box-shadow: inset 0 -2px 0 @accent_bg_color;
}
.kc-rail-slot.kc-drop-into {
    background-color: transparent;
}
.kc-rail-slot.kc-drop-into .kc-rail-button > .kc-rail-face {
    box-shadow: 0 0 0 3px @accent_bg_color;
}

/* Over a Settings page with Nix-set settings. */
.kc-nix-banner {
    padding: 8px 16px;
    background-color: alpha(@window_fg_color, 0.06);
    color: alpha(@window_fg_color, 0.85);
}

/* "N declarative" by the Settings close button. */
.kc-nix-count {
    font-size: 0.8em;
    font-weight: 600;
    padding: 2px 8px;
    border-radius: 9999px;
    color: alpha(@window_fg_color, 0.7);
    background-color: alpha(@window_fg_color, 0.08);
}

.kc-folder {
    border-radius: 18px;
    background-color: alpha(@window_fg_color, 0.07);
    /* The same room around its tiles on every side: without it the header's
       hover touched the folder's top edge. */
    padding: 8px 0;
}

/* A server's voice badge, top right of its icon, as the web client draws
   it: a small speaker (camera, screen, stage) in a round chip, cut out of
   the icon by a ring the colour of the rail; green while you're in the call. */
.kc-voice-badge {
    min-width: 18px;
    min-height: 18px;
    border-radius: 9px;
    color: white;
    background-color: #4e5058;
    box-shadow: 0 0 0 3px color-mix(in srgb, @window_bg_color 92%, black);
}
.kc-folder .kc-voice-badge {
    box-shadow: 0 0 0 3px color-mix(in srgb, color-mix(in srgb, @window_bg_color 92%, black) 93%, @window_fg_color);
}
.kc-voice-badge.kc-voice-badge-connected {
    background-color: #23a55a;
}

.kc-badge {
    min-width: 16px;
    min-height: 16px;
    padding: 0 4px;
    border-radius: 9px;
    font-size: 0.72em;
    font-weight: 700;
    color: white;
    background-color: @error_bg_color;
}

.kc-channel {
    padding: 4px 8px;
    min-height: 0;
    border-radius: 6px;
    font-weight: normal;
}

/* It answers at once: no fading, and pressed it looks open already. */
button.kc-channel {
    transition: none;
}
.kc-channel.kc-selected,
button.kc-channel:active {
    background-color: alpha(@window_fg_color, 0.1);
}

.kc-channel.kc-muted {
    opacity: 0.45;
}

/* A channel the account may not view (Show Hidden Channels). */
.kc-channel.kc-hidden-channel {
    opacity: 0.45;
}

.kc-channel.kc-unread label.kc-channel-name {
    font-weight: 700;
}

.kc-channel:not(.kc-unread):not(.kc-selected) label.kc-channel-name {
    opacity: 0.72;
}

/* Channel list drag and drop: where the dragged row will land. */
.kc-drop-above {
    box-shadow: inset 0 2px 0 @accent_bg_color;
}
.kc-drop-below {
    box-shadow: inset 0 -2px 0 @accent_bg_color;
}
.kc-drop-into {
    background-color: alpha(@accent_bg_color, 0.25);
}
.kc-dragging {
    opacity: 0.4;
}
/* What the pointer carries while dragging in the channel list. */
.kc-drag-card {
    margin: 12px;
    padding: 8px 14px 8px 8px;
    border-radius: 12px;
    background-color: @popover_bg_color;
    color: @popover_fg_color;
    border: 1px solid alpha(@window_fg_color, 0.12);
    box-shadow: 0 4px 14px alpha(black, 0.35);
}
.kc-drag-card-title {
    font-weight: 700;
}

.kc-category {
    padding: 2px 4px;
    min-height: 0;
    font-size: 0.8em;
    font-weight: 700;
    letter-spacing: 0.03em;
    opacity: 0.6;
}

.kc-emoji-nav {
    margin-bottom: 2px;
}

.kc-emoji-nav-button {
    padding: 2px 4px;
    min-width: 0;
    min-height: 0;
}

.kc-emoji-nav-button label {
    font-size: 1.1em;
}

.kc-status-dot {
    min-width: 10px;
    min-height: 10px;
    border-radius: 7px;
    box-shadow: 0 0 0 2px @window_bg_color;
}

/* Online on a phone only: a green phone in place of the dot, bigger than
   it, with a dark screen; the ring round it (the cutout in the avatar)
   is a rounded rectangle too. */
.kc-status-dot.kc-status-mobile {
    min-width: 7px;
    min-height: 10px;
    padding: 2px 2px 3px 2px;
    border-radius: 2px;
    background-color: @success_bg_color;
}
.kc-phone-screen {
    border-radius: 1px;
    background-color: @window_bg_color;
}
.kc-userbar .kc-status-dot.kc-status-mobile {
    min-width: 12px;
    min-height: 18px;
}

.kc-status-online { background-color: @success_bg_color; }
.kc-status-idle { background-color: @warning_bg_color; }
.kc-status-dnd { background-color: @error_bg_color; }
.kc-status-offline { background-color: alpha(@window_fg_color, 0.35); }

/* The call's signal bars, in the status colours, and the Voice Connected
   heading in the online one. */
.kc-voice-connected,
.kc-ping-good { color: @success_bg_color; }
.kc-ping-fair { color: @warning_bg_color; }
.kc-ping-poor { color: @error_bg_color; }

.kc-ping-button {
    min-width: 0;
    min-height: 0;
    padding: 5px 6px;
    border-radius: 6px;
}

.kc-player-bar {
    border-radius: 999px;
    padding: 2px 10px 2px 2px;
}

.kc-player-bar scale {
    min-width: 48px;
}

/* Round beside its line at 100 %, not pointed at it. */
scale.kc-volume.marks-before.marks-after > trough > slider {
    border-radius: 999px;
    transform: none;
}

.kc-player-volume {
    border-radius: 999px;
    padding: 10px 2px;
}

list.kc-messages {
    background: none;
}

.kc-messages row {
    padding: 0;
    background: none;
}

.kc-message {
    padding: 1px 16px 1px 16px;
}

.kc-message:hover,
.kc-message.kc-hovered {
    background-color: alpha(@window_fg_color, 0.04);
}

/* A message or a setting jumped to: highlighted, then fading back (see
   chat::show_flash). */
.kc-message.kc-flash,
.kc-flash {
    background-color: alpha(@accent_bg_color, 0.30);
}
scale.kc-flash,
dropdown.kc-flash {
    border-radius: 6px;
}
.kc-message.kc-flash-out,
.kc-flash-out {
    transition: background-color 2000ms ease-out;
}

/* Share mode: the chosen messages, the redacted ones (blurred behind
   stripes), the range's edges and their handles, and the bar. */
.kc-message.kc-share-selected {
    background-color: alpha(@accent_bg_color, 0.20);
}
.kc-message.kc-share-redacted {
    background-color: alpha(@accent_bg_color, 0.10);
    background-image: repeating-linear-gradient(135deg, alpha(currentColor, 0.07) 0px, alpha(currentColor, 0.07) 6px, transparent 6px, transparent 12px);
}
.kc-message.kc-share-redacted > box {
    filter: blur(6px);
    opacity: 0.5;
}
.kc-message.kc-share-first {
    box-shadow: inset 0 2px 0 @accent_bg_color;
}
.kc-message.kc-share-last {
    box-shadow: inset 0 -2px 0 @accent_bg_color;
}
.kc-message.kc-share-first.kc-share-last {
    box-shadow: inset 0 2px 0 @accent_bg_color, inset 0 -2px 0 @accent_bg_color;
}
.kc-share-handle {
    background-color: @accent_bg_color;
    color: @accent_fg_color;
    border-radius: 999px;
    padding: 2px 18px;
    box-shadow: 0 1px 4px alpha(black, 0.4);
}
.kc-share-bar {
    background-color: @popover_bg_color;
    border-radius: 12px;
    padding: 8px 10px;
    box-shadow: 0 2px 10px alpha(black, 0.35);
}
/* A shared picture: the window's colours around the messages. */
.kc-share-render {
    background-color: @window_bg_color;
    padding: 16px 8px;
}
.kc-share-render.kc-no-times .kc-time,
.kc-share-render .kc-gutter-time {
    opacity: 0;
}
.kc-redacted-avatar {
    background-color: alpha(currentColor, 0.25);
    border-radius: 999px;
}
.kc-redacted-note {
    font-weight: bold;
    font-style: italic;
    opacity: 0.75;
}
.kc-redacted-bar {
    background-color: alpha(currentColor, 0.75);
    border-radius: 4px;
}

/* A deleted message the message logger kept. */
.kc-message.kc-deleted {
    background-color: alpha(@error_bg_color, 0.14);
    box-shadow: inset 2px 0 0 @error_bg_color;
}
/* Earlier versions of an edited message, kept by the message logger. */
.kc-old-version {
    opacity: 0.5;
}
.kc-edit-history {
    border-left: 2px solid alpha(currentColor, 0.2);
    padding-left: 6px;
    margin-bottom: 2px;
}

.kc-deleted-note {
    color: @error_color;
}

.kc-message.kc-mentioned {
    background-color: alpha(@warning_bg_color, 0.12);
    box-shadow: inset 2px 0 0 @warning_bg_color;
}

/* A message shown before Discord confirms it reads as half-there. */
.kc-message.kc-sending {
    opacity: 0.55;
}

.kc-send-failed {
    color: @error_bg_color;
}

/* Inline text actions (Retry / Delete) sit flush, like links. */
button.kc-link-button {
    padding: 0 2px;
    min-height: 0;
    min-width: 0;
    background: none;
    box-shadow: none;
    color: @accent_color;
}

button.kc-link-button:hover {
    text-decoration: underline;
    background: none;
}

.kc-message.kc-first {
    margin-top: 12px;
}

.kc-author {
    font-weight: 700;
}

.kc-name-link:hover {
    text-decoration-line: underline;
}

/* A name in a sentence of Discord's own looks as the rest of it. */
.kc-system link {
    color: inherit;
    text-decoration-line: none;
}

.kc-system link:hover {
    text-decoration-line: underline;
}

.kc-channel-start {
    margin: 32px 16px 8px 16px;
}

.kc-channel-start-title {
    font-size: 1.8em;
    font-weight: 800;
}

.kc-gutter-time {
    font-size: 0.66em;
    letter-spacing: -0.2px;
    opacity: 0;
}

.kc-message:hover .kc-gutter-time,
.kc-message.kc-hovered .kc-gutter-time {
    opacity: 0.55;
}

popover.kc-autoscroll.background > contents {
    padding: 0;
    min-width: 0;
    min-height: 0;
    border: 1px solid alpha(@popover_fg_color, 0.35);
    /* Half its size, not "round": a popover is at least twice this wide. */
    border-radius: 16px;
    color: @popover_fg_color;
    background-color: @popover_bg_color;
    box-shadow: none;
}

.kc-toolbar {
    padding: 2px;
    border-radius: 8px;
    background-color: @popover_bg_color;
    box-shadow: 0 1px 4px alpha(black, 0.3);
}

.kc-toolbar button {
    min-width: 28px;
    min-height: 28px;
    padding: 0;
}

.kc-reply {
    font-size: 0.88em;
    opacity: 0.75;
}

.kc-tag {
    padding: 0 4px;
    border-radius: 4px;
    font-size: 0.68em;
    font-weight: 700;
    color: white;
    background-color: @accent_bg_color;
}

.kc-server-tag {
    padding: 0 4px;
    border-radius: 4px;
    font-size: 0.75em;
    font-weight: 700;
    background-color: alpha(currentColor, 0.1);
}

button.kc-server-tag {
    min-height: 0;
    min-width: 0;
}

.kc-server-card {
    padding: 8px;
}

.kc-embed {
    padding: 8px 12px;
    border-radius: 6px;
    background-color: alpha(@window_fg_color, 0.05);
    border-left: 4px solid alpha(@window_fg_color, 0.25);
}

.kc-invite {
    padding: 12px;
    border-radius: 8px;
    background-color: alpha(@window_fg_color, 0.06);
    margin-top: 4px;
}

.kc-media {
    border-radius: 8px;
}

/* Seen until its still is in, or when it has none. */
.kc-video-frame {
    border-radius: 8px;
    background-color: alpha(@window_fg_color, 0.12);
}

.kc-video-frame .kc-web-video {
    border-radius: 8px;
}

.kc-video-alone { background: black; }
.kc-web-still {
    background-color: black;
}

/* Our controls lie over a picture of any colour, in either theme. */
.kc-web-video .kc-player-bar,
.kc-web-video .kc-player-volume {
    box-shadow: 0 1px 6px alpha(black, 0.3);
}

.kc-mini-player {
    border-radius: 12px;
    background-color: black;
    box-shadow: 0 6px 24px alpha(black, 0.45), 0 0 0 1px alpha(white, 0.12);
}

.kc-update-dot {
    min-width: 8px;
    min-height: 8px;
    border-radius: 999px;
    background-color: @accent_bg_color;
}

.kc-web-video-buttons > button {
    background-color: alpha(black, 0.6);
    color: white;
}

.kc-web-video-buttons > button:hover {
    background-color: alpha(black, 0.8);
}

.kc-media-tag {
    padding: 1px 5px;
    border-radius: 4px;
    font-size: 0.7em;
    font-weight: 800;
    color: white;
    background-color: alpha(black, 0.6);
}

/* The play badge over a video's poster. */
.kc-play-badge {
    min-width: 56px;
    min-height: 56px;
    border-radius: 9999px;
    color: white;
    background-color: alpha(black, 0.6);
}

/* The triangle is drawn centred (play_glyph.rs): no nudge. */
.kc-loader {
    color: @accent_color;
    animation: kc-loader-in 320ms ease-out;
}

/* Unseen at first: what loads quickly never flashes one. */
@keyframes kc-loader-in {
    from { opacity: 0; }
    40% { opacity: 0; }
    to { opacity: 1; }
}

/* Over messages or a video: on a disc, to be seen on anything. */
.kc-loader.kc-loader-over {
    padding: 10px;
    border-radius: 9999px;
    background-color: alpha(black, 0.6);
    color: white;
}

.kc-play-glyph {
    color: white;
}

.kc-file {
    padding: 8px 12px;
    border-radius: 8px;
    background-color: alpha(@window_fg_color, 0.05);
}

/* The name starts where the size below it does. */
.kc-file button.link {
    padding: 0;
    min-height: 0;
}

/* Seen to be a button without the pointer on it. */
.kc-download {
    background-color: alpha(@window_fg_color, 0.1);
}
.kc-download:hover {
    background-color: alpha(@window_fg_color, 0.18);
}
.kc-download:active {
    background-color: alpha(@window_fg_color, 0.26);
}

.kc-reaction {
    padding: 1px 6px;
    min-height: 24px;
    border-radius: 8px;
    font-weight: normal;
    background-color: alpha(@window_fg_color, 0.06);
    box-shadow: inset 0 0 0 1px transparent;
    transition: transform 140ms cubic-bezier(0.3, 1.6, 0.5, 1), background-color 100ms ease, box-shadow 100ms ease;
}
.kc-reaction:checked {
    background-color: alpha(@accent_bg_color, 0.25);
    box-shadow: inset 0 0 0 1px @accent_bg_color;
}
/* It can be clicked: it comes up a little under the pointer, and goes in
   when pressed. Nothing around it moves. */
.kc-reaction:hover {
    background-color: alpha(@window_fg_color, 0.14);
    box-shadow: inset 0 0 0 1px alpha(@window_fg_color, 0.22);
    transform: translateY(-1px) scale(1.06);
}
.kc-reaction:checked:hover {
    background-color: alpha(@accent_bg_color, 0.4);
    box-shadow: inset 0 0 0 1px @accent_bg_color;
}
.kc-reaction:active {
    transform: scale(0.95);
    transition-duration: 50ms;
}

/* Who Reacted: the first faces inside a reaction, overlapping. */
.kc-reaction-faces {
    margin-left: 2px;
}
.kc-reaction-face {
    margin-left: -4px;
    border-radius: 9999px;
    box-shadow: 0 0 0 2px @window_bg_color;
}
.kc-reaction-faces .kc-reaction-face:first-child {
    margin-left: 0;
}
.kc-reactors {
    padding: 2px;
}

/* A preview of a linked message: clickable, so it answers the pointer. */
.kc-message-link:hover {
    background-color: alpha(@window_fg_color, 0.08);
}

/* Code blocks: monospace on a block darker than the chat behind it. */
.kc-codeblock {
    padding: 8px 10px;
    border-radius: 6px;
    background-color: alpha(black, 0.07);
    border: 1px solid alpha(@window_fg_color, 0.08);
}
@media (prefers-color-scheme: dark) {
    .kc-codeblock {
        background-color: alpha(black, 0.30);
    }
}
.kc-code-text {
    font-family: monospace;
    font-size: 0.95em;
}
/* The text viewer. */
textview.kc-text-file, textview.kc-text-file text {
    background: none;
}
textview.kc-text-file.kc-text-source {
    font-family: monospace;
    font-size: 0.95em;
}
.kc-code-language {
    font-size: 0.75em;
    font-weight: bold;
    opacity: 0.55;
}

/* A voice channel's chat button: there while the pointer is on the row. */
.kc-channel-chat {
    min-height: 20px;
    min-width: 20px;
    padding: 0;
    opacity: 0;
}

.kc-channel-row:hover .kc-channel-chat,
.kc-channel-chat:focus-visible {
    opacity: 1;
}

.kc-embed-removable .kc-embed-remove {
    opacity: 0;
    min-width: 24px;
    min-height: 24px;
    padding: 2px;
}

.kc-embed-removable:hover .kc-embed-remove {
    opacity: 1;
}

/* What else is in that corner goes beside the cross, not under it: the
   favourite star, and a playing video's buttons. */
.kc-embed-removable button.kc-gif-star,
.kc-embed-removable .kc-video-corner {
    margin-right: 32px;
}

.kc-sound {
    padding: 6px 10px;
    border-radius: 8px;
}
/* In line with the headings: the grid has gaps of its own. */
.kc-sounds > flowboxchild {
    padding: 0;
}

.kc-stage-header {
    padding: 14px 16px;
}

.kc-stage-person {
    padding: 6px;
    border-radius: 12px;
}

.kc-stage-person.kc-speaking avatar {
    box-shadow: 0 0 0 3px @success_color;
}

.kc-request-bar {
    padding: 12px 14px;
}

.kc-wave {
    padding: 4px 12px 4px 6px;
    border-radius: 8px;
}

.kc-sticker-choice {
    padding: 4px;
    border-radius: 8px;
}

/* An audio file's player: a dark bar in its card, as Discord's. */
.kc-audio {
    padding: 2px 6px;
    border-radius: 6px;
    background-color: alpha(black, 0.3);
    color: white;
}
.kc-audio > scale {
    padding: 8px 4px;
}
.kc-audio > scale > trough {
    min-height: 6px;
    border-radius: 3px;
    background-color: alpha(white, 0.25);
}
.kc-audio > scale > trough > highlight {
    min-height: 6px;
    border-radius: 3px;
}
/* The knob only under the pointer. */
.kc-audio > scale > trough > slider {
    min-width: 12px;
    min-height: 12px;
    margin: -5px;
    opacity: 0;
}
.kc-audio > scale:hover > trough > slider,
.kc-audio > scale:focus-visible > trough > slider {
    opacity: 1;
}

.kc-voice-message {
    padding: 8px 12px 8px 8px;
    border-radius: 24px;
    background-color: alpha(@window_fg_color, 0.06);
}

.kc-recording-dot {
    min-width: 10px;
    min-height: 10px;
    border-radius: 5px;
    background-color: @error_color;
    animation: kc-recording-pulse 1.2s ease-in-out infinite;
}

@keyframes kc-recording-pulse {
    50% { opacity: 0.3; }
}

.kc-poll {
    padding: 12px;
    border-radius: 10px;
    background-color: alpha(@window_fg_color, 0.05);
}

.kc-poll .kc-poll-answer {
    padding: 8px 10px;
    border-radius: 8px;
}

.kc-poll .kc-poll-answer:disabled {
    opacity: 1;
    /* libadwaita dims what is disabled with a filter, not with opacity. */
    filter: none;
}

.kc-poll progressbar trough,
.kc-poll progressbar progress {
    min-height: 6px;
    border-radius: 3px;
}

.kc-poll progressbar.kc-poll-winner progress {
    background-color: @success_bg_color;
}

/* An app's "Game Invitation" (a message that started an Activity). */
.kc-app-invite {
    padding: 16px;
    border-radius: 12px;
    background-color: alpha(@window_fg_color, 0.05);
}

.kc-app-invite-icon {
    border-radius: 12px;
}

.kc-app-invite-play {
    padding: 8px 16px;
    border-radius: 8px;
    font-weight: bold;
    color: #1e1f22;
    background-color: #ffffff;
}

.kc-app-invite-play:hover {
    background-color: #e6e6e9;
}

.kc-app-invite-play:disabled {
    filter: none;
    color: alpha(@window_fg_color, 0.5);
    background-color: alpha(@window_fg_color, 0.08);
}

.kc-search-chip {
    border-radius: 999px;
    padding: 0 0 0 10px;
    background-color: alpha(@accent_bg_color, 0.18);
}

.kc-search-chip button {
    min-height: 22px;
    min-width: 22px;
    padding: 0;
}

.kc-search-panel .linked button {
    padding: 4px 2px;
    font-size: 0.8em;
    min-width: 0;
}

.kc-search-result {
    border-radius: 8px;
    padding: 8px;
    background-color: alpha(@window_fg_color, 0.04);
}

.kc-search-result:hover {
    background-color: alpha(@window_fg_color, 0.08);
}

button.kc-post {
    padding: 10px 12px;
    border-radius: 10px;
    font-weight: normal;
    background-color: alpha(@window_fg_color, 0.04);
}

button.kc-post:hover {
    background-color: alpha(@window_fg_color, 0.08);
}

/* Read ones step back, as read channels do. */
button.kc-post:not(.kc-unread) .heading {
    font-weight: 600;
    opacity: 0.85;
}

.kc-post-picture {
    border-radius: 8px;
}

.kc-post-tag {
    padding: 2px 10px;
    min-height: 0;
    border-radius: 999px;
    font-weight: normal;
}

.kc-post-tag-label {
    padding: 1px 8px;
    border-radius: 999px;
    font-size: 0.82em;
    background-color: alpha(@window_fg_color, 0.08);
}

.kc-post-text {
    border-radius: 8px;
    background-color: alpha(@window_fg_color, 0.06);
}

.kc-post-text textview,
.kc-post-text textview text {
    background: none;
}

button.kc-thread-chip {
    padding: 4px 10px;
    min-height: 0;
    font-weight: normal;
    background-color: alpha(@window_fg_color, 0.05);
}

.kc-search-channel {
    font-weight: bold;
}

.kc-composer {
    border-radius: 10px;
    background-color: alpha(@window_fg_color, 0.06);
}

.kc-composer textview,
.kc-composer textview text {
    background: none;
}

/* The scrollbar's minimum length set the composer's minimum height: a
   one-line message sat at the top of a box a line too tall. A short
   minimum lets the box follow the text; long messages still scroll. */
.kc-composer scrollbar.vertical slider {
    min-height: 12px;
}

.kc-composer scrollbar.vertical,
.kc-composer scrollbar.vertical range,
.kc-composer scrollbar.vertical trough {
    min-height: 0;
    padding-top: 0;
    padding-bottom: 0;
    margin-top: 0;
    margin-bottom: 0;
}

/* Typing unseen: the bar's eye button in the accent colour, so the
   setting is noticeable. */
.kc-typing-hidden {
    color: @accent_color;
}

/* A paragraph field in an app's form: drawn like the entries beside it. */
scrolledwindow.kc-form-text {
    border-radius: 9px;
    background-color: alpha(currentColor, 0.1);
}

scrolledwindow.kc-form-text textview,
scrolledwindow.kc-form-text textview > text {
    background: none;
}

scrolledwindow.kc-form-text:focus-within {
    outline: 2px solid alpha(@accent_color, 0.5);
    outline-offset: -2px;
}

/* Room between a slider's handle and the value beside it, which touched at
   the top of the scale. */
.kc-setting-slider > value {
    margin-left: 18px;
}

/* The note on someone's profile: a paragraph box. */
textview.kc-note {
    border-radius: 6px;
    background-color: alpha(currentColor, 0.08);
}

textview.kc-note > text {
    background-color: transparent;
}

textview.kc-note:focus-within {
    outline: 2px solid alpha(@accent_color, 0.5);
    outline-offset: -2px;
}

/* Windows' frosted glass fills the window to its edge, and Windows rounds
   the corners (see platform/windows/glass.rs). The shadow stays in the style:
   it falls outside the window, and GTK would work out the size with the old
   one when the glass goes. */
window.kc-glass.csd {
    border-radius: 0;
    outline: none;
}

/* Notices at the top of the window. */
.kc-notice {
    background-color: mix(@window_bg_color, @window_fg_color, 0.16);
    border-radius: 999px;
    padding: 4px 6px 4px 18px;
    /* A revealer clips to its child: room for the shadow on every side. */
    margin: 6px 12px 10px 12px;
    box-shadow: 0 2px 8px alpha(black, 0.35);
}

/* App buttons: Discord's green "success" style; section thumbnails. */
button.kc-success {
    background-color: #248046;
    color: white;
}
button.kc-success:hover {
    background-color: #1a6334;
}
image.kc-thumbnail {
    border-radius: 8px;
}

/* Message text with emoji images (a text view) reads like the labels. */
.kc-rich,
.kc-rich text {
    background: none;
}

.kc-standard-emoji label {
    font-size: 1.45em;
}

/* The incoming call card: a pulsing ring round the caller, and Discord's
   red and green buttons.
   The rings are 49%, not quite round: of a full circle GTK 4.22 draws the
   pieces over each other, which showed as four lines across it. */
@keyframes kc-ring-pulse {
    from { box-shadow: 0 0 0 0 alpha(@success_bg_color, 0.7); }
    to { box-shadow: 0 0 0 18px alpha(@success_bg_color, 0); }
}

.kc-ringing {
    border-radius: 49%;
    animation: kc-ring-pulse 1.4s ease-out infinite;
}

/* In a banner, which has less room around it. */
@keyframes kc-ring-pulse-small {
    from { box-shadow: 0 0 0 0 alpha(@success_bg_color, 0.7); }
    to { box-shadow: 0 0 0 9px alpha(@success_bg_color, 0); }
}
.kc-ringing-small { animation-name: kc-ring-pulse-small; }
button.kc-call-switch { padding: 6px 16px; }

.kc-call-decline,
.kc-call-accept {
    min-width: 72px;
    min-height: 44px;
    border-radius: 10px;
    color: white;
}

.kc-call-decline { background-color: @error_bg_color; }
.kc-call-accept { background-color: @success_bg_color; }

/* Someone rung in a call: their picture, grayer, and rings going out from
   it until they answer. */
@keyframes kc-rung-pulse {
    0%   { box-shadow: 0 0 0 0 alpha(@window_fg_color, 0.55), 0 0 0 0 alpha(@window_fg_color, 0.35); }
    60%  { box-shadow: 0 0 0 8px alpha(@window_fg_color, 0.18), 0 0 0 14px alpha(@window_fg_color, 0.1); }
    100% { box-shadow: 0 0 0 11px alpha(@window_fg_color, 0), 0 0 0 20px alpha(@window_fg_color, 0); }
}
.kc-rung-pulse {
    border-radius: 49%;
    animation: kc-rung-pulse 1.5s ease-out infinite;
}
.kc-rung avatar {
    filter: grayscale(0.7) opacity(0.55);
}

/* A call with nothing to watch: only the pictures. The padding is room for
   the rings. */
.kc-call-faces {
    padding: 20px;
}
.kc-call-faces > flowboxchild {
    padding: 0;
    background: none;
}
.kc-call-face avatar {
    transition: box-shadow 120ms ease;
}
.kc-call-face.kc-speaking avatar {
    box-shadow: 0 0 0 3px @window_bg_color, 0 0 0 6px @success_bg_color;
}
.kc-call-face.kc-soundboard avatar {
    box-shadow: 0 0 0 3px @window_bg_color, 0 0 0 6px #5865f2;
}
.kc-call-face-badge {
    min-width: 12px;
    min-height: 26px;
    padding: 0 7px;
    border-radius: 9999px;
    color: white;
    background-color: @error_bg_color;
    box-shadow: 0 0 0 3px @window_bg_color;
}

/* Over a call you are alone in. */
button.kc-ring-button {
    padding: 6px 14px;
    margin-bottom: 10px;
    border-radius: 999px;
    font-weight: normal;
    background-color: alpha(@window_fg_color, 0.08);
}
button.kc-ring-button:hover {
    background-color: alpha(@window_fg_color, 0.16);
}
button.kc-ring-button:active {
    background-color: alpha(@window_fg_color, 0.22);
}
.kc-ring-phone {
    color: @success_color;
}

.kc-composer-bar {
    padding: 6px 12px;
    border-radius: 10px 10px 0 0;
    font-size: 0.88em;
    background-color: alpha(@window_fg_color, 0.1);
}

/* When a bar (reply/edit context or the upload tray) sits above the composer,
   square the composer's top corners so the two join into one rounded box. */
.kc-composer.kc-attached {
    border-top-left-radius: 0;
    border-top-right-radius: 0;
}

.kc-jumbo {
    font-size: 2.6em;
}

.kc-system {
    opacity: 0.75;
}

.kc-divider {
    font-size: 0.75em;
    font-weight: 700;
    opacity: 0.55;
}

/* A message is not typed in: no text cursor stays where it was clicked. */
/* How far reading the favourites' captions is, over the foot of the grid. */
.kc-gif-reading {
    margin: 6px;
    padding: 8px 12px;
    border-radius: 10px;
    background-color: @popover_bg_color;
    box-shadow: 0 1px 6px alpha(black, 0.4);
}
.kc-gif-pause {
    min-width: 26px;
    min-height: 26px;
    padding: 0;
    background-color: alpha(@window_fg_color, 0.1);
}
.kc-gif-pause:hover {
    background-color: alpha(@window_fg_color, 0.18);
}
.kc-gif-pause:checked {
    background-color: @accent_bg_color;
    color: @accent_fg_color;
}
/* A text view puts a picture's bottom on the text's baseline, and the line
   grew by what was taller than its letters. This one reaches under the
   baseline as far as letters do. */
.kc-inline-emoji {
    -gtk-icon-size: 1.25em;
    margin-bottom: -0.28em;
}
.kc-message-text {
    caret-color: transparent;
}
label.kc-message-text {
    /* Changes nothing (it is always on), but something has to be set here: a
       label whose style sets nothing writes a selection's highlight into its
       own markup, where it stays for good (GTK 4.24). */
    font-feature-settings: "kern" 1;
}

.kc-shader-bar {
    background-color: mix(@window_bg_color, @window_fg_color, 0.16);
    border-radius: 0 0 12px 12px;
    /* As high as the title it lies over. */
    padding: 11px 16px;
}

.kc-new-line separator {
    background-color: #f23f43;
    opacity: 0.8;
}

.kc-new-line .kc-divider {
    color: #f23f43;
    opacity: 1;
}

.kc-new-tag {
    padding: 1px 5px;
    border-radius: 4px;
    font-size: 0.65em;
    font-weight: 800;
    color: white;
    background-color: #f23f43;
}

.kc-new-bar {
    margin: 0 12px;
    border-radius: 0 0 8px 8px;
    color: white;
    background-color: #5865f2;
    box-shadow: 0 1px 4px alpha(black, 0.3);
}

.kc-new-bar button {
    min-height: 26px;
    padding: 0 12px;
    border-radius: 0 0 8px 8px;
    color: white;
    font-size: 0.87em;
    font-weight: 600;
}

.kc-account-menu > separator {
    margin: 4px 0;
}

.kc-userbar {
    background-color: alpha(black, 0.12);
}

.kc-userbar .kc-status-dot {
    min-width: 12px;
    min-height: 12px;
}

/* Compact controls, as in Discord, so the name gets the room. */
.kc-userbar button.image-button {
    min-width: 28px;
    min-height: 28px;
    padding: 2px;
}

.kc-userbar menubutton > button {
    padding: 2px 4px;
}

/* Right-click context menu. */
/* Right-click menus: rows with a dim icon, grouped by thin dividers,
   destructive ones in red at the end. */
.kc-menu {
    padding: 6px;
    min-width: 232px;
}

.kc-menu button {
    padding: 6px 10px;
    min-height: 0;
    border-radius: 8px;
}

.kc-menu button label {
    margin: 0;
}

.kc-menu-icon {
    color: alpha(currentColor, 0.65);
}

.kc-menu button:hover .kc-menu-icon,
.kc-menu button:focus-visible .kc-menu-icon {
    color: currentColor;
}

.kc-menu button.kc-danger label,
.kc-menu button.kc-danger .kc-menu-icon {
    color: @error_color;
}

.kc-menu button.kc-danger:hover {
    background-color: alpha(@error_color, 0.12);
}

.kc-menu button:focus-visible {
    outline: 2px solid alpha(@accent_color, 0.8);
    outline-offset: -2px;
}

/* An item whose own menu is open beside it. */
.kc-menu button.kc-open {
    background-color: alpha(currentColor, 0.1);
}

.kc-menu-check,
.kc-menu-check check {
    margin: 0;
    padding: 0;
    min-height: 16px;
    min-width: 16px;
}

/* A volume in a menu: icon, slider, value, on one line. */
.kc-menu-slider {
    padding: 2px 10px;
}

.kc-menu-slider scale {
    padding: 4px 0;
}

.kc-menu-value {
    color: alpha(currentColor, 0.7);
}

/* Menus pop in from where they were opened (off with Animations). */
popover.kc-popmenu > contents {
    animation: kc-menu-in 140ms cubic-bezier(0.2, 0.8, 0.2, 1);
}
@keyframes kc-menu-in {
    from { opacity: 0; transform: scale(0.96); }
    to { opacity: 1; transform: none; }
}

/* A friend picked in the group DM picker. */
button.kc-chip {
    padding: 2px 8px;
    min-height: 0;
}

button.kc-dm-create {
    min-width: 22px;
    min-height: 22px;
    padding: 0;
    margin-right: 4px;
}

/* A DM row's close button: there only while the row is hovered. */
button.kc-dm-close {
    min-width: 24px;
    min-height: 24px;
    padding: 0;
    opacity: 0;
    color: @window_fg_color;
    background-color: alpha(@window_fg_color, 0.14);
}

button.kc-dm-close image {
    -gtk-icon-size: 14px;
}

.kc-dm-row:hover button.kc-dm-close,
button.kc-dm-close:focus-visible {
    opacity: 1;
}

.kc-dm-row:hover button.kc-dm-close:hover {
    color: @error_fg_color;
    background-color: @error_bg_color;
}

/* What moves the count over for it. */
.kc-dm-close-room {
    min-width: 0;
}
.kc-dm-row:hover .kc-dm-close-room {
    min-width: 32px;
}

.kc-dm-row:hover label.kc-channel-name,
.kc-channel:hover label.kc-channel-name {
    opacity: 1;
}

/* Jump to the latest: drops out of sight once used. */
.kc-present.kc-away {
    opacity: 0;
    transform: translateY(26px) scale(0.6);
}

/* Cards: people, chats and the like. Each has a faint ground of its own, a
   brighter one under the pointer, and the brightest when open. A card never
   changes its size: nothing around it moves. */
.kc-dm-row {
    margin-bottom: 3px;
}
.kc-dm-row > button.kc-channel {
    border-radius: 10px;
    padding: 5px 8px;
}
.kc-dm-row > button.kc-channel:not(.kc-selected) {
    background-color: alpha(@window_fg_color, 0.035);
}
.kc-dm-row:hover > button.kc-channel:not(.kc-selected) {
    background-color: alpha(@window_fg_color, 0.075);
}
.kc-dm-row > button.kc-channel.kc-selected,
.kc-dm-row > button.kc-channel:not(.kc-selected):active {
    background-color: alpha(@window_fg_color, 0.13);
}
/* Not shown: tells `chat_select` the theme's colour. */
.kc-selected-color {
    color: var(--accent-bg-color);
}
/* The member list: the same cards. All equally high, with a status under the
   name or without (which the room left for those to come counts on too). */
button.kc-member {
    border-radius: 10px;
    padding: 4px 8px;
    background-color: alpha(@window_fg_color, 0.035);
}
button.kc-member > box {
    min-height: 2.75em;
}
button.kc-member:hover {
    background-color: alpha(@window_fg_color, 0.075);
}
button.kc-member:active {
    background-color: alpha(@window_fg_color, 0.13);
}
/* Offline: the person is faint, their card is as the others. */
button.kc-member.kc-muted {
    opacity: 1;
}
button.kc-member.kc-muted > box {
    opacity: 0.45;
}
/* How many are online and how many there are, above the member list: sunk, as
   Friends and Message Requests are above the chats. */
.kc-member-count {
    border-radius: 10px;
    padding: 6px 10px 8px;
    background-color: alpha(black, 0.16);
}
.kc-member-count-number {
    font-weight: 700;
}
/* On no picture: nothing to cut out of. */
.kc-member-count .kc-status-dot {
    box-shadow: none;
}
/* Places above the chats (Friends, Message Requests): sunk rather than
   raised, to be told from people. */
button.kc-channel.kc-place {
    margin-bottom: 3px;
    border-radius: 10px;
}
button.kc-channel.kc-place:not(.kc-selected) {
    background-color: alpha(black, 0.16);
}
button.kc-channel.kc-place:not(.kc-selected):hover {
    background-color: alpha(@window_fg_color, 0.075);
}
button.kc-channel.kc-place.kc-selected {
    background-color: alpha(@window_fg_color, 0.13);
}
/* The search box under them. */
.kc-place-search {
    margin-bottom: 3px;
    border-radius: 10px;
    min-height: 38px;
    background-color: alpha(black, 0.16);
}
list.boxed-list-separate.kc-cards > row {
    margin-bottom: 5px;
    border-radius: 10px;
    background-color: alpha(@window_fg_color, 0.045);
    box-shadow: none;
}
list.boxed-list-separate.kc-cards > row.activatable:hover {
    background-color: alpha(@window_fg_color, 0.085);
}

.kc-menu-sep {
    margin: 4px 6px;
    opacity: 0.5;
}

/* The favourite star over a GIF (picker tile or chat message). Hidden until
   the GIF is hovered, so it stays subtle; a favourited star (filled) stays
   faintly visible so you can tell at a glance. */
button.kc-gif-star {
    min-width: 24px;
    min-height: 24px;
    padding: 2px;
    opacity: 0;
    transition: opacity 120ms ease;
}

button.kc-gif-star image {
    -gtk-icon-size: 14px;
}

overlay:hover > button.kc-gif-star,
button.kc-gif-star:focus-visible,
button.kc-gif-star.kc-favorited {
    opacity: 1;
}

button.kc-gif-star.kc-favorited image {
    color: #f0b232;
}

/* A role's colour, before its name. */
.kc-role-dot {
    min-width: 12px;
    min-height: 12px;
    border-radius: 999px;
    background-color: alpha(@window_fg_color, 0.35);
}

/* Server mute and deafen: set by a moderator, shown red as Discord does. */
image.kc-server-muted {
    color: @error_color;
    opacity: 1;
}

.kc-guild-menu {
    padding: 0 8px;
}
.kc-guild-menu > button {
    padding-top: 2px;
    padding-bottom: 2px;
}

/* In DMs it is a title without a menu, which GTK disables: not greyed. */
.kc-guild-menu > button:disabled {
    filter: none;
    opacity: 1;
    color: inherit;
}

.kc-guild-menu image {
    opacity: 0.6;
}

.kc-video {
    border-radius: 8px;
    background-color: black;
    transition: outline-color 120ms ease;
    outline: 3px solid transparent;
}

/* A tile of the call: a person or a stream. */
.kc-tile {
    border-radius: 10px;
    background-color: alpha(@window_fg_color, 0.07);
    outline: 2px solid transparent;
    outline-offset: -2px;
    transition: outline-color 120ms ease;
}

.kc-tile.kc-tile-dark {
    background-color: black;
}

.kc-tile.kc-speaking {
    outline-color: @success_bg_color;
}

/* Out from under the call's controls. */
.kc-members-toggle.kc-lifted {
    transform: translateY(-64px);
}
.kc-tile-name {
    padding: 2px 8px;
    border-radius: 6px;
    font-size: 0.85em;
    color: white;
    background-color: alpha(black, 0.6);
}

.kc-tile-caption {
    font-size: 0.9em;
    opacity: 0.7;
}

.kc-tile-dark .kc-tile-caption {
    color: white;
}

/* Controls on a tile show while the pointer is over it; on the enlarged
   tile they stay. */
.kc-tile-controls {
    opacity: 0;
    transition: opacity 120ms ease;
}

.kc-tile:hover .kc-tile-controls,
.kc-tile-controls.kc-shown {
    opacity: 1;
}

.kc-tile-controls button,
.kc-members-toggle {
    min-height: 26px;
    min-width: 26px;
    padding: 2px 8px;
    border-radius: 8px;
    color: white;
    background-color: alpha(black, 0.6);
}

.kc-tile-controls button:hover,
.kc-members-toggle:hover {
    background-color: alpha(black, 0.8);
}

.kc-members-toggle {
    border-radius: 999px;
    padding: 2px 10px;
}

.kc-popout {
    background-color: black;
}

.kc-popout:hover .kc-tile-controls {
    opacity: 1;
}

/* What a video is made of, over its picture. */
.kc-video-info {
    padding: 6px 10px;
    border-radius: 8px;
    font-family: monospace;
    font-size: 0.8em;
    color: white;
    background-color: alpha(black, 0.72);
}

/* In the corner the controls appear in: up top until the pointer comes
   over the video, then below the controls. */
.kc-video-info-yields {
    transition: margin 120ms ease;
}

.kc-tile:hover .kc-video-info-yields,
.kc-popout:hover .kc-video-info-yields {
    margin-top: 34px;
}

/* Profile card: an opaque surface so the ring around the avatar, in the
   same colour, cuts cleanly into the banner. */
.kc-profile-window {
    --kc-card: mix(@window_bg_color, @window_fg_color, 0.07);
    background-color: @window_bg_color;
    border-radius: 16px;
    box-shadow: 0 2px 14px alpha(black, 0.4);
}

/* The window is drawn by what is in it: a frame sticks out of it. */
dialog.kc-profile sheet {
    background: none;
    box-shadow: none;
    outline: none;
    border-radius: 0;
}

.kc-profile-card {
    background-color: var(--kc-card);
    border-radius: 16px 16px 0 0;
}

/* In the colours its owner picked. */
.kc-profile-tinted button.suggested-action {
    background: var(--kc-button);
    color: white;
}
.kc-profile-tinted button.suggested-action:hover {
    background: color-mix(in srgb, var(--kc-button) 90%, var(--kc-press));
}
.kc-profile-tinted button.suggested-action:active {
    background: color-mix(in srgb, var(--kc-button) 80%, var(--kc-press));
}

.kc-profile-avatar {
    border-radius: 9999px;
    box-shadow: 0 0 0 6px var(--kc-card);
}

/* A picture with nothing in some places has the card behind it, not the
   banner, which Discord cuts out there. */
.kc-profile-avatar {
    background: var(--kc-card);
}

.kc-profile-heading {
    font-weight: bold;
    font-size: 0.85em;
    opacity: 0.75;
}

/* A Discord-sized presence dot on the profile avatar, ringed in the card
   colour where it overlaps the avatar's edge. */
.kc-profile-status .kc-status-dot {
    min-width: 24px;
    min-height: 24px;
    border-radius: 16px;
    margin: 0 5px 5px 0;
    box-shadow: 0 0 0 6px var(--kc-card);
}

/* On a phone: a phone the size of that dot, not a squashed square. */
.kc-profile-status .kc-status-dot.kc-status-mobile {
    min-width: 16px;
    min-height: 24px;
    padding: 4px 4px 7px 4px;
    border-radius: 5px;
}
.kc-profile-status .kc-phone-screen {
    border-radius: 2px;
    background-color: var(--kc-card);
}

.kc-status-bubble {
    background-color: color-mix(in srgb, var(--kc-card) 92%, currentColor);
    border-radius: 10px;
    padding: 5px 10px;
    box-shadow: 0 1px 4px alpha(black, 0.35);
}

.kc-profile-tabs {
    font-size: 0.85em;
}

/* The mutual tabs: three titles in a narrow column. */
.kc-mutual-tabs {
    font-size: 0.8em;
    padding-left: 0;
    padding-right: 0;
}

.kc-mutual-tabs indicatorbin {
    padding-left: 2px;
    padding-right: 2px;
}

.kc-mutual-tabs indicatorbin > label {
    padding: 0 6px;
}

.kc-recent {
    padding: 10px;
}

.kc-board-tag {
    padding: 2px 8px;
    border-radius: 6px;
    background-color: alpha(currentColor, 0.1);
}

.kc-recent-picture {
    border-radius: 8px;
    background-color: alpha(currentColor, 0.08);
}

.kc-profile-row {
    padding: 6px 8px;
    border-radius: 8px;
}

.kc-preview {
    border-radius: 12px;
    background-color: black;
}

/* The input sensitivity slider: its track is the level meter drawn
   under it, so the trough itself is see-through. */
.kc-sensitivity trough,
.kc-sensitivity highlight {
    background: none;
    box-shadow: none;
}

.kc-meter block {
    min-width: 4px;
    min-height: 26px;
    margin: 0 1px;
    border-radius: 2px;
}

.kc-meter block.filled {
    background-color: @success_bg_color;
}

.kc-meter block.empty {
    background-color: alpha(currentColor, 0.15);
}

.kc-watch {
    min-height: 0;
    padding: 2px 10px;
    font-size: 0.85em;
}

/* A Go Live preview: beside a LIVE row, and behind an unwatched stream tile. */
.kc-stream-preview > contents {
    padding: 6px;
}
.kc-stream-preview-frame {
    border-radius: 6px;
    background-color: black;
}
/* Who is watching a stream: overlapping faces, each ringed so the one
   under it stays readable. */
.kc-viewers avatar,
.kc-viewers-more {
    border-radius: 9999px;
    box-shadow: 0 0 0 2px rgba(0, 0, 0, 0.75);
}
.kc-viewers-more {
    background-color: rgba(0, 0, 0, 0.7);
    color: white;
    font-size: 0.72em;
    font-weight: 700;
}

.kc-stream-still {
    opacity: 0.45;
}

.kc-voice-row avatar {
    transition: box-shadow 120ms ease;
}

.kc-voice-row .kc-voice-name {
    opacity: 0.6;
}

/* Someone in a voice channel: lit under the pointer as the channels are (and
   moving as they do: see `motion`). */
.kc-voice-row {
    padding: 2px 8px;
    border-radius: 6px;
}
.kc-voice-row:hover {
    background-color: alpha(@window_fg_color, 0.07);
}
.kc-voice-row:active {
    background-color: alpha(@window_fg_color, 0.12);
}

.kc-voice-row.kc-speaking avatar {
    box-shadow: 0 0 0 2px @success_bg_color;
}

/* Your own avatar in the user bar: green while you talk, blurple while
   your soundboard sound plays. */
/* The buttons beside the account and those of the voice panel: always seen
   as buttons, brighter under the pointer, in colour while on. */
button.kc-tray {
    border-radius: 8px;
    background-color: alpha(currentColor, 0.08);
}
button.kc-tray:hover {
    background-color: alpha(currentColor, 0.2);
}
button.kc-tray:active {
    background-color: alpha(currentColor, 0.28);
}
button.kc-tray:checked {
    color: @success_color;
    background-color: alpha(@success_bg_color, 0.25);
}
button.kc-tray:checked:hover {
    background-color: alpha(@success_bg_color, 0.4);
}
button.kc-tray.kc-tray-off:checked {
    color: @error_color;
    background-color: alpha(@error_bg_color, 0.25);
}
button.kc-tray.kc-tray-off:checked:hover {
    background-color: alpha(@error_bg_color, 0.4);
}
.kc-user-ring {
    border: 3px solid transparent;
    border-radius: 9999px;
    transition: border-color 120ms ease;
}
/* Connecting or logging in: an arc going round where the talking ring
   goes (it stands still with Animations off). */
.kc-user-slot.kc-connecting .kc-user-ring {
    border-color: alpha(@accent_bg_color, 0.3);
    border-top-color: @accent_bg_color;
    animation: kc-spin 900ms linear infinite;
}
@keyframes kc-spin {
    to { transform: rotate(360deg); }
}
.kc-account-spinner {
    min-width: 14px;
    min-height: 14px;
}

.kc-user-slot.kc-speaking .kc-user-ring {
    border-color: @success_bg_color;
}
.kc-user-slot.kc-soundboard .kc-user-ring {
    border-color: #5865f2;
}

/* Playing a soundboard sound: a blurple ring, and the sound's emoji
   popping up over the avatar. */
.kc-voice-row.kc-soundboard avatar,
.kc-stage-person.kc-soundboard avatar {
    box-shadow: 0 0 0 2px #5865f2;
}
.kc-tile.kc-soundboard {
    outline-color: #5865f2;
}
.kc-soundboard-emoji > contents {
    background: none;
    box-shadow: none;
    border: none;
    padding: 0;
    animation: kc-soundboard-pop 260ms ease-out;
}
.kc-soundboard-on-card {
    animation: kc-soundboard-pop 260ms ease-out;
    font-size: 2.6em;
}
.kc-soundboard-emoji-text {
    font-size: 1.6em;
}
@keyframes kc-soundboard-pop {
    from { opacity: 0; transform: translateY(8px) scale(0.6); }
    to { opacity: 1; transform: none; }
}

.kc-voice-row:hover .kc-voice-name,
.kc-voice-row.kc-speaking .kc-voice-name {
    opacity: 1;
}

.kc-picker-emoji {
    padding: 2px;
    min-width: 36px;
    min-height: 36px;
}

.kc-profile-banner {
    min-height: 60px;
    border-radius: 8px 8px 0 0;
    background-color: @accent_bg_color;
}

/* The in-window media viewer (media_overlay.rs): light on a dark scrim
   in every theme, the window behind dimmed and slightly blurred. */
.kc-media-viewer {
    color: white;
}
.kc-media-scrim {
    background-color: alpha(black, 0.82);
}
.kc-media-behind {
    filter: blur(3px);
}
.kc-media-owner .kc-media-time {
    color: alpha(white, 0.7);
}
.kc-media-pill {
    padding: 4px;
    border-radius: 9999px;
    background-color: alpha(#1e1f22, 0.92);
    box-shadow: 0 2px 10px alpha(black, 0.35);
}
.kc-media-pill button {
    min-width: 34px;
    min-height: 34px;
    padding: 0;
    border-radius: 9999px;
    color: alpha(white, 0.85);
}
.kc-media-pill button:hover {
    color: white;
    background-color: alpha(white, 0.1);
}
.kc-media-pill button:disabled {
    color: alpha(white, 0.3);
}
.kc-media-pill separator {
    background-color: alpha(white, 0.15);
}
.kc-media-nav {
    min-width: 44px;
    min-height: 44px;
    color: white;
    background-color: alpha(#1e1f22, 0.85);
    opacity: 0;
    transition: opacity 150ms ease;
}
.kc-media-viewer.kc-media-active .kc-media-nav,
.kc-media-nav:hover,
.kc-media-nav:focus-visible {
    opacity: 1;
}
.kc-media-nav:hover {
    background-color: alpha(#2b2d31, 0.95);
}
.kc-media-counter {
    padding: 3px 12px;
    border-radius: 9999px;
    background-color: alpha(black, 0.6);
    font-size: 0.9em;
}
/* A spoiler's cover keeps the media's rounded corners. */
.kc-spoiler-cover {
    border-radius: 8px;
}
/* Several pictures as one: rounded outside, nearly square between them. */
.kc-mosaic {
    border-radius: 8px;
}
.kc-mosaic .kc-media,
.kc-mosaic .kc-spoiler-cover {
    border-radius: 3px;
}
.kc-media-video {
    border-radius: 8px;
    background-color: black;
}
"#;

/// Installs the stylesheet for the default display. Safe to call once GTK
/// has been initialised.
pub fn install() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    // KUBECORD_SQUARE_BUTTONS: to see them elsewhere.
    if cfg!(windows) || std::env::var_os("KUBECORD_SQUARE_BUTTONS").is_some() {
        provider.load_from_string(&format!("{CSS}{SQUARE_WINDOW_BUTTONS}"));
    } else {
        provider.load_from_string(CSS);
    }
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

#[cfg(test)]
mod phone_tests {
    use super::*;

    /// The CSS block for `selector`, if the stylesheet has one.
    fn block(selector: &str) -> Option<&'static str> {
        let start = CSS.find(&format!("{selector} {{"))?;
        let body = &CSS[start..];
        Some(&body[..body.find('}')? + 1])
    }

    /// The phone shown for people on mobile, at the size settled on (7×10
    /// screen, 2 px border, 3 px chin): bigger than this looked like a
    /// slab beside a 10 px dot, smaller unreadable.
    #[test]
    fn the_small_phone_keeps_its_settled_size() {
        let phone = block(".kc-status-dot.kc-status-mobile").expect("the phone's rule");
        assert!(phone.contains("min-width: 7px;"), "{phone}");
        assert!(phone.contains("min-height: 10px;"), "{phone}");
        assert!(phone.contains("padding: 2px 2px 3px 2px;"), "{phone}");
        // A phone shape (rounded rectangle), not a circle like the dot.
        assert!(phone.contains("border-radius: 2px;"), "{phone}");
    }

    #[test]
    fn the_phone_screen_is_barely_rounded() {
        let screen = block(".kc-phone-screen").expect("the screen's rule");
        assert!(screen.contains("border-radius: 1px;"), "{screen}");
    }
}
