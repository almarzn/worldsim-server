-------------------------------- MODULE Hit ---------------------------------
(* Shots reach a target that changes zone. The shooter's zone decides that a *)
(* shot hits, and tells the zone that owns the target over a network that    *)
(* loses, repeats and delays messages. That zone alone removes health.       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Crossing a border" and "When a zone       *)
(* server dies". The switches are all TRUE in the design.                   *)
(*                                                                         *)
(* Taken for granted, because proofs/handover shows it: one zone at a time  *)
(* simulates the target, it always arrives, and a removed target leaves a   *)
(* marker that every zone can read. The two zone servers do not crash       *)
(* during a handover.                                                       *)
(*                                                                         *)
(* A crash loses some hits, and `lost` notes which: those that the target   *)
(* took after its last save, or that the shooter's zone was still sending.  *)
EXTENDS Naturals

CONSTANTS
    Shots, MaxMoves, MaxCrashes, MaxShooterCrashes, MaxRemovals,
    KeepSending,     \* the shooter's zone sends a hit again until the acknowledgment
    FrozenWaits,     \* a zone leaves hits on a frozen target alone, without an answer
    KnowShots,       \* a target remembers the numbers of the shots it took
    CarryShots,      \* ... and keeps that list when it changes zone
    SaveShots,       \* ... and in its save
    RefuseOld,       \* a target refuses a number too old for its list
    NewLife,         \* a zone that restarts numbers its shots in a new life
    AnswerForGone    \* any zone acknowledges a hit on a target that was removed

VARIABLES
    zone,            \* the zone that holds the target
    frozen,          \* the target is on its way to the other zone
    gone,            \* the target was removed for good
    target,          \* taken[s]: how often it took shot s. knows and oldest: its list
    sent,            \* the target as the handover carries it
    saved,           \* the target as the store holds it
    number,          \* the number of each shot, 0 before it is fired
    life, fired,     \* the life of the shooter's zone, and how many shots it fired in this one
    waiting,         \* the shots that it sends, without an acknowledgment yet
    lost,            \* the shots that a crash took back
    net, moves, crashes

vars == <<zone, frozen, gone, target, sent, saved, number, life, fired, waiting, lost, net,
          moves, crashes>>
mine == <<number, life, fired>>

Zones   == {"left", "right"}
Numbers == 1..30
Targets == [taken : [Shots -> 0..2], knows : SUBSET Numbers, oldest : 0..30]
Fresh   == [taken |-> [s \in Shots |-> 0], knows |-> {}, oldest |-> 0]

TypeOK ==
    /\ zone \in Zones /\ frozen \in BOOLEAN /\ gone \in BOOLEAN
    /\ target \in Targets /\ sent \in Targets /\ saved \in Targets
    /\ number \in [Shots -> 0..30] /\ waiting \subseteq Shots /\ lost \subseteq Shots
    /\ net \subseteq [kind : {"hit"}, shot : Shots, number : Numbers, oldest : Numbers, to : Zones]
                     \cup [kind : {"ack"}, number : Numbers]

Init ==
    /\ zone = "left" /\ frozen = FALSE /\ gone = FALSE
    /\ target = Fresh /\ sent = Fresh /\ saved = Fresh
    /\ number = [s \in Shots |-> 0] /\ life = 1 /\ fired = 0
    /\ waiting = {} /\ lost = {} /\ net = {} /\ moves = 0 /\ crashes = 0

Least(set) == CHOOSE x \in set : \A y \in set : x <= y

-----------------------------------------------------------------------------
\* Numbers grow with each shot, and with each life of the shooter's zone.
Fire(s) ==
    /\ number[s] = 0 /\ \A t \in Shots : t < s => number[t] # 0
    /\ number' = [number EXCEPT ![s] = (IF NewLife THEN 10 * (life - 1) ELSE 0) + fired + 1]
    /\ fired' = fired + 1 /\ waiting' = waiting \cup {s}
    /\ UNCHANGED <<zone, frozen, gone, target, sent, saved, life, lost, net, moves, crashes>>

\* The shooter's zone sends to the zone where it last saw the target, so to any of them. It
\* also says which is the oldest hit on this target that it still sends.
Send(s, z) ==
    /\ s \in waiting
    /\ net' = net \cup {[kind |-> "hit", shot |-> s, number |-> number[s],
                         oldest |-> Least({number[t] : t \in waiting}), to |-> z]}
    /\ waiting' = IF KeepSending THEN waiting ELSE waiting \ {s}
    /\ UNCHANGED <<zone, frozen, gone, target, sent, saved, mine, lost, moves, crashes>>

\* The target forgets the numbers that nobody sends any more, and refuses them from then on.
Take(t, m) ==
    LET repeated == \/ KnowShots /\ m.number \in t.knows
                    \/ RefuseOld /\ m.number < t.oldest
        oldest   == IF m.oldest > t.oldest THEN m.oldest ELSE t.oldest
        s        == m.shot
    IN [taken  |-> IF repeated \/ t.taken[s] = 2 THEN t.taken ELSE [t.taken EXCEPT ![s] = @ + 1],
        knows  |-> {n \in t.knows \cup {m.number} : n >= oldest},
        oldest |-> oldest]

\* The message stays in the network, so it can arrive again later.
Receive(m) ==
    /\ m \in net /\ m.kind = "hit"
    /\ IF gone THEN AnswerForGone /\ target' = target
       ELSE m.to = zone /\ (~frozen \/ ~FrozenWaits) /\ target' = Take(target, m)
    /\ net' = net \cup {[kind |-> "ack", number |-> m.number]}
    /\ UNCHANGED <<zone, frozen, gone, sent, saved, mine, waiting, lost, moves, crashes>>

ReceiveAck(s) ==
    /\ s \in waiting /\ [kind |-> "ack", number |-> number[s]] \in net
    /\ waiting' = waiting \ {s}
    /\ UNCHANGED <<zone, frozen, gone, target, sent, saved, mine, lost, net, moves, crashes>>

Lose(m) ==
    /\ m \in net /\ net' = net \ {m}
    /\ UNCHANGED <<zone, frozen, gone, target, sent, saved, mine, waiting, lost, moves, crashes>>

Leave ==
    /\ ~frozen /\ ~gone /\ moves < MaxMoves
    /\ frozen' = TRUE /\ sent' = target /\ moves' = moves + 1
    /\ UNCHANGED <<zone, gone, target, saved, mine, waiting, lost, net, crashes>>

Arrive ==
    /\ frozen
    /\ frozen' = FALSE
    /\ zone' = CHOOSE z \in Zones : z # zone
    /\ target' = IF CarryShots THEN sent ELSE [sent EXCEPT !.knows = {}, !.oldest = 0]
    /\ saved' = target'
    /\ UNCHANGED <<gone, sent, mine, waiting, lost, net, moves, crashes>>

Save ==
    /\ ~frozen /\ ~gone /\ crashes < MaxCrashes
    /\ saved' = IF SaveShots THEN target ELSE [target EXCEPT !.knows = {}, !.oldest = 0]
    /\ UNCHANGED <<zone, frozen, gone, target, sent, mine, waiting, lost, net, moves, crashes>>

\* The target comes back as in its last save.
Crash ==
    /\ crashes < MaxCrashes /\ ~frozen /\ ~gone
    /\ target' = saved /\ crashes' = crashes + 1
    /\ lost' = lost \cup {s \in Shots : target.taken[s] > saved.taken[s]}
    /\ UNCHANGED <<zone, frozen, gone, sent, saved, mine, waiting, net, moves>>

\* The shooter's zone forgets what it was sending, and starts a new life.
ShooterCrash ==
    /\ life <= MaxShooterCrashes
    /\ life' = life + 1 /\ fired' = 0 /\ lost' = lost \cup waiting /\ waiting' = {}
    /\ UNCHANGED <<zone, frozen, gone, target, sent, saved, number, net, moves, crashes>>

Remove ==
    /\ MaxRemovals > 0 /\ ~gone /\ ~frozen
    /\ gone' = TRUE
    /\ UNCHANGED <<zone, frozen, target, sent, saved, mine, waiting, lost, net, moves, crashes>>

Next ==
    \/ \E s \in Shots : Fire(s) \/ ReceiveAck(s) \/ \E z \in Zones : Send(s, z)
    \/ \E m \in net : Receive(m) \/ Lose(m)
    \/ Leave \/ Arrive \/ Save \/ Crash \/ ShooterCrash \/ Remove

\* Fairness: a hit sent again and again reaches the zone that holds the target, and so does the
\* acknowledgment on its way back.
ReceiveShot(s, z) == \E m \in net : m.kind = "hit" /\ m.shot = s /\ m.to = z /\ Receive(m)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Arrive)
    /\ \A s \in Shots :
          /\ WF_vars(Fire(s)) /\ SF_vars(ReceiveAck(s))
          /\ \A z \in Zones : WF_vars(Send(s, z)) /\ SF_vars(ReceiveShot(s, z))

-----------------------------------------------------------------------------
\* Never twice: no shot counts twice, even after a crash.
NeverTwice == \A s \in Shots : target.taken[s] <= 1

\* Never forgotten: a shot that the shooter's zone stopped sending has counted, unless a crash
\* took it back or the target is gone.
Counted == \A s \in Shots : number[s] # 0 /\ s \notin waiting /\ s \notin lost /\ ~gone =>
    (IF frozen THEN sent ELSE target).taken[s] >= 1

\* A crash loses hits. The design accepts it.
NothingLost == lost = {}

\* Always answered: the shooter's zone never sends a hit for ever.
AlwaysAnswered == \A s \in Shots : <>(number[s] # 0 /\ s \notin waiting)
=============================================================================
