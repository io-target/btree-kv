---- MODULE Wal ----
\* A model of the log ring (src/wal.rs): units of several blocks, the pad unit before a wrap, a unit that a crash tears
\* and the clear of its header, the chain of checksums, and release. Wal.cfg names the rules and the size of the ring
\* that TLC checks.
\* An action ends where the code awaits. A release or an append can come between any two actions, and so can a crash.
\*
\* The device: `dev` is what a read returns, `safe` is what a sync covered. A power loss keeps or loses each block that
\* no sync covered, each alone, so a unit can be torn in every way. A sync covers the whole device: only the log writes
\* it.
\*
\* A block is zeroes, the first block of a unit, or a later one. The first block has the header, and it says what each
\* later block must hold: that is how the checksum in the header covers the whole unit. A later block holds only a
\* fill, and two units can have the same fill at the same place. So a later unit could make a torn one whole.
\*
\* Taken from the caller:
\* - After an open, it uses only the position it opened from, and those it asks for from then on.
\* - It asks for a position after an LSN that is durable.
\* - It syncs the device before it opens a log that a dead process left, so only the loss of power is a crash here.
\*
\* Left out, and why:
\* - Sizes in bytes: a group of records has a number of blocks, which can grow with each record. The code rounds up.
\* - The bytes of a record: it is a number here, and no two records are the same. So this does not show that a new log
\*   over an old one with the same id must not start with the same unit: the rest of the old log would chain to it.
\* - Two units with other bytes and the same checksum.
\* - The numbers in a header that go past the unit or the ring: a header is read here only where it was written. The
\*   code checks them, and has a proof for that.
\* - Bad reads, and a device that breaks its word on `sync`: trusted.
\* - `Wal::later_unit`, which looks for damage: it only reads, and changes no order.
\* - Errors, and callers that wait while a unit is written: they stop or delay a call, and change no order.
\* - A crash during `Wal::create`, and another log id on the same device.
\* - That a call ever returns: only the order is checked.
\*
\* TLC checks this model, not the code. When the order in the code changes, change it here too.
EXTENDS Naturals, Sequences

CONSTANTS
    Ring,    \* blocks of the ring
    MaxUnit, \* most blocks of one unit
    Records, \* how many records are appended, over all runs; a record is its number, 1 to Records
    Fills,   \* what a later block of a unit can hold; with one fill, all of them are the same: the worst case
    Crashes, \* how many crashes
    Logs     \* how many logs are created on the device, one after the other, with the same id

VARIABLES
    \* on the device
    dev,     \* what a read returns now: every write that came back
    safe,    \* what a crash cannot take away: the writes that a sync covered
    \* in memory: lost in a crash
    waiting, \* `State::groups`: the records of each group, and the blocks of its unit
    ring,    \* `State::units`: the units in the ring, oldest first
    head,    \* `State::head`: where the next unit goes, and how it chains
    durable, \* `State::durable`
    pc,      \* where the one `write_unit` is
    todo,    \* what it still has to write: the pad unit, if there is one, and the unit
    torn,    \* `Wal::torn`: the block of a torn unit where the replay ended, or None
    \* of the caller
    held,    \* the positions it can still open the log from
    \* about the run: not in the code
    log,     \* the record of each LSN of this log
    wasTorn, \* each unit that an open found torn: its block, and its first block's content
    made,    \* records appended so far, over all runs
    crashes,
    logs

vars == <<dev, safe, waiting, ring, head, durable, pc, todo, torn, held, log, wasTorn, made, crashes, logs>>

Blocks == 0 .. Ring - 1
None == Ring
IsPrefix(s, t) == Len(s) <= Len(t) /\ SubSeq(t, 1, Len(s)) = s
Last(s) == s[Len(s)]
RECURSIVE BlocksOf(_)
BlocksOf(units) == IF units = <<>> THEN 0 ELSE units[1].blocks + BlocksOf(Tail(units))

