# trvd as a hardened system service

The quick install is [INSTALL.md](INSTALL.md), where `./libretrv` runs trvd as your user from the checkout. This page instead sets up trvd by hand as a hardened systemd service (tested with systemd 262), with trvctl for administration. The game client keeps running under Proton as your user, and only its AuthServer names are redirected (dns/README.md).

Run the commands from the repository root; they work in bash and fish. For a Raspberry Pi or an old laptop on café wifi, `docs/runbooks/potato.md` lists what changes (`deploy/potato/`).

## 1. Build

```sh
cargo build --release -p libretrvd -p libretrvctl -p libretrv-tools
```

This produces `target/release/trvd`, `target/release/trvctl` and `target/release/trvcap` (capture decryption, redaction and the content cuts trvd reads).

To have the telemetry export name the commit trvd was built from, build it with `TRVD_COMMIT` set:

```sh
env TRVD_COMMIT=$(git rev-parse --short=12 HEAD) cargo build --release -p libretrvd
```

## 2. Users, directories and the admin group

```sh
sudo install -m 0644 deploy/sysusers.d/trvd.conf /etc/sysusers.d/trvd.conf
sudo systemd-sysusers
sudo install -m 0644 deploy/tmpfiles.d/trvd.conf /etc/tmpfiles.d/trvd.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/trvd.conf
sudo usermod -aG trvd-admin "$USER"
```

`systemd-sysusers` creates the system user and group `trvd` and the group `trvd-admin`. The tmpfiles step creates `/etc/trvd` (root:trvd 0750), `/etc/trvd/secrets`, `/var/lib/trvd` (trvd:trvd 0751) and `/var/lib/trvd/golden` (trvd:trvd-admin 2770). Members of `trvd-admin` may use trvctl; your new membership takes effect at your next login.

## 3. Configuration, protocol data and key material

```sh
sudo install -m 0640 -o root -g trvd deploy/trvd.example.yaml /etc/trvd/trvd.yaml
sudoedit /etc/trvd/trvd.yaml
```

Set at least `install.path`, the `listen` addresses, `world.public_world_address` and `world.entry_content`. The last one names the hub entry: the `trv-world-entry/2` file that `trvcap world-entry --without-own-entity` cuts from a redacted capture. Every key is commented in `deploy/trvd.example.yaml`.

The hub shows its capture's season (Halloween for an October capture, Turkeytopia for a November one). To serve another hub, cut its entry and its `world.map_columns` file (`trvcap map-columns`) from the same world connection (`--conn`) and point both keys at them. A contributor's capture kit replaces every word of an entity that it cannot tell apart from a name with `x`. The client crashes on such a blanked class name, so a cut from such a capture also needs `--services-from` naming an earlier hub entry. The cut then takes the blanked services from that entry and puts the blanked spawns over their prefabs.

Set `world.base_stats` too. It names the players' base stats, the `trv-base-stats/1` file that `trvcap base-stats` cuts from the same capture. Without it, trvd falls back to built-in base stats, which differ from the official ones at 18 stats.

At startup trvd also reads the worlds' block palette and class table from the install (`world.content: install`, read-only), and refuses to start when it cannot. `world.content: placeholder` exists for test installs without archives and is never for play.

The service can't see anything under `/home` except the game install, so the protocol files and the key material are installed outside it:

```sh
sudo install -d -m 0755 /usr/local/share/trv
sudo cp -rT protocol /usr/local/share/trv/protocol
sudo chmod -R u=rwX,go=rX /usr/local/share/trv
sudo install -m 0640 -o root -g trvd secrets/<key file> /etc/trvd/secrets/
```

trvd reads the framing key and IV from the game install, at the offsets the matching profile names, and checks both digests. The copy in `/etc/trvd/secrets` is only a fallback for when that fails: trvd then uses the first `*.yaml` key file there whose digests match the profile. Key files stay out of git and out of world-readable places.

## 4. Read access to the game install

`trvd.service` sets `ProtectHome=tmpfs`: inside the service `/home` is an empty, read-only tmpfs, and `BindReadOnlyPaths=` mounts the install back in, read-only. `ProtectHome=yes` can't be used, because it makes `/home` inaccessible and no bind mount could reach the install. systemd performs the bind mount as root, so the install's parent directories need no extra permission, even though your home and Steam's directory are 0700. The `trvd` user only needs read access to the files and directories inside the install.

