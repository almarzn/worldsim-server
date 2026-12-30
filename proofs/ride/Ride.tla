-------------------------------- MODULE Ride --------------------------------
(* A player at the wheel changes zone, and its ride goes with it. Others    *)
(* can drive the same ride later, and take it back. Servers crash.          *)
(*                                                                          *)
(* Design: a ride has a record and an epoch of its own, from the moment     *)
(* someone first drives it. It goes in the handover of its driver. The next *)
(* zone asks the store for the ride, then for the driver, and only then     *)
(* says that the handover arrived. So a crash can part them, and never      *)
(* double them. No record says who drives: after a crash the ride stands    *)
(* there, and its driver is on foot.                                        *)
(* When the zone gives away the ground on which the ride has its place, the *)
(* ride goes to the next zone alone, in a handover without a driver.        *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OneRide: at most one zone has the ride, and only once.                *)
(*  - WithDriver: whoever drives it is in the same zone.                    *)
(*  - NeverLost: a ride with a record is in a zone, or a new server will    *)
(*    load it, or a handover that brings it is still sent.                  *)
(*  - NeverBack: a ride that was taken out of the world stays out.          *)
(*                                                                          *)
(* A ride that nobody ever drove has no record. It is gone with its server, *)
(* and the next one stands another at the same place, under another ID.     *)
(*                                                                          *)
(* Taken for granted: proofs/handover, for each of the two alone. The store *)
(* takes, loads and answers in one step, and a zone has one server at a     *)
(* time. A lost answer of the store counts as a crash of the zone here.     *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Zones, Players,
    MaxMoves, MaxCrashes,
    TakeAlong,      \* the ride leaves the world of its zone together with its driver
    CheckRide,      \* the store takes a ride only with an epoch higher than the one it has
    NewEpoch,       \* a new server gives a ride that it loads a new epoch
    RideFirst,      \* a zone asks for the driver once the store has answered for the ride
    StandAlone,     \* a zone keeps a ride whose driver the store refused
    KeepMarker,     \* the store remembers a ride that was taken out of the world
    OnFoot,         \* no record says who drives, so a new server puts nobody at the wheel
    NewIds          \* a new server gives new IDs to the rides that it stands at their places

VARIABLES
    here,       \* here[z]: the players that zone z simulates
    ride,       \* ride[z]: who drives the ride in zone z, Nobody, or None if it is not there
    taken,      \* taken[z]: the handovers whose ride zone z has, and whose driver it still asks for
    sending,    \* sending[z]: the handovers that zone z sends until they are acknowledged
    loading,    \* loading[z]: zone z has a new server that still loads. It takes no handover
    store,      \* store[p]: the zone and the epoch of each player
    record,     \* the same for the ride, and whether it is a marker. Epoch 0 is no record.
                \* Its driver is always Nobody in the design
    removed,    \* the ride was taken out of the world
    net,        \* every handover ever sent: any can arrive again
    moves, crashes

vars == <<here, ride, taken, sending, loading, store, record, removed, net, moves, crashes>>

Nobody == "nobody"
None == "none"
\* The zone where the ride stands at the start.
Home == CHOOSE z \in Zones : TRUE

Init ==
    \E at \in [Players -> Zones] :
        /\ here = [z \in Zones |-> {p \in Players : at[p] = z}]
        /\ ride = [z \in Zones |-> IF z = Home THEN Nobody ELSE None]
        /\ taken = [z \in Zones |-> {}] /\ sending = [z \in Zones |-> {}]
        /\ loading = [z \in Zones |-> FALSE]
        /\ store = [p \in Players |-> [zone |-> at[p], epoch |-> 1]]
        /\ record = [zone |-> Home, epoch |-> 0, marker |-> FALSE, driver |-> Nobody]
        /\ removed = FALSE
        /\ net = {} /\ moves = 0 /\ crashes = 0

-----------------------------------------------------------------------------
\* In one zone

GetIn(z, p) ==
    /\ p \in here[z] /\ ride[z] = Nobody
    /\ ride' = [ride EXCEPT ![z] = p]
    /\ UNCHANGED <<here, taken, sending, loading, store, record, removed, net, moves, crashes>>

GetOut(z) ==
    /\ ride[z] \in Players
    /\ ride' = [ride EXCEPT ![z] = Nobody]
    /\ UNCHANGED <<here, taken, sending, loading, store, record, removed, net, moves, crashes>>

\* What the record says of who drives.
AtTheWheel(p) == IF OnFoot THEN Nobody ELSE p

\* The first record of a ride that someone drives.
Write(z) ==
    /\ ride[z] \in Players /\ record.epoch = 0
    /\ record' = [zone |-> z, epoch |-> 1, marker |-> FALSE, driver |-> AtTheWheel(ride[z])]
    /\ UNCHANGED <<here, ride, taken, sending, loading, store, removed, net, moves, crashes>>

\* A ride that is left in another zone disappears after a while.
TakeOut(z) ==
    /\ z # Home /\ ride[z] = Nobody
    /\ ride' = [ride EXCEPT ![z] = None] /\ removed' = TRUE
    /\ record' = IF KeepMarker THEN [record EXCEPT !.marker = TRUE]
                 ELSE [zone |-> Home, epoch |-> 0, marker |-> FALSE, driver |-> Nobody]
    /\ UNCHANGED <<here, taken, sending, loading, store, net, moves, crashes>>

-----------------------------------------------------------------------------
\* From one zone to another

\* A driver waits for the first record of its ride. It takes a few milliseconds.
Cross(z, to, p) ==
    /\ moves < MaxMoves /\ moves' = moves + 1
    /\ z # to /\ p \in here[z] /\ (ride[z] = p => record.epoch > 0)
    /\ LET m == [player |-> p, to |-> to, epoch |-> store[p].epoch + 1, drives |-> ride[z] = p,
                 ride |-> IF ride[z] = p THEN record.epoch + 1 ELSE 0]
       IN sending' = [sending EXCEPT ![z] = @ \cup {m}] /\ net' = net \cup {m}
    /\ here' = [here EXCEPT ![z] = @ \ {p}]
    /\ ride' = IF ride[z] = p /\ TakeAlong THEN [ride EXCEPT ![z] = None] ELSE ride
    /\ UNCHANGED <<taken, loading, store, record, removed, crashes>>

\* Its ground went to another zone. As with a driver, it waits for its first record.
CrossAlone(z, to) ==
    /\ moves < MaxMoves /\ moves' = moves + 1
    /\ z # to /\ ride[z] = Nobody /\ record.epoch > 0
    /\ LET m == [player |-> Nobody, to |-> to, epoch |-> 0, drives |-> TRUE, ride |-> record.epoch + 1]
       IN sending' = [sending EXCEPT ![z] = @ \cup {m}] /\ net' = net \cup {m}
    /\ ride' = [ride EXCEPT ![z] = None]
    /\ UNCHANGED <<here, taken, loading, store, record, removed, crashes>>

\* The two halves of a handover.
RideIsNew(m) == m.drives /\ (CheckRide => m.ride > record.epoch)
DriverIsNew(m) == m.player \in Players /\ m.epoch > store[m.player].epoch

\* The ride is not in the world before the store has answered for its driver.
TakeRide(m) ==
    /\ m \in net /\ ~loading[m.to] /\ RideIsNew(m) /\ m \notin taken[m.to]
    /\ record' = [zone |-> m.to, epoch |-> m.ride, marker |-> FALSE, driver |-> AtTheWheel(m.player)]
    /\ IF m.player \in Players /\ (DriverIsNew(m) \/ m.player \notin here[m.to])
       THEN taken' = [taken EXCEPT ![m.to] = @ \cup {m}] /\ UNCHANGED ride
       ELSE ride' = [ride EXCEPT ![m.to] = Nobody] /\ UNCHANGED taken
    /\ UNCHANGED <<here, sending, loading, store, removed, net, moves, crashes>>

\* The driver comes in at the wheel if the ride is here, and on foot if the store refused the ride.
TakeDriver(m) ==
    /\ m \in net /\ ~loading[m.to] /\ DriverIsNew(m) /\ (RideFirst => ~RideIsNew(m))
    /\ store' = [store EXCEPT ![m.player] = [zone |-> m.to, epoch |-> m.epoch]]
    /\ here' = [here EXCEPT ![m.to] = @ \cup {m.player}]
    /\ ride' = IF m \in taken[m.to] THEN [ride EXCEPT ![m.to] = m.player] ELSE ride
    /\ taken' = [taken EXCEPT ![m.to] = @ \ {m}]
    /\ UNCHANGED <<sending, loading, record, removed, net, moves, crashes>>

\* The store refuses the driver: a new server of the zone before has loaded it.
RefuseDriver(z, m) ==
    /\ m \in taken[z] /\ ~DriverIsNew(m)
    /\ taken' = [taken EXCEPT ![z] = @ \ {m}]
    /\ ride' = IF StandAlone THEN [ride EXCEPT ![z] = Nobody] ELSE ride
    /\ UNCHANGED <<here, sending, loading, store, record, removed, net, moves, crashes>>

HearThatItArrived(z, m) ==
    /\ m \in sending[z] /\ ~DriverIsNew(m) /\ (m.player = Nobody => m.ride <= record.epoch)
    /\ sending' = [sending EXCEPT ![z] = @ \ {m}]
    /\ UNCHANGED <<here, ride, taken, loading, store, record, removed, net, moves, crashes>>

-----------------------------------------------------------------------------
\* A new server

Crash(z) ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ here' = [here EXCEPT ![z] = {}] /\ taken' = [taken EXCEPT ![z] = {}]
    /\ sending' = [sending EXCEPT ![z] = {}] /\ loading' = [loading EXCEPT ![z] = TRUE]
    /\ ride' = [ride EXCEPT ![z] = IF z = Home /\ ~NewIds THEN Nobody ELSE None]
    /\ UNCHANGED <<store, record, removed, net, moves>>

LoadPlayer(z, p) ==
    /\ loading[z] /\ store[p].zone = z /\ p \notin here[z]
    /\ store' = [store EXCEPT ![p].epoch = @ + 1]
    /\ here' = [here EXCEPT ![z] = @ \cup {p}]
    /\ UNCHANGED <<ride, taken, sending, loading, record, removed, net, moves, crashes>>

PlayersLoaded(z) == \A p \in Players : store[p].zone = z => p \in here[z]

HasRecord(z) == record.epoch > 0 /\ record.zone = z /\ ~record.marker

LoadRide(z) ==
    /\ loading[z] /\ HasRecord(z) /\ ride[z] = None /\ (OnFoot \/ PlayersLoaded(z))
    /\ record' = [record EXCEPT !.epoch = IF NewEpoch THEN @ + 1 ELSE @]
    /\ ride' = [ride EXCEPT ![z] = record.driver]
    /\ UNCHANGED <<here, taken, sending, loading, store, removed, net, moves, crashes>>

EndLoading(z) ==
    /\ loading[z] /\ (HasRecord(z) => ride[z] # None)
    /\ PlayersLoaded(z)
    /\ loading' = [loading EXCEPT ![z] = FALSE]
    /\ UNCHANGED <<here, ride, taken, sending, store, record, removed, net, moves, crashes>>

Next ==
    \/ \E z \in Zones :
        \/ GetOut(z) \/ Write(z) \/ TakeOut(z) \/ Crash(z) \/ LoadRide(z) \/ EndLoading(z)
        \/ \E p \in Players : GetIn(z, p) \/ LoadPlayer(z, p)
        \/ \E to \in Zones : CrossAlone(z, to) \/ \E p \in Players : Cross(z, to, p)
        \/ \E m \in sending[z] : HearThatItArrived(z, m)
        \/ \E m \in taken[z] : RefuseDriver(z, m)
    \/ \E m \in net : TakeRide(m) \/ TakeDriver(m)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* The rides of zone z, in its world or not yet.
Rides(z) == (IF ride[z] = None THEN 0 ELSE 1) + Cardinality(taken[z])

OneRide ==
    /\ \A z \in Zones : Rides(z) <= 1
    /\ Cardinality({z \in Zones : Rides(z) > 0}) <= 1

WithDriver == \A z \in Zones : ride[z] \in Players => ride[z] \in here[z]

NeverLost ==
    record.epoch > 0 /\ ~record.marker =>
        \/ \E z \in Zones : Rides(z) > 0 \/ (loading[z] /\ HasRecord(z))
        \/ \E z \in Zones : \E m \in sending[z] : m.drives /\ m.ride > record.epoch

NeverBack == removed => \A z \in Zones : Rides(z) = 0
=============================================================================
