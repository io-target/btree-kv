---- MODULE WalTrace ----
\* Replays what the crash tests of `wal` did: each trace must be a behavior of Wal. The tests write the module WalTape,
\* with `Traces`, a sequence of traces, and `TapeRing`, the size of their ring (src/wal/tests/tape.rs); scripts/tla.sh
\* runs them, and then TLC on this. It is evidence that the model is about the code, not a proof: it speaks of these
\* runs only.
\*
\* An event is one step of the model, with the numbers of the real run; only a `durable` is none. It leaves TLC nothing
\* to choose. An event that the model does not allow has no next state, so the end of its trace is never reached.
\*
\* The limits in WalTrace.cfg are above what any run needs, and `MaxUnit` is that of the code. A run that goes over one
\* is refused.
\*
\* What a real run has and a trace does not, so that nothing here checks it:
\* - The checksums: the model makes its own, and a trace shows only which block and which LSN a unit has.
\* - The bytes of a record: the tests compare them.
\* - `Wal::create`: a trace starts after it, and no run has a second log.
\* - When a group is taken for its unit: `start` is noted at the first write for it.
\* - A sync that did not come back: the crash comes instead of it.
\* - The room in the ring, but for two things: the blocks in use after a release, and a record that the code takes and
\*   the model has no room for.
\* - Two callers at once: the runs have one, so no append, position or release comes while a unit is written.
\* The simulated device never loses a write that came back. The two tests with a write cache show such a loss.
EXTENDS Wal, WalTape, TLC

VARIABLES
    n, \* the trace
    i  \* its next event

At(p, block, lsn) == p.block = block /\ p.lsn = lsn

Step(e) ==
    CASE e[1] = "append" -> \* the LSN, the records of the last group with it, the blocks of its unit
            AppendAs(e[3] = 1, e[4]) /\ Len(log') = e[2] /\ Len(Last(waiting').recs) = e[3]
      [] e[1] = "start" -> StartUnit
      [] e[1] = "clear" -> Clear /\ torn = e[2] \* the block
      [] e[1] = "csync" -> SyncClear
      [] e[1] = "pad" -> \* its block and its LSN
            WriteAs(<<>>) /\ Head(todo).recs = <<>> /\ At(Head(todo).at, e[2], e[3])
      [] e[1] = "unit" -> \* its block, its first LSN, its records, and what each block after the first holds
            WriteAs(e[5]) /\ Len(Head(todo).recs) = e[4] /\ At(Head(todo).at, e[2], e[3])
      [] e[1] = "sync" -> Sync
      [] e[1] = "durable" -> durable >= e[2] /\ UNCHANGED vars \* the LSN
      [] e[1] = "take" -> \* the LSN, and the block and the LSN of the position after it
            TakeAfter(e[2]) /\ At(PositionAfter(e[2]), e[3], e[4])
      [] e[1] = "release" -> \* the position, and the blocks of the units that stay
            \E p \in held : At(p, e[2], e[3]) /\ ReleaseTo(p) /\ BlocksOf(ring') = e[4]
      [] e[1] = "open" -> \* the blocks the crash kept, where replay started, where it ended, the torn block
            \E p \in held : At(p, e[3], e[4]) /\ CrashTo(e[2], p) /\ At(head', e[5], e[6]) /\ torn' = e[7]

TraceInit == Init /\ n \in 1 .. Len(Traces) /\ i = 1

\* The line that TLC prints after the last event says that the trace is accepted.
TraceNext ==
    /\ n' = n /\ i' = i + 1
    /\ \/ i <= Len(Traces[n]) /\ Step(Traces[n][i])
       \/ i = Len(Traces[n]) + 1 /\ PrintT(<<"accepted", n>>) /\ UNCHANGED vars

TraceSpec == TraceInit /\ [][TraceNext]_<<vars, n, i>>
====
