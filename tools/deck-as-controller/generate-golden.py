"""Offline vectors from the unmodified Deck as Controller 0.6.8 Python modules."""
import json
import struct
from pathlib import Path
from unittest.mock import patch

from sdcd.deck import DeckInput, _L, _H
from sdcd.profiles import get_profile
from sdcd.profiles.base import Battery

out = Path("crates/deck-as-controller/tests/fixtures")
mac = bytes.fromhex("123456789abc")
raw = bytearray(64)
raw[:4] = bytes([1, 0, 9, 64])
struct.pack_into("<II4h6h", raw, 8, sum(_L[k] for k in (
    "a", "y", "x", "up", "right", "l1", "r2", "l3", "view", "steam",
    "l5", "r5", "lpad_click", "lpad_touch", "rpad_touch")),
    sum(_H.values()), -12345, 27100, 32767, -32768,
    1023, -1025, -32000, 294, -32768, 1539)
struct.pack_into("<2H4h2H", raw, 44, 7678, 44800, -32768, 32767, 1024, -24680, 7273, 65535)
d = DeckInput.parse(raw)
b = Battery(79, True)
output_messages = {
    "dualsense": ("a23100100300b860", "a231020000000000", "020300b860"),
    "dualsense_edge": ("a231021100605000", "0200006040", "020300b860"),
    "xbox_elite": ("a2030300005a32270004", "a2030200006400270000"),
    "switch_pro": ("a21000346e9f6134643454", "a2010000014040000140400600"),
    "steam_controller": ("a28000010008301f80ff", "a301eb0900010020e040700000",
                         "a28103b00400000100", "a2820101f7", "a2830208d007ac0d340023",
                         "a28401f8050020000012", "a285000203", "a3018f0802b00400000100"),
}
vectors = []
for name in ("dualsense", "dualsense_edge", "xbox_elite", "switch_pro", "steam_controller"):
    p = get_profile(name)
    enc = p.new_encoder()
    enc.start_bluetooth()
    steps = []
    def step(state, command=None, deck_layout=False):
        if command:
            enc.handle_output(command, mac)
        enc.set_options({"switch_deck_layout": deck_layout})
        with patch("time.monotonic", return_value=123.25):
            report = enc.encode(state, b)
        steps.append(dict(raw=raw.hex() if state else None, command=command.hex() if command else None,
                          deck_layout=deck_layout, report=report.hex(),
                          usb=p.usb_report(report).hex() if p.usb_descriptor and len(report) == 78 else None))
    step(None)
    step(d)
    if name.startswith("dualsense"):
        step(d, b"\x43\x05")
        step(DeckInput())  # replace the trace input with an all-released report below
        steps[-1]["raw"] = bytes([1, 0, 9, 64] + [0]*60).hex()
        step(d)
    if name == "switch_pro":
        step(d, bytes.fromhex("a20100000140400001404002"))
        step(d, bytes.fromhex("a201000001404000014040103d6000001d"))
        step(d, bytes.fromhex("a2010000014040000140400330"), True)
        step(d, deck_layout=True)
    features = []
    for command, rid in (((None, 5), (None, 9), (None, 32)) if p.usb_descriptor else
                         ((bytes.fromhex("018300"), 1), (bytes.fromhex("01ae0101"), 1),
                          (bytes.fromhex("0187030a1234"), 1), (bytes.fromhex("0189030a0000"), 1))
                         if name == "steam_controller" else ()):
        if command:
            p.set_feature(command)
        features.append(dict(command=command.hex() if command else None, id=rid,
                             report=p.feature_report(rid, mac).hex()))
    outputs = []
    for msg_hex in output_messages[name]:
        msg = bytes.fromhex(msg_hex)
        usb = msg[0] == 2
        rumble = p.parse_usb_rumble(msg) if usb else p.parse_rumble(msg)
        if rumble:
            low, high, seconds = rumble
            rumble = dict(low=low, high=high, duration_ms=round(seconds * 1000) if seconds is not None else None)
        haptic = p.parse_haptic(msg) if not usb else None
        outputs.append(dict(message=msg_hex, usb=usb, rumble=rumble,
                            haptic=haptic.hex() if haptic else None, disconnect=p.host_disconnect(msg)))
    vectors.append(dict(profile=name, steps=steps, features=features, outputs=outputs,
                        side=[x.hex() for x in p.side_reports(b)]))
(out / "reports.json").write_text(json.dumps(vectors, indent=2) + "\n")
