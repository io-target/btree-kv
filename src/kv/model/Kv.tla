---- MODULE Kv ----
\* A model of `Store` (src/kv.rs): the order in which the tree and the log are written by commit and checkpoint,
\* and what `Store::open` finds after a crash. Kv.cfg names the rules and the size of the store that TLC checks.
\* An action ends where the code awaits; a write and its sync are one await where nothing else depends on the gap.
\* Any two tasks can interleave between actions, and a crash can come.
\*
\* The device: `dev` is what a read returns, `safe` is what a sync covered. A power loss keeps, loses or tears each
\* write that no sync covered, each alone, so they land in any order. A sync covers only the writes of its own caller;
\* the one in `Store::open` covers all.
\*
\* Left out, and why:
\* - Page contents: the tree is the list of batches applied to it. The rules ask which batches are in it, not which
\*   keys. The page code has tests of its own.
\* - Leaf deltas, the bitmap, the address of each page: the pages of a checkpoint are one place on the device, and
\*   the root slot says which tree it names. This takes from `tree` that no page of the latest checkpoint is written
\*   over, and that a page that is not the one named is seen, by its checksum.
\* - Units of more than one block, and the largest size of a unit, so all waiting records go into one: this keeps the
\*   ring small. So there is no pad unit at the end of the ring. The code syncs a pad before it writes the next unit.
\*   A torn unit is no unit here. The code clears its header, and syncs that, before it writes at its place.
\* - The checksum chain of the units: replay compares the LSN only. It takes more units than the code does.
\*   src/wal/model/Wal.tla is a model of these, and of units of several blocks, the pad and the torn unit.
\* - Bad reads and a device that breaks its word on `sync`: trusted.
\* - Damage. `Store::open` looks for units after the end of the replay when a root slot is not valid: it only reads,
\*   and after a crash it finds none.
\* - Errors, the poisoned store, a batch that never fits, the limit of dirty pages: they stop or delay a call, and
\*   change no order.
\* - `apply_unlogged` and the checkpoint hook: changes without a log record, which the rules do not speak about.
\* - `Store::create`: the model starts after it.
\* - A crash during `Store::open`: it is one step with the crash before it. Its only write clears a unit that the ring
\*   has no room for. There is none here: a unit takes one block, and there is no pad unit.
\* - That a call ever returns: only the order is checked.
\*
\* TLC checks this model, not the code. When the order in the code changes, change it here too. trace/KvTrace.tla
\* replays runs of the crash tests against this model: evidence that it is about the code, not a proof.
EXTENDS Naturals, Sequences

CONSTANTS
    Batches,     \* how many batches are applied, over all runs; a batch is its number, 1 to Batches
    Ring,        \* blocks of the log ring; a unit takes one block
    Checkpoints, \* how many checkpoints start, over all runs
    Crashes      \* how many crashes, of the power or of the process alone

VARIABLES
    \* on the device
    dev,      \* what a read returns now: every write that came back
    safe,     \* what a crash cannot take away: the writes that a sync covered
    \* in memory: lost in a crash
    mem,      \* the tree in memory: the batches in the order they were applied
    waiting,  \* `State::groups`: records appended and not yet in a unit
    ring,     \* `State::units`: the units in the ring, oldest first
    head,     \* `State::head`: where the next unit goes
    nextLsn,  \* `State::next_lsn`
    durable,  \* `State::durable`
    writing,  \* `State::writing`: a unit is on its way to the device
    seq,      \* `Core::seq`: the number of the latest checkpoint
    pc,       \* where the one checkpoint is
    frozen,   \* `frozen` in `checkpoint_now`: the last LSN in the tree the checkpoint writes
    image,    \* that tree
    start,    \* `start` in `checkpoint_now`: where replay starts after this checkpoint
    \* about the run: not in the code
    made,     \* batches applied so far, over all runs
    returned, \* batches whose `commit` returned
    ckpts,    \* checkpoints started
    crashes

vars == <<dev, safe, mem, waiting, ring, head, nextLsn, durable, writing, seq, pc, frozen, image, start,
          made, returned, ckpts, crashes>>
wal == <<waiting, ring, head, nextLsn, durable, writing>>
ckpt == <<seq, pc, frozen, image, start>>

