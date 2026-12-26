------------------------------- MODULE Lease --------------------------------
(* Servers without a zone try to take the lease of one, and the server that *)
(* has it renews it. Messages take any time, arrive in any order, or never.  *)
(*                                                                         *)
(* Design: docs/architecture.md, "When a zone server dies". Checks what    *)
(* ../handover takes for granted: a zone goes to one new server at a time,  *)
(* and only once the old one has stopped. The switches below are TRUE in   *)
(* the design. Each broken variant turns one off.                          *)
(*                                                                         *)
(* One clock stands for all of them. The servers and the store only measure *)
(* how long something lasts, so their clocks have to run at the same speed, *)
(* not show the same time.                                                 *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Servers,
    MostAsked,      \* questions and answers of one server on their way at once
    MaxTime,
    Lasts,          \* how long the store keeps a lease that nobody renews
    StopAfter,      \* how long a server goes on after the last renewal that worked
    OnlyIfFree,     \* the store gives a lease only when nobody has it
    StopInTime,     \* a server whose lease is not renewed stops by itself
    CountFromAsking \* ... counted from when it asked, not from when it heard the answer

VARIABLES
    now,
    state,      \* state[s]: "waits", "runs" or "stopped". A stopped server starts again as another one
    since,      \* since[s]: when the last renewal that worked counts from
    lease,      \* who has it, and when it was last written
    asked,      \* questions on their way to the store
    answered    \* answers on their way back

vars == <<now, state, since, lease, asked, answered>>

Nobody == "nobody"
Times == 0..MaxTime

TypeOK ==
    /\ now \in Times
    /\ state \in [Servers -> {"waits", "runs", "stopped"}]
    /\ since \in [Servers -> Times]
    /\ lease \in [by : Servers \cup {Nobody}, at : Times]
    /\ asked \subseteq [by : Servers, at : Times]
    /\ answered \subseteq [to : Servers, at : Times]

Init ==
    /\ now = 0
    /\ state = [s \in Servers |-> "waits"]
    /\ since = [s \in Servers |-> 0]
    /\ lease = [by |-> Nobody, at |-> 0]
    /\ asked = {} /\ answered = {}

Free == lease.by = Nobody \/ now >= lease.at + Lasts

\* Its time is up at this instant, so it does nothing more.
Over(s) == state[s] = "runs" /\ now >= since[s] + StopAfter

\* The clock does not pass the instant at which a server has to stop.
Wait ==
    /\ now < MaxTime
    /\ StopInTime => \A s \in Servers : ~Over(s)
    /\ now' = now + 1
    /\ UNCHANGED <<state, since, lease, asked, answered>>

Stop(s) ==
    /\ Over(s) /\ StopInTime
    /\ state' = [state EXCEPT ![s] = "stopped"]
    /\ UNCHANGED <<now, since, lease, asked, answered>>

\* A server may also die at any time.
Die(s) ==
    /\ state[s] = "runs"
    /\ state' = [state EXCEPT ![s] = "stopped"]
    /\ UNCHANGED <<now, since, lease, asked, answered>>

Ask(s) ==
    /\ state[s] # "stopped"
    /\ Cardinality({q \in asked : q.by = s}) + Cardinality({a \in answered : a.to = s}) < MostAsked
    /\ asked' = asked \cup {[by |-> s, at |-> now]}
    /\ UNCHANGED <<now, state, since, lease, answered>>

\* Written on the stored lease in one step, or refused. A question can arrive long after the server has gone.
Write(q) ==
    /\ q \in asked
    /\ \/ Free
       \/ lease.by = q.by
       \/ ~OnlyIfFree
    /\ asked' = asked \ {q}
    /\ lease' = [by |-> q.by, at |-> now]
    /\ answered' = answered \cup {[to |-> q.by, at |-> q.at]}
    /\ UNCHANGED <<now, state, since>>

\* An answer that comes too late is worth nothing.
Hear(a) ==
    /\ a \in answered
    /\ LET from == IF CountFromAsking THEN a.at ELSE now IN
        /\ IF state[a.to] # "stopped" /\ now < from + StopAfter
           THEN /\ state' = [state EXCEPT ![a.to] = "runs"]
                /\ since' = [since EXCEPT ![a.to] = IF from > @ THEN from ELSE @]
           ELSE UNCHANGED <<state, since>>
    /\ answered' = answered \ {a}
    /\ UNCHANGED <<now, lease, asked>>

Lose == \/ \E q \in asked : asked' = asked \ {q} /\ UNCHANGED <<now, state, since, lease, answered>>
        \/ \E a \in answered : answered' = answered \ {a} /\ UNCHANGED <<now, state, since, lease, asked>>

Next ==
    \/ Wait \/ Lose
    \/ \E s \in Servers : Stop(s) \/ Die(s) \/ Ask(s)
    \/ \E q \in asked : Write(q)
    \/ \E a \in answered : Hear(a)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
OneServer == \A a, b \in Servers : state[a] = "runs" /\ state[b] = "runs" => a = b
=============================================================================
