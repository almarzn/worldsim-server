------------------------------- MODULE PileUp -------------------------------
(* Several rides run into one ride `b` of another zone. proofs/crash looks   *)
(* at two rides; this looks at what the others do to them.                   *)
(*                                                                          *)
(* Design: each ride that runs into `b` has its own push, which waits for   *)
(* its own answer. A push says what the crash changed, not only where it    *)
(* left `b`, so `b` can take several, in any order, and all of them count.  *)
(* A zone that pushed `b` goes on from where that left it, its "guess",     *)
(* until `b` shows all that the zone decided. A zone that has no guess      *)
(* waits for that before any of its rides hits `b`.                         *)
(*                                                                          *)
(* Where `b` is, is the set of the contacts that pushed it. A contact is    *)
(* there if `b` has had the pushes in `needs`, and none of those in `ends`. *)
(* Every choice of `needs` and `ends` is looked at. A ride can take any     *)
(* time to run into `b`: that is a decision that comes late.                *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OnceEach: one contact never pushes a ride twice.                      *)
(*  - NeverAlone: whoever is pushed out of a contact, `b` is too.           *)
(*  - NoneLost: a push never undoes another one.                            *)
(*  - NotOver: a zone decides no contact that a push it knows of has ended. *)
(*  - Ends: every contact ends.                                             *)
(*                                                                          *)
(* A zone does not know at once what another zone decided. Both pushes then *)
(* count, even if the first one would have ended the second contact.        *)
(*                                                                          *)
(* A crash of the zone of `b` can lose a push, as in proofs/crash.          *)
(*                                                                          *)
(* The network loses, repeats and reorders everything. A message that is    *)
(* never taken is lost. A push is on its way from the decision on: that it  *)
(* is sent again is in proofs/crash. So is a crash of a zone that decides.  *)
(* A push finds the zone that owns `b`, and every zone reads one clock.     *)
EXTENDS Naturals, Sequences

CONSTANTS
    Contacts,       \* 1..n
    Rides,          \* those that run into `b`: 1..n
    Zones,          \* those that they can be in: 1..n
    MaxMoves, MaxCrashes,
    GoesByGuess,    \* a zone looks at where its pushes left `b`
    OthersWait,     \* without a guess, no ride hits a `b` that does not show all the pushes yet
    DropGuess,      \* a guess goes when a ride comes that pushed `b` elsewhere
    BothCount,      \* a push that did not see another one adds to it
    LastOfEach      \* `b` compares a push with the last one of the same ride

VARIABLES
    of, needs, ends, \* of each contact: its ride, and the pushes that begin and end it
    \* The zone of `b`
    has,        \* the pushes that made the place of `b`
    knocked,    \* the tick of the last one
    last,       \* the same for each ride
    loaded,     \* the tick at which a server loaded `b`
    \* The zones that decide
    in,         \* the zone of each ride
    pending,    \* by zone and ride: the push without an answer, or none
    after,      \* by zone: no older state of `b` has all of its pushes
    bothAfter,  \* by zone and ride: no older state of `b` decides anything for this ride
    seen,       \* by zone: the tick of the newest state of `b`
    guess,      \* by zone: where its pushes left `b`, or none
    \* The network
    states, pushes, answers,
    \* What no program knows
    knows,      \* by zone: the contacts that it decided, or that a ride brought
    pushedA, pushedB, over,
    moves, crashes

world == <<of, needs, ends>>
zoneB == <<has, knocked, last, loaded, pushedB>>
zoneA == <<in, pending, after, bothAfter, seen, guess, knows, pushedA, over>>
network == <<states, pushes, answers>>
vars == <<world, zoneB, zoneA, network, moves, crashes>>

now == Len(states)
NoPush == [tick |-> 0, contact |-> 0, seen |-> 0]
NoGuess == {0}
More(count, c) == [count EXCEPT ![c] = IF @ = 2 THEN 2 ELSE @ + 1]

Init ==
    /\ of \in [Contacts -> Rides]
    /\ needs \in [Contacts -> SUBSET Contacts]
    /\ \A c \in Contacts : \A d \in needs[c] : d < c
    \* A ride that comes back to `b` does so after its last contact with it.
    /\ \A c, d \in Contacts : d < c /\ of[d] = of[c] => d \in needs[c]
    /\ ends \in [Contacts -> SUBSET Contacts]
    /\ \A c \in Contacts : ends[c] \cap (needs[c] \cup {c}) = {}
    \* All others are the same with other names.
    /\ of[1] = 1
    /\ has = {} /\ knocked = 0 /\ last = [r \in Rides |-> 0] /\ loaded = 0
    /\ in \in [Rides -> Zones] /\ in[1] = 1
    /\ pending = [z \in Zones |-> [r \in Rides |-> NoPush]]
    /\ after = [z \in Zones |-> 1]
    /\ bothAfter = [z \in Zones |-> [r \in Rides |-> 1]]
    /\ seen = [z \in Zones |-> 0]
    /\ guess = [z \in Zones |-> NoGuess]
    /\ states = <<{}>> /\ pushes = {} /\ answers = {}
    /\ knows = [z \in Zones |-> {}]
    /\ pushedA = [c \in Contacts |-> 0] /\ pushedB = [c \in Contacts |-> 0]
    /\ over = FALSE /\ moves = 0 /\ crashes = 0

\* Whether the contact is there when `b` is at this place.
There(c, place) ==
    /\ c \notin place /\ needs[c] \subseteq place
    /\ ends[c] \cap place = {}

