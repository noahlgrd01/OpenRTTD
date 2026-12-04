/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of the checks of the group commands (`src/group_cmd.cpp`): creating, altering (renaming and moving in the
//! hierarchy), adding vehicles, liveries and flags, the hierarchy test `GroupIsInGroup`, and the statistics of a
//! group with its sub-groups. The group pool, the statistics, vehicles and windows are C++.

use super::CmdResult;
use std::ffi::c_void;

/// `INVALID_GROUP`, `NEW_GROUP` and `DEFAULT_GROUP`.
pub const INVALID_GROUP: u16 = 0xFFFF;
pub const NEW_GROUP: u16 = 0xFFFC;
pub const DEFAULT_GROUP: u16 = 0xFFFE;
/// `MAX_LENGTH_GROUP_NAME_CHARS`.
const MAX_LENGTH_GROUP_NAME_CHARS: u32 = 32;
/// `Colours::End` and `Colours::Invalid`.
const COLOUR_END: u8 = 16;
const COLOUR_INVALID: u8 = 0xFF;
/// `GroupFlag::ReplaceProtection` and `GroupFlag::ReplaceWagonRemoval`.
const FLAG_REPLACE_PROTECTION: u8 = 0;
const FLAG_REPLACE_WAGON_REMOVAL: u8 = 1;
/// `STR_ERROR_GROUP_CAN_T_SET_PARENT_RECURSION`.
pub const ERR_SET_PARENT_RECURSION: u8 = 1;

macro_rules! cb {
    ($h:ident . $f:ident ( $($a:expr),* )) => {
        unsafe { ($h.$f)($($a),*) }
    };
}

/// What the checks need to know of a group.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GroupView {
    pub valid: bool,
    pub owner: u8,
    pub vtype: u8,
    pub parent: u16,
}

/// The C++ group pool and statistics.
#[repr(C)]
pub struct GroupHost {
    pub ctx: *mut c_void,
    pub group: unsafe extern "C" fn(id: u16) -> GroupView,
    /// The number of sub-groups of a group, and the i-th one.
    pub child_count: unsafe extern "C" fn(id: u16) -> u32,
    pub child: unsafe extern "C" fn(id: u16, i: u32) -> u16,
    /// A statistic of the group itself.
    pub stat: unsafe extern "C" fn(ctx: *mut c_void, id: u16) -> i64,
}

/// `GroupIsInGroup`: whether `group` is `search` or one of its sub-groups.
pub fn group_is_in_group(mut search: u16, group: u16, h: &GroupHost) -> bool {
    if !cb!(h.group(search)).valid {
        return search == group;
    }
    loop {
        if search == group {
            return true;
        }
        search = cb!(h.group(search)).parent;
        if search == INVALID_GROUP {
            return false;
        }
    }
}

/// A statistic of a group and its sub-groups (`GetGroupNumEngines`, `GetGroupNumVehicle`, ...).
pub fn group_sum(id: u16, h: &GroupHost) -> i64 {
    let mut sum: i64 = 0;
    if cb!(h.group(id)).valid {
        for i in 0..cb!(h.child_count(id)) {
            sum = sum.saturating_add(group_sum(cb!(h.child(id, i)), h));
        }
    }
    sum.saturating_add(cb!(h.stat(h.ctx, id)))
}

/// `CmdCreateGroup`: the checks of the parent group.
pub fn create_group_checks(vtype_ok: bool, can_allocate: bool, parent: &GroupView, vtype: u8, company: u8) -> CmdResult {
    if !vtype_ok || !can_allocate {
        return CmdResult::cmd_error();
    }
    if parent.valid && (parent.owner != company || parent.vtype != vtype) {
        return CmdResult::cmd_error();
    }
    CmdResult::ok(0)
}

/// The modes of `CmdAlterGroup`.
const ALTER_RENAME: u8 = 0;
const ALTER_SET_PARENT: u8 = 1;

