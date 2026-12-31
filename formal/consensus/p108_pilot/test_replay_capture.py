"""Dropping evidence must not turn the fixed replay fixture into a pass."""
import unittest
from check_replay import coverage


def encode(rows):
    return b"".join(bytes([kind]) + len(payload).to_bytes(8, "little") + payload
                    for kind, payload in rows)


def rows():
    # Opaque dummy payloads test only framing/counts, never protocol semantics.
    result = [(0, b"P108 component replay v6: three emission modes")]
    for mode in range(3):
        image = b"installed"
        summary = ((4).to_bytes(8, "little") + (0).to_bytes(8, "little")
                   + bytes(32) + bytes([3])
                   + b"".join(i.to_bytes(4, "little") for i in range(3)))
        persist = [(0x10, image), (0x11, b"decoded image")]
        send = (0x30, b"frame")
        def sign(kind):
            return [(0x20, bytes([kind])), (0x21, b"")]
        def publish(kind):
            return [(0x31, f"4:0:{kind}:3:-:{'0' * 64}".encode()), send]
        # Effects between each actual Engine call's successor snapshot.
        result += [*persist, *sign(0), *persist, send]
        after = [[], [], [], persist,
                 [*persist, *sign(1), *persist, *publish("V"), *persist, *publish("V")],
                 [(0x42, b"approval"), (0x43, b"approval identity"),
                  *persist, *sign(2), *persist, *publish("C")],
                 [], [*persist, (0x50, (4).to_bytes(8, "little") + b"frame"),
                      (0x51, summary), (0x52, b"decision identity")], [], [(0x63, image)]]
        for step in range(10):
            result += [(0x60, image), (0x64, bytes([1, 0, 0, 0])),
                       (0x61, bytes([mode, 1, 0, 0]))]
            result += [(0x62, b"vote-row")] * 8
            result += after[step]
    return result


class Completeness(unittest.TestCase):
    def test_complete_counts(self):
        self.assertEqual(coverage(encode(rows()))["snapshots"], 30)

    def test_missing_record(self):
        for kind in dict(rows()):
            with self.subTest(kind=hex(kind)):
                damaged = rows()
                del damaged[next(i for i, (k, _) in enumerate(damaged) if k == kind)]
                with self.assertRaises(ValueError):
                    coverage(encode(damaged))

    def test_missing_mode(self):
        damaged = [(k, bytes([0]) + p[1:] if k == 0x61 else p) for k, p in rows()]
        with self.assertRaises(ValueError):
            coverage(encode(damaged))

    def test_truncated_or_empty_capture(self):
        data = encode(rows())
        for damaged in [b"", data[:1], data[:8], data[:-1]]:
            with self.assertRaises(ValueError):
                coverage(damaged)

    def test_unknown_or_duplicate_version(self):
        for extra in [(255, b"unknown"), (0, b"P108 component replay v6: three emission modes")]:
            with self.assertRaises(ValueError):
                coverage(encode(rows() + [extra]))

    def test_malformed_flags(self):
        damaged = [(k, b"invalid" if k == 0x64 else p) for k, p in rows()]
        with self.assertRaises(ValueError):
            coverage(encode(damaged))

    def test_reordered_snapshot_or_signing_boundary(self):
        for first, second in ((0x64, 0x61), (0x20, 0x21), (0x31, 0x30), (0x42, 0x43)):
            damaged = rows()
            i = next(i for i, (kind, _) in enumerate(damaged) if kind == first)
            self.assertEqual(damaged[i + 1][0], second)
            damaged[i], damaged[i + 1] = damaged[i + 1], damaged[i]
            with self.subTest(first=first), self.assertRaises(ValueError):
                coverage(encode(damaged))

    def test_wrong_decision_height_or_signer_kind(self):
        for kind, payload in ((0x50, (5).to_bytes(8, "little") + b"frame"),
                              (0x20, bytes([3])), (0x31, bytes([3]) + bytes(32))):
            damaged = rows()
            i = next(i for i, (tag, _) in enumerate(damaged) if tag == kind)
            damaged[i] = (kind, payload)
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                coverage(encode(damaged))

    def test_decision_requires_installed_image_and_successor(self):
        for move in ("after callback", "before earlier snapshot"):
            damaged = rows()
            i = next(i for i, (k, _) in enumerate(damaged) if k == 0x50)
            persist = damaged[i - 2:i]
            del damaged[i - 2:i]
            if move == "after callback":
                damaged[i + 1:i + 1] = persist
            else:
                damaged[i - 12:i - 12] = persist
            with self.subTest(move=move), self.assertRaises(ValueError):
                coverage(encode(damaged))

    def test_decision_image_must_match_successor(self):
        damaged = rows()
        i = next(i for i, (k, _) in enumerate(damaged) if k == 0x50)
        damaged[i - 2] = (0x10, b"different installed image")
        with self.assertRaises(ValueError):
            coverage(encode(damaged))

    def test_final_image_must_match_installed_successor(self):
        damaged = rows()
        i = next(i for i, (k, _) in enumerate(damaged) if k == 0x63)
        damaged[i] = (0x63, b"older image")
        with self.assertRaises(ValueError):
            coverage(encode(damaged))

    def test_final_image_must_follow_complete_mode_script(self):
        for before in (0x50, 0x60):
            damaged = rows()
            footer = damaged.pop(next(i for i, (k, _) in enumerate(damaged) if k == 0x63))
            if before == 0x50:
                position = next(i for i, (k, _) in enumerate(damaged) if k == 0x50)
            else:
                position = next(i for i, (k, _) in enumerate(damaged)
                                if k == 0x60 and sum(tag == 0x60 for tag, _ in damaged[:i]) == 9)
            damaged.insert(position, footer)
            with self.subTest(before=hex(before)), self.assertRaises(ValueError):
                coverage(encode(damaged))


if __name__ == "__main__":
    unittest.main()