Steam installs the game world-readable. This check prints nothing when that is still true:

```sh
find ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live \( -type d ! -perm -o=rx \) -o \( -type f ! -perm -o=r \)
```

If it prints anything, or you prefer not to rely on "other" permissions, grant trvd an ACL, plus a default ACL so files added by a patch inherit it:

```sh
sudo setfacl -R -m u:trvd:rX ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live
sudo setfacl -R -d -m u:trvd:rX ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live
```

Running trvd by hand as the `trvd` user, outside the unit, also needs search permission on every parent directory: `sudo setfacl -m u:trvd:x` on `~`, `~/.local`, `~/.local/share`, `~/.local/share/Steam` and the rest of the chain down to `Live`. The unit itself never needs that.

## 5. Binaries and the service

```sh
sudo install -m 0755 target/release/trvd target/release/trvctl /usr/local/bin/
sudo /usr/local/bin/trvd check-config --config /etc/trvd/trvd.yaml
sed "s|@INSTALL@|$HOME/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live|" deploy/trvd.service | sudo tee /etc/systemd/system/trvd.service >/dev/null
systemd-analyze verify /etc/systemd/system/trvd.service
sudo systemctl daemon-reload
sudo systemctl enable --now trvd
journalctl -u trvd -f
```

`trvd check-config` validates the configuration and fingerprints the install. It finds the protocol profile for the install's build, checks the key and IV digests, reads the world content and the props, dungeon, archive and lair folders as startup does, and checks the store path. It prints a summary without secrets, exits non-zero on any problem and changes nothing.

The `BindReadOnlyPaths=` path in the unit and `install.path` in `trvd.yaml` must be the same directory. With `Type=notify`, `systemctl start` returns once trvd reports ready, which it does only after every listener and the admin socket are bound. If the admin endpoint stops while trvd runs, trvd logs an error, shuts down and exits with status 1, so `Restart=on-failure` brings it back with a working `trvctl`.

How the unit is hardened (details in comments in `trvd.service`):

