# Soular

Soular is a desktop app and a strongly typed Rust replay parser for Deadlock. Watch a fight unfold, compare players at the same tick or build your own analysis from the recording.

[Download for Windows or Linux](https://github.com/jotalanusse/soular/releases/latest) · [User guide](https://github.com/jotalanusse/soular/wiki/Getting-Started) · [Rust API](https://jotalanusse.github.io/soular/) · [Command line](https://github.com/jotalanusse/soular/wiki/CLI)

![A Deadlock replay in Soular with the lineup, map, team charts and playback controls](.github/assets/overview.png)

## Review a match

Drop a `.dem` or `.dem.zst` file into **Replays**. Jump to a death in Match Events and rewind ten seconds. Follow the players on the map, check which abilities were ready and compare the teams’ net worth before and after the fight.

Save matches to [review a player’s history](https://github.com/jotalanusse/soular/wiki/Match-and-Player-History). Soular stores names, player IDs and replay paths in an [unencrypted local database](https://github.com/jotalanusse/soular/wiki/Privacy-and-Backups).

## Build with Rust

A player died twice with four items. Why did they have five free slots the first time and six the next? Read deaths and inventories in a single scan to [see what changed](https://github.com/jotalanusse/soular/wiki/Typed-replay-data).

```rust
use soular_analysis::{PlayerMetric, ReplayPlan};

let replay = ReplayPlan::new([PlayerMetric::Deaths])
    .with_inventories()
    .open("match.dem")?;
```

- [`soular-analysis`](https://jotalanusse.github.io/soular/soular_analysis/) tracks players, events and histories. Combine observations to [calculate a custom metric](https://github.com/jotalanusse/soular/wiki/Statistics).
- [`soular-demo`](https://jotalanusse.github.io/soular/soular_demo/) reads frames and packets and decodes Protobuf messages for the recording’s game build.
- [`soular-schemas`](https://jotalanusse.github.io/soular/soular_schemas/) exposes game entities as typed Rust views. Read a pawn’s health with `pawn.m_iHealth()`.

[Full example](crates/analysis/examples/empty_slots.rs) · [Use Soular in a Rust project](https://github.com/jotalanusse/soular/wiki/Rust-library) · [Build from source](https://github.com/jotalanusse/soular/wiki/Development)

---

Soular runs on Windows x64 and Linux x64. The Windows installer is unsigned and may show “Unknown publisher.”

Soular is independent of Valve. [GPL-3.0-only](LICENSE) · [Third-party notices](NOTICE) · [Contributing](.github/CONTRIBUTING.md)
