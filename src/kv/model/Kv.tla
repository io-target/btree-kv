---- MODULE Kv ----
\* A first, small model of `Store::commit` (src/kv.rs): batches are numbered by LSN, 1 to Batches.
\* Left out: checkpoint, crash and replay, a full log, errors, changes without a log record.
EXTENDS Naturals

CONSTANT Batches \* how many batches the model commits

VARIABLES
    applied, \* LSN of the last batch in the tree in memory: tasks can read it
    durable  \* LSN of the last batch that is durable in the log

Init == applied = 0 /\ durable = 0

\* `tree.apply_if` and `wal.append`: one step, with no await in between
Apply == applied < Batches /\ applied' = applied + 1 /\ UNCHANGED durable

\* `wal.durable(lsn)`: one sync can make more than one batch durable
Sync == \E lsn \in durable + 1 .. applied : durable' = lsn /\ UNCHANGED applied

Next == Apply \/ Sync

\* Visible before durable: a batch is never durable before tasks can read it.
VisibleBeforeDurable == durable <= applied
====
