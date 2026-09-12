import re
import textwrap
from enum import IntEnum


class Color(IntEnum):
    BLACK = 30
    RED = 31
    GREEN = 32
    YELLOW = 33
    BLUE = 34
    MAGENTA = 35
    CYAN = 36
    WHITE = 37

    BRIGHT_BLACK = 90
    BRIGHT_RED = 91
    BRIGHT_GREEN = 92
    BRIGHT_YELLOW = 93
    BRIGHT_BLUE = 94
    BRIGHT_MAGENTA = 95
    BRIGHT_CYAN = 96
    BRIGHT_WHITE = 97


def ansi(*, bold=None, fg=None, reset=False):
    codes = []

    if reset:
        codes.append(0)
    if bold is not None:
        codes.append(1 if bold else 22)
    if fg is not None:
        codes.append(fg if isinstance(fg, int) else fg.value)

    return f"\033[{';'.join(map(str, codes))}m"


_ANSI_RE = re.compile(r"\033\[([0-9;]*)m")


class ANSIString(str):
    """String whose length and slicing are based on visible characters."""

    def __new__(cls, value):
        return super().__new__(cls, value)

    def __len__(self):
        return sum(
            len(part)
            for part in _ANSI_RE.split(self)[::2]
        )

    def _visible_pos(self, pos):
        """Return the character position in the real string corresponding
        to visible character position pos.
        """
        if pos <= 0:
            return 0

        visible = 0

        for match in _ANSI_RE.finditer(self):
            text_end = match.start()
            text_len = text_end - self._real_pos(visible)

            if visible + text_len >= pos:
                return self._real_pos(visible) + (pos - visible)

            visible += text_len

        return len(self)

    def _real_pos(self, visible_pos):
        visible = 0

        for match in _ANSI_RE.finditer(self):
            text_len = match.start() - (
                self._real_pos(visible)
                if visible else 0
            )

            if visible + text_len >= visible_pos:
                return (
                    self._real_pos(visible)
                    if visible
                    else 0
                )

            visible += text_len

        return len(self)

    def _visible(self):
        return _ANSI_RE.sub("", self)

    def __getitem__(self, key):
        if isinstance(key, int):
            return self._visible()[key]

        if key.step not in (None, 1):
            raise ValueError("ANSIString slicing only supports step=1")

        visible = self._visible()
        start, stop, _ = key.indices(len(visible))

        if start == stop:
            return ANSIString("")

        real_start = self._real_index(start)
        real_stop = self._real_index(stop)

        return ANSIString(self[real_start:real_stop])

    def _real_index(self, visible_index):
        if visible_index <= 0:
            return 0

        visible = 0
        pos = 0

        for match in _ANSI_RE.finditer(self):
            text = self[pos:match.start()]
            if visible + len(text) > visible_index:
                return pos + (visible_index - visible)

            visible += len(text)
            pos = match.end()

        return pos + (visible_index - visible)

    def strip(self, chars=None):
        """Strip based on visible text, preserving ANSI sequences."""
        visible = self._visible()
        stripped = visible.strip(chars)

        if stripped == visible:
            return self

        start = visible.find(stripped) if stripped else 0
        end = start + len(stripped)

        return self[start:end]

    def rfind(self, sub, start=0, end=None):
        """Find in visible text, returning a visible character position."""
        return self._visible().rfind(sub, start, end)


def _add_ansi(text, ansi_positions):
    """Insert ANSI sequences at their visible-character positions."""
    result = []
    pos = 0

    for match in _ANSI_RE.finditer(text):
        result.append(text[pos:match.start()])
        result.append(match.group())
        pos = match.end()

    result.append(text[pos:])
    return ANSIString("".join(result))


def _parse_ansi(text):
    """Return (plain text, ANSI sequences indexed by visible position)."""
    plain = []
    codes = {}
    visible_pos = 0
    pos = 0

    for match in _ANSI_RE.finditer(text):
        plain.append(text[pos:match.start()])
        visible_pos += match.start() - pos
        codes.setdefault(visible_pos, []).append(match.group())
        pos = match.end()

    plain.append(text[pos:])
    return "".join(plain), codes


def _ansi_chunk(plain, codes, start, end):
    """Create an ANSIString for visible range [start, end]."""
    result = []

    for pos in range(start, end + 1):
        if pos in codes:
            result.extend(codes[pos])

        if pos < end:
            result.append(plain[pos])

    return ANSIString("".join(result))


def wrap_ansi(text, width):
    plain, codes = _parse_ansi(text)

    wrapper = textwrap.TextWrapper(width=width)

    # Get exactly the same initial chunks that textwrap would get from
    # the visible text.
    plain_chunks = wrapper._split(plain)

    # Turn those chunks back into ANSI-aware chunks.
    chunks = []
    pos = 0

    for chunk in plain_chunks:
        end = pos + len(chunk)
        chunks.append(_ansi_chunk(plain, codes, pos, end))
        pos = end

    # ANSI codes at the very end.
    if pos in codes:
        chunks.append(ANSIString("".join(codes[pos])))

    # Use textwrap's actual wrapping algorithm.
    lines = wrapper._wrap_chunks(chunks)

    # Determine the formatting state at the beginning of each line.
    bold = False
    fg = None

    def update_state(code):
        nonlocal bold, fg

        values = code[2:-1]
        for value in (int(x) for x in values.split(";") if x):
            if value == 0:
                bold = False
                fg = None
            elif value == 1:
                bold = True
            elif value == 22:
                bold = False
            elif value == 39:
                fg = None
            elif 30 <= value <= 37 or 90 <= value <= 97:
                fg = value

    def state_prefix():
        codes = []

        if bold:
            codes.append(1)
        if fg is not None:
            codes.append(fg)

        return (
            f"\033[{';'.join(map(str, codes))}m"
            if codes
            else ""
        )

    result = []

    for i, line in enumerate(lines):
        if i:
            line = ANSIString(state_prefix() + line)

        result.append(line + ansi(reset=True))

        for match in _ANSI_RE.finditer(line):
            update_state(match.group())

    return result
