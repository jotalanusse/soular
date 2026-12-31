# Game data stores

Soular selects definitions by the game build in a replay. The checkout includes the [build records](versions/), [shared definitions](definitions/) and [desktop artwork](desktop-artwork/) needed to build the app.

## Verify the checkout

Run these checks from the repository root.

```sh
cargo xtask game-data verify
cargo xtask game-data verify-artwork --offline
```

See [Data stores](https://github.com/jotalanusse/soular/wiki/Data-Stores) for the file layout and [Supporting a new build](https://github.com/jotalanusse/soular/wiki/Supporting-a-New-Build) to update the generated data.
