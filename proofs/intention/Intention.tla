----------------------------- MODULE Intention -----------------------------
(* One intention, from the slow module that sends it to the outcome the    *)
(* module counts. The bus loses, repeats and delays messages. The          *)
(* character who carries the intention out changes zone, its server        *)
(* crashes, and the module restarts.                                       *)
(*                                                                         *)
(* Design: docs/architecture.md, "Bus" and "Intentions". The switches      *)
(* below are all TRUE in the design. Each broken variant in this folder    *)
(* turns one of them off, to show that the checks can fail.                *)
(*                                                                         *)
(* Taken for granted, and checked in handover/ and group/: one server at   *)
(* most simulates the character, and it saves the character it receives    *)
(* before it simulates it. So a handover is one step here. The marker that *)
(* a removed character leaves in the store holds what its record held.     *)
(*                                                                         *)
(* Also taken for granted: the stream never forgets what it stored, the    *)
(* module's database never forgets a transaction, and the margin is longer *)
(* than the gap between two clocks, plus a handover, plus the time to send *)
(* an outcome again until it is stored. A crash can take longer than that. *)
(*                                                                         *)
(* One intention is enough: two never touch the same state here. The model *)
(* follows the character who carries it out, not the ones it acts on. They *)
(* have records of their own, and a crash can separate them. That is an    *)
(* open question of the architecture, under "To decide".                   *)
EXTENDS Naturals

CONSTANTS
    Zones,          \* the zones, each run by one server at a time
    MaxMoves,       \* how many changes of zone to explore
    MaxCrashes,     \* how many crashes of a zone server to explore
    MaxRestarts,    \* how many restarts of the module to explore
    \* The module
    RecordFirst,    \* it records the intention before it sends it
    FirstCounts,    \* it ignores an outcome once it has counted one
    OneTransaction, \* it acts on an outcome and records it in one transaction
    AckLast,        \* it acknowledges an outcome once it is recorded
    SilenceExpires, \* it counts silence as expired
    CatchUpFirst,   \* ... once it has read what the stream held at that time
    Margin,         \* ... and it waits for the deadline, a margin after the zones stop
    \* The zone
    KeepAll,        \* it keeps every intention until it stops, whoever has the character
    ReadAgain,      \* a new server reads the recent intentions again from the stream
    CheckDeadline,  \* it stops a margin before the deadline, and carries nothing out after that
    StopFirst,      \* it says that it expired only once the character has stopped, by the clock it started with
    Remember,       \* the character's state says how the intention ended
    RememberLong,   \* ... until the deadline
    RememberLonger, \* ... and a margin more, when the deadline has passed on every clock
    SilentAfter,    \* it no longer says that an intention expired once the deadline has passed
    CarryAll,       \* what the state of the character says goes with it to its next zone
    SaveFirst,      \* it saves the character before it publishes the outcome
    KeepSending,    \* it publishes the outcome again until the stream has it
    SendInherited   \* it also publishes the outcome it finds in a character it receives or loads

VARIABLES
    \* The bus
    wire,           \* messages on their way to the stream
    intentStored,   \* the stream has the intention
    outcomes,       \* the outcomes that the stream has
    \* The zones
    up,             \* up[z]: zone z has a server
    known,          \* known[z]: "unread", "kept" or "dropped"
    owner,          \* the zone that simulates the character, or "nobody"
    live,           \* the intention in the state of the character, in memory
    saved,          \* the same, in the snapshot store
    sentOnce,       \* the zone already published, for the variant that does it once
    inherited,      \* the zone did not see the end itself, for the variant that then says nothing
    crashedOwing,   \* a server crashed after the end, before the stream had the outcome
    \* Time
    late,           \* late[z]: zone z has stopped, by its own clock
    marginOver,     \* the margin after that is over: the deadline has passed on the fastest clock
    over,           \* over[z]: it has passed on the clock of zone z
    timeUp,         \* the module stopped waiting
    inTime,         \* the outcomes that the stream had at that moment
    \* The module
    moduleUp,
    plans,          \* it has the intention in memory
    book,           \* its database: "none", "open", or the outcome it counted
    heard,          \* an outcome it has in memory and not in its database
    acked,          \* outcomes that the stream will not send again
    bySilence,      \* it counted silence
    \* What the checks need
    acts,           \* how many times the module acted on an outcome
    afterEnd,       \* a zone carried it out after the module counted an outcome
    moves, crashes, restarts

bus    == <<wire, intentStored, outcomes>>
zone   == <<up, known, owner, live, saved, sentOnce, inherited, crashedOwing>>
time   == <<late, marginOver, over, timeUp, inTime>>
module == <<moduleUp, plans, book, heard, acked, bySilence, acts>>
counts == <<afterEnd, moves, crashes, restarts>>
vars   == <<bus, zone, time, module, counts>>

CarriedOut == {"done", "failed"}
Results    == CarriedOut \cup {"expired"}
States     == [is : {"idle", "running"} \cup Results,
               \* The zone whose clock says when the character stops: the time to stop goes with it.
               by : Zones \cup {"nobody"},
               ends : 0..2,             \* how many times it was carried out to the end
               forgotten : BOOLEAN]     \* the state no longer says how it ended

TypeOK ==
    /\ wire \subseteq ({"intention"} \cup Results)
    /\ intentStored \in BOOLEAN
    /\ outcomes \subseteq Results
    /\ up \in [Zones -> BOOLEAN]
    /\ known \in [Zones -> {"unread", "kept", "dropped"}]
    /\ owner \in Zones \cup {"nobody"}
    /\ live \in States /\ saved \in States
    /\ sentOnce \in BOOLEAN /\ inherited \in BOOLEAN /\ crashedOwing \in BOOLEAN
    /\ late \in [Zones -> BOOLEAN]
    /\ marginOver \in BOOLEAN /\ timeUp \in BOOLEAN
    /\ over \in [Zones -> BOOLEAN]
    /\ inTime \subseteq Results
    /\ moduleUp \in BOOLEAN /\ plans \in BOOLEAN
    /\ book \in {"none", "open"} \cup Results
    /\ heard \in {"none"} \cup Results
    /\ acked \subseteq Results
    /\ bySilence \in BOOLEAN
    /\ acts \in 0..2
    /\ afterEnd \in BOOLEAN
    /\ moves \in 0..MaxMoves /\ crashes \in 0..MaxCrashes /\ restarts \in 0..MaxRestarts

\* Nobody has the character when it left the world before the intention came.
Init ==
    /\ wire = {} /\ intentStored = FALSE /\ outcomes = {}
    /\ up = [z \in Zones |-> TRUE]
    /\ known = [z \in Zones |-> "unread"]
    /\ owner \in Zones \cup {"nobody"}
    /\ live = [is |-> "idle", by |-> "nobody", ends |-> 0, forgotten |-> FALSE]
    /\ saved = live
    /\ sentOnce = FALSE /\ inherited = FALSE /\ crashedOwing = FALSE
    /\ late = [z \in Zones |-> FALSE]
    /\ marginOver = FALSE /\ over = late /\ timeUp = FALSE /\ inTime = {}
    /\ moduleUp = TRUE /\ plans = TRUE
    /\ book = "none" /\ heard = "none" /\ acked = {} /\ bySilence = FALSE
    /\ acts = 0 /\ afterEnd = FALSE
    /\ moves = 0 /\ crashes = 0 /\ restarts = 0

-----------------------------------------------------------------------------
\* The bus

\* The message stays on the wire, so it can arrive again later.
Store(m) ==
    /\ m \in wire
    /\ IF m = "intention"
       THEN intentStored' = TRUE /\ UNCHANGED outcomes
       ELSE outcomes' = outcomes \cup {m} /\ UNCHANGED intentStored
    /\ UNCHANGED <<wire, zone, time, module, counts>>

Lose(m) ==
    /\ m \in wire
    /\ wire' = wire \ {m}
    /\ UNCHANGED <<intentStored, outcomes, zone, time, module, counts>>

-----------------------------------------------------------------------------
\* The zones

\* Before that, a crash or the clock changes nothing here.
Sent == book # "none" \/ "intention" \in wire \/ intentStored

Simulates(z) == owner = z /\ up[z]

\* The zone keeps it, so receiving it a second time changes nothing here.
ReadIntention(z) ==
    /\ intentStored /\ up[z] /\ known[z] = "unread"
    /\ known' = [known EXCEPT ![z] = IF KeepAll \/ owner = z THEN "kept" ELSE "dropped"]
    /\ UNCHANGED <<bus, up, owner, live, saved, sentOnce, inherited, crashedOwing, time, module, counts>>

InTime(z) == ~late[z] \/ ~CheckDeadline
AtWork    == live.by # "nobody" /\ (~late[live.by] \/ ~CheckDeadline)

Start(z) ==
    /\ Simulates(z) /\ known[z] = "kept" /\ InTime(z)
    /\ live.is = "idle" \/ live.forgotten
    /\ live.ends < 2
    /\ live' = [live EXCEPT !.is = "running", !.by = z, !.forgotten = FALSE]
    /\ afterEnd' = (afterEnd \/ acts > 0)
    /\ UNCHANGED <<bus, up, known, owner, saved, sentOnce, inherited, crashedOwing, time, module, moves, crashes, restarts>>

End(z, result) ==
    /\ live' = [is |-> result,
                by |-> IF AtWork /\ result = "expired" THEN live.by ELSE "nobody",
                ends |-> live.ends + (IF result = "expired" THEN 0 ELSE 1),
                forgotten |-> ~Remember]
    /\ sentOnce' = FALSE
    /\ inherited' = FALSE
    /\ UNCHANGED <<bus, up, known, owner, saved, crashedOwing, time, module, moves, crashes, restarts>>

