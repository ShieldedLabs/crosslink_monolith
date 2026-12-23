"""Dropping evidence must not turn the fixed replay fixture into a pass."""
import unittest
from check_replay import coverage


def encode(rows):
    return b"".join(bytes([kind]) + len(payload).to_bytes(8, "little") + payload
                    for kind, payload in rows)


def rows():
    # Opaque dummy payloads test only framing/counts, never protocol semantics.
    result = [(0, b"P108 component replay v3: three emission modes")]
    for mode in range(3):
        for _ in range(10):
            result += [(0x60, b"image"), (0x61, bytes([mode, 1, 0, 0])),
                       (0x64, bytes([1, 0, 0, 0]))]
            result += [(0x62, b"vote-row")] * 8
        result += [(0x10, b"installed")] * 9
        result += [(0x63, b"final"), (0x50, b"decided"), (0x42, b"approval"),
                   (0x30, b"frame")]
        result += [(0x20, b"signer"), (0x21, b""), (0x30, b"frame")] * 3
    return result


class Completeness(unittest.TestCase):
    def test_complete_counts(self):
        self.assertEqual(coverage(encode(rows()))["snapshots"], 30)

    def test_missing_record(self):
        for kind in [0, 0x10, 0x20, 0x21, 0x30, 0x42, 0x50, 0x60, 0x61, 0x62, 0x63, 0x64]:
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
        for extra in [(255, b"unknown"), (0, b"P108 component replay v3: three emission modes")]:
            with self.assertRaises(ValueError):
                coverage(encode(rows() + [extra]))

    def test_malformed_flags(self):
        damaged = [(k, b"invalid" if k == 0x64 else p) for k, p in rows()]
        with self.assertRaises(ValueError):
            coverage(encode(damaged))


if __name__ == "__main__":
    unittest.main()
