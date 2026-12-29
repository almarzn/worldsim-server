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
(* who owns it from the moment it enters the world, and a removed target    *)
(* leaves a marker there. Its zone does not crash during a handover.        *)
(*                                                                         *)
(* A passer-by has no record in the store until it first changes zone. A    *)
(* server that dies takes its passers-by with it, so that is a removal here.*)
(* The marker of one that had a record says in which zone it was removed.   *)
(*                                                                         *)
(* There is no clock and no health here. `taken` counts the hits that the   *)
(* zone of the target dealt with. What each does is for the universe, and   *)
(* one that is too old, or on a target asleep, does nothing.                *)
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
    AskStore,        \* the shooter's zone asks the store who has the target while nobody answers
    StopForGone,     \* ... and stops sending once the store does not have it
    Stored,          \* the target is a player, whom the store knows. FALSE: a passer-by
    AnswerForGone,   \* the zone of a passer-by answers a hit on one that is gone
    RememberLeft,    \* ... but says nothing about one that left for another zone
    KnowsWhoLeft,    \* a zone that shoots at a passer-by who just left it knows that it had it
    NoRecordGoesOn   \* the shooter's zone goes on when the store has no record of a passer-by

VARIABLES
    epoch,           \* how many times the target changed zone, which tells who holds it
    frozen,          \* the target is on its way to the other zone
    gone,            \* the target was removed
    forgets,         \* the zone that a passer-by left no longer knows that it did
    target,          \* taken[s]: how often it took shot s. knows and oldest: its lists
    sent,            \* the target as the handover carries it
    saved,           \* ... and as the store has it
    number,          \* the number of each shot, 0 before it is fired
    life, fired,     \* for each shooter's zone: its life, and how many shots it fired in this one
    owned,           \* ... the zone that it believes to own the target
    answer,          \* ... the answer of the store that is on its way to it: a zone, Gone or Nothing
    waiting,         \* the shots that are sent, without an acknowledgment yet
    lost,            \* the shots that a crash took back
    net, crashes

vars == <<epoch, frozen, gone, forgets, target, sent, saved, number, life, fired, owned, answer, waiting,
          lost, net, crashes>>
owner   == <<epoch, frozen, gone, forgets, target, sent, saved, crashes>>
shooter == <<number, life, fired, owned, answer, waiting>>

Shooters == {"p", "q"}
From(s)  == IF TwoShooters /\ s = 2 THEN "q" ELSE "p"
Zone(e)  == e % 2
Gone     == 2
Nothing  == 3
NoRecord == 4
\* No zone has shown the target to the shooter's zone, which had it itself.
Unknown  == 2
Numbers  == 1..30
Lists    == [Shooters -> [knows : SUBSET Numbers, oldest : 0..30]]
Targets  == [taken : [Shots -> 0..2], lists : Lists]
NoLists  == [p \in Shooters |-> [knows |-> {}, oldest |-> 0]]
Fresh    == [taken |-> [s \in Shots |-> 0], lists |-> NoLists]

IsTarget(t) ==
    /\ t.taken \in [Shots -> 0..2]
    /\ \A p \in Shooters : t.lists[p].knows \subseteq Numbers /\ t.lists[p].oldest \in 0..30

TypeOK ==
    /\ epoch \in 0..MaxMoves /\ frozen \in BOOLEAN /\ gone \in BOOLEAN /\ forgets \in BOOLEAN
    /\ IsTarget(target) /\ IsTarget(sent) /\ IsTarget(saved)
    /\ number \in [Shots -> 0..30] /\ owned \in [Shooters -> 0..2]
    /\ answer \in [Shooters -> 0..4]
    /\ waiting \subseteq Shots /\ lost \subseteq Shots

