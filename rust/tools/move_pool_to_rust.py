#!/usr/bin/env python3
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Move the storage of a C++ pool to Rust: Pool<...> becomes RustOpaquePool<...> and PoolItem becomes
# RustOpaquePoolItem (src/rust/rust_pool.h); the users of the pool are unchanged.
# Usage: move_pool_to_rust.py <header> <cpp> <Item> <PoolAlias> <pool_var>
import re
import sys

header, cpp, item, alias, var = sys.argv[1:6]
s = open(header).read()
m = re.search(r'(typedef Pool<%s, (\w+), (\d+)(, [\w:]+)?> %s;|using %s = Pool<%s, (\w+), (\d+)(, [\w:]+)?>;)' % (item, alias, alias, item), s)
if not m:
    sys.exit(f"pool {alias} not found in {header}")
index_type = m.group(2) or m.group(5)
growth = m.group(3) or m.group(6)
extra = m.group(4) or m.group(7) or ""
s = s.replace(m.group(0), f"/* Indices and memory of the pool are managed by Rust (rust/openrttd/src/objects/opaque.rs). */\nusing {alias} = RustOpaquePool<{item}, {index_type}, {growth}{extra}>;")
s = s.replace(f"{alias}::PoolItem<&{var}>", f"RustOpaquePoolItem<{item}, {index_type}, &{var}>")
if '#include "rust/rust_pool.h"' not in s:
    if '#include "core/pool_type.hpp"\n' in s:
        s = s.replace('#include "core/pool_type.hpp"\n', '#include "core/pool_type.hpp"\n#include "rust/rust_pool.h"\n', 1)
    else:
        first = s.index('#include ')
        s = s[:first] + '#include "rust/rust_pool.h"\n' + s[first:]
open(header, "w").write(s)

c = open(cpp).read()
inst = f"INSTANTIATE_POOL_METHODS({alias[:-4]})\n"
if inst not in c:
    sys.exit(f"{inst.strip()} not found in {cpp}")
c = c.replace(inst, "")
open(cpp, "w").write(c)
print(f"{item}: RustOpaquePool<{item}, {index_type}, {growth}{extra}>")
