-------------------------------- MODULE Ride --------------------------------
(* A player at the wheel changes zone, and its ride goes with it. Others    *)
(* can drive the same ride later, and take it back.                         *)
(*                                                                          *)
(* Design: the ride has no record and no epoch of its own. It goes in the   *)
(* handover of its driver, so both arrive in one step, or neither does. The *)
(* store never hears of it: a player that comes back after a crash is on    *)
(* foot. A new server stands its own rides where they belong, under IDs     *)
(* that no server had before.                                               *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OneRide: at most one zone has the ride, and only once.                *)
(*  - WithDriver: whoever drives it is in the same zone.                    *)
(*  - NeverLost: until a server crashes, the ride is in a zone, or in a     *)
(*    handover that the next zone will still take.                          *)
(*                                                                          *)
(* A crash loses the ride if the dead server had it, or was still sending   *)
(* it. A lost answer of the store counts as a crash here: the zone then     *)
(* loads its own record, and the driver is on foot.                         *)
(*                                                                          *)
(* Taken for granted: proofs/handover. The store takes a handover only once *)
(* and tells the zone at once, a zone has one server at a time, and what a  *)
(* zone sends arrives in the end.                                           *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Zones, Players,
    MaxMoves, MaxCrashes,
    TakeAlong,      \* the ride leaves the world of its zone together with its driver
    CarryRide,      \* the handover says that the player was at the wheel
    CheckEpoch,     \* a zone ignores a handover that the store already knows
    ForgetRide,     \* the store never hears of a ride
    NewIds          \* a new server gives its rides new IDs

VARIABLES
    here,       \* here[z]: the players that zone z simulates
    frozen,     \* frozen[z]: those that it sent, until it knows that they arrived
    ride,       \* ride[z]: who drives the ride in zone z, Nobody, or None if it is not there
    store,      \* store[p]: the zone and the epoch of each player, and whether it was at the wheel
    net,        \* every handover ever sent: any can arrive again
    moves, crashes

vars == <<here, frozen, ride, store, net, moves, crashes>>

Nobody == "nobody"
None == "none"
\* The zone where the ride stands at the start.
Home == CHOOSE z \in Zones : TRUE

Init ==
    \E at \in [Players -> Zones] :
        /\ here = [z \in Zones |-> {p \in Players : at[p] = z}]
        /\ frozen = [z \in Zones |-> {}]
        /\ ride = [z \in Zones |-> IF z = Home THEN Nobody ELSE None]
        /\ store = [p \in Players |-> [zone |-> at[p], epoch |-> 1, drives |-> FALSE]]
        /\ net = {} /\ moves = 0 /\ crashes = 0

GetIn(z, p) ==
    /\ p \in here[z] /\ ride[z] = Nobody
    /\ ride' = [ride EXCEPT ![z] = p]
    /\ UNCHANGED <<here, frozen, store, net, moves, crashes>>

GetOut(z) ==
    /\ ride[z] \in Players
    /\ ride' = [ride EXCEPT ![z] = Nobody]
    /\ UNCHANGED <<here, frozen, store, net, moves, crashes>>

Cross(z, to, p) ==
    /\ moves < MaxMoves /\ moves' = moves + 1
    /\ z # to /\ p \in here[z]
    /\ here' = [here EXCEPT ![z] = @ \ {p}]
    /\ frozen' = [frozen EXCEPT ![z] = @ \cup {p}]
    /\ net' = net \cup {[player |-> p, to |-> to, epoch |-> store[p].epoch + 1,
                            drives |-> CarryRide /\ ride[z] = p]}
    /\ ride' = IF ride[z] = p /\ TakeAlong THEN [ride EXCEPT ![z] = None] ELSE ride
    /\ UNCHANGED <<store, crashes>>

IsNew(m) == m.epoch > store[m.player].epoch

Take(m) ==
    /\ m \in net
    /\ CheckEpoch => IsNew(m)
    /\ store' = [store EXCEPT ![m.player] =
                    [zone |-> m.to, epoch |-> m.epoch, drives |-> m.drives /\ ~ForgetRide]]
    /\ here' = [here EXCEPT ![m.to] = @ \cup {m.player}]
    /\ frozen' = [frozen EXCEPT ![m.to] = @ \ {m.player}]
    /\ ride' = IF m.drives THEN [ride EXCEPT ![m.to] = m.player] ELSE ride
    /\ UNCHANGED <<net, moves, crashes>>

HearThatItArrived(z, p) ==
    /\ p \in frozen[z] /\ store[p].zone # z
    /\ frozen' = [frozen EXCEPT ![z] = @ \ {p}]
    /\ UNCHANGED <<here, ride, store, net, moves, crashes>>

\* A new server runs the zone at once, and loads its players one by one.
Crash(z) ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ here' = [here EXCEPT ![z] = {}]
    /\ frozen' = [frozen EXCEPT ![z] = {}]
    /\ ride' = [ride EXCEPT ![z] = IF z = Home /\ ~NewIds THEN Nobody ELSE None]
    /\ UNCHANGED <<store, net, moves>>

Load(z, p) ==
    /\ store[p].zone = z /\ p \notin here[z] \cup frozen[z]
    /\ store' = [store EXCEPT ![p].epoch = @ + 1]
    /\ here' = [here EXCEPT ![z] = @ \cup {p}]
    /\ ride' = IF store[p].drives THEN [ride EXCEPT ![z] = p] ELSE ride
    /\ UNCHANGED <<frozen, net, moves, crashes>>

Next ==
    \/ \E z \in Zones :
        \/ GetOut(z) \/ Crash(z)
        \/ \E p \in Players : GetIn(z, p) \/ HearThatItArrived(z, p) \/ Load(z, p)
        \/ \E to \in Zones, p \in Players : Cross(z, to, p)
    \/ \E m \in net : Take(m)

Spec == Init /\ [][Next]_vars

OneRide == Cardinality({z \in Zones : ride[z] # None}) <= 1

WithDriver == \A z \in Zones : ride[z] \in Players => ride[z] \in here[z]

NeverLost ==
    crashes = 0 => \/ \E z \in Zones : ride[z] # None
                   \/ \E m \in net : m.drives /\ IsNew(m)
=============================================================================