Init ==
    /\ epoch = 0 /\ frozen = FALSE /\ gone = FALSE /\ forgets = ~RememberLeft
    /\ target = Fresh /\ sent = Fresh /\ saved = Fresh
    /\ number = [s \in Shots |-> 0]
    /\ life = [p \in Shooters |-> 1] /\ fired = [p \in Shooters |-> 0]
    /\ owned = [p \in Shooters |-> 0] /\ answer = [p \in Shooters |-> Nothing]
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
    /\ \/ \E e \in 0..epoch : owned' = [owned EXCEPT ![p] = Zone(e)]
       \/ /\ ~KnowsWhoLeft /\ ~Stored /\ frozen /\ epoch = 0
          /\ owned' = [owned EXCEPT ![p] = Unknown]
    /\ UNCHANGED <<owner, life, answer, lost, net>>

\* It sends to the last owner it heard of. It also says which is the oldest hit on this target
\* that it still sends.
Send(s) ==
    LET p == From(s) IN
    /\ s \in waiting
    /\ net' = net \cup {[kind |-> "hit", shot |-> s, number |-> number[s], to |-> owned[p],
                         oldest |-> Least({number[t] : t \in {t \in waiting : From(t) = p}})]}
    /\ waiting' = IF KeepSending THEN waiting ELSE waiting \ {s}
    /\ UNCHANGED <<owner, number, life, fired, owned, answer, lost>>

ReceiveAck(s) ==
    /\ s \in waiting /\ [kind |-> "ack", from |-> From(s), number |-> number[s]] \in net
    /\ waiting' = waiting \ {s}
    /\ UNCHANGED <<owner, number, life, fired, owned, answer, lost, net>>

\* One question at a time. The answer can be out of date when it comes: then nobody acknowledges, and
\* the zone asks again.
Ask(p) ==
    /\ AskStore /\ answer[p] = Nothing /\ \E s \in waiting : From(s) = p
    /\ answer' = [answer EXCEPT ![p] = IF Stored THEN (IF gone THEN Gone ELSE Zone(epoch))
                                       ELSE (IF epoch = 0 THEN NoRecord ELSE Zone(epoch))]
    /\ UNCHANGED <<owner, number, life, fired, owned, waiting, lost, net>>

