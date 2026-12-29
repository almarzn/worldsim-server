------------------------------- MODULE Crash -------------------------------
(* Two rides that two zones own run into each other. The zones see each     *)
(* other's ride late, so they could disagree on whether there was a crash.  *)
(*                                                                          *)
(* Design: the zone of one ride, `a`, decides for both. It is the ride with *)
(* the lowest ID. It pushes `a` at once, and sends the push of `b` to the   *)
(* zone of `b` until that zone has answered. Before the answer it decides   *)
(* nothing more between the two. After it, it only looks at states of `b`   *)
(* that are at least as new as the moment it heard the answer. A push says  *)
(* which state of `b` it was decided from, and `b` ignores one from before  *)
(* the last push it took, or from before a server loaded it.                *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OnceEach: one contact never pushes a ride twice.                      *)
(*  - NeverAlone: no ride is pushed out of a contact that the other one is  *)
(*    never pushed out of.                                                  *)
(*  - Ends: every contact ends.                                             *)
(*                                                                          *)
(* A crash of the zone of `a` takes `a` back to before its push, while `b`  *)
(* may have taken its own: AlsoFirst then fails. A push that such a zone    *)
(* left on its way can also arrive during the next contact, and then `a` is *)
(* pushed twice out of that one. Both are accepted.                         *)
(*                                                                          *)
(* A crash of the zone of `b` can lose a push on its way: `b` ignores it.   *)
(* If the two still touch, `a` is pushed once more. That is accepted too,   *)
(* but `b` never takes one push twice. The save of `b` is from just before  *)
(* the crash here: an older one takes `b` back, as for a hit.               *)
(*                                                                          *)
(* The network loses, repeats and reorders everything. A message that is    *)
(* never taken is lost.                                                     *)
(*                                                                          *)
(* Taken for granted: a push finds the zone that owns `b`, as a hit does in *)
(* proofs/hit, and every zone reads the same clock.                         *)
EXTENDS Naturals, Sequences

CONSTANTS
    MaxContacts, MaxMoves, MaxCrashes,
    MaxOtherCrashes, \* of the zone of `b`
    CanPart,        \* the two can come apart before any push
    WaitForAnswer,  \* no new decision before the answer
    LookAfter,      \* a state of `b` from before the answer decides nothing
    CheckSeen,      \* `b` ignores a push decided from a state before the last push it took
    CarryPending,   \* `a` takes with it what it waits for when it changes zone
    CarryPush,      \* `b` takes with it the tick of the last push it took
    KeepSending,    \* the push is sent until the answer
    StartsAnew      \* a loaded `b` ignores a push decided from a state before the load

VARIABLES
    \* The zone of `b`
    contacts,   \* how many times the two came together
    touching,
    last,       \* the tick at which `b` last took a push
    \* The zone of `a`
    pending,    \* the push without an answer, or none
    after,      \* states of `b` from before this tick decide nothing
    seen,       \* the newest state of `b`
    \* The network
    states,     \* where `b` was at each tick: the contact it was in, or 0
    pushes, answers,
    \* What no program knows: how often each contact pushed each ride
    pushedA, pushedB,
    moves, crashes, otherCrashes

zoneB == <<contacts, touching, last, pushedB>>
zoneA == <<pending, after, seen, pushedA>>
network == <<states, pushes, answers>>
failures == <<crashes, otherCrashes>>
vars == <<zoneB, zoneA, network, moves, failures>>

Contacts == 1..MaxContacts
\* Every tick at which something is decided. Nothing else needs a clock.
now == Len(states)

None == [tick |-> 0, contact |-> 0]
NoPush == [tick |-> 0, contact |-> 0, seen |-> 0]
Then(c) == Append(states, c)
More(count, c) == [count EXCEPT ![c] = IF @ = 2 THEN 2 ELSE @ + 1]

Init ==
    /\ contacts = 0 /\ touching = FALSE /\ last = 0
    /\ pending = NoPush /\ after = 1 /\ seen = None
    /\ states = <<0>> /\ pushes = {} /\ answers = {}
    /\ pushedA = [c \in Contacts |-> 0] /\ pushedB = [c \in Contacts |-> 0]
    /\ moves = 0 /\ crashes = 0 /\ otherCrashes = 0

----------------------------------------------------------------------------
\* The rides come together, once the last contact is over for both.
Meet ==
    /\ contacts < MaxContacts /\ ~touching
    /\ contacts' = contacts + 1 /\ touching' = TRUE
    /\ states' = Then(contacts + 1)
    /\ UNCHANGED <<last, pushedB, zoneA, pushes, answers, moves, failures>>

Part ==
    /\ CanPart /\ touching /\ touching' = FALSE
    /\ states' = Then(0)
    /\ UNCHANGED <<contacts, last, pushedB, zoneA, pushes, answers, moves, failures>>

\* A push that `b` ignores is answered too, or it would be sent for ever.
Take(m) ==
    /\ m \in pushes
    /\ IF CheckSeen /\ m.seen < last
       THEN /\ answers' = answers \cup {m.tick}
            /\ UNCHANGED <<zoneB, states>>
       ELSE /\ last' = now + 1
            /\ touching' = (touching /\ contacts # m.contact)
            /\ pushedB' = More(pushedB, m.contact)
            /\ answers' = answers \cup {m.tick}
            /\ states' = Then(IF touching' THEN contacts ELSE 0)
            /\ UNCHANGED contacts
    /\ UNCHANGED <<zoneA, pushes, moves, failures>>

