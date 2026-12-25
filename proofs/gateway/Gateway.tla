------------------------------ MODULE Gateway -------------------------------
(* A player's connection follows its entity: input goes client -> gateway  *)
(* -> zone server, states come back. The entity crosses borders, zone      *)
(* servers crash, gateways die or are only cut off.                        *)
(*                                                                         *)
(* Design: docs/architecture.md, "Gateways". The switches below are all    *)
(* TRUE in the design. Each broken variant turns one off.                  *)
(*                                                                         *)
(* What must hold:                                                         *)
(*  - InputInOrder: the zone never applies a packet twice, nor an older    *)
(*    one after a newer one, even after a crash.                           *)
(*  - OneConnection: once a connection has moved the entity, an earlier    *)
(*    connection never moves it again.                                     *)
(*  - ShotOnce: a shot is never fired twice, even after a crash.           *)
(*  - ShotsHappen: a shot reported as done was fired, unless a crash took  *)
(*    the world it was aimed at.                                           *)
(*  - NeverGoesBack: the player never sees a state older than the one on   *)
(*    screen. After a crash the world itself goes back, in a newer state.  *)
(*  - BackInControl: once failures stop, the player sees the entity as it  *)
(*    is, the zone has applied the newest packet, and every shot has an    *)
(*    answer.                                                              *)
(*                                                                         *)
(* Two kinds of input. A wish, such as "walk north", is replaced by the    *)
(* next one, so a lost wish does no harm. A shot happens once, so it is    *)
(* sent again until a state answers it. A packet holds the newest wish and *)
(* every shot without an answer.                                           *)
(*                                                                         *)
(* Checked in ../handover and ../group, so taken for granted here: one     *)
(* server simulates the entity, a handover arrives in the end, the         *)
(* receiver writes the store first, a new server replaces a dead one.      *)
(* Also taken for granted: the store gives each connection a higher number *)
(* than the one before. A new server reads the latest number, and starts   *)
(* at a later tick than the last one of the server it replaces.            *)
(*                                                                         *)
(* The network never drops a message here. It delivers it late, several    *)
(* times, out of order or never, which covers a loss.                      *)
(*                                                                         *)
(* The model names no zone. All that counts is whether the gateway talks   *)
(* to the right server, so the result holds for any number of zones, and   *)
(* no packet or state can carry a zone number.                             *)
EXTENDS Naturals

CONSTANTS
    MaxPackets,     \* packets the client sends freely, on top of those it needs to get control back
    MaxShots, MaxHandovers, MaxCrashes,
    MaxConnections, \* 1 + how many times the client changes gateway
    CheckNumber,    \* the zone ignores a packet that is not newer than the last one
    CheckConnection,\* the zone ignores a packet from an earlier connection
    ReadConnection, \* a new server reads the number of the current connection in the store
    CheckSeen,      \* after a crash, the zone ignores a packet sent before the player saw the new world
    CheckShot,      \* the zone ignores a shot that it has already fired
    CheckShotSeen,  \* after a crash, the zone ignores a shot aimed at the world before
    SameShotNumber, \* a shot keeps its number when the player changes connection
    RepeatShots,    \* a packet holds every shot without an answer, not only the new one
    CarryInput,     \* a handover carries the connection, the last packet and the last shot
    CarryLoad,      \* a handover carries the tick of the last load
    IgnoreFrozen,   \* a frozen entity takes no input
    HideFrozen,     \* a zone only sends gateways the entities that it simulates
    StartLater,     \* the receiver starts at a later tick than the one the entity was frozen at
    KeepNewest,     \* the client only shows a state with a later tick
    LookAgain,      \* a gateway that hears nothing looks in the store again
    LeaveSilent     \* a client that hears nothing opens a connection through another gateway

VARIABLES
    \* The entity, moved by an environment that stands for ../handover
    phase,          \* "runs", "frozen" or "dead"
    input,          \* travels with the entity: connection, last packet, last shot, tick of the last load
    tick,           \* the tick of its last state
    \* The gateway of the current connection. It starts with nothing from the one before
    up,             \* it runs
    found,          \* it talks to the server that simulates the entity
    \* The client
    conn,           \* its connection. The store holds the same number
    seq,            \* its last packet on this connection
    shown,          \* the state on screen
    answered,       \* the last shot with an answer
    fired,          \* fired[n]: the tick on screen when the player fired shot n
    \* The network
    sent,           \* packets from the client
    states,         \* states from the zone servers
    \* Only for the checks
    age,            \* how many states the entity went through, in the true order
    last,           \* the last packet applied, by any server
    wrong,          \* what a packet applied or a state shown broke
    count,          \* count[n]: how many times the zone fired shot n
    loaded,         \* the tick of the last load
    stray,          \* an earlier connection has sent one more packet
    packets, handovers, crashes

entity  == <<phase, input, tick>>
gateway == <<up, found>>
client  == <<conn, seq, shown, answered, fired, packets>>
network == <<sent, states>>
checks  == <<age, last, wrong, count, loaded>>
vars    == <<entity, gateway, client, network, checks, stray, handovers, crashes>>

Shots       == 1..MaxShots
Connections == 1..MaxConnections
NotFired    == 1000
StraySeq    == 100

Max(S) == CHOOSE x \in S : \A y \in S : y <= x

NoInput == [conn |-> 0, seq |-> 0, shot |-> 0, load |-> 0]

TypeOK ==
    /\ phase \in {"runs", "frozen", "dead"}
    /\ input \in [conn : 0..MaxConnections, seq : Nat, shot : 0..MaxShots, load : Nat]
    /\ tick \in Nat
    /\ up \in BOOLEAN /\ found \in BOOLEAN
    /\ conn \in Connections /\ seq \in Nat
    /\ shown \in [tick : Nat, age : Nat]
    /\ answered \in 0..MaxShots
    /\ fired \in [Shots -> Nat]
    /\ \A p \in sent : p \in [conn : Connections, seq : Nat, seen : Nat, shots : SUBSET [n : Shots, seen : Nat]]
    /\ \A s \in states : s \in [tick : Nat, age : Nat, shot : 0..MaxShots]
    /\ stray \in BOOLEAN

State(t, a, shot) == [tick |-> t, age |-> a, shot |-> shot]

Init ==
    /\ phase = "runs"
    /\ input = NoInput /\ tick = 1
    /\ up = TRUE /\ found = TRUE
    /\ conn = 1 /\ seq = 0
    /\ shown = [tick |-> 0, age |-> 0] /\ answered = 0
    /\ fired = [n \in Shots |-> NotFired]
    /\ sent = {} /\ states = {State(1, 1, 0)}
    /\ age = 1 /\ last = [conn |-> 0, seq |-> 0] /\ wrong = "nothing"
    /\ count = [n \in Shots |-> 0] /\ loaded = 0
    /\ stray = FALSE /\ packets = 0 /\ handovers = 0 /\ crashes = 0

-----------------------------------------------------------------------------
\* The client

Fired == {n \in Shots : fired[n] # NotFired}

\* A packet carries the tick on screen when it leaves. So does each shot.
Send(new) ==
    LET f == [n \in Shots |-> IF n \in new THEN shown.tick ELSE fired[n]]
        waiting == {n \in Fired \cup new : n > answered}
        held == IF RepeatShots THEN waiting ELSE new
    IN  /\ seq' = seq + 1
        /\ fired' = f
        /\ sent' = sent \cup {[conn |-> conn, seq |-> seq + 1, seen |-> shown.tick,
                               shots |-> {[n |-> n, seen |-> f[n]] : n \in held}]}

