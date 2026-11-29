/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file rust_pool.cpp Error paths of the Rust owned pools. */

#include "../stdafx.h"
#include "rust_pool.h"
#include "../error_func.h"
#include "../saveload/saveload_error.hpp"

#include "../safeguards.h"

/**
 * Same error as Pool::GetNew when no index is free.
 * @param name Name of the pool.
 */
void RustPoolFull(std::string_view name)
{
	FatalError("{}: no more free items", name);
}

/**
 * Same error as Pool::GetNew(size, index) when loading an invalid index.
 * @param name Name of the pool.
 * @param index The index.
 */
void RustPoolBadIndex(std::string_view name, size_t index)
{
	SlErrorCorruptFmt("{} index {} out of range or already in use", name, index);
}
