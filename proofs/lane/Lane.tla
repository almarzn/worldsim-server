-------------------------------- MODULE Lane --------------------------------
(* A lane of the traffic goes from one zone to the next. It is cut in its   *)
(* middle, so each junction is whole in one zone. Zone A drives the rides   *)
(* before the cut, and zone B those after it. Each sees the other's late.   *)
(*                                                                          *)
(* Design: a ride of A goes past the cut once nobody is there, as far as A  *)
(* knows. It is then frozen, and handed over. B drives it on. A keeps it in *)
(* the way until a picture of B shows what became of it.                    *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - Apart: two rides are never at the same place.                         *)
(*  - GetsThere: a ride that enters the lane leaves it at the other end,    *)
(*    unless a server that drives it dies.                                  *)
(*                                                                          *)
(* Taken for granted, and checked in handover/: a handover arrives in the   *)
(* end, one zone at most drives a ride, and a late copy brings none back.   *)
(* So a handover is one step here, and its answer another. A new server has *)
(* other rides, and places them itself. What the server before it handed    *)
(* over can still be on its way.                                            *)
(*                                                                          *)
(* A ride is two cells long, so one that is past the cut still has its rear *)
(* on the side of A. The junction that lets it on the lane belongs to A,    *)
(* and the one at the other end to B.                                       *)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Rides,          \* those that come from A
    New,            \* those that a new server of B places
    Last,           \* the cells of the lane are 1..Last
    Cut,            \* the last cell of A
    MaxCrashes,     \* of the servers of B
    MaxCrashesA,    \* of the servers of A
    KeepUntilShown, \* A keeps a ride in the way until a picture from after its arrival, not until the answer
    KeepLast,       \* without pictures, A goes by the last one
    NewestOnly,     \* A ignores a picture older than the one it has
    KeepClear,      \* a new server of B places nothing where a ride is that has just crossed
    StayBack,       \* a new server of A keeps its rides off the rear of such a ride, until B says that it hears it
    HearFirst,      \* a new server of A lets nobody cross before B says that it hears it, and B then takes nothing from
                    \* the servers before it
    HearNow         \* a new server of B takes nothing before it hears A, in a picture from after its own start

VARIABLES
    where,      \* the zone that drives each ride, "frozen", or "none"
    cell,       \* the cell of the front of each ride
    entered,    \* those that have been on the lane
    pictures,   \* the cells that the rides of B cover, and whether it hears the server of A. First the picture that A goes by, then the newer ones on their way
    older,      \* the one that A went by before, which can come again
    arrived,    \* for a ride that B took: the place in "pictures" of the first one from after that, 0 before the answer
    waits,      \* those that A keeps in the way
    late,       \* those on their way from a server of A that is dead
    hears,      \* the server of A that B heard last: "now" for the one there is, "before" for a dead one, or "none"
    before,     \* B has run since before the last server of A died, so it can still hear that one
    crashes, crashesA
vars == <<where, cell, entered, pictures, older, arrived, waits, late, hears, before, crashes, crashesA>>

All == Rides \cup New
Zones == {"A", "B"}
OnLane(r) == where[r] # "none"
Of(z) == {r \in All : where[r] = z}
Covers(front) == {front - 1, front}
CellsOf(rides) == UNION {Covers(cell[r]) : r \in rides}

TypeOK ==
    /\ where \in [All -> Zones \cup {"frozen", "none"}]
    /\ cell \in [All -> 1..Last]
    /\ entered \subseteq All
    /\ Len(pictures) > 0 /\ late \subseteq Rides /\ hears \in {"now", "before", "none"} /\ before \in BOOLEAN /\ crashesA \in 0..MaxCrashesA
    /\ arrived \in [Rides -> 0..(Len(pictures) + 1)]
    /\ waits \subseteq Rides
    /\ crashes \in 0..MaxCrashes

Init ==
    /\ where = [r \in All |-> "none"]
    /\ cell = [r \in All |-> 1]
    /\ entered = {}
    /\ pictures = <<[cells |-> {}, hears |-> TRUE]>>
    /\ older = [cells |-> {}, hears |-> FALSE]
    /\ late = {} /\ hears = "now" /\ before = FALSE /\ crashesA = 0
    /\ arrived = [r \in Rides |-> 0]
    /\ waits = {}
    /\ crashes = 0

-----------------------------------------------------------------------------
\* Zone A

Seen == Head(pictures).cells
\* One that waits is where it was frozen, for A, wherever B has driven it since.
InTheWayOfA == CellsOf(Of("A")) \cup (IF waits = {} THEN {} ELSE Covers(Cut + 1)) \cup Seen

Enter(r) ==
    /\ r \in Rides \ entered
    /\ 1 \notin InTheWayOfA
    /\ where' = [where EXCEPT ![r] = "A"]
    /\ cell' = [cell EXCEPT ![r] = 1]
    /\ entered' = entered \cup {r}
    /\ UNCHANGED <<pictures, older, arrived, waits, late, hears, before, crashes, crashesA>>

\* Past the cut, it is frozen and handed over.
DriveA(r) ==
    /\ where[r] = "A"
    /\ cell[r] + 1 \notin InTheWayOfA
    /\ cell[r] = Cut /\ HearFirst => Head(pictures).hears
    /\ cell[r] = Cut - 1 /\ StayBack => Head(pictures).hears
    /\ cell' = [cell EXCEPT ![r] = @ + 1]
    /\ IF cell[r] = Cut
       THEN /\ where' = [where EXCEPT ![r] = "frozen"]
            /\ waits' = waits \cup {r}
       ELSE UNCHANGED <<where, waits>>
    /\ UNCHANGED <<entered, pictures, older, arrived, late, hears, before, crashes, crashesA>>

Answer(r) ==
    /\ r \in waits /\ where[r] # "frozen" /\ arrived[r] = 0
    /\ arrived' = [arrived EXCEPT ![r] = IF KeepUntilShown THEN Len(pictures) + 1 ELSE 0]
    /\ waits' = IF KeepUntilShown THEN waits ELSE waits \ {r}
    /\ UNCHANGED <<where, cell, entered, pictures, older, late, hears, before, crashes, crashesA>>

\* Those in between are lost, or come too late to count. Once a server of B heard A, no later one takes anything from the
\* servers before A.
See(n) ==
    /\ n \in 2..Len(pictures)
    /\ pictures' = [SubSeq(pictures, n, Len(pictures)) EXCEPT ![1].hears = @ \/ Head(pictures).hears]
    /\ older' = IF NewestOnly THEN older ELSE Head(pictures)
    /\ waits' = {r \in waits : arrived[r] = 0 \/ arrived[r] > n}
    /\ arrived' = [r \in Rides |-> IF r \in waits' /\ arrived[r] # 0 THEN arrived[r] - n + 1 ELSE 0]
    /\ UNCHANGED <<where, cell, entered, late, hears, before, crashes, crashesA>>

SeeAgain ==
    /\ ~NewestOnly /\ older # Head(pictures)
    /\ pictures' = [pictures EXCEPT ![1] = older]
    /\ UNCHANGED <<where, cell, entered, older, arrived, waits, late, hears, before, crashes, crashesA>>

GoBlind ==
    /\ ~KeepLast /\ Seen # {}
    /\ pictures' = [pictures EXCEPT ![1].cells = {}]
    /\ UNCHANGED <<where, cell, entered, older, arrived, waits, late, hears, before, crashes, crashesA>>

-----------------------------------------------------------------------------
\* Zone B

Take(r) ==
    /\ where[r] = "frozen"
    /\ HearFirst /\ hears = "now" => r \notin late
    /\ HearFirst /\ hears = "before" => r \in late
    /\ HearFirst /\ HearNow => hears # "none"
    /\ where' = [where EXCEPT ![r] = "B"]
    /\ UNCHANGED <<cell, entered, pictures, older, arrived, waits, late, hears, before, crashes, crashesA>>

DriveB(r) ==
    /\ where[r] = "B"
    /\ IF cell[r] = Last
       THEN /\ where' = [where EXCEPT ![r] = "none"]
            /\ UNCHANGED cell
       ELSE /\ cell[r] + 1 \notin CellsOf(Of("B"))
            /\ cell' = [cell EXCEPT ![r] = @ + 1]
            /\ UNCHANGED where
    /\ UNCHANGED <<entered, pictures, older, arrived, waits, late, hears, before, crashes, crashesA>>

Show ==
    /\ LET now == [cells |-> CellsOf(Of("B")), hears |-> hears = "now"] IN
       /\ \/ pictures[Len(pictures)] # now
          \/ \E r \in waits : arrived[r] = Len(pictures) + 1
       /\ pictures' = Append(pictures, now)
    /\ UNCHANGED <<where, cell, entered, older, arrived, waits, late, hears, before, crashes, crashesA>>

\* A new server takes over at once. It places one ride of its own, or none.
Crash ==
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ \E placed \in {{}} \cup {{r} : r \in New \ entered},
          at \in (Cut + (IF KeepClear THEN 3 ELSE 2))..Last :
        /\ where' = [r \in All |-> IF r \in placed THEN "B"
                                   ELSE IF where[r] = "B" THEN "none" ELSE where[r]]
        /\ cell' = [r \in All |-> IF r \in placed THEN at ELSE cell[r]]
        /\ entered' = entered \cup placed
    /\ UNCHANGED <<pictures, older, arrived, waits, late, crashesA>>
    /\ hears' = "none" /\ before' = FALSE

