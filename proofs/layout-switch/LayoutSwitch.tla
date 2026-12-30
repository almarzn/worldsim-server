---------------------------- MODULE LayoutSwitch ----------------------------
(* All zone servers must move from one zone map to the next at the same    *)
(* time. The coordinator can die at any time, or be late, or be two.       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Switching maps at the same instant". The *)
(* store dates each map when it accepts it, and the map counts from Lead   *)
(* later. Every server reads the map each time it renews its lease, and    *)
(* stops once it has not read it for StopAfter, as in ../lease. So a       *)
(* server that still runs has read every map that counts. Nobody votes.    *)
(*                                                                         *)
(* One clock stands for all of them: a tick has the same number everywhere.*)
EXTENDS Naturals, Sequences

CONSTANTS
    Servers,
    MaxTime,
    MaxMaps,        \* how many maps come after the first
    Lead,           \* a map counts from this long after the store took it
    StopAfter,      \* how long a server goes on after its last read, counted from when it asked
    Stale,          \* how old what the store answers can be: a replica may lag
    MostDelay,      \* how long the store may take to answer
    StopInTime,     \* a server that does not read the map any more stops
    CountFromAsking,\* ... counted from when it asked, not from when it heard the answer
    StoreDates,     \* the store says when a map was written. FALSE: the coordinator does, before it writes
    OneAtATime      \* no new map while the last one does not count yet

VARIABLES
    now,
    maps,           \* when each map after the first was written, as its date says
    taken,          \* when the store really took it
    runs,           \* runs[s]: a server that stopped starts again as another one
    since,          \* since[s]: when its last read counts from
    knows           \* knows[s]: the last map that it has read. It holds the one before too

vars == <<now, maps, taken, runs, since, knows>>

TypeOK ==
    /\ now \in 0..MaxTime
    /\ maps \in Seq(0..MaxTime) /\ Len(maps) <= MaxMaps
    /\ taken \in Seq(0..MaxTime) /\ Len(taken) = Len(maps)
    /\ runs \in [Servers -> BOOLEAN]
    /\ since \in [Servers -> 0..MaxTime]
    /\ knows \in [Servers -> 0..MaxMaps]

Init ==
    /\ now = 0
    /\ maps = <<>> /\ taken = <<>>
    /\ runs = [s \in Servers |-> TRUE]
    /\ since = [s \in Servers |-> 0]
    /\ knows = [s \in Servers |-> 0]

\* Its time is up at this instant, so it does nothing more.
Over(s) == StopInTime /\ runs[s] /\ now >= since[s] + StopAfter

Wait ==
    /\ now < MaxTime
    /\ \A s \in Servers : ~Over(s)
    /\ now' = now + 1
    /\ UNCHANGED <<maps, taken, runs, since, knows>>

\* A crash is the same.
Stop(s) ==
    /\ runs[s]
    /\ runs' = [runs EXCEPT ![s] = FALSE]
    /\ UNCHANGED <<now, maps, taken, since, knows>>

\* Any coordinator, for any reason. The store takes a map only if nobody wrote one in between.
Write ==
    /\ Len(maps) < MaxMaps
    /\ OneAtATime /\ maps # <<>> => maps[Len(maps)] + Lead <= now
    /\ \E date \in IF StoreDates THEN {now} ELSE 0..now :
        maps' = Append(maps, date)
    /\ taken' = Append(taken, now)
    /\ UNCHANGED <<now, runs, since, knows>>

\* How many maps the store had at this time.
Had(time) == Len(SelectSeq(taken, LAMBDA at : at <= time))

Later(a, b) == IF a >= b THEN a ELSE b

\* The answer to a question of some time ago. A server that starts asks after it has started.
Read(s) ==
    \E asked \in 0..now, of \in 0..now :
        /\ asked + MostDelay >= now
        /\ of + Stale >= asked
        /\ \/ runs[s] /\ ~Over(s)
           \/ ~runs[s] /\ asked + StopAfter > now
        /\ LET read == Had(of)
               from == IF CountFromAsking THEN asked ELSE now
           IN  /\ knows' = [knows EXCEPT ![s] = IF runs[s] THEN Later(@, read) ELSE read]
               /\ since' = [since EXCEPT ![s] = IF runs[s] THEN Later(@, from) ELSE from]
        /\ runs' = [runs EXCEPT ![s] = TRUE]
        /\ UNCHANGED <<now, maps, taken>>

Next ==
    \/ Wait \/ Write
    \/ \E s \in Servers : Stop(s) \/ Read(s)

Spec == Init /\ [][Next]_vars /\ WF_vars(Wait)
             /\ \A s \in Servers : WF_vars(Over(s) /\ Stop(s))

-----------------------------------------------------------------------------
\* The map that a server uses now.
Uses(s) ==
    LET last == knows[s]
    IN  IF last = 0 THEN 0
        ELSE IF maps[last] + Lead <= now THEN last ELSE last - 1

\* Two servers never use different maps at the same time.
SameMap == \A a, b \in Servers :
    runs[a] /\ runs[b] /\ ~Over(a) /\ ~Over(b) => Uses(a) = Uses(b)

\* Every map that was written counts in the end, even when the coordinator is dead.
Counts == \A s \in Servers :
    runs[s] /\ ~Over(s) /\ (\A m \in 1..Len(maps) : taken[m] + Lead <= now)
        => Uses(s) = Len(maps)

\* No server waits for another one, nor for the coordinator.
NobodyWaitsForever == <>(now = MaxTime)
=============================================================================
