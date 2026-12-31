# Soular

Soular is a desktop replay viewer and Rust library for Deadlock. Follow a fight on the map, compare players at the same tick and review a player’s performance across saved matches.

![A replay in Soular showing the hero lineups, tactical map, team charts and playback controls](.github/assets/overview.png)

## Open a replay

[Download Soular for Linux x64 or Windows x64](https://github.com/jotalanusse/soular/releases/latest). The Windows installer is unsigned, so Windows may show “Unknown publisher.”

To run from source, follow the [build guide](https://github.com/jotalanusse/soular/wiki/Development) and run this command from the repository root.

```sh
cargo run --locked -p soular-app
```

Drop a `.dem` or `.dem.zst` file into **Replays**. Soular can import local recordings automatically and saves player names, identifiers and paths in an unencrypted [local library](https://github.com/jotalanusse/soular/wiki/Privacy-and-Backups).

[User guide](https://github.com/jotalanusse/soular/wiki/Getting-Started) · [Rust library](https://github.com/jotalanusse/soular/wiki/Rust-library) · [Command line](https://github.com/jotalanusse/soular/wiki/CLI) · [Contributing](.github/CONTRIBUTING.md)

Soular is independent of Valve. Its original code is licensed under [GPL-3.0-only](LICENSE). [Third-party materials](NOTICE) retain their own terms.