Hear ==
    /\ \/ hears # "now" /\ hears' = "now"
       \/ hears = "none" /\ before /\ hears' = "before"
    /\ UNCHANGED <<where, cell, entered, pictures, older, arrived, waits, late, before, crashes, crashesA>>

\* Its rides are gone, but for those that B takes. The new server knows of nothing.
CrashA ==
    /\ crashesA < MaxCrashesA
    /\ crashesA' = crashesA + 1
    /\ where' = [r \in All |-> IF where[r] = "A" THEN "none" ELSE where[r]]
    /\ late' = Of("frozen")
    /\ waits' = {}
    /\ arrived' = [r \in Rides |-> 0]
    /\ hears' = IF hears = "now" THEN "before" ELSE hears
    /\ before' = TRUE
    /\ pictures' = <<[cells |-> {}, hears |-> FALSE]>> \o
                    [n \in 1..Len(pictures) |-> [pictures[n] EXCEPT !.hears = FALSE]]
    /\ UNCHANGED <<cell, entered, older, crashes>>

\* It was handed over by a server that is dead, and B has heard the next one.
Lose(r) ==
    /\ r \in late /\ where[r] = "frozen"
    /\ where' = [where EXCEPT ![r] = "none"]
    /\ UNCHANGED <<cell, entered, pictures, older, arrived, waits, late, hears, before, crashes, crashesA>>

-----------------------------------------------------------------------------
Next ==
    \/ \E r \in Rides : Enter(r) \/ DriveA(r) \/ Answer(r) \/ Take(r) \/ Lose(r)
    \/ \E r \in All : DriveB(r)
    \/ \E n \in 2..Len(pictures) : See(n)
    \/ Show \/ Crash \/ CrashA \/ Hear \/ GoBlind \/ SeeAgain

\* Pictures get lost, but not all of them for ever.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A r \in Rides : WF_vars(DriveA(r)) /\ WF_vars(Take(r)) /\ WF_vars(Answer(r))
    /\ \A r \in All : WF_vars(DriveB(r))
    /\ WF_vars(Show) /\ WF_vars(Hear)
    /\ \A r \in Rides : WF_vars(Lose(r))
    /\ WF_vars(See(Len(pictures)))

-----------------------------------------------------------------------------
Apart == \A one, other \in All :
    one # other /\ {one, other} \cap late \cap Of("frozen") = {} /\ OnLane(one) /\ OnLane(other)
        => Covers(cell[one]) \cap Covers(cell[other]) = {}

GetsThere == \A r \in All : (r \in entered) ~> (where[r] = "none")
=============================================================================
