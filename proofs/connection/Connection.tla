----------------------------- MODULE Connection -----------------------------
(* Which connection controls an entity, while each gateway numbers its own  *)
(* connections from its own clock. ../gateway takes for granted that a      *)
(* later connection has a higher number. Here a clock can be wrong by any   *)
(* amount, so a later connection can start with a lower one.                *)
(*                                                                          *)
(* Design: when a gateway hears from the zone that a higher number has the  *)
(* entity, it asks whether the zone ever had this connection.               *)
(*  - Yes: a later connection took over. The player is told so.             *)
(*  - No: the other one was there first. This one takes a higher number,    *)
(*    once an input shows that the player has seen the other in control.    *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OnlyForAnother: a client is only put out by another client, never by  *)
(*    a connection of its own.                                              *)
(*  - NeverBack: a connection that a gateway knows to have had the entity   *)
(*    never takes it back from another client.                              *)
(*  - InControl: a client alone ends up in control.                         *)
(*                                                                          *)
(* The network never drops a message here. It delivers it late, several     *)
(* times, out of order or never, which covers a loss.                       *)
(*                                                                          *)
(* A client leaves a gateway after a second of silence. With LatePackets,   *)
(* what it had sent there can still arrive after that. The design holds for *)
(* that with right clocks. With wrong ones it is a known gap: the zone      *)
(* never had the first connection, the client is in control through the     *)
(* second, and then a packet of the first arrives with its higher number.   *)
(* It closes when the snapshot store gives the numbers.                     *)
(*                                                                          *)
(* Each connection is on a gateway of its own, so none learns from another  *)
(* what the zone did not say. Taken for granted: two gateways never give    *)
(* the same number. The code adds a random part to a raised one, which      *)
(* makes that unlikely.                                                     *)
EXTENDS Naturals

CONSTANTS
    Clients,
    MaxConnections, \* over all clients
    MaxClock,       \* a clock gives any number up to this
    MaxCrashes,
    MaxTicks,       \* with two clients, how long the run goes on. The zone ticks when its answer changes
    RightClocks,    \* a later connection starts with a higher number
    LatePackets,    \* packets of a connection that the client has left can still arrive
    Raise,          \* a connection that the zone never had takes a higher number than the one it hears of
    CheckHad,       \* a connection that the zone had does not
    CheckSeen       \* it only does so for an input sent after the player saw the other in control

VARIABLES
    \* The clients
    current,        \* the connection of each client, 0 before the first
    shown,          \* the newest tick that each client has seen
    out,            \* clients told that another connection replaced theirs
    \* The gateway of each connection
    opened,         \* how many connections there have been
    owner, number,
    had,            \* the zone has said that this connection has the entity
    heard,          \* the newest state from the zone: its tick, the number in control, the first tick with that number
    replaced,
    \* The zone server
    tick, load,
    control,        \* the number in control, and whose it is
    \* The network
    inputs, forwards, states, news,
    \* Only for the checks
    used,           \* every number given so far
    held,           \* connections that had the entity
    lost,           \* those that a gateway knew to have it when another client took over
    back,           \* one of these has had it again
    crashes

clients  == <<current, shown, out>>
gateways == <<opened, owner, number, had, heard, replaced>>
zone     == <<tick, load, control>>
network  == <<inputs, forwards, states, news>>
checks   == <<used, held, lost, back, crashes>>
vars     == <<clients, gateways, zone, network, checks>>

Connections == 1..MaxConnections
Open        == 1..opened
Nobody      == [number |-> 0, of |-> 0]

Init ==
    /\ current = [c \in Clients |-> 0]
    /\ shown = [c \in Clients |-> 0]
    /\ out = {}
    /\ opened = 0
    /\ owner = [s \in Connections |-> CHOOSE c \in Clients : TRUE]
    /\ number = [s \in Connections |-> 0]
    /\ had = {}
    /\ heard = [s \in Connections |-> [tick |-> 0, number |-> 0, since |-> 0]]
    /\ replaced = {}
    /\ tick = 1 /\ load = 1 /\ control = Nobody
    /\ inputs = {} /\ forwards = {} /\ states = {[tick |-> 1, number |-> 0]} /\ news = {}
    /\ used = {} /\ held = {} /\ lost = {} /\ back = FALSE /\ crashes = 0

-----------------------------------------------------------------------------
\* The clients