Finish(z, result) ==
    /\ Simulates(z) /\ live.is = "running" /\ AtWork
    /\ afterEnd' = (afterEnd \/ acts > 0)
    /\ End(z, result)

\* The zone has already said that it expired.
FinishAnyway(z) ==
    /\ Simulates(z) /\ live.is = "expired" /\ AtWork /\ live.ends < 2
    /\ live' = [live EXCEPT !.ends = @ + 1, !.by = "nobody"]
    /\ afterEnd' = (afterEnd \/ acts > 0)
    /\ UNCHANGED <<bus, up, known, owner, saved, sentOnce, inherited, crashedOwing, time, module, moves, crashes, restarts>>

\* A zone cannot tell an end that it forgot from one that never came.
Expire(z) ==
    /\ CheckDeadline /\ Simulates(z) /\ late[z]
    /\ SilentAfter => ~over[z]
    /\ StopFirst /\ live.is = "running" => ~AtWork
    /\ live.is = "running" \/ ((live.is = "idle" \/ live.forgotten) /\ known[z] = "kept")
    /\ UNCHANGED afterEnd
    /\ End(z, "expired")

Save(z) ==
    /\ Simulates(z) /\ saved # live
    /\ saved' = live
    /\ UNCHANGED <<bus, up, known, owner, live, sentOnce, inherited, crashedOwing, time, module, counts>>

