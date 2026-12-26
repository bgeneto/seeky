"""Minimal OpenAI-compatible chat client (stdlib only).

This is the only module that opens a socket. The API key comes from an
environment variable and is never written to disk, logged, or put in an
error message. Use it only for texts that ADR-0028 and ADR-0108 allow, or for a
model on this computer.
"""

from __future__ import annotations

import http.client
import json
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from typing import Protocol

RETRY_STATUS = {408, 409, 425, 429, 500, 502, 503, 504}

# Auth and payment refusals: the same answer for every queued request.
FATAL_STATUS = {401, 402, 403}

# The longest wait that an answer may ask for with Retry-After, in seconds.
MAX_RETRY_AFTER = 300.0


def retry_after(headers) -> float:
    """The seconds that a refused request is asked to wait; 0 when it names none."""
    value = headers.get("Retry-After") if headers is not None else None
    try:
        seconds = float(value)
    except (TypeError, ValueError):
        return 0.0
    # A date, a negative number, or `nan` asks for nothing that can be used.
    return min(seconds, MAX_RETRY_AFTER) if seconds > 0 else 0.0


class ClientError(RuntimeError):
    pass


class FatalClientError(ClientError):
    """The endpoint refused the run itself (auth or payment), not one reply.

    A 401, 402, or 403 will answer the same way for every remaining request, so
    the runner stops instead of recording one failure per queued item.
    """


class SettingError(ClientError, ValueError):
    """The address or the key cannot be used. The message holds neither."""


def _usable_url(url: str) -> bool:
    if not url.isprintable() or " " in url:
        return False
    try:
        parts = urllib.parse.urlsplit(url)
        parts.port  # raises for a port that is not a number
    except ValueError:
        return False
    # A user name before the host would end up in errors about the host.
    return parts.scheme in ("http", "https") and bool(parts.hostname) and "@" not in parts.netloc


@dataclass(frozen=True)
class Completion:
    content: str
    fingerprint: str | None
    usage: dict
    finish_reason: str | None = None


class ChatClient(Protocol):
    def complete(self, messages: list[dict]) -> Completion: ...


@dataclass
class OpenAICompatibleClient:
    base_url: str
    model: str
    api_key: str
    temperature: float = 0.0
    max_tokens: int = 4096
    timeout: float = 180.0
    retries: int = 5
    json_mode: bool = True
    # Off by default: the endpoint keeps its own reasoning budget (D-0130).
    # Only an explicit opt-out sends reasoning_effort "none".
    disable_reasoning: bool = False
    # Past the proxies of the environment, which would take a request for this
    # computer to another one.
    direct: bool = False

    def __post_init__(self) -> None:
        # Checked here because the errors of urllib and http.client quote the value.
        if not _usable_url(self.base_url):
            raise SettingError(
                "the base URL (--base-url or SEEKY_DRAFT_BASE_URL) must be http:// or https://, "
                "a host, and a path, without spaces or a user name"
            )
        if not (self.api_key.isascii() and self.api_key.isprintable()):
            raise SettingError("SEEKY_DRAFT_API_KEY has a line break or another character that a header cannot carry")

    def complete(self, messages: list[dict]) -> Completion:
        body = {
            "model": self.model,
            "messages": messages,
            "temperature": self.temperature,
            "max_tokens": self.max_tokens,
        }
        if self.json_mode:
            body["response_format"] = {"type": "json_object"}
        if self.disable_reasoning:
            body["reasoning_effort"] = "none"
        data = json.dumps(body).encode("utf-8")
        url = self.base_url.rstrip("/") + "/chat/completions"
        send = urllib.request.urlopen
        if self.direct:
            send = urllib.request.build_opener(urllib.request.ProxyHandler({})).open
        delay = 2.0
        for attempt in range(self.retries + 1):
            asked = 0.0
            request = urllib.request.Request(
                url,
                data=data,
                method="POST",
                headers={"Content-Type": "application/json"},
            )
            # A redirect must not take the key to another host.
            request.add_unredirected_header("Authorization", f"Bearer {self.api_key}")
            try:
                with send(request, timeout=self.timeout) as response:
                    payload = json.loads(response.read().decode("utf-8"))
                break
            except urllib.error.HTTPError as exc:
                if exc.code in FATAL_STATUS:
                    raise FatalClientError(
                        f"the model endpoint answered HTTP {exc.code}; check the key and its credits"
                    ) from None
                if exc.code == 400 and self.json_mode:
                    # Some backends reject response_format; retry once without it.
                    self.json_mode = False
                    body.pop("response_format", None)
                    data = json.dumps(body).encode("utf-8")
                    continue
                if exc.code not in RETRY_STATUS or attempt == self.retries:
                    raise ClientError(f"the model endpoint answered HTTP {exc.code}") from None
                asked = retry_after(exc.headers)
            except (OSError, http.client.HTTPException) as exc:
                if attempt == self.retries:
                    raise ClientError(f"the model endpoint is unreachable: {type(exc).__name__}") from None
            except (json.JSONDecodeError, UnicodeDecodeError):
                if attempt == self.retries:
                    raise ClientError("the model endpoint returned non-JSON") from None
            except ValueError as exc:
                # A redirect or a proxy setting that urllib cannot use; its message quotes it.
                raise ClientError(f"the request could not be sent: {type(exc).__name__}") from None
            time.sleep(max(delay, asked))
            delay = min(delay * 2, 60.0)
        try:
            choice = payload["choices"][0]
            message = choice["message"]
            content = message.get("content") or ""
            finish_reason = choice.get("finish_reason")
        except (KeyError, IndexError, TypeError, AttributeError) as exc:
            raise ClientError("the model endpoint returned no choices") from exc
        return Completion(
            content, payload.get("system_fingerprint"), payload.get("usage") or {}, finish_reason
        )
