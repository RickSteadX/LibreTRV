# Installing troved

This sets up troved as a hardened systemd service on this host (CachyOS, systemd 262), with trovectl for administration. The game client keeps running under Proton as your own user; only its AuthServer names are redirected (dns/README.md). Commands are run from the repository root and work in bash and fish.

## 1. Build

```sh
cargo build --release -p troved -p trovectl -p trove-tools
```

This produces `target/release/troved`, `target/release/trovectl` and `target/release/trovecap` (the capture tool used by `tools/capture.sh`).

To have the telemetry export name the commit troved was built from, build it with `TROVED_COMMIT` set:

```sh
env TROVED_COMMIT=$(git rev-parse --short=12 HEAD) cargo build --release -p troved
```

## 2. Users, directories and the admin group

```sh
sudo install -m 0644 deploy/sysusers.d/troved.conf /etc/sysusers.d/troved.conf
sudo systemd-sysusers
sudo install -m 0644 deploy/tmpfiles.d/troved.conf /etc/tmpfiles.d/troved.conf
sudo systemd-tmpfiles --create /etc/tmpfiles.d/troved.conf
sudo usermod -aG troved-admin "$USER"
```

`systemd-sysusers` creates the system user and group `troved` and the group `troved-admin`. The tmpfiles step creates `/etc/troved` (root:troved 0750), `/etc/troved/secrets`, `/var/lib/troved` (troved:troved 0751) and `/var/lib/troved/golden` (troved:troved-admin 2770). Members of `troved-admin` may use trovectl; your new membership takes effect at your next login.

## 3. Configuration, protocol data and key material

```sh
sudo install -m 0640 -o root -g troved deploy/troved.example.yaml /etc/troved/troved.yaml
sudoedit /etc/troved/troved.yaml
```

Set at least `install.path`, the `listen` addresses, `world.public_world_address` and `world.entry_content`, the hub entry: the `troveps-world-entry/2` file that `trovecap world-entry --without-own-entity` cuts from a redacted capture. Set `world.base_stats` too: the players' base stats, the `troveps-base-stats/1` file that `trovecap base-stats` cuts from the same capture. Without it, troved's own base stats differ from the official ones at 18 stats. Every key is commented in `deploy/troved.example.yaml`. troved also reads the worlds' block palette and class table from the install at startup (`world.content: install`, read-only) and refuses to start when it cannot; `world.content: placeholder` exists for test installs without archives and is never for play.

The service can't see anything under `/home` except the game install, so the protocol files and the key material are installed outside it:

```sh
sudo install -d -m 0755 /usr/local/share/troveps
sudo cp -rT protocol /usr/local/share/troveps/protocol
sudo chmod -R u=rwX,go=rX /usr/local/share/troveps
sudo install -m 0640 -o root -g troved secrets/<key file> /etc/troved/secrets/
```

troved reads the framing key and IV from the game install, at the offsets the matching profile names, and checks both digests; the copy in `/etc/troved/secrets` is only a fallback for when that fails (troved then uses the first `*.yaml` key file there whose digests match the profile). Key files stay out of git and out of world-readable places.

## 4. Read access to the game install

`troved.service` sets `ProtectHome=tmpfs`: inside the service `/home` is an empty, read-only tmpfs, and `BindReadOnlyPaths=` mounts the install back in, read-only. `ProtectHome=yes` can't be used, because it makes `/home` inaccessible and no bind mount could reach the install. systemd performs the bind mount as root, so the install's parent directories need no extra permission, even though your home and Steam's directory are 0700. The `troved` user only needs read access to the install's own files and directories.

Steam installs the game world-readable. This check prints nothing when that is still true:

```sh
find ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live \( -type d ! -perm -o=rx \) -o \( -type f ! -perm -o=r \)
```

If it prints anything, or you prefer not to rely on "other" permissions, grant troved an ACL, plus a default ACL so files added by a patch inherit it:

```sh
sudo setfacl -R -m u:troved:rX ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live
sudo setfacl -R -d -m u:troved:rX ~/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live
```

Running troved by hand as the `troved` user, outside the unit, also needs search permission on every parent directory: `sudo setfacl -m u:troved:x` on `~`, `~/.local`, `~/.local/share`, `~/.local/share/Steam` and the rest of the chain down to `Live`. The unit itself never needs that.

## 5. Binaries and the service

```sh
sudo install -m 0755 target/release/troved target/release/trovectl /usr/local/bin/
sudo /usr/local/bin/troved check-config --config /etc/troved/troved.yaml
sed "s|@INSTALL@|$HOME/.local/share/Steam/steamapps/common/Trove/Games/Trove/Live|" deploy/troved.service | sudo tee /etc/systemd/system/troved.service >/dev/null
systemd-analyze verify /etc/systemd/system/troved.service
sudo systemctl daemon-reload
sudo systemctl enable --now troved
journalctl -u troved -f
```

