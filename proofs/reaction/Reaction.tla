------------------------------ MODULE Reaction ------------------------------
(* What can interrupt what, for one character:                             *)
(*                                                                         *)
(*     t1, t2      where two conditions lead, such as "threat -> fight".    *)
(*                 The first one is written before the second one.          *)
(*     e           where an event leads, such as "hit -> stagger"          *)
(*     x           where the end of t1, t2 or e can lead                   *)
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
(* The promises never use what the design notes.                           *)
(* They have a memory of their own, `served` and `since`.                  *)
EXTENDS Naturals

CONSTANTS
    Pause,           \* how many steps a state that failed is left aside
    WaitForEnd,      \* a condition that was true already lets an event or an end go to its end
    NoteHidden,      \* ... even if another condition hid it when it became true
    RisingLeads,     \* ... but one that becomes true leads at once
    LeadsAreLoose,   \* a state that a condition chose does not make the others wait
    OnlyOnce,        \* a condition whose state finished waits until it has been false
    SpentAnyway,     \* ... even if something else interrupts it at the step where it finished
    CountAgain,      \* ... and then counts again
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
    true,            \* the conditions that held at the last step
    seen,            \* the design: the same
    spent,           \* the design: the conditions whose state finished
    firm,            \* the design: an event or an end led to the active state
    pause,           \* the design: steps before "best" can be chosen again
    served,          \* the memory: conditions whose state finished since they became true
    since,           \* the memory: steps since "best" failed, up to Pause + 1, or until it is
                     \* tried again
    broken           \* the promises that a step has broken

vars == <<at, ended, true, seen, spent, firm, pause, served, since, broken>>

Conditions == {1, 2}
Target(i)  == IF i = 1 THEN "t1" ELSE "t2"
States     == {"t1", "t2", "e", "x", "best", "next", "none"}
Scored     == {"best", "next", "none"}
Promises   == {"ReactionEnds", "RisingWins", "OncePerRise", "EndIsFollowed", "NeverForgotten",
               "NoFlash", "FailedWaits", "BestComesBack", "NeverIdle"}

TypeOK ==
    /\ at \in States /\ ended \in {"no", "done", "failed"}
    /\ true \subseteq Conditions /\ seen \subseteq Conditions /\ spent \subseteq Conditions
    /\ firm \in BOOLEAN
    /\ pause \in 0..Pause /\ served \subseteq Conditions /\ since \in 0..(Pause + 1)
    /\ broken \subseteq Promises

Init ==
    /\ at = "best" /\ ended = "no" /\ true = {}
    /\ seen = {} /\ spent = {} /\ firm = FALSE /\ pause = 0
    /\ served = {} /\ since = Pause + 1 /\ broken = {}

-----------------------------------------------------------------------------
\* The design

\* The first condition that still counts, the nearest to the root first, or 0.
First(counts) == IF 1 \in counts THEN 1 ELSE IF 2 \in counts THEN 2 ELSE 0

\* Where the conditions lead. The first one hides the other, even if its state is active or if it
\* waits. `waits`: those that let the active state go to its end.
Leads(counts, waits) ==
    LET i == First(counts)
    IN IF i = 0 \/ i \in waits THEN "nowhere" ELSE IF at = Target(i) THEN "nowhere" ELSE Target(i)

ByScore(left, other) ==
    IF left = 0 THEN "best" ELSE IF other THEN "next" ELSE IF UnlessAlone THEN "best" ELSE "none"

