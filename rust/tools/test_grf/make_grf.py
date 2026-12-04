#!/usr/bin/env python3
# This file is part of OpenRTTD; GPL-2.0-only, see COPYING.md.
#
# Write the test NewGRF of the AI games: extra road and tram types, so that converting road types can be
# compared between the builds. Usage: make_grf.py <output.grf>
import struct
import sys

DATE_1920 = 701265  # 1 January 1920 in days since year 0: the types are available from the start.


def pseudo(data):
    """A pseudo sprite of a GRF container version 1."""
    return struct.pack('<HB', len(data), 0xFF) + data


def action0(feature, first_id, props):
    """Action 0: properties of `len(values)` ids from `first_id`; `props` is a list of (property, [value bytes])."""
    count = len(props[0][1])
    data = struct.pack('<BBBBB', 0x00, feature, len(props), count, first_id)
    for prop, values in props:
        assert len(values) == count
        data += bytes([prop]) + b''.join(values)
    return pseudo(data)


def labels(*names):
    return bytes([len(names)]) + b''.join(n.encode() for n in names)


sprites = [
    # Action 8: GRF version 8, its id, name and description.
    pseudo(b'\x08\x08' + b'RTT\x01' + b'OpenRTTD test types\x00' + b'Road and tram types for the AI games\x00'),
    # Road types (feature 0x12): TEST, without level crossings, also powering the default road; TES2 plain.
    action0(0x12, 0, [
        (0x08, [b'TEST', b'TES2']),
        (0x17, [struct.pack('<I', DATE_1920)] * 2),
        (0x10, [bytes([1 << 1]), b'\x00']),
        (0x0F, [labels('ROAD'), labels('TEST')]),
    ]),
    # Tram types (feature 0x13): TRM2.
    action0(0x13, 0, [
        (0x08, [b'TRM2']),
        (0x17, [struct.pack('<I', DATE_1920)]),
    ]),
]
out = pseudo(struct.pack('<I', len(sprites))) + b''.join(sprites) + b'\x00\x00'
with open(sys.argv[1], 'wb') as f:
    f.write(out)
