/* This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
 * A small deterministic AI: bus lines inside the biggest towns (one feeding another by transfer, one always
 * unloading, one waiting for a full load), one air route and freight train lines between industries, with more
 * vehicles bought over time. Every action is logged so two builds can be compared. */
class TestAI extends AIController {
	lines = null; ///< Array of tables {kind, depot, a, b, fa, fb, vehicles, engine, wagon, cargo, max}
	rail_attempts = 0; ///< Number of tries to build a freight train line.
	rail_lines = 0; ///< Number of freight train lines built.
	rail_path = null; ///< The tiles of the first freight train line, for road exercises.
	constructor() { lines = []; }
}

function TestAI::Log(msg) { AILog.Info(msg); }

/** Passenger cargo. */
function TestAI::Passengers()
{
	foreach (c, _ in AICargoList()) if (AICargo.HasCargoClass(c, AICargo.CC_PASSENGERS)) return c;
	return null;
}

/** The cheapest buildable engine of a vehicle type that carries (or refits to) the cargo. */
function TestAI::PickEngine(vtype, cargo, small_planes)
{
	local list = AIEngineList(vtype);
	list.Valuate(AIEngine.IsBuildable); list.KeepValue(1);
	list.Valuate(AIEngine.CanRefitCargo, cargo); list.KeepValue(1);
	if (vtype == AIVehicle.VT_ROAD) { list.Valuate(AIEngine.GetRoadType); list.KeepValue(AIRoad.GetCurrentRoadType()); }
	if (small_planes) { list.Valuate(AIEngine.GetPlaneType); list.RemoveValue(AIAirport.PT_BIG_PLANE); }
	list.Valuate(AIEngine.GetPrice); list.Sort(AIList.SORT_BY_VALUE, true);
	return list.IsEmpty() ? null : list.Begin();
}

/** The first road or tram type: the default one, also with the extra types of the test NewGRF. */
function TestAI::BaseRoadType(rtt)
{
	local list = AIRoadTypeList(rtt);
	list.Sort(AIList.SORT_BY_ITEM, true);
	return list.Begin();
}

/** Tiles around a town centre, closest first. */
function TestAI::TilesAround(town, radius)
{
	local c = AITown.GetLocation(town);
	local list = AITileList();
	list.AddRectangle(c - AIMap.GetTileIndex(radius, radius), c + AIMap.GetTileIndex(radius, radius));
	list.Valuate(AIMap.DistanceManhattan, c); list.Sort(AIList.SORT_BY_VALUE, true);
	return list;
}

/** Build a drive through bus stop on a town road tile (the command refuses junctions), away from the tiles in `avoid`. */
function TestAI::BuildStop(town, avoid)
{
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1)];
	foreach (t, _ in TilesAround(town, 10)) {
		local near = false;
		foreach (o in avoid) if (AIMap.DistanceManhattan(t, o) < 4) near = true;
		if (near || !AIRoad.IsRoadTile(t) || AITile.GetSlope(t) != AITile.SLOPE_FLAT) continue;
		foreach (d in dirs) {
			if (AIRoad.BuildDriveThroughRoadStation(t, t + d, AIRoad.ROADVEHTYPE_BUS, AIStation.STATION_NEW)) return t;
		}
	}
	return null;
}

/** Build a bus stop with a bay (not drive through) next to a town road, away from the tiles in `avoid`. */
function TestAI::BuildBayStop(town, avoid)
{
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1), AIMap.GetTileIndex(-1, 0), AIMap.GetTileIndex(0, -1)];
	foreach (t, _ in TilesAround(town, 10)) {
		local near = false;
		foreach (o in avoid) if (AIMap.DistanceManhattan(t, o) < 4) near = true;
		if (near || !AITile.IsBuildable(t) || AITile.GetSlope(t) != AITile.SLOPE_FLAT) continue;
		foreach (d in dirs) {
			if (!AIRoad.IsRoadTile(t + d) || AITile.GetSlope(t + d) != AITile.SLOPE_FLAT) continue;
			if (AIRoad.BuildRoadStation(t, t + d, AIRoad.ROADVEHTYPE_BUS, AIStation.STATION_NEW)) {
				if (AIRoad.BuildRoad(t + d, t)) return t;
				AITile.DemolishTile(t);
			}
		}
	}
	return null;
}

/** Build a road depot next to a town road. */
function TestAI::BuildDepot(town)
{
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1), AIMap.GetTileIndex(-1, 0), AIMap.GetTileIndex(0, -1)];
	foreach (t, _ in TilesAround(town, 10)) {
		if (!AITile.IsBuildable(t) || AITile.GetSlope(t) != AITile.SLOPE_FLAT) continue;
		foreach (d in dirs) {
			if (!AIRoad.IsRoadTile(t + d) || AITile.GetSlope(t + d) != AITile.SLOPE_FLAT) continue;
			if (AIRoad.BuildRoadDepot(t, t + d)) {
				if (AIRoad.BuildRoad(t, t + d)) return t;
				AITile.DemolishTile(t);
			}
		}
	}
	return null;
}

/** A line served by vehicles of `engine` between the stations at tiles a and b, with order flags fa and fb. */
function TestAI::NewLine(kind, depot, a, b, fa, fb, engine)
{
	local line = {kind = kind, depot = depot, a = a, b = b, fa = fa, fb = fb, vehicles = [], engine = engine, wagon = null, cargo = Passengers(), max = 6, refit_a = null, refit_b = null, extra = null};
	lines.append(line);
	return line;
}

/** Build a train of the line's locomotive and wagons; returns the vehicle or null. */
function TestAI::BuildTrain(line)
{
	local v = AIVehicle.BuildVehicle(line.depot, line.engine);
	if (!AIVehicle.IsValidVehicle(v)) return v;
	for (local i = 0; i < 6; i++) {
		local w = AIVehicle.BuildVehicle(line.depot, line.wagon);
		if (!AIVehicle.IsValidVehicle(w)) { Log("wagon failed: " + AIError.GetLastErrorString()); break; }
		if (AIVehicle.GetCapacity(w, line.cargo) == 0 && !AIVehicle.RefitVehicle(w, line.cargo)) Log("wagon refit failed: " + AIError.GetLastErrorString());
		if (!AIVehicle.MoveWagon(w, 0, v, AIVehicle.GetNumWagons(v) - 1)) { Log("attach failed: " + AIError.GetLastErrorString()); AIVehicle.SellVehicle(w); break; }
	}
	return v;
}

/** Buy a vehicle for a line and send it. */
function TestAI::AddVehicle(line)
{
	local v = line.kind == "rail" ? BuildTrain(line) : AIVehicle.BuildVehicle(line.depot, line.engine);
	if (!AIVehicle.IsValidVehicle(v)) { Log("buy failed: " + AIError.GetLastErrorString()); return false; }
	if (AIVehicle.GetCapacity(v, line.cargo) == 0) AIVehicle.RefitVehicle(v, line.cargo);
	if (line.vehicles.len() == 0) {
		if (!AIOrder.AppendOrder(v, line.a, line.fa)) Log("order failed: " + AIError.GetLastErrorString());
		if (!AIOrder.AppendOrder(v, line.b, line.fb)) Log("order failed: " + AIError.GetLastErrorString());
		if (line.refit_a != null && !AIOrder.SetOrderRefit(v, 0, line.refit_a)) Log("refit order failed: " + AIError.GetLastErrorString());
		if (line.refit_b != null && !AIOrder.SetOrderRefit(v, 1, line.refit_b)) Log("refit order failed: " + AIError.GetLastErrorString());
		if (line.extra != null) ExtraOrders(v, line);
	} else {
		AIOrder.ShareOrders(v, line.vehicles[0]);
	}
	AIVehicle.StartStopVehicle(v);
	line.vehicles.append(v);
	Log("vehicle " + v + " engine " + line.engine + " capacity " + AIVehicle.GetCapacity(v, line.cargo) + " on " + line.kind + " line " + line.a + "-" + line.b);
	return true;
}

/** Append an order, logging failures. */
function TestAI::Order(ok)
{
	if (!ok) Log("extra order failed: " + AIError.GetLastErrorString());
}

/** Conditional, depot and via orders after the two stops of a line, to exercise the order processing. */
function TestAI::ExtraOrders(v, line)
{
	if (line.extra == "service") {
		/* 2: back to the first stop unless servicing is needed; 3: service at the depot. */
		Order(AIOrder.AppendConditionalOrder(v, 0));
		Order(AIOrder.SetOrderCondition(v, 2, AIOrder.OC_REQUIRES_SERVICE));
		Order(AIOrder.SetOrderCompareFunction(v, 2, AIOrder.CF_IS_FALSE));
		Order(AIOrder.AppendOrder(v, line.depot, AIOrder.OF_SERVICE_IF_NEEDED));
	} else if (line.extra == "via") {
		/* Pass the second stop without stopping first, then a load condition that loops on the second stop. */
		Order(AIOrder.InsertOrder(v, 1, line.b, AIOrder.OF_NON_STOP_DESTINATION));
		Order(AIOrder.AppendConditionalOrder(v, 2));
		Order(AIOrder.SetOrderCondition(v, 3, AIOrder.OC_LOAD_PERCENTAGE));
		Order(AIOrder.SetOrderCompareFunction(v, 3, AIOrder.CF_LESS_THAN));
		Order(AIOrder.SetOrderCompareValue(v, 3, 10));
		Order(AIOrder.AppendConditionalOrder(v, 0));
		Order(AIOrder.SetOrderCondition(v, 4, AIOrder.OC_RELIABILITY));
		Order(AIOrder.SetOrderCompareFunction(v, 4, AIOrder.CF_MORE_EQUALS));
		Order(AIOrder.SetOrderCompareValue(v, 4, 50));
		Order(AIOrder.AppendOrder(v, line.depot, AIOrder.OF_NONE));
	} else if (line.extra == "nearest") {
		/* Automatic refit at the second stop (ignored by vehicles that cannot refit). */
		if (!AIOrder.SetOrderRefit(v, 1, AICargo.CT_AUTO_REFIT)) Log("autorefit order failed: " + AIError.GetLastErrorString());
		/* Service at the nearest depot when needed, and age/lifetime conditions that always jump back. */
		Order(AIOrder.AppendOrder(v, line.depot, AIOrder.OF_GOTO_NEAREST_DEPOT | AIOrder.OF_SERVICE_IF_NEEDED));
		Order(AIOrder.AppendConditionalOrder(v, 0));
		Order(AIOrder.SetOrderCondition(v, 3, AIOrder.OC_AGE));
		Order(AIOrder.SetOrderCompareFunction(v, 3, AIOrder.CF_MORE_EQUALS));
		Order(AIOrder.SetOrderCompareValue(v, 3, 0));
		Order(AIOrder.AppendConditionalOrder(v, 1));
		Order(AIOrder.SetOrderCondition(v, 4, AIOrder.OC_UNCONDITIONALLY));
	}
}

