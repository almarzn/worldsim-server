---------------------------- MODULE LayoutSwitch ----------------------------
(* All zone servers must move from the old zone map to the new one at the  *)
(* same tick, or all keep the old one. The coordinator can die at any time.*)
(*                                                                         *)
(* Design: docs/architecture.md, "Switching maps at the same instant".     *)
EXTENDS Naturals

CONSTANTS
    Zones,
    WriteOnce       \* TRUE in the design: the verdict is one stored key that
                    \* the first writer fixes for good. FALSE: zones only
                    \* listen for the coordinator's "committed" message.

VARIABLES
    confirmed,      \* zones that confirmed the new map
    coordinator,    \* "alive" or "dead"
    verdict,        \* the stored key: "none", "committed" or "aborted"
    told,           \* zones that received the "committed" message
    map             \* map[z]: "undecided", then "old" or "new" from tick T on

vars == <<confirmed, coordinator, verdict, told, map>>

TypeOK ==
    /\ confirmed \subseteq Zones
    /\ coordinator \in {"alive", "dead"}
    /\ verdict \in {"none", "committed", "aborted"}
    /\ told \subseteq Zones
    /\ map \in [Zones -> {"undecided", "old", "new"}]

Init ==
    /\ confirmed = {}
    /\ coordinator = "alive"
    /\ verdict = "none"
    /\ told = {}
    /\ map = [z \in Zones |-> "undecided"]

\* A zone never confirms after tick T.
Confirm(z) ==
    /\ map[z] = "undecided"
    /\ confirmed' = confirmed \cup {z}
    /\ UNCHANGED <<coordinator, verdict, told, map>>

Commit ==
    /\ coordinator = "alive"
    /\ confirmed = Zones
    /\ verdict = "none"
    /\ verdict' = "committed"
    /\ UNCHANGED <<confirmed, coordinator, told, map>>

CoordinatorDies ==
    /\ coordinator' = "dead"
    /\ UNCHANGED <<confirmed, verdict, told, map>>

TellZone(z) ==
    /\ verdict = "committed"
    /\ told' = told \cup {z}
    /\ UNCHANGED <<confirmed, coordinator, verdict, map>>

\* Tick T, zone never confirmed: nobody can have committed.
ReachTickUnaware(z) ==
    /\ map[z] = "undecided" /\ z \notin confirmed
    /\ map' = [map EXCEPT ![z] = "old"]
    /\ UNCHANGED <<confirmed, coordinator, verdict, told>>

\* Tick T, zone confirmed: read the stored verdict. If there is none yet,
\* write "aborted", which stops the coordinator from committing later.
ReachTickStored(z) ==
    /\ WriteOnce
    /\ map[z] = "undecided" /\ z \in confirmed
    /\ verdict' = IF verdict = "none" THEN "aborted" ELSE verdict
    /\ map' = [map EXCEPT ![z] = IF verdict' = "committed" THEN "new" ELSE "old"]
    /\ UNCHANGED <<confirmed, coordinator, told>>

ReachTickByMessage(z) ==
    /\ ~WriteOnce
    /\ map[z] = "undecided" /\ z \in confirmed
    /\ map' = [map EXCEPT ![z] = IF z \in told THEN "new" ELSE "old"]
    /\ UNCHANGED <<confirmed, coordinator, verdict, told>>

ReachTick(z) == ReachTickUnaware(z) \/ ReachTickStored(z) \/ ReachTickByMessage(z)

Next ==
    \/ Commit \/ CoordinatorDies
    \/ \E z \in Zones : Confirm(z) \/ TellZone(z) \/ ReachTick(z)

Spec == Init /\ [][Next]_vars /\ \A z \in Zones : WF_vars(ReachTick(z))

-----------------------------------------------------------------------------
\* After tick T, two zones never use different maps.
SameMap == \A a, b \in Zones :
    map[a] # "undecided" /\ map[b] # "undecided" => map[a] = map[b]

\* Every zone gets past tick T, even when the coordinator is dead.
NobodyWaitsForever == <>(\A z \in Zones : map[z] # "undecided")
=============================================================================
