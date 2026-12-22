# Ranked Stats

A small Windows and Linux app for MCSR Ranked stats. It covers what the Ranked Cards Discord bot
shows, plus private rooms, which Ranked Cards leaves out, and OBS overlays for streaming.

![Overview page](assets/screenshots/overview.png)

## Download

Grab the latest version from the [Releases page](https://github.com/urmamge/ranked-stats/releases/latest).

### Windows

Download `ranked-stats.exe` and run it. There's no installer, so put it wherever you like
(Settings has "Start with Windows" if you want it there at login).

The exe isn't signed, so Windows SmartScreen may warn you the first time: More info → Run anyway.

### Linux

Either:

- `ranked-stats-x86_64.AppImage`: `chmod +x` it and run it. Nothing to install.
- `ranked-stats-linux-x64.tar.gz`: unpack it and run `./install.sh`, which puts it in
  `~/.local/bin` and adds it to your app menu.

Both need GTK 3 and an appindicator library (for the tray icon). Most desktops already have
them; if it won't start or there's no tray icon, install:

```sh
sudo pacman -S --needed gtk3 libappindicator-gtk3              # Arch
sudo apt install libgtk-3-0 libayatana-appindicator3-1         # Debian / Ubuntu
sudo dnf install gtk3 libappindicator-gtk3                     # Fedora
```

The AppImage also needs FUSE 2 (`libfuse2` / `fuse2`) like any AppImage. On GNOME the tray icon
only shows with the AppIndicator extension.

### Updating

From 0.2.0 the app updates itself. It checks GitHub when it starts and once a day, and shows a bar
at the top when there's a new version: Update now downloads it, and it goes in when you restart.
In Settings → Updates you can check by hand, turn the checks off, or have updates download
straight away and go in the next time the app starts. Downloads are checked against a signature before anything's
replaced. If the app was installed under `/usr` (a package manager), it only says there's an
update.

By hand: download the new version over the old one (same file name), or run the new
`install.sh`. Your settings and saved data are kept either way.

## What it shows

- Public / Private rooms tabs on every player page.
  - Public: ranked matches (casual optional), deaths included in split times, like Ranked Cards.
  - Private rooms: splits with a death are left out of the averages, and so are AFK/outlier
    splits. Deaths still show up in their own columns: how often you die in each split and
    how that compares with other players.
  - Death resets (dying on purpose after setting your spawn, the API's `death_spawnpoint`)
    are part of the route: they never count as deaths and are shown separately.
- Period picker in the top bar (Lifetime, last 90 / 30 days, this season, custom days)
  for every player page. "This season" goes by each match's season number.
- Splits: average per split, compared with other players at your rank (percentile, %
  faster/slower, death rate vs others, head to head against your opponents), radar chart,
  strongest splits / what to work on, and a step breakdown inside each split.
- Compare with any rank, or with one other player side by side.
- Overworld & Bastion: the same breakdown per seed type and bastion type.
- Matches: history; each match opens in a pop-up with a split timeline (deaths, death
  resets, seed resets, finish).
- Graphs: Elo, finish time and each split over time with a rolling average.
- Leaderboards (Elo, phase points, fastest times), weekly race, live matches.
- Export: save stats as a PDF, PNG or text (a Discord code block).
- OBS overlays (STREAM in the sidebar): live split timer, averages, Elo and the rest as a
  browser source. They only show while MCSR Ranked is open, and follow your private room
  matches too if you add your MCSR Ranked private key in Settings.
- Search any player (autofill from every name the app has seen), favourites, and a default
  player that opens on start.
- A yearly recap, from 3 to 24 December: a Recap button at the top of the sidebar plays your
  year one slide at a time (matches, Elo, personal best, best and most improved split,
  bastions, chokes, opponents, habits and a player type), then a Results page and a summary
  card PNG to share. Public and private rooms each get their own. Private rooms use your
  Private tab settings and compare you with your own start of the year, since there's no one
  else to compare with. It's worked out from what's already downloaded: with your whole
  history saved you get one from 5 matches, otherwise it needs 50 and says it's partial.
  "Get the rest of the year" lists the missing matches without downloading each one.

![Splits page](assets/screenshots/splits.png)

Each player's profile and match list is saved, so a saved player opens instantly and still
shows when the API limit is used up. Before listing a long history or downloading more than 10
matches, the app says how many requests it needs and how many are left, and waits for a yes.
Downloads can be cancelled, and wait out the limit with a countdown when it runs out.

## Comparison data

Everything comes from the public MCSR Ranked API (500 requests per 10 minutes, no key). Ranked
Cards compares you with every ranked match of the season; this app collects a sample of
ranked matches in the background using only spare requests (leaving up to 200 for lookups,
fewer as the 10-minute limit window nears its reset so nothing goes to waste) and keeps it on
disk. Each match is only downloaded once.

So a fresh install doesn't have to start from nothing, it downloads a shared copy of the sample
on first start (from the [comparison-data](https://github.com/urmamge/ranked-stats/releases/tag/comparison-data)
release here, about 2.5 MB, no API requests) and collects the rest from there. I refresh that copy
every so often with `scripts/upload-comparison-data.sh`.

Outliers: a split counts as an outlier when it's slower than median + 3.5 × MAD (median
absolute deviation, scaled ×1.4826). Medians aren't dragged around by the AFK splits they
are meant to catch, unlike a mean and standard deviation. Only slow splits are removed.

## Your data

Everything stays on your PC:

- Windows: `%APPDATA%\ranked-stats` (settings, comparison sample) and
  `%LOCALAPPDATA%\ranked-stats` (match cache, saved players, skin heads)
- Linux: `~/.local/share/ranked-stats` (all of it)

The app only talks to the MCSR Ranked API, Mojang (skins, minotar.net as a backup), GitHub (the
shared comparison data and update checks) and Google Fonts, which every overlay loads its font
from. Your private key, if you add one, is only sent to MCSR Ranked. The overlay server only
listens on `localhost`, and other websites can't use it.

To move to another PC (or from Windows to Linux), copy those folders across. The comparison
sample is the bit worth keeping, as it takes days to collect.

## Building from source

You need [Rust](https://rustup.rs). Then:

```sh
cargo test
cargo run --release
```

Windows: `powershell -File scripts/install.ps1` builds a release and adds Start menu and desktop
shortcuts. I build with the gnullvm toolchain and llvm-mingw (linker paths in my user-level
`~/.cargo/config.toml`, see `.github/workflows/release.yml` for the same setup in CI), but the
normal MSVC toolchain works too.

Linux: install the `-dev` packages (`libgtk-3-dev libayatana-appindicator3-dev libssl-dev` on
Debian/Ubuntu; on Arch the packages above plus `rust`), then
`scripts/install-linux.sh` builds and installs it like the tarball does.

Linux notes:

- Wayland doesn't let an app hide its own window, so the app runs under XWayland, where closing
  really hides it to the tray. `RS_WAYLAND=1` keeps it on Wayland, but then closing can only
  minimise it.
- "Start at login" writes `~/.config/autostart/ranked-stats.desktop` (`--minimised`).
- Fonts: the system sans-serif from fontconfig (Noto Sans on KDE) for the UI and PNG exports.
- MCSR Ranked open: the Hermes pid file's process must be `java`; start time from `/proc`.
  Instances are looked for in `~/.local/share/PrismLauncher`, the Flatpak Prism and
  `~/.minecraft`.

Debug builds can screenshot their own pages: `RS_SHOTS=overview:public,splits:private
RS_SHOT_DIR=<dir> target/debug/ranked-stats`. `src/selftest.rs` and the `RS_*` checks in
`src/app.rs` have the other options.

`cargo test` covers the stats and the updater. [TESTS.md](TESTS.md) is the list of things to check
by hand on both systems before a release.

Releases: bump the version in `Cargo.toml`, then `git tag v1.0.0 && git push origin v1.0.0`.
The Release workflow builds everything into a draft release to check and publish.

If you want to fix something or add a feature, open an issue or a pull request.

## Support

If it's useful to you, there's a [Ko-fi](https://ko-fi.com/urmamge) (the button in the app goes
there too) and [GitHub Sponsors](https://github.com/sponsors/urmamge).

## Licence

MIT, see [LICENSE](LICENSE).
