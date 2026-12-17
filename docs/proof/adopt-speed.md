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

## Measurement after each change

Each build started from a copy of the same native installation with an empty
managed cache. The dry run warmed that cache for the real run. Real runs used
a terminal and answered the adoption and trust prompts. The final release
binary was built at `8f9e654`. Git counts below are
for processes started by `ks`. Git processes started inside agent commands
are included in agent elapsed time.

| Build | Run | Wall | Git interval union | Git excluding batch lifetimes | Agent CLI time | Git calls | One-minute load, start to end |
| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |
| Base | Dry | 158.49 s | 106.35 s | 104.48 s | 10.30 s | 1,479 | 31.73 to 18.95 |
| Base | Real | 222.53 s | 103.15 s | 101.21 s | 61.57 s | 1,568 | 18.15 to 20.66 |
| Shared refs and marketplaces | Dry | 121.22 s | 64.84 s | 61.86 s | 9.59 s | 1,172 | 22.01 to 20.39 |
| Shared refs and marketplaces | Real | 166.09 s | 45.49 s | 42.47 s | 67.52 s | 1,256 | 23.27 to 19.70 |
| Batch objects and tree reuse | Dry | 63.74 s | 47.42 s | 28.24 s | 11.37 s | 556 | 23.73 to 18.32 |
| Batch objects and tree reuse | Real | 171.10 s | 156.59 s | 26.21 s | 94.51 s | 550 | 20.73 to 25.40 |
| Bounded ref probes | Dry | 97.66 s | 54.88 s | 33.69 s | 40.65 s | 556 | 23.69 to 36.08 |
| Bounded ref probes | Real | 179.12 s | 169.44 s | 26.32 s | 104.49 s | 550 | 32.63 to 45.03 |
| Shared native inventory | Dry | 71.72 s | 68.54 s | 41.69 s | 1.37 s | 556 | 42.15 to 34.34 |
| Shared native inventory | Real | 161.05 s | 159.48 s | 26.47 s | 84.22 s | 550 | 31.71 to 36.26 |

The Git interval union includes the lifetimes of persistent batch readers,
which sit idle between object requests. It can overlap agent time. The
column excluding batch lifetimes measures the other Git processes and
provides a consistent comparison across builds. Real agent time rose
by 27 seconds between the second and third builds while time in other Git
processes fell by 16 seconds.

With bounded probes, the three ref listings summed to 2.69 s and occupied
1.82 s of wall time. The batch stage ran the three listings sequentially in
2.05 s. The dry run for bounded probes overlapped the workspace verification
suite, and agent calls alone took 29 seconds longer than on the previous build.
Sharing the native registration list reduced the dry run from 19 agent
commands to three, and the real run from 156 agent commands to 140.
Removal still rechecks each candidate before uninstalling.

| Build and run | `ls-remote` | `cat-file` | Of which `--batch` | `ls-tree` | `for-each-ref` | `rev-parse` | Other Git |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Base, dry | 112 | 566 | 107 | 411 | 189 | 186 | 15 |
| Base, real | 117 | 605 | 107 | 463 | 190 | 190 | 3 |
| Shared refs and marketplaces, dry | 3 | 467 | 107 | 378 | 156 | 153 | 15 |
| Shared refs and marketplaces, real | 3 | 506 | 107 | 430 | 157 | 157 | 3 |
| Batch objects and tree reuse, dry | 3 | 159 | 3 | 70 | 156 | 153 | 15 |
| Batch objects and tree reuse, real | 3 | 160 | 3 | 70 | 157 | 157 | 3 |
| Bounded ref probes, dry | 3 | 159 | 3 | 70 | 156 | 153 | 15 |
| Bounded ref probes, real | 3 | 160 | 3 | 70 | 157 | 157 | 3 |
| Shared native inventory, dry | 3 | 159 | 3 | 70 | 156 | 153 | 15 |
| Shared native inventory, real | 3 | 160 | 3 | 70 | 157 | 157 | 3 |

The other dry-run calls comprised four fetches, three repository
initializations, six ref writes, one history listing, and one version
check. The other real-run calls comprised one fetch, one history listing,
and one version check.

Wall time depends on machine load. Git call count is the stable measure.
The dry run made 62% fewer Git calls, from 1,479 to 556 in both pairs.
Wall time fell from 158.49 s to 71.72 s in the first pair and from
221.25 s to 73.33 s in the replay. The real run made 65% fewer Git calls
and took 161.05 s, down from 222.53 s. Most of its time went to agent
commands and Git work and waits. The final run spent 84.22 s in agent
commands and 26.47 s in Git processes outside the batch readers.
The remaining roughly 50 s includes batch requests, process and pipe
waits, prompt handling, and other work inside the command. Agent time
rose from 61.57 s to 84.22 s between the base and final builds.

Every dry run exited 0. The real runs adopted 17 packages and
removed 32 native copies. They exited 1 because one agent could not
verify a managed copy of `code-simplifier`. The managed lockfiles matched
byte for byte across all five builds. The base and final dry previews
were identical. Their real output also matched after stripping terminal
progress redraws. The audited real agent settings had identical hashes
before and after each run.

## Interleaved dry-run replay

After the final real run, the base and final binaries each ran again
from a fresh copy of the same native installation with an empty managed
cache. The replays started at similar one-minute loads. Their previews
matched byte for byte, and each build reproduced its earlier Git counts.

| Build | Wall | Git interval union | Git excluding batch lifetimes | Agent CLI time | Git calls | One-minute load, start to end |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Base | 221.25 s | 148.41 s | 143.92 s | 12.16 s | 1,479 | 32.05 to 29.94 |
| Final | 73.33 s | 68.82 s | 43.87 s | 3.83 s | 556 | 29.98 to 43.34 |

This record covers two dry runs each for the base and final builds and
one real run per build. The final code passed formatting, Clippy with
warnings denied, and the full locked workspace test suite with two
test threads.

## Replay after merging the folder marketplace

After merging main at `94a9b54`, one release dry run from the same pristine
legacy installation exited 0 in 61.27 s. The one-, five-, and fifteen-minute
load averages were 35.12, 39.42, and 48.39 at the start and 38.44, 38.32,
and 47.25 at the end. The run made 556 Git calls, with the same counts per
subcommand as the earlier final replay, including three ref advertisements
and three batch readers.

The preview changed only in the source lines for ten re-exported package
rows. The merged renderer shows the upstream repository in `from` and the
catalog alias in `via`. The rest of the preview matched byte for byte,
including the selected versions and proposed manifest entries.

Folder manifests stay in the per-catalog folder cache. Shared marketplace
memoization applies to Git listings with a transport URL. Dependencies
declared by a folder entry can still resolve through that entry's folder
catalog when the entry itself fetches from Git.
