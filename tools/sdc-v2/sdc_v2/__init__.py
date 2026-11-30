"""Assemble the ``sdc-v2`` judgment set from ``sdc-v1`` plus a reviewed pool.

Development-only dataset tooling for SPEC-0004 R20, R21, and R24. It is never
imported by an engine crate and never ships with the product. Standard library
only, and it never uses the network.
"""

__version__ = "0.1.0"

TOOL_ID = f"sdc-v2@{__version__}"
