# Installing a LibreTRV server

You need a Linux machine with git and a recent Rust ([rustup.rs](https://rustup.rs); distribution packages are often too old). Then:

```sh
git clone https://github.com/RickSteadX/LibreTRV.git LibreTRV && cd LibreTRV
./libretrv import <game install> <dungeon archive> <dungeons folder> <content folder>
./libretrv run
```

For example, with a Steam install, the archive's zip and the rest in your home:

```sh
./libretrv import ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live \
  ~/Downloads/trove-dungeon-archive-main.zip ~/Downloads/dungeon ~/trv-content
```

## What the steps do

`./libretrv import` brings in everything trvd reads apart from the code. It takes folders and zips and recognises each kind by its contents:

- The game install (its `Games/Trove/Live` folder, or the `Trove` folder above it), or a pack from `trvd content-pack`. Required. It is linked, not copied; `--copy` copies it.
- The dungeon archive (trove-dungeon-archive's `v2.06/blueprints/poi`, or the repository's zip), the dungeons folder, lairs and props. Without a hub entry, trvd builds the hub from the archive's hub kits.
- The hub entry, a `trv-world-entry/2` file from your content folder. Optional: with one, trvd serves that captured hub instead. Map columns of the same world go with it. The base stats, the starter hut's cornerstone file and the geode hub's entry come from the content folder too.

`run` needs the game install and either the dungeon archive or a hub entry; import says what is still missing. The hub built from the archive lacks a few things only a captured entry holds: wearing titles, the Welcome screen's events, item carry limits, the community leaderboards, the club portals' picks and the catalogs of some merchants. trvd names them in a warning at startup.

Everything lands in `server/content/`, which git ignores, and `server/libretrv.state` records what was chosen. When a folder holds several files of one kind, the newest wins and import lists the others. For world entries and map columns, "newest" means the newest recording, then the newest file. To use another file, import it on its own. Running import again is safe.

`./libretrv run` builds trvd and trvctl in release (the first build takes a few minutes), then:

1. writes `server/trvd.yaml` on the first run, with the tutorial for new accounts, the starter hut, trvd's account service with invite sign-up, the key exchange required, and account 1 as the in-game admin;
2. makes the login keys once and runs `trvd check-config`;
3. writes the players' kit to `server/kit/` and `server/libretrv-kit.zip`;
4. prints the first invite command and starts trvd in the foreground. Ctrl-C stops it.

In another terminal, make the first invite and sign up with it yourself. The first account to sign up becomes account 1, whose `!` chat lines are admin commands.

```sh
./libretrv ctl invite create --uses 1 --days 7 --note me
```

Players start TRV from the kit and sign up in the game's login window with a new username, a password and their code ([players.md](../docs/runbooks/players.md)). Without a proxy, trvd serves this machine's LAN address, the one its default route uses (`--listen ADDR` picks another). For players outside the LAN, see the next section.

`server/trvd.yaml` is yours to edit, and [trvd.example.yaml](trvd.example.yaml) explains every key. Once you edit it, `run` leaves it alone. When an import or an option would change it, the new version goes to `trvd.yaml.new` and `run` prints the lines to carry over.

`./libretrv ctl` runs trvctl on this server's admin socket. `./libretrv service` runs the server as a systemd user unit instead (logs: `journalctl --user -u libretrv -f`). After a `git pull`, run `./libretrv build` and `systemctl --user restart libretrv`.

## Behind a proxy

A separate server, such as a small VPS, can hold the public address while this machine stays behind NAT:

```sh
./libretrv proxy 203.0.113.10    # the proxy's public IP, or a domain that points at it
```

It writes `server/proxy/` and prints three commands: copy `server/proxy/for-proxy` to the proxy and run its `setup.sh` there (Debian or Ubuntu), bring up this machine's end of the tunnel with `wg-quick@trv0`, and restart `./libretrv run`.

The proxy forwards TCP 6560 and 37001-37999 to trvd through WireGuard without masquerade, so trvd sees each player's real address. Caddy on the proxy serves the login over HTTPS, with a Let's Encrypt certificate for a domain, or a certificate from Caddy's local CA for a bare IP. Open UDP 51820 and TCP 80, 443, 6560 and 37001-37999 in the provider's firewall, then hand out the new kit. `./libretrv proxy --off` undoes the setup. The design is the same as the VPS in the [potato runbook](../docs/runbooks/potato.md).

With a proxy of your own, `./libretrv run --public ADDR` sets the public address and the HTTPS login, and trusts `X-Forwarded-For` from loopback.

## Troubleshooting

- Rust is missing or too old: `run` says which. Install it from rustup.rs, or run `rustup update`.
- `warning: no profile for build ...`: the game was patched past the profiles in `protocol/profiles`. trvd uses the newest profile and finds the key by its digest. Add a profile as [protocol/README.md](../protocol/README.md) describes.
- `check-config` fails, or `run` says `the imported ... is gone`: the error names the key or the import. Usually an imported file or folder was moved or deleted since; import it again.
- `run` says `no hub imported yet`: import the dungeon archive, or a hub entry.
- Players can't connect: the kit points at the addresses in `server/kit/libre-server.cfg`. A firewall on this machine must let in TCP 6560, 37001-37999 and 8791, from the LAN or, behind the proxy, on `trv0`.
- `run` refuses because the tunnel's address is down: `sudo systemctl start wg-quick@trv0`. `sudo wg show trv0` on both machines should show a recent handshake, and `nc -vz <public address> 6560` from outside should connect.
- The login window says "Failed to connect to auth server": a wrong password, an unknown username or a locked login all show this one message, by design. [players.md](../docs/runbooks/players.md) lists what each message means.
- `Address already in use`: another trvd, or another program, holds port 6560, 8791 or 37001 on this machine.

To run trvd as a hardened system service under its own user, see [system-service.md](system-service.md). For a Raspberry Pi or a laptop on café wifi, see the [potato runbook](../docs/runbooks/potato.md).