/** Bus line in a town; the n-th line gets different order flags, and the first one a feeder line. */
function TestAI::BusLine(town, n)
{
	/* The fifth town gets stops with bays. */
	local a = n == 4 ? BuildBayStop(town, []) : BuildStop(town, []);
	if (a == null) { Log("no stop in " + AITown.GetName(town)); return; }
	local b = n == 4 ? BuildBayStop(town, [a]) : BuildStop(town, [a]);
	if (b == null) { Log("no second stop in " + AITown.GetName(town)); return; }
	local depot = BuildDepot(town);
	if (depot == null) { Log("no depot in " + AITown.GetName(town)); return; }
	local engine = PickEngine(AIVehicle.VT_ROAD, Passengers(), false);
	if (engine == null) { Log("no bus"); return; }
	local fa = AIOrder.OF_NONE, fb = AIOrder.OF_NONE;
	if (n == 1) fb = AIOrder.OF_UNLOAD;
	if (n == 2) fa = AIOrder.OF_FULL_LOAD_ANY;
	if (n == 3) fa = AIOrder.OF_NON_STOP_INTERMEDIATE | AIOrder.OF_NO_UNLOAD;
	local line = NewLine("bus", depot, a, b, fa, fb, engine);
	if (n == 1) line.extra = "service";
	if (n == 5) line.extra = "via";
	Log("bus line in " + AITown.GetName(town) + ": stops " + a + " " + b + " depot " + depot + " flags " + fa + " " + fb);
	AddVehicle(line); AddVehicle(line);

	if (n == 0) {
		/* A feeder: passengers from a third stop are transferred at the first stop, where the line above picks them up. */
		local c = BuildStop(town, [a, b]);
		if (c == null) { Log("no feeder stop in " + AITown.GetName(town)); return; }
		local feeder = NewLine("bus", depot, c, a, AIOrder.OF_NONE, AIOrder.OF_TRANSFER | AIOrder.OF_NO_LOAD, engine);
		feeder.max = 4;
		Log("feeder line in " + AITown.GetName(town) + ": stops " + c + " " + a);
		AddVehicle(feeder); AddVehicle(feeder);
	}
}

/** Airport of a type near a town. */
function TestAI::BuildAirport(town, type)
{
	local w = AIAirport.GetAirportWidth(type), h = AIAirport.GetAirportHeight(type);
	foreach (t, _ in TilesAround(town, 15)) {
		if (!AITile.IsBuildableRectangle(t, w, h)) continue;
		if (AIAirport.BuildAirport(t, type, AIStation.STATION_NEW)) return t;
	}
	return null;
}

/** The biggest airport type that can be built now. */
function TestAI::BiggestAirport()
{
	foreach (type in [AIAirport.AT_INTERCON, AIAirport.AT_INTERNATIONAL, AIAirport.AT_METROPOLITAN, AIAirport.AT_LARGE, AIAirport.AT_COMMUTER]) {
		if (AIAirport.IsValidAirportType(type)) return type;
	}
	return AIAirport.AT_SMALL;
}

function TestAI::AirRoute(t1, t2, type)
{
	local a = BuildAirport(t1, type);
	if (a == null) { Log("no airport of type " + type + " in " + AITown.GetName(t1)); return; }
	local b = BuildAirport(t2, type);
	if (b == null) { Log("no airport of type " + type + " in " + AITown.GetName(t2)); return; }
	local engine = PickEngine(AIVehicle.VT_AIR, Passengers(), true);
	if (engine == null) { Log("no plane"); return; }
	local line = NewLine("air", AIAirport.GetHangarOfAirport(a), a, b, AIOrder.OF_NONE, AIOrder.OF_NONE, engine);
	if (type == AIAirport.AT_SMALL) line.extra = "nearest";
	/* A refit order at the second airport (the default planes cannot refit there, but the station refit runs). */
	foreach (c, _ in AICargoList()) if (AICargo.HasCargoClass(c, AICargo.CC_MAIL)) line.refit_b = c;
	line.max = type == AIAirport.AT_SMALL ? 6 : 8;
	Log("air route " + AITown.GetName(t1) + " - " + AITown.GetName(t2) + " type " + type + ": " + a + " " + b);
	AddVehicle(line); AddVehicle(line);
}

function TestAI::Min(a, b) { return a < b ? a : b; }
function TestAI::Max(a, b) { return a > b ? a : b; }

/** A dock on the coast near a town, or null. */
function TestAI::BuildDock(town)
{
	foreach (t, _ in TilesAround(town, 20)) {
		if (!AITile.IsCoastTile(t)) continue;
		if (AIMarine.BuildDock(t, AIStation.STATION_NEW)) return t;
	}
	return null;
}

/** A ship depot on open water near a tile, or null. */
function TestAI::BuildShipDepot(near)
{
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1)];
	local tiles = AITileList();
	tiles.AddRectangle(near - AIMap.GetTileIndex(8, 8), near + AIMap.GetTileIndex(8, 8));
	tiles.Valuate(AIMap.DistanceManhattan, near); tiles.Sort(AIList.SORT_BY_VALUE, true);
	foreach (t, _ in tiles) {
		if (!AITile.IsWaterTile(t)) continue;
		foreach (d in dirs) {
			if (AITile.IsWaterTile(t + d) && AIMarine.BuildWaterDepot(t, t + d)) return t;
		}
	}
	return null;
}

/** Whether a town has a coast tile nearby. */
function TestAI::HasCoast(town)
{
	foreach (t, _ in TilesAround(town, 20)) if (AITile.IsCoastTile(t)) return true;
	return false;
}

/** A passenger ship line between the docks of the two closest coastal towns (15 to 80 tiles apart). */
function TestAI::ShipRoute(towns)
{
	local coastal = [];
	foreach (t, _ in towns) if (HasCoast(t)) coastal.append(t);
	local best = null, best_dist = 0;
	foreach (a in coastal) foreach (b in coastal) {
		if (a >= b) continue;
		local d = AIMap.DistanceManhattan(AITown.GetLocation(a), AITown.GetLocation(b));
		if (d < 15 || d > 80) continue;
		if (best == null || d < best_dist) { best = [a, b]; best_dist = d; }
	}
	if (best == null) { Log("no ship route"); return; }
	local d1 = BuildDock(best[0]);
	local d2 = d1 == null ? null : BuildDock(best[1]);
	if (d2 == null) { Log("no docks in " + AITown.GetName(best[0]) + " and " + AITown.GetName(best[1])); return; }
	local depot = BuildShipDepot(d1);
	if (depot == null) { Log("no ship depot"); return; }
	local engine = PickEngine(AIVehicle.VT_WATER, Passengers(), false);
	if (engine == null) { Log("no ship"); return; }
	local line = NewLine("ship", depot, d1, d2, AIOrder.OF_NONE, AIOrder.OF_NONE, engine);
	line.max = 3;
	line.extra = "nearest";
	Log("ship route " + AITown.GetName(best[0]) + " - " + AITown.GetName(best[1]) + ": " + d1 + " " + d2 + " depot " + depot);
	AddVehicle(line); AddVehicle(line);
}

/** A flat tile that can be built on. */
function TestAI::IsFree(t)
{
	return AIMap.IsValidTile(t) && AITile.IsBuildable(t) && AITile.GetSlope(t) == AITile.SLOPE_FLAT;
}

/** Whether a station of two platforms of 3 tiles in x direction at t, with two tiles before and after it, can be built. */
function TestAI::StationSpot(t)
{
	for (local j = 0; j <= 1; j++) {
		for (local i = -2; i <= 4; i++) if (!IsFree(t + AIMap.GetTileIndex(i, j))) return false;
	}
	return true;
}

/** A tile the rail can cross: buildable and not steep (foundations level the others). */
function TestAI::IsPassable(t)
{
	return AIMap.IsValidTile(t) && AITile.IsBuildable(t) && !AITile.IsSteepSlope(AITile.GetSlope(t));
}

/** Shortest path of passable tiles from `from` to `to` (4 directions, breadth first, deterministic); array or null. */
function TestAI::FindPath(from, to)
{
	local x0 = Min(AIMap.GetTileX(from), AIMap.GetTileX(to)) - 8, x1 = Max(AIMap.GetTileX(from), AIMap.GetTileX(to)) + 8;
	local y0 = Min(AIMap.GetTileY(from), AIMap.GetTileY(to)) - 8, y1 = Max(AIMap.GetTileY(from), AIMap.GetTileY(to)) + 8;
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1), AIMap.GetTileIndex(-1, 0), AIMap.GetTileIndex(0, -1)];
	local prev = {};
	prev[from] <- -1;
	local queue = [from];
	for (local i = 0; i < queue.len(); i++) {
		local t = queue[i];
		if (t == to) {
			local path = [];
			for (local p = to; p != -1; p = prev[p]) path.insert(0, p);
			return path;
		}
		foreach (d in dirs) {
			local n = t + d;
			if (n in prev) continue;
			local x = AIMap.GetTileX(n), y = AIMap.GetTileY(n);
			if (x < x0 || x > x1 || y < y0 || y > y1) continue;
			if (n != to && !IsPassable(n)) continue;
			prev[n] <- t;
			queue.append(n);
		}
	}
	return null;
}

/** The locomotive and wagon for a freight cargo, or null. */
function TestAI::PickTrain(cargo)
{
	local rt = AIRail.GetCurrentRailType();
	local locos = AIEngineList(AIVehicle.VT_RAIL);
	locos.Valuate(AIEngine.IsBuildable); locos.KeepValue(1);
	locos.Valuate(AIEngine.IsWagon); locos.KeepValue(0);
	locos.Valuate(AIEngine.HasPowerOnRail, rt); locos.KeepValue(1);
	locos.Valuate(AIEngine.GetPrice); locos.Sort(AIList.SORT_BY_VALUE, true);
	local wagons = AIEngineList(AIVehicle.VT_RAIL);
	wagons.Valuate(AIEngine.IsBuildable); wagons.KeepValue(1);
	wagons.Valuate(AIEngine.IsWagon); wagons.KeepValue(1);
	wagons.Valuate(AIEngine.CanRunOnRail, rt); wagons.KeepValue(1);
	wagons.Valuate(AIEngine.CanRefitCargo, cargo); wagons.KeepValue(1);
	wagons.Valuate(AIEngine.GetPrice); wagons.Sort(AIList.SORT_BY_VALUE, true);
	if (locos.IsEmpty() || wagons.IsEmpty()) return null;
	return [locos.Begin(), wagons.Begin()];
}

/** Station tile near an industry: producing (`accepting` false) or accepting the cargo; the station extends in x. */
function TestAI::IndustryStation(industry, cargo, accepting, towards)
{
	local tiles = accepting ? AITileList_IndustryAccepting(industry, 4) : AITileList_IndustryProducing(industry, 4);
	tiles.Valuate(AIMap.DistanceManhattan, towards); tiles.Sort(AIList.SORT_BY_VALUE, true);
	foreach (t, _ in tiles) {
		if (!StationSpot(t)) continue;
		if (accepting && AITile.GetCargoAcceptance(t, cargo, 3, 1, 4) < 8) continue;
		return t;
	}
	return null;
}

/** Try to build a freight train line from an industry to one accepting its cargo. */
function TestAI::RailLine()
{
	local done = 0;
	foreach (i, _ in AIIndustryList()) {
		foreach (cargo, _ in AICargoList_IndustryProducing(i)) {
			if (AICargo.HasCargoClass(cargo, AICargo.CC_PASSENGERS) || AICargo.HasCargoClass(cargo, AICargo.CC_MAIL)) continue;
			local accepting = AIIndustryList_CargoAccepting(cargo);
			accepting.Valuate(AIIndustry.GetDistanceManhattanToTile, AIIndustry.GetLocation(i));
			accepting.KeepBetweenValue(15, 45); accepting.Sort(AIList.SORT_BY_VALUE, true);
			foreach (j, _ in accepting) {
				if (done++ == rail_attempts) {
					rail_attempts++;
					return BuildRailLine(i, j, cargo);
				}
			}
		}
	}
	rail_attempts++;
	return false;
}

