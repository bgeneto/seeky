"""The client's fatal-status contract (auth and payment never retry)."""

import contextlib
import http.client
import io
import json
import os
import sys
import tempfile
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from pool_drafter.client import (  # noqa: E402
    ClientError,
    Completion,
    FatalClientError,
    OpenAICompatibleClient,
)
import test_review  # noqa: E402  (the module: an imported TestCase would run again)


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

    def test_a_busy_endpoint_says_how_long_to_wait(self):
        # An endpoint that pauses a model answers 429 with Retry-After; asking
        # again sooner uses up the attempts and lengthens the pause.
        for value, waits in (
            ("90", [90.0, 90.0]),
            ("1", [2.0, 4.0]),
            ("100000", [300.0, 300.0]),
            ("Fri, 25 Dec 2026 10:00:00 GMT", [2.0, 4.0]),
            ("-5", [2.0, 4.0]),
            ("nan", [2.0, 4.0]),
            (None, [2.0, 4.0]),
        ):
            with self.subTest(value=value):
                client = OpenAICompatibleClient("https://example.invalid/v1", "m", "k")
                headers = {} if value is None else {"Retry-After": value}
                busy = urllib.error.HTTPError(
                    "https://example.invalid/v1/chat/completions", 429, "busy", headers, None
                )
                replies = [busy, busy, _Response(completion_payload())]
                with mock.patch("urllib.request.urlopen", side_effect=replies), mock.patch(
                    "time.sleep"
                ) as slept:
                    client.complete([{"role": "user", "content": "x"}])
                self.assertEqual([call.args[0] for call in slept.call_args_list], waits)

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


    def test_a_redirect_does_not_carry_the_key_to_another_host(self):
        sent = []

        def capture(request, timeout=None):
            sent.append(request)
            return _Response(completion_payload())

        with mock.patch("urllib.request.urlopen", side_effect=capture):
            OpenAICompatibleClient("https://example.invalid/v1", "m", "k").complete(
                [{"role": "user", "content": "x"}]
            )
        self.assertEqual(sent[0].get_header("Authorization"), "Bearer k")
        followed = urllib.request.HTTPRedirectHandler().redirect_request(
            sent[0], None, 302, "Found", {}, "https://elsewhere.invalid/"
        )
        self.assertNotIn("Authorization", [name.title() for name, _ in followed.header_items()])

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


class SecretTests(unittest.TestCase):
    """No error says where the server is or what the key is."""

    ADDRESS = "10.20.30.40"
    KEY = "sk-SECRET"

    def assert_silent(self, error: BaseException) -> None:
        for secret in (self.ADDRESS, "private-host", "SECRET"):
            self.assertNotIn(secret, str(error))
        # A chained error would be printed with the traceback.
        self.assertTrue(error.__cause__ is None and (error.__context__ is None or error.__suppress_context__))

    def test_an_unusable_base_url_is_refused_when_the_client_is_made(self):
        for url in (
            f"{self.ADDRESS}:4000/v1",
            f"private-host/v1",
            f"ftp://{self.ADDRESS}/v1",
            "http:///v1",
            f"http://{self.ADDRESS}:port/v1",
            f"http://user:SECRET@{self.ADDRESS}/v1",
            f"http://{self.ADDRESS}/v1\n",
            f"http://private-host name/v1",
        ):
            with self.subTest(url=url):
                with self.assertRaises(ValueError) as caught:
                    OpenAICompatibleClient(url, "m", self.KEY)
                self.assertIn("--base-url or SEEKY_DRAFT_BASE_URL", str(caught.exception))
                self.assert_silent(caught.exception)

    def test_a_key_that_no_header_can_carry_is_refused(self):
        for key in ("sk-SECRET\n", "sk-SECRET\r\nX: y", "sk-SECRET\u00e9"):
            with self.subTest(key=key):
                with self.assertRaises(ValueError) as caught:
                    OpenAICompatibleClient("http://127.0.0.1:9/v1", "m", key)
                self.assertIn("SEEKY_DRAFT_API_KEY", str(caught.exception))
                self.assert_silent(caught.exception)

    def test_an_error_of_the_transport_shows_neither_address_nor_key(self):
        url = f"http://{self.ADDRESS}/v1"
        refused = ConnectionRefusedError(f"{self.ADDRESS} refused")
        errors = (
            urllib.error.URLError(refused),
            refused,
            OSError(f"certificate of {self.ADDRESS} does not match"),
            http.client.InvalidURL(f"nonnumeric port of {self.ADDRESS}"),
            http.client.IncompleteRead(self.KEY.encode()),
            ValueError(f"Invalid header value b'Bearer {self.KEY}'"),
            urllib.error.HTTPError(url, 302, f"moved to {self.ADDRESS}", {}, None),
            urllib.error.HTTPError(url, 500, "no", {}, _Response(f"{self.ADDRESS} {self.KEY}".encode())),
        )
        for error in errors:
            with self.subTest(error=type(error).__name__):
                client = OpenAICompatibleClient(url, "m", self.KEY, retries=0)
                with mock.patch("urllib.request.urlopen", side_effect=error):
                    with self.assertRaises(ClientError) as caught:
                        client.complete([{"role": "user", "content": "x"}])
                self.assert_silent(caught.exception)

    def test_the_command_names_the_variable_and_not_its_value(self):
        from pool_drafter import cli

        address = "10.9.8.7"  # not that of the other tests, whose warnings may come late
        out, err = io.StringIO(), io.StringIO()
        with tempfile.TemporaryDirectory() as root:
            paths = test_review.make_fixture(Path(root))
            argv = [
                "review", "--judgment-set", str(paths["judgment_set"]), "--pool", str(paths["pool"]),
                "--corpus", str(paths["corpus"]), "--output", str(Path(root) / "log.jsonl"),
                "--model", "m", "--reviewed-by", test_review.REVIEWER,
            ]
            environment = {"SEEKY_DRAFT_API_KEY": self.KEY, "SEEKY_DRAFT_BASE_URL": f"{address}:4000/v1"}
            # No back-off: without the check of the URL, the command would retry for minutes.
            with mock.patch.dict(os.environ, environment), mock.patch("time.sleep"), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                self.assertEqual(cli.main(argv), 2)
        self.assertIn("SEEKY_DRAFT_BASE_URL", err.getvalue())
        self.assertNotIn(address, out.getvalue() + err.getvalue())


if __name__ == "__main__":
    unittest.main()
