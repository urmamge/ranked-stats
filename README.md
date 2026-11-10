# Ranked Stats

A small Windows app for MCSR Ranked stats, built to cover what the Ranked Cards Discord bot
shows, plus **private rooms**, which Ranked Cards leaves out.

- **Public / Private rooms tabs** on every player page.
  - Public: ranked matches (casual optional), deaths included in split times, like Ranked Cards.
  - Private rooms: splits with a death are left out of the averages, and so are AFK/outlier
    splits. Deaths still show up in their own columns: how often you die in each split and
    how that compares with other players.
  - Death resets (dying on purpose after setting your spawn, the API's `death_spawnpoint`)
    are part of the route: they never count as deaths and are shown separately.
- **Period** picker in the top bar (Lifetime, last 90 / 30 days, this season, custom days)
  for every player page. "This season" goes by each match's season number.
- **Splits**: average per split, compared with other players at your rank (percentile, %
  faster/slower, death rate vs others, head to head against your opponents), radar chart,
  strongest splits / what to work on.
- **Overworld & Bastion**: the same breakdown per seed type and bastion type.
- **Matches**: history; each match opens in a pop-up with a split timeline (deaths, death
  resets, seed resets, finish).
- **Graphs**: Elo, finish time and each split over time with a rolling average.
- **Leaderboards** (Elo, phase points, fastest times), **weekly race**, **live matches**.
- Search any player; the default player (Settings) opens on start.
- Each player's profile and match list is saved, so a saved player opens instantly and still
  shows when the API limit is used up. Before listing a long history (estimated from their
  game counts) or downloading more than 10 matches, the app says how many requests it needs
  and how many are left, and waits for a yes. Downloads can be cancelled, and wait out the
  limit with a countdown when it runs out.

## Comparison data

Everything comes from the public MCSR Ranked API (500 requests per 10 minutes, no key). Ranked
Cards compares you with every ranked match of the season; this app collects a sample of
ranked matches in the background using only spare requests (leaving up to 200 for lookups,
fewer as the 10-minute limit window nears its reset so nothing goes to waste)
and keeps it on disk (`%APPDATA%\ranked-stats\comparison`). Matches are cached in
`%LOCALAPPDATA%\ranked-stats\matches`, so each one is only downloaded once.

Outliers: a split counts as an outlier when it's slower than median + 3.5 × MAD (median
absolute deviation, scaled ×1.4826). Medians aren't dragged around by the AFK splits they
are meant to catch, unlike a mean and standard deviation. Only slow splits are removed.

## Build

Rust (gnullvm toolchain + llvm-mingw, see `.cargo/config.toml`).

```
cargo test
powershell -File scripts/install.ps1   # release build, Start menu + desktop shortcut
```

Debug builds can screenshot their own pages: `RS_SHOTS=overview:public,splits:private
RS_SHOT_DIR=<dir> target/debug/ranked-stats.exe`.