function TestAI::BuildRailLine(i, j, cargo)
{
	local trains = PickTrain(cargo);
	if (trains == null) { Log("no train for cargo " + cargo); return false; }
	local src = IndustryStation(i, cargo, false, AIIndustry.GetLocation(j));
	if (src == null) return false;
	local dst = IndustryStation(j, cargo, true, src);
	if (dst == null) return false;

	/* The tracks leave each station at the end facing the other station; the producer's other end gets the depot.
	 * Both platforms join on the exit tile, and a path signal before it protects the entry. */
	local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1);
	local src_east = AIMap.GetTileX(dst) > AIMap.GetTileX(src);
	local out = src_east ? dx : -dx;
	/* Platform ends facing the line, exit tiles of the two platforms, first tile of the line. */
	local src_end = src_east ? src + 2 * dx : src;
	local depot = src_east ? src - dx : src + 3 * dx;
	local depot_front = src_east ? src : src + 2 * dx;
	local dst_end = src_east ? dst : dst + 2 * dx;

	local path = FindPath(src_end + 2 * out, dst_end - 2 * out);
	if (path == null) { Log("no rail path " + AIIndustry.GetName(i) + " - " + AIIndustry.GetName(j)); return false; }

	if (!AIRail.BuildRailStation(src, AIRail.RAILTRACK_NE_SW, 2, 3, AIStation.STATION_NEW)) { Log("station failed: " + AIError.GetLastErrorString()); return false; }
	if (!AIRail.BuildRailStation(dst, AIRail.RAILTRACK_NE_SW, 2, 3, AIStation.STATION_NEW)) { Log("station failed: " + AIError.GetLastErrorString()); return false; }
	if (!AIRail.BuildRailDepot(depot, depot_front)) { Log("depot failed: " + AIError.GetLastErrorString()); return false; }
	local full = [src_end, src_end + out];
	full.extend(path);
	full.append(dst_end - out);
	full.append(dst_end);
	for (local k = 1; k < full.len() - 1; k++) {
		if (!AIRail.BuildRail(full[k - 1], full[k], full[k + 1])) { Log("rail failed at " + full[k] + ": " + AIError.GetLastErrorString()); return false; }
	}
	/* The second platforms join the line on the exit tiles. The second company uses presignals instead of path
	 * signals: an entry signal before the junction, and an exit signal leaving the second platform. */
	local presignals = AICompany.ResolveCompanyID(AICompany.COMPANY_SELF) % 2 == 1;
	foreach (e in [[src_end, out, path[0]], [dst_end, -out, path[path.len() - 1]]]) {
		local end = e[0], o = e[1], next = e[2];
		if (!AIRail.BuildRail(end + dy, end + dy + o, end + o)) { Log("junction failed: " + AIError.GetLastErrorString()); return false; }
		if (!AIRail.BuildRail(end + dy + o, end + o, next)) { Log("junction failed: " + AIError.GetLastErrorString()); return false; }
		if (!AIRail.BuildSignal(next, end + o, presignals ? AIRail.SIGNALTYPE_ENTRY : AIRail.SIGNALTYPE_PBS)) Log("signal failed: " + AIError.GetLastErrorString());
		if (presignals && !AIRail.BuildSignal(end + dy + o, end + o, AIRail.SIGNALTYPE_EXIT)) Log("signal failed: " + AIError.GetLastErrorString());
	}

	/* Two-way path signals along the line, so trains reserve, wait and free paths between blocks. */
	for (local k = 4; k < path.len() - 4; k += 6) {
		if (!AIRail.BuildSignal(path[k], path[k + 1], AIRail.SIGNALTYPE_PBS)) Log("line signal failed: " + AIError.GetLastErrorString());
	}

	local line = NewLine("rail", depot, src, dst, AIOrder.OF_FULL_LOAD_ANY, AIOrder.OF_UNLOAD | AIOrder.OF_NO_LOAD, trains[0]);
	line.wagon = trains[1];
	if (AICompany.ResolveCompanyID(AICompany.COMPANY_SELF) % 2 == 1) line.extra = "service";
	line.cargo = cargo;
	line.max = 3;
	line.refit_a = AICargo.CT_AUTO_REFIT;
	rail_lines++;
	if (rail_path == null) rail_path = path;
	Log("rail line " + AIIndustry.GetName(i) + " - " + AIIndustry.GetName(j) + " cargo " + AICargo.GetCargoLabel(cargo) + ": " + src + " " + dst + " depot " + depot + " length " + path.len());
	AddVehicle(line);
	return true;
}

/** Log the outcome of a road action. */
function TestAI::RoadLog(what, ok)
{
	Log(what + (ok ? " done" : " failed: " + AIError.GetLastErrorString()));
}

/** Road building around the first rail line and the biggest town: level crossings, a road bridge, one-way roads
 * and tram tracks, then back to roads. */
function TestAI::RoadExercises(town)
{
	local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1);
	local bridge = null;
	/* Level crossings over straight track of the rail line, then again over the crossing (already built). */
	if (rail_path != null) {
		local crossings = 0;
		for (local k = 6; k < rail_path.len() - 6 && crossings < 2; k += 5) {
			local t = rail_path[k];
			local tracks = AIRail.GetRailTracks(t);
			local perp = tracks == AIRail.RAILTRACK_NE_SW ? dy : tracks == AIRail.RAILTRACK_NW_SE ? dx : null;
			if (perp == null) continue;
			local ok = AIRoad.BuildRoad(t - perp, t + perp);
			RoadLog("level crossing at " + t, ok);
			if (ok) {
				crossings++;
				RoadLog("road over crossing at " + t, AIRoad.BuildRoad(t - perp, t + perp));
				RoadLog("one-way over crossing at " + t, AIRoad.BuildOneWayRoad(t - perp, t + perp));
			}
		}
		/* A road bridge over the line, with road built onto its heads (already built). */
		for (local k = 9; k < rail_path.len() - 9 && bridge == null; k += 3) {
			local t = rail_path[k];
			local tracks = AIRail.GetRailTracks(t);
			local perp = tracks == AIRail.RAILTRACK_NE_SW ? dy : tracks == AIRail.RAILTRACK_NW_SE ? dx : null;
			if (perp == null) continue;
			foreach (len in [2, 3]) {
				local bridges = AIBridgeList_Length(2 * len + 1);
				if (bridges.IsEmpty()) continue;
				local ok = AIBridge.BuildBridge(AIVehicle.VT_ROAD, bridges.Begin(), t - len * perp, t + len * perp);
				if (!ok) continue;
				RoadLog("road bridge over " + t, true);
				bridge = [t - len * perp, perp];
				RoadLog("road onto bridge head", AIRoad.BuildRoad(t - (len + 1) * perp, t - len * perp));
				RoadLog("road onto other head", AIRoad.BuildRoad(t + len * perp, t + (len + 1) * perp));
				RoadLog("remove road before bridge", AIRoad.RemoveRoad(t - (len + 2) * perp, t - (len + 1) * perp));
				break;
			}
		}
	}
	/* Remove the road of the first level crossing (the rail becomes plain again). */
	if (rail_path != null) {
		for (local k = 6; k < rail_path.len() - 6; k += 5) {
			local t = rail_path[k];
			if (!AIRail.IsLevelCrossingTile(t)) continue;
			local perp = AIRoad.IsRoadTile(t + dx) ? dx : dy;
			RoadLog("remove crossing " + t, AIRoad.RemoveRoad(t - perp, t + perp));
			break;
		}
	}
	if (town == null) return;
	local loc = AITown.GetLocation(town);
	/* A straight road outside the town made one-way, back and forth, then a junction on it. */
	foreach (o in [[8, 0], [0, 8], [-8, 0], [0, -8], [10, 3], [3, 10]]) {
		local a = loc + AIMap.GetTileIndex(o[0], o[1]);
		local b = a + 4 * dx;
		if (!AIRoad.BuildRoad(a, b)) continue;
		RoadLog("road " + a + " - " + b, true);
		RoadLog("one-way " + a + " - " + b, AIRoad.BuildOneWayRoad(a + dx, b - dx));
		RoadLog("one-way back " + a + " - " + b, AIRoad.BuildOneWayRoad(a + dx, b - dx));
		RoadLog("one-way again " + a + " - " + b, AIRoad.BuildOneWayRoad(a + dx, b - dx));
		RoadLog("junction on one-way " + (a + 2 * dx), AIRoad.BuildRoad(a + 2 * dx, a + 2 * dx + dy));
		RoadLog("road again " + a + " - " + b, AIRoad.BuildRoad(a, b));
		/* A road depot beside it, rotated, then built again facing the same way. */
		local depot = a + 3 * dx - dy;
		if (AIRoad.BuildRoadDepot(depot, depot + dy)) {
			RoadLog("road depot " + depot, true);
			RoadLog("rotate road depot", AIRoad.BuildRoadDepot(depot, depot - dx));
			RoadLog("same road depot", AIRoad.BuildRoadDepot(depot, depot - dx));
		}
		/* Remove part of it: half a tile, then whole tiles, then what is no longer there. */
		RoadLog("remove half " + b, AIRoad.RemoveRoad(b, b - dx));
		RoadLog("remove " + a + " - " + (a + 2 * dx), AIRoad.RemoveRoad(a, a + 2 * dx));
		RoadLog("remove again " + a, AIRoad.RemoveRoad(a, a + dx));
		RoadLog("remove full " + (b - 2 * dx), AIRoad.RemoveRoadFull(b - 2 * dx, b - dx));
		break;
	}
	/* Tram tracks on the town roads, stubs first so trams can reverse, then extended; then on the bridge and the
	 * level crossings. */
	local trams = AIRoadTypeList(AIRoad.ROADTRAMTYPES_TRAM);
	if (trams.IsEmpty()) { Log("no tram type"); return; }
	AIRoad.SetCurrentRoadType(BaseRoadType(AIRoad.ROADTRAMTYPES_TRAM));
	local n = 0;
	foreach (t, _ in TilesAround(town, 4)) {
		if (!AIRoad.IsRoadTile(t) || n >= 6) continue;
		foreach (d in [dx, dy]) {
			if (!AIRoad.IsRoadTile(t + d)) continue;
			local ok = AIRoad.BuildRoad(t, t + d);
			RoadLog("tram " + t + " - " + (t + d), ok);
			if (ok) { n++; RoadLog("tram extended " + (t + d), AIRoad.BuildRoad(t + d, t + 2 * d)); }
			break;
		}
	}
	if (bridge != null) RoadLog("tram onto bridge", AIRoad.BuildRoad(bridge[0] - bridge[1], bridge[0]));
	if (rail_path != null) {
		for (local k = 6; k < rail_path.len() - 6; k += 5) {
			local t = rail_path[k];
			if (!AIRail.IsLevelCrossingTile(t)) continue;
			local perp = AIRoad.IsRoadTile(t + dx) ? dx : dy;
			RoadLog("tram over crossing " + t, AIRoad.BuildRoad(t - perp, t + perp));
		}
	}
	AIRoad.SetCurrentRoadType(BaseRoadType(AIRoad.ROADTRAMTYPES_ROAD));
}

