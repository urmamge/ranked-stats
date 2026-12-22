# Tests

What to check by hand before a release, on a clean Linux (KDE Plasma) and Windows 11 machine.
`cargo test` covers the splits, stats, export and updater code. The ids don't change, so reports can
point at them.

## All cases

| Area | Case | What it checks | Linux | Windows |
|---|---|---|:-:|:-:|
| Starting up | [first-run](#first-run) | A fresh install opens and says what to do | ✓ | ✓ |
|  | [shared-sample](#shared-sample) | The shared comparison data is downloaded on the first start | ✓ | ✓ |
|  | [second-copy](#second-copy) | Opening it twice brings the first one back | ✓ | ✓ |
|  | [default-player](#default-player) | The default player opens on start | ✓ | ✓ |
|  | [broken-settings](#broken-settings) | A damaged settings file isn't thrown away | ✓ | ✓ |
|  | [offline-start](#offline-start) | No internet, nothing saved | ✓ | ✓ |
|  | [offline-saved](#offline-saved) | No internet, with a saved player | ✓ | ✓ |
| Finding players | [search-autofill](#search-autofill) | Suggestions while typing | ✓ | ✓ |
|  | [search-unknown](#search-unknown) | A name that doesn't exist | ✓ | ✓ |
|  | [search-odd-characters](#search-odd-characters) | A name that can't exist | ✓ | ✓ |
|  | [favourites](#favourites) | Adding, opening and removing a favourite | ✓ | ✓ |
|  | [big-download](#big-download) | Asks before a big download | ✓ | ✓ |
|  | [cancel-download](#cancel-download) | Stopping a download | ✓ | ✓ |
| Player pages | [overview](#overview) | Overview numbers | ✓ | ✓ |
|  | [private-tab](#private-tab) | Private rooms | ✓ | ✓ |
|  | [periods](#periods) | The period picker | ✓ | ✓ |
|  | [splits-page](#splits-page) | Splits, radar and steps | ✓ | ✓ |
|  | [types-page](#types-page) | Overworld & Bastion | ✓ | ✓ |
|  | [compare-rank](#compare-rank) | Comparing with another rank | ✓ | ✓ |
|  | [compare-player](#compare-player) | Comparing with one player | ✓ | ✓ |
|  | [match-popup](#match-popup) | A match's timeline | ✓ | ✓ |
|  | [graphs](#graphs) | Every graph | ✓ | ✓ |
|  | [everyone-pages](#everyone-pages) | Leaderboards, weekly race and live | ✓ | ✓ |
|  | [small-window](#small-window) | The smallest window | ✓ | ✓ |
|  | [display-scaling](#display-scaling) | 150% display scaling | ✓ | ✓ |
| Export | [export-pdf](#export-pdf) | Saving a PDF | ✓ | ✓ |
|  | [export-png](#export-png) | Saving a PNG | ✓ | ✓ |
|  | [export-text](#export-text) | Text and Discord | ✓ | ✓ |
|  | [export-show-in-folder](#export-show-in-folder) | Open and Show in folder | ✓ | ✓ |
| Recap (3 to 24 December) | [recap-story](#recap-story) | Watching it | ✓ | ✓ |
|  | [recap-card](#recap-card) | The summary card | ✓ | ✓ |
|  | [recap-not-enough](#recap-not-enough) | Not enough matches | ✓ | ✓ |
|  | [recap-hidden](#recap-hidden) | Outside the dates | ✓ | ✓ |
| Overlays | [overlay-add](#overlay-add) | Adding one | ✓ | ✓ |
|  | [overlay-layouts](#overlay-layouts) | Layouts and look | ✓ | ✓ |
|  | [overlay-no-player](#overlay-no-player) | No default player | ✓ | ✓ |
|  | [overlay-no-ranked](#overlay-no-ranked) | MCSR Ranked isn't installed | ✓ | ✓ |
|  | [overlay-no-hermes](#overlay-no-hermes) | The Hermes mod is missing | ✓ | ✓ |
|  | [overlay-game-open](#overlay-game-open) | Follows the game opening and closing | ✓ | ✓ |
|  | [overlay-bad-key](#overlay-bad-key) | A wrong private key | ✓ | ✓ |
|  | [overlay-port-taken](#overlay-port-taken) | The port is used by something else | ✓ | ✓ |
|  | [overlay-port-change](#overlay-port-change) | Changing the port | ✓ | ✓ |
|  | [overlay-delete](#overlay-delete) | Deleting one | ✓ | ✓ |
|  | [overlay-other-sites](#overlay-other-sites) | Another website calls it | ✓ | ✓ |
| Settings and tray | [settings-persist](#settings-persist) | Settings are kept | ✓ | ✓ |
|  | [settings-other-changes](#settings-other-changes) | Changes made while Settings is open | ✓ | ✓ |
|  | [close-to-tray](#close-to-tray) | Closing to the tray | ✓ | ✓ |
|  | [close-for-real](#close-for-real) | Closing without the tray | ✓ | ✓ |
|  | [tray-quit](#tray-quit) | Quit from the tray menu | ✓ | ✓ |
|  | [start-at-login](#start-at-login) | Starting at login | ✓ | ✓ |
| Updates | [update-from-old](#update-from-old) | Updating from the last release | ✓ | ✓ |
|  | [update-next-start](#update-next-start) | Installing it on the next start | ✓ | ✓ |
|  | [update-later-skip](#update-later-skip) | Later and Skip this version | ✓ | ✓ |
|  | [update-bad-file](#update-bad-file) | A changed download | ✓ | ✓ |
|  | [update-planted-file](#update-planted-file) | Another file named like an update | ✓ | ✓ |
|  | [update-offline](#update-offline) | No internet | ✓ | ✓ |
| Windows only | [win-console](#win-console) | No console windows |  | ✓ |
|  | [win-odd-path](#win-odd-path) | A folder with spaces and accents |  | ✓ |
|  | [win-fake-reg](#win-fake-reg) | Another `reg.exe` next to it |  | ✓ |
| Linux only | [linux-install](#linux-install) | `install.sh` from the download | ✓ |  |
|  | [linux-appimage](#linux-appimage) | The AppImage | ✓ |  |
|  | [linux-no-tray-library](#linux-no-tray-library) | No appindicator library | ✓ |  |
|  | [linux-read-only](#linux-read-only) | Installed by a package manager | ✓ |  |
|  | [linux-settings-file](#linux-settings-file) | Who can read the settings | ✓ |  |

## Test data

Real players from the public API, picked from Leaderboards: one with a long history, and one further
down who plays every few days. The API allows 500 requests per 10 minutes for each address, so don't
run two machines behind the same one through the download cases at once.

**The pretend game.** An instance folder with an empty `mods/mcsrranked-test.jar`, and
`hermes/instances/<pid>.json` for a running process called `java` (on Linux a copy of `sleep` with that
name, on Windows a copy of `ping.exe` named `java.exe`). Put it where Prism keeps instances, or add
its folder in Settings. The json has to be written after the process starts.

**The test release.** The app looks at `RS_UPDATE_URL` instead of GitHub when it's set. It needs to
answer like GitHub's `releases/latest`, with files signed by the release key. Running the Release
workflow by hand makes signed builds without publishing anything. The files in `fixtures/update` are
signed with a test key, so only `cargo test` takes them.

Files: `%APPDATA%\ranked-stats` and `%LOCALAPPDATA%\ranked-stats` on Windows,
`~/.local/share/ranked-stats` on Linux. `RS_DATA_DIR` puts everything in another folder.

---

## Starting up

### first-run
**Steps:** open the app with no settings or saved data.

**Expected:** the window opens with "Search for a player to see their stats", the sidebar and the top bar. No console window. The bottom bar starts on the comparison data.

### shared-sample
**Steps:** after first-run, wait a minute and look in the `comparison` folder.

**Expected:** there's an `s<season>.v2.jsonl` of 20 MB or so, and the bottom bar counts thousands of matches rather than starting from 0.

### second-copy
**Steps:** with the app open, close it to the tray, then start it again.

**Expected:** the first window comes back and there's still only one process.

### default-player
**Steps:** open a player, press Make default, quit and start again.

**Expected:** that player loads by itself, and Make default isn't shown for them.

### broken-settings
**Steps:** quit, cut `settings.json` off half way, start the app and change a setting.

**Expected:** the app opens with the defaults, and the damaged file is still there as `settings.json.broken`.

### offline-start
**Steps:** start it with the network off and search for a player.

**Expected:** an error saying it couldn't reach the MCSR Ranked API, and no crash or endless spinner.

### offline-saved
**Steps:** open a player, quit, turn the network off and start again.

**Expected:** the saved stats show, with "Showing saved data" and the reason in the bottom bar.

## Finding players

### search-autofill
**Steps:** type the first few letters of a top player's name.

**Expected:** a list with heads, names and Elo. Arrow keys move through it, Enter opens the picked one and Esc closes the list.

### search-unknown
**Steps:** type a name nobody has and wait a second, then press Enter.

**Expected:** "No player called ..." while typing, then "No player with that name" on the page.

### search-odd-characters
**Steps:** search for `foo bar` and then `!!!`.

**Expected:** "No player with that name", and not the stats of a player called `foobar`.

### favourites
**Steps:** press Favourite on a player, open them from the Favourites menu, then remove them with the cross.

**Expected:** the count goes up and down, the star changes, and it's all still right after a restart.

### big-download
**Steps:** pick Lifetime for a player with thousands of matches.

**Expected:** a window saying how many requests it needs and how many are left. Cancel shows only what's saved.

### cancel-download
**Steps:** start a download of more than 10 matches and press Cancel in the bottom bar.

**Expected:** it stops within a few seconds, says so, and keeps what it already has.

## Player pages

### overview
**Steps:** open a player with ranked matches in the last 30 days and compare the season numbers with the API's `/users/<name>`.

**Expected:** Elo, rank, wins and losses match. Season, Lifetime and Where you stand are all filled in.

### private-tab
**Steps:** switch to Private rooms on a player who plays them, then on one who doesn't.

**Expected:** private stats for the first, and zeros or dashes (no crash) for the second.

### periods
**Steps:** go through every period, then Custom with 7 days.

**Expected:** the match count changes to fit each one, and the last one is still picked after a restart, with 7 days still in the Custom box.

### splits-page
**Steps:** open Splits and click each split in the step breakdown.

**Expected:** the radar, table and steps all show. Blind says there's nothing recorded inside it. In a narrow window the table scrolls sideways to its last column.

### types-page
**Steps:** open the page.

**Expected:** every structure and all four bastion types have a row.

### compare-rank
**Steps:** pick another rank in Compare with, then Back to my rank.

**Expected:** the numbers change both ways.

### compare-player
**Steps:** on Overview, press + and pick someone whose matches have never been downloaded. Do it again from Splits and from Export with another player.

**Expected:** You and them side by side on Overview, Splits and Graphs.

### match-popup
**Steps:** press Splits on a match, then close it with Esc.

**Expected:** a lane for each player, a table under it, and it closes.

### graphs
**Steps:** click through Elo, Finish time and each split.

**Expected:** each one draws, hovering shows a date and value.

### everyone-pages
**Steps:** open all three leaderboards and an older season, the weekly race (and the one before), and Live.

**Expected:** they all fill in, and clicking a name opens that player. The older season shows the Elo and ranks it ended with, not today's.

### small-window
**Steps:** shrink the window as far as it goes and open each page and Settings.

**Expected:** nothing overlaps, everything can be scrolled to, and Save and Cancel stay visible in Settings.

### display-scaling
**Steps:** set the display to 150% and open the app.

**Expected:** sharp text, nothing cut off, and clicks land where they should.

## Export

### export-pdf
**Steps:** Export, PDF, Save PDF.

**Expected:** a PDF in `Documents/Ranked Stats exports` that opens, with the same numbers as the preview and no nearly empty last page.

### export-png
**Steps:** tick every section, PNG, Save PNG, in both widths.

**Expected:** PNGs 1080 and 1600 wide (or a multiple of it) with readable text. The 1600 one puts narrow tables side by side, without a big empty area, also with 50 matches. Saving twice in the same minute keeps both files.

### export-text
**Steps:** Text, Copy text, then Save .txt.

**Expected:** the copied text is in a code block and the file is plain.

### export-show-in-folder
**Steps:** press both after saving.

**Expected:** the file opens, then the file manager opens the right folder with the file selected.

## Recap (3 to 24 December)

### recap-story
**Steps:** open a player with 50 or more matches this year and press the Recap button.

**Expected:** the slides play, the arrow keys, clicks and pause work (moving on while paused shows the next slide in full), and it ends on the Results.

### recap-card
**Steps:** on Results, save the card both ways up.

**Expected:** two separate PNGs, 1080x1920 and 1920x1080.

### recap-not-enough
**Steps:** open the recap for a player with hardly any matches this year.

**Expected:** it says why there isn't one, with no empty slides.

### recap-hidden
**Steps:** set the clock to 26 December and start the app.

**Expected:** no Recap button or section anywhere.

## Overlays

### overlay-add
**Steps:** press Add overlay with a default player set, and open its URL in a browser with "Only while MCSR Ranked is open" unticked.

**Expected:** the preview fills in and the browser shows the same thing on a see-through background.

### overlay-layouts
**Steps:** go through Pill, List and Strip, then change the size, colours, font and CSS with the browser open.

**Expected:** the browser follows each change within a couple of seconds without a refresh.

### overlay-no-player
**Steps:** add an overlay with no default player set.

**Expected:** it says there's no player instead of sitting on "Starting..." forever.

### overlay-no-ranked
**Steps:** add an overlay on a machine with no Minecraft.

**Expected:** "No MCSR Ranked instance found. Add its folder in Settings." and nothing in the browser.

### overlay-no-hermes
**Steps:** use an instance with the MCSR Ranked jar but no `hermes` folder.

**Expected:** "Can't tell when ... is open (no Hermes mod)".

### overlay-game-open
**Steps:** start the pretend game from Test data, then stop it.

**Expected:** the overlay appears within a few seconds, and goes within a few seconds.

### overlay-bad-key
**Steps:** save a made-up key, with the default player's overlay and the pretend game running.

**Expected:** it says the key was turned down. The key isn't shown anywhere in plain text.

### overlay-port-taken
**Steps:** run another program on port 47923 and start the app.

**Expected:** the app opens and the overlay page says the port couldn't be used.

### overlay-port-change
**Steps:** change the port in Settings and Save, then close to the tray and start the app again.

**Expected:** the new URL works straight away, the old one still does until the app is quit, and there's one copy running.

### overlay-delete
**Steps:** delete an overlay.

**Expected:** it goes from the sidebar and stays gone after a restart.

### overlay-other-sites
**Steps:** with an overlay open in OBS and the app in the tray, open any website in a browser and run
`fetch("http://localhost:47923/app/show", { mode: "no-cors" })` in its console. Then add an image with
the address of a saved head (`/head/<uuid>.png`) to that page. Allow local network access if it asks.

**Expected:** both get a 403, so the app's window stays closed and the image doesn't load. The overlay in OBS carries on, and its link still opens in the browser.

## Settings and tray

### settings-persist
**Steps:** change several settings, Save, quit and start again.

**Expected:** they're all as you left them. Cancel keeps none of the changes.

### settings-other-changes
**Steps:** open Settings, add a favourite and an overlay behind it, then Save.

**Expected:** the favourite and the overlay are still there.

### close-to-tray
**Steps:** close the window, then click the tray icon.

**Expected:** the window goes (from the taskbar too), overlays keep working, and the click brings it back.

### close-for-real
**Steps:** untick "Closing the window keeps it running", Save and close it.

**Expected:** the process ends.

### tray-quit
**Steps:** right-click the tray icon, Quit.

**Expected:** the process ends and the icon goes.

### start-at-login
**Steps:** tick it, Save, then log out and in.

**Expected:** the app is in the tray with no window. Unticking it takes the entry away again.

## Updates

### update-from-old
**Steps:** start the last release with the test release set up, press Update now, then Restart now.

**Expected:** it restarts as the new version with the same settings, and no `.update` or `.old` file is left.

### update-next-start
**Steps:** download it, press When it next starts, quit and open the app.

**Expected:** the new version opens.

### update-later-skip
**Steps:** press each with a newer release set up, and then Check now.

**Expected:** the bar goes away and stays away after a restart. Check now brings it back.

### update-bad-file
**Steps:** change a byte of the file in the test release and press Update now.

**Expected:** it says the signature doesn't match, and the app isn't replaced.

### update-planted-file
**Steps:** quit, put another program next to the app with the app's file name plus `.update` (such as
`ranked-stats.exe.update`), and start the app. Do it again with a `.update.minisig` from a real release.

**Expected:** the app opens as the same version, the other program never runs, and both files are gone.

### update-offline
**Steps:** turn the network off and press Check now.

**Expected:** "Couldn't check" in Settings and no bar.

## Windows only

### win-console
**Steps:** use Settings, start at login and an export.

**Expected:** no console window flashes up.

### win-no-opengl
**Steps:** run it on a machine with only the Microsoft Basic Display Adapter (a virtual machine will do).

**Expected:** it opens and works like anywhere else, drawn with Direct3D.

### win-odd-path
**Steps:** run the exe from `C:\Users\tester\Desktop\Játék mappa`, and turn on start at login.

**Expected:** it runs, and the login entry points at the right path in quotes.

### win-fake-reg
**Steps:** copy another program next to the app as `reg.exe` and `explorer.exe`, then turn on start at login and open a link.

**Expected:** the login entry is added and the link opens, without either copy running.

## Linux only

### linux-install
**Steps:** unpack the tarball and run `./install.sh`, then start it from the app menu.

**Expected:** it's in the app menu with its icon, and opens.

### linux-appimage
**Steps:** make it executable and run it.

**Expected:** it opens like the installed one, and links and Show in folder open the system's own apps.

### linux-no-tray-library
**Steps:** without `libappindicator-gtk3` or `libayatana-appindicator`, start it normally, then with `--minimised`.

**Expected:** it opens both times. Closing the window quits, since there's no tray to close to.

### linux-read-only
**Steps:** put the binary in `/usr/bin` and set up a newer test release.

**Expected:** the bar says to update it with the package manager, with no Update now button.

### linux-settings-file
**Steps:** change a setting, then run `stat -c %a ~/.local/share/ranked-stats/settings.json`.

**Expected:** `600`, as the private key is saved in it.
