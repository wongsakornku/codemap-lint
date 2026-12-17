"""Allow running via `python -m code_map`."""
from __future__ import annotations

import sys

from code_map.cli import main

if __name__ == "__main__":
    sys.exit(main())