\* The first connection, or another gateway after a silence. The one it leaves
\* may be dead, or alive and still holding packets.
Connect(c) ==
    /\ opened < MaxConnections /\ c \notin out
    /\ \E n \in (1..MaxClock) \ used :
        /\ RightClocks => \A m \in used : n > m
        /\ opened' = opened + 1
        /\ owner' = [owner EXCEPT ![opened + 1] = c]
        /\ number' = [number EXCEPT ![opened + 1] = n]
        /\ current' = [current EXCEPT ![c] = opened + 1]
        /\ used' = used \cup {n}
    /\ LET kept(packets) == {p \in packets : LatePackets \/ p.from # current[c]} IN
        /\ inputs' = kept(inputs)
        /\ forwards' = kept(forwards)
    /\ UNCHANGED <<shown, out, had, heard, replaced, zone, states, news, held, lost, back, crashes>>

Send(c) ==
    /\ current[c] # 0 /\ c \notin out
    /\ inputs' = inputs \cup {[from |-> current[c], seen |-> shown[c]]}
    /\ UNCHANGED <<clients, gateways, zone, forwards, states, news, checks>>

\* Through its gateway, so never later than what the gateway has heard.
See(c, t) ==
    /\ current[c] # 0 /\ t \in shown[c] + 1 .. heard[current[c]].tick
    /\ shown' = [shown EXCEPT ![c] = t]
    /\ UNCHANGED <<current, out, gateways, zone, network, checks>>

HearReplaced(c) ==
    /\ c \notin out /\ current[c] \in news
    /\ out' = out \cup {c}
    /\ UNCHANGED <<current, shown, gateways, zone, network, checks>>

-----------------------------------------------------------------------------
\* The gateways

Hear(s, state) ==
    /\ s \in Open /\ state \in states /\ state.tick > heard[s].tick
    /\ heard' = [heard EXCEPT ![s] =
            [tick |-> state.tick, number |-> state.number,
             since |-> IF state.number = @.number THEN @.since ELSE state.tick]]
    /\ had' = IF state.number = number[s] THEN had \cup {s} ELSE had
    /\ UNCHANGED <<clients, opened, owner, number, replaced, zone, network, checks>>

Forward(s, n, seen) ==
    forwards' = forwards \cup {[number |-> n, from |-> s, seen |-> seen]}

Take(input) ==
    LET s == input.from
        later == heard[s].number > number[s]
        first == Raise /\ (s \notin had \/ ~CheckHad)
        above == {n \in heard[s].number + 1 .. heard[s].number + MaxConnections + 1 : n \notin used}
    IN
    /\ input \in inputs
    /\ \/ /\ s \notin replaced /\ ~later
          /\ Forward(s, number[s], input.seen)
          /\ UNCHANGED <<number, replaced, news, used>>
       \/ /\ s \notin replaced /\ later /\ first
          /\ input.seen >= heard[s].since \/ ~CheckSeen
          /\ LET n == CHOOSE n \in above : \A m \in above : n <= m IN
                /\ number' = [number EXCEPT ![s] = n]
                /\ used' = used \cup {n}
                /\ Forward(s, n, input.seen)
          /\ UNCHANGED <<replaced, news>>
       \/ /\ s \in replaced \/ (later /\ ~first)
          /\ replaced' = replaced \cup {s}
          /\ news' = news \cup {s}
          /\ UNCHANGED <<number, forwards, used>>
    /\ UNCHANGED <<clients, opened, owner, had, heard, zone, inputs, states, held, lost, back, crashes>>

-----------------------------------------------------------------------------
\* The zone server

\* A packet of the connection in control changes nothing that counts here. The
\* model forgets those that no server will ever take: after a crash, the zone
\* refuses them for what the player had seen.
Apply(f) ==
    /\ f \in forwards /\ f.number > control.number /\ f.seen >= load
    /\ control' = [number |-> f.number, of |-> f.from]
    /\ tick' = tick + 1
    /\ states' = states \cup {[tick |-> tick + 1, number |-> f.number]}
    /\ held' = held \cup {f.from}
    /\ lost' = IF control.of \in had /\ owner[control.of] # owner[f.from]
               THEN lost \cup {control.of} ELSE lost
    /\ back' = (back \/ f.from \in lost)
    /\ forwards' = {g \in forwards : g.number > f.number}
    /\ UNCHANGED <<clients, gateways, load, inputs, news, used, crashes>>

\* A new server starts at a later tick and knows no connection.
Crash ==
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ tick' = tick + 1 /\ load' = tick + 1 /\ control' = Nobody
    /\ states' = states \cup {[tick |-> tick + 1, number |-> 0]}
    /\ UNCHANGED <<clients, gateways, inputs, forwards, news, used, held, lost, back>>

-----------------------------------------------------------------------------
Next ==
    \/ \E c \in Clients : Connect(c) \/ Send(c) \/ HearReplaced(c)
    \/ \E c \in Clients, t \in 1..tick : See(c, t)
    \/ \E s \in Connections, state \in states : Hear(s, state)
    \/ \E input \in inputs : Take(input)
    \/ \E f \in forwards : Apply(f)
    \/ Crash

\* Fairness: messages sent all the time get through in the end. The newest one
\* stands for all those that would follow it.
Newest(c) == [from |-> current[c], seen |-> shown[c]]

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A c \in Clients :
        /\ WF_vars(current[c] = 0 /\ Connect(c))
        /\ WF_vars(Send(c))
        /\ WF_vars(HearReplaced(c))
        /\ WF_vars(See(c, tick))
        /\ WF_vars(\E state \in states : state.tick = tick /\ Hear(current[c], state))
        /\ WF_vars(Take(Newest(c)))
        /\ WF_vars(\E f \in forwards : /\ f.from = current[c] /\ f.seen = shown[c]
                                       /\ f.number = number[current[c]] /\ Apply(f))

Bounded == tick <= MaxTicks

-----------------------------------------------------------------------------
OnlyForAnother == \A c \in out : \E s \in held : owner[s] # c

NeverBack == ~back

InControl == \A c \in Clients : <>[](control.of = current[c] /\ c \notin out)
=============================================================================
