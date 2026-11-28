"""`retarget` moves evidence spans to the same words in a rewritten passage."""

from __future__ import annotations

import unittest

from qrels_drafter.pipeline import remap_spans


class RemapSpans(unittest.TestCase):
    def test_span_follows_its_words_when_text_before_it_grows(self):
        old = "The XT-4471 calibration protocol requires the valve."
        new = "The XT-11471 calibration protocol requires the valve."
        start = old.encode().find(b"calibration protocol")
        span = {"start_utf8": start, "end_utf8": start + len("calibration protocol")}
        moved = remap_spans(old, new, [span])
        piece = new.encode()[moved[0]["start_utf8"] : moved[0]["end_utf8"]]
        self.assertEqual(piece, b"calibration protocol")

    def test_span_whose_words_disappeared_is_refused(self):
        old = "The XT-4471 calibration protocol."
        new = "The XT-4478 calibration protocol."
        start = old.encode().find(b"XT-4471")
        self.assertIsNone(remap_spans(old, new, [{"start_utf8": start, "end_utf8": start + 7}]))

    def test_multibyte_text_keeps_byte_offsets(self):
        old = "Válvula XT-4471: manómetro de referência."
        new = "Válvula XT-14471: manómetro de referência."
        piece = "manómetro".encode()
        start = old.encode().find(piece)
        moved = remap_spans(old, new, [{"start_utf8": start, "end_utf8": start + len(piece)}])
        self.assertEqual(new.encode()[moved[0]["start_utf8"] : moved[0]["end_utf8"]], piece)


if __name__ == "__main__":
    unittest.main()
