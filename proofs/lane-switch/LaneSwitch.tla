----------------------------- MODULE LaneSwitch -----------------------------
(* A lane of the traffic is cut in its middle, always at the same place.    *)
(* The map of the zones says who drives the rides on each half, and it      *)
(* changes while they drive. proofs/lane has what happens at a cut with one *)
(* map, and proofs/layout-switch why all zones use a new map from the same  *)
(* tick on.                                                                 *)
(*                                                                          *)
(* Design: with a new map, a zone freezes all its rides on a half that it   *)
(* gave away, and hands them over at once. The zone that has the half now   *)
(* moves nothing there before every zone around it has shown a picture made *)
(* with that map, and before it has all rides that those pictures say are   *)
(* on their way there, whoever they went to first. A ride that comes to a   *)
(* zone that no longer has its half is handed on.                           *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - Apart: two rides are never at the same place.                         *)
(*  - GetsThere: a ride that enters the lane leaves it, and unless a server *)
(*    dies, at the other end.                                               *)
(*                                                                          *)
(* Taken for granted, and checked in handover/: a handover arrives in the   *)
(* end, and only once. So it is one step here, and its answer another.      *)
EXTENDS Naturals, Sequences, FiniteSets, TLC

CONSTANTS
    Zones,
    Rides,          \* those that enter the lane
    New,            \* those that a new server places
    Maps,           \* for each map, the zone of each half
    Last, Cut,      \* the cells are 1..Last, and the first half ends at Cut
    MaxPictures,    \* of one zone, from the oldest that somebody goes by to the newest
    MaxCrashes,
    WaitForAll,     \* a zone moves nothing on a half that it got before all others showed that they use the map
    WaitForRides,   \* nor before it has the rides that were sent
    InOrder,        \* a picture counts only once the one that made its zone forget a ride has come here too
    ShowGone,       \* a zone shows everyone the rides that it handed over, until the next zone shows them
    Quiet           \* no server dies within seconds of a new map

VARIABLES
    at,         \* "new", "on", "way" or "out", for each ride
    by,         \* the zone that drives it
    cell,       \* the cell of its front. It covers the one behind it too
    way,        \* its handover
    map, server, \* of each zone: the map it uses, and its server
    waits,      \* the maps for which it does not have everything yet
    shut,       \* the halves where it moves nothing until then
    gone,       \* the rides that it handed over, until the next zone shows them
    pictures,   \* those of each zone, the oldest that somebody goes by first
    seen,       \* which of them each other zone goes by, 0 for none
    needs,      \* of each other zone, the picture that made it forget such a ride last, 0 for none
    open,       \* the zones that said once that they hear this server
    crashes
vars == <<at, by, cell, way, map, server, waits, shut, gone, pictures, seen, needs, open, crashes>>

All == Rides \cup New
Half(c) == IF c <= Cut THEN 1 ELSE 2
Covers(front) == {front - 1, front}
Has(z, half) == Maps[map[z]][half] = z
Others(z) == Zones \ {z}
Min(set) == CHOOSE one \in set : \A other \in set : one <= other
Max(set) == CHOOSE one \in set : \A other \in set : one >= other
None == [from |-> 0, server |-> 0, to |-> 0, map |-> 0, gift |-> FALSE]

Mine(z) == {r \in All : at[r] = "on" /\ by[r] = z}
Newest(z, other) == pictures[other][seen[z][other]]

Init ==
    /\ at = [r \in All |-> "new"] /\ by = [r \in All |-> 0] /\ cell = [r \in All |-> 1]
    /\ way = [r \in All |-> None]
    /\ map = [z \in Zones |-> 1] /\ server = [z \in Zones |-> 1]
    /\ waits = [z \in Zones |-> {}] /\ shut = [z \in Zones |-> {}] /\ gone = [z \in Zones |-> {}]
    /\ pictures = [z \in Zones |-> <<[map |-> 1, server |-> 1, shows |-> {}, gifts |-> {},
                                      frees |-> {}, needs |-> [y \in Zones |-> 0], hears |-> [y \in Zones |-> 1]]>>]
    /\ seen = [z \in Zones |-> [y \in Zones |-> 1]]
    /\ needs = [z \in Zones |-> [y \in Zones |-> 0]]
    /\ open = [z \in Zones |-> Zones]
    /\ crashes = 0

