# Ranked Stats

A small Windows app for MCSR Ranked stats, built to cover what the Ranked Cards Discord bot
shows, plus **private rooms**, which Ranked Cards leaves out.

- **Public / Private rooms tabs** on every player page.
  - Public: ranked matches (casual optional), deaths included in split times, like Ranked Cards.
  - Private rooms: splits with a death are left out of the averages, and so are AFK/outlier
    splits. Deaths still show up in their own columns: how often you die in each split and
    how that compares with other players.
- **Splits**: average per split, compared with other players at your rank (percentile, %
  faster/slower, death rate vs others, head to head against your opponents), radar chart,
  strongest splits / what to work on.
- **Overworld & Bastion**: the same breakdown per seed type and bastion type.
- **Matches**: history with a split timeline for each match (deaths, resets, finish).
- **Graphs**: Elo, finish time and each split over time with a rolling average.
- **Leaderboards** (Elo, phase points, fastest times), **weekly race**, **live matches**.
- Search any player; the default player (Settings) opens on start.

## Comparison data

Everything comes from the public MCSR Ranked API (500 requests per 10 minutes, no key). Ranked
Cards compares you with every ranked match of the season; this app collects a sample of
ranked matches in the background using only spare requests (always leaving 200 for lookups)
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
