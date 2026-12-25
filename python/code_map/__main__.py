"""Allow running ``python -m code_map`` by delegating to the native binary."""
from __future__ import annotations

import os
import subprocess
import sys

from code_map import find_codemap_lint_bin


def main() -> None:
    binary = find_codemap_lint_bin()
    if sys.platform == "win32":
        sys.exit(subprocess.call([binary, *sys.argv[1:]]))
    os.execv(binary, [binary, *sys.argv[1:]])


if __name__ == "__main__":
    main()
