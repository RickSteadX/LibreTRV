# Benchmark runbook: how many walking players trvd holds

`tools/bench.sh` starts a trvd of its own and logs in made-up players that walk in random directions, in more and
more worlds, adding players step by step until a check fails. It then says how many players trvd held and what ran
out first. The code is `crates/libretrv-bench`.

## Run it

Run every command from the repository root. `tools/bench.sh` builds into `target/bench`; delete that folder
when you are done.

1. `tools/bench.sh smoke` takes about 7 minutes: 1 tier world with 2, 4 and 16 players, then 2 worlds with 4. Its
   16-player step picks how later runs on this commit split the 6 CPU threads between trvd and the players.
2. `tools/bench.sh --refuse-if-busy` is the standard run, about 40 minutes: 1, 4 and 16 tier worlds, then 16 flat
   worlds with no ground and likely no mobs, each from 16 players (or 2 a world) doubling to 256. With
   `--refuse-if-busy` it will not start while the game or another trvd runs (your own server too); without it, it
   only warns.
3. `tools/bench.sh large --yes` goes up to 64 worlds and 512 players and takes up to 3 hours.
4. `tools/bench.sh fight` runs one tier world from 16 players up, the players walking within 64 blocks of the spawn
   round 8 visible puppets that fight fae they spawn beside them: the combat path and what it sends.
5. `tools/bench.sh potato` runs on a small machine itself (docs/runbooks/potato.md): one tier world from 2 players
   up, with `--split 3+1` (or `1+1` on a dual-core).

Two flags change how the players walk in any profile. `--ground` puts their feet on the land under them instead of
32 blocks above the spawn, so trvd reads the cells round their feet as a real player's. `--fresh` sends them on rays
past the pre-explore grid, out to the world's edge. Each ray takes a bearing no ray took before, so trvd keeps making
new ground.

The bench runs on CPU threads 5, 6, 7, 13, 14 and 15 at idle priority and nice 19, with at most 5 GiB for its trvd
and 3 GiB for the players, and no swap. It will not start with under 12 GiB of memory available or 20 GiB of disk
free, and it stops early under 6 GiB or 10 GiB. A potato's split is `3+1` (trvd on CPUs 0 to 2, the players on 3) or
`1+1` (CPU 0 and 1). There trvd gets 2 GiB at most and the players 1 GiB. The guards are 1 GiB and 2 GiB to start,
256 MiB and 1 GiB to stop. `TRV_BENCH_BIN` names a folder of trvd and trv-bench built elsewhere, which bench.sh then
uses as they are. Its trvd listens only on 127.0.0.2 (ports 26560 and 26601 to 26700)
with its own config, database and log, and never touches your trvd or the game. The players' sockets take local
ports from the same range as your trvd's world ports (37001 up); a world your trvd opens meanwhile skips a port
that is taken.

`tools/bench.sh check` says whether a run could start, and starts nothing. Ctrl-C ends a run and keeps what it
measured. `tools/bench.sh stop [RUN]` stops a run's units by the names its run.json records, the newest run's by
default.

## Where the results go

Each run gets a folder `~/.local/share/trv/bench/<UTC time>-<commit>/`:

- `report.md`: the run in plain words: each column's limit and what ran out first, the steps, what worlds cost idle,
  what ground costs to make, the unit costs, and the steps to read with care.
- `summary.csv`: one row per step, with the columns below.
- `run.json` (the setup), `steps.jsonl` (every phase's numbers) and a folder per column (`t01`, `t04`, `t16`, `f16`)
  with its trvd.yaml, trvd.log and `samples.jsonl`, one line a second.

`tools/bench.sh report [RUN]` writes the report again. `tools/bench.sh compare RUN_A RUN_B` writes `compare.md` and
`compare.json` beside run B: for each step both runs took, the values that changed by over 10 % and past the
step's own spread, as better or worse, and each column's limit in both. It refuses two runs whose machine, install,
split, caps, profile, walk or seed differ, unless given `--force`.

## What a step comes to

A step passes when every check held over the steady window. When one of trvd's checks did not, the step fails, and
that marks trvd's limit. No failure but a check without samples gives no-data. Invalid means the players' side was the
limit (late updates, its CPUs over 90 % busy); contended means the machine was busy. Neither is trvd's limit.

A step can also carry tags:

- `unsettled`: the warm-up did not settle.
- `after-overload`: the halfway step after a fail.
- `not-recovered`: trvd did not recover within 60 s for that halfway step, so it did not run.
- `early-stop`, `store-stuck`.
- `thin`: under 300 samples.
- `unstable`: its thirds' staleness more than twofold apart.
- `past-cap`: not started, as it would have ended past the time cap.

A limit reads "≥ 256, not reached" when no step failed, with the step that ended the ladder if one did.

## The columns of summary.csv

Times are in ms unless named, rates per second, memory in MiB. "The world thread" is trvd's one store thread,
which runs every world.

- `series`, `W`, `N`, `per_world_max`: tier or flat worlds, how many, the players, the most in one world.
- `outcome`, `tags`, `failed_check`: as above; the check that decided first.
- `samples`, `stale_p50_ms`, `stale_p99_ms`: how old each player's view of each other player was, sampled every
  200 ms. Normal is up to about 1.3 s; a step passes up to 1.5 s at the 99th percentile.
- `relay_p99_ms`, `matched_pct`: a move's time from one player to another, and the share of moves matched to their
  send. For diagnosis only.
- `confirm_p99_ms`: trvd's answer to each movement update.
- `tick_wait_p99_ms`, `think_late_p99_ms`: how long a movement waited for the world thread, how late its 40 ms
  round started.
- `store_busy_wall_pct`, `store_cpu_pct`, `gen_ms_s`: the world thread's busy share, its CPU, the ms a second it
  spent making ground.
- `trvd_cores`, `tokio_cores`, `bench_cores`: CPU cores used by all of trvd, its connection threads, the players.
- `trvd_anon_mib`, `trvd_mem_max_mib`: trvd's own memory, and its largest total.
- `deliveries_s`, `relays_s`, `delivery_ratio`: messages trvd handed out, the movement relays among them, and the
  share of the SetVelocity messages due that players received.
- `lossy_drops`, `ticks_dropped`, `outbox_p95_frames`, `closes`: messages dropped, movement updates dropped at the
  door, messages waiting for a player, players cut off for reading too slowly. 0 is good.
- `mobs_awake`, `login_p95_s`, `disconnects`, `failed_logins`, `combat_hits`: mobs awake, the step's logins, lost
  and failed players, and hits on players (0 expected).
- `world_kib_s_per_player`, `mapdata_kib_s_per_player`: what one player received on each connection.
