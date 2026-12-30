# Coverage of formal verification

Where the Verus contracts, the TLA+ models and the traced tests are, and
where they are thin.

## Contents

- [1. The page](#1-the-page)
- [2. The rules, and what checks each](#2-the-rules-and-what-checks-each)

## 1. The page

```sh
scripts/coverage.sh        # writes target/coverage.html
```

The page is made from the source, so it is in no commit. It shows where a
contract is present, not that the proofs pass: `scripts/verus.sh` and
`scripts/tla.sh` do.

| View | Shows | Filled by |
|---|---|---|
| Totals | How many shipped functions, and lines of them, are at each level: contract, safe only, trusted, or outside Verus | The script, from the source |
| Files | For each source file, the level of each function, and why Verus does not prove some | The script, from the source |
| Models | For each TLA+ model: its rules, its planted mistakes, and which tests are replayed against it | The script, from the model files and the test names |
| Rules | The table of section 2 | By hand; the script checks the names in it |
| Trusted | Every line of the trusted files and every function marked `external`, by layer | The script, from the source |

The view Trusted leaves out one thing: what the proofs assume of the bytes of
a buffer is in `src/io/device/proof.rs`, and [`design.md`](design.md),
section 64, says it.

A function outside Verus is *open* or *unreadable*. Open is a possible gap:
nobody wrote its contract, and no reason against one is listed. Unreadable
means that Verus cannot read the function today, so its label says nothing
about whether it is right:

| Unreadable | Why |
|---|---|
| Every `async fn` without a contract | Verus refuses most of those here |
| A function that borrows a `RefCell`, if `UNREADABLE` in `tests/contracts/mod.rs` names it | `std`'s `RefCell` is not supported |
| Every `fmt` of `Debug` and `Display` | `write!` and `debug_struct` are not supported. That of `Tree` borrows a `RefCell` |
| Everything in `src/uring.rs` | `unsafe` code, and the proofs run without the feature `uring` |

## 2. The rules, and what checks each

One row for each rule that spans the code. A cell of a check is empty, or
names its evidence as `file::name`, with `<br>` between two of them:

| Column | The name is |
|---|---|
| Verus proof | A function with a contract, in its source file |
| TLA+ rule | A rule in the `.cfg` of a model |
| Traced test | A crash test that `scripts/tla.sh` replays against the model of its layer |
| Plain test | Any other test |
| Lint | The lint, with no file. The script does not check it |

`scripts/coverage.sh` fails if a name is not there. It cannot see whether
the evidence proves the rule: that is the claim of whoever wrote the row.
The last column says what is still not covered.

| Rule | From | Verus proof | TLA+ rule | Traced test | Plain test | Lint | Not covered |
|---|---|---|---|---|---|---|---|
| No change spans an `.await` | `CLAUDE.md` | | | | `src/kv/tests.rs::a_batch_is_visible_before_it_is_durable`<br>`src/kv/tests.rs::commits_in_flight_are_recovered_in_lsn_order`<br>`src/tree/tree.rs::a_batch_is_seen_whole_or_not_at_all`<br>`src/tree/tree.rs::calls_in_flight_keep_the_tree_and_every_checkpoint_whole` | `clippy::await_holding_refcell_ref` | The lint sees a borrow that is held across an `.await`. It does not see two steps that must be one with an `.await` between them, nor state in a `Cell`. The `Kv` model takes apply and append as one step, and the traces cannot show an `.await` between the two: they note a batch only after its append |
| Visible before durable | `CLAUDE.md` | | `src/kv/model/Kv.cfg::VisibleBeforeDurable` | `src/kv/tests.rs::a_crash_at_any_write_keeps_every_acknowledged_commit` | `src/kv/tests.rs::a_batch_is_visible_before_it_is_durable` | | Only at the size of the model, and for the runs of the traced tests |
| Apply order = LSN order = WAL order = replay order | `CLAUDE.md` | | `src/kv/model/Kv.cfg::Order`<br>`src/kv/model/Kv.cfg::Recovery`<br>`src/wal/model/Wal.cfg::Replay` | `src/kv/tests.rs::a_crash_with_commits_and_checkpoints_in_flight_keeps_every_acknowledged_commit`<br>`src/wal/tests.rs::a_crash_keeps_every_durable_record_and_only_whole_records` | `src/kv/tests.rs::commits_in_flight_are_recovered_in_lsn_order`<br>`src/wal/tests.rs::records_come_back_in_order_with_their_lsn` | | Only at the size of the models. `Kv` replays by LSN only, and `Wal` has the chain of checksums but no batches: nothing joins the two models. A trace does not show which batch a record holds |
| Nothing read from the device may panic | `CLAUDE.md` | `src/tree/page.rs::validate`<br>`src/tree/page.rs::arrives`<br>`src/tree/core.rs::install`<br>`src/tree/delta.rs::entries`<br>`src/tree/delta.rs::apply`<br>`src/tree/meta.rs::decode`<br>`src/tree/meta.rs::decode_bits`<br>`src/tree/meta.rs::next_to`<br>`src/tree/meta.rs::in_tree`<br>`src/tree/meta.rs::dir_entry`<br>`src/tree/addr.rs::write_u64`<br>`src/tree/addr.rs::finish`<br>`src/tree/alloc.rs::from_bytes`<br>`src/tree/alloc.rs::toggle_runs`<br>`src/tree/batch.rs::decode`<br>`src/tree/batch.rs::next`<br>`src/wal/ring.rs::check_header`<br>`src/wal/ring.rs::check_unit`<br>`src/wal/ring.rs::deliver`<br>`src/wal/ring.rs::header_at`<br>`src/wal/ring.rs::behind`<br>`src/wal/ring.rs::same_header`<br>`src/kv.rs::read_superblock`<br>`src/kv.rs::decode_meta`<br>`src/kv.rs::replay_reaches` | | | `src/wal/tests.rs::damaged_bytes_end_the_replay_without_a_panic`<br>`src/tree/tree.rs::a_chain_that_names_an_interior_page_is_an_error_not_a_panic`<br>`src/tree/tree.rs::a_damaged_page_is_an_error_for_the_reads_that_need_it`<br>`src/tree/tree.rs::a_directory_that_names_a_delta_page_twice_is_an_error_at_open`<br>`src/tree/tree.rs::a_directory_that_names_a_free_delta_page_is_an_error_at_open`<br>`src/tree/tree.rs::a_slot_with_more_pages_than_the_device_is_an_error_at_open`<br>`src/tree/tree.rs::a_checkpoint_number_of_u64_max_is_refused_at_open_and_never_written`<br>`src/tree/tree.rs::a_tree_too_high_to_be_real_is_refused_at_open_and_never_written` | | `Tree::open`, `Wal::open` and `Store::open` have no contract. They take no number out of device bytes themselves: they call proved functions, and that they call them in the right order is not proved. Some arithmetic on such numbers stays in `src/tree/tree.rs`, `src/tree/core.rs` and `src/wal.rs`. No proof covers it: `docs/design.md`, section 60. In `src/tree/core.rs` only `check_entry`, `install` and twelve functions on plain numbers have a contract, and `no_tree_page` is proved not to panic. In `src/tree/core/cache.rs` every function has one, but what they ask of `core.rs` is proved in `install` only (section 63). `install` lets a page in only if it is the version and at the level that the parent names; the proof trusts that a buffer type of a caller keeps the rule of `IoBuf` (section 64). Any other page that is valid alone but wrong in its place is held by tests only. `check_header` asks its caller for a block inside the ring. In `read_unit` only the read before it, which the device refuses, sees to that; in `later_unit`, only a modulo |
| A failed write or a broken internal rule poisons the store | `CLAUDE.md` | `src/wal/ring.rs::end_write` | | `src/wal/tests.rs::a_crash_keeps_every_durable_record_and_only_whole_records` | `src/tree/tree.rs::a_crash_at_any_write_of_a_checkpoint_leaves_the_old_or_the_new_tree`<br>`src/kv/tests.rs::a_commit_that_is_dropped_at_its_log_write_poisons_the_store`<br>`src/kv/tests.rs::a_checkpoint_dropped_at_any_await_leaves_no_call_waiting` | | The tests see that `tree` refuses calls after a failed write of a checkpoint, and that `wal` refuses a record after a failed write of the log. The proof says only that `wal` keeps the failure, not that a later call looks at it. The tests see that `Store` refuses calls after a checkpoint or a log write that was dropped. No test sees the flag of `Store` after a failed write, nor what happens after a broken internal rule. Errors are in neither model |
| A checkpoint never writes over a page of the latest durable checkpoint | The second research note (#159), section 3.3 | | | | `src/tree/tree.rs::a_crash_at_any_write_of_a_checkpoint_leaves_the_old_or_the_new_tree`<br>`src/tree/tree.rs::heavy_changes_during_checkpoints_keep_every_checkpoint_whole_and_leak_no_page` | | The `Kv` model takes it from `tree`. The proof of the bitmap says that a page it hands out was free; nothing says when a page may become free |
| The keys of a child lie in the range its parent gives it | #137 | | | | `src/tree/tree.rs::the_check_finds_a_child_that_holds_keys_of_the_next_one`<br>`src/tree/tree.rs::a_put_into_a_leaf_below_the_first_separator_of_a_wrong_page_is_an_error` | | No proof and no model has the order of keys across pages: `validate` checks one page alone |
| What `open` does after a root slot is damaged | #157, #211 | | | | `src/kv/tests.rs::a_damaged_newest_slot_after_the_log_wrapped_is_an_error`<br>`src/kv/tests.rs::a_damaged_newest_slot_loses_nothing_while_the_log_is_whole`<br>`src/kv/tests.rs::a_damaged_older_slot_does_no_harm`<br>`src/kv/tests.rs::an_older_slot_with_a_number_that_is_too_high_is_an_error`<br>`src/kv/tests.rs::one_damaged_page_of_a_root_slot_loses_nothing_after_the_log_wrapped`<br>`src/kv/tests.rs::a_root_slot_written_only_once_is_repaired_and_no_commit_is_lost_without_an_error`<br>`src/kv/tests.rs::a_root_slot_that_open_repaired_survives_a_power_loss`<br>`src/kv/tests.rs::a_root_slot_that_cannot_be_read_is_read_from_its_copy`<br>`src/kv/tests.rs::a_slot_that_a_failed_repair_left_does_not_make_a_whole_newer_slot_an_error`<br>`src/kv/tests.rs::two_checkpoints_with_the_same_number_are_never_in_one_root_slot`<br>`src/tree/tree.rs::a_damaged_root_slot_falls_back_to_its_copy_and_then_to_the_other_slot` | | Neither model has damage: `Kv.tla` leaves it out and says so. A slot with a good checksum and a wrong number is found only if the two numbers do not differ by 1 and no page of the older slot is damaged |
| The device owns its buffers | `CLAUDE.md` | | | | | | The type `Device::Buf` holds it, so the compiler checks it. That the cache holds the buffer itself and not a copy is seen only by reading the code |
| Zero-copy budget | `CLAUDE.md` | | | | `tests/budget.rs::allocation_budget` | | The test counts allocations, not copies into memory that is there already |
| No runtime dependency | `CLAUDE.md` | | | | | | Held by reading the code only |
| Keep sharing possible later | `CLAUDE.md` | | | | | | Held by reading the code only |
| No `unsafe` outside `uring` and `tests/budget.rs` | `CLAUDE.md` | | | | | `unsafe_code` | Without the feature `uring`, `src/lib.rs` forbids it, and no `allow` gets past that. An `allow` on code that is built only with the feature does |
