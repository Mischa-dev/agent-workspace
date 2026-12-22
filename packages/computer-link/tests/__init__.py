"""The runner SDK is beside the link in its archive; here it is in the tree."""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
for folder in (ROOT / "sdks" / "runner-python", ROOT / "packages" / "computer-link"):
    if str(folder) not in sys.path:
        sys.path.insert(0, str(folder))
