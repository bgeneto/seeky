"""The client's fatal-status contract (auth and payment never retry)."""

import io
import json
import sys
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from pool_drafter.client import (  # noqa: E402
    ClientError,
    Completion,
    FatalClientError,
    OpenAICompatibleClient,
)


class _Response(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def completion_payload(content: str = '{"ok": true}') -> bytes:
    return json.dumps(
        {
            "choices": [{"message": {"content": content}, "finish_reason": "stop"}],
            "system_fingerprint": "fp-test",
            "usage": {"completion_tokens": 1},
        }
    ).encode("utf-8")


class FatalStatusTests(unittest.TestCase):
    def test_auth_and_payment_statuses_abort_without_retry(self):
        # 401/403 mean the key was refused, 402 that its credits are gone; every
        # remaining request would answer the same way, so the run must stop.
        for code in (401, 402, 403):
            with self.subTest(code=code):
                client = OpenAICompatibleClient("https://example.invalid/v1", "m", "k")
                error = urllib.error.HTTPError(
                    "https://example.invalid/v1/chat/completions", code, "refused", {}, None
                )
                with mock.patch("urllib.request.urlopen", side_effect=error) as opened:
                    with self.assertRaises(FatalClientError):
                        client.complete([{"role": "user", "content": "x"}])
                self.assertEqual(opened.call_count, 1)

    def test_a_fatal_error_is_still_a_client_error(self):
        self.assertTrue(issubclass(FatalClientError, ClientError))

    def test_a_plain_reply_is_parsed(self):
        client = OpenAICompatibleClient("https://example.invalid/v1", "m", "k")
        with mock.patch(
            "urllib.request.urlopen", return_value=_Response(completion_payload())
        ):
            result = client.complete([{"role": "user", "content": "x"}])
        self.assertIsInstance(result, Completion)
        self.assertEqual(result.content, '{"ok": true}')
        self.assertEqual(result.fingerprint, "fp-test")
        self.assertEqual(result.finish_reason, "stop")


    def test_reasoning_effort_is_never_sent(self):
        # The request must never carry a reasoning/effort parameter; the
        # endpoint decides its own budget (D-0130).
        calls = []

        def capture(request, timeout=None):
            calls.append(json.loads(request.data.decode("utf-8")))
            return _Response(completion_payload())

        with mock.patch("urllib.request.urlopen", side_effect=capture):
            OpenAICompatibleClient("https://example.invalid/v1", "m", "k").complete(
                [{"role": "user", "content": "x"}]
            )
        self.assertNotIn("reasoning_effort", calls[0])
        self.assertNotIn("reasoning", calls[0])
        self.assertNotIn("effort", calls[0])

    def test_disable_reasoning_sends_effort_none(self):
        # The opt-out is the only way a reasoning parameter reaches the endpoint.
        calls = []

        def capture(request, timeout=None):
            calls.append(json.loads(request.data.decode("utf-8")))
            return _Response(completion_payload())

        with mock.patch("urllib.request.urlopen", side_effect=capture):
            OpenAICompatibleClient(
                "https://example.invalid/v1", "m", "k", disable_reasoning=True
            ).complete([{"role": "user", "content": "x"}])
        self.assertEqual(calls[0]["reasoning_effort"], "none")
        self.assertNotIn("reasoning", calls[0])

    def test_review_cli_keeps_reasoning_unless_disabled(self):
        import argparse

        from pool_drafter import cli

        parser = argparse.ArgumentParser()
        cli._review_args(parser)
        required = ["--judgment-set", "j", "--pool", "p", "--corpus", "c", "--output", "o",
                    "--model", "m", "--reviewed-by", "r"]
        self.assertFalse(parser.parse_args(required).disable_reasoning)
        self.assertTrue(parser.parse_args(required + ["--disable-reasoning"]).disable_reasoning)

    def test_rubric_note_reads_lines_and_refuses_an_empty_file(self):
        import tempfile

        from pool_drafter import cli
        from pool_drafter.review import ReviewError

        self.assertEqual(cli._rubric_note(None), ())
        with tempfile.TemporaryDirectory() as root:
            note = Path(root) / "note.txt"
            note.write_text("first rule\n\n  second rule  \n", encoding="utf-8")
            self.assertEqual(cli._rubric_note(note), ("first rule", "second rule"))
            note.write_text("\n \n", encoding="utf-8")
            with self.assertRaises(ReviewError):
                cli._rubric_note(note)

    def test_json_mode_off_sends_no_response_format(self):
        # vLLM's xgrammar can fail to advance its FSM on Qwen replies; without
        # response_format the server applies no grammar at all.
        calls = []

        def capture(request, timeout=None):
            calls.append(json.loads(request.data.decode("utf-8")))
            return _Response(completion_payload())

        with mock.patch("urllib.request.urlopen", side_effect=capture):
            OpenAICompatibleClient("https://example.invalid/v1", "m", "k").complete(
                [{"role": "user", "content": "x"}]
            )
            OpenAICompatibleClient(
                "https://example.invalid/v1", "m", "k", json_mode=False
            ).complete([{"role": "user", "content": "x"}])
        self.assertEqual(calls[0]["response_format"], {"type": "json_object"})
        self.assertNotIn("response_format", calls[1])


if __name__ == "__main__":
    unittest.main()
