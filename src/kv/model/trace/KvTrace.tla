---- MODULE KvTrace ----
\* Replays what the crash tests of `kv` did on the simulated device: each trace must be a behavior of Kv.
\* The tests write the module KvTape, with `Traces`, a sequence of traces (src/kv/tests/tape.rs); scripts/tla.sh runs
\* them, and then TLC on this. It is evidence that the model is about the code, not a proof: it speaks of these runs only.
\*
\* An event is one step of the model, with the numbers of the real run; only a `ret` can be none, see there. The only
\* thing TLC chooses is which device a crash leaves. An event that the model does not allow has no next state, so the
\* end of its trace is never reached.
\*
\* The limits in KvTrace.cfg are above what any run needs. A run that goes over one is refused.
\*
\* What a real run has and a trace does not, so that nothing here checks it:
\* - The size of a unit: it takes one block here, and its block is its number in the run. The runs do not fill the ring,
\*   so nothing wraps, and there is no pad unit: the recorder panics at one.
\* - The clear of a torn unit, and its sync: a torn unit is no unit here, so the recorder leaves both out.
\* - A group of records that is cut because a unit is full: no run has one. It would be refused at `unit`.
\* - Which pages a checkpoint writes, and changes without a log record, such as those of the checkpoint hook.
\* - The checksum in the position where replay starts: the model has none.
\* - When the tree is frozen: `freeze` is noted at the first write or sync of the checkpoint, so what the store does
\*   between the two seems to come before the freeze.
\* - The sync at the start of `Store::open`: the recorder leaves it out. Tests of `kv` with a cached device check it.
\* - Which batch a record holds: the tests compare what is in the store.
\* - `Wal::release`: the model does it at `ssync`, and nothing shows if the code does.
\* The simulated crash never loses a write that came back, so the runs show only some of the crashes of the model.
EXTENDS Kv, KvTape, TLC

VARIABLES
    n, \* the trace
    i  \* its next event

\* `Store::create` leaves checkpoint 2, and the model starts with 0.
Created == 2

Step(e) ==
    CASE e[1] = "apply" -> \* the LSN
            Apply /\ nextLsn = e[2]
      [] e[1] = "unit" -> \* the number of the unit, its first LSN, how many records: all that wait
            StartUnit /\ head = [block |-> e[2], lsn |-> e[3]] /\ Len(waiting) = e[4]
      [] e[1] = "usync" -> FinishUnit
      [] e[1] = "ret" -> \* the LSN. `Return` is for all that are durable, so it may have come with an earlier event
            /\ e[2] <= Len(mem)
            /\ IF mem[e[2]] \in returned THEN UNCHANGED vars ELSE Return /\ mem[e[2]] \in returned'
      [] e[1] = "freeze" -> Freeze
      [] e[1] = "pages" -> WritePages
      [] e[1] = "psync" -> SyncPages
      [] e[1] = "slot" -> \* the page it is written to, its number, its LSN, and the unit and the LSN where replay starts
            /\ WriteSlot
            /\ e[2] = (seq + 1) % 2 /\ e[3] = seq + 1 + Created /\ e[4] = frozen
            /\ start' = [block |-> e[5], lsn |-> e[6]]
      [] e[1] = "ssync" -> SyncSlot
      [] e[1] = "open" -> \* the LSN of the checkpoint it found, and the last LSN after the replay
            Crash /\ Slot(dev').lsn = e[2] /\ nextLsn' = e[3] + 1

TraceInit == Init /\ n \in 1 .. Len(Traces) /\ i = 1

\* The line that TLC prints after the last event says that the trace is accepted. More than one device can fit what
\* `open` found; one that gets to the end is enough.
TraceNext ==
    /\ n' = n /\ i' = i + 1
    /\ \/ i <= Len(Traces[n]) /\ Step(Traces[n][i])
       \/ i = Len(Traces[n]) + 1 /\ PrintT(<<"accepted", n>>) /\ UNCHANGED vars

TraceSpec == TraceInit /\ [][TraceNext]_<<vars, n, i>>
====
