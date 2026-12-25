# Benchmark runbook: how many players a world bears

The running trvd can fill one world with players it plays itself, while real players are on. They walk, fight and ride
about, the real players see them, and trvd measures what they cost. Up to 512 at a time, one test at a time.

## Run one

```sh
trvctl world list                                      # the world's name or number
trvctl bench run WORLD                                 # 8, 16, 32, then 64 players, 20 s measured at each
trvctl bench run WORLD --players 50,100,150 --hold 30 --do fight
```

Each step's players settle in for 12 s first, since many entering at once load the world in a way that says nothing of
how it bears them later. It prints a line at each step and takes the players out at the end, or on Ctrl-C. To watch from inside the game, set the
number by hand:

```sh
trvctl bench set 40 --world WORLD                      # start
trvctl bench set 100                                   # more, or fewer
trvctl bench show                                      # the last 10 seconds
trvctl bench stop
```

In game an admin types `!bench 40`, `!bench 100 fight`, `!bench` for the numbers (some 15 s later) and `!bench 0` to stop; it runs in the
world the admin stands in, its players gathered about that spot. A test left alone stops after 30 minutes (`--minutes`).

The players come in waves of 8. Each wave runs out from where they gather, in all directions, turns round at the end
and runs back to the start, again and again. `--do` picks how: `walk` runs 48 blocks out on foot, in sight of one another
(the most movement to relay); `fight` does too, and stops for the mobs on its way; `roam` rides 400 blocks out on mounts
(the most map to send); `mix`, the default, is half fight, a quarter walk, a quarter roam. `--hidden` keeps them all from
the real players' sight.

## Read it

| Column | What it is |
|---|---|
| VERDICT | `smooth`, `strained` (keeps up with little to spare), `overloaded` (moves come late or are lost) |
| TRVD CPU | trvd's processor time in percent of one core, all threads, without what playing the crowd took |
| WORLD | How busy the world's own thread is. A world has one, so at 100 % it is full however many cores there are |
| THINK P99 | The time the world takes to work out a think, in 99 of 100. One is due every 40 ms |
| LATE | Thinks that began over 40 ms late |
| MOVES P50/P99 | From one player's move to its arrival at another, without the network |
| SENT, CHUNKS/S | What the crowd was sent |
| MOBS | Awake and in all |

A world past its limit shows first in THINK P99 and LATE. `trvctl server metrics` names the jobs that take the time.

For scale, 512 players in a new tier 10 world on a 16-core server, a minute each: walking took 32 % of the world's
thread, the mix 57 %, all riding 61 %, moves arriving within 63 ms in 99 of 100. They were sent 20 to 34 MB a second in
all, up to 67 kB a second each, so upload runs out first on most lines.

## What it does not show

The crowd skips the login, and its clients run on the server's machine: they take processor time of their own there
(up to four threads) and no network. On a machine with few cores that makes the numbers worse than real players would.
Upload is the other limit: SENT over the head count is what one player needs.

The players use accounts of their own, which no login and no account list shows. What they earn is wiped when the test
stops, or at the next start if trvd ended first. The mobs they kill are the world's, so a busy world is a poor place to
test. No invasion comes to the world while a test runs, as each would bring an invader for every player.