\* `holds`: the conditions that are true. `known`: those that were true already. `used`: those
\* whose state finished. `other`: "next" is open. `after`: where the end of the active state
\* leads, or "nowhere".
Decide(known, used, left, holds, event, other, after) ==
    LET over   == ended # "no"
        named  == {i \in holds \ used : at = Target(i)}
        ending == used \cup (IF over /\ named # {} /\ OnlyOnce THEN named ELSE {})
        cut    == IF SpentAnyway THEN ending ELSE used
        waits  == IF firm /\ ~over
                  THEN (IF WaitForEnd THEN known ELSE {}) \cup (IF RisingLeads THEN {} ELSE holds)
                  ELSE {}
        lead   == Leads(holds \ used, waits)
        second == IF AskOthers THEN Leads(holds \ ending, {}) ELSE "nowhere"
        score  == ByScore(left, other)
        go(to, then, isFirm) == [to |-> to, starts |-> TRUE, spent |-> then, firm |-> isFirm]
        stay                 == [to |-> at, starts |-> FALSE, spent |-> used, firm |-> firm]
    IN IF event /\ at # "e" THEN go("e", cut, TRUE)
       ELSE IF lead # "nowhere" THEN go(lead, cut, ~LeadsAreLoose)
       ELSE IF over
            THEN IF after # "nowhere" /\ (FollowFirst \/ named = {}) THEN go(after, ending, TRUE)
                 ELSE IF second # "nowhere" THEN go(second, ending, ~LeadsAreLoose)
                 ELSE go(score, ending, FALSE)
       ELSE IF at \in Scored /\ score # at THEN go(score, used, FALSE)
       ELSE stay

-----------------------------------------------------------------------------
\* The promises, in their own words

Checks(holds, event, other, after, to, starts, done, waited) ==
    LET over   == ended # "no"
        rises  == holds \ true
        \* The conditions that still have something to say, the nearest to the root first.
        asks   == holds \ done
        first  == IF 1 \in asks THEN "t1" ELSE IF 2 \in asks THEN "t2" ELSE "nobody"
        chosen == {"e", "x"}
        mine   == {i \in holds \ served : at = Target(i)}
    IN \* A state that a transition chose goes to its end, unless something new happens.
       (IF at \in chosen /\ ~over /\ starts => event \/ rises # {} THEN {} ELSE {"ReactionEnds"}) \cup
       \* The first condition leads at once when it becomes true, unless its state is active
       \* already. Then the end of that state counts, see EndIsFollowed.
       (IF 1 \in rises /\ at # "t1" /\ ~event => to = "t1" THEN {} ELSE {"RisingWins"}) \cup
       \* A condition leads to its state once, until it has been false.
       (IF \A i \in Conditions : starts /\ to = Target(i) => i \in asks THEN {} ELSE {"OncePerRise"}) \cup
       \* The end of the state that a condition names leads where it says, unless something nearer
       \* to the root becomes true.
       (IF over /\ mine # {} /\ after # "nowhere" /\ ~event /\ ~(1 \in rises /\ at # "t1")
        THEN IF to = after THEN {} ELSE {"EndIsFollowed"} ELSE {}) \cup
       \* As long as a condition has something to say, the character is where the first one leads,
       \* or finishes what a transition chose.
       (IF first # "nobody" => to = first \/ to \in chosen THEN {} ELSE {"NeverForgotten"}) \cup
       \* Once that is over, the condition comes before anything else.
       (IF at \in chosen /\ over /\ first # "nobody" /\ ~event => to = first
        THEN {} ELSE {"NeverForgotten"}) \cup
       \* Nothing starts without a reason.
       (IF starts => over \/ event \/ holds # true \/ at \in Scored THEN {} ELSE {"NoFlash"}) \cup
       \* A state that failed gives the next best one its chance.
       (IF starts /\ to = "best" /\ other => waited > Pause THEN {} ELSE {"FailedWaits"}) \cup
       \* It is only aside for a while, and never while it runs.
       (IF to = "next" => waited <= Pause /\ (at = "best" => over)
        THEN {} ELSE {"BestComesBack"}) \cup
       (IF to # "none" THEN {} ELSE {"NeverIdle"})

Next ==
    \E holds \in SUBSET Conditions, event, other, moves \in BOOLEAN,
       after \in {"nowhere", "x"}, ends \in {"no", "done", "failed"} :
        /\ after = "x" => ended # "no" /\ at \notin Scored \cup {"x"}
        \* Between two steps, another server can take over.
        /\ LET lost   == moves /\ ~SaveConditions
               over   == ended # "no"
               known  == IF lost THEN {} ELSE seen \cap holds
               used   == IF lost THEN {} ELSE IF CountAgain THEN spent \cap holds ELSE spent
               failed == at = "best" /\ ended = "failed"
               before == IF moves /\ ~SaveFailed THEN 0 ELSE pause
               left   == IF failed THEN IF PauseFailed THEN Pause ELSE 0
                         ELSE IF before = 0 THEN 0 ELSE before - 1
               open   == other \/ at = "next"
               step   == Decide(known, used, left, holds, event, open, after)
               done   == (served \cap holds) \cup
                         {i \in holds : over /\ at = Target(i) /\ i \notin served}
               waited == IF failed THEN 1 ELSE IF since > Pause THEN since ELSE since + 1
               hidden == {i \in holds \ known : i # First(holds \ used)}
           IN
           /\ at' = step.to
           /\ seen' = IF NoteHidden THEN holds ELSE holds \ hidden
           /\ spent' = step.spent
           /\ firm' = step.firm
           /\ pause' = IF step.starts /\ step.to = "best" /\ KeepRetried THEN 0 ELSE left
           /\ true' = holds
           /\ served' = done
           \* Tried again, for want of anything else: that failure is over.
           /\ since' = IF step.starts /\ step.to = "best" THEN Pause + 1 ELSE waited
           /\ broken' = Checks(holds, event, open, after, step.to, step.starts, done, waited)
           /\ ended' = IF step.to = "none" THEN "no" ELSE ends

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
ReactionEnds   == "ReactionEnds" \notin broken
RisingWins     == "RisingWins" \notin broken
OncePerRise    == "OncePerRise" \notin broken
EndIsFollowed  == "EndIsFollowed" \notin broken
NeverForgotten == "NeverForgotten" \notin broken
NoFlash        == "NoFlash" \notin broken
FailedWaits    == "FailedWaits" \notin broken
BestComesBack  == "BestComesBack" \notin broken
NeverIdle      == "NeverIdle" \notin broken
=============================================================================
