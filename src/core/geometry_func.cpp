/*
 * This file is part of OpenTTD.
 * OpenTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 */

/** @file geometry_func.cpp Geometry functions. */

#include "../stdafx.h"
#include "geometry_func.hpp"
#include "../strings_func.h"
#include "../strings_type.h"
#include "../rust/rttd_ffi.h"

#include "../safeguards.h"

/**
 * Resolve horizontal alignment for the current text direction.
 * @return The resolved horizontal alignment.
 */
AlignmentH Alignment::ResolveRTL() const
{
	switch (this->h) {
		case AlignmentH::Start: return _current_text_dir == TD_RTL ? AlignmentH::ForceRight : AlignmentH::ForceLeft;
		case AlignmentH::End: return _current_text_dir == TD_RTL ? AlignmentH::ForceLeft : AlignmentH::ForceRight;
		default: return this->h;
	}
}

/**
 * Compute bounding box of both dimensions.
 * @param d1 First dimension.
 * @param d2 Second dimension.
 * @return The bounding box of both dimensions, the smallest dimension that surrounds both arguments.
 */
Dimension maxdim(const Dimension &d1, const Dimension &d2)
{
	return rttd_maxdim(d1, d2);
}

/**
 * Compute the bounding rectangle around two rectangles.
 * @param r1 First rectangle.
 * @param r2 Second rectangle.
 * @return The bounding rectangle, the smallest rectangle that contains both arguments.
 */
Rect BoundingRect(const Rect &r1, const Rect &r2)
{
	return rttd_bounding_rect(r1, r2);
}

static_assert(std::is_trivially_copyable_v<Dimension> && std::is_standard_layout_v<Dimension> && sizeof(Dimension) == 8, "Layout must match core::geometry::Dimension in Rust");
static_assert(std::is_trivially_copyable_v<Rect> && std::is_standard_layout_v<Rect> && sizeof(Rect) == 16, "Layout must match core::geometry::Rect in Rust");
