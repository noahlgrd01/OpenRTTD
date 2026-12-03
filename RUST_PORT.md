# OpenRTTD: Rust port of OpenTTD

OpenRTTD is an unofficial port of [OpenTTD](https://www.openttd.org/) to Rust.
It is derived from OpenTTD (commit `45f3d1b396`, `16.0-beta5-109`, 2026-11-28) and is
distributed under the same licence, the **GNU GPL version 2 only** (see `COPYING.md`).
All original copyrights belong to the OpenTTD developers; see `CREDITS.md`.

## Strategy

The port is progressive ("strangler" approach):

1. The C++ code base stays buildable and playable at every step.
2. Subsystems are rewritten in Rust in `rust/openrttd`, built as a static library by cargo
   (`cmake/Rust.cmake`) and linked into the C++ executable.
3. The C++ functions keep their signatures but forward to Rust through a C ABI
   (`src/rust/rttd_ffi.h` on the C++ side, `ffi` submodules on the Rust side,
   all symbols prefixed `rttd_`).
4. Once every caller of a subsystem lives in Rust, the C++ shim is deleted.
5. Order: core → map/tiles → savegame → simulation (headless/dedicated) → rendering → GUI →
   NewGRF → scripts (Squirrel) → network.

Determinism is a hard requirement: game state code must be bit-identical to the C++ version
(same savegames, network compatibility). C++ signed overflow is treated as wrapping.

## Game object model

Game objects (vehicles, stations, towns, industries, companies, subsidies, ...) live in pools: an index
(`VehicleID`, `TownID`, ...) is saved in savegames and used everywhere, so the index given to a new object
must be the same as in OpenTTD.

- `core::pool::Pool<T>` reproduces the allocation algorithm of the C++ `Pool` exactly (checked against it
  by the "Rust pool" C++ test on 60 000 random operations).
- An object type moves to Rust as a whole: its struct (plain data, `#[repr(C)]` when C++ still reads it),
  its pool, its game logic and its savegame chunk. Until then it stays a C++ pool item.
- `src/rust/rust_pool.h` (`RustPoolItem`) gives a Rust owned pool the interface of a C++ pool item
  (`Get`, `IsValidID`, `Iterate`, `Create`, `CreateAtIndex`, `delete`, cleaning with the other pools), so
  the C++ users compile unchanged while the storage moves; `object_pool_ffi!` generates the Rust side.
- `RustOpaquePool` / `RustOpaquePoolItem` (same header) do the same for objects with C++ members (strings):
  Rust manages the indices and the memory, C++ constructs and destructs its objects in it.
- Objects referring to C++ objects keep the raw index (`u16`/`u32`, with the same invalid value) rather than
  pointers.
- Order matters: simple, mostly self-contained objects first (subsidies, signs, goals, story pages), then
  the central ones (towns, industries, stations, vehicles), which are reached from everywhere.

## Rules

- Every Rust file carries the GPL-2.0-only header and the OpenTTD copyright notice.
- Third-party crates must be GPL-2.0-only compatible; enforced with `cargo deny check licenses`
  (`rust/deny.toml`). Apache-2.0-only, GPL-3 and LGPL-3 crates are **not** allowed.
- Layout of structs shared across the boundary is `#[repr(C)]` and checked by `static_assert`
  on the C++ side.
- Each ported function keeps the C++ unit tests passing and gets Rust unit tests with the same
  expectations.

## Tools

- `rust/target/release/savtool info <file>`: list the chunks of a savegame (any compression).
- `rust/target/release/savtool dump <file> <CHUNK> [index]`: print the decoded fields of a table chunk element.
- `rust/target/release/savtool diff <a> <b> [--ignore ID,ID.field]`: compare two savegames chunk by
  chunk; table chunks are decoded generically and compared field by field.
- `rust/tools/determinism.sh <reference-openttd> <openrttd-openttd> [ticks] [seeds...]`: run the same
  headless games with both binaries and compare the resulting savegames. This is the main safety net
  while game logic moves to Rust.
- `rust/tools/validate.sh <reference-build-dir> <openrttd-build-dir> [workdir]`: everything above plus the
  C++ unit/regression tests and damaged savegames (both builds must fail identically). Run it before
  every commit.
- `rust/tools/tgp_matrix.sh <reference-openttd> <openrttd-openttd> [workdir]`: terrain generation with
  12 combinations of the world generation settings, compared between both builds.
- `rust/tools/ai_game.sh <reference-openttd> <openrttd-openttd> [ticks] [workdir] [seeds...]`: two copies of
  a test AI (`rust/tools/test_ai`: bus lines in the biggest towns, one fed by transfers, with unload and full load orders, an air route, freight train lines between industries and a ship line, growing over time) play
  in both builds; AI logs and savegames must match. This covers companies, stations, vehicles, orders,
  pathfinding and cargo. `CFG_EXTRA` adds settings, e.g. cargodist (`[linkgraph]\ndistribution_pax = 2`);
  `validate.sh` plays manual distribution and cargodist games, and a game starting in 1995 with big airports.
- `rust/tools/gs_objects.sh <reference-openttd> <openrttd-openttd> [workdir]`: a game script creating,
  changing and removing signs, goals, story pages and league tables at random; output and savegames must
  match.
- `rust/tools/crosscompat.sh <writer-openttd> <reader-openttd> <workdir>`: savegame compatibility
  between two builds for every compression format.

The regression tests and the determinism check need a base graphics set; install
[OpenGFX](https://cdn.openttd.org/opengfx-releases/0.6.0/opengfx-0.6.0-all.zip) (GPL-2.0) in
`~/.local/share/openttd/baseset/`.

## Known upstream issues

Found by the comparison tools; they exist in the unmodified OpenTTD code and are kept as is for now
(fixing them would make the reference comparison noisier).

- `BaseConsist::round_trip_time` is not initialised when loading a savegame older than
  `SaveLoadVersion::DepotUnbunching`: two runs of the same binary on `regression/stationlist/test.sav`
  save different values. Some vehicles of new games (aircraft shadows and rotors, ...) also leave it
  uninitialised, so `ai_game.sh` ignores `round_trip_time`.

## Performance

A 1024x1024 game of 100 000 ticks: OpenRTTD about 11.7 s, reference about 12.9 s. The tile loop runs in
Rust (clear and tree tiles without crossing the C ABI); before that, calling Rust for every clear and tree
tile from the C++ loop made the game 17 % slower. Lesson: hot loops must move to Rust as a whole, not tile by
tile. The Rust crate is built with `codegen-units = 1` and fat LTO.

Test AI game with cargodist (seed 3, 100 000 ticks, about 80 vehicles): reference 2.49-2.55 s, OpenRTTD
2.61 s (+3 to 5 %). About 1 % comes from the cargo lists (calls across the C ABI, one allocation per cargo
packet instead of the pool cache of the C++ pool); the rest was already there before them (vehicle helpers
crossing the C ABI per call). Candidates when the vehicle controllers move to Rust as a whole.

After the road vehicle controller moved to Rust (test AI game, seed 3, 100 000 ticks, manual distribution, 4 runs
each): reference 2.43-2.47 s, OpenRTTD 2.57-2.59 s (+5 to 6 %). The controller still calls C++ about ten times
per frame (tile entry, position and viewport updates, pathfinder, road stops); the gap should close as those
move to Rust (map queries, vehicle position hash) and the callbacks disappear.

Fewer calls (road and train controllers): the Rust side skips the callbacks that do nothing for the current
tile (entering a plain road tile, depot release, road stop and leave station checks only on their tiles), merges
the position, inclination and slope speed updates of a step into one callback, reaches the shared fields of a
vehicle by a constant offset instead of a call, and the road vehicle speed limit, acceleration and speed update
are one Rust call. Result on the same game: reference 2.45-2.46 s, OpenRTTD 2.56-2.57 s (+4 to 5 %). The gain is
small: the number of calls across the C ABI is not the main cost. A game without vehicles runs at the same
speed in both builds (0.64-0.67 s), so the rest of the gap is in vehicle, station and cargo handling; gprof (no
perf available) is too coarse to pin it down. Cross-language LTO would remove the call overhead but needs a
clang on the same LLVM as rustc (19 here, rustc uses 23).

Profiled with `perf record` (2026-12-01) on the AI game of seed 11, 100 000 ticks, after the pathfinders moved to
Rust: the hash maps of the Rust YAPF hashed node keys with a plain multiplication, which leaves the low bits (the
ones hashbrown indexes with) almost constant as keys differ in their high bits (tiles); mixing them with a folded
multiplication brought the pathfinders to the cost of the C++ ones. Both builds then take the same time
(reference 2.96-3.00 s, OpenRTTD 2.94-3.01 s). The Rust tile loop is faster than the C++ one; the road vehicle
speed update (C++ gathers the inputs, Rust computes) and the tile slope queries (a call instead of inline C++)
remain slower.

## Building

```
cmake -S . -B build -DCMAKE_BUILD_TYPE=Release
cmake --build build -j
cd rust && cargo test        # Rust unit tests
cd build && ctest            # C++ unit tests and regression (AI / GS) tests
```

## Change log (GPL-2.0 §2a)

| Date       | C++ origin                                     | Rust module               | State                         |
|------------|------------------------------------------------|---------------------------|-------------------------------|
| 2026-11-28 | `src/core/random_func.cpp` (Randomizer, seeds) | `core::random`            | Ported, C++ forwards to Rust  |
| 2026-11-28 | `src/core/math_func.cpp`                       | `core::math`              | Ported, C++ forwards to Rust  |
| 2026-11-28 | `src/core/geometry_func.cpp` (maxdim, BoundingRect) | `core::geometry`     | Ported (ResolveRTL stays C++) |
| 2026-11-28 | `src/map.cpp`, `src/map_func.h` (storage, sizes, distances) | `map`            | Map storage owned by Rust (`rttd_map`); C++ inline accessors read it directly. `GetClosestWaterDistance`, `CountLandTiles` stay C++ |
| 2026-11-28 | `src/saveload/saveload.cpp` (LZO filters)      | `saveload::lzo`           | New LZO1X codec in Rust; liblzo no longer used for savegames |
| 2026-11-28 | `src/saveload/saveload.cpp` (zlib/LZMA filters) | `saveload::compression`  | C++ filters drive Rust codecs (flate2, liblzma) |
| 2026-11-28 | `src/saveload/map_sl.cpp` (MAPT…MAP8 layer chunks) | `saveload::map_chunks` | Encoding/decoding in Rust, including old formats; the C++ handler only moves bytes |
| 2026-11-29 | `src/tile_map.cpp`, `src/tile_map.h`, `src/water_map.h` (slopes, heights, tile/owner/tropic/water class accessors) | `map::tile` | Slope and height functions forward to Rust; inline accessors also available in Rust |
| 2026-11-29 | `src/clear_map.h`, `src/clear_cmd.cpp` (tile loop: grass, snow, desert, fields and fences) | `map::clear` | `TileLoop_Clear` forwards to Rust (ambient sound, snow line and dirty marking through callbacks) |
| 2026-11-29 | `src/landscape.cpp` (`RunTileLoop`) | `map::tileloop` | Tile order (LFSR) in Rust; clear and tree tiles handled in Rust, other tile types through their C++ `tile_loop_proc` |
| 2026-11-29 | `src/strgen/strgen.cpp`, `src/strgen/strgen_base.cpp`, `src/table/strgen_tables.h` (string compiler) | `strgen`, `bin/strgen` | Build tool replaced by the Rust binary (C++ `strgen.cpp` removed; `strgen_base.cpp` stays for game script translations). `table/strings.h` and the 66 `.lng` language packs are byte-identical, as are warnings, errors and the `-export-*` outputs |
| 2026-11-29 | `src/settingsgen/settingsgen.cpp`, `src/ini_load.cpp` (INI parser), `StrMakeValid`/`StrTrimView`/UTF-8 decoding | `bin/settingsgen`, `ini`, `string` | Build tool replaced by the Rust binary (C++ source removed); output byte-identical (settings.h, 237 837 bytes, plus edge cases) |
| 2026-11-29 | `src/townname.cpp` (the 21 town name generators), `src/table/townname.h` (tables) | `townname` | Generators in Rust; tables generated by `rust/tools/gen_townname_tables.py` (the C++ table stays for the old TTD savegame loader). Checked identical on 4.2 million names before removing the C++ generators |
| 2026-11-29 | `src/tree_map.h`, `src/tree_cmd.cpp` (tile loop: ground under trees, growth, spreading, death; `CanPlantTreesOnTile`) | `map::trees` | `TileLoop_Trees` forwards to Rust; sounds, shore flooding and `MakeShore` through callbacks |
| 2026-11-29 | `src/station_cmd.cpp` (core of `UpdateStationRating`) | `station::rating` | Cargo rating and random loss of waiting cargo in Rust; NewGRF callback, cheat and cargo truncation stay C++ |
| 2026-11-29 | `src/roadveh_cmd.cpp` (`RoadVehFindCloseTo` selection, new/sliding direction, `UpdateDeltaXY`, `GetCurrentMaxSpeed`, `RoadZPosAffectSpeed`) | `vehicle::road` | Road vehicle movement helpers in Rust; C++ collects the nearby vehicles and the parts of the consist |
| 2026-11-29 | `src/airport.cpp` (`RotateAirportMovingData`), `src/vehicle.cpp` (`GetDirectionTowards`), `src/aircraft_cmd.cpp` (speed limits, glide slope, braking and nudge steps of `AircraftController`) | `vehicle::airport` | Aircraft movement on airports in Rust; the state machine stays C++ |
| 2026-11-30 | `src/cargopacket.cpp`, `src/cargopacket.h` (pool and `CargoPacket` logic) | `objects::cargopacket` | Cargo packets stored in Rust (typed pool); split, merge, reduce, feeder share, distance, mergeability and invalidation in Rust. The cargo lists stay C++ for now |
| 2026-11-30 | `src/cargopacket.cpp`, `src/cargopacket.h` (`VehicleCargoList`, `StationCargoList`), `src/cargoaction.cpp` (removed) | `objects::cargolist` | Cargo lists of vehicles and stations and the cargo actions (load, reserve, unload, transfer, deliver, return, shift, truncate, reroute, stage) in Rust; payments, link graph flows and random numbers through C++ callbacks. Saveload goes through temporary C++ lists until the pointers are fixed. Checked with manual distribution and cargodist AI games |
| 2026-11-30 | `src/economy.cpp` (`LoadUnloadVehicle`, `GetLoadAmount`, `UpdateLoadUnloadTicks`) | `station::loading` | Unloading and loading of one vehicle part (refusal of cargo the station no longer accepts, transfers, reservations, full-load bookkeeping) and the end of a loading round (wait time with the train overhang, stop loading, loading finished, link refresh) in Rust. The loop over the parts, refitting, goods entry statistics and NewGRF callbacks and triggers stay in C++ and call in here in the original order |
| 2026-11-30 | `src/economy.cpp` (`ReserveConsist`, `IterateVehicleParts` and the refit actions of `HandleStationRefit`) | `station::loading` | Cargo reservation for a consist and the empty check, capacity bookkeeping, return and reservation steps of the station refit, walking articulated parts, multiheaded engines and aircraft shadows from a snapshot of the consist. The refit command and the choice of the auto-refit cargo stay in C++ |
| 2026-11-30 | `src/aircraft_cmd.cpp` (`AirportMove`, `AirportSetBlocks`, `AirportHasBlock`, `AirportClearBlock`, `FreeTerminal`, `AirportFindFreeTerminal`, `AirportFindFreeHelipad`, landing runway choice), `src/airport.cpp` | `vehicle::fta` | The airport state machines and the movement of aircraft through them in Rust: next position, block reservation and release, terminal groups, helipads and landing runways. The state handlers stay in C++. Checked against copies of the original code on all airport types |
| 2026-11-30 | `src/vehicle_base.h`, `src/roadveh.h` (position, speed, direction, progress; road vehicle state, frame, overtaking and counters) | `vehicle::motion` | The motion fields of vehicles move to `#[repr(C)]` structures that `Vehicle` and `RoadVehicle` inherit (`src/rust/rttd_motion.h`): C++ keeps using them by name, the Rust controllers read and write them in place |
| 2026-11-30 | `src/roadveh_cmd.cpp` (`IndividualRoadVehicleController`) | `vehicle::road_controller` | The road vehicle controller in Rust: one frame of the drive data, entering the next tile, turning around (with the tram corners), wormholes, overtaking timeouts, slowing down in curves. It works on the shared motion fields; the pathfinder, following parts, road stops, tile entry, cache and viewport updates are C++ callbacks. Trams are not covered by the comparison games (the base set has none) |
| 2026-11-30 | `src/roadveh_cmd.cpp` (movement loop of `RoadVehController`) | `vehicle::road_controller` | Advancing all parts of a road vehicle by its speed, stopping when blocked, the train crash check between steps and the progress kept for the next tick in Rust |
| 2026-11-30 | `src/train_cmd.cpp` (`TrainController`), `src/train.h` (track, wait counter) | `vehicle::train_controller`, `vehicle::motion` | The train controller in Rust on shared motion fields: every part one step, staying in or entering tiles, wagons following the part before them (including the connecting track when a part is two tiles ahead), tunnels and bridges, turning, the end of the line and reversing. Track status and compatibility, signals, reservations, stations, tile entry, cache and viewport updates are C++ callbacks. Signals and path reservation are not covered by the comparison games (the test AI builds single lines without signals) |
| 2026-11-30 | `src/ship_cmd.cpp` (movement part of `ShipController`), `src/ship.h` (state, rotation) | `vehicle::ship_controller`, `vehicle::motion` | The ship movement in Rust on shared motion fields: turning on the spot, locks, advancing by the speed, entering tiles, choosing the next track, stopping to turn and bridges. The pathfinder, docks, buoys, depots, tile entry and viewports are C++ callbacks. The test AI now builds a passenger ship line |
| 2026-12-01 | `src/vehicle.cpp` (`_vehicle_tile_hash`, `UpdateVehicleTileHash`, `ResetVehicleHash`, the `VehiclesOnTile` and `VehiclesNearTileXY` scans), `src/vehicle_base.h` (hash links) | `vehicle::tile_hash` | The tile location hash of vehicles is owned by Rust: links by vehicle index with the same list order as C++; exported as `rttd_vehicle_tile_hash` so the C++ iterators read it inline, and walked directly by the Rust controllers. The viewport hash stays C++ |
| 2026-12-01 | `src/roadveh_cmd.cpp` (`RoadVehFindCloseTo`) | `vehicle::road_controller`, `vehicle::road` | The blocking search of road vehicles scans the Rust tile hash itself (vehicle type, depot state and chain read in place); the C++ candidate collection and the unused controller callbacks are removed |
| 2026-12-01 | `src/pathfinder/water_regions.cpp`, `src/pathfinder/follow_track.hpp` (`CFollowTrackWater`), `GetTileTrackStatus` for ships (`src/water_cmd.cpp`, `src/station_cmd.cpp`, `src/rail_cmd.cpp`, `src/tunnelbridge_cmd.cpp`), `src/bridge_map.cpp`, `src/tunnel_map.cpp` (other ends) | `pathfinder::water_regions`, `pathfinder::water`, `pathfinder::track` | Water regions (patch labelling, edge traversability, neighbours through edges and aqueducts) in Rust, reading the map directly; checked equal to the C++ version on every region of 12 generated maps and late in AI games. The C++ functions forward to Rust |
| 2026-12-01 | `src/pathfinder/yapf/yapf_base.hpp`, `nodelist.hpp`, `src/misc/binaryheap.hpp` (YAPF core), `src/pathfinder/yapf/yapf_ship.cpp`, `yapf_ship_regions.cpp` (removed), `yapf_node_ship.hpp` (removed) | `pathfinder::yapf`, `pathfinder::yapf_ship` | The A* core of YAPF (same binary heap, so nodes of equal estimate are expanded in the same order) and the ship pathfinder (high level search over water region patches, then over tiles and trackdirs, lost ships, reversing) in Rust. Station tests, ships on docking tiles and random numbers are C++ callbacks. Compared with the C++ version on more than 15 000 calls in AI games (including 1 367 lost ship paths), with the same random number state afterwards |
| 2026-12-01 | `src/pathfinder/yapf/yapf_road.cpp`, `yapf_node_road.hpp` (removed), `src/pathfinder/follow_track.hpp` (`CFollowTrackRoad`), `GetTileTrackStatus` for roads (`src/road_cmd.cpp`, `src/station_cmd.cpp`), `GetTrackdirBitsForRoad`, road map accessors (`src/road_map.h`, road stops of `src/station_map.h`) | `pathfinder::yapf_road`, `pathfinder::road` | The road vehicle pathfinder (segment costs, destinations, nearest depot) and the road track follower in Rust, reading the map directly. Road stop occupancy and tile heights are C++ callbacks; the trimming of the path cache near stations stays C++. Compared with the C++ version on about 130 000 calls in AI games. Trams are not covered by the comparison (no tram in the base vehicles) |
| 2026-12-01 | `src/pathfinder/yapf/yapf_rail.cpp`, `yapf_costrail.hpp`, `yapf_destrail.hpp`, `yapf_node_rail.hpp` (removed), segment cache of `yapf_costcache.hpp`, `src/pathfinder/follow_track.hpp` (`CFollowTrackRail` and variants), rail, signal and reservation accessors (`src/rail_map.h`, `GetReservedTrackbits`), platform lengths | `pathfinder::yapf_rail`, `pathfinder::rail` | The train pathfinder in Rust: segment costs (curves, double slips, slopes, signals and look-ahead, reservations, stations, platform lengths, speeds), the global segment cache, tile/station/waypoint, any depot and safe tile searches, and the path reservation driven through C++ callbacks (`TryReserveRailTrack`, platform and signal changes, NewGRF triggers, safe waiting positions of `pbs.cpp`). Compared with the C++ version call by call in AI games; the test AI now builds two-platform stations joined by junctions, entry path signals and two trains per line, so choices and reservations are exercised |
| 2026-12-01 | `src/pathfinder/yapf/yapf_river_builder.cpp` (search of the course), `src/pathfinder/yapf/yapf.hpp`, `yapf_base.hpp`, `nodelist.hpp`, `yapf_node.hpp`, `yapf_type.hpp`, `yapf_common.hpp`, `yapf_costbase.hpp`, `yapf_costcache.hpp`, `src/misc/binaryheap.hpp`, `src/misc/hashtable.hpp`, `src/misc/dbg_helpers.*` (all removed) | `pathfinder::yapf_river` | The course of rivers is searched in Rust (whether a river flows down and the random costs are C++ callbacks; building the river stays C++). With it, all YAPF searches are in Rust and the C++ YAPF core is removed. Maps with many rivers are identical in the three climates. The C++ track follower stays for `pbs.cpp` and `train_cmd.cpp` |
| 2026-12-02 | `src/signal.cpp` (signal block updates and buffer), `src/pbs.cpp` (`TryReserveRailTrack`, `UnreserveRailTrack`, `SetRailStationPlatformReservation`, `FollowReservation`, `IsSafeWaitingPosition`, `IsWaitingPositionFree`), platform reservation of the train pathfinder | `rail::signal`, `rail::pbs` | Signal blocks are explored and their signals set in Rust, reading trains from the Rust tile hash and writing the signal states into the map; reservations of tracks, depots, crossings, platforms and tunnels/bridges, following reservations and the safe and free waiting positions too. Finding the train owning a reservation, level crossing updates, NewGRF station triggers and redraws stay C++ callbacks; the train pathfinder now reserves without going through C++. The test AI's second company uses entry and exit presignals so presignal logic is compared too |
| 2026-12-02 | `src/order_cmd.cpp` (`ProcessOrders`, `UpdateOrderDest`, `ProcessConditionalOrder`, `Order::Equals`, `ShouldStopAtStation`, `CanLoadOrUnload`, `CanLeaveWithCargo`), order indices of `src/vehicle_base.h` (`IncrementImplicitOrderIndex`, `IncrementRealOrderIndex`, `UpdateRealOrderIndex`) | `order` | Order processing in Rust on a view of the vehicle's order state (current order, indices, destination, last station) and of its order list (`Order` has the same layout in both languages): via destinations, implicit/real order index handling, service and nearest depot orders, conditional orders and the destination tiles. Order lists, timetables, depot searches, the condition variables and the aircraft specifics stay C++ callbacks. The test AI now adds conditional orders (load, reliability, age, needs service, unconditional), service-if-needed and nearest depot orders and a via order to some lines |
| 2026-12-02 | `src/timetable_cmd.cpp` (`UpdateVehicleTimetable`) | `order::timetable` | Measuring travel and waiting times, starting the timetable, autofill and the lateness counter in Rust; changing a timetable entry (`ChangeTimetable`, shared vehicles and durations of the order list) and redraws stay C++ callbacks. The script API cannot set timetables, so besides the AI games the C++ version was compared with the Rust one on every call of a game with perturbed states (timetable started or not, autofill, preserved waiting times, start date, lateness, fully timetabled orders): about 330000 comparisons, all identical |
| 2026-12-02 | `src/vehicle.cpp` (`DeleteUnreachedImplicitOrders`, order part of `BeginLoading`, `LeaveStation`, `HandleLoading`) | `order::stop` | The order handling of a vehicle stopping at a station in Rust: loading orders of scheduled stops, implicit orders of unscheduled ones (skipping, deleting, inserting, suppression), leaving the station (last loading station and tick, leave station order) and finishing the loading. Inserting and deleting orders, cargo payment and reservations, link refresh, statistics, NewGRF triggers, sounds and redraws stay C++ callbacks. The AI games cover scheduled stops, inserting and deleting implicit orders and their suppression; jumping to an implicit order found later in the list is not covered |
| 2026-12-02 | `src/linkgraph/demands.cpp`, `mcf.cpp`, `flowmapper.cpp` (removed), `Path` of `linkgraphjob.cpp`, the flow statistic operations used by them (`FlowStat::ChangeShare`, `ReleaseShare`, `ScaleToMonthly`, `FlowStatMap::AddFlow`, `PassOnFlow`, `FinalizeLocalConsumption`) | `linkgraph::job`, `linkgraph::flowstat` | The calculation of a cargodist link graph job in Rust: symmetric and asymmetric demands, both passes of the multi-commodity flow solver (Dijkstra by distance and by capacity, path arena, cycle elimination) and the flow mapper, on a flat copy of the job's graph; C++ still copies the graph, runs the job in its thread, writes the planned edge flows and flow statistics back and merges them into the stations when the job is joined. Compared with the C++ version on every job of cargodist AI games and on 400 random graphs of up to 80 nodes with random settings (172000 flow statistics, cycle elimination and second pass exercised): all identical |
| 2026-12-02 | `src/linkgraph/refresh.cpp` (`LinkRefresher` except `RefreshStats`), `OrderList::GetNextDecisionNode` | `linkgraph::refresh`, `order::next_decision_node` | Predicting the next stops of a vehicle from its orders (decision nodes, conditional branches on copies of the capacity tracking, seen hops), the capacities after explicit and automatic refits and their reset, in Rust; the capacity of a part after a refit (`DetermineCapacity`) and refreshing the statistics of one link (`IncreaseStats`) stay C++ callbacks. Compared call by call with the C++ version in AI games (the sequence of refreshed links and capacities): an automatic refit order added to the test AI's ship and small airport lines exposed a missed restore of the refresher state after each cargo, fixed before the commit. Resetting the capacities after a refit is not reached by the test AI |
| 2026-12-02 | `src/linkgraph/linkgraph.cpp` (nodes and edges of `LinkGraph`, `AddNode`, `RemoveNode`, `AddEdge`, `UpdateEdge`, `RemoveEdge`, `BaseEdge::Update`, `Compress`, `Merge`, `ShiftDates`, `Init`) | `linkgraph::graph` | The link graph storage is in Rust: a `LinkGraph` owns a Rust graph, `BaseNode` and `BaseEdge` keep their layout and are references into it (the node's edges through `Edges()`), so the job, the GUI, the stale link check and the savegame code read and write them in place; all structural operations run in Rust. `DeleteStaleLinks` visits the edges by index, as refreshing links may insert edges meanwhile (iterating the vector was undefined behaviour in that case). Compared with the C++ operations on 120000 random operations (including node removal, merging, compression of large capacities and copies), and in cargodist AI games whose savegames contain the graphs. Loading pre-vector savegames (edge matrices) is not covered by a test savegame |
| 2026-12-02 | `FlowStat` and `FlowStatMap` (`src/station_base.h`, `src/station_cmd.cpp`), the flow handover of the link graph job | `station::flows` | The planned flows of the stations are stored and computed in Rust: shares, changes, restriction and release, scaling, invalidation, the random next hop choices (on the game random generator) and the per-origin maps. C++ keeps handles: a `FlowStatMap` owns a Rust map, a `FlowStat` is a stable reference into it, shares are seen as a span of `{first, second}` (`FlowStatCopy` for a modified copy); the job hands its planned flows over without copying and the end of job merge works on these primitives. Compared with the C++ version on 900000 random operations including the random generator state, and in cargodist AI games. The fuzzing showed that the C++ `GetVia` reads past the end when the unrestricted limit matches no key (as can follow `ChangeShare` releasing on the old shares); such states are not compared |
| 2026-12-02 | `src/town_cmd.cpp` (`GrowTown`, `GrowTownAtRoad`, `GrowTownInTile`, `CanFollowRoad`, `GrowTownWithBridge`, `GrowTownWithTunnel`, `CanRoadContinueIntoNextTile`, `GrowTownWithExtraHouse`, `GetTownRoadGridElement`, `IsRoadAllowedHere`, `IsNeighbourRoadTile`, `LevelTownLand`, `TownCanGrowRoad`, `GenRandomRoadBits`, `GetTownRoadBits`), `CleanUpRoadBits` for towns | `town::growth` | Town growth in Rust: finding a road near the centre, walking the roads, the original, better roads and grid layouts, extending roads, bridges over water, rails and one-way roads, tunnels, levelling land and choosing house spots, with the random draws in the original order. The commands (roads, bridges, tunnels, terraforming, clearing), building a house, foundations, water and road type flags are C++ callbacks. Compared by the map generation and long game determinism checks and by 100000 tick games with fast growth for each town layout (original, 2x2 and 3x3 grids, random) |
| 2026-12-02 | `src/town_cmd.cpp` (`TryBuildTownHouse`, `GetTownRadiusGroup`, `CanBuildHouseHere`, `CheckBuildHouseSameZ`, `CheckFree2x2Area`, `TownLayoutAllowsHouseHere`, `TownLayoutAllows2x2HouseHere`, `CheckTownBuild2House`, `CheckTownBuild2x2House`, `RoadTypesAllowHouseHere`) | `town::houses` | House placement in Rust: the town zone of a tile, the houses allowed by zone, climate (snow line), year, history and the one-per-town buildings, the choice by probability and the footprints of 2x1, 1x2 and 2x2 houses with the grid layouts. House specs, building counters, the NewGRF construction callback and building the house are C++ callbacks. Compared by the validation and by 100000 tick arctic games with fast growth for each town layout |
| 2026-12-02 | `src/town_cmd.cpp` (`TownTickHandler`, `UpdateTownGrowCounter`, `GetNormalGrowthRate`, `UpdateTownGrowthRate`, `UpdateTownGrowth`, `UpdateTownRating`, `CountActiveStations`) | `town::rates` | The growth counter and rate of towns (active stations, funding, larger towns, growth speed setting, number of houses), whether a town grows (cargo goals, custom growth, unserviced towns) and the monthly company ratings in Rust on the town fields in place. The stations near a town, the cargo goals, the companies, growing and redraws are C++ callbacks. Compared by the validation, AI games and 100000 tick games with growth disabled and with larger towns |
| 2026-12-02 | `src/industry_cmd.cpp` (`GenerateIndustries`, `GetScaledProbabilities`, `PlaceIndustry`, `PlaceInitialIndustry`, `IndustryBuildData` and `IndustryTypeBuildData::GetIndustryTypeData`, the industry part of the daily economy loop) | `industry::build` | The industries of a new map (forced types, land and water proportions, weighted random types, placement tries), the planning of new industries during the game (target counts, waiting times, forced missing types, the monthly increase of the wanted number) and the daily choice between building an industry and changing a production, in Rust on `_industry_builder` in place. The probabilities of the types (specs, NewGRF callbacks), creating an industry at a tile, its advertisement and production changes are C++ callbacks. Compared by the validation and by 100000 tick tropic games with minimal, very low, high and custom (300) industry densities |
| 2026-12-02 | `src/industry_cmd.cpp` (`ChangeIndustryProduction`) | `industry::production` | Industry production changes in Rust: the results of the NewGRF production change callbacks (halving, doubling, dividing and multiplying, increments, set level, closure), the original economy (random doubling or halving by the transported part), the smooth economy (per cargo random changes and closure at the lowest rate, passenger clamps of oil rigs), the control flags, abandoned processing industries and the closure protection. The NewGRF callback, the produced cargo slots, recomputing the multipliers and the news are C++ callbacks. Compared by the validation and by 300000 tick games in the original, smooth and frozen economies with a high industry density |
| 2026-12-02 | `src/station_cmd.cpp` (`OnTick_Station` loop body, `StationHandleSmallTick`, `UpdateStationRating`, `TruncateCargo`, `byte_inc_sat`) | `station::tick` | The periodic handling of stations in Rust: the rating cycle, the rating of each cargo (cheat, NewGRF callback result, statue, removal of cargo not picked up for a long time, random losses and truncation punishing the source stations), the daily rating and waiting averages and the dispatch of the weekly stale link removal and of the big tick. Rust works on the C++ `GoodsEntry` in place (same layout, checked by static assertions). The NewGRF rating callback, the history storage, the big tick, stale links, animations and redraws are C++ callbacks. Compared by the validation, AI games with and without cargodist and without selective goods, and a 150000 tick game |
| 2026-12-02 | `src/station_cmd.cpp` (`MoveGoodsToStation`, `CanMoveGoodsToStation`, `UpdateStationWaiting`, `IncreaseStats`, `DeleteStaleLinks`, `RerouteCargo`) | `station::links` | The split of produced cargo over the stations around by company and station ratings (exclusivity, selective goods, bus and truck stops, rounding leftovers to the best rated), new cargo at a station (fractions, next hop from the flows, supply of the link graph node), the creation and merging of link graphs when links are used, the weekly check of stale links (vehicles refreshing their links first, flows deleted or restricted, cargo rerouted, compression) and rerouting cargo, in Rust. The link graph pool and schedule, order lists, the link refresher, cargo packet creation, the cargo in loading vehicles, NewGRF triggers and redraws are C++ callbacks. Compared by the validation and AI games with and without cargodist up to 100000 ticks, where merges, stale link removals and refreshes happen; the restriction and release of links (no loading orders) are not reached by the test AI |
| 2026-12-03 | `src/linkgraph/linkgraphjob.cpp` (merge of `LinkGraphJob::~LinkGraphJob`, `EraseFlows`) | `station::links` | The merge of the planned flows of a finished link graph job into the stations in Rust: flows of deleted or renumbered stations dropped, flows over removed links deleted (with the old flows of their origins) or restricted, old flows swapped with the new ones or invalidated (rerouted with manual distribution), new origins added and empty data freed. C++ passes the job nodes, edge flows and flow maps. Compared by the validation and AI games with cargodist up to 100000 ticks, also with the shortest recalculation interval, where swaps, invalidations and removed links happen; deleted stations, restricted links and manual distribution are not reached |
| 2026-12-03 | `src/station_cmd.cpp` (`StationHandleBigTick`, `TriggerWatchedCargoCallbacks` cargo mask, `UpdateStationAcceptance`, `GetAcceptanceMask`) | `station::tick` | The big tick of stations (deletion of unused stations after 8 big ticks, the watched cargo mask, its reset) and the acceptance update (facilities able to accept passengers or other cargo, the acceptance flag of the goods, the demand of the link graph node, the accepted and rejected cargo) in Rust. The acceptance of the catchment tiles, deleting the station, the house callbacks, news and redraws are C++ callbacks. Compared by the validation, AI games with and without cargodist and a 60000 tick game with the original catchment |
| 2026-11-29 | `src/aircraft_cmd.cpp` (`GetTileHeightBelowAircraft`, `GetAircraftFlightLevelBounds`, `GetAircraftHoldMaxAltitude`, `GetAircraftFlightLevel`) | `vehicle::aircraft` | Flight levels of aircraft and flying disaster vehicles in Rust |
| 2026-11-29 | `src/ground_vehicle.cpp` (`GetAcceleration`), `src/ground_vehicle.hpp` (`DoUpdateSpeed`), `src/aircraft_cmd.cpp` (`UpdateAircraftSpeed`) | `vehicle::physics` | Speed and acceleration of road vehicles, trains and aircraft in Rust; checked with AI games (5 seeds x 60 000 ticks) and 200 000 random inputs for all branches (trains, maglev) |
| 2026-11-29 | `src/economy.cpp` (`GetTransportedGoodsIncome` formula) | `economy::income` | Income of deliveries in Rust (saturating like `Money`); the NewGRF profit callback stays C++. Checked on 241 920 combinations and in the AI games |
| 2026-11-29 | Pools of stations (and waypoints), vehicles (all types), road stops, order lists, order backups, cargo payments, companies, engines, NewGRF persistent storage, link graphs and link graph jobs | `objects::opaque` | Indices and memory managed by Rust; items of one pool may have different sizes (derived classes), pool iterators (`IterateWrapper`, filtered) provided by `RustOpaquePool`. Only the cargo packet and sprite group pools remain C++ |
| 2026-11-29 | `src/town.h`, `src/industry.h`, `src/object_base.h`, `src/depot_base.h`, `src/group.h` (pools of towns, industries, objects, depots, groups) | `objects::opaque` | Indices and memory managed by Rust; lookups read a view of the Rust pool inline (no call). Logic still C++. Converted with `rust/tools/move_pool_to_rust.py` |
| 2026-11-29 | `src/signs_base.h`, `src/goal_base.h`, `src/story_base.h`, `src/league_base.h` (pools of signs, goals, story pages and elements, league tables and elements) | `objects::opaque` | Indices and memory managed by Rust (`RustOpaquePool`); logic still C++ |
| 2026-11-29 | `src/subsidy_base.h`, `src/subsidy.cpp` (subsidy pool) | `objects::subsidy` | Storage owned by Rust through `RustPoolItem`; duplicate check, lookup by source and monthly countdown in Rust; creation and awarding (towns, industries, news, script events) still C++ |
| 2026-11-29 | `src/core/pool_type.hpp`, `src/core/pool_func.hpp` (pool allocation) | `core::pool` | Rust pool for objects moving to Rust; same allocation order as C++ (tested) |
| 2026-11-29 | `src/heightmap.cpp` (`FixSlopes`), `src/water_cmd.cpp` (`ConvertGroundTilesIntoWaterTiles`), `src/landscape.cpp` (`CalculateCoverageLine`, desert/rainforest zones of `CreateDesertOrRainForest`) | `landscape::generate` | C++ forwards to Rust; checked with both land generators, all climates and extreme snow/desert coverage |
| 2026-11-29 | `src/tgp.cpp` (TerraGenesis Perlin terrain generator) | `landscape::tgp` | Whole generator in Rust, bit-identical (integer truncations and float/double mix reproduced); C++ only applies the heights to the map |
| 2026-11-29 | `src/saveload/saveload.cpp` (`ReadValue`, `WriteValue`, `SlSaveLoadConv`, numeric arrays of `SlCopyInternal`) | `saveload::conv` | Numeric conversions in Rust; labels, old string ids and old names stay C++ |
| 2026-11-29 | `src/saveload/saveload.cpp` (`SlIterateArray`, `SlSkipArray`, `SlSetLength`, `SlSetArrayIndex`, chunk headers in `SlLoadChunk`/`SlLoadCheckChunk`/`SlSaveChunk`) | `saveload::framing` | Framing state shared with C++ (`RttdFrameState`). A table chunk ending before its header is now a corrupt-savegame error instead of an assertion failure |
| 2026-11-29 | `src/saveload/saveload.cpp` (`ReadBuffer`, `MemoryDumper`, byte/integer/gamma primitives, `SlCopyBytes`, `SlSkipBytes`) | `saveload::stream` | Savegame byte streams in Rust; sources/sinks stay C++ filters, reached through callbacks (C++ exceptions are caught at the boundary and rethrown) |
| 2026-11-28 | `src/saveload/saveload.cpp` (container, chunks, table headers) | `saveload::container`, `saveload::table` | Read-only Rust implementation, used by `savtool`; the game still loads through C++ |
