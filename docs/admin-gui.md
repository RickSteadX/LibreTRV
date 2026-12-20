# Admin GUI

`trv-admin-gui` is a local web page for every admin method of trvd. Like trvctl, it talks to trvd only through
the admin socket, so trvd checks, refuses or audits every change the same way. It never opens the database or speaks the game protocol.

## Start it

On the host where trvd runs, as a user who may use the admin socket (root, trvd's user or the `trvd-admin`
group):

```
trv-admin-gui --socket /run/trvd/admin.sock
```

It prints a link, `http://127.0.0.1:8790/?token=...`. Open that link in a browser on the same host. Ctrl-C stops it.

- `--socket PATH`: trvd's admin socket (also `TRVD_ADMIN_SOCK`; default `/run/trvd/admin.sock`).
- `--listen ADDR`: where the page is served, `127.0.0.1:8790` by default. A non-loopback address is refused.
- `--allow-remote`: take a non-loopback address. The page is plain HTTP, so the token can be seen on the network.
  An SSH tunnel to the loopback address is the safer way to reach it from another machine.

## What it covers

One tab per area; each card is one admin method, and every call's JSON result goes to the log on the right.

| Tab | Methods |
|---|---|
| Server | `status`, `audit.tail`, `server.metrics`, `server.net` |
| Telemetry | `telemetry.report` as four cards (summary, calls with an "unanswered only" box, issues with their samples, usage with the histograms), each with a window of 1h, 24h, 7d, 30d or all; `telemetry.export`, the JSON shown with a copy button. Telemetry holds no player, account, address or health |
| Accounts | `account.list`, `import.status`, `account.privilege`, `account.collections` (the all-collections test switch), `account.reset_profile`, `account.allow`, `account.deny`, `account.pending`, `account.allow_pending`, `import.arm`, `import.cancel`, `import.apply`, `import.skip` |
| Sign-up | `auth.status`, `auth.signup` (open, by invite or off, approval on or off, kept over trvd.yaml), `invite.create` (the code shown once; an inviter counts its sign-ups as referrals), `invite.list`, `invite.revoke` (redeem codes too), `redeem.create` (a code whose claim each of N players redeems once with `/redeem`), `account.setup_code` (a setup or password-reset code for the name box), `auth.sessions` (live tickets), `auth.ticket` (a signed ticket for a test client), `auth.revoke`; waiting sign-ups are in Accounts' `account.pending` as `signup-<id>` |
| Players | who is online and where (`status` with `player.where`), `xp.grant`, `level.set`, `subclass.set`, `progression.show`, `progression.set`, `mastery.grant`, `mastery.set`, `wallet.grant`, `store.grant`, `claims.list`, `claims.grant`, `metrics.show`, `metrics.set` (a dragon's souls as `DragonSouls4`), `badges.list`, `badges.grant`, `titles.list`, `titles.grant`, `adventures.show`, `adventures.grant`, `adventures.complete`, `boards.show`, `boards.clear`, `daily.set`, `tome.set`, `rested.set` |
| Items | `item.search` with a pick list, `inventory.grant`, `gear.grant` (a piece named or random, every value optional, force), `gem.grant` (by element and size, or named), `inventory.list`, `inventory.remove`, `gear.restat` (a dry run unless its box is ticked) |
| Collections | `collection.list` (the switch, then per kind how many the account owns and which ones it earned without the switch, defaults marked), `collection.grant`, `collection.remove` |
| Worlds | `world.list`, `challenge.show`, `challenge.start`, `challenge.stop` (the hourly challenge, in every world), `pvp.show`, `pvp.open` (a PvP match), `world.tp`, `world.assign`, `world.create`, `world.pvp`, `world.protection`, `world.zone`, `world.dungeons`, `world.dungeon_place`, `world.place_object`, `cornerstone.import` (a file the page reads), `world.areas`, `world.protect`, `world.unprotect`, `world.reset`, `world.regen` |
| Mobs | `mob.list`, `mob.spawn`, `mob.titan`, `mob.despawn`, `mob.kill`, `tower.run` (the dungeon sweep's run of one kit's room) |
| Puppets | `puppet.list`, `puppet.add`, `puppet.status`, `puppet.remove`, `puppet.act` (every action), chat lines |

The bar at the top holds the current account, world and puppet; clicking a row of a list sets them, and new cards
start with them filled in.

The admin methods `mob.list`, `mob.spawn`, `mob.despawn` and `player.where` do for an account's player what the
player's `!spawn`, `!despawn` and `!where` chat commands do. trvd audits spawns and despawns.

Still only chat commands, with no admin method: `!drop` (loot on the ground), `!probe`, `!stamp`, `!unstamp`,
`!pickup` and `!blueprints`. `trvd check-config` is a trvd command, not an admin method.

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
