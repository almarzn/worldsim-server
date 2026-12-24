------------------------------- MODULE Group --------------------------------
(* Entities that interact form a group. A group moves between zone servers *)
(* as a whole, and entities join and leave groups while servers crash.     *)
(*                                                                         *)
(* Design: docs/architecture.md, "Groups stay together". The switches      *)
(* below are all TRUE in the design. Each broken variant turns one off.    *)
(*                                                                         *)
(* The store has two kinds of records. The record of a group says which    *)
(* zone owns it. The record of an entity says which group it is in, and    *)
(* never names a zone. So one write moves a whole group. The record of the  *)
(* group also keeps the state of each member on arrival, which the model    *)
(* does not follow.                                                        *)
(*                                                                         *)
(* Checked in ../handover, so taken for granted here: a server stops       *)
(* before its zone is given away, messages are sent again until answered,  *)
(* the store is written before the receiver simulates. The store never     *)
(* forgets a write it has accepted.                                        *)
(*                                                                         *)
(* The network never drops a message here. It delivers it late, several    *)
(* times, out of order or never, which covers a loss.                      *)
EXTENDS Naturals

CONSTANTS
    Zones,
    Entities,       \* 1..n, where entity e starts in group e, or all in group 1
    Groups,         \* a new group takes a number that was never used
    MaxHandovers, MaxMoves, MaxFaults,
    OneRecord,      \* the zone is written once, in the record of the group
    SameServer,     \* a server only joins groups that it simulates itself
    WaitForWrites,  \* a group leaves once every write about its members is answered
    WaitForMembers, \* a new server loads every member before the group leaves
    CheckVersion,   \* the store refuses a write based on an old version of the record
    NewVersion,     \* loading an entity gives its record a new version
    KeepLooking,    \* a server goes on loading entities that the store puts in its groups
    DropOldCopies   \* a group that comes back replaces the old, frozen copy

VARIABLES
    role,           \* role[z][g]: "simulates", "frozen" or "none"
    epoch,          \* epoch[z][g]: the epoch of the group, as zone z knows it
    target,         \* target[z][g]: where a frozen group is going
    copy,           \* copy[z][e]: the group and version of the entity, version 0 for no copy
    pending,        \* pending[z][e]: the group that z asked the store to put e in, or 0
    waiting,        \* waiting[z][g]: members that zone z found in the store and has not loaded yet
    group,          \* the store: group[g] has the zone and the epoch, epoch 0 for no record
    entity,         \* the store: entity[e] has the group and the version, or is marked as gone
    linked,         \* only without OneRecord: the entities are together, but the store does not know
    net, handovers, moves, faults

vars == <<role, epoch, target, copy, pending, waiting, group, entity, linked, net, handovers, moves, faults>>

NoCopy == [group |-> 1, version |-> 0]

TypeOK ==
    /\ role \in [Zones -> [Groups -> {"simulates", "frozen", "none"}]]
    /\ epoch \in [Zones -> [Groups -> Nat]]
    /\ target \in [Zones -> [Groups -> Zones]]
    /\ copy \in [Zones -> [Entities -> [group : Groups, version : Nat]]]
    /\ pending \in [Zones -> [Entities -> Groups \cup {0}]]
    /\ waiting \in [Zones -> [Groups -> SUBSET Entities]]
    /\ group \in [Groups -> [zone : Zones, epoch : Nat]]
    /\ entity \in [Entities -> [group : Groups, version : Nat, gone : BOOLEAN]]
    /\ linked \in BOOLEAN

\* Zones are interchangeable, so group 1 always starts in the same one.
Init ==
    \E home \in [Groups -> Zones], together \in BOOLEAN :
        LET start(e) == IF together THEN 1 ELSE e
            used(g) == \E e \in Entities : start(e) = g IN
        /\ home[1] = CHOOSE z \in Zones : TRUE
        /\ OneRecord \/ ~together
        /\ \A g \in Groups : used(g) \/ home[g] = home[1]
        /\ role = [z \in Zones |-> [g \in Groups |-> IF used(g) /\ home[g] = z THEN "simulates" ELSE "none"]]
        /\ epoch = [z \in Zones |-> [g \in Groups |-> IF used(g) /\ home[g] = z THEN 1 ELSE 0]]
        /\ target = [z \in Zones |-> [g \in Groups |-> z]]
        /\ copy = [z \in Zones |-> [e \in Entities |->
                     IF home[start(e)] = z THEN [group |-> start(e), version |-> 1] ELSE NoCopy]]
        /\ pending = [z \in Zones |-> [e \in Entities |-> 0]]
        /\ waiting = [z \in Zones |-> [g \in Groups |-> {}]]
        /\ group = [g \in Groups |-> [zone |-> home[g], epoch |-> IF used(g) THEN 1 ELSE 0]]
        /\ entity = [e \in Entities |-> [group |-> start(e), version |-> 1, gone |-> FALSE]]
        /\ linked = FALSE /\ net = {} /\ handovers = 0 /\ moves = 0 /\ faults = 0

