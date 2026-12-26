---------------------------- MODULE StreamMemory ----------------------------
(***************************************************************************)
(* A slow module without a database. What it remembers is the stream of    *)
(* the bus: a new instance reads again its own intentions and their        *)
(* outcomes, and sends nothing before it has caught up.                    *)
(*                                                                         *)
(* `Intention` covers the zone side, and a module that keeps a database.   *)
(* Here the module dies at any time with all that it holds in memory.      *)
(* One instance runs at a time.                                            *)
(*                                                                         *)
(* Design: docs/architecture.md, "Police". The switches are all TRUE in    *)
(* the design. Each broken variant turns one of them off.                  *)
(*                                                                         *)
(* What a dead instance published, and the bus stored only after the next  *)
(* one started, can come after that one has caught up. This is accepted:   *)
(* the same officer can then be sent twice, and a zone keeps the newest.   *)
(***************************************************************************)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Ids,            \* The intentions that can be sent.
    MaxRestarts,
    WaitCaughtUp,   \* A new instance sends nothing before it has caught up.
    ReadOwn,        \* It reads the intentions of the module again, not only their outcomes.
    ReadFarBack,    \* It reads as far back as the longest lifetime.
    KeepEarly,      \* It keeps an outcome that comes before its intention.
    CatchUpFirst,   \* It reads what the bus holds before it takes silence for an answer.
    SilenceExpires  \* It takes silence for an answer.

VARIABLES
    stream,     \* What the bus keeps, in order.
    flight,     \* Published, and not stored yet.
    used,       \* The intentions already sent. An ID is never used twice.
    over,       \* The intentions whose deadline has passed, margin included.
    inTime,     \* Those whose outcome was stored before that.
    from,       \* Where the running instance started to read.
    seen,       \* The places of the stream that it has read.
    book,       \* What it knows of each intention.
    early,      \* Outcomes read before their intention.
    asked,      \* The last question to the bus, "have I read everything?".
    caughtUp,
    atStart,    \* What was stored when it started.
    blind,      \* Someone sent an intention without knowing of one still alive.
    restarts

vars == <<stream, flight, used, over, inTime, from, seen, book, early, asked, caughtUp, atStart, blind, restarts>>

Sent(i)  == [kind |-> "sent", id |-> i]
Ended(i) == [kind |-> "ended", id |-> i]
Messages == {Sent(i) : i \in Ids} \cup {Ended(i) : i \in Ids}
Stored(m) == \E k \in 1..Len(stream) : stream[k] = m

NoQuestion == [open |-> FALSE, upTo |-> 0, over |-> {}]

TypeOK ==
    /\ stream \in Seq(Messages)
    /\ flight \subseteq Messages
    /\ used \subseteq Ids /\ over \subseteq used /\ inTime \subseteq used
    /\ book \in [Ids -> {"unknown", "open", "ended", "silent"}]
    /\ early \subseteq Ids
    /\ caughtUp \in BOOLEAN /\ blind \in BOOLEAN
    /\ restarts \in 0..MaxRestarts

Init ==
    /\ stream = <<>> /\ flight = {} /\ used = {} /\ over = {} /\ inTime = {}
    /\ from = 0 /\ seen = {} /\ book = [i \in Ids |-> "unknown"] /\ early = {}
    /\ asked = NoQuestion /\ caughtUp = FALSE /\ atStart = {} /\ blind = FALSE
    /\ restarts = 0

(***************************************************************************)
(* The module                                                              *)
(***************************************************************************)

Send(i) ==
    /\ i \notin used
    /\ caughtUp \/ ~WaitCaughtUp
    /\ used' = used \cup {i}
    /\ flight' = flight \cup {Sent(i)}
    /\ book' = [book EXCEPT ![i] = "open"]
    /\ blind' = (blind \/ \E j \in atStart \ over : book[j] = "unknown")
    /\ UNCHANGED <<stream, over, inTime, from, seen, early, asked, caughtUp, atStart, restarts>>

\* In any order, and as often as the bus likes.
Read(k) ==
    /\ k \in (from + 1)..Len(stream)
    /\ seen' = seen \cup {k}
    /\ LET i == stream[k].id IN
        IF stream[k].kind = "sent"
        THEN /\ book' = IF ReadOwn /\ book[i] = "unknown"
                        THEN [book EXCEPT ![i] = IF i \in early THEN "ended" ELSE "open"]
                        ELSE book
             /\ UNCHANGED early
        ELSE /\ book' = IF book[i] = "open" THEN [book EXCEPT ![i] = "ended"] ELSE book
             /\ early' = IF KeepEarly /\ book[i] = "unknown" THEN early \cup {i} ELSE early
    /\ UNCHANGED <<stream, flight, used, over, inTime, from, asked, caughtUp, atStart, blind, restarts>>