/** Objects near a town: owned land, the headquarters moved, objects on water, a statue. */
function TestAI::ObjectExercises(town)
{
	local loc = AITown.GetLocation(town);
	local land = 0, water = 0;
	for (local y = -20; y <= 20; y++) {
		for (local x = -20; x <= 20; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			if (land < 3 && AITile.IsBuildable(t)) {
				local ok = AIObjectType.BuildObject(3, 0, t);
				RoadLog("purchase land", ok);
				land++;
				if (!ok) continue;
				RoadLog("purchase land again", AIObjectType.BuildObject(3, 0, t));
				if (land == 1) RoadLog("demolish owned land", AITile.DemolishTile(t));
				if (land == 2) RoadLog("rail on owned land", AIRail.BuildRailTrack(t, AIRail.RAILTRACK_NE_SW));
			}
			if (water < 2 && AITile.IsWaterTile(t)) {
				RoadLog(water == 0 ? "purchase water" : "headquarters on water", water == 0 ? AIObjectType.BuildObject(3, 0, t) : AICompany.BuildCompanyHQ(t));
				water++;
			}
		}
	}
	/* Owned land under a bridge, objects of others and objects of nobody. */
	local me = AICompany.ResolveCompanyID(AICompany.COMPANY_SELF), others = 0, bridges = 0;
	for (local y = -25; y <= 25; y++) {
		for (local x = -25; x <= 25; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			if (bridges < 1 && AIBridge.IsBridgeTile(t)) {
				local o = AIBridge.GetOtherBridgeEnd(t);
				local mid = AIMap.GetTileIndex((AIMap.GetTileX(t) + AIMap.GetTileX(o)) / 2, (AIMap.GetTileY(t) + AIMap.GetTileY(o)) / 2);
				if (mid != t && mid != o) {
					RoadLog("owned land under bridge", AIObjectType.BuildObject(3, 0, mid));
					bridges++;
				}
			}
			local owner = AITile.GetOwner(t);
			if (others < 3 && owner != me && AICompany.ResolveCompanyID(owner) != AICompany.COMPANY_INVALID && !AIRoad.IsRoadTile(t) &&
					!AITile.IsStationTile(t) && !AIRail.IsRailTile(t) && !AIRoad.IsRoadDepotTile(t) && !AIRail.IsRailDepotTile(t) &&
					!AIBridge.IsBridgeTile(t) && !AITunnel.IsTunnelTile(t) && !AIMarine.IsCanalTile(t) && !AIMarine.IsWaterDepotTile(t) && !AIMarine.IsLockTile(t)) {
				RoadLog("demolish object of others", AITile.DemolishTile(t));
				others++;
			}
		}
	}
	local nobody = 0;
	for (local y = 1; y < AIMap.GetMapSizeY() - 1 && nobody < 3; y++) {
		for (local x = 1; x < AIMap.GetMapSizeX() - 1 && nobody < 3; x++) {
			local t = AIMap.GetTileIndex(x, y);
			if (AITile.GetOwner(t) != AICompany.COMPANY_INVALID || AITile.IsBuildable(t) || AITile.IsHouseTile(t) || AITile.IsWaterTile(t) ||
					AITile.IsCoastTile(t) || AIRoad.IsRoadTile(t) || AIIndustry.IsValidIndustry(AIIndustry.GetIndustryID(t)) || AITile.IsStationTile(t) ||
					AIBridge.IsBridgeTile(t) || AITunnel.IsTunnelTile(t) || AIRail.IsRailTile(t) || AIMarine.IsLockTile(t) || AIMarine.IsCanalTile(t)) continue;
			RoadLog("demolish object of nobody", AITile.DemolishTile(t));
			nobody++;
		}
	}
	/* Move the headquarters, to the same place again, and try to demolish them. */
	local hq = AICompany.GetCompanyHQ(AICompany.COMPANY_SELF);
	if (AIMap.IsValidTile(hq)) {
		RoadLog("headquarters again", AICompany.BuildCompanyHQ(hq));
		RoadLog("demolish headquarters", AITile.DemolishTile(hq));
		local moved = false;
		for (local d = 4; d < 14 && !moved; d++) {
			foreach (o in [[d, 2], [2, d], [-d, 2], [2, -d]]) {
				local t = hq + AIMap.GetTileIndex(o[0], o[1]);
				if (!AIMap.IsValidTile(t)) continue;
				moved = AICompany.BuildCompanyHQ(t);
				RoadLog("move headquarters", moved);
				if (moved) break;
			}
		}
	}
	RoadLog("headquarters partly on themselves", AICompany.BuildCompanyHQ(AICompany.GetCompanyHQ(AICompany.COMPANY_SELF) + AIMap.GetTileIndex(1, 0)));
	RoadLog("transmitter", AIObjectType.BuildObject(0, 0, loc + AIMap.GetTileIndex(5, 5)));
	/* A statue in the town, then demolish it. */
	if (AITown.PerformTownAction(town, AITown.TOWN_ACTION_BUILD_STATUE)) {
		for (local y = -12; y <= 12; y++) {
			for (local x = -12; x <= 12; x++) {
				local t = loc + AIMap.GetTileIndex(x, y);
				if (AIMap.IsValidTile(t) && AITile.GetOwner(t) == AICompany.ResolveCompanyID(AICompany.COMPANY_SELF) && !AITile.IsBuildable(t) &&
						!AIRoad.IsRoadTile(t) && !AITile.IsStationTile(t) && !AIRail.IsRailTile(t) && !AIRoad.IsRoadDepotTile(t) &&
						!AIBridge.IsBridgeTile(t) && !AITunnel.IsTunnelTile(t) && !AIMarine.IsCanalTile(t) && !AIRail.IsRailDepotTile(t) && t != AICompany.GetCompanyHQ(AICompany.COMPANY_SELF)) {
					RoadLog("demolish statue", AITile.DemolishTile(t));
				}
			}
		}
	}
}

/** Trees near a town: on land, again on the same tiles, on water, coast, roads and under bridges, in big areas up to the tree limit; cut again. */
function TestAI::TreeExercises(town)
{
	local loc = AITown.GetLocation(town);
	local kinds = {};
	for (local y = -20; y <= 20; y++) {
		for (local x = -20; x <= 20; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			local kind = null;
			if (AITile.IsWaterTile(t)) kind = "water";
			else if (AITile.IsCoastTile(t)) kind = "coast";
			else if (AIRoad.IsRoadTile(t)) kind = "road";
			else if (AITile.HasTreeOnTile(t)) kind = "trees";
			else if (AITile.IsBuildable(t)) kind = AITile.IsFarmTile(t) ? "field" : AITile.IsRockTile(t) ? "rocks" : "land";
			if (kind == null || (kind in kinds && kinds[kind] >= 2)) continue;
			kinds[kind] <- (kind in kinds ? kinds[kind] : 0) + 1;
			local ok = AITile.PlantTree(t);
			RoadLog("tree on " + kind, ok);
			if (ok) {
				for (local i = 0; i < 4; i++) RoadLog("more trees on " + kind, AITile.PlantTree(t));
				if (kinds[kind] == 1) RoadLog("cut trees on " + kind, AITile.DemolishTile(t));
			}
		}
	}
	for (local y = -25; y <= 25; y++) {
		for (local x = -25; x <= 25; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (AIMap.IsValidTile(t) && AIBridge.IsBridgeTile(t)) {
				local o = AIBridge.GetOtherBridgeEnd(t);
				local mid = AIMap.GetTileIndex((AIMap.GetTileX(t) + AIMap.GetTileX(o)) / 2, (AIMap.GetTileY(t) + AIMap.GetTileY(o)) / 2);
				RoadLog("tree under bridge", AITile.PlantTree(mid));
				x = 99; y = 99;
			}
		}
	}
	/* Big areas, up to the tree limit. */
	for (local i = 0; i < 12; i++) {
		local t = loc + AIMap.GetTileIndex(-30 + (i % 4) * 20, -30 + (i / 4) * 20);
		if (!AIMap.IsValidTile(t)) continue;
		RoadLog("tree area", AITile.PlantTreeRectangle(t, 20, 20));
	}
}

/** Road and tram type conversions near a town (with the test NewGRF, which adds types): single tiles of each kind and areas, converted and back. */
function TestAI::RoadConvertExercises(town)
{
	local loc = AITown.GetLocation(town);
	local me = AICompany.ResolveCompanyID(AICompany.COMPANY_SELF);
	foreach (rtt in [AIRoad.ROADTRAMTYPES_ROAD, AIRoad.ROADTRAMTYPES_TRAM]) {
		local types = AIRoadTypeList(rtt);
		local base = BaseRoadType(rtt);
		foreach (rt, _ in types) {
			if (rt == base) continue;
			local kinds = {};
			for (local y = -25; y <= 25; y++) {
				for (local x = -25; x <= 25; x++) {
					local t = loc + AIMap.GetTileIndex(x, y);
					if (!AIMap.IsValidTile(t) || !AIRoad.HasRoadType(t, base)) continue;
					local kind = AIRoad.IsRoadDepotTile(t) ? "depot" : AIRoad.IsRoadStationTile(t) ? "stop" : AIRail.IsLevelCrossingTile(t) ? "crossing" :
							AIBridge.IsBridgeTile(t) ? "bridge" : AITunnel.IsTunnelTile(t) ? "tunnel" : AITile.GetOwner(t) == me ? "own road" : "road";
					if (kind in kinds && kinds[kind] >= 2) continue;
					kinds[kind] <- (kind in kinds ? kinds[kind] : 0) + 1;
					RoadLog("convert " + kind + " to " + rt, AIRoad.ConvertRoadType(t, t, rt));
					RoadLog("convert " + kind + " back", AIRoad.ConvertRoadType(t, t, base));
					if (kind == "bridge" || kind == "tunnel") {
						local e = kind == "bridge" ? AIBridge.GetOtherBridgeEnd(t) : AITunnel.GetOtherTunnelEnd(t);
						RoadLog("convert whole " + kind + " to " + rt, AIRoad.ConvertRoadType(e, t, rt));
						RoadLog("convert whole " + kind + " back", AIRoad.ConvertRoadType(t, e, base));
					}
				}
			}
			/* Level crossings further away, on the rail lines. */
			local crossings = 0;
			for (local y = -60; y <= 60 && crossings < 2; y++) {
				for (local x = -60; x <= 60 && crossings < 2; x++) {
					local t = loc + AIMap.GetTileIndex(x, y);
					if (!AIMap.IsValidTile(t) || !AIRail.IsLevelCrossingTile(t) || !AIRoad.HasRoadType(t, base)) continue;
					crossings++;
					RoadLog("convert far crossing to " + rt, AIRoad.ConvertRoadType(t, t, rt));
					RoadLog("convert far crossing back", AIRoad.ConvertRoadType(t, t, base));
				}
			}
			RoadLog("convert area to " + rt, AIRoad.ConvertRoadType(loc - AIMap.GetTileIndex(12, 12), loc + AIMap.GetTileIndex(12, 12), rt));
			RoadLog("convert area again", AIRoad.ConvertRoadType(loc - AIMap.GetTileIndex(12, 12), loc + AIMap.GetTileIndex(12, 12), rt));
			RoadLog("convert area back", AIRoad.ConvertRoadType(loc - AIMap.GetTileIndex(12, 12), loc + AIMap.GetTileIndex(12, 12), base));
		}
	}
	RoadLog("convert nothing", AIRoad.ConvertRoadType(loc + AIMap.GetTileIndex(40, 40), loc + AIMap.GetTileIndex(42, 42), BaseRoadType(AIRoad.ROADTRAMTYPES_ROAD)));
}

