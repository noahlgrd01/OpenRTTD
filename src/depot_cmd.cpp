/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file depot_cmd.cpp %Command Handling for depots. */

#include "stdafx.h"
#include "command_func.h"
#include "depot_base.h"
#include "company_func.h"
#include "string_func.h"
#include "town.h"
#include "vehicle_gui.h"
#include "vehiclelist.h"
#include "window_func.h"
#include "depot_cmd.h"

#include "table/strings.h"

#include "rust/rttd_ffi.h"

#include "safeguards.h"

/**
 * Check whether the given name is globally unique amongst depots.
 * @param name The name to check.
 * @return True if there is no depot with the given name.
 */
static bool IsUniqueDepotName(const std::string &name)
{
	for (const Depot *d : Depot::Iterate()) {
		if (!d->name.empty() && d->name == name) return false;
	}

	return true;
}

/**
 * The checks of a new name in Rust (rust/openrttd/src/command/misc.rs).
 * @param text The name.
 * @param max_chars The maximum length in characters, with the terminator.
 * @param unique Whether the name must be unique: 0 not unique, 1 unique, 2 not needed.
 * @return The result of the checks.
 */
static inline CommandCost RustNameChecks(const std::string &text, uint max_chars, uint8_t unique)
{
	RttdCmdResult res = rttd_name_checks(reinterpret_cast<const uint8_t *>(text.data()), text.size(), max_chars, unique);
	switch (res.status) {
		case 0: return CommandCost();
		case 2: return CommandCost(STR_ERROR_NAME_MUST_BE_UNIQUE);
		default: return CMD_ERROR;
	}
}

/**
 * Rename a depot.
 * @param flags type of operation
 * @param depot_id id of depot
 * @param text the new name or an empty string when resetting to the default
 * @return the cost of this operation or an error
 */
CommandCost CmdRenameDepot(DoCommandFlags flags, DepotID depot_id, const std::string &text)
{
	Depot *d = Depot::GetIfValid(depot_id);
	if (d == nullptr) return CMD_ERROR;

	CommandCost ret = CheckTileOwnership(d->xy);
	if (ret.Failed()) return ret;

	bool reset = text.empty();

	/* The checks of the name are in Rust: rust/openrttd/src/command/misc.rs. */
	ret = RustNameChecks(text, MAX_LENGTH_DEPOT_NAME_CHARS, IsUniqueDepotName(text) ? 1 : 0);
	if (ret.Failed()) return ret;

	if (flags.Test(DoCommandFlag::Execute)) {
		if (reset) {
			d->name.clear();
			MakeDefaultName(d);
		} else {
			d->name = text;
		}

		/* Update the orders and depot */
		SetWindowClassesDirty(WindowClass::VehicleOrders);
		SetWindowDirty(WindowClass::VehicleDepot, d->xy);

		/* Update the depot list */
		VehicleType vt = GetDepotVehicleType(d->xy);
		SetWindowDirty(GetWindowClassForVehicleType(vt), VehicleListIdentifier(VehicleListType::Depot, vt, GetTileOwner(d->xy), d->index).ToWindowNumber());
	}
	return CommandCost();
}