Blocks == 0 .. Ring - 1
Range(s) == {s[i] : i \in 1 .. Len(s)}
IsPrefix(s, t) == Len(s) <= Len(t) /\ SubSeq(t, 1, Len(s)) = s

\* What a torn write leaves, or what was never written: not a unit, not a slot, not a tree.
NoUnit == [first |-> 0, ids |-> <<>>]
NoSlot == [ok |-> FALSE, seq |-> 0, lsn |-> 0, start |-> [block |-> 0, lsn |-> 1], tree |-> <<>>]
NoTree == <<0>>

\* `Store::create`: an empty log, and a checkpoint that says "nothing to replay"
Init ==
    /\ dev = [log |-> [b \in Blocks |-> NoUnit],
              img |-> [a \in 0 .. 1 |-> IF a = 0 THEN <<>> ELSE NoTree],
              slot |-> [a \in 0 .. 3 |-> IF a % 2 = 0 THEN [NoSlot EXCEPT !.ok = TRUE] ELSE NoSlot]]
    /\ safe = dev
    /\ mem = <<>> /\ waiting = <<>> /\ ring = <<>>
    /\ head = [block |-> 0, lsn |-> 1] /\ nextLsn = 1 /\ durable = 0 /\ writing = FALSE
    /\ seq = 0 /\ pc = "idle" /\ frozen = 0 /\ image = <<>> /\ start = head
    /\ made = 0 /\ returned = {} /\ ckpts = 0 /\ crashes = 0

\* ---------------------------------------------------------------- commit

\* `commit_with`: `tree.apply_if` with the gate `wal.check_room`, then `wal.append`. One step: no await in between.
Apply ==
    /\ made < Batches
    /\ Len(ring) < Ring \* `check_room`: the waiting records become one more unit
    /\ made' = made + 1
    /\ mem' = Append(mem, made')
    /\ waiting' = Append(waiting, [lsn |-> nextLsn, id |-> made'])
    /\ nextLsn' = nextLsn + 1
    /\ UNCHANGED <<dev, safe, ring, head, durable, writing, ckpt, returned, ckpts, crashes>>

\* `Wal::durable` up to the await in `write_unit`: `next_unit` puts every waiting record into one unit, and the unit
\* is written. The write is not safe yet.
StartUnit ==
    /\ ~writing /\ waiting # <<>>
    /\ LET last == waiting[Len(waiting)].lsn
           unit == [first |-> waiting[1].lsn, ids |-> [i \in 1 .. Len(waiting) |-> waiting[i].id]]
       IN /\ dev' = [dev EXCEPT !.log[head.block] = unit]
          /\ ring' = Append(ring, [at |-> head, last |-> last])
          /\ head' = [block |-> (head.block + 1) % Ring, lsn |-> last + 1]
    /\ waiting' = <<>> /\ writing' = TRUE
    /\ UNCHANGED <<safe, mem, nextLsn, durable, ckpt, made, returned, ckpts, crashes>>

\* `Wal::durable` after the await: the write and the sync of the unit came back.
FinishUnit ==
    /\ writing
    /\ LET unit == ring[Len(ring)]
       IN /\ safe' = [safe EXCEPT !.log[unit.at.block] = dev.log[unit.at.block]]
          /\ durable' = unit.last
    /\ writing' = FALSE
    /\ UNCHANGED <<dev, mem, waiting, ring, head, nextLsn, ckpt, made, returned, ckpts, crashes>>

\* `commit_with` returns, for every batch whose `wal.durable(lsn)` is over.
Return ==
    /\ returned' = returned \cup {mem[l] : l \in 1 .. durable}
    /\ returned' # returned
    /\ UNCHANGED <<dev, safe, mem, wal, ckpt, made, ckpts, crashes>>

\* ---------------------------------------------------------------- checkpoint

\* `Wal::position_after`
PositionAfter(lsn) ==
    LET later == {i \in 1 .. Len(ring) : ring[i].last > lsn}
    IN IF later = {} THEN head ELSE ring[CHOOSE i \in later : \A j \in later : i <= j].at

\* `Wal::release`
RECURSIVE Released(_, _)
Released(units, pos) == IF units = <<>> \/ units[1].at = pos THEN units ELSE Released(Tail(units), pos)