/** Canals, locks and ship depots near a town, built and demolished again. */
function TestAI::WaterExercises(town)
{
	local loc = AITown.GetLocation(town);
	local canals = 0, locks = 0, depots = 0, coast = 0, sea = 0;
	for (local y = -25; y <= 25; y++) {
		for (local x = -25; x <= 25; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			local slope = AITile.GetSlope(t);
			local inclined = slope == AITile.SLOPE_NE || slope == AITile.SLOPE_SE || slope == AITile.SLOPE_SW || slope == AITile.SLOPE_NW;
			if (canals < 3 && AITile.IsBuildable(t) && (slope == AITile.SLOPE_FLAT || canals == 2 && slope != AITile.SLOPE_FLAT)) {
				local ok = AIMarine.BuildCanal(t);
				RoadLog("canal", ok);
				canals++;
				if (ok) {
					RoadLog("canal again", AIMarine.BuildCanal(t));
					RoadLog(canals == 1 ? "remove canal" : "demolish canal", canals == 1 ? AIMarine.RemoveCanal(t) : AITile.DemolishTile(t));
				}
			}
			if (locks < 3 && (AITile.IsBuildable(t) || AITile.IsCoastTile(t)) && (inclined || locks == 2 && slope != AITile.SLOPE_FLAT)) {
				local ok = AIMarine.BuildLock(t);
				RoadLog("lock", ok);
				locks++;
				if (ok) {
					RoadLog("lock again", AIMarine.BuildLock(t));
					RoadLog("canal on lock", AIMarine.BuildCanal(t));
					local d = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1), AIMap.GetTileIndex(-1, 0), AIMap.GetTileIndex(0, -1)];
					local part = t;
					foreach (o in d) if (AIMarine.IsLockTile(t + o)) part = t + o;
					RoadLog(locks == 1 ? "remove lock" : "demolish lock part", locks == 1 ? AIMarine.RemoveLock(t) : AITile.DemolishTile(part));
				}
			}
			if (depots < 2 && AITile.IsWaterTile(t) && AITile.IsWaterTile(t + AIMap.GetTileIndex(1, 0))) {
				local ok = AIMarine.BuildWaterDepot(t, t + AIMap.GetTileIndex(1, 0));
				RoadLog("ship depot", ok);
				if (ok) {
					depots++;
					RoadLog(depots == 1 ? "remove ship depot" : "demolish ship depot", depots == 1 ? AIMarine.RemoveWaterDepot(t) : AITile.DemolishTile(t + AIMap.GetTileIndex(1, 0)));
				}
			}
			if (depots < 3 && AITile.IsBuildable(t) && AITile.IsBuildable(t + AIMap.GetTileIndex(0, 1)) && depots == 2) {
				RoadLog("ship depot on land", AIMarine.BuildWaterDepot(t, t + AIMap.GetTileIndex(0, 1)));
				depots++;
			}
			if (coast < 2 && AITile.IsCoastTile(t)) {
				RoadLog("demolish coast", AITile.DemolishTile(t));
				coast++;
			}
			if (sea < 2 && AITile.IsSeaTile(t)) {
				RoadLog("demolish sea", AITile.DemolishTile(t));
				sea++;
			}
		}
	}
	/* A canal along a stretch of land, removed again. */
	local t = loc + AIMap.GetTileIndex(6, 6);
	if (AIMap.IsValidTile(t)) {
		local ok = AIMarine.BuildCanal(t);
		RoadLog("canal stretch", ok);
		if (ok) RoadLog("remove canal stretch", AIMarine.RemoveCanal(t));
	}
}

/** Road stops: drive-through stops on straight town roads (again, as truck stops, in the wrong direction, on
 * junctions), bay stops beside them, removed again, and the stops of the other company. */
function TestAI::StationExercises(town)
{
	if (town == null) return;
	local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1);
	local loc = AITown.GetLocation(town);
	/* Rail stations over track (and signals), extended, rotated, adjoining two stations, partly removed with and
	 * without their track, demolished. */
	foreach (o in [[-14, 6], [6, -14], [14, 8], [-8, 14], [18, -4], [-4, 18], [-18, -18], [20, 20]]) {
		local a = loc + AIMap.GetTileIndex(o[0], o[1]);
		local free = true;
		for (local y = 0; y <= 3 && free; y++) for (local x = -1; x <= 5 && free; x++) free = AIMap.IsValidTile(a + x * dx + y * dy) && AITile.IsBuildable(a + x * dx + y * dy);
		if (!free) continue;
		if (!AIRail.BuildRail(a - dx, a, a + 5 * dx)) { RoadLog("track for station " + a, false); continue; }
		RoadLog("signal for station", AIRail.BuildSignal(a + 3 * dx, a + 2 * dx, AIRail.SIGNALTYPE_NORMAL));
		RoadLog("station over track", AIRail.BuildRailStation(a, AIRail.RAILTRACK_NE_SW, 1, 3, AIStation.STATION_NEW));
		local st = AIStation.GetStationID(a);
		RoadLog("station over signals", AIRail.BuildRailStation(a, AIRail.RAILTRACK_NE_SW, 1, 4, st));
		RoadLog("station extended", AIRail.BuildRailStation(a + dy, AIRail.RAILTRACK_NE_SW, 1, 3, st));
		RoadLog("station rotated", AIRail.BuildRailStation(a, AIRail.RAILTRACK_NW_SE, 2, 2, st));
		RoadLog("other station", AIRail.BuildRailStation(a + 3 * dy, AIRail.RAILTRACK_NE_SW, 1, 3, AIStation.STATION_NEW));
		RoadLog("station over two stations", AIRail.BuildRailStation(a + dy, AIRail.RAILTRACK_NE_SW, 3, 3, AIStation.STATION_JOIN_ADJACENT));
		RoadLog("remove keeping rail", AIRail.RemoveRailStationTileRectangle(a, a + dx, true));
		RoadLog("remove with rail", AIRail.RemoveRailStationTileRectangle(a + dy, a + dy + 2 * dx, false));
		RoadLog("remove nothing", AIRail.RemoveRailStationTileRectangle(a + 5 * dx, a + 5 * dx, false));
		RoadLog("demolish station", AITile.DemolishTile(a + 3 * dy));
		RoadLog("rail waypoint", AIRail.BuildRailWaypoint(a + 4 * dx));
		RoadLog("rail waypoint again", AIRail.BuildRailWaypoint(a + 4 * dx));
		RoadLog("rail waypoint on station", AIRail.BuildRailWaypoint(a + 2 * dy));
		RoadLog("rail waypoint on land", AIRail.BuildRailWaypoint(a - 2 * dy));
		if (AIRail.BuildRail(a - dy - dx, a - dy, a - dy - dy)) RoadLog("rail waypoint on a curve", AIRail.BuildRailWaypoint(a - dy));
		RoadLog("remove rail waypoint", AIRail.RemoveRailWaypointTileRectangle(a + 4 * dx, a + 5 * dx, true));
		break;
	}
	/* Rail waypoints on slopes along rail. */
	local slopes = 0;
	for (local y = -20; y <= 20 && slopes < 2; y++) {
		for (local x = -20; x <= 20 && slopes < 2; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t) || !AITile.IsBuildable(t) || AITile.GetSlope(t) == AITile.SLOPE_FLAT) continue;
			if (!AIRail.BuildRailTrack(t, AIRail.RAILTRACK_NE_SW)) continue;
			slopes++;
			RoadLog("rail waypoint on slope " + AITile.GetSlope(t), AIRail.BuildRailWaypoint(t));
		}
	}
	/* Buoys on water near the town, on land and coast; removed or demolished. */
	local buoys = 0, land = 0, coast = 0, tries = 0;
	for (local y = -30; y <= 30; y++) {
		for (local x = -30; x <= 30; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			if (buoys < 2 && tries < 6 && AITile.IsWaterTile(t)) {
				tries++;
				local ok = AIMarine.BuildBuoy(t);
				RoadLog("buoy", ok);
				if (!ok) continue;
				buoys++;
				RoadLog("buoy again", AIMarine.BuildBuoy(t));
				RoadLog(buoys == 1 ? "remove buoy" : "demolish buoy", buoys == 1 ? AIMarine.RemoveBuoy(t) : AITile.DemolishTile(t));
			} else if (land < 1 && AITile.IsBuildable(t)) {
				land++;
				RoadLog("buoy on land", AIMarine.BuildBuoy(t));
			} else if (coast < 2 && AITile.IsCoastTile(t)) {
				coast++;
				RoadLog("buoy on coast", AIMarine.BuildBuoy(t));
			}
		}
	}
	/* Docks on the coast near the town, removed again; a small airport, demolished. */
	local docks = 0;
	for (local y = -30; y <= 30 && docks < 2; y++) {
		for (local x = -30; x <= 30 && docks < 2; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t) || !AITile.IsCoastTile(t) && !AITile.IsBuildable(t)) continue;
			local slope = AITile.GetSlope(t);
			if (slope != AITile.SLOPE_NE && slope != AITile.SLOPE_SE && slope != AITile.SLOPE_SW && slope != AITile.SLOPE_NW) continue;
			local ok = AIMarine.BuildDock(t, AIStation.STATION_NEW);
			RoadLog("dock " + t, ok);
			if (!ok) continue;
			docks++;
			RoadLog("dock again", AIMarine.BuildDock(t, AIStation.STATION_NEW));
			RoadLog("remove dock", docks == 1 ? AIMarine.RemoveDock(t) : AITile.DemolishTile(t));
		}
	}
	foreach (o in [[12, 12], [-16, 10], [10, -16], [-20, -20]]) {
		local t = loc + AIMap.GetTileIndex(o[0], o[1]);
		if (!AIMap.IsValidTile(t)) continue;
		local ok = AIAirport.BuildAirport(t, AIAirport.AT_SMALL, AIStation.STATION_NEW);
		RoadLog("airport " + t, ok);
		if (!ok) continue;
		RoadLog("demolish airport", AITile.DemolishTile(t + AIMap.GetTileIndex(1, 1)));
		break;
	}
	local stops = 0, junctions = 0, others = 0;
	for (local y = -10; y <= 10; y++) {
		for (local x = -10; x <= 10; x++) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			if (AIRoad.IsRoadStationTile(t) && AITile.GetOwner(t) != AICompany.ResolveCompanyID(AICompany.COMPANY_SELF) && others < 2) {
				others++;
				RoadLog("remove stop of others " + t, AIRoad.RemoveRoadStation(t));
				continue;
			}
			if (!AIRoad.IsRoadTile(t) || AIRoad.IsRoadStationTile(t) || AIRoad.IsRoadDepotTile(t) || AIBridge.IsBridgeTile(t) || AITunnel.IsTunnelTile(t)) continue;
			local n = 0;
			foreach (d in [dx, dy, -dx, -dy]) if (AIRoad.AreRoadTilesConnected(t, t + d)) n++;
			local d = AIRoad.AreRoadTilesConnected(t, t + dx) && AIRoad.AreRoadTilesConnected(t, t - dx) ? dx :
					AIRoad.AreRoadTilesConnected(t, t + dy) && AIRoad.AreRoadTilesConnected(t, t - dy) ? dy : null;
			if (n >= 3 && junctions < 2) {
				junctions++;
				RoadLog("stop on junction " + t, AIRoad.BuildDriveThroughRoadStation(t, t + (d == null ? dx : d), AIRoad.ROADVEHTYPE_BUS, AIStation.STATION_NEW));
				continue;
			}
			if (n != 2 || d == null || stops >= 3) continue;
			local perp = d == dx ? dy : dx;
			if (!AIRoad.BuildDriveThroughRoadStation(t, t + d, AIRoad.ROADVEHTYPE_BUS, AIStation.STATION_NEW)) {
				RoadLog("drive-through stop " + t, false);
				continue;
			}
			stops++;
			RoadLog("drive-through stop " + t, true);
			RoadLog("same stop", AIRoad.BuildDriveThroughRoadStation(t, t - d, AIRoad.ROADVEHTYPE_BUS, AIStation.GetStationID(t)));
			RoadLog("truck stop on bus stop", AIRoad.BuildDriveThroughRoadStation(t, t + d, AIRoad.ROADVEHTYPE_TRUCK, AIStation.STATION_NEW));
			RoadLog("stop in the other direction", AIRoad.BuildDriveThroughRoadStation(t, t + perp, AIRoad.ROADVEHTYPE_BUS, AIStation.GetStationID(t)));
			/* A bay stop beside the road, facing it. */
			foreach (side in [perp, -perp]) {
				if (!AITile.IsBuildable(t + side)) continue;
				local ok = AIRoad.BuildRoadStation(t + side, t, AIRoad.ROADVEHTYPE_TRUCK, AIStation.STATION_JOIN_ADJACENT);
				RoadLog("bay stop " + (t + side), ok);
				if (ok) RoadLog("remove bay stop", AIRoad.RemoveRoadStation(t + side));
				break;
			}
			if (stops != 2) RoadLog("remove drive-through stop", AIRoad.RemoveRoadStation(t));
		}
	}
}

