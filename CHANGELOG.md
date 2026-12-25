# Changelog

Written by hand for people using Solferry. Each release's section becomes its GitHub release notes.

## Unreleased

### Added

- Copy an image and press a device's clipboard button to send it. It arrives like any other file you send, and the other device's clipboard is left alone. Works on desktop and Android.
- Offers list the first three files and folders by name, with how many more there are. From a paired device, photos among them show a small picture, a single photo shows larger, and Android shows it in the notification too. Unpaired devices only ever show names.
- History shows transfers while they run, at the top with how far they are, and you can cancel them from there.

### Changed

- Commands like `solferry devices` no longer take four seconds when a paired device is off.
- With its window closed, the desktop app no longer scans the whole network for nearby devices every 20 seconds. It scans again as soon as you open the window or the popover.
- On desktop, picking hundreds of files no longer makes the Send window slow. Lists of more than eight files scroll on their own, so your devices and the Send button stay in view.
- Folders with thousands of small files arrive several times faster when the devices are on different networks. Only the receiving device needs the update.

### Fixed

- Sharing a large folder through a link works however many files it holds. Before, it failed above roughly 1,000 files, or fewer where the system allows less, and blamed the path or the disk. A file that is changed, replaced or deleted while the link is up now fails to download until you share it again.
- When the receiving device stops just as finished files move into place, sending them again completes the transfer without delivering those files twice. Before, each one that was already there arrived again as "name (1)". A file you moved, changed or deleted in between is sent again, and yours is left alone.
- Changing a setting while files arrive no longer loses track of what had just arrived. Before, up to a few megabytes of each file, or a large part of a small transfer, could be sent again.
- On Windows, sending a folder again after an interruption continues where it stopped also when files in it had just been changed. Before, it could start over and leave second copies of what had already arrived.
- A transfer that loses its connection keeps trying for five minutes after it last moved, however long it has been running, and the receiving device takes it back without asking again. Before, a transfer that had run for over five minutes gave up at the first drop, the receiver showed it as failed, and someone had to accept it again.
- Sending the same files to several devices at once keeps the sends apart: each shows its own progress, cancelling one leaves the others running, and history lists them all. Before, they were treated as one.
- Files with the same name from different folders can be sent together. The second arrives as "report (1).pdf". Before, the other device refused everything.
- A file name that other devices can't take, such as one with a question mark in it, is reported before anything is sent, with the name of the file. Before, the other device refused everything as unsafe.
- `solferry send .` and `solferry send ..` work.
- Choosing a link to a file or folder sends what it points to. Before, a link to a file was left out without a message.
- Forgetting or blocking a device stops a queued send that is already on its way to it. Before, it was listed as cancelled while the files kept going.
- On a Mac, HEIC photos with the same name from different folders each arrive as their own JPEG. Before, one could replace another, or the other device refused everything.
- On Windows, looking for devices on the network no longer misses some of them when another computer there turns the question down.
- On macOS and Windows, files a browser sends through a link are marked as downloaded, so the system warns before an app among them first runs.
- Cancelling a send while it waits to reconnect stops it at once. Before, it kept trying for up to five minutes.
- A phone you leave and open again within a few seconds shows as online on your other devices again. Before, it could stay offline there for as long as both apps were open.
- `solferry send --queue` to a device that is off queues the files after about 12 seconds. Before, it took 30.
- Sends queued or taken back on the command line reach a running `solferry receive` or desktop app. Before, the running one could forget a new send, or deliver one you had cancelled.
- `solferry receive` keeps delivering queued sends after a relay's token changes. Before, it stopped until you restarted it.
- `solferry receive --once` waits for a file to come in. Before, it also ended after delivering a queued send.
- `solferry queue --cancel` with an id that fits several sends changes nothing and says so. Before, it cancelled the first one.
- `solferry link` leaves out control characters in text a browser sends, which could change how your terminal looks.
- `--json` keeps printing events when the program reading them falls behind.
- Two browsers sending a file with the same name through a link at the same time both arrive whole. Before, their contents could mix or one could replace the other.
- Stopping a link, or closing the browser, in the middle of an upload no longer leaves a hidden part of the file in the download folder.
- On phones, a file a browser is still uploading no longer breaks when another file finishes arriving first.
- On Android, receiving a file whose name is already in Downloads/Solferry more than 31 times no longer crashes the app, then and on every start after. It is saved with the time in its name.
- On Android, sharing a file from an app that fails to answer questions about it no longer crashes Solferry.
- On Android, changing the language or appearance keeps the files you were about to send and the tab you were on, and files you already sent no longer come back, also when you reopen the app from the recent apps.
- On Android, a send that couldn't be queued no longer breaks an earlier queued send of the same file.
- On Android, questions left in the notifications after the app was closed go away when it starts again.
- On desktop, clicking inside a sheet no longer closes it. Picking a device, taking a file off the list or clicking into the text field could close the Send window and drop the files, and clicking the code of a pairing request declined it.
- On desktop, settings changed right after each other are all kept. Before, removing two relays in a row could bring the first one back, and a switch could jump back.
- On desktop, a setting or a block that can't be saved says so.
- On desktop, an incoming offer or pairing request no longer closes the window where you are writing a text.
- On desktop, Escape closes the pairing request or link in front. Before, it cleared the files you were about to send behind it, or did nothing while you were writing a text.
- On desktop, blocking a device works when it has already gone away.
- On desktop, double-clicking Send in the text window sends the text once.
- On desktop, a background update download that breaks off says it failed instead of standing still at a percentage.
- On Linux desktops without a tray, closing the window quits Solferry instead of leaving it running out of sight, so it no longer receives or delivers queued files there with the window closed. Running transfers finish first, also when you turned the tray icon off. A tray that starts after Solferry now gets its icon.
- On desktop, a received transfer that finished after its sender disappeared and sent the files again no longer shows as still receiving or reconnecting.
- On phones, a browser link stops when Solferry restarts its connection, such as after a change in the settings. Before, it looked live but what browsers sent didn't show up.
- Updated the JSON library to a version with security fixes.
- On iPhone, a send with a file that can't be opened now stops and says so. Before, the other files went out and the missing one wasn't mentioned.
- On iPhone, photos that can't be loaded from the library are no longer left out without a message.
- On iPhone, a received file could be deleted from a save folder you picked if the app was closed right after moving it there.
- On iPhone, files you open in Solferry before finishing the welcome screens are no longer lost.

