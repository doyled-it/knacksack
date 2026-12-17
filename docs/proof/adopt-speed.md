# Adoption performance

Measured on macOS on December 16, 2026. The base binary was built with
`cargo build --release --locked --bin ks` at `74be3a5`. The legacy installer
populated a fresh scratch home with the same six roots as the first rehearsal.
The two agents had 17 and 16 native installations respectively. Each command
ran through `proof/lib.sh` with a scratch home and explicit scratch
configuration, state, and cache directories. The home audit reported
identical real agent configuration before and after the installation and dry
run. Active sessions also updated project trust entries, which the audit
excludes from the configuration hash.

## Baseline

| Run | Wall | Git | Agent CLIs | Other | Git calls | One-minute load, start to end |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| First rehearsal, dry | 265 s | 156.1 s | | | 953 | About 20 |
| First rehearsal, real | 712 s | 354.2 s | | | 1,127 | About 30 |
| Base, dry | 158.5 s | 106.4 s | 10.3 s | 41.8 s | 1,479 | 31.73 to 18.95 |

The first rehearsal reported summed Git times and had incomplete agent timing.
For the new baseline, lightweight wrappers recorded monotonic start and
finish times for each Git and agent process. Git and agent times are the
unions of their intervals. Other time is the elapsed wall time outside the
union of all subprocess intervals. It includes process startup, pipe handling,
scheduling, and work inside `ks`. The base dry run exited 0.

## Base dry run by repository

| Git subcommand | Native marketplace | Built-in marketplace | Upstream re-export | Other | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| `ls-remote` | 62 | 38 | 12 | 0 | 112 |
| `cat-file` | 320 | 166 | 80 | 0 | 566 |
| `ls-tree` | 223 | 143 | 45 | 0 | 411 |
| `for-each-ref` | 108 | 57 | 24 | 0 | 189 |
| `rev-parse` | 107 | 56 | 23 | 0 | 186 |
| `fetch` | 1 | 2 | 1 | 0 | 4 |
| `update-ref` | 2 | 2 | 2 | 0 | 6 |
| `init` | 1 | 1 | 1 | 0 | 3 |
| `rev-list` | 0 | 1 | 0 | 0 | 1 |
| `--version` | 0 | 0 | 0 | 1 | 1 |

- The 112 remote listings used six distinct commands against three URLs.
  Default HEAD was queried 43, 22, and 1 times, respectively. Tag
  advertisements were queried 19, 16, and 11 times, respectively.
- The native marketplace manifest was found by 34 identical tree lookups.
  Its object ID was passed to 34 size checks and 34 single-blob reads.
  The commit object at each repository's tip had 108, 57, and 24 individual
  type checks, respectively. Package tree reads already used 107
  `cat-file --batch` processes, each for one tree read.
- The 411 tree listings contained 70 distinct repository and argument
  combinations. One upstream package tree appeared 12 times and one native
  package subtree appeared 10 times. Each upstream dependency manifest path
  was queried separately 11 times at the same commit.
- Planning builds a separate catalog for each native copy and for later
  solves. Existing catalog memoization ends when each catalog is dropped.
  This repeats ref and catalog reads for copies with a common source while
  the native cache check still needs the evidence from each copy.
- Of the 19 agent processes, 17 listed the same agent's registered
  marketplaces. The remaining two listed installed plugins.

## Time outside the subprocesses

The macOS sampler could not attach to the release process. A second release
build from the same base added temporary timing spans in a scratch copy of the
source. The timed dry run took 150.0 s and exited 0 at a one-minute load of
14.31 to 11.20. Git occupied 101.8 s, agent calls occupied 7.5 s, and the
remaining 40.7 s were attributed to the innermost span on the main thread.
Worker subprocess intervals were also excluded. Times measure elapsed
waiting and execution together.

| Main-thread function or phase | Time outside subprocesses |
| --- | ---: |
| `Git::wait`, including exit polling and pipe drain | 27.57 s |
| `fetch_all`, including coordination with fetch workers | 7.42 s |
| `Git::execute` setup and cleanup outside `Git::wait` | 1.24 s |
| `GitCatalog::warm` coordinating tag discovery | 1.08 s |
| `resolve_and_lock_with` outside the measured child phases | 0.98 s |

The largest measured costs follow the Git subprocess count. Sharing successful
remote and catalog observations comes first, followed by reducing local
object reads and overlapping independent remote work. Native installation
evidence and the checks immediately before each removal stay separate.