/** Bridges and tunnels: rail and road bridges over the first rail line replaced by the other bridge types, a bridge
 * ramp under another bridge, aqueducts over valleys, rail and road tunnels into hills, converted and removed. */
function TestAI::TunnelBridgeExercises(town)
{
	local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1);
	if (rail_path != null) {
		local done = 0;
		for (local k = 12; k < rail_path.len() - 12 && done < 2; k += 4) {
			local t = rail_path[k];
			local tracks = AIRail.GetRailTracks(t);
			local perp = tracks == AIRail.RAILTRACK_NE_SW ? dy : tracks == AIRail.RAILTRACK_NW_SE ? dx : null;
			if (perp == null) continue;
			local along = perp == dx ? dy : dx;
			local vt = done == 0 ? AIVehicle.VT_RAIL : AIVehicle.VT_ROAD;
			local a = null, b = null, bridges = null;
			foreach (len in [2, 3, 4]) {
				bridges = AIBridgeList_Length(2 * len + 1);
				if (bridges.IsEmpty()) continue;
				local ok = AIBridge.BuildBridge(vt, bridges.Begin(), t - len * perp, t + len * perp);
				RoadLog("bridge " + vt + " over " + t + " length " + len, ok);
				if (ok) { a = t - len * perp; b = t + len * perp; break; }
			}
			if (a == null) continue;
			done++;
			RoadLog("same bridge", AIBridge.BuildBridge(vt, bridges.Begin(), a, b));
			foreach (type, _ in bridges) RoadLog("replace bridge by " + type, AIBridge.BuildBridge(vt, type, b, a));
			RoadLog("ramp under the bridge", AIBridge.BuildBridge(AIVehicle.VT_ROAD, bridges.Begin(), t - perp, t - perp + 4 * along));
			RoadLog("bridge across the bridge", AIBridge.BuildBridge(AIVehicle.VT_ROAD, bridges.Begin(), t - perp - 2 * along, t - perp + 2 * along));
			if (vt == AIVehicle.VT_RAIL) {
				local types = AIRailTypeList();
				if (types.Count() > 1) {
					local current = AIRail.GetCurrentRailType();
					types.RemoveItem(current);
					RoadLog("convert rail bridge", AIRail.ConvertRailType(a, b, types.Begin()));
					RoadLog("convert rail bridge back", AIRail.ConvertRailType(b, a, current));
				}
				RoadLog("remove rail bridge", AIBridge.RemoveBridge(b));
			} else {
				RoadLog("demolish road bridge", AITile.DemolishTile(a));
			}
		}
	}
	if (town == null) return;
	local loc = AITown.GetLocation(town);
	RoadLog("tunnel on flat land", AITunnel.BuildTunnel(AIVehicle.VT_RAIL, loc));
	local tunnels = 0, aqueducts = 0;
	for (local y = -24; y <= 24 && (tunnels < 4 || aqueducts < 2); y += 3) {
		for (local x = -24; x <= 24 && (tunnels < 4 || aqueducts < 2); x += 3) {
			local t = loc + AIMap.GetTileIndex(x, y);
			if (!AIMap.IsValidTile(t)) continue;
			local slope = AITile.GetSlope(t);
			local up = slope == AITile.SLOPE_NE ? -dx : slope == AITile.SLOPE_SW ? dx : slope == AITile.SLOPE_NW ? -dy : slope == AITile.SLOPE_SE ? dy : null;
			if (up == null || !AITile.IsBuildable(t)) continue;
			/* An aqueduct over the valley below. */
			if (aqueducts < 2) {
				for (local len = 2; len <= 8; len++) {
					local e = t - len * up;
					if (!AIMap.IsValidTile(e) || AITile.GetSlope(e) != AITile.GetComplementSlope(slope)) continue;
					local ok = AIBridge.BuildBridge(AIVehicle.VT_WATER, 0, t, e);
					RoadLog("aqueduct " + t + " " + e, ok);
					if (ok) {
						aqueducts++;
						RoadLog("remove aqueduct", aqueducts == 1 ? AIBridge.RemoveBridge(e) : AITile.DemolishTile(t));
					}
					break;
				}
			}
			if (tunnels >= 4) continue;
			local vt = tunnels % 2 == 0 ? AIVehicle.VT_RAIL : AIVehicle.VT_ROAD;
			local ok = AITunnel.BuildTunnel(vt, t);
			RoadLog("tunnel " + vt + " at " + t, ok);
			if (!ok) continue;
			tunnels++;
			local e = AITunnel.GetOtherTunnelEnd(t);
			RoadLog("tunnel again", AITunnel.BuildTunnel(vt, t));
			if (vt == AIVehicle.VT_RAIL) {
				local types = AIRailTypeList();
				if (types.Count() > 1) {
					local current = AIRail.GetCurrentRailType();
					types.RemoveItem(current);
					RoadLog("convert tunnel", AIRail.ConvertRailType(t, e, types.Begin()));
					RoadLog("convert tunnel back", AIRail.ConvertRailType(e, t, current));
				}
			}
			if (tunnels <= 2) RoadLog("remove tunnel", tunnels == 1 ? AITunnel.RemoveTunnel(e) : AITile.DemolishTile(t));
		}
	}
}

/** Track building near the biggest town: a drag on free land, crossing and corner tracks, signals in the way, a train
 * depot built, rotated and built again, removals, a level crossing over a town road and track on the coast. */