Overdue == {i \in over : book[i] = "open"}

\* At the start, then each time that an intention is overdue.
Ask ==
    /\ ~asked.open
    /\ ~caughtUp \/ Overdue # {}
    /\ asked' = [open |-> TRUE, upTo |-> Len(stream), over |-> over]
    /\ UNCHANGED <<stream, flight, used, over, inTime, from, seen, book, early, caughtUp, atStart, blind, restarts>>

\* The bus answers once everything up to the question is read.
CatchUp ==
    /\ asked.open
    /\ ~CatchUpFirst \/ (from + 1)..asked.upTo \subseteq seen
    /\ book' = [i \in Ids |-> IF SilenceExpires /\ book[i] = "open" /\ i \in asked.over THEN "silent" ELSE book[i]]
    /\ caughtUp' = TRUE
    /\ asked' = NoQuestion
    /\ UNCHANGED <<stream, flight, used, over, inTime, from, seen, early, atStart, blind, restarts>>

\* It dies, and another one starts with nothing.
Restart ==
    /\ restarts < MaxRestarts
    /\ restarts' = restarts + 1
    /\ from' = IF ReadFarBack THEN 0 ELSE Len(stream)
    /\ seen' = {} /\ book' = [i \in Ids |-> "unknown"] /\ early' = {}
    /\ asked' = NoQuestion /\ caughtUp' = FALSE
    /\ atStart' = {i \in Ids : Stored(Sent(i))}
    /\ UNCHANGED <<stream, flight, used, over, inTime, blind>>

(***************************************************************************)
(* The bus, the zones and the time                                         *)
(***************************************************************************)

Store(m) ==
    /\ m \in flight
    /\ flight' = flight \ {m}
    /\ stream' = Append(stream, m)
    /\ inTime' = IF m.kind = "ended" /\ m.id \notin over THEN inTime \cup {m.id} ELSE inTime
    /\ UNCHANGED <<used, over, from, seen, book, early, asked, caughtUp, atStart, blind, restarts>>

\* Its sender died before the bus had it.
Lose(m) ==
    /\ m \in flight
    /\ flight' = flight \ {m}
    /\ UNCHANGED <<stream, used, over, inTime, from, seen, book, early, asked, caughtUp, atStart, blind, restarts>>

\* A zone says how an intention ended. It can come after the deadline.
End(i) ==
    /\ Stored(Sent(i)) /\ ~Stored(Ended(i)) /\ Ended(i) \notin flight
    /\ flight' = flight \cup {Ended(i)}
    /\ UNCHANGED <<stream, used, over, inTime, from, seen, book, early, asked, caughtUp, atStart, blind, restarts>>

Deadline(i) ==
    /\ i \in used \ over
    /\ over' = over \cup {i}
    /\ UNCHANGED <<stream, flight, used, inTime, from, seen, book, early, asked, caughtUp, atStart, blind, restarts>>

Next ==
    \/ \E i \in Ids : Send(i) \/ End(i) \/ Deadline(i)
    \/ \E k \in 1..Len(stream) : Read(k)
    \/ Ask \/ CatchUp \/ Restart
    \/ \E m \in Messages : Store(m) \/ Lose(m)

Fairness ==
    /\ WF_vars(Ask) /\ WF_vars(CatchUp)
    /\ \A i \in Ids : WF_vars(Deadline(i))
    /\ \A k \in 1..(2 * Cardinality(Ids)) : WF_vars(k \notin seen /\ k <= Len(stream) /\ Read(k))

Spec == Init /\ [][Next]_vars /\ Fairness

(***************************************************************************)
(* The promises                                                            *)
(***************************************************************************)

\* Whoever sends knows every intention that was stored when it started and is still alive.
NeverBlind == ~blind

\* Silence is real: the bus held no outcome when the deadline passed.
RealSilence == \A i \in Ids : book[i] = "silent" => i \notin inTime

\* An end that was read counts, in whatever order it came.
KnowsTheEnds == \A k \in seen : stream[k].kind = "ended" => book[stream[k].id] # "open"

\* No intention stays open for good.
NeverOpenForGood == <>[](\A i \in Ids : book[i] # "open")
=============================================================================