MoveB ==
    /\ moves < MaxMoves /\ moves' = moves + 1
    /\ last' = IF CarryPush THEN last ELSE 0
    /\ UNCHANGED <<contacts, touching, pushedB, zoneA, network, failures>>

\* `b` comes back from a save, and nothing says which pushes it took.
CrashB ==
    /\ otherCrashes < MaxOtherCrashes /\ otherCrashes' = otherCrashes + 1
    /\ states' = Then(states[now])
    /\ last' = IF StartsAnew THEN now + 1 ELSE 0
    /\ UNCHANGED <<contacts, touching, pushedB, zoneA, pushes, answers, moves, crashes>>

----------------------------------------------------------------------------
\* It misses any state, and never goes back.
See(t) ==
    /\ t > seen.tick
    /\ seen' = [tick |-> t, contact |-> states[t]]
    /\ UNCHANGED <<zoneB, pending, after, pushedA, network, moves, failures>>

Decide ==
    /\ seen.contact # 0
    /\ WaitForAnswer => pending = NoPush
    /\ LookAfter => seen.tick >= after
    /\ states' = Then(states[now])
    /\ pending' = [tick |-> now + 1, contact |-> seen.contact, seen |-> seen.tick]
    /\ pushedA' = More(pushedA, seen.contact)
    /\ pushes' = IF KeepSending THEN pushes ELSE pushes \cup {pending'}
    /\ UNCHANGED <<zoneB, after, seen, answers, moves, failures>>

Send ==
    /\ KeepSending /\ pending # NoPush /\ pending \notin pushes
    /\ pushes' = pushes \cup {pending}
    /\ UNCHANGED <<zoneB, zoneA, states, answers, moves, failures>>

Hear(m) ==
    /\ m \in answers /\ pending # NoPush /\ m = pending.tick
    /\ pending' = NoPush /\ after' = now
    /\ UNCHANGED <<zoneB, seen, pushedA, network, moves, failures>>

Lose(m) ==
    /\ m \in pushes /\ ~KeepSending /\ pushes' = pushes \ {m}
    /\ UNCHANGED <<zoneB, zoneA, states, answers, moves, failures>>

\* The next zone has no state of `b` yet.
MoveA ==
    /\ moves < MaxMoves /\ moves' = moves + 1
    /\ seen' = None
    /\ IF CarryPending THEN UNCHANGED <<pending, after>> ELSE pending' = NoPush /\ after' = 1
    /\ UNCHANGED <<zoneB, pushedA, network, failures>>

\* `a` goes back to before its contacts, and what its zone waited for is forgotten.
CrashA ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ states' = Then(states[now])
    /\ pending' = NoPush /\ seen' = None /\ after' = 1
    /\ pushedA' = [c \in Contacts |-> 0]
    /\ UNCHANGED <<zoneB, pushes, answers, moves, otherCrashes>>

----------------------------------------------------------------------------
Next ==
    \/ Meet \/ Part \/ MoveB \/ Decide \/ Send \/ MoveA \/ CrashA \/ CrashB
    \/ \E m \in pushes : Take(m) \/ Lose(m)
    \/ \E t \in 1..now : See(t)
    \/ \E m \in answers : Hear(m)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Decide) /\ WF_vars(Send)
    /\ WF_vars(See(now))
    /\ WF_vars(\E m \in pushes : m = pending /\ Take(m))
    /\ WF_vars(\E m \in answers : Hear(m))

OnceEach == \A c \in Contacts : pushedA[c] <= 1 /\ pushedB[c] <= 1

\* What is left of it when the zone of `b` crashes.
OnceOther == \A c \in Contacts : pushedB[c] <= 1

NeverAlone == \A c \in Contacts : pushedA[c] > 0 ~> pushedB[c] > 0

\* The other way round. A crash of the zone of `a` breaks it.
AlsoFirst == \A c \in Contacts : pushedB[c] > 0 ~> pushedA[c] > 0

Ends == touching ~> ~touching
=============================================================================