function TestAI::RailExercises(town)
{
	if (town == null) return;
	local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1);
	local loc = AITown.GetLocation(town);
	foreach (o in [[12, 4], [4, 12], [-12, 4], [4, -12], [14, 14], [-14, -14], [16, -6], [-6, 16]]) {
		local s = loc + AIMap.GetTileIndex(o[0], o[1]);
		local free = true;
		for (local k = -1; k <= 6 && free; k++) free = AITile.IsBuildable(s + k * dx) && AITile.IsBuildable(s + k * dx + dy);
		if (!free) continue;
		if (!AIRail.BuildRail(s - dx, s, s + 6 * dx)) { RoadLog("rail drag " + s, false); continue; }
		RoadLog("rail drag " + s, true);
		/* Another rail type on the track: converted when its engines are not powered on the present one. */
		local railtypes = AIRailTypeList();
		if (railtypes.Count() > 1) {
			local current = AIRail.GetCurrentRailType();
			railtypes.RemoveItem(current);
			AIRail.SetCurrentRailType(railtypes.Begin());
			local other = railtypes.Begin();
			/* Both orders on the drag: one of them converts the track. */
			foreach (k, types in [[other, current], [current, other]]) {
				local t = s + (5 - k) * dx;
				RoadLog("convert to " + types[0], AIRail.ConvertRailType(t, t, types[0]));
				AIRail.SetCurrentRailType(types[1]);
				RoadLog("rail type " + types[1] + " over " + AIRail.GetRailType(t), AIRail.BuildRailTrack(t, AIRail.RAILTRACK_NW_NE));
				RoadLog("rail type now " + AIRail.GetRailType(t), true);
			}
			AIRail.SetCurrentRailType(current);
		}
		RoadLog("crossing track", AIRail.BuildRailTrack(s + 2 * dx, AIRail.RAILTRACK_NW_SE));
		RoadLog("crossing track again", AIRail.BuildRailTrack(s + 2 * dx, AIRail.RAILTRACK_NW_SE));
		RoadLog("corner track", AIRail.BuildRailTrack(s + 3 * dx, AIRail.RAILTRACK_NW_NE));
		RoadLog("signal", AIRail.BuildSignal(s + 4 * dx, s + 5 * dx, AIRail.SIGNALTYPE_NORMAL));
		RoadLog("track over signal", AIRail.BuildRailTrack(s + 4 * dx, AIRail.RAILTRACK_NW_SE));
		RoadLog("parallel track by signal", AIRail.BuildRailTrack(s + 4 * dx, AIRail.RAILTRACK_NW_NE));
		RoadLog("signal again path", AIRail.BuildSignal(s + 4 * dx, s + 5 * dx, AIRail.SIGNALTYPE_PBS));
		RoadLog("signal again entry", AIRail.BuildSignal(s + 4 * dx, s + 5 * dx, AIRail.SIGNALTYPE_ENTRY));
		RoadLog("signal again two-way", AIRail.BuildSignal(s + 4 * dx, s + 3 * dx, AIRail.SIGNALTYPE_NORMAL_TWOWAY));
		RoadLog("remove signal", AIRail.RemoveSignal(s + 4 * dx, s + 5 * dx));
		RoadLog("remove signal again", AIRail.RemoveSignal(s + 4 * dx, s + 5 * dx));
		RoadLog("signal back", AIRail.BuildSignal(s + 4 * dx, s + 5 * dx, AIRail.SIGNALTYPE_NORMAL));
		RoadLog("remove signalled track", AIRail.RemoveRailTrack(s + 4 * dx, AIRail.RAILTRACK_NE_SW));
		RoadLog("remove crossing track", AIRail.RemoveRailTrack(s + 2 * dx, AIRail.RAILTRACK_NE_SW));
		RoadLog("remove missing track", AIRail.RemoveRailTrack(s + 2 * dx, AIRail.RAILTRACK_NE_SW));
		RoadLog("train depot", AIRail.BuildRailDepot(s + dy, s));
		RoadLog("rotate train depot", AIRail.BuildRailDepot(s + dy, s + dy + dx));
		RoadLog("same train depot", AIRail.BuildRailDepot(s + dy, s + dy + dx));
		RoadLog("track on depot", AIRail.BuildRailTrack(s + dy, AIRail.RAILTRACK_NE_SW));
		RoadLog("remove rail drag", AIRail.RemoveRail(s - dx, s, s + 3 * dx));
		RoadLog("remove rail drag again", AIRail.RemoveRail(s - dx, s, s + 3 * dx));
		RoadLog("rail drag over obstacles", AIRail.BuildRailTrack(s + 5 * dx, AIRail.RAILTRACK_NE_SW));
		RoadLog("demolish track", AITile.DemolishTile(s + 5 * dx));
		RoadLog("demolish train depot", AITile.DemolishTile(s + dy));
		/* Diagonal drags of non-diagonal track, then removed. */
		foreach (d in [[-dx, 3 * dx + 3 * dy], [-dy, 3 * dx + 3 * dy], [dx, -3 * dx + 3 * dy]]) {
			local t = s + 3 * dy;
			local ok = AIRail.BuildRail(t + d[0], t, t + d[1]);
			RoadLog("diagonal drag", ok);
			if (ok) RoadLog("remove diagonal drag", AIRail.RemoveRail(t + d[0], t, t + d[1]));
		}
		break;
	}
	/* A level crossing over a straight town road, then removed. */
	local crossings = 0;
	foreach (t, _ in TilesAround(town, 6)) {
		if (crossings >= 2) break;
		if (!AIRoad.IsRoadTile(t) || AIRoad.IsRoadStationTile(t) || AIRoad.IsRoadDepotTile(t)) continue;
		local x = AIRoad.AreRoadTilesConnected(t, t + dx) && AIRoad.AreRoadTilesConnected(t, t - dx);
		local y = AIRoad.AreRoadTilesConnected(t, t + dy) && AIRoad.AreRoadTilesConnected(t, t - dy);
		if (x == y) continue;
		local track = x ? AIRail.RAILTRACK_NW_SE : AIRail.RAILTRACK_NE_SW;
		local ok = AIRail.BuildRailTrack(t, track);
		RoadLog("rail over road " + t, ok);
		if (ok) {
			crossings++;
			RoadLog("rail over crossing again", AIRail.BuildRailTrack(t, track));
			RoadLog("remove rail of crossing", AIRail.RemoveRailTrack(t, track));
		}
	}
	/* The rail type of the whole first line converted (stations, depot, crossings), and back. */
	local types = AIRailTypeList();
	if (rail_path != null && types.Count() > 1) {
		local current = AIRail.GetCurrentRailType();
		types.RemoveItem(current);
		local a = rail_path[0], b = rail_path[rail_path.len() - 1];
		local x0 = Min(AIMap.GetTileX(a), AIMap.GetTileX(b)) - 4, y0 = Min(AIMap.GetTileY(a), AIMap.GetTileY(b)) - 4;
		local x1 = Max(AIMap.GetTileX(a), AIMap.GetTileX(b)) + 4, y1 = Max(AIMap.GetTileY(a), AIMap.GetTileY(b)) + 4;
		local from = AIMap.GetTileIndex(Max(x0, 1), Max(y0, 1)), to = AIMap.GetTileIndex(Min(x1, AIMap.GetMapSizeX() - 2), Min(y1, AIMap.GetMapSizeY() - 2));
		RoadLog("convert line to " + types.Begin(), AIRail.ConvertRailType(from, to, types.Begin()));
		RoadLog("convert line back to " + current, AIRail.ConvertRailType(from, to, current));
	}
	/* Track on coast tiles, then removed. */
	local coast = AITileList();
	coast.AddRectangle(loc - AIMap.GetTileIndex(20, 20), loc + AIMap.GetTileIndex(20, 20));
	coast.Valuate(AITile.IsCoastTile); coast.KeepValue(1);
	local n = 0;
	foreach (t, _ in coast) {
		if (n >= 3) break;
		n++;
		foreach (track in [AIRail.RAILTRACK_NE_SW, AIRail.RAILTRACK_NW_SE, AIRail.RAILTRACK_NW_NE, AIRail.RAILTRACK_SW_SE, AIRail.RAILTRACK_NW_SW, AIRail.RAILTRACK_NE_SE]) {
			if (AIRail.BuildRailTrack(t, track)) {
				RoadLog("coast track " + t + " " + track, true);
				RoadLog("remove coast track", AIRail.RemoveRailTrack(t, track));
				break;
			}
		}
	}
}

/** Exercise the vehicle commands: names, clones, refits and the errors of moving vehicles. */
function TestAI::VehicleExercises()
{
	local bus = null, air = null;
	foreach (line in lines) {
		if (bus == null && line.kind == "bus" && line.vehicles.len() > 1) bus = line;
		if (air == null && line.kind == "air" && line.vehicles.len() > 0) air = line;
	}
	if (bus != null) {
		local v = bus.vehicles[0], w = bus.vehicles[1];
		Log("veh: name " + AIVehicle.SetName(v, "Bus 7") + " dup " + AIVehicle.SetName(w, "Bus 7") + " " + AIError.GetLastErrorString());
		Log("veh: long name " + AIVehicle.SetName(w, "abcdefghijklmnopqrstuvwxyz0123456789") + " " + AIError.GetLastErrorString());
		Log("veh: sell running " + AIVehicle.SellVehicle(v) + " " + AIError.GetLastErrorString());
		Log("veh: refit running " + AIVehicle.RefitVehicle(v, bus.cargo) + " " + AIError.GetLastErrorString());
		foreach (n in ["", "Coach", "Coach 007", "Bus 7"]) {
			if (n != "") AIVehicle.SetName(w, n);
			foreach (i in [0, 1]) {
				local c = AIVehicle.CloneVehicle(bus.depot, w, i == 0);
				if (!AIVehicle.IsValidVehicle(c)) { Log("veh: clone failed " + AIError.GetLastErrorString()); continue; }
				Log("veh: clone " + c + " name " + AIVehicle.GetName(c));
				if (i == 1) AIVehicle.SellVehicle(c);
				else bus.vehicles.append(c);
			}
		}
	}
	if (bus != null) {
		local v = bus.vehicles[0];
		foreach (k in [0, 1, 2]) Log("veh: mass " + k + " " + AIVehicle.SendVehicleToDepotForServicing(v) + " " + AIError.GetLastErrorString());
		local c = AIVehicle.CloneVehicle(bus.depot, v, true);
		if (AIVehicle.IsValidVehicle(c)) {
			foreach (k in [3, 4, 5]) Log("veh: mass " + k + " " + AIVehicle.SendVehicleToDepotForServicing(c) + " " + AIError.GetLastErrorString());
		}
	}
	if (air != null) {
		foreach (v in air.vehicles) {
			local ok = AIVehicle.StartStopVehicle(v);
			Log("veh: stop aircraft " + ok + " " + AIError.GetLastErrorString());
			if (ok) AIVehicle.StartStopVehicle(v);
		}
	}
	if (bus != null) {
		local sign = AISign.BuildSign(bus.a, "Test sign");
		Log("misc: sign " + AISign.IsValidSign(sign) + " rename " + AISign.SetName(sign, "Renamed sign") + " " + AISign.GetName(sign) + " remove " + AISign.RemoveSign(sign));
	}
	/* Refit a vehicle of each kind to every cargo it can carry. */
	local done = {};
	foreach (line in lines) {
		if (line.kind in done) continue;
		done[line.kind] <- true;
		local vt = line.kind == "rail" ? AIVehicle.VT_RAIL : line.kind == "ship" ? AIVehicle.VT_WATER : line.kind == "air" ? AIVehicle.VT_AIR : AIVehicle.VT_ROAD;
		local engines = AIEngineList(vt);
		foreach (e, _ in engines) {
			if (!AIEngine.IsBuildable(e)) continue;
			local cargos = [];
			foreach (c, _ in AICargoList()) if (AIEngine.CanRefitCargo(e, c)) cargos.append(c);
			if (cargos.len() < 2) continue;
			local v = AIVehicle.BuildVehicle(line.depot, e);
			if (!AIVehicle.IsValidVehicle(v)) continue;
			foreach (c in cargos) {
				Log("veh: refit " + e + " to " + c + " capacity " + AIVehicle.GetRefitCapacity(v, c) + " ok " + AIVehicle.RefitVehicle(v, c) + " now " + AIVehicle.GetCapacity(v, c));
			}
			Log("veh: sell refitted " + AIVehicle.SellVehicle(v));
			break;
		}
	}
}

/** Exercise the group commands: hierarchy, vehicles, statistics, liveries and flags. */
function TestAI::GroupExercises()
{
	local bus = null;
	foreach (line in lines) if (bus == null && line.kind == "bus" && line.vehicles.len() > 1) bus = line;
	local g1 = AIGroup.CreateGroup(AIVehicle.VT_ROAD, AIGroup.GROUP_INVALID);
	local g2 = AIGroup.CreateGroup(AIVehicle.VT_ROAD, g1);
	local g3 = AIGroup.CreateGroup(AIVehicle.VT_ROAD, g2);
	local ga = AIGroup.CreateGroup(AIVehicle.VT_AIR, AIGroup.GROUP_INVALID);
	Log("group: created " + AIGroup.IsValidGroup(g1) + " " + AIGroup.IsValidGroup(g2) + " " + AIGroup.IsValidGroup(g3) + " " + AIGroup.IsValidGroup(ga));
	Log("group: air under road " + AIGroup.IsValidGroup(AIGroup.CreateGroup(AIVehicle.VT_AIR, g1)) + " " + AIError.GetLastErrorString());
	Log("group: recursion " + AIGroup.SetParent(g1, g3) + " " + AIError.GetLastErrorString());
	Log("group: self " + AIGroup.SetParent(g1, g1) + " " + AIError.GetLastErrorString());
	Log("group: other type " + AIGroup.SetParent(g1, ga) + " " + AIError.GetLastErrorString());
	Log("group: move up " + AIGroup.SetParent(g3, g1) + " same " + AIGroup.SetParent(g3, g1) + " parent " + AIGroup.GetParent(g3));
	Log("group: name " + AIGroup.SetName(g1, "Buses") + " " + AIGroup.GetName(g1));
	if (bus != null) {
		Log("group: move " + AIGroup.MoveVehicle(g2, bus.vehicles[0]) + " " + AIGroup.MoveVehicle(g3, bus.vehicles[1]) + " wrong type " + AIGroup.MoveVehicle(ga, bus.vehicles[0]) + " " + AIError.GetLastErrorString());
		Log("group: vehicles " + AIGroup.GetNumVehicles(g1, AIVehicle.VT_ROAD) + " " + AIGroup.GetNumVehicles(g2, AIVehicle.VT_ROAD) + " engines " + AIGroup.GetNumEngines(g1, bus.engine) + " " + AIGroup.GetNumEngines(AIGroup.GROUP_ALL, bus.engine) + " usage " + AIGroup.GetCurrentUsage(g1));
	}
	Log("group: protection " + AIGroup.EnableAutoReplaceProtection(g1, true) + " " + AIGroup.GetAutoReplaceProtection(g2));
	Log("group: colours " + AIGroup.SetPrimaryColour(g2, AICompany.COLOUR_RED) + " " + AIGroup.SetSecondaryColour(g3, AICompany.COLOUR_INVALID) + " " + AIGroup.GetPrimaryColour(g2));
	Log("group: wagon removal " + AIGroup.EnableWagonRemoval(true) + " " + AIGroup.HasWagonRemoval());
	Log("group: delete " + AIGroup.DeleteGroup(g1) + " " + AIGroup.IsValidGroup(g3) + " " + AIGroup.DeleteGroup(ga));
}

