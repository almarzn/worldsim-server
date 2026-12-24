-------------------------------- MODULE Hit ---------------------------------
(* Shots reach a target that changes zone. The shooter's zone decides that a *)
(* shot hits, and tells the zone that owns the target over a network that    *)
(* loses, repeats and delays messages. That zone alone removes health.       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Crossing a border" and "When a zone       *)
(* server dies". The switches are all TRUE in the design.                   *)
(*                                                                         *)
(* Taken for granted, because proofs/handover shows it: one zone at a time  *)
(* simulates the target, and it always arrives. The shooter does not crash. *)
(* A crash of the target's zone takes the target back to its last save. A   *)
(* hit that was acknowledged since is then lost: that is accepted, and      *)
(* accepted-crash.cfg shows it.                                             *)
EXTENDS Naturals

CONSTANTS
    Shots, MaxMoves, MaxCrashes,
    KeepSending,     \* the shooter's zone sends a hit again until the acknowledgment
    FrozenWaits,     \* a zone leaves hits on a frozen target alone, without an answer
    KnowShots,       \* a target remembers the shots it took
    CarryShots,      \* ... and keeps that list when it changes zone
    SaveShots        \* ... and in its save

VARIABLES
    zone,            \* the zone that holds the target
    frozen,          \* the target is on its way to the other zone
    target,          \* taken[s]: how often it took shot s. knows: the shots it remembers
    sent,            \* the target as the handover carries it
    saved,           \* the target as the store holds it
    unsent,          \* the shots that the shooter's zone has not sent yet
    waiting,         \* the shots that it has sent, without an acknowledgment
    net, moves, crashes

vars == <<zone, frozen, target, sent, saved, unsent, waiting, net, moves, crashes>>

Zones   == {"left", "right"}
Targets == [taken : [Shots -> 0..2], knows : SUBSET Shots]
Fresh   == [taken |-> [s \in Shots |-> 0], knows |-> {}]

TypeOK ==
    /\ zone \in Zones /\ frozen \in BOOLEAN
    /\ target \in Targets /\ sent \in Targets /\ saved \in Targets
    /\ unsent \subseteq Shots /\ waiting \subseteq Shots
    /\ net \subseteq [kind : {"hit"}, shot : Shots, to : Zones]
                     \cup [kind : {"ack"}, shot : Shots]

Init ==
    /\ zone = "left" /\ frozen = FALSE
    /\ target = Fresh /\ sent = Fresh /\ saved = Fresh
    /\ unsent = Shots /\ waiting = {} /\ net = {}
    /\ moves = 0 /\ crashes = 0

HitOn(s, z) == [kind |-> "hit", shot |-> s, to |-> z]
Ack(s)      == [kind |-> "ack", shot |-> s]

\* The shooter's zone sends to the zone where it last saw the target, so to any of them.
Send(s, z) ==
    /\ s \in unsent \/ (s \in waiting /\ KeepSending)
    /\ net' = net \cup {HitOn(s, z)}
    /\ unsent' = unsent \ {s} /\ waiting' = waiting \cup {s}
    /\ UNCHANGED <<zone, frozen, target, sent, saved, moves, crashes>>

Take(t, s) ==
    IF KnowShots /\ s \in t.knows THEN t
    ELSE [taken |-> [t.taken EXCEPT ![s] = IF @ = 2 THEN 2 ELSE @ + 1], knows |-> t.knows \cup {s}]

\* The message stays in the network, so it can arrive again later.
Receive(s, z) ==
    /\ HitOn(s, z) \in net /\ z = zone
    /\ ~frozen \/ ~FrozenWaits
    /\ target' = Take(target, s)
    /\ net' = net \cup {Ack(s)}
    /\ UNCHANGED <<zone, frozen, sent, saved, unsent, waiting, moves, crashes>>

ReceiveAck(s) ==
    /\ Ack(s) \in net
    /\ waiting' = waiting \ {s}
    /\ UNCHANGED <<zone, frozen, target, sent, saved, unsent, net, moves, crashes>>

Lose(m) ==
    /\ m \in net /\ net' = net \ {m}
    /\ UNCHANGED <<zone, frozen, target, sent, saved, unsent, waiting, moves, crashes>>

Leave ==
    /\ ~frozen /\ moves < MaxMoves
    /\ frozen' = TRUE /\ sent' = target /\ moves' = moves + 1
    /\ UNCHANGED <<zone, target, saved, unsent, waiting, net, crashes>>

Arrive ==
    /\ frozen
    /\ frozen' = FALSE
    /\ zone' = CHOOSE z \in Zones : z # zone
    /\ target' = IF CarryShots THEN sent ELSE [sent EXCEPT !.knows = {}]
    /\ saved' = target'
    /\ UNCHANGED <<sent, unsent, waiting, net, moves, crashes>>

Save ==
    /\ ~frozen /\ crashes < MaxCrashes
    /\ saved' = IF SaveShots THEN target ELSE [target EXCEPT !.knows = {}]
    /\ UNCHANGED <<zone, frozen, target, sent, unsent, waiting, net, moves, crashes>>

Crash ==
    /\ crashes < MaxCrashes /\ ~frozen
    /\ target' = saved /\ crashes' = crashes + 1
    /\ UNCHANGED <<zone, frozen, sent, saved, unsent, waiting, net, moves>>

Next ==
    \/ \E s \in Shots, z \in Zones : Send(s, z) \/ Receive(s, z)
    \/ \E s \in Shots : ReceiveAck(s)
    \/ \E m \in net : Lose(m)
    \/ Leave \/ Arrive \/ Save \/ Crash

\* Fairness: a hit sent again and again reaches the zone that holds the target.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Arrive)
    /\ \A s \in Shots, z \in Zones : WF_vars(Send(s, z)) /\ SF_vars(Receive(s, z))

-----------------------------------------------------------------------------
\* Never twice: no shot counts twice, even after a crash.
NeverTwice == \A s \in Shots : target.taken[s] <= 1

\* Never forgotten: a shot that the shooter's zone stopped sending has counted.
Counted == \A s \in Shots \ (unsent \cup waiting) :
    (IF frozen THEN sent ELSE target).taken[s] >= 1
CountedUntilCrash == crashes = 0 => Counted

\* Always arrives: every shot counts in the end, unless a crash takes it back.
AlwaysArrives == \A s \in Shots : <>(target.taken[s] >= 1 \/ crashes > 0)
=============================================================================