Hear(p) ==
    /\ answer[p] # Nothing /\ answer' = [answer EXCEPT ![p] = Nothing]
    /\ owned' = (IF answer[p] \in {Gone, NoRecord} THEN owned ELSE [owned EXCEPT ![p] = answer[p]])
    /\ waiting' = (IF \/ answer[p] = Gone /\ StopForGone
                      \/ answer[p] = NoRecord /\ (~NoRecordGoesOn \/ owned[p] = Unknown) THEN {s \in waiting : From(s) # p} ELSE waiting)
    /\ UNCHANGED <<owner, number, life, fired, lost, net>>

\* It forgets what it was sending, and starts a new life.
ShooterCrash(p) ==
    /\ life[p] <= MaxShooterCrashes
    /\ life' = [life EXCEPT ![p] = @ + 1] /\ fired' = [fired EXCEPT ![p] = 0]
    /\ lost' = lost \cup {s \in waiting : From(s) = p} /\ waiting' = {s \in waiting : From(s) # p}
    /\ answer' = [answer EXCEPT ![p] = Nothing]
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

\* A zone that does not have the target says nothing. The message stays in the network, so it can
\* arrive again later.
Receive(m) ==
    LET ack == [kind |-> "ack", from |-> From(m.shot), number |-> m.number] IN
    /\ m \in net /\ m.kind = "hit"
    /\ ~gone /\ m.to = Zone(epoch) /\ (~frozen \/ ~FrozenWaits)
    /\ net' = net \cup {ack} /\ target' = Take(target, m)
    /\ UNCHANGED <<epoch, frozen, gone, forgets, sent, saved, crashes, shooter, lost>>

\* The store cannot say that a passer-by is gone, so the last zone that had it does.
ReceiveForGone(m) ==
    /\ ~Stored /\ AnswerForGone /\ gone
    /\ m \in net /\ m.kind = "hit" /\ m.to = Zone(epoch)
    /\ net' = net \cup {[kind |-> "ack", from |-> From(m.shot), number |-> m.number]}
    /\ UNCHANGED <<owner, shooter, lost>>

\* A new server in the zone that the passer-by left takes it for one that is gone.
ReceiveForLeft(m) ==
    /\ ~Stored /\ AnswerForGone /\ forgets
    /\ m \in net /\ m.kind = "hit" /\ m.to # Zone(epoch)
    /\ net' = net \cup {[kind |-> "ack", from |-> From(m.shot), number |-> m.number]}
    /\ lost' = (IF RememberLeft THEN lost \cup {m.shot} ELSE lost)
    /\ UNCHANGED <<owner, shooter>>

\* The zone that the passer-by left gets a new server.
CrashBehind ==
    /\ ~Stored /\ crashes < MaxCrashes /\ epoch > 0 /\ ~frozen
    /\ crashes' = crashes + 1 /\ forgets' = TRUE
    /\ UNCHANGED <<epoch, frozen, gone, target, sent, saved, shooter, lost, net>>

Lose(m) ==
    /\ m \in net /\ net' = net \ {m}
    /\ UNCHANGED <<owner, shooter, lost>>

Leave ==
    /\ ~frozen /\ ~gone /\ epoch < MaxMoves
    /\ frozen' = TRUE /\ sent' = target
    /\ UNCHANGED <<epoch, gone, forgets, target, saved, crashes, shooter, lost, net>>

Arrive ==
    /\ frozen
    /\ frozen' = FALSE /\ epoch' = epoch + 1
    /\ target' = IF CarryShots THEN sent ELSE [sent EXCEPT !.lists = NoLists]
    /\ sent' = Fresh /\ saved' = target' /\ forgets' = ~RememberLeft
    /\ UNCHANGED <<gone, crashes, shooter, lost, net>>

Save ==
    /\ Stored /\ ~frozen /\ ~gone /\ (crashes < MaxCrashes \/ epoch < MaxMoves)
    /\ saved' = (IF SaveShots THEN target ELSE [target EXCEPT !.lists = NoLists])
    /\ UNCHANGED <<epoch, frozen, gone, forgets, target, sent, crashes, shooter, lost, net>>

\* A hit that is still sent counts again after a crash, so only an answered one can be lost.
Answered(s) ==
    s \notin waiting \/ [kind |-> "ack", from |-> From(s), number |-> number[s]] \in net

\* The target comes back as in its last save, or as it entered the world.
Crash ==
    /\ Stored /\ crashes < MaxCrashes /\ ~frozen /\ ~gone
    /\ target' = (IF SameRecord THEN saved ELSE [saved EXCEPT !.lists = target.lists])
    /\ crashes' = crashes + 1
    /\ lost' = lost \cup {s \in Shots : target.taken[s] > saved.taken[s] /\ Answered(s)}
    /\ UNCHANGED <<epoch, frozen, gone, forgets, sent, saved, shooter, net>>

Remove ==
    /\ MaxRemovals > 0 /\ ~gone /\ ~frozen
    /\ gone' = TRUE
    /\ UNCHANGED <<epoch, frozen, forgets, target, sent, saved, crashes, shooter, lost, net>>

Next ==
    \/ \E s \in Shots : Fire(s) \/ Send(s) \/ ReceiveAck(s)
    \/ \E p \in Shooters : Ask(p) \/ Hear(p) \/ (p \in {From(s) : s \in Shots} /\ ShooterCrash(p))
    \/ \E m \in net : Receive(m) \/ ReceiveForGone(m) \/ ReceiveForLeft(m) \/ Lose(m)
    \/ Leave \/ Arrive \/ Save \/ Crash \/ CrashBehind \/ Remove

\* Fairness: what is sent again and again arrives in the end, in both directions.
ReceiveShot(s) ==
    \E m \in net : /\ m.kind = "hit" /\ m.shot = s /\ m.to = owned[From(s)]
                    /\ (Receive(m) \/ ReceiveForGone(m))

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Arrive)
    /\ \A p \in Shooters : WF_vars(Ask(p)) /\ WF_vars(Hear(p))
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