/** Exercise autoreplace and autorenew: rules between engines of each kind, wrong groups and engines. */
function TestAI::ReplaceExercises()
{
	local done = {};
	local rich = AICompany.GetBankBalance(AICompany.COMPANY_SELF) > 1000000000;
	foreach (line in lines) {
		if (line.kind in done) continue;
		done[line.kind] <- true;
		local vt = AIEngine.GetVehicleType(line.engine);
		/* Engines of the same kind with the cargo of the line first, then a few others. */
		local good = [], bad = [];
		foreach (e, _ in AIEngineList(vt)) {
			if (e == line.engine || !AIEngine.IsBuildable(e)) continue;
			local same = AIEngine.IsWagon(e) == AIEngine.IsWagon(line.engine) && (AIEngine.GetCargoType(e) == line.cargo || AIEngine.CanRefitCargo(e, line.cargo));
			if (same && good.len() < 4) good.append(e);
			if (!same && bad.len() < 2) bad.append(e);
		}
		foreach (e in bad) good.append(e);
		foreach (e in good) {
			local ok = AIGroup.SetAutoReplace(AIGroup.GROUP_ALL, line.engine, e);
			Log("replace: " + line.kind + " " + line.engine + " -> " + e + " " + ok + " " + AIError.GetLastErrorString());
			/* Keep the rules only with infinite money, so that the vehicles are replaced at their next depot visit. */
			if (ok && !rich) AIGroup.StopAutoReplace(AIGroup.GROUP_ALL, line.engine);
		}
		if (line.wagon != null) {
			foreach (e, _ in AIEngineList(vt)) {
				if (e == line.wagon || !AIEngine.IsBuildable(e) || !AIEngine.IsWagon(e)) continue;
				Log("replace: wagon " + line.wagon + " -> " + e + " " + AIGroup.SetAutoReplace(AIGroup.GROUP_DEFAULT, line.wagon, e));
			}
			AIGroup.StopAutoReplace(AIGroup.GROUP_DEFAULT, line.wagon);
		}
	}
	local ga = AIGroup.CreateGroup(AIVehicle.VT_AIR, AIGroup.GROUP_INVALID);
	foreach (line in lines) if (line.kind == "bus") {
		Log("replace: wrong group " + AIGroup.SetAutoReplace(ga, line.engine, line.engine) + " bad engine " + AIGroup.SetAutoReplace(AIGroup.GROUP_ALL, 60000, line.engine) + " stop " + AIGroup.StopAutoReplace(AIGroup.GROUP_ALL, 60000));
		break;
	}
	AIGroup.DeleteGroup(ga);
	Log("company: name " + AICompany.SetName("TestAI") + " " + AIError.GetLastErrorString() + " president " + AICompany.SetPresidentName("Test President") + " " + AICompany.GetPresidentName(AICompany.COMPANY_SELF));
	foreach (c in [AICompany.COLOUR_RED, AICompany.COLOUR_BLUE, AICompany.COLOUR_INVALID]) {
		Log("company: livery " + c + " " + AICompany.SetPrimaryLiveryColour(AICompany.LS_DEFAULT, c) + " " + AICompany.SetSecondaryLiveryColour(AICompany.LS_BUS, c) + " " + AICompany.SetPrimaryLiveryColour(AICompany.LS_STEAM, c));
	}
	if (rich) Log("replace: renew " + AICompany.SetAutoRenewMonths(-12) + " " + AICompany.SetAutoRenewStatus(true));
}

function TestAI::TownAction(town, n)
{
	if (town == null) return;
	/* The most expensive actions first, so they are used whenever the company can afford them. */
	local actions = [AITown.TOWN_ACTION_BUILD_STATUE, AITown.TOWN_ACTION_BUY_RIGHTS, AITown.TOWN_ACTION_FUND_BUILDINGS,
			AITown.TOWN_ACTION_BRIBE, AITown.TOWN_ACTION_ROAD_REBUILD, AITown.TOWN_ACTION_ADVERTISE_LARGE,
			AITown.TOWN_ACTION_ADVERTISE_MEDIUM, AITown.TOWN_ACTION_ADVERTISE_SMALL];
	for (local k = 0; k < actions.len(); k++) {
		local action = actions[(n + k) % actions.len()];
		if (!AITown.IsActionAvailable(town, action)) continue;
		if (!AITown.PerformTownAction(town, action)) Log("town action " + action + " failed: " + AIError.GetLastErrorString()); else Log("town action " + action + " done");
		return;
	}
}

function TestAI::Start()
{
	AICompany.SetName("TestAI");
	AICompany.SetLoanAmount(AICompany.GetMaxLoanAmount());
	AIRoad.SetCurrentRoadType(BaseRoadType(AIRoad.ROADTRAMTYPES_ROAD));
	AIRail.SetCurrentRailType(AIRailTypeList().Begin());

	local towns = AITownList();
	towns.Valuate(AITown.GetPopulation); towns.Sort(AIList.SORT_BY_VALUE, false);
	local n = 0;
	local first = null, second = null, third = null, fourth = null;
	foreach (t, _ in towns) {
		if (first == null) first = t; else if (second == null) second = t; else if (third == null) third = t; else if (fourth == null) fourth = t;
		BusLine(t, n);
		if (++n == 6) break;
	}
	/* A headquarters next to the biggest town: it produces passengers and mail for the bus stations around. */
	if (first != null) {
		local loc = AITown.GetLocation(first);
		local built = false;
		for (local d = 3; d < 12 && !built; d++) {
			foreach (o in [[d, 0], [0, d], [-d, 0], [0, -d], [d, d], [-d, -d]]) {
				if (AICompany.BuildCompanyHQ(loc + AIMap.GetTileIndex(o[0], o[1]))) { built = true; Log("headquarters built"); break; }
			}
		}
	}
	for (local k = 0; k < 30 && rail_lines == 0; k++) RailLine();
	if (second != null) AirRoute(first, second, AIAirport.AT_SMALL);
	if (fourth != null) AirRoute(third, fourth, BiggestAirport());
	ShipRoute(towns);

	/* Grow the lines over time, report the state regularly. */
	local round = 0;
	while (true) {
		this.Sleep(500);
		round++;
		AICompany.SetLoanAmount(AICompany.GetMaxLoanAmount());
		if (rail_lines < 2 && rail_attempts < 40 && AICompany.GetBankBalance(AICompany.COMPANY_SELF) > 60000) RailLine();
		/* Use the local authority actions of the biggest towns each round, before buying vehicles. */
		if (round == 3) RoadExercises(first);
		if (round == 4) RailExercises(first);
		if (round == 5) TunnelBridgeExercises(first);
		if (round == 5) StationExercises(first);
		if (round == 5) WaterExercises(first);
		if (round == 5) ObjectExercises(first);
		if (round == 5) TreeExercises(first);
		if (round == 5) RoadConvertExercises(first);
		if (round == 6) VehicleExercises();
		if (round == 6) GroupExercises();
		if (round == 6) ReplaceExercises();
		/* Road waypoints on straight roads of the biggest town (a sign text which builds road waypoints with a
		 * temporary script patch; plain signs otherwise). */
		if (round == 7) {
			local dx = AIMap.GetTileIndex(1, 0), dy = AIMap.GetTileIndex(0, 1), n = 0;
			foreach (t, _ in TilesAround(first, 10)) {
				if (!AIRoad.IsRoadTile(t) || AIRoad.IsRoadStationTile(t) || AIRoad.IsDriveThroughRoadStationTile(t)) continue;
				local x = AIRoad.AreRoadTilesConnected(t, t + dx) && AIRoad.AreRoadTilesConnected(t, t - dx) && !AIRoad.IsRoadTile(t + dy) && !AIRoad.IsRoadTile(t - dy);
				local y = AIRoad.AreRoadTilesConnected(t, t + dy) && AIRoad.AreRoadTilesConnected(t, t - dy) && !AIRoad.IsRoadTile(t + dx) && !AIRoad.IsRoadTile(t - dx);
				if (!x && !y) continue;
				local a = x ? "X" : "Y";
				foreach (text in ["RWP" + a + "1N", "RWP" + a + "1J", "RWP" + a + "2N"]) {
					local sign = AISign.BuildSign(t, text);
					/* With the patch, the result is the one of the waypoint command. */
					Log("road waypoint " + t + " " + text + " " + (typeof(sign) == "bool" ? sign : AISign.IsValidSign(sign)) + " " + AIError.GetLastErrorString());
					if (typeof(sign) != "bool" && AISign.IsValidSign(sign)) AISign.RemoveSign(sign);
				}
				if (++n == 4) break;
			}
		}
		/* Heliports around the biggest town until its authority refuses more airports. */
		if (round == 7) {
			local built = 0, tries = 0;
			foreach (t, _ in TilesAround(first, 20)) {
				if (!AITile.IsBuildableRectangle(t, 1, 1)) continue;
				if (++tries > 40) break;
				if (AIAirport.BuildAirport(t, AIAirport.AT_HELIPORT, AIStation.STATION_NEW)) { built++; continue; }
				local err = AIError.GetLastErrorString();
				if (err != "ERR_STATION_TOO_CLOSE_TO_ANOTHER_STATION" && err != "ERR_LOCAL_AUTHORITY_REFUSES") continue;
				Log("heliport " + t + " refused: " + err + " after " + built);
				if (err == "ERR_LOCAL_AUTHORITY_REFUSES") break;
			}
		}
		/* Build the rail stations again over themselves, with trains in them. */
		if (round >= 7) foreach (line in lines) if (line.kind == "rail") {
			foreach (t in [line.a, line.b]) Log("rail station rebuilt " + AIRail.BuildRailStation(t, AIRail.RAILTRACK_NE_SW, 2, 3, AIStation.GetStationID(t)) + " " + AIError.GetLastErrorString());
		}
		TownAction(round % 2 == 0 ? first : second, round);
		foreach (line in lines) {
			if (line.vehicles.len() < line.max && AICompany.GetBankBalance(AICompany.COMPANY_SELF) > 20000) AddVehicle(line);
		}
		local profit = 0;
		local by_kind = {bus = 0, feeder = 0, air = 0, rail = 0, ship = 0};
		foreach (line in lines) foreach (v in line.vehicles) {
			if (!AIVehicle.IsValidVehicle(v)) continue;
			local p = AIVehicle.GetProfitThisYear(v);
			profit += p;
			by_kind[line.fb == (AIOrder.OF_TRANSFER | AIOrder.OF_NO_LOAD) ? "feeder" : line.kind] += p;
		}
		foreach (line in lines) if (line.kind == "ship" && line.vehicles.len() > 0) {
			local v = line.vehicles[0];
			Log("ship " + v + " at " + AIVehicle.GetLocation(v) + " state " + AIVehicle.GetState(v) + " speed " + AIVehicle.GetCurrentSpeed(v));
		}
		Log("round " + round + " balance " + AICompany.GetBankBalance(AICompany.COMPANY_SELF) + " profit " + profit +
				" (bus " + by_kind.bus + ", feeder " + by_kind.feeder + ", air " + by_kind.air + ", rail " + by_kind.rail + ", ship " + by_kind.ship + ")");
	}
}