SendFreely ==
    /\ packets < MaxPackets
    /\ packets' = packets + 1
    /\ \/ Send({})
       \/ \E n \in Shots \ Fired : (\A m \in Shots : m < n => m \in Fired) /\ Send({n})
    /\ UNCHANGED <<entity, gateway, conn, shown, answered, states, checks, stray, handovers, crashes>>

Newest == CHOOSE p \in sent : p.conn = conn /\ p.seq = seq

\* The client sends all the time, so it always has a newer packet. The model
\* adds one only when the zone can no longer take those already sent.
SendAgain ==
    /\ \/ seq = 0
       \/ /\ seq > 0 /\ phase = "runs" /\ shown.tick >= input.load
          /\ Newest.seen < input.load
    /\ Send({})
    /\ UNCHANGED <<entity, gateway, conn, shown, answered, packets, states, checks, stray, handovers, crashes>>

\* A state can come late through any connection, so the client compares ticks.
See(s) ==
    /\ s \in states
    /\ IF KeepNewest THEN s.tick > shown.tick ELSE s.age # shown.age
    /\ shown' = [tick |-> s.tick, age |-> s.age]
    /\ answered' = Max({answered, s.shot})
    /\ wrong' = IF s.age < shown.age THEN "screen" ELSE wrong
    \* The client will ignore these if they arrive again, so the model forgets them.
    /\ states' = IF KeepNewest THEN {o \in states : o.tick > s.tick} ELSE states
    /\ UNCHANGED <<entity, gateway, conn, seq, fired, packets, sent, age, last, count, loaded,
                   stray, handovers, crashes>>

