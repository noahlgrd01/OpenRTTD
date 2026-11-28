/*
 * This file is part of OpenRTTD, a Rust port of OpenTTD.
 * OpenRTTD is free software; you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, version 2.
 * OpenRTTD is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.
 * See the GNU General Public License for more details. You should have received a copy of the GNU General Public License along with OpenRTTD. If not, see <https://www.gnu.org/licenses/old-licenses/gpl-2.0>.
 *
 * Copyright (C) the OpenTTD developers. Translated to Rust from the original C++ sources; see RUST_PORT.md for the change log.
 */

//! Port of `src/core/geometry_type.hpp` / `geometry_func.cpp` (the parts independent of the GUI state).

/// Dimensions (a width and height) of a rectangle in 2D; layout identical to the C++ `Dimension`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dimension {
    pub width: u32,
    pub height: u32,
}

/// Specification of a rectangle with absolute coordinates of all edges; layout identical to the C++ `Rect`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    /// Same as the C++ `IsEmptyRect`.
    pub const fn is_empty(&self) -> bool {
        (self.left | self.top | self.right | self.bottom) == 0
    }
}

/// Bounding box of both dimensions (`maxdim`).
pub fn maxdim(d1: Dimension, d2: Dimension) -> Dimension {
    Dimension { width: d1.width.max(d2.width), height: d1.height.max(d2.height) }
}

/// Smallest rectangle containing both arguments (`BoundingRect`).
pub fn bounding_rect(r1: Rect, r2: Rect) -> Rect {
    if r1.is_empty() {
        return r2;
    }
    if r2.is_empty() {
        return r1;
    }
    Rect { left: r1.left.min(r2.left), top: r1.top.min(r2.top), right: r1.right.max(r2.right), bottom: r1.bottom.max(r2.bottom) }
}

pub mod ffi {
    use super::{Dimension, Rect};

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_maxdim(d1: Dimension, d2: Dimension) -> Dimension {
        super::maxdim(d1, d2)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn rttd_bounding_rect(r1: Rect, r2: Rect) -> Rect {
        super::bounding_rect(r1, r2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounding() {
        let a = Rect { left: 1, top: 2, right: 3, bottom: 4 };
        let b = Rect { left: -1, top: 5, right: 2, bottom: 9 };
        assert_eq!(bounding_rect(a, b), Rect { left: -1, top: 2, right: 3, bottom: 9 });
        assert_eq!(bounding_rect(Rect::default(), b), b);
        assert_eq!(bounding_rect(a, Rect::default()), a);
    }

    #[test]
    fn dims() {
        let d = maxdim(Dimension { width: 3, height: 10 }, Dimension { width: 5, height: 2 });
        assert_eq!(d, Dimension { width: 5, height: 10 });
    }
}