## 0.0.6 - 2026-11-30

### Changed

- Sending text to a device now confirms it with a message once it arrives. Before, you only heard back if it failed.
- On macOS, closing the window takes Solferry out of the Dock while it keeps running in the menu bar. With the menu bar icon turned off it stays in the Dock.

### Fixed

- Updated the libraries behind connections and encryption to versions with security fixes.

## 0.0.5 - 2026-11-20

### Added

- While files are sending or arriving, the tray and menu bar icon shows a ring that fills as they go, so you can follow along without opening the window.
- Clicking a finished transfer in History shows its file in Finder, Explorer or your file manager, including files you sent from disk. On Android and iOS, tapping a received transfer opens its first file. Transfers that finished before this update can't be opened.
- Drag files onto a device in the tray or menu bar popover to send them to it right away. Dropping them anywhere else on the popover opens the send sheet with them.

## 0.0.4 - 2026-11-13

### Added

- Solferry shows up in the macOS share menu. Sharing files or photos to it opens the send sheet with them.
- A click on the tray or menu bar icon opens a small popover with your devices. Pick one and choose files, or choose files first. Right-click still shows the menu.
- Dropping files on the Dock icon opens the send sheet with them. On Windows and Linux, files passed to the app when it starts do the same.
- `solferry send -` sends whatever is piped in as one file. `--name` sets its name, otherwise it arrives as stdin.txt, or stdin.bin when it isn't text.
- `solferry send --to last` sends to the device this one last finished sending files to.
- Android has a Quick Settings tile that turns visibility on and off. Long-press it to open Solferry.
- Give your relay a new token without cutting anyone off: `deploy/relay/rotate.sh` prints a new link and keeps the old token working until you run `rotate.sh finish`. Paste the new link on one device and the devices paired with it pick it up the next time they reach it.
- Relay speed limit in Settings, typed in MB/s where 0 means no limit, and `solferry relay limit`, caps how fast files go through a relay. Direct connections are never limited.
- A copy button next to each relay. Relay links show as `https://relay.example.com#••••` so the token stays off screens.
- HEIC photos sent from Android or a Mac to a Linux or Windows device arrive as JPEG, converted on the sending device at full quality with their date, location and orientation kept. Turn it off in Settings under "Convert HEIC photos to JPEG".
- Incoming file notifications have Accept and Decline buttons on Android, macOS and Windows, so you can answer without opening the app. The notification goes away once the offer is answered anywhere, withdrawn or expired. Linux keeps the plain notification.
- Links in received text are underlined and open when you tap or click them. Only links written out with http, https or mailto count, and nothing opens by itself.
- Sending to a paired device that's offline queues the files instead of failing. They go out by themselves when the device is back, and it still asks before taking them. Queued sends show on the home screen with a cancel button and are dropped after 7 days. Delivery needs Solferry running on the sending side; on Android that means the background receiving option, otherwise they go out the next time you open it. The CLI has `send --queue`, `solferry queue`, and `receive` delivers them. HEIC photos queued for a Linux or Windows device are converted to JPEG when they're queued, like any other send.