\* The client hears nothing and opens a connection through another gateway. The
\* one it leaves may be dead, or alive and still holding packets.
Reconnect ==
    /\ conn < MaxConnections
    /\ conn' = conn + 1 /\ seq' = 0
    /\ up' = TRUE /\ found' = (phase = "runs")
    /\ UNCHANGED <<entity, shown, answered, fired, packets, network, checks, stray, handovers, crashes>>

\* A second device of the same player still uses an earlier connection. It sees
\* the newest state, and sends one more packet.
SendStray(c) ==
    /\ ~stray /\ c < conn
    /\ stray' = TRUE
    /\ sent' = sent \cup {[conn |-> c, seq |-> StraySeq, seen |-> tick, shots |-> {}]}
    /\ UNCHANGED <<entity, gateway, client, states, checks, handovers, crashes>>

-----------------------------------------------------------------------------
\* The gateways

\* Near a border the gateway listens to both sides. It sends input to the zone
\* that sent the newest state of the entity. Nothing promises that it listens
\* to the right one, so Follow has no fairness.
Follow ==
    /\ up /\ phase = "runs" /\ ~found
    /\ found' = TRUE
    /\ UNCHANGED <<up, entity, client, network, checks, stray, handovers, crashes>>

\* When it hears nothing, it reads in the store which server has the entity. The
\* effect is the same, but this one always happens in the end.
Look == LookAgain /\ Follow

GatewayDies ==
    /\ up /\ conn < MaxConnections
    /\ up' = FALSE /\ found' = FALSE
    /\ UNCHANGED <<entity, client, network, checks, stray, handovers, crashes>>

-----------------------------------------------------------------------------
\* The zone servers

IsNewer(p) ==
    \/ p.conn > input.conn
    \/ p.conn = input.conn /\ (p.seq > input.seq \/ ~CheckNumber)
    \/ p.conn < input.conn /\ ~CheckConnection

Accepts(p) == IsNewer(p) /\ (p.seen >= input.load \/ ~CheckSeen)

LastShot(p) == IF p.conn > input.conn /\ ~SameShotNumber THEN 0 ELSE input.shot

\* A shot from before the crash is answered like the others, but not fired.
Fires(p) == {s.n : s \in {s \in p.shots : /\ s.n > LastShot(p) \/ ~CheckShot
                                          /\ s.seen >= input.load \/ ~CheckShotSeen}}

ShotAfter(p) == Max({LastShot(p)} \cup {s.n : s \in p.shots})

\* Packets that no server will ever take again. With all the checks on, the
\* model forgets them. A run that keeps them gives the same result.
AllChecks == /\ CheckNumber /\ CheckConnection /\ CheckSeen
             /\ ReadConnection /\ CarryInput /\ CarryLoad
StillUseful(in) ==
    IF AllChecks
    THEN {p \in sent : \/ p.conn = conn /\ p.seq = seq
                       \/ /\ p.conn > in.conn \/ (p.conn = in.conn /\ p.seq > in.seq)
                          /\ p.seen >= in.load}
    ELSE sent

\* A packet can reach the server that has the entity through any gateway, late,
\* because an old gateway that is only cut off can look in the store too.
Apply(p) ==
    /\ p \in sent /\ phase = "runs" /\ Accepts(p)
    /\ input' = [input EXCEPT !.conn = p.conn, !.seq = p.seq, !.shot = ShotAfter(p)]
    /\ tick' = tick + 1 /\ age' = age + 1
    /\ states' = states \cup {State(tick + 1, age + 1, ShotAfter(p))}
    /\ count' = [n \in Shots |-> IF n \in Fires(p) THEN count[n] + 1 ELSE count[n]]
    /\ last' = [conn |-> p.conn, seq |-> p.seq]
    /\ wrong' = IF p.conn < last.conn THEN "connection"
                ELSE IF p.conn = last.conn /\ p.seq <= last.seq THEN "order"
                ELSE wrong
    /\ sent' = StillUseful(input')
    /\ UNCHANGED <<phase, gateway, client, loaded, stray, handovers, crashes>>

