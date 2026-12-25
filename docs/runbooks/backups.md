# Backing up and restoring trvd's database

trvd keeps everything a player owns in one SQLite file, `store.db_path` (by default
`/var/lib/trvd/trvd.db`, WAL mode). trvd copies it while it runs; restoring a copy needs trvd
stopped. The commands are the system service's. For a `./libretrv` server the folder is `server/`,
owned by you, so leave out `sudo` and `-o trvd -g trvd`; trvctl is `./libretrv ctl`.

## Backups

- `trvctl server backup` writes a copy now. trvd copies the database with `VACUUM INTO` on a
  separate read-only connection, which gives one consistent snapshot while players go on playing.
  The copy goes into `store.backup_dir` (by default `backups` beside the database) as
  `trvd-<UTC time>.db` with mode 0600, and trvd checks it with `PRAGMA quick_check`. It then
  removes all but the newest `store.backup_keep` copies (7 by default) and leaves other files in
  the folder alone. The command prints the copy's path and size, and the audit log gets a
  `server.backup` row.
- `store.backup_every_h: N` in trvd.yaml writes one every N hours (0, the default, writes none).
  A failure is logged and audited; trvd goes on.
- A copy holds the accounts, profiles, worlds, clubs, market, sanctions and the audit log. It
  does not hold the files beside the database: `traffic.json`, the telemetry folder and
  `auth.secrets_dir` (the login keys). Copy those separately if you need them; a lost key folder means
  new keys and new launch kits for every player.
- Take copies off the machine now and then (`rsync`, `scp`): a copy on the same disk does not
  survive the disk.

## Restoring a copy

1. List the copies: `sudo ls -l /var/lib/trvd/backups/`. Pick one; copies are named by their UTC time.
2. Check it, read-only: `sudo sqlite3 -readonly /var/lib/trvd/backups/trvd-20261206T030000Z.db
   'PRAGMA integrity_check;'` must print `ok`.
3. Warn the players and stop trvd: `trvctl server shutdown --in 300 --yes`, or at once
   `sudo systemctl stop trvd`.
4. Keep the current database aside, with its WAL files:
   `sudo sh -c 'mkdir /var/lib/trvd/replaced && mv /var/lib/trvd/trvd.db* /var/lib/trvd/replaced/'`.
   Go on only once `sudo ls /var/lib/trvd` shows no `trvd.db`, `trvd.db-wal` or `trvd.db-shm`: step 5
   overwrites them.
5. Put the copy in place under the database's name, owned by trvd, mode 0600:
   `sudo install -o trvd -g trvd -m 0600 /var/lib/trvd/backups/trvd-20261206T030000Z.db
   /var/lib/trvd/trvd.db`. Do not copy a `-wal` or `-shm` file with it: a backup has none.
6. Start trvd: `sudo systemctl start trvd`. It migrates an older copy's schema forward at start.
   `trvctl status` and `trvctl account list` show it serving.
7. Once the players are back and all is well, remove `/var/lib/trvd/replaced`.

Everything after the copy's time is lost: logins, items, block edits, market sales, and the
bans and reports made since. A copy from a newer trvd than the one installed does not open (trvd
refuses a schema it does not know); install that trvd again first.

## Testing a copy without stopping trvd

Copy the backup again (trvd migrates a database it opens), and start a second trvd on a copy of
trvd.yaml whose `store.db_path` names that copy, with other listen ports, another admin socket
and `store.backup_every_h: 0`. Never point a second trvd at the live database.