### Changed

- Devices and offers no longer show a key next to their status.
- `solferry receive --yes` only takes files from paired devices without asking. Unpaired devices are asked as usual, or refused with a line on stderr when there is no terminal to ask on.
- The relay server sets no speed limit of its own unless you set `RELAY_BYTES_PER_SECOND`.
- Adding a new link for a relay you already have replaces the old one.
- The relay is called a relay server, and "Relay" is no longer translated into words like "Röle". Other stiff translations were reworded in several languages.
- The language list has no "system default" entry anymore. The system's language starts out selected, and picking another one sticks.
- No scrollbars anywhere in the apps.
- Stopping `solferry send` with Ctrl-C tells the other side at once, so its offer goes away instead of waiting to time out.

### Removed

- Hebrew. Without a right-to-left layout it read worse than English.

## 0.0.3 - 2026-11-12

### Added

- Browsers can send text through a receive link, not just files. It shows up in the link sheet with a copy button.
- Clicking a paired device opens its options, on desktop and Android, instead of a file picker.
- Two paired devices with the same name show their key next to their status, so you can tell which is which.
- A Permissions card in onboarding and Settings shows what the system allows Solferry: notifications everywhere, local network on macOS, the firewall on Windows. Each says whether it's on and opens the right settings page.
- Light, dark or system appearance in Settings, on desktop and Android 12 and later.
- Onboarding offers to keep receiving in the background on Android, and to open at login on desktop.

### Changed

- A new app icon: the mark as frosted glass, lit from behind.
- The desktop window and everything in it are smaller, closer to the apps around it.
- Sheets slide away when they close instead of vanishing, on desktop and Android.
- Android asks for notifications from onboarding instead of popping the prompt up on its own, and macOS asks from a button instead of at the first incoming file.
- The longest hints are a sentence each.
- The macOS menu bar icon follows the menu bar's color, is sharp on Retina screens and sits centered.
- The device key is kept in a file only you can read, on every platform, so macOS no longer asks for Keychain access. Devices paired with an earlier version on macOS or Windows need to be paired again.

### Fixed

- A device you just paired no longer stays in Nearby with a Pair button.
- Paired devices show as online or offline within seconds instead of within 20. A device that quits, or a phone that goes to the background, tells its paired devices, so they show it offline at once.
- Paired devices show as online right away when one is on a router's 2.4 GHz band and the other on 5 GHz, or when a phone drops multicast to save power. Before, they could look offline for minutes.
- Choosing a tab on desktop no longer also presses the button underneath it.
- Windows shows notifications for incoming files, texts and pairing requests. Before, it showed none.

## 0.0.2 - 2026-11-12

### Added

- A first-launch screen that asks what to call your device.
- Solferry in 15 languages: English, Türkçe, Deutsch, Français, Italiano, Español, Português, Русский, Українська, 日本語, 한국어, 简体中文, Nederlands, Polski and עברית. It follows your system, or you pick one in Settings and it switches right away.
- Every CLI command can print JSON with `--json`, errors included as one JSON line, and `receive` takes its answers over stdin. `--help` explains it all, so scripts and agents can drive Solferry.

### Changed

- Separate macOS downloads for Apple silicon and Intel, each smaller than one download for both.
- The Android app is 16 MB instead of 40 MB.
- Every download is smaller, compressed harder without losing anything, and the relay image is built on Alpine.

## 0.0.1 - 2026-11-12

Initial release.