-----------------------------------------------------------------------------
\* What is in the way of a ride, as far as its zone knows.
InTheWay(z, r) ==
    LET own == {[ride |-> o, front |-> cell[o]] : o \in Mine(z) \ {r}}
        left == {[ride |-> g.ride, front |-> g.front] : g \in {one \in gone[z] : one.ride # r}}
        shown == UNION {Newest(z, y).shows : y \in {y \in Others(z) : seen[z][y] # 0}}
        abroad == {one \in shown : one.ride \notin Mine(z)}
    IN UNION {Covers(one.front) : one \in own \cup left \cup abroad}

Without(z, r) == {g \in gone[z] : g.ride # r}

\* Takes a ride out of the world of z and sends it.
\* A gift is one that did not just cross the cut with the map that counts now: the zone may not wait for it at the cut.
Send(z, rides, to, newMap, gift, front) ==
    /\ at' = [r \in All |-> IF r \in rides THEN "way" ELSE at[r]]
    /\ way' = [r \in All |-> IF r \in rides
                 THEN [from |-> z, server |-> server[z], to |-> to[r], map |-> newMap, gift |-> gift] ELSE way[r]]
    /\ gone' = [gone EXCEPT ![z] = {[g EXCEPT !.gift = @ \/ newMap # map[z]] : g \in {g \in @ : g.ride \notin rides}} \cup
                 {[ride |-> r, front |-> front[r], to |-> to[r], gift |-> gift, taken |-> 0] : r \in rides}]

Enter(z, r) ==
    /\ r \in Rides /\ at[r] = "new"
    /\ Has(z, 1) /\ 1 \notin shut[z] /\ 1 \notin InTheWay(z, r)
    /\ at' = [at EXCEPT ![r] = "on"] /\ by' = [by EXCEPT ![r] = z]
    /\ UNCHANGED <<cell, way, map, server, waits, shut, gone, pictures, seen, needs, open, crashes>>

Drive(z, r) ==
    /\ at[r] = "on" /\ by[r] = z
    /\ LET half == Half(cell[r])
           next == cell[r] + 1
           after == Maps[map[z]][2]
       IN
       /\ Has(z, half) /\ half \notin shut[z]
       /\ IF cell[r] = Last
          THEN at' = [at EXCEPT ![r] = "out"] /\ UNCHANGED <<cell, way, gone>>
          ELSE
          /\ next \notin InTheWay(z, r)
          \* The rear of one just past the cut is before it, and z may not know of it.
          /\ half = 1 /\ next >= Cut => IF after = z THEN 2 \notin shut[z] ELSE after \in open[z]
          /\ cell' = [cell EXCEPT ![r] = next]
          /\ IF half = 1 /\ next > Cut /\ after # z
             THEN Send(z, {r}, [x \in {r} |-> after], map[z], FALSE, cell')
             ELSE UNCHANGED <<at, way, gone>>
    /\ UNCHANGED <<by, map, server, waits, shut, pictures, seen, needs, open, crashes>>

\* It came to a zone that no longer has its half.
HandOn(z, r) ==
    /\ at[r] = "on" /\ by[r] = z /\ ~Has(z, Half(cell[r]))
    /\ Send(z, {r}, [x \in {r} |-> Maps[map[z]][Half(cell[x])]], map[z], TRUE, cell)
    /\ UNCHANGED <<by, cell, map, server, waits, shut, pictures, seen, needs, open, crashes>>

\* Every zone is done with the last map and with all rides that were sent before it, and has heard the server that each other zone has now.
Settled ==
    /\ \A z \in Zones : waits[z] = {} /\ \A y \in Others(z) : map[y] = map[z] /\ y \in open[z]
    /\ \A z \in Zones : \A y \in Others(z) : seen[z][y] # 0 /\ Newest(z, y).server = server[y] /\ Newest(z, y).map = map[y]
    /\ \A z \in Zones : \A g \in gone[z] : ~g.gift /\ way[g.ride].from = z /\ way[g.ride].map = map[z]
    /\ \A r \in All : /\ at[r] = "on" => Has(by[r], Half(cell[r]))
                      /\ at[r] = "way" => way[r].server = server[way[r].from]

Switch(z) ==
    /\ map[z] < Len(Maps)
    /\ Quiet /\ (\A y \in Zones : map[y] <= map[z]) => Settled
    /\ LET new == map[z] + 1
           lost == {h \in {1, 2} : Maps[map[z]][h] = z /\ Maps[new][h] # z}
           got == {h \in {1, 2} : Maps[map[z]][h] # z /\ Maps[new][h] = z}
           rides == {r \in Mine(z) : Half(cell[r]) \in lost}
       IN
       /\ map' = [map EXCEPT ![z] = new]
       /\ waits' = [waits EXCEPT ![z] = IF got = {} THEN @ ELSE @ \cup {new}]
       /\ shut' = [shut EXCEPT ![z] = (@ \cup got) \ lost]
       /\ Send(z, rides, [r \in rides |-> Maps[new][Half(cell[r])]], new, TRUE, cell)
    /\ UNCHANGED <<by, cell, server, pictures, seen, needs, open, crashes>>

\* All rides on the halves that z got with this map are here. Those that others had are in their pictures, whoever they went to first.
\* Those that z gave away itself come back.
Settle(z, m) ==
    /\ m \in waits[z]
    /\ \A y \in Others(z) :
        /\ WaitForAll => seen[z][y] # 0 /\ Newest(z, y).map >= m
        /\ WaitForRides /\ seen[z][y] # 0 => \A g \in Newest(z, y).gifts : Has(z, g.half) => g.ride \in Mine(z)
    /\ WaitForRides => \A g \in gone[z] : ~Has(z, Half(g.front))
    /\ waits' = [waits EXCEPT ![z] = @ \ {m}]
    /\ shut' = [shut EXCEPT ![z] = IF waits[z] = {m} THEN {} ELSE @]
    /\ UNCHANGED <<at, by, cell, way, map, server, gone, pictures, seen, needs, open, crashes>>

Never(z, w) == seen[z][w.from] # 0 /\ Newest(z, w.from).server > w.server

Take(z, r) ==
    /\ at[r] = "way" /\ way[r].to = z
    /\ LET w == way[r] IN
       \/ /\ Never(z, w)
          /\ at' = [at EXCEPT ![r] = "out"]
          /\ UNCHANGED <<by, gone>>
       \/ /\ ~Never(z, w)
          \* It was still elsewhere at a tick that z has not come to yet.
          /\ map[z] >= w.map
          /\ seen[z][w.from] # 0 /\ Newest(z, w.from).server = w.server /\ Newest(z, w.from).hears[z] = server[z]
          /\ at' = [at EXCEPT ![r] = "on"] /\ by' = [by EXCEPT ![r] = z]
          /\ gone' = [gone EXCEPT ![z] = Without(z, r)]
    /\ UNCHANGED <<cell, way, map, server, waits, shut, pictures, seen, needs, open, crashes>>

\* z hears that the next zone has the ride.
Answer(z, g) ==
    /\ g \in gone[z] /\ g.taken = 0
    /\ ~(at[g.ride] = "way" /\ way[g.ride].from = z /\ way[g.ride].to = g.to)
    /\ gone' = [gone EXCEPT ![z] = (@ \ {g}) \cup {[g EXCEPT !.taken = Len(pictures[z]) + 1]}]
    /\ UNCHANGED <<at, by, cell, way, map, server, waits, shut, pictures, seen, needs, open, crashes>>

-----------------------------------------------------------------------------
\* Pictures. Those in between are lost, or come too late to count.

Show(z) ==
    /\ Len(pictures[z]) < MaxPictures
    \* It hands them on in the same tick.
    /\ \A r \in Mine(z) : Has(z, Half(cell[r]))
    /\ LET last == pictures[z][Len(pictures[z])]
           beyond == {[ride |-> r, front |-> cell[r]] : r \in {r \in Mine(z) : cell[r] > Cut}}
           left == {[ride |-> g.ride, front |-> g.front] : g \in {g \in gone[z] : g.front > Cut}}
           now == [map |-> map[z], server |-> server[z],
                   shows |-> beyond \cup (IF ShowGone THEN left ELSE {}),
                   gifts |-> {[ride |-> g.ride, half |-> Half(g.front)] : g \in {g \in gone[z] : g.gift}},
                   \* The rides sent here that their zone need not show any more, as a picture of it made after it heard that is here.
                   frees |-> UNION {{[ride |-> g.ride, of |-> y] : g \in {g \in gone[y] : g.to = z /\ g.taken # 0 /\ seen[z][y] >= g.taken}} : y \in Others(z)},
                   needs |-> needs[z],
                   hears |-> [y \in Zones |-> IF y = z THEN 0 ELSE IF seen[z][y] = 0 THEN last.hears[y] ELSE Newest(z, y).server]]
       IN
       /\ \/ [now EXCEPT !.needs = last.needs] # last
          \/ \E g \in gone[z] : g.taken > Len(pictures[z])
       /\ pictures' = [pictures EXCEPT ![z] = Append(@, now)]
    /\ UNCHANGED <<at, by, cell, way, map, server, waits, shut, gone, seen, needs, open, crashes>>

Below(n, k) == IF n > k THEN n - k ELSE 0

See(z, y, n) ==
    /\ y # z /\ n \in (seen[z][y] + 1)..Len(pictures[y])
    /\ LET one == pictures[y][n]
           now == [seen EXCEPT ![z][y] = n]
           \* Nobody goes by those before this one any more.
           drop == Below(Min({now[x][y] : x \in Others(y)}), 1)
           kept == {g \in gone[z] : ~(g.to = y /\ g.taken # 0 /\ [ride |-> g.ride, of |-> z] \in one.frees)}
           shift(g) == [g EXCEPT !.taken = IF @ = 0 THEN 0 ELSE IF @ > drop THEN @ - drop ELSE 1]
       IN
       /\ InOrder => \A x \in Zones \ {y, z} : one.needs[x] <= seen[z][x]
       /\ seen' = [x \in Zones |-> [now[x] EXCEPT ![y] = Below(@, IF x = y THEN 0 ELSE drop)]]
       /\ pictures' = [x \in Zones |->
            LET list == IF x = y THEN SubSeq(pictures[y], drop + 1, Len(pictures[y])) ELSE pictures[x]
            IN [i \in 1..Len(list) |-> [list[i] EXCEPT !.needs[y] = Below(@, drop)]]]
       /\ gone' = [x \in Zones |-> IF x = z THEN kept ELSE IF x = y THEN {shift(g) : g \in gone[y]} ELSE gone[x]]
       /\ needs' = [x \in Zones |-> [needs[x] EXCEPT ![y] =
            Below(IF x = z /\ kept # gone[z] THEN n ELSE @, drop)]]
       /\ open' = [open EXCEPT ![z] = IF one.hears[z] = server[z] THEN @ \cup {y} ELSE @]
    /\ UNCHANGED <<at, by, cell, way, map, server, waits, shut, crashes>>

-----------------------------------------------------------------------------
\* A new server takes over. By then every zone has come to the tick at which it starts.
Crash(z) ==
    /\ crashes < MaxCrashes
    /\ Quiet => Settled
    /\ crashes' = crashes + 1
    /\ \E m \in map[z]..Len(Maps), placed \in {{}} \cup {{r} : r \in {r \in New : at[r] = "new"}}, front \in 1..Last :
        /\ \A y \in Others(z) : map[y] >= m
        /\ placed = {} => front = 1
        /\ placed # {} => /\ Maps[m][Half(front)] = z
                          /\ front < Cut \/ front >= Cut + 3
        /\ map' = [map EXCEPT ![z] = m]
        /\ at' = [r \in All |-> IF r \in placed THEN "on" ELSE IF r \in Mine(z) THEN "out" ELSE at[r]]
        /\ by' = [r \in All |-> IF r \in placed THEN z ELSE by[r]]
        /\ cell' = [r \in All |-> IF r \in placed THEN front ELSE cell[r]]
    /\ server' = [server EXCEPT ![z] = @ + 1]
    /\ waits' = [waits EXCEPT ![z] = {}] /\ shut' = [shut EXCEPT ![z] = {}] /\ gone' = [gone EXCEPT ![z] = {}]
    /\ seen' = [seen EXCEPT ![z] = [y \in Zones |-> 0]]
    /\ needs' = [needs EXCEPT ![z] = [y \in Zones |-> 0]]
    /\ open' = [open EXCEPT ![z] = {}]
    /\ UNCHANGED <<way, pictures>>

-----------------------------------------------------------------------------
Next ==
    \/ \E z \in Zones, r \in All :
        Enter(z, r) \/ Drive(z, r) \/ HandOn(z, r) \/ Take(z, r)
    \/ \E z \in Zones : Switch(z) \/ Show(z) \/ Crash(z)
    \/ \E z \in Zones, m \in 1..Len(Maps) : Settle(z, m)
    \/ \E z \in Zones : \E g \in gone[z] : Answer(z, g)
    \/ \E z, y \in Zones, n \in 1..MaxPictures : See(z, y, n)

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A z \in Zones, r \in All : WF_vars(Drive(z, r)) /\ WF_vars(HandOn(z, r)) /\ WF_vars(Take(z, r))
    /\ \A z \in Zones : WF_vars(Switch(z)) /\ WF_vars(Show(z)) /\ WF_vars(\E g \in gone[z] : Answer(z, g))
    /\ \A z \in Zones, m \in 1..Len(Maps) : WF_vars(Settle(z, m))
    /\ \A z, y \in Zones : WF_vars(See(z, y, Len(pictures[y])))

-----------------------------------------------------------------------------
TypeOK ==
    /\ \A r \in All : at[r] \in {"new", "on", "way", "out"} /\ cell[r] \in 1..Last
    /\ \A z \in Zones : \A y \in Others(z) : seen[z][y] <= Len(pictures[y])
    /\ \A z \in Zones : waits[z] = {} => shut[z] = {}

\* One on its way from a dead server is nowhere until someone takes it, and one that nobody will take is no more.
There(r) ==
    \/ at[r] = "on"
    \/ at[r] = "way" /\ way[r].server = server[way[r].from] /\ ~Never(way[r].to, way[r])
Apart == \A one, other \in All :
    one # other /\ There(one) /\ There(other) => Covers(cell[one]) \cap Covers(cell[other]) = {}

\* A zone that drives on a half knows every ride there, but for those that have just crossed the cut: they are behind all others.
\* Else it could let someone behind one of them go first at the junction, and neither would ever move again.
KnowsAll == crashes = 0 => \A z \in Zones, r \in All :
    /\ at[r] \in {"on", "way"} /\ Has(z, Half(cell[r])) /\ Half(cell[r]) \notin shut[z]
    /\ \A y \in Others(z) : map[y] = map[z]
    => \/ at[r] = "on" /\ by[r] = z
       \/ /\ at[r] = "way" /\ way[r].to = z /\ ~way[r].gift
          /\ \A m \in way[r].map..map[z] : Maps[m][Half(cell[r])] = z

NoneLost == crashes = 0 => \A r \in All : at[r] = "out" => cell[r] = Last

GetsThere == \A r \in All : (at[r] = "on") ~> (at[r] = "out")

\* It changes nothing which ride is which.
Alike == Permutations(Rides)

-----------------------------------------------------------------------------
\* The scenes, each with the zone of either half.
SecondHalf == <<<<1, 2>>, <<1, 3>>>>
FirstHalf == <<<<1, 3>>, <<2, 3>>>>
Merge == <<<<1, 2>>, <<1, 1>>>>
Split == <<<<1, 1>>, <<1, 2>>>>
Both == <<<<1, 2>>, <<2, 1>>>>
BackAgain == <<<<1, 2>>, <<1, 1>>, <<1, 2>>>>
Through == <<<<1, 2>>, <<1, 3>>, <<1, 2>>>>
OnAndOn == <<<<1, 1>>, <<1, 2>>, <<1, 3>>>>
=============================================================================
