---
name: shared-threads
description: Check threads of one program that share work, with Shuttle, which tries the orders their steps can take. Use before and after any change to `zone-server/src/crew.rs`, and when code in any crate starts to share an atomic, a lock or a channel between threads.
---

# Threads that share work

A zone server walks its players on several threads (`zone-server/src/crew.rs`). The promise: **each walker ends where it would with one thread, and the tick ends, whatever the other threads do.** If it breaks, a player jumps to the place of another, or the whole zone freezes. A normal test meets few of the orders in which threads can run.

## Run

```bash
cargo test -p worldsim-zone-server --lib crew
```

`mise run check` runs it too. In these tests, Shuttle replaces the threads, the counter and the channels of the real code, at the top of `crew.rs`. A share is 2 walkers there, and 64 in the program.

| Test | What it covers |
|---|---|
| `every_order_of_one_tick_gives_the_same_places` | Every order, for one tick: one helper and 3 shares, then a helper that takes work and never answers, one that sleeps, one that is gone, and 4 shares |
| `many_orders_of_two_ticks_give_the_same_places` | 10,000 orders drawn from one seed, for two ticks and 4 shares: 3 helpers, then the bad ones |

It does not cover:

- **How the processor reorders memory.** Shuttle runs one step after the other. The counter is `Relaxed`, and may be: only its own value counts, and the moves travel through a channel.
- **Real threads.** `zone-server/tests/simulation.rs` runs 1, 2, 3 and 8 of them.

## When it fails

- `deadlock!`: a thread waits for another that never answers. The caller must never wait for a helper.
- Places that differ: a result went to the wrong share, or came from an earlier tick.

Shuttle prints a schedule. Give it to `shuttle::replay` to run that order again. Fix the code, not the test: fewer shares or fewer orders is not a fix.

## Seen to fail

| Break it like this | What happens |
|---|---|
| Wait with `recv` for the shares that are missing | Deadlock |
| Add results in the order they come | Places differ |
| Keep one results channel for all ticks | Places of the last tick come back |

Two threads that take the same share change nothing: both work out the same places.

## Coverage

| Code | Check | Compared at |
|---|---|---|
| `Crew`, `Round` and `help` in `zone-server/src/crew.rs` | The two tests above | `01d1f21` |
| `Gateway::round` in `gateway/src/lib.rs` | None needed. Each player is a `&mut` that one thread holds at a time, and the compiler checks it | `62ee8e5` |
| `Socket` in `zone-server/src/main.rs` | None needed. One thread reads and hands each datagram over through a channel, and nothing else is shared. A full channel loses the datagram, as a full socket does | `62ee8e5` |

If the code changed after that commit, read it again before you trust a pass, then move the commit forward. If you share something new between threads, add a check and a line here.