`troved check-config` validates the configuration, fingerprints the install, finds the protocol profile for its build, checks the key and IV digests, reads the world content and checks the store path, and prints a summary without secrets; it exits non-zero on any problem and changes nothing. The `BindReadOnlyPaths=` path in the unit and `install.path` in `troved.yaml` must be the same directory. `Type=notify` means `systemctl start` returns once troved reports ready, which it does only after every listener and the admin socket are bound. If the admin endpoint stops while troved runs, troved logs an error, shuts down and exits with status 1, so `Restart=on-failure` brings it back with a working `trovectl`.

How the unit is hardened (details in comments in `troved.service`):

- `User=troved`, no capabilities at all (`CapabilityBoundingSet=` is empty; every port is above 1024), `NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `ProtectSystem=strict`, `SystemCallFilter=@system-service`, `RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6`.
- `IPAddressAllow=127.0.0.0/8 10.0.1.0/24` with `IPAddressDeny=any`: troved can talk to loopback and the LAN only. The WireGuard subnet and, during a relay import, the official servers are added by drop-ins.
- The admin socket `/run/troved/admin.sock` is mode 0660, group `troved-admin`. troved joins that group (`SupplementaryGroups=`) so it may hand the socket to it, and `ExecStartPre=+` gives the 0750 runtime directory the same group so admins can reach the socket.
- `ProtectProc=invisible`, `PrivateUsers=` and `PrivatePIDs=` are left off on purpose. troved checks an admin's supplementary groups through the connecting process's `/proc/<pid>/status`, and those options would hide it.

`systemd-analyze security troved.service` rates the unit 1.6 ("OK"); the remaining points are the network access and the two deliberate choices above.

## 6. Firewall

```sh
sudo install -m 0644 deploy/sysctl.d/troved.conf /etc/sysctl.d/troved.conf
sudo sysctl -p /etc/sysctl.d/troved.conf
sudo install -d -m 0755 /etc/nftables.d
sed -e 's|@LAN_CIDR@|10.0.1.0/24|' -e 's|@FRIEND_ADDR@|127.0.0.1|' deploy/nftables/troved.nft | sudo tee /etc/nftables.d/troved.nft >/dev/null
sudo nft -c -f /etc/nftables.d/troved.nft
sudo nft -f /etc/nftables.d/troved.nft
```

The sysctl file reserves 6560 and 37001-37999, so the kernel never uses them as ephemeral source ports for outbound connections. Linux takes those from 32768-60999 by default, which overlaps the world range: without the reservation, another program can hold a world port for an outbound connection, and troved then serves that world on the next free port.

The table accepts TCP 6560 and 37001-37099 from loopback, the LAN and `@FRIEND_ADDR@`, and drops every other connection attempt to those ports. Packets of established connections pass first, so replies to this host's own outbound connections are never caught by the port filter. It never accepts anything another firewall drops. If ufw, firewalld or your own nftables ruleset blocks inbound traffic, open those ports there for the LAN and the friend as well. Use `127.0.0.1` as `@FRIEND_ADDR@` until there is a friend address (it merges into the loopback range). To load the table at boot, include `/etc/nftables.d/troved.nft` from the ruleset your firewall service loads, for example an `include` line in `/etc/nftables.conf` for `nftables.service`. troved has no limit on worlds: each takes the lowest free port from `world.port_base` up, so 37001-37999 serves 999 worlds at once. Keep the range in sync with `world.port_base`, and widen it if more worlds run at once.

## 7. First accounts

troved refuses accounts that aren't on its allow-list and remembers each refused login in memory. With redirection on (`tools/redirect.sh on`), log in once with the real client, then:

```sh
trovectl status
trovectl account pending
trovectl account allow-pending <token> --name <display name>
trovectl account list
```

`account pending` shows the refused logins with masked Glyph ids and a token for each. `allow-pending` allows the account behind a token. `trovectl account allow <glyph-account-id> --name <display name>` does the same when you already know the id; keep that id out of chats, issues and commit messages. `trovectl --help` lists every verb. trovectl needs membership in `troved-admin` (or root), and `--socket` or `TROVED_ADMIN_SOCK` points it at another socket.

An allowed account's first entrance runs through the relay import (docs/03 §2.6 and §2.7). Before that login, fill `relay.upstream_as` from the S1 endpoint table and install `deploy/relay-import.conf` as its header describes. Remove the drop-in again when the import is done. Re-imports are admin-only: `trovectl import arm <account>`, one normal login, then `trovectl import apply <account>`.

The current troved build has no relay yet: it refuses a first entrance and logs why. For a test account, or to reach the hub before the relay exists (spike S4), `trovectl import skip <account> --yes` marks the account imported with an empty profile; a real import can follow later through `import arm` and `import apply`, whose merge policy keeps what was played locally in between.

troved builds every player from the install's class files and its own records, into the hub entry of `world.entry_content`; a new player owns one starter class, `world.starter_class` (the knight by default). `trovectl account reset-profile <account> --yes` wipes an account's characters, inventory, collections and owned classes, after saving a snapshot in the database; its cornerstone stays. troved refuses it while the account is online. The account's next login starts from the starter class again.

troved keeps its telemetry (client calls it left unanswered, potential issues, what players use; nothing that names a player, an account or an address) in `/var/lib/troved/telemetry`, one file a day, kept 30 days (`telemetry` in troved.yaml). `trovectl telemetry summary` reads it, and `trovectl telemetry export -o telemetry.json` writes the last week as one file to hand on.

No timeout needs changing for S4. troved never drops a client for saying nothing (`timeouts.idle` is 0): the game client may send nothing at all once logged in. A client that vanished is found through TCP after `timeouts.dead_peer` (60 s). docs/flows.md section 6 lists what S4 checks.

## 8. The friend

The friend runs Steam and Proton on their own Linux machine and points the same 12 names at an address of this host that troved listens on. `world.public_world_address` must be reachable by every client, this host's own included. The LAN address `10.0.1.12` works for all three cases below.

On the same LAN:

1. `listen.as` and `listen.world` in `troved.yaml` include `10.0.1.12`, and `public_world_address` is `10.0.1.12`.
2. The friend copies this repository's `tools/` and `dns/` directories and runs `tools/redirect.sh on 10.0.1.12`.

Over WireGuard, with this host at, say, `10.66.0.1` on `wg0` and the friend at `10.66.0.2`:

1. Forward the WireGuard UDP port (51820 by default) on the router to this host.
2. Set the friend's `AllowedIPs` to `10.66.0.1/32, 10.0.1.12/32`, so only TrovePS traffic uses the tunnel. Their Steam and Glyph traffic keeps going straight to the official servers.
3. On this host, allow the friend in three places: `@FRIEND_ADDR@` in the nftables table (`10.66.0.2`), `access.allowed_cidrs` in `troved.yaml` (`10.66.0.2/32`), and systemd. For systemd, `sudo systemctl edit troved` and add:

   ```ini
   [Service]
   IPAddressAllow=10.66.0.0/24
   ```

4. The friend runs `tools/redirect.sh on 10.0.1.12`. Their packets reach `10.0.1.12` through the tunnel and troved answers them there.

Then allow the friend's account as in step 7. Importing the friend's profile through the relay would log their account in to the official servers from this host's public IP; docs/09-milestones.md places that in phase 2.

## 9. Switching redirection

- Before playing on TrovePS, and for relay imports: `tools/redirect.sh on`.
- Before any official session, S1 captures included: `tools/redirect.sh off`, then `tools/redirect.sh status`.
- Switch while the game is closed. The friend switches on their own machine the same way.

dns/README.md explains how Proton picks up `/etc/hosts` and how to check every name with getent.

## 10. Updates and game patches

- New troved build: rebuild, `sudo install` the binaries again, `sudo systemctl restart troved`.
- After a Steam patch, run `sudo troved check-config --config /etc/troved/troved.yaml`. troved matches the client build to a protocol profile by manifest version and exe hash (docs/06). Without a profile for the manifest version it uses the newest profile and warns; the warning says how to add the profile. If the patch moved the key and IV, troved finds them by their digests and warns too.
- Updated protocol files: copy `protocol/` to `/usr/local/share/troveps/protocol` again and restart.

## Optional: an automatic backstop for raw captures

`tools/capture.sh purge` deletes raw captures in-session. As a per-user backstop for the 48 h rule:

```sh
install -D -m 0644 deploy/user-tmpfiles.d/trovecap.conf ~/.config/user-tmpfiles.d/trovecap.conf
systemctl --user enable --now systemd-tmpfiles-clean.timer
```

The daily clean then deletes anything under `$XDG_RUNTIME_DIR/trovecap` (`/run/user/<your uid>/trovecap`) that has neither been created nor modified for 20 h. That includes the files you keep, so move them out of the tmpfs the same day.

## Removing

```sh
sudo systemctl disable --now troved
sudo rm /etc/systemd/system/troved.service
sudo rm -rf /etc/systemd/system/troved.service.d
sudo systemctl daemon-reload
sudo nft delete table inet troved
sudo rm /etc/nftables.d/troved.nft /etc/sysctl.d/troved.conf
tools/redirect.sh off
```

Also remove the `include` line for `troved.nft` from your firewall's ruleset if you added one. The port reservation stays in effect until the next reboot.

`/var/lib/troved` (database and goldens), `/etc/troved`, the users and the groups stay until you delete them.