\* What a block can hold. The later blocks of the unit must hold the fills of `body`.
Bytes(f) == [first |-> FALSE, fill |-> f]
Zero == Bytes(0)
First(at, recs, body, pad) ==
    [first |-> TRUE, lsn |-> at.lsn, prev |-> at.prev, recs |-> recs, body |-> body, pad |-> pad]
\* The checksum of a unit. Two units have the same one only if all their bytes are the same: a record is appended
\* once, so a unit is known by its first record, and a pad unit by its LSN and the checksum before it.
Crc(recs, at) == IF recs = <<>> THEN <<at.lsn, at.prev>> ELSE <<recs[1]>>

\* `Position::START`
Start == [block |-> 0, lsn |-> 1, prev |-> <<>>]

\* `Wal::create` on a device of zeroes
Init ==
    /\ dev = [b \in Blocks |-> Zero] /\ safe = dev
    /\ waiting = <<>> /\ ring = <<>> /\ head = Start /\ durable = 0
    /\ pc = "idle" /\ todo = <<>> /\ torn = None
    /\ held = {Start}
    /\ log = <<>> /\ wasTorn = {} /\ made = 0 /\ crashes = 0 /\ logs = 1

\* ---------------------------------------------------------------- append

\* `Wal::append`: the record starts a group or joins the last one, and the unit of that group then takes `k` blocks.
\* The room is that of `State::needed`: each group may need a pad as large as its unit.
AppendAs(new, k) ==
    /\ made < Records
    /\ k \in 1 .. MaxUnit
    /\ ~new => waiting # <<>> /\ k >= Last(waiting).blocks
    /\ LET groups == IF new THEN Append(waiting, [recs |-> <<made + 1>>, blocks |-> k])
                     ELSE [waiting EXCEPT ![Len(waiting)] = [recs |-> Append(@.recs, made + 1), blocks |-> k]]
       IN /\ BlocksOf(ring) + 2 * BlocksOf(groups) <= Ring
          /\ waiting' = groups
    /\ made' = made + 1
    /\ log' = Append(log, made')
    /\ UNCHANGED <<dev, safe, ring, head, durable, pc, todo, torn, held, wasTorn, crashes, logs>>

\* ---------------------------------------------------------------- write

\* `Wal::durable` up to the first await: `next_unit` takes the oldest group. If its unit does not fit before the end of
\* the ring, a pad unit covers the rest, and the unit goes to block 0. Both are in the ring from now on.
StartUnit ==
    /\ pc = "idle" /\ waiting # <<>>
    /\ LET g == Head(waiting)
           pad == head.block + g.blocks > Ring
           at == IF pad THEN [block |-> 0, lsn |-> head.lsn, prev |-> Crc(<<>>, head)] ELSE head
           last == at.lsn + Len(g.recs) - 1
           padUnit == [at |-> head, blocks |-> Ring - head.block, last |-> head.lsn - 1, recs |-> <<>>]
           units == (IF pad THEN <<padUnit>> ELSE <<>>)
                    \o <<[at |-> at, blocks |-> g.blocks, last |-> last, recs |-> g.recs]>>
       IN /\ ring' = ring \o [i \in 1 .. Len(units) |->
                                 [at |-> units[i].at, blocks |-> units[i].blocks, last |-> units[i].last]]
          /\ todo' = units
          /\ head' = [block |-> (at.block + g.blocks) % Ring, lsn |-> last + 1, prev |-> Crc(g.recs, at)]
    /\ waiting' = Tail(waiting)
    /\ pc' = IF torn = None THEN "write" ELSE "clear"
    /\ UNCHANGED <<dev, safe, durable, torn, held, log, wasTorn, made, crashes, logs>>

\* `Wal::clear` in `write_unit`: the write of zeroes over the header of the torn unit
Clear ==
    /\ pc = "clear"
    /\ dev' = [dev EXCEPT ![torn] = Zero]
    /\ pc' = "csync"
    /\ UNCHANGED <<safe, waiting, ring, head, durable, todo, torn, held, log, wasTorn, made, crashes, logs>>