/// The parameters of `CmdAlterGroup`.
#[repr(C)]
pub struct AlterGroup {
    pub mode: u8,
    pub group: u16,
    pub parent: u16,
    pub company: u8,
    /// The length of the name in characters.
    pub name_chars: u32,
    /// Out: nothing to do (the parent is unchanged).
    pub unchanged: bool,
}

/// The checks of `CmdAlterGroup`.
pub fn alter_group_checks(p: &mut AlterGroup, h: &GroupHost) -> CmdResult {
    p.unchanged = false;
    let g = cb!(h.group(p.group));
    if !g.valid || g.owner != p.company {
        return CmdResult::cmd_error();
    }
    match p.mode {
        ALTER_RENAME => {
            if p.name_chars >= MAX_LENGTH_GROUP_NAME_CHARS {
                return CmdResult::cmd_error();
            }
        }
        ALTER_SET_PARENT => {
            if g.parent == p.parent {
                p.unchanged = true;
                return CmdResult::ok(0);
            }
            let pg = cb!(h.group(p.parent));
            if pg.valid {
                if pg.owner != p.company || pg.vtype != g.vtype {
                    return CmdResult::cmd_error();
                }
                // The only place where loops in the hierarchy are prevented.
                if group_is_in_group(p.parent, p.group, h) {
                    return CmdResult::error(ERR_SET_PARENT_RECURSION);
                }
            }
        }
        _ => return CmdResult::cmd_error(),
    }
    CmdResult::ok(0)
}

/// A vehicle to add to a group.
#[repr(C)]
pub struct GroupVehicle {
    pub owner: u8,
    pub primary: bool,
}

/// The checks of `CmdAddVehicleGroup` once the vehicles are known; `vtype` is the type of the first one.
pub fn add_vehicle_checks(group: u16, vehicles: &[GroupVehicle], vtype: u8, company: u8, h: &GroupHost) -> CmdResult {
    if vehicles.iter().any(|v| v.owner != company || !v.primary) {
        return CmdResult::cmd_error();
    }
    let g = cb!(h.group(group));
    if g.valid && (g.owner != company || g.vtype != vtype) {
        return CmdResult::cmd_error();
    }
    CmdResult::ok(0)
}

/// The group ID of `CmdAddVehicleGroup`: an existing group, the default group or a new one.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_group_id_valid(group: u16, exists: bool) -> bool {
    exists || group == DEFAULT_GROUP || group == NEW_GROUP
}

/// The checks of `CmdSetGroupLivery` and `CmdSetGroupFlag` after the group checks.
#[unsafe(no_mangle)]
pub extern "C" fn rttd_group_livery_valid(colour: u8) -> bool {
    colour < COLOUR_END || colour == COLOUR_INVALID
}

#[unsafe(no_mangle)]
pub extern "C" fn rttd_group_flag_valid(flag: u8) -> bool {
    flag == FLAG_REPLACE_PROTECTION || flag == FLAG_REPLACE_WAGON_REMOVAL
}

/// The C ABI of the group commands.
#[allow(clippy::missing_safety_doc)]
pub mod ffi {
    use super::*;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_group_is_in_group(search: u16, group: u16, h: *const GroupHost) -> bool {
        group_is_in_group(search, group, unsafe { &*h })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_group_sum(id: u16, h: *const GroupHost) -> i64 {
        group_sum(id, unsafe { &*h })
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_create_group_checks(vtype_ok: bool, can_allocate: bool, parent: *const GroupView, vtype: u8, company: u8) -> CmdResult {
        create_group_checks(vtype_ok, can_allocate, unsafe { &*parent }, vtype, company)
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_alter_group_checks(p: *mut AlterGroup, h: *const GroupHost) -> CmdResult {
        unsafe { alter_group_checks(&mut *p, &*h) }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn rttd_add_vehicle_group_checks(
        group: u16,
        vehicles: *const GroupVehicle,
        count: u32,
        vtype: u8,
        company: u8,
        h: *const GroupHost,
    ) -> CmdResult {
        let vehicles = unsafe { std::slice::from_raw_parts(vehicles, count as usize) };
        add_vehicle_checks(group, vehicles, vtype, company, unsafe { &*h })
    }
}