- `User=trvd`, no capabilities at all (`CapabilityBoundingSet=` is empty; every port is above 1024), `NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`, `SystemCallFilter=@system-service`, `RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK` (netlink only to read the kernel's TCP state for trvd's sockets, which `trvctl net` uses for round trips and the world change uses to wait for the client's acknowledgement).
- `IPAddressAllow=127.0.0.0/8 10.0.1.0/24` with `IPAddressDeny=any`: trvd can talk to loopback and the LAN only. The WireGuard subnet and, during a relay import, the official servers are added by drop-ins.
- The admin socket `/run/trvd/admin.sock` is mode 0660, group `trvd-admin`. trvd joins that group (`SupplementaryGroups=`) so it may hand the socket to it, and `ExecStartPre=+` gives the 0750 runtime directory the same group so admins can reach the socket.
- `ProtectProc=invisible`, `PrivateUsers=` and `PrivatePIDs=` are left off on purpose. trvd checks an admin's supplementary groups through the connecting process's `/proc/<pid>/status`, and those options would hide it.

`systemd-analyze security trvd.service` rates the unit 1.6 ("OK"); the remaining points are the network access and the two deliberate choices above.

## 6. Firewall

```sh
sudo install -m 0644 deploy/sysctl.d/trvd.conf /etc/sysctl.d/trvd.conf
sudo sysctl -p /etc/sysctl.d/trvd.conf
sudo install -d -m 0755 /etc/nftables.d
sed -e 's|@LAN_CIDR@|10.0.1.0/24|' -e 's|@FRIEND_ADDR@|127.0.0.1|' deploy/nftables/trvd.nft | sudo tee /etc/nftables.d/trvd.nft >/dev/null
sudo nft -c -f /etc/nftables.d/trvd.nft
sudo nft -f /etc/nftables.d/trvd.nft
```

The sysctl file reserves 6560 and 37001-37999, so the kernel never uses them as ephemeral source ports for outbound connections. Linux takes those from 32768-60999 by default, which overlaps the world range: without the reservation, another program can hold a world port for an outbound connection, and trvd then serves that world on the next free port.

The table accepts TCP 6560 and 37001-37999 from loopback, the LAN and `@FRIEND_ADDR@`, and drops every other connection attempt to those ports. Packets of established connections pass first, so the port filter never catches replies to the server's outbound connections. The table never accepts anything another firewall drops. If ufw, firewalld or your own nftables ruleset blocks inbound traffic, open those ports there for the LAN and remote players as well. Use `127.0.0.1` as `@FRIEND_ADDR@` until a remote player has an address (it merges into the loopback range).

To load the table at boot, include `/etc/nftables.d/trvd.nft` from the ruleset your firewall service loads, for example with an `include` line in `/etc/nftables.conf` for `nftables.service`.

trvd has no limit on worlds. Each world takes the lowest free port from `world.port_base` up, so 37001-37999 serves 999 worlds at once. Keep the range in sync with `world.port_base`, and widen it if more worlds run at once.

## 7. First accounts

trvd refuses accounts that aren't on its allow-list and remembers each refused login in memory. With redirection on (`tools/redirect.sh on`), log in once with the real client, then:

```sh
trvctl status
trvctl account pending
trvctl account allow-pending <token> --name <display name>
trvctl account list
```

`account pending` shows the refused logins with masked Glyph ids and a token for each. `allow-pending` allows the account behind a token. `trvctl account allow <glyph-account-id> --name <display name>` does the same when you already know the id; keep that id out of chats, issues and commit messages. `trvctl --help` lists every verb. trvctl needs membership in `trvd-admin` (or root), and `--socket` or `TRVD_ADMIN_SOCK` points it at another socket.

An allowed account's first entrance is meant to run through a relay import of its official profile, but this build has no relay. trvd refuses the first entrance and logs why (`relay.upstream_as` and `deploy/relay-import.conf` are for that relay). `trvctl import skip <account> --yes` marks the account imported with an empty profile, so its next login reaches the hub. A real import can follow later through `trvctl import arm` and `import apply`; their merge policy keeps what was played locally in between.

trvd builds every player from the install's class files and its database, into the hub entry of `world.entry_content`. A new player owns one starter class, `world.starter_class` (the knight by default). `trvctl account reset-profile <account> --yes` saves a snapshot in the database, then wipes the account's characters, inventory, collections and owned classes; the cornerstone stays. trvd refuses the reset while the account is online. The account's next login starts from the starter class again.

`trvctl net` shows how many bytes each player's connections moved on the wire (after deflate and framing, both ways), their rate, the world connection's round trip and the share of bytes the kernel retransmitted. It then shows the totals since the start and for the UTC day. The day totals survive restarts in `traffic.json` beside the database.

With `network.budget` in trvd.yaml, `trvctl net` also shows how much of the budget is used and where the period will end at the current pace. trvd warns (log, telemetry, a chat line to `admin.chat_accounts`) the first time the period passes 50, 75 and 90 %, but it never holds traffic back.

trvd keeps its telemetry in `/var/lib/trvd/telemetry`, one file a day, kept 30 days (`telemetry` in trvd.yaml). It records client calls trvd left unanswered, potential issues and what players use, and nothing that names a player, an account or an address. `trvctl telemetry summary` reads it, and `trvctl telemetry export -o telemetry.json` writes the last week as one file to hand on.

No timeout needs changing for the real client. trvd never drops a client for saying nothing (`timeouts.idle` is 0): the game client may send nothing at all once logged in. A client that vanished is found through TCP after `timeouts.dead_peer` (60 s).

### trvd's account service (auth.mode libre)

With `auth.mode: libre`, players no longer need Glyph or the hosts redirect. They start TRV from a launch kit and log in through the game's login window (docs/runbooks/players.md). At the first login they type a new username and password, then their invite code in the box. trvd refuses Glyph tickets for everyone.

```sh
sudo -u trvd trvd --config /etc/trvd/trvd.yaml auth init     # the ticket signing key
# trvd.yaml: auth.mode: libre, listen.auth: [127.0.0.1:8791], auth.public_url: https://<host>
trvd --config /etc/trvd/trvd.yaml auth kit --out ./libretrv-kit
trvctl invite create --uses 1 --days 7 --note friend      # or: trvctl auth signup open|off
trvctl account setup-code <account>                       # an account from the Glyph days keeps its profile
trvctl account password-reset <account>                   # a forgotten password: a one-time code for the box
trvctl account pending                                    # with auth.approval: sign-ups as signup-<id>
trvctl account allow-pending signup-<id>
trvctl auth status; trvctl auth sessions; trvctl auth revoke <account>
```

Put HTTPS in front of `listen.auth` (Caddy or `tailscale serve`) and list the proxy in `auth.trusted_proxies`. The game checks that the certificate names the host, not the chain. `trvctl auth ticket <account> -o FILE` writes a ticket for a test client's `-T`.

## 8. Remote players

A remote player runs Steam and Proton on their own Linux machine and points the same names (`dns/hostnames.txt`) at an address of the server that trvd listens on. `world.public_world_address` must be reachable by every client, the server's own included. The LAN address `10.0.1.12` works for all three cases below.

On the same LAN:

1. `listen.as` and `listen.world` in `trvd.yaml` include `10.0.1.12`, and `public_world_address` is `10.0.1.12`.
2. The player copies this repository's `tools/` and `dns/` directories and runs `tools/redirect.sh on 10.0.1.12`.

Over WireGuard, with the server at, say, `10.66.0.1` on `wg0` and the player at `10.66.0.2`:

1. Forward the WireGuard UDP port (51820 by default) on the router to the server.
2. Set the player's `AllowedIPs` to `10.66.0.1/32, 10.0.1.12/32`, so only TRV traffic uses the tunnel. Their Steam and Glyph traffic keeps going straight to the official servers.
3. On the server, allow the player in three places: `@FRIEND_ADDR@` in the nftables table (`10.66.0.2`), `access.allowed_cidrs` in `trvd.yaml` (`10.66.0.2/32`), and systemd. For systemd, `sudo systemctl edit trvd` and add:

   ```ini
   [Service]
   IPAddressAllow=10.66.0.0/24
   ```

4. The player runs `tools/redirect.sh on 10.0.1.12`. Their packets reach `10.0.1.12` through the tunnel and trvd answers them there.

Then allow the player's account as in step 7. Importing their profile through the relay would log their account in to the official servers from the server's public IP, so leave that for later.

## 9. Switching redirection

- Before playing on TRV, and for relay imports: `tools/redirect.sh on`.
- Before any official session, captures included: `tools/redirect.sh off`, then `tools/redirect.sh status`.
- Switch while the game is closed. A remote player switches on their own machine the same way.

dns/README.md explains how Proton picks up `/etc/hosts` and how to check every name with getent.

## 10. Updates and game patches

- New trvd build: rebuild, `sudo install` the binaries again, `sudo systemctl restart trvd`. To warn the players first, run `trvctl server shutdown --in 600 --restart --yes`. It counts down with the official lines and exits with status 75, which `Restart=on-failure` restarts; install the new binaries during the countdown. `--cancel` calls it off. `trvctl server lock` limits logins to staff while you test, across restarts, until `trvctl server unlock`.
- Back the database up before an update: `trvctl server backup` (docs/runbooks/backups.md).
- After a Steam patch, run `sudo trvd check-config --config /etc/trvd/trvd.yaml`. trvd matches the client build to a protocol profile by manifest version and exe hash. Without a profile for the manifest version it uses the newest profile and warns; the warning says how to add the profile. If the patch moved the key and IV, trvd finds them by their digests and warns too.
- Updated protocol files: copy `protocol/` to `/usr/local/share/trv/protocol` again and restart.

## Optional: an automatic backstop for raw captures

Raw captures and unredacted session files are deleted in the sitting that processes them. `trvcap extract` writes its unredacted output only to a tmpfs, `$XDG_RUNTIME_DIR/trvcap/<session>/`. As a per-user backstop for the 48 h rule:

```sh
install -D -m 0644 deploy/user-tmpfiles.d/trvcap.conf ~/.config/user-tmpfiles.d/trvcap.conf
systemctl --user enable --now systemd-tmpfiles-clean.timer
```

The daily clean then deletes anything under `$XDG_RUNTIME_DIR/trvcap` (`/run/user/<your uid>/trvcap`) that has neither been created nor modified for 20 h. That includes the files you keep, so move them out of the tmpfs the same day.

## Removing

```sh
sudo systemctl disable --now trvd
sudo rm /etc/systemd/system/trvd.service
sudo rm -rf /etc/systemd/system/trvd.service.d
sudo systemctl daemon-reload
sudo nft delete table inet trvd
sudo rm /etc/nftables.d/trvd.nft /etc/sysctl.d/trvd.conf
tools/redirect.sh off
```

Also remove the `include` line for `trvd.nft` from your firewall's ruleset if you added one. The port reservation stays in effect until the next reboot.

`/var/lib/trvd` (database and captures), `/etc/trvd`, the users and the groups stay until you delete them.