\* the sync of the clear came back
SyncClear ==
    /\ pc = "csync"
    /\ safe' = dev
    /\ torn' = None
    /\ pc' = "write"
    /\ UNCHANGED <<dev, waiting, ring, head, durable, todo, held, log, wasTorn, made, crashes, logs>>

\* The write of the pad unit or of the unit in `write_unit`, with these fills in its later blocks. A pad unit is one
\* block on the device, and the rest that it covers keeps what it had.
WriteAs(body) ==
    /\ pc = "write"
    /\ LET u == Head(todo)
           at == u.at.block
       IN /\ Len(body) = IF u.recs = <<>> THEN 0 ELSE u.blocks - 1
          /\ dev' = [b \in Blocks |-> IF b = at THEN First(u.at, u.recs, body, u.recs = <<>>)
                                      ELSE IF b > at /\ b <= at + Len(body) THEN Bytes(body[b - at])
                                      ELSE dev[b]]
    /\ pc' = "sync"
    /\ UNCHANGED <<safe, waiting, ring, head, durable, todo, torn, held, log, wasTorn, made, crashes, logs>>

\* The sync after it came back. After the pad unit, its unit is next; after the unit, `Wal::durable` moves the LSN.
Sync ==
    /\ pc = "sync"
    /\ safe' = dev
    /\ todo' = Tail(todo)
    /\ IF todo' = <<>> THEN pc' = "idle" /\ durable' = Head(todo).last ELSE pc' = "write" /\ UNCHANGED durable
    /\ UNCHANGED <<dev, waiting, ring, head, torn, held, log, wasTorn, made, crashes, logs>>

\* ---------------------------------------------------------------- positions and release

\* `Wal::position_after`
PositionAfter(lsn) ==
    LET later == {i \in 1 .. Len(ring) : ring[i].last > lsn}
    IN IF later = {} THEN head ELSE ring[CHOOSE i \in later : \A j \in later : i <= j].at

RECURSIVE Released(_, _)
Released(units, pos) == IF units = <<>> \/ units[1].at = pos THEN units ELSE Released(Tail(units), pos)

\* The caller asks for the position after a durable LSN, and may open the log from there later.
TakeAfter(lsn) ==
    /\ lsn \in 0 .. durable
    /\ held' = held \cup {PositionAfter(lsn)}
    /\ UNCHANGED <<dev, safe, waiting, ring, head, durable, pc, todo, torn, log, wasTorn, made, crashes, logs>>

\* `Wal::release`: the caller gives up every position before `pos`.
ReleaseTo(pos) ==
    /\ pos \in held
    /\ ring' = Released(ring, pos)
    /\ held' = held \ {ring[i].at : i \in 1 .. Len(ring) - Len(Released(ring, pos))}
    /\ UNCHANGED <<dev, safe, waiting, head, durable, pc, todo, torn, log, wasTorn, made, crashes, logs>>

\* ---------------------------------------------------------------- crash and open

\* `Shape::check_header`: the first block of the unit that should start at `at`
Fits(d, at) == LET b == d[at.block] IN b.first /\ b.lsn = at.lsn /\ b.prev = at.prev
\* `Shape::check_unit`: and the checksum fits
Whole(d, at) == Fits(d, at) /\ \A i \in 1 .. Len(d[at.block].body) : d[at.block + i] = Bytes(d[at.block].body[i])

\* `Wal::open`: follow the chain from `at`, for `n` units at most. It ends at the first block that is not the next unit;
\* if that is the header of one, the unit is torn.
RECURSIVE Read(_, _, _, _, _)
Read(d, at, n, recs, units) ==
    IF n = 0 \/ ~Whole(d, at)
    THEN [recs |-> recs, ring |-> units, head |-> at, torn |-> IF n > 0 /\ Fits(d, at) THEN at.block ELSE None]
    ELSE LET b == d[at.block]
             blocks == IF b.pad THEN Ring - at.block ELSE 1 + Len(b.body)
             last == at.lsn + Len(b.recs) - 1
         IN Read(d, [block |-> (at.block + blocks) % Ring, lsn |-> last + 1, prev |-> Crc(b.recs, at)], n - 1,
                 recs \o b.recs, Append(units, [at |-> at, blocks |-> blocks, last |-> last]))