\* The deadline has passed on every clock, the one of a server that starts later included.
OverEverywhere == \A z \in Zones : over[z]

\* The zone has an outcome to publish. It can do so after the deadline, because the end is still there to read.
Owes(z) ==
    /\ Simulates(z) /\ live.is \in Results \ outcomes /\ ~live.forgotten
    /\ KeepSending \/ ~sentOnce
    /\ SendInherited \/ ~inherited

Publish(z) ==
    /\ Owes(z) /\ live.is \notin wire
    /\ SaveFirst => saved = live
    /\ wire' = wire \cup {live.is}
    /\ sentOnce' = ~KeepSending
    /\ UNCHANGED <<intentStored, outcomes, up, known, owner, live, saved, inherited, crashedOwing, time, module, counts>>

Forget(z) ==
    /\ Simulates(z) /\ live.is \in Results /\ ~live.forgotten
    /\ CASE ~RememberLong   -> late[z]
         [] ~RememberLonger -> over[z]
         [] OTHER           -> OverEverywhere
    /\ live' = [live EXCEPT !.forgotten = TRUE]
    /\ UNCHANGED <<bus, up, known, owner, saved, sentOnce, inherited, crashedOwing, time, module, counts>>

ChangeZone(a, b) ==
    /\ a # b /\ Simulates(a) /\ up[b] /\ moves < MaxMoves
    /\ owner' = b
    /\ live' = [live EXCEPT !.forgotten = @ \/ (~CarryAll /\ live.is # "idle")]
    /\ saved' = live'
    /\ sentOnce' = FALSE
    /\ inherited' = ~SendInherited
    /\ moves' = moves + 1
    /\ UNCHANGED <<bus, up, known, crashedOwing, time, module, afterEnd, crashes, restarts>>