Has(z, e)       == copy[z][e].version > 0
Members(z, g)   == {e \in Entities : Has(z, e) /\ copy[z][e].group = g}
Recorded(g)     == {e \in Entities : entity[e].group = g /\ ~entity[e].gone}
Simulates(z, e) == Has(z, e) /\ role[z][copy[z][e].group] = "simulates"

Handover(a, b, g, n) == [kind |-> "handover", from |-> a, to |-> b, group |-> g, epoch |-> n,
                         members |-> {<<e, copy[a][e].version>> : e \in Members(a, g)}]
Ack(m)               == [kind |-> "ack", from |-> m.to, to |-> m.from, group |-> m.group, epoch |-> m.epoch]
Move(z, e, g, v)     == [kind |-> "move", from |-> z, entity |-> e, group |-> g, version |-> v]

-----------------------------------------------------------------------------
\* Crossing a border

\* No write is on its way about a member of g, or about an entity joining g.
Settled(z, g) == \A e \in Entities : pending[z][e] = 0 \/ (copy[z][e].group # g /\ pending[z][e] # g)

CrossBorder(a, b, g) ==
    LET leaving == IF linked THEN {h \in Groups : role[a][h] = "simulates" /\ Members(a, h) # {}} ELSE {g} IN
    /\ a # b /\ handovers < MaxHandovers
    /\ role[a][g] = "simulates" /\ Members(a, g) # {}
    /\ WaitForWrites => Settled(a, g)
    /\ WaitForMembers => waiting[a][g] = {}
    /\ role' = [role EXCEPT ![a] = [h \in Groups |-> IF h \in leaving THEN "frozen" ELSE @[h]]]
    /\ epoch' = [epoch EXCEPT ![a] = [h \in Groups |-> IF h \in leaving THEN @[h] + 1 ELSE @[h]]]
    /\ target' = [target EXCEPT ![a] = [h \in Groups |-> IF h \in leaving THEN b ELSE @[h]]]
    /\ net' = net \cup {Handover(a, b, h, epoch[a][h] + 1) : h \in leaving}
    /\ handovers' = handovers + 1
    /\ UNCHANGED <<copy, pending, waiting, group, entity, linked, moves, faults>>

\* One write in the store, the record of the group, then the receiver simulates every member.
ReceiveHandover(m) ==
    /\ m \in net /\ m.kind = "handover"
    /\ net' = net \cup {Ack(m)}
    /\ IF m.epoch > group[m.group].epoch
       THEN /\ group' = [group EXCEPT ![m.group] = [zone |-> m.to, epoch |-> m.epoch]]
            /\ role' = [role EXCEPT ![m.to][m.group] = "simulates"]
            /\ epoch' = [epoch EXCEPT ![m.to][m.group] = m.epoch]
            /\ waiting' = [waiting EXCEPT ![m.to][m.group] = {}]
            /\ copy' = [copy EXCEPT ![m.to] = [e \in Entities |->
                  IF \E p \in m.members : p[1] = e
                  THEN [group |-> m.group, version |-> (CHOOSE p \in m.members : p[1] = e)[2]]
                  ELSE IF DropOldCopies /\ @[e].group = m.group THEN NoCopy ELSE @[e]]]
       ELSE UNCHANGED <<group, role, epoch, copy, waiting>>
    /\ UNCHANGED <<target, pending, entity, linked, handovers, moves, faults>>

ReceiveAck(m) ==
    /\ m \in net /\ m.kind = "ack"
    /\ role[m.to][m.group] = "frozen" /\ m.epoch = epoch[m.to][m.group]
    /\ role' = [role EXCEPT ![m.to][m.group] = "none"]
    /\ copy' = [copy EXCEPT ![m.to] = [e \in Entities |-> IF @[e].group = m.group THEN NoCopy ELSE @[e]]]
    /\ UNCHANGED <<epoch, target, pending, waiting, group, entity, linked, net, handovers, moves, faults>>

-----------------------------------------------------------------------------
\* Joining and leaving a group

