from color import Color, ansi
from pipes_core import PieceRole
from itertools import cycle

def get_style_by_role(role):
    if role == PieceRole.FIXED:
        return ansi(fg=Color.WHITE, bold=False)
    if role == PieceRole.CONSTRAINED:
        return ansi(fg=Color.BRIGHT_YELLOW, bold=True)
    if role == PieceRole.FREE:
        return ansi(fg=Color.WHITE, bold=False)
    return ansi(fg=Color.BRIGHT_BLACK, bold=False)

def colorname(name, color):
    if color is None:
        return name
    if color == "multi":
        colors = cycle([
            Color.BRIGHT_MAGENTA,
            Color.BLUE,
            Color.BRIGHT_BLUE,
            Color.BRIGHT_CYAN,
            Color.BRIGHT_GREEN,
            Color.BRIGHT_YELLOW,
            Color.YELLOW,
            Color.BRIGHT_RED,
        ])
        return "".join([
            item for sublist in
            [[ansi(fg=col), let] for let, col in zip(name, colors)]
            for item in sublist
        ])

    return ansi(fg=color) + name
