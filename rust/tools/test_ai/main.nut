/* This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
 * A small deterministic AI: bus lines inside the biggest towns and one air route, with more vehicles bought
 * over time. Every action is logged so two builds can be compared. */
class TestAI extends AIController {
	lines = null; ///< Array of [depot, stop_a, stop_b, vehicles[], engine]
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

/** Tiles around a town centre, closest first. */
function TestAI::TilesAround(town, radius)
{
	local c = AITown.GetLocation(town);
	local list = AITileList();
	list.AddRectangle(c - AIMap.GetTileIndex(radius, radius), c + AIMap.GetTileIndex(radius, radius));
	list.Valuate(AIMap.DistanceManhattan, c); list.Sort(AIList.SORT_BY_VALUE, true);
	return list;
}

/** Build a drive through bus stop on a town road tile (the command refuses junctions), away from `avoid`. */
function TestAI::BuildStop(town, avoid)
{
	local dirs = [AIMap.GetTileIndex(1, 0), AIMap.GetTileIndex(0, 1)];
	foreach (t, _ in TilesAround(town, 10)) {
		if ((avoid != null && AIMap.DistanceManhattan(t, avoid) < 4) || !AIRoad.IsRoadTile(t) || AITile.GetSlope(t) != AITile.SLOPE_FLAT) continue;
		foreach (d in dirs) {
			if (AIRoad.BuildDriveThroughRoadStation(t, t + d, AIRoad.ROADVEHTYPE_BUS, AIStation.STATION_NEW)) return t;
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

/** Buy a vehicle for a line and send it. */
function TestAI::AddVehicle(line)
{
	local v = AIVehicle.BuildVehicle(line[0], line[4]);
	if (!AIVehicle.IsValidVehicle(v)) { Log("buy failed: " + AIError.GetLastErrorString()); return false; }
	local cargo = Passengers();
	if (AIVehicle.GetCapacity(v, cargo) == 0) AIVehicle.RefitVehicle(v, cargo);
	if (line[3].len() == 0) {
		AIOrder.AppendOrder(v, line[1], AIOrder.OF_NONE);
		AIOrder.AppendOrder(v, line[2], AIOrder.OF_NONE);
	} else {
		AIOrder.ShareOrders(v, line[3][0]);
	}
	AIVehicle.StartStopVehicle(v);
	line[3].append(v);
	Log("vehicle " + v + " engine " + line[4] + " on line " + line[1] + "-" + line[2]);
	return true;
}

function TestAI::BusLine(town)
{
	local a = BuildStop(town, null);
	if (a == null) { Log("no stop in " + AITown.GetName(town)); return; }
	local b = BuildStop(town, a);
	if (b == null) { Log("no second stop in " + AITown.GetName(town)); return; }
	local depot = BuildDepot(town);
	if (depot == null) { Log("no depot in " + AITown.GetName(town)); return; }
	local engine = PickEngine(AIVehicle.VT_ROAD, Passengers(), false);
	if (engine == null) { Log("no bus"); return; }
	local line = [depot, a, b, [], engine];
	lines.append(line);
	Log("bus line in " + AITown.GetName(town) + ": stops " + a + " " + b + " depot " + depot);
	AddVehicle(line); AddVehicle(line);
}

/** Small airport near a town. */
function TestAI::BuildAirport(town)
{
	local w = AIAirport.GetAirportWidth(AIAirport.AT_SMALL), h = AIAirport.GetAirportHeight(AIAirport.AT_SMALL);
	foreach (t, _ in TilesAround(town, 15)) {
		if (!AITile.IsBuildableRectangle(t, w, h)) continue;
		if (AIAirport.BuildAirport(t, AIAirport.AT_SMALL, AIStation.STATION_NEW)) return t;
	}
	return null;
}

function TestAI::AirRoute(t1, t2)
{
	local a = BuildAirport(t1);
	if (a == null) return;
	local b = BuildAirport(t2);
	if (b == null) return;
	local engine = PickEngine(AIVehicle.VT_AIR, Passengers(), true);
	if (engine == null) { Log("no plane"); return; }
	local line = [AIAirport.GetHangarOfAirport(a), a, b, [], engine];
	lines.append(line);
	Log("air route " + AITown.GetName(t1) + " - " + AITown.GetName(t2) + ": " + a + " " + b);
	AddVehicle(line); AddVehicle(line);
}

function TestAI::Start()
{
	AICompany.SetName("TestAI");
	AICompany.SetLoanAmount(AICompany.GetMaxLoanAmount());
	AIRoad.SetCurrentRoadType(AIRoadTypeList(AIRoad.ROADTRAMTYPES_ROAD).Begin());

	local towns = AITownList();
	towns.Valuate(AITown.GetPopulation); towns.Sort(AIList.SORT_BY_VALUE, false);
	local n = 0;
	local first = null, second = null;
	foreach (t, _ in towns) {
		if (first == null) first = t; else if (second == null) second = t;
		BusLine(t);
		if (++n == 6) break;
	}
	if (second != null) AirRoute(first, second);

	/* Grow the lines over time, report the state regularly. */
	local round = 0;
	while (true) {
		this.Sleep(500);
		round++;
		AICompany.SetLoanAmount(AICompany.GetMaxLoanAmount());
		foreach (line in lines) {
			if (line[3].len() < 6 && AICompany.GetBankBalance(AICompany.COMPANY_SELF) > 20000) AddVehicle(line);
		}
		local profit = 0;
		foreach (line in lines) foreach (v in line[3]) if (AIVehicle.IsValidVehicle(v)) profit += AIVehicle.GetProfitThisYear(v);
		Log("round " + round + " balance " + AICompany.GetBankBalance(AICompany.COMPANY_SELF) + " profit " + profit);
	}
}
