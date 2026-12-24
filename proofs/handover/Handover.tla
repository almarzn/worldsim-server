------------------------------ MODULE Handover ------------------------------
(* One entity moves between zone servers over a network that loses,         *)
(* duplicates and reorders messages.                                       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Crossing a border".                      *)
(* The switches below are all TRUE in the design. Each broken variant in   *)
(* this folder turns one of them off, to show that the checks can fail.    *)
EXTENDS Naturals

CONSTANTS
    Zones,          \* the zone servers
    MaxEpoch,       \* how many handovers to explore
    FreezeOnSend,   \* the sender stops simulating when it sends
    CheckEpoch,     \* the receiver ignores a handover it has already seen
    KeepUntilAck,   \* the sender keeps its copy until the acknowledgment
    KeepSending,    \* the sender sends again until the acknowledgment
    ZonesSurvive    \* no zone server ever dies

VARIABLES
    role,           \* role[z]: "simulates", "frozen" or "none"
    epoch,          \* epoch[z]: the highest epoch zone z has seen
    target,         \* target[z]: where a frozen copy is going
    net             \* messages in flight

vars == <<role, epoch, target, net>>

Handovers == [kind : {"handover"}, from : Zones, to : Zones, epoch : 1..MaxEpoch]
Acks      == [kind : {"ack"}, from : Zones, to : Zones, epoch : 1..MaxEpoch]

TypeOK ==
    /\ role \in [Zones -> {"simulates", "frozen", "none"}]
    /\ epoch \in [Zones -> 0..MaxEpoch]
    /\ target \in [Zones -> Zones]
    /\ net \subseteq (Handovers \cup Acks)

Init ==
    \E home \in Zones :
        /\ role = [z \in Zones |-> IF z = home THEN "simulates" ELSE "none"]
        /\ epoch = [z \in Zones |-> IF z = home THEN 1 ELSE 0]
        /\ target = [z \in Zones |-> z]
        /\ net = {}

Handover(a, b, e) == [kind |-> "handover", from |-> a, to |-> b, epoch |-> e]
Ack(b, a, e)      == [kind |-> "ack", from |-> b, to |-> a, epoch |-> e]

CrossBorder(a, b) ==
    /\ a # b
    /\ role[a] = "simulates"
    /\ epoch[a] < MaxEpoch
    /\ role' = [role EXCEPT ![a] = IF ~KeepUntilAck THEN "none"
                                   ELSE IF FreezeOnSend THEN "frozen" ELSE "simulates"]
    /\ epoch' = [epoch EXCEPT ![a] = @ + 1]
    /\ target' = [target EXCEPT ![a] = b]
    /\ net' = net \cup {Handover(a, b, epoch[a] + 1)}

Resend(a) ==
    /\ KeepSending
    /\ role[a] = "frozen"
    /\ net' = net \cup {Handover(a, target[a], epoch[a])}
    /\ UNCHANGED <<role, epoch, target>>

\* The message stays in the network, so it can arrive again later.
ReceiveHandover(m) ==
    /\ m \in net /\ m.kind = "handover"
    /\ net' = net \cup {Ack(m.to, m.from, m.epoch)}
    /\ IF m.epoch > epoch[m.to] \/ ~CheckEpoch
       THEN /\ role' = [role EXCEPT ![m.to] = "simulates"]
            /\ epoch' = [epoch EXCEPT ![m.to] = m.epoch]
       ELSE UNCHANGED <<role, epoch>>
    /\ UNCHANGED target

ReceiveAck(m) ==
    /\ m \in net /\ m.kind = "ack"
    /\ role[m.to] = "frozen" /\ m.epoch = epoch[m.to]
    /\ role' = [role EXCEPT ![m.to] = "none"]
    /\ UNCHANGED <<epoch, target, net>>

LoseMessage(m) ==
    /\ m \in net
    /\ net' = net \ {m}
    /\ UNCHANGED <<role, epoch, target>>

\* A dead server comes back empty.
ZoneDies(z) ==
    /\ ~ZonesSurvive
    /\ role[z] # "none"
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ UNCHANGED <<target, net>>

Next ==
    \/ \E a, b \in Zones : CrossBorder(a, b)
    \/ \E a \in Zones : Resend(a)
    \/ \E m \in net : ReceiveHandover(m) \/ ReceiveAck(m) \/ LoseMessage(m)
    \/ \E z \in Zones : ZoneDies(z)

\* The handover that frozen zone a is waiting on gets through.
GetsThrough(a) ==
    /\ role[a] = "frozen"
    /\ ReceiveHandover(Handover(a, target[a], epoch[a]))

\* Fairness: a sender keeps resending, and a message sent again and again
\* arrives in the end.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A a \in Zones : WF_vars(Resend(a)) /\ SF_vars(GetsThrough(a))

-----------------------------------------------------------------------------
\* Never duplicated: at most one server simulates the entity.
NeverDuplicated ==
    \A a, b \in Zones : role[a] = "simulates" /\ role[b] = "simulates" => a = b

\* Never lost: some server always holds the entity, simulated or frozen.
NeverLost == \E z \in Zones : role[z] # "none"

\* Never stuck: a frozen entity is always simulated again in the end.
NeverStuck == []<>(\E z \in Zones : role[z] = "simulates")
=============================================================================