\* The blocks that a crash can lose
Unsafe == {b \in Blocks : dev[b] # safe[b]}

\* The power is lost, and of the blocks that no sync covered only those of `kept` are there. Then `Wal::open` from
\* `pos`. It writes nothing, so it is one step with the crash.
CrashTo(kept, pos) ==
    /\ crashes < Crashes /\ pos \in held
    /\ crashes' = crashes + 1
    /\ LET d == [b \in Blocks |-> IF b \in kept THEN dev[b] ELSE safe[b]]
           o == Read(d, pos, Ring, <<>>, <<>>)
       IN /\ dev' = d /\ safe' = d
          /\ ring' = o.ring /\ head' = o.head /\ torn' = o.torn
          /\ durable' = o.head.lsn - 1
          /\ log' = SubSeq(log, 1, pos.lsn - 1) \o o.recs
          /\ wasTorn' = IF o.torn = None THEN wasTorn ELSE wasTorn \cup {[block |-> o.torn, unit |-> d[o.torn]]}
    /\ waiting' = <<>> /\ pc' = "idle" /\ todo' = <<>> /\ held' = {pos}
    /\ UNCHANGED <<made, logs>>

\* `Wal::create` on a device that has a log with the same id: the first block is cleared, and the rest stays. The units
\* of the old log have the LSNs of the new one, and only the chain tells them apart.
Create ==
    /\ logs < Logs
    /\ logs' = logs + 1
    /\ dev' = [dev EXCEPT ![0] = Zero] /\ safe' = dev'
    /\ waiting' = <<>> /\ ring' = <<>> /\ head' = Start /\ durable' = 0
    /\ pc' = "idle" /\ todo' = <<>> /\ torn' = None
    /\ held' = {Start} /\ log' = <<>> /\ wasTorn' = {}
    /\ UNCHANGED <<made, crashes>>

AppendRecord == \E new \in BOOLEAN, k \in 1 .. MaxUnit : AppendAs(new, k)
WriteUnit ==
    /\ pc = "write"
    /\ \E body \in IF Head(todo).recs = <<>> THEN {<<>>} ELSE [1 .. Head(todo).blocks - 1 -> Fills] : WriteAs(body)
Take == \E lsn \in 0 .. durable : TakeAfter(lsn)
Release == \E pos \in held : ReleaseTo(pos)
Crash == \E kept \in SUBSET Unsafe, pos \in held : CrashTo(kept, pos)

Next ==
    \/ AppendRecord \/ StartUnit \/ Clear \/ SyncClear \/ WriteUnit \/ Sync
    \/ Take \/ Release
    \/ Crash \/ Create

Spec == Init /\ [][Next]_vars

\* ---------------------------------------------------------------- the rules

\* Replay: whatever a crash keeps, and from whatever position the caller holds, open gives the records from that
\* position on, in order, with no gap and none that the log did not have, and every durable one is there.
Replay == [][crashes' # crashes => IsPrefix(log', log) /\ Len(log') >= durable]_vars

\* Position: the position after a durable LSN skips no record. This is for each LSN whose next record is not released.
Position ==
    LET first == IF ring = <<>> THEN durable ELSE ring[1].at.lsn - 1
    IN \A lsn \in first .. durable : PositionAfter(lsn).lsn <= lsn + 1

\* Torn: a unit that an open found torn never becomes whole.
Torn ==
    \A t \in wasTorn :
        ~(dev[t.block] = t.unit /\ \A i \in 1 .. Len(t.unit.body) : dev[t.block + i] = Bytes(t.unit.body[i]))
====
