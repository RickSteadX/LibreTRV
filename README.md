# LibreTRV

LibreTRV is an unofficial private game server for the TRV PC client. Players start the unmodified client from
a launch kit and log in through the game's own login window. It is meant for a few players on one Linux host. It
ships no game assets: it reads the content it needs from your own game install, read-only.

LibreTRV is not affiliated with or endorsed by Gamigo or Trion Worlds. Trove and Glyph are trademarks of their
owners.

## Status

trvd accepts client builds 103-455 to 103-475, with one profile per build in `protocol/profiles/`. It serves
the hub, adventure worlds of every tier, the Sky Realm, dungeons, the Shadow Tower, the Delves, the Geode hub and
caves, the Shores of the Everdark, the Drowned World and the Cursed Skylands.
[deploy/trvd.example.yaml](deploy/trvd.example.yaml) lists which of them are on by default. The Geode hub, which
leads to the caves, needs an entry file of your own ([deploy/INSTALL.md](deploy/INSTALL.md#what-the-steps-do)).

## Programs

| Binary | Crate | What it does |
|---|---|---|
| `trvd` | `libretrvd` | The server: AuthServer, world instances and the admin socket |
| `trvctl` | `libretrvctl` | Admin CLI over trvd's admin socket: accounts, worlds, items, telemetry, audit log |
| `trv-admin-gui` | `libretrv-admin-gui` | Local web page for the same admin methods |

The other crates under `crates/` are libraries: the frame and message layers, the protocol schema and its code
generator, content loaders, the world simulation, SQLite storage and the headless client the tests drive.

## Install

You need git, a recent Rust ([rustup.rs](https://rustup.rs)), your own game install and the dungeon archive, the
GitHub repository `trove-dungeon-archive` (its zip will do). There are no prebuilt binaries.

```sh
git clone https://github.com/RickSteadX/LibreTRV.git LibreTRV && cd LibreTRV
./libretrv import <game install> <dungeon archive>
./libretrv run
```

[deploy/INSTALL.md](deploy/INSTALL.md) explains the three steps, a separate proxy server for the public address
(`./libretrv proxy`) and troubleshooting. [deploy/system-service.md](deploy/system-service.md) sets trvd up by
hand as a hardened systemd service instead.

## Configuration

`./libretrv run` writes and uses `server/trvd.yaml`. trvd itself reads `/etc/trvd/trvd.yaml`; pass
`--config <path>` to use another file. Every key is commented in
[deploy/trvd.example.yaml](deploy/trvd.example.yaml). At least set:

- `install.path`: the game's `Games/Trove/Live` directory
- `listen`: the AuthServer, world and login addresses
- `world.public_world_address` and `auth.public_url`: the addresses players reach the worlds and the login at
- `access.allowed_cidrs`: the networks players come from
- `world.dungeon_archive`, which trvd builds the hub from, or `world.entry_content`, a captured hub entry
- `world.dungeons`: the archive's `dungeon` folder, for the Shadow Tower

Check a configuration without starting the server:

```sh
sudo /usr/local/bin/trvd check-config --config /etc/trvd/trvd.yaml
```

Logging follows `RUST_LOG`, for example `RUST_LOG=info,libretrvd::auth=debug`.

## Usage

```sh
sudo systemctl enable --now trvd     # or: trvd --config <path>
trvctl status
trvctl account --help
```

`trvctl` needs membership in the `trvd-admin` group. `trvctl help <command>` describes each command.

## Development

`tools/dev-checks.sh` runs every check a change must pass: formatting, clippy and rustdoc with warnings as errors,
the tests, a release build and `tools/ops-selftest.sh`. Tests that need a game install read its path from
`TRV_INSTALL` and are skipped without it.

[docs/](docs/README.md) holds the admin page guide and the runbooks.
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) lists the code and format knowledge ported from other projects.

## License

LibreTRV is free software under the GNU Affero General Public License, version 3 or (at your option) any later
version: see [LICENSE](LICENSE). If you change it and run it as a server for others, you must offer them the
source of your version. Code ported from other projects keeps its original notice in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