\* The world goes back to the last save. A cut-off server that stops is the
\* same: what it did since its last save is gone.
Crash(z) ==
    /\ up[z] /\ Sent /\ crashes < MaxCrashes
    /\ up' = [up EXCEPT ![z] = FALSE]
    /\ known' = [known EXCEPT ![z] = IF ReadAgain \/ @ = "unread" THEN "unread" ELSE "dropped"]
    /\ live' = IF owner = z THEN saved ELSE live
    /\ sentOnce' = IF owner = z THEN FALSE ELSE sentOnce
    /\ inherited' = IF owner = z THEN ~SendInherited ELSE inherited
    /\ crashedOwing' = (crashedOwing \/ (owner = z /\ live.is \in Results \ outcomes))
    /\ crashes' = crashes + 1
    /\ UNCHANGED <<bus, owner, saved, time, module, afterEnd, moves, restarts>>

\* The clock of the new server can be behind the one it replaces.
Replace(z) ==
    /\ ~up[z]
    /\ up' = [up EXCEPT ![z] = TRUE]
    /\ \E passed \in (IF marginOver THEN {TRUE} ELSE BOOLEAN) :
        late' = [late EXCEPT ![z] = passed]
    /\ \E passed \in (IF OverEverywhere THEN {TRUE} ELSE {FALSE, marginOver}) :
        over' = [over EXCEPT ![z] = passed]
    /\ UNCHANGED <<bus, known, owner, live, saved, sentOnce, inherited, crashedOwing,
                   marginOver, timeUp, inTime, module, counts>>

-----------------------------------------------------------------------------
\* Time

DeadlinePasses(z) ==
    /\ ~late[z]
    /\ Sent
    /\ late' = [late EXCEPT ![z] = TRUE]
    /\ UNCHANGED <<bus, zone, marginOver, over, timeUp, inTime, module, counts>>

\* The margin leaves time to publish what ended before the zones stopped, unless the
\* server crashed at the wrong moment.
MarginEnds ==
    /\ ~marginOver
    /\ \A z \in Zones : late[z]
    /\ ~crashedOwing => /\ \A z \in Zones : ~Owes(z)
                        /\ wire \cap Results \subseteq outcomes
    /\ marginOver' = TRUE
    /\ UNCHANGED <<bus, zone, late, over, timeUp, inTime, module, counts>>

DeadlineIsHere(z) ==
    /\ marginOver /\ ~over[z]
    /\ over' = [over EXCEPT ![z] = TRUE]
    /\ UNCHANGED <<bus, zone, late, marginOver, timeUp, inTime, module, counts>>

\* The module may have been off for a long time when it notices.
StopWaiting ==
    /\ moduleUp /\ book # "none" /\ ~timeUp
    /\ Margin => marginOver
    /\ timeUp' = TRUE
    /\ inTime' = outcomes
    /\ UNCHANGED <<bus, zone, late, marginOver, over, module, counts>>

-----------------------------------------------------------------------------
\* The module

Record ==
    /\ moduleUp /\ plans /\ book = "none"
    /\ book' = "open"
    /\ UNCHANGED <<bus, zone, time, moduleUp, plans, heard, acked, bySilence, acts, counts>>

\* It may send the same intention several times, for example after a restart.
Send ==
    /\ moduleUp /\ ~timeUp /\ "intention" \notin wire /\ ~intentStored
    /\ book = "open" \/ (~RecordFirst /\ plans /\ book = "none")
    /\ wire' = wire \cup {"intention"}
    /\ UNCHANGED <<intentStored, outcomes, zone, time, module, counts>>

\* What it does about an outcome, such as paying a reward, happens as many
\* times as "acts" says.
Act == acts' = IF acts < 2 THEN acts + 1 ELSE acts

Count(result) ==
    /\ moduleUp /\ OneTransaction /\ AckLast
    /\ result \in outcomes
    /\ book = "open" \/ (~FirstCounts /\ book \in Results \ {result})
    /\ book' = result
    /\ bySilence' = FALSE
    /\ Act
    /\ UNCHANGED <<bus, zone, time, moduleUp, plans, heard, acked, counts>>

\* The variants that take two steps, and can restart between them.
Hear(result) ==
    /\ moduleUp /\ ~(OneTransaction /\ AckLast)
    /\ result \in outcomes \ acked
    /\ book = "open" /\ heard = "none"
    /\ heard' = result
    /\ acked' = IF AckLast THEN acked ELSE acked \cup {result}
    /\ IF OneTransaction THEN UNCHANGED acts ELSE Act
    /\ UNCHANGED <<bus, zone, time, moduleUp, plans, book, bySilence, counts>>

