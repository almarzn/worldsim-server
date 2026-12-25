----------------------------- MODULE StateTree ------------------------------
(* How a character changes state when states sit inside each other:         *)
(*                                                                         *)
(*     a                                                                    *)
(*     g:  b                                                                *)
(*         h:  c                                                            *)
(*             d                                                            *)
(*                                                                         *)
(* Any state can be the best of its group, closed, named by a transition,  *)
(* or finished. The groups "g" and "h" have a task of their own or not.    *)
(*                                                                         *)
(* A transition gives the character an errand. It is written on one state, *)
(* leads into others, and is now at one of them. The errand goes on when   *)
(* the end of that state leads further. Several errands can sit inside     *)
(* each other.                                                             *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe". The     *)
(* switches are all TRUE in the design.                                    *)
(*                                                                         *)
(* The design keeps `errands`, as depths of the path. A witness, `sent`,   *)
(* notes the same transitions by the names of the states, from the inputs  *)
(* alone. The promises have their own definitions, further down, and never *)
(* use those of the design. From the design they only read what a universe *)
(* can see: the new path, and the first state that ended.                  *)
(*                                                                         *)
(* proofs/reaction has what the groups do not change: which conditions had *)
(* their turn, and the failures.                                           *)
EXTENDS Naturals, Sequences

CONSTANTS
    Deep,            \* whether "h" is there. FALSE: "c" sits in "g", beside "b"
    Rules,           \* which conditions there are: 1 is on the root, 3 is on "g"
    Carriers,        \* the depths of the states where events can be written, 0 for the root. One
                     \* on a leaf is like one on the group around it
    FollowEvents,    \* an event leads where it says
    FollowResults,   \* a finished state leads where its transition says
    ReplaceFinished, \* a finished state is replaced even when it has no transition
    ChooseBelow,     \* ... under its parent. FALSE: from the root
    LookAbove,       \* ... unless a state above it is beaten, which comes first
    WaitInside,      \* the end of a state waits for an errand that crosses it
    HoldTransitions, \* scores leave the states of an errand alone
    HoldFromOrigin,  \* ... all of them, from the state where it is written
    RecordErrands,   \* the design notes the errands
    ReleaseEmpty,    \* an errand to a group without a task is over when what is inside it finishes
    ReleaseAround,   \* ... also when a sequence inside it is over, and the group it was in goes on
    CloseEmpty,      \* a group with nothing open inside is closed
    ChooseAgain,     \* once an errand is over, the AI chooses again wherever it led
    PassOn,          \* ... or once another errand that keeps the character there is over
    RulesStay,       \* a condition leads nowhere when the state that it is on is about to end
    RulesLetGo,      \* the errand of a condition is over when the condition stops
    RulesHandOver,   \* ... and once the sequence leaves the state that the condition is on, it goes
                     \* on as after an event
    RulesHold        \* scores leave the states of that errand alone too

VARIABLES
    path,            \* the active states below the root, from the top down
    finished,        \* the depths whose end still waits, for an errand that crosses them
    errands,         \* the design: see `Errand`
    sent,            \* the witness: the same, by names
    empty,           \* the groups without a task of their own
    broken           \* the promises that a step has broken

vars == <<path, finished, errands, sent, empty, broken>>

PathTo == IF Deep THEN [a |-> <<"a">>, g |-> <<"g">>, b |-> <<"g", "b">>, h |-> <<"g", "h">>,
                        c |-> <<"g", "h", "c">>, d |-> <<"g", "h", "d">>]
          ELSE [a |-> <<"a">>, g |-> <<"g">>, b |-> <<"g", "b">>, c |-> <<"g", "c">>]
States == DOMAIN PathTo
Groups == IF Deep THEN {"g", "h"} ELSE {"g"}
None   == "none"

Kids(group) == CASE group = "root" -> {"a", "g"} [] group = "g" -> IF Deep THEN {"b", "h"} ELSE {"b", "c"}
                 [] group = "h" -> {"c", "d"} [] OTHER -> {}

\* `why`: 0 for an event or the end of a state, or the number of a condition. `origin`: the depth
\* of the state where it is written. `at`: where it is now. `entered`: the first depth that it led
\* into. Once it is over, the AI chooses again from there down to `at`.
Errand(why, origin, entered, at) == [why |-> why, origin |-> origin, entered |-> entered, at |-> at]

Promises == {"TransitionFollowed", "TransitionKept", "RunningKept", "ResultsCount",
             "InsideFirst", "BetterWins", "NeverEmpty"}

TypeOK ==
    /\ path \in {PathTo[s] : s \in States} \cup {<<>>}
    /\ finished \subseteq DOMAIN path
    /\ \A e \in errands : /\ e.why \in Rules \cup {0} /\ e.origin < e.at /\ e.at \in DOMAIN path
                          /\ e.entered \in 1..(e.at + 1)
    /\ empty \subseteq Groups
    /\ broken \subseteq Promises

Init ==
    /\ path = <<>> /\ finished = {} /\ errands = {} /\ sent = {} /\ broken = {}
    /\ empty \in SUBSET Groups

\* What one step is given. `best` is the best state of each group. `close`: the active one is so
\* close to it that its bonus keeps it. `shut` holds the closed states. `after` is where the
\* transition of the finished state leads.
Bests == {best \in [Groups \cup {"root"} -> States] : \A group \in DOMAIN best : best[group] \in Kids(group)}
Shuts == {{}} \cup {{s} : s \in States} \cup
         IF Deep THEN {{"c", "d"}, {"b", "h"}, {"a", "g"}, {"b", "c", "d"}} ELSE {{"b", "c"}, {"a", "g"}}

End(p)      == IF p = <<>> THEN "root" ELSE p[Len(p)]
Above(p, d) == IF d = 1 THEN "root" ELSE p[d - 1]
Top(p, d)   == SubSeq(p, 1, d)
Least(s)    == CHOOSE x \in s : \A y \in s : x <= y
Min(x, y)   == IF x < y THEN x ELSE y
Active(p, target) == Len(PathTo[target]) <= Len(p) /\ p[Len(PathTo[target])] = target

\* The first depth where two paths differ. Past both of them, when they do not.
Never      == 9
Fork(p, q) == IF p = q THEN Never
              ELSE Least({d \in 1..4 : d > Len(p) \/ d > Len(q) \/ (d <= Len(p) /\ d <= Len(q) /\ p[d] # q[d])})

-----------------------------------------------------------------------------
\* The design

RECURSIVE Open(_, _)
Open(s, shut) ==
    s \notin shut /\ (s \in Groups /\ CloseEmpty => \E k \in Kids(s) : Open(k, shut))

Pick(group, best, shut) ==
    LET open == {s \in Kids(group) : Open(s, shut)}
    IN IF open = {} THEN None ELSE IF best[group] \in open THEN best[group] ELSE CHOOSE s \in open : TRUE

RECURSIVE Descend(_, _)
Descend(p, pick) ==
    IF End(p) \notin Groups \cup {"root"} \/ pick[End(p)] = None THEN p
    ELSE Descend(Append(p, pick[End(p)]), pick)

\* A transition can lead there in the world `w`, see `World`.
Opens(target, w) == \A d \in DOMAIN PathTo[target] : PathTo[target][d] \in w.open

\* The end of the state at this depth waits for an errand.
Crossed(set, d) == WaitInside /\ \E e \in set : e.origin < d /\ d < e.at

\* Scores leave this depth alone.
Protected(set, d) ==
    \E e \in set : /\ (IF HoldFromOrigin THEN e.origin < d ELSE e.entered <= d) /\ d <= e.at
                   /\ IF e.why = 0 THEN HoldTransitions ELSE RulesHold

Led(set) == IF ChooseAgain THEN UNION {e.entered..e.at : e \in set} ELSE {}

\* The first depth where the AI chooses again after an errand, which was `entered`, once the errand
\* has taken over those of others.
Take(entered, others) == IF PassOn THEN Least({entered} \cup others) ELSE entered

Step(to, from, set) == [to |-> to, from |-> from, errands |-> set]

\* An event or a condition leads to a state that is not active.
Jump(p, set, why, origin, target, w) ==
    LET whole == w.way[target]
        from  == Fork(p, whole)
        \* A condition that leads again starts anew.
        kept  == {e \in set : e.at < from /\ ~(why # 0 /\ e.why = why)}
    IN Step(whole, from, kept \cup
            {Errand(why, Min(origin, from - 1),
                    Take(from, Led(set \ kept)), Len(PathTo[target]))})

\* The depth of the state that a condition is on.
Written(why) == IF why = 3 THEN 1 ELSE 0

\* What happens without such a jump. `gone`: the errands whose condition has stopped.
\* `round`: after an event, the end of a state leads back to one where the sequence has been.
Settle(p, ends, set, gone, after, round, close, w) ==
    LET acts   == {f \in ends : ~Crossed(set, f)}
        first  == IF acts = {} THEN Never ELSE Least(acts)
        \* Where the end of a state leads.
        whole  == IF after = None THEN <<>> ELSE w.way[after]
        from   == Min(Fork(p, whole), first)
        \* The end of a state can also lead back to a group around it.
        goal   == IF after = None THEN 0 ELSE Len(PathTo[after])
        goers  == {e \in set : e.at = first \/ (e.at < first /\ (e.at >= from \/ (after # None /\ Active(p, after) /\ e.at >= goal)))}
        origin == Min(from, goal) - 1
        \* The state that the condition is on ends, starts over, or is where the sequence leads.
        leaves(e) == RulesHandOver /\ e.why # 0 /\ Min(from, goal) <= Written(e.why)
        \* Those of events become one, so they are over together.
        plain  == {e \in goers : e.why = 0 \/ leaves(e)}
        rounds == IF \E e \in plain : IF e.why = 0 THEN round \/ after = p[e.at] ELSE after = p[first] THEN plain ELSE {}
        leads  == /\ acts # {} /\ after # None /\ Opens(after, w) /\ FollowResults
                  /\ IF goers = {} THEN after # p[first] ELSE rounds # goers
        \* What the errands that go on take over from those that do not.
        rest   == Led(gone \cup rounds \cup {e \in set \ goers : e.at >= from})
        entered(those) == Take(Least({from, goal + 1} \cup {e.entered : e \in those}), rest)
        moved  == {Errand(e.why, Min(e.origin, origin), entered({e}), goal) : e \in {e \in goers : e.why # 0 /\ ~leaves(e)}}
        events == plain \ rounds
        merged == IF events = {} THEN {}
                  ELSE {Errand(0, Min(Least({e.origin : e \in events}), origin), entered(events), goal)}
        begun  == {Errand(0, origin, entered({}), goal)}
        \* The errands that the end of a state finishes.
        done   == {e \in set : e.at = first \/ (after # None /\ Opens(after, w) /\ e \in rounds)}
        \* An event led to a group without a task, and nothing is left to do inside it: the states
        \* from depth d on have ended.
        idle(d) == {e \in set : /\ e.why = 0 /\ e.at < first
                                /\ \A f \in {e.at} \cup (e.at..(d - 1)) : p[f] \in empty}
        inside(more) == more \cup idle(first) \cup
                        (IF ReleaseAround THEN UNION {idle(e.entered) : e \in {e \in more : e.entered <= e.at}} ELSE {})
        over   == IF acts = {} \/ leads THEN {}
                  ELSE IF ReleaseEmpty THEN inside(inside(done)) ELSE done
        \* The errands that are over if the state at this depth ends: they are there, or inside.
        out(stop)   == over \cup {e \in set : e.at >= stop}
        again(stop) == Led(gone \cup out(stop))
        beaten(stop) == {d \in DOMAIN p : d < Min(first, stop) /\
                            \/ p[d] \notin w.open
                            \/ /\ ~Protected(set \ out(stop), d) /\ p[d] # w.pick[Above(p, d)]
                               /\ ~close \/ d \in again(stop)}
        \* When a state ends, the AI chooses again above it, where the errands inside had led.
        higher(stop) == Least(beaten(stop) \cup {stop})
        start  == IF acts = {} \/ leads THEN Never ELSE first
        stop   == IF LookAbove \/ acts = {} THEN higher(higher(higher(start))) ELSE start
        left   == {[e EXCEPT !.entered = Take(@, {d \in again(stop) : e.origin < d /\ d <= e.at})] :
                       e \in set \ out(stop)}
        choose(d) == Step(Descend(Top(p, d - 1), w.pick), d, {e \in left : e.at < d})
    IN IF stop < start THEN choose(stop)
       ELSE IF acts = {} THEN Step(Descend(p, w.pick), Never, left)
       ELSE IF leads THEN Step(whole, from, {e \in set \ goers : e.at < from} \cup
                                            (IF goers = {} THEN begun ELSE moved \cup merged))
       ELSE IF ReplaceFinished THEN choose(IF ChooseBelow THEN first ELSE 1)
       ELSE Step(p, Never, set)

\* The state is active already: the errand is there from now on.
Attach(p, set, ends, why, origin, target) ==
    LET d == Len(PathTo[target])
    IN IF \/ d \in ends /\ ~Crossed(set, d)
          \/ why = 0 /\ \E e \in set : e.origin < d /\ d <= e.at
          \/ why # 0 /\ \E e \in set : e.why = why
       THEN set
       ELSE set \cup {Errand(why, Min(origin, d - 1), d + 1, d)}

\* Whether a condition can lead to a state that is not active. `new`: it has just started. One that
\* counted already waits for the errands that it would cut. `calm`: the step without it.
MayLead(p, set, calm, ends, why, origin, new, target, w) ==
    LET from == Fork(p, w.way[target])
        stay == {e \in set : \E c \in calm.errands : <<c.why, c.origin, c.at>> = <<e.why, e.origin, e.at>>}
    IN /\ \A e \in stay : e.why # why
       /\ RulesStay => origin < calm.from
       /\ \A e \in stay : e.at >= from => new /\ (e.why = 0 \/ e.why > why)
       \* It does not lead through a state that finishes, unless the end of that state then waits.
       /\ \A f \in ends : f >= from \/ origin < f \/ Crossed({e \in set : e.at < from}, f)

-----------------------------------------------------------------------------
\* The promises, in their own words

CanOpen(s, shut) ==
    /\ s \notin shut
    /\ s = "h" => ~({"c", "d"} \subseteq shut)
    /\ s = "g" => IF Deep THEN "b" \notin shut \/ ("h" \notin shut /\ ~({"c", "d"} \subseteq shut))
                  ELSE ~({"b", "c"} \subseteq shut)

BestOpen(group, best, shut) ==
    IF \E s \in Kids(group) : CanOpen(s, shut)
    THEN CHOOSE s \in Kids(group) : CanOpen(s, shut) /\
            (s = best[group] \/ ~CanOpen(best[group], shut))
    ELSE None

\* The path to a state, with the best states below it.
Whole(target, first) ==
    LET h == <<"g", "h", first["h"]>>
    IN CASE target = "h" -> h
         [] target = "g" -> IF first["g"] = "h" THEN h ELSE <<"g", first["g"]>>
         [] OTHER -> PathTo[target]

\* A closed state is never the best, unless its whole group is closed. Other inputs repeat these.
Fits(best, shut) == \A p \in DOMAIN best :
    IF \E s \in Kids(p) : CanOpen(s, shut) THEN CanOpen(best[p], shut)
    ELSE best[p] = CHOOSE s \in Kids(p) : TRUE

\* What is around the character, worked out once: `open`, `pick` and `way` as the design sees it,
\* `can`, `first` and `whole` as the promises do.
World(best, shut) ==
    LET pick  == [group \in DOMAIN best |-> Pick(group, best, shut)]
        first == [group \in DOMAIN best |-> BestOpen(group, best, shut)]
    IN [open  |-> {s \in States : Open(s, shut)},
        pick  |-> pick,
        way   |-> [s \in States |-> Descend(PathTo[s], pick)],
        can   |-> {s \in States : CanOpen(s, shut)},
        first |-> first,
        whole |-> [s \in States |-> Whole(s, first)]]
Worlds == {World(world[1], world[2]) : world \in {world \in Bests \X Shuts : Fits(world[1], world[2])}}

Reachable(target, w) == \A d \in DOMAIN PathTo[target] : PathTo[target][d] \in w.can

\* The witness. `from` is the state where the transition is written, or "root". `to` is the state
\* that it named last. `first`: the first active
\* state that it entered. Once it is over, the AI chooses again from there down to `to`.
Sent(why, from, to, first) == [why |-> why, from |-> from, to |-> to, first |-> first]
Depth(s)        == IF s = "root" THEN 0 ELSE Len(PathTo[s])
Between(w, d)   == Depth(w.from) < d /\ d < Depth(w.to)
Covers(w, d)    == Depth(w.from) < d /\ d <= Depth(w.to)
Set(p)          == {p[d] : d \in DOMAIN p}
Through(p, n)   == IF n.first = None THEN {} ELSE {s \in Set(p) : Depth(n.first) <= Depth(s) /\ Depth(s) <= Depth(n.to)}
Highest(set)    == IF set = {} THEN None ELSE CHOOSE s \in set : \A x \in set : Depth(s) <= Depth(x)
\* The deepest state around both: the parent of the first one that ends.
Around(name, p, from) == IF Depth(name) < from THEN name ELSE IF from = 1 THEN "root" ELSE p[from - 1]

\* `ends`: the depths that have finished. `jumps`: an event or a condition leads to `to`, which is not active. `stops`: the conditions that
\* have stopped. `next` and `from` are what the universe sees: the new path, and the first depth that
\* ends.
Checks(ends, why, origin, target, jumps, stops, after, round, close, w, next, from) ==
    LET gone   == {n \in sent : n.why \in stops}
        \* An event that names an active state sends the character there too, unless an errand did.
        d0     == Depth(target)
        named  == target # None /\ ~jumps /\ Reachable(target, w) /\ (d0 \notin ends \/ \E n \in sent \ gone : Between(n, d0)) /\
                  IF why = 0 THEN \A n \in sent \ gone : ~Covers(n, d0) ELSE \A n \in sent \ gone : n.why # why
        live   == (sent \ gone) \cup (IF named THEN {Sent(why, IF Depth(origin) < d0 THEN origin ELSE Above(path, d0), target, None)} ELSE {})
        \* The end of a state that a transition crosses waits for the state inside.
        acts   == {f \in ends : \A n \in live : ~Between(n, f)}
        first  == IF acts = {} THEN Never ELSE Least(acts)
        whole  == IF after = None THEN <<>> ELSE w.whole[after]
        \* The errands that the end of a state takes further, or finishes.
        there  == {n \in live : \/ Depth(n.to) = first
                                \/ Depth(n.to) < first /\ after # None
                                   /\ (n.to \notin Set(whole) \/ after \in Set(PathTo[n.to]))}
        \* After an event, a sequence that comes back to a state it has been to is over.
        \* So is one that leaves the state that its condition is on, and then comes back.
        home(n) == IF n.why = 3 THEN "g" ELSE "root"
        inside_home(n) == /\ Depth(home(n)) < Min(first, Fork(path, whole))
                          /\ home(n) = "root" \/ (after # home(n) /\ home(n) \in Set(PathTo[after]))
        plain(n) == n.why = 0 \/ (after # None /\ ~inside_home(n))
        \* Two that meet are one from there on, so they are over together.
        back   == \E n \in there : plain(n) /\ IF n.why = 0 THEN round \/ after = n.to ELSE after = path[first]
        again(n) == plain(n) /\ back
        circle == IF there = {} THEN acts # {} /\ after = path[first] ELSE \A n \in there : again(n)
        leads  == ~jumps /\ acts # {} /\ after # None /\ Reachable(after, w) /\ ~circle
        done   == {n \in live : Depth(n.to) = first \/ (after # None /\ Reachable(after, w) /\ n \in there)}
        \* A group without a task is done when nothing is left to do inside: all that a transition
        \* entered is over, or the state that finished.
        idle(d) == {n \in live : /\ n.why = 0 /\ Depth(n.to) < first
                                 /\ \A f \in {Depth(n.to)} \cup (Depth(n.to)..(d - 1)) : path[f] \in empty}
        top(n) == IF n.first = None THEN first ELSE Depth(n.first)
        inside(more) == more \cup UNION {idle(d) : d \in {first} \cup {top(n) : n \in more}}
        over   == IF jumps \/ leads \/ acts = {} THEN {} ELSE inside(inside(done))
        first_best(d) == w.first[Above(path, d)]
        \* When the state at depth `x` ends, so does what a transition did there or inside. Then
        \* nothing keeps the states above it on its behalf, and the AI chooses again there.
        still(x) == {n \in live \ over : Depth(n.to) < x}
        free(x)  == UNION {Through(path, n) : n \in (gone \cup live) \ still(x)}
        safe(x)  == {d \in DOMAIN path : \E n \in still(x) : Covers(n, d)}
        lost(x)  == {d \in DOMAIN path : \/ path[d] \notin w.can
                                         \/ /\ d \notin safe(x) /\ path[d] # first_best(d)
                                            /\ ~close \/ path[d] \in free(x)}
        next_end(x) == Least({d \in lost(x) : d < x /\ d < first} \cup {x})
        end0   == IF jumps \/ leads \/ acts = {} THEN Never ELSE first
        end1   == next_end(end0)
        end2   == next_end(end1)
        end3   == next_end(end2)
        \* The end of a state, seen from depth `d`: the nearest one below it.
        below(d) == Least({x \in {end0, end1, end2, end3, Never} : x > d})
        kept   == {d \in DOMAIN path : d \in safe(below(d))}
        losers == {d \in DOMAIN path : d \in lost(below(d))}
        \* A better state above the finished one comes before it.
        moves  == jumps \/ (leads /\ \A d \in losers : d >= first)
        goal   == IF jumps THEN target ELSE after
        fork   == Fork(path, w.whole[goal])
        cut    == IF jumps THEN fork ELSE Min(fork, first)
        enters == {next[d] : d \in {d \in DOMAIN next : cut <= d /\ d <= Depth(goal)}}
        goers  == {n \in there : ~again(n)}
        edge   == Min(cut, Depth(goal))
        events == {n \in goers : plain(n)}
        origins == {Depth(Around(n.from, path, edge)) : n \in events}
        \* What had led to the states that stay active, and does not go on.
        dropped == gone \cup {n \in there : again(n)} \cup
                   {n \in live \ (IF jumps THEN {} ELSE there) : Depth(n.to) >= cut \/ (jumps /\ why # 0 /\ n.why = why)}
        stay(set) == {s \in UNION {Through(path, n) : n \in set} : Depth(s) < cut /\ Depth(s) <= Depth(goal)}
        \* The first state where the AI chooses again after the transitions in `set`, which go on.
        top_of(set) == Highest(stay(set \cup dropped) \cup enters)
        joined == Sent(0, CHOOSE s \in {Around(n.from, path, edge) : n \in events} : Depth(s) = Least(origins),
                       goal, top_of(events))
        further(n) == Sent(n.why, Around(n.from, path, edge), goal, top_of({n}))
        \* Where another transition keeps the character, the AI chooses again after that one.
        waits(n) == [n EXCEPT !.first = Highest(({@} \ {None}) \cup {s \in free(from) : Covers(n, Depth(s))})]
    IN [ sent |-> IF ~moves THEN {waits(n) : n \in still(from)}
                  ELSE {n \in live \ (IF jumps THEN {n \in live : why # 0 /\ n.why = why} ELSE there) :
                            Depth(n.to) < cut} \cup
                       IF jumps THEN {Sent(why, Around(origin, path, cut), goal, top_of({}))}
                       ELSE IF there = {}
                            THEN {Sent(0, Around(path[first], path, edge), goal, top_of({}))}
                            ELSE {further(n) : n \in goers \ events} \cup (IF events = {} THEN {} ELSE {joined}),
         broken |->
            \* A transition leads where it says, and to the best states below.
            (IF moves => next = w.whole[goal] THEN {} ELSE {"TransitionFollowed"}) \cup
            \* Scores never end a state on the way of an errand, unless it is closed.
            (IF ~moves /\ from \in kept /\ ~(from \in acts) => path[from] \notin w.can
             THEN {} ELSE {"TransitionKept"}) \cup
            \* A state that still runs does not start over.
            (IF from \in DOMAIN path \ ends /\ from \in DOMAIN next => next[from] # path[from]
             THEN {} ELSE {"RunningKept"}) \cup
            \* A finished state ends at once, unless an event leads elsewhere, or an errand crosses it.
            (IF ~jumps /\ acts # {} => from <= first THEN {} ELSE {"ResultsCount"}) \cup
            (IF ~moves /\ from \in ends \ acts => from \in losers THEN {} ELSE {"InsideFirst"}) \cup
            \* The first state from the root that is closed, or beaten and not protected, is
            \* replaced at once by the best one, unless one above it finished.
            (IF ~moves /\ losers # {} /\ ~(from < Least(losers) /\ from \in acts) =>
                    /\ from = Least(losers)
                    /\ IF first_best(from) = None THEN Len(next) < from
                       ELSE from \in DOMAIN next /\ next[from] = first_best(from)
             THEN {} ELSE {"BetterWins"}) \cup
            \* The character always does something, unless nothing at all is open.
            (IF \/ next # <<>> /\ next[Len(next)] \notin Groups
                \/ next = <<>> /\ w.first["root"] = None
             THEN {} ELSE {"NeverEmpty"}) ]

\* What a step can be told, one at a time. Nothing: `target` is "none".
Nothing == [why |-> 0, origin |-> 0, target |-> None, new |-> FALSE]
\* The transitions that count. Closed targets count for nothing. `new`: the condition has just started.
Told(w) ==
    {t \in [why : Rules \cup {0}, origin : 0..2, target : States, new : BOOLEAN] :
        /\ Reachable(t.target, w)
        /\ IF t.why = 0 THEN t.origin \in Carriers /\ t.origin <= Len(path) /\ ~t.new
           ELSE IF t.why = 3 THEN t.origin = 1 /\ Active(path, "g") /\ PathTo[t.target][1] = "g"
           ELSE t.origin = 0
        /\ Active(path, t.target) => ~t.new}

Next ==
    \* `stops`: the conditions that stop now. `ends`: the depths that have finished. A group without
    \* a task never does.
    \E stops \in SUBSET {e.why : e \in {e \in errands : e.why # 0}},
       ends \in {finished \cup more : more \in SUBSET {d \in DOMAIN path : path[d] \notin empty}},
       w \in Worlds :
    \E told \in Told(w) \cup {Nothing} :
    LET why    == told.why
        target == told.target
        origin == told.origin
        jumps  == target # None /\ ~Active(path, target)
        here   == target # None /\ ~jumps
        opens  == target # None /\ Opens(target, w)
        rest   == IF RulesLetGo THEN {e \in errands : e.why \notin stops} ELSE errands
        gone   == errands \ rest
        set    == IF here /\ opens THEN Attach(path, rest, ends, why, origin, target) ELSE rest
    IN
    /\ why \notin stops
    \* A condition that stops as the character goes elsewhere is like one that stopped before.
    /\ jumps => stops = {}
    /\ jumps /\ why # 0 =>
          LET without == Settle(path, ends, rest, gone, None, FALSE, FALSE, w)
          IN MayLead(path, rest, without, ends, why, origin, told.new, target, w)
    /\ \E after \in IF jumps \/ ends = {} THEN {None} ELSE {s \in States : Reachable(s, w)} \cup {None},
          \* The bonus only counts for a state that is not the best.
          close \in IF jumps \/ \A d \in DOMAIN path : path[d] = w.pick[Above(path, d)] THEN {FALSE} ELSE BOOLEAN :
       \E round \in IF after # None /\ \E e \in set : e.why = 0 THEN BOOLEAN ELSE {FALSE} :
       LET step == IF jumps /\ opens /\ FollowEvents
                   THEN Jump(path, rest, why, origin, target, w)
                   ELSE Settle(path, ends, set, gone, after, round, close, w)
           seen == Checks(ends, why, IF origin = 0 THEN "root" ELSE path[origin], target,
                          jumps, stops, after, round, close, w, step.to, step.from)
       IN
       /\ path' = step.to
       /\ errands' = IF RecordErrands THEN step.errands ELSE {}
       /\ sent' = seen.sent
       /\ broken' = seen.broken
       \* A state that stays active keeps its result.
       /\ finished' = {d \in ends : d < step.from}
       /\ UNCHANGED empty

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TransitionFollowed == "TransitionFollowed" \notin broken
TransitionKept     == "TransitionKept" \notin broken
RunningKept        == "RunningKept" \notin broken
ResultsCount       == "ResultsCount" \notin broken
InsideFirst        == "InsideFirst" \notin broken
BetterWins         == "BetterWins" \notin broken
NeverEmpty         == "NeverEmpty" \notin broken

\* While nothing changes around the character, it settles: with two conditions on the root and two
\* on "g", no state keeps ending and starting. Those on "g" can even lead outside it, which
\* TreeBuilder refuses.

\* One step where the conditions hold and no task ends. `rules`: where each one leads. 1 and 2 are on
\* the root, 3 and 4 on "g".
Quiet(now, new, rules, w) ==
    LET counts(i)  == rules[i] # None /\ Opens(rules[i], w) /\ (i >= 3 => Active(now.path, "g"))
        origin(i)  == IF i >= 3 THEN 1 ELSE 0
        here       == {i \in 1..4 : counts(i) /\ Active(now.path, rules[i])}
        set        == now.errands \cup UNION {Attach(now.path, now.errands, {}, i, origin(i), rules[i]) : i \in here}
        calm       == Settle(now.path, {}, set, {}, None, FALSE, FALSE, w)
        asks       == {i \in 1..4 : counts(i) /\ ~Active(now.path, rules[i]) /\ \A e \in set : e.why # i}
        from(i)    == Fork(now.path, w.way[rules[i]])
        may(i, n)  == MayLead(now.path, set, calm, {}, i, origin(i), n, rules[i], w)
        leading    == {i \in asks : may(i, FALSE) \/
                          (may(i, new) /\ \A j \in asks : j < i => from(j) < from(i))}
        step       == IF leading # {}
                      THEN LET i == Least(leading) IN Jump(now.path, set, i, origin(i), rules[i], w)
                      ELSE calm
    IN [path |-> step.to, errands |-> step.errands]

Settles ==
    finished = {} /\ empty = {} /\ (\A e \in errands : e.why = 0) =>
        \A w \in Worlds :
            \A r1, r2, r3, r4 \in States \cup {None} :
                    LET rules == <<r1, r2, r3, r4>>
                        one   == Quiet([path |-> path, errands |-> errands], TRUE, rules, w)
                        two   == Quiet(one, TRUE, rules, w)
                        three == Quiet(two, FALSE, rules, w)
                        four  == Quiet(three, FALSE, rules, w)
                        five  == Quiet(four, FALSE, rules, w)
                    IN five.path = four.path
=============================================================================