AskMove(z, e, g) ==
    /\ moves < MaxMoves
    /\ Simulates(z, e) /\ pending[z][e] = 0
    /\ pending' = [pending EXCEPT ![z][e] = g]
    /\ net' = net \cup {Move(z, e, g, copy[z][e].version)}
    /\ moves' = moves + 1

Join(z, e, g) ==
    /\ OneRecord
    /\ copy[z][e].group # g
    /\ IF SameServer THEN role[z][g] = "simulates" /\ Members(z, g) # {} ELSE Recorded(g) # {}
    /\ AskMove(z, e, g)
    /\ UNCHANGED <<role, epoch, target, copy, waiting, group, entity, linked, handovers, faults>>

\* The entity goes to a new group, whose record is written first.
Leave(z, e, g) ==
    /\ group[g].epoch = 0
    /\ Members(z, copy[z][e].group) # {e}
    /\ AskMove(z, e, g)
    /\ group' = [group EXCEPT ![g] = [zone |-> z, epoch |-> 1]]
    /\ role' = [role EXCEPT ![z][g] = "simulates"]
    /\ epoch' = [epoch EXCEPT ![z][g] = 1]
    /\ UNCHANGED <<target, copy, waiting, entity, linked, handovers, faults>>

\* The write reaches the store, maybe long after its sender died.
StoreMove(m) ==
    /\ m \in net /\ m.kind = "move"
    /\ ~entity[m.entity].gone
    /\ IF CheckVersion THEN m.version = entity[m.entity].version ELSE m.group # entity[m.entity].group
    /\ entity' = [entity EXCEPT ![m.entity] = [group |-> m.group, version |-> @.version + 1, gone |-> FALSE]]
    /\ UNCHANGED <<role, epoch, target, copy, pending, waiting, group, linked, net, handovers, moves, faults>>

\* Without OneRecord, the servers know that two entities go together, but each has a record with its zone.
Link(z) ==
    /\ ~OneRecord /\ ~linked
    /\ \A e \in Entities : Simulates(z, e)
    /\ linked' = TRUE
    /\ UNCHANGED <<role, epoch, target, copy, pending, waiting, group, entity, net, handovers, moves, faults>>

Remove(z, e) ==
    /\ Simulates(z, e) /\ pending[z][e] = 0
    /\ copy[z][e].version = entity[e].version
    /\ entity' = [entity EXCEPT ![e].version = @ + 1, ![e].gone = TRUE]
    /\ copy' = [copy EXCEPT ![z][e] = NoCopy]
    /\ UNCHANGED <<role, epoch, target, pending, waiting, group, linked, net, handovers, moves, faults>>

-----------------------------------------------------------------------------
\* Failures

\* The server dies, and a new and empty one takes its zone. Nobody can tell the
\* time between the two from a new server that is slow to start.
Crash(z) ==
    /\ faults < MaxFaults
    /\ faults' = faults + 1
    /\ role' = [role EXCEPT ![z] = [g \in Groups |-> "none"]]
    /\ epoch' = [epoch EXCEPT ![z] = [g \in Groups |-> 0]]
    /\ target' = [target EXCEPT ![z] = [g \in Groups |-> z]]
    /\ copy' = [copy EXCEPT ![z] = [e \in Entities |-> NoCopy]]
    /\ pending' = [pending EXCEPT ![z] = [e \in Entities |-> 0]]
    /\ waiting' = [waiting EXCEPT ![z] = [g \in Groups |-> {}]]
    /\ UNCHANGED <<group, entity, linked, net, handovers, moves>>

Loaded(e) == IF NewVersion THEN entity[e].version + 1 ELSE entity[e].version

LoadGroup(z, g) ==
    LET now == IF KeepLooking THEN {} ELSE Recorded(g) IN
    /\ group[g].zone = z /\ group[g].epoch > epoch[z][g] /\ Recorded(g) # {}
    /\ group' = [group EXCEPT ![g].epoch = @ + 1]
    /\ epoch' = [epoch EXCEPT ![z][g] = group[g].epoch + 1]
    /\ role' = [role EXCEPT ![z][g] = "simulates"]
    /\ copy' = [copy EXCEPT ![z] = [e \in Entities |->
          IF e \in now THEN [group |-> g, version |-> Loaded(e)]
          ELSE IF DropOldCopies /\ @[e].group = g THEN NoCopy ELSE @[e]]]
    /\ waiting' = [waiting EXCEPT ![z][g] = Recorded(g) \ now]
    /\ entity' = [e \in Entities |-> IF e \in now THEN [entity[e] EXCEPT !.version = Loaded(e)] ELSE entity[e]]
    /\ UNCHANGED <<target, pending, linked, net, handovers, moves, faults>>