RecordHeard ==
    /\ moduleUp /\ heard # "none"
    /\ book' = heard
    /\ heard' = "none"
    /\ IF OneTransaction THEN Act ELSE UNCHANGED acts
    /\ UNCHANGED <<bus, zone, time, moduleUp, plans, acked, bySilence, counts>>

CountSilence ==
    /\ SilenceExpires
    /\ moduleUp /\ timeUp /\ book = "open" /\ heard = "none"
    /\ CatchUpFirst => inTime \subseteq acked
    /\ book' = "expired"
    /\ bySilence' = TRUE
    /\ Act
    /\ UNCHANGED <<bus, zone, time, moduleUp, plans, heard, acked, counts>>

ModuleStops ==
    /\ moduleUp /\ restarts < MaxRestarts
    /\ moduleUp' = FALSE
    /\ plans' = FALSE
    /\ heard' = "none"
    /\ restarts' = restarts + 1
    /\ UNCHANGED <<bus, zone, time, book, acked, bySilence, acts, afterEnd, moves, crashes>>

ModuleStarts ==
    /\ ~moduleUp
    /\ moduleUp' = TRUE
    /\ UNCHANGED <<bus, zone, time, plans, book, heard, acked, bySilence, acts, counts>>

-----------------------------------------------------------------------------
Next ==
    \/ \E m \in wire : Store(m) \/ Lose(m)
    \/ \E z \in Zones :
        \/ ReadIntention(z) \/ Start(z) \/ FinishAnyway(z) \/ Expire(z) \/ Save(z) \/ Publish(z) \/ Forget(z)
        \/ Crash(z) \/ Replace(z) \/ DeadlinePasses(z) \/ DeadlineIsHere(z)
        \/ \E r \in CarriedOut : Finish(z, r)
        \/ \E b \in Zones : ChangeZone(z, b)
    \/ MarginEnds \/ StopWaiting
    \/ Record \/ Send \/ RecordHeard \/ CountSilence \/ ModuleStops \/ ModuleStarts
    \/ \E r \in Results : Count(r) \/ Hear(r)

\* Fairness: time passes, a server that is gone gets replaced, and an outcome
\* sent again and again reaches the stream in the end.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A z \in Zones : /\ WF_vars(DeadlinePasses(z)) /\ WF_vars(Replace(z))
                        /\ WF_vars(Save(z)) /\ WF_vars(Publish(z))
    /\ \A r \in Results : SF_vars(Store(r)) /\ WF_vars(Count(r)) /\ WF_vars(Hear(r))
    /\ WF_vars(MarginEnds) /\ WF_vars(StopWaiting)
    /\ WF_vars(RecordHeard) /\ WF_vars(CountSilence) /\ WF_vars(ModuleStarts)

-----------------------------------------------------------------------------
\* One outcome: the module never acts on two.
OneOutcome == acts <= 1

\* Never forgotten: the module knows every intention that is on the bus.
NeverForgotten == Sent => book # "none" \/ plans

\* Real silence: when the module counts silence, the stream held no outcome
\* at the moment it stopped waiting.
RealSilence == bySilence => inTime = {}

\* True outcome: a crash does not undo what the module was told.
TrueOutcome == book \in Results /\ ~bySilence => live.is = book

\* No false word: whatever a zone says about the intention is true, even to a
\* module that already counted something else.
NoFalseWord ==
    \A said \in Results \cap (wire \cup outcomes) :
        /\ live.is = said
        /\ live.ends = IF said = "expired" THEN 0 ELSE 1

\* Carried out once: the world never holds the effects twice.
CarriedOutOnce == live.ends <= 1

\* Nothing after the end: once the module has counted an outcome, no zone
\* starts or finishes the intention.
NothingAfterTheEnd == ~afterEnd

\* Never missed: the server that has the character has read the intention, or
\* still will.
NeverMissed ==
    \A z \in Zones : Simulates(z) /\ ~late[z] /\ live.is = "idle" => known[z] # "dropped"

\* Heard: expired means that it was not carried out, unless a server crashed
\* after the end, before the stream had the outcome.
Heard == bySilence /\ ~crashedOwing => live.is \notin CarriedOut

\* The same, crashes included. The design accepts that this fails: an intention
\* names a goal, so a module that asks again changes nothing.
ExpiredMeansNotDone == bySilence => live.is \notin CarriedOut

\* Never open for good: every intention gets its outcome.
NeverOpenForGood == (book # "none") ~> (book \in Results)
=============================================================================
