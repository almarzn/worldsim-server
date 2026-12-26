------------------------------ MODULE Driving ------------------------------
(* A player drives a ride. Its client moves the ride at once, and the zone  *)
(* checks each motion afterwards. The zone can also decide by itself where  *)
(* the ride is: it refuses a motion, or a new server takes over.            *)
(*                                                                          *)
(* Design: `placed` is the tick of the last decision of the zone. The       *)
(* player hears it with its own state. The client starts again from the     *)
(* state of the ride once that is as new as `placed`, and every motion      *)
(* repeats the `placed` that it starts from. The zone ignores a motion with *)
(* another one.                                                             *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - NeverUndone: a motion made before the client knew the last decision   *)
(*    of the zone never moves the ride.                                     *)
(*  - Settles: once the player stops driving and the zone stops deciding,   *)
(*    both have the ride at the same place.                                 *)
(*                                                                          *)
(* The network loses, repeats and reorders everything. A message that is    *)
(* never taken is lost. The newest of each kind is sent until it arrives.   *)
(*                                                                          *)
(* Any motion can be refused, which covers every limit. A ride that         *)
(* changes zone is not here: no code does that yet.                         *)
EXTENDS Naturals

CONSTANTS
    MaxMotions,    \* how many times the client moves the ride
    MaxDecisions,  \* how many times the zone refuses a motion or dies
    CheckPlaced,   \* the zone ignores a motion that starts from an earlier decision
    PlacedIsTick,  \* `placed` is a tick. Otherwise each server counts its decisions from 1
    WaitForRide,   \* the client waits for a state of the ride as new as the decision
    KeepNewest     \* the client ignores a state older than the one it has

VARIABLES
    \* The zone
    tick,
    placed,
    since,     \* the tick of the last decision, which is `placed` in the design
    at,
    last,      \* the number of the last packet taken
    decision,  \* counts the decisions over all servers. No program knows it
    count,     \* the decisions of this server
    undone,    \* a motion from before a decision moved the ride
    \* The client
    base,      \* the `placed` that its motions repeat
    where,
    knows,     \* the last decision that `where` follows from
    sent,      \* the number of its last packet
    told,      \* the newest state of the player's own entity
    ride,      \* the newest state of the ride
    \* The network
    motions,
    owns,
    rides

zone == <<tick, placed, since, at, last, decision, count, undone>>
client == <<base, where, knows, sent, told, ride>>
network == <<motions, owns, rides>>
vars == <<zone, client, network>>

Places == 0..2

Own(t, p, s) == [tick |-> t, placed |-> p, since |-> s]
Ride(t, a, d) == [tick |-> t, at |-> a, decision |-> d]

Init ==
    /\ tick = 1 /\ placed = 1 /\ since = 1 /\ at = 0 /\ last = 0
    /\ decision = 1 /\ count = 1 /\ undone = FALSE
    /\ base = 1 /\ where = 0 /\ knows = 1 /\ sent = 0
    /\ told = Own(1, 1, 1) /\ ride = Ride(1, 0, 1)
    /\ motions = {} /\ owns = {told} /\ rides = {ride}

----------------------------------------------------------------------------
(* The client *)

Drive ==
    /\ sent < MaxMotions
    /\ sent' = sent + 1
    /\ \E to \in Places :
        /\ to # where
        /\ where' = to
        /\ motions' = motions \cup
            {[number |-> sent + 1, placed |-> base, at |-> to, knows |-> knows]}
    /\ UNCHANGED <<zone, base, knows, told, ride, owns, rides>>

\* After any news, it starts again from the ride if the zone has decided.
Restart(newTold, newRide) ==
    IF newTold.placed # base /\ (WaitForRide => newRide.tick >= newTold.since)
    THEN /\ base' = newTold.placed
         /\ where' = newRide.at
         /\ knows' = newRide.decision
    ELSE UNCHANGED <<base, where, knows>>

HearOwn(m) ==
    /\ m \in owns
    /\ KeepNewest => m.tick > told.tick
    /\ told' = m
    /\ Restart(m, ride)
    /\ UNCHANGED <<zone, sent, ride, network>>

HearRide(m) ==
    /\ m \in rides
    /\ KeepNewest => m.tick > ride.tick
    /\ ride' = m
    /\ Restart(told, m)
    /\ UNCHANGED <<zone, sent, told, network>>

----------------------------------------------------------------------------
(* The zone *)

Tell(t, p, s, a, d) ==
    /\ owns' = owns \cup {Own(t, p, s)}
    /\ rides' = rides \cup {Ride(t, a, d)}

\* The zone puts the ride at `to`, at a later tick.
Decide(to, counted) ==
    /\ decision' = decision + 1
    /\ tick' = tick + 1
    /\ since' = tick + 1
    /\ count' = counted
    /\ placed' = IF PlacedIsTick THEN tick + 1 ELSE counted
    /\ at' = to
    /\ Tell(tick + 1, placed', tick + 1, to, decision + 1)

Taken(m) ==
    /\ m \in motions
    /\ m.number > last
    /\ CheckPlaced => m.placed = placed

Accept(m) ==
    /\ Taken(m)
    /\ last' = m.number
    /\ tick' = tick + 1
    /\ at' = m.at
    /\ undone' = (undone \/ m.knows # decision)
    /\ Tell(tick + 1, placed, since, m.at, decision)
    /\ UNCHANGED <<placed, since, decision, count, client, motions>>

Refuse(m) ==
    /\ Taken(m)
    /\ decision <= MaxDecisions
    /\ last' = m.number
    /\ Decide(at, count + 1)
    /\ UNCHANGED <<undone, client, motions>>

\* A new server knows neither the packets nor the last place. The player is aboard again at the start.
Die ==
    /\ decision <= MaxDecisions
    /\ last' = 0
    /\ Decide(0, 1)
    /\ UNCHANGED <<undone, client, motions>>

----------------------------------------------------------------------------

Newest(messages) == CHOOSE m \in messages : \A other \in messages : m.tick >= other.tick

Next ==
    \/ Drive
    \/ \E m \in owns : HearOwn(m)
    \/ \E m \in rides : HearRide(m)
    \/ \E m \in motions : Accept(m) \/ Refuse(m)
    \/ Die

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(HearOwn(Newest(owns)))
    /\ WF_vars(HearRide(Newest(rides)))
    /\ WF_vars(\E m \in motions : m.number = sent /\ Accept(m))

NeverUndone == ~undone

Settles == <>[](base = placed /\ where = at)
=============================================================================