\* What the frozen copy does is lost: the handover has already left.
ApplyFrozen(p) ==
    /\ ~IgnoreFrozen
    /\ p \in sent /\ phase = "frozen" /\ Accepts(p)
    /\ states' = states \cup {State(tick + 1, age, ShotAfter(p))}
    /\ UNCHANGED <<entity, gateway, client, sent, checks, stray, handovers, crashes>>

\* The sender waits for the acknowledgment while its clock runs.
SendFrozen ==
    /\ ~HideFrozen /\ phase = "frozen"
    /\ states' = states \cup {State(tick + 2, age, input.shot)}
    /\ UNCHANGED <<entity, gateway, client, sent, checks, stray, handovers, crashes>>

-----------------------------------------------------------------------------
\* The environment: the entity moves, and servers crash

Freeze ==
    /\ phase = "runs" /\ handovers < MaxHandovers
    /\ phase' = "frozen" /\ found' = FALSE
    /\ handovers' = handovers + 1
    /\ UNCHANGED <<input, tick, up, client, network, checks, stray, crashes>>

\* Without StartLater, the clock of the receiver is two ticks late.
Arrive ==
    LET kept == IF CarryInput THEN input ELSE [NoInput EXCEPT !.load = input.load]
        t == IF StartLater THEN tick + 1 ELSE IF tick > 1 THEN tick - 1 ELSE 1
    IN
    /\ phase = "frozen"
    /\ phase' = "runs"
    /\ input' = IF CarryLoad THEN kept ELSE [kept EXCEPT !.load = 0]
    /\ tick' = t /\ age' = age + 1
    /\ states' = states \cup {State(t, age + 1, input'.shot)}
    /\ UNCHANGED <<gateway, client, sent, last, wrong, count, loaded, stray, handovers, crashes>>

Crash ==
    /\ phase # "dead" /\ crashes < MaxCrashes
    /\ phase' = "dead" /\ found' = FALSE
    /\ input' = NoInput
    /\ crashes' = crashes + 1
    /\ UNCHANGED <<tick, up, client, network, checks, stray, handovers>>

\* Nothing about input comes from the snapshot. Without ReadConnection, the
\* snapshot is older than every connection.
Load ==
    /\ phase = "dead"
    /\ phase' = "runs"
    /\ input' = [NoInput EXCEPT !.conn = IF ReadConnection THEN conn ELSE 0, !.load = tick + 1]
    /\ loaded' = tick + 1
    /\ tick' = tick + 1 /\ age' = age + 1
    /\ states' = states \cup {State(tick + 1, age + 1, 0)}
    /\ sent' = StillUseful(input')
    /\ UNCHANGED <<gateway, client, last, wrong, count, stray, handovers, crashes>>

-----------------------------------------------------------------------------
Next ==
    \/ SendFreely \/ SendAgain \/ Reconnect \/ GatewayDies
    \/ Follow \/ Look
    \/ \E s \in states : See(s)
    \/ \E c \in Connections : SendStray(c)
    \/ \E p \in sent : Apply(p) \/ ApplyFrozen(p)
    \/ SendFrozen \/ Arrive \/ Crash
    \/ Freeze \/ Load

\* Messages only get through for sure when the gateway is up and talks to the
\* server that has the entity.
Connected == up /\ found /\ phase = "runs"

SeeNewest == Connected /\ \E s \in states : s.age = age /\ See(s)

ApplyNewest == Connected /\ seq > 0 /\ Apply(Newest)

\* Fairness: messages sent all the time get through in the end. The newest
\* packet stands for all those that would follow it.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(SendAgain) /\ WF_vars(SeeNewest) /\ WF_vars(ApplyNewest)
    /\ WF_vars(Look) /\ WF_vars(LeaveSilent /\ ~up /\ Reconnect)
    /\ WF_vars(Arrive) /\ WF_vars(Load)

-----------------------------------------------------------------------------
InputInOrder  == wrong # "order"
OneConnection == wrong # "connection"
NeverGoesBack == wrong # "screen"

ShotOnce == \A n \in Shots : count[n] <= 1

ShotsHappen == \A n \in Fired : n <= answered /\ count[n] = 0 => fired[n] < loaded

BackInControl ==
    []<>(/\ phase = "runs"
         /\ shown.age = age
         /\ last = [conn |-> conn, seq |-> seq]
         /\ \A n \in Fired : n <= answered)
=============================================================================