\* `freeze_step` and `at_freeze`: the tree of this step is the tree the checkpoint writes.
Freeze ==
    /\ pc = "idle" /\ ckpts < Checkpoints
    /\ ckpts' = ckpts + 1
    /\ frozen' = nextLsn - 1 /\ image' = mem /\ pc' = "pages"
    /\ UNCHANGED <<dev, safe, mem, wal, seq, start, made, returned, crashes>>

\* `write_pages`: the pages go where the latest checkpoint has none.
WritePages ==
    /\ pc = "pages"
    /\ dev' = [dev EXCEPT !.img[(seq + 1) % 2] = image]
    /\ pc' = "sync"
    /\ UNCHANGED <<safe, mem, wal, seq, frozen, image, start, made, returned, ckpts, crashes>>

\* the sync at the end of `write_pages`
SyncPages ==
    /\ pc = "sync"
    /\ safe' = [safe EXCEPT !.img = dev.img]
    /\ pc' = "log"
    /\ UNCHANGED <<dev, mem, wal, seq, frozen, image, start, made, returned, ckpts, crashes>>

\* `checkpoint_now` after `wal.durable(frozen)`: `position_after`, then `checkpoint_end` up to the writes of the slot and
\* of its copy: slot `a` has its copy at `a + 2`. The code awaits between the two writes. One step is enough here: a
\* crash after it can leave either write alone, and nothing else looks at the slots.
WriteSlot ==
    /\ pc = "log" /\ durable >= frozen
    /\ start' = PositionAfter(frozen)
    /\ LET new == [ok |-> TRUE, seq |-> seq + 1, lsn |-> frozen, start |-> start', tree |-> image]
       IN dev' = [dev EXCEPT !.slot = [a \in 0 .. 3 |-> IF a % 2 = (seq + 1) % 2 THEN new ELSE @[a]]]
    /\ pc' = "slot"
    /\ UNCHANGED <<safe, mem, wal, seq, frozen, image, made, returned, ckpts, crashes>>

\* The sync of the slot came back: `ckpt_done`, and `wal.release` in the same step.
SyncSlot ==
    /\ pc = "slot"
    /\ safe' = [safe EXCEPT !.slot = dev.slot]
    /\ seq' = seq + 1
    /\ ring' = Released(ring, start)
    /\ pc' = "idle"
    /\ UNCHANGED <<dev, mem, waiting, head, nextLsn, durable, writing, frozen, image, start, made, returned, ckpts,
                   crashes>>

\* ---------------------------------------------------------------- crash and open

\* What a write that no sync covered can leave: itself, what was there before, or neither.
Left(new, old, torn) == {new, old, torn}
Places(new, old, torn) ==
    LET open == {p \in DOMAIN new : new[p] # old[p]} \* only these have a choice: a ring can be large
        left == {f \in [open -> UNION {Left(new[p], old[p], torn) : p \in open}] :
                    \A p \in open : f[p] \in Left(new[p], old[p], torn)}
    IN {[p \in DOMAIN new |-> IF p \in open THEN f[p] ELSE new[p]] : f \in left}
\* Every device a crash can leave now. Each place is decided alone: the writes land in any order.
Outcomes ==
    {[log |-> l, img |-> i, slot |-> s] : l \in Places(dev.log, safe.log, NoUnit),
                                          i \in Places(dev.img, safe.img, NoTree),
                                          s \in Places(dev.slot, safe.slot, NoSlot)}

\* `Tree::open`: the valid slot, or copy, with the greater number.
Slot(d) ==
    LET valid == {a \in 0 .. 3 : d.slot[a].ok}
    IN IF valid = {} THEN NoSlot ELSE d.slot[CHOOSE a \in valid : \A b \in valid : d.slot[a].seq >= d.slot[b].seq]

\* `Wal::open` with the filter of `Store::open`: follow the units from `at`, apply the records after `lsn`.
\* It ends at the first block that is not the next unit, or after `n` units.
RECURSIVE Replay(_, _, _, _, _, _)
Replay(d, lsn, at, n, tree, units) ==
    LET unit == d.log[at.block]
        last == at.lsn + Len(unit.ids) - 1
        new == SelectSeq([i \in 1 .. Len(unit.ids) |-> [lsn |-> at.lsn + i - 1, id |-> unit.ids[i]]],
                         LAMBDA r : r.lsn > lsn)
    IN IF n = 0 \/ unit.first # at.lsn
       THEN [tree |-> tree, ring |-> units, head |-> at]
       ELSE Replay(d, lsn, [block |-> (at.block + 1) % Ring, lsn |-> last + 1], n - 1,
                   tree \o [i \in 1 .. Len(new) |-> new[i].id], Append(units, [at |-> at, last |-> last]))

\* `Store::open` on the device `d`. It also makes the two pages of each slot the same. The model leaves that out: `Slot` is
\* the same without it, and more crashes are checked.
\* The tree of a slot is its pages only if they are the pages it was written with.
Open(d) ==
    LET s == Slot(d)
        log == Replay(d, s.lsn, s.start, Ring, s.tree, <<>>)
    IN IF s.ok /\ d.img[s.seq % 2] = s.tree
       THEN [tree |-> log.tree, ring |-> log.ring, head |-> log.head, seq |-> s.seq]
       ELSE [tree |-> NoTree, ring |-> <<>>, head |-> s.start, seq |-> s.seq]

\* A new run on the device `d`: only what `open` found is in memory.
Restart(d) ==
    /\ crashes < Crashes
    /\ crashes' = crashes + 1
    /\ dev' = d
    /\ LET o == Open(d)
       IN /\ mem' = o.tree /\ ring' = o.ring /\ head' = o.head
          /\ nextLsn' = o.head.lsn /\ durable' = o.head.lsn - 1
          /\ seq' = o.seq
    /\ waiting' = <<>> /\ writing' = FALSE
    /\ pc' = "idle" /\ frozen' = 0 /\ image' = <<>> /\ start' = head'
    /\ UNCHANGED <<made, returned, ckpts>>

\* The power is lost, then `Store::open`.
Crash == \E d \in Outcomes : Restart(d) /\ safe' = d

\* Only the process dies, then `Store::open`: it reads writes that no sync covered, so it syncs first.
Die == Restart(dev) /\ safe' = dev

Next ==
    \/ Apply \/ StartUnit \/ FinishUnit \/ Return
    \/ Freeze \/ WritePages \/ SyncPages \/ WriteSlot \/ SyncSlot
    \/ Crash \/ Die

Spec == Init /\ [][Next]_vars

\* ---------------------------------------------------------------- the four rules

\* Visible before durable: a batch is in memory before its record is durable; `commit` returns only after.
VisibleBeforeDurable ==
    /\ durable <= Len(mem)
    /\ returned \subseteq {mem[l] : l \in 1 .. durable}

\* Order: apply order = LSN order = log order. (Replay order: `Recovery`.)
\* The record with LSN l holds the l-th batch of the tree, and the log holds the LSNs in order, with no gap.
Records ==
    LET unit(u) == [i \in 1 .. u.last - u.at.lsn + 1 |->
                       [lsn |-> u.at.lsn + i - 1, id |-> dev.log[u.at.block].ids[i]]]
        RECURSIVE all(_)
        all(us) == IF us = <<>> THEN <<>> ELSE unit(us[1]) \o all(Tail(us))
    IN all(ring) \o waiting
Order ==
    /\ \A i \in 1 .. Len(Records) : Records[i].lsn <= Len(mem) /\ mem[Records[i].lsn] = Records[i].id
    /\ \A i \in 1 .. Len(Records) - 1 : Records[i + 1].lsn = Records[i].lsn + 1
    /\ Records # <<>> => Records[Len(Records)].lsn = nextLsn - 1

\* Recovery: after any crash, open gives a prefix of the commits, and every commit that returned is in it.
Recovery == [][crashes' # crashes => IsPrefix(mem', mem) /\ returned \subseteq Range(mem')]_vars

\* Release: no unit that replay still needs is released. Whatever slot a crash leaves, the ring still holds the
\* place where its replay starts.
Release ==
    \A d \in Outcomes :
        LET at == Slot(d).start
        IN at = head \/ \E i \in 1 .. Len(ring) : ring[i].at = at
====
