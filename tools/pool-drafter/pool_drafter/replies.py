"""Outermost JSON objects in a model reply.

A reasoning endpoint may wrap its answer in a think block, surround it with a
sentence, or emit an example object before the answer. These helpers give the
parsers every outermost object in the raw reply and in the think-stripped
reply, in order, without trusting a greedy regular expression. Each parser
still validates what it takes, so an example object cannot be applied by
accident.
"""

from __future__ import annotations

import re

_THINK = re.compile(r"<think\b[^>]*>.*?</think>", re.DOTALL | re.IGNORECASE)


def json_objects(text: str):
    """Yield the outermost balanced JSON objects of ``text``, in order.

    String-aware, so a brace inside a reason is not mistaken for structure; a
    truncated object is never yielded.
    """

    depth = 0
    start = -1
    in_string = False
    escaped = False
    for index, char in enumerate(text):
        if in_string:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == '"':
                in_string = False
            continue
        if char == '"':
            in_string = True
        elif char == "{":
            if depth == 0:
                start = index
            depth += 1
        elif char == "}" and depth > 0:
            depth -= 1
            if depth == 0 and start >= 0:
                yield text[start : index + 1]
                start = -1


def reply_objects(content: str):
    """Candidates from the think-stripped reply, then from the raw reply.

    The answer outside a think block wins when both exist; the raw reply is
    still read because a reasoning endpoint sometimes leaves the only object
    inside the block.
    """

    text = (content or "").strip()
    if not text:
        return
    stripped = _THINK.sub("", text).strip()
    if stripped and stripped != text:
        yield from json_objects(stripped)
    yield from json_objects(text)