\* A server sees a newer record in one of its groups. This is also how it learns that its own write arrived.
LoadEntity(z, e) ==
    /\ KeepLooking \/ pending[z][e] # 0
    /\ ~entity[e].gone /\ entity[e].version > copy[z][e].version
    /\ role[z][entity[e].group] = "simulates"
    /\ entity' = [entity EXCEPT ![e].version = Loaded(e)]
    /\ copy' = [copy EXCEPT ![z][e] = [group |-> entity[e].group, version |-> Loaded(e)]]
    /\ pending' = [pending EXCEPT ![z][e] = 0]
    /\ waiting' = [waiting EXCEPT ![z] = [g \in Groups |-> @[g] \ {e}]]
    /\ UNCHANGED <<role, epoch, target, group, linked, net, handovers, moves, faults>>

\* A late write took a member to another group, so there is nothing left to wait for.
StopWaiting(z, g) ==
    /\ waiting[z][g] \ Recorded(g) # {}
    /\ waiting' = [waiting EXCEPT ![z][g] = @ \cap Recorded(g)]
    /\ UNCHANGED <<role, epoch, target, copy, pending, group, entity, linked, net, handovers, moves, faults>>

-----------------------------------------------------------------------------
Next ==
    \/ \E a, b \in Zones, g \in Groups : CrossBorder(a, b, g)
    \/ \E m \in net : ReceiveHandover(m) \/ ReceiveAck(m) \/ StoreMove(m)
    \/ \E z \in Zones, e \in Entities, g \in Groups : Join(z, e, g) \/ Leave(z, e, g)
    \/ \E z \in Zones, e \in Entities : Remove(z, e) \/ LoadEntity(z, e)
    \/ \E z \in Zones, g \in Groups : LoadGroup(z, g) \/ StopWaiting(z, g)
    \/ \E z \in Zones : Crash(z) \/ Link(z)

\* What a live server waits for gets through in the end, because it asks again.
HandoverArrives(z, g) ==
    /\ role[z][g] = "frozen"
    /\ \E m \in net : /\ m.kind = "handover" /\ m.from = z /\ m.group = g /\ m.epoch = epoch[z][g]
                      /\ ReceiveHandover(m)
AckArrives(z, g) == \E m \in net : m.kind = "ack" /\ m.to = z /\ m.group = g /\ ReceiveAck(m)
MoveArrives(z, e) ==
    /\ pending[z][e] # 0
    /\ \E m \in net : m.kind = "move" /\ m.entity = e /\ m.version = copy[z][e].version /\ StoreMove(m)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A z \in Zones, g \in Groups : /\ WF_vars(HandoverArrives(z, g)) /\ WF_vars(AckArrives(z, g))
                                      /\ WF_vars(LoadGroup(z, g)) /\ WF_vars(StopWaiting(z, g))
    /\ \A z \in Zones, e \in Entities : WF_vars(MoveArrives(z, e)) /\ WF_vars(LoadEntity(z, e))

-----------------------------------------------------------------------------
\* Together: two servers never simulate members of one group, crashes included.
Together ==
    \A a, b \in Zones, e, f \in Entities :
        /\ linked \/ entity[e].group = entity[f].group
        /\ Simulates(a, e) /\ Simulates(b, f)
        => a = b

NeverDuplicated == \A a, b \in Zones, e \in Entities : Simulates(a, e) /\ Simulates(b, e) => a = b

\* Until something fails, a server always holds the entity, simulated or frozen.
NeverLost == faults = 0 =>
    \A e \in Entities : entity[e].gone \/ \E z \in Zones : Has(z, e) /\ role[z][copy[z][e].group] # "none"

\* A write that the store would accept always comes from the zone that owns the entity.
FormerOwnerRefused ==
    \A m \in net :
        /\ m.kind = "move" /\ m.version = entity[m.entity].version /\ ~entity[m.entity].gone
        => m.from = group[entity[m.entity].group].zone

GoneForGood == \A z \in Zones, e \in Entities : entity[e].gone => ~Simulates(z, e)

\* The entity is always simulated again in the end, even after a crash.
NeverStuck == \A e \in Entities : []<>(entity[e].gone \/ \E z \in Zones : Simulates(z, e))

\* Nothing keeps a group from leaving for good.
FreeToLeave ==
    /\ \A z \in Zones, e \in Entities : []<>(pending[z][e] = 0)
    /\ \A z \in Zones, g \in Groups : []<>(waiting[z][g] = {})
=============================================================================
