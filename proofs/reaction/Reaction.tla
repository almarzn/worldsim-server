------------------------------ MODULE Reaction ------------------------------
(* What can interrupt what, for one character:                             *)
(*                                                                         *)
(*     t1, t2      where two conditions lead, such as "threat -> police".   *)
(*                 The first one is written before the second one.          *)
(*     e           where an event leads, such as "hit -> stagger"          *)
(*     x, y        a sequence: the end of t1, t2 or e can lead to x, and   *)
(*                 the end of x to y                                       *)
(*     best, next  chosen by scores. "best" wins, but it can fail          *)
(*                                                                         *)
(* At each step the conditions become true or false as they like, an event *)
(* comes or not, and the task of the active state ends or not.             *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe". The     *)
(* switches are all TRUE in the design.                                    *)
(*                                                                         *)
(* The states are all side by side here. proofs/state-tree has the groups, *)
(* and core/tests/ai/oracle.rs has both on the real code.                  *)
(*                                                                         *)
(* The promises never use what the design notes. They have a memory of     *)
(* their own, `mind`.                                                      *)
EXTENDS Naturals

CONSTANTS
    Pause,           \* how many steps a state that failed is left aside
    Linger,          \* how many steps a condition still counts after it stopped holding
    WaitForEnd,      \* a condition that counted already lets an event or an end go to its end
    NoteHidden,      \* ... even if another condition hid it when it started
    RisingLeads,     \* ... but one that starts leads at once
    LingerAtAll,     \* a condition that stops for a moment has not stopped
    FreeAfter,       \* once it has stopped, scores decide again
    OnlyOnce,        \* a condition has had its turn when its sequence is done
    SpentAnyway,     \* ... even if something else happens at that very step
    ResumeCut,       \* ... but not when something cut that sequence
    CountAgain,      \* it counts again once it has stopped
    FailedAsksAgain, \* it still counts after a failure
    RestAfterFailure,\* ... once the state it leads to has been left aside for a while
    FollowFirst,     \* the end of the state that a condition names leads where it says
    AskOthers,       \* ... and without a transition, to the next condition before any score
    PauseFailed,     \* a state that failed is left aside for a while
    UnlessAlone,     \* ... unless nothing else is open
    KeepRetried,     \* ... and then it is not aside any more
    SaveConditions,  \* a save holds what the design noted about the conditions
    SaveFailed       \* ... and which states failed

VARIABLES
    at,              \* the active state
    ended,           \* "no", "done" or "failed": what its task answered at the last step
    left,            \* the design: for each condition, the steps before it is forgotten
    turn,            \* the design: "ready", "serving" its sequence, or "spent"
    firm,            \* the design: an event or an end led to the active state
    pause,           \* the design: steps before a state that failed can be chosen again
    mind,            \* the memory of the promises
    broken           \* the promises that a step has broken

vars == <<at, ended, left, turn, firm, pause, mind, broken>>

Conditions == {1, 2}
Target(i)  == IF i = 1 THEN "t1" ELSE "t2"
States     == {"t1", "t2", "e", "x", "y", "best", "next", "none"}
Scored     == {"best", "next", "none"}
Chosen     == {"e", "x", "y"}
Failing    == {"t1", "t2", "best"}
Promises   == {"ReactionEnds", "RisingWins", "NoFlicker", "NeverStuck", "OncePerRise",
               "EndIsFollowed", "NeverForgotten", "NoFlash", "FailedWaits", "BestComesBack",
               "NeverIdle"}

\* mind.ago[i]: steps since the condition held, up to Linger + 1. mind.served: those whose sequence
\* is done since they started. mind.for: the condition that the sequence is for, or 0.
\* mind.since[s]: steps since a state failed, up to Pause + 1.
TypeOK ==
    /\ at \in States /\ ended \in {"no", "done", "failed"}
    /\ left \in [Conditions -> 0..(Linger + 1)] /\ turn \in [Conditions -> {"ready", "serving", "spent"}]
    /\ firm \in BOOLEAN /\ pause \in [Failing -> 0..Pause]
    /\ mind \in [ago : [Conditions -> 0..(Linger + 1)], served : SUBSET Conditions,
                 for : {0} \cup Conditions, since : [Failing -> 0..(Pause + 1)]]
    /\ broken \subseteq Promises

Init ==
    /\ at = "best" /\ ended = "no"
    /\ left = [i \in Conditions |-> 0] /\ turn = [i \in Conditions |-> "ready"] /\ firm = FALSE
    /\ pause = [s \in Failing |-> 0]
    /\ mind = [ago |-> [i \in Conditions |-> Linger + 1], served |-> {}, for |-> 0,
               since |-> [s \in Failing |-> Pause + 1]]
    /\ broken = {}

-----------------------------------------------------------------------------
\* The design

First(set) == IF 1 \in set THEN 1 ELSE IF 2 \in set THEN 2 ELSE 0

\* Where the conditions lead. The first one hides the other, even if its state is active or if it
\* waits. `waits`: those that let the active state go to its end.
Leads(counts, waits) ==
    LET i == First(counts)
    IN IF i = 0 \/ i \in waits THEN "nowhere" ELSE IF at = Target(i) THEN "nowhere" ELSE Target(i)

ByScore(rest, other) ==
    IF rest = 0 THEN "best" ELSE IF other THEN "next" ELSE IF UnlessAlone THEN "best" ELSE "none"

\* `holds`: the conditions that are true. `known`: those that counted already. `now`: their steps
\* left. `was`: their turns. `rest`: the pauses. `other`: "next" is open. `after`: where the end of
\* the active state leads, or "nowhere".
Decide(known, now, was, rest, holds, event, other, after) ==
    LET over      == ended # "no"
        mine(i)   == (at = Target(i) /\ was[i] = "ready" /\ now[i] > 0) \/ was[i] = "serving"
        \* A condition whose state is aside does not count. One that lingers only keeps its state.
        ready(t)  == {i \in Conditions : /\ now[i] > 0 /\ t[i] = "ready" /\ rest[Target(i)] = 0
                                         /\ i \in holds \/ at = Target(i)}
        \* The end of the sequence of a condition, without a transition.
        complete  == [i \in Conditions |->
                        IF ~over \/ ~mine(i) \/ after # "nowhere" THEN was[i]
                        ELSE IF ended = "done" \/ ~FailedAsksAgain
                             THEN IF OnlyOnce THEN "spent" ELSE "ready"
                             ELSE "ready"]
        \* Something else comes first. A sequence that is cut starts again later.
        cut       == [i \in Conditions |->
                        LET then == IF SpentAnyway THEN complete[i] ELSE was[i]
                        IN IF then = "serving" THEN IF ResumeCut THEN "ready" ELSE "spent" ELSE then]
        serving   == [i \in Conditions |-> IF mine(i) THEN "serving" ELSE was[i]]
        waits     == IF firm /\ ~over
                     THEN (IF WaitForEnd THEN known ELSE {}) \cup (IF RisingLeads THEN {} ELSE holds)
                     ELSE {}
        lead      == Leads(ready(was), waits)
        second    == IF AskOthers THEN Leads(ready(complete), {}) ELSE "nowhere"
        score     == ByScore(rest["best"], other)
        named     == at \in {"t1", "t2"} /\ \E i \in ready(was) : at = Target(i)
        go(to, then, isFirm) == [to |-> to, starts |-> TRUE, turn |-> then, firm |-> isFirm]
        stay                 == [to |-> at, starts |-> FALSE, turn |-> was, firm |-> firm]
    IN IF event /\ at # "e" THEN go("e", cut, TRUE)
       ELSE IF lead # "nowhere" THEN go(lead, cut, FALSE)
       ELSE IF over
            THEN IF after # "nowhere" /\ (FollowFirst \/ ~named) THEN go(after, serving, TRUE)
                 ELSE IF second # "nowhere" THEN go(second, complete, FALSE)
                 ELSE go(score, complete, FALSE)
       ELSE IF at \in Scored /\ score # at THEN go(score, was, FALSE)
       ELSE IF at \in {"t1", "t2"} /\ ~named /\ FreeAfter THEN go(score, was, FALSE)
       ELSE stay

-----------------------------------------------------------------------------
\* The promises, in their own words

\* `new`: what the memory becomes before this step moves the character.
Checks(new, holds, event, other, after, to, starts) ==
    LET over   == ended # "no"
        begins == {i \in holds : mind.ago[i] > Linger}
        recent == {i \in Conditions : new.ago[i] <= Linger}
        rested(i) == new.since[Target(i)] > Pause
        \* The conditions that still have something to say.
        asks   == {i \in holds \ new.served : new.for # i /\ rested(i)}
        first  == First(asks)
        \* The one whose state is active, and that has not stopped for good.
        mine   == {i \in recent \ mind.served : at = Target(i)}
    IN \* A state where an event or an end led goes to its end, unless something new happens.
       (IF at \in Chosen /\ ~over /\ starts => event \/ begins # {} THEN {} ELSE {"ReactionEnds"}) \cup
       \* The first condition leads at once when it starts, unless its state is active already, or
       \* has just failed.
       (IF 1 \in begins /\ at # "t1" /\ rested(1) /\ ~event => to = "t1"
        THEN {} ELSE {"RisingWins"}) \cup
       \* A condition that stops for a moment changes nothing. Only the first one can cut the
       \* state of the second one.
       (IF mine # {} /\ ~over /\ starts => event \/ (at = "t2" /\ to = "t1")
        THEN {} ELSE {"NoFlicker"}) \cup
       \* Once it has stopped for good, scores decide again, or the other condition.
       (IF at \in {"t1", "t2"} /\ mine = {} => starts THEN {} ELSE {"NeverStuck"}) \cup
       \* A condition leads to its state until its sequence is done once.
       (IF \A i \in Conditions : starts /\ to = Target(i) => i \in asks
        THEN {} ELSE {"OncePerRise"}) \cup
       \* The end of the state that a condition names leads where it says, unless one nearer to the
       \* root has something to say.
       (IF over /\ mine # {} /\ after # "nowhere" /\ ~event /\ ~(1 \in asks /\ at = "t2")
        THEN IF to = after THEN {} ELSE {"EndIsFollowed"} ELSE {}) \cup
       \* As long as a condition has something to say, the character is where the first one leads,
       \* or finishes something else first.
       (IF first # 0 => \/ to = Target(first) \/ to \in Chosen
                        \/ at = "t1" /\ to = "t1" /\ 1 \in mine
        THEN {} ELSE {"NeverForgotten"}) \cup
       \* Once a reaction or a step of a sequence is over, the condition comes before the rest.
       (IF at \in Chosen /\ over /\ first # 0 /\ ~event => to = Target(first)
        THEN {} ELSE {"NeverForgotten"}) \cup
       \* Nothing starts without a reason.
       (IF starts => over \/ event \/ begins # {} \/ at \in Scored \/ mine = {}
                     \/ (at = "t2" /\ to = "t1")
        THEN {} ELSE {"NoFlash"}) \cup
       \* A state that failed gives another one its chance.
       (IF starts /\ to = "best" /\ other => new.since["best"] > Pause THEN {} ELSE {"FailedWaits"}) \cup
       (IF \A i \in Conditions : starts /\ to = Target(i) => rested(i) THEN {} ELSE {"FailedWaits"}) \cup
       \* It is only aside for a while, and never while it runs.
       (IF to = "next" => new.since["best"] <= Pause /\ (at = "best" => over)
        THEN {} ELSE {"BestComesBack"}) \cup
       (IF to # "none" THEN {} ELSE {"NeverIdle"})

Next ==
    \E holds \in SUBSET Conditions, event, other, moves \in BOOLEAN,
       after \in {"nowhere", "x", "y"}, ends \in {"no", "done", "failed"} :
        /\ after = "x" => ended # "no" /\ at \in {"t1", "t2", "e"}
        /\ after = "y" => ended # "no" /\ at = "x"
        \* Between two steps, another server can take over.
        /\ LET lost   == moves /\ ~SaveConditions
               over   == ended # "no"
               fails  == ended = "failed" /\ after = "nowhere"
               had    == IF lost THEN [i \in Conditions |-> 0] ELSE left
               now    == [i \in Conditions |->
                            IF i \in holds THEN Linger + 1
                            ELSE IF had[i] = 0 \/ ~LingerAtAll THEN 0 ELSE had[i] - 1]
               was    == [i \in Conditions |->
                            IF lost \/ (now[i] = 0 /\ CountAgain) THEN "ready" ELSE turn[i]]
               known  == {i \in Conditions : had[i] > 0}
               \* The state that failed, and the one whose sequence failed.
               rests(s) == fails /\ PauseFailed /\
                            \/ at = s
                            \/ RestAfterFailure /\ \E i \in Conditions :
                                                      s = Target(i) /\ turn[i] = "serving"
               rest   == [s \in Failing |->
                            IF rests(s) /\ (s = "best" \/ RestAfterFailure) THEN Pause
                            ELSE IF pause[s] = 0 \/ (moves /\ ~SaveFailed) THEN 0 ELSE pause[s] - 1]
               open   == other \/ at = "next"
               step   == Decide(known, now, was, rest, holds, event, open, after)
               hidden == {i \in holds \ known :
                            i # First({j \in holds : was[j] = "ready" /\ rest[Target(j)] = 0})}
               \* The memory of the promises.
               ago    == [i \in Conditions |-> IF i \in holds THEN 0
                            ELSE IF mind.ago[i] > Linger THEN Linger + 1 ELSE mind.ago[i] + 1]
               for    == IF at \in {"x", "y"} THEN mind.for
                         ELSE IF at = "t1" /\ 1 \notin mind.served /\ ago[1] <= Linger THEN 1
                         ELSE IF at = "t2" /\ 2 \notin mind.served /\ ago[2] <= Linger THEN 2 ELSE 0
               done   == {i \in mind.served \cup (IF ended = "done" /\ after = "nowhere" THEN {for} \ {0} ELSE {}) :
                            ago[i] <= Linger}
               since  == [s \in Failing |->
                            IF fails /\ (at = s \/ (for # 0 /\ s = Target(for))) THEN 1
                            ELSE IF mind.since[s] > Pause THEN Pause + 1 ELSE mind.since[s] + 1]
               new    == [ago |-> ago, served |-> done, since |-> since,
                          for |-> IF /\ at \in {"x", "y"} /\ (over => after # "nowhere")
                                     /\ for # 0 /\ ago[for] <= Linger THEN for ELSE 0]
           IN
           /\ at' = step.to
           /\ left' = [i \in Conditions |-> IF i \in hidden /\ ~NoteHidden THEN 0 ELSE now[i]]
           /\ turn' = step.turn
           /\ firm' = step.firm
           /\ pause' = [s \in Failing |-> IF step.starts /\ step.to = s /\ KeepRetried THEN 0 ELSE rest[s]]
           /\ mind' = [new EXCEPT
                \* The sequence goes on, or starts.
                !.for = IF step.starts THEN IF step.to = after /\ for # 0 /\ ago[for] <= Linger THEN for ELSE 0
                        ELSE @,
                \* Tried again, for want of anything else: that failure is over.
                !.since = [s \in Failing |-> IF step.starts /\ step.to = s THEN Pause + 1 ELSE @[s]]]
           /\ broken' = Checks(new, holds, event, open, after, step.to, step.starts)
           /\ ended' = IF step.to = "none" THEN "no" ELSE ends

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
ReactionEnds   == "ReactionEnds" \notin broken
RisingWins     == "RisingWins" \notin broken
NoFlicker      == "NoFlicker" \notin broken
NeverStuck     == "NeverStuck" \notin broken
OncePerRise    == "OncePerRise" \notin broken
EndIsFollowed  == "EndIsFollowed" \notin broken
NeverForgotten == "NeverForgotten" \notin broken
NoFlash        == "NoFlash" \notin broken
FailedWaits    == "FailedWaits" \notin broken
BestComesBack  == "BestComesBack" \notin broken
NeverIdle      == "NeverIdle" \notin broken
=============================================================================
