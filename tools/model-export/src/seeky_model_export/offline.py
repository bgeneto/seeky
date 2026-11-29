"""Runtime network guard for the offline stages (SPEC-0005 R24).

``quantize``, ``parity``, and ``emit-manifest`` must never reach the network.
The guard replaces the socket constructors and DNS resolver for the duration of
a stage, so an accidental download fails loudly instead of stalling a bake-off.
"""

from __future__ import annotations

import contextlib
import socket
from collections.abc import Iterator

OFFLINE_STAGES = ("quantize", "parity", "emit-manifest")


class OfflineViolation(RuntimeError):
    """An offline stage attempted a network operation."""


_active_stage = "offline stage"


def _deny(*_args: object, **_kwargs: object) -> None:
    raise OfflineViolation(f"{_active_stage} attempted a network operation")


class _BlockedSocket(socket.socket):
    """A socket whose connect path always fails."""

    def connect(self, *_args: object, **_kwargs: object) -> None:  # type: ignore[override]
        _deny()

    def connect_ex(self, *_args: object, **_kwargs: object) -> int:  # type: ignore[override]
        _deny()


@contextlib.contextmanager
def offline(stage: str) -> Iterator[None]:
    """Refuse every network operation while a stage runs."""
    global _active_stage
    original_socket = socket.socket
    original_create = socket.create_connection
    original_resolve = socket.getaddrinfo
    previous_stage = _active_stage
    _active_stage = stage
    socket.socket = _BlockedSocket  # type: ignore[misc]
    socket.create_connection = _deny  # type: ignore[assignment]
    socket.getaddrinfo = _deny  # type: ignore[assignment]
    try:
        yield
    finally:
        _active_stage = previous_stage
        socket.socket = original_socket  # type: ignore[misc]
        socket.create_connection = original_create  # type: ignore[assignment]
        socket.getaddrinfo = original_resolve  # type: ignore[assignment]
