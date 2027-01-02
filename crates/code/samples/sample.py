"""Counts the words of a file."""
import re
from collections import Counter
from pathlib import Path

MAX_WORDS = 10


class Words:
    """The words of one file."""

    def __init__(self, path: Path, *, lower: bool = True) -> None:
        self.path = path
        self.lower = lower

    @property
    def text(self) -> str:
        text = self.path.read_text(encoding="utf-8")
        return text.lower() if self.lower else text

    def most(self, count: int = MAX_WORDS) -> list[tuple[str, int]]:
        # Letters and digits only.
        words = re.findall(r"\w+", self.text)
        if not words:
            raise ValueError(f"{self.path} has no words: {len(words)}")
        return Counter(words).most_common(count)