----------------------------------------------------------------------------
Take(m) ==
    /\ m \in pushes
    /\ answers' = answers \cup {m}
    /\ LET ride == of[m.contact]
           counts == /\ m.seen >= loaded
                     /\ IF LastOfEach THEN m.seen >= last[ride]
                        ELSE \A r \in Rides : m.seen >= last[r]
           place == IF BothCount /\ knocked > m.seen THEN has ELSE states[m.seen]
       IN  IF ~counts THEN UNCHANGED <<zoneB, states>>
           ELSE /\ has' = place \cup {m.contact}
                /\ knocked' = now + 1
                /\ last' = [last EXCEPT ![ride] = now + 1]
                /\ pushedB' = More(pushedB, m.contact)
                /\ states' = Append(states, has')
                /\ UNCHANGED loaded
    /\ UNCHANGED <<world, zoneA, pushes, moves, crashes>>

\* `b` comes back from a save, and nothing says which pushes it took.
CrashB ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ states' = Append(states, has)
    /\ loaded' = now + 1 /\ knocked' = now
    /\ last' = [r \in Rides |-> 0]
    /\ UNCHANGED <<world, has, pushedB, zoneA, pushes, answers, moves>>

----------------------------------------------------------------------------
\* Whether a zone that waits for nothing `but` this ride has a state from `since` or later.
ShowsAll(z, but, tick, since) ==
    /\ \A r \in Rides \ but : pending[z][r] = NoPush
    /\ tick >= since

\* It misses any state, and never goes back.
See(z, t) ==
    /\ t > seen[z]
    /\ seen' = [seen EXCEPT ![z] = t]
    /\ guess' = [guess EXCEPT ![z] = IF ShowsAll(z, {}, t, after[z]) THEN NoGuess ELSE @]
    /\ UNCHANGED <<world, zoneB, in, pending, after, bothAfter, knows, pushedA, over,
                   network, moves, crashes>>

Decide(c) ==
    LET ride == of[c]
        z == in[ride]
        place == IF GoesByGuess /\ guess[z] # NoGuess THEN guess[z] ELSE states[seen[z]]
        push == [tick |-> now + 1, contact |-> c, seen |-> seen[z]]
    IN  /\ seen[z] > 0
        /\ There(c, place)
        /\ pending[z][ride] = NoPush
        /\ seen[z] >= bothAfter[z][ride]
        /\ OthersWait => guess[z] # NoGuess \/ ShowsAll(z, {}, seen[z], after[z])
        /\ pending' = [pending EXCEPT ![z][ride] = push]
        /\ guess' = [guess EXCEPT ![z] = place \cup {c}]
        /\ over' = (over \/ ends[c] \cap knows[z] # {})
        /\ knows' = [knows EXCEPT ![z] = @ \cup {c}]
        /\ pushedA' = More(pushedA, c)
        /\ states' = Append(states, has)
        /\ pushes' = pushes \cup {push}
        /\ UNCHANGED <<world, zoneB, in, after, bothAfter, seen, answers, moves, crashes>>

Hear(z, r) ==
    /\ pending[z][r] \in answers
    /\ pending' = [pending EXCEPT ![z][r] = NoPush]
    /\ after' = [after EXCEPT ![z] = now]
    /\ bothAfter' = [bothAfter EXCEPT ![z][r] = now]
    /\ guess' = [guess EXCEPT ![z] = IF ShowsAll(z, {r}, seen[z], now) THEN NoGuess ELSE @]
    /\ UNCHANGED <<world, zoneB, in, seen, knows, pushedA, over, network, moves, crashes>>

\* The ride takes with it what it waits for. The zone that it leaves goes on waiting too.
Move(r, z) ==
    LET old == in[r]
        brings == pending[old][r] # NoPush
        \* Whether it pushed `b` before. The guess of its new zone does not know.
        pushed == brings \/ bothAfter[old][r] > 1
    IN  /\ moves < MaxMoves /\ moves' = moves + 1
        /\ z # old /\ in' = [in EXCEPT ![r] = z]
        /\ pending' = [pending EXCEPT ![z][r] = IF brings THEN pending[old][r] ELSE @]
        /\ bothAfter' = [bothAfter EXCEPT ![z][r] = bothAfter[old][r]]
        /\ after' = [after EXCEPT ![z] = IF bothAfter[old][r] > @ THEN bothAfter[old][r] ELSE @]
        /\ guess' = [guess EXCEPT ![z] = IF DropGuess /\ pushed THEN NoGuess ELSE @]
        /\ knows' = [knows EXCEPT ![z] = @ \cup {c \in knows[old] : of[c] = r}]
        /\ UNCHANGED <<world, zoneB, seen, pushedA, over, network, crashes>>

----------------------------------------------------------------------------
Next ==
    \/ CrashB
    \/ \E c \in Contacts : Decide(c)
    \/ \E m \in pushes : Take(m)
    \/ \E z \in Zones : \E t \in 1..now : See(z, t)
    \/ \E z \in Zones, r \in Rides : Hear(z, r) \/ Move(r, z)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A c \in Contacts : WF_vars(Decide(c))
    /\ \A z \in Zones, r \in Rides :
        /\ WF_vars(Hear(z, r))
        /\ WF_vars(pending[z][r] \notin answers /\ Take(pending[z][r]))
    /\ \A z \in Zones : WF_vars(See(z, now))

OnceEach == \A c \in Contacts : pushedA[c] <= 1 /\ pushedB[c] <= 1

\* What is left of it when the zone of `b` crashes.
OnceOther == \A c \in Contacts : pushedB[c] <= 1

NoneLost == \A c \in Contacts : pushedB[c] > 0 => c \in has

NotOver == ~over

NeverAlone == \A c \in Contacts : pushedA[c] > 0 ~> pushedB[c] > 0

Ends == \A c \in Contacts : There(c, has) ~> ~There(c, has)
=============================================================================
