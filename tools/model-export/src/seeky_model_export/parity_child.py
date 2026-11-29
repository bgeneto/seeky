"""Child process for the isolated NPU execution-provider probe (SPEC-0005 R27).

The OpenVINO NPU compiler can crash its process on QDQ graphs (WP-0.6 K3). This
probe runs in its own process so a native crash is a recorded failure, and the
parent continues with CPU parity. It prints one JSON line and exits 0.
"""

from __future__ import annotations

import json
import sys


def main(argv: list[str] | None = None) -> int:
    arguments = list(sys.argv[1:] if argv is None else argv)
    import onnxruntime as ort

    providers = list(ort.get_available_providers())
    if "OpenVINOExecutionProvider" not in providers:
        print(json.dumps({"status": "unavailable", "providers": providers}, sort_keys=True))
        return 0
    if not arguments:
        print(json.dumps({"status": "unavailable", "providers": providers}, sort_keys=True))
        return 0
    try:
        ort.InferenceSession(arguments[0], providers=["OpenVINOExecutionProvider"])
    except Exception as error:  # the probe records the failure, it never hides it
        print(json.dumps({"status": "failed", "providers": providers, "reason": type(error).__name__}))
        return 0
    print(json.dumps({"status": "passed", "providers": providers}, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
