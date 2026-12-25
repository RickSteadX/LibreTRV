# Admin GUI

`trv-admin-gui` is a local web page for every admin method of trvd. Like trvctl, it talks to trvd only through
the admin socket, so trvd checks, refuses or audits every change the same way. It never opens the database or speaks the game protocol.

## Start it

Build it once in the checkout. Then start it on the host where trvd runs, as a user who may use the admin socket
(root, trvd's user or the `trvd-admin` group; for a `./libretrv` server, the user who runs it):

```sh
cargo build --release -p libretrv-admin-gui
target/release/trv-admin-gui --socket /run/trvd/admin.sock     # a ./libretrv server: --socket server/admin.sock
```

It prints a link, `http://127.0.0.1:8790/?token=...`. Open that link in a browser on the same host. Ctrl-C stops it.

- `--socket PATH`: trvd's admin socket (also `TRVD_ADMIN_SOCK`; default `/run/trvd/admin.sock`).
- `--listen ADDR`: where the page is served, `127.0.0.1:8790` by default. A non-loopback address is refused.
- `--allow-remote`: take a non-loopback address. The page is plain HTTP, so the token can be seen on the network.
  An SSH tunnel to the loopback address is the safer way to reach it from another machine.

## What it covers

One tab per area; each card is one admin method, and every call's JSON result goes to the log on the right.

| Tab | What it does |
|---|---|
| Server | Status, the audit log, world threads, network use, announcements, the message of the day, the maintenance lock, reload, backup, shutdown |
| Telemetry | The report over 1 hour to 30 days, and its export. It holds no player, account, address or health |
| Accounts | List, allow, deny, pending sign-ups, privilege, all collections, profile reset, snapshots and restore, export, delete, import state |
| Sign-up | The sign-up switch, invites, redeem codes, setup and password-reset codes, live tickets |
| Moderation | Bans, mutes, kicks, trade blocks, renames, notes, a player's record, spam reports, address bans |
| Players | Who is online and where, `!` commands, XP and levels, progression, mastery, wallet, claims, badges, titles, adventures, leaderboards, clubs, gardens, trades and the market |
| Items | Item search, granting items, gear and gems, inventories, restat |
| Collections | What an account owns, granting and removing |
| Worlds | List, create, teleport, PvP, protection, dungeons, placed objects, cornerstone import, the hourly challenge, reset and regenerate |
| Mobs | List, spawn, despawn, kill, titans, a run of one Shadow Tower room |
| Puppets | Add, remove and drive test players; the load test ([runbook](runbooks/benchmark.md)) |

The bar at the top holds the current account, world and puppet; clicking a row of a list sets them, and new cards
start with them filled in.

The admin methods `mob.list`, `mob.spawn`, `mob.despawn` and `player.where` do for an account's player what the
player's `!spawn`, `!despawn` and `!where` chat commands do. trvd audits spawns and despawns.

`!drop` (loot on the ground), `!probe`, `!stamp`, `!unstamp`, `!pickup` and `!blueprints` have no method of their own:
the Players tab's "Run a ! command" card runs them, and any other `!` line, for a player who is online.
`trvd check-config` is a trvd command, not an admin method.

## Safety

- Every request needs the token printed at start. The link sets it as an `HttpOnly`, `SameSite=Strict` cookie for the
  page, and every API call also carries it in a header that another site's page cannot send, so no other web page can
  drive the GUI (CSRF). A `Host` header that does not name the loopback address and the GUI's port is refused (DNS
  rebinding), and so is an `Origin` other than the page's.
- The page loads nothing from elsewhere; its script and style are built into the binary and run under a strict
  content security policy.
- Destructive calls (regenerate, reset, reset profile, remove, deny, unprotect, despawn, an import that is not a dry
  run) ask first, and the GUI refuses them unless the page says the admin agreed.
- Results are trvd's admin results: a player's health only as a percentage, outside account ids masked. The log hides
  the outside id of `account.allow` and the text of a puppet's chat line. The GUI logs no request, parameter or result.
