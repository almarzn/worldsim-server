-------------------------------- MODULE Hit ---------------------------------
(* Shots reach a target that changes zone. The shooter's zone decides that a *)
(* shot hits, and tells the zone that owns the target over a network that    *)
(* loses, repeats and delays messages. That zone alone removes health.       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Crossing a border" and "When a zone       *)
(* server dies". The switches are all TRUE in the design.                   *)
(*                                                                         *)
(* Taken for granted, because proofs/handover and proofs/group show it: one *)
(* zone at a time simulates the target, it always arrives, the store knows  *)
(* who owns it, and a removed target leaves a marker there. Its zone does   *)
(* not crash during a handover.                                             *)
(*                                                                         *)
(* A crash loses some hits, and `lost` notes which: those that the target   *)
(* took and answered after its last save, or that the shooter's zone was    *)
(* still sending.                                                           *)
EXTENDS Naturals

CONSTANTS
    Shots, MaxMoves, MaxCrashes, MaxShooterCrashes, MaxRemovals,
    TwoShooters,     \* shots 1 and 2 come from two zones. FALSE: from the same one
    KeepSending,     \* the shooter's zone sends a hit again until the acknowledgment
    FrozenWaits,     \* a zone leaves hits on a frozen target alone, without an answer
    KnowShots,       \* a target remembers the numbers of the shots it took
    ListPerZone,     \* ... in one list for each shooter's zone
    CarryShots,      \* ... and keeps them when it changes zone
    SaveShots,       \* ... and in its save
    SameRecord,      \* ... which is the one of its health, so both go back together
    RefuseOld,       \* a target refuses a number too old for its list
    NewLife,         \* a zone that restarts numbers its shots in a new life
    TellOwner,       \* a zone that no longer has the target says who does
    LastAnswer,      \* ... and the shooter's zone only believes the answer to its last question
    AnswerForGone    \* a zone acknowledges a hit on a target that the store does not have

VARIABLES
    epoch,           \* how many times the target changed zone, which tells who holds it
    frozen,          \* the target is on its way to the other zone
    gone,            \* the target was removed, or died with its zone before any save
    target,          \* taken[s]: how often it took shot s. knows and oldest: its lists
    sent,            \* the target as the handover carries it
    stored, saved,   \* the store has the target, and how
    number,          \* the number of each shot, 0 before it is fired
    life, fired,     \* for each shooter's zone: its life, and how many shots it fired in this one
    owned,           \* ... the zone that it believes to own the target
    waiting,         \* the shots that are sent, without an acknowledgment yet
    lost,            \* the shots that a crash took back
    net, crashes

vars == <<epoch, frozen, gone, target, sent, stored, saved, number, life, fired, owned, waiting,          lost, net, crashes>>
owner   == <<epoch, frozen, gone, target, sent, stored, saved, crashes>>
shooter == <<number, life, fired, owned, waiting>>

Shooters == {"p", "q"}
From(s)  == IF TwoShooters /\ s = 2 THEN "q" ELSE "p"
Zone(e)  == e % 2
Numbers  == 1..30
Lists    == [Shooters -> [knows : SUBSET Numbers, oldest : 0..30]]
Targets  == [taken : [Shots -> 0..2], lists : Lists]
NoLists  == [p \in Shooters |-> [knows |-> {}, oldest |-> 0]]
Fresh    == [taken |-> [s \in Shots |-> 0], lists |-> NoLists]

IsTarget(t) ==
    /\ t.taken \in [Shots -> 0..2]
    /\ \A p \in Shooters : t.lists[p].knows \subseteq Numbers /\ t.lists[p].oldest \in 0..30

TypeOK ==
    /\ epoch \in 0..MaxMoves /\ frozen \in BOOLEAN /\ gone \in BOOLEAN /\ stored \in BOOLEAN
    /\ IsTarget(target) /\ IsTarget(sent) /\ IsTarget(saved)
    /\ number \in [Shots -> 0..30] /\ owned \in [Shooters -> 0..1]

    /\ waiting \subseteq Shots /\ lost \subseteq Shots

Init ==
    /\ epoch = 0 /\ frozen = FALSE /\ gone = FALSE /\ stored = FALSE
    /\ target = Fresh /\ sent = Fresh /\ saved = Fresh
    /\ number = [s \in Shots |-> 0]
    /\ life = [p \in Shooters |-> 1] /\ fired = [p \in Shooters |-> 0]
    /\ owned = [p \in Shooters |-> 0]
    /\ waiting = {} /\ lost = {} /\ net = {} /\ crashes = 0

Least(set) == CHOOSE x \in set : \A y \in set : x <= y

-----------------------------------------------------------------------------
\* The shooter's zone

\* Its numbers grow with each shot, and with each of its lives. It sees a ghost of the target,
\* which can be late.
Fire(s) ==
    LET p == From(s) IN
    /\ number[s] = 0 /\ \A t \in Shots : t < s => number[t] # 0
    /\ number' = [number EXCEPT ![s] = (IF NewLife THEN 10 * (life[p] - 1) ELSE 0) + fired[p] + 1]
    /\ fired' = [fired EXCEPT ![p] = @ + 1] /\ waiting' = waiting \cup {s}
    /\ \E e \in 0..epoch : owned' = [owned EXCEPT ![p] = Zone(e)]
    /\ UNCHANGED <<owner, life, lost, net>>

\* It sends to the last owner it heard of. It also says which is the oldest hit on this target
\* that it still sends.
Send(s) ==
    LET p == From(s) IN
    /\ s \in waiting
    /\ net' = net \cup {[kind |-> "hit", shot |-> s, number |-> number[s], to |-> owned[p], last |-> TRUE,
                         oldest |-> Least({number[t] : t \in {t \in waiting : From(t) = p}})]}
    /\ waiting' = IF KeepSending THEN waiting ELSE waiting \ {s}
    /\ UNCHANGED <<owner, number, life, fired, owned, lost>>

ReceiveAck(s) ==
    /\ s \in waiting /\ [kind |-> "ack", from |-> From(s), number |-> number[s]] \in net
    /\ waiting' = waiting \ {s}
    /\ UNCHANGED <<owner, number, life, fired, owned, lost, net>>

\* Each hit repeats the number of the last question. Here, `last` says whether it still is the last
\* one: a new owner makes every older answer worthless, so they leave the network.
ReceiveMoved(p) ==
    /\ \E m \in net : m.kind = "moved" /\ m.from = p /\ owned' = [owned EXCEPT ![p] = m.zone]
    /\ net' = IF LastAnswer
               THEN {IF m.kind = "hit" /\ From(m.shot) = p THEN [m EXCEPT !.last = FALSE] ELSE m :
                        m \in {m \in net : m.kind # "moved" \/ m.from # p}}
               ELSE net
    /\ UNCHANGED <<owner, number, life, fired, waiting, lost>>

\* It forgets what it was sending, and starts a new life.
ShooterCrash(p) ==
    /\ life[p] <= MaxShooterCrashes
    /\ life' = [life EXCEPT ![p] = @ + 1] /\ fired' = [fired EXCEPT ![p] = 0]
    /\ lost' = lost \cup {s \in waiting : From(s) = p} /\ waiting' = {s \in waiting : From(s) # p}
    /\ UNCHANGED <<owner, number, owned, net>>

-----------------------------------------------------------------------------
\* The owner of the target

\* The target forgets the numbers that nobody sends any more, and refuses them from then on.
Take(t, m) ==
    LET s        == m.shot
        p        == IF ListPerZone THEN From(s) ELSE "p"
        list     == t.lists[p]
        repeated == \/ KnowShots /\ m.number \in list.knows
                    \/ RefuseOld /\ m.number < list.oldest
        oldest   == IF m.oldest > list.oldest THEN m.oldest ELSE list.oldest
    IN [taken |-> IF repeated \/ t.taken[s] = 2 THEN t.taken ELSE [t.taken EXCEPT ![s] = @ + 1],
        lists |-> [t.lists EXCEPT ![p] =
                     [knows |-> {n \in list.knows \cup {m.number} : n >= oldest}, oldest |-> oldest]]]

\* A zone that does not have the target reads the store. The message stays in the network, so it
\* can arrive again later.
Receive(m) ==
    LET ack   == [kind |-> "ack", from |-> From(m.shot), number |-> m.number]
        moved == [kind |-> "moved", from |-> From(m.shot), zone |-> Zone(epoch)]
    IN
    /\ m \in net /\ m.kind = "hit"
    /\ \/ gone /\ AnswerForGone /\ net' = net \cup {ack} /\ UNCHANGED target
       \/ /\ ~gone /\ m.to = Zone(epoch) /\ (~frozen \/ ~FrozenWaits)
          /\ net' = net \cup {ack} /\ target' = Take(target, m)
       \/ /\ ~gone /\ m.to # Zone(epoch) /\ TellOwner
          /\ net' = (IF m.last THEN net \cup {moved} ELSE net) /\ UNCHANGED target
    /\ UNCHANGED <<epoch, frozen, gone, sent, stored, saved, crashes, shooter, lost>>

Lose(m) ==
    /\ m \in net /\ net' = net \ {m}
    /\ UNCHANGED <<owner, shooter, lost>>

\* Nobody leaves before being saved.
Leave ==
    /\ ~frozen /\ ~gone /\ stored /\ epoch < MaxMoves
    /\ frozen' = TRUE /\ sent' = target
    /\ UNCHANGED <<epoch, gone, target, stored, saved, crashes, shooter, lost, net>>

Arrive ==
    /\ frozen
    /\ frozen' = FALSE /\ epoch' = epoch + 1
    /\ target' = IF CarryShots THEN sent ELSE [sent EXCEPT !.lists = NoLists]
    /\ sent' = Fresh /\ saved' = target' /\ stored' = TRUE
    /\ UNCHANGED <<gone, crashes, shooter, lost, net>>

Save ==
    /\ ~frozen /\ ~gone /\ (crashes < MaxCrashes \/ epoch < MaxMoves)
    /\ saved' = (IF SaveShots THEN target ELSE [target EXCEPT !.lists = NoLists]) /\ stored' = TRUE
    /\ UNCHANGED <<epoch, frozen, gone, target, sent, crashes, shooter, lost, net>>

\* A hit that is still sent counts again after a crash, so only an answered one can be lost.
Answered(s) ==
    s \notin waiting \/ [kind |-> "ack", from |-> From(s), number |-> number[s]] \in net

\* The target comes back as in its last save. Without any, it is gone.
Crash ==
    /\ crashes < MaxCrashes /\ ~frozen /\ ~gone
    /\ target' = (IF SameRecord THEN saved ELSE [saved EXCEPT !.lists = target.lists])
    /\ crashes' = crashes + 1 /\ gone' = ~stored
    /\ lost' = lost \cup {s \in Shots : target.taken[s] > saved.taken[s] /\ Answered(s)}
    /\ UNCHANGED <<epoch, frozen, sent, stored, saved, shooter, net>>

Remove ==
    /\ MaxRemovals > 0 /\ ~gone /\ ~frozen
    /\ gone' = TRUE
    /\ UNCHANGED <<epoch, frozen, target, sent, stored, saved, crashes, shooter, lost, net>>

Next ==
    \/ \E s \in Shots : Fire(s) \/ Send(s) \/ ReceiveAck(s)
    \/ \E p \in Shooters : ReceiveMoved(p) \/ (p \in {From(s) : s \in Shots} /\ ShooterCrash(p))
    \/ \E m \in net : Receive(m) \/ Lose(m)
    \/ Leave \/ Arrive \/ Save \/ Crash \/ Remove

\* Fairness: what is sent again and again arrives in the end, in both directions.
ReceiveShot(s) == \E m \in net : m.kind = "hit" /\ m.shot = s /\ m.to = owned[From(s)] /\ Receive(m)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Arrive)
    /\ \A p \in Shooters : SF_vars(ReceiveMoved(p))
    /\ \A s \in Shots :
          WF_vars(Fire(s)) /\ WF_vars(Send(s)) /\ SF_vars(ReceiveAck(s)) /\ SF_vars(ReceiveShot(s))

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
